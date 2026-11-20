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
        "device web server is on port 80",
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

#[test]
fn settings_modal_shows_the_optimization_panel() {
    let mut app = app();
    app.settings_open = true;
    let text = rendered_text_frames(&mut app, 2);
    for needle in [
        "Optimization",
        "target display",
        "X4 (480x800)",
        "X3 (528x792)",
        "convert images to baseline JPEG",
        "grayscale",
        "Floyd-Steinberg dithering",
        "4-level e-ink palette",
        "contrast boost (1.5x)",
        "Light Novel mode (rotate/split)",
        "strip decorative attributes",
        "remove unused CSS rules",
        "remove embedded fonts",
        "clean empty paragraphs + page breaks",
        "text cleanup",
        "normalize smart quotes",
        "generate missing cover",
        "fix SVG cover wrappers",
        "strip store metadata",
        "repair / regenerate TOC",
    ] {
        assert!(text.contains(needle), "modal missing {needle}:\n{text}");
    }
}

#[test]
fn toggles_and_presets_apply_on_save() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", tmp.path().join("config.toml")) };
    drain_startup(&mut rx);
    app.settings_open = true;

    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "X3 (528x792)").expect("X3 preset painted"),
    );
    click(
        &ctx,
        &mut app,
        text_center(&out, "grayscale").expect("grayscale checkbox painted"),
    );
    let out = render(&ctx, &mut app, 1);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("Save button painted"),
    );

    assert_eq!(
        app.cfg.optimize.device, "x3",
        "the preset click lands in the config"
    );
    assert!(
        !app.cfg.optimize.grayscale,
        "unchecking grayscale applies on Save"
    );
    assert!(app.cfg.optimize.images, "untouched toggles stay on");
    match rx.try_recv() {
        Ok(Cmd::ApplyConfig(c)) => assert_eq!(c.optimize.device, "x3", "worker gets the preset"),
        other => panic!("expected ApplyConfig, got {other:?}"),
    }
}

#[test]
fn converted_event_opens_the_summary_modal() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    let report = xtesync::epub::BookReport {
        success: true,
        images_converted: 4,
        images_total: 5,
        formats: vec![
            ("PNG->JPEG".to_string(), 2),
            ("4-level grayscale".to_string(), 3),
        ],
        fonts_removed: 2,
        css_rules_removed: 3,
        whitespace_cleaned: 6,
        attrs_stripped: 9,
        text_fixes_total: 8,
        text_summary: "8 quotes normalized".to_string(),
        metadata_stripped: 7,
        original_size: 2_400_000,
        optimized_size: 1_200_000,
        output_name: "The Sample Book".to_string(),
        ..Default::default()
    };
    app.apply_event(Ev::Converted {
        reports: vec![("A.epub".to_string(), report)],
        msg: "converted 1 books".to_string(),
    });
    assert!(app.summary_open, "the summary opens after conversion");
    // The status bar shows the rescan the conversion kicked off.
    assert_eq!(app.status_line, "scanning staging dir");
    assert_eq!(rx.try_recv().expect("rescan"), Cmd::RescanStaging);

    let text = rendered_text_frames(&mut app, 2);
    for needle in [
        "Conversion summary",
        "A.epub -> A optimized.epub",
        "Converted 4/5 images (2 PNG->JPEG, 3 4-level grayscale)",
        "Removed 2 embedded fonts",
        "Stripped 3 unused CSS rules",
        "Cleaned 6 empty elements",
        "Stripped 9 unnecessary attributes",
        "Text cleanup: 8 quotes normalized",
        "Size: 2.3 MB -> 1.1 MB (50.0% reduction)",
        "Close",
    ] {
        assert!(text.contains(needle), "summary missing {needle}:\n{text}");
    }

    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Close").expect("Close button painted"),
    );
    assert!(!app.summary_open, "Close dismisses the summary");
}

#[test]
fn summary_shows_a_failed_book_with_its_error() {
    let mut app = app();
    let report = xtesync::epub::BookReport {
        success: false,
        error: "This EPUB is DRM-protected.".to_string(),
        ..Default::default()
    };
    app.summary = vec![("Locked.epub".to_string(), report)];
    app.summary_open = true;
    let text = rendered_text_frames(&mut app, 2);
    assert!(
        text.contains("failed: This EPUB is DRM-protected."),
        "summary missing the failure:\n{text}"
    );
    assert!(text.contains("Locked.epub"), "book name shown:\n{text}");
}

#[test]
fn conversion_progress_toasts_only_on_errors() {
    let mut app = app();
    // The toast + the status bar paint the same string twice; a suppressed
    // toast leaves exactly one copy on screen.
    app.apply_event(Ev::Converted {
        reports: Vec::new(),
        msg: "converted 3 books".to_string(),
    });
    let text = rendered_text_frames(&mut app, 2);
    // The batch end rides the status bar, then the rescan reply replaces it;
    // no toast means the string never reaches the screen at all.
    assert_eq!(
        text.matches("converted 3 books").count(),
        0,
        "the batch end must not raise a toast:\n{text}"
    );
    app.apply_event(Ev::Info("converted book 1/3 [A]".to_string()));
    let text = rendered_text_frames(&mut app, 2);
    assert_eq!(
        text.matches("converted book 1/3 [A]").count(),
        1,
        "per-book progress shows in the status bar only:\n{text}"
    );
    app.apply_event(Ev::Error("conversion failed: bad zip".to_string()));
    let text = rendered_text_frames(&mut app, 2);
    assert_eq!(
        text.matches("conversion failed: bad zip").count(),
        2,
        "an error raises a toast over the status bar:\n{text}"
    );
}

#[test]
fn convert_button_opens_the_progress_popup() {
    let ctx = egui::Context::default();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Convert").expect("Convert button painted"),
    );
    assert_eq!(recv_cmd(&mut rx), Cmd::ConvertStaged);
    assert!(app.convert_active, "the popup opens on the Convert click");

    // The worker reports a step; the popup shows it above the progress bar.
    app.apply_event(Ev::ConversionProgress {
        text: "Book 1/2 [A], step 7/20: images: 2/3 converted".to_string(),
        fraction: 0.35,
    });
    let out = render(&ctx, &mut app, 1);
    let text = painted_text(&out);
    assert!(
        text.contains("Book 1/2 [A], step 7/20"),
        "popup shows the step:\n{text}"
    );
    assert!(text.contains("35%"), "progress bar percent:\n{text}");
    assert!(text.contains("Cancel conversion"), "cancel button:\n{text}");

    click(
        &ctx,
        &mut app,
        text_center(&out, "Cancel conversion").expect("cancel button painted"),
    );
    assert_eq!(recv_cmd(&mut rx), Cmd::CancelConvert);
    app.apply_event(Ev::Converted {
        reports: Vec::new(),
        msg: "conversion cancelled, 1 books done".to_string(),
    });
    assert!(!app.convert_active, "Converted closes the popup");
}

#[test]
fn summary_modal_clamps_to_the_window_so_close_stays_reachable() {
    let mut app = app();
    // A long batch: 30 books, each with a multi-line summary; the unclamped body
    // would be far taller than the 1150x1080 test window.
    app.summary = (1..=30)
        .map(|i| {
            let report = xtesync::epub::BookReport {
                success: true,
                images_converted: i as usize,
                images_total: i as usize + 1,
                formats: vec![("PNG->JPEG".to_string(), i as usize)],
                fonts_removed: 2,
                css_rules_removed: 3,
                whitespace_cleaned: 6,
                attrs_stripped: 9,
                text_fixes_total: 8,
                text_summary: "8 extra spaces, 64 quotes normalized".to_string(),
                metadata_stripped: 7,
                toc_status: "TOC is valid".to_string(),
                original_size: 4_000_000,
                optimized_size: 1_200_000,
                ..Default::default()
            };
            (format!("B{i}.epub"), report)
        })
        .collect();
    app.summary_open = true;
    let rects = text_rects(&mut app, 2);
    let close = rects
        .iter()
        .find(|(_, t, _)| t == "Close")
        .expect("Close button painted");
    assert!(
        close.0.max.y <= 1080.0,
        "Close must stay inside the window: y {}",
        close.0.max.y
    );
    // The visible head of the list is painted, the far end scrolls.
    assert!(
        rects.iter().any(|(_, t, _)| t.contains("B1.epub")),
        "the first book is visible"
    );
}
