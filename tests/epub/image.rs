//! Generated-cover pixels: title/author layout, the frame rules and hatch, and
//! the device-level dither.

/// A generated cover canvas, before JPEG encoding.
fn cover_gray(
    title: &str,
    author: &str,
    w: u32,
    h: u32,
    levels: Option<&[u8]>,
) -> image::GrayImage {
    xtesync::epub::image::generate_cover_gray(title, author, w, h, levels)
}

/// Pixels darker than `thresh` inside the box `[x0,x1) x [y0,y1)`.
fn dark_count(img: &image::GrayImage, x0: u32, y0: u32, x1: u32, y1: u32, thresh: u8) -> u32 {
    let w = img.width() as usize;
    img.pixels()
        .enumerate()
        .filter(|(i, p)| {
            let x = i % w;
            let y = i / w;
            p[0] < thresh
                && (x as u32) >= x0
                && (x as u32) < x1
                && (y as u32) >= y0
                && (y as u32) < y1
        })
        .count() as u32
}

/// (min x, max x, min y, max y) of pixels darker than `thresh` in the box.
fn dark_bounds(
    img: &image::GrayImage,
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
    thresh: u8,
) -> (u32, u32, u32, u32) {
    let w = img.width() as usize;
    let mut r = (u32::MAX, 0, u32::MAX, 0);
    for (i, p) in img.pixels().enumerate() {
        if p[0] >= thresh {
            continue;
        }
        let x = (i % w) as u32;
        let y = (i / w) as u32;
        if x < x0 || x >= x1 || y < y0 || y >= y1 {
            continue;
        }
        r.0 = r.0.min(x);
        r.1 = r.1.max(x);
        r.2 = r.2.min(y);
        r.3 = r.3.max(y);
    }
    r
}

#[test]
fn cover_draws_title_top_and_author_bottom() {
    // Regression: `draw_line` once wrote the background value at every pixel the
    // rasterizer visited, so the last-drawn author erased the title.
    let img = cover_gray("The Way of Kings", "Brandon Sanderson", 480, 800, None);
    let title = dark_count(&img, 30, 30, 450, 400, 220);
    let author = dark_count(&img, 30, 400, 450, 770, 220);
    assert!(title > 200, "title pixels in the top half: {title}");
    assert!(author > 150, "author pixels in the bottom half: {author}");

    let t = dark_bounds(&img, 30, 30, 450, 400, 220);
    let a = dark_bounds(&img, 30, 400, 450, 770, 220);
    assert!(
        (t.0 + t.1) / 2 > 232 && (t.0 + t.1) / 2 < 248,
        "title center x {}",
        (t.0 + t.1) / 2
    );
    assert!(
        (a.0 + a.1) / 2 > 232 && (a.0 + a.1) / 2 < 248,
        "author center x {}",
        (a.0 + a.1) / 2
    );
    assert!(
        t.0 >= 38 && t.1 <= 441,
        "title x out of margin: {}..{}",
        t.0,
        t.1
    );
    assert!(
        t.2 >= 38 && t.3 < 400,
        "title y out of top half: {}..{}",
        t.2,
        t.3
    );
    assert!(
        a.0 >= 38 && a.1 <= 441,
        "author x out of margin: {}..{}",
        a.0,
        a.1
    );
    assert!(
        a.2 >= 400 && a.3 <= 769,
        "author y out of bottom half: {}..{}",
        a.2,
        a.3
    );
}

#[test]
fn cover_frame_has_rules_and_cross_hatch() {
    let img = cover_gray("Dracula", "Bram Stoker", 480, 800, None);
    let w = img.width();
    let h = img.height();
    let px = |x: u32, y: u32| img.get_pixel(x, y).0[0];

    // Solid 2px outer rule at inset 5, on all four edges.
    for y in 5..7 {
        for x in 5..w - 5 {
            assert!(
                px(x, y) < 150,
                "top rule missing at ({x},{y}) val {}",
                px(x, y)
            );
            assert!(
                px(x, h - 1 - y) < 150,
                "bottom rule missing at ({x},{}) val {}",
                h - 1 - y,
                px(x, h - 1 - y)
            );
        }
    }
    for x in 5..7 {
        for y in 5..h - 5 {
            assert!(
                px(x, y) < 150,
                "left rule missing at ({x},{y}) val {}",
                px(x, y)
            );
            assert!(
                px(w - 1 - x, y) < 150,
                "right rule missing at ({}, {y}) val {}",
                w - 1 - x,
                px(w - 1 - x, y)
            );
        }
    }
    // Inner rule at inset 28.
    for y in 28..30 {
        for x in 28..w - 28 {
            assert!(
                px(x, y) < 150,
                "inner rule missing at ({x},{y}) val {}",
                px(x, y)
            );
        }
    }

    // Hatch band between the rules: light 190 diagonals, both directions.
    let hatch = dark_count(&img, 9, 9, w - 9, 27, 215);
    assert!(hatch > 400, "hatch pixels in the top band: {hatch}");
    let hatch_b = dark_count(&img, 9, h - 27, w - 9, h - 9, 215);
    assert!(hatch_b > 400, "hatch pixels in the bottom band: {hatch_b}");

    // Both diagonal families exist: in one band row, each family crosses every
    // 7px in its own arithmetic series (x+y ≡ 0 and x-y ≡ 0 mod 7).
    let y = 15;
    for family in [(1i32, 1i32), (1, -1)] {
        let hits: Vec<u32> = (9..w - 9)
            .filter(|x| {
                ((*x as i32) * family.0 + (y as i32) * family.1).rem_euclid(7) == 0
                    && px(*x, y) < 215
            })
            .collect();
        assert!(
            hits.len() > 40,
            "family {family:?} crossings in band row: {}",
            hits.len()
        );
        for pair in hits.windows(2) {
            assert_eq!(pair[1] - pair[0], 7, "family {family:?} pitch at y={y}");
        }
    }
}

#[test]
fn empty_author_leaves_the_bottom_half_blank() {
    let img = cover_gray("Short Story", "", 528, 792, None);
    assert_eq!((img.width(), img.height()), (528, 792));
    assert!(dark_count(&img, 30, 30, 498, 396, 220) > 100, "no title");
    assert_eq!(
        dark_count(&img, 30, 396, 498, 762, 220),
        0,
        "bottom half has dark pixels"
    );
}

#[test]
fn long_titles_shrink_to_fit_the_top_half() {
    let img = cover_gray(
        "A Very Long Title That Goes On And On For Many Lines Of Text",
        "Someone With A Long Name Too",
        480,
        800,
        None,
    );
    let t = dark_bounds(&img, 30, 30, 450, 400, 220);
    assert!(
        t.0 >= 38 && t.1 <= 441,
        "title x {}..{} outside margin",
        t.0,
        t.1
    );
    assert!(
        t.2 >= 38 && t.3 < 400,
        "title y {}..{} outside top half",
        t.2,
        t.3
    );
    let a = dark_bounds(&img, 30, 400, 450, 770, 220);
    assert!(
        a.0 >= 38 && a.1 <= 441 && a.2 >= 400 && a.3 <= 769,
        "author box {}..{},{}..{}",
        a.0,
        a.1,
        a.2,
        a.3
    );
    // A single oversized word fits inside the text margin at the minimum size.
    let img = cover_gray(
        "SinglewordTitleThatIsLongerThanTheLineWidth",
        "Author",
        480,
        800,
        None,
    );
    let t = dark_bounds(&img, 30, 30, 450, 400, 220);
    assert!(t.0 >= 38 && t.1 <= 441, "word x {}..{} overflows", t.0, t.1);
}

#[test]
fn dithered_cover_uses_only_device_levels() {
    let levels = &xtesync::epub::image::GRAY_LEVELS;
    let img = cover_gray("Dracula", "Bram Stoker", 480, 800, Some(levels));
    for p in img.pixels() {
        assert!(
            levels.contains(&p[0]),
            "pixel {} off the 4-level palette",
            p[0]
        );
    }
    // The black title core survives the dither.
    let black = dark_count(&img, 30, 30, 450, 400, 10);
    assert!(black > 100, "black title pixels after dither: {black}");
}
