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
    let mut rest = html;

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

    while let Some(pos) = rest.find('<') {
        let chunk = decode_entities(&rest[..pos]);
        text.push_str(&chunk);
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
        match (closing, name.as_str()) {
            (false, "b") | (false, "strong") => {
                flush!();
                bold = true;
            }
            (true, "b") | (true, "strong") => {
                flush!();
                bold = false;
            }
            (false, "i") | (false, "em") => {
                flush!();
                italic = true;
            }
            (true, "i") | (true, "em") => {
                flush!();
                italic = false;
            }
            (_, "br") | (_, "p") | (_, "div") | (_, "ul") | (_, "ol") | (false, "li") => {
                flush!();
                push_break(&mut segs);
                if name == "li" {
                    text.push('•');
                    text.push(' ');
                }
            }
            (true, "li") => flush!(),
            (false, "a") => {
                flush!();
                link = href_of(tag);
            }
            (true, "a") => {
                flush!();
                link = None;
            }
            (false, "h1") | (false, "h2") | (false, "h3") => {
                flush!();
                push_break(&mut segs);
                bold = true;
            }
            (true, "h1") | (true, "h2") | (true, "h3") => bold = false,
            (_, "script") | (_, "style") => {
                // Contents of these tags are not book text; skip up to the closing tag.
                if let Some(end) = rest.find(&format!("</{name}>")) {
                    rest = &rest[end + name.len() + 3..];
                }
            }
            _ => {}
        }
    }
    text.push_str(&decode_entities(rest));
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
        if let Some(j) = rest.find(';') {
            let code = &rest[..j];
            rest = &rest[j + 1..];
            let decoded = entity_char(code);
            out.push_str(&decoded);
        } else {
            out.push('&');
        }
    }
    out.push_str(rest);
    out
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
        ui.horizontal(|ui| {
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
