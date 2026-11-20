//! Painting and bounding: the paragraphs a row shows, and the summary truncation.

use egui::Ui;

use crate::html::{Run, Seg};

/// Paints the segments: paragraphs flow as labelled runs, links are egui hyperlinks.
/// Returns the label responses (not the links, which open their URL on click), so the
/// row can treat a press on its text as a press on the row.
pub fn render_segments(ui: &mut Ui, segs: &[Seg]) -> Vec<egui::Response> {
    let mut labels: Vec<egui::Response> = Vec::new();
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
                    Some(url) => {
                        ui.hyperlink_to(rich, url);
                    }
                    // Selectable: a press-drag over the row's text selects the text
                    // instead of scrolling the list, and the row treats the label's
                    // click as a click on the row.
                    None => labels.push(ui.add(egui::Label::new(rich))),
                }
            }
        });
    }
    labels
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
