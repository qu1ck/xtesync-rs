//! The command dispatch: one `match` over every command that is not a cover job,
//! answering with the event the UI applies plus the freshest HTTP record of the
//! command.

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::atomic::Ordering;

use crate::app::messages::{Cmd, Ev};
use crate::app::paths::parent_of;
use crate::config::Config;
use crate::device::{DeviceClient, sanitize_device_name, unique_device_name};
use crate::discovery::resolve_device;
use crate::http::LastRequest;
use crate::opds::OpdsClient;

use super::convert::{convert_book, convert_done};
use super::messages::{batch_msg, cancelled_msg, feed_event, freshest, join_books};
use super::staging::{refetch_listing, rescan};
use super::{RunCtx, WorkerState};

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

pub(super) async fn run(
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
