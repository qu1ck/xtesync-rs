//! The staging and device panes: the upload batch, and the tree rows that pick the
//! upload destination, the download target, and expand a folder.

use crate::common::*;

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
