//! Ported from metadata_handler.py: OPF metadata extraction, store strip,
//! Dublin Core / item add-remove.

use super::dom::{Child, Node};

pub struct Metadata {
    pub title: String,
    pub author: String,
    pub series: String,
    pub series_index: String,
    pub language: String,
    pub cover: String,
}

pub fn extract_metadata(opf_root: &Node) -> Metadata {
    let meta = match opf_root.find_child("metadata") {
        Some(m) => m,
        None => {
            return Metadata {
                title: String::new(),
                author: String::new(),
                series: String::new(),
                series_index: String::new(),
                language: String::new(),
                cover: String::new(),
            };
        }
    };
    let title = meta
        .find_child("title")
        .and_then(|n| n.text_of())
        .unwrap_or_default()
        .trim()
        .to_string();
    let author = meta
        .find_child("creator")
        .and_then(|n| n.text_of())
        .unwrap_or_default()
        .trim()
        .to_string();
    let language = meta
        .find_child("language")
        .and_then(|n| n.text_of())
        .unwrap_or_default()
        .trim()
        .to_string();
    // series + index
    let (series, series_index) = {
        let mut series = String::new();
        let mut index = String::new();
        for meta_key in meta.find_all("meta") {
            let name = meta_key.get_attr("name").unwrap_or_default();
            if name == "series" {
                if let Some(content) = meta_key.get_attr("content") {
                    series = content.to_string();
                }
                if let Some(c) = meta_key.find_child("meta")
                    && c.get_attr("name").unwrap_or_default() == "series:group"
                    && let Some(cc) = c.get_attr("content")
                {
                    series = cc.to_string();
                }
            }
            if name == "series:group"
                && let Some(content) = meta_key.get_attr("content")
            {
                series = content.to_string();
            }
            if name == "belongs-to-collection" {
                series = meta_key.text_of().unwrap_or_default().trim().to_string();
                for inner in meta_key.find_all("meta") {
                    if inner.get_attr("name").unwrap_or_default() == "group-role"
                        && inner.get_attr("content").unwrap_or_default() == "series"
                    {
                        // Calibre marks the collection as a series.
                    }
                }
            }
            if name == "series:index" {
                index = meta_key.get_attr("content").unwrap_or_default().to_string();
            }
        }
        (series, index)
    };
    // Cover reference: epubkit's `_find_cover_id`, three strategies, then the
    // id is resolved to the manifest href.
    let mut cover = String::new();
    let manifest = match opf_root.find_child("manifest") {
        Some(m) => m,
        None => {
            return Metadata {
                title,
                author,
                series,
                series_index,
                language,
                cover,
            };
        }
    };
    let mut cover_id = String::new();
    // Strategy 1: EPUB3 properties="cover-image".
    for item in manifest.find_all("item") {
        if item
            .get_attr("properties")
            .unwrap_or_default()
            .contains("cover-image")
        {
            cover_id = item.get_attr("id").unwrap_or_default().to_string();
            break;
        }
    }
    // Strategy 2: EPUB2 <meta name="cover" content="id"> — scan every meta,
    // the cover meta is rarely the first one.
    if cover_id.is_empty() {
        for m in meta.find_all("meta") {
            if m.get_attr("name").unwrap_or_default() == "cover" {
                cover_id = m.get_attr("content").unwrap_or_default().to_string();
                break;
            }
        }
    }
    // Strategy 3: manifest item with "cover" in the id, image media type.
    if cover_id.is_empty() {
        for item in manifest.find_all("item") {
            let id = item.get_attr("id").unwrap_or_default().to_lowercase();
            let mt = item
                .get_attr("media-type")
                .unwrap_or_default()
                .to_lowercase();
            if id.contains("cover") && mt.starts_with("image/") {
                cover_id = item.get_attr("id").unwrap_or_default().to_string();
                break;
            }
        }
    }
    // Resolve the cover id to its href: the spec says content is a manifest
    // id; calibre-era books sometimes put the href directly, so fall back to
    // a href match.
    if !cover_id.is_empty() {
        for item in manifest.find_all("item") {
            if item.get_attr("id").unwrap_or_default() == cover_id {
                cover = item.get_attr("href").unwrap_or_default().to_string();
                break;
            }
        }
        if cover.is_empty() {
            for item in manifest.find_all("item") {
                if item.get_attr("href").unwrap_or_default() == cover_id {
                    cover = cover_id.clone();
                    break;
                }
            }
        }
    }
    Metadata {
        title,
        author,
        series,
        series_index,
        language,
        cover,
    }
}

const STORE_META_NAMES: [&str; 12] = [
    "calibre:timestamp",
    "calibre:title_sort",
    "calibre:author_link_map",
    "calibre:series",
    "calibre:series_index",
    "calibre:rating",
    "calibre:user_categories",
    "calibre:user_metadata",
    "ibooks:version",
    "ibooks:specified-fonts",
    "Sigil version",
    "dtb:uid",
];

const STORE_META_PREFIXES: [&str; 4] = ["calibre:", "ibooks:", "amazon:", "kindle:"];

pub fn strip_store_metadata(opf_root: &mut Node) -> usize {
    let mut removed = 0usize;
    let meta = match opf_root.find_child_mut("metadata") {
        Some(m) => m,
        None => return 0,
    };
    let drop: Vec<usize> = meta
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            if let Child::El(el) = c {
                if el.local() != "meta" {
                    return None;
                }
                let name = el.get_attr("name").unwrap_or_default();
                let prop = el.get_attr("property").unwrap_or_default();
                if STORE_META_NAMES.contains(&name)
                    || STORE_META_PREFIXES
                        .iter()
                        .any(|p| name.starts_with(p) || prop.starts_with(p))
                {
                    Some(i)
                } else {
                    None
                }
            } else {
                None
            }
        })
        .collect();
    for i in drop.iter().rev() {
        meta.children.remove(*i);
        removed += 1;
    }
    removed
}

pub fn add_items(opf_root: &mut Node, manifest: &Node, spine: &Node) -> usize {
    let mut added = 0usize;
    // nav
    let has_nav = manifest
        .find_all("item")
        .iter()
        .any(|i| i.get_attr("properties").unwrap_or_default().contains("nav"));
    if !has_nav && spine.find_all("itemref").is_empty() {
        let mut item = Node::new("item");
        item.attrs.push(("id".into(), "nav".into()));
        item.attrs.push(("href".into(), "nav.xhtml".into()));
        item.attrs
            .push(("media-type".into(), "application/xhtml+xml".into()));
        item.attrs.push(("properties".into(), "nav".into()));
        let mi = opf_root
            .children
            .iter()
            .position(|c| matches!(c, Child::El(e) if e.local() == "manifest"));
        if let Some(mi) = mi {
            opf_root.children[mi]
                .el_mut()
                .children
                .push(Child::El(item));
            added += 1;
        }
    }
    added
}

pub fn remove_items(opf_root: &mut Node) -> usize {
    let mut removed = 0usize;
    let drop_meta: Vec<usize> = match opf_root.find_child("metadata") {
        Some(m) => m
            .children
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                if let Child::El(el) = c {
                    let content = el.get_attr("content").unwrap_or_default();
                    if el.local() == "meta"
                        && (content == "Google"
                            || content == "Google Books"
                            || content == "Google Play Books"
                            || content == "EPUBDirect"
                            || content == "Publisher")
                    {
                        Some(i)
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .collect(),
        None => Vec::new(),
    };
    let mi = opf_root
        .children
        .iter()
        .position(|c| matches!(c, Child::El(e) if e.local() == "metadata"));
    if let Some(mi) = mi {
        for i in drop_meta.iter().rev() {
            opf_root.children[mi].el_mut().children.remove(*i);
            removed += 1;
        }
    }
    let drop_cover: Vec<usize> = match opf_root.find_child("manifest") {
        Some(m) => m
            .children
            .iter()
            .enumerate()
            .filter_map(|(i, c)| {
                if let Child::El(el) = c {
                    if el.local() == "item"
                        && el.get_attr("properties").unwrap_or_default() == "cover-image"
                    {
                        Some(i)
                    } else {
                        None
                    }
                } else {
                    None
                }
            })
            .collect(),
        None => Vec::new(),
    };
    let mi = opf_root
        .children
        .iter()
        .position(|c| matches!(c, Child::El(e) if e.local() == "manifest"));
    if let Some(mi) = mi {
        for i in drop_cover.iter().rev() {
            opf_root.children[mi].el_mut().children.remove(*i);
            removed += 1;
        }
    }
    removed
}

pub fn format_filename(title: &str) -> String {
    let mut out: Vec<char> = Vec::new();
    for c in title.chars() {
        if c.is_alphanumeric() || c == ' ' {
            out.push(c);
        }
    }
    let s: String = out
        .iter()
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let s = s.trim().to_string();
    let s = if s.is_empty() { "book".to_string() } else { s };
    let max = 60;
    let mut cut = s.len().min(max);
    while cut > 0 && s.as_bytes()[cut - 1] == b' ' {
        cut -= 1;
    }
    s[..cut].to_string()
}
