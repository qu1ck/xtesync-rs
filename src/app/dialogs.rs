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
                // Dialog pads 24 per side, so 432 fits the widest row (the 360-wide
                // base_url input).
                size: DialogSize::Custom(432.0),
                primary: "Save",
                opened: self.settings_opened_frame,
                frame: self.frame,
            },
            |ui| {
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
