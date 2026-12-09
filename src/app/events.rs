//! The event pump: pulling the worker's queued events into the app state and
//! scheduling the frame's repaints around them.

use crate::app::{App, Cmd, Crumb, Ev, page_in_url, worker};
use egui::Context;

/// The toast copy of a message: the status bar keeps the full text, while a
/// toast never shows more than a short line. Anything longer — a URL, a path,
/// an error chain — is cut here; the batch summaries already abbreviate their
/// book lists in the worker, so this is the backstop for the rest.
const TOAST_MAX_CHARS: usize = 100;

fn toast_text(msg: &str) -> String {
    if msg.chars().count() <= TOAST_MAX_CHARS {
        return msg.to_string();
    }
    let head: String = msg.chars().take(TOAST_MAX_CHARS).collect();
    format!("{head}…")
}

impl App {
    /// Pulls every queued event into the app state; returns the number drained so
    /// the frame loop repaints while events are arriving. Pure state update, so
    /// tests can drive it without a window.
    pub fn drain_events(&mut self) -> usize {
        let mut drained = 0;
        while let Ok(ev) = self.rx.try_recv() {
            self.apply_event(ev);
            self.pending = self.pending.saturating_sub(1);
            drained += 1;
        }
        drained
    }

    /// Schedules this frame's repaints: an immediate one when events were
    /// drained, the `--quit-after` close timer, and a 100 ms heartbeat while
    /// the worker may still answer.
    ///
    /// The heartbeat runs while a command is in flight (`pending`) *or* a
    /// conversion is running (`convert_active`) *or* a download/upload batch is
    /// running (`transfer_active`). A conversion streams its progress events
    /// slowly over a long window while `pending` drops to 0 after the first of
    /// them (the worker self-queues `ConvertStep`, which never passes through
    /// `send`), so without `convert_active` the event loop would sleep between
    /// events and the UI would only refresh when an unrelated window event — a
    /// mouse move — woke it. A transfer batch does the same with its per-book
    /// `Ev::TransferProgress` events. Split out of `update` so headless tests
    /// can drive it without an eframe frame.
    pub fn schedule_repaints(&self, ctx: &Context, drained: usize) {
        if drained > 0 {
            ctx.request_repaint();
        }
        if let Some(at) = self.quit_after {
            let now = std::time::Instant::now();
            if now >= at {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            } else {
                // eframe only runs `update` when a repaint is scheduled; ask for one
                // before the deadline so the close is sent.
                ctx.request_repaint_after((at - now).min(std::time::Duration::from_millis(200)));
            }
        }
        if self.pending > 0 || self.convert_active || self.transfer_active {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }

    pub fn apply_event(&mut self, ev: Ev) {
        match ev {
            Ev::Root { nav, shelves } => {
                self.nav = nav;
                self.shelves = shelves;
                self.crumbs.clear();
                self.page = 1;
                self.next_page = None;
                self.prev_page = None;
                self.goto_page.clear();
                self.status_line = format!(
                    "root: {} links, {} shelves",
                    self.nav.len(),
                    self.shelves.len()
                );
                self.busy = false;
            }
            Ev::Feed {
                title,
                url,
                books,
                next,
                prev,
                total,
                per_page,
            } => {
                self.feed_title = title;
                self.books = books;
                self.selected_books.clear();
                self.next_page = next;
                self.prev_page = prev;
                // The active page follows the feed's own URL: a breadcrumb back to page N
                // of a feed restores page N, not the page-1 reset the click applied.
                self.page = page_in_url(&url).unwrap_or(1);
                self.goto_page.clear();
                // The first next link pins the page-link template: its page parameter
                // says which page the link points at, so any page is reachable from it.
                if self.first_next.is_none() {
                    self.first_next = self.next_page.clone().map(|u| (u, self.page + 1));
                }
                self.total = total;
                self.per_page = per_page;
                // Paging inside the same feed updates the tip crumb's URL; a new feed pushes.
                match self.crumbs.last_mut() {
                    Some(c) if c.title == self.feed_title => {
                        c.url = url;
                    }
                    _ => {
                        self.crumbs.push(Crumb {
                            title: self.feed_title.clone(),
                            url,
                        });
                    }
                }
                self.status_line = format!("{} books", self.books.len());
                self.busy = false;
                // Announce what the visible feed needs, so the worker cancels jobs for
                // covers of the feed we just left, then queue the missing ones.
                let all: Vec<String> = self.books.iter().filter_map(|e| e.cover_url()).collect();
                self.send(Cmd::CoversWanted(all.clone()));
                // Fetch every cover the feed advertises that is not cached and has not
                // failed before; the rows paint them as they arrive.
                for url in all {
                    if !self.covers.contains(&url) && !self.covers.is_failed(&url) {
                        self.send(Cmd::FetchCover { url });
                    }
                }
            }
            Ev::Cover { url, image } => {
                self.covers.insert(&url, image);
            }
            Ev::NoCover { url } => {
                self.covers.mark_failed(&url);
            }
            Ev::Http {
                url,
                method,
                status,
            } => {
                self.last_url = url;
                self.last_method = method;
                self.last_status = status;
            }
            Ev::DeviceStatus(status) => {
                self.status_line = format!(
                    "device {} fw {} heap {} uptime {}",
                    status.device, status.version, status.free_heap, status.uptime
                );
                self.device_status = Some(status);
                self.busy = false;
                // A successful status probe is the cue to list the tree root.
                self.send(Cmd::DeviceList("/".to_string()));
            }
            Ev::DeviceFiles { path, files } => {
                let n = files.len();
                self.device_tree.insert(path.clone(), files);
                self.status_line = format!("{n} items in {path}");
                self.busy = false;
            }
            Ev::Uploaded { dest, files, msg } => {
                self.device_tree.insert(dest, files);
                self.status_line = msg.clone();
                self.toasts.toast(toast_text(&msg));
                self.busy = false;
                self.end_transfer();
            }
            Ev::Staged { files, msg } => {
                let n = files.len();
                self.staged = files;
                // Indexes are positional against a sorted scan: a scan that shrank the
                // dir drops ticks that no longer point at a file.
                self.selected_staged.retain(|i| *i < n);
                // A finished conversion parks the optimized books' new names; the
                // fresh scan ticks exactly those rows, replacing any stale ticks.
                if let Some(names) = self.auto_select_staged.take() {
                    self.selected_staged = self
                        .staged
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| names.contains(&f.name))
                        .map(|(i, _)| i)
                        .collect();
                }
                if msg.is_empty() {
                    self.status_line = format!("{n} staged");
                } else {
                    self.status_line = msg.clone();
                    self.toasts.toast(toast_text(&msg));
                }
                self.busy = false;
                self.end_transfer();
            }
            Ev::Converted { reports, msg } => {
                self.summary = reports;
                self.summary_open = true;
                self.summary_opened_frame = self.frame;
                self.convert_active = false;
                self.status_line = msg.clone();
                self.busy = false;
                // Tick the successfully converted books once the rescan delivers
                // the fresh list: each optimized file replaced its original as
                // `<stem>.opt.epub`.
                self.auto_select_staged = Some(
                    self.summary
                        .iter()
                        .filter(|(_, r)| r.success)
                        .map(|(name, _)| format!("{}.opt.epub", worker::staged_stem(name)))
                        .collect(),
                );
                // Staging changed: optimized files replaced the originals.
                self.send(Cmd::RescanStaging);
            }
            Ev::ConversionProgress { text, fraction } => {
                self.convert_text = text;
                self.convert_fraction = fraction;
            }
            Ev::TransferProgress { text, fraction } => {
                // The flag re-arms on every event: the batch keeps the frame
                // loop alive and the status line fresh while the popup is
                // dismissed, and `pending` has already drained to 0.
                self.transfer_active = true;
                self.transfer_text = text.clone();
                self.transfer_fraction = fraction;
                // The status bar mirrors the popup, so the per-book progress
                // stays visible while the popup is dismissed.
                self.status_line = text;
            }
            Ev::Info(msg) => {
                self.status_line = msg.clone();
                // Per-book conversion progress belongs in the status bar and the
                // progress popup; a toast for every book is noise. Errors stay
                // toasts via `Ev::Error`.
                if !(msg.starts_with("converted ") || msg.starts_with("conversion ")) {
                    self.toasts.toast(toast_text(&msg));
                }
                // A device download lands in the staging dir, so the scan refreshes.
                if self.status_line.starts_with("downloaded ") {
                    self.send(Cmd::RescanStaging);
                }
                self.busy = false;
            }
            Ev::Warn(msg) => {
                self.status_line = msg.clone();
                self.toasts.toast(toast_text(&msg));
                self.end_transfer();
            }
            Ev::Error(msg) => {
                self.status_line = msg.clone();
                self.toasts.error(toast_text(&msg));
                self.busy = false;
                self.end_transfer();
            }
        }
    }

    /// The download/upload batch ended — its terminal event (`Ev::Staged`,
    /// `Ev::Uploaded`, or the failure event) is the only signal the popup gets:
    /// the heartbeat flag and the popup both go. A staging scan with no batch
    /// running leaves both already false.
    fn end_transfer(&mut self) {
        self.transfer_active = false;
        self.transfer_popup = false;
    }
}
