//! One dialog shell for every modal in the app, on top of `armas::Dialog`: the
//! backdrop, Escape, the fade-in, the header title and the close ✕ all come from the
//! component; the app supplies a body and gets a footer with the action buttons.

use armas::ext::ArmasContextExt;

use crate::ui::{small_button, small_secondary};

/// What the footer buttons did this frame.
pub enum ModalAction {
    Save,
    Cancel,
    Stay,
}

pub struct ModalOutcome {
    pub action: ModalAction,
    /// The modal must close: footer Cancel, close ✕, Escape, backdrop click — with the
    /// opening-frame and inside-the-card clicks filtered out.
    pub close: bool,
}

/// One modal: the dialog's id, header title, width, footer action label, and the frame
/// it opened on (see [`modal`]).
pub struct ModalSpec<'a> {
    pub id: &'a str,
    pub title: String,
    pub size: armas::prelude::DialogSize,
    /// The footer's action label: "Save" for Settings, "Create" for the folder prompt.
    pub primary: &'a str,
    pub opened: usize,
    pub frame: usize,
}

/// One `armas::Dialog` titled `title`, `body` above a right-aligned footer of
/// `primary` and Cancel. `opened` is the frame the modal opened on, `frame` the current
/// frame.
///
/// The click that opened the modal reports a backdrop click, so `closed` is ignored
/// until `frame > opened + 1`. Dialog's backdrop is a screen-sized click target behind
/// the card, and card labels are not interactive, so a click on card text reaches the
/// backdrop: a `closed` whose pointer is inside the card rect is ignored too.
pub fn modal(
    ctx: &egui::Context,
    spec: ModalSpec<'_>,
    body: impl FnOnce(&mut egui::Ui) -> ModalAction,
) -> ModalOutcome {
    let theme = ctx.armas_theme();
    let mut action = ModalAction::Stay;
    // The card is clamped to the window's client height, so the footer buttons are
    // always on screen; long bodies scroll inside the card.
    let card_h = ctx.input(|i| i.content_rect().height()) - 24.0;
    let mut dialog = armas::prelude::Dialog::new(egui::Id::new(spec.id))
        .title(spec.title)
        .size(spec.size)
        .height(card_h.max(120.0))
        .closable(true)
        .open(true);
    let resp = dialog.show(ctx, &theme, |ui| {
        action = body(ui);
        // `dialog_footer` lays out right-to-left, so the first button added is the
        // rightmost: the primary action, then Cancel to its left.
        armas::prelude::dialog_footer(ui, |ui| {
            if small_secondary(ui, "Cancel") {
                action = ModalAction::Cancel;
            }
            if small_button(ui, spec.primary) {
                action = ModalAction::Save;
            }
        });
    });
    let inside = ctx.input(|i| {
        resp.response
            .rect
            .contains(i.pointer.interact_pos().unwrap_or(egui::Pos2::ZERO))
    });
    ModalOutcome {
        action,
        close: resp.closed && spec.frame > spec.opened + 1 && !inside,
    }
}
