//! The one selection indication for every pane's rows.
//!
//! A selected row is a light blue tint inside a blue frame; a row under the pointer is
//! the hover shade. The book list, the staging list, and the device tree all paint
//! through `row_fill` / `row_stroke` / `paint_row`, so a ticked book, a ticked staged
//! file, and a clicked device row look the same.

use armas::Theme;
use armas::color::lerp_color;
use egui::{Align2, Color32, FontId, Rect, Response, Sense, Stroke, StrokeKind, Ui, Vec2, pos2};

/// The corner radius every pane's row is drawn with.
pub const ROW_RADIUS: f32 = 6.0;
/// The gap between a row's painted frame and its content, on every side, painted
/// whether the row is selected or not: the text never touches the selection frame, and
/// a row neither shifts nor grows when its selection changes. `i8` because egui's
/// `Margin` is integer; paint insets cast it to `f32`.
pub const ROW_PADDING: i8 = 6;
/// The height of a row the panes paint themselves (the staging and tree lists).
pub const ROW_HEIGHT: f32 = 24.0;

/// The selection blue: the theme's chart blue, identical in the dark and light themes.
pub fn selection_blue(theme: &Theme) -> Color32 {
    theme.chart_1()
}

/// A row's background: the blue tint when selected, the hover shade when the pointer is
/// over it, clear otherwise. The tint is `background` blended 22% toward the selection
/// blue, so it reads as light blue on the white pane and as a dark blue on the black one
/// — the same rule in both themes, which is what keeps the panels consistent.
pub fn row_fill(theme: &Theme, selected: bool, hovered: bool) -> Color32 {
    if selected {
        lerp_color(theme.background(), selection_blue(theme), 0.22)
    } else if hovered {
        // 12% toward the foreground: on the black theme 8% was a 20-unit grey, a
        // hairline that read as nothing; 12% is the same rule, visible on both themes.
        lerp_color(theme.background(), theme.foreground(), 0.12)
    } else {
        Color32::TRANSPARENT
    }
}

/// A row's border: the blue frame when selected, nothing otherwise.
pub fn row_stroke(theme: &Theme, selected: bool) -> Stroke {
    if selected {
        Stroke::new(1.5_f32, selection_blue(theme))
    } else {
        Stroke::NONE
    }
}

/// Paints a row's background and frame inside `rect`.
pub fn paint_row(ui: &Ui, rect: Rect, theme: &Theme, selected: bool, hovered: bool) {
    ui.painter().rect(
        rect,
        ROW_RADIUS,
        row_fill(theme, selected, hovered),
        row_stroke(theme, selected),
        StrokeKind::Inside,
    );
}

/// Allocate a clickable row strip and paint it with the shared selection look
/// (fill + frame). Returns the row rect and its egui response so the caller
/// paints its own label (inset by `ROW_PADDING`) and handles the click.
/// Panes pass `ROW_HEIGHT`; the device tree passes its own item height.
pub fn row_strip(
    ui: &mut Ui,
    width: f32,
    height: f32,
    theme: &Theme,
    selected: bool,
) -> (Rect, Response) {
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(width, height), Sense::click());
    paint_row(ui, rect, theme, selected, resp.hovered());
    (rect, resp)
}

/// Paint a row label centred in `rect`, inset `ROW_PADDING` from the left edge, in
/// the panes' 13 px proportional font. Returns the laid-out text rect so a caller
/// can hang a suffix off it (the staging pane's "— unsupported").
pub fn row_label(ui: &Ui, rect: Rect, text: &str, color: Color32) -> Rect {
    ui.painter().text(
        pos2(rect.left() + f32::from(ROW_PADDING), rect.center().y),
        Align2::LEFT_CENTER,
        text,
        FontId::proportional(13.0),
        color,
    )
}
