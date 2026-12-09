//! Panel layout and the config file: separator drags, panel widths, and the exit
//! write.

use crate::common::*;

#[test]
fn exiting_writes_the_config_even_without_a_worker() {
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let path = tmp.path().join("config.toml");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", &path) };
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig {
        name: "Cfg".to_string(),
        base_url: "http://cfg.local/opds".to_string(),
        username: String::new(),
        password: String::new(),
    }];
    let ctx = egui::Context::default();
    // Settle the content-sized card before clicking the footer.
    let out = render(&ctx, &mut app, 4);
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
    // separators move independently: the staging panel absorbs the device pane's
    // 60px of growth, and the book list keeps its width — 461 before and after.
    drag_separator(&ctx, &mut app, 852.0, -62.0);
    assert_eq!(
        app.device_width, 360.0,
        "the device pane did not follow the drag"
    );
    assert_eq!(
        app.staging_width, 329.0,
        "the staging panel did not absorb the device drag"
    );

    // The book list's floor binds: staging's drag limit is capped at
    // 1150 - device - 250, so with the device pane at 360 staging stops at 540 even
    // though the pointer asks for 728. It spans 461..790 (device 360, staging 329),
    // so its separator is its left edge at x = 461; pressing at 462 and dragging
    // 400px left puts the pointer at 62. Dragging one panel's separator moves only
    // that panel: the device pane keeps its width, and the book list gives up the
    // width staging takes (461 -> 250).
    drag_separator(&ctx, &mut app, 462.0, -400.0);
    assert_eq!(
        app.staging_width, 540.0,
        "the staging panel did not stop at the book list's floor"
    );
    assert_eq!(
        app.device_width, 360.0,
        "the staging drag moved the device pane's edge"
    );

    // The staging minimum still binds: the separator is now at 790 - 540 = 250, so
    // pressing at 252, 2px inside the panel, and dragging 400px right puts the
    // pointer at 652, asking for 790 - 652 = 138, under the 250 minimum, so the
    // panel stops at its floor. The floor is the drag limit or the width the bottom
    // action row (Clear, Select all, Select none) needs to lay out, whichever is
    // larger; the panel never follows the pointer below it.
    drag_separator(&ctx, &mut app, 252.0, 400.0);
    assert!(
        (250.0..=300.0).contains(&app.staging_width),
        "the staging panel followed the pointer below its minimum: {}",
        app.staging_width
    );
    assert_eq!(
        app.device_width, 360.0,
        "the staging shrink moved the device pane's edge"
    );

    // The device separator moves on its own in the other direction too: its left
    // edge is at 1150 - 360 = 790, so pressing at 792 and dragging 60px right
    // puts the pointer at 852. The device pane shrinks to 1150 - 852 = 298, the
    // staging panel absorbs the 62px it gave up (264.5 -> 326.5), and the book
    // list keeps its 525.5.
    drag_separator(&ctx, &mut app, 792.0, 60.0);
    assert_eq!(
        app.device_width, 298.0,
        "the device pane did not follow the shrink drag"
    );
    assert_eq!(
        app.staging_width, 326.5,
        "the staging panel did not absorb the device pane's shrink"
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
        saved.gui.staging_width, 326.5,
        "the staging width the app exits with is wrong: {}",
        saved.gui.staging_width
    );
    assert_eq!(
        saved.gui.device_width, 298.0,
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
    assert!(
        app.staging_width >= 250.0,
        "the out-of-range staging width was not raised to the minimum: {}",
        app.staging_width
    );
    assert!(
        app.device_width <= 700.0,
        "the out-of-range device width was not clamped to its maximum: {}",
        app.device_width
    );
}
