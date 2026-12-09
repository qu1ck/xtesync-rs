//! The per-book progress line the progress popups show above their bar: a fixed
//! block of [`PROGRESS_LINES`] rows, ellipsized past that, so the popup card keeps
//! its size while books with longer and shorter names stream through.

/// The rows the progress popups reserve for the per-book text, however long the name.
pub const PROGRESS_LINES: usize = 5;

/// The per-book progress line of a progress popup: `text` laid out at the ui's width,
/// clamped to [`PROGRESS_LINES`] rows — the longest prefix that fits those rows plus an
/// ellipsis when the text needs more — with the rows it does not fill reserved below
/// it. The popups size their card to the line's measured height, so reserving the rows
/// is what keeps the card from resizing with the name.
pub fn progress_line(ui: &mut egui::Ui, text: &str) {
    let row_h = row_height(ui);
    let (clamped, rows) = clamp_to_rows(text, ui, PROGRESS_LINES);
    ui.label(clamped);
    let spare = (PROGRESS_LINES - rows) as f32 * row_h;
    if spare > 0.0 {
        ui.add_space(spare);
    }
}

/// The progress-popup body shared by the convert and transfer dialogs: the clamped
/// per-book status line, a 6 px gap, then a determinate bar labelled with the
/// whole-percent of `fraction`.
pub fn progress_body(ui: &mut egui::Ui, text: &str, fraction: f32) {
    progress_line(ui, text);
    ui.add_space(6.0);
    ui.add(egui::ProgressBar::new(fraction).text(format!("{:.0}%", fraction * 100.0)));
}

/// The height of one row of the ui's body text, the row height the wrapping label
/// lays out at.
fn row_height(ui: &egui::Ui) -> f32 {
    let text_style = ui
        .style()
        .override_text_style
        .clone()
        .unwrap_or(egui::TextStyle::Body);
    ui.text_style_height(&text_style)
}

/// The longest prefix of `text` that fits `rows` wrapped rows at the ui's width, with
/// an ellipsis appended when `text` needs more rows, and the number of rows the
/// returned string occupies. The prefix is measured with the same wrapping galley the
/// label lays out with, so the rendered row count matches.
fn clamp_to_rows(text: &str, ui: &egui::Ui, rows: usize) -> (String, usize) {
    let text_style = ui
        .style()
        .override_text_style
        .clone()
        .unwrap_or(egui::TextStyle::Body);
    let font_id = match &ui.style().override_font_id {
        Some(font) => font.clone(),
        None => ui
            .style()
            .text_styles
            .get(&text_style)
            .cloned()
            .unwrap_or_default(),
    };
    let row_h = row_height(ui);
    let width = ui.available_width();
    let color = ui.visuals().text_color();
    let row_count = |s: &str| {
        let galley = ui
            .painter()
            .layout(s.to_owned(), font_id.clone(), color, width);
        (galley.rect.height() / row_h).round() as usize
    };
    if row_count(text) <= rows {
        return (text.to_owned(), row_count(text));
    }
    // Binary search the longest prefix that fits `rows` rows with the ellipsis on the
    // last of them. The row count is monotone in the prefix length: more text never
    // needs fewer rows.
    let mut lo = 0;
    let mut hi = text.len();
    while lo + 1 < hi {
        let mid = floor_char_boundary(text, (lo + hi) / 2);
        if mid == lo {
            break;
        }
        let mut candidate = String::with_capacity(mid + '…'.len_utf8());
        candidate.push_str(&text[..mid]);
        candidate.push('…');
        if row_count(&candidate) <= rows {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let mut out = String::with_capacity(lo + '…'.len_utf8());
    out.push_str(&text[..lo]);
    out.push('…');
    (out, rows)
}

/// The largest index `<= i` that is a `char` boundary, so a binary search over byte
/// indices never slices a character in half.
fn floor_char_boundary(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}
