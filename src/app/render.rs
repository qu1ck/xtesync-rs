//! The root render: the theme and visuals, the top bar and status bar, the two
//! resizable side panels with their separator bookkeeping, the central book
//! list, and the modals on top.

use armas::prelude::*;
use egui::{Context, SidePanel};

use crate::app::{
    App, MAX_DEVICE_WIDTH, MIN_BOOKS_WIDTH, MIN_DEVICE_WIDTH, MIN_STAGING_WIDTH, SettingsTab,
    armas_theme,
};

impl App {
    pub fn render(&mut self, ctx: &Context) {
        self.frame += 1;
        // `set_armas_theme` only styles arms widgets; panel backgrounds come from egui
        // `Visuals`, so both are switched together.
        if self.cfg.dark_theme() {
            ctx.set_armas_theme(armas_theme(true));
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
            ctx.set_armas_theme(armas_theme(false));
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
