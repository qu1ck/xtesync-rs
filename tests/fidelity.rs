//! Fidelity check: the mock OPDS server must answer in the same shape as the real
//! Grimmory server at `http://r710:6060/api/v1/opds`. Read-only GETs, credentials from
//! the config file. Run once and record the report:
//!
//! ```text
//! cargo test -- --ignored --nocapture > fixtures/fidelity-report.txt
//! ```

use url::Url;

use xtesync::config::{Config, ServerConfig};
use xtesync::mock::{MockOpdsConfig, start_mock_opds};
use xtesync::opds::{Entry, Link, OpdsClient};

/// One structural aspect, compared between the two servers.
struct Report {
    lines: Vec<String>,
    diffs: Vec<String>,
}

impl Report {
    /// Records one aspect line; `ok` false marks a structural diff.
    fn check(&mut self, aspect: &str, real: String, mock: String, ok: bool) {
        self.lines
            .push(format!("{aspect}: real={real} mock={mock}"));
        if !ok {
            self.diffs
                .push(format!("{aspect}: real={real} mock={mock}"));
        }
    }
}

fn link_rels(links: &[Link], mimes: &str) -> String {
    links
        .iter()
        .filter(|l| l.mime.contains(mimes))
        .map(|l| l.rel.as_str())
        .collect::<Vec<_>>()
        .join(",")
}

fn entry_shape(entries: &[Entry]) -> String {
    let mut out: Vec<String> = entries
        .iter()
        .take(3)
        .map(|e| {
            let acq = e.acquisition();
            format!(
                "title={} author={} updated={} acq={} mime={}",
                !e.title.is_empty(),
                !e.author.is_empty(),
                !e.updated.is_empty(),
                acq.map(|l| l.rel.as_str()).unwrap_or("-"),
                acq.map(|l| l.mime.as_str()).unwrap_or("-")
            )
        })
        .collect();
    out.push(format!("n={}", entries.len()));
    out.join(" ")
}

async fn clients() -> (OpdsClient, OpdsClient) {
    let cfg = Config::load().expect("config file with a configured server");
    let real =
        OpdsClient::new(cfg.servers.first().expect("the first server")).expect("real client");
    let srv = start_mock_opds(MockOpdsConfig {
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
        root_path: "/api/v1/opds".to_string(),
    })
    .await
    .expect("mock opds");
    let mock = OpdsClient::new(&ServerConfig {
        name: "Mock".to_string(),
        base_url: format!("http://{}/api/v1/opds", srv.addr),
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
    })
    .expect("mock client");
    (real, mock)
}

#[tokio::test]
#[ignore = "read-only probes against the real OPDS server; needs credentials in the config file"]
async fn mock_catalog_matches_the_real_server() {
    let (real, mock) = clients().await;
    let mut rep = Report {
        lines: Vec::new(),
        diffs: Vec::new(),
    };

    // Root feed: navigation lives in entries, and the root advertises self/start/search.
    let real_root = real.root().await.expect("real root");
    let mock_root = mock.root().await.expect("mock root");
    rep.check(
        "root.links(atom)",
        link_rels(&real_root.links, "application/atom+xml"),
        link_rels(&mock_root.links, "application/atom+xml"),
        link_rels(&real_root.links, "application/atom+xml")
            == link_rels(&mock_root.links, "application/atom+xml"),
    );
    rep.check(
        "root.searchLink(opensearch)",
        real_root
            .search_link()
            .map(|l| l.mime.clone())
            .unwrap_or_default(),
        mock_root
            .search_link()
            .map(|l| l.mime.clone())
            .unwrap_or_default(),
        real_root.search_link().is_some() && mock_root.search_link().is_some(),
    );
    let real_nav_titles: Vec<String> = real_root.nav().iter().map(|n| n.title.clone()).collect();
    let mock_nav_titles: Vec<String> = mock_root.nav().iter().map(|n| n.title.clone()).collect();
    rep.check(
        "root.nav.titles",
        real_nav_titles.join(","),
        mock_nav_titles.join(","),
        real_nav_titles.contains(&"Shelves".to_string())
            && mock_nav_titles.contains(&"Shelves".to_string())
            && real_nav_titles.contains(&"All Books".to_string())
            && mock_nav_titles.contains(&"All Books".to_string()),
    );

    // Shelves: a Shelves nav entry whose feed lists shelves as entries.
    let shelves_feed = |root: &xtesync::opds::Feed| {
        let nav = root
            .nav()
            .into_iter()
            .find(|n| n.title == "Shelves")
            .expect("Shelves nav entry");
        Url::parse(&nav.href).expect("shelves url")
    };
    let real_shelves = real
        .feed(&shelves_feed(&real_root))
        .await
        .expect("real shelves feed");
    let mock_shelves = mock
        .feed(&shelves_feed(&mock_root))
        .await
        .expect("mock shelves feed");
    rep.check(
        "shelves.entryShape",
        entry_shape(&real_shelves.entries),
        entry_shape(&mock_shelves.entries),
        real_shelves.entries.iter().all(|e| {
            e.title.as_str().starts_with("title=true")
                || e.links.iter().any(|l| l.rel == "subsection")
        }) && mock_shelves
            .entries
            .iter()
            .all(|e| e.links.iter().any(|l| l.rel == "subsection"))
            && !real_shelves.entries.is_empty()
            && !mock_shelves.entries.is_empty(),
    );

    // Catalog: acquisition links, OpenSearch paging, first/last links.
    let catalog_url = |root: &xtesync::opds::Feed, size: usize| {
        let nav = root
            .nav()
            .into_iter()
            .find(|n| n.title == "All Books")
            .expect("All Books nav entry");
        let mut url = Url::parse(&nav.href).expect("catalog url");
        if size > 0 {
            url.set_query(Some(&format!("page=1&size={size}")));
        }
        url
    };
    // Real page 1 of thousands has a `next` link; the mock catalog has few books, so
    // request a page size that forces a second page and exercise the same shape.
    let real_cat = real
        .feed(&catalog_url(&real_root, 0))
        .await
        .expect("real catalog feed");
    let mock_cat = mock
        .feed(&catalog_url(&mock_root, 2))
        .await
        .expect("mock catalog feed");
    let paging = |feed: &xtesync::opds::Feed| {
        let rels: Vec<&str> = feed.links.iter().map(|l| l.rel.as_str()).collect();
        rels.iter()
            .filter(|r| matches!(**r, "first" | "next" | "last" | "start"))
            .copied()
            .collect::<Vec<_>>()
            .join(",")
    };
    rep.check(
        "catalog.acq",
        entry_shape(&real_cat.entries),
        entry_shape(&mock_cat.entries),
        real_cat.entries.iter().all(|e| {
            e.acquisition()
                .map(|l| {
                    l.rel == "http://opds-spec.org/acquisition" && l.mime == "application/epub+zip"
                })
                .unwrap_or(false)
        }) && mock_cat.entries.iter().all(|e| {
            e.acquisition()
                .map(|l| {
                    l.rel == "http://opds-spec.org/acquisition" && l.mime == "application/epub+zip"
                })
                .unwrap_or(false)
        }),
    );
    rep.check(
        "catalog.paging",
        paging(&real_cat),
        paging(&mock_cat),
        paging(&real_cat) == paging(&mock_cat),
    );

    // Search: the OpenSearch document template, then a real query.
    let real_tpl = real
        .search_template(&real_root)
        .await
        .expect("real template")
        .expect("real root advertises search");
    let mock_tpl = mock
        .search_template(&mock_root)
        .await
        .expect("mock template")
        .expect("mock root advertises search");
    let norm = |t: &String| t.replace("{searchTerms}", "");
    rep.check(
        "search.template",
        norm(&real_tpl),
        norm(&mock_tpl),
        real_tpl.contains("{searchTerms}") && mock_tpl.contains("{searchTerms}"),
    );
    let real_hits = real.search("dune").await.expect("real search").1;
    let mock_hits = mock.search("dune").await.expect("mock search").1;
    rep.check(
        "search.entries",
        entry_shape(&real_hits.entries),
        entry_shape(&mock_hits.entries),
        !real_hits.entries.is_empty()
            && !mock_hits.entries.is_empty()
            && real_hits.entries.iter().all(|e| e.acquisition().is_some())
            && mock_hits.entries.iter().all(|e| e.acquisition().is_some()),
    );

    // Download: an epub zip from the acquisition link.
    let real_book = real_hits.entries[0].clone();
    let mock_book = mock_hits.entries[0].clone();
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let real_path = real
        .download(&real_book, tmp.path())
        .await
        .expect("real download");
    let mock_path = mock
        .download(&mock_book, tmp.path())
        .await
        .expect("mock download");
    let real_bytes = std::fs::read(&real_path).expect("read real");
    let mock_bytes = std::fs::read(&mock_path).expect("read mock");
    rep.check(
        "download.zip",
        format!("{} {}", real_bytes.starts_with(b"PK"), real_bytes.len()),
        format!("{} {}", mock_bytes.starts_with(b"PK"), mock_bytes.len()),
        real_bytes.starts_with(b"PK") && mock_bytes.starts_with(b"PK"),
    );

    for line in &rep.lines {
        println!("{line}");
    }
    assert_eq!(
        rep.diffs,
        Vec::<String>::new(),
        "structural diffs: {:#?}",
        rep.diffs
    );
}
