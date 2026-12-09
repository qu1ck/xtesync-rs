//! The command worker: one command at a time against the OPDS server, the Crosspoint
//! device, and the staging dir, answering each with the event the UI applies.
//!
//! The loop and the cover and discovery jobs live here; the command dispatch in `run`,
//! the conversion batch in `convert`, the staging scans and the device-listing refetch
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
use crate::discovery::resolve_device;
use crate::opds::{Entry, OpdsClient};

mod convert;
mod messages;
mod run;
mod staging;

use self::run::run;
pub(crate) use self::staging::staged_stem;

/// How long discovery waits for a device to answer UDP `hello` before falling
/// back to `device.manual_host`.
const DISCOVERY_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(1500);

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
    /// The in-flight (or finished but unapplied) discovery job's handle. A device
    /// command takes it and awaits it when one is present, so it always runs
    /// against the client the job resolved rather than reporting "no device
    /// resolved" while the UDP timeout is still burning.
    discovery: Option<JoinHandle<Option<DeviceClient>>>,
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

/// The commands that act against the device: they run on the client the discovery
/// job resolves, so one that arrives while a job is in flight waits for the
/// handle instead of reporting "no device resolved".
fn needs_device(cmd: &Cmd) -> bool {
    matches!(
        cmd,
        Cmd::DeviceList(_)
            | Cmd::DeviceDownload(_)
            | Cmd::DeviceDelete(_)
            | Cmd::DeviceMkdir(..)
            | Cmd::UploadStaged(..)
    )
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
            Cmd::RefreshDevice => {
                // Discovery is a job, not a command turn: the UDP timeout burns
                // on the pool while the loop keeps answering staging and OPDS
                // commands. The job reports its own events; the resolved client
                // rides back on the handle for the device commands that need it.
                let handle =
                    tokio::spawn(discovery_job(cfg.clone(), targets.clone(), ctx.tx.clone()));
                state.discovery = Some(handle);
            }
            cmd => {
                // A device command acts against the client the discovery job
                // resolves: when a job is in flight — or finished without a
                // device command having picked it up — the command takes the
                // handle and waits for it, the wait the sequential loop used to
                // impose on every command.
                let mut started = std::time::Instant::now();
                if needs_device(&cmd)
                    && let Some(handle) = state.discovery.take()
                {
                    if let Ok(client) = handle.await {
                        state.client = client;
                    }
                    // The job's own requests predate this command's work, so the
                    // record the command reports starts after the wait.
                    started = std::time::Instant::now();
                }
                let (ev, rec) = run(&mut cfg, &mut opds, &mut state, &mut ctx, cmd, started).await;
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

/// One discovery job: resolve the device, probe its status, and report both straight
/// to the UI — the events leave from here, not from the command loop, so a slow UDP
/// timeout never holds the loop up. The resolved client rides back on the join
/// handle; the device commands pick it up from there.
async fn discovery_job(
    cfg: Config,
    targets: Vec<SocketAddr>,
    tx: mpsc::Sender<Ev>,
) -> Option<DeviceClient> {
    let started = std::time::Instant::now();
    let resolved = match resolve_device(&cfg, &targets, DISCOVERY_TIMEOUT).await {
        Ok(r) => r,
        Err(e) => {
            let _ = tx.send(Ev::Error(e.to_string())).await;
            return None;
        }
    };
    // The device web server answers on the HTTP port: 80 for a real device,
    // the port a mock reply reports after MOCK_MARKER. The websocket port in
    // the reply is never part of the base.
    let base = format!("{}:{}", resolved.host, resolved.http_port);
    let client = match DeviceClient::new(&base) {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Ev::Error(e.to_string())).await;
            return None;
        }
    };
    match client.status().await {
        Ok(s) => {
            // The status request is this job's record, reported ahead of the
            // event it answers, the way the command loop reports every command.
            if let Some(r) = client.last().filter(|r| r.at > started) {
                let _ = tx
                    .send(Ev::Http {
                        url: r.url,
                        method: r.method,
                        status: r.status,
                    })
                    .await;
            }
            let _ = tx.send(Ev::DeviceStatus(s)).await;
        }
        Err(e) => {
            let _ = tx
                .send(Ev::Error(format!("{base} status failed: {e}")))
                .await;
        }
    }
    Some(client)
}
