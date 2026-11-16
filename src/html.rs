//! Tiny HTML text extractor for OPDS summaries. Calibre-web puts book comments in
//! `<summary type="html">` using a small tag set: paragraphs, line breaks, bold, italic,
//! links. egui has no HTML widget and there is no ready crate for it, so this maps that
//! subset to styled egui runs; any other tag is dropped and entities are decoded.
use egui::Ui;

/// One inline run: text with the styles open at that point, plus an optional link target.
#[derive(Debug, Clone, PartialEq)]
pub struct Run {
    pub text: String,
    pub bold: bool,
    pub italic: bool,
    pub link: Option<String>,
}

/// A paragraph break (`<br>`, `<p>`, `</p>`, `<div>`, `</li>`).
#[derive(Debug, Clone, PartialEq)]
pub enum Seg {
    Text(Run),
    Break,
}

/// Splits HTML into styled runs and paragraph breaks. Unbalanced tags are tolerated:
/// a closing tag with no opening just closes nothing, an opening tag left open runs to
/// the end of the summary.
pub fn html_segments(html: &str) -> Vec<Seg> {
    let mut segs: Vec<Seg> = Vec::new();
    let mut bold = false;
    let mut italic = false;
    let mut link: Option<String> = None;
    let mut text = String::new();
    // Style state saved at every opening tag and restored by the matching closing tag,
    // so nested <b>/<i>/style="…" unwind in order.
    let mut stack: Vec<(bool, bool, Option<String>)> = Vec::new();
    // Calibre-web XML-escapes the HTML inside <summary>, so decode entities first:
    // &lt;p&gt; becomes a real tag the tokenizer can see.
    let decoded = decode_entities(html);
    let mut rest = decoded.as_str();

    /// Flushes the accumulated characters as one run.
    macro_rules! flush {
        () => {
            if !text.is_empty() {
                segs.push(Seg::Text(Run {
                    text: std::mem::take(&mut text),
                    bold,
                    italic,
                    link: link.clone(),
                }));
            }
        };
    }

    /// Restores the styles saved by the opening tag.
    macro_rules! restore {
        () => {
            if let Some((b, i, l)) = stack.pop() {
                bold = b;
                italic = i;
                link = l;
            }
        };
    }

    /// Appends decoded characters; newlines in the source HTML are paragraph breaks.
    macro_rules! push_text {
        ($chunk:expr) => {
            for (i, part) in $chunk.split('\n').enumerate() {
                if i > 0 {
                    flush!();
                    push_break(&mut segs);
                }
                text.push_str(part);
            }
        };
    }

    while let Some(pos) = rest.find('<') {
        push_text!(&rest[..pos]);
        rest = &rest[pos + 1..];
        let tag_end = match rest.find('>') {
            Some(e) => e,
            None => break, // unterminated tag: drop the remainder
        };
        let tag = rest[..tag_end].trim();
        rest = &rest[tag_end + 1..];
        let closing = tag.starts_with('/');
        let name = tag
            .trim_start_matches('/')
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        if !closing {
            stack.push((bold, italic, link.clone()));
        }
        match (closing, name.as_str()) {
            (false, "b") | (false, "strong") => {
                flush!();
                bold = true;
            }
            (true, "b") | (true, "strong") => {
                flush!();
                restore!();
            }
            (false, "i") | (false, "em") => {
                flush!();
                italic = true;
            }
            (true, "i") | (true, "em") => {
                flush!();
                restore!();
            }
            (_, "br") => {
                flush!();
                push_break(&mut segs);
            }
            (false, "p") | (false, "div") | (false, "ul") | (false, "ol") | (false, "li") => {
                flush!();
                push_break(&mut segs);
                if name == "li" {
                    text.push('•');
                    text.push(' ');
                }
                apply_style(tag, &mut bold, &mut italic);
            }
            (true, "p") | (true, "div") | (true, "ul") | (true, "ol") | (true, "li") => {
                flush!();
                push_break(&mut segs);
                restore!();
            }
            (false, "a") => {
                flush!();
                link = href_of(tag);
            }
            (true, "a") => {
                flush!();
                restore!();
            }
            (false, "h1") | (false, "h2") | (false, "h3") => {
                flush!();
                push_break(&mut segs);
                bold = true;
            }
            (true, "h1") | (true, "h2") | (true, "h3") => {
                flush!();
                restore!();
            }
            (_, "script") | (_, "style") => {
                // Contents of these tags are not book text; skip up to the closing tag.
                if let Some(end) = rest.find(&format!("</{name}>")) {
                    rest = &rest[end + name.len() + 3..];
                }
            }
            _ => {
                if closing {
                    restore!();
                }
            }
        }
    }
    push_text!(&decode_entities(rest));
    flush!();
    segs
}

/// Plain text with every tag dropped, for the rows that show a one-line summary.
pub fn strip_html(html: &str) -> String {
    let mut out = String::new();
    for seg in html_segments(html) {
        match seg {
            Seg::Break => {
                if !out.ends_with(' ') && !out.is_empty() {
                    out.push(' ');
                }
            }
            Seg::Text(r) => out.push_str(&r.text),
        }
    }
    // Paragraph breaks collapse to one space, runs keep their own spacing.
    while out.contains("  ") {
        out = out.replace("  ", " ");
    }
    out.trim().to_string()
}

/// Decodes the entities Calibre-web emits; anything unrecognised stays literal.
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        // The code is the leading entity characters; the closing semicolon is
        // optional, so `&nbsp` decodes and `&nnbsp` stays literal.
        match known_entity_len(rest) {
            Some(n) => {
                let code = &rest[..n];
                rest = &rest[n..];
                rest = rest.strip_prefix(';').unwrap_or(rest);
                out.push_str(&entity_char(code));
            }
            None => out.push('&'),
        }
    }
    out.push_str(rest);
    out
}

/// Length of the entity reference at the start of `s` (`nbsp`, `#169`, `#x20`),
/// when it is one Calibre-web emits; the closing semicolon is not required.
fn known_entity_len(s: &str) -> Option<usize> {
    const NAMES: [&str; 18] = [
        "amp", "lt", "gt", "quot", "apos", "nbsp", "copy", "reg", "trade", "mdash", "ndash",
        "hellip", "rsquo", "lsquo", "rdquo", "ldquo", "deg", "middot",
    ];
    if s.starts_with('#') {
        let hex = s.starts_with("#x");
        let digits = s[if hex { 2 } else { 1 }..]
            .chars()
            .take_while(|c| {
                if hex {
                    c.is_ascii_hexdigit()
                } else {
                    c.is_ascii_digit()
                }
            })
            .count();
        return if digits > 0 {
            Some(if hex { 2 + digits } else { 1 + digits })
        } else {
            None
        };
    }
    NAMES
        .iter()
        .filter(|n| s.starts_with(**n))
        .map(|n| n.len())
        .max()
}

fn entity_char(code: &str) -> String {
    match code {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        "nbsp" => " ".to_string(),
        "copy" => "©".to_string(),
        "reg" => "®".to_string(),
        "trade" => "™".to_string(),
        "mdash" => "—".to_string(),
        "ndash" => "–".to_string(),
        "hellip" => "…".to_string(),
        "rsquo" | "lsquo" => "'".to_string(),
        "rdquo" | "ldquo" => "\"".to_string(),
        "deg" => "°".to_string(),
        "middot" => "·".to_string(),
        _ => {
            if let Some(n) = code
                .strip_prefix("#x")
                .and_then(|h| u32::from_str_radix(h, 16).ok())
            {
                return char::from_u32(n).map(|c| c.to_string()).unwrap_or_default();
            }
            if let Some(n) = code.strip_prefix('#').and_then(|d| d.parse::<u32>().ok()) {
                return char::from_u32(n).map(|c| c.to_string()).unwrap_or_default();
            }
            "&".to_string()
        }
    }
}

fn push_break(segs: &mut Vec<Seg>) {
    if segs.last() != Some(&Seg::Break) {
        segs.push(Seg::Break);
    }
}

/// Reads `font-weight: bold` / `font-style: italic` from a tag's `style="…"` attribute;
/// Calibre comments use inline styles on <p>/<div> for bold italics.
fn apply_style(tag: &str, bold: &mut bool, italic: &mut bool) {
    let (_, after) = match tag.split_once("style=\"") {
        Some(pair) => pair,
        None => return,
    };
    let style = after.split('"').next().unwrap_or("");
    let compact: String = style
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    if compact.contains("font-weight:bold") {
        *bold = true;
    }
    if compact.contains("font-style:italic") {
        *italic = true;
    }
}

/// `href="..."` from an `<a>` start tag; None when absent or empty.
fn href_of(tag: &str) -> Option<String> {
    let (_, after) = tag.split_once("href=\"")?;
    let href = after.split('"').next()?;
    if href.is_empty() {
        None
    } else {
        Some(href.to_string())
    }
}
/// Paints the segments: paragraphs flow as labelled runs, links are egui hyperlinks.
pub fn render_segments(ui: &mut Ui, segs: &[Seg]) {
    for para in paragraphs(segs) {
        ui.horizontal_wrapped(|ui| {
            for run in para {
                if run.text.is_empty() {
                    continue;
                }
                let mut rich = egui::RichText::new(run.text.clone());
                if run.bold {
                    rich = rich.strong();
                }
                if run.italic {
                    rich = rich.italics();
                }
                match run.link {
                    Some(url) => ui.hyperlink_to(rich, url),
                    None => ui.label(rich),
                };
            }
        });
    }
}

/// Groups runs into paragraphs; the empty text markers were consumed as breaks.
fn paragraphs(segs: &[Seg]) -> Vec<Vec<Run>> {
    let mut out: Vec<Vec<Run>> = Vec::new();
    let mut cur: Vec<Run> = Vec::new();
    for seg in segs {
        match seg {
            Seg::Break => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            Seg::Text(r) => cur.push(r.clone()),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Total text length of the segments, for the row's summary cap.
pub fn text_len(segs: &[Seg]) -> usize {
    segs.iter()
        .filter_map(|s| match s {
            Seg::Text(r) => Some(r.text.chars().count()),
            Seg::Break => None,
        })
        .sum()
}

/// Keeps the first `limit` characters of text, dropping the rest, so a row shows a
/// bounded summary; the tail gets an ellipsis.
pub fn truncate(segs: &[Seg], limit: usize) -> Vec<Seg> {
    let mut out: Vec<Seg> = Vec::new();
    let mut used = 0;
    for seg in segs {
        match seg {
            Seg::Break => {
                if used >= limit {
                    break;
                }
                out.push(seg.clone());
            }
            Seg::Text(r) => {
                if used >= limit {
                    break;
                }
                let n = r.text.chars().count();
                if used + n <= limit {
                    out.push(seg.clone());
                    used += n;
                } else {
                    let keep: String = r.text.chars().take(limit - used).collect();
                    out.push(Seg::Text(Run {
                        text: format!("{keep}…"),
                        bold: r.bold,
                        italic: r.italic,
                        link: r.link.clone(),
                    }));
                    break;
                }
            }
        }
    }
    out
}
