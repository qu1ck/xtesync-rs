//! Paging: the page links generated from the feed's `next` link, the page a feed
//! URL asks for, and the width the page row paints at.

use armas::ext::ArmasContextExt;
use egui::{Color32, FontId, Ui};

/// Page `n`'s link, generated from the first `next` link: the page parameter gets `n`
/// substituted and everything else in the URL stays as the server wrote it. The page
/// parameter is the conventional `page` key when the link has one, and otherwise the key
/// whose value is `from` (the page that link points at). Matching on the value alone is
/// unsafe: a Calibre magic shelf sends
/// `catalog?magicShelfId=2&page=2&size=50`, where the shelf id and the page are both 2,
/// so a value match rewrote the id — page 3 of the "Free use" shelf opened shelf 3.
pub fn page_link(next: &str, from: usize, n: usize) -> Option<String> {
    let mut u = url::Url::parse(next).ok()?;
    let query = u.query()?.to_string();
    let key = u
        .query_pairs()
        .into_owned()
        .find(|(k, _)| k == "page")
        .map(|(k, _)| k)
        .or_else(|| {
            let hits: Vec<String> = u
                .query_pairs()
                .into_owned()
                .filter(|(_, v)| v.parse::<usize>() == Ok(from))
                .map(|(k, _)| k)
                .collect();
            (hits.len() == 1).then(|| hits[0].clone())
        })?;
    let parts: Vec<String> = query
        .split('&')
        .map(|kv| match kv.split_once('=') {
            Some((k, _)) if k == key.as_str() => format!("{k}={n}"),
            _ => kv.to_string(),
        })
        .collect();
    u.set_query(Some(&parts.join("&")));
    Some(u.to_string())
}

/// The page a feed URL asks for: its numeric `page` query parameter, when present.
pub fn page_in_url(url: &str) -> Option<usize> {
    let u = url::Url::parse(url).ok()?;
    u.query()?
        .split('&')
        .filter_map(|kv| kv.split_once('='))
        .find(|(k, _)| *k == "page")
        .and_then(|(_, v)| v.parse::<usize>().ok())
}

/// The width armas' `Pagination` paints its row at: the Previous and Next buttons,
/// the page slots around `page`, and the gaps between them. The books pane sizes
/// the row with this before drawing it, so the go-to field beside it can take the
/// rest of the pane; if the measurement drifts from armas' geometry the row
/// overflows the pane and clips the field.
///
/// Replicated from armas-basic 0.2.2's `pagination.rs` and `button.rs`: Previous
/// and Next are sized from an 8 px-per-char approximation of their labels plus
/// icon, gap, and padding (104 px and 72 px); page buttons are armas `Button`s
/// with a 36 px minimum width and 16 px of padding per side around the label's
/// galley, so multi-digit pages widen the row; ellipsis slots are 36 px squares;
/// 4 px gaps between every item.
pub fn row_width(ui: &Ui, page: usize, total_pages: usize, siblings: usize) -> f32 {
    const SLOT: f32 = 36.0; // armas' BUTTON_SIZE: page and ellipsis slots
    const GAP: f32 = 4.0; // armas' BUTTON_GAP: between every item
    const PADDING_X: f32 = 16.0; // ButtonSize::Default: px-4

    let theme = ui.ctx().armas_theme();
    let font = FontId::proportional(theme.typography.base);
    let galley_width = |text: String| {
        ui.painter()
            .layout_no_wrap(text, font.clone(), Color32::PLACEHOLDER)
            .rect
            .width()
    };
    // Previous/Next: padding + icon + gap + 8 px-per-char label + padding.
    let nav_width = |label: &str| 40.0 + 8.0 * label.len() as f32;
    // `Pagination::new` clamps the page into range before calculating slots.
    let page = page.max(1).min(total_pages.max(1));
    let slots = visible_slots(page, total_pages, siblings);
    let slot_width = |slot: Option<usize>| match slot {
        Some(n) => (galley_width(n.to_string()) + PADDING_X * 2.0).max(SLOT),
        None => SLOT,
    };
    nav_width("Previous")
        + nav_width("Next")
        + slots.iter().map(|&s| slot_width(s)).sum::<f32>()
        // Two nav buttons beside the slots, one gap between each adjacent pair.
        + GAP * (slots.len() + 1) as f32
}

/// The page slots `Pagination` paints for `page` of `total_pages` with `siblings`
/// pages on each side, mirroring armas-basic's private `calculate_visible_pages`
/// (shadcn pattern: first, ellipsis, siblings, current, siblings, ellipsis, last;
/// every page when there are 7 or fewer). `None` is an ellipsis slot.
fn visible_slots(page: usize, total_pages: usize, siblings: usize) -> Vec<Option<usize>> {
    if total_pages <= 7 {
        return (1..=total_pages).map(Some).collect();
    }
    let left = page.saturating_sub(siblings).max(1);
    let right = (page + siblings).min(total_pages);
    let left_ellipsis = left > 2;
    let right_ellipsis = right < total_pages - 1;
    let mut pages = Vec::new();
    if !left_ellipsis && right_ellipsis {
        // Near start: [1] [2] [3] [4] [5] [...] [total]
        pages.extend((1..=5).map(Some));
        pages.push(None);
        pages.push(Some(total_pages));
    } else if left_ellipsis && !right_ellipsis {
        // Near end: [1] [...] [total-4] ... [total]
        pages.push(Some(1));
        pages.push(None);
        pages.extend(((total_pages - 4)..=total_pages).map(Some));
    } else if left_ellipsis && right_ellipsis {
        // Middle: [1] [...] [left..=right] [...] [total]
        pages.push(Some(1));
        pages.push(None);
        pages.extend((left..=right).map(Some));
        pages.push(None);
        pages.push(Some(total_pages));
    } else {
        // Shouldn't happen with total > 7
        pages.extend((1..=total_pages).map(Some));
    }
    pages
}
