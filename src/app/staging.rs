//! The staging panel: the numbered feed -> staging -> device actions, the staged
//! list, and the clearing/ticking row.

use armas::ext::ArmasContextExt;
use egui::Ui;

use crate::app::{App, Cmd, TransferKind};
use crate::ui::{self, small_button, small_secondary};

impl App {
    pub(crate) fn render_staging(&mut self, ui: &mut Ui) {
        // Wrapped, not `horizontal`: the three labelled actions are wider than the
        // panel's minimum, and an overflowing row would widen the resizable panel
        // (egui stores the content rect back into the panel state), squeezing the
        // book list. Wrapped, the buttons fold onto a second line instead.
        ui.horizontal_wrapped(|ui| {
            if small_button(ui, "1. Download") {
                let n = self.selected_books.len();
                self.send(Cmd::DownloadSelected(self.selected_books.clone()));
                // The progress popup opens with the batch; an empty selection
                // only draws the worker's warning, so it gets no popup.
                if n > 0 {
                    self.open_transfer(TransferKind::Download);
                }
            }
            if small_button(ui, "2. Convert") {
                self.send(Cmd::ConvertStaged);
                self.convert_active = true;
                self.convert_text = "starting conversion".to_string();
                self.convert_fraction = 0.0;
                self.convert_opened = self.frame;
            }
            if small_button(ui, "3. Upload") {
                let n = self.selected_staged.len();
                self.send(Cmd::UploadStaged(
                    self.selected_staged.clone(),
                    self.device_path.clone(),
                ));
                if n > 0 {
                    self.open_transfer(TransferKind::Upload);
                }
            }
        });
        ui.add_space(6.0);
        let staged = self.staged.clone();
        let theme = ui.ctx().armas_theme();
        ui::fill_list(ui, "staging_list", ui::ACTION_ROW_H, |ui| {
            for (i, f) in staged.iter().enumerate() {
                let ticked = self.selected_staged.contains(&i);
                let supported = crate::epub::is_supported(&f.name);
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
                    // Unsupported names render in the muted colour; Convert drops
                    // these files from its queue, so the row says so at a glance.
                    if supported {
                        theme.foreground()
                    } else {
                        theme.muted_foreground()
                    },
                );
                if !supported {
                    // The warning rides straight after the label in the pane's
                    // secondary colour, and the row stays tickable for upload.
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
