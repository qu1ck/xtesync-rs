//! egui app: three panes — OPDS navigation/shelves/search on the left, the
//! book list in the centre, the Crosspoint device pane on the right.
//!
//! All network work runs on a tokio worker task; the UI talks to it over an
//! mpsc channel and drains events every frame.

use armas::prelude::*;
use egui::{Context, SidePanel, Ui};
use tokio::sync::mpsc;

use crate::config::Config;
use crate::device::{DeviceClient, DeviceStatus, FileEntry};
use crate::discovery::resolve_device;
use crate::opds::{Entry, Nav, OpdsClient, Shelf};

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    LoadRoot,
    OpenFeed { url: String, title: String },
    Search(String),
    DownloadBook(usize),
    RefreshDevice,
    DeviceList(String),
    UploadBook(usize),
    DeviceDownload(usize),
    DeviceDelete(usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    Root { nav: Vec<Nav>, shelves: Vec<Shelf> },
    Feed { title: String, books: Vec<Entry> },
    DeviceStatus(DeviceStatus),
    DeviceFiles { path: String, files: Vec<FileEntry> },
    Info(String),
    Warn(String),
    Error(String),
}

pub struct App {
    tx: mpsc::Sender<Cmd>,
    rx: mpsc::Receiver<Ev>,
    pub nav: Vec<Nav>,
    pub shelves: Vec<Shelf>,
    pub feed_title: String,
    pub books: Vec<Entry>,
    pub selected_book: Option<usize>,
    pub query: String,
    pub device_status: Option<DeviceStatus>,
    pub device_path: String,
    pub device_files: Vec<FileEntry>,
    pub selected_file: Option<usize>,
    pub status_line: String,
    pub busy: bool,
    /// Commands sent and not yet answered by a worker event; keeps the frame loop
    /// repainting while a command is in flight, so events are never left undrained.
    pub pending: usize,
    toasts: ToastManager,
}

impl App {
    pub fn new(tx: mpsc::Sender<Cmd>, rx: mpsc::Receiver<Ev>) -> Self {
        let mut app = Self {
            tx,
            rx,
            nav: Vec::new(),
            shelves: Vec::new(),
            feed_title: String::from("OPDS"),
            books: Vec::new(),
            selected_book: None,
            query: String::new(),
            device_status: None,
            device_path: "/".to_string(),
            device_files: Vec::new(),
            selected_file: None,
            status_line: String::from("idle"),
            busy: false,
            pending: 0,
            toasts: ToastManager::new(),
        };
        // Startup: load the OPDS root and probe the device.
        app.send(Cmd::LoadRoot);
        app.send(Cmd::RefreshDevice);
        app
    }

    /// Sends a command to the worker; the UI never blocks.
    pub fn send(&mut self, cmd: Cmd) {
        self.busy = true;
        self.status_line = format!("{cmd:?}");
        let tx = self.tx.clone();
        if tx.try_send(cmd).is_ok() {
            self.pending += 1;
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
                self.status_line = format!(
                    "root: {} links, {} shelves",
                    self.nav.len(),
                    self.shelves.len()
                );
                self.busy = false;
            }
            Ev::Feed { title, books } => {
                self.feed_title = title;
                self.books = books;
                self.selected_book = None;
                self.status_line = format!("{} books", self.books.len());
                self.busy = false;
            }
            Ev::DeviceStatus(status) => {
                self.status_line = format!(
                    "device {} fw {} heap {} uptime {}",
                    status.device, status.version, status.free_heap, status.uptime
                );
                self.device_status = Some(status);
                self.busy = false;
                // A successful status probe is the cue to show the current folder.
                self.send(Cmd::DeviceList(self.device_path.clone()));
            }
            Ev::DeviceFiles { path, files } => {
                self.device_path = path;
                self.device_files = files;
                self.selected_file = None;
                self.status_line =
                    format!("{} items in {}", self.device_files.len(), self.device_path);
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
        ui.add_space(8.0);
        ui.label("Navigation");
        for item in self.nav.clone() {
            let active = self.feed_title == item.title;
            if ui.selectable_label(active, item.title.clone()).clicked() {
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
                self.send(Cmd::OpenFeed {
                    url: shelf.href.clone(),
                    title: shelf.title.clone(),
                });
            }
        }
        ui.add_space(8.0);
        ui.horizontal(|ui| {
            // Leave room for the Go button; SearchInput consumes the rest of the row.
            let width = ui.available_width() - 54.0;
            SearchInput::new()
                .placeholder("Search books")
                .width(width)
                .show(ui, &mut self.query);
            if Button::new("Go").size(ButtonSize::Small).show(ui).clicked() {
                self.send(Cmd::Search(self.query.clone()));
            }
        });
    }

    fn render_books(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.heading(&self.feed_title);
            ui.label(format!("{} books", self.books.len()));
        });
        for (i, book) in self.books.clone().into_iter().enumerate() {
            let card = Card::new()
                .variant(armas::CardVariant::Outlined)
                .clickable(true);
            let resp = ui.push_id(format!("book_{i}"), |ui| {
                card.show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(format!("{} - {}", book.title, book.author));
                        if Button::new("Download")
                            .size(ButtonSize::Small)
                            .show(ui)
                            .clicked()
                        {
                            self.send(Cmd::DownloadBook(i));
                        }
                    });
                    ui.label(book.summary.clone());
                })
            });
            if resp.inner.clicked() {
                self.selected_book = Some(i);
            }
            if self.selected_book == Some(i) {
                ui.label("selected for upload");
            }
        }
        if let Some(i) = self.selected_book {
            ui.horizontal(|ui| {
                ui.label(format!("selected: {}", self.books[i].title));
                if Button::new("Send to device")
                    .size(ButtonSize::Small)
                    .show(ui)
                    .clicked()
                {
                    self.send(Cmd::UploadBook(i));
                }
            });
        }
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
        ui.label(format!("path: {}", self.device_path));
        if Button::new("List current folder")
            .size(ButtonSize::Small)
            .show(ui)
            .clicked()
        {
            self.send(Cmd::DeviceList(self.device_path.clone()));
        }
        let items: Vec<TreeItem> = self
            .device_files
            .iter()
            .map(|f| {
                let path = format!("{}/{}", self.device_path, f.name);
                if f.is_directory {
                    TreeItem::folder(&f.name, &path)
                } else {
                    TreeItem::file(&f.name, &path)
                }
            })
            .collect();
        let resp = TreeView::new()
            .items(items)
            .root_path(self.device_path.clone())
            .show(ui);
        if let Some(sel) = resp.selected {
            let name = sel.to_string_lossy().to_string();
            let idx = self
                .device_files
                .iter()
                .position(|f| format!("{}/{}", self.device_path, f.name) == name);
            self.selected_file = idx;
        }
        ui.horizontal(|ui| {
            if Button::new("Upload selected book")
                .size(ButtonSize::Small)
                .show(ui)
                .clicked()
                && let Some(i) = self.selected_book
            {
                self.send(Cmd::UploadBook(i));
            }
            if Button::new("Download file")
                .size(ButtonSize::Small)
                .show(ui)
                .clicked()
                && let Some(i) = self.selected_file
            {
                self.send(Cmd::DeviceDownload(i));
            }
            if Button::new("Delete file")
                .variant(ButtonVariant::Secondary)
                .size(ButtonSize::Small)
                .show(ui)
                .clicked()
                && let Some(i) = self.selected_file
            {
                self.send(Cmd::DeviceDelete(i));
            }
        });
    }

    pub fn render(&mut self, ctx: &Context) {
        ctx.set_armas_theme(Theme::dark());
        SidePanel::left("nav")
            .exact_width(260.0)
            .show(ctx, |ui| self.render_nav(ui));
        SidePanel::right("device")
            .exact_width(300.0)
            .show(ctx, |ui| self.render_device(ui));
        egui::CentralPanel::default().show(ctx, |ui| {
            self.render_books(ui);
            ui.add_space(6.0);
            ui.label(self.status_line.clone());
        });
        self.toasts.show(ctx);
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &Context, _frame: &mut eframe::Frame) {
        if self.drain_events() > 0 {
            ctx.request_repaint();
        }
        if self.pending > 0 {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
        self.render(ctx);
    }
}

/// Worker state: the lists the UI is showing, so index commands resolve.
#[derive(Default)]
pub struct WorkerState {
    books: Vec<Entry>,
    files: Vec<FileEntry>,
    device_path: String,
    client: Option<DeviceClient>,
}

/// Runs the command worker: OPDS + device clients against the configured servers.
pub async fn worker(cfg: Config, mut rx: mpsc::Receiver<Cmd>, tx: mpsc::Sender<Ev>) {
    let opds = match OpdsClient::new(&cfg.opds) {
        Ok(c) => c,
        Err(e) => {
            let _ = tx.send(Ev::Error(e.to_string())).await;
            return;
        }
    };
    let mut state = WorkerState::default();
    while let Some(cmd) = rx.recv().await {
        let ev = run(&cfg, &opds, &mut state, cmd).await;
        if tx.send(ev).await.is_err() {
            break;
        }
    }
}

fn join_device_path(dir: &str, name: &str) -> String {
    if dir.ends_with('/') {
        format!("{dir}{name}")
    } else {
        format!("{dir}/{name}")
    }
}

async fn run(cfg: &Config, opds: &OpdsClient, state: &mut WorkerState, cmd: Cmd) -> Ev {
    match cmd {
        Cmd::LoadRoot => match opds.browse().await {
            Ok((nav, shelves)) => Ev::Root { nav, shelves },
            Err(e) => Ev::Error(e.to_string()),
        },
        Cmd::OpenFeed { url, title } => match url::Url::parse(&url) {
            Ok(u) => match opds.feed(&u).await {
                Ok(feed) => {
                    state.books = feed.entries.clone();
                    Ev::Feed {
                        title,
                        books: feed.entries,
                    }
                }
                Err(e) => Ev::Error(e.to_string()),
            },
            Err(e) => Ev::Error(format!("bad feed url {url}: {e}")),
        },
        Cmd::Search(q) => match opds.search(&q).await {
            Ok(feed) => {
                state.books = feed.entries.clone();
                Ev::Feed {
                    title: format!("Search: {q}"),
                    books: feed.entries,
                }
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
        Cmd::UploadBook(i) => {
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            let Some(entry) = state.books.get(i).cloned() else {
                return Ev::Warn(format!("no book at index {i}"));
            };
            let Some(name) = entry.download_name() else {
                return Ev::Warn("book has no filename".to_string());
            };
            let local = cfg.staging_dir().join(&name);
            if !local.is_file() {
                return Ev::Warn(format!("{name} is not downloaded yet"));
            }
            match client.upload(&local, &cfg.device.upload_dir, true).await {
                Ok(msg) => Ev::Info(format!("uploaded {name}: {msg}")),
                Err(e) => Ev::Error(format!("upload of {name} failed: {e}")),
            }
        }
        Cmd::RefreshDevice => {
            match resolve_device(cfg, std::time::Duration::from_millis(1500)).await {
                Ok(r) => match DeviceClient::new(&r.host) {
                    Ok(client) => {
                        state.client = Some(client);
                        match state.client.as_ref().unwrap().status().await {
                            Ok(s) => Ev::DeviceStatus(s),
                            Err(e) => Ev::Error(format!("{} status failed: {e}", r.host)),
                        }
                    }
                    Err(e) => Ev::Error(e.to_string()),
                },
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::DeviceList(path) => {
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            match client.list(&path).await {
                Ok(files) => {
                    state.files = files.clone();
                    state.device_path = path.clone();
                    Ev::DeviceFiles { path, files }
                }
                Err(e) => Ev::Error(e.to_string()),
            }
        }
        Cmd::DeviceDownload(i) => {
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            let Some(f) = state.files.get(i) else {
                return Ev::Warn(format!("no file at index {i}"));
            };
            if f.is_directory {
                return Ev::Warn(format!("{} is a folder", f.name));
            }
            let path = join_device_path(&state.device_path, &f.name);
            match client.download(&path, &cfg.staging_dir()).await {
                Ok(p) => Ev::Info(format!("downloaded {} -> {}", f.name, p.display())),
                Err(e) => Ev::Error(format!("download of {} failed: {e}", f.name)),
            }
        }
        Cmd::DeviceDelete(i) => {
            let Some(client) = state.client.as_ref() else {
                return Ev::Warn("no device resolved".to_string());
            };
            let Some(f) = state.files.get(i) else {
                return Ev::Warn(format!("no file at index {i}"));
            };
            let path = join_device_path(&state.device_path, &f.name);
            match client.delete(&[path]).await {
                Ok(()) => match client.list(&state.device_path).await {
                    Ok(files) => {
                        state.files = files.clone();
                        Ev::DeviceFiles {
                            path: state.device_path.clone(),
                            files,
                        }
                    }
                    Err(e) => Ev::Error(e.to_string()),
                },
                Err(e) => Ev::Error(e.to_string()),
            }
        }
    }
}
