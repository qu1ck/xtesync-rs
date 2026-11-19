//! xtesync: OPDS browsing + Crosspoint device file management.

pub mod app;
pub mod config;
pub mod covers;
pub mod device;
pub mod discovery;
pub mod epub;
pub mod html;
pub mod http;
pub mod mock;
pub mod opds;
pub mod tree;
pub mod ui;

/// `--name VALUE` from an argv slice; `None` when the flag is absent or last.
pub fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1).cloned())
}

/// Debug logging on stderr: `RUST_LOG` wins if set, otherwise the xtesync crate logs
/// at debug, so discovery sends, replies, and mock traffic are visible from a
/// terminal launch without any env var.
pub fn init_logging() {
    let filter = tracing_subscriber::EnvFilter::from_default_env()
        .add_directive("xtesync=debug".parse().expect("default log filter"));
    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_writer(std::io::stderr)
        .init();
}
