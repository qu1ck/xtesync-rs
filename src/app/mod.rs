//! egui app: three panes — the book list on the left, with the root navigation
//! dropdown and the books search box at its top, the staging panel, then the
//! Crosspoint device pane on the right.
//!
//! All network work runs on a tokio worker task; the UI talks to it over an
//! mpsc channel and drains events every frame.
//!
//! The panes live in `books`, `staging`, `device` and `dialogs`; the page-link helpers
//! in `paging`, the device path helpers in `paths`, the network worker in `worker`, and
//! the messages they trade in `messages`. The state lives in `state`, the startup and
//! exit hooks in `lifecycle`, the event pump in `events`, and the root render in
//! `render`.

pub mod books;
mod device;
mod dialogs;
mod events;
mod lifecycle;
pub mod messages;
pub mod paging;
pub mod paths;
mod render;
pub mod staging;
mod state;
pub mod worker;

use crate::app::messages::status_words;
pub use crate::app::messages::{Cmd, Crumb, Ev, StagedFile};
pub use crate::app::paging::{page_in_url, page_link};
pub use crate::app::worker::{WorkerState, worker};
pub use state::App;

/// The armas theme for the app, with the button palette flattened to one grey.
///
/// Upstream, `Button`'s `Default` variant fills with `primary` — the inverse of
/// the background, white on the dark theme and near-black on the light one — and
/// `Secondary` fills with `secondary`, zinc-100, four grey levels off the light
/// panel, so the app's buttons rendered either opposite the background or nearly
/// merged into it. Both variants the app uses now paint the same grey: 60 on
/// dark, 230 on light. Those are exactly the fills egui gives its own buttons
/// (the inactive `weak_bg_fill` of `Visuals::dark()/light()`), so armas buttons
/// and native egui buttons sit at the same shade, one step off the panel behind
/// them. Nothing else in the app reads `primary`/`secondary` — rows blend
/// `background`/`foreground`/`chart_1`, text fields use `background`/`muted` —
/// so no other widget moves.
pub fn armas_theme(dark: bool) -> armas::prelude::Theme {
    let mut theme = if dark {
        armas::prelude::Theme::dark()
    } else {
        armas::prelude::Theme::light()
    };
    let fill = if dark { [60, 60, 60] } else { [230, 230, 230] };
    let on_fill = if dark { [250, 250, 250] } else { [24, 24, 27] };
    theme.colors.primary = fill;
    theme.colors.primary_foreground = on_fill;
    theme.colors.secondary = fill;
    theme.colors.secondary_foreground = on_fill;
    theme
}

/// The app's font: DejaVu Sans, vendored under `assets/fonts` together with its
/// license. Registered as the first face of both font families by
/// [`install_fonts`]; egui's bundled Ubuntu-Light and Hack stay behind it as
/// fallbacks for the glyphs DejaVu lacks, e.g. emoji.
static DEJAVU_SANS: &[u8] = include_bytes!("../../assets/fonts/DejaVuSans.ttf");

/// Register [`DEJAVU_SANS`] as the first face of both font families, so every
/// glyph the app paints resolves from it; the bundled faces remain as fallbacks.
/// `add_font` only queues the insert; egui applies it at the start of the next
/// pass, ahead of the bundled definitions.
pub fn install_fonts(ctx: &egui::Context) {
    use egui::epaint::text::{FontInsert, FontPriority, InsertFontFamily};
    ctx.add_font(FontInsert::new(
        "DejaVuSans",
        egui::FontData::from_static(DEJAVU_SANS),
        vec![
            InsertFontFamily {
                family: egui::FontFamily::Proportional,
                priority: FontPriority::Highest,
            },
            InsertFontFamily {
                family: egui::FontFamily::Monospace,
                priority: FontPriority::Highest,
            },
        ],
    ));
}

/// The Settings modal's tab: connection, paths and look on `General`, every
/// conversion knob on `Conversion`. The tab is UI state, not config, so it resets to
/// `General` when the modal opens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SettingsTab {
    #[default]
    General,
    Conversion,
}

/// Which transfer a download/upload batch is; the progress popup's title follows
/// it. UI state like [`SettingsTab`], not config.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TransferKind {
    #[default]
    Download,
    Upload,
}

impl TransferKind {
    /// The progress popup's title.
    pub fn title(self) -> &'static str {
        match self {
            TransferKind::Download => "Downloading",
            TransferKind::Upload => "Uploading",
        }
    }

    /// The action noun for the popup's cancel button ("Cancel download").
    pub fn noun(self) -> &'static str {
        match self {
            TransferKind::Download => "download",
            TransferKind::Upload => "upload",
        }
    }
}

/// The side panels' ids, default widths, and the drag limits of their separators.
/// The widths live in the config file (`gui.staging_width`, `gui.device_width`)
/// and are written when the app exits. The separators move independently: a
/// staging drag trades the book list's width against staging's, and a device drag
/// trades staging's against the device pane's, so each side panel's drag limit is
/// capped per frame at what the panel beside it can give up — the book list keeps
/// `MIN_BOOKS_WIDTH` through a staging drag, staging keeps `MIN_STAGING_WIDTH`
/// through a device drag.
pub const DEFAULT_DEVICE_WIDTH: f32 = 300.0;
pub const DEFAULT_STAGING_WIDTH: f32 = 265.0;
pub const MIN_DEVICE_WIDTH: f32 = 200.0;
pub const MAX_DEVICE_WIDTH: f32 = 700.0;
pub const MIN_STAGING_WIDTH: f32 = 250.0;
/// The book list's floor, enforced through the side panels' per-frame drag caps.
pub const MIN_BOOKS_WIDTH: f32 = 250.0;

impl App {
    /// Sends a command to the worker; the UI never blocks.
    pub fn send(&mut self, cmd: Cmd) {
        // `CoversWanted` is a fire-and-forget announcement; the worker answers it with no
        // event, so it must not count as a pending command.
        if matches!(cmd, Cmd::CoversWanted(_)) {
            let _ = self.tx.send(cmd);
            return;
        }
        self.busy = true;
        self.status_line = status_words(&cmd);
        if self.tx.send(cmd).is_ok() {
            self.pending += 1;
        }
    }

    /// The Download/Upload click opens the transfer progress popup: the kind picks
    /// the title, the placeholder text holds until the worker's first per-book
    /// event, and the opening frame arms the backdrop/Escape filter exactly like
    /// the Convert click does.
    pub fn open_transfer(&mut self, kind: TransferKind) {
        self.transfer_popup = true;
        self.transfer_active = true;
        self.transfer_kind = kind;
        self.transfer_text = match kind {
            TransferKind::Download => "starting download".to_string(),
            TransferKind::Upload => "starting upload".to_string(),
        };
        self.transfer_fraction = 0.0;
        self.transfer_opened = self.frame;
    }

    /// The gear button opens the Settings modal: the draft starts as a copy of the
    /// live config, the server list selects its first entry, the cover-size field is
    /// seeded from the config, and the General tab is shown. The opening frame arms
    /// the backdrop/Escape filter so the opening click does not immediately close it.
    pub fn open_settings(&mut self) {
        self.settings_draft = self.cfg.clone();
        self.settings_server = 0;
        self.cover_size_text = self.cfg.cover_size().to_string();
        self.settings_open = true;
        self.settings_tab = SettingsTab::General;
        self.settings_opened_frame = self.frame;
    }

    /// A top-level action (nav link, shelf, search) starts a fresh trail: the incoming
    /// feed becomes the tip, so the trail never keeps feeds from an unrelated branch.
    pub fn restart_trail(&mut self) {
        self.crumbs.clear();
        self.page = 1;
        self.next_page = None;
        self.prev_page = None;
        self.first_next = None;
    }
}
