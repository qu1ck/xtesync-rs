//! The app's reusable widgets: the ones every pane shares, and the thin shells over
//! the `armas` components the panes drive.

pub mod buttons;
pub mod modal;
pub mod nav_menu;
pub mod progress;
pub mod selection;
pub mod text_field;

pub use buttons::{gear_button, small_button, small_secondary};
pub use modal::{ModalAction, ModalOutcome, ModalSpec, modal};
pub use nav_menu::{nav_menu, server_menu};
pub use progress::{PROGRESS_LINES, progress_body, progress_line};
pub use selection::{
    ROW_HEIGHT, ROW_PADDING, ROW_RADIUS, paint_row, row_fill, row_label, row_strip, row_stroke,
    selection_blue,
};
pub use text_field::TextField;

/// The height of a row of armas small buttons (32px) plus its spacing, reserved at the
/// bottom of a pane so the list above fills to it.
pub const ACTION_ROW_H: f32 = 34.0;

/// A vertical scroll list filling the pane down to `reserve` px of bottom action row.
pub fn fill_list<R>(
    ui: &mut egui::Ui,
    id: &str,
    reserve: f32,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> R {
    let h = (ui.available_height() - reserve).max(24.0);
    egui::ScrollArea::vertical()
        .id_salt(id)
        .max_height(h)
        .auto_shrink([false, false])
        .show(ui, add)
        .inner
}

/// True when a single-line field just lost focus with Enter pressed — the confirm
/// gesture for the search box, the go-to-page field, and the new-folder prompt.
pub fn enter_confirmed(ui: &egui::Ui, field: &egui::Response) -> bool {
    field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter))
}
