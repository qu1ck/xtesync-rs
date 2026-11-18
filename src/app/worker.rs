//! The command worker: one command at a time against the OPDS server, the Crosspoint
//! device, and the staging dir, answering each with the event the UI applies.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::Path;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::app::messages::{Cmd, Ev, StagedFile};
use crate::app::paths::parent_of;
use crate::config::Config;
use crate::device::{DeviceClient, FileEntry};
use crate::discovery::resolve_device;
use crate::http::LastRequest;
use crate::opds::{Entry, OpdsClient};

/// Worker state: the lists the UI is showing, so index commands resolve.
#[derive(Default)]
pub struct WorkerState {
    books: Vec<Entry>,
    /// Staged files as the last scan saw them, so upload indexes resolve.
    staged: Vec<StagedFile>,
    /// Cached device folder listings (path -> children) for the tree.
    listings: HashMap<String, Vec<FileEntry>>,
    client: Option<DeviceClient>,
}

/// Runs the command worker: OPDS + device clients against the configured servers.
pub async fn worker(
    cfg: Config,
    targets: Vec<SocketAddr>,
    mut rx: mpsc::UnboundedReceiver<Cmd>,
    tx: mpsc::Sender<Ev>,
) {
    let mut cfg = cfg;
    let mut opds = match OpdsClient::new(&cfg.opds) {
        Ok(c) => Some(c),
        Err(e) => {
            // A blank or bad `base_url` must not end the worker: the device and staging
            // commands keep answering, and the OPDS ones report the config problem.
            let _ = tx.send(Ev::Error(e.to_string())).await;
            None
        }
    };
    let mut state = WorkerState::default();
    // Cover downloads run as jobs on the runtime's thread pool; the command loop never
    // waits for them, so navigation stays responsive while thumbnails stream in.
    let mut jobs: HashMap<String, JoinHandle<()>> = HashMap::new();
    while let Some(cmd) = rx.recv().await {
        match cmd {
            Cmd::FetchCover { url } => {
                if jobs.contains_key(&url) {
                    continue;
                }
                let Some(client) = opds.clone() else {
                    // Nothing to fetch with: report the cover as missing so the row
                    // stops asking for it.
                    let _ = tx.send(Ev::NoCover { url }).await;
                    continue;
                };
                let size = cfg.cover_size();
                let tx = tx.clone();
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
                let (ev, rec) = run(&mut cfg, &targets, &mut opds, &mut state, cmd, started).await;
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
                if tx.send(ev).await.is_err() {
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

/// Builds `Ev::Feed` from a fetched feed: its URL, paging links, and the advertised totals.
fn feed_event(title: String, url: &url::Url, feed: crate::opds::Feed) -> Ev {
    let next = feed.page_link("next").map(|l| l.href.clone());
    let prev = feed.page_link("prev").map(|l| l.href.clone());
    let total = feed.total;
    let per_page = feed.per_page;
    Ev::Feed {
        title,
        url: url.as_str().to_string(),
        books: feed.entries,
        next,
        prev,
        total,
        per_page,
    }
}
/// The fresher of the two clients' last-request records, when this command made one. The
/// record's completion time is compared with `started`, so a command that sent no request
/// (staging scans, `ApplyConfig`) never reports the previous command's URL.
fn freshest(
    opds: Option<&OpdsClient>,
    device: Option<&DeviceClient>,
    started: std::time::Instant,
) -> Option<LastRequest> {
    let opds = opds.and_then(OpdsClient::last);
    let device = device.and_then(DeviceClient::last);
    let best = match (opds, device) {
        (Some(a), Some(b)) => Some(if a.at > b.at { a } else { b }),
        (a, b) => a.or(b),
    };
    best.filter(|r| r.at > started)
}

/// The staging dir's files, sorted by name; a missing dir scans as empty, and
/// subdirectories are skipped (the staging dir is flat).
fn scan_staging(dir: &Path) -> std::io::Result<Vec<StagedFile>> {
    let mut files = Vec::new();
    if dir.exists() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                files.push(StagedFile {
                    name: entry.file_name().to_string_lossy().to_string(),
                    size: entry.metadata()?.len(),
                });
            }
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}
/// Scans the staging dir and caches the result for the index-based commands
/// (`UploadStaged` resolves its ticked rows against this list).
fn rescan(cfg: &Config, state: &mut WorkerState) -> std::io::Result<Vec<StagedFile>> {
    let files = scan_staging(&cfg.staging_dir())?;
    state.staged = files.clone();
    Ok(files)
}
/// Refetches `path` after a device mutation and caches it, so an expanded folder
/// repaints. `note` is the mutation's own message, used when the listing fails.
async fn refetch_listing(
    client: &DeviceClient,
    listings: &mut HashMap<String, Vec<FileEntry>>,
    path: &str,
    note: String,
) -> Ev {
    match client.list(path).await {
        Ok(files) => {
            listings.insert(path.to_string(), files.clone());
            Ev::DeviceFiles {
                path: path.to_string(),
                files,
            }
        }
        Err(e) => Ev::Info(format!("{note}; listing {path} failed: {e}")),
    }
}

/// The batch summary shared by the download and upload commands: all ok → `ok(n)`,
/// all failed → the joined failures, partial → `"{n} {word}, {f} failed: …"`.
fn batch_msg(
    done: &[String],
    fails: &[String],
    word: &str,
    ok: impl Fn(usize) -> String,
) -> String {
    match (done.len(), fails.len()) {
        (n, 0) => ok(n),
        (0, _) => fails.join("; "),
        (n, f) => format!("{n} {word}, {f} failed: {}", fails.join("; ")),
    }
}

async fn run(
    cfg: &mut Config,
    targets: &[SocketAddr],
    opds: &mut Option<OpdsClient>,
    state: &mut WorkerState,
    cmd: Cmd,
    started: std::time::Instant,
) -> (Ev, Option<LastRequest>) {
    // The commands that need the server report the config problem when there is none,
    // so a blank `base_url` leaves the device and staging paths working.
    macro_rules! opds_client {
        () => {
            match opds.as_mut() {
                Some(c) => c,
                None => return (Ev::Error("no OPDS server configured".to_string()), None),
            }
        };
    }
    macro_rules! device_client {
        () => {
            match state.client.as_ref() {
                Some(c) => c,
                None => return (Ev::Warn("no device resolved".to_string()), None),
            }
        };
    }
    let ev = match cmd {
        // Cover jobs never reach `run`; the worker loop dispatches them to the pool.
        Cmd::FetchCover { .. } | Cmd::CoversWanted(_) => {
            Ev::Warn("cover jobs are dispatched by the worker loop".to_string())
        }
        Cmd::LoadRoot => {
            let opds = opds_client!();
            match opds.browse().await {
                Ok((nav, shelves)) => Ev::Root { nav, shelves },
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::OpenFeed { url, title } => {
            let opds = opds_client!();
            match url::Url::parse(&url) {
                Ok(u) => match opds.feed(&u).await {
                    Ok(feed) => {
                        state.books = feed.entries.clone();
                        feed_event(title, &u, feed)
                    }
                    Err(e) => Ev::Error(e.to_string()),
                },
                Err(e) => Ev::Error(format!("bad feed url {url}: {e}")),
            }
        }
        Cmd::Search(q) => {
            let opds = opds_client!();
            match opds.search(&q).await {
                Ok((u, feed)) => {
                    state.books = feed.entries.clone();
                    feed_event(format!("Search: {q}"), &u, feed)
                }
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::RescanStaging => match rescan(cfg, state) {
            Ok(files) => Ev::Staged {
                files,
                msg: String::new(),
            },
            Err(e) => Ev::Error(format!("scanning staging dir failed: {e}")),
        },
        Cmd::DownloadSelected(idxs) => {
            let opds = opds_client!();
            if idxs.is_empty() {
                return (Ev::Warn("no books selected".to_string()), None);
            }
            let mut done: Vec<String> = Vec::new();
            let mut fails: Vec<String> = Vec::new();
            for i in idxs {
                let Some(entry) = state.books.get(i).cloned() else {
                    fails.push(format!("no book at index {i}"));
                    continue;
                };
                match opds.download(&entry, &cfg.staging_dir()).await {
                    Ok(path) => done.push(format!("{}", path.display())),
                    Err(e) => fails.push(format!("{}: {e}", entry.title)),
                }
            }
            let files = match rescan(cfg, state) {
                Ok(f) => f,
                Err(e) => return (Ev::Error(format!("scanning staging dir failed: {e}")), None),
            };
            let msg = batch_msg(&done, &fails, "downloaded", |n| {
                format!("downloaded {n} books to staging: {}", done.join(", "))
            });
            if done.is_empty() {
                return (Ev::Error(msg), None);
            }
            Ev::Staged { files, msg }
        }
        Cmd::ConvertStaged => match rescan(cfg, state) {
            Ok(files) => Ev::Staged {
                files,
                msg: "conversion is not implemented".to_string(),
            },
            Err(e) => Ev::Error(format!("scanning staging dir failed: {e}")),
        },
        Cmd::ClearStaging => {
            let dir = cfg.staging_dir();
            let mut removed = 0usize;
            let mut fails: Vec<String> = Vec::new();
            if dir.exists()
                && let Ok(rd) = std::fs::read_dir(&dir)
            {
                for entry in rd.flatten() {
                    if let Ok(t) = entry.file_type()
                        && t.is_file()
                    {
                        match std::fs::remove_file(entry.path()) {
                            Ok(()) => removed += 1,
                            Err(e) => {
                                fails.push(format!("{}: {e}", entry.file_name().to_string_lossy()))
                            }
                        }
                    }
                }
            }
            let files = match rescan(cfg, state) {
                Ok(f) => f,
                Err(e) => return (Ev::Error(format!("scanning staging dir failed: {e}")), None),
            };
            let msg = if fails.is_empty() {
                format!("cleared {removed} staged books")
            } else {
                format!(
                    "{removed} deleted, {} failed: {}",
                    fails.len(),
                    fails.join("; ")
                )
            };
            Ev::Staged { files, msg }
        }
        Cmd::UploadStaged(idxs, dest) => {
            let client = device_client!();
            if idxs.is_empty() {
                return (Ev::Warn("no staged books selected".to_string()), None);
            }
            let mut done: Vec<String> = Vec::new();
            let mut fails: Vec<String> = Vec::new();
            for i in idxs {
                let Some(f) = state.staged.get(i).cloned() else {
                    fails.push(format!("no staged file at index {i}"));
                    continue;
                };
                let local = cfg.staging_dir().join(&f.name);
                if !local.is_file() {
                    fails.push(format!("{} is not staged", f.name));
                    continue;
                }
                match client.upload(&local, &dest, true).await {
                    Ok(msg) => done.push(format!("{} ({msg})", f.name)),
                    Err(e) => fails.push(format!("upload of {} failed: {e}", f.name)),
                }
            }
            let msg = batch_msg(&done, &fails, "uploaded", |n| {
                format!("uploaded {n} books to {dest}: {}", done.join(", "))
            });
            if done.is_empty() {
                return (Ev::Error(msg), None);
            }
            // Refetch the destination so an expanded folder repaints with the uploads.
            match client.list(&dest).await {
                Ok(files) => {
                    state.listings.insert(dest.clone(), files.clone());
                    Ev::Uploaded { dest, files, msg }
                }
                Err(e) => Ev::Warn(format!("{msg}; listing {dest} failed: {e}")),
            }
        }
        Cmd::RefreshDevice => {
            match resolve_device(cfg, targets, std::time::Duration::from_millis(1500)).await {
                Ok(r) => {
                    // The device's web server listens on the advertised ws_port, not
                    // the default HTTP port.
                    let base = format!("{}:{}", r.host, r.ws_port);
                    match DeviceClient::new(&base) {
                        Ok(client) => {
                            state.client = Some(client);
                            match state.client.as_ref().unwrap().status().await {
                                Ok(s) => Ev::DeviceStatus(s),
                                Err(e) => Ev::Error(format!("{base} status failed: {e}")),
                            }
                        }
                        Err(e) => Ev::Error(e.to_string()),
                    }
                }
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::DeviceList(path) => {
            let client = device_client!();
            match client.list(&path).await {
                Ok(files) => {
                    state.listings.insert(path.clone(), files.clone());
                    Ev::DeviceFiles { path, files }
                }
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::DeviceDownload(path) => {
            let client = device_client!();
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            match client.download(&path, &cfg.staging_dir()).await {
                Ok(p) => Ev::Info(format!("downloaded {name} -> {}", p.display())),
                Err(e) => Ev::Error(format!("download of {name} failed: {e}")),
            }
        }
        Cmd::DeviceDelete(path) => {
            let client = device_client!();
            match client.delete(std::slice::from_ref(&path)).await {
                Ok(()) => {
                    // Refetch the parent so the tree shows the folder without the file.
                    let parent = parent_of(&path);
                    refetch_listing(
                        client,
                        &mut state.listings,
                        &parent,
                        format!("deleted {path}"),
                    )
                    .await
                }
                Err(e) => Ev::Error(format!("delete of {path} failed: {e}")),
            }
        }
        Cmd::DeviceMkdir(parent, name) => {
            let client = device_client!();
            match client.mkdir(&parent, &name).await {
                Ok(()) => {
                    // Refetch the parent so the new folder shows in the tree.
                    refetch_listing(
                        client,
                        &mut state.listings,
                        &parent,
                        format!("created {name}"),
                    )
                    .await
                }
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::ApplyConfig(new_cfg) => {
            *cfg = new_cfg;
            match OpdsClient::new(&cfg.opds) {
                Ok(c) => *opds = Some(c),
                Err(e) => {
                    // The old client goes, so the next OPDS command reports the bad
                    // config; the device and staging paths keep working.
                    *opds = None;
                    return (Ev::Error(format!("settings: {e}")), None);
                }
            }
            Ev::Info("settings applied".to_string())
        }
    };
    (ev, freshest(opds.as_ref(), state.client.as_ref(), started))
}
