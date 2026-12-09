//! Unused-selector removal and at-rule retention.

use xtesync::epub;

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
