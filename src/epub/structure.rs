//! Ported from epub_structure.py: OPF reference updates, font entries, XHTML/CSS
//! reference rewrites, SVG cover fix, TOC repair/regeneration. All on the
//! in-memory overlay (`entries`), keyed by zip path.

use super::css;
use super::dom::{Child, Node, parse_xml, serialize};
use std::collections::{BTreeMap, HashMap, HashSet};

pub struct ContentFiles {
    pub xhtml: Vec<String>,
    pub css: Vec<String>,
    pub images: Vec<String>,
    pub fonts: Vec<String>,
    pub ncx: Vec<String>,
}

const FONT_TYPES: [&str; 8] = [
    "application/font-woff",
    "application/font-woff2",
    "font/woff",
    "font/woff2",
    "font/ttf",
    "font/otf",
    "application/vnd.ms-opentype",
    "application/x-font-ttf",
];

const FONT_EXTS: [&str; 4] = [".ttf", ".otf", ".woff", ".woff2"];

pub fn basename(path: &str) -> String {
    path.rsplit('/').next().unwrap_or(path).to_string()
}

pub fn unquote(s: &str) -> String {
    percent_encoding::percent_decode_str(s)
        .decode_utf8_lossy()
        .into_owned()
}

pub fn quote_path(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'/' | b':' | b'@' | b'-' | b'.' | b'_' | b'~')
        {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Join a zip dir prefix and a (percent-decoded) relative href into a normalized
/// zip key: `OEBPS` + `items/x.xhtml` → `OEBPS/items/x.xhtml`; `../x` pops.
pub fn join_path(dir: &str, rel: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    if !dir.is_empty() {
        stack.extend(dir.split('/').filter(|s| !s.is_empty() && *s != "."));
    }
    for seg in rel.split('/') {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            stack.pop();
        } else {
            stack.push(seg);
        }
    }
    stack.join("/")
}

pub fn dir_of(key: &str) -> String {
    let mut parts: Vec<&str> = key.split('/').collect();
    parts.pop();
    parts.join("/")
}

fn manifest(opf: &Node) -> Option<&Node> {
    opf.find_local("manifest")
}

pub fn find_content_files(
    opf_root: &Node,
    opf_dir: &str,
    entries: &BTreeMap<String, Vec<u8>>,
) -> ContentFiles {
    let mut files = ContentFiles {
        xhtml: Vec::new(),
        css: Vec::new(),
        images: Vec::new(),
        fonts: Vec::new(),
        ncx: Vec::new(),
    };
    let Some(man) = manifest(opf_root) else {
        return files;
    };
    for item in man.find_all_local("item") {
        let raw = item.attr("href").unwrap_or("");
        let key = join_path(opf_dir, &unquote(raw));
        let mt = item.attr("media-type").unwrap_or("").to_lowercase();
        if mt == "application/xhtml+xml" || mt == "text/html" {
            if entries.contains_key(&key) {
                files.xhtml.push(key);
            }
        } else if mt == "text/css" {
            if entries.contains_key(&key) {
                files.css.push(key);
            }
        } else if mt.starts_with("image/") {
            if entries.contains_key(&key) {
                files.images.push(key);
            }
        } else if mt == "application/x-dtbncx+xml" {
            if entries.contains_key(&key) {
                files.ncx.push(key);
            }
        } else if FONT_TYPES.contains(&mt.as_str()) {
            if entries.contains_key(&key) {
                files.fonts.push(key);
            }
        } else {
            let ext = key
                .rsplit('.')
                .next()
                .map(|e| format!(".{e}"))
                .unwrap_or_default();
            let ext = ext.to_lowercase();
            if FONT_EXTS.contains(&ext.as_str()) && entries.contains_key(&key) {
                files.fonts.push(key);
            }
        }
    }
    files
}

/// `build_rename_map`: drop no-op renames.
pub fn build_rename_map(processed: HashMap<String, String>) -> HashMap<String, String> {
    processed
        .into_iter()
        .filter(|(old, new)| old != new)
        .collect()
}

/// `update_opf`: point manifest entries at renamed image keys.
pub fn update_opf(opf: &mut Node, rename_map: &HashMap<String, String>, opf_dir: &str) {
    let Some(mi) = opf
        .children
        .iter()
        .position(|c| matches!(c, Child::El(e) if e.local() == "manifest"))
    else {
        return;
    };
    let targets: Vec<usize> = opf.children[mi]
        .el_ref()
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            if let Child::El(el) = c
                && el.local() == "item"
            {
                let raw = el.attr("href").unwrap_or("");
                let key = join_path(opf_dir, &unquote(raw));
                if rename_map.contains_key(&key) {
                    return Some(i);
                }
            }
            None
        })
        .collect();
    for i in targets {
        let el = opf.children[mi].el_mut().children[i].el_mut();
        let raw = el.attr("href").unwrap_or("").to_string();
        let key = join_path(opf_dir, &unquote(&raw));
        let new_key = rename_map.get(&key).cloned().unwrap();
        let new_href = if opf_dir.is_empty() {
            new_key
        } else {
            new_key[opf_dir.len() + 1..].to_string()
        };
        el.set_attr("href", &quote_path(&new_href));
        el.set_attr("media-type", "image/jpeg");
    }
}

/// `update_opf_remove_fonts`: drop manifest items for font files.
pub fn update_opf_remove_fonts(opf: &mut Node, opf_dir: &str, font_keys: &[String]) -> usize {
    let names: HashSet<String> = font_keys.iter().map(|k| basename(k)).collect();
    let Some(mi) = opf
        .children
        .iter()
        .position(|c| matches!(c, Child::El(e) if e.local() == "manifest"))
    else {
        return 0;
    };
    let drop: Vec<usize> = opf.children[mi]
        .el_ref()
        .children
        .iter()
        .enumerate()
        .filter_map(|(i, c)| {
            if let Child::El(el) = c
                && el.local() == "item"
            {
                let key = join_path(opf_dir, &unquote(el.attr("href").unwrap_or("")));
                if names.contains(&basename(&key)) {
                    return Some(i);
                }
            }
            None
        })
        .collect();
    for i in drop.iter().rev() {
        opf.children[mi].el_mut().children.remove(*i);
    }
    drop.len()
}

/// `add_image_to_opf`.
pub fn add_image_to_opf(opf: &mut Node, href: &str, id: &str) {
    let mut item = Node::new("item");
    item.attrs.push(("id".to_string(), id.to_string()));
    item.attrs.push(("href".to_string(), href.to_string()));
    item.attrs
        .push(("media-type".to_string(), "image/jpeg".to_string()));
    let mi = opf
        .children
        .iter()
        .position(|c| matches!(c, Child::El(e) if e.local() == "manifest"));
    if let Some(mi) = mi {
        opf.children[mi].el_mut().children.push(Child::El(item));
    }
}

/// `_resolve_reference`: basename lookup in the rename map.
pub fn resolve_reference(href: &str, rename_map: &HashMap<String, String>) -> String {
    let decoded = unquote(href);
    let name = basename(&decoded);
    for (old, new) in rename_map {
        if basename(old) == name {
            return decoded.replace(&name, &basename(new));
        }
    }
    href.to_string()
}

fn basename_map(rename_map: &HashMap<String, String>) -> HashMap<String, String> {
    rename_map
        .iter()
        .map(|(o, n)| (basename(o), basename(n)))
        .collect()
}

/// `update_xhtml_references`: `img@src`, `image@{xlink}href`, inline `style` url().
pub fn update_xhtml_references(root: &mut Node, rename_map: &HashMap<String, String>) -> usize {
    let mut updated = 0usize;
    let bmap = basename_map(rename_map);
    refs_walk(root, rename_map, &bmap, &mut updated);
    updated
}

fn refs_walk(
    node: &mut Node,
    rename_map: &HashMap<String, String>,
    bmap: &HashMap<String, String>,
    updated: &mut usize,
) {
    for child in &mut node.children {
        if let Child::El(el) = child {
            match el.local().as_str() {
                "img" => {
                    if let Some(src) = el.attr("src") {
                        let new = resolve_reference(src, rename_map);
                        if new != src {
                            el.set_attr("src", &new);
                            *updated += 1;
                        }
                    }
                }
                "image" => {
                    if let Some(href) = el.attr_local("href") {
                        let new = resolve_reference(href, rename_map);
                        if new != href {
                            // write back on the key that was found (xlink:href)
                            let key = el
                                .attrs
                                .iter()
                                .find(|(k, _)| k == "xlink:href")
                                .map(|(k, _)| k.clone())
                                .unwrap_or("href".to_string());
                            el.set_attr(&key, &new);
                            *updated += 1;
                        }
                    }
                }
                _ => {}
            }
            if let Some(style) = el.attr("style")
                && style.contains("url(")
            {
                let new_style = css::update_css_urls(style, bmap);
                if new_style != style {
                    el.set_attr("style", &new_style);
                    *updated += 1;
                }
            }
            refs_walk(el, rename_map, bmap, updated);
        }
    }
}

/// `update_css_references` on text: basename-driven `url()` rewrite.
pub fn update_css_references(text: &str, rename_map: &HashMap<String, String>) -> (String, usize) {
    let bmap = basename_map(rename_map);
    let new = css::update_css_urls(text, &bmap);
    if new != text {
        (new, 1)
    } else {
        (text.to_string(), 0)
    }
}

/// `fix_svg_covers`: replace single-image SVG wrappers in the first 3 spine items
/// with plain `<img>` tags.
pub fn fix_svg_covers(opf: &Node, entries: &mut BTreeMap<String, Vec<u8>>, opf_dir: &str) -> usize {
    let Some(spine) = opf.find_local("spine") else {
        return 0;
    };
    let Some(man) = manifest(opf) else {
        return 0;
    };
    let mut id_to_href: HashMap<String, String> = HashMap::new();
    for item in man.find_all_local("item") {
        if let (Some(id), Some(href)) = (item.attr("id"), item.attr("href")) {
            id_to_href.insert(id.to_string(), href.to_string());
        }
    }
    let mut fixed = 0usize;
    for itemref in spine.find_all_local("itemref").into_iter().take(3) {
        let idref = itemref.attr("idref").unwrap_or("");
        let href = id_to_href.get(idref).map(|h| unquote(h));
        let Some(href) = href.filter(|h| !h.is_empty()) else {
            continue;
        };
        let key = join_path(opf_dir, &href);
        let Some(bytes) = entries.get(&key).cloned() else {
            continue;
        };
        let Ok(mut doc_root) = parse_xml(&bytes) else {
            continue;
        };
        let n = fix_svgs_in(&mut doc_root);
        if n > 0 {
            entries.insert(key, serialize(&doc_root).into_bytes());
            fixed += n;
        }
    }
    fixed
}

fn fix_svgs_in(node: &mut Node) -> usize {
    let mut fixed = 0usize;
    let mut i = 0usize;
    while i < node.children.len() {
        if let Child::El(el) = &node.children[i] {
            if el.local() == "svg" {
                let images: Vec<&Node> = el
                    .children
                    .iter()
                    .filter(|c| matches!(c, Child::El(e) if e.local() == "image"))
                    .map(|c| c.el_ref())
                    .collect();
                if images.len() == 1 {
                    let img_href = images[0].attr_local("href").unwrap_or("").to_string();
                    if !img_href.is_empty() {
                        let mut img = Node::new("img");
                        img.attrs.push(("src".to_string(), img_href));
                        img.attrs.push(("alt".to_string(), "Cover".to_string()));
                        img.attrs.push((
                            "style".to_string(),
                            "max-width:100%;max-height:100%;display:block;margin:auto".to_string(),
                        ));
                        node.children[i] = Child::El(img);
                        fixed += 1;
                        i += 1;
                        continue;
                    }
                }
            }
            fixed += fix_svgs_in(node.children[i].el_mut());
            i += 1;
        } else {
            i += 1;
        }
    }
    fixed
}

/// `fix_toc`: verify NCX references; regenerate a TOC when missing/broken.
pub fn fix_toc(
    opf: &mut Node,
    entries: &mut BTreeMap<String, Vec<u8>>,
    opf_dir: &str,
) -> (bool, String) {
    let Some(man) = opf.find_local("manifest") else {
        return (false, "No manifest or spine found".to_string());
    };
    let Some(spine) = opf.find_local("spine") else {
        return (false, "No manifest or spine found".to_string());
    };
    let _ = man;
    // locate the NCX entry
    let mut ncx_href = String::new();
    let mut ncx_id: Option<String> = None;
    for item in opf.find_all_local("item") {
        if item.attr("media-type").unwrap_or("") == "application/x-dtbncx+xml" {
            ncx_href = item.attr("href").unwrap_or("").to_string();
            ncx_id = item.attr("id").map(|s| s.to_string());
            break;
        }
    }
    // spine reading order
    let mut id_to_href: HashMap<String, String> = HashMap::new();
    for item in opf.find_all_local("item") {
        if let (Some(id), Some(href)) = (item.attr("id"), item.attr("href")) {
            id_to_href.insert(id.to_string(), href.to_string());
        }
    }
    let spine_hrefs: Vec<(String, String)> = spine
        .find_all_local("itemref")
        .into_iter()
        .filter_map(|r| {
            let idref = r.attr("idref")?.to_string();
            let href = id_to_href.get(&idref)?.clone();
            Some((idref, href))
        })
        .collect();
    if spine_hrefs.is_empty() {
        return (false, "Empty spine".to_string());
    }

    // existing NCX with entries: verify references
    if !ncx_href.is_empty() {
        let ncx_key = join_path(opf_dir, &unquote(&ncx_href));
        if let Some(bytes) = entries.get(&ncx_key).cloned()
            && let Ok(tree) = parse_xml(&bytes)
        {
            let nav_points: Vec<&Node> = tree
                .find_local("navMap")
                .map(|nm| nm.find_all_local("navPoint"))
                .unwrap_or_default();
            if !nav_points.is_empty() {
                let ncx_dir = dir_of(&ncx_key);
                let broken = nav_points
                    .iter()
                    .filter(|np| {
                        let content = np.find_local("content");
                        let src = content.map(|c| c.attr("src").unwrap_or("")).unwrap_or("");
                        let src_path = src.split('#').next().unwrap_or("");
                        if src_path.is_empty() {
                            return false;
                        }
                        let full = join_path(&ncx_dir, &unquote(src_path));
                        !entries.contains_key(&full)
                    })
                    .count();
                if broken == 0 {
                    return (false, "TOC is valid".to_string());
                }
                // epubkit's reference-fixing is a no-op pass; writing the
                // tree back mirrors its behavior, same report text.
                entries.insert(ncx_key, serialize(&tree).into_bytes());
                return (true, format!("Fixed {broken} broken TOC references"));
            }
        }
    }

    // no valid TOC: regenerate
    let chapters = extract_chapter_info(entries, opf_dir, &spine_hrefs);
    let ncx_key = if ncx_href.is_empty() {
        join_path(opf_dir, "toc.ncx")
    } else {
        join_path(opf_dir, &unquote(&ncx_href))
    };
    let ncx_text = generate_ncx(&chapters);
    entries.insert(ncx_key.clone(), ncx_text.into_bytes());

    if ncx_id.is_none() {
        // add the NCX to the manifest and declare it on the spine
        let mut item = Node::new("item");
        item.attrs.push(("id".to_string(), "ncx".to_string()));
        let href = if ncx_key.starts_with(&format!("{opf_dir}/")) {
            ncx_key[opf_dir.len() + 1..].to_string()
        } else {
            basename(&ncx_key)
        };
        item.attrs.push(("href".to_string(), href));
        item.attrs.push((
            "media-type".to_string(),
            "application/x-dtbncx+xml".to_string(),
        ));
        let man_idx = opf
            .children
            .iter()
            .position(|c| matches!(c, Child::El(e) if e.local() == "manifest"));
        if let Some(i) = man_idx {
            opf.children[i].el_mut().children.push(Child::El(item));
        }
        let spine_idx = opf
            .children
            .iter()
            .position(|c| matches!(c, Child::El(e) if e.local() == "spine"));
        if let Some(i) = spine_idx {
            opf.children[i].el_mut().set_attr("toc", "ncx");
        }
    }
    (
        true,
        format!("Generated TOC with {} entries", chapters.len()),
    )
}

struct Chapter {
    href: String,
    title: String,
}

fn extract_chapter_info(
    entries: &BTreeMap<String, Vec<u8>>,
    opf_dir: &str,
    spine_hrefs: &[(String, String)],
) -> Vec<Chapter> {
    let mut chapters = Vec::new();
    for (i, (_, href)) in spine_hrefs.iter().enumerate() {
        let key = join_path(opf_dir, &unquote(href));
        let mut title = format!("Chapter {}", i + 1);
        if let Some(bytes) = entries.get(&key)
            && let Ok(tree) = parse_xml(bytes)
        {
            let t = tree
                .find_local("title")
                .map(|n| n.all_text())
                .map(|s| s.trim().to_string())
                .unwrap_or_default();
            if !t.is_empty() {
                title = t;
            } else {
                for tag in ["h1", "h2", "h3"] {
                    if let Some(h) = tree.find_local(tag) {
                        let text = h.all_text().trim().to_string();
                        if !text.is_empty() {
                            title = text;
                            break;
                        }
                    }
                }
            }
        }
        chapters.push(Chapter {
            href: href.clone(),
            title,
        });
    }
    chapters
}

fn generate_ncx(chapters: &[Chapter]) -> String {
    let first = chapters
        .first()
        .map(|c| xml_escape(&c.title))
        .unwrap_or_else(|| "Unknown".to_string());
    let mut s = String::from(
        "<?xml version=\"1.0\" encoding=\"utf-8\"?>\n<ncx xmlns=\"http://www.daisy.org/z3986/2005/ncx/\" version=\"2005-1\">\n  <head><meta name=\"dtb:depth\" content=\"1\"/></head>\n  <docTitle><text>",
    );
    s.push_str(&first);
    s.push_str("</text></docTitle>\n  <navMap>\n");
    for (i, c) in chapters.iter().enumerate() {
        s.push_str(&format!(
            "    <navPoint id=\"navPoint-{}\" playOrder=\"{}\"><navLabel><text>{}</text></navLabel><content src=\"{}\"/></navPoint>\n",
            i + 1,
            i + 1,
            xml_escape(&c.title),
            xml_escape_attr(&c.href),
        ));
    }
    s.push_str("  </navMap>\n</ncx>\n");
    s
}

pub fn xml_escape(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(c),
        }
    }
    out
}

fn xml_escape_attr(text: &str) -> String {
    let mut out = String::new();
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            _ => out.push(c),
        }
    }
    out
}
