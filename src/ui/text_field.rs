//! The app's text field: the chrome of armas' `Input` (background, border, focus ring,
//! label) around an `egui::TextEdit` whose hint color the app controls.
//!
//! arms' `Input` sets `override_text_color` on the child style it hands the `TextEdit`,
//! and egui bakes a text galley with the style's override color — so the hint galley's
//! glyphs are painted at the same brightness as typed text, and the weak-text color egui
//! computes for the hint is never used. Building the field here keeps the style override
//! off and gives the color to `TextEdit` directly, which leaves the hint at the theme's
//! weak text color.

use armas::ext::ArmasContextExt;
use egui::{Align, FontId, Layout, Rect, Response, Sense, Stroke, TextEdit, TextStyle, Ui, Vec2};

/// arms' `Input` chrome: `rounded-md` corners, `h-9` height, `px-3` padding.
const CORNER_RADIUS: f32 = 6.0;
const HEIGHT: f32 = 36.0;
const PADDING_X: f32 = 12.0;
/// The left icon slot arms reserves: 16 px glyph plus 8 px spacing.
const ICON_SLOT: f32 = 24.0;

/// A text field with a placeholder, an optional label, an optional left icon, and
/// optional password masking.
pub struct TextField {
    placeholder: String,
    label: Option<String>,
    width: f32,
    password: bool,
    icon: Option<String>,
}

impl TextField {
    pub fn new(placeholder: impl Into<String>) -> Self {
        Self {
            placeholder: placeholder.into(),
            label: None,
            width: 200.0,
            password: false,
            icon: None,
        }
    }

    /// The label above the field.
    pub fn label(mut self, label: impl Into<String>) -> Self {
        self.label = Some(label.into());
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn password(mut self, password: bool) -> Self {
        self.password = password;
        self
    }

    /// The glyph painted in the field's left icon slot, as arms' `SearchInput` does.
    pub fn icon(mut self, icon: impl Into<String>) -> Self {
        self.icon = Some(icon.into());
        self
    }

    /// The label (when set) above the field, then the field editing `text`.
    pub fn show(self, ui: &mut Ui, text: &mut String) -> Response {
        let theme = ui.ctx().armas_theme();
        ui.vertical(|ui| {
            // arms' `Input` gap-1.5 between label and field.
            ui.spacing_mut().item_spacing.y = 6.0;
            if let Some(label) = &self.label {
                ui.label(
                    egui::RichText::new(label)
                        .size(theme.typography.base)
                        .color(theme.foreground()),
                );
            }
            self.field(ui, text, &theme)
        })
        .inner
    }

    fn field(self, ui: &mut Ui, text: &mut String, theme: &armas::theme::Theme) -> Response {
        let (rect, response) =
            ui.allocate_exact_size(Vec2::new(self.width, HEIGHT), Sense::click_and_drag());
        if ui.is_rect_visible(rect) {
            let painter = ui.painter();
            painter.rect_filled(rect, CORNER_RADIUS, theme.background());
            let stroke = Stroke::new(
                if response.has_focus() {
                    2.0_f32
                } else {
                    1.0_f32
                },
                if response.has_focus() {
                    theme.ring()
                } else {
                    theme.input()
                },
            );
            painter.rect_stroke(rect, CORNER_RADIUS, stroke, egui::StrokeKind::Inside);

            // Layout: [left_icon] [text] inside the horizontal padding.
            let mut x = rect.left() + PADDING_X;
            if let Some(icon) = &self.icon {
                let icon_galley =
                    painter.layout_no_wrap(icon.clone(), FontId::proportional(16.0), theme.muted());
                let pos = egui::pos2(x, rect.center().y - icon_galley.size().y / 2.0);
                painter.galley(pos, icon_galley, theme.muted_foreground());
                x += ICON_SLOT;
            }
            let text_rect = Rect::from_min_max(
                egui::pos2(x, rect.top()),
                egui::pos2(rect.right() - PADDING_X, rect.bottom()),
            );

            let mut child = ui.new_child(
                egui::UiBuilder::new()
                    .max_rect(text_rect)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            child
                .style_mut()
                .text_styles
                .insert(TextStyle::Body, FontId::proportional(theme.typography.base));

            let mut edit = TextEdit::singleline(text)
                .hint_text(self.placeholder)
                .desired_width(text_rect.width())
                .frame(false)
                .font(TextStyle::Body)
                .vertical_align(Align::Center)
                .text_color(theme.foreground());
            if self.password {
                edit = edit.password(true);
            }
            child.add(edit);
        }
        response
    }
}
