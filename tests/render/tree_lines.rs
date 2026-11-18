//! The device tree's connector lines: trunks centred under their parent boxes and
//! ending at the last child row.

use crate::common::*;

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
