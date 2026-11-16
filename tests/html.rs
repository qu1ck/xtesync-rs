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

#[test]
fn xml_escaped_html_becomes_paragraphs_and_styles() {
    // The shape Calibre-web really sends: every tag entity-escaped inside <summary>.
    let html = "&lt;p&gt;After Suzy&apos;s party, &lt;b&gt;free-use&lt;/b&gt; &lt;br&gt;&lt;p&gt;the &lt;em&gt;end&lt;/em&gt;.  &lt;/p&gt;";
    let segs = html_segments(html);
    assert_eq!(
        paragraphs(&segs),
        vec![
            vec![
                "After Suzy's party, ".to_string(),
                "free-use".to_string(),
                " ".to_string()
            ],
            vec!["the ".to_string(), "end".to_string(), ".  ".to_string()],
        ],
        "escaped tags become real paragraph/style breaks: {segs:?}"
    );
    let bold = segs
        .iter()
        .filter_map(|s| match s {
            Seg::Text(r) if r.bold => Some(r.text.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    assert_eq!(
        bold,
        ["free-use"],
        "the bold run is the escaped <b> content"
    );
    assert!(
        !strip_html(html).contains('<'),
        "no tag survives as text: {}",
        strip_html(html)
    );
}

#[test]
fn double_escaped_tags_stay_literal_text() {
    // &amp;lt;p&amp;gt; decodes once to the literal text "<p>", which is not a tag.
    let segs = html_segments("&amp;lt;p&amp;gt;plain");
    assert_eq!(texts(&segs), ["<p>plain"], "{segs:?}");
}

#[test]
fn inline_styles_set_bold_and_italic() {
    // Calibre stores comment formatting as inline styles on block tags.
    let html = "&lt;p style=&quot;font-style: italic; font-weight: bold&quot;&gt;Suzy&apos;s Queue&lt;/p&gt;&lt;p&gt;plain&lt;/p&gt;";
    let segs = html_segments(html);
    assert_eq!(
        paragraphs(&segs),
        vec![vec!["Suzy's Queue".to_string()], vec!["plain".to_string()]],
        "{segs:?}"
    );
    let first = segs
        .iter()
        .find_map(|s| match s {
            Seg::Text(r) => Some(r),
            _ => None,
        })
        .expect("a text run");
    assert!(
        first.bold && first.italic,
        "the styled paragraph is bold italic: {first:?}"
    );
    let plain = segs
        .iter()
        .find_map(|s| match s {
            Seg::Text(r) if r.text == "plain" => Some(r),
            _ => None,
        })
        .expect("the plain paragraph");
    assert!(
        !plain.bold && !plain.italic,
        "the closing tag resets the styles: {plain:?}"
    );
}

#[test]
fn nested_styles_unwind_in_order() {
    let segs = html_segments("<b>bold <i>bold italic</i> bold</b> plain");
    let styled: Vec<(String, bool, bool)> = segs
        .iter()
        .filter_map(|s| match s {
            Seg::Text(r) => Some((r.text.clone(), r.bold, r.italic)),
            _ => None,
        })
        .collect();
    assert_eq!(
        styled,
        vec![
            ("bold ".to_string(), true, false),
            ("bold italic".to_string(), true, true),
            (" bold".to_string(), true, false),
            (" plain".to_string(), false, false),
        ],
        "{styled:?}"
    );
}

#[test]
fn source_newlines_break_paragraphs() {
    let segs =
        html_segments("&lt;div&gt;\n&lt;p&gt;one&lt;/p&gt;\n&lt;p&gt;two&lt;/p&gt;\n&lt;/div&gt;");
    assert_eq!(
        paragraphs(&segs),
        vec![vec!["one".to_string()], vec!["two".to_string()]],
        "newlines between block tags do not create empty rows: {segs:?}"
    );
}

#[test]
fn entities_without_semicolon_decode() {
    // Calibre comments ship `&nbsp` and numeric entities with the semicolon missing.
    assert_eq!(
        strip_html("<p>A&nbspB&#169;C&#x41D</p>"),
        "A B©C\u{41D}",
        "nbsp, decimal and hex entities decode without the closing semicolon"
    );
    // An ampersand that does not start a known entity stays literal.
    assert_eq!(strip_html("<p>R&amp;D &nnbsp &12</p>"), "R&D &nnbsp &12");
    // The longest known name wins.
    assert_eq!(strip_html("<p>x&mdashy</p>"), "x—y");
}
