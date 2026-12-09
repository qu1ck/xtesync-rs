//! Row painting: `truncate` and `text_len` cap a summary row.

use super::texts;
use xtesync::html::{html_segments, text_len, truncate};

#[test]
fn truncation_caps_the_row_and_adds_an_ellipsis() {
    let long = "x".repeat(200);
    let segs = html_segments(&format!("<p>{long}</p>"));
    let cut = truncate(&segs, 50);
    assert_eq!(text_len(&cut), 51, "50 kept plus the ellipsis");
    let flat = texts(&cut).join("");
    assert!(flat.ends_with('…'), "{flat}");
    assert!(!flat.contains('<'), "no markup reaches the row");
}
