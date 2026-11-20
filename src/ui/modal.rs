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

/// The card's fixed chrome, in px: armas' `PADDING` of 24 on the top and bottom, the
/// header row (the 18 px title label next to the 16 px close ✕), the 16 px `GAP` above
/// the body and the one above the footer row, and the footer row of 32 px small buttons.
/// The body's height budget is the window's client height minus this, so the
/// content-sized card fits the client area.
const CARD_CHROME: f32 = 24.0 + 22.0 + 16.0 + 16.0 + 32.0 + 24.0;
/// The smallest body height the modal hands a body, for a very short window.
const MIN_BODY_H: f32 = 40.0;

/// One `armas::Dialog` titled `title`, `body` above a right-aligned footer of
/// `primary` and Cancel. `opened` is the frame the modal opened on, `frame` the current
/// frame. `body` gets the height it may use — the window's client height minus the card's
/// chrome, and no more than its own measured height — and returns its natural height so
/// the next frame sizes the card to it.
///
/// The click that opened the modal reports a backdrop click, so `closed` is ignored
/// until `frame > opened + 1`. Dialog's backdrop is a screen-sized click target behind
/// the card, and card labels are not interactive, so a click on card text reaches the
/// backdrop: a `closed` whose pointer is inside the card rect is ignored too.
pub fn modal(
    ctx: &egui::Context,
    spec: ModalSpec<'_>,
    body: impl FnOnce(&mut egui::Ui, f32) -> (ModalAction, f32),
) -> ModalOutcome {
    let theme = ctx.armas_theme();
    let mut action = ModalAction::Stay;
    // No `Dialog::height`, so the card auto-sizes: it takes the body's measured height,
    // clamped to the budget, and a longer body scrolls inside the card.
    let body_max = (ctx.input(|i| i.content_rect().height()) - CARD_CHROME).max(MIN_BODY_H);
    let state_id = egui::Id::new(spec.id).with("body_height");
    let body_h = ctx
        .data(|d| d.get_temp::<f32>(state_id))
        .unwrap_or(0.0)
        .min(body_max);
    let mut natural = 0.0;
    let mut dialog = armas::prelude::Dialog::new(egui::Id::new(spec.id))
        .title(spec.title)
        .size(spec.size)
        .closable(true)
        .open(true);
    let resp = dialog.show(ctx, &theme, |ui| {
        // Without a reserved height, the card's available height is whatever its own rect
        // had last frame, and a clipped body never gets to grow into its budget.
        ui.set_min_height(body_h);
        let (action_out, measured) = body(ui, body_h);
        natural = measured;
        action = action_out;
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
    ctx.data_mut(|d| d.insert_temp(state_id, natural));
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
