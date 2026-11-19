//! `repair_html` from html_cleaner.py, as the lxml-recovery subset:
//! escape bare `&`, self-close void elements, balance open/close tags.
//! If the repaired text parses, the serialized tree is returned; if not,
//! the original bytes are returned (epubkit's "completely broken → as-is").

use super::dom::{local, parse_xml, serialize};

const VOID: [&str; 13] = [
    "img", "br", "hr", "meta", "link", "input", "area", "base", "col", "embed", "source", "track",
    "wbr",
];

const KNOWN_ENTITIES: [&str; 9] = [
    "amp", "lt", "gt", "quot", "apos", "nbsp", "copy", "reg", "trade",
];

pub fn repair_html(bytes: &[u8]) -> Vec<u8> {
    if let Ok(root) = parse_xml(bytes) {
        return serialize(&root).into_bytes();
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut s = escape_bare_amp(text);
    s = self_close_voids(s);
    s = balance_tags(s);
    match parse_xml(s.as_bytes()) {
        Ok(root) => serialize(&root).into_bytes(),
        Err(_) => bytes.to_vec(),
    }
}

fn escape_bare_amp(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        if ch == '&' {
            let rest = &text[i + 1..];
            let named = KNOWN_ENTITIES
                .iter()
                .any(|e| rest.starts_with(&format!("{e};")));
            let numeric = rest.starts_with('#') && {
                let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
                !digits.is_empty() && rest[digits.len()..].starts_with(';')
            };
            if named || numeric {
                out.push('&');
            } else {
                out.push_str("&amp;");
            }
            i += 1;
            continue;
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// Scan a tag starting at `pos` (the `<`); return the index of the closing `>`
/// (honoring quoted attribute values) and whether the tag is self-closed.
fn tag_end(text: &str, start: usize) -> Option<(usize, bool)> {
    let bytes = text.as_bytes();
    let mut i = start + 1;
    let mut quote: Option<u8> = None;
    while i < bytes.len() {
        match bytes[i] {
            b'"' | b'\'' => {
                quote = if quote.is_some() {
                    None
                } else {
                    Some(bytes[i])
                }
            }
            b'>' if quote.is_none() => {
                return Some((i, bytes[i - 1] == b'/'));
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn self_close_voids(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        if bytes[i] == b'<' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_alphabetic() {
            let end = match tag_end(&text, i) {
                Some((e, _)) => e,
                None => {
                    out.push('<');
                    i += 1;
                    continue;
                }
            };
            let name_raw = &text[i + 1..end];
            let name = local(name_raw.split_whitespace().next().unwrap_or(""));
            if VOID.contains(&name.to_lowercase().as_str()) && bytes[end - 1] != b'/' {
                out.push_str(&text[i..end]);
                out.push(' ');
                out.push('/');
                out.push('>');
            } else {
                out.push_str(&text[i..=end]);
            }
            i = end + 1;
        } else {
            out.push(bytes[i] as char);
            i += 1;
        }
    }
    out
}

fn balance_tags(text: String) -> String {
    let mut out = String::with_capacity(text.len());
    let mut stack: Vec<String> = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] != b'<' {
            out.push(bytes[i] as char);
            i += 1;
            continue;
        }
        if text[i..].starts_with("<!--") {
            let close = text[i..]
                .find("-->")
                .map(|p| i + p + 3)
                .unwrap_or(bytes.len());
            out.push_str(&text[i..close]);
            i = close;
            continue;
        }
        if text[i..].starts_with("</") {
            let end = match tag_end(&text, i) {
                Some((e, _)) => e,
                None => bytes.len(),
            };
            let name = local(&text[i + 2..end]);
            let name_l = name.to_lowercase();
            let pos = stack.iter().rposition(|n| *n == name_l);
            if let Some(p) = pos {
                // Close every intermediate tag that lxml's recovery auto-closes.
                for n in stack[p + 1..].iter().rev() {
                    out.push_str("</");
                    out.push_str(n);
                    out.push('>');
                }
                stack.truncate(p);
                out.push_str(&text[i..=end]);
            }
            // stray closing tag: delete
            i = end + 1;
            continue;
        }
        if bytes[i + 1].is_ascii_alphabetic() {
            let end = match tag_end(&text, i) {
                Some((e, _)) => e,
                None => {
                    out.push('<');
                    i += 1;
                    continue;
                }
            };
            let name_raw = text[i + 1..end].split_whitespace().next().unwrap_or("");
            out.push_str(&text[i..=end]);
            if bytes[end - 1] != b'/' {
                stack.push(local(name_raw).to_lowercase());
            }
            i = end + 1;
        } else {
            out.push('<');
            i += 1;
        }
    }
    for n in stack.iter().rev() {
        out.push_str("</");
        out.push_str(n);
        out.push('>');
    }
    out
}
