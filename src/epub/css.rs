//! Ported from cssutils usage in html_cleaner.py: CSS parsing by char scan,
//! unused-rule removal, @font-face removal, url() reference updates.

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub enum RuleKind {
    Style,
    AtFontFace,
    AtMedia,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Rule {
    pub kind: RuleKind,
    /// Selector for Style, at-rule prelude (`@media screen`) for AtMedia.
    pub selector: String,
    /// Verbatim body inside braces (Style/AtFontFace), raw statement for Other.
    pub body: String,
    /// Nested style rules inside @media/@supports blocks.
    pub inner: Vec<Rule>,
}

pub fn parse_css(text: &str) -> Vec<Rule> {
    let text = strip_css_comments(text);
    let mut rules = Vec::new();
    let mut i = 0;
    let bytes = text.as_bytes();
    while i < bytes.len() {
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'@' {
            let (brace, open) = find_brace(&text, i);
            if !open {
                // statement without braces (@import, @charset): raw up to ';'
                let end = text[i..].find(';').map(|p| i + p + 1).unwrap_or(text.len());
                rules.push(Rule {
                    kind: RuleKind::Other,
                    selector: String::new(),
                    body: text[i..end].to_string(),
                    inner: Vec::new(),
                });
                i = end;
                continue;
            }
            let brace = brace.unwrap();
            let prelude = text[i..brace].trim().to_string();
            let close = match_matching_brace(&text, brace);
            let inner_text = &text[brace + 1..close];
            if prelude.starts_with("@font-face") {
                rules.push(Rule {
                    kind: RuleKind::AtFontFace,
                    selector: prelude,
                    body: inner_text.to_string(),
                    inner: Vec::new(),
                });
            } else if prelude.starts_with("@media") || prelude.starts_with("@supports") {
                rules.push(Rule {
                    kind: RuleKind::AtMedia,
                    selector: prelude,
                    body: String::new(),
                    inner: parse_css(inner_text),
                });
            } else {
                rules.push(Rule {
                    kind: RuleKind::Other,
                    selector: String::new(),
                    body: text[i..close + 1].to_string(),
                    inner: Vec::new(),
                });
            }
            i = close + 1;
        } else {
            let brace = match find_brace(&text, i).0 {
                Some(b) => b,
                None => {
                    rules.push(Rule {
                        kind: RuleKind::Other,
                        selector: String::new(),
                        body: text[i..].to_string(),
                        inner: Vec::new(),
                    });
                    break;
                }
            };
            let close = match_matching_brace(&text, brace);
            rules.push(Rule {
                kind: RuleKind::Style,
                selector: text[i..brace].trim().to_string(),
                body: text[brace + 1..close].to_string(),
                inner: Vec::new(),
            });
            i = close + 1;
        }
    }
    rules
}

fn strip_css_comments(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("/*") {
        out.push_str(&rest[..pos]);
        let after = &rest[pos + 2..];
        rest = match after.find("*/") {
            Some(end) => &after[end + 2..],
            None => "",
        };
    }
    out.push_str(rest);
    out
}

/// Find the first top-level `{` at/after pos; returns (index, found).
/// `()` contents (e.g. `@media (min-width: X) {`) are skipped.
fn find_brace(text: &str, pos: usize) -> (Option<usize>, bool) {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    let mut i = pos;
    while i < bytes.len() {
        match bytes[i] {
            b'(' => depth += 1,
            b')' => depth -= 1,
            b'{' if depth == 0 => return (Some(i), true),
            b';' if depth == 0 => return (None, false),
            _ => {}
        }
        i += 1;
    }
    (None, false)
}

fn match_matching_brace(text: &str, open: usize) -> usize {
    let bytes = text.as_bytes();
    let mut depth = 0i32;
    for (i, b) in bytes[open..].iter().enumerate() {
        match *b {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return open + i;
                }
            }
            _ => {}
        }
    }
    text.len() - 1
}

pub fn serialize_rules(rules: &[Rule]) -> String {
    let mut parts = Vec::new();
    for r in rules {
        match r.kind {
            RuleKind::Style => parts.push(format!("{} {{{}}}", r.selector, r.body)),
            RuleKind::AtFontFace => parts.push(format!("@font-face {{{}}}", r.body)),
            RuleKind::AtMedia => {
                parts.push(format!("{} {{{}}}", r.selector, serialize_rules(&r.inner)));
            }
            RuleKind::Other => parts.push(r.body.clone()),
        }
    }
    parts.join("\n")
}

pub fn selector_matches_used(
    selector_text: &str,
    classes: &[String],
    ids: &[String],
    elements: &[String],
) -> bool {
    let sel = selector_text.trim();
    if sel == "*" || sel == "html" || sel == "body" {
        return true;
    }
    for s in sel.split(',') {
        let s = s.trim();
        // classes: . + ident
        let mut classes_found = Vec::new();
        let mut ids_found = Vec::new();
        let mut i = 0;
        let b = s.as_bytes();
        while i < b.len() {
            if (b[i] == b'.' || b[i] == b'#')
                && let Some(ident) = read_ident(s, i + 1)
            {
                if b[i] == b'.' {
                    classes_found.push(ident);
                } else {
                    ids_found.push(ident);
                }
            }
            i += 1;
        }
        // element names: identifier at start or after whitespace/>/+/~
        let mut element_found = Vec::new();
        let b = s.as_bytes();
        let mut start_ok = true;
        let mut i = 0;
        while i < b.len() {
            let c = b[i] as char;
            if c.is_alphabetic()
                && start_ok
                && let Some(ident) = read_ident(s, i)
            {
                element_found.push(ident);
            }
            start_ok = c.is_ascii_whitespace() || c == '>' || c == '+' || c == '~';
            i += 1;
        }
        if !classes_found.is_empty() && classes_found.iter().any(|c| classes.contains(c)) {
            return true;
        }
        if !ids_found.is_empty() && ids_found.iter().any(|id| ids.contains(id)) {
            return true;
        }
        if !element_found.is_empty()
            && element_found
                .iter()
                .any(|e| elements.contains(&e.to_lowercase()))
        {
            return true;
        }
        if s.contains(':') || s.contains('[') {
            return true;
        }
    }
    false
}

fn read_ident(s: &str, pos: usize) -> Option<String> {
    let b = s.as_bytes();
    if pos >= b.len() {
        return None;
    }
    let first = b[pos] as char;
    if !first.is_alphabetic() && first != '_' {
        return None;
    }
    let mut end = pos;
    while end < b.len() {
        let c = b[end] as char;
        if c.is_alphanumeric() || c == '_' || c == '-' {
            end += 1;
        } else {
            break;
        }
    }
    Some(s[pos..end].to_string())
}

pub fn remove_unused_css(
    text: &str,
    classes: &[String],
    ids: &[String],
    elements: &[String],
) -> (String, usize) {
    let mut rules = parse_css(text);
    let mut removed = 0usize;
    let mut out: Vec<Rule> = Vec::new();
    for mut r in rules.drain(..) {
        match r.kind {
            RuleKind::Style => {
                if selector_matches_used(&r.selector, classes, ids, elements) {
                    out.push(r);
                } else {
                    removed += 1;
                }
            }
            RuleKind::AtMedia => {
                let mut inner: Vec<Rule> = Vec::new();
                for ir in r.inner.drain(..) {
                    if ir.kind == RuleKind::Style
                        && !selector_matches_used(&ir.selector, classes, ids, elements)
                    {
                        removed += 1;
                    } else {
                        inner.push(ir);
                    }
                }
                if inner.is_empty() {
                    removed += 1;
                } else {
                    r.inner = inner;
                    out.push(r);
                }
            }
            _ => out.push(r),
        }
    }
    (serialize_rules(&out), removed)
}

pub fn remove_font_face(text: &str) -> (String, usize) {
    let rules = parse_css(text);
    let removed = rules
        .iter()
        .filter(|r| r.kind == RuleKind::AtFontFace)
        .count();
    let kept: Vec<Rule> = rules
        .into_iter()
        .filter(|r| r.kind != RuleKind::AtFontFace)
        .collect();
    (serialize_rules(&kept), removed)
}

/// `_update_css_urls` from epub_structure.py: replace url() basenames via the rename map.
pub fn update_css_urls(text: &str, map: &HashMap<String, String>) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(pos) = rest.find("url(") {
        out.push_str(&rest[..pos]);
        let inner_start = pos + 4;
        let close = rest[inner_start..]
            .find(')')
            .map(|p| inner_start + p)
            .unwrap_or(rest.len());
        let url = rest[inner_start..close]
            .trim()
            .trim_matches('"')
            .trim_matches('\'');
        let decoded = percent_encoding::percent_decode_str(url)
            .decode_utf8_lossy()
            .into_owned();
        let old_name = decoded.rsplit('/').next().unwrap_or(&decoded);
        let mut replaced = false;
        for (old, new) in map {
            let old_base = old.rsplit('/').next().unwrap_or(old);
            let new_base = new.rsplit('/').next().unwrap_or(new);
            if old_base == old_name {
                out.push_str(&format!("url({})", decoded.replace(old_name, new_base)));
                replaced = true;
                break;
            }
        }
        if !replaced {
            out.push_str(&rest[pos..close + 1]);
        }
        rest = &rest[close + 1..];
    }
    out.push_str(rest);
    out
}

pub fn basename(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}
