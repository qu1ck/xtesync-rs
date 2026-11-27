//! The staging panel: feed -> staging -> device chevrons, the staged list, and the
//! clearing/ticking row.

use armas::ext::ArmasContextExt;
use egui::Ui;

use crate::app::{App, Cmd};
use crate::ui::{self, small_button, small_secondary};

impl App {
    pub(crate) fn render_staging(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            if small_button(ui, ">>") {
                self.send(Cmd::DownloadSelected(self.selected_books.clone()));
            }
            if small_button(ui, "Convert") {
                self.send(Cmd::ConvertStaged);
                self.convert_active = true;
                self.convert_text = "starting conversion".to_string();
                self.convert_fraction = 0.0;
                self.convert_opened = self.frame;
            }
            if small_button(ui, ">>") {
                self.send(Cmd::UploadStaged(
                    self.selected_staged.clone(),
                    self.device_path.clone(),
                ));
            }
        });
        ui.add_space(6.0);
        let staged = self.staged.clone();
        let theme = ui.ctx().armas_theme();
        ui::fill_list(ui, "staging_list", ui::ACTION_ROW_H, |ui| {
            for (i, f) in staged.iter().enumerate() {
                let ticked = self.selected_staged.contains(&i);
                let label = format!("{} ({} KiB)", f.name, f.size / 1024);
                // A row is a full-width clickable strip painted with the pane's shared
                // selection look, exactly like a device tree row.
                let (rect, resp) = ui.allocate_exact_size(
                    egui::Vec2::new(ui.available_width(), ui::ROW_HEIGHT),
                    egui::Sense::click(),
                );
                ui::paint_row(ui, rect, &theme, ticked, resp.hovered());
                let font = egui::FontId::proportional(13.0);
                let base = ui.painter().text(
                    // Inset by the shared padding on every side: the row band is
                    // `ROW_HEIGHT` tall and the label sits centered in it, so the text
                    // clears the selection frame whether the row is ticked or not.
                    egui::pos2(rect.left() + f32::from(ui::ROW_PADDING), rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &label,
                    font.clone(),
                    theme.foreground(),
                );
                if !crate::epub::is_supported(&f.name) {
                    // Convert drops this file from its queue, so the row says why: the
                    // warning rides straight after the label in the pane's secondary
                    // colour, and the row stays tickable for upload.
                    ui.painter().text(
                        egui::pos2(base.right(), rect.center().y),
                        egui::Align2::LEFT_CENTER,
                        " — unsupported",
                        font,
                        theme.muted_foreground(),
                    );
                }
                if resp.clicked() {
                    if ticked {
                        self.selected_staged.retain(|x| *x != i);
                    } else {
                        self.selected_staged.push(i);
                    }
                }
            }
        });
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            if small_secondary(ui, "Clear") {
                self.send(Cmd::ClearStaging);
            }
            if small_button(ui, "Select all") {
                self.selected_staged = (0..self.staged.len()).collect();
            }
            if small_button(ui, "Select none") {
                self.selected_staged.clear();
            }
        });
    }
}
