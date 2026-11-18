//! Tiny HTML text extractor for OPDS summaries. Calibre-web puts book comments in
//! `<summary type="html">` using a small tag set: paragraphs, line breaks, bold, italic,
//! links. egui has no HTML widget and there is no ready crate for it, so this maps that
//! subset to styled egui runs; any other tag is dropped and entities are decoded.
//!
//! `parse` turns the markup into runs and breaks; `paint` lays them out and bounds
//! them for the book rows.

pub mod paint;
pub mod parse;

pub use paint::{render_segments, text_len, truncate};
pub use parse::{html_segments, strip_html};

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
