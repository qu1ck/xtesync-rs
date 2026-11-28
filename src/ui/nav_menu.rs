//! The "Root" dropdown of the books pane: the server's top-level containers, and the
//! server picker next to it.

use armas::ext::ArmasContextExt;

use crate::config::ServerConfig;

/// The root dropdown: the server's nav links, a separator, then the shelves. Returns
/// the index picked in `targets`, which the caller must paint in the same order it
/// passes them.
///
/// It stays on `ui.menu_button` (armas `Select`/`DropdownMenu` has no separator
/// between groups) and measures its labels so a long shelf title is never clipped.
pub fn nav_menu(ui: &mut egui::Ui, targets: &[(String, String)], nav_len: usize) -> Option<usize> {
    let theme = ui.ctx().armas_theme();
    // The width the menu needs: the longest title measured in the font its items are
    // painted in, so no label is clipped.
    let font = egui::FontId::proportional(theme.typography.sm);
    let widest = targets
        .iter()
        .map(|(t, _)| {
            ui.painter()
                .layout_no_wrap(t.clone(), font.clone(), egui::Color32::PLACEHOLDER)
                .rect
                .width()
        })
        .max_by(f32::total_cmp)
        .unwrap_or(0.0);
    let menu_w = (widest + 40.0).clamp(200.0, 420.0);

    ui.menu_button(
        egui::RichText::new("Root")
            .size(theme.typography.base)
            .color(theme.muted_foreground()),
        |ui| {
            ui.set_max_width(menu_w);
            let mut picked: Option<usize> = None;
            for (i, (title, _)) in targets.iter().enumerate() {
                if ui
                    .button(egui::RichText::new(title.clone()).size(theme.typography.sm))
                    .clicked()
                {
                    picked = Some(i);
                    ui.close();
                }
                if i + 1 == nav_len && nav_len < targets.len() {
                    ui.separator();
                }
            }
            if targets.is_empty() {
                ui.add_enabled(false, egui::Button::new("no navigation on this server"));
            }
            picked
        },
    )
    .inner
    .flatten()
}

/// The server dropdown: every configured server, listed in config order, the selected
/// one marked with a check. Returns the picked index, which the caller sends as
/// `Cmd::SelectServer`.
pub fn server_menu(ui: &mut egui::Ui, servers: &[ServerConfig], active: usize) -> Option<usize> {
    let theme = ui.ctx().armas_theme();
    let font = egui::FontId::proportional(theme.typography.sm);
    let widest = servers
        .iter()
        .map(|s| s.label())
        .chain(std::iter::once("no servers configured".to_string()))
        .map(|label| {
            ui.painter()
                .layout_no_wrap(label, font.clone(), egui::Color32::PLACEHOLDER)
                .rect
                .width()
        })
        .max_by(f32::total_cmp)
        .unwrap_or(0.0);
    let menu_w = (widest + 40.0).clamp(200.0, 420.0);
    let trigger = servers
        .get(active)
        .map(|s| s.label())
        .unwrap_or_else(|| "no server".to_string());

    ui.menu_button(
        egui::RichText::new(trigger)
            .size(theme.typography.base)
            .color(theme.muted_foreground()),
        |ui| {
            ui.set_max_width(menu_w);
            let mut picked: Option<usize> = None;
            for (i, s) in servers.iter().enumerate() {
                let label = if i == active {
                    format!("\u{2713} {}", s.label())
                } else {
                    s.label()
                };
                if ui
                    .button(egui::RichText::new(label).size(theme.typography.sm))
                    .clicked()
                {
                    picked = Some(i);
                    ui.close();
                }
            }
            if servers.is_empty() {
                ui.add_enabled(false, egui::Button::new("no servers configured"));
            }
            picked
        },
    )
    .inner
    .flatten()
}
