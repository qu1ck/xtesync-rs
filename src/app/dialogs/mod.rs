//! The app's modals, all on [`crate::ui::modal`]: the conversion and transfer
//! progress popups, the conversion summary, and the new-folder prompt. The
//! Settings form lives in `settings`.

use armas::prelude::*;
use egui::Context;

use crate::app::{App, Cmd};
use crate::ui::{ModalAction, ModalSpec, modal};

mod settings;

impl App {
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
                        crate::ui::progress_body(ui, &self.convert_text, self.convert_fraction);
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
                        crate::ui::progress_body(ui, &self.transfer_text, self.transfer_fraction);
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
                    let enter = crate::ui::enter_confirmed(ui, &field);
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
