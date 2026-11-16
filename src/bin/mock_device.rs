//! Mock Crosspoint device server: UDP discovery on an ephemeral port plus the
//! HTTP file endpoints, backed by a directory that stands in for the SD card.

use anyhow::{Context as _, Result};
use std::path::PathBuf;

use xtesync::mock::start_mock_device;

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main]
async fn main() -> Result<()> {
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
    let ws_port: u16 = flag(&args, "--ws-port")
        .map(|s| s.parse())
        .context("--ws-port must be a number")?
        .unwrap_or(81);
    let show_hidden = args.iter().any(|a| a == "--show-hidden");

    let dev = start_mock_device(root.clone(), &hostname, ws_port, show_hidden).await?;
    println!(
        "mock device http={} udp={} hostname={hostname} ws_port={ws_port} root={}",
        dev.http_addr,
        dev.udp_addr,
        root.display()
    );
    std::future::pending::<()>().await;
    Ok(())
}
