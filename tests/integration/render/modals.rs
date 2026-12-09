//! The Settings modal and the new-folder prompt, opened by their buttons and driven
//! by clicks inside the dialog.

use crate::common::*;

#[test]
fn settings_modal_shows_every_config_field() {
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig::default()];
    let text = rendered_text_frames(&mut app, 4);
    for needle in [
        "Settings",
        "General",
        "Conversion",
        "OPDS servers",
        "Server name",
        "+",
        "−",
        "Server URL",
        "Username",
        "Password",
        "Device IP address",
        "blank = auto-discover",
        "Upload directory",
        "Paths",
        "Staging directory",
        "Display",
        "Cover thumbnail height (px)",
        "250",
        "Theme",
        "Dark",
        "Light",
        "Save",
        "Cancel",
    ] {
        assert!(text.contains(needle), "modal missing {needle}:\n{text}");
    }
    // Every conversion knob lives on the Conversion tab, so none of them paints on
    // the General tab the modal opens with.
    for needle in [
        "Optimization",
        "Target device",
        "grayscale",
        "strip store metadata",
    ] {
        assert!(
            !text.contains(needle),
            "conversion setting painted on the General tab:\n{text}"
        );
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
    app.settings_draft.servers = vec![ServerConfig {
        name: "Mock".to_string(),
        base_url: "http://mock/opds".to_string(),
        username: "saveduser".to_string(),
        password: String::new(),
    }];
    app.nav = vec![Nav {
        title: "Cat".to_string(),
        href: "http://old/opds/cat".to_string(),
    }];
    app.shelves = vec![Shelf {
        title: "Shelf".to_string(),
        href: "http://old/opds/shelf".to_string(),
    }];

    let ctx = egui::Context::default();
    // Settle the content-sized card before clicking the footer.
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("Save button painted"),
    );

    assert!(!app.settings_open, "Save closes the modal");
    assert!(
        app.nav.is_empty() && app.shelves.is_empty(),
        "Save drops the old server's root links"
    );
    assert_eq!(
        app.cfg.servers[0].username, "saveduser",
        "draft became the applied config"
    );
    assert_eq!(
        rx.try_recv().expect("apply"),
        Cmd::ApplyConfig(app.cfg.clone(), 0)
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
    // Settle the content-sized card before clicking the footer.
    let out = render(&ctx, &mut app, 4);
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
    assert_eq!(
        rx.try_recv().expect("apply"),
        Cmd::ApplyConfig(cfg_at_save, 0)
    );
}

#[test]
fn clicking_a_field_inside_the_modal_keeps_it_open() {
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig::default()];
    let ctx = egui::Context::default();
    // Settle the content-sized card, so the pointer lands on the field it paints.
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Server URL").expect("Server URL label painted"),
    );
    assert!(
        app.settings_open,
        "a click inside the modal is not a backdrop click"
    );
    click(&ctx, &mut app, egui::pos2(5.0, 700.0));
    assert!(!app.settings_open, "a click outside the modal closes it");
}

/// The window manager delivers press and release in separate frames, so `clicked`
/// lands on the release frame, where `primary_pressed` is already false. The backdrop
/// close must fire there, not on the press.
#[test]
fn a_split_press_and_release_outside_the_modal_closes_it() {
    let mut app = app();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    real_click(
        &ctx,
        &mut app,
        gear_rect(&out).expect("gear button painted").center(),
    );
    assert!(app.settings_open, "the gear button opens the modal");
    // Settle the content-sized card, so the outside point is measured against it.
    let out = render(&ctx, &mut app, 4);
    let card = card_rect(&out);
    let outside = egui::pos2(card.left() - 40.0, card.center().y);
    assert!(!card.contains(outside), "the point is outside the card");
    real_click(&ctx, &mut app, outside);
    assert!(
        !app.settings_open,
        "the press frame alone must not keep the modal open"
    );
}

/// Closing the modal on the backdrop sends arms' screen-sized backdrop above the card
/// in egui's layer order, so every click in the reopened card landed on the backdrop.
/// A full close/reopen cycle through the backdrop keeps the field, a checkbox, and the
/// footer clickable.
#[test]
fn reopening_after_a_backdrop_close_keeps_the_card_clickable() {
    let mut app = app();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    real_click(
        &ctx,
        &mut app,
        gear_rect(&out).expect("gear button painted").center(),
    );
    assert!(app.settings_open, "the modal opened");
    let out = render(&ctx, &mut app, 4);
    let card = card_rect(&out);
    real_click(
        &ctx,
        &mut app,
        egui::pos2(card.left() - 40.0, card.center().y),
    );
    assert!(!app.settings_open, "the outside click closed the modal");

    // The gear button still works, and the reopened card takes clicks.
    let out = render(&ctx, &mut app, 2);
    real_click(
        &ctx,
        &mut app,
        gear_rect(&out).expect("gear button painted again").center(),
    );
    assert!(app.settings_open, "the modal reopened");
    app.settings_draft.servers = vec![ServerConfig::default()];
    let out = render(&ctx, &mut app, 4);
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "http://host:6060/api/v1/opds").expect("placeholder painted"),
    );
    type_text(&ctx, &mut app, "abc");
    assert_eq!(
        app.settings_draft.servers[0].base_url, "abc",
        "typing lands in the reopened field"
    );

    // The tab strip, a checkbox on the Conversion tab, and the footer button.
    let out = render(&ctx, &mut app, 1);
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "Conversion").expect("Conversion tab painted"),
    );
    let out = render(&ctx, &mut app, 2);
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "grayscale").expect("grayscale checkbox painted"),
    );
    assert!(
        !app.settings_draft.optimize.grayscale,
        "the checkbox toggled in the reopened card"
    );
    let out = render(&ctx, &mut app, 1);
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("footer Save painted"),
    );
    assert!(!app.settings_open, "the footer closes the modal");
    assert_eq!(
        app.cfg.servers[0].base_url, "abc",
        "Save applied what the reopened card edited"
    );
    assert!(!app.cfg.optimize.grayscale, "Save applied the checkbox");
}

/// arms' `Dialog` starts its fade-in on any component struct that has neither run nor
/// completed, so a `Dialog` built every frame restarts the fade every frame: the backdrop's
/// alpha is `eased(dt)` of the current frame's `dt`, so it jitters with the frame `dt` (a
/// shimmering overlay) and never reaches `bg-black/50`. The modal keeps its `Dialog` in egui
/// data, so the fade runs to completion and the overlay stops moving. The backdrop `Area`
/// is laid out at the pass's end, so the first frame paints nothing: read it as alpha 0.
#[test]
fn backdrop_overlay_settles_to_a_stable_alpha() {
    let mut app = app();
    app.settings_open = true;
    let ctx = egui::Context::default();
    let mut alphas = Vec::new();
    for _ in 0..12 {
        alphas.push(backdrop_alpha(&render(&ctx, &mut app, 1)).unwrap_or(0));
    }
    for pair in alphas.windows(2) {
        assert!(
            pair[1] >= pair[0],
            "overlay alpha fell from {} to {}: {alphas:?}",
            pair[0],
            pair[1]
        );
    }
    assert_eq!(
        alphas[11], 128,
        "the overlay never reaches bg-black/50: {alphas:?}"
    );
    assert_eq!(
        alphas[9..12],
        [128, 128, 128],
        "the overlay keeps moving after the fade completes: {alphas:?}"
    );
}

/// The press inside the card hits no widget and falls through to the backdrop; the card
/// filter must hold with split press and release, and the field must still take focus.
#[test]
fn a_split_click_inside_the_card_keeps_the_modal_open() {
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig::default()];
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 4);
    let at =
        text_center(&out, "http://host:6060/api/v1/opds").expect("base_url placeholder painted");
    press(&ctx, &mut app, at);
    release(&ctx, &mut app, at);
    assert!(
        app.settings_open,
        "a press inside the card is not a backdrop close"
    );
    type_text(&ctx, &mut app, "xy");
    assert_eq!(
        app.settings_draft.servers[0].base_url, "xy",
        "the split click focused the field"
    );
}

/// The folder prompt shares the same shell, so its backdrop close must also land on the
/// release frame; closing it sends nothing.
#[test]
fn a_split_press_and_release_outside_the_folder_prompt_closes_it() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    device_root(&mut app);
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    real_click(
        &ctx,
        &mut app,
        text_center(&out, "New folder").expect("new folder button painted"),
    );
    assert!(app.new_folder_open, "the prompt opened");
    let out = render(&ctx, &mut app, 3);
    let card = card_rect(&out);
    let outside = egui::pos2(card.left() - 30.0, card.center().y);
    assert!(!card.contains(outside), "the point is outside the card");
    real_click(&ctx, &mut app, outside);
    assert!(
        !app.new_folder_open,
        "the release outside the card closes the prompt"
    );
    assert!(rx.try_recv().is_err(), "closing the prompt sends nothing");
}

#[test]
fn clicking_the_close_x_closes_the_settings_modal() {
    let mut app = app();
    app.settings_open = true;
    let ctx = egui::Context::default();
    // Settle the content-sized card, so the header is where the app lays the ✕ out.
    let out = render(&ctx, &mut app, 4);
    let card = card_rect(&out);
    click(&ctx, &mut app, close_x_rect(&out, card).center());
    assert!(!app.settings_open, "the close ✕ closes the modal");
}

#[test]
fn pressing_escape_closes_the_settings_modal() {
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig::default()];
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 4);
    // The pointer ends up inside the card, the position Escape is read at.
    click(
        &ctx,
        &mut app,
        text_center_lowest(&out, "Server URL").expect("Server URL label painted"),
    );
    assert!(app.settings_open, "the label click kept the modal open");
    press_key(&ctx, &mut app, egui::Key::Escape);
    assert!(!app.settings_open, "Escape closes the modal");
}

#[test]
fn typing_into_a_field_edits_the_draft() {
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig::default()];
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center(&out, "http://host:6060/api/v1/opds").expect("base_url field painted"),
    );
    type_text(&ctx, &mut app, "abc");
    assert_eq!(
        app.settings_draft.servers[0].base_url, "abc",
        "typing lands in the field the click focused"
    );
}

#[test]
fn clicking_a_card_label_keeps_the_modal_open() {
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig::default()];
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center_lowest(&out, "Server URL").expect("Server URL label painted"),
    );
    assert!(
        app.settings_open,
        "a click on non-interactive card text is not a backdrop click"
    );
}

#[test]
fn settings_button_opens_the_modal_and_it_stays_open() {
    let mut app = app();
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 1);
    // The cog must read at the requested 16-20 px, not the font-glyph sliver it
    // replaced.
    let gear = gear_rect(&out).expect("the gear is painted");
    assert!(
        (16.0..=21.0).contains(&gear.width()) && (16.0..=21.0).contains(&gear.height()),
        "the gear is {:.1}x{:.1} px",
        gear.width(),
        gear.height()
    );
    // The gear rides at the left end of the trail row, flush with the books
    // pane's content edge.
    assert!(
        gear.left() < 20.0,
        "the gear is at the row's left end: {gear:?}"
    );
    click(
        &ctx,
        &mut app,
        gear_rect(&out).expect("gear button painted").center(),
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
fn name_prompt_takes_focus_and_enter_creates() {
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
    render(&ctx, &mut app, 3);
    // Nothing else was clicked, so typed text lands in the name field only if the
    // prompt handed it keyboard focus on opening.
    type_text(&ctx, &mut app, "Series");
    assert_eq!(
        app.new_folder_name, "Series",
        "the name field took focus on open"
    );
    press_key(&ctx, &mut app, egui::Key::Enter);
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::DeviceMkdir("/Books".to_string(), "Series".to_string()),
        "Enter in the field confirms like Create"
    );
    assert!(!app.new_folder_open, "the prompt closes on Enter");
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
fn conversion_tab_shows_the_pipeline_switches() {
    let ctx = egui::Context::default();
    let mut app = app();
    app.settings_open = true;
    app.settings_draft.servers = vec![ServerConfig::default()];
    // The card sizes to its content over the first frames; settle it before clicking,
    // so the pointer lands where the label is painted.
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Conversion").expect("Conversion tab painted"),
    );
    let text = painted_text(&render(&ctx, &mut app, 1));
    for needle in [
        "Target device",
        "Image pipeline",
        "Text & structure",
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
        assert!(
            text.contains(needle),
            "conversion tab missing {needle}:\n{text}"
        );
    }
    assert!(
        !text.contains("Server URL"),
        "General fields stayed visible on the Conversion tab:\n{text}"
    );
    // The tab strip switches back.
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center(&out, "General").expect("General tab painted"),
    );
    let text = painted_text(&render(&ctx, &mut app, 1));
    assert!(
        text.contains("Server URL"),
        "the General tab came back:\n{text}"
    );
    assert!(
        !text.contains("grayscale"),
        "conversion fields hidden again:\n{text}"
    );
}

#[test]
fn conversion_checkboxes_sit_in_two_columns() {
    let ctx = egui::Context::default();
    let mut app = app();
    app.settings_open = true;
    // The card sizes to its content over the first frames; settle it before clicking,
    // so the pointer lands where the label is painted.
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Conversion").expect("Conversion tab painted"),
    );
    let rects = text_rects_out(&render(&ctx, &mut app, 1));
    let left_labels = [
        "convert images to baseline JPEG",
        "grayscale",
        "Floyd-Steinberg dithering",
        "4-level e-ink palette",
        "contrast boost (1.5x)",
        "Light Novel mode (rotate/split)",
        "generate missing cover",
        "fix SVG cover wrappers",
    ];
    let right_labels = [
        "strip decorative attributes",
        "remove unused CSS rules",
        "remove embedded fonts",
        "clean empty paragraphs + page breaks",
        "text cleanup",
        "normalize smart quotes",
        "strip store metadata",
        "repair / regenerate TOC",
    ];
    let entry_of = |label: &str| {
        rects
            .iter()
            .find(|(_, text, _)| text == label)
            .unwrap_or_else(|| panic!("checkbox {label} not painted"))
    };
    // One x for every label in a column, the columns side by side, and no label that
    // wrapped into extra rows inside its column.
    let left_x = entry_of(left_labels[0]).0.min.x;
    let right_x = entry_of(right_labels[0]).0.min.x;
    for label in left_labels {
        let (rect, _, rows) = entry_of(label);
        assert_eq!(
            rows, &1,
            "left column label {label} wrapped into {rows} rows"
        );
        assert!(
            (rect.min.x - left_x).abs() < 1.0,
            "left column label {label} is not aligned at x {left_x}"
        );
    }
    for label in right_labels {
        let (rect, _, rows) = entry_of(label);
        assert_eq!(
            rows, &1,
            "right column label {label} wrapped into {rows} rows"
        );
        assert!(
            (rect.min.x - right_x).abs() < 1.0,
            "right column label {label} is not aligned at x {right_x}"
        );
    }
    assert!(
        right_x - left_x > 100.0,
        "the checkbox columns are not side by side: left x {left_x}, right x {right_x}"
    );
    // Each column stacks its own rows top to bottom.
    for pair in left_labels.windows(2) {
        assert!(
            entry_of(pair[1]).0.min.y > entry_of(pair[0]).0.min.y,
            "left column rows out of order: {} above {}",
            pair[1],
            pair[0]
        );
    }
    for pair in right_labels.windows(2) {
        assert!(
            entry_of(pair[1]).0.min.y > entry_of(pair[0]).0.min.y,
            "right column rows out of order: {} above {}",
            pair[1],
            pair[0]
        );
    }
}

#[test]
fn opening_settings_resets_to_the_general_tab() {
    let ctx = egui::Context::default();
    let mut app = app();
    // The gear button copies `cfg` into the draft, so the server must be configured.
    app.cfg.servers = vec![ServerConfig::default()];
    let out = render(&ctx, &mut app, 1);
    click(
        &ctx,
        &mut app,
        gear_rect(&out).expect("gear button painted").center(),
    );
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Conversion").expect("Conversion tab painted"),
    );
    render(&ctx, &mut app, 1);
    click(&ctx, &mut app, egui::pos2(5.0, 700.0));
    assert!(!app.settings_open, "the backdrop closed the modal");
    let out = render(&ctx, &mut app, 1);
    click(
        &ctx,
        &mut app,
        gear_rect(&out).expect("gear button painted").center(),
    );
    let out = render(&ctx, &mut app, 2);
    assert_eq!(
        app.settings_tab,
        SettingsTab::General,
        "the reopened modal starts on General"
    );
    let text = painted_text(&out);
    assert!(text.contains("Server URL"), "General body painted:\n{text}");
    assert!(
        !text.contains("grayscale"),
        "conversion fields are not on the reopened General tab:\n{text}"
    );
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
    // A General-tab edit, to check the tab switch keeps the whole draft.
    app.settings_draft.servers = vec![ServerConfig {
        name: "Both".to_string(),
        base_url: "http://both.tabs/opds".to_string(),
        username: String::new(),
        password: String::new(),
    }];

    let ctx = egui::Context::default();
    // The card sizes to its content over the first frames; settle it before each click.
    let out = render(&ctx, &mut app, 4);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Conversion").expect("Conversion tab painted"),
    );
    let out = render(&ctx, &mut app, 4);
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
    let out = render(&ctx, &mut app, 4);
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
    assert_eq!(
        app.cfg.servers[0].base_url, "http://both.tabs/opds",
        "the General tab's draft survives the tab switch"
    );
    match rx.try_recv() {
        Ok(Cmd::ApplyConfig(c, _)) => {
            assert_eq!(c.optimize.device, "x3", "worker gets the preset");
            assert_eq!(
                c.servers[0].base_url, "http://both.tabs/opds",
                "worker gets the base_url"
            );
        }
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
        original_size: 2_400_000,
        optimized_size: 1_200_000,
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
    for needle in ["Conversion summary", "1171.9 KB (50.0%)", "Close"] {
        assert!(text.contains(needle), "summary missing {needle}:\n{text}");
    }
    // Each table cell is its own galley, so the short cells match as whole
    // lines; the detailed per-book report the modal used to show is gone.
    let lines: Vec<&str> = text.lines().collect();
    for cell in ["Name", "Images", "Size", "A", "4"] {
        assert!(
            lines.contains(&cell),
            "summary table missing {cell}:\n{text}"
        );
    }
    assert!(
        !text.contains("A.epub -> A.opt.epub"),
        "the old name line is gone:\n{text}"
    );

    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Close").expect("Close button painted"),
    );
    assert!(!app.summary_open, "Close dismisses the summary");
}

/// The summary opens from a worker event with no click of its own, so its opening frame
/// is recorded; a real outside click, delivered press frame then release frame, closes
/// it.
#[test]
fn a_split_press_and_release_outside_the_summary_closes_it() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.apply_event(Ev::Converted {
        reports: vec![("A.epub".to_string(), xtesync::epub::BookReport::default())],
        msg: "converted 1 books".to_string(),
    });
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 4);
    let card = card_rect(&out);
    let outside = egui::pos2(card.left() - 30.0, card.center().y);
    assert!(!card.contains(outside), "the point is outside the card");
    real_click(&ctx, &mut app, outside);
    assert!(
        !app.summary_open,
        "the release outside the card closes the summary"
    );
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
    // The name cell reads the book without its extension; the failed row's
    // images cell is the N/A dash.
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.contains(&"Locked"), "book name shown:\n{text}");
    assert!(lines.contains(&"—"), "N/A images dash shown:\n{text}");
    assert!(
        !text.contains("Locked.epub"),
        "the extension is stripped:\n{text}"
    );
}

#[test]
fn summary_table_reads_names_without_extension_or_opt_marker() {
    let mut app = app();
    let report = xtesync::epub::BookReport {
        success: true,
        images_converted: 1,
        original_size: 2_048_000,
        optimized_size: 1_024_000,
        ..Default::default()
    };
    // The queue never feeds `.opt.epub` names to the summary (already-optimized
    // books are skipped), but the name cell's contract is the bare stem.
    app.summary = vec![
        ("A.opt.epub".to_string(), report.clone()),
        ("B.fb2".to_string(), report),
    ];
    app.summary_open = true;
    let text = rendered_text_frames(&mut app, 2);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.contains(&"A"), "the .opt marker is stripped:\n{text}");
    assert!(
        lines.contains(&"B"),
        "the .fb2 extension is stripped:\n{text}"
    );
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
fn toasts_cut_long_text_the_status_bar_keeps() {
    let mut app = app();
    // A message no toast should ever paint whole: a short head, a long body,
    // a tail.
    let long = format!(
        "bad feed url https://example.com/{}: connection reset",
        "a".repeat(120)
    );
    app.apply_event(Ev::Error(long.clone()));
    let text = rendered_text_frames(&mut app, 2);
    // The status bar keeps the full message — exactly one copy of the whole
    // string, which also proves the toast did not paint it a second time.
    assert_eq!(
        text.matches(long.as_str()).count(),
        1,
        "the status bar shows the full text:\n{text}"
    );
    // The toast only shows the head, cut with an ellipsis.
    let head: String = long.chars().take(100).collect();
    let cut = format!("{head}…");
    assert!(
        text.contains(cut.as_str()),
        "the toast shows the cut head:\n{text}"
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
        text_center(&out, "2. Convert").expect("Convert button painted"),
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
fn transfer_buttons_open_the_progress_popup() {
    let ctx = egui::Context::default();
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    drain_startup(&mut rx);
    app.selected_books = vec![0, 1];
    app.selected_staged = vec![0];
    let out = render(&ctx, &mut app, 2);
    // The staging panel's numbered actions: the download takes the feed's
    // ticked books.
    click(
        &ctx,
        &mut app,
        text_center(&out, "1. Download").expect("download button painted"),
    );
    assert_eq!(recv_cmd(&mut rx), Cmd::DownloadSelected(vec![0, 1]));
    assert!(app.transfer_popup, "the popup opens on the download click");
    assert!(app.transfer_active);
    assert_eq!(app.transfer_kind, TransferKind::Download);

    // The worker reports a book; the popup shows its line above the bar.
    app.apply_event(Ev::TransferProgress {
        text: "Downloading book 2/2 [Neuromancer.epub]".to_string(),
        fraction: 0.5,
    });
    let out = render(&ctx, &mut app, 1);
    let text = painted_text(&out);
    assert!(
        text.lines().any(|l| l == "Downloading"),
        "popup title missing:\n{text}"
    );
    assert!(
        text.contains("Downloading book 2/2 [Neuromancer.epub]"),
        "popup shows the book line:\n{text}"
    );
    assert!(
        text.contains("50%"),
        "progress bar percent missing:\n{text}"
    );

    // The status bar mirrors each book's line while the batch runs.
    assert_eq!(
        app.status_line, "Downloading book 2/2 [Neuromancer.epub]",
        "the status bar mirrors the per-book line"
    );

    // The batch can only be left by cancelling it: the cancel button sends
    // `Cmd::CancelTransfer`, and the popup stays until the batch answers.
    assert!(
        text.contains("Cancel download"),
        "cancel button missing:\n{text}"
    );
    click(
        &ctx,
        &mut app,
        text_center(&out, "Cancel download").expect("cancel button painted"),
    );
    assert_eq!(recv_cmd(&mut rx), Cmd::CancelTransfer);
    assert!(
        app.transfer_popup,
        "the popup stays until the batch answers"
    );
    assert!(app.transfer_active);

    // The batch's terminal event carries the cancelled summary and closes it.
    app.apply_event(Ev::Staged {
        files: vec![StagedFile {
            name: "Dune.epub".to_string(),
            size: 100_000,
        }],
        msg: "download cancelled, 1 books done".to_string(),
    });
    assert!(
        !app.transfer_active,
        "the batch end closes the transfer state"
    );
    assert!(!app.transfer_popup);

    // The upload action opens the same popup with the upload title.
    let out = render(&ctx, &mut app, 2);
    click(
        &ctx,
        &mut app,
        text_center(&out, "3. Upload").expect("upload button painted"),
    );
    assert_eq!(
        recv_cmd(&mut rx),
        Cmd::UploadStaged(vec![0], "/Books".to_string())
    );
    assert_eq!(app.transfer_kind, TransferKind::Upload);
    let out = render(&ctx, &mut app, 1);
    let text = painted_text(&out);
    assert!(
        text.lines().any(|l| l == "Uploading"),
        "upload popup title missing:\n{text}"
    );
    assert!(
        text.contains("starting upload"),
        "placeholder until the first per-book event:\n{text}"
    );
    assert!(
        text.contains("Cancel upload"),
        "upload cancel button missing:\n{text}"
    );
}

#[test]
fn summary_modal_clamps_to_the_window_so_close_stays_reachable() {
    let ctx = egui::Context::default();
    let mut app_a = app();
    // A long batch: 50 single-line table rows; the unclamped body would be
    // taller than the window.
    app_a.summary = (1..=50)
        .map(|i| {
            let report = xtesync::epub::BookReport {
                success: true,
                images_converted: i as usize,
                images_total: i as usize + 1,
                original_size: 4_000_000,
                optimized_size: 1_200_000,
                ..Default::default()
            };
            (format!("B{i}.epub"), report)
        })
        .collect();
    app_a.summary_open = true;
    // The card grows toward its height budget frame by frame; 20 frames settle it.
    let out = render(&ctx, &mut app_a, 20);
    let client = ctx.input(|i| i.content_rect());
    let card = card_height(&out, "Conversion summary", "Close");
    assert!(
        card <= client.height() + 1.0,
        "the card must not exceed the client height: card {card}, client {}",
        client.height()
    );
    assert!(
        card >= client.height() - 20.0,
        "a 50-book list should use the whole client height: card {card}, client {}",
        client.height()
    );
    let close = text_pos(&out, "Close").expect("Close button painted");
    assert!(
        close.0.y + close.1.y / 2.0 + 16.0 <= client.max.y,
        "Close must stay inside the window: y {}",
        close.0.y
    );
    // The visible head of the list is painted, the far end scrolls. Each name
    // cell is its own galley, so the head check matches the whole line ("B1" is
    // a prefix of B10…B19).
    let text = painted_text(&out);
    let lines: Vec<&str> = text.lines().collect();
    assert!(lines.contains(&"B1"), "the first book is visible");
    assert!(
        !lines.contains(&"B50"),
        "the tail of the batch stays below the scroll"
    );
}

#[test]
fn modal_cards_size_to_their_content() {
    let ctx = egui::Context::default();
    let mut app_a = app();
    app_a.settings_open = true;
    let out = render(&ctx, &mut app_a, 20);
    let client = ctx.input(|i| i.content_rect());
    let card = card_height(&out, "Settings", "Save");
    assert!(
        card < client.height() - 240.0,
        "the General tab is a server list plus three short field sections, not a full-height card: card {card}, client {}",
        client.height()
    );

    // The Conversion tab is a preset row plus eight checkbox rows.
    let out = render(&ctx, &mut app_a, 1);
    click(
        &ctx,
        &mut app_a,
        text_center(&out, "Conversion").expect("Conversion tab painted"),
    );
    let out = render(&ctx, &mut app_a, 20);
    let card = card_height(&out, "Settings", "Save");
    assert!(
        card < client.height() - 300.0,
        "the Conversion tab is two columns of eight toggles, not a full-height card: card {card}, client {}",
        client.height()
    );

    // The conversion progress popup reserves a fixed five-line block for the
    // book line and ellipsizes past it, so the card never resizes as the name
    // length varies.
    let ctx_b = egui::Context::default();
    let mut app_b = app();
    app_b.convert_active = true;
    app_b.convert_fraction = 0.35;
    app_b.convert_text = "Book 1/2 [A], step 7/20: images: 2/3 converted".to_string();
    let out_b = render(&ctx_b, &mut app_b, 20);
    let card_short = card_height(&out_b, "Converting", "Cancel conversion");

    let long_name = "L".repeat(2000);
    app_b.convert_text = format!("Book 1/2 [{long_name}], step 7/20: images: 2/3 converted");
    let out_b = render(&ctx_b, &mut app_b, 20);
    let card_long = card_height(&out_b, "Converting", "Cancel conversion");
    assert!(
        (card_short - card_long).abs() < 1.0,
        "the progress popup must keep its size across name lengths: short {card_short}, long {card_long}"
    );
    let text = painted_text(&out_b);
    assert!(
        text.contains('…'),
        "the over-long name is ellipsized:\n{text}"
    );
    assert!(
        !text.contains(long_name.as_str()),
        "the full long name must not paint:\n{text}"
    );

    // The new-folder prompt is one input row.
    let ctx_c = egui::Context::default();
    let mut app_c = app();
    app_c.new_folder_parent = "/Books".to_string();
    app_c.new_folder_open = true;
    let out_c = render(&ctx_c, &mut app_c, 20);
    let card_c = card_height(&out_c, "New folder in /Books", "Create");
    assert!(
        card_c < 250.0,
        "the folder prompt must size to its one input row: card {card_c}"
    );
}

/// The modal survives repeated open/close cycles: the card stays content-sized (never
/// growing into the window with the footer pushed off-screen), the fields stay focusable
/// and typable, the checkboxes keep toggling, and both close paths — Save and the ✕ —
/// keep working.
#[test]
fn open_close_cycles_keep_the_form_alive() {
    let ctx = egui::Context::default();
    let client = ctx.input(|i| i.content_rect().height());
    let mut app = app();
    // The gear button copies `cfg` into the draft every cycle, so the server lives
    // in `cfg`.
    app.cfg.servers = vec![ServerConfig {
        name: "Cfg".to_string(),
        base_url: String::new(),
        username: String::new(),
        password: String::new(),
    }];
    for i in 0..10 {
        let out = render(&ctx, &mut app, 3);
        click(
            &ctx,
            &mut app,
            gear_rect(&out).expect("gear button painted").center(),
        );
        let out = render(&ctx, &mut app, 4);
        assert!(app.settings_open, "cycle {i}: the modal opened");

        let card = card_rect(&out);
        assert!(
            card.height() < client - 300.0,
            "cycle {i}: the General card is content-sized, not window-filling: {:?}",
            card.size()
        );

        // The field paints its current text; an empty field paints its placeholder,
        // so the needle follows what the field shows this cycle.
        let needle = if app.settings_draft.servers[0].base_url.is_empty() {
            String::from("http://host:6060/api/v1/opds")
        } else {
            app.settings_draft.servers[0].base_url.clone()
        };
        let field = text_center(&out, &needle).expect("base_url field painted");
        click(&ctx, &mut app, field);
        assert!(
            ctx.memory(|m| m.focused()).is_some(),
            "cycle {i}: the click focused a widget"
        );
        if i == 0 {
            let before = app.settings_draft.servers[0].base_url.clone();
            type_text(&ctx, &mut app, "z");
            assert_eq!(
                app.settings_draft.servers[0].base_url,
                format!("{before}z"),
                "cycle {i}: typing lands in the focused field"
            );
        }

        // Save applies and closes; the next cycle opens a fresh modal.
        let out = render(&ctx, &mut app, 3);
        click(
            &ctx,
            &mut app,
            text_center(&out, "Save").expect("Save painted"),
        );
        assert!(!app.settings_open, "cycle {i}: Save closed the modal");
    }
}

/// The Conversion tab's sixteen toggles stay in two columns and clickable across
/// open/close cycles, and the header ✕ closes the modal every cycle.
#[test]
fn conversion_cycles_keep_the_checkboxes_alive() {
    let ctx = egui::Context::default();
    let client = ctx.input(|i| i.content_rect().height());
    let mut app = app();
    for i in 0..10 {
        app.settings_open = true;
        app.settings_opened_frame = app.frame;
        let out = render(&ctx, &mut app, 4);
        click(
            &ctx,
            &mut app,
            text_center(&out, "Conversion").expect("Conversion tab painted"),
        );
        let out = render(&ctx, &mut app, 4);
        let card = card_rect(&out);
        assert!(
            card.height() < client - 300.0,
            "cycle {i}: the Conversion card is content-sized, not window-filling: {:?}",
            card.size()
        );
        let was = app.settings_draft.optimize.grayscale;
        click(
            &ctx,
            &mut app,
            text_center(&out, "grayscale").expect("grayscale checkbox painted"),
        );
        render(&ctx, &mut app, 2);
        assert_eq!(
            app.settings_draft.optimize.grayscale, !was,
            "cycle {i}: the checkbox toggled"
        );

        let out = render(&ctx, &mut app, 4);
        let card = card_rect(&out);
        click(&ctx, &mut app, close_x_rect(&out, card).center());
        assert!(
            !app.settings_open,
            "cycle {i}: the close ✕ closed the modal"
        );
    }
}

/// The server list panel: clicking a name selects that entry and the right-hand
/// fields edit it; `+` appends, `−` removes the selection, `▲`/`▼` move it, and
/// Save applies the reordered list.
#[test]
fn server_list_selection_reorder_and_add_apply_on_save() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", tmp.path().join("config.toml")) };
    drain_startup(&mut rx);
    app.settings_open = true;
    app.settings_draft.servers = vec![
        ServerConfig {
            name: "Alpha".to_string(),
            base_url: "http://a/opds".to_string(),
            username: String::new(),
            password: String::new(),
        },
        ServerConfig {
            name: "Bravo".to_string(),
            base_url: "http://b/opds".to_string(),
            username: String::new(),
            password: String::new(),
        },
    ];
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 4);

    // The rows stack flush like the staging list: the pitch between the Alpha and
    // Bravo row labels is exactly one row height, no spacing gap.
    let alpha = text_center(&out, "Alpha").expect("first row painted");
    let bravo = text_center_lowest(&out, "Bravo").expect("second row painted");
    assert_eq!(
        bravo.y - alpha.y,
        xtesync::ui::ROW_HEIGHT,
        "server rows are directly adjacent"
    );

    // Clicking the second name selects it; the fields show its base_url text.
    click(
        &ctx,
        &mut app,
        text_center_lowest(&out, "Bravo").expect("server row painted"),
    );
    let out = render(&ctx, &mut app, 2);
    assert!(
        text_center(&out, "http://b/opds").is_some(),
        "the fields edit the clicked server"
    );

    // The selection is row 2, so ▲ swaps Bravo into the first slot.
    click(
        &ctx,
        &mut app,
        text_center_lowest(&out, "▲").expect("move buttons painted"),
    );
    let out = render(&ctx, &mut app, 2);
    assert_eq!(
        app.settings_draft.servers[0].name, "Bravo",
        "▲ moved the selection up"
    );

    // + appends and selects the new entry; − removes that selection.
    click(
        &ctx,
        &mut app,
        text_center(&out, "+").expect("add button painted"),
    );
    let out = render(&ctx, &mut app, 2);
    assert_eq!(app.settings_draft.servers.len(), 3, "+ appended a server");
    click(
        &ctx,
        &mut app,
        text_center_lowest(&out, "−").expect("remove button painted"),
    );
    let out = render(&ctx, &mut app, 2);
    assert_eq!(
        app.settings_draft.servers.len(),
        2,
        "− removed the added server"
    );

    click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("Save painted"),
    );
    assert_eq!(
        app.cfg.servers[0].name, "Bravo",
        "Save applied the reordered list"
    );
    // The last selected row is index 1 (+ appended at 2, − removed it, clamping
    // the selection back to 1), so Save makes that the queried server.
    assert_eq!(
        rx.try_recv().expect("apply"),
        Cmd::ApplyConfig(app.cfg.clone(), 1)
    );
}

#[test]
fn selecting_a_server_row_and_saving_makes_the_app_query_it() {
    let (tx, mut rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", tmp.path().join("config.toml")) };
    drain_startup(&mut rx);
    app.settings_open = true;
    app.settings_draft.servers = vec![
        ServerConfig {
            name: "Alpha".to_string(),
            base_url: "http://a/opds".to_string(),
            username: String::new(),
            password: String::new(),
        },
        ServerConfig {
            name: "Bravo".to_string(),
            base_url: "http://b/opds".to_string(),
            username: String::new(),
            password: String::new(),
        },
    ];
    let ctx = egui::Context::default();
    let out = render(&ctx, &mut app, 4);
    // Pick the second server in the list, then Save.
    click(
        &ctx,
        &mut app,
        text_center_lowest(&out, "Bravo").expect("second row painted"),
    );
    let out = render(&ctx, &mut app, 1);
    click(
        &ctx,
        &mut app,
        text_center(&out, "Save").expect("Save painted"),
    );

    assert_eq!(
        app.active_server, 1,
        "the row selected in Settings is active"
    );
    assert_eq!(
        rx.try_recv().expect("apply"),
        Cmd::ApplyConfig(app.cfg.clone(), 1),
        "the worker rebuilds for the selected server"
    );
    assert_eq!(rx.try_recv().expect("reload"), Cmd::LoadRoot);
}

#[test]
fn tmp_probe_live_size() {
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_ev_tx, ev_rx) = mpsc::channel(8);
    let mut app = App::new(tx, ev_rx, Config::default());
    let tmp = tempfile::TempDir::new().expect("tempdir");
    let _guard = CFG_ENV.lock().unwrap_or_else(|e| e.into_inner());
    unsafe { std::env::set_var("XTESYNC_CONFIG", tmp.path().join("config.toml")) };
    app.settings_open = true;
    for i in 0..6u32 {
        app.settings_draft.servers.push(ServerConfig {
            name: format!("S{i}"),
            base_url: format!("http://s{i}/opds"),
            username: String::new(),
            password: String::new(),
        });
    }
    let ctx = egui::Context::default();
    let mut out = egui::FullOutput::default();
    for _ in 0..6 {
        out = ctx.run(
            RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    Vec2::new(1676.0, 993.0),
                )),
                ..RawInput::default()
            },
            |ctx| app.render(ctx),
        );
    }
    for i in 0..6u32 {
        if let Some(p) = text_center(&out, &format!("S{i}")) {
            println!("S{i} at y {p:?}");
        }
    }
    let card = text_center(&out, "Save");
    println!("Save at {card:?}");
}
