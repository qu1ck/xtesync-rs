//! End-to-end and unit tests for the ported epubkit pipeline: a fixture book that
//! hits every step, the DRM gate, the X3 preset, the all-steps-off passthrough, and
//! the byte-identical expectations for the smaller cleaners.

mod css;
mod html_cleaner;
mod image;
mod metadata;
mod structure;
mod text_cleaner;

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
    let img = ::image::load_from_memory(&data).unwrap();
    (img.width(), img.height())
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
    ::image::ImageBuffer::from_pixel(300, 300, ::image::Rgb([255u8, 0, 0]))
        .write_to(
            &mut std::io::Cursor::new(&mut png_bytes),
            ::image::ImageFormat::Png,
        )
        .unwrap();
    let mut jpeg_bytes = Vec::new();
    ::image::ImageBuffer::from_pixel(200, 200, ::image::Rgb([0u8, 255, 0]))
        .write_to(
            &mut std::io::Cursor::new(&mut jpeg_bytes),
            ::image::ImageFormat::Jpeg,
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
