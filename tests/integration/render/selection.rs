//! The shared selection indication: a ticked book row, a ticked staged file, and the
//! clicked device tree row all paint the same blue frame over the same light blue tint.

use crate::common::*;
use egui::epaint::Shape;
use xtesync::ui::selection::{row_fill, selection_blue};

/// Every row painted with the selection frame: its rect, its fill, and its frame color.
fn framed_rows(out: &egui::FullOutput, blue: egui::Color32) -> Vec<(egui::Rect, egui::Color32)> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Rect(r)
                if r.stroke.width == 1.5_f32
                    && r.stroke.color == blue
                    && r.corner_radius == egui::CornerRadius::same(6) =>
            {
                Some((r.rect, r.fill))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn every_pane_paints_the_same_blue_frame_on_a_selected_row() {
    let theme = armas::theme::Theme::dark();
    let blue = selection_blue(&theme);
    let tint = row_fill(&theme, true, false);

    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    app.apply_event(Ev::Staged {
        files: vec![StagedFile {
            name: "Dune.epub".to_string(),
            size: 100_000,
        }],
        msg: String::new(),
    });
    device_root(&mut app);
    app.selected_books = vec![0];
    app.selected_staged = vec![0];

    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    // The device row is selected the way a user selects it: a press on the folder name.
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "Books").expect("device folder row painted"),
    );
    let out = render(&ctx, &mut app, 2);

    let rows = framed_rows(&out, blue);
    assert_eq!(
        rows.len(),
        3,
        "the book row, the staged row, and the device tree row all paint the frame: {rows:?}"
    );
    for (rect, fill) in &rows {
        assert_eq!(
            *fill, tint,
            "every selected row paints the same light blue tint: {rect:?} -> {fill:?}"
        );
    }
    // One row per pane: the book list, the staging list, then the device tree.
    for (lo, hi) in [(0.0, 585.0), (585.0, 850.0), (850.0, 1150.0)] {
        assert!(
            rows.iter()
                .any(|(r, _)| r.min.x >= lo - 1.0 && r.max.x <= hi + 1.0),
            "no selected row is painted in the pane band {lo}..{hi}: {rows:?}"
        );
    }
}

/// Every painted text rect inside a pane band.
fn pane_texts(out: &egui::FullOutput, lo: f32, hi: f32) -> Vec<(egui::Rect, String)> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Text(t) => {
                let r = t.galley.rect.translate(t.pos.to_vec2());
                (r.min.x >= lo - 1.0 && r.max.x <= hi + 1.0)
                    .then(|| (r, t.galley.text().to_string()))
            }
            _ => None,
        })
        .collect()
}

/// Every row band a pane paints, with the shared corner radius.
fn row_bands(out: &egui::FullOutput, lo: f32, hi: f32) -> Vec<egui::Rect> {
    out.shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Rect(r)
                if r.corner_radius == egui::CornerRadius::same(6)
                    && r.rect.min.x >= lo - 1.0
                    && r.rect.max.x <= hi + 1.0
                    && r.rect.width() > 200.0 =>
            {
                Some(r.rect)
            }
            _ => None,
        })
        .collect()
}

/// The widest painted row band in a pane.
fn row_band(out: &egui::FullOutput, lo: f32, hi: f32) -> egui::Rect {
    row_bands(out, lo, hi)
        .into_iter()
        .max_by(|a, b| a.width().total_cmp(&b.width()))
        .expect("the pane paints its row band")
}

/// The texts painted inside the row band that contains `needle`.
fn band_texts(out: &egui::FullOutput, lo: f32, hi: f32, needle: &str) -> Vec<(egui::Rect, String)> {
    let text = pane_texts(out, lo, hi)
        .into_iter()
        .find(|(_, t)| t == needle)
        .unwrap_or_else(|| panic!("{needle} is not painted"));
    let band = row_bands(out, lo, hi)
        .into_iter()
        .find(|b| b.contains_rect(text.0))
        .unwrap_or_else(|| panic!("no row band painted around {needle}: {text:?}"));
    pane_texts(out, lo, hi)
        .into_iter()
        .filter(|(r, _)| band.contains_rect(*r))
        .collect()
}

#[test]
fn a_hovered_row_band_does_not_cover_the_row_above_it() {
    let theme = armas::theme::Theme::dark();
    let blue = selection_blue(&theme);
    let hover = row_fill(&theme, false, true);
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![
            book("Dune", "Frank Herbert"),
            book("Neuromancer", "William Gibson"),
        ],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    app.selected_books = vec![0];
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 3);
    let mut bands: Vec<egui::Rect> = row_bands(&out, 0.0, 585.0)
        .into_iter()
        // Below the search field, which is painted with the same corner radius.
        .filter(|b| b.min.y > 120.0)
        .collect();
    bands.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
    assert_eq!(bands.len(), 2, "both book rows paint a band: {bands:?}");
    assert!(
        bands[1].min.y >= bands[0].max.y,
        "the row below starts inside the band of the row above: {:?} vs {:?}",
        bands[0],
        bands[1]
    );

    // The row under the pointer tints; its band must not touch the selected row's frame.
    let mut hover_input = RawInput::default();
    hover_input
        .events
        .push(egui::Event::PointerMoved(bands[1].center()));
    let _ = ctx.run(hover_input, |ctx| app.render(ctx));
    let _ = ctx.run(RawInput::default(), |ctx| app.render(ctx));
    let out = ctx.run(RawInput::default(), |ctx| app.render(ctx));
    let tinted: Vec<egui::Rect> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            Shape::Rect(r) if r.fill == hover => Some(r.rect),
            _ => None,
        })
        .collect();
    assert_eq!(tinted.len(), 1, "the hovered row paints its tint");
    let framed = framed_rows(&out, blue);
    assert_eq!(framed.len(), 1, "the row above keeps its selection frame");
    assert!(
        !tinted[0].intersects(framed[0].0),
        "the hover tint covers the selected row's frame: tint {:?}, frame {:?}",
        tinted[0],
        framed[0].0
    );
}

#[test]
fn a_drag_over_the_book_row_text_selects_it_and_a_press_ticks_the_row() {
    use egui::text_selection::LabelSelectionState;

    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let title = pane_texts(&out, 0.0, 585.0)
        .into_iter()
        .find(|(_, t)| t == "Dune - Frank Herbert")
        .expect("the row title is painted")
        .0;

    // Press and drag inside the title: the label takes the drag, so the text is
    // selected, and the press did not tick the row (`clicked` is false after a drag).
    press(&ctx, &mut app, title.min + egui::vec2(1.0, 1.0));
    let mut drag = RawInput::default();
    drag.events
        .push(egui::Event::PointerMoved(title.max - egui::vec2(1.0, 1.0)));
    let _ = ctx.run(drag, |ctx| app.render(ctx));
    release(&ctx, &mut app, title.max - egui::vec2(1.0, 1.0));
    assert!(
        ctx.plugin::<LabelSelectionState>().lock().has_selection(),
        "a press-drag over the row's text selects the text"
    );
    assert!(
        app.selected_books.is_empty(),
        "the drag over the text does not tick the row: {:?}",
        app.selected_books
    );

    // A plain press on the title ticks the row: the label's click is a press on the row.
    real_click(&ctx, &mut app, title.center());
    assert_eq!(
        app.selected_books,
        vec![0],
        "a press on the title ticks the row"
    );
    // A press on the cover side of the row (the strip under the text) ticks it too.
    let row = row_band(&out, 0.0, 585.0);
    real_click(&ctx, &mut app, egui::pos2(row.max.x - 10.0, row.center().y));
    assert!(
        app.selected_books.is_empty(),
        "a press on the row's right side unticks it: {:?}",
        app.selected_books
    );
}

#[test]
fn row_text_clears_the_frame_in_every_pane_and_never_shifts_on_selection() {
    let pad = f32::from(xtesync::ui::ROW_PADDING);
    let theme = armas::theme::Theme::dark();
    let blue = selection_blue(&theme);

    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    app.apply_event(Ev::Staged {
        files: vec![StagedFile {
            name: "Dune.epub".to_string(),
            size: 100_000,
        }],
        msg: String::new(),
    });
    device_root(&mut app);

    let ctx = egui::Context::default();
    // The unselected layout, painted twice so every row band is registered.
    let plain = render(&ctx, &mut app, 2);
    let plain_book = row_band(&plain, 0.0, 585.0);

    // Tick every pane: the book and the staged file directly, the device row by press.
    app.selected_books = vec![0];
    app.selected_staged = vec![0];
    real_click(
        &ctx,
        &mut app,
        text_center(&plain, "Books").expect("device folder row painted"),
    );
    let picked = render(&ctx, &mut app, 2);

    // Staging and tree: the label starts at least `pad` right of the row's frame.
    for (lo, hi, needle) in [
        (585.0, 850.0, "Dune.epub (97 KiB)"),
        (850.0, 1150.0, "Books"),
    ] {
        let text = pane_texts(&picked, lo, hi)
            .into_iter()
            .find(|(_, t)| t == needle)
            .expect("the row label is painted");
        let band = row_bands(&picked, lo, hi)
            .into_iter()
            .find(|b| b.contains_rect(text.0))
            .unwrap_or_else(|| panic!("no row band painted around {needle}: {text:?}"));
        assert!(
            text.0.min.x >= band.min.x + pad - 0.01,
            "{needle} touches the row's left frame: text x={}, frame x={}",
            text.0.min.x,
            band.min.x
        );
        assert!(
            text.0.min.y > band.min.y && band.max.y > text.0.max.y,
            "{needle} touches the row's top or bottom frame: text {:?}, frame {:?}",
            text.0,
            band
        );
    }

    // The book row: every text clears the frame on all four sides.
    let book = row_band(&picked, 0.0, 585.0);
    for (r, t) in pane_texts(&picked, 0.0, 585.0) {
        if r.max.y <= book.min.y || r.min.y >= book.max.y {
            continue; // text above/below the row (the pane's header rows)
        }
        assert!(
            r.min.x >= book.min.x + pad - 0.01 && r.max.x <= book.max.x - pad + 0.01,
            "book row text {t:?} touches the frame horizontally: text {r:?}, frame {book:?}"
        );
        assert!(
            r.min.y >= book.min.y + pad - 0.01 && r.max.y <= book.max.y - pad + 0.01,
            "book row text {t:?} touches the frame vertically: text {r:?}, frame {book:?}"
        );
    }
    // One blue frame per pane, so the bands checked above are the selected rows.
    assert_eq!(framed_rows(&picked, blue).len(), 3);

    // Selection changes fill and stroke only: the same text rects inside each row band,
    // ticked or not, and the same book row band height.
    let rows = [
        band_texts(&plain, 0.0, 585.0, "Dune - Frank Herbert"),
        band_texts(&plain, 585.0, 850.0, "Dune.epub (97 KiB)"),
        band_texts(&plain, 850.0, 1150.0, "Books"),
    ];
    app.selected_books = vec![];
    app.selected_staged = vec![];
    let plain_again = render(&ctx, &mut app, 2);
    let rows_again = [
        band_texts(&plain_again, 0.0, 585.0, "Dune - Frank Herbert"),
        band_texts(&plain_again, 585.0, 850.0, "Dune.epub (97 KiB)"),
        band_texts(&plain_again, 850.0, 1150.0, "Books"),
    ];
    assert_eq!(rows_again, rows, "row text shifts when a row is ticked");
    // The band itself, not just its height: a ticked row must keep the same rect, so
    // its inner width (band width minus the padding) is unchanged.
    let book_again = row_band(&plain_again, 0.0, 585.0);
    assert_eq!(
        book_again, plain_book,
        "the book row's band moves, narrows, or grows when it is ticked: {book_again:?} vs {plain_book:?}"
    );
}

#[test]
fn an_unselected_row_paints_no_frame() {
    let theme = armas::theme::Theme::dark();
    let blue = selection_blue(&theme);
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    app.apply_event(Ev::Staged {
        files: vec![StagedFile {
            name: "Dune.epub".to_string(),
            size: 100_000,
        }],
        msg: String::new(),
    });
    device_root(&mut app);
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let rows = framed_rows(&out, blue);
    assert!(
        rows.is_empty(),
        "nothing is ticked, so no row paints a frame: {rows:?}"
    );
}
