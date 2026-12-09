//! Decorative-attribute stripping and the empty-element streak rules.

use xtesync::epub;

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
