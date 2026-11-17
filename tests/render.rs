//! Headless egui render tests: the three panes show the books list with its root
//! dropdown, the staging pane, and the device pane, driven by real event state.

use egui::{RawInput, Vec2};
use tokio::sync::mpsc;

use xtesync::app::{App, Cmd, Ev, StagedFile};
use xtesync::config::Config;
use xtesync::device::{DeviceStatus, FileEntry};
use xtesync::opds::{Entry, Link, Nav, Shelf};

/// `$XTESYNC_CONFIG` is process-global; the tests whose Save button writes the config file take
/// this lock so each writes to its own temp file.
static CFG_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

fn book(title: &str, author: &str) -> Entry {
    Entry {
        id: format!("urn:book:{title}"),
        title: title.to_string(),
        author: author.to_string(),
        updated: "2024-01-01T00:00:00Z".to_string(),
        summary: format!("{title} summary"),
        links: vec![Link {
            rel: "http://opds-spec.org/acquisition".to_string(),
            href: format!("http://opds.local/books/{title}.epub"),
            mime: "application/epub+zip".to_string(),
            title: String::new(),
        }],
        num_entries: None,
    }
}

fn book_html(title: &str, author: &str, html: &str) -> Entry {
    let mut e = book(title, author);
    e.summary = html.to_string();
    e
}

/// A book row that advertises an `image/thumbnail` cover link.
fn book_with_cover(title: &str, author: &str) -> Entry {
    let mut e = book(title, author);
    e.links.push(Link {
        rel: "http://opds-spec.org/image/thumbnail".to_string(),
        href: format!("http://opds.local/covers/{title}.jpg"),
        mime: "image/jpeg".to_string(),
        title: String::new(),
    });
    e
}

fn status() -> DeviceStatus {
    DeviceStatus {
        version: "2.0.0".to_string(),
        firmware_family: "crosspoint".to_string(),
        plugin_api: 1,
        plugin_capabilities: "catalog.lists".to_string(),
        ip: "127.0.0.1".to_string(),
        mode: "STA".to_string(),
        rssi: -50,
        free_heap: 123456,
        uptime: 3600,
        device: "X4".to_string(),
    }
}

fn app() -> App {
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_tx, rx) = mpsc::channel(8);
    App::new(tx, rx, Config::default())
}

/// Renders frames headlessly and returns every text string egui laid out.
/// Areas (including modals) get a sizing pass on their first frame, so `frames` >= 2 is
/// what the running app actually paints.
fn rendered_text_frames(app: &mut App, frames: usize) -> String {
    let ctx = egui::Context::default();
    let mut out = None;
    for i in 0..frames {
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
        out = Some(ctx.run(input, |ctx| app.render(ctx)));
    }
    let mut s = String::new();
    for clipped in &out.expect("frames rendered").shapes {
        if let egui::epaint::Shape::Text(text) = &clipped.shape {
            s.push_str(text.galley.text());
            s.push('\n');
        }
    }
    s
}

fn rendered_text(app: &mut App) -> String {
    rendered_text_frames(app, 1)
}

/// Every painted text shape with its rect, for layout assertions.
fn text_rects(app: &mut App, frames: usize) -> Vec<(egui::Rect, String, usize)> {
    let ctx = egui::Context::default();
    let mut out = None;
    for i in 0..frames {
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
        out = Some(ctx.run(input, |ctx| app.render(ctx)));
    }
    let mut v = Vec::new();
    for c in &out.expect("frames rendered").shapes {
        if let egui::epaint::Shape::Text(t) = &c.shape {
            v.push((
                t.galley.rect,
                t.galley.text().to_string(),
                t.galley.rows.len(),
            ));
        }
    }
    v
}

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
    assert!(text.contains("Books"), "device folder missing:\n{text}");
    assert!(text.contains("Dune.epub"), "device file missing:\n{text}");
    assert!(text.contains("Search books"), "search box missing:\n{text}");
    for needle in [
        ">>",
        "Convert",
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
fn settings_modal_shows_every_config_field() {
    let mut app = app();
    app.settings_open = true;
    let text = rendered_text_frames(&mut app, 2);
    for needle in [
        "Settings",
        "base_url",
        "username",
        "password",
        "manual_host",
        "upload_dir",
        "staging_dir",
        "Book cover thumbnail height (px, 30-1000)",
        "cover_size",
        "250",
        "dark",
        "light",
        "Save",
        "Cancel",
    ] {
        assert!(text.contains(needle), "modal missing {needle}:\n{text}");
    }
}

#[test]
fn feed_events_replace_books_and_clear_selection() {
    let mut app = app();
    app.apply_event(Ev::Feed {
        title: "A".to_string(),
        url: "http://opds/a".to_string(),
        books: vec![book("A", "a"), book("B", "b")],
        next: Some("http://opds/a?start=2".to_string()),
        prev: None,
        total: Some(3),
        per_page: Some(2),
    });
    assert_eq!(app.page, 1, "a fresh feed resets the page");
    assert_eq!(
        app.next_page.as_deref(),
        Some("http://opds/a?start=2"),
        "the paging link must reach the UI"
    );
    app.selected_books = vec![1];
    app.apply_event(Ev::Feed {
        title: "Search: c".to_string(),
        url: "http://opds/c".to_string(),
        books: vec![book("C", "c")],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    assert_eq!(app.books.len(), 1);
    assert_eq!(app.feed_title, "Search: c");
    assert_eq!(
        app.selected_books,
        Vec::<usize>::new(),
        "selection must not survive a new feed"
    );
    assert!(!app.busy, "a feed event ends the busy state");
}

#[test]
fn device_events_cache_listings_and_queue_the_root_fetch() {
    let mut app = app();
    app.apply_event(Ev::DeviceFiles {
        path: "/Books".to_string(),
        files: vec![FileEntry {
            name: "x.epub".to_string(),
            size: 1,
            is_directory: false,
            is_epub: true,
        }],
    });
    assert_eq!(
        app.device_tree.get("/Books").map(|f| f.len()),
        Some(1),
        "the listing is cached under its folder"
    );
    assert_eq!(app.status_line, "1 items in /Books");
    app.apply_event(Ev::DeviceStatus(status()));
    assert_eq!(app.device_status.as_ref().expect("status").device, "X4");
    assert!(app.busy, "a status event queues the root listing");
    assert_eq!(app.status_line, "listing /");
}

#[test]
fn sending_a_command_marks_the_ui_busy_and_names_the_action() {
    let mut app = app();
    app.send(Cmd::DeviceList("/Books".to_string()));
    assert!(app.busy);
    assert_eq!(app.status_line, "listing /Books");
}

#[test]
fn an_error_event_shows_the_message_in_the_status_line() {
    let mut app = app();
    app.apply_event(Ev::Error("upload of dune.epub failed: 400".to_string()));
    assert!(app.status_line.contains("400"), "{}", app.status_line);
    assert!(!app.busy, "an error ends the busy state");
}

/// The painted centre of the first text shape equal to `needle`. `TextShape::pos` is where
/// egui draws the galley; `galley.rect` starts at the origin, so the centre is pos + size/2.
fn text_center(out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
    out.shapes.iter().find_map(|clipped| {
        if let egui::epaint::Shape::Text(text) = &clipped.shape
            && text.galley.text() == needle
        {
            Some(text.pos + text.galley.rect.size() / 2.0)
        } else {
            None
        }
    })
}
/// The painted centre of the `needle` shape furthest right: both staging chevrons paint
/// as `>>`, so a test picks the upload chevron by its `x`.
fn text_center_rightmost(out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
    out.shapes
        .iter()
        .filter_map(|clipped| {
            if let egui::epaint::Shape::Text(text) = &clipped.shape
                && text.galley.text() == needle
            {
                Some(text.pos + text.galley.rect.size() / 2.0)
            } else {
                None
            }
        })
        .max_by(|a, b| a.x.total_cmp(&b.x))
}

/// The painted centre of the `needle` shape furthest down: the root menu opens below its
/// trigger, so a test picks the menu row over an identically titled crumb by its `y`.
fn text_center_lowest(out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
    out.shapes
        .iter()
        .filter_map(|clipped| {
            if let egui::epaint::Shape::Text(text) = &clipped.shape
                && text.galley.text() == needle
            {
                Some(text.pos + text.galley.rect.size() / 2.0)
            } else {
                None
            }
        })
        .max_by(|a, b| a.y.total_cmp(&b.y))
}

/// The anchor (top-left) and size of a painted label.
fn text_pos(out: &egui::FullOutput, needle: &str) -> Option<(egui::Pos2, egui::Vec2)> {
    out.shapes.iter().find_map(|clipped| {
        if let egui::epaint::Shape::Text(text) = &clipped.shape
            && text.galley.text() == needle
        {
            Some((text.pos, text.galley.rect.size()))
        } else {
            None
        }
    })
}

/// Renders the app for `frames` frames and returns the last frame's shapes.
fn render(ctx: &egui::Context, app: &mut App, frames: usize) -> egui::FullOutput {
    let mut out = None;
    for i in 0..frames {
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
        out = Some(ctx.run(input, |ctx| app.render(ctx)));
    }
    out.expect("frames rendered")
}

/// Every painted text, joined, from an already-rendered frame.
fn painted_text(out: &egui::FullOutput) -> String {
    out.shapes
        .iter()
        .filter_map(|c| {
            if let egui::epaint::Shape::Text(t) = &c.shape {
                Some(t.galley.text().to_string())
            } else {
                None
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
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

/// One primary-button press+release at `pos`.
fn click(ctx: &egui::Context, app: &mut App, pos: egui::Pos2) {
    let mut events = RawInput::default();
    events.events.push(egui::Event::PointerMoved(pos));
    events.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    });
    events.events.push(egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    let _ = ctx.run(events, |ctx| app.render(ctx));
}

#[test]
fn clicking_save_applies_config_and_closes_the_modal() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", tmp.path().join("config.toml")) };
    drain_startup(&mut rx);
    app.settings_open = true;
    app.settings_draft.opds.username = "saveduser".to_string();

    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("Save button painted"),
    );

    assert!(!app.settings_open, "Save closes the modal");
    assert_eq!(
        app.cfg.opds.username, "saveduser",
        "draft became the applied config"
    );
    assert_eq!(
        rx.try_recv().expect("apply"),
        Cmd::ApplyConfig(app.cfg.clone())
    );
    assert_eq!(rx.try_recv().expect("reload"), Cmd::LoadRoot);
    assert_eq!(rx.try_recv().expect("reprobe"), Cmd::RefreshDevice);
}

#[test]
fn saving_a_cover_size_clamps_it_and_drops_cached_covers() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", tmp.path().join("config.toml")) };
    drain_startup(&mut rx);
    app.covers.insert(
        "http://opds.local/covers/1.jpg",
        xtesync::covers::thumbnail(
            &xtesync::mock::cover_bytes(250, 350, 1),
            app.cfg.cover_size(),
        )
        .expect("cover"),
    );
    assert_eq!(app.covers.len(), 1, "a cover is cached before the change");
    app.settings_open = true;
    app.cover_size_text = "4000".to_string();

    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("Save button painted"),
    );

    assert_eq!(
        app.cfg.gui.cover_size, 1000,
        "4000 clamps to the configured maximum"
    );
    assert_eq!(
        app.cover_size_text, "1000",
        "the field shows the clamped value"
    );
    assert_eq!(
        app.covers.len(),
        0,
        "cached covers are dropped so rows refetch at the new height"
    );
    // Save applies the draft; the config file is untouched until the app exits.
    let path = tmp.path().join("config.toml");
    assert!(!path.exists(), "Save wrote the config file mid-session");
    let cfg_at_save = app.cfg.clone();
    app.save_on_exit();
    let saved = std::fs::read_to_string(&path).expect("config file written at exit");
    assert!(saved.contains("cover_size = 1000"), "{saved}");
    assert_eq!(rx.try_recv().expect("apply"), Cmd::ApplyConfig(cfg_at_save));
}

#[test]
fn clicking_a_field_inside_the_modal_keeps_it_open() {
    let mut app = app();
    app.settings_open = true;
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "base_url").expect("base_url field painted"),
    );
    assert!(
        app.settings_open,
        "a click inside the modal is not a backdrop click"
    );
    click(&ctx, &mut app, egui::pos2(5.0, 700.0));
    assert!(!app.settings_open, "a click outside the modal closes it");
}

#[test]
fn settings_button_opens_the_modal_and_it_stays_open() {
    let mut app = app();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 1);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Settings").expect("Settings button painted"),
    );
    render(&ctx, &mut app, 2);
    assert!(
        app.settings_open,
        "the opening click must not close the modal"
    );
    render(&ctx, &mut app, 1);
    click(&ctx, &mut app, egui::pos2(5.0, 700.0));
    assert!(!app.settings_open, "a click outside the modal closes it");
}

#[test]
fn exiting_writes_the_config_even_without_a_worker() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let path = tmp.path().join("config.toml");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", &path) };
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.opds.base_url = "http://cfg.local/opds".to_string();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("Save button painted"),
    );
    assert!(!path.exists(), "Save wrote the config file mid-session");

    // The exit hook writes on the UI thread, so closing the app right after Save
    // keeps the write; no worker has to drain the command queue.
    app.save_on_exit();
    let written = std::fs::read_to_string(&path).expect("exit wrote the config file");
    assert!(
        written.contains("http://cfg.local/opds"),
        "draft not on disk:\n{written}"
    );
}

/// The next command the UI sends, skipping cover announcements: the worker answers
/// those with no event, so the command contract asserts the rest.
fn recv_cmd(rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Cmd {
    loop {
        let cmd = rx.try_recv().expect("command");
        if !matches!(cmd, Cmd::CoversWanted(_)) {
            return cmd;
        }
    }
}

/// Consumes App::new's startup commands: LoadRoot, RefreshDevice, RescanStaging.
fn drain_startup(rx: &mut mpsc::UnboundedReceiver<Cmd>) {
    assert_eq!(rx.try_recv().expect("startup 1"), Cmd::LoadRoot);
    assert_eq!(rx.try_recv().expect("startup 2"), Cmd::RefreshDevice);
    assert_eq!(rx.try_recv().expect("startup 3"), Cmd::RescanStaging);
}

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

fn author_entry(name: &str) -> Entry {
    Entry {
        id: format!("urn:author:{name}"),
        title: name.to_string(),
        author: String::new(),
        updated: "2024-01-01T00:00:00Z".to_string(),
        summary: format!("{name} bibliography"),
        links: vec![Link {
            rel: "subsection".to_string(),
            href: format!("http://opds.local/catalog?author={name}"),
            mime: "application/atom+xml;profile=opds-catalog;kind=acquisition".to_string(),
            title: String::new(),
        }],
        num_entries: None,
    }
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
fn staging_upload_button_sends_every_ticked_staged_file() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.apply_event(Ev::Feed {
        title: "Sci-Fi".to_string(),
        url: "http://opds.local/shelf/1".to_string(),
        books: vec![
            book("Dune", "Frank Herbert"),
            book("Neuromancer", "William Gibson"),
            book("Foundation", "Isaac Asimov"),
        ],
        next: Some("http://opds.local/authors?page=2&size=50".to_string()),
        prev: None,
        total: Some(6200),
        per_page: Some(50),
    });
    app.apply_event(Ev::Staged {
        files: vec![
            StagedFile {
                name: "Dune.epub".to_string(),
                size: 100_000,
            },
            StagedFile {
                name: "Neuromancer.epub".to_string(),
                size: 200_000,
            },
            StagedFile {
                name: "Foundation.epub".to_string(),
                size: 300_000,
            },
        ],
        msg: String::new(),
    });
    app.selected_staged = vec![0, 2];
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    // Both staging chevrons paint as `>>`; the rightmost one uploads staged files.
    let rightmost = text_center_rightmost(&out, ">>").expect("right chevron painted");
    click(&ctx, &mut app, rightmost);
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::UploadStaged(vec![0, 2], "/Books".to_string())
    );
}

/// Seeds the device tree with the root listing containing the `Books` folder.
fn device_root(app: &mut App) {
    app.apply_event(Ev::DeviceFiles {
        path: "/".to_string(),
        files: vec![FileEntry {
            name: "Books".to_string(),
            size: 0,
            is_directory: true,
            is_epub: false,
        }],
    });
}

fn dev_dir(name: &str) -> FileEntry {
    FileEntry {
        name: name.to_string(),
        size: 0,
        is_directory: true,
        is_epub: false,
    }
}

fn dev_file(name: &str) -> FileEntry {
    FileEntry {
        name: name.to_string(),
        size: 1,
        is_directory: false,
        is_epub: true,
    }
}

#[test]
fn clicking_a_folder_row_sets_the_upload_destination() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    device_root(&mut app);
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Books").expect("folder row painted"),
    );
    assert_eq!(
        app.device_path, "/Books",
        "the clicked folder becomes the upload destination"
    );
}

#[test]
fn clicking_the_root_row_uploads_to_the_device_root() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    device_root(&mut app);
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "/").expect("root row painted"),
    );
    assert_eq!(
        app.device_path, "/",
        "the root row is a selectable upload destination"
    );
    assert_eq!(app.selected_file, None, "the root row is not a file");
}

#[test]
fn clicking_a_file_row_uploads_next_to_it() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    device_root(&mut app);
    app.apply_event(Ev::DeviceFiles {
        path: "/Books".to_string(),
        files: vec![FileEntry {
            name: "Dune.epub".to_string(),
            size: 1111,
            is_directory: false,
            is_epub: true,
        }],
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let (pos, size) = text_pos(&out, "Books").expect("folder row painted");
    click(
        &ctx,
        &mut app,
        egui::Pos2::new(pos.x - 17.0, pos.y + size.y / 2.0),
    );
    let out = render(&ctx, &mut app, 3);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Dune.epub").expect("file row painted"),
    );
    assert_eq!(
        app.selected_file,
        Some("/Books/Dune.epub".to_string()),
        "the file becomes the download/delete target"
    );
    assert_eq!(
        app.device_path, "/Books",
        "the upload destination moves to the file's parent folder"
    );
}

#[test]
fn tree_trunks_center_under_their_parent_boxes() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    device_root(&mut app);
    app.apply_event(Ev::DeviceFiles {
        path: "/Books".to_string(),
        files: vec![FileEntry {
            name: "Series".to_string(),
            size: 0,
            is_directory: true,
            is_epub: false,
        }],
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let (books, bs) = text_pos(&out, "Books").expect("Books row painted");
    click(
        &ctx,
        &mut app,
        egui::Pos2::new(books.x - 17.0, books.y + bs.y / 2.0),
    );
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::DeviceList("/Books".to_string()),
        "the +/- box asks for the children before the trunks are painted"
    );
    let out = render(&ctx, &mut app, 3);
    let (root, rs) = text_pos(&out, "/").expect("root row painted");
    let (series, ss) = text_pos(&out, "Series").expect("nested folder row painted");

    // The tree lines are painted as tiny dots; collect their centres.
    let dots: Vec<egui::Pos2> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::epaint::Shape::Circle(c) if c.radius < 1.0 => Some(c.center),
            _ => None,
        })
        .collect();

    // Below the root row, every trunk dot sits on the root row's +/- box centre.
    let root_mid = root.y + rs.y / 2.0;
    let root_trunk = root.x - 11.0;
    let books_mid = books.y + bs.y / 2.0;
    let series_mid = series.y + ss.y / 2.0;
    // Vertical trunk dots only: the horizontal stub into a row sits exactly at that
    // row's mid-height, so dots at a row mid are excluded.
    let below_root: Vec<(f32, f32)> = dots
        .iter()
        .filter(|p| {
            p.y > root_mid
                && p.x < root.x
                && (p.y - root_mid).abs() > 1.0
                && (p.y - books_mid).abs() > 1.0
                && (p.y - series_mid).abs() > 1.0
        })
        .map(|p| (p.x, p.y))
        .collect();
    assert!(
        !below_root.is_empty(),
        "no dotted trunk running down from the root row"
    );
    assert!(
        below_root.iter().all(|(x, _)| (x - root_trunk).abs() < 0.6),
        "trunk dots at {below_root:?} are not centred under the root box at {root_trunk}"
    );

    // Series' own +/- box is centred on the trunk column that runs down from Books,
    // and its name sits 4px right of the box.
    let books_trunk = books.x - 11.0;
    assert!(
        dots.iter()
            .any(|p| (p.y - series_mid).abs() < 12.0 && (p.x - books_trunk).abs() < 0.6),
        "no dotted trunk reaching Series at x={books_trunk}"
    );
    let box_shape = out
        .shapes
        .iter()
        .find_map(|c| match &c.shape {
            egui::epaint::Shape::Rect(r) => {
                let rect = r.rect;
                if rect.width() >= 13.0
                    && rect.width() <= 15.0
                    && (rect.center().y - series_mid).abs() < 12.0
                {
                    Some(r)
                } else {
                    None
                }
            }
            _ => None,
        })
        .expect("Series row +/- box painted");
    let box_rect = box_shape.rect;
    // The box stroke must stand out from the panel it is painted on: the ardas
    // border colour is ~12/255 above the panel fill, which the X4 display cannot
    // resolve.
    let panel_fill: Vec<egui::Color32> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::epaint::Shape::Rect(r) => (r.rect.width() > 100.0
                && r.rect.height() > 300.0
                && r.rect.contains(box_rect.center()))
            .then_some(r.fill),
            _ => None,
        })
        .collect();
    let fill = *panel_fill
        .last()
        .expect("the pane panel painted under the box");
    let sum = |c: egui::Color32| -> i32 { c.to_array().iter().map(|v| *v as i32).sum() };
    let delta = (sum(box_shape.stroke.color) - sum(fill)).abs();
    assert!(
        delta > 150,
        "the +/- box stroke {:?} is only {delta}/765 off the panel fill {fill:?}: invisible",
        box_shape.stroke.color
    );
    // Every row's +/- box is centred 11px left of its name, so the box sits exactly on
    // the trunk column that runs down to its children; a child level is one indent
    // (18px) right of its parent's box centre.
    assert!(
        (box_rect.center().x - (series.x - 11.0)).abs() < 0.6,
        "the +/- box centre {} is not on its trunk column ({})",
        box_rect.center().x,
        series.x - 11.0
    );
    assert!(
        (box_rect.center().x - (books_trunk + 18.0)).abs() < 0.6,
        "the child trunk column {} is not one indent right of the parent box centre {}",
        box_rect.center().x,
        books_trunk
    );
    let gap = series.x - box_rect.right();
    assert!(
        (gap - 4.0).abs() < 0.6,
        "the +/- box and the folder name are {gap}px apart"
    );
    // The box is a square, and the + glyph is drawn inside it: a horizontal arm
    // across the box centre and a vertical arm down the centre.
    assert!(
        (box_rect.height() - box_rect.width()).abs() < 0.6,
        "the +/- box is not a square: {}x{}",
        box_rect.width(),
        box_rect.height()
    );
    let mut arms: Vec<[egui::Pos2; 2]> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::epaint::Shape::LineSegment { points, stroke } => (stroke.width > 0.0
                && points[0].x > box_rect.min.x - 0.5
                && points[1].x < box_rect.max.x + 0.5
                && points[0].y > box_rect.min.y - 0.5
                && points[1].y < box_rect.max.y + 0.5)
                .then(|| [points[0], points[1]]),
            _ => None,
        })
        .collect();
    arms.sort_by(|a, b| (b[1].y - b[0].y).total_cmp(&(a[1].y - a[0].y)));
    assert_eq!(
        arms.len(),
        2,
        "the collapsed + box paints a horizontal and a vertical arm inside the box"
    );
    let [vertical, horizontal] = [arms[0], arms[1]];
    assert!(
        (horizontal[0].y - box_rect.center().y).abs() < 0.6
            && (horizontal[1].y - box_rect.center().y).abs() < 0.6
            && horizontal[0].x < box_rect.center().x
            && horizontal[1].x > box_rect.center().x,
        "the horizontal arm is not across the box centre: {horizontal:?}"
    );
    assert!(
        (vertical[0].x - box_rect.center().x).abs() < 0.6
            && (vertical[1].x - box_rect.center().x).abs() < 0.6
            && vertical[0].y < box_rect.center().y
            && vertical[1].y > box_rect.center().y,
        "the vertical arm is not down the box centre: {vertical:?}"
    );
}

/// Moves the pointer to `from`, presses the panel separator, then moves to `to`
/// with the button held. The strip is grabbed from inside the panel (the central
/// panel's rect covers the exact boundary line).
fn press_separator(ctx: &egui::Context, app: &mut App, from: egui::Pos2, to: egui::Pos2) {
    let mut down = RawInput::default();
    down.events.push(egui::Event::PointerMoved(from));
    down.events.push(egui::Event::PointerButton {
        pos: from,
        button: egui::PointerButton::Primary,
        pressed: true,
        modifiers: Default::default(),
    });
    let _ = ctx.run(down, |ctx| app.render(ctx));
    let mut move_only = RawInput::default();
    move_only.events.push(egui::Event::PointerMoved(to));
    let _ = ctx.run(move_only, |ctx| app.render(ctx));
}

/// Releases the button at `at`, then renders one idle frame. egui reads the resize
/// response from the previous frame, so the panel width lands in this frame.
fn release_separator(ctx: &egui::Context, app: &mut App, at: egui::Pos2) {
    let mut up = RawInput::default();
    up.events.push(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: Default::default(),
    });
    let _ = ctx.run(up, |ctx| app.render(ctx));
    let _ = ctx.run(RawInput::default(), |ctx| app.render(ctx));
}

/// A full press-drag-release of the separator at `x`, moving `dx` pixels.
fn drag_separator(ctx: &egui::Context, app: &mut App, x: f32, dx: f32) {
    let from = egui::Pos2::new(x, 500.0);
    let to = egui::Pos2::new(x + dx, 500.0);
    press_separator(ctx, app, from, to);
    release_separator(ctx, app, to);
}

#[test]
fn dragging_the_separators_resizes_and_persists_the_panels() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", tmp.path().join("config.toml")) };

    let ctx = egui::Context::default();
    let _ = render(&ctx, &mut app, 2);
    assert_eq!(
        (app.staging_width, app.device_width),
        (265.0, 300.0),
        "the config widths drive the starting layout"
    );

    // egui sizes a side panel by the pointer's distance from the panel's far edge, so
    // each separator grab is just inside its panel and the width after a drag is the
    // pointer's final x measured from that edge. Staging sits between the book panel
    // and the device pane, so its separator is its left edge at 1150 - 300 - 265 =
    // 585. Pressing at 583 and dragging 122px left puts the pointer at 461, so the
    // panel grows to 850 - 461 = 389.
    drag_separator(&ctx, &mut app, 583.0, -122.0);
    assert_eq!(
        app.staging_width, 389.0,
        "the staging panel did not follow the drag"
    );

    // The device pane's separator is its left edge at 1150 - 300 = 850, so pressing
    // at 852 and dragging 62px left puts the pointer at 790: 1150 - 790 = 360. The
    // book panel absorbs the change, so staging keeps its width.
    drag_separator(&ctx, &mut app, 852.0, -62.0);
    assert_eq!(
        app.device_width, 360.0,
        "the device pane did not follow the drag"
    );
    assert_eq!(
        app.staging_width, 389.0,
        "the device drag changed the staging panel's width"
    );

    // Staging's own limits, at both ends. Staging now spans 401..790 (device 360), so
    // its separator is its left edge at x = 401. Pressing at 402 and dragging 400px
    // left asks for 790 - 2 = 788, past the 600 maximum, so the limit binds and the
    // panel stops at 600. Dragging one panel's separator moves only that panel.
    drag_separator(&ctx, &mut app, 402.0, -400.0);
    assert_eq!(
        app.staging_width, 600.0,
        "the staging panel ran past its maximum"
    );

    // A right drag of the same separator (now at 790 - 600 = 190) asks for
    // 790 - 592 = 198, under the 265 minimum, so the panel stops at that limit.
    // Pressing at 192, 2px inside the panel and clear of the book panel's edge,
    // keeps the book panel's width the only thing that changes.
    drag_separator(&ctx, &mut app, 192.0, 400.0);
    assert_eq!(
        app.staging_width, 265.0,
        "the staging panel shrank below its minimum"
    );
    assert_eq!(
        app.device_width, 360.0,
        "the staging shrink moved the device pane's edge"
    );

    // The config file is written nowhere while the app runs: startup, drags, and
    // releases left it absent.
    assert!(
        !tmp.path().join("config.toml").exists(),
        "dragging a separator wrote the config file"
    );

    // The exit hook, `App::save`, is the app's only write.
    app.save_on_exit();
    let saved = Config::load().expect("config file written at exit");
    assert_eq!(
        (saved.gui.staging_width, saved.gui.device_width),
        (265.0, 360.0),
        "the widths the app exits with are written to the config file"
    );

    // Nothing changed after that write, so exiting again writes nothing.
    std::fs::remove_file(tmp.path().join("config.toml")).expect("remove the written file");
    app.save_on_exit();
    assert!(
        !tmp.path().join("config.toml").exists(),
        "an unchanged config is rewritten at exit"
    );
}

#[test]
fn the_config_file_is_written_only_when_the_app_exits() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let path = tmp.path().join("config.toml");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", &path) };

    let ctx = egui::Context::default();
    let _ = render(&ctx, &mut app, 2);
    assert!(!path.exists(), "starting up must not write the config file");

    // The width tracks the pointer during the drag and lands on release; the file
    // stays untouched through both. Staging's separator is its left edge at 585, so
    // pressing at 583 and dragging to 461 asks for 850 - 461 = 389.
    press_separator(
        &ctx,
        &mut app,
        egui::Pos2::new(583.0, 500.0),
        egui::Pos2::new(461.0, 500.0),
    );
    release_separator(&ctx, &mut app, egui::Pos2::new(461.0, 500.0));
    assert!(
        (app.staging_width - 389.0).abs() < 1.0,
        "the staging panel did not follow the drag: {}",
        app.staging_width
    );
    assert!(
        !path.exists(),
        "the config file was written while the app was running"
    );

    // Closing the window is eframe's shutdown path, which calls `on_exit`.
    eframe::App::on_exit(&mut app, None);
    let saved = Config::load().expect("config file written at exit");
    assert!(
        (saved.gui.staging_width - 389.0).abs() < 1.0,
        "the released width was not written at exit: {}",
        saved.gui.staging_width
    );
}

#[test]
fn config_panel_widths_are_clamped_to_the_drag_limits() {
    let mut cfg = Config::default();
    cfg.gui.staging_width = 90.0;
    cfg.gui.device_width = 900.0;
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, cfg);
    let ctx = egui::Context::default();
    let _ = render(&ctx, &mut app, 2);
    assert_eq!(
        (app.staging_width, app.device_width),
        (265.0, 700.0),
        "out-of-range config widths are clamped to the separator limits at startup"
    );
}

#[test]
fn trunk_columns_survive_their_last_child_rows() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.apply_event(Ev::DeviceFiles {
        path: "/".to_string(),
        files: vec![dev_dir("Alpha"), dev_dir("Beta")],
    });
    app.apply_event(Ev::DeviceFiles {
        path: "/Alpha".to_string(),
        files: vec![dev_file("x.epub"), dev_file("y.epub")],
    });
    app.apply_event(Ev::DeviceFiles {
        path: "/Beta".to_string(),
        files: vec![dev_file("z.epub")],
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let (root, _rs) = text_pos(&out, "/").expect("root row painted");
    let (p, s) = text_pos(&out, "Alpha").expect("Alpha row painted");
    click(&ctx, &mut app, egui::Pos2::new(p.x - 11.0, p.y + s.y / 2.0));
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::DeviceList("/Alpha".to_string()),
        "Alpha's +/- box asks for its children"
    );
    // Alpha expanding shifts Beta's row down, so Beta's box is located in the frame
    // that shows the expanded tree.
    let out = render(&ctx, &mut app, 3);
    let (p, s) = text_pos(&out, "Beta").expect("Beta row painted");
    click(&ctx, &mut app, egui::Pos2::new(p.x - 11.0, p.y + s.y / 2.0));
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::DeviceList("/Beta".to_string()),
        "Beta's +/- box asks for its children"
    );
    let out = render(&ctx, &mut app, 3);

    let dots: Vec<egui::Pos2> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::epaint::Shape::Circle(c) if c.radius < 1.0 => Some(c.center),
            _ => None,
        })
        .collect();

    // The root's trunk runs through Alpha's subtree (Alpha is not the root's last
    // child), ends at Beta - the root's last immediate child - and draws nothing
    // below it.
    let root_trunk = root.x - 11.0;
    for name in ["Alpha", "x.epub", "y.epub"] {
        let (p, s) = text_pos(&out, name).expect("{name} row painted");
        let mid = p.y + s.y / 2.0;
        assert!(
            dots.iter()
                .any(|d| (d.x - root_trunk).abs() < 0.6 && (d.y - mid).abs() < 12.0),
            "the root trunk is missing in the {name} row band"
        );
    }
    let (beta, bs) = text_pos(&out, "Beta").expect("Beta row painted");
    let beta_mid = beta.y + bs.y / 2.0;
    let in_beta: Vec<f32> = dots
        .iter()
        .filter(|d| (d.x - root_trunk).abs() < 0.6 && (d.y - beta_mid).abs() < 12.0)
        .map(|d| d.y)
        .collect();
    assert!(
        !in_beta.is_empty(),
        "the root trunk is missing in the Beta row band"
    );
    assert!(
        in_beta.iter().all(|d| *d <= beta_mid + 1.0),
        "the root trunk runs past Beta: {in_beta:?}"
    );

    // Each expanded folder's trunk reaches its last child row, and the child rows
    // carry both columns: the root trunk and their own parent's.
    let alpha = text_pos(&out, "Alpha").expect("Alpha row painted");
    let alpha_trunk = alpha.0.x - 11.0;
    for name in ["x.epub", "y.epub"] {
        let (p, s) = text_pos(&out, name).expect("{name} row painted");
        let mid = p.y + s.y / 2.0;
        assert!(
            dots.iter()
                .any(|d| (d.x - alpha_trunk).abs() < 0.6 && (d.y - mid).abs() < 12.0),
            "the Alpha trunk is missing in the {name} row band"
        );
    }
    let beta = text_pos(&out, "Beta").expect("Beta row painted");
    let beta_trunk = beta.0.x - 11.0;
    let z = text_pos(&out, "z.epub").expect("z.epub row painted");
    let z_mid = z.0.y + z.1.y / 2.0;
    assert!(
        dots.iter()
            .any(|d| (d.x - beta_trunk).abs() < 0.6 && (d.y - z_mid).abs() < 12.0),
        "the Beta trunk is missing in the z.epub row band"
    );
    assert!(
        !dots
            .iter()
            .any(|d| (d.x - root_trunk).abs() < 0.6 && (d.y - z_mid).abs() < 12.0),
        "the root trunk is drawn below its last child in the z.epub row band"
    );
}

#[test]
fn trunk_stops_at_the_last_child_row() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.apply_event(Ev::DeviceFiles {
        path: "/".to_string(),
        files: vec![dev_dir("Alpha"), dev_dir("Beta")],
    });
    app.apply_event(Ev::DeviceFiles {
        path: "/Alpha".to_string(),
        files: vec![dev_file("x.epub"), dev_file("y.epub")],
    });
    app.apply_event(Ev::DeviceFiles {
        path: "/Beta".to_string(),
        files: vec![dev_file("p.epub"), dev_file("q.epub"), dev_file("z.epub")],
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let (root, _rs) = text_pos(&out, "/").expect("root row painted");
    let (p, s) = text_pos(&out, "Alpha").expect("Alpha row painted");
    click(&ctx, &mut app, egui::Pos2::new(p.x - 11.0, p.y + s.y / 2.0));
    assert_eq!(recv_cmd(&mut rx), Cmd::DeviceList("/Alpha".to_string()));
    // Alpha expanding shifts Beta's row down.
    let out = render(&ctx, &mut app, 3);
    let (p, s) = text_pos(&out, "Beta").expect("Beta row painted");
    click(&ctx, &mut app, egui::Pos2::new(p.x - 11.0, p.y + s.y / 2.0));
    assert_eq!(recv_cmd(&mut rx), Cmd::DeviceList("/Beta".to_string()));
    let out = render(&ctx, &mut app, 3);

    let dots: Vec<egui::Pos2> = out
        .shapes
        .iter()
        .filter_map(|c| match &c.shape {
            egui::epaint::Shape::Circle(c) if c.radius < 1.0 => Some(c.center),
            _ => None,
        })
        .collect();

    let root_trunk = root.x - 11.0;
    let alpha_trunk = text_pos(&out, "Alpha").expect("Alpha row painted").0.x - 11.0;

    // Alpha's trunk ends at its last child, y.epub.
    let (yl, ys) = text_pos(&out, "y.epub").expect("y.epub row painted");
    let y_mid = yl.y + ys.y / 2.0;
    let in_y: Vec<f32> = dots
        .iter()
        .filter(|d| (d.x - alpha_trunk).abs() < 0.6 && (d.y - y_mid).abs() < 12.0)
        .map(|d| d.y)
        .collect();
    assert!(
        !in_y.is_empty(),
        "Alpha's trunk is missing at its last child"
    );
    assert!(
        in_y.iter().all(|d| *d <= y_mid + 1.0),
        "Alpha's trunk runs past y.epub: {in_y:?}"
    );

    // The root trunk runs full through Alpha's subtree, ends at Beta - the root's
    // last immediate child - and draws nothing in Beta's children's bands.
    for name in ["Alpha", "x.epub", "y.epub"] {
        let (p, s) = text_pos(&out, name).expect("{name} row painted");
        let mid = p.y + s.y / 2.0;
        assert!(
            dots.iter().any(|d| {
                (d.x - root_trunk).abs() < 0.6 && d.y >= mid + 4.0 && d.y <= mid + 13.0
            }),
            "the root trunk stops early in the {name} row band"
        );
    }
    let (beta, bs) = text_pos(&out, "Beta").expect("Beta row painted");
    let beta_mid = beta.y + bs.y / 2.0;
    let in_beta: Vec<f32> = dots
        .iter()
        .filter(|d| (d.x - root_trunk).abs() < 0.6 && (d.y - beta_mid).abs() < 12.0)
        .map(|d| d.y)
        .collect();
    assert!(
        !in_beta.is_empty(),
        "the root trunk is missing in the Beta row band"
    );
    assert!(
        in_beta.iter().all(|d| *d <= beta_mid + 1.0),
        "the root trunk runs past Beta: {in_beta:?}"
    );
    for name in ["p.epub", "q.epub", "z.epub"] {
        let (p, s) = text_pos(&out, name).expect("{name} row painted");
        let mid = p.y + s.y / 2.0;
        assert!(
            !dots
                .iter()
                .any(|d| (d.x - root_trunk).abs() < 0.6 && (d.y - mid).abs() < 12.0),
            "the root trunk is drawn below its last child in the {name} row band"
        );
    }
    // Beta's own trunk reaches its last child, z.epub, and ends there.
    let beta_trunk = beta.x - 11.0;
    let (z, zs) = text_pos(&out, "z.epub").expect("z.epub row painted");
    let z_mid = z.y + zs.y / 2.0;
    let in_z: Vec<f32> = dots
        .iter()
        .filter(|d| (d.x - beta_trunk).abs() < 0.6 && (d.y - z_mid).abs() < 12.0)
        .map(|d| d.y)
        .collect();
    assert!(
        !in_z.is_empty(),
        "the Beta trunk is missing in the z.epub row band"
    );
    assert!(
        in_z.iter().all(|d| *d <= z_mid + 1.0),
        "the Beta trunk runs past z.epub: {in_z:?}"
    );
}

#[test]
fn expand_box_click_fetches_the_folder_children() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    device_root(&mut app);
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    let (pos, size) = text_pos(&out, "Books").expect("folder row painted");
    // The +/- box occupies the 18px prefix column left of the row label, so its
    // centre is 17px left of the label anchor, at row mid-height.
    let box_center = egui::Pos2::new(pos.x - 17.0, pos.y + size.y / 2.0);
    click(&ctx, &mut app, box_center);
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::DeviceList("/Books".to_string()),
        "the +/- box asks the worker for the folder's children"
    );
}

#[test]
fn new_folder_button_opens_the_name_prompt() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    device_root(&mut app);
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "New folder").expect("new folder button painted"),
    );
    assert!(app.new_folder_open, "the prompt opened");
    assert_eq!(
        app.new_folder_parent, "/Books",
        "the prompt targets the upload destination"
    );
    assert!(
        text_pos(&render(&ctx, &mut app, 3), "New folder in /Books").is_some(),
        "the prompt shows its parent and asks for a name"
    );
    assert!(rx.try_recv().is_err(), "opening the prompt sends nothing");
}

#[test]
fn create_sends_mkdir_for_the_typed_name() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.new_folder_parent = "/Books".to_string();
    app.new_folder_open = true;
    app.new_folder_name = "Series".to_string();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Create").expect("create button painted"),
    );
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::DeviceMkdir("/Books".to_string(), "Series".to_string()),
        "Create sends the mkdir for the typed name"
    );
    assert!(!app.new_folder_open, "the prompt closes on Create");
}

#[test]
fn blank_folder_name_never_reaches_the_device() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.new_folder_parent = "/Books".to_string();
    app.new_folder_open = true;
    app.new_folder_name = "   ".to_string();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Create").expect("create button painted"),
    );
    assert_eq!(app.status_line, "folder name is empty");
    assert!(rx.try_recv().is_err(), "a blank name is rejected locally");
}

#[test]
fn folder_name_with_a_slash_is_rejected_locally() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.new_folder_parent = "/Books".to_string();
    app.new_folder_open = true;
    app.new_folder_name = "a/b".to_string();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Create").expect("create button painted"),
    );
    assert_eq!(app.status_line, "folder name must not contain /");
    assert!(rx.try_recv().is_err(), "a nested name is rejected locally");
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

/// A book row with a cover: checkbox centered against the cover, enlarged title, the
/// middle section filling the gap, the whole description laid out, no download button.
#[test]
fn cover_row_places_box_centered_title_bigger_and_middle_span() {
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
    let mut boxes: Vec<egui::Rect> = Vec::new();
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
        boxes.clear();
        rects.clear();
        texts.clear();
        for c in &out.shapes {
            match &c.shape {
                Shape::Rect(r) => {
                    rects.push(r.rect);
                    if r.rect.size() == egui::Vec2::new(179.0, 250.0) {
                        covers.push(r.rect);
                    }
                    // 14x14 tick boxes in the book panel (x band 0..585); the device
                    // pane's tree paints its own 14x14 +/- boxes right of x=850, and the
                    // staging panel between them paints none.
                    if r.rect.size() == egui::Vec2::new(14.0, 14.0) && r.rect.max.x <= 585.0 {
                        boxes.push(r.rect);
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
    assert_eq!(boxes.len(), 2, "both rows paint the tick box");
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
        // The middle section grows to fill the gap between the box and the cover.
        let tick = boxes
            .iter()
            .find(|b| {
                b.max.x <= cover.min.x && b.center().y > cover.min.y && b.center().y < cover.max.y
            })
            .expect("the box centered against this cover");
        let span = cover.min.x - tick.max.x;
        assert!(
            span > row.width() - 179.0 - 44.0,
            "the middle section takes all the space between the box and the cover, span {span}"
        );
        // Book rows lost their per-row download button; the staging panel has it.
        assert!(
            !texts
                .iter()
                .any(|(r, t, _)| t == "Download" && r.max.x <= 585.0),
            "no book row paints a download button in the pane: {texts:?}"
        );
    }
    // The title renders bigger than body text.
    let title = texts
        .iter()
        .find(|(_, t, _)| t.starts_with("Dune - Frank Herbert"))
        .expect("title row");
    assert!(
        title.2 > 14.0,
        "the title font is enlarged, got {}",
        title.2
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

/// A row is exactly as tall as its own content: a cover row with a short summary
/// ends 4px below the cover (the frame's inner margin), and a feed row adds exactly
/// the Open button under the cover, so no empty strip is left at the bottom.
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
    });
    let mut feed_row = author_entry("Andy Weir");
    feed_row.links.push(Link {
        rel: "http://opds-spec.org/image/thumbnail".to_string(),
        href: "http://opds.local/covers/feed.jpg".to_string(),
        mime: "image/jpeg".to_string(),
        title: String::new(),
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
    assert!(
        book_cover.min.y - book_frame.min.y >= 4.0 - 0.01,
        "the cover starts at the row's inner top: frame y={}, cover y={}",
        book_frame.min.y,
        book_cover.min.y
    );
    assert!(
        book_frame.max.y - book_cover.max.y <= 4.0 + 0.01,
        "the row ends 4px below the cover, no strip: frame y={}, cover y={}",
        book_frame.max.y,
        book_cover.max.y
    );
    // The short text sits inside that row.
    let summary = texts
        .iter()
        .find(|(_, t)| t.contains("cowboy"))
        .expect("the summary is painted");
    assert!(
        summary.0.max.y <= book_frame.max.y - 4.0 + 0.01,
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
        feed_frame.max.y - button.max.y <= 4.0 + 0.01,
        "the row ends 4px below the Open button, no strip: frame y={}, button y={}",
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

    let shade = |base: [u8; 3], f: f32| {
        egui::Color32::from_rgb(
            (base[0] as f32 * f).clamp(0.0, 255.0) as u8,
            (base[1] as f32 * f).clamp(0.0, 255.0) as u8,
            (base[2] as f32 * f).clamp(0.0, 255.0) as u8,
        )
    };
    let expected = shade(Theme::dark().colors.background, 1.08);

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
    let out1 = render(&ctx, &mut app, 1);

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
