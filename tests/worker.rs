//! Worker command dispatch: OPDS feeds populate the worker's book list, device
//! refresh resolves the manual host, and uploads require a downloaded book first.

use tempfile::TempDir;
use tokio::sync::mpsc;

use xtesync::app::{App, Cmd, Ev, worker};
use xtesync::config::Config;
use xtesync::device::DeviceStatus;
use xtesync::mock::{MockOpdsConfig, start_mock_device, start_mock_opds};

fn status() -> DeviceStatus {
    DeviceStatus {
        version: "2.0.0".to_string(),
        firmware_family: "crosspoint".to_string(),
        plugin_api: 1,
        plugin_capabilities: "catalog.lists".to_string(),
        ip: "127.0.0.1".to_string(),
        mode: "STA".to_string(),
        rssi: -50,
        free_heap: 123456,
        uptime: 3600,
        device: "X4".to_string(),
    }
}

/// Mock device + mock OPDS, wired into one config (manual host, staging dir, base_url).
async fn fixtures() -> (Config, TempDir) {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("Books")).expect("Books");
    let dev = start_mock_device(tmp.path().to_path_buf(), "mockx4", 81, false)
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
    (cfg, tmp)
}

/// App built on the test's command channel, with App::new's startup commands drained.
async fn app_with_drained_commands(
    tx_cmd: &mpsc::Sender<Cmd>,
    rx_cmd: &mut mpsc::Receiver<Cmd>,
) -> App {
    let (_ev_tx, ev_rx) = mpsc::channel::<Ev>(8);
    let app = App::new(tx_cmd.clone(), ev_rx);
    assert_eq!(rx_cmd.recv().await.expect("startup 1"), Cmd::LoadRoot);
    assert_eq!(rx_cmd.recv().await.expect("startup 2"), Cmd::RefreshDevice);
    app
}

#[tokio::test]
async fn refresh_device_reports_status_from_manual_host() {
    let (cfg, _tmp) = fixtures().await;
    let (tx_cmd, rx_cmd) = mpsc::channel(8);
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    tokio::spawn(worker(cfg, rx_cmd, tx_ev));

    tx_cmd.send(Cmd::RefreshDevice).await.expect("send");
    match rx_ev.recv().await.expect("event") {
        Ev::DeviceStatus(s) => {
            assert_eq!(s.device, "X4", "status came from the mock device");
            assert_eq!(s.version, "2.0.0");
        }
        other => panic!("expected DeviceStatus, got {other:?}"),
    }
}

#[tokio::test]
async fn status_success_queues_a_folder_listing() {
    let (cfg, tmp) = fixtures().await;
    std::fs::write(tmp.path().join("Books/One.epub"), b"PKone").expect("One.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::channel(8);
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let mut app = app_with_drained_commands(&tx_cmd, &mut rx_cmd).await;

    // The UI reacts to a status event by asking for the current folder.
    app.apply_event(Ev::DeviceStatus(status()));
    assert_eq!(
        rx_cmd.recv().await.expect("listing"),
        Cmd::DeviceList("/".to_string()),
        "a status event must trigger a listing of the current folder"
    );

    // Give the worker the channel: resolve the device, then list a real folder.
    tokio::spawn(worker(cfg, rx_cmd, tx_ev));
    tx_cmd.send(Cmd::RefreshDevice).await.expect("send");
    tx_cmd
        .send(Cmd::DeviceList("/Books".to_string()))
        .await
        .expect("send");
    match rx_ev.recv().await.expect("status event") {
        Ev::DeviceStatus(s) => assert_eq!(s.device, "X4"),
        other => panic!("expected DeviceStatus, got {other:?}"),
    }
    match rx_ev.recv().await.expect("files event") {
        Ev::DeviceFiles { path, files } => {
            assert_eq!(path, "/Books");
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].name, "One.epub");
        }
        other => panic!("expected DeviceFiles, got {other:?}"),
    }
}

#[tokio::test]
async fn upload_requires_the_book_to_be_downloaded_first() {
    let (cfg, _tmp) = fixtures().await;
    let base = cfg.opds.base_url.clone();
    let (tx_cmd, mut rx_cmd) = mpsc::channel(8);
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let mut app = app_with_drained_commands(&tx_cmd, &mut rx_cmd).await;
    tokio::spawn(worker(cfg, rx_cmd, tx_ev));

    // The worker's book list comes from a real feed; UI indices index into it.
    tx_cmd
        .send(Cmd::OpenFeed {
            url: format!("{base}/catalog?page=1&size=50"),
            title: "All books".to_string(),
        })
        .await
        .expect("send");
    match rx_ev.recv().await.expect("feed event") {
        Ev::Feed { books, .. } => assert_eq!(books.len(), 4, "mock catalog has four books"),
        other => panic!("expected Feed, got {other:?}"),
    }
    tx_cmd.send(Cmd::RefreshDevice).await.expect("send");
    match rx_ev.recv().await.expect("status event") {
        Ev::DeviceStatus(s) => assert_eq!(s.device, "X4"),
        other => panic!("expected DeviceStatus, got {other:?}"),
    }

    app.selected_book = Some(0);
    app.send(Cmd::UploadBook(0));
    match rx_ev.recv().await.expect("event") {
        Ev::Warn(msg) => assert!(msg.contains("not downloaded yet"), "{msg}"),
        other => panic!("expected a warning, got {other:?}"),
    }
}

#[tokio::test]
async fn uploaded_book_lands_in_the_device_upload_folder() {
    let (cfg, tmp) = fixtures().await;
    let base = cfg.opds.base_url.clone();
    let staging = cfg.staging_dir();
    let (tx_cmd, mut rx_cmd) = mpsc::channel(8);
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let mut app = app_with_drained_commands(&tx_cmd, &mut rx_cmd).await;
    tokio::spawn(worker(cfg, rx_cmd, tx_ev));

    tx_cmd
        .send(Cmd::OpenFeed {
            url: format!("{base}/catalog?page=1&size=50"),
            title: "All books".to_string(),
        })
        .await
        .expect("send");
    match rx_ev.recv().await.expect("feed event") {
        Ev::Feed { books, .. } => {
            app.apply_event(Ev::Feed {
                title: "All books".to_string(),
                books: books.clone(),
            });
            app.selected_book = Some(0);
        }
        other => panic!("expected Feed, got {other:?}"),
    }
    tx_cmd.send(Cmd::RefreshDevice).await.expect("send");
    match rx_ev.recv().await.expect("status event") {
        Ev::DeviceStatus(s) => assert_eq!(s.device, "X4"),
        other => panic!("expected DeviceStatus, got {other:?}"),
    }
    tx_cmd.send(Cmd::DownloadBook(0)).await.expect("send");
    match rx_ev.recv().await.expect("download event") {
        Ev::Info(msg) => assert!(msg.contains("Dune"), "{msg}"),
        other => panic!("expected Info, got {other:?}"),
    }
    assert!(
        staging.join("Dune.epub").is_file(),
        "downloaded book is staged"
    );

    app.send(Cmd::UploadBook(0));
    match rx_ev.recv().await.expect("upload event") {
        Ev::Info(msg) => assert!(msg.contains("uploaded Dune.epub"), "{msg}"),
        other => panic!("expected Info, got {other:?}"),
    }
    let uploaded =
        std::fs::read(tmp.path().join("Books/Dune.epub").to_str().unwrap()).expect("uploaded file");
    assert!(
        uploaded.starts_with(b"PK"),
        "the device received the epub bytes"
    );
}
