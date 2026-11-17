//! OPDS 1.2 client: feed parsing (Atom), navigation, shelves, search, acquisition.

use anyhow::{Context as _, Result, bail};
use quick_xml::events::{BytesStart, Event};
use quick_xml::reader::Reader;
use serde::Serialize;
use std::path::{Path, PathBuf};
use url::Url;

use crate::config::OpdsConfig;
use crate::http::LastLog;

/// A link inside an Atom feed or entry.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Link {
    pub rel: String,
    pub href: String,
    pub mime: String,
    pub title: String,
}

impl Link {
    /// Feed links (OPDS catalogs, any kind) are browsable; file links are not.
    pub fn is_navigation(&self) -> bool {
        self.mime.contains("application/atom+xml")
    }

    pub fn is_shelf(&self) -> bool {
        self.rel.starts_with("urn:opds:cpl:shelf")
    }

    pub fn is_search(&self) -> bool {
        self.rel == "search"
    }

    pub fn is_acquisition(&self) -> bool {
        const ACQUISITION_REL: [&str; 3] = [
            "acquisition",
            "http://opds-spec.org/acquisition",
            "http://opds-spec.org/acquisition/open-access",
        ];
        const BOOK_MIMES: [&str; 6] = [
            "application/epub+zip",
            "application/pdf",
            "application/x-mobipocket-ebook",
            "application/x-ptl",
            "text/plain",
            "application/x-palm",
        ];
        ACQUISITION_REL.contains(&self.rel.as_str()) || BOOK_MIMES.contains(&self.mime.as_str())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub id: String,
    pub title: String,
    pub author: String,
    pub updated: String,
    pub summary: String,
    pub links: Vec<Link>,
    pub num_entries: Option<usize>,
}

impl Entry {
    /// The link to fetch the book file from the server, if the entry offers one.
    pub fn acquisition(&self) -> Option<&Link> {
        self.links.iter().find(|l| l.is_acquisition())
    }

    /// Filename to store the download under: the acquisition href's last segment
    /// when it names a file, otherwise the entry title with an extension chosen
    /// from the MIME type.
    pub fn download_name(&self) -> Option<String> {
        let link = self.acquisition()?;
        let last = link.href.rsplit('/').next()?;
        if last.contains('.') {
            return Some(last.to_string());
        }
        let ext = match link.mime.as_str() {
            "application/epub+zip" => "epub",
            "application/pdf" => "pdf",
            "application/x-mobipocket-ebook" => "mobi",
            "text/plain" => "txt",
            _ => "bin",
        };
        let title: String = self
            .title
            .chars()
            .filter(|c| !matches!(c, '/' | '\\' | ':'))
            .collect();
        if title.is_empty() {
            return None;
        }
        Some(format!("{title}.{ext}"))
    }

    /// A container entry (shelf, author list, series, …): it points at a sub-feed and
    /// offers no file. Books keep their acquisition link, so acquisition wins.
    pub fn container_link(&self) -> Option<&Link> {
        if self.acquisition().is_some() {
            return None;
        }
        self.links.iter().find(|l| l.is_navigation())
    }

    /// The sub-feed to open for a container entry.
    pub fn open_url(&self) -> Option<String> {
        self.container_link().map(|l| l.href.clone())
    }

    /// The cover to thumbnail for the book row: Calibre serves the same file under both
    /// `image` and `image/thumbnail`, so the thumbnail rel is preferred.
    pub fn cover_url(&self) -> Option<String> {
        self.links
            .iter()
            .find(|l| l.rel.ends_with("/image/thumbnail"))
            .or_else(|| self.links.iter().find(|l| l.rel.ends_with("/image")))
            .map(|l| l.href.clone())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Feed {
    pub id: String,
    pub title: String,
    pub links: Vec<Link>,
    pub entries: Vec<Entry>,
    /// Feed-level OpenSearch `totalResults` / `itemsPerPage`, when advertised.
    pub total: Option<usize>,
    pub per_page: Option<usize>,
}

impl Feed {
    /// Navigable destinations in feed order: feed-level OPDS catalog links
    /// (Calibre-web style) and entry `subsection` links (Grimmory style).
    pub fn nav(&self) -> Vec<Nav> {
        let mut out: Vec<Nav> = self
            .links
            .iter()
            .filter(|l| l.is_navigation() && !matches!(l.rel.as_str(), "self" | "start" | "search"))
            .map(|l| Nav {
                title: if l.title.is_empty() {
                    humanize_rel(&l.rel)
                } else {
                    l.title.clone()
                },
                href: l.href.clone(),
            })
            .collect();
        out.extend(self.entries.iter().filter_map(|e| {
            let link = e
                .links
                .iter()
                .find(|l| l.rel == "subsection" && l.is_navigation())?;
            Some(Nav {
                title: e.title.clone(),
                href: link.href.clone(),
            })
        }));
        out
    }

    /// Shelf entries in a root feed, marked by Calibre-web's `urn:opds:cpl:shelf:<uuid>` rel.
    pub fn shelves(&self) -> Vec<Shelf> {
        self.entries
            .iter()
            .filter_map(|e| {
                let link = e.links.iter().find(|l| l.is_shelf())?;
                Some(Shelf {
                    title: e.title.clone(),
                    href: link.href.clone(),
                })
            })
            .collect()
    }

    /// Every entry of a shelves sub-feed is a shelf (Grimmory marks them with plain
    /// `subsection` links).
    pub fn shelves_feed(&self) -> Vec<Shelf> {
        self.entries
            .iter()
            .filter_map(|e| {
                let link = e.links.iter().find(|l| l.is_navigation())?;
                Some(Shelf {
                    title: e.title.clone(),
                    href: link.href.clone(),
                })
            })
            .collect()
    }

    /// OpenSearch search link, if the feed advertises one.
    pub fn search_link(&self) -> Option<&Link> {
        self.links.iter().find(|l| l.is_search())
    }

    /// `rel="next"` / `rel="prev"` paging links; the app follows the URLs the feed advertises.
    pub fn page_link(&self, rel: &str) -> Option<&Link> {
        self.links
            .iter()
            .find(|l| l.rel == rel && l.is_navigation())
    }
}

/// A navigable destination: a title to show and the feed to fetch.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Nav {
    pub title: String,
    pub href: String,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Shelf {
    pub title: String,
    pub href: String,
}

/// Parses an OPDS Atom feed. Namespace prefixes are ignored; matching is on local names.
pub fn parse_feed(xml: &str) -> Result<Feed> {
    let mut reader = Reader::from_str(xml);
    let mut feed = Feed {
        id: String::new(),
        title: String::new(),
        links: Vec::new(),
        entries: Vec::new(),
        total: None,
        per_page: None,
    };
    // Raw markup of the current entry's summary/content element; Calibre stores book
    // comments as HTML, so the child tags are re-serialised instead of flattened.
    let mut in_summary = false;
    let mut summary_markup = String::new();
    // Text accumulation keyed by the element we are inside.
    let mut text = String::new();
    let mut entry: Option<Entry> = None;
    let mut inside_entry = false;
    let mut author = String::new();
    let mut in_author_name = false;

    loop {
        match reader.read_event()? {
            Event::Eof => break,
            Event::Start(el) => {
                let name = el.name().local_name().into_inner().to_string();
                if in_summary {
                    summary_markup.push('<');
                    summary_markup.push_str(&name);
                    push_attrs(&el, &mut summary_markup);
                    summary_markup.push('>');
                } else {
                    match name.as_bytes() {
                        b"entry" => {
                            inside_entry = true;
                            summary_markup.clear();
                            entry = Some(Entry {
                                id: String::new(),
                                title: String::new(),
                                author: String::new(),
                                updated: String::new(),
                                summary: String::new(),
                                links: Vec::new(),
                                num_entries: None,
                            });
                        }
                        b"summary" | b"content" if inside_entry => {
                            in_summary = true;
                            text.clear();
                        }
                        b"author" => author = String::new(),
                        b"name" if inside_entry => in_author_name = true,
                        _ => text.clear(),
                    }
                }
            }
            Event::Empty(el) => {
                if in_summary {
                    let name = el.name().local_name().into_inner().to_string();
                    summary_markup.push('<');
                    summary_markup.push_str(&name);
                    push_attrs(&el, &mut summary_markup);
                    summary_markup.push_str("/>");
                } else {
                    let link = read_link(&el)?;
                    match &mut entry {
                        Some(e) => e.links.push(link),
                        None => feed.links.push(link),
                    }
                }
            }
            Event::Text(t) => {
                let s = t.xml10_content();
                if in_summary {
                    summary_markup.push_str(&s);
                } else {
                    text.push_str(&s);
                    if in_author_name {
                        author.push_str(&s);
                    }
                }
            }
            Event::GeneralRef(r) => {
                if in_summary {
                    summary_markup.push('&');
                    summary_markup.push_str(r.as_ref());
                    summary_markup.push(';');
                } else {
                    let s = resolve_entity(&r)?;
                    text.push_str(&s);
                    if in_author_name {
                        author.push_str(&s);
                    }
                }
            }
            Event::End(el) => {
                let name = el.name().local_name().into_inner().to_string();
                if in_summary {
                    if matches!(name.as_bytes(), b"summary" | b"content") {
                        in_summary = false;
                        if let Some(e) = &mut entry {
                            e.summary = std::mem::take(&mut summary_markup);
                        }
                        text.clear();
                    } else {
                        summary_markup.push_str("</");
                        summary_markup.push_str(&name);
                        summary_markup.push('>');
                    }
                } else {
                    match name.as_bytes() {
                        b"title" => {
                            if let Some(e) = &mut entry {
                                e.title = std::mem::take(&mut text);
                            } else {
                                feed.title = std::mem::take(&mut text);
                            }
                        }
                        b"id" => {
                            if let Some(e) = &mut entry {
                                e.id = std::mem::take(&mut text);
                            } else {
                                feed.id = std::mem::take(&mut text);
                            }
                        }
                        b"updated" => {
                            if let Some(e) = &mut entry {
                                e.updated = std::mem::take(&mut text);
                            }
                        }
                        b"totalResults" => {
                            let n = text.trim().parse().ok();
                            if let Some(e) = &mut entry {
                                e.num_entries = n;
                            } else {
                                feed.total = n;
                            }
                        }
                        b"itemsPerPage" => {
                            if !inside_entry {
                                feed.per_page = text.trim().parse().ok();
                            }
                        }
                        b"name" => in_author_name = false,
                        b"author" => {
                            if let Some(e) = &mut entry {
                                e.author = std::mem::take(&mut author);
                            }
                        }
                        b"entry" => {
                            if let Some(e) = entry.take() {
                                feed.entries.push(e);
                            }
                            inside_entry = false;
                            text.clear();
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    Ok(feed)
}

/// Resolves an entity reference: the five standard names, plus numeric `&#NN;` / `&#xNN;`.
/// Named entities beyond those five need a DTD and are rejected.
fn resolve_entity(r: &quick_xml::events::BytesRef) -> Result<String> {
    let name = r.as_ref().to_string();
    match name.as_str() {
        "amp" => return Ok("&".to_string()),
        "lt" => return Ok("<".to_string()),
        "gt" => return Ok(">".to_string()),
        "quot" => return Ok("\"".to_string()),
        "apos" => return Ok("'".to_string()),
        _ => {}
    }
    let digits = name
        .strip_prefix('#')
        .context("entity &{name}; is not numeric")?;
    let n = match digits.strip_prefix('x') {
        Some(hex) => u32::from_str_radix(hex, 16).with_context(|| format!("hex entity &{name};")),
        None => digits
            .parse::<u32>()
            .with_context(|| format!("numeric entity &{name};")),
    }?;
    char::from_u32(n)
        .map(|c| c.to_string())
        .context(format!("entity &{name}; is not a character"))
}

/// Re-serialises an element's attributes into the captured summary markup.
fn push_attrs(el: &BytesStart, out: &mut String) {
    for attr in el.attributes() {
        let attr = match attr {
            Ok(a) => a,
            Err(_) => continue,
        };
        out.push(' ');
        out.push_str(attr.key.local_name().into_inner());
        out.push_str("=\"");
        let value = String::from(attr.value);
        out.push_str(&value.replace('"', "&quot;"));
        out.push('"');
    }
}

fn read_link(el: &BytesStart) -> Result<Link> {
    let mut link = Link {
        rel: String::new(),
        href: String::new(),
        mime: String::new(),
        title: String::new(),
    };
    for attr in el.attributes() {
        let attr = attr?;
        let key = attr.key.local_name().into_inner().to_string();
        let value = attr
            .normalized_value(quick_xml::XmlVersion::Implicit1_0)?
            .to_string();
        match key.as_str() {
            "rel" => link.rel = value,
            "href" => link.href = value,
            "type" => link.mime = value,
            "title" => link.title = value,
            _ => {}
        }
    }
    Ok(link)
}

/// Resolves `href` against the feed URL the way Atom requires (base of the feed document).
pub fn resolve(base: &Url, href: &str) -> Result<Url> {
    base.join(href)
        .with_context(|| format!("resolving link {href} against {base}"))
}

/// Human-readable label from an OPDS `rel`, used when a link carries no title.
fn humanize_rel(rel: &str) -> String {
    let rest = rel
        .strip_prefix("urn:opds:cpl:nav:")
        .or_else(|| rel.strip_prefix("urn:opds:nav:"))
        .unwrap_or(rel);
    if rest.is_empty() {
        return rel.to_string();
    }
    let mut label = rest.replace(':', " ");
    label[..1].make_ascii_uppercase();
    label
}

/// Template URL of an OpenSearchDescription document: the first `Url` element's
/// `template` attribute.
pub fn parse_opensearch_template(xml: &str) -> Option<String> {
    let mut reader = Reader::from_str(xml);
    loop {
        match reader.read_event() {
            Ok(Event::Empty(el)) | Ok(Event::Start(el)) => {
                if el.name().as_ref() == "Url" {
                    for attr in el.attributes() {
                        if let Ok(attr) = attr
                            && attr.key.local_name().as_ref() == "template"
                        {
                            return Some(
                                attr.normalized_value(quick_xml::XmlVersion::Implicit1_0)
                                    .ok()?
                                    .to_string(),
                            );
                        }
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
    }
    None
}

#[derive(Clone)]
pub struct OpdsClient {
    http: reqwest::Client,
    base_url: Url,
    username: String,
    password: String,
    /// The last request this client made, shared across its clones.
    last: LastLog,
}

impl OpdsClient {
    pub fn new(cfg: &OpdsConfig) -> Result<Self> {
        let base_url = Url::parse(&cfg.base_url)
            .with_context(|| format!("invalid OPDS base_url {}", cfg.base_url))?;
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::limited(10))
            .build()
            .context("building HTTP client")?;
        Ok(Self {
            http,
            base_url,
            username: cfg.username.clone(),
            password: cfg.password.clone(),
            last: LastLog::default(),
        })
    }

    pub fn base_url(&self) -> &Url {
        &self.base_url
    }

    /// The last request this client made, shared across its clones.
    pub fn last(&self) -> Option<crate::http::LastRequest> {
        self.last.last()
    }

    /// GET with the configured HTTP Basic credentials.
    fn get(&self, url: &Url) -> reqwest::RequestBuilder {
        self.http
            .get(url.as_str())
            .basic_auth(&self.username, Some(&self.password))
    }

    /// GETs an OPDS feed and parses it; links in the returned feed are resolved
    /// against `url` so callers can fetch them directly.
    pub async fn feed(&self, url: &Url) -> Result<Feed> {
        let resp = self
            .get(url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        let status = resp.status();
        self.last.record("GET", url.as_str(), status.as_u16());
        if status == reqwest::StatusCode::UNAUTHORIZED {
            bail!("OPDS login failed for {url} (401); check config username/password");
        }
        if !status.is_success() {
            bail!("GET {url} returned {status}");
        }
        let body = resp.text().await.context("reading feed body")?;
        let mut feed = parse_feed(&body)?;
        for link in &mut feed.links {
            link.href = resolve(url, &link.href)?.to_string();
        }
        for entry in &mut feed.entries {
            for link in &mut entry.links {
                link.href = resolve(url, &link.href)?.to_string();
            }
        }
        Ok(feed)
    }

    pub async fn root(&self) -> Result<Feed> {
        self.feed(&self.base_url.clone()).await
    }

    pub async fn shelves(&self) -> Result<Vec<Shelf>> {
        Ok(self.browse().await?.1)
    }

    /// Root navigation entries plus the shelf list, in one pass: Calibre-web lists
    /// shelf entries in the root feed (`urn:opds:cpl:shelf:<uuid>`); Grimmory keeps
    /// them in a `Shelves` sub-feed.
    pub async fn browse(&self) -> Result<(Vec<Nav>, Vec<Shelf>)> {
        let root = self.root().await?;
        let nav = root.nav();
        let direct = root.shelves();
        if !direct.is_empty() {
            return Ok((nav, direct));
        }
        let target = nav.iter().find(|n| n.title.eq_ignore_ascii_case("shelves"));
        match target {
            Some(n) => {
                let url = Url::parse(&n.href).context("shelves link is not a URL")?;
                Ok((nav, self.feed(&url).await?.shelves_feed()))
            }
            None => Ok((nav, Vec::new())),
        }
    }

    /// Runs a server-side search using the OpenSearch template the root advertises.
    /// Falls back to appending `?query=...` when no template is advertised.
    /// Returns the searched URL (the crumb) with the parsed feed.
    pub async fn search(&self, query: &str) -> Result<(Url, Feed)> {
        let root = self.root().await?;
        let template = self.search_template(&root).await?;
        let url = match template {
            Some(t) if t.contains("{searchTerms}") => {
                let filled = t.replace("{searchTerms}", &formencoded(query));
                resolve(&self.base_url, &filled).with_context(|| format!("search template {t}"))?
            }
            _ => {
                let mut url = self.base_url.clone();
                url.query_pairs_mut().append_pair("query", query);
                url
            }
        };
        Ok((url.clone(), self.feed(&url).await?))
    }

    /// Template URL for server-side search: the `rel="search"` href when it is itself a
    /// template (Calibre-web), otherwise the OpenSearchDescription document that URL
    /// points at (Grimmory's `search.opds`).
    pub async fn search_template(&self, root: &Feed) -> Result<Option<String>> {
        let Some(link) = root.search_link() else {
            return Ok(None);
        };
        if link.href.contains("{searchTerms}") {
            return Ok(Some(link.href.clone()));
        }
        let url = Url::parse(&link.href).context("search link is not a URL")?;
        let body = self.bytes(&url).await?;
        Ok(parse_opensearch_template(&String::from_utf8_lossy(&body)))
    }

    /// Downloads a book file into `dest_dir` and returns the written path.
    pub async fn download(&self, entry: &Entry, dest_dir: &Path) -> Result<PathBuf> {
        let link = entry
            .acquisition()
            .context("entry has no acquisition link")?;
        let url = Url::parse(&link.href).context("acquisition link is not a URL")?;
        let name = entry
            .download_name()
            .unwrap_or_else(|| "book.epub".to_string());
        let path = sanitize_name(&name).map(|n| dest_dir.join(n));
        let path = path.context("download name is empty")?;
        std::fs::create_dir_all(dest_dir)
            .with_context(|| format!("creating {}", dest_dir.display()))?;
        let bytes = self.bytes(&url).await?;
        std::fs::write(&path, bytes).with_context(|| format!("writing {}", path.display()))?;
        Ok(path)
    }

    pub async fn bytes(&self, url: &Url) -> Result<Vec<u8>> {
        let resp = self
            .get(url)
            .send()
            .await
            .with_context(|| format!("GET {url}"))?;
        let status = resp.status();
        self.last.record("GET", url.as_str(), status.as_u16());
        if !status.is_success() {
            bail!("GET {url} returned {status}");
        }
        Ok(resp.bytes().await.context("reading bytes")?.to_vec())
    }
}

/// Keeps only a plain filename, dropping any path components a server might send.
fn sanitize_name(name: &str) -> Option<String> {
    let last = name.rsplit(['/', '\\']).next()?;
    if last.is_empty() || last == "." || last == ".." {
        return None;
    }
    Some(last.to_string())
}

fn formencoded(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOT: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opensearch="http://a9.com/-/spec/opensearch/1.1/">
  <id>urn:opds:root</id>
  <title>OPDS Catalog</title>
  <link rel="self" href="/api/v1/opds" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="start" href="/api/v1/opds" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="urn:opds:nav:shelves" href="/api/v1/opds/shelves" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" href="/api/v1/opds/search?query={searchTerms}" type="application/opensearchdescription+xml"/>
  <entry>
    <title>Shelves</title>
    <link rel="urn:opds:nav:shelves" href="/api/v1/opds/shelves" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  </entry>
  <entry>
    <title>Sci-Fi</title>
    <link rel="urn:opds:cpl:shelf:12345" href="/api/v1/opds/shelf/12345" type="application/atom+xml;profile=opds-catalog;kind=acquisition"/>
  </entry>
</feed>"#;

    const SHELF: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom">
  <id>urn:opds:shelf:12345</id>
  <title>Sci-Fi</title>
  <link rel="self" href="/api/v1/opds/shelf/12345" type="application/atom+xml;profile=opds-catalog;kind=acquisition"/>
  <entry>
    <id>urn:uuid:book-1</id>
    <title>Dune</title>
    <author><name>Frank Herbert</name></author>
    <updated>2024-01-02T00:00:00Z</updated>
    <summary>The desert planet</summary>
    <link rel="http://opds-spec.org/acquisition" href="/api/v1/opds/book/1/download" type="application/epub+zip"/>
  </entry>
</feed>"#;

    #[test]
    fn parses_navigation_links_and_shelves() {
        let feed = parse_feed(ROOT).unwrap();
        assert_eq!(feed.title, "OPDS Catalog");
        assert_eq!(
            feed.search_link().unwrap().href,
            "/api/v1/opds/search?query={searchTerms}"
        );
        let shelves = feed.shelves();
        assert_eq!(shelves.len(), 1);
        assert_eq!(shelves[0].title, "Sci-Fi");
        assert_eq!(shelves[0].href, "/api/v1/opds/shelf/12345");
        assert!(
            feed.nav()
                .iter()
                .any(|n| n.title == "Shelves" && n.href == "/api/v1/opds/shelves")
        );
    }

    /// Grimmory-style root: navigation lives in entries, not feed links.
    const GRIMMORY: &str = r#"<?xml version="1.0" encoding="UTF-8"?>
<feed xmlns="http://www.w3.org/2005/Atom" xmlns:opds="http://opds-spec.org/2010/catalog">
  <id>urn:booklore:root</id>
  <title>Grimmory Catalog</title>
  <updated>2024-01-01T00:00:00Z</updated>
  <link rel="self" href="/api/v1/opds" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  <link rel="search" type="application/opensearchdescription+xml" title="Search" href="/api/v1/opds/search.opds"/>
  <entry>
    <title>All Books</title>
    <id>urn:booklore:catalog:all</id>
    <link rel="subsection" href="/api/v1/opds/catalog?page=1&amp;size=50" type="application/atom+xml;profile=opds-catalog;kind=acquisition"/>
    <content type="text">Browse all available books</content>
  </entry>
  <entry>
    <title>Shelves</title>
    <id>urn:booklore:navigation:shelves</id>
    <link rel="subsection" href="/api/v1/opds/shelves" type="application/atom+xml;profile=opds-catalog;kind=navigation"/>
  </entry>
</feed>"#;

    #[test]
    fn entry_subsection_links_become_navigation() {
        let feed = parse_feed(GRIMMORY).unwrap();
        let nav: Vec<(String, String)> =
            feed.nav().into_iter().map(|n| (n.title, n.href)).collect();
        assert_eq!(
            nav,
            [
                (
                    "All Books".to_string(),
                    "/api/v1/opds/catalog?page=1&size=50".to_string()
                ),
                ("Shelves".to_string(), "/api/v1/opds/shelves".to_string())
            ]
        );
        assert_eq!(
            feed.shelves().len(),
            0,
            "root entries are navigation, not shelves"
        );
        assert_eq!(feed.entries[0].summary, "Browse all available books");
    }

    #[test]
    fn opensearch_document_template_is_parsed() {
        let doc = r#"<?xml version="1.0" encoding="UTF-8"?>
<OpenSearchDescription xmlns="http://a9.com/-/spec/opensearch/1.1/">
  <ShortName>Grimmory</ShortName>
  <Url type="application/atom+xml;profile=opds-catalog;kind=acquisition"
       template="/api/v1/opds/catalog?q={searchTerms}&amp;page=1&amp;size=50"/>
</OpenSearchDescription>"#;
        assert_eq!(
            parse_opensearch_template(doc),
            Some("/api/v1/opds/catalog?q={searchTerms}&page=1&size=50".to_string())
        );
        assert_eq!(parse_opensearch_template("<OpenSearchDescription/>"), None);
    }

    #[test]
    fn parses_entry_fields_and_acquisition() {
        let feed = parse_feed(SHELF).unwrap();
        let entry = &feed.entries[0];
        assert_eq!(entry.title, "Dune");
        assert_eq!(entry.author, "Frank Herbert");
        assert_eq!(entry.summary, "The desert planet");
        let link = entry.acquisition().unwrap();
        assert_eq!(link.mime, "application/epub+zip");
        assert_eq!(entry.download_name().unwrap(), "Dune.epub");
    }

    #[test]
    fn resolves_relative_links_against_feed_url() {
        let base = Url::parse("http://opds.local:6060/api/v1/opds/shelf/12345").unwrap();
        let u = resolve(&base, "/api/v1/opds/book/1/download").unwrap();
        assert_eq!(
            u.as_str(),
            "http://opds.local:6060/api/v1/opds/book/1/download"
        );
    }

    #[test]
    fn escaped_text_is_decoded() {
        let xml = r#"<feed><title>Tom &amp; Jerry</title></feed>"#;
        let feed = parse_feed(xml).unwrap();
        assert_eq!(feed.title, "Tom & Jerry");
    }

    #[test]
    fn acquisition_by_mime_without_rel() {
        let xml = r#"<feed><entry><title>B</title><link href="/f.epub" type="application/epub+zip"/></entry></feed>"#;
        let feed = parse_feed(xml).unwrap();
        assert!(feed.entries[0].acquisition().is_some());
    }

    #[test]
    fn sanitize_name_drops_paths() {
        assert_eq!(
            sanitize_name("../../etc/passwd"),
            Some("passwd".to_string())
        );
        assert_eq!(sanitize_name("a\\b.epub"), Some("b.epub".to_string()));
        assert_eq!(sanitize_name(".."), None);
    }

    #[test]
    fn query_is_percent_encoded() {
        assert_eq!(formencoded("a b&c"), "a+b%26c");
        assert_eq!(formencoded("Dune"), "Dune");
    }
}
