//! egui app: three panes — the book list on the left, with the root navigation
//! dropdown and the books search box at its top, the staging panel, then the
//! Crosspoint device pane on the right.
//!
//! All network work runs on a tokio worker task; the UI talks to it over an
//! mpsc channel and drains events every frame.
//!
//! The panes live in `books`, `staging`, `device` and `dialogs`; the page-link helpers
//! in `paging`, the device path helpers in `paths`, the network worker in `worker`, and
//! the messages they trade in `messages`.

use armas::prelude::*;
use egui::{Context, SidePanel};
use std::collections::HashMap;
use tokio::sync::mpsc;

use crate::config::Config;
use crate::covers::CoverCache;
use crate::device::{DeviceStatus, FileEntry};
use crate::opds::{Entry, Nav, Shelf};
use crate::tree::TreeView;

pub mod books;
mod device;
mod dialogs;
pub mod messages;
pub mod paging;
pub mod paths;
pub mod staging;
pub mod worker;

use crate::app::messages::status_words;
pub use crate::app::messages::{Cmd, Crumb, Ev, StagedFile};
pub use crate::app::paging::{page_in_url, page_link};
pub use crate::app::worker::{WorkerState, worker};

/// The Settings modal's tab: connection, paths and look on `General`, every
/// conversion knob on `Conversion`. The tab is UI state, not config, so it resets to
/// `General` when the modal opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Conversion,
}

/// Which transfer a download/upload batch is; the progress popup's title follows
/// it. UI state like [`SettingsTab`], not config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransferKind {
    #[default]
    Download,
    Upload,
}

impl TransferKind {
    /// The progress popup's title.
    pub fn title(self) -> &'static str {
        match self {
            TransferKind::Download => "Downloading",
            TransferKind::Upload => "Uploading",
        }
    }

    /// The action noun for the popup's cancel button ("Cancel download").
    pub fn noun(self) -> &'static str {
        match self {
            TransferKind::Download => "download",
            TransferKind::Upload => "upload",
        }
    }
}

/// The side panels' ids, default widths, and the drag limits of their separators.
/// The widths live in the config file (`gui.staging_width`, `gui.device_width`)
/// and are written when the app exits. The separators move independently: a
/// staging drag trades the book list's width against staging's, and a device drag
/// trades staging's against the device pane's, so each side panel's drag limit is
/// capped per frame at what the panel beside it can give up — the book list keeps
/// `MIN_BOOKS_WIDTH` through a staging drag, staging keeps `MIN_STAGING_WIDTH`
/// through a device drag.
pub const DEFAULT_DEVICE_WIDTH: f32 = 300.0;
pub const DEFAULT_STAGING_WIDTH: f32 = 265.0;
pub const MIN_DEVICE_WIDTH: f32 = 200.0;
pub const MAX_DEVICE_WIDTH: f32 = 700.0;
pub const MIN_STAGING_WIDTH: f32 = 250.0;
/// The book list's floor, enforced through the side panels' per-frame drag caps.
pub const MIN_BOOKS_WIDTH: f32 = 250.0;
pub struct App {
    /// Commands to the worker, on an unbounded channel. A feed burst is one
    /// `FetchCover` per advertised cover — a 50-book page sends 51 commands in one
    /// frame — and a bounded queue drops the tail of that burst silently, so the last
    /// rows of the page never get their covers.
    tx: mpsc::UnboundedSender<Cmd>,
    rx: mpsc::Receiver<Ev>,
    /// Applied config; the worker gets a clone via `Cmd::ApplyConfig`.
    pub cfg: Config,
    /// Live panel widths: what the separators are at now, read back from egui's
    /// panel state every frame, and written to the config file when the app exits.
    pub device_width: f32,
    /// Live staging panel width, seeded from `gui.staging_width`; through a device
    /// drag it trades width with the device pane so the book list keeps its width.
    pub staging_width: f32,
    /// The book list's laid-out width — the left separator's x — read back after
    /// the staging panel is shown every frame. A device drag keeps it fixed:
    /// staging takes whatever the device pane's laid-out left edge leaves beside
    /// it.
    pub books_edge: f32,
    /// The config as last written to the config file: the file loaded at startup,
    /// then the config after every exit write. `save_on_exit` writes the file only
    /// when the live config differs from it.
    saved_config: Config,
    /// The config's widths are seeded into egui's panel state on the first frame.
    panels_seeded: bool,
    /// Draft copy edited inside the Settings modal.
    pub settings_draft: Config,
    pub settings_open: bool,
    /// Which Settings tab is showing; reset to `General` when the modal opens.
    pub settings_tab: SettingsTab,
    /// Server index in `cfg.servers` for the books-pane server dropdown; startup
    /// loads the first server, so this starts at 0.
    pub active_server: usize,
    /// Which `settings_draft.servers` entry the Settings General tab edits on the
    /// right; resets to 0 when the modal opens.
    pub settings_server: usize,
    /// Frame counter, bumped in `render`; the opening frame is recorded on
    /// `settings_opened_frame` so the backdrop/Escape check ignores it.
    pub frame: usize,
    /// Frame in which the modal was opened; the backdrop/Escape check skips the opening
    /// frame so the click that opened the modal does not close it.
    pub settings_opened_frame: usize,
    /// New-folder prompt: the parent folder on the device, the typed name, and the
    /// opening frame, so the backdrop/Escape check ignores the click that opened it.
    pub new_folder_open: bool,
    pub new_folder_name: String,
    pub new_folder_parent: String,
    pub new_folder_opened_frame: usize,
    /// Frame to request keyboard focus for the name field; cleared once the field has
    /// focus. The card fades in over its first frames, so the field is only focusable
    /// once its rect is visible — pending focus lands on the first visible frame.
    pub new_folder_focus_frame: Option<usize>,
    pub nav: Vec<Nav>,
    pub shelves: Vec<Shelf>,
    pub feed_title: String,
    pub books: Vec<Entry>,
    /// Indexes of books ticked for upload (ascending order of clicks).
    pub selected_books: Vec<usize>,
    /// Staged files, sorted by name, as the worker last scanned them.
    pub staged: Vec<StagedFile>,
    /// Indexes into `staged` ticked for upload.
    pub selected_staged: Vec<usize>,
    /// New staged names (`.opt.epub`) of the books whose conversion succeeded,
    /// parked by `Ev::Converted`; the rescan it triggers delivers the fresh list,
    /// and the next `Ev::Staged` ticks exactly these rows.
    auto_select_staged: Option<Vec<String>>,
    /// Breadcrumb trail: the root is implicit; each entry is one opened feed.
    pub crumbs: Vec<Crumb>,
    /// 1-based page of the current feed, tracked from the next/prev clicks.
    pub page: usize,
    pub next_page: Option<String>,
    pub prev_page: Option<String>,
    /// The first `next` link the server returned for this feed, with the page it points
    /// at; page links are generated from it, so jumping to page 782 needs no hopping.
    pub first_next: Option<(String, usize)>,
    pub total: Option<usize>,
    pub per_page: Option<usize>,
    pub query: String,
    /// Scratch text of the books pane's go-to-page field; cleared on every feed load.
    pub goto_page: String,
    pub device_status: Option<DeviceStatus>,
    /// Upload destination: the folder last clicked in the tree, seeded from
    /// `device.upload_dir`.
    pub device_path: String,
    /// Every folder listing fetched so far (device path -> children), so the tree can
    /// show nested levels without re-listing.
    pub device_tree: HashMap<String, Vec<FileEntry>>,
    /// The device file selected for download/delete, by full device path.
    pub selected_file: Option<String>,
    /// The tree widget; its expand and selection state persists across frames.
    pub tree: TreeView,
    pub status_line: String,
    /// The last HTTP request the worker reported: verb, URL, response code. `last_url`
    /// empty means no request has been reported since startup.
    pub last_url: String,
    pub last_method: String,
    pub last_status: u16,
    pub busy: bool,
    /// Decoded cover thumbnails, LRU-evicted once the total pixel bytes exceed
    /// `covers::CACHE_LIMIT` (200 MB).
    pub covers: CoverCache,
    /// Settings modal text for the cover thumbnail height; parsed and clamped on Save.
    pub cover_size_text: String,
    /// The book row the pointer is over; the frame's response from the previous
    /// frame, so the row fills one frame after the pointer enters it.
    pub hovered_book: Option<usize>,
    /// Commands sent and not yet answered by a worker event; keeps the frame loop
    /// repainting while a command is in flight, so events are never left undrained.
    pub pending: usize,
    /// Window-close time for `--quit-after`; eframe's shutdown path then runs
    /// `on_exit`, the same as a window manager close.
    pub quit_after: Option<std::time::Instant>,
    /// Per-book optimization reports from the last ConvertStaged run, in staged order.
    pub summary: Vec<(String, crate::epub::BookReport)>,
    /// Opens the conversion summary modal; cleared when it closes.
    pub summary_open: bool,
    /// The frame the summary opened on; the backdrop close counts only a press that
    /// landed after it, so an in-flight click's release never dismisses the summary.
    pub summary_opened_frame: usize,
    /// The conversion progress popup: active from the Convert click until the batch
    /// answers, the text of the last step the worker reported, the overall fraction,
    /// and the frame the popup opened on.
    pub convert_active: bool,
    pub convert_text: String,
    pub convert_fraction: f32,
    pub convert_opened: usize,
    /// The transfer (download/upload) batch progress: `transfer_active` says a
    /// batch is running — it keeps the frame loop repainting after `pending`
    /// drains, and the batch's terminal event clears it; `transfer_popup` is the
    /// popup's visibility, and every dismissal (the cancel button, Cancel, ✕,
    /// Escape, the backdrop) cancels the batch — the popup closes when the
    /// batch's terminal event arrives; `transfer_kind` picks the popup's title;
    /// the last progress text and fraction the worker reported, and the frame
    /// the popup opened on.
    pub transfer_active: bool,
    pub transfer_popup: bool,
    pub transfer_kind: TransferKind,
    pub transfer_text: String,
    pub transfer_fraction: f32,
    pub transfer_opened: usize,
    toasts: ToastManager,
}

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
    pub fn new(tx: mpsc::UnboundedSender<Cmd>, rx: mpsc::Receiver<Ev>, cfg: Config) -> Self {
        let upload_dir = cfg.device.upload_dir.clone();
        let mut app = Self {
            tx,
            rx,
            cfg: cfg.clone(),
            device_width: cfg
                .gui
                .device_width
                .clamp(MIN_DEVICE_WIDTH, MAX_DEVICE_WIDTH),
            staging_width: cfg.gui.staging_width.max(MIN_STAGING_WIDTH),
            books_edge: 0.0,
            saved_config: cfg.clone(),
            panels_seeded: false,
            cover_size_text: cfg.cover_size().to_string(),
            settings_draft: cfg,
            settings_open: false,
            settings_tab: SettingsTab::General,
            active_server: 0,
            settings_server: 0,
            settings_opened_frame: 0,
            new_folder_open: false,
            new_folder_name: String::new(),
            new_folder_parent: String::new(),
            new_folder_opened_frame: 0,
            new_folder_focus_frame: None,
            frame: 0,
            nav: Vec::new(),
            shelves: Vec::new(),
            feed_title: String::from("OPDS"),
            selected_books: Vec::new(),
            staged: Vec::new(),
            selected_staged: Vec::new(),
            auto_select_staged: None,
            crumbs: Vec::new(),
            page: 1,
            next_page: None,
            prev_page: None,
            first_next: None,
            total: None,
            per_page: None,
            books: Vec::new(),
            query: String::new(),
            goto_page: String::new(),
            device_status: None,
            device_path: upload_dir,
            device_tree: HashMap::new(),
            selected_file: None,
            tree: TreeView::new().expand("/"),
            status_line: String::from("idle"),
            last_url: String::new(),
            last_method: String::new(),
            last_status: 0,
            busy: false,
            pending: 0,
            quit_after: None,
            summary: Vec::new(),
            summary_open: false,
            summary_opened_frame: 0,
            convert_active: false,
            convert_text: String::new(),
            convert_fraction: 0.0,
            convert_opened: 0,
            transfer_active: false,
            transfer_popup: false,
            transfer_kind: TransferKind::Download,
            transfer_text: String::new(),
            transfer_fraction: 0.0,
            transfer_opened: 0,
            toasts: ToastManager::new(),
            covers: CoverCache::default(),
            hovered_book: None,
        };
        // Startup: load the OPDS root, probe the device, and list the staging dir.
        app.send(Cmd::LoadRoot);
        app.send(Cmd::RefreshDevice);
        app.send(Cmd::RescanStaging);
        app
    }

    /// Sends a command to the worker; the UI never blocks.
    pub fn send(&mut self, cmd: Cmd) {
        // `CoversWanted` is a fire-and-forget announcement; the worker answers it with no
        // event, so it must not count as a pending command.
        if matches!(cmd, Cmd::CoversWanted(_)) {
            let _ = self.tx.send(cmd);
            return;
        }
        self.busy = true;
        self.status_line = status_words(&cmd);
        if self.tx.send(cmd).is_ok() {
            self.pending += 1;
        }
    }

    /// The Download/Upload click opens the transfer progress popup: the kind picks
    /// the title, the placeholder text holds until the worker's first per-book
    /// event, and the opening frame arms the backdrop/Escape filter exactly like
    /// the Convert click does.
    pub fn open_transfer(&mut self, kind: TransferKind) {
        self.transfer_popup = true;
        self.transfer_active = true;
        self.transfer_kind = kind;
        self.transfer_text = match kind {
            TransferKind::Download => "starting download".to_string(),
            TransferKind::Upload => "starting upload".to_string(),
        };
        self.transfer_fraction = 0.0;
        self.transfer_opened = self.frame;
    }

    /// A top-level action (nav link, shelf, search) starts a fresh trail: the incoming
    /// feed becomes the tip, so the trail never keeps feeds from an unrelated branch.
    pub fn restart_trail(&mut self) {
        self.crumbs.clear();
        self.page = 1;
        self.next_page = None;
        self.prev_page = None;
        self.first_next = None;
    }

    /// The app's only config-file write: eframe's `save` hook calls it when the app
    /// exits. The widths the separators ended at are folded into the config, and the
    /// file is rewritten only when the live config differs from the last write (a
    /// settings change, a panel width change, a width that was out of the drag limits).
    /// Nothing is written while the app runs: not at startup, not on Settings Save,
    /// not at drag release.
    pub fn save_on_exit(&mut self) {
        self.cfg.gui.device_width = self.device_width;
        self.cfg.gui.staging_width = self.staging_width;
        if self.cfg == self.saved_config {
            return;
        }
        self.saved_config = self.cfg.clone();
        match self.cfg.save() {
            Ok(()) => {}
            Err(e) => {
                let path = Config::file_path()
                    .map(|p| p.display().to_string())
                    .unwrap_or_default();
                tracing::warn!("saving config to {path}: {e}");
            }
        }
    }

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

    pub fn render(&mut self, ctx: &Context) {
        self.frame += 1;
        // `set_armas_theme` only styles arms widgets; panel backgrounds come from egui
        // `Visuals`, so both are switched together.
        if self.cfg.dark_theme() {
            ctx.set_armas_theme(Theme::dark());
            let mut visuals = egui::Visuals::dark();
            // Text-field placeholders: egui paints a `TextEdit` hint at the theme's text
            // color multiplied by `weak_text_alpha`. At the dark default of 0.6 that
            // composites to ~113 over the near-black field, the same brightness as the
            // labels around the field, so a hint reads as typed text. 0.55 composites to
            // ~55: clearly fainter than the labels, and far fainter than typed text
            // (zinc-50), while staying readable.
            visuals.weak_text_alpha = 0.55;
            ctx.set_visuals(visuals);
        } else {
            ctx.set_armas_theme(Theme::light());
            ctx.set_visuals(egui::Visuals::light());
        }
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("xtesync");
                ui.add_space(16.0);
                if Button::new("Settings")
                    .size(ButtonSize::Small)
                    .show(ui)
                    .clicked()
                {
                    self.settings_draft = self.cfg.clone();
                    self.settings_server = 0;
                    self.cover_size_text = self.cfg.cover_size().to_string();
                    self.settings_open = true;
                    self.settings_tab = SettingsTab::General;
                    self.settings_opened_frame = self.frame;
                }
            });
        });
        // The status bar is one row: the pane's status text with the last request on the
        // left, the device on the right. Declared before the side panels so it spans the
        // whole window width.
        let right = match &self.device_status {
            Some(s) => format!("{} {} fw {}", s.device, s.ip, s.version),
            None => "no device".to_string(),
        };
        let left = if self.last_url.is_empty() {
            self.status_line.clone()
        } else {
            format!(
                "{}  {} {} -> {}",
                self.status_line, self.last_method, self.last_url, self.last_status
            )
        };
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(left);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(right);
                });
            });
        });
        // The config supplies the starting widths. egui persists each panel's state
        // by id, so seeding here replaces whatever eframe's storage file kept, and
        // the config stays the single source of the layout.
        if !self.panels_seeded {
            self.panels_seeded = true;
            let height = ctx.input(|i| i.content_rect().height()).max(1.0);
            let seeds = [
                (egui::Id::from("device"), self.device_width),
                (egui::Id::from("staging"), self.staging_width),
            ];
            for (id, width) in seeds {
                let rect =
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(width, height));
                ctx.data_mut(|d| {
                    d.insert_persisted(id, egui::containers::panel::PanelState { rect });
                });
            }
            // The book list starts at what the two config widths leave beside it.
            self.books_edge = ctx.available_rect().width() - self.device_width - self.staging_width;
        }

        // The two separators move independently: each drag resizes only the two
        // panels beside it, so a staging drag trades the book list against staging
        // (the book list keeps `MIN_BOOKS_WIDTH`) and a device drag trades staging
        // against the device pane (staging keeps `MIN_STAGING_WIDTH`). The caps are
        // what the panel beside each separator can give up, and they are measured
        // against the laid-out geometry rather than the panel-state widths: egui
        // stores a panel's inner rect, which is wider than the panel when its
        // content forces a minimum, so a stored width can be more than the pane
        // actually occupies. Each cap stays at its panel's own minimum when the
        // window is too narrow for both.
        let avail = ctx.available_rect().width();
        let max_device =
            (avail - self.books_edge - MIN_STAGING_WIDTH).clamp(MIN_DEVICE_WIDTH, MAX_DEVICE_WIDTH);

        SidePanel::right("device")
            .resizable(true)
            .min_width(MIN_DEVICE_WIDTH)
            .max_width(max_device)
            // Clamped into the range: `default_width` widens the range to fit its
            // value, which would undo the cap.
            .default_width(self.device_width.min(max_device))
            .show(ctx, |ui| self.render_device(ui));
        // `device` is shown first, so it stays the outermost right panel and staging
        // lands between the central book list and the device panel. The device
        // pane's laid-out left edge — everything right of it is the pane — is what
        // the book list gives up to, and `books_edge` is where the book list's
        // right edge stood last frame.
        let edge = ctx.available_rect().max.x;
        // A device drag moves egui's device panel from the pointer but leaves
        // staging's state alone, which would carry the whole left block along and
        // drag the left separator too. Keep the book list's width instead: while
        // egui drags the device separator — and on the frame the drag stops, when
        // the pane can snap back to its content's minimum — lay staging out at
        // whatever the device pane's left edge leaves beside `books_edge`, before
        // staging is shown this frame. Each separator then moves on its own.
        if ctx
            .read_response(egui::Id::from("device").with("__resize"))
            .is_some_and(|r| r.dragged() || r.drag_stopped())
        {
            let staging_id = egui::Id::from("staging");
            self.staging_width = (edge - self.books_edge).max(MIN_STAGING_WIDTH);
            ctx.data_mut(|d| {
                if let Some(mut panel) =
                    d.get_persisted::<egui::containers::panel::PanelState>(staging_id)
                {
                    // Only the width is read back; egui recomputes the stored
                    // position from the panel's side every frame.
                    panel.rect = egui::Rect::from_min_size(
                        panel.rect.min,
                        egui::Vec2::new(self.staging_width, panel.rect.height()),
                    );
                    d.insert_persisted(staging_id, panel);
                }
            });
        }
        // Staging's cap is measured against the device pane's laid-out left edge
        // this frame: a device drag moves the device panel before staging is laid
        // out, and clamping the compensated width against last frame's edge would
        // drag the left separator after all.
        let max_staging = (edge - MIN_BOOKS_WIDTH).max(MIN_STAGING_WIDTH);
        SidePanel::right("staging")
            .resizable(true)
            .min_width(MIN_STAGING_WIDTH)
            .max_width(max_staging)
            .default_width(self.staging_width.min(max_staging))
            .show(ctx, |ui| self.render_staging(ui));
        // The book list's laid-out width — where the left separator ended this
        // frame — is what a device drag keeps fixed.
        self.books_edge = ctx.available_rect().max.x;

        // The widths the separators are at now, read back from egui's panel state,
        // are what the config gets on exit.
        for (id, width, min, max) in [
            (
                egui::Id::from("device"),
                &mut self.device_width,
                MIN_DEVICE_WIDTH,
                MAX_DEVICE_WIDTH,
            ),
            (
                egui::Id::from("staging"),
                &mut self.staging_width,
                MIN_STAGING_WIDTH,
                // No upper limit of its own; egui has already clamped the panel to
                // the book list's floor and the width left over beside the device
                // pane.
                f32::INFINITY,
            ),
        ] {
            let panel =
                ctx.data_mut(|d| d.get_persisted::<egui::containers::panel::PanelState>(id));
            if let Some(panel) = panel {
                *width = panel.rect.width().clamp(min, max);
            }
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_books(ui);
        });
        self.render_settings(ctx);
        self.render_new_folder(ctx);
        self.render_convert_progress(ctx);
        self.render_transfer_progress(ctx);
        self.render_summary(ctx);
        self.toasts.show(ctx);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        let drained = self.drain_events();
        self.schedule_repaints(ctx, drained);
        self.render(ctx);
    }

    /// `save` is called only when eframe's `persistence` feature is on, which we do
    /// not enable, so the exit hook is `on_exit`. Keeping `save` wired is harmless:
    /// `save_on_exit` writes the config file only when it changed.
    fn save(&mut self, _storage: &mut dyn eframe::Storage) {
        self.save_on_exit();
    }

    /// eframe calls this once on shutdown, after `save`, unconditionally: the widths
    /// the separators ended at are folded into the config, and the file is written
    /// only if the config changed. Closing the window (the window manager's close,
    /// the Quit button) runs this through `save_and_destroy`.
    fn on_exit(&mut self, _gl: Option<&glow::Context>) {
        self.save_on_exit();
    }
}
