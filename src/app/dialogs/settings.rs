//! The Settings modal: the General tab's server list, device, paths, theme and
//! cover fields, and the Conversion tab's target device and pipeline toggles.

use armas::prelude::*;
use egui::Context;

use crate::app::{App, Cmd, SettingsTab};
use crate::config::ServerConfig;
use crate::ui::{ModalAction, ModalSpec, modal};

/// The server list panel's minimum height, in px: `max_height` only
/// clamps from above, the list's real floor is the card budget fed
/// down as `available`, so `Ui::set_min_height` on the panel is what
/// keeps the viewport tall on a short window. 144 × 1.6.
const SERVER_LIST_MIN_H: f32 = crate::ui::ROW_HEIGHT * 9.6;

impl App {
    /// Settings modal: edits a draft copy of the config. The form is split into two tabs —
    /// `General` (OPDS servers, device, paths, theme, cover size) and `Conversion` (the target
    /// display and every pipeline toggle, in two columns) — and the tab is chosen by the
    /// header labels. Save applies the whole draft (both tabs edit the same draft, so an
    /// unvisited tab keeps its values), sends `Cmd::ApplyConfig` (worker saves the file and
    /// rebuilds the OPDS client), then reloads the catalog and re-probes the device. Cancel
    /// discards the draft; Escape/backdrop click closes without saving.
    pub(crate) fn render_settings(&mut self, ctx: &Context) {
        if !self.settings_open {
            return;
        }
        let out = modal(
            ctx,
            ModalSpec {
                id: "settings_modal",
                title: "Settings".to_string(),
                // Dialog pads 24 per side, so 560's 512 of content fits the widest row:
                // the server list panel plus its two-column field grid.
                size: DialogSize::Custom(560.0),
                primary: "Save",
                opened: self.settings_opened_frame,
                frame: self.frame,
            },
            |ui, max_h| {
                // Two tabs: the connection, path, and look settings on General, every
                // conversion knob on Conversion. `selectable_label` is the same hit
                // target the form's own presets use.
                let tabs = ui
                    .horizontal(|ui| {
                        if ui
                            .selectable_label(self.settings_tab == SettingsTab::General, "General")
                            .clicked()
                        {
                            self.settings_tab = SettingsTab::General;
                        }
                        if ui
                            .selectable_label(
                                self.settings_tab == SettingsTab::Conversion,
                                "Conversion",
                            )
                            .clicked()
                        {
                            self.settings_tab = SettingsTab::Conversion;
                        }
                    })
                    .response
                    .rect
                    .height();
                ui.add_space(8.0);
                // Read once so the draft borrow below does not fight the tab field.
                let tab = self.settings_tab;
                // `max_h` is the card's height budget: the form scrolls inside the card,
                // and the footer's row stays visible below it. The closure returns the
                // height its content used, not the height it was handed — the card sizes
                // to the content, so a `Ui::columns` rect that fills the scroll area
                // cannot ratchet the card taller frame after frame.
                let form = egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(max_h)
                    .show(ui, |ui| {
                        let d = &mut self.settings_draft;
                        match tab {
                            SettingsTab::General => {
                                ui.label("OPDS servers");
                                let servers = &mut d.servers;
                                // The selected entry, clamped so add/remove keep the
                                // index inside the list every frame.
                                let mut sel =
                                    self.settings_server.min(servers.len().saturating_sub(1));
                                ui.horizontal(|ui| {
                                    // Fixed-size list panel: one row per server, the
                                    // name (or base_url fallback) as the row label.
                                    ui.vertical(|ui| {
                                        ui.set_width(120.0);
                                        ui.set_min_height(SERVER_LIST_MIN_H);
                                        let theme = ui.ctx().armas_theme();
                                        // Fixed-height scrollable server list; rows are
                                        // painted with the panes' shared selection style,
                                        // exactly like the staging panel's rows.
                                        egui::ScrollArea::vertical()
                                            .id_salt("server_list")
                                            .max_height(SERVER_LIST_MIN_H)
                                            .auto_shrink([false, false])
                                            .show(ui, |ui| {
                                                // Rows stack flush, like the staging list.
                                                ui.spacing_mut().item_spacing.y = 0.0;
                                                for (i, s) in servers.iter().enumerate() {
                                                    let (rect, resp) = crate::ui::row_strip(
                                                        ui,
                                                        ui.available_width(),
                                                        crate::ui::ROW_HEIGHT,
                                                        &theme,
                                                        i == sel,
                                                    );
                                                    crate::ui::row_label(
                                                        ui,
                                                        rect,
                                                        &s.label(),
                                                        theme.foreground(),
                                                    );
                                                    if resp.clicked() {
                                                        sel = i;
                                                    }
                                                }
                                            });
                                        ui.horizontal(|ui| {
                                            if ui.button("+").clicked() {
                                                servers.push(ServerConfig::default());
                                                sel = servers.len() - 1;
                                            }
                                            if ui
                                                .add_enabled(
                                                    !servers.is_empty(),
                                                    egui::Button::new("−"),
                                                )
                                                .clicked()
                                            {
                                                servers.remove(sel);
                                                sel = sel.min(servers.len().saturating_sub(1));
                                            }
                                            if ui
                                                .add_enabled(sel > 0, egui::Button::new("▲"))
                                                .clicked()
                                            {
                                                servers.swap(sel, sel - 1);
                                                sel -= 1;
                                            }
                                            if ui
                                                .add_enabled(
                                                    sel + 1 < servers.len(),
                                                    egui::Button::new("▼"),
                                                )
                                                .clicked()
                                            {
                                                servers.swap(sel, sel + 1);
                                                sel += 1;
                                            }
                                        });
                                    });
                                    ui.add(egui::Separator::default().vertical().spacing(8.0));
                                    // The fields edit the entry selected on the left, in
                                    // two columns: name/username left, url/password right.
                                    ui.vertical(|ui| {
                                        if let Some(s) = servers.get_mut(sel) {
                                            ui.columns(2, |uis| {
                                                for (col, ui) in uis.iter_mut().enumerate() {
                                                    let w = ui.available_width();
                                                    if col == 0 {
                                                        crate::ui::TextField::new("server name")
                                                            .label("Server name")
                                                            .width(w)
                                                            .show(ui, &mut s.name);
                                                        crate::ui::TextField::new("username")
                                                            .label("Username")
                                                            .width(w)
                                                            .show(ui, &mut s.username);
                                                    } else {
                                                        crate::ui::TextField::new(
                                                            "http://host:6060/api/v1/opds",
                                                        )
                                                        .label("Server URL")
                                                        .width(w)
                                                        .show(ui, &mut s.base_url);
                                                        crate::ui::TextField::new("password")
                                                            .label("Password")
                                                            .password(true)
                                                            .width(w)
                                                            .show(ui, &mut s.password);
                                                    }
                                                }
                                            });
                                        }
                                    });
                                });
                                self.settings_server = sel;
                                // The fields below sit in the same two-column grid the
                                // server fields use, each filling its column's width, so
                                // every field in the form is the same width.
                                ui.add_space(8.0);
                                ui.label("Device");
                                ui.columns(2, |uis| {
                                    for (col, ui) in uis.iter_mut().enumerate() {
                                        let w = ui.available_width();
                                        if col == 0 {
                                            crate::ui::TextField::new("blank = auto-discover")
                                                .label("Device IP address")
                                                .width(w)
                                                .show(ui, &mut d.device.manual_host);
                                        } else {
                                            crate::ui::TextField::new("/Books")
                                                .label("Upload directory")
                                                .width(w)
                                                .show(ui, &mut d.device.upload_dir);
                                        }
                                    }
                                });
                                ui.add_space(8.0);
                                ui.label("Paths");
                                ui.columns(2, |uis| {
                                    let w = uis[0].available_width();
                                    crate::ui::TextField::new("$HOME/.cache/xtesync")
                                        .label("Staging directory")
                                        .width(w)
                                        .show(&mut uis[0], &mut d.paths.staging_dir);
                                });
                                ui.add_space(8.0);
                                ui.label("Display");
                                ui.columns(2, |uis| {
                                    let w = uis[0].available_width();
                                    crate::ui::TextField::new("250")
                                        .label("Cover thumbnail height (px)")
                                        .width(w)
                                        .show(&mut uis[0], &mut self.cover_size_text);
                                    uis[1].label("Theme");
                                    uis[1].horizontal(|ui| {
                                        if ui
                                            .selectable_label(d.gui.theme == "dark", "Dark")
                                            .clicked()
                                        {
                                            d.gui.theme = "dark".to_string();
                                        }
                                        if ui
                                            .selectable_label(d.gui.theme == "light", "Light")
                                            .clicked()
                                        {
                                            d.gui.theme = "light".to_string();
                                        }
                                    });
                                });
                                // The rows' rects, one per row plus the gaps between them.
                                ui.cursor().min.y - ui.max_rect().min.y
                            }
                            SettingsTab::Conversion => {
                                let preset = ui
                                    .horizontal(|ui| {
                                        ui.label("Target device");
                                        if ui
                                            .selectable_label(
                                                d.optimize.device == "x4",
                                                "X4 (480x800)",
                                            )
                                            .clicked()
                                        {
                                            d.optimize.device = "x4".to_string();
                                        }
                                        if ui
                                            .selectable_label(
                                                d.optimize.device == "x3",
                                                "X3 (528x792)",
                                            )
                                            .clicked()
                                        {
                                            d.optimize.device = "x3".to_string();
                                        }
                                    })
                                    .response
                                    .rect
                                    .height();
                                ui.add_space(4.0);
                                // Sixteen toggles in two columns, so every label starts on the
                                // same x: image steps on the left, text and structure on the
                                // right. A column's rect fills the whole scroll area, so the
                                // measured height is what each column's cursor advanced by —
                                // the checkbox stack — not the rect, which tracks the card's
                                // height and would grow it every frame.
                                let columns = ui.columns(2, |cols| {
                                    let (left, right) = cols.split_at_mut(1);
                                    left[0].label("Image pipeline");
                                    for (on, label) in [
                                        (&mut d.optimize.images, "convert images to baseline JPEG"),
                                        (&mut d.optimize.grayscale, "grayscale"),
                                        (&mut d.optimize.dither, "Floyd-Steinberg dithering"),
                                        (&mut d.optimize.quantize, "4-level e-ink palette"),
                                        (&mut d.optimize.contrast, "contrast boost (1.5x)"),
                                        (
                                            &mut d.optimize.light_novel,
                                            "Light Novel mode (rotate/split)",
                                        ),
                                        (&mut d.optimize.generate_cover, "generate missing cover"),
                                        (&mut d.optimize.svg_cover, "fix SVG cover wrappers"),
                                    ] {
                                        left[0].checkbox(on, label);
                                    }
                                    right[0].label("Text & structure");
                                    for (on, label) in [
                                        (
                                            &mut d.optimize.strip_attrs,
                                            "strip decorative attributes",
                                        ),
                                        (&mut d.optimize.unused_css, "remove unused CSS rules"),
                                        (&mut d.optimize.fonts, "remove embedded fonts"),
                                        (
                                            &mut d.optimize.whitespace,
                                            "clean empty paragraphs + page breaks",
                                        ),
                                        (&mut d.optimize.text_cleanup, "text cleanup"),
                                        (
                                            &mut d.optimize.normalize_quotes,
                                            "normalize smart quotes",
                                        ),
                                        (&mut d.optimize.clean_metadata, "strip store metadata"),
                                        (&mut d.optimize.fix_toc, "repair / regenerate TOC"),
                                    ] {
                                        right[0].checkbox(on, label);
                                    }
                                    (left[0].cursor().min.y - left[0].max_rect().min.y)
                                        .max(right[0].cursor().min.y - right[0].max_rect().min.y)
                                });
                                preset + 4.0 + columns
                            }
                        }
                    });
                // The card sizes to the form: the tab strip, the 8 px gap, and the
                // form's used height.
                (ModalAction::Stay, tabs + 8.0 + form.inner)
            },
        );
        if matches!(out.action, ModalAction::Save) {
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
            // The nav/shelf links carry the old server's absolute hrefs; drop them
            // so the root dropdown can't request the old host after a save.
            self.nav.clear();
            self.shelves.clear();
            // Reorder/remove in the draft can leave the active index past the end.
            self.active_server = self
                .active_server
                .min(self.cfg.servers.len().saturating_sub(1));
            // The server row selected in the General tab's list becomes the server
            // the app queries; a save from the Conversion tab keeps the dropdown's
            // pick (its selection is only an edit target).
            if self.settings_tab == SettingsTab::General {
                self.active_server = self
                    .settings_server
                    .min(self.cfg.servers.len().saturating_sub(1));
            }
            self.send(Cmd::ApplyConfig(self.cfg.clone(), self.active_server));
            self.send(Cmd::LoadRoot);
            self.send(Cmd::RefreshDevice);
        } else if matches!(out.action, ModalAction::Cancel) || out.close {
            self.settings_draft = self.cfg.clone();
            self.cover_size_text = self.cfg.cover_size().to_string();
            self.settings_open = false;
        }
    }
}
