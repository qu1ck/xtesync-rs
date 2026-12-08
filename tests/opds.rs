//! OPDS browsing, shelves, search, acquisition download against the mock server.

use tempfile::TempDir;
use url::Url;

use xtesync::config::ServerConfig;
use xtesync::mock::{MockOpdsConfig, start_mock_opds};

async fn mock_server(user: &str, pass: &str) -> (MockOpdsConfig, ServerConfig) {
    let cfg = MockOpdsConfig {
        username: user.to_string(),
        password: pass.to_string(),
        root_path: "/api/v1/opds".to_string(),
    };
    let srv = start_mock_opds(cfg.clone()).await.expect("mock opds");
    let client_cfg = ServerConfig {
        name: "Mock".to_string(),
        base_url: format!("http://{}/api/v1/opds", srv.addr),
        username: user.to_string(),
        password: pass.to_string(),
    };
    (cfg, client_cfg)
}

#[tokio::test]
async fn root_offers_navigation_and_a_search_template() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let root = client.root().await.expect("root feed");
    assert_eq!(root.title, "Grimmory Catalog");
    let nav = root.nav();
    let titles: Vec<&str> = nav.iter().map(|n| n.title.as_str()).collect();
    assert_eq!(
        titles,
        ["All Books", "Recently Added", "Libraries", "Shelves"],
        "navigation comes from root entries: {root:?}"
    );
    assert!(
        nav.iter().all(|n| n.href.starts_with("http://")),
        "nav hrefs resolved to absolute: {root:?}"
    );
    // The root advertises a search document, not a template, so the template comes
    // from the OpenSearchDescription at `search.opds`.
    let template = client
        .search_template(&root)
        .await
        .expect("search template")
        .expect("root advertises a search link");
    assert!(
        template.contains("{searchTerms}") && template.contains("/catalog?q="),
        "template from search.opds: {template}"
    );
    assert!(
        root.links.iter().all(|l| l.href.starts_with("http://")),
        "links resolved to absolute"
    );
}

#[tokio::test]
async fn shelves_are_listed_and_a_shelf_feed_lists_books() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let shelves = client.shelves().await.expect("shelves");
    let titles: Vec<&str> = shelves.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(titles, ["Sci-Fi", "Cyberpunk", "Fantasy"]);

    let url = Url::parse(&shelves[0].href).expect("shelf url");
    let shelf = client.feed(&url).await.expect("shelf feed");
    assert_eq!(shelf.entries.len(), 3, "three Sci-Fi books");
    assert!(
        shelf.entries.iter().all(|e| e.acquisition().is_some()),
        "every entry is acquirable"
    );
    assert_eq!(
        shelf.entries[0].summary,
        "&lt;p&gt;A &lt;b&gt;desert&lt;/b&gt; planet with &lt;em&gt;dunes&lt;/em&gt; and &lt;i&gt;spice&lt;/i&gt;.&lt;/p&gt;",
        "the XML-escaped HTML Calibre stores is captured verbatim for the renderer: {shelf:?}"
    );
}

#[tokio::test]
async fn catalog_pagination_reports_next_page() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let url = Url::parse(&format!("{}/catalog?shelfId=1&size=2", client_cfg.base_url))
        .expect("catalog url");
    let feed = client.feed(&url).await.expect("first page");
    assert_eq!(feed.entries.len(), 2, "one page of two books");
    let next = feed
        .links
        .iter()
        .find(|l| l.rel == "next")
        .expect("next link");
    assert!(
        next.href.contains("page=2") && next.href.contains("shelfId=1"),
        "next page link: {next:?}"
    );
    let next_url = Url::parse(&next.href).expect("next url");
    let page2 = client.feed(&next_url).await.expect("page 2");
    assert_eq!(page2.entries.len(), 1, "last page has the third book");
    assert!(
        !page2.links.iter().any(|l| l.rel == "next"),
        "no next page at the end"
    );
}

#[tokio::test]
async fn search_matches_title_and_author() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let by_title = client.search("dune").await.expect("search dune").1;
    assert_eq!(by_title.entries.len(), 1);
    assert_eq!(by_title.entries[0].title, "Dune");

    let by_author = client.search("gibson").await.expect("search gibson").1;
    assert_eq!(by_author.entries.len(), 1);
    assert_eq!(by_author.entries[0].title, "Neuromancer");

    let none = client.search("nonexistent").await.expect("search empty").1;
    assert!(none.entries.is_empty());
}

#[tokio::test]
async fn search_queries_with_spaces_and_ampersands_survive_the_template() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let by_author = client
        .search("frank herbert")
        .await
        .expect("search frank herbert")
        .1;
    assert_eq!(
        by_author.entries.len(),
        1,
        "the '+' encoding round-trips: {by_author:?}"
    );
    assert_eq!(by_author.entries[0].title, "Dune");
    let punct = client
        .search("dune & co")
        .await
        .expect("search dune & co")
        .1;
    assert!(
        punct.entries.is_empty(),
        "%26 must not break the query: {punct:?}"
    );
}

#[tokio::test]
async fn acquisition_download_writes_an_epub_file() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let books_url = Url::parse(&format!("{}/catalog?page=1&size=50", client_cfg.base_url))
        .expect("catalog url");
    let books = client.feed(&books_url).await.expect("catalog feed");
    let entry = books
        .entries
        .iter()
        .find(|e| e.title == "Dune")
        .expect("Dune entry");
    let tmp = TempDir::new().expect("tempdir");
    let path = client.download(entry, tmp.path()).await.expect("download");
    assert_eq!(path.file_name().unwrap().to_string_lossy(), "Dune.epub");
    let bytes = std::fs::read(&path).expect("read");
    assert!(bytes.starts_with(b"PK"), "epub is a zip archive");
    let text = String::from_utf8_lossy(&bytes).to_string();
    assert!(text.contains("mimetype"), "zip contains mimetype entry");
    assert!(bytes.len() > 200, "non-trivial size, got {}", bytes.len());
}

#[tokio::test]
async fn same_named_books_do_not_overwrite_each_other() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let books_url = Url::parse(&format!("{}/catalog?page=1&size=50", client_cfg.base_url))
        .expect("catalog url");
    let books = client.feed(&books_url).await.expect("catalog feed");
    let dune = books
        .entries
        .iter()
        .find(|e| e.title == "Dune")
        .expect("Dune entry")
        .clone();
    let tmp = TempDir::new().expect("tempdir");

    let first = client.download(&dune, tmp.path()).await.expect("download");
    assert_eq!(first.file_name().unwrap().to_string_lossy(), "Dune.epub");

    // The same entry again replaces its own file instead of stacking a suffix.
    let again = client
        .download(&dune, tmp.path())
        .await
        .expect("re-download");
    assert_eq!(again.file_name().unwrap().to_string_lossy(), "Dune.epub");

    // Another entry with the same title: the authors tell them apart.
    let mut other_author = dune.clone();
    other_author.id = "urn:booklore:book:99".to_string();
    other_author.author = "Brian Herbert".to_string();
    let brian = client
        .download(&other_author, tmp.path())
        .await
        .expect("download");
    assert_eq!(
        brian.file_name().unwrap().to_string_lossy(),
        "Dune - Brian Herbert.epub"
    );

    // Another entry, same title and author: the number suffix separates them.
    let mut same_author = dune.clone();
    same_author.id = "urn:booklore:book:98".to_string();
    let numbered = client
        .download(&same_author, tmp.path())
        .await
        .expect("download");
    assert_eq!(
        numbered.file_name().unwrap().to_string_lossy(),
        "Dune (2).epub"
    );

    let staged: Vec<String> = std::fs::read_dir(tmp.path())
        .expect("read staging")
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n != ".downloads.json")
        .collect();
    assert_eq!(staged.len(), 3, "three distinct files coexist: {staged:?}");
    for name in ["Dune.epub", "Dune - Brian Herbert.epub", "Dune (2).epub"] {
        assert!(
            staged.contains(&name.to_string()),
            "{name} missing: {staged:?}"
        );
    }
    assert!(
        tmp.path().join(".downloads.json").is_file(),
        "the manifest records the downloads"
    );
}

#[tokio::test]
async fn wrong_password_is_a_login_error() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let bad = ServerConfig {
        name: "Bad".to_string(),
        base_url: client_cfg.base_url,
        username: "mockuser".to_string(),
        password: "wrong".to_string(),
    };
    let client = xtesync::opds::OpdsClient::new(&bad).expect("client");
    let err = client.root().await.expect_err("401 must be an error");
    assert!(err.to_string().contains("401"), "{err}");
}

#[tokio::test]
async fn feed_paging_is_parsed_and_followed() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let base = client_cfg.base_url.clone();

    let page1 = client
        .feed(&Url::parse(&format!("{base}/catalog?page=1&size=2")).expect("url"))
        .await
        .expect("page 1");
    assert_eq!(page1.per_page, Some(2), "itemsPerPage parsed: {page1:?}");
    assert_eq!(page1.total, Some(4), "totalResults parsed: {page1:?}");
    assert_eq!(page1.entries.len(), 2);
    assert_eq!(
        page1.page_link("next").map(|l| l.href.clone()),
        Some(format!("{base}/catalog?page=2&size=2")),
        "next link: {page1:?}"
    );
    assert_eq!(page1.page_link("prev"), None, "page 1 has no prev");

    let next = Url::parse(&page1.page_link("next").expect("next").href).expect("next url");
    let page2 = client.feed(&next).await.expect("page 2");
    assert_eq!(page2.entries.len(), 2);
    assert_eq!(
        page2.page_link("prev").map(|l| l.href.clone()),
        Some(format!("{base}/catalog?page=1&size=2")),
        "prev link: {page2:?}"
    );
    assert_eq!(page2.page_link("next"), None, "last page has no next");
}

#[tokio::test]
async fn cover_link_resolves_to_a_scaled_thumbnail() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let books_url = Url::parse(&format!("{}/catalog?page=1&size=50", client_cfg.base_url))
        .expect("catalog url");
    let books = client.feed(&books_url).await.expect("catalog feed");
    let dune = books
        .entries
        .iter()
        .find(|e| e.title == "Dune")
        .expect("Dune entry");
    let cover = dune.cover_url().expect("Dune advertises a cover link");
    assert!(
        cover.contains("/1/cover"),
        "the thumbnail link points at book 1"
    );
    let url = Url::parse(&cover).expect("cover url");
    let bytes = client.bytes(&url).await.expect("cover bytes");
    assert!(bytes.starts_with(&[0xFF, 0xD8]), "the cover is JPEG");
    let size = xtesync::config::Config::default().cover_size();
    let image = xtesync::covers::thumbnail(&bytes, size).expect("thumbnail");
    assert_eq!(
        image.size,
        [179, 250],
        "the 250x350 cover scales into the default 250px slot"
    );
}

#[tokio::test]
async fn book_without_a_cover_advertises_no_link() {
    let (_cfg, client_cfg) = mock_server("mockuser", "mockpass").await;
    let client = xtesync::opds::OpdsClient::new(&client_cfg).expect("client");
    let books_url = Url::parse(&format!("{}/catalog?page=1&size=50", client_cfg.base_url))
        .expect("catalog url");
    let books = client.feed(&books_url).await.expect("catalog feed");
    let hobbit = books
        .entries
        .iter()
        .find(|e| e.title == "The Hobbit")
        .expect("The Hobbit entry");
    assert!(
        hobbit.cover_url().is_none(),
        "no thumbnail link in the feed"
    );
    assert!(
        hobbit.acquisition().is_some(),
        "the book is still downloadable"
    );
}

/// The public OpenLibrary OPDS root (no credentials): navigation must load from
/// its OPDS 2.0 JSON document. Network test, run once with `cargo test -- --ignored`.
#[tokio::test]
#[ignore]
async fn openlibrary_root_loads_navigation() {
    let cfg = ServerConfig {
        name: "OpenLibrary".to_string(),
        base_url: "https://openlibrary.org/opds/".to_string(),
        username: String::new(),
        password: String::new(),
    };
    let client = xtesync::opds::OpdsClient::new(&cfg).expect("client");
    let (nav, shelves) = client.browse().await.expect("root navigation");
    // The shelf link and section groups survive feed rotation; the section
    // titles rotate with popularity, so assert the stable invariants only.
    assert!(nav.len() >= 3, "nav = {nav:?}");
    assert!(
        nav.iter().any(|n| n.title == "Shelf"),
        "no shelf link in {nav:?}"
    );
    assert!(
        nav.iter()
            .all(|n| url::Url::parse(&n.href).is_ok() && !n.href.contains('{')),
        "every nav entry is a fetchable URL: {nav:?}"
    );
    let _ = shelves;
    // The shelf scenario: opening a section feed loads its books and page size.
    let section = nav
        .iter()
        .find(|n| n.href.contains("search?"))
        .expect("a section link");
    let url = Url::parse(&section.href).expect("section url");
    let sub = client.feed(&url).await.expect("section feed");
    assert!(!sub.entries.is_empty(), "the section feed must load books");
    assert_eq!(sub.per_page, Some(25), "the feed advertises its page size");
    assert!(
        sub.entries.iter().any(|e| e.cover_url().is_some()),
        "the section books must expose their covers"
    );
}
