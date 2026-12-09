//! Worker command dispatch: OPDS feeds populate the worker's book list, device
//! refresh resolves the manual host, and uploads need a staged file.
use std::net::SocketAddr;
use std::time::Duration;

use egui::{RawInput, Vec2};

use tempfile::TempDir;
use tokio::sync::mpsc;

use xtesync::app::{App, Cmd, Ev, worker};
use xtesync::config::{Config, ServerConfig};
use xtesync::device::DeviceStatus;
use xtesync::mock::{MockOpdsConfig, start_mock_device, start_mock_opds};

/// A feed of books answers with cover fetches (`Ev::Cover` / `Ev::NoCover`), every
/// command carries the HTTP request it made (`Ev::Http`) before its own event, and a
/// download/upload batch streams per-book `Ev::TransferProgress` before its terminal
/// event; the command-driven assertions below do not care about them, so skip them.
async fn recv_non_cover(rx: &mut mpsc::Receiver<Ev>) -> Ev {
    loop {
        match rx.recv().await {
            Some(
                Ev::Cover { .. }
                | Ev::NoCover { .. }
                | Ev::Http { .. }
                | Ev::TransferProgress { .. },
            ) => continue,
            Some(ev) => return ev,
            None => panic!("event channel closed"),
        }
    }
}

/// The conversion batch answers with per-step `Ev::ConversionProgress` and a
/// per-book `Ev::Info` completion line before `Ev::Converted`; the conversion
/// assertions only care about the batch events, so skip the stream.
async fn recv_conversion(rx: &mut mpsc::Receiver<Ev>) -> Ev {
    loop {
        match rx.recv().await {
            Some(Ev::ConversionProgress { .. } | Ev::Info(_)) => continue,
            Some(ev) => return ev,
            None => panic!("event channel closed"),
        }
    }
}

/// `$XTESYNC_CONFIG` is process-global; the two tests that use the config file take this lock
/// so they never set it against each other.
static CFG_ENV: std::sync::LazyLock<tokio::sync::Mutex<()>> =
    std::sync::LazyLock::new(|| tokio::sync::Mutex::new(()));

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

/// Mock device + mock OPDS, wired into one config; discovery targets stay on loopback.
async fn fixtures() -> (Config, Vec<SocketAddr>, TempDir) {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("Books")).expect("Books");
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

/// App built on the test's command channel, with App::new's startup commands drained.
async fn app_with_drained_commands(
    tx_cmd: &mpsc::UnboundedSender<Cmd>,
    rx_cmd: &mut mpsc::UnboundedReceiver<Cmd>,
    cfg: &Config,
) -> App {
    let (_ev_tx, ev_rx) = mpsc::channel::<Ev>(8);
    let app = App::new(tx_cmd.clone(), ev_rx, cfg.clone());
    assert_eq!(rx_cmd.recv().await.expect("startup 1"), Cmd::LoadRoot);
    assert_eq!(rx_cmd.recv().await.expect("startup 2"), Cmd::RefreshDevice);
    assert_eq!(rx_cmd.recv().await.expect("startup 3"), Cmd::RescanStaging);
    app
}

#[tokio::test]
async fn refresh_device_reports_status_from_manual_host() {
    let (cfg, targets, _tmp) = fixtures().await;
    let (tx_cmd, rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(s) => {
            assert_eq!(s.device, "X4", "status came from the mock device");
            assert_eq!(s.version, "2.0.0");
        }
        other => panic!("expected DeviceStatus, got {other:?}"),
    }
}

#[tokio::test]
async fn status_success_queues_a_folder_listing() {
    let (cfg, targets, tmp) = fixtures().await;
    std::fs::write(tmp.path().join("Books/One.epub"), b"PKone").expect("One.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let mut app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;

    // The UI reacts to a status event by asking for the current folder.
    app.apply_event(Ev::DeviceStatus(status()));
    assert_eq!(
        rx_cmd.recv().await.expect("listing"),
        Cmd::DeviceList("/".to_string()),
        "a status event must trigger a listing of the current folder"
    );

    // Give the worker the channel: resolve the device, then list a real folder.
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));
    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    tx_cmd
        .send(Cmd::DeviceList("/Books".to_string()))
        .expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(s) => assert_eq!(s.device, "X4"),
        other => panic!("expected DeviceStatus, got {other:?}"),
    }
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceFiles { path, files } => {
            assert_eq!(path, "/Books");
            assert_eq!(files.len(), 1);
            assert_eq!(files[0].name, "One.epub");
        }
        other => panic!("expected DeviceFiles, got {other:?}"),
    }
}

/// The staging scan must not wait for discovery: `RefreshDevice` runs as a job, so
/// the scan answers while the UDP timeout is still burning, and a device command
/// issued in the same window waits for the job's client instead of reporting
/// "no device resolved".
#[tokio::test]
async fn the_staging_scan_answers_while_discovery_is_still_running() {
    let (cfg, targets, tmp) = fixtures().await;
    std::fs::write(tmp.path().join("Books/One.epub"), b"PKone").expect("One.epub");
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(staging.join("A.epub"), b"PKa").expect("A.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    tx_cmd.send(Cmd::RescanStaging).expect("send");
    // The fixtures' discovery target is a dead port, so the job burns the full
    // timeout before falling back to the manual host: the scan answers first,
    // the status only after the timeout.
    match recv_non_cover(&mut rx_ev).await {
        Ev::Staged { files, .. } => {
            assert_eq!(
                files.len(),
                1,
                "the scan answers during discovery: {files:?}"
            );
        }
        other => panic!("expected the staging scan first, got {other:?}"),
    }

    // A device command issued while the job is still running waits for it: the
    // listing arrives after the status, on the client the job resolved.
    tx_cmd
        .send(Cmd::DeviceList("/Books".to_string()))
        .expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(s) => assert_eq!(s.device, "X4", "the job answers after the timeout"),
        other => panic!("expected DeviceStatus after the scan, got {other:?}"),
    }
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceFiles { path, files } => {
            assert_eq!(path, "/Books");
            assert_eq!(files.len(), 1);
        }
        other => panic!("expected DeviceFiles, got {other:?}"),
    }
}

#[tokio::test]
async fn upload_requires_the_book_to_be_downloaded_first() {
    let (cfg, targets, _tmp) = fixtures().await;
    let base = cfg.servers[0].base_url.clone();
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let mut app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    // The worker's book list comes from a real feed; UI indices index into it.
    tx_cmd
        .send(Cmd::OpenFeed {
            url: format!("{base}/catalog?page=1&size=50"),
            title: "All books".to_string(),
        })
        .expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Feed { books, .. } => assert_eq!(books.len(), 4, "mock catalog has four books"),
        other => panic!("expected Feed, got {other:?}"),
    }
    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(s) => assert_eq!(s.device, "X4"),
        other => panic!("expected DeviceStatus, got {other:?}"),
    }

    app.send(Cmd::UploadStaged(vec![0], "/Books".to_string()));
    match recv_non_cover(&mut rx_ev).await {
        Ev::Error(msg) => assert!(msg.contains("no staged file at index 0"), "{msg}"),
        other => panic!("expected an error, got {other:?}"),
    }
}

#[tokio::test]
async fn uploaded_book_lands_in_the_device_upload_folder() {
    let (cfg, targets, tmp) = fixtures().await;
    let base = cfg.servers[0].base_url.clone();
    let staging = cfg.staging_dir();
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let mut app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd
        .send(Cmd::OpenFeed {
            url: format!("{base}/catalog?page=1&size=50"),
            title: "All books".to_string(),
        })
        .expect("send");
    match recv_non_cover(&mut rx_ev).await {
        ev @ Ev::Feed { .. } => {
            app.apply_event(ev);
            app.selected_books = vec![0];
        }
        other => panic!("expected Feed, got {other:?}"),
    }
    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(s) => assert_eq!(s.device, "X4"),
        other => panic!("expected DeviceStatus, got {other:?}"),
    }
    tx_cmd.send(Cmd::DownloadSelected(vec![0])).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Staged { files, msg } => {
            assert_eq!(files[0].name, "Dune.epub", "the scan lists the download");
            assert!(msg.contains("downloaded 1 books to staging"), "{msg}");
        }
        other => panic!("expected Staged, got {other:?}"),
    }
    assert!(
        staging.join("Dune.epub").is_file(),
        "downloaded book is staged"
    );

    app.send(Cmd::UploadStaged(vec![0], "/Books".to_string()));
    match recv_non_cover(&mut rx_ev).await {
        Ev::Uploaded { dest, files, msg } => {
            assert_eq!(dest, "/Books", "the destination is refetched");
            assert!(
                msg.contains("uploaded 1 books") && msg.contains("Dune.epub"),
                "{msg}"
            );
            assert!(
                files.iter().any(|f| f.name == "Dune.epub"),
                "the refetched listing shows the upload: {files:?}"
            );
        }
        other => panic!("expected Uploaded, got {other:?}"),
    }
    let uploaded =
        std::fs::read(tmp.path().join("Books/Dune.epub").to_str().unwrap()).expect("uploaded file");
    assert!(
        uploaded.starts_with(b"PK"),
        "the device received the epub bytes"
    );
}

/// A download and an upload batch each stream one `Ev::TransferProgress` per book
/// before the book starts — the text counts the batch ("Downloading book 2/2
/// [Neuromancer.epub]"), the fraction counts the books done before it — then the
/// batch's terminal event. The progress is per book, never per byte.
#[tokio::test]
async fn download_and_upload_batches_stream_per_book_progress() {
    let (cfg, targets, _tmp) = fixtures().await;
    let base = cfg.servers[0].base_url.clone();
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    // Two staged books for the upload half; the sorted scan keeps them ahead of
    // the two books the download adds.
    std::fs::write(staging.join("A.epub"), b"PKa").expect("A.epub");
    std::fs::write(staging.join("B.epub"), b"PKb").expect("B.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(32);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    // The feed populates the worker's book list the download indexes resolve.
    tx_cmd
        .send(Cmd::OpenFeed {
            url: format!("{base}/catalog?page=1&size=50"),
            title: "All books".to_string(),
        })
        .expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Feed { books, .. } => assert_eq!(books.len(), 4, "mock catalog has four books"),
        other => panic!("expected Feed, got {other:?}"),
    }
    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(_) => {}
        other => panic!("expected DeviceStatus, got {other:?}"),
    }

    tx_cmd
        .send(Cmd::DownloadSelected(vec![0, 1]))
        .expect("send");
    let mut progress: Vec<(String, f32)> = Vec::new();
    loop {
        match rx_ev.recv().await.expect("events") {
            Ev::TransferProgress { text, fraction } => progress.push((text, fraction)),
            Ev::Staged { msg, .. } => {
                assert!(msg.contains("downloaded 2 books"), "{msg}");
                break;
            }
            _ => {}
        }
    }
    assert_eq!(
        progress,
        vec![
            ("Downloading book 1/2 [Dune.epub]".to_string(), 0.0),
            ("Downloading book 2/2 [Neuromancer.epub]".to_string(), 0.5),
        ],
        "one event per book, the fraction counting the books done before it"
    );

    tx_cmd
        .send(Cmd::UploadStaged(vec![0, 1], "/Books".to_string()))
        .expect("send");
    let mut progress: Vec<(String, f32)> = Vec::new();
    loop {
        match rx_ev.recv().await.expect("events") {
            Ev::TransferProgress { text, fraction } => progress.push((text, fraction)),
            Ev::Uploaded { msg, .. } => {
                assert!(msg.contains("uploaded 2 books"), "{msg}");
                break;
            }
            _ => {}
        }
    }
    assert_eq!(
        progress,
        vec![
            ("Uploading book 1/2 [A.epub]".to_string(), 0.0),
            ("Uploading book 2/2 [B.epub]".to_string(), 0.5),
        ],
    );
}

/// A batch summary never lists more than three books: the message names the
/// first three and counts the rest, so a long batch stays one short line.
/// Downloads name the staged files, uploads the local file names — never the
/// device's reply text.
#[tokio::test]
async fn batch_summaries_abbreviate_long_book_lists() {
    let (cfg, targets, _tmp) = fixtures().await;
    let base = cfg.servers[0].base_url.clone();
    let staging = cfg.staging_dir();
    // Four staged books for the upload half; the sorted scan lists them A..D.
    std::fs::create_dir_all(&staging).expect("staging dir");
    for name in ["A.epub", "B.epub", "C.epub", "D.epub"] {
        std::fs::write(staging.join(name), b"PK").expect("staged book");
    }
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(64);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    // The catalog's four books, in the mock's order.
    tx_cmd
        .send(Cmd::OpenFeed {
            url: format!("{base}/catalog?page=1&size=50"),
            title: "All books".to_string(),
        })
        .expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Feed { .. } => {}
        other => panic!("expected Feed, got {other:?}"),
    }

    // The download batch: four books, the summary lists three and counts the rest.
    tx_cmd
        .send(Cmd::DownloadSelected(vec![0, 1, 2, 3]))
        .expect("send");
    loop {
        if let Ev::Staged { msg, .. } = rx_ev.recv().await.expect("events") {
            assert_eq!(
                msg,
                "downloaded 4 books to staging: Dune.epub, \
                 Neuromancer.epub, Foundation.epub +1 more",
                "{msg}"
            );
            break;
        }
    }

    // The upload batch: the sorted scan lists A..D ahead of the downloads, so
    // the first four indexes are the four written above.
    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(_) => {}
        other => panic!("expected DeviceStatus, got {other:?}"),
    }
    tx_cmd
        .send(Cmd::UploadStaged(vec![0, 1, 2, 3], "/Books".to_string()))
        .expect("send");
    loop {
        if let Ev::Uploaded { msg, .. } = rx_ev.recv().await.expect("events") {
            assert_eq!(
                msg, "uploaded 4 books to /Books: A.epub, B.epub, C.epub +1 more",
                "{msg}"
            );
            break;
        }
    }
}

/// `Cmd::CancelTransfer` is drained while the running book's transfer is in
/// flight: that book finishes (the transfer future is never dropped mid-byte),
/// the batch stops before the next book, and the terminal event carries the
/// cancelled summary. A cancel that reaches the idle loop reports there is
/// nothing to cancel.
#[tokio::test]
async fn cancel_stops_the_transfer_batch_after_the_current_book() {
    let (cfg, targets, _tmp) = fixtures().await;
    let base = cfg.servers[0].base_url.clone();
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    // Two staged books for the upload half.
    std::fs::write(staging.join("A.epub"), b"PKa").expect("A.epub");
    std::fs::write(staging.join("B.epub"), b"PKb").expect("B.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(32);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    // The feed populates the worker's book list the download indexes resolve.
    tx_cmd
        .send(Cmd::OpenFeed {
            url: format!("{base}/catalog?page=1&size=50"),
            title: "All books".to_string(),
        })
        .expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Feed { books, .. } => assert_eq!(books.len(), 4, "mock catalog has four books"),
        other => panic!("expected Feed, got {other:?}"),
    }

    // A cancel with no batch running is reported, not an error.
    tx_cmd.send(Cmd::CancelTransfer).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Info(msg) => assert!(msg.contains("no transfer to cancel"), "{msg}"),
        other => panic!("expected Info, got {other:?}"),
    }

    // Download three books and cancel right away: the cancel is drained during
    // the first book's download, that book finishes, and the batch stops before
    // the second starts.
    tx_cmd
        .send(Cmd::DownloadSelected(vec![0, 1, 2]))
        .expect("send");
    tx_cmd.send(Cmd::CancelTransfer).expect("send");
    let mut progress = 0;
    loop {
        match rx_ev.recv().await.expect("events") {
            Ev::TransferProgress { .. } => progress += 1,
            Ev::Staged { msg, files } => {
                assert!(msg.contains("download cancelled, 1 books done"), "{msg}");
                assert_eq!(files.len(), 3, "A, B, and the one downloaded book");
                break;
            }
            _ => {}
        }
    }
    assert_eq!(progress, 1, "only the first book's progress event was sent");
    assert!(
        staging.join("Dune.epub").is_file(),
        "the in-flight book finished"
    );
    assert!(
        !staging.join("Neuromancer.epub").exists(),
        "the batch stopped before the next book"
    );

    // The upload half: the same mechanism against the device client. The staged
    // list is rescanned by the download's terminal event, so A and B are still
    // indexes 0 and 1.
    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(_) => {}
        other => panic!("expected DeviceStatus, got {other:?}"),
    }
    tx_cmd
        .send(Cmd::UploadStaged(vec![0, 1], "/Books".to_string()))
        .expect("send");
    tx_cmd.send(Cmd::CancelTransfer).expect("send");
    let mut progress = 0;
    loop {
        match rx_ev.recv().await.expect("events") {
            Ev::TransferProgress { .. } => progress += 1,
            Ev::Uploaded { msg, files, .. } => {
                assert!(msg.contains("upload cancelled, 1 books done"), "{msg}");
                assert!(
                    files.iter().any(|f| f.name == "A.epub"),
                    "the in-flight upload finished: {files:?}"
                );
                assert!(
                    !files.iter().any(|f| f.name == "B.epub"),
                    "the batch stopped before the next book: {files:?}"
                );
                break;
            }
            _ => {}
        }
    }
    assert_eq!(progress, 1);
}

#[tokio::test]
async fn clear_staging_deletes_every_staged_file() {
    let (cfg, targets, _tmp) = fixtures().await;
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(staging.join("A.epub"), b"PKa").expect("A.epub");
    std::fs::write(staging.join("B.epub"), b"PKb").expect("B.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::RescanStaging).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Staged { files, msg } => {
            assert_eq!(files.len(), 2, "both staged files are listed");
            assert_eq!(files[0].name, "A.epub", "the scan is sorted by name");
            assert_eq!(files[1].name, "B.epub");
            assert_eq!(msg, "", "a plain scan carries no message");
        }
        other => panic!("expected Staged, got {other:?}"),
    }

    tx_cmd.send(Cmd::ClearStaging).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Staged { files, msg } => {
            assert!(files.is_empty(), "the dir is empty after Clear: {files:?}");
            assert_eq!(msg, "cleared 2 staged books", "{msg}");
        }
        other => panic!("expected Staged, got {other:?}"),
    }
    assert!(
        !staging.join("A.epub").is_file() && !staging.join("B.epub").is_file(),
        "both staged files are gone from disk"
    );
}

#[tokio::test]
async fn a_blank_opds_base_url_keeps_the_staging_and_device_paths_working() {
    let (mut cfg, targets, _tmp) = fixtures().await;
    cfg.servers[0].base_url = String::new();
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(staging.join("A.epub"), b"PKa").expect("A.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    // The worker reports the bad config once and keeps serving the rest of the commands.
    match rx_ev.recv().await.expect("config error") {
        Ev::Error(msg) => assert!(msg.contains("base_url"), "{msg}"),
        other => panic!("expected an error, got {other:?}"),
    }

    tx_cmd.send(Cmd::RescanStaging).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Staged { files, msg } => {
            assert_eq!(files.len(), 1, "the staging scan answers: {files:?}");
            assert_eq!(files[0].name, "A.epub");
            assert_eq!(msg, "", "a plain scan carries no message");
        }
        other => panic!("expected Staged, got {other:?}"),
    }

    tx_cmd.send(Cmd::RefreshDevice).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(s) => assert_eq!(s.device, "X4", "the device path answers"),
        other => panic!("expected DeviceStatus, got {other:?}"),
    }

    // The commands that need the server say so, rather than hanging the worker.
    tx_cmd.send(Cmd::LoadRoot).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Error(msg) => assert!(msg.contains("no OPDS server configured"), "{msg}"),
        other => panic!("expected the config error, got {other:?}"),
    }
}

#[tokio::test]
async fn convert_optimizes_every_staged_book() {
    let (cfg, targets, _tmp) = fixtures().await;
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(staging.join("A.epub"), xtesync::mock::fixtures::rich_epub()).expect("A.epub");
    std::fs::write(
        staging.join("B.epub"),
        xtesync::mock::fixtures::sample_epub(),
    )
    .expect("B.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::ConvertStaged).expect("send");
    match recv_conversion(&mut rx_ev).await {
        Ev::Converted { reports, .. } => {
            assert_eq!(reports.len(), 2, "one report per staged book: {reports:?}");
            assert_eq!(reports[0].0, "A.epub");
            assert_eq!(reports[1].0, "B.epub");
            let r = &reports[0].1;
            assert!(r.success, "report error: {}", r.error);
            assert!(r.images_converted >= 3, "formats: {:?}", r.formats);
            assert!(r.fonts_removed >= 1, "fonts: {}", r.fonts_removed);
            assert!(r.optimized_size < r.original_size, "no size win");
            assert_eq!(r.output_name, "The Sample Book");
        }
        other => panic!("expected Converted, got {other:?}"),
    }
    assert!(
        !staging.join("A.epub").exists(),
        "the optimized file replaces the original"
    );
    assert!(
        staging.join("A.opt.epub").is_file(),
        "the optimized book is staged"
    );
    // B.epub is a fixture sample with no title meta: format_filename falls back to
    // "book", and the pipeline runs on it too.
    assert!(staging.join("B.opt.epub").is_file());
}

#[tokio::test]
async fn convert_skips_books_that_are_already_optimized() {
    let (cfg, targets, _tmp) = fixtures().await;
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(staging.join("A.epub"), xtesync::mock::fixtures::rich_epub()).expect("A.epub");
    // A previous conversion's output, already sitting in staging.
    std::fs::write(
        staging.join("B.opt.epub"),
        xtesync::mock::fixtures::sample_epub(),
    )
    .expect("B.opt.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::ConvertStaged).expect("send");
    match recv_conversion(&mut rx_ev).await {
        Ev::Converted { reports, .. } => {
            assert_eq!(
                reports.len(),
                1,
                "only the unoptimized book is queued: {reports:?}"
            );
            assert_eq!(reports[0].0, "A.epub");
            let r = &reports[0].1;
            assert!(r.success, "report error: {}", r.error);
        }
        other => panic!("expected Converted, got {other:?}"),
    }
    assert!(staging.join("A.opt.epub").is_file(), "A was converted");
    assert!(
        staging.join("B.opt.epub").is_file(),
        "the optimized book stays untouched"
    );
    assert!(
        !staging.join("B.opt.opt.epub").exists(),
        "the optimized book is not converted again"
    );
}

#[tokio::test]
async fn convert_reports_when_every_book_is_already_optimized() {
    let (cfg, targets, _tmp) = fixtures().await;
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(
        staging.join("C.opt.epub"),
        xtesync::mock::fixtures::sample_epub(),
    )
    .expect("C.opt.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::ConvertStaged).expect("send");
    match recv_conversion(&mut rx_ev).await {
        Ev::Converted { reports, msg } => {
            assert!(reports.is_empty(), "{reports:?}");
            assert_eq!(msg, "every staged book is already optimized");
        }
        other => panic!("expected Converted, got {other:?}"),
    }
    assert!(staging.join("C.opt.epub").is_file(), "nothing was touched");
}

#[tokio::test]
async fn convert_converts_a_staged_fb2() {
    let (cfg, targets, _tmp) = fixtures().await;
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(
        staging.join("Story.fb2"),
        xtesync::mock::fixtures::fb2_book(),
    )
    .expect("Story.fb2");
    std::fs::write(staging.join("Notes.txt"), b"not a book").expect("Notes.txt");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::ConvertStaged).expect("send");
    match recv_conversion(&mut rx_ev).await {
        Ev::Converted { reports, .. } => {
            // Only the fb2 book is queued; the `.txt` row is warning-only.
            assert_eq!(reports.len(), 1, "one report per queued book: {reports:?}");
            assert_eq!(reports[0].0, "Story.fb2");
            let r = &reports[0].1;
            assert!(r.success, "report error: {}", r.error);
            assert_eq!(r.output_name, "Fb2 Fixture");
            assert!(r.images_converted >= 1, "formats: {:?}", r.formats);
        }
        other => panic!("expected Converted, got {other:?}"),
    }
    assert!(
        !staging.join("Story.fb2").exists(),
        "the fb2 original is replaced, like an epub"
    );
    assert!(
        staging.join("Story.opt.epub").is_file(),
        "the epub is staged"
    );
    assert!(
        staging.join("Notes.txt").is_file(),
        "the unsupported file is untouched"
    );
}

#[tokio::test]
async fn convert_reports_drm_books_without_touching_them() {
    let mut files = xtesync::mock::fixtures::rich_epub_files();
    files.push((
        "META-INF/encryption.xml".to_string(),
        b"<?xml version=\"1.0\"?><enc:recrypt name=\"AllFiles\" xmlns:enc=\"http://www.w3.org/2001/07/epub/encryption/\"><enc:algorithm identifier=\"http://www.w3.org/2001/04/xmlenc#rsa-oaep\"></enc:algorithm><enc:file-list><enc:file full-path=\"OEBPS/chapter1.xhtml\"/></enc:file-list></enc:recrypt>".to_vec(),
    ));
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    let (cfg, targets, _tmp) = fixtures().await;
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(
        staging.join("Locked.epub"),
        xtesync::mock::fixtures::zip_store(&refs),
    )
    .expect("Locked.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::ConvertStaged).expect("send");
    match recv_conversion(&mut rx_ev).await {
        Ev::Converted { reports, .. } => {
            assert_eq!(reports.len(), 1);
            let r = &reports[0].1;
            assert!(!r.success);
            assert!(r.error.contains("DRM"), "error: {}", r.error);
        }
        other => panic!("expected Converted, got {other:?}"),
    }
    assert!(staging.join("Locked.epub").is_file(), "the DRM book stays");
    assert!(!staging.join("Locked.opt.epub").exists());
}

#[tokio::test]
async fn conversion_streams_per_step_progress_events() {
    let (cfg, targets, _tmp) = fixtures().await;
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(staging.join("A.epub"), xtesync::mock::fixtures::rich_epub()).expect("A.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(32);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::ConvertStaged).expect("send");
    let mut progress: Vec<(String, f32)> = Vec::new();
    loop {
        match rx_ev.recv().await.expect("events") {
            Ev::ConversionProgress { text, fraction } => progress.push((text, fraction)),
            Ev::Converted { reports, msg } => {
                assert_eq!(reports.len(), 1);
                assert!(msg.contains("converted"), "msg: {msg}");
                break;
            }
            _ => {}
        }
    }
    assert!(
        progress
            .iter()
            .any(|(t, _)| t.contains("Book 1/1 [A]") && t.contains("step 1/20")),
        "first step: {progress:?}"
    );
    assert!(
        progress.iter().any(|(t, _)| t.contains("images")),
        "image step: {progress:?}"
    );
    let last = progress.last().expect("steps");
    assert!(
        last.1 > 0.9 && last.1 <= 1.0,
        "the last step finishes the book: {}",
        last.1
    );
    assert!(
        progress.windows(2).all(|w| w[0].1 <= w[1].1),
        "the fraction never goes backwards"
    );
}

#[tokio::test]
async fn cancel_stops_the_conversion_after_the_current_book() {
    let (cfg, targets, _tmp) = fixtures().await;
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging dir");
    std::fs::write(staging.join("A.epub"), xtesync::mock::fixtures::rich_epub()).expect("A.epub");
    std::fs::write(
        staging.join("B.epub"),
        xtesync::mock::fixtures::sample_epub(),
    )
    .expect("B.epub");
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(32);
    let _app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::ConvertStaged).expect("send");
    // The first book's completion announcement is the cue to cancel; the queued
    // `ConvertStep` for book B then checks the flag instead of converting.
    loop {
        match rx_ev.recv().await.expect("events") {
            Ev::Info(msg) if msg.contains("book 1/2") => break,
            Ev::Converted { reports, .. } => {
                panic!("conversion finished before the cancel: {reports:?}")
            }
            _ => {}
        }
    }
    tx_cmd.send(Cmd::CancelConvert).expect("send");
    // Progress events for the cancelled book may already be queued; the batch
    // end is the `Converted` event with only book A in the reports.
    loop {
        match rx_ev.recv().await.expect("events") {
            Ev::ConversionProgress { .. } => {}
            Ev::Converted { reports, msg } => {
                assert_eq!(reports.len(), 1, "only book A is done: {reports:?}");
                assert_eq!(reports[0].0, "A.epub");
                assert!(msg.contains("cancelled"), "msg: {msg}");
                break;
            }
            other => panic!("expected Converted, got {other:?}"),
        }
    }
    assert!(staging.join("A.opt.epub").is_file(), "book A was converted");
    assert!(
        !staging.join("B.opt.epub").exists(),
        "book B never got converted"
    );
}

#[tokio::test]
async fn applying_settings_reloads_the_catalog_without_writing_the_file() {
    // `Config::file_path` reads `$XTESYNC_CONFIG`; it is process-global, so this file path is
    // fixed for the test's lifetime and no other test here uses the config file.
    let (cfg, targets, tmp) = fixtures().await;
    let cfg_path = tmp.path().join("config.toml");
    let _guard = CFG_ENV.lock().await;
    unsafe { std::env::set_var("XTESYNC_CONFIG", &cfg_path) };
    let (tx_cmd, rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    tokio::spawn(worker(cfg.clone(), targets, rx_cmd, tx_ev, tx_cmd.clone()));

    let mut new_cfg = cfg.clone();
    new_cfg.device.upload_dir = "/Library".to_string();
    tx_cmd
        .send(Cmd::ApplyConfig(new_cfg.clone(), 0))
        .expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Info(msg) => assert!(msg.contains("settings applied"), "{msg}"),
        other => panic!("expected Info, got {other:?}"),
    }
    assert!(
        !cfg_path.exists(),
        "ApplyConfig wrote the config file; the app writes it only at exit"
    );

    // The OPDS client was rebuilt from the applied config; the catalog still loads.
    tx_cmd.send(Cmd::LoadRoot).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Root { shelves, .. } => assert_eq!(shelves.len(), 3, "catalog reloaded"),
        other => panic!("expected Root, got {other:?}"),
    }

    // Rebuild must react to a bad base_url: the old client is replaced, not kept.
    let mut bad = new_cfg.clone();
    bad.servers[0].base_url = "not-a-url".to_string();
    tx_cmd.send(Cmd::ApplyConfig(bad, 0)).expect("send");
    match recv_non_cover(&mut rx_ev).await {
        Ev::Error(msg) => assert!(
            msg.contains("settings:") && msg.contains("not-a-url"),
            "{msg}"
        ),
        other => panic!("expected settings error, got {other:?}"),
    }
}

/// Renders the app for `frames` frames and returns the last frame's shapes.
fn render(ctx: &egui::Context, app: &mut App, frames: usize) -> egui::FullOutput {
    let mut out = None;
    for i in 0..frames {
        let input = if i == 0 {
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1150.0, 720.0),
                )),
                ..Default::default()
            }
        } else {
            RawInput::default()
        };
        out = Some(ctx.run(input, |ctx| app.render(ctx)));
    }
    out.expect("frames rendered")
}

fn text_center(out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
    out.shapes.iter().find_map(|clipped| {
        if let egui::epaint::Shape::Text(text) = &clipped.shape
            && text.galley.text() == needle
        {
            Some(text.pos + text.galley.rect.size() / 2.0)
        } else {
            None
        }
    })
}

/// One primary-button press+release at `pos`.
fn click(ctx: &egui::Context, app: &mut App, pos: egui::Pos2) {
    let mut events = RawInput::default();
    events.events.push(egui::Event::PointerMoved(pos));
    events.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    });
    events.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    let _ = ctx.run(events, |ctx| app.render(ctx));
}

#[tokio::test]
async fn settings_save_click_applies_the_draft_and_writes_nothing() {
    let (cfg, targets, tmp) = fixtures().await;
    let cfg_path = tmp.path().join("config.toml");
    let _guard = CFG_ENV.lock().await;
    unsafe { std::env::set_var("XTESYNC_CONFIG", &cfg_path) };
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (_tx_ev, rx_ev) = mpsc::channel(32);
    let mut app = App::new(tx_cmd.clone(), rx_ev, cfg.clone());

    app.settings_open = true;
    app.settings_draft.device.upload_dir = "/FromGui".to_string();

    let ctx = egui::Context::default();
    // The card sizes to its content over the first frames; settle it before the click so
    // the pointer lands on the footer.
    let out = render(&ctx, &mut app, 4);
    let pos = text_center(&out, "Save").expect("Save button painted");
    click(&ctx, &mut app, pos);

    // App's startup commands plus the Save click's commands.
    let mut queued = Vec::new();
    while let Ok(cmd) = rx_cmd.try_recv() {
        queued.push(cmd);
    }
    assert!(
        queued.contains(&Cmd::ApplyConfig(app.cfg.clone(), 0)),
        "Save did not send ApplyConfig: {queued:?}"
    );

    // Hand the queue to the worker: it applies the draft and reports; the config
    // file stays untouched while the app runs.
    let (tx_ev, mut rx_ev) = mpsc::channel(32);
    tokio::spawn(worker(cfg.clone(), targets, rx_cmd, tx_ev, tx_cmd.clone()));
    for cmd in queued {
        tx_cmd.send(cmd).expect("feed worker");
    }
    let mut found_info = false;
    for _ in 0..60 {
        if let Ok(Ev::Info(msg)) = rx_ev.try_recv()
            && msg.contains("settings applied")
        {
            found_info = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(found_info, "no 'settings applied' event");
    assert!(
        !cfg_path.exists(),
        "the Save click wrote the config file mid-session"
    );

    // Exiting writes the applied draft.
    app.save_on_exit();
    let written = std::fs::read_to_string(&cfg_path).expect("config file written at exit");
    assert!(
        written.contains("/FromGui"),
        "the draft was not written at exit:\n{written}"
    );
}

#[tokio::test]
async fn a_slow_cover_download_does_not_block_navigation() {
    let (cfg, targets, _tmp) = fixtures().await;
    let base = cfg.servers[0].base_url.clone();
    let (tx_cmd, rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    // The mock answers this cover 5 seconds late; the job runs on the pool.
    let slow = format!("{base}/1/cover?delay=5");
    tx_cmd
        .send(Cmd::FetchCover { url: slow })
        .expect("slow cover");
    tx_cmd.send(Cmd::LoadRoot).expect("load root");

    let started = std::time::Instant::now();
    let root = tokio::time::timeout(Duration::from_secs(2), recv_non_cover(&mut rx_ev))
        .await
        .expect("root feed must arrive while the cover is still downloading");
    assert!(
        matches!(root, Ev::Root { .. }),
        "expected Root, got {root:?}"
    );
    assert!(
        started.elapsed() < Duration::from_secs(2),
        "navigation waited for the cover: {:?}",
        started.elapsed()
    );
}

#[tokio::test]
async fn navigating_away_cancels_an_unwanted_cover_job() {
    let (cfg, targets, _tmp) = fixtures().await;
    let base = cfg.servers[0].base_url.clone();
    let (tx_cmd, rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    let slow = format!("{base}/1/cover?delay=3");
    tx_cmd
        .send(Cmd::FetchCover { url: slow.clone() })
        .expect("slow");
    // The feed moved on; book 1's cover is no longer wanted.
    tx_cmd.send(Cmd::CoversWanted(vec![])).expect("unwanted");

    // The mock would answer after 3 seconds; the aborted job must never report it.
    let quiet = tokio::time::timeout(Duration::from_secs(4), rx_ev.recv()).await;
    assert!(
        quiet.is_err(),
        "the cancelled job delivered {:?} after the feed moved away",
        quiet.ok()
    );

    // A cover that is wanted again starts a fresh job.
    let url = format!("{base}/2/cover");
    tx_cmd
        .send(Cmd::CoversWanted(vec![url.clone()]))
        .expect("wanted");
    tx_cmd
        .send(Cmd::FetchCover { url: url.clone() })
        .expect("fetch");
    // The job reports its HTTP request first, then the cover; the request is not what
    // this test asserts, so skip it and take the cover.
    let ev = loop {
        let e = tokio::time::timeout(Duration::from_secs(5), rx_ev.recv())
            .await
            .expect("wanted cover arrives")
            .expect("event");
        if matches!(e, Ev::Http { .. }) {
            continue;
        }
        break e;
    };
    match ev {
        Ev::Cover { url: u, image } => {
            assert_eq!(u, url, "the wanted cover arrives");
            assert_eq!(
                image.size,
                [179, 250],
                "the cover scales to the default size"
            );
        }
        other => panic!("expected the wanted cover, got {other:?}"),
    }
}

/// The server dropdown's command: `Cmd::SelectServer` rebuilds the worker's client for
/// that config entry, so the next request goes to that server's address.
#[tokio::test]
async fn selecting_the_second_server_loads_its_root() {
    let (cfg, targets, _tmp) = fixtures().await;
    // A second mock server serves the same catalog, so only the request URL can tell
    // which client answered.
    let srv2 = start_mock_opds(MockOpdsConfig {
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
        root_path: "/api/v1/opds".to_string(),
    })
    .await
    .expect("second mock opds");
    let mut cfg = cfg;
    cfg.servers.push(ServerConfig {
        name: "Two".to_string(),
        base_url: format!("http://{}/api/v1/opds", srv2.addr),
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
    });
    let (tx_cmd, rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    tx_cmd.send(Cmd::SelectServer(1)).expect("send");
    match rx_ev.recv().await.expect("selection answer") {
        Ev::Info(msg) => assert_eq!(msg, "server Two selected", "{msg}"),
        other => panic!("expected server selection info, got {other:?}"),
    }

    tx_cmd.send(Cmd::LoadRoot).expect("send");
    // The command carries its HTTP request before its own event; the URL proves which
    // server the request hit.
    match rx_ev.recv().await.expect("http log") {
        Ev::Http { url, .. } => assert!(
            url.contains(&srv2.addr.to_string()),
            "the root request must hit the second server: {url}"
        ),
        other => panic!("expected Http, got {other:?}"),
    }
    match rx_ev.recv().await.expect("root feed") {
        Ev::Root { nav, shelves } => assert!(
            !nav.is_empty() && !shelves.is_empty(),
            "root from the second server: {nav:?} {shelves:?}"
        ),
        other => panic!("expected Root, got {other:?}"),
    }
}

/// The user's full flow: pick the second server's row in Settings, click Save;
/// the app must send `ApplyConfig` carrying that index, the worker must rebuild
/// its client for it, and the `LoadRoot` that follows must hit the second
/// server's address — the app's log line (`Ev::Http`) is the proof.
#[tokio::test]
async fn saving_with_the_second_row_selected_queries_the_second_server() {
    let (cfg, targets, _tmp) = fixtures().await;
    let srv2 = start_mock_opds(MockOpdsConfig {
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
        root_path: "/api/v1/opds".to_string(),
    })
    .await
    .expect("second mock opds");
    let mut cfg = cfg;
    cfg.servers.push(ServerConfig {
        name: "Two".to_string(),
        base_url: format!("http://{}/api/v1/opds", srv2.addr),
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
    });
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let mut app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;
    app.settings_open = true;
    app.settings_draft = cfg.clone();
    let ctx = egui::Context::default();
    // Settle the content-sized card, pick the second row, then Save.
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Two").expect("second row painted"),
    );
    let out = render(&ctx, &mut app, 1);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("Save painted"),
    );

    // Drain the Save commands (try_recv consumes them), assert the queue, then
    // re-send it in order so the worker runs ApplyConfig → LoadRoot → RefreshDevice.
    let mut queued = Vec::new();
    while let Ok(cmd) = rx_cmd.try_recv() {
        queued.push(cmd);
    }
    assert_eq!(
        queued,
        vec![
            Cmd::ApplyConfig(cfg.clone(), 1),
            Cmd::LoadRoot,
            Cmd::RefreshDevice,
        ],
        "Save carries the selected row's index"
    );

    // Hand the queue to a real worker: its HTTP record proves which server the
    // root request hit.
    for cmd in &queued {
        tx_cmd.send(cmd.clone()).expect("requeue");
    }
    let (tx_ev, mut rx_ev) = mpsc::channel(16);
    tokio::spawn(worker(cfg.clone(), targets, rx_cmd, tx_ev, tx_cmd.clone()));
    loop {
        match rx_ev.recv().await.expect("events") {
            Ev::Http { url, method, .. } if method == "GET" => {
                assert!(
                    url.contains(&srv2.addr.to_string()),
                    "the first request hit {url}, not the second server"
                );
                break;
            }
            Ev::Error(msg) => panic!("worker reported an error first: {msg}"),
            _ => {}
        }
    }
}

#[tokio::test]
async fn twin_names_in_one_upload_batch_get_their_own_files() {
    let (cfg, targets, tmp) = fixtures().await;
    let (tx_cmd, mut rx_cmd) = mpsc::unbounded_channel();
    let (tx_ev, mut rx_ev) = mpsc::channel(8);
    let mut app = app_with_drained_commands(&tx_cmd, &mut rx_cmd, &cfg).await;

    // Two staged books whose names differ only in device-reserved characters
    // sanitize to the same name; uploads replace same-named files, so the
    // batch must give the second one its own file.
    let staging = cfg.staging_dir();
    std::fs::create_dir_all(&staging).expect("staging");
    std::fs::write(staging.join("Twin?.epub"), b"PK first").expect("twin 1");
    std::fs::write(staging.join("Twin*.epub"), b"PK second").expect("twin 2");
    tokio::spawn(worker(cfg, targets, rx_cmd, tx_ev, tx_cmd.clone()));

    app.send(Cmd::RefreshDevice);
    match recv_non_cover(&mut rx_ev).await {
        Ev::DeviceStatus(_) => {}
        other => panic!("expected DeviceStatus, got {other:?}"),
    }

    app.send(Cmd::RescanStaging);
    match recv_non_cover(&mut rx_ev).await {
        Ev::Staged { files, .. } => assert_eq!(files.len(), 2, "both twins are staged"),
        other => panic!("expected Staged, got {other:?}"),
    }
    app.send(Cmd::UploadStaged(vec![0, 1], "/Books".to_string()));
    match recv_non_cover(&mut rx_ev).await {
        Ev::Uploaded { msg, .. } => assert!(msg.contains("uploaded 2 books"), "{msg}"),
        other => panic!("expected Uploaded, got {other:?}"),
    }
    // Scan order decides which twin keeps the plain name, so check the pair.
    let mut landed = vec![
        std::fs::read(tmp.path().join("Books/Twin-.epub")).expect("Twin-.epub"),
        std::fs::read(tmp.path().join("Books/Twin- (2).epub")).expect("Twin- (2).epub"),
    ];
    landed.sort();
    assert_eq!(landed, vec![b"PK first".to_vec(), b"PK second".to_vec()]);
}
