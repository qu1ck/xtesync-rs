//! One dialog shell for every modal in the app, on top of `armas::Dialog`: the backdrop,
//! Escape, the fade-in, the header title and its close ✕ come from the component; the app
//! supplies the body and a footer with the action buttons.

use armas::ext::ArmasContextExt;
use std::sync::{Arc, Mutex};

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
    /// opening-frame click and card-text clicks filtered out.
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
/// header row (the 18 px title label, with the close ✕ at its right end), the 16 px
/// `GAP` under the header, the `GAP` above the footer, and the footer row of 32 px
/// small buttons. The body's height budget is the window's client height minus this,
/// so the content-sized card fits the client area.
const CARD_CHROME: f32 = 24.0 + 22.0 + 16.0 + 16.0 + 32.0 + 24.0;
/// The smallest body height the modal hands a body, for a very short window.
const MIN_BODY_H: f32 = 40.0;

/// One `armas::Dialog` titled `title`, `body` above a right-aligned footer of
/// `primary` and Cancel. `opened` is the frame the modal opened on, `frame` the current
/// frame. `body` gets the height it may use — the window's client height minus the
/// card's chrome, and no more than its own measured height — and returns its natural
/// height so the next frame sizes the card to it.
///
/// The card is `closable`, so arms' own close ✕ sits in the header row's right corner,
/// and `closed` reports the ✕, Escape, and the backdrop. The backdrop is a screen-sized
/// click target, so the app filters the two cases arms cannot tell apart: the click that
/// opened the modal, and a press inside the card that hits no widget and falls through to
/// the backdrop (`backdrop_clicked` with the press point inside the card keeps the modal
/// open). A real click registers on its release frame, where `primary_pressed` is
/// already false, so the frame the press landed in is remembered in egui data: the
/// backdrop closes on the release, only for a press that happened after the modal
/// opened, which rules out the opening click's own release.
///
/// The `Dialog` lives in egui data for the frames the modal is open, keyed by `spec.id`,
/// so its fade-in animation runs once and the backdrop keeps its full alpha.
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
    // arms' `Dialog` keeps its fade-in animation in the component struct and starts the
    // animation on any struct that has neither run nor completed, so a `Dialog` built
    // fresh every frame restarts the fade every frame. The backdrop's alpha is
    // `eased(dt)` of the current frame's `dt`, so it jitters frame to frame — the
    // shimmering overlay — and never reaches the full `bg-black/50`. `Dialog` is not
    // `Clone`, so it cannot go in egui data directly; it lives there as an
    // `Arc<Mutex<Dialog>>` keyed by the modal id, which lets the fade run to completion
    // over the opening frames and then hold the overlay at its final alpha. `show`
    // resets the animation when the card closes, so a reopened modal fades in again.
    let modal_id = egui::Id::new(spec.id);
    let dialog_key = modal_id.with("dialog");
    let dialog_cell = ctx.data_mut(|d| {
        d.get_temp_mut_or_insert_with(dialog_key, || {
            Arc::new(Mutex::new(armas::prelude::Dialog::new(modal_id)))
        })
        .clone()
    });
    let mut held = dialog_cell.lock().expect("modal dialog state");
    let mut dialog = std::mem::replace(&mut *held, armas::prelude::Dialog::new(modal_id))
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
    *held = dialog;
    ctx.data_mut(|d| d.insert_temp(state_id, natural));
    // arms' backdrop is a movable `Area`, and egui sends any `Area` it touches — pressed,
    // clicked, or newly visible in this frame — to the top of the layer order. The
    // backdrop is screen-sized, so the opening, closing, and reopening frames all put it
    // above the card, and after one close/reopen cycle every click inside the card lands
    // on the backdrop: no field focus, no footer buttons. Registering the card as a
    // sublayer of the backdrop reorders them in `Areas::end_pass` every frame, whatever
    // the to-top flags did, so the card stays the frontmost layer over the backdrop.
    let backdrop_layer = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new(spec.id).with("dialog_backdrop"),
    );
    let card_layer = egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::new(spec.id).with("dialog_content"),
    );
    ctx.memory_mut(|m| m.areas_mut().set_sublayer(backdrop_layer, card_layer));
    let card = resp.response.rect;
    let (press, pressed, esc) = ctx.input(|i| {
        (
            i.pointer.interact_pos().unwrap_or(egui::Pos2::ZERO),
            i.pointer.primary_pressed(),
            i.key_pressed(egui::Key::Escape),
        )
    });
    // The frame the last primary press landed in: arms' backdrop `clicked` fires on the
    // release frame, where `primary_pressed` is already false, so the press has to be
    // remembered across the two frames.
    let press_frame_id = egui::Id::new(spec.id).with("press_frame");
    if pressed {
        ctx.data_mut(|d| d.insert_temp::<usize>(press_frame_id, spec.frame));
    }
    let press_frame = ctx
        .data(|d| d.get_temp::<usize>(press_frame_id))
        .unwrap_or(0);
    // arms' `closed` on the ✕ or Escape never reports the backdrop; the backdrop close is
    // a click released outside the card whose press landed after the modal opened, which
    // rules out the opening click's release.
    let backdrop_close =
        resp.backdrop_clicked && press_frame > spec.opened && !card.contains(press);
    ModalOutcome {
        action,
        close: spec.frame > spec.opened
            && (esc || (resp.closed && !resp.backdrop_clicked) || backdrop_close),
    }
}
