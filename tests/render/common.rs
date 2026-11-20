//! The shared harness: fixture builders, the headless render helpers, and the
//! pointer/key plumbing every area module drives the app with.

pub use egui::{RawInput, Vec2};
pub use tokio::sync::mpsc;
pub use xtesync::app::{App, Cmd, Ev, SettingsTab, StagedFile};
pub use xtesync::config::Config;
pub use xtesync::device::{DeviceStatus, FileEntry};
pub use xtesync::opds::{Entry, Link, Nav, Shelf};

pub static CFG_ENV: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn book(title: &str, author: &str) -> Entry {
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

pub fn book_html(title: &str, author: &str, html: &str) -> Entry {
    let mut e = book(title, author);
    e.summary = html.to_string();
    e
}

pub fn book_with_cover(title: &str, author: &str) -> Entry {
    let mut e = book(title, author);
    e.links.push(Link {
        rel: "http://opds-spec.org/image/thumbnail".to_string(),
        href: format!("http://opds.local/covers/{title}.jpg"),
        mime: "image/jpeg".to_string(),
        title: String::new(),
    });
    e
}

pub fn status() -> DeviceStatus {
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

pub fn app() -> App {
    let (tx, _rx) = mpsc::unbounded_channel();
    let (_tx, rx) = mpsc::channel(8);
    App::new(tx, rx, Config::default())
}

pub fn rendered_text_frames(app: &mut App, frames: usize) -> String {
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

pub fn rendered_text(app: &mut App) -> String {
    rendered_text_frames(app, 1)
}

pub fn text_rects(app: &mut App, frames: usize) -> Vec<(egui::Rect, String, usize)> {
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

pub fn text_center(out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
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

pub fn text_center_rightmost(out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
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

pub fn text_center_lowest(out: &egui::FullOutput, needle: &str) -> Option<egui::Pos2> {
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

pub fn text_pos(out: &egui::FullOutput, needle: &str) -> Option<(egui::Pos2, egui::Vec2)> {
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

pub fn render(ctx: &egui::Context, app: &mut App, frames: usize) -> egui::FullOutput {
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

pub fn painted_text(out: &egui::FullOutput) -> String {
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

/// Every painted text shape in a rendered frame, with its absolute rect and row count.
/// `galley.rect` is layout-local, so the rect is rebuilt from the shape's `pos` plus the
/// galley size. Reads the `FullOutput` of a `render`/`click` on one context, so a modal
/// keeps the context it opened in (`text_rects` builds a fresh context and shows only the
/// main window).
pub fn text_rects_out(out: &egui::FullOutput) -> Vec<(egui::Rect, String, usize)> {
    out.shapes
        .iter()
        .filter_map(|c| {
            if let egui::epaint::Shape::Text(t) = &c.shape {
                let rect = egui::Rect::from_min_size(t.pos, t.galley.rect.size());
                Some((rect, t.galley.text().to_string(), t.galley.rows.len()))
            } else {
                None
            }
        })
        .collect()
}

/// The height of a modal card in a rendered frame, measured from its title label to the
/// bottom of the footer button row, plus the 24 px padding arma paints on each side. The
/// card's rounded frame is not a painted shape the harness can single out, so the card is
/// bracketed by the texts that open and close it. When a label appears twice on screen
/// (the top bar's `Settings`), the occurrence nearest the footer is the modal's. The card
/// grows toward its height budget frame by frame, so render enough frames to settle it.
pub fn card_height(out: &egui::FullOutput, title: &str, footer: &str) -> f32 {
    let button = text_pos(out, footer).unwrap_or_else(|| panic!("footer button {footer} painted"));
    let footer_center = button.0.y + button.1.y / 2.0;
    let title_rect = text_rects_out(out)
        .into_iter()
        .filter(|(_, text, _)| text == title)
        .min_by_key(|(rect, _, _)| ((rect.center().y - footer_center).abs() * 1000.0) as i32)
        .unwrap_or_else(|| panic!("modal title {title} painted"))
        .0;
    footer_center + 16.0 - title_rect.min.y + 48.0
}

pub fn click(ctx: &egui::Context, app: &mut App, pos: egui::Pos2) {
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

pub fn recv_cmd(rx: &mut mpsc::UnboundedReceiver<Cmd>) -> Cmd {
    loop {
        let cmd = rx.try_recv().expect("command");
        if !matches!(cmd, Cmd::CoversWanted(_)) {
            return cmd;
        }
    }
}

pub fn drain_startup(rx: &mut mpsc::UnboundedReceiver<Cmd>) {
    assert_eq!(rx.try_recv().expect("startup 1"), Cmd::LoadRoot);
    assert_eq!(rx.try_recv().expect("startup 2"), Cmd::RefreshDevice);
    assert_eq!(rx.try_recv().expect("startup 3"), Cmd::RescanStaging);
}

pub fn author_entry(name: &str) -> Entry {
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

pub fn device_root(app: &mut App) {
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

pub fn dev_dir(name: &str) -> FileEntry {
    FileEntry {
        name: name.to_string(),
        size: 0,
        is_directory: true,
        is_epub: false,
    }
}

pub fn dev_file(name: &str) -> FileEntry {
    FileEntry {
        name: name.to_string(),
        size: 1,
        is_directory: false,
        is_epub: true,
    }
}

pub fn press_separator(ctx: &egui::Context, app: &mut App, from: egui::Pos2, to: egui::Pos2) {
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

pub fn release_separator(ctx: &egui::Context, app: &mut App, at: egui::Pos2) {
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

pub fn drag_separator(ctx: &egui::Context, app: &mut App, x: f32, dx: f32) {
    let from = egui::Pos2::new(x, 500.0);
    let to = egui::Pos2::new(x + dx, 500.0);
    press_separator(ctx, app, from, to);
    release_separator(ctx, app, to);
}
