//! egui app: three panes — OPDS navigation/shelves/search on the left, the
//! book list in the centre, the Crosspoint device pane on the right.
//!
//! All network work runs on a tokio worker task; the UI talks to it over an
//! mpsc channel and drains events every frame.

use armas::prelude::*;
use egui::{Context, SidePanel, Ui};
use std::collections::HashMap;
use std::net::SocketAddr;
use tokio::sync::mpsc;
use tokio::task::JoinHandle;

use crate::config::Config;
use crate::covers::CoverCache;
use crate::device::{DeviceClient, DeviceStatus, FileEntry};
use crate::discovery::resolve_device;
use crate::opds::{Entry, Nav, OpdsClient, Shelf};
use crate::tree::{TreeItem, TreeView};

/// The left/right side panels' ids, default widths, and the drag limits of their
/// separators. The widths live in the config file (`gui.nav_width`,
/// `gui.device_width`) and are written when the app exits.
pub const DEFAULT_NAV_WIDTH: f32 = 260.0;
pub const DEFAULT_DEVICE_WIDTH: f32 = 300.0;
pub const MIN_NAV_WIDTH: f32 = 180.0;
pub const MAX_NAV_WIDTH: f32 = 600.0;
pub const MIN_DEVICE_WIDTH: f32 = 200.0;
pub const MAX_DEVICE_WIDTH: f32 = 700.0;

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    LoadRoot,
    OpenFeed {
        url: String,
        title: String,
    },
    Search(String),
    DownloadBook(usize),
    /// Fetch + thumbnail one cover image; answered by `Ev::Cover` or `Ev::NoCover`.
    FetchCover {
        url: String,
    },
    /// The cover URLs the visible feed needs now; in-flight jobs for any other URL are
    /// cancelled, so navigating away drops stale downloads.
    CoversWanted(Vec<String>),
    RefreshDevice,
    DeviceList(String),
    /// Upload every selected book to `dest` (the folder picked in the tree).
    UploadBooks(Vec<usize>, String),
    /// Download / delete one device file by its full device path.
    DeviceDownload(String),
    DeviceDelete(String),
    /// Create a folder named `name` inside `parent` on the device.
    DeviceMkdir(String, String),
    /// Persist `cfg` to the config file and rebuild the OPDS client from it.
    ApplyConfig(Config),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    Root {
        nav: Vec<Nav>,
        shelves: Vec<Shelf>,
    },
    Feed {
        title: String,
        url: String,
        books: Vec<Entry>,
        next: Option<String>,
        prev: Option<String>,
        total: Option<usize>,
        per_page: Option<usize>,
    },
    DeviceStatus(DeviceStatus),
    DeviceFiles {
        path: String,
        files: Vec<FileEntry>,
    },
    /// An upload batch finished; the refetched destination listing travels with it, so
    /// an expanded destination folder repaints with the new books.
    Uploaded {
        dest: String,
        files: Vec<FileEntry>,
        msg: String,
    },
    Info(String),
    Warn(String),
    Error(String),
    /// A cover arrived, decoded and scaled to the configured `cover_size`.
    Cover {
        url: String,
        image: std::sync::Arc<egui::ColorImage>,
    },
    /// The cover fetch failed (404, non-image); the url is never requested again.
    NoCover {
        url: String,
    },
}

/// Save/Cancel outcome of the Settings modal.
enum ModalAction {
    Save,
    Cancel,
    Stay,
}

/// One breadcrumb: the feed title and the URL that shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Crumb {
    pub title: String,
    pub url: String,
}

pub struct App {
    tx: mpsc::Sender<Cmd>,
    rx: mpsc::Receiver<Ev>,
    /// Applied config; the worker gets a clone via `Cmd::ApplyConfig`.
    pub cfg: Config,
    /// Live panel widths: what the separators are at now, read back from egui's
    /// panel state every frame, and written to the config file when the app exits.
    pub nav_width: f32,
    pub device_width: f32,
    /// The config as last written to the config file: the file loaded at startup,
    /// then the config after every exit write. `save_on_exit` writes the file only
    /// when the live config differs from it.
    saved_config: Config,
    /// The config's widths are seeded into egui's panel state on the first frame.
    panels_seeded: bool,
    /// Draft copy edited inside the Settings modal.
    pub settings_draft: Config,
    pub settings_open: bool,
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
    pub nav: Vec<Nav>,
    pub shelves: Vec<Shelf>,
    pub feed_title: String,
    pub books: Vec<Entry>,
    /// Indexes of books ticked for upload (ascending order of clicks).
    pub selected_books: Vec<usize>,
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
    toasts: ToastManager,
}

impl App {
    pub fn new(tx: mpsc::Sender<Cmd>, rx: mpsc::Receiver<Ev>, cfg: Config) -> Self {
        let upload_dir = cfg.device.upload_dir.clone();
        let mut app = Self {
            tx,
            rx,
            cfg: cfg.clone(),
            nav_width: cfg.gui.nav_width.clamp(MIN_NAV_WIDTH, MAX_NAV_WIDTH),
            device_width: cfg
                .gui
                .device_width
                .clamp(MIN_DEVICE_WIDTH, MAX_DEVICE_WIDTH),
            saved_config: cfg.clone(),
            panels_seeded: false,
            cover_size_text: cfg.cover_size().to_string(),
            settings_draft: cfg,
            settings_open: false,
            settings_opened_frame: 0,
            new_folder_open: false,
            new_folder_name: String::new(),
            new_folder_parent: String::new(),
            new_folder_opened_frame: 0,
            frame: 0,
            nav: Vec::new(),
            shelves: Vec::new(),
            feed_title: String::from("OPDS"),
            selected_books: Vec::new(),
            crumbs: Vec::new(),
            page: 1,
            next_page: None,
            prev_page: None,
            first_next: None,
            total: None,
            per_page: None,
            books: Vec::new(),
            query: String::new(),
            device_status: None,
            device_path: upload_dir,
            device_tree: HashMap::new(),
            selected_file: None,
            tree: TreeView::new().expand("/"),
            status_line: String::from("idle"),
            busy: false,
            pending: 0,
            quit_after: None,
            toasts: ToastManager::new(),
            covers: CoverCache::default(),
            hovered_book: None,
        };
        // Startup: load the OPDS root and probe the device.
        app.send(Cmd::LoadRoot);
        app.send(Cmd::RefreshDevice);
        app
    }

    /// Sends a command to the worker; the UI never blocks.
    pub fn send(&mut self, cmd: Cmd) {
        // `CoversWanted` is a fire-and-forget announcement; the worker answers it with no
        // event, so it must not count as a pending command.
        if matches!(cmd, Cmd::CoversWanted(_)) {
            let _ = self.tx.try_send(cmd);
            return;
        }
        self.busy = true;
        self.status_line = format!("{cmd:?}");
        if self.tx.try_send(cmd).is_ok() {
            self.pending += 1;
        }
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
        self.cfg.gui.nav_width = self.nav_width;
        self.cfg.gui.device_width = self.device_width;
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

    pub fn apply_event(&mut self, ev: Ev) {
        match ev {
            Ev::Root { nav, shelves } => {
                self.nav = nav;
                self.shelves = shelves;
                self.crumbs.clear();
                self.page = 1;
                self.next_page = None;
                self.prev_page = None;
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
                self.toasts.toast(msg);
                self.busy = false;
            }
            Ev::Info(msg) => {
                self.status_line = msg.clone();
                self.toasts.toast(msg);
                self.busy = false;
            }
            Ev::Warn(msg) => {
                self.status_line = msg.clone();
                self.toasts.toast(msg);
            }
            Ev::Error(msg) => {
                self.status_line = msg.clone();
                self.toasts.error(msg);
                self.busy = false;
            }
        }
    }
    fn render_nav(&mut self, ui: &mut Ui) {
        ui.heading("Server");
        if Button::new("Root")
            .size(ButtonSize::Small)
            .show(ui)
            .clicked()
        {
            self.send(Cmd::LoadRoot);
        }
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            // Leave room for the Go button; SearchInput consumes the rest of the row.
            let width = ui.available_width() - 54.0;
            SearchInput::new()
                .placeholder("Search books")
                .width(width)
                .show(ui, &mut self.query);
            if Button::new("Go").size(ButtonSize::Small).show(ui).clicked() {
                self.restart_trail();
                self.send(Cmd::Search(self.query.clone()));
            }
        });
        ui.add_space(8.0);
        ui.label("Navigation");
        // The lists scroll; the panel height is the window, so long nav lists stay usable.
        egui::ScrollArea::vertical()
            .id_salt("nav_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for item in self.nav.clone() {
                    let active = self.feed_title == item.title;
                    if ui.selectable_label(active, item.title.clone()).clicked() {
                        self.restart_trail();
                        self.send(Cmd::OpenFeed {
                            url: item.href.clone(),
                            title: item.title.clone(),
                        });
                    }
                }
                ui.add_space(8.0);
                ui.label("Shelves");
                for shelf in self.shelves.clone() {
                    let active = self.feed_title == shelf.title;
                    if ui.selectable_label(active, shelf.title.clone()).clicked() {
                        self.restart_trail();
                        self.send(Cmd::OpenFeed {
                            url: shelf.href.clone(),
                            title: shelf.title.clone(),
                        });
                    }
                }
            });
    }

    fn render_books(&mut self, ui: &mut Ui) {
        // Breadcrumbs: Root, then each opened feed; the tip is the current feed.
        let crumbs = self.crumbs.clone();
        let resp = Breadcrumb::new().show(ui, |bc| {
            if crumbs.is_empty() {
                let _ = bc.item("Root", None).current();
            } else {
                bc.item("Root", None);
                for (i, c) in crumbs.iter().enumerate() {
                    if i + 1 == crumbs.len() {
                        let _ = bc.item(&c.title, None).current();
                    } else {
                        bc.item(&c.title, None);
                    }
                }
            }
        });
        if let Some(idx) = resp.clicked {
            if crumbs.is_empty() {
                return;
            }
            if idx == 0 {
                self.crumbs.clear();
                self.page = 1;
                self.first_next = None;
                self.send(Cmd::LoadRoot);
            } else {
                let c = crumbs[idx - 1].clone();
                self.crumbs.truncate(idx);
                self.page = 1;
                self.first_next = None;
                self.send(Cmd::OpenFeed {
                    url: c.url.clone(),
                    title: c.title.clone(),
                });
            }
        }

        ui.horizontal(|ui| {
            ui.label(format!("{} books", self.books.len()));
            if let Some(t) = self.total {
                ui.label(format!("of {t}"));
            }
            ui.label(format!("page {}", self.page));
        });

        // Paging: arms' Pagination. Total pages come from the feed's advertised
        // total/itemsPerPage; each page's link is generated from the first `next` link
        // the server returned, so jumping straight to page 782 needs no hopping.
        let total_pages = self
            .total
            .zip(self.per_page)
            .map(|(t, p)| t.div_ceil(p))
            .unwrap_or(1);
        if total_pages > 1 {
            let resp = Pagination::new(self.page, total_pages).show(ui);
            if resp.changed && resp.page != self.page {
                self.page = resp.page;
                if let Some((tpl, from)) = self.first_next.clone()
                    && let Some(url) = page_link(&tpl, from, resp.page)
                {
                    self.send(Cmd::OpenFeed {
                        url,
                        title: self.feed_title.clone(),
                    });
                }
            }
        }

        // Selection bar: ticks accumulate, so the count is the upload batch.
        if !self.selected_books.is_empty() {
            ui.horizontal(|ui| {
                ui.label(format!("{} selected", self.selected_books.len()));
                if Button::new("Send to device")
                    .size(ButtonSize::Small)
                    .show(ui)
                    .clicked()
                {
                    self.send(Cmd::UploadBooks(
                        self.selected_books.clone(),
                        self.device_path.clone(),
                    ));
                }
            });
        }

        let theme = ui.ctx().armas_theme();

        // Hover tints a row one notch off the pane background: lighter on a dark
        // theme, darker on a light one.
        let dark = ui.ctx().style().visuals.dark_mode;
        let shade = |base: [u8; 3], f: f32| {
            egui::Color32::from_rgb(
                (base[0] as f32 * f).clamp(0.0, 255.0) as u8,
                (base[1] as f32 * f).clamp(0.0, 255.0) as u8,
                (base[2] as f32 * f).clamp(0.0, 255.0) as u8,
            )
        };
        let hover_bg = shade(theme.colors.background, if dark { 1.08 } else { 0.92 });
        egui::ScrollArea::vertical()
            .id_salt("book_list")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                for (i, entry) in self.books.clone().into_iter().enumerate() {
                    let open = entry.open_url();
                    let selected = self.selected_books.contains(&i);
                    // The frame paints its fill before the content, so a ticked row tints
                    let bg = if selected {
                        theme.accent()
                    } else if self.hovered_book == Some(i) {
                        hover_bg
                    } else {
                        egui::Color32::TRANSPARENT
                    };
                    let row = egui::Frame::new()
                        .fill(bg)
                        .corner_radius(6)
                        .inner_margin(egui::Margin::symmetric(6, 4))
                        .show(ui, |ui| {
                            // Three sections: checkbox at the left, title and full
                            // description in the middle, which grows to absorb every
                            // spare pixel, and the cover with the download button
                            // under it, hugging the right border.
                            let cover_url = entry.cover_url();
                            let cover = cover_url.as_deref().and_then(|u| self.covers.get(u));
                            let cover_w = cover.as_ref().map(|c| c.size[0] as f32).unwrap_or(0.0);
                            let cover_h = cover.as_ref().map(|c| c.size[1] as f32).unwrap_or(0.0);
                            let box_w =
                                ui.spacing().icon_width + ui.spacing().button_padding.x * 2.0;
                            let gap = ui.spacing().item_spacing.x;
                            let right = ui.max_rect().max.x;
                            // The right section always fits the row's button, cover
                            // present or not: width is the cover's or the label's.
                            let label_font = egui::FontId::proportional(theme.typography.sm);
                            let button_w = ui
                                .painter()
                                .layout_no_wrap(
                                    "Download".to_string(),
                                    label_font,
                                    egui::Color32::PLACEHOLDER,
                                )
                                .rect
                                .width()
                                + 24.0;
                            let right_w = cover_w.max(button_w);
                            let cover_x = right - right_w;
                            let middle_w =
                                (cover_x - ui.cursor().min.x - box_w - gap * 2.0).max(120.0);
                            let top = ui.cursor().min.y;
                            ui.horizontal(|ui| {
                                if open.is_none() {
                                    let mut ticked = selected;
                                    // The box rides at the vertical middle of the cover slot;
                                    // rows without a cover keep the plain left position.
                                    let slot = ui.allocate_ui_with_layout(
                                        egui::Vec2::new(box_w, cover_h),
                                        egui::Layout::centered_and_justified(
                                            egui::Direction::TopDown,
                                        ),
                                        |ui| ui.checkbox(&mut ticked, ""),
                                    );
                                    if slot.inner.changed() {
                                        if ticked {
                                            self.selected_books.push(i);
                                        } else {
                                            self.selected_books.retain(|x| *x != i);
                                        }
                                    }
                                }
                                ui.allocate_ui_with_layout(
                                    egui::Vec2::new(middle_w, ui.available_height()),
                                    egui::Layout::top_down(egui::Align::LEFT),
                                    |ui| {
                                        ui.label(
                                            egui::RichText::new(format!(
                                                "{} - {}",
                                                entry.title, entry.author
                                            ))
                                            .strong()
                                            .heading(),
                                        );
                                        // Calibre summaries are HTML; the whole text is laid
                                        // out with its formatting, never truncated.
                                        crate::html::render_segments(
                                            ui,
                                            &crate::html::html_segments(&entry.summary),
                                        );
                                    },
                                );
                                // The right section is pinned to the row's right border:
                                // its rect ends at the frame's inner right edge, wide
                                // enough for the cover and the button.
                                ui.scope_builder(
                                    egui::UiBuilder::new()
                                        .id_salt(("cover", i))
                                        .max_rect(egui::Rect::from_min_max(
                                            egui::pos2(cover_x, top),
                                            egui::pos2(right, top + cover_h + 34.0),
                                        ))
                                        .layout(egui::Layout::top_down(if cover.is_some() {
                                            egui::Align::Center
                                        } else {
                                            egui::Align::RIGHT
                                        })),
                                    |ui| {
                                        if let (Some(u), Some(image)) = (cover_url.as_ref(), &cover)
                                        {
                                            let tex = ui.ctx().load_texture(
                                                u,
                                                image.clone(),
                                                egui::TextureOptions::LINEAR,
                                            );
                                            ui.add(egui::Image::from_texture(&tex));
                                        }
                                        if open.is_none() {
                                            if Button::new("Download")
                                                .size(ButtonSize::Small)
                                                .show(ui)
                                                .clicked()
                                            {
                                                self.send(Cmd::DownloadBook(i));
                                            }
                                        } else if let Some(url) = open.clone()
                                            && Button::new("Open")
                                                .size(ButtonSize::Small)
                                                .show(ui)
                                                .clicked()
                                        {
                                            self.page = 1;
                                            self.first_next = None;
                                            self.send(Cmd::OpenFeed {
                                                url,
                                                title: entry.title.clone(),
                                            });
                                        }
                                    },
                                );
                            });
                            // The cover slot is the row's bottom space; pad so the row
                            // keeps that height when the text column is shorter.
                            let used = ui.cursor().min.y - top;
                            let want = cover.map(|c| c.size[1] as f32 + 26.0).unwrap_or(0.0);
                            if want > used {
                                ui.add_space(want - used);
                            }
                        });
                    if row.response.hovered() && ui.rect_contains_pointer(row.response.rect) {
                        // Repaint as the pointer leaves, so the tint clears.
                        ui.ctx().request_repaint();
                        self.hovered_book = Some(i);
                    } else if self.hovered_book == Some(i) {
                        self.hovered_book = None;
                    }
                }
            });
    }

    fn render_device(&mut self, ui: &mut Ui) {
        ui.heading("Device");
        if Button::new("Discover + refresh")
            .size(ButtonSize::Small)
            .show(ui)
            .clicked()
        {
            self.send(Cmd::RefreshDevice);
        }
        match &self.device_status {
            Some(s) => {
                ui.label(format!("{} fw {} ({} dBm)", s.device, s.version, s.rssi));
                ui.label(format!("heap {} free, mode {}", s.free_heap, s.mode));
            }
            None => {
                ui.label("no device");
            }
        }
        ui.label(format!("upload destination: {}", self.device_path));
        // The device root is a row of its own: clicking it sets the upload destination
        // to `/`, and its +/- box fetches the root listing.
        let mut items: Vec<TreeItem> = vec![TreeItem::folder("/", "/")];
        items.extend(self.device_tree.iter().flat_map(|(dir, files)| {
            files.iter().map(move |f| {
                let path = join_device_path(dir, &f.name);
                if f.is_directory {
                    TreeItem::folder(&f.name, &path)
                } else {
                    TreeItem::file(&f.name, &path)
                }
            })
        }));
        self.tree = self.tree.clone().items(items);
        let resp = self.tree.show(ui);
        // The +/- box reports the folder it toggled; the worker fetches its children
        // and the next frame paints them under it.
        if let Some(t) = resp.toggled {
            self.send(Cmd::DeviceList(t.to_string_lossy().to_string()));
        }
        // A folder row click sets the upload destination. A file row click selects it
        // as the download/delete target and moves the destination to its parent, so an
        // upload lands next to it.
        if let Some(sel) = resp.selected {
            let path = sel.to_string_lossy().to_string();
            let is_dir = path == "/"
                || self
                    .device_tree
                    .iter()
                    .find_map(|(dir, files)| {
                        files
                            .iter()
                            .find(|f| join_device_path(dir, &f.name) == path)
                            .map(|f| f.is_directory)
                    })
                    .unwrap_or(false);
            if is_dir {
                self.device_path = path.clone();
                self.selected_file = None;
                self.status_line = format!("upload destination: {path}");
            } else {
                let parent = parent_of(&path);
                self.selected_file = Some(path.clone());
                self.device_path = parent.clone();
                self.status_line = format!("selected: {path}, uploads to {parent}");
            }
        }
        let n = self.selected_books.len();

        // The prompt targets the folder last clicked in the tree (the upload destination).
        if Button::new("New folder")
            .size(ButtonSize::Small)
            .show(ui)
            .clicked()
        {
            self.new_folder_parent = self.device_path.clone();
            self.new_folder_name = String::new();
            self.new_folder_open = true;
            self.new_folder_opened_frame = self.frame;
        }
        // One row per action pair: the 300px panel clips a three-button row.
        if Button::new(format!("Upload {n} selected books"))
            .size(ButtonSize::Small)
            .show(ui)
            .clicked()
            && n > 0
        {
            self.send(Cmd::UploadBooks(
                self.selected_books.clone(),
                self.device_path.clone(),
            ));
        }
        ui.horizontal(|ui| {
            if Button::new("Download file")
                .size(ButtonSize::Small)
                .show(ui)
                .clicked()
                && let Some(p) = self.selected_file.clone()
            {
                self.send(Cmd::DeviceDownload(p));
            }
            if Button::new("Delete file")
                .variant(ButtonVariant::Secondary)
                .size(ButtonSize::Small)
                .show(ui)
                .clicked()
                && let Some(p) = self.selected_file.clone()
            {
                self.send(Cmd::DeviceDelete(p));
            }
        });
    }

    /// Settings modal: edits a draft copy of the config. Save applies it locally, sends
    /// `Cmd::ApplyConfig` (worker saves the file and rebuilds the OPDS client), then reloads
    /// the catalog and re-probes the device. Cancel discards the draft; Escape/backdrop click
    /// closes without saving.
    fn render_settings(&mut self, ctx: &Context) {
        if !self.settings_open {
            return;
        }
        let outcome = egui::Modal::new(egui::Id::new("settings_modal")).show(ctx, |ui| {
            let inner = Card::new()
                .variant(armas::CardVariant::Outlined)
                .show(ui, |ui| {
                    ui.heading("Settings");
                    ui.add_space(6.0);
                    let d = &mut self.settings_draft;
                    ui.label("OPDS server");
                    Input::new("http://host:6060/api/v1/opds")
                        .label("base_url")
                        .width(360.0)
                        .show(ui, &mut d.opds.base_url);
                    ui.horizontal(|ui| {
                        Input::new("username")
                            .label("username")
                            .width(170.0)
                            .show(ui, &mut d.opds.username);
                        Input::new("password")
                            .label("password")
                            .password(true)
                            .width(170.0)
                            .show(ui, &mut d.opds.password);
                    });
                    ui.add_space(10.0);
                    ui.label("Crosspoint device");
                    ui.horizontal(|ui| {
                        Input::new("manual_host")
                            .label("manual_host (discovery fallback)")
                            .width(210.0)
                            .show(ui, &mut d.device.manual_host);
                        Input::new("/Books")
                            .label("upload_dir")
                            .width(110.0)
                            .show(ui, &mut d.device.upload_dir);
                    });
                    ui.add_space(10.0);
                    ui.label("Paths");
                    Input::new("$HOME/.cache/xtesync")
                        .label("staging_dir")
                        .width(360.0)
                        .show(ui, &mut d.paths.staging_dir);
                    ui.add_space(10.0);
                    ui.label("Theme");
                    ui.horizontal(|ui| {
                        if ui.selectable_label(d.gui.theme == "dark", "dark").clicked() {
                            d.gui.theme = "dark".to_string();
                        }
                        if ui
                            .selectable_label(d.gui.theme == "light", "light")
                            .clicked()
                        {
                            d.gui.theme = "light".to_string();
                        }
                    });
                    ui.add_space(10.0);
                    ui.label("Book cover thumbnail height (px, 30-1000)");
                    Input::new("250")
                        .label("cover_size")
                        .width(110.0)
                        .show(ui, &mut self.cover_size_text);
                    ui.add_space(14.0);
                    ui.horizontal(|ui| {
                        if Button::new("Save")
                            .size(ButtonSize::Small)
                            .show(ui)
                            .clicked()
                        {
                            return ModalAction::Save;
                        }
                        if Button::new("Cancel")
                            .variant(ButtonVariant::Secondary)
                            .size(ButtonSize::Small)
                            .show(ui)
                            .clicked()
                        {
                            return ModalAction::Cancel;
                        }
                        ModalAction::Stay
                    })
                });
            (inner.inner, inner.response.rect)
        });
        let (inner, card_rect) = outcome.inner;
        let action = inner.inner;
        match action {
            ModalAction::Save => {
                self.cfg = self.settings_draft.clone();
                // An unparsable field keeps the previous size; any value lands in range.
                let size = self
                    .cover_size_text
                    .trim()
                    .parse::<u32>()
                    .unwrap_or(self.cfg.gui.cover_size);
                self.cfg.gui.cover_size =
                    size.clamp(crate::covers::MIN_COVER_SIZE, crate::covers::MAX_COVER_SIZE);
                self.cover_size_text = self.cfg.gui.cover_size.to_string();
                // Save applies the draft to the live config; the config file is not
                // touched here, it is written when the app exits.
                self.settings_open = false;
                // Cached covers are scaled for the old height; rows refetch at the new one.
                self.covers.clear();
                self.send(Cmd::ApplyConfig(self.cfg.clone()));
                self.send(Cmd::LoadRoot);
                self.send(Cmd::RefreshDevice);
            }
            ModalAction::Cancel => {
                self.settings_draft = self.cfg.clone();
                self.cover_size_text = self.cfg.cover_size().to_string();
                self.settings_open = false;
            }
            ModalAction::Stay => {
                // The modal backdrop covers the whole window, so a click inside the card
                // (typing in a field) must not close it; only a click outside or Escape does.
                // The click that opened the modal reports a click outside the card, so the
                // opening frame and its release frame are ignored.
                let opened = self.settings_opened_frame;
                let settled = self.frame > opened + 1;
                let clicked_outside = ctx.input(|i| {
                    i.pointer.any_click()
                        && !card_rect.contains(i.pointer.interact_pos().unwrap_or(egui::Pos2::ZERO))
                });
                let escape =
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                if settled && (clicked_outside || escape) {
                    self.settings_draft = self.cfg.clone();
                    self.cover_size_text = self.cfg.cover_size().to_string();
                    self.settings_open = false;
                }
            }
        }
    }

    /// New-folder prompt: Create sends `Cmd::DeviceMkdir(parent, name)`, the worker
    /// creates the folder and refetches the parent listing. Cancel, Escape, or a
    /// backdrop click closes the prompt; a name with `/` never reaches the device.
    fn render_new_folder(&mut self, ctx: &Context) {
        if !self.new_folder_open {
            return;
        }
        let parent = self.new_folder_parent.clone();
        let outcome = egui::Modal::new(egui::Id::new("new_folder_modal")).show(ctx, |ui| {
            let inner = Card::new().show(ui, |ui| {
                ui.heading(format!("New folder in {parent}"));
                ui.add_space(10.0);
                Input::new("folder name")
                    .label("name")
                    .width(220.0)
                    .show(ui, &mut self.new_folder_name);
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    if Button::new("Create")
                        .size(ButtonSize::Small)
                        .show(ui)
                        .clicked()
                    {
                        return ModalAction::Save;
                    }
                    if Button::new("Cancel")
                        .variant(ButtonVariant::Secondary)
                        .size(ButtonSize::Small)
                        .show(ui)
                        .clicked()
                    {
                        return ModalAction::Cancel;
                    }
                    ModalAction::Stay
                })
            });
            (inner.inner, inner.response.rect)
        });
        let (inner, card_rect) = outcome.inner;
        match inner.inner {
            ModalAction::Save => {
                self.new_folder_open = false;
                let name = self.new_folder_name.trim().to_string();
                if name.is_empty() {
                    self.status_line = "folder name is empty".to_string();
                } else if name.contains('/') {
                    self.status_line = "folder name must not contain /".to_string();
                } else {
                    self.send(Cmd::DeviceMkdir(parent, name));
                }
            }
            ModalAction::Cancel => {
                self.new_folder_open = false;
            }
            ModalAction::Stay => {
                // Same backdrop/Escape rule as the settings modal.
                let opened = self.new_folder_opened_frame;
                let settled = self.frame > opened + 1;
                let clicked_outside = ctx.input(|i| {
                    i.pointer.any_click()
                        && !card_rect.contains(i.pointer.interact_pos().unwrap_or(egui::Pos2::ZERO))
                });
                let escape =
                    ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, egui::Key::Escape));
                if settled && (clicked_outside || escape) {
                    self.new_folder_open = false;
                }
            }
        }
    }

    pub fn render(&mut self, ctx: &Context) {
        self.frame += 1;
        // `set_armas_theme` only styles arms widgets; panel backgrounds come from egui
        // `Visuals`, so both are switched together.
        if self.cfg.dark_theme() {
            ctx.set_armas_theme(Theme::dark());
            ctx.set_visuals(egui::Visuals::dark());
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
                    self.cover_size_text = self.cfg.cover_size().to_string();
                    self.settings_open = true;
                    self.settings_opened_frame = self.frame;
                }
            });
        });
        // The config supplies the starting widths. egui persists each panel's state
        // by id, so seeding here replaces whatever eframe's storage file kept, and
        // the config stays the single source of the layout.
        if !self.panels_seeded {
            self.panels_seeded = true;
            let height = ctx.input(|i| i.content_rect().height()).max(1.0);
            let seeds = [
                (egui::Id::from("nav"), self.nav_width),
                (egui::Id::from("device"), self.device_width),
            ];
            for (id, width) in seeds {
                let rect =
                    egui::Rect::from_min_size(egui::Pos2::ZERO, egui::Vec2::new(width, height));
                ctx.data_mut(|d| {
                    d.insert_persisted(id, egui::containers::panel::PanelState { rect });
                });
            }
        }

        SidePanel::left("nav")
            .resizable(true)
            .min_width(MIN_NAV_WIDTH)
            .max_width(MAX_NAV_WIDTH)
            .default_width(self.nav_width)
            .show(ctx, |ui| self.render_nav(ui));
        SidePanel::right("device")
            .resizable(true)
            .min_width(MIN_DEVICE_WIDTH)
            .max_width(MAX_DEVICE_WIDTH)
            .default_width(self.device_width)
            .show(ctx, |ui| self.render_device(ui));

        // The widths the separators are at now, read back from egui's panel state,
        // are what the config gets on exit.
        let nav_state = ctx.data_mut(|d| {
            d.get_persisted::<egui::containers::panel::PanelState>(egui::Id::from("nav"))
        });
        if let Some(state) = nav_state {
            self.nav_width = state.rect.width().clamp(MIN_NAV_WIDTH, MAX_NAV_WIDTH);
        }
        let device_state = ctx.data_mut(|d| {
            d.get_persisted::<egui::containers::panel::PanelState>(egui::Id::from("device"))
        });
        if let Some(state) = device_state {
            self.device_width = state.rect.width().clamp(MIN_DEVICE_WIDTH, MAX_DEVICE_WIDTH);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_books(ui);
            ui.add_space(6.0);
            ui.label(self.status_line.clone());
        });
        self.render_settings(ctx);
        self.render_new_folder(ctx);
        self.toasts.show(ctx);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.drain_events() > 0 {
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
        if self.pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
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

/// Worker state: the lists the UI is showing, so index commands resolve.
#[derive(Default)]
pub struct WorkerState {
    books: Vec<Entry>,
    /// Cached device folder listings (path -> children) for the tree.
    listings: HashMap<String, Vec<FileEntry>>,
    client: Option<DeviceClient>,
}

/// Runs the command worker: OPDS + device clients against the configured servers.
pub async fn worker(
    cfg: Config,
    targets: Vec<SocketAddr>,
    mut rx: mpsc::Receiver<Cmd>,
    tx: mpsc::Sender<Ev>,
) {
    let mut cfg = cfg;
    let mut opds = match OpdsClient::new(&cfg.opds) {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Ev::Error(e.to_string())).await;
            return;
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
                let client = opds.clone();
                let size = cfg.cover_size();
                let tx = tx.clone();
                let job_url = url.clone();
                let handle = tokio::spawn(async move {
                    let ev = cover_event(client, job_url, size).await;
                    let _ = tx.send(ev).await;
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
                let ev = run(&mut cfg, &targets, &mut opds, &mut state, cmd).await;
                if tx.send(ev).await.is_err() {
                    break;
                }
            }
        }
    }
}

/// One cover job: fetch the bytes, then decode and scale off the runtime's worker threads.
async fn cover_event(client: OpdsClient, url: String, size: u32) -> Ev {
    let Ok(u) = url::Url::parse(&url) else {
        return Ev::NoCover { url };
    };
    match client.bytes(&u).await {
        Ok(bytes) => {
            let decoded =
                tokio::task::spawn_blocking(move || crate::covers::thumbnail(&bytes, size)).await;
            match decoded {
                Ok(Ok(image)) => Ev::Cover { url, image },
                _ => Ev::NoCover { url },
            }
        }
        Err(_) => Ev::NoCover { url },
    }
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

/// Page `n`'s link, generated from the first `next` link: the query parameter whose value
/// is `from` (the page that link points at) gets `n` substituted; path, size, and any
/// search terms stay untouched.
pub fn page_link(next: &str, from: usize, n: usize) -> Option<String> {
    let mut u = url::Url::parse(next).ok()?;
    let query = u.query()?.to_string();
    let parts: Vec<String> = query
        .split('&')
        .map(|kv| match kv.split_once('=') {
            Some((k, v)) if v.parse::<usize>() == Ok(from) => format!("{k}={n}"),
            _ => kv.to_string(),
        })
        .collect();
    u.set_query(Some(&parts.join("&")));
    Some(u.to_string())
}

/// The page a feed URL asks for: its numeric `page` query parameter, when present.
pub fn page_in_url(url: &str) -> Option<usize> {
    let u = url::Url::parse(url).ok()?;
    u.query()?
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == "page")
        .and_then(|(_, v)| v.parse::<usize>().ok())
}

fn join_device_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

/// The folder a device path lives in: `/Books/a.epub` -> `/Books`, `/a.epub` -> `/`.
fn parent_of(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rfind('/') {
        None | Some(0) => "/".to_string(),
        Some(i) => trimmed[..i].to_string(),
    }
}

async fn run(
    cfg: &mut Config,
    targets: &[SocketAddr],
    opds: &mut OpdsClient,
    state: &mut WorkerState,
    cmd: Cmd,
) -> Ev {
    match cmd {
        // Cover jobs never reach `run`; the worker loop dispatches them to the pool.
        Cmd::FetchCover { .. } | Cmd::CoversWanted(_) => {
            Ev::Warn("cover jobs are dispatched by the worker loop".to_string())
        }
        Cmd::LoadRoot => match opds.browse().await {
            Ok((nav, shelves)) => Ev::Root { nav, shelves },
            Err(e) => Ev::Error(e.to_string()),
        },
        Cmd::OpenFeed { url, title } => match url::Url::parse(&url) {
            Ok(u) => match opds.feed(&u).await {
                Ok(feed) => {
                    state.books = feed.entries.clone();
                    feed_event(title, &u, feed)
                }
                Err(e) => Ev::Error(e.to_string()),
            },
            Err(e) => Ev::Error(format!("bad feed url {url}: {e}")),
        },
        Cmd::Search(q) => match opds.search(&q).await {
            Ok((u, feed)) => {
                state.books = feed.entries.clone();
                feed_event(format!("Search: {q}"), &u, feed)
            }
            Err(e) => Ev::Error(e.to_string()),
        },
        Cmd::DownloadBook(i) => {
            let Some(entry) = state.books.get(i).cloned() else {
                return Ev::Warn(format!("no book at index {i}"));
            };
            match opds.download(&entry, &cfg.staging_dir()).await {
                Ok(path) => Ev::Info(format!("downloaded {} -> {}", entry.title, path.display())),
                Err(e) => Ev::Error(format!("download of {} failed: {e}", entry.title)),
            }
        }
        Cmd::UploadBooks(idxs, dest) => {
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            if idxs.is_empty() {
                return Ev::Warn("no books selected".to_string());
            }
            let mut done: Vec<String> = Vec::new();
            let mut fails: Vec<String> = Vec::new();
            for i in idxs {
                let Some(entry) = state.books.get(i).cloned() else {
                    fails.push(format!("no book at index {i}"));
                    continue;
                };
                let Some(name) = entry.download_name() else {
                    fails.push(format!("{} has no filename", entry.title));
                    continue;
                };
                let local = cfg.staging_dir().join(&name);
                if !local.is_file() {
                    fails.push(format!("{name} is not downloaded yet"));
                    continue;
                }
                match client.upload(&local, &dest, true).await {
                    Ok(msg) => done.push(format!("{name} ({msg})")),
                    Err(e) => fails.push(format!("upload of {name} failed: {e}")),
                }
            }
            let msg = match (done.len(), fails.len()) {
                (n, 0) => format!("uploaded {n} books to {dest}: {}", done.join(", ")),
                (0, _) => fails.join("; "),
                (n, f) => format!("{n} uploaded, {f} failed: {}", fails.join("; ")),
            };
            if done.is_empty() {
                return Ev::Error(msg);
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
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            match client.list(&path).await {
                Ok(files) => {
                    state.listings.insert(path.clone(), files.clone());
                    Ev::DeviceFiles { path, files }
                }
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::DeviceDownload(path) => {
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            let name = path.rsplit('/').next().unwrap_or(&path).to_string();
            match client.download(&path, &cfg.staging_dir()).await {
                Ok(p) => Ev::Info(format!("downloaded {name} -> {}", p.display())),
                Err(e) => Ev::Error(format!("download of {name} failed: {e}")),
            }
        }
        Cmd::DeviceDelete(path) => {
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            match client.delete(std::slice::from_ref(&path)).await {
                Ok(()) => {
                    // Refetch the parent so the tree shows the folder without the file.
                    let parent = parent_of(&path);
                    match client.list(&parent).await {
                        Ok(files) => {
                            state.listings.insert(parent.clone(), files.clone());
                            Ev::DeviceFiles {
                                path: parent,
                                files,
                            }
                        }
                        Err(e) => Ev::Info(format!("deleted {path}; listing {parent} failed: {e}")),
                    }
                }
                Err(e) => Ev::Error(format!("delete of {path} failed: {e}")),
            }
        }
        Cmd::DeviceMkdir(parent, name) => {
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            match client.mkdir(&parent, &name).await {
                Ok(()) => {
                    // Refetch the parent so the new folder shows in the tree.
                    match client.list(&parent).await {
                        Ok(files) => {
                            state.listings.insert(parent.clone(), files.clone());
                            Ev::DeviceFiles {
                                path: parent,
                                files,
                            }
                        }
                        Err(e) => Ev::Info(format!("created {name}; listing {parent} failed: {e}")),
                    }
                }
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::ApplyConfig(new_cfg) => {
            *cfg = new_cfg;
            match OpdsClient::new(&cfg.opds) {
                Ok(c) => *opds = c,
                Err(e) => return Ev::Error(format!("settings: {e}")),
            }
            Ev::Info("settings applied".to_string())
        }
    }
}
