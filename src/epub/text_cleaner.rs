//! Ported from text_cleaner.py: whitespace, OCR ligatures, smart quotes,
//! mojibake, punctuation, NFC normalization, with counts.

use super::dom::{Child, Node};
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct TextReport {
    pub double_spaces: u32,
    pub ocr: u32,
    pub quotes: u32,
    pub encoding: u32,
    pub unicode: u32,
    pub punctuation: u32,
    pub total: u32,
}

impl TextReport {
    pub fn merge(&mut self, other: &TextReport) {
        self.double_spaces += other.double_spaces;
        self.ocr += other.ocr;
        self.quotes += other.quotes;
        self.encoding += other.encoding;
        self.unicode += other.unicode;
        self.punctuation += other.punctuation;
        self.total += other.total;
    }

    pub fn summary(&self) -> String {
        let mut parts = Vec::new();
        if self.double_spaces > 0 {
            parts.push(format!("{} extra spaces", self.double_spaces));
        }
        if self.ocr > 0 {
            parts.push(format!("{} OCR artifacts", self.ocr));
        }
        if self.quotes > 0 {
            parts.push(format!("{} quotes normalized", self.quotes));
        }
        if self.encoding > 0 {
            parts.push(format!("{} encoding fixes", self.encoding));
        }
        if self.punctuation > 0 {
            parts.push(format!("{} punctuation fixes", self.punctuation));
        }
        if self.unicode > 0 {
            parts.push(format!("{} unicode fixes", self.unicode));
        }
        if parts.is_empty() {
            "no text issues found".to_string()
        } else {
            parts.join(", ")
        }
    }
}

const OCR_LIGATURES: [(char, &str); 5] = [
    ('\u{fb01}', "fi"),
    ('\u{fb02}', "fl"),
    ('\u{fb03}', "ffi"),
    ('\u{fb04}', "ffl"),
    ('\u{fb00}', "ff"),
];

const SMART_QUOTE_MAP: [(char, &str); 9] = [
    ('\u{2018}', "'"),
    ('\u{2019}', "'"),
    ('\u{201c}', "\""),
    ('\u{201d}', "\""),
    ('\u{2014}', "--"),
    ('\u{2013}', "-"),
    ('\u{2026}', "..."),
    ('\u{a0}', " "),
    ('\u{201a}', ","),
];

// Mojibake patterns (UTF-8 bytes misread as Latin-1). Three-byte keys first,
// then two-byte keys — longest-key-first replacement.
const MOJIBAKE_3: [(&str, &str); 7] = [
    ("\u{e2}\u{80}\u{99}", "\u{2019}"),
    ("\u{e2}\u{80}\u{98}", "\u{2018}"),
    ("\u{e2}\u{80}\u{9c}", "\u{201c}"),
    ("\u{e2}\u{80}\u{9d}", "\u{201d}"),
    ("\u{e2}\u{80}\u{94}", "\u{2014}"),
    ("\u{e2}\u{80}\u{93}", "\u{2013}"),
    ("\u{e2}\u{80}\u{a6}", "\u{2026}"),
];

const MOJIBAKE_2: [(&str, &str); 21] = [
    ("\u{c3}\u{a9}", "\u{e9}"),
    ("\u{c3}\u{a8}", "\u{e8}"),
    ("\u{c3}\u{ab}", "\u{eb}"),
    ("\u{c3}\u{a0}", "\u{e0}"),
    ("\u{c3}\u{bc}", "\u{fc}"),
    ("\u{c3}\u{b1}", "\u{f1}"),
    ("\u{c3}\u{a7}", "\u{e7}"),
    ("\u{c3}\u{b6}", "\u{f6}"),
    ("\u{c3}\u{a4}", "\u{e4}"),
    ("\u{c2}\u{a3}", "\u{a3}"),
    ("\u{c2}\u{bb}", "\u{bb}"),
    ("\u{c2}\u{ab}", "\u{ab}"),
    ("\u{c2}\u{b0}", "\u{b0}"),
    ("\u{c3}\u{9f}", "\u{df}"),
    ("\u{c3}\u{a1}", "\u{e1}"),
    ("\u{c3}\u{ad}", "\u{ed}"),
    ("\u{c3}\u{b3}", "\u{f3}"),
    ("\u{c3}\u{ba}", "\u{fa}"),
    ("\u{c3}\u{84}", "\u{c4}"),
    ("\u{c3}\u{96}", "\u{d6}"),
    ("\u{c3}\u{9c}", "\u{dc}"),
];

const SKIP_TAGS: [&str; 6] = ["script", "style", "pre", "code", "kbd", "samp"];

pub fn clean_text(root: &mut Node, normalize_quotes: bool) -> TextReport {
    let mut report = TextReport::default();
    clean_node(root, normalize_quotes, &mut report);
    report.total = report.double_spaces
        + report.ocr
        + report.quotes
        + report.encoding
        + report.punctuation
        + report.unicode;
    report
}

fn clean_node(node: &mut Node, normalize_quotes: bool, report: &mut TextReport) {
    let skip = SKIP_TAGS.contains(&node.local().as_str());
    for i in 0..node.children.len() {
        if let Child::Text(_) = &node.children[i] {
            // Owner: head text belongs to this node; tail text belongs to the
            // element right before it.
            let owner_skip = if i == 0 {
                skip
            } else {
                match &node.children[i - 1] {
                    Child::El(prev) => SKIP_TAGS.contains(&prev.local().as_str()),
                    Child::Text(_) => skip,
                }
            };
            if !owner_skip {
                let t = node.children[i].text_mut().clone();
                let (new, counts) = process_text(t, normalize_quotes);
                report.double_spaces += counts.0;
                report.ocr += counts.1;
                report.quotes += counts.2;
                report.encoding += counts.3;
                report.punctuation += counts.4;
                report.unicode += counts.5;
                *node.children[i].text_mut() = new;
            }
        } else {
            clean_node(node.children[i].el_mut(), normalize_quotes, report);
        }
    }
}

fn process_text(text: String, normalize_quotes: bool) -> (String, (u32, u32, u32, u32, u32, u32)) {
    let mut counts = (0u32, 0u32, 0u32, 0u32, 0u32, 0u32);
    let mut t = fix_whitespace(text, &mut counts.0);
    t = fix_ocr(t, normalize_quotes, &mut counts.1, &mut counts.2);
    t = fix_mojibake(t, &mut counts.3);
    t = fix_punctuation(t, &mut counts.4);
    let norm: String = t.chars().flat_map(|c| c.nfc()).collect();
    if norm != t {
        counts.5 += 1;
    }
    (norm, counts)
}

fn fix_whitespace(text: String, count: &mut u32) -> String {
    // `[ \t]{2,}` → single space
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == ' ' || chars[i] == '\t' {
            let mut j = i;
            while j < chars.len() && (chars[j] == ' ' || chars[j] == '\t') {
                j += 1;
            }
            if j - i >= 2 {
                *count += 1;
            }
            out.push(' ');
            i = j;
        } else {
            out.push(chars[i]);
            i += 1;
        }
    }
    // `\s+([.,;:!?])` → `\1`
    let mut out2 = String::with_capacity(out.len());
    let chars: Vec<char> = out.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            let mut j = i;
            while j < chars.len() && chars[j].is_whitespace() {
                j += 1;
            }
            if j < chars.len() && matches!(chars[j], '.' | ',' | ';' | ':' | '!' | '?') {
                *count += 1;
                out2.push(chars[j]);
                i = j + 1;
                continue;
            }
            out2.extend(chars[i..j].iter());
            i = j;
        } else {
            out2.push(chars[i]);
            i += 1;
        }
    }
    out2
}

fn fix_ocr(text: String, normalize_quotes: bool, lig: &mut u32, quotes: &mut u32) -> String {
    let mut t = text;
    for (old, new) in OCR_LIGATURES {
        if t.contains(old) {
            *lig += t.matches(old).count() as u32;
            t = t.replace(old, new);
        }
    }
    if normalize_quotes {
        for (old, new) in SMART_QUOTE_MAP {
            if t.contains(old) {
                *quotes += t.matches(old).count() as u32;
                t = t.replace(old, new);
            }
        }
    }
    t
}

fn fix_mojibake(text: String, count: &mut u32) -> String {
    let mut t = text;
    for (broken, fixed) in MOJIBAKE_3 {
        if t.contains(broken) {
            *count += t.matches(broken).count() as u32;
            t = t.replace(broken, fixed);
        }
    }
    for (broken, fixed) in MOJIBAKE_2 {
        if t.contains(broken) {
            *count += t.matches(broken).count() as u32;
            t = t.replace(broken, fixed);
        }
    }
    t
}

fn fix_punctuation(text: String, count: &mut u32) -> String {
    // 4+ dots → ellipsis
    let mut t = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        if chars[i] == '.' {
            let mut j = i;
            while j < chars.len() && chars[j] == '.' {
                j += 1;
            }
            if j - i >= 4 {
                *count += 1;
                t.push_str("...");
            } else {
                t.push_str(&chars[i..j].iter().collect::<String>());
            }
            i = j;
            continue;
        }
        t.push(chars[i]);
        i += 1;
    }
    // missing space after sentence punctuation before uppercase
    let chars: Vec<char> = t.chars().collect();
    t.clear();
    for k in 0..chars.len() {
        t.push(chars[k]);
        if k + 1 < chars.len()
            && matches!(chars[k], '.' | '!' | '?')
            && chars[k + 1].is_ascii_uppercase()
        {
            t.push(' ');
            *count += 1;
        }
    }
    // multiple commas → one
    let chars: Vec<char> = t.chars().collect();
    t.clear();
    let mut k = 0;
    while k < chars.len() {
        if chars[k] == ',' {
            let mut j = k;
            while j < chars.len() && chars[j] == ',' {
                j += 1;
            }
            if j - k >= 2 {
                *count += 1;
            }
            t.push(',');
            k = j;
            continue;
        }
        t.push(chars[k]);
        k += 1;
    }
    // runs of 4+ !/? → 3 copies of the last char
    let chars: Vec<char> = t.chars().collect();
    t.clear();
    let mut k = 0;
    while k < chars.len() {
        if chars[k] == '!' || chars[k] == '?' {
            let mut j = k;
            while j < chars.len() && (chars[j] == '!' || chars[j] == '?') {
                j += 1;
            }
            if j - k >= 4 {
                *count += 1;
                let last = chars[j - 1];
                t.push(last);
                t.push(last);
                t.push(last);
            } else {
                t.extend(chars[k..j].iter());
            }
            k = j;
            continue;
        }
        t.push(chars[k]);
        k += 1;
    }
    t
}
