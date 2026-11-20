//! The books pane: root dropdown, search, paging row, and the feed's book rows.

use armas::prelude::*;
use egui::Ui;

use crate::app::paging::page_link;
use crate::app::{App, Cmd};
use crate::ui;

impl App {
    pub(crate) fn render_books(&mut self, ui: &mut Ui) {
        let theme = ui.ctx().armas_theme();
        // The root dropdown lists the server's top-level containers: the nav links from
        // the root feed, then the shelves. The menu's rows are picked by loop index, so
        // this list is built in the order the menu paints them.
        let targets: Vec<(String, String)> = self
            .nav
            .iter()
            .map(|n| (n.title.clone(), n.href.clone()))
            .chain(
                self.shelves
                    .iter()
                    .map(|s| (s.title.clone(), s.href.clone())),
            )
            .collect();
        let nav_len = self.nav.len();

        // Row 1 is the trail. "Root" is the dropdown trigger; arms' Breadcrumb paints the
        // chevron before every item after the first, so the chevron after Root comes from
        // here. Clicking a crumb truncates the trail back to it.
        ui.horizontal(|ui| {
            let selected = crate::ui::nav_menu(ui, &targets, nav_len);
            ui.label(
                egui::RichText::new(">")
                    .size(theme.typography.base)
                    .color(theme.muted_foreground()),
            );
            let crumbs = self.crumbs.clone();
            let trail_resp = Breadcrumb::new().show(ui, |bc| {
                for (i, c) in crumbs.iter().enumerate() {
                    if i + 1 == crumbs.len() {
                        let _ = bc.item(&c.title, None).current();
                    } else {
                        bc.item(&c.title, None);
                    }
                }
            });
            if let Some(i) = selected
                && let Some((title, href)) = targets.get(i)
            {
                self.restart_trail();
                self.send(Cmd::OpenFeed {
                    url: href.clone(),
                    title: title.clone(),
                });
            }
            if let Some(idx) = trail_resp.clicked
                && let Some(c) = crumbs.get(idx)
            {
                self.crumbs.truncate(idx + 1);
                self.page = 1;
                self.first_next = None;
                self.send(Cmd::OpenFeed {
                    url: c.url.clone(),
                    title: c.title.clone(),
                });
            }
        });

        // The search box queries the feed the trail shows, so the trail is reset first:
        // the results read as a fresh feed.
        ui.add_space(6.0);
        ui.horizontal(|ui| {
            let width = ui.available_width() - 54.0;
            let field = ui::TextField::new("Search books")
                .icon("🔍")
                .width(width)
                .show(ui, &mut self.query);
            // Enter in the field runs the same search as the Go button: the
            // single-line `TextEdit` surrenders focus on Enter, and egui does not
            // consume the key, so the press shows up on the response.
            if ui::small_button(ui, "Go")
                || (field.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
            {
                self.restart_trail();
                self.send(Cmd::Search(self.query.clone()));
            }
        });
        ui.add_space(6.0);

        ui.horizontal(|ui| {
            ui.label(format!("{} books", self.books.len()));
            if let Some(t) = self.total {
                ui.label(format!("of {t}"));
            }
            ui.label(format!("page {}", self.page));
        });

        // Paging. Total pages come from the feed's advertised total/itemsPerPage; each
        // page's link is generated from the first `next` link the server returned, so
        // jumping straight to page 782 needs no hopping. The widest row armas'
        // `Pagination` paints is `[1] … [c-1] [c] [c+1] … [total]`: seven number slots
        // of 36px, plus the Previous and Next labels.
        let total_pages = self
            .total
            .zip(self.per_page)
            .map(|(t, p)| t.div_ceil(p))
            .unwrap_or(1);
        if total_pages > 1 {
            // No `.id()`: with an id set, `Pagination::show` keeps the page in the
            // context and ignores `initial_page`, which would desync the page from the
            // feed URL the trail shows.
            let resp = Pagination::new(self.page, total_pages).show(ui);
            if resp.changed {
                self.page = resp.page;
                if let Some((tpl, from)) = self.first_next.clone()
                    && let Some(url) = page_link(&tpl, from, self.page)
                {
                    self.send(Cmd::OpenFeed {
                        url,
                        title: self.feed_title.clone(),
                    });
                }
            }
        }

        // Selection bar: ticks accumulate, so the count is the upload batch.
        if !self.selected_books.is_empty() {
            ui.horizontal(|ui| {
                ui.label(format!("{} selected", self.selected_books.len()));
            });
        }

        // Hover tints a row one notch off the pane background: 8% toward white on a
        // dark theme, 8% toward black on a light one.
        let dark = ui.ctx().style().visuals.dark_mode;
        let bg = theme.colors.background;
        let hover_bg = armas::lerp_color(
            egui::Color32::from_rgb(bg[0], bg[1], bg[2]),
            if dark {
                egui::Color32::WHITE
            } else {
                egui::Color32::BLACK
            },
            0.08,
        );
        // The status bar is a separate panel, so the list fills the whole central pane.
        ui::fill_list(ui, "book_list", 0.0, |ui| {
            for (i, entry) in self.books.clone().into_iter().enumerate() {
                let open = entry.open_url();
                let selected = self.selected_books.contains(&i);
                // The frame paints its fill before the content, so a ticked row tints
                let bg = if selected {
                    theme.accent()
                } else if self.hovered_book == Some(i) {
                    hover_bg
                } else {
                    egui::Color32::TRANSPARENT
                };
                let row = egui::Frame::new()
                    .fill(bg)
                    .corner_radius(6)
                    .inner_margin(egui::Margin::symmetric(6, 4))
                    .show(ui, |ui| {
                        // Three sections: checkbox at the left, title and full
                        // description in the middle, which grows to absorb every
                        // spare pixel, and the cover — the Open button on a feed
                        // link row — hugging the right border.
                        let cover_url = entry.cover_url();
                        let cover = cover_url.as_deref().and_then(|u| self.covers.get(u));
                        let cover_w = cover.as_ref().map(|c| c.size[0] as f32).unwrap_or(0.0);
                        let cover_h = cover.as_ref().map(|c| c.size[1] as f32).unwrap_or(0.0);
                        let box_w = ui.spacing().icon_width + ui.spacing().button_padding.x * 2.0;
                        let gap = ui.spacing().item_spacing.x;
                        let right = ui.max_rect().max.x;
                        // The right section always fits the row's button, cover
                        // present or not: width is the cover's or the label's.
                        let label_font = egui::FontId::proportional(theme.typography.sm);
                        let button_w = ui
                            .painter()
                            .layout_no_wrap(
                                "Open".to_string(),
                                label_font,
                                egui::Color32::PLACEHOLDER,
                            )
                            .rect
                            .width()
                            + 24.0;
                        let right_w = cover_w.max(button_w);
                        let cover_x = right - right_w;
                        let middle_w = (cover_x - ui.cursor().min.x - box_w - gap * 2.0).max(120.0);
                        let top = ui.cursor().min.y;
                        ui.horizontal(|ui| {
                            if open.is_none() {
                                let mut ticked = selected;
                                // The box rides at the vertical middle of the cover slot;
                                // rows without a cover keep the plain left position.
                                let slot = ui.allocate_ui_with_layout(
                                    egui::Vec2::new(box_w, cover_h),
                                    egui::Layout::centered_and_justified(egui::Direction::TopDown),
                                    |ui| ui.checkbox(&mut ticked, ""),
                                );
                                if slot.inner.changed() {
                                    if ticked {
                                        self.selected_books.push(i);
                                    } else {
                                        self.selected_books.retain(|x| *x != i);
                                    }
                                }
                            }
                            ui.allocate_ui_with_layout(
                                egui::Vec2::new(middle_w, ui.available_height()),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{} - {}",
                                            entry.title, entry.author
                                        ))
                                        .strong()
                                        .heading(),
                                    );
                                    // Calibre summaries are HTML; the whole text is laid
                                    // out with its formatting, never truncated.
                                    crate::html::render_segments(
                                        ui,
                                        &crate::html::html_segments(&entry.summary),
                                    );
                                },
                            );
                            // The right section is pinned to the row's right border:
                            // its rect ends at the frame's inner right edge, wide
                            // enough for the cover and the button.
                            ui.scope_builder(
                                egui::UiBuilder::new()
                                    .id_salt(("cover", i))
                                    .max_rect(egui::Rect::from_min_max(
                                        egui::pos2(cover_x, top),
                                        egui::pos2(right, ui.max_rect().max.y),
                                    ))
                                    .layout(egui::Layout::top_down(if cover.is_some() {
                                        egui::Align::Center
                                    } else {
                                        egui::Align::RIGHT
                                    })),
                                |ui| {
                                    if let (Some(u), Some(image)) = (cover_url.as_ref(), &cover) {
                                        let tex = ui.ctx().load_texture(
                                            u,
                                            image.clone(),
                                            egui::TextureOptions::LINEAR,
                                        );
                                        ui.add(egui::Image::from_texture(&tex));
                                    }
                                    if let Some(url) = open.clone()
                                        && ui::small_button(ui, "Open")
                                    {
                                        self.page = 1;
                                        self.first_next = None;
                                        self.send(Cmd::OpenFeed {
                                            url,
                                            title: entry.title.clone(),
                                        });
                                    }
                                },
                            );
                        });
                        // The row's height is the tallest section as laid out: the
                        // cover (with its Open button below it on a feed row), the
                        // checkbox slot, or the text column. Nothing is padded.
                    });
                if row.response.hovered() && ui.rect_contains_pointer(row.response.rect) {
                    // Repaint as the pointer leaves, so the tint clears.
                    ui.ctx().request_repaint();
                    self.hovered_book = Some(i);
                } else if self.hovered_book == Some(i) {
                    self.hovered_book = None;
                }
            }
        });
    }
}
