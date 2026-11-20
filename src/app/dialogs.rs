//! The two modals: the Settings form and the new-folder prompt, both on
//! [`crate::ui::modal`].

use armas::prelude::*;
use egui::Context;

use crate::app::{App, Cmd, SettingsTab};
use crate::ui::{ModalAction, ModalSpec, modal};

impl App {
    /// Settings modal: edits a draft copy of the config. The form is split into two tabs —
    /// `General` (OPDS server, device, paths, theme, cover size) and `Conversion` (the target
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
                                ui.horizontal(|ui| {
                                    ui.label("OPDS server");
                                    ui.label("base_url");
                                    crate::ui::TextField::new("http://host:6060/api/v1/opds")
                                        .width(360.0)
                                        .show(ui, &mut d.opds.base_url);
                                });
                                ui.horizontal(|ui| {
                                    crate::ui::TextField::new("username")
                                        .label("username")
                                        .width(170.0)
                                        .show(ui, &mut d.opds.username);
                                    crate::ui::TextField::new("password")
                                        .label("password")
                                        .password(true)
                                        .width(170.0)
                                        .show(ui, &mut d.opds.password);
                                });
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
            self.send(Cmd::ApplyConfig(self.cfg.clone()));
            self.send(Cmd::LoadRoot);
            self.send(Cmd::RefreshDevice);
        } else if matches!(out.action, ModalAction::Cancel) || out.close {
            self.settings_draft = self.cfg.clone();
            self.cover_size_text = self.cfg.cover_size().to_string();
            self.settings_open = false;
        }
    }

    /// Conversion progress popup: the step the worker reported last, a progress bar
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
                        ui.label(self.convert_text.clone());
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

    /// Conversion summary modal: one block per book — what the pipeline changed,
    /// per the epubkit report counts, plus the size change. The report list is a
    /// scroll area clamped to the window's client height (minus the header/footer
    /// allowance), so with a long batch the `Close` button stays on screen.
    /// `Close` (the primary button), Escape, or a backdrop click dismisses it.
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
                // The report list scrolls inside the card's height budget, so `Close` is
                // always on screen.
                let list = egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(max_h)
                    .show(ui, |ui| {
                        for (name, r) in &self.summary {
                            let stem = name.strip_suffix(".epub").unwrap_or(name);
                            ui.label(format!("{name} -> {stem} optimized.epub"));
                            if !r.success {
                                ui.label(format!("failed: {}", r.error));
                            } else {
                                ui.label(r.summary());
                            }
                            ui.add_space(4.0);
                        }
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
