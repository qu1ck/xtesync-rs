//! HTML summary extraction: formatting runs, breaks, entities, links, truncation.

mod paint;
mod parse;

use xtesync::html::Seg;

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
