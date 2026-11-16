//! HTML summary extraction: formatting runs, breaks, entities, links, truncation.

use xtesync::html::{Run, Seg, html_segments, strip_html, text_len, truncate};

fn texts(segs: &[Seg]) -> Vec<String> {
    segs.iter()
        .filter_map(|s| match s {
            Seg::Text(r) => Some(r.text.clone()),
            Seg::Break => None,
        })
        .collect()
}

/// Groups the segments into paragraphs, mirroring the renderer's layout.
fn paragraphs(segs: &[Seg]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut cur: Vec<String> = Vec::new();
    for seg in segs {
        match seg {
            Seg::Break => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            Seg::Text(r) => cur.push(r.text.clone()),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

#[test]
fn tags_become_styles_and_breaks() {
    let segs = html_segments("<div><p>A <b>desert</b> planet<br>with <em>dunes</em>.</p></div>");
    let runs: Vec<Run> = segs
        .iter()
        .filter_map(|s| match s {
            Seg::Text(r) => Some(r.clone()),
            Seg::Break => None,
        })
        .collect();
    assert_eq!(
        runs,
        vec![
            Run {
                text: "A ".to_string(),
                bold: false,
                italic: false,
                link: None
            },
            Run {
                text: "desert".to_string(),
                bold: true,
                italic: false,
                link: None
            },
            Run {
                text: " planet".to_string(),
                bold: false,
                italic: false,
                link: None
            },
            Run {
                text: "with ".to_string(),
                bold: false,
                italic: false,
                link: None
            },
            Run {
                text: "dunes".to_string(),
                bold: false,
                italic: true,
                link: None
            },
            Run {
                text: ".".to_string(),
                bold: false,
                italic: false,
                link: None
            },
        ],
        "{runs:?}"
    );
    // <div>+<p> collapse to one break; <br> and </p> give two more.
    let breaks = segs.iter().filter(|s| **s == Seg::Break).count();
    assert_eq!(breaks, 3, "{segs:?}");
}

#[test]
fn breaks_split_paragraphs() {
    let segs = html_segments("<div><p>one</p><p>two</p></div>");
    assert_eq!(
        paragraphs(&segs),
        vec![vec!["one"], vec!["two"]],
        "{segs:?}"
    );
}

#[test]
fn entities_decode_and_links_keep_their_target() {
    let html = "<p>Entropy &amp; <b>ruin</b>, &#8212; a &copy; note. <a href=\"https://example.org/molly\">Molly</a></p>";
    assert_eq!(
        strip_html(html),
        "Entropy & ruin, — a © note. Molly",
        "entities decoded and tags dropped"
    );
    let segs = html_segments(html);
    let linked: Vec<Run> = segs
        .iter()
        .filter_map(|s| match s {
            Seg::Text(r) if r.link.is_some() => Some(r.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(linked.len(), 1, "one linked run: {segs:?}");
    assert_eq!(linked[0].text, "Molly");
    assert_eq!(linked[0].link.as_deref(), Some("https://example.org/molly"));
}

#[test]
fn lists_get_bullets_and_script_content_is_dropped() {
    let segs = html_segments("<ul><li>one</li><li>two</li></ul><script>var x=1;</script>tail");
    assert_eq!(
        paragraphs(&segs),
        vec![vec!["• one"], vec!["• two"], vec!["tail"]],
        "list items get bullets and become their own rows: {segs:?}"
    );
}

#[test]
fn unbalanced_tags_tolerate_open_styles() {
    let segs = html_segments("<b>bold");
    assert_eq!(text_len(&segs), 4);
    let run = match &segs[0] {
        Seg::Text(r) => r.clone(),
        Seg::Break => panic!("text expected: {segs:?}"),
    };
    assert!(run.bold, "the open style runs to the end: {segs:?}");
    assert_eq!(run.text, "bold");
}

#[test]
fn plain_text_survives_untouched() {
    assert_eq!(
        strip_html("Browse all available books"),
        "Browse all available books"
    );
}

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

#[test]
fn strip_removes_every_tag() {
    let html = "<div><p>A <b>desert</b> planet<br>with <em>dunes</em>.</p></div>";
    assert_eq!(strip_html(html), "A desert planet with dunes.");
    assert!(!strip_html(html).contains('<'), "tags stripped");
}
