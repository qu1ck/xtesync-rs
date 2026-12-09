//! The small-button shapes the panes' action rows use, and the settings gear.

use std::sync::LazyLock;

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

/// The settings gear: a drawn six-tooth cog (20 px) inside the 32 px square that
/// matches the small buttons' height, in the primary variant. True when clicked
/// this frame.
pub fn gear_button(ui: &mut egui::Ui) -> bool {
    armas::prelude::IconButton::from_owned(gear_icon())
        .size(32.0)
        .padding(6.0)
        .show(ui)
        .clicked()
}

/// The cog geometry, built once. Six teeth on a 24x24 viewbox with a round hole:
/// the outline and hole rings share their angles, so the strip between them tiles
/// the gear body exactly.
static GEAR: LazyLock<armas::icon::OwnedIconData> = LazyLock::new(build_gear);

fn gear_icon() -> &'static armas::icon::OwnedIconData {
    &GEAR
}

fn build_gear() -> armas::icon::OwnedIconData {
    const TEETH: usize = 6;
    const R_TIP: f32 = 12.0;
    const R_ROOT: f32 = 8.6;
    const R_HOLE: f32 = 4.2;
    // Per-tooth offsets (degrees) from the tooth centre: tip start, tip end,
    // flank down, root end; the next tooth's tip start closes the root arc.
    const TOOTH: [f32; 4] = [-13.0, 13.0, 21.0, 39.0];
    let mut angles = Vec::with_capacity(TEETH * 4);
    for k in 0..TEETH {
        let centre = k as f32 * (360.0 / TEETH as f32) - 90.0;
        for &offset in &TOOTH {
            angles.push((centre + offset).to_radians());
        }
    }
    let n = angles.len();
    let mut vertices = Vec::with_capacity(n * 2);
    for (i, &angle) in angles.iter().enumerate() {
        let radius = if i % 4 < 2 { R_TIP } else { R_ROOT };
        vertices.push((12.0 + angle.cos() * radius, 12.0 + angle.sin() * radius));
    }
    for &angle in &angles {
        vertices.push((12.0 + angle.cos() * R_HOLE, 12.0 + angle.sin() * R_HOLE));
    }
    let mut indices = Vec::with_capacity(n * 6);
    for i in 0..n {
        let j = (i + 1) % n;
        indices.extend_from_slice(&[i as u32, j as u32, (n + j) as u32]);
        indices.extend_from_slice(&[i as u32, (n + j) as u32, (n + i) as u32]);
    }
    armas::icon::OwnedIconData {
        name: "gear".to_string(),
        vertices,
        indices,
        viewbox_width: 24.0,
        viewbox_height: 24.0,
    }
}
