//! Mock Crosspoint device server: UDP discovery on an ephemeral port plus the
//! HTTP file endpoints, backed by a directory that stands in for the SD card.

use anyhow::{Context as _, Result};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use xtesync::flag;
use xtesync::mock::start_mock_device;

#[tokio::main]
async fn main() -> Result<()> {
    xtesync::init_logging();
    let args: Vec<String> = std::env::args().collect();
    let root = PathBuf::from(flag(&args, "--root").unwrap_or_else(|| {
        std::env::temp_dir()
            .join("xtesync-mock-sd")
            .to_string_lossy()
            .to_string()
    }));
    std::fs::create_dir_all(root.join("Books")).context("creating Books")?;
    std::fs::create_dir_all(root.join("System Volume Information"))?;
    std::fs::create_dir_all(root.join("XTCache"))?;
    std::fs::create_dir_all(root.join(".crosspoint"))?;
    std::fs::write(root.join(".crosspoint/wifi.json"), "{}").context("writing credential store")?;

    let hostname = flag(&args, "--hostname").unwrap_or_else(|| "mockcrosspoint".to_string());
    // The discovery reply advertises `--ws-port`, the websocket upload port, exactly as a
    // real device does. A real device's web server is always on port 80, so the mock
    // binds `--addr`:`--http-port` with `--http-port` defaulting to 80; the override is
    // for a non-root manual run that cannot bind 80.
    let ws_port: u16 = match flag(&args, "--ws-port") {
        Some(s) => s.parse().context("--ws-port must be a number")?,
        None => 81,
    };
    let http_port: u16 = match flag(&args, "--http-port") {
        Some(s) => s.parse().context("--http-port must be a number")?,
        None => 80,
    };
    let show_hidden = args.iter().any(|a| a == "--show-hidden");
    // --addr is the interface the mock serves HTTP on, for manual tests against a
    // real app on the LAN. UDP always binds the wildcard address: the kernel only
    // delivers broadcast packets to sockets bound to 0.0.0.0, so binding the LAN
    // address would leave discovery broadcasts unread.
    let addr: IpAddr = match flag(&args, "--addr") {
        Some(s) => s.parse().context("--addr must be an IP address")?,
        None => IpAddr::V4(Ipv4Addr::LOCALHOST),
    };
    let udp_port: u16 = match flag(&args, "--udp-port") {
        Some(s) => s.parse().context("--udp-port must be a number")?,
        None => 0,
    };
    let (http_bind, udp_bind) = if args.iter().any(|a| a == "--addr") {
        (
            SocketAddr::new(addr, http_port),
            SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), udp_port),
        )
    } else {
        (xtesync::mock::mock_bind(), xtesync::mock::mock_bind())
    };

    let dev = start_mock_device(
        root.clone(),
        &hostname,
        show_hidden,
        http_bind,
        udp_bind,
        ws_port,
    )
    .await?;
    println!(
        "mock device http={} udp={} hostname={hostname} ws_port={} root={}",
        dev.http_addr,
        dev.udp_addr,
        dev.ws_port,
        root.display()
    );
    std::future::pending::<()>().await;
    Ok(())
}
