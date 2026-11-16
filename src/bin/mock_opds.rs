//! Mock OPDS server: a small Calibre-style catalog (root, shelves, books, search,
//! EPUB downloads) behind HTTP Basic auth, served under `/api/v1/opds`.

use anyhow::Result;

use xtesync::mock::{MockOpdsConfig, start_mock_opds};

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

#[tokio::main]
async fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().collect();
    let cfg = MockOpdsConfig {
        username: flag(&args, "--username").unwrap_or_else(|| "mockuser".to_string()),
        password: flag(&args, "--password").unwrap_or_else(|| "mockpass".to_string()),
        root_path: flag(&args, "--root-path").unwrap_or_else(|| "/api/v1/opds".to_string()),
    };
    let server = start_mock_opds(cfg.clone()).await?;
    println!(
        "mock opds base_url=http://{}/{} username={} password={}",
        server.addr,
        cfg.root_path.trim_start_matches('/'),
        cfg.username,
        cfg.password
    );
    std::future::pending::<()>().await;
    Ok(())
}
