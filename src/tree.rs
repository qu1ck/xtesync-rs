//! Device tree view: a vendored copy of `armas_basic`'s `TreeView` (armas-basic
//! 0.2.2, `components/tree_view.rs`) adapted for the device pane:
//!
//! - every folder row gets a +/- box on its left that expands/collapses it;
//! - clicking a row (folder or file) selects it: a folder is the upload destination,
//!   a file is the download/delete target. The stock component binds a folder row
//!   click to expand/collapse, which is why the rows are handled here.

use armas::Theme;
use armas::ext::ArmasContextExt;
use egui::{Align2, FontId, Pos2, Response, Sense, Stroke, Ui, Vec2};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

const ITEM_GAP: f32 = 0.0;
const ITEM_PADDING_X: f32 = 8.0;
const CORNER_RADIUS: f32 = 4.0;
const INDENT_WIDTH: f32 = BOX_SIZE + BOX_GAP;
/// The +/- box column, left of every folder row; files reserve the same width so
/// their names line up with folder names.
const BOX_SIZE: f32 = 14.0;
const BOX_GAP: f32 = 4.0;
/// A trunk column's state in a row's prefix: no dots, dots down to the row's
/// middle (the trunk ends here), dots down to the row's bottom.
const LINE_NONE: u8 = 0;
const LINE_STOP: u8 = 1;
const LINE_FULL: u8 = 2;

/// A tree view item (file or folder).
#[derive(Debug, Clone, PartialEq)]
pub struct TreeItem {
    pub name: String,
    pub path: PathBuf,
    pub is_directory: bool,
}

impl TreeItem {
    pub fn file(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
            is_directory: false,
        }
    }

    pub fn folder(name: impl Into<String>, path: impl Into<PathBuf>) -> Self {
        Self {
            name: name.into(),
            path: path.into(),
            is_directory: true,
        }
    }
}

/// Response from the tree view.
#[derive(Debug, Clone)]
pub struct TreeViewResponse {
    pub response: Response,
    /// Row selected this frame: a folder is the upload destination, a file the target.
    pub selected: Option<PathBuf>,
    /// Folder whose +/- box was clicked this frame; the app fetches its children.
    pub toggled: Option<PathBuf>,
}

struct ShowLevelParams<'a> {
    parent: Option<&'a PathBuf>,
    width: f32,
    depth: usize,
    /// One state per prefix column of a row at this level, `LINE_*` above.
    flags: Vec<u8>,
    selected: &'a mut Option<PathBuf>,
    toggled: &'a mut Option<PathBuf>,
    theme: &'a Theme,
}

struct ShowItemParams<'a> {
    item: &'a TreeItem,
    width: f32,
    depth: usize,
    flags: Vec<u8>,
    selected: &'a mut Option<PathBuf>,
    toggled: &'a mut Option<PathBuf>,
    theme: &'a Theme,
}

/// Hierarchical tree view with +/- boxes on folders.
#[derive(Clone, Default)]
pub struct TreeView {
    selected: Option<PathBuf>,
    expanded: HashSet<String>,
    width: f32,
    height: f32,
    item_height: f32,
    items: Vec<TreeItem>,
    root_path: String,
    show_lines: bool,
}

impl TreeView {
    pub fn new() -> Self {
        Self {
            root_path: "/".to_string(),
            item_height: 24.0,
            show_lines: true,
            ..Default::default()
        }
    }

    /// Set width (0 = fill available).
    #[must_use]
    pub const fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    /// Set height (0 = fill available).
    #[must_use]
    pub const fn height(mut self, height: f32) -> Self {
        self.height = height;
        self
    }

    #[must_use]
    pub fn items(mut self, items: Vec<TreeItem>) -> Self {
        self.items = items;
        self
    }

    /// Set root path for filtering.
    #[must_use]
    pub fn root_path(mut self, path: impl Into<String>) -> Self {
        self.root_path = path.into();
        self
    }

    /// Show tree connection lines.
    #[must_use]
    pub const fn show_lines(mut self, show: bool) -> Self {
        self.show_lines = show;
        self
    }

    /// Marks one folder expanded (the state a +/- box click produces).
    #[must_use]
    pub fn expand(mut self, path: impl Into<String>) -> Self {
        self.expanded.insert(path.into());
        self
    }

    pub const fn selected(&self) -> Option<&PathBuf> {
        self.selected.as_ref()
    }

    pub fn is_expanded(&self, path: &Path) -> bool {
        self.expanded.contains(&path.to_string_lossy().to_string())
    }

    fn toggle(&mut self, path: &Path) {
        let key = path.to_string_lossy().to_string();
        if !self.expanded.remove(&key) {
            self.expanded.insert(key);
        }
    }

    /// Paints a path as evenly spaced dots: the dotted tree line.
    /// `muted_foreground` is the theme's grey; `border` is nearly background-coloured
    /// in the dark theme, so dots painted with it vanish.
    fn dots(&self, ui: &Ui, path: &[egui::Pos2], color: egui::Color32) {
        for shape in egui::epaint::Shape::dotted_line(path, color, 3.0, 0.8) {
            ui.painter().add(shape);
        }
    }

    /// Show the tree view.
    pub fn show(&mut self, ui: &mut Ui) -> TreeViewResponse {
        let theme = ui.ctx().armas_theme();
        let available = ui.available_size();
        let width = if self.width > 0.0 {
            self.width
        } else {
            available.x
        };
        let height = if self.height > 0.0 {
            self.height
        } else {
            available.y
        };

        let mut selected_this_frame = None;
        let mut toggled_this_frame = None;

        let (rect, response) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());

        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| {
            egui::ScrollArea::vertical()
                .id_salt("tree_view_scroll")
                .show(ui, |ui| {
                    ui.add_space(theme.spacing.xs);
                    let params = ShowLevelParams {
                        parent: None,
                        width,
                        depth: 0,
                        flags: Vec::new(),
                        selected: &mut selected_this_frame,
                        toggled: &mut toggled_this_frame,
                        theme: &theme,
                    };
                    self.show_level(ui, params);
                });
        });

        TreeViewResponse {
            response,
            selected: selected_this_frame,
            toggled: toggled_this_frame,
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    fn show_level(&mut self, ui: &mut Ui, params: ShowLevelParams) {
        let items = self.get_children(params.parent);
        let count = items.len();

        for (i, item) in items.into_iter().enumerate() {
            let is_expanded = item.is_directory && self.is_expanded(&item.path);
            let is_last = i == count - 1;

            // A row's flags: the inherited state of every ancestor column, plus the
            // state of its parent's column for this row - `LINE_STOP` when this row
            // is the last child (the parent's trunk ends at its middle), `LINE_FULL`
            // when it is not.
            let mut row_flags = params.flags.clone();
            row_flags.push(if is_last { LINE_STOP } else { LINE_FULL });
            let show_item_params = ShowItemParams {
                item: &item,
                width: params.width,
                depth: params.depth,
                flags: row_flags.clone(),
                selected: params.selected,
                toggled: params.toggled,
                theme: params.theme,
            };
            self.show_item(ui, show_item_params);
            ui.add_space(ITEM_GAP);

            if is_expanded {
                let path = item.path.clone();
                // The states of the ancestor columns (indices 0..depth-1) carry
                // down: a column that ended at this row's middle draws nothing
                // below, a running column keeps running. This row's own column
                // (index depth, the parent's trunk) is re-pushed per child.
                let child_flags: Vec<u8> = row_flags[..params.depth]
                    .iter()
                    .map(|state| {
                        if *state == LINE_FULL {
                            LINE_FULL
                        } else {
                            LINE_NONE
                        }
                    })
                    .collect();
                let nested_params = ShowLevelParams {
                    parent: Some(&path),
                    width: params.width,
                    depth: params.depth + 1,
                    flags: child_flags,
                    selected: params.selected,
                    toggled: params.toggled,
                    theme: params.theme,
                };
                self.show_level(ui, nested_params);
            }
        }
    }

    #[allow(clippy::needless_pass_by_value)]
    fn show_item(&mut self, ui: &mut Ui, params: ShowItemParams) {
        let is_selected = self.selected.as_ref() == Some(&params.item.path);
        let indent = params.depth as f32 * INDENT_WIDTH;
        let show_lines = self.show_lines && params.depth > 0;

        ui.horizontal(|ui| {
            // Prefix cell, +/- box cell and the row rect sit flush: the box centre is
            // the trunk column of every child level, and the name starts 2px right of
            // the box's right edge.
            ui.spacing_mut().item_spacing.x = 0.0;
            // Tree lines prefix: one dotted trunk column per indent cell, each column
            // centred exactly under the parent folder's +/- box.
            if show_lines {
                let prefix_width = indent;
                let (prefix_rect, _) = ui
                    .allocate_exact_size(Vec2::new(prefix_width, self.item_height), Sense::hover());
                let line_color = params.theme.muted_foreground();
                let mid_y = prefix_rect.center().y;

                // One segment per prefix column: `LINE_NONE` skips the column (its
                // trunk ended at an ancestor row above), `LINE_STOP` draws the trunk
                // down to this row's middle (this row is that column's last child),
                // `LINE_FULL` draws it through the row.
                for level in 0..params.depth {
                    let state = params.flags[level];
                    if state == LINE_NONE {
                        continue;
                    }
                    let trunk_x =
                        prefix_rect.left() + level as f32 * INDENT_WIDTH + INDENT_WIDTH / 2.0;
                    let bottom = if state == LINE_STOP {
                        mid_y
                    } else {
                        prefix_rect.bottom()
                    };
                    self.dots(
                        ui,
                        &[
                            Pos2::new(trunk_x, prefix_rect.top()),
                            Pos2::new(trunk_x, bottom),
                        ],
                        line_color,
                    );
                    if level == params.depth - 1 {
                        // Stub from this row's trunk to its own box.
                        self.dots(
                            ui,
                            &[
                                Pos2::new(trunk_x, mid_y),
                                Pos2::new(prefix_rect.right() + BOX_GAP, mid_y),
                            ],
                            line_color,
                        );
                    }
                }
            } else if indent > 0.0 {
                ui.add_space(indent);
            }

            // The +/- box, left of every folder row; files reserve the same column.
            if params.item.is_directory {
                let (box_rect, box_response) = ui.allocate_exact_size(
                    Vec2::new(BOX_SIZE + BOX_GAP, self.item_height),
                    Sense::click(),
                );
                // A small square box (14 px) centred in the 18 px cell: the cell
                // centre is the trunk column, so the box sits centred over the line
                // above its children.
                let cell_mid = box_rect.center();
                let expanded = self.is_expanded(&params.item.path);
                let box_rect =
                    egui::Rect::from_center_size(cell_mid, Vec2::new(BOX_SIZE, BOX_SIZE));
                // The panel fill sits only ~12/255 below `theme.border()`, so the box
                // is drawn in the glyph's foreground colour: visible on the X4's
                // low-contrast display, and in both themes.
                ui.painter().rect_stroke(
                    box_rect,
                    2.0,
                    Stroke::new(1.5_f32, params.theme.foreground()),
                    egui::StrokeKind::Middle,
                );
                let mid = box_rect.center();
                let arm = box_rect.width() / 2.0 - 2.0;
                // Horizontal arm of the + / - glyph.
                ui.painter().line_segment(
                    [Pos2::new(mid.x - arm, mid.y), Pos2::new(mid.x + arm, mid.y)],
                    Stroke::new(1.5_f32, params.theme.foreground()),
                );
                // Vertical arm only when collapsed, so the box reads + / -.
                if !expanded {
                    ui.painter().line_segment(
                        [Pos2::new(mid.x, mid.y - arm), Pos2::new(mid.x, mid.y + arm)],
                        Stroke::new(1.5_f32, params.theme.foreground()),
                    );
                }
                if expanded {
                    // The folder's trunk runs from the box's bottom edge down to the
                    // cell bottom, then into the children level.
                    self.dots(
                        ui,
                        &[
                            Pos2::new(mid.x, box_rect.bottom()),
                            Pos2::new(mid.x, cell_mid.y + self.item_height / 2.0),
                        ],
                        params.theme.muted_foreground(),
                    );
                }
                if box_response.clicked() {
                    self.toggle(&params.item.path);
                    *params.toggled = Some(params.item.path.clone());
                }
            } else {
                ui.add_space(BOX_SIZE + BOX_GAP);
            }

            // The row: click selects. A folder is the upload destination; a file is
            // the download/delete target.
            let item_width =
                (params.width - indent - ITEM_PADDING_X - BOX_SIZE - BOX_GAP).max(40.0);
            let (rect, response) =
                ui.allocate_exact_size(Vec2::new(item_width, self.item_height), Sense::click());
            let hovered = response.hovered();

            if is_selected || hovered {
                let color = if is_selected {
                    params.theme.accent()
                } else {
                    params.theme.accent().gamma_multiply(0.3)
                };
                ui.painter().rect_filled(rect, CORNER_RADIUS, color);
            }

            let text_color = if is_selected {
                params.theme.accent_foreground()
            } else {
                params.theme.foreground()
            };

            let x = rect.left() + 2.0;
            ui.painter().text(
                Pos2::new(x, rect.center().y),
                Align2::LEFT_CENTER,
                &params.item.name,
                FontId::proportional(13.0),
                text_color,
            );

            if response.clicked() {
                self.selected = Some(params.item.path.clone());
                *params.selected = Some(params.item.path.clone());
            }
        });
    }

    fn get_children(&self, parent: Option<&PathBuf>) -> Vec<TreeItem> {
        let root = PathBuf::from(&self.root_path);

        let mut items: Vec<_> = self
            .items
            .iter()
            .filter(|item| {
                // The top level is the root node alone; its children paint one indent
                // in, under the root row's +/- box.
                if parent.is_none() {
                    return item.path == root;
                }
                let expected = parent.expect("level has a parent");
                item.path.parent() == Some(expected.as_path())
            })
            .cloned()
            .collect();

        // Sort: folders first, then by name.
        items.sort_by(|a, b| match (a.is_directory, b.is_directory) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.name.cmp(&b.name),
        });

        items
    }
}
