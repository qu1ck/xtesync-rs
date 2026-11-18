//! Mock OPDS server: the Atom catalog, shelves, search template, covers and book
//! bytes the client is tested against.

use anyhow::{Context as _, Result};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use bytes::Bytes;
use http::{Request, Response, StatusCode};
use http_body_util::Full;
use hyper::body::Incoming;
use hyper::service::service_fn;
use hyper_util::rt::{TokioExecutor, TokioIo};
use hyper_util::server::conn::auto::Builder;
use quick_xml::escape::escape;
use std::net::SocketAddr;
use std::time::Duration;
use tokio::net::TcpListener;

use crate::mock::fixtures::{cover_bytes, sample_epub};
use crate::mock::{query_pair, text_resp};

#[derive(Debug, Clone)]
pub struct MockOpds {
    pub addr: SocketAddr,
}

#[derive(Debug, Clone)]
pub struct MockOpdsConfig {
    pub username: String,
    pub password: String,
    /// Root path the catalog is served under, e.g. `/api/v1/opds`.
    pub root_path: String,
}

pub async fn start_mock_opds(cfg: MockOpdsConfig) -> Result<MockOpds> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .context("binding mock OPDS")?;
    let addr = listener.local_addr().context("mock OPDS addr")?;
    tokio::spawn(async move {
        loop {
            let (stream, _) = match listener.accept().await {
                Ok(v) => v,
                Err(_) => break,
            };
            let cfg = cfg.clone();
            let io = TokioIo::new(stream);
            tokio::spawn(async move {
                let service = service_fn(move |req: Request<Incoming>| {
                    let cfg = cfg.clone();
                    async move { handle_opds(req, cfg).await }
                });
                let _ = Builder::new(TokioExecutor::new())
                    .serve_connection(io, service)
                    .await;
            });
        }
    });
    Ok(MockOpds { addr })
}

pub fn opds_base_url(addr: SocketAddr) -> String {
    format!("http://{addr}/api/v1/opds")
}

async fn handle_opds(req: Request<Incoming>, cfg: MockOpdsConfig) -> Result<Response<Full<Bytes>>> {
    let auth = req
        .headers()
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let expected = format!(
        "Basic {}",
        BASE64.encode(format!("{}:{}", cfg.username, cfg.password))
    );
    if auth != expected {
        let mut resp = text_resp(
            StatusCode::UNAUTHORIZED,
            "HTTP Status 401 - Full authentication is required to access this resource",
        );
        resp.headers_mut().insert(
            "www-authenticate",
            r#"Basic realm="CrossPoint OPDS""#.parse().unwrap(),
        );
        return Ok(resp);
    }
    let path = req.uri().path().to_string();
    let query = req.uri().query().unwrap_or("").to_string();
    // A cover request with `delay=N` answers N seconds late; tests use it to keep a
    // download in flight while they cancel it.
    if path.ends_with("/cover") {
        let delay = query
            .split('&')
            .find_map(|kv| kv.strip_prefix("delay="))
            .and_then(|v| v.parse::<u64>().ok());
        if let Some(secs) = delay {
            tokio::time::sleep(Duration::from_secs(secs)).await;
        }
    }
    let resp = route_opds(&cfg.root_path, &path, &query);
    Ok(resp)
}

fn route_opds(root: &str, path: &str, query: &str) -> Response<Full<Bytes>> {
    let rest = path.strip_prefix(root).unwrap_or("");
    let rest = rest.trim_start_matches('/');
    match rest {
        "" => xml_resp(StatusCode::OK, root_feed(root)),
        "shelves" => xml_resp(StatusCode::OK, shelves_feed(root)),
        "libraries" => xml_resp(StatusCode::OK, libraries_feed(root)),
        "search.opds" => xml_resp(StatusCode::OK, opensearch_doc(root)),
        "catalog" | "recent" => xml_resp(StatusCode::OK, catalog_feed(root, query)),
        sub => {
            let segs: Vec<&str> = sub.split('/').collect();
            match segs[..] {
                [_id, "download"] => {
                    let mut resp = Response::new(Full::new(Bytes::from(sample_epub())));
                    resp.headers_mut()
                        .insert("content-type", "application/epub+zip".parse().unwrap());
                    resp
                }
                [_id, "cover"] => {
                    let id = _id.parse::<u32>().unwrap_or(0);
                    let Some((w, h)) = BOOKS.iter().find(|b| b.id == id).and_then(|b| b.cover)
                    else {
                        return text_resp(StatusCode::NOT_FOUND, "no cover for this book");
                    };
                    let mut resp = Response::new(Full::new(Bytes::from(cover_bytes(w, h, id))));
                    resp.headers_mut()
                        .insert("content-type", "image/jpeg".parse().unwrap());
                    resp
                }
                _ => text_resp(StatusCode::NOT_FOUND, "Not Found"),
            }
        }
    }
}

fn xml_resp(code: StatusCode, body: impl Into<String>) -> Response<Full<Bytes>> {
    let mut resp = Response::new(Full::new(Bytes::from(body.into())));
    resp.headers_mut().insert(
        "content-type",
        "application/atom+xml; charset=utf-8".parse().unwrap(),
    );
    *resp.status_mut() = code;
    resp
}

pub struct Book {
    pub id: u32,
    pub title: &'static str,
    pub author: &'static str,
    pub shelves: &'static [u32],
    /// Book comment as Calibre stores it: HTML markup.
    pub summary: &'static str,
    /// The cover the mock serves: source width and height; None means the book has no
    /// cover link at all.
    pub cover: Option<(u32, u32)>,
}

pub const BOOKS: &[Book] = &[
    Book {
        id: 1,
        title: "Dune",
        author: "Frank Herbert",
        shelves: &[1],
        cover: Some((250, 350)),
        summary: "<p>A <b>desert</b> planet with <em>dunes</em> and <i>spice</i>.</p>",
    },
    Book {
        id: 2,
        title: "Neuromancer",
        author: "William Gibson",
        shelves: &[1, 2],
        cover: Some((300, 420)),
        summary: "<p>Case is a <b>console cowboy</b>; see <a href=\"https://example.org/molly\">Molly</a>.</p>",
    },
    Book {
        id: 3,
        title: "Foundation",
        author: "Isaac Asimov",
        shelves: &[1],
        cover: Some((120, 160)),
        summary: "<div><p>Psychohistory predicts the <b>fall</b> of the Empire.</p><p><i>Seldon</i> plans the <b>Foundation</b>.</p></div>",
    },
    Book {
        id: 4,
        title: "The Hobbit",
        author: "J. R. R. Tolkien",
        shelves: &[3],
        cover: None,
        summary: "<p>Entropy & <b>ruin</b>, — a © note.</p>",
    },
];

pub const SHELVES: &[(&str, &str)] = &[("1", "Sci-Fi"), ("2", "Cyberpunk"), ("3", "Fantasy")];

const NOW: &str = "2024-01-01T00:00:00Z";

/// One entry that navigates to a sub-feed, in Grimmory's root/shelves shape.
fn nav_entry(title: &str, id: &str, href: &str, kind: &str, content: &str) -> String {
    format!(
        "  <entry>\n    <title>{title}</title>\n    <id>{id}</id>\n    <updated>{NOW}</updated>\n    <link rel=\"subsection\" href=\"{href}\" type=\"application/atom+xml;profile=opds-catalog;kind={kind}\"/>\n    <content type=\"text\">{content}</content>\n  </entry>"
    )
}

fn root_feed(root: &str) -> String {
    let entries = [
        nav_entry(
            "All Books",
            "urn:booklore:catalog:all",
            &format!("{root}/catalog?page=1&amp;size=50"),
            "acquisition",
            "Browse all available books",
        ),
        nav_entry(
            "Recently Added",
            "urn:booklore:catalog:recent",
            &format!("{root}/recent?page=1&amp;size=50"),
            "acquisition",
            "Recently added books",
        ),
        nav_entry(
            "Libraries",
            "urn:booklore:navigation:libraries",
            &format!("{root}/libraries"),
            "navigation",
            "Browse books by library",
        ),
        nav_entry(
            "Shelves",
            "urn:booklore:navigation:shelves",
            &format!("{root}/shelves"),
            "navigation",
            "Browse your personal shelves",
        ),
    ]
    .join("\n");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
  <id>urn:booklore:root</id>
  <title>Grimmory Catalog</title>
  <updated>{NOW}</updated>
  <link rel="self" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="start" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" type="application/opensearchdescription+xml" title="Search" href="{root}/search.opds"/>
{entries}
</feed>"#
    )
}

fn shelves_feed(root: &str) -> String {
    let entries = SHELVES
        .iter()
        .map(|(id, name)| {
            nav_entry(
                name,
                &format!("urn:booklore:shelf:{id}"),
                &format!("{root}/catalog?shelfId={id}"),
                "acquisition",
                "Personal shelf collection",
            )
        })
        .collect::<Vec<_>>()
        .join("\n");
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
  <id>urn:booklore:navigation:shelves</id>
  <title>Shelves</title>
  <updated>{NOW}</updated>
  <link rel="self" href="{root}/shelves" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="start" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" type="application/opensearchdescription+xml" title="Search" href="{root}/search.opds"/>
{entries}
</feed>"#
    )
}

fn libraries_feed(root: &str) -> String {
    let entry = nav_entry(
        "Main Library",
        "urn:booklore:library:1",
        &format!("{root}/catalog?libraryId=1"),
        "acquisition",
        "All books in the main library",
    );
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
  <id>urn:booklore:navigation:libraries</id>
  <title>Libraries</title>
  <updated>{NOW}</updated>
  <link rel="self" href="{root}/libraries" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="start" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
{entry}
</feed>"#
    )
}

fn opensearch_doc(root: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
  <ShortName>Grimmory</ShortName>
  <Description>Search Grimmory catalog</Description>
  <Url type="application/atom+xml;profile=opds-catalog;kind=acquisition"
       template="{root}/catalog?q={{searchTerms}}&amp;page=1&amp;size=50"/>
</OpenSearchDescription>"#
    )
}

/// Catalog feed with the OpenSearch pagination block, filtered by `q`, `shelfId` and
/// paging, mirroring Grimmory's `catalog` endpoint.
fn catalog_feed(root: &str, query: &str) -> String {
    let q = query_pair(query, "q").unwrap_or_default();
    let shelf = query_pair(query, "shelfId").and_then(|s| s.parse::<u32>().ok());
    let size = query_pair(query, "size")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(50)
        .max(1);
    let matched: Vec<&Book> = BOOKS
        .iter()
        .filter(|b| {
            shelf.map(|s| b.shelves.contains(&s)).unwrap_or(true)
                && (q.is_empty()
                    || b.title.to_lowercase().contains(&q.to_lowercase())
                    || b.author.to_lowercase().contains(&q.to_lowercase()))
        })
        .collect();
    let total = matched.len();
    let pages = total.div_ceil(size).max(1);
    let page = query_pair(query, "page")
        .and_then(|p| p.parse::<usize>().ok())
        .unwrap_or(1)
        .clamp(1, pages);
    let start = (page - 1) * size;
    let entries = matched
        .iter()
        .skip(start)
        .take(size)
        .map(|b| book_entry(root, b))
        .collect::<Vec<_>>()
        .join("\n");
    let feed_link = "application/atom+xml;profile=opds-catalog;kind=acquisition";
    let page_link = |p: usize| {
        let mut params: Vec<String> = Vec::new();
        if !q.is_empty() {
            params.push(format!("q={}", escape(q.as_str())));
        }
        if let Some(s) = shelf {
            params.push(format!("shelfId={s}"));
        }
        params.push(format!("page={p}"));
        params.push(format!("size={size}"));
        format!("{root}/catalog?{}", params.join("&amp;"))
    };
    let mut paging = format!(
        "  <link rel=\"first\" href=\"{}\" type=\"{feed_link}\"/>",
        page_link(1)
    );
    if page < pages {
        paging.push_str(&format!(
            "\n  <link rel=\"next\" href=\"{}\" type=\"{feed_link}\"/>",
            page_link(page + 1)
        ));
    }
    if page > 1 {
        paging.push_str(&format!(
            "\n  <link rel=\"prev\" href=\"{}\" type=\"{feed_link}\"/>",
            page_link(page - 1)
        ));
    }
    paging.push_str(&format!(
        "\n  <link rel=\"last\" href=\"{}\" type=\"{feed_link}\"/>",
        page_link(pages)
    ));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:dc="http://purl.org/dc/terms/" xmlns:opds="http://opds-spec.org/2010/catalog" xmlns:opensearch="http://a9.com/-/spec/opensearch/1.1/">
  <id>urn:booklore:catalog</id>
  <title>Grimmory Catalog</title>
  <updated>{NOW}</updated>
  <link rel="self" href="{}" type="{feed_link}"/>
  <link rel="start" href="{root}" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" type="application/opensearchdescription+xml" title="Search" href="{root}/search.opds"/>
  <opensearch:totalResults>{total}</opensearch:totalResults>
  <opensearch:startIndex>{start1}</opensearch:startIndex>
  <opensearch:itemsPerPage>{size}</opensearch:itemsPerPage>
{paging}
{entries}
</feed>"#,
        page_link(page),
        start1 = start + 1,
    )
}

fn book_entry(root: &str, book: &Book) -> String {
    let min = book.id % 9 + 1;
    let cover = book
        .cover
        .map(|_| {
            format!(
                "    <link rel=\"http://opds-spec.org/image/thumbnail\" href=\"{root}/{id}/cover?2024-01-0{min}T00:00:00Z\" type=\"image/jpeg\"/>\n",
                id = book.id,
                min = min,
                root = root
            )
        })
        .unwrap_or_default();
    format!(
        "  <entry>\n    <title>{title}</title>\n    <id>urn:booklore:book:{id}</id>\n    <updated>2024-01-0{min}T00:00:00Z</updated>\n    <author><name>{author}</name></author>\n    <dc:language>en</dc:language>\n    <summary type=\"html\">{summary}</summary>\n    <link href=\"{root}/{id}/download?fileId={id}\" rel=\"http://opds-spec.org/acquisition\" type=\"application/epub+zip\" title=\"EPUB\"/>\n{cover}  </entry>",
        id = book.id,
        title = escape(book.title),
        author = escape(book.author),
        summary = escape(book.summary),
        min = min,
        root = root,
    )
}
