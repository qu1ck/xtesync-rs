//! Paging: the page row, the breadcrumb trail, and the page-link helpers.

use crate::common::*;

#[test]
fn pagination_links_come_from_the_first_next_link() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1?page=1&size=50".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: Some("http://opds.local/shelf/1?page=2&size=50".to_string()),
        prev: None,
        total: Some(3),
        per_page: Some(1),
    });
    let tpl = "http://opds.local/shelf/1?page=2&size=50";
    assert_eq!(
        app.first_next,
        Some((tpl.to_string(), 2)),
        "the first next link is the template, pointing at page 2"
    );
    assert_eq!(
        xtesync::app::page_link(tpl, 2, 3).as_deref(),
        Some("http://opds.local/shelf/1?page=3&size=50"),
        "page 3's link is generated from the template, not walked"
    );

    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "3").expect("page 3 painted by Pagination"),
    );
    assert_eq!(app.page, 3, "the page counter follows the clicked page");
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, title } => {
            assert_eq!(url, "http://opds.local/shelf/1?page=3&size=50");
            assert_eq!(title, "Sci-Fi");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
}

#[test]
fn pagination_is_hidden_when_the_feed_has_one_page() {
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
        total: Some(2),
        per_page: Some(50),
    });
    let text = rendered_text(&mut app);
    assert!(
        !text.contains("Previous") && !text.contains("Next"),
        "one page shows no pagination: {text}"
    );
}

#[test]
fn author_feed_pagination_uses_the_author_links() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.apply_event(Ev::Feed {
        title: "Authors".to_string(),
        url: "http://opds.local/authors?page=1&size=50".to_string(),
        books: vec![author_entry("Frank Herbert"), author_entry("Andy Weir")],
        next: Some("http://opds.local/authors?page=2&size=50".to_string()),
        prev: None,
        total: Some(6200),
        per_page: Some(50),
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Open").expect("Open button painted"),
    );
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, title } => {
            assert_eq!(url, "http://opds.local/catalog?author=Frank Herbert");
            assert_eq!(title, "Frank Herbert");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
    app.apply_event(Ev::Feed {
        title: "Frank Herbert".to_string(),
        url: "http://opds.local/catalog?author=Frank Herbert&page=1&size=50".to_string(),
        books: vec![
            book("Dune", "Frank Herbert"),
            book("The Host", "Frank Herbert"),
        ],
        next: Some("http://opds.local/catalog?author=Frank Herbert&page=2&size=50".to_string()),
        prev: None,
        total: Some(60),
        per_page: Some(2),
    });
    assert_eq!(
        app.first_next.as_ref().map(|(u, p)| (u.as_str(), *p)),
        Some((
            "http://opds.local/catalog?author=Frank Herbert&page=2&size=50",
            2
        )),
        "the author feed replaces the authors-list template"
    );
    let out2 = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out2, "3").expect("page 3 painted"),
    );
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, title } => {
            assert_eq!(
                url, "http://opds.local/catalog?author=Frank%20Herbert&page=3&size=50",
                "page 3 opens the author's books, not page 3 of the authors list"
            );
            assert_eq!(title, "Frank Herbert");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
}

#[test]
fn breadcrumb_back_restores_the_page_of_that_feed() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    let authors5 = "http://opds.local/authors?page=5&size=50";
    let authors6 = "http://opds.local/authors?page=6&size=50";
    let authors4 = "http://opds.local/authors?page=4&size=50";
    app.apply_event(Ev::Feed {
        title: "Authors".to_string(),
        url: authors5.to_string(),
        books: vec![author_entry("Frank Herbert"), author_entry("Andy Weir")],
        next: Some(authors6.to_string()),
        prev: Some(authors4.to_string()),
        total: Some(6200),
        per_page: Some(50),
    });
    assert_eq!(app.page, 5, "the page counter follows the feed URL");
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Open").expect("Open button painted"),
    );
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, .. } => {
            assert_eq!(url, "http://opds.local/catalog?author=Frank Herbert");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
    app.apply_event(Ev::Feed {
        title: "Frank Herbert".to_string(),
        url: "http://opds.local/catalog?author=Frank Herbert&page=1&size=50".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: None,
        prev: None,
        total: Some(1),
        per_page: Some(50),
    });
    let out2 = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out2, "Authors").expect("Authors crumb painted"),
    );
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, .. } => {
            assert_eq!(url, authors5, "the breadcrumb reopens page 5's URL");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
    app.apply_event(Ev::Feed {
        title: "Authors".to_string(),
        url: authors5.to_string(),
        books: vec![author_entry("Frank Herbert"), author_entry("Andy Weir")],
        next: Some(authors6.to_string()),
        prev: Some(authors4.to_string()),
        total: Some(6200),
        per_page: Some(50),
    });
    assert_eq!(
        app.page, 5,
        "Pagination marks page 5 active, matching the content"
    );
    let out3 = render(&ctx, &mut app, 2);
    assert!(
        text_center(&out3, "5").is_some(),
        "page 5 sits in the painted page window"
    );
}

#[test]
fn clicking_a_breadcrumb_reopens_that_feed() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    // Arms breadcrumbs render the tip as plain text; ancestors are clickable.
    app.apply_event(Ev::Feed {
        title: "Sub-Genre".to_string(),
        url: "http://opds.local/shelf/1/2".to_string(),
        books: vec![book("Foundation", "Isaac Asimov")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    assert_eq!(app.crumbs.len(), 2, "the trail stacks feeds");
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Sci-Fi").expect("ancestor crumb painted"),
    );
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, title } => {
            assert_eq!(url, "http://opds.local/shelf/1");
            assert_eq!(title, "Sci-Fi");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
    assert_eq!(
        app.crumbs.len(),
        1,
        "the trail truncates at the clicked crumb"
    );
}

#[test]
fn nav_link_clicks_replace_the_breadcrumb_trail() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.apply_event(Ev::Root {
        nav: vec![Nav {
            title: "All books".to_string(),
            href: "http://opds.local/books".to_string(),
        }],
        shelves: vec![Shelf {
            title: "Sci-Fi".to_string(),
            href: "http://opds.local/shelf/1".to_string(),
        }],
    });
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    assert_eq!(app.crumbs.len(), 1, "the shelf feed opens the trail");

    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    // The root crumb is the menu trigger: open it, then pick the nav row.
    click(
        &ctx,
        &mut app,
        text_center(&out, "Root").expect("root trigger painted"),
    );
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center_lowest(&out, "All books").expect("menu row painted"),
    );
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, title } => {
            assert_eq!(url, "http://opds.local/books");
            assert_eq!(title, "All books");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
    assert!(app.crumbs.is_empty(), "the click resets the trail");
    app.apply_event(Ev::Feed {
        title: "All books".to_string(),
        url: "http://opds.local/books".to_string(),
        books: vec![book("Neuromancer", "William Gibson")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    assert_eq!(
        app.crumbs.len(),
        1,
        "a top-level feed replaces the trail, it does not append"
    );
    assert_eq!(app.crumbs[0].title, "All books");
}

#[test]
fn page_link_substitutes_the_page_parameter_only() {
    let tpl = "http://opds.local/catalog?magicShelfId=2&page=2&size=50";
    assert_eq!(
        xtesync::app::page_link(tpl, 2, 3).as_deref(),
        Some("http://opds.local/catalog?magicShelfId=2&page=3&size=50"),
        "the shelf id is not the page: page 3 of the shelf stays on that shelf"
    );
    assert_eq!(
        xtesync::app::page_link(tpl, 2, 12).as_deref(),
        Some("http://opds.local/catalog?magicShelfId=2&page=12&size=50"),
        "a far jump keeps the id and the size"
    );
    // A server that names its page parameter something else keeps working: the unique
    // parameter carrying the page it points at is the page.
    assert_eq!(
        xtesync::app::page_link("http://opds.local/feed?start=2&size=50", 2, 4).as_deref(),
        Some("http://opds.local/feed?start=4&size=50"),
        "the page key is found by its value when there is no `page`"
    );
    assert_eq!(
        xtesync::app::page_link("http://opds.local/feed?start=2&limit=2", 2, 4),
        None,
        "two parameters carrying the same value make the page ambiguous: no link"
    );
}

#[test]
fn paging_a_magic_shelf_stays_on_that_shelf() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    // The shelf page Calibre-web serves for magicShelfId=2: the next link's id and page
    // are both 2, the value the template substitution used to target.
    app.apply_event(Ev::Feed {
        title: "Free use - Magic Shelf".to_string(),
        url: "http://opds.local/catalog?magicShelfId=2".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: Some("http://opds.local/catalog?magicShelfId=2&page=2&size=50".to_string()),
        prev: None,
        total: Some(587),
        per_page: Some(50),
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "3").expect("page 3 painted"),
    );
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, title } => {
            assert_eq!(
                url, "http://opds.local/catalog?magicShelfId=2&page=3&size=50",
                "page 3 must stay on the Free use shelf, not open shelf 3"
            );
            assert_eq!(title, "Free use - Magic Shelf");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
}

#[test]
fn goto_page_field_jumps_to_the_typed_page() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    // 2500 books at 50 per page: 50 pages, so the go-to field shares the paging row.
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1?page=1&size=50".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: Some("http://opds.local/shelf/1?page=2&size=50".to_string()),
        prev: None,
        total: Some(2500),
        per_page: Some(50),
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    // The field sits beside the numbers, inside the books pane.
    let pos = text_center(&out, "Go to page").expect("go-to field painted");
    assert!(
        pos.x < 585.0,
        "the go-to field is not in the books pane: {pos}"
    );
    click(&ctx, &mut app, pos);
    app.goto_page = "20".to_string();
    render(&ctx, &mut app, 1);
    press_key(&ctx, &mut app, egui::Key::Enter);
    assert_eq!(app.page, 20, "Enter jumps to the typed page");
    assert_eq!(app.goto_page, "", "the field clears after the jump");
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, title } => {
            assert_eq!(url, "http://opds.local/shelf/1?page=20&size=50");
            assert_eq!(title, "Sci-Fi");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
}

#[test]
fn the_sibling_window_widens_with_the_pane() {
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1?page=14&size=50".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: Some("http://opds.local/shelf/1?page=15&size=50".to_string()),
        prev: None,
        total: Some(2500),
        per_page: Some(50),
    });
    assert_eq!(app.page, 14, "the page follows the feed URL");

    // A wide pane fits four siblings per side: 10…18 around page 14 of 50.
    let ctx = egui::Context::default();
    let wide = render_with_width(&ctx, &mut app, 2, 1600.0);
    assert!(
        text_center(&wide, "10").is_some(),
        "the wide pane widens the window left"
    );
    assert!(
        text_center(&wide, "18").is_some(),
        "the wide pane widens the window right"
    );

    // The 1150-wide test screen only fits the default one sibling per side.
    let ctx = egui::Context::default();
    let narrow = render(&ctx, &mut app, 2);
    assert!(
        text_center(&narrow, "12").is_none(),
        "the narrow pane keeps one sibling per side"
    );
    assert!(
        text_center(&narrow, "13").is_some(),
        "the current page's neighbours stay"
    );
}

#[test]
fn row_width_matches_what_armas_paints() {
    // The books pane sizes the paging row from `row_width` before drawing it, so
    // the go-to field beside it can take the rest of the pane. If the measurement
    // drifts from armas' geometry the row overflows the pane. Paint each case for
    // real and compare the allocated row width.
    use armas::ext::ArmasContextExt;
    use armas::{Pagination, Theme};

    let ctx = egui::Context::default();
    ctx.set_armas_theme(Theme::dark());
    let _ = ctx.run(RawInput::default(), |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| {
            for &(page, total) in &[
                (1, 7),
                (4, 8),
                (5, 50),
                (14, 50),
                (123, 180),
                (150, 100),
                (100, 101),
                (999, 1000),
            ] {
                for s in 1..=4 {
                    let measured = xtesync::app::paging::row_width(ui, page, total, s);
                    let painted = Pagination::new(page, total)
                        .sibling_count(s)
                        .show(ui)
                        .response
                        .rect
                        .width();
                    assert!(
                        (measured - painted).abs() < 0.05,
                        "page {page} of {total} with {s} siblings: measured {measured:.2}, painted {painted:.2}"
                    );
                }
            }
        });
    });
}

/// The go-to field's background rect: the only filled 36 px-tall rect in the
/// paging row's band (armas' ghost page buttons paint nothing while idle, the
/// outlined current page only strokes, and the search field and top bar sit on
/// other rows).
fn goto_field_rect(out: &egui::FullOutput, row_cy: f32) -> Option<egui::Rect> {
    out.shapes.iter().find_map(|clipped| {
        if let egui::epaint::Shape::Rect(r) = &clipped.shape
            && r.fill.a() > 0
            && (r.rect.height() - 36.0).abs() < 0.5
            && (r.rect.center().y - row_cy).abs() < 2.0
        {
            return Some(r.rect);
        }
        None
    })
}

#[test]
fn the_paging_row_and_goto_field_fit_the_pane_with_three_digit_pages() {
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1?page=123&size=50".to_string(),
        books: vec![book("Dune", "Frank Herbert")],
        next: Some("http://opds.local/shelf/1?page=124&size=50".to_string()),
        prev: None,
        total: Some(9000),
        per_page: Some(50),
    });
    assert_eq!(app.page, 123, "the page follows the feed URL");

    // 1261-wide screen: the books pane leaves 680 px (1261 - 300 - 265 - 16).
    // Three-digit pages paint the row 540 px wide with one sibling per side, but
    // the flat 36 px-per-slot estimate used before measured it at 460 px, fitted
    // two siblings (540 + 110 + 8 = 658 <= 680), and gave the field its full
    // preferred width — the real two-sibling row is 657 px, so the field was
    // pushed ~95 px past the pane. Measured, the window keeps one sibling per
    // side and the field stays inside the pane.
    let ctx = egui::Context::default();
    let out = render_with_width(&ctx, &mut app, 2, 1261.0);

    // The pane's content right edge: the central panel ends where the device
    // pane begins, minus the central panel's 8 px right margin.
    let pane_right = 1261.0 - 300.0 - 265.0 - 8.0;
    let row_cy = text_rects_out(&out)
        .into_iter()
        .find(|(_, text, _)| text == "Previous")
        .map(|(rect, _, _)| rect.center().y)
        .expect("Previous painted");
    let field = goto_field_rect(&out, row_cy).expect("the go-to field is painted");
    assert!(
        field.right() <= pane_right + 0.5,
        "the go-to field is clipped by the pane edge: right {:.1} > {:.1}",
        field.right(),
        pane_right
    );
    // One sibling per side: 122…124 around page 123; 121 only fits the
    // underestimated row.
    assert!(
        text_center(&out, "122").is_some(),
        "the measured window shows page 122"
    );
    assert!(
        text_center(&out, "121").is_none(),
        "the measured window does not reach 121"
    );
}
