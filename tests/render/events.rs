//! `App::apply_event`: the events the worker sends land in the pane state.

use crate::common::*;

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
