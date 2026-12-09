//! SVG cover wrapper replacement.

use xtesync::epub;
use xtesync::mock::fixtures;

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
