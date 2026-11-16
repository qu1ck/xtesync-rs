//! Headless egui render tests: the three panes show server navigation, the book
//! list, and the device pane, driven by real event state.

use egui::{RawInput, Vec2};
use tokio::sync::mpsc;

use xtesync::app::{App, Cmd, Ev};
use xtesync::config::Config;
use xtesync::device::{DeviceStatus, FileEntry};
use xtesync::opds::{Entry, Link, Nav, Shelf};

/// `$XTESYNC_CONFIG` is process-global; the tests whose Save button writes the config file take
/// this lock so each writes to its own temp file.
static CFG_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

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
    let (tx, _rx) = mpsc::channel(8);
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
                    Vec2::new(1150.0, 720.0),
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

#[test]
fn three_panes_show_navigation_books_and_device() {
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
        ],
        next: None,
        prev: None,
        total: None,
        per_page: None,
    });
    app.apply_event(Ev::DeviceStatus(status()));
    app.apply_event(Ev::DeviceFiles {
        path: "/Books".to_string(),
        files: vec![FileEntry {
            name: "Dune.epub".to_string(),
            size: 1000,
            is_directory: false,
            is_epub: true,
        }],
    });

    let text = rendered_text(&mut app);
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
    assert!(text.contains("Dune.epub"), "device file missing:\n{text}");
    assert!(text.contains("Search books"), "search box missing:\n{text}");
    assert!(
        text.contains("Upload 0 selected books"),
        "upload action missing:\n{text}"
    );
    assert!(
        text.contains("Delete file"),
        "delete action missing:\n{text}"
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
        "dark",
        "light",
        "Save",
        "Cancel",
    ] {
        assert!(text.contains(needle), "modal missing {needle}:\n{text}");
    }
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
fn device_events_set_path_and_status_line() {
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
    assert_eq!(app.device_path, "/Books");
    assert_eq!(app.status_line, "1 items in /Books");
    app.apply_event(Ev::DeviceStatus(status()));
    assert_eq!(app.device_status.as_ref().expect("status").device, "X4");
    assert!(app.busy, "a status event queues a folder listing");
    assert_eq!(app.status_line, "DeviceList(\"/Books\")");
}

#[test]
fn sending_a_command_marks_the_ui_busy_and_names_the_action() {
    let mut app = app();
    app.send(Cmd::DeviceList("/Books".to_string()));
    assert!(app.busy);
    assert_eq!(app.status_line, "DeviceList(\"/Books\")");
}

#[test]
fn an_error_event_shows_the_message_in_the_status_line() {
    let mut app = app();
    app.apply_event(Ev::Error("upload of dune.epub failed: 400".to_string()));
    assert!(app.status_line.contains("400"), "{}", app.status_line);
    assert!(!app.busy, "an error ends the busy state");
}
