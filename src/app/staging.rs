//! The staging panel: feed -> staging -> device chevrons, the staged list, and the
//! clearing/ticking row.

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
        ui::fill_list(ui, "staging_list", ui::ACTION_ROW_H, |ui| {
            for (i, f) in staged.iter().enumerate() {
                let ticked = self.selected_staged.contains(&i);
                let label = format!("{} ({} KiB)", f.name, f.size / 1024);
                if ui.selectable_label(ticked, label).clicked() {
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
