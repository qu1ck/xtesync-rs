//! Smart-quote normalization.

use xtesync::epub;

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
