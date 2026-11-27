//! xteconvert: CLI EPUB optimizer. Runs the xtesync epubkit pipeline on
//! `.epub` and `.fb2` files with per-step timestamped logging ("Processing
//! book x/y, step m/n"). fb2 input is converted to epub in step 2. Output goes
//! to `<input stem>.opt.epub` next to each input,
//! unless `--out <dir>` is given. Every pipeline flag defaults to on;
//! `--no-<flag>` turns one off. Device presets `--x4` (default, 480x800)
//! and `--x3` (528x792). Exit code is 1 if any book failed.

use std::path::PathBuf;
use std::process::ExitCode;

use xtesync::config::OptimizeConfig;
use xtesync::epub;

fn usage() -> String {
    "usage: xteconvert [flags] file.epub | file.fb2 ...\n\
     \n\
     device, default X4:\n\
     \x20 --x4   480x800\n\
     \x20 --x3   528x792\n\
     \n\
     every pipeline step defaults to on; --no-<flag> turns it off:\n\
     \x20 --no-images, --no-grayscale, --no-dither, --no-quantize, --no-contrast,\n\
     \x20 --no-light-novel, --no-strip-attrs, --no-unused-css, --no-fonts,\n\
     \x20 --no-whitespace, --no-text-cleanup, --no-normalize-quotes,\n\
     \x20 --no-generate-cover, --no-svg-cover, --no-clean-metadata, --no-fix-toc\n\
     \n\
     \x20 --out <dir>   write outputs into <dir> (default: next to each input)\n\
     \x20 -h, --help    this text\n\
     \n\
     \x20 fb2 input is converted to epub first, then optimized\n\
     \n\
     output naming: <input stem>.opt.epub"
        .to_string()
}

fn main() -> ExitCode {
    xtesync::init_logging();
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut cfg = OptimizeConfig::default();
    let mut outdir: Option<PathBuf> = None;
    let mut files: Vec<PathBuf> = Vec::new();
    let mut it = args.into_iter().peekable();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--x4" => cfg.device = "x4".into(),
            "--x3" => cfg.device = "x3".into(),
            "--no-images" => cfg.images = false,
            "--no-grayscale" => cfg.grayscale = false,
            "--no-dither" => cfg.dither = false,
            "--no-quantize" => cfg.quantize = false,
            "--no-contrast" => cfg.contrast = false,
            "--no-light-novel" => cfg.light_novel = false,
            "--no-strip-attrs" => cfg.strip_attrs = false,
            "--no-unused-css" => cfg.unused_css = false,
            "--no-fonts" => cfg.fonts = false,
            "--no-whitespace" => cfg.whitespace = false,
            "--no-text-cleanup" => cfg.text_cleanup = false,
            "--no-normalize-quotes" => cfg.normalize_quotes = false,
            "--no-generate-cover" => cfg.generate_cover = false,
            "--no-svg-cover" => cfg.svg_cover = false,
            "--no-clean-metadata" => cfg.clean_metadata = false,
            "--no-fix-toc" => cfg.fix_toc = false,
            "--out" => match it.next() {
                Some(d) => outdir = Some(PathBuf::from(d)),
                None => {
                    eprintln!("xteconvert: --out needs a directory\n{}", usage());
                    return ExitCode::FAILURE;
                }
            },
            "-h" | "--help" => {
                println!("{}", usage());
                return ExitCode::SUCCESS;
            }
            s if s.starts_with('-') => {
                eprintln!("xteconvert: unknown flag {s}\n{}", usage());
                return ExitCode::FAILURE;
            }
            s => files.push(PathBuf::from(s)),
        }
    }
    if files.is_empty() {
        eprintln!("{}", usage());
        return ExitCode::FAILURE;
    }
    let books: Vec<PathBuf> = files
        .iter()
        .filter(|p| epub::is_supported(&p.to_string_lossy()))
        .cloned()
        .collect();
    let total = books.len();
    if total == 0 {
        eprintln!("xteconvert: no .epub/.fb2 files given");
        return ExitCode::FAILURE;
    }
    let mut failed = 0usize;
    for (i, f) in books.iter().enumerate() {
        let stem = f
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        let out = match &outdir {
            Some(d) => d.join(format!("{stem}.opt.epub")),
            None => f.with_extension("opt.epub"),
        };
        match epub::optimize(f, &out, &cfg, (i + 1, total), None) {
            Ok(r) => {
                if r.success {
                    tracing::info!("{} -> {}: {}", f.display(), out.display(), r.summary());
                } else {
                    tracing::warn!("{} skipped: {}", f.display(), r.error);
                    failed += 1;
                }
            }
            Err(e) => {
                tracing::error!("{} failed: {e:#}", f.display());
                failed += 1;
            }
        }
    }
    if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}
