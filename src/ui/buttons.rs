//! The small-button shapes the panes' action rows use.

/// An armas small button; true when clicked this frame.
pub fn small_button(ui: &mut egui::Ui, label: &str) -> bool {
    armas::prelude::Button::new(label)
        .size(armas::prelude::ButtonSize::Small)
        .show(ui)
        .clicked()
}

/// The same in the secondary (muted) variant: destructive/clearing actions.
pub fn small_secondary(ui: &mut egui::Ui, label: &str) -> bool {
    armas::prelude::Button::new(label)
        .variant(armas::prelude::ButtonVariant::Secondary)
        .size(armas::prelude::ButtonSize::Small)
        .show(ui)
        .clicked()
}
