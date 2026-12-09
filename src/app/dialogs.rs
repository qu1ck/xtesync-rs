//! The two modals: the Settings form and the new-folder prompt, both on
//! [`crate::ui::modal`].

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
                // Dialog pads 24 per side, so 560 fits the widest row (the 360-wide
                // base_url input plus its label).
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
                                                    let (rect, resp) = ui.allocate_exact_size(
                                                        egui::Vec2::new(
                                                            ui.available_width(),
                                                            crate::ui::ROW_HEIGHT,
                                                        ),
                                                        egui::Sense::click(),
                                                    );
                                                    crate::ui::paint_row(
                                                        ui,
                                                        rect,
                                                        &theme,
                                                        i == sel,
                                                        resp.hovered(),
                                                    );
                                                    let font = egui::FontId::proportional(13.0);
                                                    let pad = f32::from(crate::ui::ROW_PADDING);
                                                    ui.painter().text(
                                                        egui::pos2(
                                                            rect.left() + pad,
                                                            rect.center().y,
                                                        ),
                                                        egui::Align2::LEFT_CENTER,
                                                        s.label(),
                                                        font,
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
                                                            .label("name")
                                                            .width(w)
                                                            .show(ui, &mut s.name);
                                                        crate::ui::TextField::new("username")
                                                            .label("username")
                                                            .width(w)
                                                            .show(ui, &mut s.username);
                                                    } else {
                                                        crate::ui::TextField::new(
                                                            "http://host:6060/api/v1/opds",
                                                        )
                                                        .label("base_url")
                                                        .width(w)
                                                        .show(ui, &mut s.base_url);
                                                        crate::ui::TextField::new("password")
                                                            .label("password")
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
                                ui.horizontal(|ui| {
                                    ui.label("Crosspoint device");
                                    ui.label(
                                "manual_host (discovery fallback; device web server is on port 80)",
                            );
                                    crate::ui::TextField::new("manual_host")
                                        .width(210.0)
                                        .show(ui, &mut d.device.manual_host);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("upload_dir");
                                    crate::ui::TextField::new("/Books")
                                        .width(110.0)
                                        .show(ui, &mut d.device.upload_dir);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Paths");
                                    ui.label("staging_dir");
                                    crate::ui::TextField::new("$HOME/.cache/xtesync")
                                        .width(360.0)
                                        .show(ui, &mut d.paths.staging_dir);
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Theme");
                                    if ui.selectable_label(d.gui.theme == "dark", "dark").clicked()
                                    {
                                        d.gui.theme = "dark".to_string();
                                    }
                                    if ui
                                        .selectable_label(d.gui.theme == "light", "light")
                                        .clicked()
                                    {
                                        d.gui.theme = "light".to_string();
                                    }
                                });
                                ui.horizontal(|ui| {
                                    ui.label("Book cover thumbnail height (px, 30-1000)");
                                    crate::ui::TextField::new("250")
                                        .label("cover_size")
                                        .width(110.0)
                                        .show(ui, &mut self.cover_size_text);
                                });
                                // The rows' rects, one per row plus the gaps between them.
                                ui.cursor().min.y - ui.max_rect().min.y
                            }
                            SettingsTab::Conversion => {
                                let preset = ui
                                    .horizontal(|ui| {
                                        ui.label("target display");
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
                                    left[0].label("image pipeline");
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
                                    right[0].label("text & structure");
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

    /// Conversion progress popup: the step the worker reported last — clamped to a
    /// fixed five-line block, ellipsized past that ([`crate::ui::progress_line`]) so
    /// the card never resizes as book names vary in length — a progress bar
    /// for the whole batch, and `Cancel conversion`. Cancel sends
    /// `Cmd::CancelConvert`; the book in flight finishes, the batch stops, and the
    /// `Ev::Converted` that closes the popup opens the summary. The pipeline never
    /// runs on the GUI thread: the worker converts on a blocking thread and the UI
    /// only drains the events.
    pub(crate) fn render_convert_progress(&mut self, ctx: &Context) {
        if !self.convert_active {
            return;
        }
        let out = modal(
            ctx,
            ModalSpec {
                id: "convert_progress_modal",
                title: "Converting".to_string(),
                size: DialogSize::Custom(460.0),
                primary: "Cancel conversion",
                opened: self.convert_opened,
                frame: self.frame,
            },
            |ui, _| {
                let step = ui
                    .vertical(|ui| {
                        crate::ui::progress_line(ui, &self.convert_text);
                        ui.add_space(6.0);
                        ui.add(
                            egui::ProgressBar::new(self.convert_fraction)
                                .text(format!("{:.0}%", self.convert_fraction * 100.0)),
                        );
                    })
                    .response
                    .rect
                    .height();
                (ModalAction::Stay, step)
            },
        );
        if matches!(out.action, ModalAction::Save) {
            self.send(Cmd::CancelConvert);
        }
    }

    /// Transfer progress popup: for a download or upload batch, the per-book line
    /// the worker reported last — clamped to a fixed five-line block, ellipsized
    /// past that ([`crate::ui::progress_line`]) — above a progress bar for the
    /// whole batch. The batch can only be left by cancelling it: every dismissal —
    /// the primary button ("Cancel download"/"Cancel upload"), Cancel, ✕, Escape,
    /// the backdrop — sends `Cmd::CancelTransfer`; the worker stops after the
    /// current book, and the batch's terminal event (`Ev::Staged`, `Ev::Uploaded`,
    /// or the failure event) is what closes the popup. The status bar mirrors each
    /// book's line while it runs.
    pub(crate) fn render_transfer_progress(&mut self, ctx: &Context) {
        if !self.transfer_popup {
            return;
        }
        let primary = format!("Cancel {}", self.transfer_kind.noun());
        let out = modal(
            ctx,
            ModalSpec {
                id: "transfer_progress_modal",
                title: self.transfer_kind.title().to_string(),
                size: DialogSize::Custom(460.0),
                primary: &primary,
                opened: self.transfer_opened,
                frame: self.frame,
            },
            |ui, _| {
                let step = ui
                    .vertical(|ui| {
                        crate::ui::progress_line(ui, &self.transfer_text);
                        ui.add_space(6.0);
                        ui.add(
                            egui::ProgressBar::new(self.transfer_fraction)
                                .text(format!("{:.0}%", self.transfer_fraction * 100.0)),
                        );
                    })
                    .response
                    .rect
                    .height();
                (ModalAction::Stay, step)
            },
        );
        if matches!(out.action, ModalAction::Save | ModalAction::Cancel) || out.close {
            // Cancelling is the only way out: the worker stops after the current
            // book, and the batch's terminal event is what closes the popup.
            self.send(Cmd::CancelTransfer);
        }
    }

    /// Conversion summary modal: a table with one row per book of the batch —
    /// the book's name (no format extension, no `.opt` marker), the number of
    /// images the pipeline processed, and the optimized size in KB with its
    /// share of the original. A failed book's row carries its error in place of
    /// the size. The table is a scroll area clamped to the window's client
    /// height (minus the header/footer allowance), so with a long batch the
    /// `Close` button stays on screen. `Close` (the primary button), Escape, or
    /// a backdrop click dismisses it.
    pub(crate) fn render_summary(&mut self, ctx: &Context) {
        if !self.summary_open {
            return;
        }
        let out = modal(
            ctx,
            ModalSpec {
                id: "summary_modal",
                title: "Conversion summary".to_string(),
                size: DialogSize::Custom(560.0),
                primary: "Close",
                opened: self.summary_opened_frame,
                frame: self.frame,
            },
            |ui, max_h| {
                // The table scrolls inside the card's height budget, so `Close` is
                // always on screen.
                let list = egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(max_h)
                    .show(ui, |ui| {
                        // The grid id carries the opening frame: a grid's column
                        // widths live in egui data and only grow, so a fresh id per
                        // batch keeps the previous batch's long names from widening
                        // this batch's columns.
                        egui::Grid::new(("summary_table", self.summary_opened_frame))
                            .num_columns(3)
                            .max_col_width(200.0)
                            .spacing(egui::vec2(12.0, 4.0))
                            .show(ui, |ui| {
                                ui.strong("Name");
                                ui.strong("Images");
                                ui.strong("Size");
                                ui.end_row();
                                for (name, r) in &self.summary {
                                    ui.label(summary_name(name));
                                    if r.success {
                                        ui.label(r.images_converted.to_string());
                                        ui.label(size_cell(r));
                                    } else {
                                        ui.label("—");
                                        ui.label(format!("failed: {}", r.error));
                                    }
                                    ui.end_row();
                                }
                            });
                        // The height the list used, not the height allocated to it.
                        ui.cursor().min.y - ui.max_rect().min.y
                    });
                // The card sizes to the report list, clamped by the budget.
                (ModalAction::Stay, list.inner)
            },
        );
        if matches!(out.action, ModalAction::Save | ModalAction::Cancel) || out.close {
            self.summary_open = false;
        }
    }

    /// New-folder prompt: Create, or Enter in the name field, sends
    /// `Cmd::DeviceMkdir(parent, name)`; the worker creates the folder and refetches
    /// the parent listing. The field takes keyboard focus on the frame the prompt
    /// opens. Cancel, Escape, or a backdrop click closes the prompt; a name with `/`
    /// never reaches the device.
    pub(crate) fn render_new_folder(&mut self, ctx: &Context) {
        if !self.new_folder_open {
            return;
        }
        let parent = self.new_folder_parent.clone();
        let out = modal(
            ctx,
            ModalSpec {
                id: "new_folder_modal",
                title: format!("New folder in {parent}"),
                size: DialogSize::Small,
                primary: "Create",
                opened: self.new_folder_opened_frame,
                frame: self.frame,
            },
            |ui, _| {
                // The field takes keyboard focus on the frame the prompt opens, and
                // Enter in it (single-line `TextEdit` surrenders focus on Enter, key
                // unconsumed) confirms like the Create button.
                let prompt = ui.vertical(|ui| {
                    let field = crate::ui::TextField::new("folder name")
                        .label("name")
                        .width(220.0)
                        .focus(self.new_folder_focus_frame.is_some())
                        .show(ui, &mut self.new_folder_name);
                    let enter = field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                    // The fade-in frames leave the field clipped, so the focus request
                    // stays pending until the frame the field is drawn with focus set.
                    if ui.is_rect_visible(field.rect) {
                        self.new_folder_focus_frame = None;
                    }
                    enter
                });
                let action = if prompt.inner {
                    ModalAction::Save
                } else {
                    ModalAction::Stay
                };
                (action, prompt.response.rect.height())
            },
        );
        if matches!(out.action, ModalAction::Save) {
            self.new_folder_open = false;
            let name = self.new_folder_name.trim().to_string();
            if name.is_empty() {
                self.status_line = "folder name is empty".to_string();
            } else if name.contains('/') {
                self.status_line = "folder name must not contain /".to_string();
            } else {
                self.send(Cmd::DeviceMkdir(parent, name));
            }
        } else if matches!(out.action, ModalAction::Cancel) || out.close {
            self.new_folder_open = false;
        }
    }
}

/// The summary table's name cell: the book's staged name without its format
/// extension and without the converter's `.opt` marker — `A.epub`, `A.fb2`,
/// and `A.opt.epub` all read `A`.
fn summary_name(name: &str) -> String {
    let stem = crate::app::worker::staged_stem(name);
    match stem.strip_suffix(".opt") {
        Some(s) => s.to_string(),
        None => stem,
    }
}

/// The summary table's size cell: the optimized size in KB and its share of
/// the original file, e.g. `1171.9 KB (50.0%)`.
fn size_cell(r: &crate::epub::BookReport) -> String {
    let kb = r.optimized_size as f64 / 1024.0;
    if r.original_size > 0 {
        let pct = r.optimized_size as f64 / r.original_size as f64 * 100.0;
        format!("{kb:.1} KB ({pct:.1}%)")
    } else {
        format!("{kb:.1} KB")
    }
}
