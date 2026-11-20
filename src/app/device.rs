//! The device panel: the folder tree, the upload destination, and the row that creates
//! a folder, downloads, and deletes.

use egui::Ui;

use crate::app::paths::{join_device_path, parent_of};
use crate::app::{App, Cmd};
use crate::tree::TreeItem;
use crate::ui::{self, small_button, small_secondary};

impl App {
    pub(crate) fn render_device(&mut self, ui: &mut Ui) {
        ui.heading("Device");
        if small_button(ui, "Discover + refresh") {
            self.send(Cmd::RefreshDevice);
        }
        ui.label(format!("upload destination: {}", self.device_path));
        // The device root is a row of its own: clicking it sets the upload destination
        // to `/`, and its +/- box fetches the root listing.
        let mut items: Vec<TreeItem> = vec![TreeItem::folder("/", "/")];
        items.extend(self.device_tree.iter().flat_map(|(dir, files)| {
            files.iter().map(move |f| {
                let path = join_device_path(dir, &f.name);
                if f.is_directory {
                    TreeItem::folder(&f.name, &path)
                } else {
                    TreeItem::file(&f.name, &path)
                }
            })
        }));
        // The tree paints its own scroll area, so it takes the panel's height down to
        // the bottom action row directly.
        let tree_h = (ui.available_height() - ui::ACTION_ROW_H).max(24.0);
        self.tree = self
            .tree
            .clone()
            .items(items)
            .width(ui.available_width())
            .height(tree_h);
        let resp = self.tree.show(ui);
        // The +/- box reports the folder it toggled; the worker fetches its children
        // and the next frame paints them under it.
        if let Some(t) = resp.toggled {
            self.send(Cmd::DeviceList(t.to_string_lossy().to_string()));
        }
        // A folder row click sets the upload destination. A file row click selects it
        // as the download/delete target and moves the destination to its parent, so an
        // upload lands next to it.
        if let Some(sel) = resp.selected {
            let path = sel.to_string_lossy().to_string();
            let is_dir = path == "/"
                || self
                    .device_tree
                    .iter()
                    .find_map(|(dir, files)| {
                        files
                            .iter()
                            .find(|f| join_device_path(dir, &f.name) == path)
                            .map(|f| f.is_directory)
                    })
                    .unwrap_or(false);
            if is_dir {
                self.device_path = path.clone();
                self.selected_file = None;
                self.status_line = format!("upload destination: {path}");
            } else {
                let parent = parent_of(&path);
                self.selected_file = Some(path.clone());
                self.device_path = parent.clone();
                self.status_line = format!("selected: {path}, uploads to {parent}");
            }
        }
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            // The prompt targets the folder last clicked in the tree (the upload destination).
            if small_button(ui, "New folder") {
                self.new_folder_parent = self.device_path.clone();
                self.new_folder_name = String::new();
                self.new_folder_open = true;
                self.new_folder_opened_frame = self.frame;
                self.new_folder_focus_frame = Some(self.frame);
            }
            if small_button(ui, "Download")
                && let Some(p) = self.selected_file.clone()
            {
                self.send(Cmd::DeviceDownload(p));
            }
            if small_secondary(ui, "Delete")
                && let Some(p) = self.selected_file.clone()
            {
                self.send(Cmd::DeviceDelete(p));
            }
        });
    }
}
