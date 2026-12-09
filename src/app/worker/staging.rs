//! The staging dir's helpers: the staged-name stem, the dir scan, and the
//! device-listing refetch after a device mutation.

use std::collections::HashMap;
use std::path::Path;

use crate::app::messages::{Ev, StagedFile};
use crate::config::Config;
use crate::device::{DeviceClient, FileEntry};

use super::WorkerState;

/// The staged name without its format extension: `A.fb2` → `A`, `A.epub` → `A`.
/// Output names (`{stem}.opt.epub`) and the summary modal both need it.
pub(crate) fn staged_stem(name: &str) -> String {
    let lower = name.to_ascii_lowercase();
    for ext in [".epub", ".fb2"] {
        if lower.ends_with(ext) {
            return name[..name.len() - ext.len()].to_string();
        }
    }
    name.to_string()
}

/// The staging dir's files, sorted by name; a missing dir scans as empty, and
/// subdirectories are skipped (the staging dir is flat).
fn scan_staging(dir: &Path) -> std::io::Result<Vec<StagedFile>> {
    let mut files = Vec::new();
    if dir.exists() {
        for entry in std::fs::read_dir(dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                // The download manifest is collision bookkeeping, not a staged book.
                if entry.file_name() == crate::opds::client::DOWNLOAD_MANIFEST {
                    continue;
                }
                files.push(StagedFile {
                    name: entry.file_name().to_string_lossy().to_string(),
                    size: entry.metadata()?.len(),
                });
            }
        }
    }
    files.sort_by(|a, b| a.name.cmp(&b.name));
    Ok(files)
}

/// Scans the staging dir and caches the result for the index-based commands
/// (`UploadStaged` resolves its ticked rows against this list).
pub(super) fn rescan(cfg: &Config, state: &mut WorkerState) -> std::io::Result<Vec<StagedFile>> {
    let files = scan_staging(&cfg.staging_dir())?;
    state.staged = files.clone();
    Ok(files)
}

/// Refetches `path` after a device mutation and caches it, so an expanded folder
/// repaints. `note` is the mutation's own message, used when the listing fails.
pub(super) async fn refetch_listing(
    client: &DeviceClient,
    listings: &mut HashMap<String, Vec<FileEntry>>,
    path: &str,
    note: String,
) -> Ev {
    match client.list(path).await {
        Ok(files) => {
            listings.insert(path.to_string(), files.clone());
            Ev::DeviceFiles {
                path: path.to_string(),
                files,
            }
        }
        Err(e) => Ev::Info(format!("{note}; listing {path} failed: {e}")),
    }
}
