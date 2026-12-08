//! The command worker: one command at a time against the OPDS server, the Crosspoint
//! device, and the staging dir, answering each with the event the UI applies.

use std::collections::{HashMap, HashSet};
use std::net::SocketAddr;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::app::messages::{Cmd, Ev, StagedFile};
use crate::app::paths::parent_of;
use crate::config::Config;
use crate::device::{DeviceClient, FileEntry, sanitize_device_name, unique_device_name};
use crate::discovery::resolve_device;
use crate::http::LastRequest;
use crate::opds::{Entry, OpdsClient};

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
struct RunCtx<'a> {
    rx: &'a mut mpsc::UnboundedReceiver<Cmd>,
    tx: &'a mpsc::Sender<Ev>,
    cmd_tx: &'a mpsc::UnboundedSender<Cmd>,
}

/// Awaits one book's transfer while the command channel is drained:
/// `Cmd::CancelTransfer` sets `cancelled` — the book in flight finishes (a
/// dropped download or upload future would abandon its transfer mid-byte, and
/// the upload is one multipart POST the device could leave half-written) and
/// the batch stops before the next book; any other command goes back into the
/// channel for the command loop. A closed channel ends the wait with the
/// transfer's own result.
async fn drain_for_cancel<T>(
    ctx: &mut RunCtx<'_>,
    cancelled: &mut bool,
    work: impl Future<Output = T>,
) -> T {
    tokio::pin!(work);
    loop {
        tokio::select! {
            r = &mut work => return r,
            c = ctx.rx.recv() => {
                match c {
                    Some(Cmd::CancelTransfer) => *cancelled = true,
                    Some(other) => {
                        let _ = ctx.cmd_tx.send(other);
                    }
                    None => return work.await,
                }
            }
        }
    }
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

/// The staged name without its format extension: `A.fb2` → `A`, `A.epub` → `A`.
/// Output names (`{stem}.opt.epub`) and the summary modal both need it.
pub(crate) fn staged_stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for ext in [".epub", ".fb2"] {
        if lower.ends_with(ext) {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name.to_string()
}

/// The staging dir's files, sorted by name; a missing dir scans as empty, and
/// subdirectories are skipped (the staging dir is flat).
fn scan_staging(dir: &Path) -> std::io::Result<Vec<StagedFile>> {
    let mut files = Vec::new();
    if dir.exists() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                // The download manifest is collision bookkeeping, not a staged book.
                if entry.file_name() == crate::opds::client::DOWNLOAD_MANIFEST {
                    continue;
                }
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

/// A batch's per-book lines in one string: at most three of them, then a
/// `+N more` count. A notification listing every book of a long batch would be
/// a wall of text; the summary's own counts already carry the result.
fn join_books(items: &[String], sep: &str) -> String {
    const MAX_LISTED: usize = 3;
    if items.len() <= MAX_LISTED {
        return items.join(sep);
    }
    format!(
        "{} +{} more",
        items[..MAX_LISTED].join(sep),
        items.len() - MAX_LISTED
    )
}

/// The batch summary shared by the download and upload commands: all ok → `ok(n)`,
/// all failed → the joined failures, partial → `"{n} {word}, {f} failed: …"`.
/// Book lists are abbreviated by [`join_books`].
fn batch_msg(
    done: &[String],
    fails: &[String],
    word: &str,
    ok: impl Fn(usize) -> String,
) -> String {
    match (done.len(), fails.len()) {
        (n, 0) => ok(n),
        (0, _) => join_books(fails, "; "),
        (n, f) => format!("{n} {word}, {f} failed: {}", join_books(fails, "; ")),
    }
}

/// The summary of a cancelled batch: how many books were done, plus whatever
/// failed along the way. Mirrors the conversion cancel line.
fn cancelled_msg(word: &str, done: &[String], fails: &[String]) -> String {
    let mut msg = format!("{word} cancelled, {} books done", done.len());
    if !fails.is_empty() {
        msg.push_str(&format!(
            "; {} failed: {}",
            fails.len(),
            join_books(fails, "; ")
        ));
    }
    msg
}

/// Convert one queued book: `optimize` runs on a blocking thread, so neither the
/// command loop nor the GUI thread does the pipeline work, and the driver's
/// progress hook sends `Ev::ConversionProgress` from inside the book. When more
/// books remain the worker queues `Cmd::ConvertStep` to itself; the last book
/// answers with `Ev::Converted`.
async fn convert_book(cfg: &Config, state: &mut WorkerState, ctx: &mut RunCtx<'_>) -> Ev {
    // Pick up a cancel the UI sent while this book was queued (the worker queued
    // `ConvertStep` first, so it reaches the channel ahead of `CancelConvert`);
    // any other command goes back into the channel for the command loop.
    while let Ok(c) = ctx.rx.try_recv() {
        match c {
            Cmd::CancelConvert => {
                state.convert_cancelled = true;
                state.convert_cancel.store(true, Ordering::Relaxed);
            }
            other => {
                let _ = ctx.cmd_tx.send(other);
            }
        }
    }
    if state.convert_cancelled {
        let n = state.convert_reports.len();
        return convert_done(state, format!("conversion cancelled, {n} books done"));
    }
    let idx = state.convert_pos;
    let total = state.convert_queue.len();
    let name = state.convert_queue[idx].clone();
    let stem = staged_stem(&name);
    let dir = cfg.staging_dir();
    let opt = cfg.optimize.clone();
    let input = dir.join(&name);
    let out_path = dir.join(format!("{stem}.opt.epub"));
    let staged_input = input.clone();
    let ev_tx = ctx.tx.clone();
    let book = (idx + 1, total);
    let book_name = stem.clone();
    let cancel = state.convert_cancel.clone();
    let mut handle = tokio::task::spawn_blocking(move || {
        crate::epub::optimize(
            &input,
            &out_path,
            &opt,
            book,
            Some(&move |step, desc| {
                if cancel.load(Ordering::Relaxed) {
                    return false;
                }
                let fraction = (book.0 - 1) as f32 + step as f32 / 20.0;
                let _ = ev_tx.blocking_send(Ev::ConversionProgress {
                    text: format!(
                        "Book {}/{} [{}], step {}/20: {desc}",
                        book.0, book.1, book_name, step
                    ),
                    fraction: fraction / book.1 as f32,
                });
                true
            }),
        )
    });
    // The command loop is blocked here while a book runs, so drain `rx` in the
    // select: a `CancelConvert` from the UI lands mid-book and the `optimize()`
    // step callback sees the flag at the next step boundary.
    let report = loop {
        tokio::select! {
            r = &mut handle => break r,
            c = ctx.rx.recv() => {
                match c {
                    Some(Cmd::CancelConvert) => {
                        state.convert_cancelled = true;
                        state.convert_cancel.store(true, Ordering::Relaxed);
                    }
                    Some(other) => {
                        let _ = ctx.cmd_tx.send(other);
                    }
                    None => {
                        break handle.await;
                    }
                }
            }
        }
    };
    if state.convert_cancel.load(Ordering::Relaxed) {
        // The pipeline stopped at a step boundary before packaging; the book is
        // not converted, the batch ends with the reports done so far.
        state.convert_cancelled = true;
        let n = state.convert_reports.len();
        return convert_done(state, format!("conversion cancelled, {n} books done"));
    }
    let r = match report {
        Ok(Ok(r)) => r,
        Ok(Err(e)) => crate::epub::BookReport {
            error: e.to_string(),
            ..Default::default()
        },
        Err(e) => crate::epub::BookReport {
            error: format!("conversion job crashed: {e}"),
            ..Default::default()
        },
    };
    if r.success {
        // The optimized file replaces the original in staging.
        let _ = std::fs::remove_file(&staged_input);
    }
    state.convert_reports.push((name, r));
    if idx + 1 < total {
        let _ = ctx.cmd_tx.send(Cmd::ConvertStep);
        Ev::Info(format!("converted book {}/{} [{}]", idx + 1, total, stem))
    } else {
        convert_done(state, "all books converted".to_string())
    }
}

/// Close the conversion batch: the reports of the books done so far travel as
/// `Ev::Converted`; the queue resets so the next ConvertStaged starts fresh.
fn convert_done(state: &mut WorkerState, msg: String) -> Ev {
    state.convert_queue.clear();
    state.convert_pos = 0;
    let reports = state.convert_reports.clone();
    Ev::Converted { reports, msg }
}

async fn run(
    cfg: &mut Config,
    targets: &[SocketAddr],
    opds: &mut Option<OpdsClient>,
    state: &mut WorkerState,
    ctx: &mut RunCtx<'_>,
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
            let total = idxs.len();
            let mut cancelled = false;
            let mut done: Vec<String> = Vec::new();
            let mut fails: Vec<String> = Vec::new();
            for (n, i) in idxs.into_iter().enumerate() {
                // A cancel drained during the previous book's download stops the
                // batch here, before this book starts.
                if cancelled {
                    break;
                }
                let Some(entry) = state.books.get(i).cloned() else {
                    fails.push(format!("no book at index {i}"));
                    continue;
                };
                // Per-book progress before each book starts: the fraction counts
                // the books done before this one. Book-level only, never bytes —
                // the popup's bar is the batch's book count.
                let _ = ctx
                    .tx
                    .send(Ev::TransferProgress {
                        text: format!(
                            "Downloading book {}/{total} [{}]",
                            n + 1,
                            entry.download_name().unwrap_or(entry.title.clone())
                        ),
                        fraction: n as f32 / total as f32,
                    })
                    .await;
                let result = drain_for_cancel(
                    ctx,
                    &mut cancelled,
                    opds.download(&entry, &cfg.staging_dir()),
                )
                .await;
                match result {
                    // The summary says "to staging", so the entry is the file
                    // name: the full path would repeat the directory per book.
                    Ok(path) => {
                        let name = path
                            .file_name()
                            .map(|n| n.to_string_lossy().into_owned())
                            .unwrap_or_else(|| path.display().to_string());
                        done.push(name);
                    }
                    Err(e) => fails.push(format!("{}: {e}", entry.title)),
                }
            }
            let files = match rescan(cfg, state) {
                Ok(f) => f,
                Err(e) => return (Ev::Error(format!("scanning staging dir failed: {e}")), None),
            };
            // A cancel that stopped the batch before its last book answers with
            // the cancelled summary; a cancel that landed during the last book
            // leaves the batch complete, and the success summary stands.
            let cancelled_batch = cancelled && done.len() + fails.len() < total;
            let msg = if cancelled_batch {
                cancelled_msg("download", &done, &fails)
            } else {
                batch_msg(&done, &fails, "downloaded", |n| {
                    format!(
                        "downloaded {n} books to staging: {}",
                        join_books(&done, ", ")
                    )
                })
            };
            if done.is_empty() && !cancelled_batch {
                return (Ev::Error(msg), None);
            }
            Ev::Staged { files, msg }
        }
        Cmd::ConvertStaged => {
            let files = match rescan(cfg, state) {
                Ok(f) => f,
                Err(e) => return (Ev::Error(format!("scanning staging dir failed: {e}")), None),
            };
            let supported = files
                .iter()
                .filter(|f| crate::epub::is_supported(&f.name))
                .count();
            // An already-optimized book (`A.opt.epub`, the converter's own
            // output) is skipped: a second pass only wastes time and stacks
            // another `.opt` on the name.
            state.convert_queue = files
                .into_iter()
                .filter(|f| {
                    crate::epub::is_supported(&f.name) && !crate::epub::is_optimized(&f.name)
                })
                .map(|f| f.name)
                .collect();
            state.convert_pos = 0;
            state.convert_reports.clear();
            state.convert_cancelled = false;
            state.convert_cancel.store(false, Ordering::Relaxed);
            if state.convert_queue.is_empty() {
                let msg = if supported > 0 {
                    "every staged book is already optimized".to_string()
                } else {
                    "no .epub/.fb2 files staged".to_string()
                };
                return (
                    Ev::Converted {
                        reports: Vec::new(),
                        msg,
                    },
                    None,
                );
            }
            convert_book(cfg, state, ctx).await
        }
        Cmd::ConvertStep => {
            // The book queued last turn is done; stop the batch when the UI asked to.
            if state.convert_cancelled {
                let n = state.convert_reports.len();
                convert_done(state, format!("conversion cancelled, {n} books done"))
            } else {
                state.convert_pos += 1;
                if state.convert_pos >= state.convert_queue.len() {
                    convert_done(state, "all books converted".to_string())
                } else {
                    convert_book(cfg, state, ctx).await
                }
            }
        }
        Cmd::CancelConvert => {
            // The flag is checked by the next `ConvertStep` and by the in-flight
            // `optimize()` at each step boundary, so the book in flight stops
            // before packaging.
            state.convert_cancelled = true;
            state.convert_cancel.store(true, Ordering::Relaxed);
            Ev::Info("conversion cancel requested".to_string())
        }
        Cmd::CancelTransfer => {
            // A running batch drains this command itself; arriving here means
            // the batch already answered, so there is nothing to stop.
            Ev::Info("no transfer to cancel".to_string())
        }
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
                    join_books(&fails, "; ")
                )
            };
            Ev::Staged { files, msg }
        }
        Cmd::UploadStaged(idxs, dest) => {
            let client = device_client!();
            if idxs.is_empty() {
                return (Ev::Warn("no staged books selected".to_string()), None);
            }
            let total = idxs.len();
            let mut cancelled = false;
            let mut done: Vec<String> = Vec::new();
            let mut fails: Vec<String> = Vec::new();
            // Uploads replace same-named files, so two files of one batch that
            // sanitize to the same device name (`Twin?.epub`, `Twin*.epub`) must
            // not clobber each other: the later one gets a " (2)" suffix. The
            // mapping is deterministic, so re-uploading a book later still
            // replaces its copy on the device.
            let mut used: HashSet<String> = HashSet::new();
            for (n, i) in idxs.into_iter().enumerate() {
                // A cancel drained during the previous book's upload stops the
                // batch here, before this book starts.
                if cancelled {
                    break;
                }
                let Some(f) = state.staged.get(i).cloned() else {
                    fails.push(format!("no staged file at index {i}"));
                    continue;
                };
                // Per-book progress before each upload starts: the fraction counts
                // the books done before this one. Book-level only, never bytes —
                // the popup's bar is the batch's book count.
                let _ = ctx
                    .tx
                    .send(Ev::TransferProgress {
                        text: format!("Uploading book {}/{total} [{}]", n + 1, f.name),
                        fraction: n as f32 / total as f32,
                    })
                    .await;
                let local = cfg.staging_dir().join(&f.name);
                if !local.is_file() {
                    fails.push(format!("{} is not staged", f.name));
                    continue;
                }
                let device_name = unique_device_name(&sanitize_device_name(&f.name), &used);
                used.insert(device_name.clone());
                let result = drain_for_cancel(
                    ctx,
                    &mut cancelled,
                    client.upload_named(&local, &device_name, &dest, true),
                )
                .await;
                match result {
                    // The device's reply repeats the file name ("File uploaded
                    // successfully: …"), so the entry is the name alone.
                    Ok(_) => done.push(f.name),
                    Err(e) => fails.push(format!("upload of {} failed: {e}", f.name)),
                }
            }
            // A cancel that stopped the batch before its last book answers with
            // the cancelled summary; a cancel that landed during the last book
            // leaves the batch complete, and the success summary stands.
            let cancelled_batch = cancelled && done.len() + fails.len() < total;
            let msg = if cancelled_batch {
                cancelled_msg("upload", &done, &fails)
            } else {
                batch_msg(&done, &fails, "uploaded", |n| {
                    format!("uploaded {n} books to {dest}: {}", join_books(&done, ", "))
                })
            };
            if done.is_empty() && !cancelled_batch {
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
                    // The device web server answers on the HTTP port: 80 for a real device,
                    // the port a mock reply reports after MOCK_MARKER. The websocket port in
                    // the reply is never part of the base.
                    let base = format!("{}:{}", r.host, r.http_port);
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
                Ok(created) => {
                    // Refetch the parent so the new folder shows in the tree.
                    refetch_listing(
                        client,
                        &mut state.listings,
                        &parent,
                        format!("created {created}"),
                    )
                    .await
                }
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::SelectServer(idx) => {
            state.active = idx.min(cfg.servers.len().saturating_sub(1));
            match cfg.servers.get(state.active) {
                Some(s) => match OpdsClient::new(s) {
                    Ok(c) => {
                        *opds = Some(c);
                        Ev::Info(format!("server {} selected", s.label()))
                    }
                    Err(e) => {
                        // Like startup, a bad base_url keeps the worker alive.
                        *opds = None;
                        Ev::Error(e.to_string())
                    }
                },
                None => {
                    *opds = None;
                    Ev::Warn("no OPDS server configured".to_string())
                }
            }
        }
        Cmd::ApplyConfig(new_cfg, idx) => {
            *cfg = new_cfg;
            // The app sends the server to query; reorder/remove can leave the index
            // past the end, so clamp it like the startup load does.
            state.active = idx.min(cfg.servers.len().saturating_sub(1));
            match cfg.servers.get(state.active) {
                Some(s) => match OpdsClient::new(s) {
                    Ok(c) => *opds = Some(c),
                    Err(e) => {
                        // The old client goes, so the next OPDS command reports the bad
                        // config; the device and staging paths keep working.
                        *opds = None;
                        return (Ev::Error(format!("settings: {e}")), None);
                    }
                },
                None => {
                    // Save with no servers: OPDS commands report it, as a blank
                    // base_url did in the single-server config.
                    *opds = None;
                    return (Ev::Warn("no OPDS server configured".to_string()), None);
                }
            }
            Ev::Info("settings applied".to_string())
        }
    };
    (ev, freshest(opds.as_ref(), state.client.as_ref(), started))
}
