//! EPUB optimization pipeline, ported from b1rdmania/epubkit (Python/PIL/lxml)
//! onto this crate's own DOM, image codec, and zip overlay. `.fb2` input is
//! turned into the zip overlay by `fb2::to_book` in step 2, so every step from
//! the OPF on reads the same overlay an EPUB gives. The worker runs
//! `optimize` on each staged book: DRM check → in-memory extract → images →
//! SVG covers → cover generation → reference updates → HTML repair/strip →
//! unused CSS → fonts → whitespace/page breaks → text cleanup → metadata →
//! TOC → artifact cleanup → repack.

pub mod css;
pub mod dom;
pub mod fb2;
pub mod html_cleaner;
pub mod image;
pub mod metadata;
pub mod read;
pub mod repair;
pub mod structure;
pub mod text_cleaner;

use std::collections::{HashMap, HashSet};
use std::path::Path;

use anyhow::{Context as _, Result};
use tracing::info;

use super::config::OptimizeConfig;
use dom::{parse_xml, serialize};
use structure::{basename, dir_of, find_content_files};

pub use image::{DEVICE_X3, DEVICE_X4, GRAY_LEVELS};

/// Image-stage options derived from the user's `OptimizeConfig` (epubkit's
/// `ImageOptions.for_device`).
pub struct OptimizeOptions {
    pub width: u32,
    pub height: u32,
    pub gray_levels: Vec<u8>,
    pub quality: u8,
    pub grayscale: bool,
    pub contrast: bool,
    pub contrast_factor: f32,
    pub dither: bool,
    pub quantize: bool,
    pub light_novel: bool,
}

pub fn options_from(cfg: &OptimizeConfig) -> OptimizeOptions {
    let (width, height) = match cfg.device.as_str() {
        "x3" => DEVICE_X3,
        _ => DEVICE_X4,
    };
    OptimizeOptions {
        width,
        height,
        gray_levels: GRAY_LEVELS.to_vec(),
        quality: 70,
        grayscale: cfg.grayscale,
        contrast: cfg.contrast,
        contrast_factor: 1.5,
        dither: cfg.dither,
        quantize: cfg.quantize,
        light_novel: cfg.light_novel,
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct BookReport {
    pub success: bool,
    pub error: String,
    pub original_size: u64,
    pub optimized_size: u64,
    pub images_converted: usize,
    pub images_total: usize,
    pub formats: Vec<(String, usize)>,
    pub fonts_removed: usize,
    pub css_rules_removed: usize,
    pub svg_covers_fixed: usize,
    pub toc_status: String,
    pub metadata_stripped: usize,
    pub whitespace_cleaned: usize,
    pub attrs_stripped: usize,
    pub text_fixes_total: usize,
    pub text_summary: String,
    pub os_artifacts_removed: usize,
    pub cover_generated: bool,
    pub output_name: String,
}

fn bump(formats: &mut Vec<(String, usize)>, key: &str) {
    if let Some(pair) = formats.iter_mut().find(|(k, _)| k == key) {
        pair.1 += 1;
    } else {
        formats.push((key.to_string(), 1));
    }
}

fn fmt_size(size: u64) -> String {
    let mut s = size as f64;
    for unit in ["B", "KB", "MB", "GB"] {
        if s < 1024.0 {
            return format!("{s:.1} {unit}");
        }
        s /= 1024.0;
    }
    format!("{s:.1} TB")
}

impl BookReport {
    /// `ProcessingReport.summary` from epub_processor.py.
    pub fn summary(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        if self.images_converted > 0 {
            let fmt_parts: Vec<String> = self
                .formats
                .iter()
                .map(|(k, v)| format!("{v} {k}"))
                .collect();
            parts.push(format!(
                "Converted {}/{} images ({})",
                self.images_converted,
                self.images_total,
                fmt_parts.join(", ")
            ));
        }
        if self.fonts_removed > 0 {
            parts.push(format!("Removed {} embedded fonts", self.fonts_removed));
        }
        if self.css_rules_removed > 0 {
            parts.push(format!(
                "Stripped {} unused CSS rules",
                self.css_rules_removed
            ));
        }
        if self.svg_covers_fixed > 0 {
            parts.push(format!(
                "Fixed {} SVG cover wrappers",
                self.svg_covers_fixed
            ));
        }
        if self.cover_generated {
            parts.push("Generated missing cover image".to_string());
        }
        if !self.toc_status.is_empty() {
            parts.push(format!("TOC: {}", self.toc_status));
        }
        if self.metadata_stripped > 0 {
            parts.push(format!(
                "Stripped {} store metadata entries",
                self.metadata_stripped
            ));
        }
        if self.whitespace_cleaned > 0 {
            parts.push(format!(
                "Cleaned {} empty elements",
                self.whitespace_cleaned
            ));
        }
        if self.attrs_stripped > 0 {
            parts.push(format!(
                "Stripped {} unnecessary attributes",
                self.attrs_stripped
            ));
        }
        if self.text_fixes_total > 0 {
            parts.push(format!("Text cleanup: {}", self.text_summary));
        }
        if self.os_artifacts_removed > 0 {
            parts.push(format!(
                "Removed {} OS artifacts",
                self.os_artifacts_removed
            ));
        }
        if self.original_size > 0 && self.optimized_size > 0 {
            let reduction = (1.0 - self.optimized_size as f64 / self.original_size as f64) * 100.0;
            parts.push(format!(
                "Size: {} -> {} ({reduction:.1}% reduction)",
                fmt_size(self.original_size),
                fmt_size(self.optimized_size),
            ));
        }
        if parts.is_empty() {
            "No changes needed".to_string()
        } else {
            parts.join("; ")
        }
    }
}

/// Input the pipeline can open: EPUB (zip) or FictionBook 2, decided by extension
/// like every other format gate in the app (`scan_staging` sees names, not bytes).
pub fn is_supported(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower.ends_with(".epub") || lower.ends_with(".fb2")
}

/// An already-optimized book: the `.opt.epub` suffix the converter appends to
/// its output (`A.epub` → `A.opt.epub`, in the GUI batch and in `xteconvert`).
/// A batch conversion skips these names instead of running the pipeline a
/// second time on them.
pub fn is_optimized(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".opt.epub")
}

/// Run the full pipeline on one file; `input` stays untouched, `output` is
/// written as a valid EPUB. `book` is the `(index, total)` position of this
/// book in a batch, used for the per-step progress log. `progress`, when given,
/// is called after every step with `(step, description)` and must return `true`
/// to continue; returning `false` (a cancel request) stops the pipeline at the
/// step boundary and the output is never written.
pub type Progress = dyn Fn(usize, &str) -> bool;

pub fn optimize(
    input: &Path,
    output: &Path,
    cfg: &OptimizeConfig,
    book: (usize, usize),
    progress: Option<&Progress>,
) -> Result<BookReport> {
    let opts = options_from(cfg);
    let mut report = BookReport {
        original_size: std::fs::metadata(input).map(|m| m.len()).unwrap_or(0),
        ..Default::default()
    };
    const STEPS: usize = 20;
    let name = input
        .file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned();
    macro_rules! step {
        ($m:expr, $d:expr $(,)?) => {
            info!(
                "Processing book {}/{} [{}], step {}/{}: {}",
                book.0, book.1, name, $m, STEPS, $d
            );
            if let Some(p) = progress {
                if !p($m, $d) {
                    return Err(anyhow::anyhow!("conversion cancelled"));
                }
            }
        };
    }

    // Step 1: DRM check.
    step!(1, "DRM check");
    // Step 2: open and extract the zip overlay. A `.fb2` input is built into the
    // same overlay from FictionBook XML in this slot, so the step count stays 20.
    let book = if input
        .to_string_lossy()
        .to_ascii_lowercase()
        .ends_with(".fb2")
    {
        let b = fb2::to_book(input)?;
        let chapters = b.entries.keys().filter(|k| k.ends_with(".xhtml")).count();
        let images = b
            .entries
            .keys()
            .filter(|k| k.starts_with("images/"))
            .count();
        step!(
            2,
            &format!("fb2 → epub: {chapters} chapters, {images} images")
        );
        b
    } else {
        step!(2, "open and extract");
        read::Book::open(input)?
    };
    let opf_key = book.opf_key();
    let mut entries = book.entries;
    if read::has_drm(&entries) {
        report.error =
            "This EPUB is DRM-protected. Please remove DRM first (e.g. using DeDRM with Calibre)."
                .to_string();
        step!(1, "DRM check: DRM-protected, stopping");
        return Ok(report);
    }
    // Step 3: parse the OPF package file.
    step!(3, "parse OPF");
    let opf_dir = dir_of(&opf_key);
    let opf_bytes = entries
        .get(&opf_key)
        .cloned()
        .context("no OPF package file in EPUB")?;
    let mut opf = parse_xml(&opf_bytes)?;

    // Steps 4-5: manifest and metadata.
    step!(4, "manifest");
    step!(5, "metadata");
    let files = find_content_files(&opf, &opf_dir, &entries);
    let meta = metadata::extract_metadata(&opf);

    // Step 6: images.
    let mut processed: HashMap<String, String> = HashMap::new();
    if cfg.images {
        for key in &files.images {
            report.images_total += 1;
            let Some(bytes) = entries.get(key).cloned() else {
                continue;
            };
            let name = basename(key);
            if !image::should_process(&name) {
                continue;
            }
            for result in image::process_image(&bytes, &name, &opts) {
                if !result.was_converted {
                    continue;
                }
                report.images_converted += 1;
                bump(&mut report.formats, &result.format_key);
                let dir = dir_of(key);
                let mut new_key = if dir.is_empty() {
                    result.new_filename.clone()
                } else {
                    format!("{dir}/{}", result.new_filename)
                };
                // `img.png` and `img.jpeg` both want `img.jpg`; the loser keeps
                // the stem and takes a numbering suffix, so no output file is
                // silently overwritten. A `.jpg` keeping its own name (`new_key
                // == key`) is not a collision with its own source entry.
                if new_key != *key {
                    let mut n = 2;
                    let stem = result.new_filename.rsplit_once('.').unwrap().0;
                    while entries.contains_key(&new_key) {
                        new_key = if dir.is_empty() {
                            format!("{stem}_{n}.jpg")
                        } else {
                            format!("{dir}/{stem}_{n}.jpg")
                        };
                        n += 1;
                    }
                }
                entries.insert(new_key.clone(), result.bytes.clone());
                if new_key != *key {
                    entries.remove(key);
                }
                processed.insert(key.clone(), new_key);
            }
        }
        step!(
            6,
            &format!(
                "images: {}/{} converted, {} resized/converted files",
                report.images_converted,
                report.images_total,
                processed.len()
            ),
        );
    } else {
        step!(6, "images: off");
    }

    // Step 7: SVG cover wrappers.
    if cfg.svg_cover {
        report.svg_covers_fixed = structure::fix_svg_covers(&opf, &mut entries, &opf_dir);
        step!(7, &format!("SVG covers fixed: {}", report.svg_covers_fixed));
    } else {
        step!(7, "SVG covers: off");
    }

    // Step 8: generate a missing cover.
    if cfg.generate_cover && meta.cover.is_empty() {
        let title = if meta.title.is_empty() {
            "Untitled".to_string()
        } else {
            meta.title.clone()
        };
        let levels: Option<&[u8]> = if cfg.quantize {
            Some(&GRAY_LEVELS)
        } else {
            None
        };
        let cover = image::generate_cover(&title, &meta.author, opts.width, opts.height, levels)?;
        // Pick the images directory: an existing `images/` or `Images/`
        // prefix, else create `images/` by writing into it.
        let imgs = if opf_dir.is_empty() {
            "images/".to_string()
        } else {
            format!("{opf_dir}/images/")
        };
        let imgs2 = if opf_dir.is_empty() {
            "Images/".to_string()
        } else {
            format!("{opf_dir}/Images/")
        };
        let dir = if entries.keys().any(|k| k.starts_with(&imgs)) {
            imgs
        } else if entries.keys().any(|k| k.starts_with(&imgs2)) {
            imgs2
        } else {
            imgs
        };
        let key = format!("{dir}cover_generated.jpg");
        entries.insert(key.clone(), cover);
        let prefix = format!("{opf_dir}/");
        let href = key.strip_prefix(&prefix).unwrap_or(&key).to_string();
        structure::add_image_to_opf(&mut opf, &href, "cover-image-generated");
        report.cover_generated = true;
        step!(8, &format!("generated missing cover: {key}"));
    } else if cfg.generate_cover {
        step!(8, "cover generation: cover present, nothing to generate");
    } else {
        step!(8, "cover generation: off");
    }

    // Step 9: reference updates for renamed images.
    let rename_map = structure::build_rename_map(processed);
    if !rename_map.is_empty() {
        structure::update_opf(&mut opf, &rename_map, &opf_dir);
        for key in &files.xhtml {
            if let Some(bytes) = entries.get(key).cloned()
                && let Ok(mut root) = parse_xml(&bytes)
                && structure::update_xhtml_references(&mut root, &rename_map) > 0
            {
                entries.insert(key.clone(), serialize(&root).into_bytes());
            }
        }
        for key in &files.css {
            if let Some(bytes) = entries.get(key).cloned() {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let (new, n) = structure::update_css_references(&text, &rename_map);
                if n > 0 {
                    entries.insert(key.clone(), new.into_bytes());
                }
            }
        }
        step!(
            9,
            &format!("renamed image references: {}", rename_map.len()),
        );
    } else {
        step!(9, "renamed image references: none");
    }

    // Step 10: HTML repair on every content file; step 11 strips attrs.
    for key in &files.xhtml {
        if let Some(bytes) = entries.get(key).cloned() {
            let repaired = repair::repair_html(&bytes);
            match parse_xml(&repaired) {
                Ok(mut root) => {
                    if cfg.strip_attrs {
                        report.attrs_stripped +=
                            html_cleaner::strip_unnecessary_attributes(&mut root);
                    }
                    entries.insert(key.clone(), serialize(&root).into_bytes());
                }
                Err(_) => {
                    entries.insert(key.clone(), repaired);
                }
            }
        }
    }
    step!(10, &format!("HTML repaired: {} files", files.xhtml.len()));
    if cfg.strip_attrs {
        step!(
            11,
            &format!("attributes stripped: {}", report.attrs_stripped),
        );
    } else {
        step!(11, "strip attributes: off");
    }

    // Step 12: unused CSS.
    if cfg.unused_css {
        let mut classes = HashSet::new();
        let mut ids = HashSet::new();
        let mut elements = HashSet::new();
        for key in &files.xhtml {
            if let Some(bytes) = entries.get(key).cloned()
                && let Ok(root) = parse_xml(&bytes)
            {
                let (c, i, e) = dom::collect_used_selectors(&root);
                classes.extend(c);
                ids.extend(i);
                elements.extend(e);
            }
        }
        let cvec: Vec<String> = classes.into_iter().collect();
        let ivec: Vec<String> = ids.into_iter().collect();
        let evec: Vec<String> = elements.into_iter().collect();
        for key in &files.css {
            if let Some(bytes) = entries.get(key).cloned() {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let (cleaned, n) = css::remove_unused_css(&text, &cvec, &ivec, &evec);
                report.css_rules_removed += n;
                if n > 0 {
                    entries.insert(key.clone(), cleaned.into_bytes());
                }
            }
        }
        step!(
            12,
            &format!("unused CSS rules removed: {}", report.css_rules_removed),
        );
    } else {
        step!(12, "unused CSS: off");
    }

    // Step 13: embedded fonts — CSS @font-face, files, manifest entries.
    if cfg.fonts {
        for key in &files.css {
            if let Some(bytes) = entries.get(key).cloned() {
                let text = String::from_utf8_lossy(&bytes).into_owned();
                let (cleaned, n) = css::remove_font_face(&text);
                report.fonts_removed += n;
                if n > 0 {
                    entries.insert(key.clone(), cleaned.into_bytes());
                }
            }
        }
        for key in &files.fonts {
            if entries.remove(key).is_some() {
                report.fonts_removed += 1;
            }
        }
        structure::update_opf_remove_fonts(&mut opf, &opf_dir, &files.fonts);
        step!(
            13,
            &format!("embedded fonts removed: {}", report.fonts_removed),
        );
    } else {
        step!(13, "fonts: off");
    }

    // Step 14: whitespace normalization and chapter page breaks.
    if cfg.whitespace {
        for key in &files.xhtml {
            if let Some(bytes) = entries.get(key).cloned()
                && let Ok(mut root) = parse_xml(&bytes)
            {
                report.whitespace_cleaned += html_cleaner::normalize_whitespace(&mut root);
                html_cleaner::add_chapter_page_breaks(&mut root);
                entries.insert(key.clone(), serialize(&root).into_bytes());
            }
        }
        step!(
            14,
            &format!("empty elements cleaned: {}", report.whitespace_cleaned),
        );
    } else {
        step!(14, "whitespace: off");
    }

    // Step 15: text cleanup.
    if cfg.text_cleanup {
        let mut aggregate = text_cleaner::TextReport::default();
        for key in &files.xhtml {
            if let Some(bytes) = entries.get(key).cloned()
                && let Ok(mut root) = parse_xml(&bytes)
            {
                let rep = text_cleaner::clean_text(&mut root, cfg.normalize_quotes);
                if rep.total > 0 {
                    entries.insert(key.clone(), serialize(&root).into_bytes());
                    aggregate.merge(&rep);
                }
            }
        }
        report.text_fixes_total = aggregate.total as usize;
        report.text_summary = aggregate.summary();
        step!(15, &format!("text fixes: {}", report.text_summary));
    } else {
        step!(15, "text cleanup: off");
    }

    // Step 16: store metadata.
    if cfg.clean_metadata {
        report.metadata_stripped = metadata::strip_store_metadata(&mut opf);
        step!(
            16,
            &format!("store metadata stripped: {}", report.metadata_stripped),
        );
    } else {
        step!(16, "store metadata: off");
    }

    // Step 17: TOC.
    if cfg.fix_toc {
        let (_fixed, msg) = structure::fix_toc(&mut opf, &mut entries, &opf_dir);
        report.toc_status = msg;
        step!(17, &report.toc_status);
    } else {
        step!(17, "TOC: off");
    }

    // Step 18: OS artifacts.
    report.os_artifacts_removed = read::remove_os_artifacts(&mut entries);
    step!(
        18,
        &format!("OS artifacts removed: {}", report.os_artifacts_removed),
    );

    // Step 19: persist the edited OPF, repackage.
    entries.insert(opf_key.clone(), serialize(&opf).into_bytes());
    read::package_epub(&entries, output)?;
    step!(19, &format!("repacked {} entries", entries.len()));
    report.optimized_size = std::fs::metadata(output).map(|m| m.len()).unwrap_or(0);
    report.output_name = metadata::format_filename(&meta.title);
    report.success = true;
    // Step 20: total.
    let reduction = if report.original_size > 0 {
        (1.0 - report.optimized_size as f64 / report.original_size as f64) * 100.0
    } else {
        0.0
    };
    step!(
        20,
        &format!(
            "total: {} -> {} ({reduction:.1}% reduction), {} images converted",
            fmt_size(report.original_size),
            fmt_size(report.optimized_size),
            report.images_converted
        ),
    );
    Ok(report)
}
