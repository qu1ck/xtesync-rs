//! The two modals: the Settings form and the new-folder prompt, both on
//! [`crate::ui::modal`].

use armas::prelude::*;
use egui::Context;

use crate::app::{App, Cmd};
use crate::ui::{ModalAction, ModalSpec, modal};

impl App {
    /// Settings modal: edits a draft copy of the config. Save applies it locally, sends
    /// `Cmd::ApplyConfig` (worker saves the file and rebuilds the OPDS client), then reloads
    /// the catalog and re-probes the device. Cancel discards the draft; Escape/backdrop click
    /// closes without saving.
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
            |ui| {
                // The full form is taller than the dialog card on a short window;
                // the form scrolls inside the card, and the footer's 40 px are
                // reserved so Save/Cancel stay visible.
                let max_h = (ui.available_height() - 40.0).max(0.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, true])
                    .max_height(max_h)
                    .show(ui, |ui| {
                        let d = &mut self.settings_draft;
                        ui.horizontal(|ui| {
                            ui.label("OPDS server");
                            ui.label("base_url");
                            Input::new("http://host:6060/api/v1/opds")
                                .width(360.0)
                                .show(ui, &mut d.opds.base_url);
                        });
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
                        ui.horizontal(|ui| {
                            ui.label("Crosspoint device");
                            ui.label(
                                "manual_host (discovery fallback; device web server is on port 80)",
                            );
                            Input::new("manual_host")
                                .width(210.0)
                                .show(ui, &mut d.device.manual_host);
                        });
                        ui.horizontal(|ui| {
                            ui.label("upload_dir");
                            Input::new("/Books")
                                .width(110.0)
                                .show(ui, &mut d.device.upload_dir);
                        });
                        ui.horizontal(|ui| {
                            ui.label("Paths");
                            ui.label("staging_dir");
                            Input::new("$HOME/.cache/xtesync")
                                .width(360.0)
                                .show(ui, &mut d.paths.staging_dir);
                        });
                        ui.horizontal(|ui| {
                            ui.label("Theme");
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
                        ui.horizontal(|ui| {
                            ui.label("Book cover thumbnail height (px, 30-1000)");
                            Input::new("250")
                                .label("cover_size")
                                .width(110.0)
                                .show(ui, &mut self.cover_size_text);
                        });
                        ui.horizontal(|ui| {
                            ui.label("Optimization");
                            ui.label("target display");
                            if ui
                                .selectable_label(d.optimize.device == "x4", "X4 (480x800)")
                                .clicked()
                            {
                                d.optimize.device = "x4".to_string();
                            }
                            if ui
                                .selectable_label(d.optimize.device == "x3", "X3 (528x792)")
                                .clicked()
                            {
                                d.optimize.device = "x3".to_string();
                            }
                        });
                        ui.checkbox(&mut d.optimize.images, "convert images to baseline JPEG");
                        ui.checkbox(&mut d.optimize.grayscale, "grayscale");
                        ui.checkbox(&mut d.optimize.dither, "Floyd-Steinberg dithering");
                        ui.checkbox(&mut d.optimize.quantize, "4-level e-ink palette");
                        ui.checkbox(&mut d.optimize.contrast, "contrast boost (1.5x)");
                        ui.checkbox(
                            &mut d.optimize.light_novel,
                            "Light Novel mode (rotate/split)",
                        );
                        ui.checkbox(&mut d.optimize.strip_attrs, "strip decorative attributes");
                        ui.checkbox(&mut d.optimize.unused_css, "remove unused CSS rules");
                        ui.checkbox(&mut d.optimize.fonts, "remove embedded fonts");
                        ui.checkbox(
                            &mut d.optimize.whitespace,
                            "clean empty paragraphs + page breaks",
                        );
                        ui.checkbox(&mut d.optimize.text_cleanup, "text cleanup");
                        ui.checkbox(&mut d.optimize.normalize_quotes, "normalize smart quotes");
                        ui.checkbox(&mut d.optimize.generate_cover, "generate missing cover");
                        ui.checkbox(&mut d.optimize.svg_cover, "fix SVG cover wrappers");
                        ui.checkbox(&mut d.optimize.clean_metadata, "strip store metadata");
                        ui.checkbox(&mut d.optimize.fix_toc, "repair / regenerate TOC");
                    });
                ModalAction::Stay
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
            |ui| {
                ui.label(self.convert_text.clone());
                ui.add_space(6.0);
                ui.add(
                    egui::ProgressBar::new(self.convert_fraction)
                        .text(format!("{:.0}%", self.convert_fraction * 100.0)),
                );
                ModalAction::Stay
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
                opened: self.frame,
                frame: self.frame,
            },
            |ui| {
                // The report list scrolls inside the clamped card; the footer's
                // 40 px are reserved, so `Close` is always on screen.
                let max_h = (ui.available_height() - 40.0).max(0.0);
                egui::ScrollArea::vertical()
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
                    });
                ModalAction::Stay
            },
        );
        if matches!(out.action, ModalAction::Save | ModalAction::Cancel) || out.close {
            self.summary_open = false;
        }
    }

    /// New-folder prompt: Create sends `Cmd::DeviceMkdir(parent, name)`, the worker
    /// creates the folder and refetches the parent listing. Cancel, Escape, or a
    /// backdrop click closes the prompt; a name with `/` never reaches the device.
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
            |ui| {
                Input::new("folder name")
                    .label("name")
                    .width(220.0)
                    .show(ui, &mut self.new_folder_name);
                ModalAction::Stay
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
