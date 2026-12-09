//! Startup and exit: building the app with its first commands, and the eframe
//! hooks that fold the panel widths into the config and write it when the
//! window closes.

use std::collections::HashMap;
use tokio::sync::mpsc;

use armas::prelude::*;
use egui::Context;

use crate::app::{
    App, Cmd, Ev, MAX_DEVICE_WIDTH, MIN_DEVICE_WIDTH, MIN_STAGING_WIDTH, SettingsTab, TransferKind,
};
use crate::config::Config;
use crate::covers::CoverCache;
use crate::tree::TreeView;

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
