//! UDP discovery against the mock Crosspoint device.

use std::net::SocketAddr;
use std::time::Duration;

use tempfile::TempDir;

use xtesync::config::Config;
use xtesync::discovery::{DISCOVERY_PORT, HELLO, Via, discover, parse_reply, resolve_device};
use xtesync::mock::start_mock_device;

fn mock_sd_root() -> TempDir {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::create_dir_all(tmp.path().join("Books")).expect("Books");
    tmp
}

#[tokio::test]
async fn hello_reply_yields_hostname_and_websocket_port() {
    let tmp = mock_sd_root();
    let dev = start_mock_device(
        tmp.path().to_path_buf(),
        "mockx4",
        false,
        xtesync::mock::mock_bind(),
        xtesync::mock::mock_bind(),
    )
    .await
    .expect("mock device");
    let targets = [SocketAddr::from(([127, 0, 0, 1], dev.udp_addr.port()))];
    let found = discover(&targets, Duration::from_millis(1000))
        .await
        .expect("discover");
    assert_eq!(found.len(), 1, "exactly one mock device should answer");
    assert_eq!(found[0].hostname, "mockx4");
    assert_eq!(
        found[0].ws_port,
        dev.http_addr.port(),
        "the reply advertises the mock's bound HTTP port"
    );
    assert_eq!(
        found[0].ip,
        "127.0.0.1".parse::<std::net::IpAddr>().expect("loopback")
    );
}

#[tokio::test]
async fn discovery_times_out_when_nothing_answers() {
    // Port 59999 on loopback has no listener.
    let targets = [SocketAddr::from(([127, 0, 0, 1], 59999))];
    let found = discover(&targets, Duration::from_millis(200))
        .await
        .expect("discover");
    assert!(found.is_empty(), "no device should be found");
}

#[tokio::test]
async fn discovered_device_beats_manual_host() {
    let tmp = mock_sd_root();
    let dev = start_mock_device(
        tmp.path().to_path_buf(),
        "mockx4",
        false,
        xtesync::mock::mock_bind(),
        xtesync::mock::mock_bind(),
    )
    .await
    .expect("mock device");
    let mut cfg = Config::default();
    cfg.device.manual_host = "192.168.4.1".to_string();
    let targets = [SocketAddr::from(([127, 0, 0, 1], dev.udp_addr.port()))];
    let r = resolve_device(&cfg, &targets, Duration::from_millis(1000))
        .await
        .expect("resolve");
    assert_eq!(r.via, Via::Discovery);
    assert_eq!(r.host, "127.0.0.1");
    assert_eq!(r.ws_port, dev.http_addr.port());
}

#[tokio::test]
async fn manual_host_is_used_when_discovery_finds_nothing() {
    let mut cfg = Config::default();
    cfg.device.manual_host = "192.168.4.1".to_string();
    // Loopback target: no listener, so discovery cannot reach a real LAN device.
    let targets = [SocketAddr::from(([127, 0, 0, 1], 59999))];
    let r = resolve_device(&cfg, &targets, Duration::from_millis(200))
        .await
        .expect("resolve");
    assert_eq!(r.via, Via::Manual);
    assert_eq!(r.host, "192.168.4.1");
    assert_eq!(r.ws_port, 81);
}

#[tokio::test]
async fn resolve_fails_without_device_or_manual_host() {
    let cfg = Config::default();
    let targets = [SocketAddr::from(([127, 0, 0, 1], 59999))];
    let err = resolve_device(&cfg, &targets, Duration::from_millis(200))
        .await
        .expect_err("must fail");
    assert!(err.to_string().contains("manual_host"), "{err}");
}

#[tokio::test]
async fn manual_host_with_port_is_used_verbatim() {
    let mut cfg = Config::default();
    cfg.device.manual_host = "crosspoint.local:8080".to_string();
    let targets = [SocketAddr::from(([127, 0, 0, 1], 59999))];
    let r = resolve_device(&cfg, &targets, Duration::from_millis(200))
        .await
        .expect("resolve");
    assert_eq!(r.via, Via::Manual);
    assert_eq!(r.host, "crosspoint.local");
    assert_eq!(r.ws_port, 8080);
}

#[tokio::test]
async fn reply_is_rejected_when_payload_is_not_hello() {
    // The mock device answers `hello`; anything else gets no reply.
    assert!(parse_reply("crosspoint (on mockx4);81").is_some());
    assert!(parse_reply("garbage").is_none());
    assert_eq!(DISCOVERY_PORT, 8134);
    assert_eq!(HELLO, "hello");
}
