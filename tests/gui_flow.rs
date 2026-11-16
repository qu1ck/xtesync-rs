//! End-to-end GUI event flow: App + worker against the mock OPDS server and the
//! mock Crosspoint device, driven by the same drain-the-channel loop the UI uses.

use std::net::SocketAddr;
use std::time::Duration;

use tempfile::TempDir;
use tokio::sync::mpsc;

use xtesync::app::{App, Cmd, worker};
use xtesync::config::Config;
use xtesync::mock::{MockOpdsConfig, start_mock_device, start_mock_opds};

/// Starts both mocks. Discovery targets are a dead loopback port, so the worker resolves
/// `manual_host` (the mock's ephemeral HTTP address); discovery precedence is covered in
/// `tests/discovery.rs`.
async fn fixtures() -> (Config, Vec<SocketAddr>, TempDir) {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("Books")).expect("Books");
    std::fs::write(tmp.path().join("Books/Existing.epub"), b"PKexisting").expect("Existing");
    let dev = start_mock_device(
        tmp.path().to_path_buf(),
        "mockx4",
        false,
        xtesync::mock::mock_bind(),
        xtesync::mock::mock_bind(),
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
    cfg.opds.base_url = format!("http://{}/api/v1/opds", srv.addr);
    cfg.opds.username = "mockuser".to_string();
    cfg.opds.password = "mockpass".to_string();
    cfg.paths.staging_dir = tmp.path().join("staging").to_string_lossy().to_string();
    (cfg, vec![SocketAddr::from(([127, 0, 0, 1], 59999))], tmp)
}

#[tokio::test]
async fn gui_loads_the_catalog_and_the_device_folder() {
    let (cfg, targets, _tmp) = fixtures().await;
    let (tx_cmd, rx_cmd) = mpsc::channel(32);
    let (tx_ev, rx_ev) = mpsc::channel(32);
    tokio::spawn(worker(cfg.clone(), targets, rx_cmd, tx_ev));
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
    let names: Vec<String> = app.device_files.iter().map(|f| f.name.clone()).collect();
    // The device root folder shows the protected `Books` directory.
    assert_eq!(
        names,
        ["Books"],
        "listing of the root folder: {}",
        app.status_line
    );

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

    // The book row: download to staging, then upload to the device.
    app.selected_books = vec![0];
    app.send(Cmd::DownloadBook(0));
    drain(&mut app, 10).await;
    assert!(
        app.status_line.starts_with("downloaded Dune"),
        "download: {}",
        app.status_line
    );
    app.send(Cmd::UploadBooks(vec![0]));
    drain(&mut app, 15).await;
    assert!(
        app.status_line.starts_with("uploaded 1 books: Dune.epub"),
        "upload: {}",
        app.status_line
    );

    app.send(Cmd::DeviceList("/Books".to_string()));
    drain(&mut app, 10).await;
    let names: Vec<String> = app.device_files.iter().map(|f| f.name.clone()).collect();
    assert_eq!(
        app.device_path, "/Books",
        "listing moved to the upload folder"
    );
    assert!(
        names.contains(&"Dune.epub".to_string()),
        "listing after upload: {names:?}"
    );

    // The device pane's delete button, which refreshes the listing itself.
    app.selected_file = Some(
        names
            .iter()
            .position(|n| n == "Dune.epub")
            .expect("Dune.epub listed"),
    );
    app.send(Cmd::DeviceDelete(app.selected_file.unwrap()));
    drain(&mut app, 10).await;
    let names: Vec<String> = app.device_files.iter().map(|f| f.name.clone()).collect();
    assert!(
        !names.contains(&"Dune.epub".to_string()),
        "listing after delete: {names:?}"
    );
    assert_eq!(
        app.pending, 0,
        "every command got its event: {}",
        app.status_line
    );
}

#[tokio::test]
async fn discovered_device_lists_files_on_its_advertised_port() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("Books")).expect("Books");
    std::fs::write(tmp.path().join("Books/Existing.epub"), b"PKexisting").expect("Existing");
    let dev = start_mock_device(
        tmp.path().to_path_buf(),
        "mockx4",
        false,
        xtesync::mock::mock_bind(),
        xtesync::mock::mock_bind(),
    )
    .await
    .expect("mock device");
    // Discovery finds the mock; manual_host stays empty so the client must use the
    // port the discovery reply advertises, the mock's bound HTTP port.
    // The worker needs a usable OPDS config; the device side stays discovery-only
    // (manual_host empty), so the client must use the advertised port.
    let srv = start_mock_opds(MockOpdsConfig {
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
        root_path: "/api/v1/opds".to_string(),
    })
    .await
    .expect("mock opds");
    let mut cfg = Config::default();
    cfg.opds.base_url = format!("http://{}/api/v1/opds", srv.addr);
    cfg.opds.username = "mockuser".to_string();
    cfg.opds.password = "mockpass".to_string();
    let targets = vec![SocketAddr::from(([127, 0, 0, 1], dev.udp_addr.port()))];
    let (tx_cmd, rx_cmd) = mpsc::channel(32);
    let (tx_ev, rx_ev) = mpsc::channel(32);
    tokio::spawn(worker(cfg.clone(), targets, rx_cmd, tx_ev));
    let mut app = App::new(tx_cmd, rx_ev, cfg);
    drain(&mut app, 20).await;
    assert!(
        app.device_status.is_some(),
        "device status via the advertised port: {}",
        app.status_line
    );
    let names: Vec<String> = app.device_files.iter().map(|f| f.name.clone()).collect();
    assert_eq!(
        names,
        ["Books"],
        "root listing via the discovered port: {}",
        app.status_line
    );
}

/// One frame per `frames` calls: drain the event channel the way the UI does.
async fn drain(app: &mut App, frames: usize) {
    for _ in 0..frames {
        app.drain_events();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}
