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

/// Regression for the "stuck during conversion" bug: the worker streams
/// `Ev::ConversionProgress` events slowly, and the first one drains `pending`
/// to 0 (the worker self-queues `ConvertStep`, which never passes through
/// `send`). A frame loop that only repaints while `pending > 0` sleeps between
/// progress events, so the UI stops updating until an unrelated window event —
/// a mouse move — wakes it. The heartbeat must keep running while
/// `convert_active`.
#[test]
fn a_running_conversion_keeps_requesting_repaints_without_input() {
    let ctx = egui::Context::default();
    let mut app = app();
    // What the Convert button does: queue the command and open the popup.
    app.send(Cmd::ConvertStaged);
    app.convert_active = true;
    // The worker's first progress event has already been drained, so `pending`
    // is back to 0 while the batch is still running.
    app.pending = 0;

    // The first pass absorbs egui's initial outstanding repaint request, so the
    // second pass starts clean, where only the heartbeat can schedule a repaint.
    let _ = ctx.run(RawInput::default(), |ctx| app.schedule_repaints(ctx, 0));
    let mut repaints = false;
    let _ = ctx.run(RawInput::default(), |ctx| {
        app.schedule_repaints(ctx, 0);
        repaints = ctx.has_requested_repaint();
    });
    assert!(
        repaints,
        "a conversion in flight must keep the frame loop repainting; \
         otherwise the event loop sleeps between progress events"
    );
}

/// The transfer half of the heartbeat regression: a download/upload batch streams
/// `Ev::TransferProgress` per book while `pending` drains to 0 after the first of
/// them, so `transfer_active` must keep the frame loop repainting.
#[test]
fn a_running_transfer_keeps_requesting_repaints_without_input() {
    let ctx = egui::Context::default();
    let mut app = app();
    // What the download click does: queue the command and set the batch flag.
    app.send(Cmd::DownloadSelected(vec![0]));
    app.transfer_active = true;
    // The worker's first progress event has already been drained, so `pending`
    // is back to 0 while the batch is still running.
    app.pending = 0;

    let _ = ctx.run(RawInput::default(), |ctx| app.schedule_repaints(ctx, 0));
    let mut repaints = false;
    let _ = ctx.run(RawInput::default(), |ctx| {
        app.schedule_repaints(ctx, 0);
        repaints = ctx.has_requested_repaint();
    });
    assert!(
        repaints,
        "a transfer batch in flight must keep the frame loop repainting; \
         otherwise the event loop sleeps between per-book events"
    );
}

/// The other side of the heartbeat: with nothing in flight the frame loop must
/// be allowed to sleep, so the conversion and transfer heartbeats do not leak
/// into idle.
#[test]
fn an_idle_app_lets_the_frame_loop_sleep() {
    let ctx = egui::Context::default();
    let mut app = app();
    app.pending = 0; // the startup commands are not in flight
    assert!(!app.convert_active && !app.transfer_active);
    let _ = ctx.run(RawInput::default(), |ctx| app.schedule_repaints(ctx, 0));
    let mut repaints = true;
    let _ = ctx.run(RawInput::default(), |ctx| {
        app.schedule_repaints(ctx, 0);
        repaints = ctx.has_requested_repaint();
    });
    assert!(!repaints, "an idle app must not request repaints");
}

#[test]
fn a_finished_conversion_ticks_the_optimized_books() {
    let mut app = app();
    // A stale tick from before the batch.
    app.selected_staged = vec![1];
    app.apply_event(Ev::Converted {
        reports: vec![
            (
                "Dune.epub".to_string(),
                xtesync::epub::BookReport {
                    success: true,
                    ..Default::default()
                },
            ),
            (
                "Neuromancer.epub".to_string(),
                xtesync::epub::BookReport {
                    error: "boom".to_string(),
                    ..Default::default()
                },
            ),
        ],
        msg: "all books converted".to_string(),
    });
    // The rescan the Converted event triggers delivers the fresh list: the
    // optimized file replaced its original, so only the success's row is
    // ticked, replacing the stale tick.
    app.apply_event(Ev::Staged {
        files: vec![
            StagedFile {
                name: "Dune.opt.epub".to_string(),
                size: 90_000,
            },
            StagedFile {
                name: "Neuromancer.epub".to_string(),
                size: 200_000,
            },
        ],
        msg: String::new(),
    });
    assert_eq!(app.selected_staged, vec![0]);
}
