//! Ported from html_cleaner.py onto the quick-xml DOM: attribute stripping,
//! empty-paragraph normalization, chapter page breaks.

use super::dom::{Child, Node, local};

const KEEP_ATTRS: [&str; 23] = [
    "class",
    "id",
    "href",
    "src",
    "style",
    "alt",
    "title",
    "type",
    "name",
    "content",
    "charset",
    "http-equiv",
    "xmlns",
    "version",
    "media-type",
    "properties",
    "rel",
    "media",
    "width",
    "height",
    "colspan",
    "rowspan",
    "scope",
];

const KEEP_LOCAL: [&str; 4] = ["href", "src", "type", "lang"];

const STRIP_PREFIXES: [&str; 3] = ["data-", "aria-", "epub:"];

const STRIP_LITERALS: [&str; 16] = [
    "role",
    "tabindex",
    "accesskey",
    "draggable",
    "contenteditable",
    "spellcheck",
    "autocorrect",
    "autocapitalize",
    "autofocus",
    "dir",
    "translate",
    "inputmode",
    "enterkeyhint",
    "hidden",
    "inert",
    "popover",
];

pub fn strip_unnecessary_attributes(root: &mut Node) -> usize {
    let mut removed = 0usize;
    strip_node(root, &mut removed);
    removed
}

fn strip_node(node: &mut Node, removed: &mut usize) {
    let keep: Vec<usize> = (0..node.attrs.len())
        .filter(|i| {
            let (k, _) = &node.attrs[*i];
            let l = local(k);
            if l == "xmlns" {
                return true; // namespace declarations
            }
            let lower = l.to_lowercase();
            if KEEP_ATTRS.contains(&lower.as_str()) {
                return true;
            }
            if KEEP_LOCAL.contains(&l.as_str()) {
                return true;
            }
            if STRIP_PREFIXES.iter().any(|p| lower.starts_with(p)) {
                return false;
            }
            if STRIP_LITERALS.contains(&lower.as_str()) {
                return false;
            }
            true // epubkit keeps everything else
        })
        .collect();
    if keep.len() < node.attrs.len() {
        *removed += node.attrs.len() - keep.len();
        node.attrs = keep
            .iter()
            .map(|i| node.attrs[*i].clone())
            .collect::<Vec<_>>();
    }
    for child in &mut node.children {
        if let Child::El(el) = child {
            strip_node(el, removed);
        }
    }
}

fn is_empty_paragraph(node: &Node) -> bool {
    node.children.iter().all(|c| match c {
        Child::Text(t) => t.trim().is_empty(),
        Child::El(_) => false,
    })
}

type Path = Vec<usize>;

/// `normalize_whitespace` from html_cleaner.py, following `tree.iter()`'s flat
/// document order: empty `p`/`div` elements accumulate into one streak across
/// parents; a non-empty `p`/`div` flushes the streak (keep the first, remove
/// the rest); elements that are not `p`/`div` leave the streak intact. Tail
/// text of a removed element is appended to the previous sibling's tail (or
/// the parent's head text).
pub fn normalize_whitespace(root: &mut Node) -> usize {
    // Pass 1: every p/div in tree.iter() order, recorded with its parent path
    // and pre-removal child index.
    let mut entries: Vec<(Path, usize, bool)> = Vec::new();
    collect_pd(root, &mut Path::new(), &mut entries);
    // Pass 2: the flat streak exactly as Python's single `empty_streak` list
    // behaves, then apply removals last-to-first (per parent, recorded indices
    // stay valid).
    let mut streak: Vec<(Path, usize)> = Vec::new();
    let mut removed = 0usize;
    for (path, idx, empty) in &entries {
        if *empty {
            streak.push((path.clone(), *idx));
        } else if streak.len() > 1 {
            // Keep streak[0]; remove the rest, last-to-first so recorded
            // indices stay valid within a parent.
            for (p, i) in streak[1..].iter().rev() {
                remove_at(root, p, *i, &mut removed);
            }
            streak.clear();
        } else {
            streak.clear();
        }
    }
    if streak.len() > 1 {
        for (p, i) in streak[1..].iter().rev() {
            remove_at(root, p, *i, &mut removed);
        }
    }
    removed
}

fn collect_pd(node: &Node, path: &mut Path, entries: &mut Vec<(Path, usize, bool)>) {
    for (i, child) in node.children.iter().enumerate() {
        if let Child::El(el) = child {
            if matches!(el.local().as_str(), "p" | "div") {
                entries.push((path.clone(), i, is_empty_paragraph(el)));
            }
            path.push(i);
            collect_pd(el, path, entries);
            path.pop();
        }
    }
}

fn remove_at(root: &mut Node, path: &Path, idx: usize, removed: &mut usize) {
    let mut node = &mut *root;
    for &step in path {
        if let Child::El(el) = &mut node.children[step] {
            node = el;
        } else {
            return;
        }
    }
    remove_empty(node, idx, removed);
}

/// Remove one empty `p`/`div` at `idx`, appending its tail text to the previous
/// sibling's tail (or the parent's head text).
fn remove_empty(node: &mut Node, idx: usize, removed: &mut usize) {
    if idx >= node.children.len() {
        return;
    }
    // Tail text: the Text child right after the empty element.
    let tail = if idx + 1 < node.children.len() && matches!(node.children[idx + 1], Child::Text(_))
    {
        match node.children.remove(idx + 1) {
            Child::Text(t) => Some(t),
            _ => None,
        }
    } else {
        None
    };
    node.children.remove(idx);
    if let Some(t) = tail {
        if idx == 0 {
            match node.children.first_mut() {
                Some(Child::Text(head)) => head.push_str(&t),
                _ => node.children.insert(0, Child::Text(t)),
            }
        } else if matches!(node.children[idx - 1], Child::Text(_)) {
            node.children[idx - 1].text_mut().push_str(&t);
        } else {
            // tail slot after the previous sibling element
            match node.children.get_mut(idx) {
                Some(Child::Text(p)) => p.push_str(&t),
                _ => node.children.insert(idx, Child::Text(t)),
            }
        }
    }
    *removed += 1;
}

/// `add_chapter_page_breaks`: inject `h1, h2 { page-break-before: always; }`
/// into `<head>` when no existing style declares it.
pub fn add_chapter_page_breaks(root: &mut Node) -> bool {
    let hi = match root
        .children
        .iter()
        .position(|c| matches!(c, Child::El(e) if e.local() == "head"))
    {
        Some(i) => i,
        None => return false,
    };
    {
        let head = root.children[hi].el_ref();
        for style in head.find_all_local("style") {
            if let Some(text) = style.text_of()
                && text.contains("page-break-before")
            {
                return false;
            }
        }
    }
    let mut style = Node::new("style");
    style
        .attrs
        .push(("type".to_string(), "text/css".to_string()));
    style.children.push(Child::Text(
        "\nh1, h2 { page-break-before: always; }\n".to_string(),
    ));
    root.children[hi].el_mut().children.push(Child::El(style));
    true
}
