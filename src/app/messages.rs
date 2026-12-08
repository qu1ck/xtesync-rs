//! The commands and events the UI and the worker trade, and the words the status bar
//! shows for each command.

use crate::config::Config;
use crate::device::{DeviceStatus, FileEntry};
use crate::opds::{Entry, Nav, Shelf};

#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    LoadRoot,
    /// Rebuild the OPDS client for `servers[idx]` and reload the root listing.
    SelectServer(usize),
    OpenFeed {
        url: String,
        title: String,
    },
    Search(String),
    /// Download every ticked book (indexes into the worker's feed list) into staging.
    DownloadSelected(Vec<usize>),
    /// Fetch + thumbnail one cover image; answered by `Ev::Cover` or `Ev::NoCover`.
    FetchCover {
        url: String,
    },
    /// The cover URLs the visible feed needs now; in-flight jobs for any other URL are
    /// cancelled, so navigating away drops stale downloads.
    CoversWanted(Vec<String>),
    RefreshDevice,
    DeviceList(String),
    /// Scan the staging dir; answered by `Ev::Staged`.
    RescanStaging,
    /// Convert every staged `.epub`, one book per command turn; answered by
    /// `Ev::ConversionProgress` per pipeline step and `Ev::Converted` at the end.
    ConvertStaged,
    /// The worker's own continuation in the conversion batch: convert the next
    /// queued book, or finish the batch. Only `ConvertStaged` ever queues it.
    ConvertStep,
    /// Stop the running conversion after the current book; the worker answers with
    /// `Ev::Converted` carrying the reports of the books done so far.
    CancelConvert,
    /// Stop the running download/upload batch after the current book, like
    /// [`CancelConvert`] does for conversion; the batch's terminal event answers
    /// with the cancelled summary, which is what closes the popup.
    CancelTransfer,
    /// Delete every file in the staging dir.
    ClearStaging,
    /// Upload every ticked staged file to `dest` (the folder picked in the tree).
    UploadStaged(Vec<usize>, String),
    /// Download / delete one device file by its full device path.
    DeviceDownload(String),
    DeviceDelete(String),
    /// Create a folder named `name` inside `parent` on the device.
    DeviceMkdir(String, String),
    /// Rebuild the OPDS client for `servers[idx]` from the applied config.
    ApplyConfig(Config, usize),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Ev {
    Root {
        nav: Vec<Nav>,
        shelves: Vec<Shelf>,
    },
    Feed {
        title: String,
        url: String,
        books: Vec<Entry>,
        next: Option<String>,
        prev: Option<String>,
        total: Option<usize>,
        per_page: Option<usize>,
    },
    DeviceStatus(DeviceStatus),
    DeviceFiles {
        path: String,
        files: Vec<FileEntry>,
    },
    /// An upload batch finished; the refetched destination listing travels with it, so
    /// an expanded destination folder repaints with the new books.
    Uploaded {
        dest: String,
        files: Vec<FileEntry>,
        msg: String,
    },
    /// The staging dir as just scanned (sorted by name), plus the message to show.
    Staged {
        files: Vec<StagedFile>,
        msg: String,
    },
    /// Every staged book converted; one `(staged name, report)` pair per book, in
    /// staged order, plus the status line to show. The UI opens the summary modal
    /// with these.
    Converted {
        reports: Vec<(String, crate::epub::BookReport)>,
        msg: String,
    },
    /// One pipeline step of one book done, for the progress popup: the step text
    /// ("Book 2/5 [Dracula], step 7/20: images: …") and the overall fraction.
    ConversionProgress {
        text: String,
        fraction: f32,
    },
    /// One book of a download or upload batch, for the transfer progress popup: the
    /// line the worker reported ("Downloading book 2/5 [Dune.epub]") and the fraction
    /// of books done before this one. Per-book only, never bytes; the batch's own
    /// terminal event (`Ev::Staged`, `Ev::Uploaded`, or the failure event) closes
    /// the popup.
    TransferProgress {
        text: String,
        fraction: f32,
    },
    Info(String),
    Warn(String),
    Error(String),
    /// A cover arrived, decoded and scaled to the configured `cover_size`.
    Cover {
        url: String,
        image: std::sync::Arc<egui::ColorImage>,
    },
    /// The cover fetch failed (404, non-image); the url is never requested again.
    NoCover {
        url: String,
    },
    /// The last HTTP request the worker made: verb, URL, response code. Sent before the
    /// command's own event, so the status bar updates in the same drain pass and the
    /// command event stays the one that clears `pending`.
    Http {
        url: String,
        method: String,
        status: u16,
    },
}
/// One breadcrumb: the feed title and the URL that shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Crumb {
    pub title: String,
    pub url: String,
}

/// One file in the staging dir, as the scan last saw it.
#[derive(Debug, Clone, PartialEq)]
pub struct StagedFile {
    pub name: String,
    pub size: u64,
}

/// What the status bar shows while a command is in flight: the action in words, not the
/// `Debug` form of `Cmd` (`DeviceList("/")` reads badly in a status line).
pub(crate) fn status_words(cmd: &Cmd) -> String {
    match cmd {
        Cmd::LoadRoot => "loading catalog root".to_string(),
        Cmd::SelectServer(i) => format!("selecting server {i}"),
        Cmd::OpenFeed { title, .. } => format!("opening {title}"),
        Cmd::Search(q) => format!("searching {q}"),
        Cmd::DownloadSelected(idxs) => format!("downloading {} books", idxs.len()),
        Cmd::FetchCover { .. } => "fetching cover".to_string(),
        Cmd::CoversWanted(_) => "covers wanted".to_string(),
        Cmd::RefreshDevice => "discovering device".to_string(),
        Cmd::DeviceList(path) => format!("listing {path}"),
        Cmd::RescanStaging => "scanning staging dir".to_string(),
        Cmd::ConvertStaged => "converting staged books".to_string(),
        Cmd::ConvertStep => "converting staged books".to_string(),
        Cmd::CancelConvert => "cancelling conversion".to_string(),
        Cmd::CancelTransfer => "cancelling transfer".to_string(),
        Cmd::ClearStaging => "clearing staging dir".to_string(),
        Cmd::UploadStaged(idxs, dest) => format!("uploading {} books to {dest}", idxs.len()),
        Cmd::DeviceDownload(path) => {
            format!("downloading {}", path.rsplit('/').next().unwrap_or(path))
        }
        Cmd::DeviceDelete(path) => format!("deleting {path}"),
        Cmd::DeviceMkdir(parent, name) => format!("creating folder {name} in {parent}"),
        Cmd::ApplyConfig(_, _) => "applying settings".to_string(),
    }
}
