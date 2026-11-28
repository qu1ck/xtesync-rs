//! End-to-end GUI event flow: App + worker against the mock OPDS server and the
//! mock Crosspoint device, driven by the same drain-the-channel loop the UI uses.

use std::net::SocketAddr;
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::mpsc;

use xtesync::app::{App, Cmd, Ev, worker};
use xtesync::config::{Config, ServerConfig};
use xtesync::mock::{MockOpdsConfig, start_mock_device, start_mock_opds};
use xtesync::opds::{Entry, Link};

/// Starts both mocks. Discovery targets are a dead loopback port, so the worker resolves
/// `manual_host` (the mock's ephemeral HTTP address); discovery precedence and the HTTP
/// port are covered in `tests/discovery.rs` and
/// `discovered_device_lists_files_on_the_http_port`.
async fn fixtures() -> (Config, Vec<SocketAddr>, TempDir) {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("Books")).expect("Books");
    std::fs::write(tmp.path().join("Books/Existing.epub"), b"PKexisting").expect("Existing");
    let staging = tmp.path().join("staging");
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(staging.join("Staged.epub"), b"PKstaged").expect("Staged.epub");
    let dev = start_mock_device(
        tmp.path().to_path_buf(),
        "mockx4",
        false,
        xtesync::mock::mock_bind(),
        xtesync::mock::mock_bind(),
        81,
    )
    .await
    .expect("mock device");
    let srv = start_mock_opds(MockOpdsConfig {
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
        root_path: "/api/v1/opds".to_string(),
    })
    .await
    .expect("mock opds");

    let mut cfg = Config::default();
    cfg.device.manual_host = dev.http_addr.to_string();
    cfg.servers = vec![ServerConfig {
        name: "Mock".to_string(),
        base_url: format!("http://{}/api/v1/opds", srv.addr),
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
    }];
    cfg.paths.staging_dir = tmp.path().join("staging").to_string_lossy().to_string();
    (cfg, vec![SocketAddr::from(([127, 0, 0, 1], 59999))], tmp)
}

#[tokio::test]
async fn gui_loads_the_catalog_and_the_device_folder() {
    let (cfg, targets, _tmp) = fixtures().await;
    let (tx_cmd, rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, rx_ev) = mpsc::channel(32);
    tokio::spawn(worker(cfg.clone(), targets, rx_cmd, tx_ev, tx_cmd.clone()));
    let mut app = App::new(tx_cmd, rx_ev, cfg);

    drain(&mut app, 20).await;

    assert_eq!(
        app.shelves.len(),
        3,
        "shelves from the mock catalog: {}",
        app.status_line
    );
    assert!(
        app.device_status.is_some(),
        "device status: {}",
        app.status_line
    );
    let names = names_in(&app, "/");
    // The device root folder shows the protected `Books` directory, plus the fixture's
    // staging dir, which lives inside the mock device's root.
    assert_eq!(
        names,
        ["Books", "staging"],
        "listing of the root folder: {}",
        app.status_line
    );

    // App::new scans the staging dir, so the staging panel lists what is on disk
    // with no click; the scan arrives as `Ev::Staged` with no message.
    let staged: Vec<String> = app.staged.iter().map(|f| f.name.clone()).collect();
    assert_eq!(staged, ["Staged.epub"], "the startup scan: {staged:?}");

    // A shelf click drives the same worker path as the UI.
    app.send(Cmd::OpenFeed {
        url: app.shelves[0].href.clone(),
        title: app.shelves[0].title.clone(),
    });
    drain(&mut app, 10).await;
    let titles: Vec<String> = app.books.iter().map(|b| b.title.clone()).collect();
    assert_eq!(
        titles,
        ["Dune", "Neuromancer", "Foundation"],
        "shelf books: {}",
        app.status_line
    );
    assert_eq!(app.feed_title, "Sci-Fi");

    // The staging panel's chevrons drive the same worker path as the UI: the first
    // downloads the ticked book into staging, the second uploads the ticked staged file.
    app.device_path = "/Books".to_string();
    app.selected_books = vec![0];
    app.send(Cmd::DownloadSelected(vec![0]));
    drain(&mut app, 10).await;
    assert!(
        app.status_line.starts_with("downloaded 1 books to staging"),
        "download: {}",
        app.status_line
    );
    assert_eq!(
        app.staged[0].name, "Dune.epub",
        "the download staged the book"
    );
    app.selected_staged = vec![0];
    app.send(Cmd::UploadStaged(vec![0], app.device_path.clone()));
    drain(&mut app, 15).await;
    assert!(
        app.status_line
            .starts_with("uploaded 1 books to /Books: Dune.epub"),
        "upload: {}",
        app.status_line
    );

    // Uploading leaves the staged file on disk; `Clear` is what deletes it.
    app.send(Cmd::ClearStaging);
    drain(&mut app, 10).await;
    assert!(app.staged.is_empty(), "Clear emptied the staging list");
    assert!(
        !_tmp.path().join("staging/Dune.epub").is_file(),
        "Clear deleted the staged file from disk"
    );

    // No extra DeviceList: the upload event carries the refetched destination listing.
    let names = names_in(&app, "/Books");
    assert_eq!(
        app.device_path, "/Books",
        "the tree folder stays the upload destination"
    );
    assert!(
        names.contains(&"Dune.epub".to_string()),
        "the upload refetched /Books: {names:?}"
    );

    // The device pane's delete button, which refetches the parent listing.
    app.selected_file = Some("/Books/Dune.epub".to_string());
    app.send(Cmd::DeviceDelete("/Books/Dune.epub".to_string()));
    drain(&mut app, 10).await;
    let names = names_in(&app, "/Books");
    assert!(
        !names.contains(&"Dune.epub".to_string()),
        "listing after delete: {names:?}"
    );

    // The New folder prompt's Create: mkdir under the selected folder, then the
    // parent listing refetches and the tree shows the new directory.
    app.send(Cmd::DeviceMkdir("/Books".to_string(), "Series".to_string()));
    drain(&mut app, 10).await;
    let names = names_in(&app, "/Books");
    assert!(
        names.contains(&"Series".to_string()),
        "listing after mkdir: {names:?}"
    );
    assert!(
        _tmp.path().join("Books/Series").is_dir(),
        "the device got the new folder"
    );
    assert_eq!(
        app.pending, 0,
        "every command got its event: {}",
        app.status_line
    );
}

#[tokio::test]
async fn discovered_mock_lists_files_on_the_http_port_it_reports() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("Books")).expect("Books");
    std::fs::write(tmp.path().join("Books/Existing.epub"), b"PKexisting").expect("Existing");
    let dev = start_mock_device(
        tmp.path().to_path_buf(),
        "mockx4",
        false,
        xtesync::mock::mock_bind(),
        xtesync::mock::mock_bind(),
        8135,
    )
    .await
    .expect("mock device");
    // Discovery finds the mock and manual_host stays empty, so the base must be the reply
    // IP plus the HTTP port the mock reports after the mockdevice marker. The websocket
    // port (8135) is not the mock's HTTP port, so the status and listing only succeed if
    // the reported port is used and the websocket port is not.
    // The worker needs a usable OPDS config; the device side stays discovery-only.
    let srv = start_mock_opds(MockOpdsConfig {
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
        root_path: "/api/v1/opds".to_string(),
    })
    .await
    .expect("mock opds");
    let cfg = Config {
        servers: vec![ServerConfig {
            name: "Mock".to_string(),
            base_url: format!("http://{}/api/v1/opds", srv.addr),
            username: "mockuser".to_string(),
            password: "mockpass".to_string(),
        }],
        ..Default::default()
    };
    let targets = vec![SocketAddr::from(([127, 0, 0, 1], dev.udp_addr.port()))];
    let (tx_cmd, rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, rx_ev) = mpsc::channel(32);
    tokio::spawn(worker(cfg.clone(), targets, rx_cmd, tx_ev, tx_cmd.clone()));
    let mut app = App::new(tx_cmd, rx_ev, cfg);
    drain(&mut app, 20).await;
    assert!(
        app.device_status.is_some(),
        "device status via the mock's reported HTTP port: {}",
        app.status_line
    );
    let names = names_in(&app, "/");
    assert_eq!(
        names,
        ["Books"],
        "root listing via the mock's reported HTTP port: {}",
        app.status_line
    );
}

/// Names in one cached folder listing of the device tree.
fn names_in(app: &App, dir: &str) -> Vec<String> {
    app.device_tree
        .get(dir)
        .map(|files| files.iter().map(|f| f.name.clone()).collect())
        .unwrap_or_default()
}
/// One frame per `frames` calls: drain the event channel the way the UI does.
async fn drain(app: &mut App, frames: usize) {
    for _ in 0..frames {
        app.drain_events();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

/// A book whose thumbnail link points at the mock server. The mock serves ids 1..=3,
/// 404s id 4 (a book with no cover), and 404s every id past the catalog.
fn cover_book(base: &str, id: u32) -> Entry {
    Entry {
        id: format!("urn:booklore:book:{id}"),
        title: format!("Book {id}"),
        author: "Author".to_string(),
        updated: "2024-01-01T00:00:00Z".to_string(),
        summary: format!("Book {id} summary"),
        links: vec![Link {
            rel: "http://opds-spec.org/image/thumbnail".to_string(),
            href: format!("{base}/{id}/cover"),
            mime: "image/jpeg".to_string(),
            title: String::new(),
            templated: false,
        }],
        num_entries: None,
    }
}

#[tokio::test]
async fn a_full_page_of_books_fetches_every_advertised_cover() {
    let (cfg, targets, _tmp) = fixtures().await;
    let base = cfg.servers[0].base_url.clone();
    let (tx_cmd, rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, rx_ev) = mpsc::channel(32);
    tokio::spawn(worker(cfg.clone(), targets, rx_cmd, tx_ev, tx_cmd.clone()));
    let mut app = App::new(tx_cmd, rx_ev, cfg);
    drain(&mut app, 20).await;

    // A page of 50 books, each advertising a cover on the mock server.
    let books: Vec<Entry> = (1..=50).map(|id| cover_book(&base, id)).collect();
    app.apply_event(Ev::Feed {
        title: "All books".to_string(),
        url: "http://opds.local/catalog?page=1&size=50".to_string(),
        books,
        next: None,
        prev: None,
        total: Some(50),
        per_page: Some(50),
    });
    drain(&mut app, 40).await;

    // Every advertised cover is answered: decoded into the cache, or marked failed.
    // The rows at the end of the page are the ones a bounded command queue dropped,
    // which left them with neither answer nor cover.
    let mut cached: Vec<u32> = Vec::new();
    for id in 1..=50u32 {
        let url = format!("{base}/{id}/cover");
        let answered = app.covers.contains(&url) || app.covers.is_failed(&url);
        assert!(answered, "cover for book {id} was never fetched: {url}");
        if app.covers.contains(&url) {
            cached.push(id);
        }
    }
    assert_eq!(
        cached,
        [1, 2, 3],
        "the mock answers covers for ids 1..=3, 404s the rest"
    );
    assert_eq!(app.pending, 0, "every cover request got its answer");
}
