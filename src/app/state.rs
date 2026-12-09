//! The app's state: every field of [`App`], with what each holds and who writes
//! it. The panes and the event pump read and write these fields directly; the
//! fields that are not `pub` stay inside the `app` module tree.

use std::collections::HashMap;
use tokio::sync::mpsc;

use armas::prelude::*;

use crate::app::{Cmd, Crumb, Ev, SettingsTab, StagedFile, TransferKind};
use crate::config::Config;
use crate::covers::CoverCache;
use crate::device::{DeviceStatus, FileEntry};
use crate::opds::{Entry, Nav, Shelf};
use crate::tree::TreeView;

pub struct App {
    /// Commands to the worker, on an unbounded channel. A feed burst is one
    /// `FetchCover` per advertised cover — a 50-book page sends 51 commands in one
    /// frame — and a bounded queue drops the tail of that burst silently, so the last
    /// rows of the page never get their covers.
    pub(super) tx: mpsc::UnboundedSender<Cmd>,
    pub(super) rx: mpsc::Receiver<Ev>,
    /// Applied config; the worker gets a clone via `Cmd::ApplyConfig`.
    pub cfg: Config,
    /// Live panel widths: what the separators are at now, read back from egui's
    /// panel state every frame, and written to the config file when the app exits.
    pub device_width: f32,
    /// Live staging panel width, seeded from `gui.staging_width`; through a device
    /// drag it trades width with the device pane so the book list keeps its width.
    pub staging_width: f32,
    /// The book list's laid-out width — the left separator's x — read back after
    /// the staging panel is shown every frame. A device drag keeps it fixed:
    /// staging takes whatever the device pane's laid-out left edge leaves beside
    /// it.
    pub books_edge: f32,
    /// The config as last written to the config file: the file loaded at startup,
    /// then the config after every exit write. `save_on_exit` writes the file only
    /// when the live config differs from it.
    pub(super) saved_config: Config,
    /// The config's widths are seeded into egui's panel state on the first frame.
    pub(super) panels_seeded: bool,
    /// Draft copy edited inside the Settings modal.
    pub settings_draft: Config,
    pub settings_open: bool,
    /// Which Settings tab is showing; reset to `General` when the modal opens.
    pub settings_tab: SettingsTab,
    /// Server index in `cfg.servers` for the books-pane server dropdown; startup
    /// loads the first server, so this starts at 0.
    pub active_server: usize,
    /// Which `settings_draft.servers` entry the Settings General tab edits on the
    /// right; resets to 0 when the modal opens.
    pub settings_server: usize,
    /// Frame counter, bumped in `render`; the opening frame is recorded on
    /// `settings_opened_frame` so the backdrop/Escape check ignores it.
    pub frame: usize,
    /// Frame in which the modal was opened; the backdrop/Escape check skips the opening
    /// frame so the click that opened the modal does not close it.
    pub settings_opened_frame: usize,
    /// New-folder prompt: the parent folder on the device, the typed name, and the
    /// opening frame, so the backdrop/Escape check ignores the click that opened it.
    pub new_folder_open: bool,
    pub new_folder_name: String,
    pub new_folder_parent: String,
    pub new_folder_opened_frame: usize,
    /// Frame to request keyboard focus for the name field; cleared once the field has
    /// focus. The card fades in over its first frames, so the field is only focusable
    /// once its rect is visible — pending focus lands on the first visible frame.
    pub new_folder_focus_frame: Option<usize>,
    pub nav: Vec<Nav>,
    pub shelves: Vec<Shelf>,
    pub feed_title: String,
    pub books: Vec<Entry>,
    /// Indexes of books ticked for upload (ascending order of clicks).
    pub selected_books: Vec<usize>,
    /// Staged files, sorted by name, as the worker last scanned them.
    pub staged: Vec<StagedFile>,
    /// Indexes into `staged` ticked for upload.
    pub selected_staged: Vec<usize>,
    /// New staged names (`.opt.epub`) of the books whose conversion succeeded,
    /// parked by `Ev::Converted`; the rescan it triggers delivers the fresh list,
    /// and the next `Ev::Staged` ticks exactly these rows.
    pub(super) auto_select_staged: Option<Vec<String>>,
    /// Breadcrumb trail: the root is implicit; each entry is one opened feed.
    pub crumbs: Vec<Crumb>,
    /// 1-based page of the current feed, tracked from the next/prev clicks.
    pub page: usize,
    pub next_page: Option<String>,
    pub prev_page: Option<String>,
    /// The first `next` link the server returned for this feed, with the page it points
    /// at; page links are generated from it, so jumping to page 782 needs no hopping.
    pub first_next: Option<(String, usize)>,
    pub total: Option<usize>,
    pub per_page: Option<usize>,
    pub query: String,
    /// Scratch text of the books pane's go-to-page field; cleared on every feed load.
    pub goto_page: String,
    pub device_status: Option<DeviceStatus>,
    /// Upload destination: the folder last clicked in the tree, seeded from
    /// `device.upload_dir`.
    pub device_path: String,
    /// Every folder listing fetched so far (device path -> children), so the tree can
    /// show nested levels without re-listing.
    pub device_tree: HashMap<String, Vec<FileEntry>>,
    /// The device file selected for download/delete, by full device path.
    pub selected_file: Option<String>,
    /// The tree widget; its expand and selection state persists across frames.
    pub tree: TreeView,
    pub status_line: String,
    /// The last HTTP request the worker reported: verb, URL, response code. `last_url`
    /// empty means no request has been reported since startup.
    pub last_url: String,
    pub last_method: String,
    pub last_status: u16,
    pub busy: bool,
    /// Decoded cover thumbnails, LRU-evicted once the total pixel bytes exceed
    /// `covers::CACHE_LIMIT` (200 MB).
    pub covers: CoverCache,
    /// Settings modal text for the cover thumbnail height; parsed and clamped on Save.
    pub cover_size_text: String,
    /// The book row the pointer is over; the frame's response from the previous
    /// frame, so the row fills one frame after the pointer enters it.
    pub hovered_book: Option<usize>,
    /// Commands sent and not yet answered by a worker event; keeps the frame loop
    /// repainting while a command is in flight, so events are never left undrained.
    pub pending: usize,
    /// Window-close time for `--quit-after`; eframe's shutdown path then runs
    /// `on_exit`, the same as a window manager close.
    pub quit_after: Option<std::time::Instant>,
    /// Per-book optimization reports from the last ConvertStaged run, in staged order.
    pub summary: Vec<(String, crate::epub::BookReport)>,
    /// Opens the conversion summary modal; cleared when it closes.
    pub summary_open: bool,
    /// The frame the summary opened on; the backdrop close counts only a press that
    /// landed after it, so an in-flight click's release never dismisses the summary.
    pub summary_opened_frame: usize,
    /// The conversion progress popup: active from the Convert click until the batch
    /// answers, the text of the last step the worker reported, the overall fraction,
    /// and the frame the popup opened on.
    pub convert_active: bool,
    pub convert_text: String,
    pub convert_fraction: f32,
    pub convert_opened: usize,
    /// The transfer (download/upload) batch progress: `transfer_active` says a
    /// batch is running — it keeps the frame loop repainting after `pending`
    /// drains, and the batch's terminal event clears it; `transfer_popup` is the
    /// popup's visibility, and every dismissal (the cancel button, Cancel, ✕,
    /// Escape, the backdrop) cancels the batch — the popup closes when the
    /// batch's terminal event arrives; `transfer_kind` picks the popup's title;
    /// the last progress text and fraction the worker reported, and the frame
    /// the popup opened on.
    pub transfer_active: bool,
    pub transfer_popup: bool,
    pub transfer_kind: TransferKind,
    pub transfer_text: String,
    pub transfer_fraction: f32,
    pub transfer_opened: usize,
    pub(super) toasts: ToastManager,
}
