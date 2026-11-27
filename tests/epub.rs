//! End-to-end and unit tests for the ported epubkit pipeline: a fixture book that
//! hits every step, the DRM gate, the X3 preset, the all-steps-off passthrough, and
//! the byte-identical expectations for the smaller cleaners.
use std::path::Path;
use tempfile::TempDir;
use xtesync::config::OptimizeConfig;
use xtesync::epub;
use xtesync::mock::fixtures;

fn entry_names(path: &Path) -> Vec<String> {
    let file = std::fs::File::open(path).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    (0..archive.len())
        .map(|i| archive.by_index(i).unwrap().name().to_string())
        .collect()
}

fn entry_text(path: &Path, name: &str) -> String {
    let file = std::fs::File::open(path).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let mut f = archive.by_name(name).unwrap();
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut f, &mut data).unwrap();
    String::from_utf8(data).unwrap()
}

fn decode_size(path: &Path, name: &str) -> (u32, u32) {
    let file = std::fs::File::open(path).unwrap();
    let mut archive = zip::ZipArchive::new(file).unwrap();
    let mut f = archive.by_name(name).unwrap();
    let mut data = Vec::new();
    std::io::Read::read_to_end(&mut f, &mut data).unwrap();
    let img = image::load_from_memory(&data).unwrap();
    (img.width(), img.height())
}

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
fn pipeline_runs_every_step_on_x4() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.epub");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::rich_epub()).unwrap();

    let report = epub::optimize(&input, &output, &OptimizeConfig::default(), (1, 1), None).unwrap();
    println!("{report:?}");
    assert!(report.success, "pipeline failed: {}", report.error);
    assert_eq!(report.output_name, "The Sample Book");
    assert!(
        report.images_converted >= 3,
        "formats: {:?}",
        report.formats
    );
    assert!(report.fonts_removed >= 1);
    assert!(report.css_rules_removed > 0);
    assert!(report.metadata_stripped > 0);
    assert!(report.whitespace_cleaned > 0);
    assert!(report.attrs_stripped > 0);
    assert!(report.text_fixes_total > 0);
    assert!(!report.toc_status.is_empty());
    assert!(!report.cover_generated);
    assert!(report.optimized_size < report.original_size);

    let names = entry_names(&output);
    assert_eq!(names[0], "mimetype");
    assert_eq!(names[1], "META-INF/container.xml");
    // PNGs became JPEGs, the font file is gone.
    assert!(names.contains(&"OEBPS/cover.jpg".to_string()));
    assert!(names.contains(&"OEBPS/gray.jpg".to_string()));
    assert!(!names.contains(&"OEBPS/cover.png".to_string()));
    assert!(!names.contains(&"OEBPS/gray.png".to_string()));
    assert!(!names.contains(&"OEBPS/font.otf".to_string()));
    assert!(names.contains(&"OEBPS/color.jpg".to_string()));

    // The cover is resized into the X4 display.
    let (w, h) = decode_size(&output, "OEBPS/cover.jpg");
    assert!(w <= 480 && h <= 800, "cover {w}x{h} exceeds X4");

    let opf = entry_text(&output, "OEBPS/content.opf");
    assert!(opf.contains("cover.jpg") && opf.contains("gray.jpg"));
    assert!(!opf.contains("font.otf"));
    for store_meta in [
        "calibre:rating",
        "calibre:user_metadata",
        "ibooks:version",
        "amazon:asin",
        "kindle:position",
        "Sigil version",
        "dtb:uid",
    ] {
        assert!(
            !opf.contains(store_meta),
            "store meta {store_meta} survived"
        );
    }
    assert!(opf.contains("The Sample Book"));
    assert!(opf.contains("My Series"));

    let chapter = entry_text(&output, "OEBPS/chapter1.xhtml");
    // epubkit strips data-*/aria-/epub: prefixes and the literal list, keeps the
    // rest (style, align, ... render fine on e-ink).
    for cruft in ["data-custom", "role=", "tabindex", "class=\"pagebreak\""] {
        assert!(!chapter.contains(cruft), "decorative {cruft} survived");
    }
    // epubkit keeps the first of a streak of empty elements.
    assert_eq!(chapter.matches("class=\"empty\"").count(), 1);
    assert!(!chapter.contains("&nbsp;"));
    assert!(chapter.contains("First paragraph with leading spaces."));
    assert!(chapter.contains("Second paragraph"));
    // Smart quotes normalized to ASCII, straight quotes present.
    assert!(!chapter.contains('\u{201C}'));
    assert!(chapter.contains("\"quoted\""));
    // The first heading gets the chapter page break.
    assert!(chapter.contains("page-break"));

    let css = entry_text(&output, "OEBPS/style.css");
    // @font-face goes with the font step; unused selectors go with the CSS step.
    // Used rules keep every declaration (epubkit strips selectors, not properties).
    for cruft in ["@font-face", ".box", ".anim", ".unused-rule"] {
        assert!(!css.contains(cruft), "css cruft {cruft} survived");
    }
    assert!(css.contains("h1"));
    assert!(css.contains("p.drop"));
    assert!(css.contains("margin: 0"));
    assert!(css.contains("text-indent: 1em"));

    // TOC: the NCX is validated against the manifest; the nav file is not rewritten.
    let toc = entry_text(&output, "OEBPS/toc.xhtml");
    assert!(toc.contains("nav"));
    assert!(toc.contains("Chapter One"));
    assert_eq!(report.toc_status, "TOC is valid");
}

#[test]
fn fb2_input_becomes_a_valid_epub() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.fb2");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::fb2_book()).unwrap();

    let report = epub::optimize(&input, &output, &OptimizeConfig::default(), (1, 1), None).unwrap();
    println!("{report:?}");
    assert!(report.success, "fb2 pipeline failed: {}", report.error);
    assert_eq!(report.output_name, "Fb2 Fixture");
    // The fixture declares a `coverpage`, so the book's own cover is kept and
    // step 8 generates nothing.
    assert!(!report.cover_generated, "generated cover over the fb2 one");
    assert!(
        report.images_converted >= 1,
        "formats: {:?}",
        report.formats
    );

    let names = entry_names(&output);
    for want in [
        "mimetype",
        "META-INF/container.xml",
        "content.opf",
        "styles.css",
        "toc.ncx",
        "images/cover.jpg",
        "chapter-1.xhtml",
        "chapter-2.xhtml",
        "chapter-3.xhtml",
        "chapter-4.xhtml",
        "chapter-5.xhtml",
    ] {
        assert!(
            names.contains(&want.to_string()),
            "missing {want}: {names:?}"
        );
    }

    let opf = entry_text(&output, "content.opf");
    // Meta comes from the shape real exports use: `book-title` under
    // `title-info`, a plain-text `genre`, `document-info/id`, `sequence` in
    // `title-info`.
    assert!(opf.contains("Fb2 Fixture"), "opf title: {opf}");
    assert!(opf.contains("science fiction"), "opf genre: {opf}");
    assert!(
        opf.contains("urn:uuid:fb2-fixture"),
        "opf identifier: {opf}"
    );
    assert!(opf.contains("content=\"Mock Series\""), "opf series: {opf}");
    // fb2 2.0 `publish-info` carries a plain-text publisher.
    assert!(opf.contains("Mock Press"), "opf publisher: {opf}");
    assert!(opf.contains(">1956<"), "opf year: {opf}");
    // The coverpage image is the EPUB cover: `properties="cover-image"` is what
    // the metadata step reads, and step 9 repoints its href to the converted JPEG.
    assert!(
        opf.contains("properties=\"cover-image\""),
        "opf cover: {opf}"
    );
    assert!(
        opf.contains("href=\"images/cover.jpg\""),
        "opf cover href: {opf}"
    );

    // A body-level block wrapper becomes a div; `span` around a `p` is invalid.
    let ch1 = entry_text(&output, "chapter-1.xhtml");
    assert!(
        ch1.contains("<div class=\"title\"><p>Title page</p></div>"),
        "title page: {ch1}"
    );

    let ch2 = entry_text(&output, "chapter-2.xhtml");
    assert!(ch2.contains("First paragraph."), "chapter 2: {ch2}");
    // fb2's `style` attribute becomes a CSS class, `strong` becomes `b`.
    assert!(ch2.contains("class=\"epigraph\""), "chapter 2: {ch2}");
    assert!(ch2.contains("<b>bold</b>"), "chapter 2: {ch2}");
    assert!(ch2.contains("<h1>Chapter One</h1>"), "chapter 2: {ch2}");
    // `href="#cover.png"` resolves to the binary's zip key, renamed with the image.
    assert!(
        ch2.contains("src=\"images/cover.jpg\""),
        "chapter 2 image: {ch2}"
    );

    let ch3 = entry_text(&output, "chapter-3.xhtml");
    // A section nested inside a chapter (depth 1) is its own chapter file with
    // an `h1`, so the generated TOC lists it.
    let ch4 = entry_text(&output, "chapter-4.xhtml");
    assert!(ch4.contains("<h1>Nested</h1>"), "nested chapter: {ch4}");
    assert!(ch4.contains("Nested text."), "nested chapter: {ch4}");
    // A `***` section title becomes a numbered chapter, so the TOC is navigable.
    let ch5 = entry_text(&output, "chapter-5.xhtml");
    assert!(
        ch5.contains("<h1>Chapter 5</h1>"),
        "punctuation chapter: {ch5}"
    );
    assert!(
        ch5.contains("Punctuation chapter."),
        "punctuation chapter: {ch5}"
    );
    // Each fb2 verse line stays its own paragraph, and the poem keeps its
    // attribution.
    assert!(
        ch3.contains("<p class=\"v\">Line one</p>"),
        "chapter 3 verse: {ch3}"
    );
    assert!(
        ch3.contains("class=\"text-author\""),
        "chapter 3 attribution: {ch3}"
    );
    assert!(ch3.contains("Line one"), "chapter 3: {ch3}");

    // The TOC is generated from the spine chapters by step 17.
    let ncx = entry_text(&output, "toc.ncx");
    assert!(
        ncx.contains("Chapter One") && ncx.contains("Chapter Two"),
        "toc: {ncx}"
    );
}

#[test]
fn fb2_in_windows1251_decodes_to_utf8() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.fb2");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::fb2_book_windows1251()).unwrap();

    let report = epub::optimize(&input, &output, &OptimizeConfig::default(), (1, 1), None).unwrap();
    assert!(report.success, "windows-1251 fb2 failed: {}", report.error);
    // The declared encoding is converted, so Cyrillic reaches the OPF and the
    // title-derived name is not mojibake.
    let opf = entry_text(&output, "content.opf");
    assert!(opf.contains("Покоритель"), "opf title: {opf}");
    assert_eq!(report.output_name, "Покоритель");
    let ch2 = entry_text(&output, "chapter-2.xhtml");
    assert!(ch2.contains("First paragraph."), "chapter 2: {ch2}");
}

#[test]
fn x3_preset_resizes_to_528x792() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.epub");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::rich_epub()).unwrap();

    let cfg = OptimizeConfig {
        device: "x3".to_string(),
        ..OptimizeConfig::default()
    };
    let report = epub::optimize(&input, &output, &cfg, (1, 1), None).unwrap();
    assert!(report.success, "pipeline failed: {}", report.error);
    let (w, h) = decode_size(&output, "OEBPS/cover.jpg");
    assert!(w <= 528 && h <= 792, "cover {w}x{h} exceeds X3");
}

#[test]
fn all_steps_off_is_a_passthrough() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.epub");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::rich_epub()).unwrap();

    let cfg = OptimizeConfig {
        device: "x4".to_string(),
        images: false,
        grayscale: false,
        dither: false,
        quantize: false,
        contrast: false,
        light_novel: false,
        strip_attrs: false,
        unused_css: false,
        fonts: false,
        whitespace: false,
        text_cleanup: false,
        normalize_quotes: false,
        generate_cover: false,
        svg_cover: false,
        clean_metadata: false,
        fix_toc: false,
    };
    let report = epub::optimize(&input, &output, &cfg, (1, 1), None).unwrap();
    assert!(report.success, "pipeline failed: {}", report.error);
    assert_eq!(report.images_converted, 0);
    assert_eq!(report.fonts_removed, 0);
    assert_eq!(report.css_rules_removed, 0);
    assert_eq!(report.metadata_stripped, 0);
    assert_eq!(report.attrs_stripped, 0);

    let names = entry_names(&output);
    assert!(names.contains(&"OEBPS/cover.png".to_string()));
    assert!(names.contains(&"OEBPS/font.otf".to_string()));
    let chapter = entry_text(&output, "OEBPS/chapter1.xhtml");
    assert!(chapter.contains("style="));
    // The re-serialization keeps the entity-decoded nbsp byte.
    assert!(chapter.contains('\u{a0}'));
    let css = entry_text(&output, "OEBPS/style.css");
    assert!(css.contains("@font-face"));
}

#[test]
fn drm_book_stops_the_pipeline() {
    let mut files = fixtures::rich_epub_files();
    files.push((
        "META-INF/encryption.xml".to_string(),
        b"<?xml version=\"1.0\"?><enc:recrypt name=\"AllFiles\" xmlns:enc=\"http://www.w3.org/2001/07/epub/encryption/\"><enc:algorithm identifier=\"http://www.w3.org/2001/04/xmlenc#rsa-oaep\"></enc:algorithm><enc:file-list><enc:file full-path=\"OEBPS/chapter1.xhtml\"/></enc:file-list></enc:recrypt>".to_vec(),
    ));
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.epub");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::zip_store(&refs)).unwrap();

    let report = epub::optimize(&input, &output, &OptimizeConfig::default(), (1, 1), None).unwrap();
    assert!(!report.success);
    assert!(report.error.contains("DRM"), "error: {}", report.error);
    assert!(!output.exists(), "output written for a DRM book");
}

#[test]
fn font_obfuscation_alone_is_not_drm() {
    let mut files = fixtures::rich_epub_files();
    files.push((
        "META-INF/encryption.xml".to_string(),
        b"<?xml version=\"1.0\"?><enc:EncryptedData xmlns:enc=\"http://www.w3.org/2001/04/xmlenc#\"><enc:EncryptionMethod Algorithm=\"http://www.idpf.org/2008/embedding\"/><enc:CipherData><enc:CipherReference URI=\"OEBPS/font.otf\"/></enc:CipherData></enc:EncryptedData>".to_vec(),
    ));
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.epub");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::zip_store(&refs)).unwrap();

    let report = epub::optimize(&input, &output, &OptimizeConfig::default(), (1, 1), None).unwrap();
    assert!(
        report.success,
        "obfuscated font rejected as DRM: {}",
        report.error
    );
}

#[test]
fn missing_cover_is_generated() {
    let mut files = fixtures::rich_epub_files();
    files.retain(|(k, _)| k != "OEBPS/cover.png");
    let opf = files
        .iter_mut()
        .find(|(k, _)| k == "OEBPS/content.opf")
        .unwrap();
    opf.1 = String::from_utf8_lossy(&opf.1)
        .replace(
            "<item id=\"cover\" href=\"cover.png\" media-type=\"image/png\"/>",
            "",
        )
        .replace("<meta name=\"cover\" content=\"cover.png\"/>", "")
        .into_bytes();
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.epub");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::zip_store(&refs)).unwrap();

    let report = epub::optimize(&input, &output, &OptimizeConfig::default(), (1, 1), None).unwrap();
    assert!(report.success, "pipeline failed: {}", report.error);
    assert!(report.cover_generated, "no cover generated");
    let names = entry_names(&output);
    assert!(names.contains(&"OEBPS/images/cover_generated.jpg".to_string()));
    let (w, h) = decode_size(&output, "OEBPS/images/cover_generated.jpg");
    assert_eq!((w, h), (480, 800));
    let opf = entry_text(&output, "OEBPS/content.opf");
    assert!(opf.contains("images/cover_generated.jpg"));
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

#[test]
fn os_artifacts_are_dropped() {
    let mut files = fixtures::rich_epub_files();
    files.push(("OEBPS/.DS_Store".to_string(), b"mac".to_vec()));
    files.push(("._.DS_Store".to_string(), b"mac".to_vec()));
    files.push(("__MACOSX/chapter1.xml".to_string(), b"mac".to_vec()));
    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.epub");
    let output = dir.path().join("out.epub");
    std::fs::write(&input, fixtures::zip_store(&refs)).unwrap();

    let report = epub::optimize(&input, &output, &OptimizeConfig::default(), (1, 1), None).unwrap();
    assert_eq!(report.os_artifacts_removed, 3);
    let names = entry_names(&output);
    assert!(
        !names
            .iter()
            .any(|n| n.contains("__MACOSX") || n.contains("._"))
    );
    assert!(!names.contains(&"OEBPS/.gitkeep".to_string()));
}

#[test]
fn format_filename_strips_unsafe_chars() {
    assert_eq!(
        epub::metadata::format_filename("The Sample Book"),
        "The Sample Book"
    );
    assert_eq!(epub::metadata::format_filename("A:B*C?/D"), "ABCD");
    assert_eq!(epub::metadata::format_filename("   "), "book");
}

#[test]
fn smart_quotes_normalize() {
    let bytes = b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>\xe2\x80\x9chello\xe2\x80\x9d \xe2\x80\x98x\xe2\x80\x99</p></body></html>";
    let mut root = epub::dom::parse_xml(bytes).unwrap();
    let report = epub::text_cleaner::clean_text(&mut root, true);
    assert!(report.quotes > 0);
    let out = epub::dom::serialize(&root);
    assert!(out.contains("\"hello\""));
    assert!(!out.contains('\u{201C}'));
}

#[test]
fn strip_store_metadata_keeps_title_and_series() {
    let opf = fixtures::rich_epub_files()
        .into_iter()
        .find(|(k, _)| k == "OEBPS/content.opf")
        .unwrap()
        .1;
    let mut root = epub::dom::parse_xml(&opf).unwrap();
    let stripped = epub::metadata::strip_store_metadata(&mut root);
    assert_eq!(stripped, 7);
    let text = epub::dom::serialize(&root);
    assert!(text.contains("The Sample Book") && text.contains("Ann Author"));
    assert!(text.contains("My Series"));
}

#[test]
fn svg_cover_wrapper_is_replaced() {
    let opf_bytes = b"<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"3.0\"><manifest><item id=\"c\" href=\"cover.svg\" media-type=\"image/svg+xml\" properties=\"cover-image\"/></manifest><spine><itemref idref=\"c\"/></spine></package>";
    let root = epub::dom::parse_xml(opf_bytes).unwrap();
    let mut entries = std::collections::BTreeMap::new();
    entries.insert(
        "OEBPS/cover.svg".to_string(),
        b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body><svg xmlns=\"http://www.w3.org/2000/svg\" width=\"480\" height=\"800\"><image href=\"real.png\" width=\"480\" height=\"800\"/></svg></body></html>".to_vec(),
    );
    entries.insert("OEBPS/real.png".to_string(), fixtures::cover_bytes(8, 8, 1));
    let fixed = epub::structure::fix_svg_covers(&root, &mut entries, "OEBPS");
    assert_eq!(fixed, 1);
    let svg = String::from_utf8(entries["OEBPS/cover.svg"].clone()).unwrap();
    assert!(svg.contains("<img src=\"real.png\""));
    assert!(!svg.contains("<svg"));
}

#[test]
fn decorative_attributes_and_whitespace_are_cleaned() {
    let bytes = b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p style=\"color:red\" align=\"center\" data-x=\"1\" role=\"plain\" class=\"keep\">\xc2\xa0\xc2\xa0text\xc2\xa0</p><p class=\"empty\"></p><p class=\"empty\"></p></body></html>";
    let mut root = epub::dom::parse_xml(bytes).unwrap();
    let attrs = epub::html_cleaner::strip_unnecessary_attributes(&mut root);
    assert!(attrs >= 2);
    let ws = epub::html_cleaner::normalize_whitespace(&mut root);
    assert_eq!(ws, 1);
    epub::text_cleaner::clean_text(&mut root, true);
    let out = epub::dom::serialize(&root);
    assert!(!out.contains("data-x") && !out.contains("role="));
    assert!(out.contains("style=\"color:red\"") && out.contains("align=\"center\""));
    assert!(out.contains("class=\"keep\""));
    assert!(!out.contains('\u{a0}'));
    assert_eq!(out.matches("class=\"empty\"").count(), 1);
}

#[test]
fn empty_streak_before_last_child_is_flushed_safely() {
    // Crash repro: a streak of empty p/divs ends at the node's LAST child, a
    // non-empty element the walk descends into. The local flush shrinks the
    // children, so the walk must re-aim at the current element's new index
    // (i - local_count), not i - local_count + 1.
    let bytes = b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body><div><p class=\"e\"></p><p class=\"e\"></p><div><span>x</span></div></div></body></html>";
    let mut root = epub::dom::parse_xml(bytes).unwrap();
    let ws = epub::html_cleaner::normalize_whitespace(&mut root);
    assert_eq!(ws, 1);
    let out = epub::dom::serialize(&root);
    assert_eq!(out.matches("class=\"e\"").count(), 1);
    assert!(out.contains("<span>x</span>"));
}

#[test]
fn streaks_span_images_and_parents_like_tree_iter() {
    // Python's empty_streak is one flat list over tree.iter(): a non-p/div
    // element (img, span, text) does NOT end the streak, a non-empty p/div
    // does, and streak entries from different parents flush together.
    let bytes = b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p class=\"a\"></p>tail1<p class=\"b\"></p><img src=\"x.png\"/><p class=\"c\">tail2</p>tail3<p class=\"d\"></p></body></html>";
    let mut root = epub::dom::parse_xml(bytes).unwrap();
    let ws = epub::html_cleaner::normalize_whitespace(&mut root);
    // streak: a, b, d; c is non-empty (has text) and flushes: b removed, its
    // tail1... b's tail is appended to a's tail. At the end, streak [d] alone
    // flushes as a single.
    assert_eq!(ws, 1);
    let out = epub::dom::serialize(&root);
    assert!(out.contains("tail1") && out.contains("tail3"));
    assert_eq!(out.matches("class=\"a\"").count(), 1);
    assert_eq!(out.matches("class=\"b\"").count(), 0);
    assert_eq!(out.matches("class=\"c\"").count(), 1);
    assert_eq!(out.matches("class=\"d\"").count(), 1);

    // Cross-parent streak: empties under div A and div B are one streak; the
    // first kept is A's, B's extras go.
    let bytes2 = b"<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body><div><p class=\"e\"></p><span>s</span></div><div><p class=\"e\"></p><p class=\"e\"></p></div></body></html>";
    let mut root2 = epub::dom::parse_xml(bytes2).unwrap();
    let ws2 = epub::html_cleaner::normalize_whitespace(&mut root2);
    // pre-order: divA non-empty (clear), p(e) -> streak, divB non-empty ->
    // flush [p] as single, then p, p in divB -> streak -> end flush removes
    // the last p only.
    assert_eq!(ws2, 1);
    let out2 = epub::dom::serialize(&root2);
    assert_eq!(out2.matches("class=\"e\"").count(), 2);
    assert!(out2.contains("<span>s</span>"));
}

#[test]
fn epub2_cover_meta_after_calibre_is_detected() {
    // The Wedding Date Affair layout: calibre meta comes first, the cover meta
    // is the second one; the content is a manifest id, not a href.
    let opf_bytes = b"<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"2.0\"><metadata><meta name=\"calibre:timestamp\" content=\"2023\"/><meta name=\"cover\" content=\"cover\"/></metadata><manifest><item id=\"cover\" href=\"images/00002.jpeg\" media-type=\"image/jpeg\"/><item id=\"c1\" href=\"text/part0000.html\" media-type=\"application/xhtml+xml\"/></manifest></package>";
    let root = epub::dom::parse_xml(opf_bytes).unwrap();
    let meta = epub::metadata::extract_metadata(&root);
    assert_eq!(meta.cover, "images/00002.jpeg");

    // Strategy 3: no cover meta, an item with "cover" in the id.
    let opf_bytes = b"<?xml version=\"1.0\"?><package xmlns=\"http://www.idpf.org/2007/opf\" version=\"2.0\"><metadata><dc:title xmlns:dc=\"http://purl.org/dc/elements/1.1/\">T</dc:title></metadata><manifest><item id=\"CoverImage\" href=\"cover.jpg\" media-type=\"image/jpeg\"/></manifest></package>";
    let root = epub::dom::parse_xml(opf_bytes).unwrap();
    let meta = epub::metadata::extract_metadata(&root);
    assert_eq!(meta.cover, "cover.jpg");
}

#[test]
fn unused_css_rules_go_used_and_at_rules_stay() {
    let css = "p { color: red; margin: 0 } .used { letter-spacing: 1px; line-height: 1.2em } .unused { font-weight: bold } #gone { text-align: center } @font-face { font-family: 'X'; src: url(f.otf) }";
    let classes = ["used".to_string()];
    let ids: Vec<String> = Vec::new();
    let tags = ["p".to_string()];
    let (out, removed) = epub::css::remove_unused_css(css, &classes, &ids, &tags);
    assert_eq!(removed, 2);
    assert!(!out.contains(".unused") && !out.contains("#gone"));
    // epubkit keeps all declarations of rules that are used, and at-rules.
    assert!(out.contains("color: red") && out.contains("letter-spacing: 1px"));
    assert!(out.contains("margin: 0") && out.contains("line-height: 1.2em"));
    assert!(out.contains(".used"));
}

#[test]
fn smoke_real_books_optimize() {
    // Real-world EPUB3 books (Standard Ebooks editions). The html_cleaner
    // streak crash was hit by a real book, not the fixture, so the pipeline
    // must run end to end on these: open via container.xml, no panic, every
    // image fits the X4 box, the repacked zip is valid, and the book shrinks.
    let tmp = TempDir::new().unwrap();
    for book in ["frankenstein", "dracula"] {
        let input = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(format!("{book}.epub"));
        let out = tmp.path().join(format!("{book}.optimized.epub"));
        let report = epub::optimize(&input, &out, &OptimizeConfig::default(), (1, 2), None)
            .unwrap_or_else(|e| panic!("{book}: {e}"));
        assert!(report.success, "{book}: {}", report.error);
        assert!(
            report.images_total >= 1 && report.images_converted >= 1,
            "{book}: no images converted"
        );
        assert!(
            report.optimized_size < report.original_size,
            "{book}: no size win"
        );
        let names = entry_names(&out);
        assert!(names.contains(&"META-INF/container.xml".to_string()));
        for name in &names {
            if name.ends_with(".jpg") {
                let (w, h) = decode_size(&out, name);
                assert!(
                    w <= 480 && h <= 800,
                    "{book}: {name} is {w}x{h}, beyond the X4 box"
                );
            }
        }
        let file = std::fs::File::open(&out).unwrap();
        let mut archive = zip::ZipArchive::new(file).unwrap();
        let first = archive.by_index(0).unwrap();
        assert_eq!(first.name(), "mimetype");
        assert_eq!(first.compression(), zip::CompressionMethod::Stored);
    }
}

/// `images/img.png` and `images/img.jpeg` both want `images/img.jpg`; the second
/// keeps the stem and takes a numbering suffix, both files survive, and the two
/// `<img>` references end up pointing at the two distinct outputs.
#[test]
fn colliding_image_stems_are_renumbered() {
    let dir = TempDir::new().unwrap();
    let input = dir.path().join("book.epub");
    let output = dir.path().join("out.epub");

    let mut png_bytes = Vec::new();
    image::ImageBuffer::from_pixel(300, 300, image::Rgb([255u8, 0, 0]))
        .write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            image::ImageFormat::Png,
        )
        .unwrap();
    let mut jpeg_bytes = Vec::new();
    image::ImageBuffer::from_pixel(200, 200, image::Rgb([0u8, 255, 0]))
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg_bytes),
            image::ImageFormat::Jpeg,
        )
        .unwrap();

    let mut files: Vec<(String, Vec<u8>)> = fixtures::rich_epub_files();
    for f in &mut files {
        match f.0.as_str() {
            "OEBPS/content.opf" => {
                f.1 = String::from_utf8_lossy(&f.1)
                    .replace(
                        "</manifest>",
                        "<item id=\"t1\" href=\"images/img.png\" media-type=\"image/png\"/>\
                         <item id=\"t2\" href=\"images/img.jpeg\" media-type=\"image/jpeg\"/>\
                         </manifest>",
                    )
                    .into_bytes();
            }
            "OEBPS/chapter1.xhtml" => {
                f.1 = String::from_utf8_lossy(&f.1)
                    .replace(
                        "</body>",
                        "<img src=\"images/img.png\"/><img src=\"images/img.jpeg\"/></body>",
                    )
                    .into_bytes();
            }
            _ => {}
        }
    }
    files.push(("OEBPS/images/img.png".to_string(), png_bytes));
    files.push(("OEBPS/images/img.jpeg".to_string(), jpeg_bytes));

    let refs: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(k, v)| (k.as_str(), v.as_slice()))
        .collect();
    std::fs::write(&input, fixtures::zip_store(&refs)).unwrap();

    let report = epub::optimize(&input, &output, &OptimizeConfig::default(), (1, 1), None).unwrap();
    assert!(report.success, "pipeline failed: {}", report.error);

    let names = entry_names(&output);
    assert!(
        names.contains(&"OEBPS/images/img.jpg".to_string()),
        "first stem output missing: {names:?}"
    );
    assert!(
        names.contains(&"OEBPS/images/img_2.jpg".to_string()),
        "colliding stem must be renumbered: {names:?}"
    );
    assert!(
        !names.contains(&"OEBPS/images/img.png".to_string())
            && !names.contains(&"OEBPS/images/img.jpeg".to_string()),
        "source images must be replaced: {names:?}"
    );

    let chapter = entry_text(&output, "OEBPS/chapter1.xhtml");
    assert!(
        chapter.contains("src=\"images/img.jpg\"") && chapter.contains("src=\"images/img_2.jpg\""),
        "references must point at the two distinct outputs: {chapter}"
    );
    assert!(
        report.images_converted >= 2,
        "formats: {:?}",
        report.formats
    );
}
