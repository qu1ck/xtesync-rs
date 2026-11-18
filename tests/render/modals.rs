//! The Settings modal and the new-folder prompt, opened by their buttons and driven
//! by clicks inside the dialog.

use crate::common::*;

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
