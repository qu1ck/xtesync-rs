//! The books pane: the three-pane layout, the status bar, the root dropdown,
//! search, HTML summaries, and the book row geometry.

use crate::common::*;

#[test]
fn three_panes_show_root_menu_books_and_device() {
    let mut app = app();
    app.apply_event(Ev::Root {
        nav: vec![Nav {
            title: "All books".to_string(),
            href: "http://opds.local/api/v1/opds/books".to_string(),
        }],
        shelves: vec![Shelf {
            title: "Sci-Fi".to_string(),
            href: "http://opds.local/shelf/1".to_string(),
        }],
    });
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![
            book("Dune", "Frank Herbert"),
            book("Neuromancer", "William Gibson"),
            book("Foundation", "Isaac Asimov"),
        ],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    app.apply_event(Ev::DeviceStatus(status()));
    app.apply_event(Ev::DeviceFiles {
        path: "/".to_string(),
        files: vec![FileEntry {
            name: "Books".to_string(),
            size: 0,
            is_directory: true,
            is_epub: false,
        }],
    });
    app.apply_event(Ev::DeviceFiles {
        path: "/Books".to_string(),
        files: vec![FileEntry {
            name: "Dune.epub".to_string(),
            size: 1000,
            is_directory: false,
            is_epub: true,
        }],
    });
    // The folder is open, so the cached child listing renders under it.
    app.tree = app.tree.clone().expand("/Books");

    app.apply_event(Ev::Staged {
        files: vec![StagedFile {
            name: "Dune.epub".to_string(),
            size: 100_000,
        }],
        msg: String::new(),
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    // The nav and shelf labels live only in the root menu, so open it before asserting.
    click(
        &ctx,
        &mut app,
        text_center(&out, "Root").expect("root trigger painted"),
    );
    let text = painted_text(&render(&ctx, &mut app, 2));
    assert!(
        text.contains("All books"),
        "navigation label missing:\n{text}"
    );
    assert!(text.contains("Sci-Fi"), "shelf label missing:\n{text}");
    assert!(text.contains("Frank Herbert"), "book row missing:\n{text}");
    assert!(
        text.contains("William Gibson"),
        "second book row missing:\n{text}"
    );
    assert!(text.contains("X4"), "device model missing:\n{text}");
    // The default config has no servers, so the picker shows its empty trigger.
    assert!(
        text.contains("no server"),
        "server trigger missing on empty config:\n{text}"
    );
    assert!(text.contains("Books"), "device folder missing:\n{text}");
    assert!(text.contains("Dune.epub"), "device file missing:\n{text}");
    assert!(text.contains("Search books"), "search box missing:\n{text}");
    for needle in [
        "1. Download",
        "2. Convert",
        "3. Upload",
        "Clear",
        "Select all",
        "Select none",
        "Download",
        "Delete",
    ] {
        assert!(
            text.contains(needle),
            "staging/device action {needle} missing:\n{text}"
        );
    }
    assert!(
        text.contains("Dune.epub (97 KiB)"),
        "staged file row missing:\n{text}"
    );
}

#[test]
fn status_bar_shows_the_last_request_and_the_device() {
    let mut app = app();
    // Order is what the worker sends: the request, then the events it answers.
    app.apply_event(Ev::Http {
        url: "http://opds.local/books?page=2".to_string(),
        method: "GET".to_string(),
        status: 200,
    });
    app.apply_event(Ev::DeviceStatus(status()));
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
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let text = painted_text(&out);
    assert!(
        text.contains("2 books  GET http://opds.local/books?page=2 -> 200"),
        "left half of the bar:\n{text}"
    );
    let (pos, _) = text_pos(&out, "X4 127.0.0.1 fw 2.0.0").expect("device text painted");
    assert!(pos.x > 575.0, "device text is not right-aligned: {pos}");
    assert!(
        pos.y > 1040.0,
        "device text is not in the bottom bar: {pos}"
    );
    assert!(
        !text.contains("heap 123456 free, mode STA"),
        "the device pane still shows its status text:\n{text}"
    );
    assert!(
        !text.contains("-50 dBm"),
        "the device pane still shows rssi:\n{text}"
    );
    assert!(
        !text.contains("no device"),
        "the device pane still shows the disconnected label:\n{text}"
    );
}

#[test]
fn the_bar_shows_no_request_before_the_first_one() {
    let mut app = app();
    let out = render(&egui::Context::default(), &mut app, 2);
    let text = painted_text(&out);
    // `App::new` sends the three startup commands, so the last one's words are showing.
    assert!(
        text.contains("scanning staging dir"),
        "the bar shows the sent command in words:\n{text}"
    );
    assert!(
        text.contains("no device"),
        "the bar's disconnected text:\n{text}"
    );
    assert!(
        !text.contains("->"),
        "a request is shown before any has been made:\n{text}"
    );
}

#[test]
fn the_root_dropdown_lists_the_servers_top_containers() {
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
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let text = painted_text(&out);
    let root = text_center(&out, "Root").expect("root trigger painted");
    assert!(
        !text.contains("All books") && !text.contains("Sci-Fi"),
        "the closed menu must not paint its items:\n{text}"
    );
    for needle in ["Server", "Navigation", "Shelves"] {
        assert!(
            !text.contains(needle),
            "the deleted nav panel's label {needle} is still painted:\n{text}"
        );
    }
    // Open the menu: the server's top-level containers are listed.
    click(&ctx, &mut app, root);
    let out = render(&ctx, &mut app, 2);
    let text = painted_text(&out);
    assert!(
        text.contains("All books"),
        "nav link missing from the menu:\n{text}"
    );
    assert!(
        text.contains("Sci-Fi"),
        "shelf missing from the menu:\n{text}"
    );
    // Picking a row opens that feed and restarts the trail.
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
    assert!(app.crumbs.is_empty(), "the selection restarts the trail");
    app.apply_event(Ev::Feed {
        title: "All books".to_string(),
        url: "http://opds.local/books".to_string(),
        books: vec![book("Neuromancer", "William Gibson")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    assert_eq!(app.crumbs.len(), 1, "the feed pushes exactly one crumb");
    assert_eq!(app.crumbs[0].title, "All books");
}

#[test]
fn searching_from_the_books_panel_sends_the_query() {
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
    assert_eq!(app.crumbs.len(), 1, "the trail holds a crumb to reset");
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    // The books panel is now the leftmost pane (x 0..585 on the test screen), so the
    // empty box's placeholder proves the search field sits in it.
    let (pos, _) = text_pos(&out, "Search books").expect("placeholder painted");
    assert!(
        pos.x < 585.0,
        "the search box is not in the books panel: {pos}"
    );
    app.query = "dune".to_string();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Go").expect("Go button painted"),
    );
    assert_eq!(recv_cmd(&mut rx), Cmd::Search("dune".to_string()));
    assert!(app.crumbs.is_empty(), "the search restarts the trail");
}

#[test]
fn enter_in_the_search_box_runs_the_search() {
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
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    // Click the empty field by its placeholder, so it holds keyboard focus.
    let (pos, _) = text_pos(&out, "Search books").expect("placeholder painted");
    click(&ctx, &mut app, pos);
    app.query = "dune".to_string();
    render(&ctx, &mut app, 1);
    press_key(&ctx, &mut app, egui::Key::Enter);
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::Search("dune".to_string()),
        "Enter runs the same search as Go"
    );
    assert!(app.crumbs.is_empty(), "the search restarts the trail");
}

#[test]
fn every_text_field_placeholder_is_muted_in_the_dark_theme() {
    // A hint is painted at weak-text alpha over the field's background, so judge the
    // brightness it composites to, not the raw color. The field bg is the theme's
    // background (zinc-950).
    let bg = 9.0;
    let composited = |c: egui::Color32| {
        let a = f32::from(c[3]) / 255.0;
        a * f32::from(c[0]) + (1.0 - a) * bg
    };
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig::default()];
    // Empty fields paint their hints: the defaults fill `upload_dir` and `staging_dir`.
    app.settings_draft.device.upload_dir = String::new();
    app.settings_draft.paths.staging_dir = String::new();
    app.cover_size_text = String::new();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 4);
    // One hint per text-field area; no field label spells these strings, so the galley
    // match finds the placeholder, not a label.
    for needle in [
        "Search books",
        "http://host:6060/api/v1/opds",
        "blank = auto-discover",
        "/Books",
        "$HOME/.cache/xtesync",
        "250",
    ] {
        let color = text_color(&out, needle).unwrap_or_else(|| panic!("{needle} painted no text"));
        let b = composited(color);
        // Fields inside the dialog card fade in with it, so they read fainter; the
        // search box, outside the card, lands at the top of the band.
        assert!(
            (25.0..=60.0).contains(&b),
            "placeholder {needle} is neither faint nor readable: {color:?} -> {b:.1}"
        );
    }
    // Typed text uses the theme foreground at full alpha: a hint has to read clearly
    // fainter than what the user has typed.
    app.query = "dune".to_string();
    let out = render(&ctx, &mut app, 2);
    let typed = text_color(&out, "dune").expect("typed text painted");
    assert!(
        composited(typed) >= 200.0,
        "typed text must stay far brighter than the hint: {typed:?} -> {:.1}",
        composited(typed)
    );
}

#[test]
fn html_summaries_render_as_text_without_tags() {
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![book_html(
            "Dune",
            "Frank Herbert",
            "<p>A <b>desert</b> planet with <em>dunes</em>.</p>",
        )],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let text = rendered_text(&mut app);
    assert!(
        text.contains("desert") && text.contains("dunes"),
        "summary words missing from the row:\n{text}"
    );
    assert!(
        !text.contains("<b>") && !text.contains("<p>") && !text.contains("</em>"),
        "markup must be rendered as formatting, not painted as tags:\n{text}"
    );
    assert!(text.contains("Frank Herbert"), "row label missing:\n{text}");
}

#[test]
fn long_summary_wraps_within_the_center_panel() {
    let long = "&lt;p&gt;After Suzy&apos;s sexy shenanigans at the student house party, we both knew it would only be a matter of time before she repeated the experience.&lt;/p&gt;&lt;p&gt;What I wasn&apos;t expecting was for it to happen with my ex-army buddies.&lt;/p&gt;";
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Free use".to_string(),
        url: "http://opds.local/catalog?magicShelfId=2".to_string(),
        books: vec![book_html("Party", "Anon", long)],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let painted = text_rects(&mut app, 2);
    // The book panel runs from x=0 to x=585 on a 1150px screen (staging 265, device
    // 300), so wrapped text has to stay inside that band.
    let words = ["shenanigans", "repeated", "expect"];
    let summary: Vec<(egui::Rect, String, usize)> = painted
        .into_iter()
        .filter(|(_, t, _)| words.iter().any(|w| t.contains(w)))
        .collect();
    let lines: usize = summary.iter().map(|(_, _, r)| r).sum();
    assert!(
        lines >= 2,
        "a long summary must wrap onto several lines inside the panel: {summary:?}"
    );
    for (r, _, _) in &summary {
        assert!(
            r.max.x <= 585.0,
            "wrapped row runs past the panel edge: x={}",
            r.max.x
        );
    }
    for w in words {
        assert!(
            summary.iter().any(|(_, t, _)| t.contains(w)),
            "word {w} lost from the wrapped summary"
        );
    }
}

#[test]
fn escaped_markup_paints_words_not_tags() {
    // The Free-use shelf shape: every tag escaped inside <summary>.
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Free use".to_string(),
        url: "http://opds.local/catalog?magicShelfId=2".to_string(),
        books: vec![book_html(
            "Party",
            "Anon",
            "&lt;p&gt;After Suzy&apos;s &lt;b&gt;party&lt;/b&gt;, &lt;p&gt;the &lt;em&gt;end&lt;/em&gt;.&lt;/p&gt;",
        )],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let text = rendered_text(&mut app);
    assert!(
        text.contains("After Suzy's") && text.contains("party") && text.contains("end"),
        "escaped summary must paint its words:\n{text}"
    );
    assert!(
        !text.contains("<p>") && !text.contains("</b>") && !text.contains("&lt;"),
        "no markup survives as painted text:\n{text}"
    );
}

#[test]
fn cover_row_places_title_first_cover_right_and_middle_span() {
    use egui::epaint::Shape;

    let mut app = app();
    let mut entry = book_html(
        "Dune",
        "Frank Herbert",
        "<p>A desert planet with <b>dunes</b> and <i>spice</i>.</p>",
    );
    entry.links.push(Link {
        rel: "http://opds-spec.org/image/thumbnail".to_string(),
        href: "http://opds.local/covers/1.jpg".to_string(),
        mime: "image/jpeg".to_string(),
        title: String::new(),
        templated: false,
    });
    let url = entry.cover_url().expect("cover link");
    let image = xtesync::covers::thumbnail(
        &xtesync::mock::cover_bytes(250, 350, 1),
        app.cfg.cover_size(),
    )
    .expect("cover");
    let mut short = book_html(
        "Neuromancer",
        "William Gibson",
        "<p>Case is a console cowboy.</p>",
    );
    short.links.push(Link {
        rel: "http://opds-spec.org/image/thumbnail".to_string(),
        href: "http://opds.local/covers/2.jpg".to_string(),
        mime: "image/jpeg".to_string(),
        title: String::new(),
        templated: false,
    });
    let url2 = short.cover_url().expect("cover link");
    app.covers.insert(
        &url2,
        xtesync::covers::thumbnail(
            &xtesync::mock::cover_bytes(300, 420, 2),
            app.cfg.cover_size(),
        )
        .expect("cover"),
    );
    app.covers.insert(&url, image);
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![entry, short],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });

    let ctx = egui::Context::default();
    let mut covers: Vec<egui::Rect> = Vec::new();
    let mut rects: Vec<egui::Rect> = Vec::new();
    let mut texts: Vec<(egui::Rect, String, f32)> = Vec::new();
    for i in 0..2 {
        let input = if i == 0 {
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1150.0, 1080.0),
                )),
                ..Default::default()
            }
        } else {
            RawInput::default()
        };
        let out = ctx.run(input, |ctx| app.render(ctx));
        covers.clear();
        rects.clear();
        texts.clear();
        for c in &out.shapes {
            match &c.shape {
                Shape::Rect(r) => {
                    rects.push(r.rect);
                    if r.rect.size() == egui::Vec2::new(179.0, 250.0) {
                        covers.push(r.rect);
                    }
                }
                Shape::Text(t) => {
                    texts.push((
                        t.galley.rect.translate(t.pos.to_vec2()),
                        t.galley.text().to_string(),
                        t.galley.job.sections[0].format.font_id.size,
                    ));
                }
                _ => {}
            }
        }
    }
    assert_eq!(covers.len(), 2, "both rows paint the 179x250 cover");
    // The book rows have no tick box: the whole row is the selection toggle, so no
    // 14x14 box is painted inside the book pane (the device tree paints its own +/-
    // boxes right of x=850).
    assert!(
        !rects
            .iter()
            .any(|r| r.size() == egui::Vec2::new(14.0, 14.0) && r.max.x <= 585.0),
        "no checkbox is painted in the book pane: {rects:?}"
    );
    // The row frame spans the whole book pane; its right border is the target.
    let row = rects
        .iter()
        .filter(|r| r.min.x >= 0.0 && r.max.x <= 585.0 && r.width() > 300.0 && r.height() < 500.0)
        .max_by(|a, b| a.width().total_cmp(&b.width()))
        .expect("the book row frame");
    for cover in &covers {
        // The cover sticks to the row's right border, whatever the text length.
        assert!(
            cover.max.x >= row.max.x - 12.0,
            "the cover must hug the right border: cover ends at {:?}, row at {:?}",
            cover.max.x,
            row.max.x
        );
        // The middle section runs from the row's inner left edge to the cover: the text
        // column takes every pixel the cover leaves, less the row's 6 px inner margin,
        // its 1.5 px stroke, and the section spacing.
        let span = cover.min.x - (row.min.x + 6.0);
        assert!(
            span > row.width() - 179.0 - 16.0,
            "the middle section takes all the space from the row start to the cover, span {span} of row {:?}",
            row
        );
        // Book rows lost their per-row download button; the staging panel has it.
        assert!(
            !texts
                .iter()
                .any(|(r, t, _)| t == "Download" && r.max.x <= 585.0),
            "no book row paints a download button in the pane: {texts:?}"
        );
    }
    // The title renders bigger than body text, at the row's inner left edge.
    let title = texts
        .iter()
        .find(|(_, t, _)| t.starts_with("Dune - Frank Herbert"))
        .expect("title row");
    assert!(
        title.2 > 14.0,
        "the title font is enlarged, got {}",
        title.2
    );
    assert!(
        (title.0.min.x - (row.min.x + 6.0)).abs() < 2.0,
        "the title starts where the checkbox used to be: title x={}, row x={}",
        title.0.min.x,
        row.min.x
    );
    // Every word of the description is laid out, not truncated.
    let all: String = texts
        .iter()
        .map(|(_, t, _)| t.as_str())
        .collect::<Vec<_>>()
        .join(" ");
    assert!(all.contains("spice"), "the last word is painted");
    assert!(all.contains("dunes"), "the bold segment is painted");
}

#[test]
fn book_rows_resize_with_the_pane_width() {
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Free use".to_string(),
        url: "http://opds.local/catalog".to_string(),
        books: vec![book_html("Party", "Anon", "<p>One row.</p>")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let ctx = egui::Context::default();
    // The row band is the widest rect painted inside the book pane: the pane's own
    // background is taller than any row, and the bars and the side panels stay
    // outside the x <= 585 book pane band.
    let band = |out: &egui::FullOutput| {
        out.shapes
            .iter()
            .filter_map(|c| match &c.shape {
                egui::epaint::Shape::Rect(r) => Some(r.rect),
                _ => None,
            })
            .filter(|r| {
                r.min.x >= 0.0 && r.max.x <= 585.0 && r.width() > 300.0 && r.height() < 500.0
            })
            .max_by(|a, b| a.width().total_cmp(&b.width()))
            .expect("the book row band")
    };
    let before = band(&render(&ctx, &mut app, 2));
    // Drag the staging separator 100px left: staging grows 265 -> 367 and the book
    // pane shrinks 585 -> 483.
    drag_separator(&ctx, &mut app, 583.0, -100.0);
    let after = band(&render(&ctx, &mut app, 1));
    assert!(
        (before.width() - after.width() - 102.0).abs() < 3.0,
        "the row band did not follow the pane: before {} after {}",
        before.width(),
        after.width()
    );
}

#[test]
fn rows_are_only_as_tall_as_their_content() {
    use egui::epaint::Shape;

    let mut app = app();
    let mut book_row = book_html("Neuromancer", "William Gibson", "<p>Case is a cowboy.</p>");
    book_row.links.push(Link {
        rel: "http://opds-spec.org/image/thumbnail".to_string(),
        href: "http://opds.local/covers/short.jpg".to_string(),
        mime: "image/jpeg".to_string(),
        title: String::new(),
        templated: false,
    });
    let mut feed_row = author_entry("Andy Weir");
    feed_row.links.push(Link {
        rel: "http://opds-spec.org/image/thumbnail".to_string(),
        href: "http://opds.local/covers/feed.jpg".to_string(),
        mime: "image/jpeg".to_string(),
        title: String::new(),
        templated: false,
    });
    for (url, seed) in [("short", 1), ("feed", 3)] {
        app.covers.insert(
            &format!("http://opds.local/covers/{url}.jpg"),
            xtesync::covers::thumbnail(
                &xtesync::mock::cover_bytes(250, 350, seed),
                app.cfg.cover_size(),
            )
            .expect("cover"),
        );
    }
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![book_row, feed_row],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });

    let ctx = egui::Context::default();
    let mut rects: Vec<egui::Rect> = Vec::new();
    let mut texts: Vec<(egui::Rect, String)> = Vec::new();
    for i in 0..2 {
        let input = if i == 0 {
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1150.0, 1080.0),
                )),
                ..Default::default()
            }
        } else {
            RawInput::default()
        };
        let out = ctx.run(input, |ctx| app.render(ctx));
        rects.clear();
        texts.clear();
        for c in &out.shapes {
            match &c.shape {
                Shape::Rect(r) => rects.push(r.rect),
                Shape::Text(t) => texts.push((
                    t.galley.rect.translate(t.pos.to_vec2()),
                    t.galley.text().to_string(),
                )),
                _ => {}
            }
        }
    }

    // Covers scale to the configured 250px height, so both rows paint a 179x250 slot.
    let mut covers: Vec<egui::Rect> = rects
        .iter()
        .filter(|r| r.size() == egui::Vec2::new(179.0, 250.0) && r.max.x <= 585.0)
        .cloned()
        .collect();
    covers.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
    assert_eq!(covers.len(), 2, "both rows paint the 179x250 cover");
    let mut frames: Vec<egui::Rect> = rects
        .iter()
        .filter(|r| {
            r.min.x >= 0.0
                && r.max.x <= 585.0
                && r.width() > 300.0
                && r.height() > 100.0
                && r.height() < 500.0
        })
        .cloned()
        .collect();
    frames.sort_by(|a, b| a.min.y.total_cmp(&b.min.y));
    assert_eq!(frames.len(), 2, "both rows paint their frame");

    // Row 1 is the book row: an acquisition link, so its right section is the cover.
    let (book_cover, book_frame) = (covers[0], frames[0]);
    let pad = f32::from(xtesync::ui::ROW_PADDING);
    assert!(
        book_cover.min.y - book_frame.min.y >= pad - 0.01,
        "the cover starts at the row's inner top: frame y={}, cover y={}",
        book_frame.min.y,
        book_cover.min.y
    );
    assert!(
        book_frame.max.y - book_cover.max.y <= pad + 0.01,
        "the row ends at the padding below the cover, no strip: frame y={}, cover y={}",
        book_frame.max.y,
        book_cover.max.y
    );
    // The short text sits inside that row.
    let summary = texts
        .iter()
        .find(|(_, t)| t.contains("cowboy"))
        .expect("the summary is painted");
    assert!(
        summary.0.max.y <= book_frame.max.y - pad + 0.01,
        "the text stays inside the row: text y={}, frame y={}",
        summary.0.max.y,
        book_frame.max.y
    );

    // Row 2 is the feed row: cover, then the Open button, nothing below the button.
    let (feed_cover, feed_frame) = (covers[1], frames[1]);
    let button = rects
        .iter()
        .filter(|r| {
            r.width() > 30.0
                && r.width() < 70.0
                && r.height() > 25.0
                && r.height() < 40.0
                && r.min.y > feed_cover.max.y
        })
        .max_by(|a, b| a.min.y.total_cmp(&b.min.y))
        .expect("the Open button frame below the cover");
    assert!(
        feed_frame.max.y - button.max.y <= pad + 0.01,
        "the row ends at the padding below the Open button, no strip: frame y={}, button y={}",
        feed_frame.max.y,
        button.max.y
    );
}

#[test]
fn container_row_shows_open_at_the_right_border() {
    use egui::epaint::Shape;

    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Authors".to_string(),
        url: "http://opds.local/authors".to_string(),
        books: vec![author_entry("Andy Weir")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });

    let ctx = egui::Context::default();
    let mut rects: Vec<egui::Rect> = Vec::new();
    let mut texts: Vec<(egui::Rect, String)> = Vec::new();
    for i in 0..2 {
        let input = if i == 0 {
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1150.0, 1080.0),
                )),
                ..Default::default()
            }
        } else {
            RawInput::default()
        };
        let out = ctx.run(input, |ctx| app.render(ctx));
        rects.clear();
        texts.clear();
        for c in &out.shapes {
            match &c.shape {
                Shape::Rect(r) => rects.push(r.rect),
                Shape::Text(t) => texts.push((
                    t.galley.rect.translate(t.pos.to_vec2()),
                    t.galley.text().to_string(),
                )),
                _ => {}
            }
        }
    }

    let row = rects
        .iter()
        .filter(|r| r.min.x >= 0.0 && r.max.x <= 585.0 && r.width() > 300.0 && r.height() < 500.0)
        .max_by(|a, b| a.width().total_cmp(&b.width()))
        .expect("the container row frame");
    // A container row has no cover, so the Open button is the only thing in the right
    // section, and it must sit at the row's right border.
    let open = texts
        .iter()
        .find(|(_, t)| t == "Open")
        .expect("Open button on the container row");
    let frame = rects
        .iter()
        .find(|r| {
            r.width() > 30.0
                && r.width() < 70.0
                && r.height() > 25.0
                && r.height() < 40.0
                && r.min.x > row.min.x + 200.0
        })
        .expect("the Open button frame in the right section");
    assert!(
        frame.max.x >= row.max.x - 8.0,
        "the button frame hugs the row's right border, frame right {:?} vs row right {:?}",
        frame.max.x,
        row.max.x
    );
    assert!(
        open.0.center().x > row.min.x + 200.0,
        "the button is in the right section, not under the text"
    );
    assert!(
        !texts
            .iter()
            .any(|(r, t)| t == "Download" && r.max.x <= 585.0),
        "no book row paints a download button: {texts:?}"
    );
    // The row stays short: no phantom cover slot.
    assert!(
        row.height() < 100.0,
        "cover-less rows are text height, got {}",
        row.height()
    );
}

#[test]
fn hovering_a_book_row_tints_its_background() {
    use armas::theme::Theme;
    use egui::epaint::Shape;

    // The tint the pane computes: `row_fill` for a hovered, unselected row.
    let expected = xtesync::ui::selection::row_fill(&Theme::dark(), false, true);

    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "Fantasy".to_string(),
        url: "http://opds.local/shelf/3".to_string(),
        books: vec![
            book("The Hobbit", "J. R. R. Tolkien"),
            book("The Lord of the Rings", "J. R. R. Tolkien"),
        ],
        next: None,
        prev: None,
        per_page: None,
        total: None,
    });
    let ctx = egui::Context::default();
    let fills = |out: &egui::FullOutput| {
        out.shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Rect(r)
                    if r.rect.width() > 300.0
                        && r.rect.height() > 40.0
                        && r.rect.height() < 100.0
                        && r.rect.min.x >= 0.0
                        && r.rect.max.x <= 585.0 =>
                {
                    Some((r.rect, r.fill))
                }
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    // Two frames: the first lays the rows out and registers their bands, the second
    // paints the bands it just measured.
    let out1 = render(&ctx, &mut app, 2);

    let rows: Vec<egui::Rect> = fills(&out1).iter().map(|(r, _)| *r).collect();
    assert_eq!(rows.len(), 2, "both book rows paint their frame");
    let row0 = *rows.iter().min_by_key(|r| r.min.y as i32).unwrap();

    let mut hover = RawInput::default();
    hover.events.push(egui::Event::PointerMoved(row0.center()));
    let _ = ctx.run(hover, |ctx| app.render(ctx));
    // The row reports itself hovered in the frame after the pointer move, and the tint
    // is painted from the frame after that, so two idle frames follow the move.
    let _ = ctx.run(RawInput::default(), |ctx| app.render(ctx));
    let out3 = ctx.run(RawInput::default(), |ctx| app.render(ctx));
    let after = fills(&out3);
    let tinted: Vec<(egui::Rect, egui::Color32)> = after
        .iter()
        .filter(|(_, f)| *f == expected)
        .cloned()
        .collect();
    assert_eq!(
        tinted.len(),
        1,
        "exactly one row paints the hover shade, fills: {after:?}"
    );
    assert!(
        (tinted[0].0.min.y - row0.min.y).abs() < 1.0,
        "the tint is on the hovered row, got {:?} vs hovered {:?} (rows: {rows:?})",
        tinted[0].0,
        row0
    );
    let clear = after
        .iter()
        .filter(|(r, f)| *f == egui::Color32::TRANSPARENT && (r.min.y - row0.min.y).abs() > 1.0)
        .count();
    assert_eq!(
        clear, 1,
        "the row under the pointer tints, the other stays clear"
    );
    // Paint order: the tint must be appended before the row's text, so the shade sits
    // behind the content, not over it.
    let band_idx = out3
        .shapes
        .iter()
        .position(|s| matches!(&s.shape, Shape::Rect(r) if r.fill == expected))
        .expect("the hover shade is painted");
    let text_idx = out3
        .shapes
        .iter()
        .position(
            |s| matches!(&s.shape, Shape::Text(t) if t.galley.job.text.contains("The Hobbit")),
        )
        .expect("the hovered row's title is painted");
    assert!(
        band_idx < text_idx,
        "the hover shade paints over the row's text: band shape #{band_idx}, title shape #{text_idx}"
    );
}

#[test]
fn clicking_a_book_row_ticks_it_and_the_open_button_does_not() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    // A container row: the Open button opens its sub-feed, and the rest of the row is
    // the selection toggle.
    let mut entry = book("Dune", "Frank Herbert");
    entry.links = vec![Link {
        rel: "subsection".to_string(),
        href: "http://opds.local/shelf/2".to_string(),
        mime: "application/atom+xml;profile=opds-catalog;kind=acquisition".to_string(),
        title: String::new(),
        templated: false,
    }];
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![entry],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);

    // The row's own area is the toggle: one press ticks it.
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "Dune - Frank Herbert").expect("title painted"),
    );
    assert_eq!(
        app.selected_books,
        vec![0],
        "the row's text area toggles its selection"
    );

    // The Open button keeps its own click: the feed opens and the tick stays.
    let out = render(&ctx, &mut app, 2);
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "Open").expect("Open painted"),
    );
    match recv_cmd(&mut rx) {
        Cmd::OpenFeed { url, title } => {
            assert_eq!(url, "http://opds.local/shelf/2");
            assert_eq!(title, "Dune");
        }
        other => panic!("expected OpenFeed, got {other:?}"),
    }
    assert_eq!(
        app.selected_books,
        vec![0],
        "the Open press inside the row is not a toggle"
    );

    // The same press on the row clears the tick.
    let out = render(&ctx, &mut app, 2);
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "Dune - Frank Herbert").expect("title painted"),
    );
    assert!(
        app.selected_books.is_empty(),
        "the row toggles off on the second press"
    );
}

#[test]
fn a_full_page_of_books_requests_every_cover_url() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);

    // A 50-book page, every row advertising a thumbnail, none of them cached.
    let books: Vec<Entry> = (0..50)
        .map(|i| book_with_cover(&format!("Book {i}"), "Author"))
        .collect();
    app.apply_event(Ev::Feed {
        title: "All books".to_string(),
        url: "http://opds.local/catalog?page=1&size=50".to_string(),
        books,
        next: None,
        prev: None,
        total: Some(50),
        per_page: Some(50),
    });

    // The feed burst is one announcement plus one fetch per cover. A bounded command
    // queue dropped the tail of the burst, and the dropped rows never got a cover:
    // every advertised URL must reach the worker, in feed order.
    let mut fetched: Vec<String> = Vec::new();
    while let Ok(cmd) = rx.try_recv() {
        if let Cmd::FetchCover { url } = cmd {
            fetched.push(url);
        }
    }
    let wanted: Vec<String> = app.books.iter().filter_map(|e| e.cover_url()).collect();
    assert_eq!(wanted.len(), 50, "the feed advertises a cover per book");
    assert_eq!(
        fetched,
        wanted,
        "{} cover fetches of the page never reached the worker",
        wanted.len() - fetched.len()
    );
}

#[test]
fn staging_rows_mark_only_non_books() {
    let mut app = app();
    app.apply_event(Ev::Staged {
        files: vec![
            StagedFile {
                name: "Notes.txt".to_string(),
                size: 12_288,
            },
            StagedFile {
                name: "Story.fb2".to_string(),
                size: 50_000,
            },
        ],
        msg: String::new(),
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let text = painted_text(&out);
    assert!(text.contains("Notes.txt (12 KiB)"), "txt row: {text}");
    assert!(text.contains("Story.fb2 (48 KiB)"), "fb2 row: {text}");

    // The warning is a second galley on the txt row only, in the pane's secondary
    // colour: the Convert queue drops that file, the fb2 row gets no warning.
    let rows = text_rects_out(&out);
    let warn: Vec<(egui::Rect, String, usize)> = rows
        .iter()
        .filter(|(_, t, _)| t == " — unsupported")
        .cloned()
        .collect();
    assert_eq!(warn.len(), 1, "one warning row: {warn:?}");
    let label = rows
        .iter()
        .find(|(_, t, _)| t == "Notes.txt (12 KiB)")
        .expect("the txt row label is painted");
    assert!(
        (warn[0].0.center().y - label.0.center().y).abs() < 1.0,
        "the warning sits on the txt row: {:?} vs {:?}",
        warn[0].0,
        label.0
    );
    assert_eq!(
        text_color(&out, " — unsupported"),
        Some(armas::theme::Theme::dark().muted_foreground()),
        "the warning paints in the secondary colour"
    );
    // The unsupported row's name renders in the muted colour; the supported one
    // keeps the foreground colour.
    let theme = armas::theme::Theme::dark();
    assert_eq!(
        text_color(&out, "Notes.txt (12 KiB)"),
        Some(theme.muted_foreground()),
        "the unsupported row's name paints in the muted colour"
    );
    assert_eq!(
        text_color(&out, "Story.fb2 (48 KiB)"),
        Some(theme.foreground()),
        "the supported row's name keeps the foreground colour"
    );
}

#[test]
fn a_row_shrinks_back_to_its_content_when_the_feed_changes() {
    use egui::epaint::Shape;

    let long = {
        let mut s = String::new();
        for i in 0..12 {
            s.push_str("<p>Abzac paragraph ");
            s.push_str(&i.to_string());
            s.push_str(" with a fair amount of words so it wraps over several lines. </p>\n");
        }
        s
    };
    let short = "<p>Case is a cowboy.</p>";
    let tall = book_html("Dune", "Frank Herbert", &long);
    let compact = book_html("Neuromancer", "William Gibson", short);

    // The row frames the last frame paints, top to bottom: the selection frame each row
    // draws around its own band.
    let row_heights = |out: &egui::FullOutput| -> Vec<f32> {
        let mut v: Vec<(f32, f32)> = out
            .shapes
            .iter()
            .filter_map(|c| match &c.shape {
                Shape::Rect(r)
                    if r.rect.min.x >= 0.0
                        && r.rect.max.x <= 585.0
                        && r.rect.width() > 300.0
                        && r.rect.height() > 40.0
                        && r.rect.height() < 500.0 =>
                {
                    Some((r.rect.min.y, r.rect.height()))
                }
                _ => None,
            })
            .collect();
        v.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap());
        v.into_iter().map(|(_, h)| h).collect()
    };

    // Control: the same two books in a fresh app, settled, short row first.
    let mut control = app();
    control.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![compact.clone(), tall.clone()],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let control_ctx = egui::Context::default();
    let control_h = row_heights(&render(&control_ctx, &mut control, 3));
    assert_eq!(control_h.len(), 2, "both rows paint their frame");
    assert!(
        control_h[0] < control_h[1],
        "the short row is the lower one"
    );

    // Paging: page 1 has the long annotation at index 0, page 2 swaps the two rows.
    let mut app = app();
    let ctx = egui::Context::default();
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![tall.clone(), compact.clone()],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let page1 = row_heights(&render(&ctx, &mut app, 3));
    assert_eq!(page1.len(), 2);
    assert!(
        (page1[0] - control_h[1]).abs() < 0.5 && (page1[1] - control_h[0]).abs() < 0.5,
        "page 1 lays the tall row above the short one: {page1:?} vs {control_h:?}"
    );
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![compact, tall],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    let page2 = row_heights(&render(&ctx, &mut app, 3));
    for (i, h) in page2.iter().enumerate() {
        assert!(
            (h - control_h[i]).abs() < 0.5,
            "row {i} on page 2 is as tall as the same book in a fresh app: page2 {page2:?} vs control {control_h:?}"
        );
    }
}

/// The server dropdown: its trigger sits left of `Root`, the menu lists the servers in
/// config order with the active one marked, and a pick sends `Cmd::SelectServer` and
/// reloads the root.
#[test]
fn server_dropdown_shows_names_in_config_order_and_picks_one() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.cfg.servers = vec![
        ServerConfig {
            name: "Alpha".to_string(),
            base_url: "http://opds.local/alpha".to_string(),
            username: String::new(),
            password: String::new(),
        },
        ServerConfig {
            name: "Bravo".to_string(),
            base_url: "http://opds.local/bravo".to_string(),
            username: String::new(),
            password: String::new(),
        },
    ];
    let ctx = egui::Context::default();
    // The root dropdown is populated with Alpha's absolute links; switching
    // servers must drop them so a click can't open the old host.
    app.nav = vec![Nav {
        title: "Cat".to_string(),
        href: "http://opds.local/alpha/cat".to_string(),
    }];
    app.shelves = vec![Shelf {
        title: "Shelf".to_string(),
        href: "http://opds.local/alpha/shelf".to_string(),
    }];
    let out = render(&ctx, &mut app, 2);
    let trigger = text_center(&out, "Alpha").expect("active server name painted on trigger");
    let root = text_center(&out, "Root").expect("Root trigger painted");
    assert!(
        trigger.x < root.x,
        "the server picker sits left of Root: trigger {trigger:?}, Root {root:?}"
    );

    click(&ctx, &mut app, trigger);
    let out = render(&ctx, &mut app, 2);
    let rows = text_rects_out(&out);
    let alpha = rows
        .iter()
        .find(|(_, t, _)| t == "✓ Alpha")
        .expect("active row marked with a check");
    let bravo = rows
        .iter()
        .find(|(_, t, _)| t == "Bravo")
        .expect("second server row painted");
    assert!(
        alpha.0.min.y < bravo.0.min.y,
        "menu rows follow config order: Alpha {alpha:?}, Bravo {bravo:?}"
    );

    click(
        &ctx,
        &mut app,
        text_center_lowest(&out, "Bravo").expect("Bravo row painted"),
    );
    assert_eq!(app.active_server, 1, "the pick updates the active server");
    assert!(
        app.nav.is_empty() && app.shelves.is_empty(),
        "the switch drops the old server's root links"
    );
    assert_eq!(recv_cmd(&mut rx), Cmd::SelectServer(1));
    assert_eq!(recv_cmd(&mut rx), Cmd::LoadRoot);
}
