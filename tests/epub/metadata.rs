//! `format_filename`, store-metadata stripping, and cover-meta detection.

use xtesync::epub;
use xtesync::mock::fixtures;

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
