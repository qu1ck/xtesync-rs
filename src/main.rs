//! xtesync entry point: GUI app, plus `--smoke` for a headless self-check.

use anyhow::{Context as _, Result, anyhow, bail};
use armas::ext::ArmasContextExt;
use std::net::SocketAddr;
use std::time::Duration;

use xtesync::app::{App, worker};
use xtesync::config::{Config, ServerConfig};
use xtesync::device::DeviceClient;
use xtesync::discovery::{DISCOVERY_PORT, Via, broadcast_targets, discover, resolve_device};
use xtesync::flag;
use xtesync::mock::{MockOpdsConfig, start_mock_device, start_mock_opds};
use xtesync::opds::OpdsClient;

fn main() -> Result<()> {
    xtesync::init_logging();
    let args: Vec<String> = std::env::args().collect();
    let rt = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .context("starting tokio runtime")?;

    if args.iter().any(|a| a == "--smoke") {
        return rt.block_on(smoke());
    }
    if args.iter().any(|a| a == "--discover") {
        return rt.block_on(discover_cli());
    }
    let mut cfg = Config::load_or_create()?;
    if let Some(host) = flag(&args, "--device") {
        cfg.device.manual_host = host;
    }
    // `--opds/--user/--pass` edit the first server, added when the config has none.
    if cfg.servers.is_empty() {
        cfg.servers.push(ServerConfig::default());
    }
    if let Some(url) = flag(&args, "--opds") {
        cfg.servers[0].base_url = url;
    }
    if let Some(user) = flag(&args, "--user") {
        cfg.servers[0].username = user;
    }
    if let Some(pass) = flag(&args, "--pass") {
        cfg.servers[0].password = pass;
    }

    // QA hook: `--quit-after SECS` closes the window on a timer, so a run without a
    // window manager (Xvfb) can exercise the real shutdown path, where eframe calls
    // `on_exit` and the config file is written.
    let quit_at = flag(&args, "--quit-after")
        .and_then(|s| s.parse::<f64>().ok())
        .map(|secs| std::time::Instant::now() + std::time::Duration::from_secs_f64(secs));

    let (tx_cmd, rx_cmd) = tokio::sync::mpsc::unbounded_channel::<xtesync::app::Cmd>();
    let (tx_ev, rx_ev) = tokio::sync::mpsc::channel::<xtesync::app::Ev>(32);
    rt.spawn(worker(
        cfg.clone(),
        broadcast_targets(DISCOVERY_PORT),
        rx_cmd,
        tx_ev,
        tx_cmd.clone(),
    ));
    let app_cfg = cfg.clone();
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1150.0, 720.0]),
        // Vulkan renderer via wgpu; wgpu falls back to lavapipe (software Vulkan)
        // when no hardware ICD is usable.
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };
    eframe::run_native(
        "xtesync",
        options,
        Box::new(move |cc| {
            cc.egui_ctx.set_armas_theme(if app_cfg.dark_theme() {
                armas::prelude::Theme::dark()
            } else {
                armas::prelude::Theme::light()
            });
            let mut app = App::new(tx_cmd, rx_ev, app_cfg);
            app.quit_after = quit_at;
            Ok(Box::new(app))
        }),
    )
    .map_err(|e| anyhow!("eframe failed: {e}"))?;
    Ok(())
}

/// Prints every Crosspoint device that answers UDP `hello` on the discovery port.
async fn discover_cli() -> Result<()> {
    let found = xtesync::discovery::discover(
        &xtesync::discovery::broadcast_targets(xtesync::discovery::DISCOVERY_PORT),
        Duration::from_secs(3),
    )
    .await?;
    for d in &found {
        match d.http_port {
            Some(p) => println!(
                "discovered mock ip={} hostname={} ws_port={} http_port={}",
                d.ip, d.hostname, d.ws_port, p
            ),
            None => println!(
                "discovered ip={} hostname={} ws_port={} (http port {})",
                d.ip,
                d.hostname,
                d.ws_port,
                xtesync::discovery::HTTP_PORT
            ),
        }
    }
    if found.is_empty() {
        println!(
            "no Crosspoint device answered UDP hello on port {}",
            xtesync::discovery::DISCOVERY_PORT
        );
    }
    Ok(())
}

/// Headless self-check: mock device + mock OPDS in-process, exercising discovery,
/// device file ops, and OPDS browse/search/download. Run with `xvfb-run -a cargo run -- --smoke`.
async fn smoke() -> Result<()> {
    let root = std::env::temp_dir().join("xtesync-smoke-sd");
    std::fs::create_dir_all(root.join("Books")).context("creating mock SD Books folder")?;
    // The mock advertises a websocket upload port that is neither 80 nor its own HTTP
    // port, so the smoke run proves discovery never turns that port into the HTTP base.
    let ws_port: u16 = 8135;
    let dev = start_mock_device(
        root.clone(),
        "smokex4",
        false,
        xtesync::mock::mock_bind(),
        xtesync::mock::mock_bind(),
        ws_port,
    )
    .await?;
    let targets = [SocketAddr::from(([127, 0, 0, 1], dev.udp_addr.port()))];
    let found = discover(&targets, Duration::from_secs(2)).await?;
    let device = found
        .first()
        .context("no mock device answered UDP `hello`")?;
    println!(
        "discovered {} at {} (ws_port {}, mock http_port {:?}), bound http {}",
        device.hostname, device.ip, device.ws_port, device.http_port, dev.http_addr
    );
    if device.hostname != "smokex4"
        || device.ws_port != ws_port
        || device.http_port != Some(dev.http_addr.port())
    {
        bail!("unexpected discovery reply: {device:?}");
    }

    // The mock reports its bound HTTP port after MOCK_MARKER, so plain discovery reaches
    // it; a real device, which reports no HTTP port, resolves to 80. The advertised
    // websocket port must never become part of the base.
    let r = resolve_device(&Config::default(), &targets, Duration::from_secs(2)).await?;
    if r.host != "127.0.0.1"
        || r.http_port != dev.http_addr.port()
        || r.ws_port != Some(ws_port)
        || r.via != Via::Discovery
    {
        bail!(
            "discovery resolved HTTP to {}:{} (ws {:?} via {:?})",
            r.host,
            r.http_port,
            r.ws_port,
            r.via
        );
    }

    let client = DeviceClient::new(&format!("{}:{}", r.host, r.http_port))?;
    let status = client.status().await?;
    println!(
        "device status: {} fw {} mode {}",
        status.device, status.version, status.mode
    );
    let names: Vec<String> = client
        .list("/Books")
        .await?
        .iter()
        .map(|f| f.name.clone())
        .collect();
    println!("list /Books: {names:?}");
    let local = root.join("Smoke.epub");
    std::fs::write(&local, b"PKsmoke bytes").context("writing smoke epub")?;
    let msg = client.upload(&local, "/Books", false).await?;
    println!("upload: {msg}");
    let names: Vec<String> = client
        .list("/Books")
        .await?
        .iter()
        .map(|f| f.name.clone())
        .collect();
    println!("after upload: {names:?}");
    client.delete(&["/Books/Smoke.epub".to_string()]).await?;
    println!("deleted /Books/Smoke.epub");

    let srv = start_mock_opds(MockOpdsConfig {
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
        root_path: "/api/v1/opds".to_string(),
    })
    .await?;
    let opds_cfg = ServerConfig {
        name: "Mock".to_string(),
        base_url: format!("http://{}/api/v1/opds", srv.addr),
        username: "mockuser".to_string(),
        password: "mockpass".to_string(),
    };
    let opds = OpdsClient::new(&opds_cfg)?;
    let (nav, shelves) = opds.browse().await?;
    println!(
        "opds root: {} nav entries, shelves {:?}",
        nav.len(),
        shelves.iter().map(|s| s.title.clone()).collect::<Vec<_>>()
    );
    let hits = opds.search("dune").await?.1;
    let first = hits.entries.first().context("search found no book")?;
    println!(
        "search dune: {} hits, first {}",
        hits.entries.len(),
        first.title
    );
    let path = opds
        .download(first, &std::env::temp_dir().join("xtesync-smoke-epub"))
        .await?;
    println!(
        "downloaded {} ({} bytes)",
        path.display(),
        std::fs::metadata(&path)?.len()
    );
    Ok(())
}
