//! The command worker: one command at a time against the OPDS server, the Crosspoint
//! device, and the staging dir, answering each with the event the UI applies.
//!
//! The loop and the cover jobs live here; the command dispatch in `run`, the
//! conversion batch in `convert`, the staging scans and the device-listing refetch
//! in `staging`, and the event and message builders in `messages`.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::app::messages::{Cmd, Ev, StagedFile};
use crate::config::Config;
use crate::device::{DeviceClient, FileEntry};
use crate::opds::{Entry, OpdsClient};

mod convert;
mod messages;
mod run;
mod staging;

use self::run::run;
pub(crate) use self::staging::staged_stem;

/// Worker state: the lists the UI is showing, so index commands resolve.
#[derive(Default)]
pub struct WorkerState {
    books: Vec<Entry>,
    /// Index into `cfg.servers` for the selected server.
    active: usize,
    /// Staged files as the last scan saw them, so upload indexes resolve.
    staged: Vec<StagedFile>,
    /// Cached device folder listings (path -> children) for the tree.
    listings: HashMap<String, Vec<FileEntry>>,
    client: Option<DeviceClient>,
    /// The staged `.epub` names left in the running conversion, in staged order,
    /// the index in flight, the reports done so far, and the cancel request.
    /// `ConvertStaged` fills the queue and converts one book per command turn;
    /// the worker queues `Cmd::ConvertStep` to itself between books.
    convert_queue: Vec<String>,
    convert_pos: usize,
    convert_reports: Vec<(String, crate::epub::BookReport)>,
    convert_cancelled: bool,
    /// Shared with the running `optimize()` so a cancel stops the pipeline at a
    /// step boundary, mid-book, not just between books.
    convert_cancel: Arc<AtomicBool>,
}

/// The command channels threaded through `run` and `convert_book`.
pub(super) struct RunCtx<'a> {
    rx: &'a mut mpsc::UnboundedReceiver<Cmd>,
    tx: &'a mpsc::Sender<Ev>,
    cmd_tx: &'a mpsc::UnboundedSender<Cmd>,
}

/// Runs the command worker: OPDS + device clients against the configured servers.
/// `cmd_tx` lets the conversion loop queue `Cmd::ConvertStep` to itself between
/// books, so a `Cmd::CancelConvert` from the UI lands between two books.
pub async fn worker(
    cfg: Config,
    targets: Vec<SocketAddr>,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    tx: mpsc::Sender<Ev>,
    cmd_tx: mpsc::UnboundedSender<Cmd>,
) {
    let mut ctx = RunCtx {
        rx: &mut rx,
        tx: &tx,
        cmd_tx: &cmd_tx,
    };
    let mut cfg = cfg;
    let mut opds = match cfg.servers.first() {
        Some(s) => match OpdsClient::new(s) {
            Ok(c) => Some(c),
            Err(e) => {
                // A blank or bad `base_url` must not end the worker: the device and staging
                // commands keep answering, and the OPDS ones report the config problem.
                let _ = ctx.tx.send(Ev::Error(e.to_string())).await;
                None
            }
        },
        // No servers configured: an OPDS command reports it when one runs.
        None => None,
    };
    let mut state = WorkerState::default();
    // Cover downloads run as jobs on the runtime's thread pool; the command loop never
    // waits for them, so navigation stays responsive while thumbnails stream in.
    let mut jobs: HashMap<String, JoinHandle<()>> = HashMap::new();
    while let Some(cmd) = ctx.rx.recv().await {
        match cmd {
            Cmd::FetchCover { url } => {
                if jobs.contains_key(&url) {
                    continue;
                }
                let Some(client) = opds.clone() else {
                    // Nothing to fetch with: report the cover as missing so the row
                    // stops asking for it.
                    let _ = ctx.tx.send(Ev::NoCover { url }).await;
                    continue;
                };
                let size = cfg.cover_size();
                let tx = ctx.tx.clone();
                let job_url = url.clone();
                let handle = tokio::spawn(async move {
                    for ev in cover_event(client, job_url, size).await {
                        let _ = tx.send(ev).await;
                    }
                });
                jobs.insert(url, handle);
            }
            Cmd::CoversWanted(urls) => {
                for (u, handle) in &jobs {
                    if !urls.contains(u) {
                        handle.abort();
                    }
                }
                jobs.retain(|u, _| urls.contains(u));
            }
            cmd => {
                let started = std::time::Instant::now();
                let (ev, rec) = run(
                    &mut cfg, &targets, &mut opds, &mut state, &mut ctx, cmd, started,
                )
                .await;
                if let Some(r) = rec
                    && tx
                        .send(Ev::Http {
                            url: r.url,
                            method: r.method,
                            status: r.status,
                        })
                        .await
                        .is_err()
                {
                    break;
                }
                if ctx.tx.send(ev).await.is_err() {
                    break;
                }
            }
        }
    }
}

/// One cover job: fetch the bytes, then decode and scale off the runtime's worker threads.
/// Reports the HTTP request first, so the status bar's last request matches the cover
/// event that follows it.
async fn cover_event(client: OpdsClient, url: String, size: u32) -> Vec<Ev> {
    let started = std::time::Instant::now();
    let Ok(u) = url::Url::parse(&url) else {
        return vec![Ev::NoCover { url }];
    };
    let ev = match client.bytes(&u).await {
        Ok(bytes) => {
            let decoded =
                tokio::task::spawn_blocking(move || crate::covers::thumbnail(&bytes, size)).await;
            match decoded {
                Ok(Ok(image)) => Ev::Cover { url, image },
                _ => Ev::NoCover { url },
            }
        }
        Err(_) => Ev::NoCover { url },
    };
    let mut out: Vec<Ev> = Vec::new();
    if let Some(r) = client.last().filter(|r| r.at > started) {
        out.push(Ev::Http {
            url: r.url,
            method: r.method,
            status: r.status,
        });
    }
    out.push(ev);
    out
}
