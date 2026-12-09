//! The books pane: server dropdown, root dropdown, search, paging row, and the feed's
//! book rows.

use armas::prelude::*;
use egui::Ui;

use crate::app::paging::{page_link, row_width};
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

        // Row 1 is the trail. The server picker is left of "Root": picking a server
        // rebuilds the worker's client for that config entry and reloads its root.
        // "Root" is the dropdown trigger; arms' Breadcrumb paints the
        // chevron before every item after the first, so the chevron after Root comes from
        // here. Clicking a crumb truncates the trail back to it.
        ui.horizontal(|ui| {
            // The settings gear rides at the left end of the trail row: the window's
            // top bar is gone, so the button that used to sit there lives here.
            if ui::gear_button(ui) {
                self.open_settings();
            }
            let servers = self.cfg.servers.clone();
            let active = self.active_server;
            if let Some(i) = crate::ui::server_menu(ui, &servers, active) {
                self.active_server = i;
                // The feed belongs to the old server; clear it so the rows of the
                // new server's root replace them.
                self.books.clear();
                self.selected_books.clear();
                self.total = None;
                self.per_page = None;
                self.feed_title = "OPDS".to_string();
                // The nav/shelf entries are absolute hrefs of the old server; a
                // click on one opens that URL against the new client and hits the
                // old host, so drop them until the new root arrives.
                self.nav.clear();
                self.shelves.clear();
                self.restart_trail();
                self.send(Cmd::SelectServer(i));
                self.send(Cmd::LoadRoot);
            }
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
            if ui::small_button(ui, "Go") || ui::enter_confirmed(ui, &field) {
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
        // jumping straight to page 782 needs no hopping — the go-to field beside the
        // numbers does exactly that.
        let total_pages = self
            .total
            .zip(self.per_page)
            .map(|(t, p)| t.div_ceil(p))
            .unwrap_or(1);
        if total_pages > 1 {
            // No `.id()`: with an id set, `Pagination::show` keeps the page in the
            // context and ignores `initial_page`, which would desync the page from the
            // feed URL the trail shows.
            //
            // The sibling window widens with the pane, up to four pages per side.
            // The row is measured with `row_width` — armas sizes page buttons from
            // their label's galley, so a row of three-digit pages is far wider than
            // the flat 36 px-per-slot estimate used before, and that estimate used
            // to push the row past the pane and clip the go-to field. The window
            // widens only while the field keeps at least its minimum width; the
            // field then takes what is left of its preferred width after the
            // numbers.
            const GOTO_WIDTH: f32 = 110.0;
            const GOTO_MIN_WIDTH: f32 = 72.0;
            let spacing = ui.spacing().item_spacing.x;
            let avail = ui.available_width();
            let page = self.page;
            let siblings = (1..=4)
                .rev()
                .find(|&s| row_width(ui, page, total_pages, s) + GOTO_MIN_WIDTH + spacing <= avail)
                .unwrap_or(1);
            let pages_width = row_width(ui, page, total_pages, siblings);
            let goto_width = (avail - pages_width - spacing).clamp(GOTO_MIN_WIDTH, GOTO_WIDTH);

            ui.horizontal(|ui| {
                let resp = Pagination::new(self.page, total_pages)
                    .sibling_count(siblings)
                    .show(ui);
                if resp.changed {
                    self.open_page(resp.page);
                }
                let field = ui::TextField::new("Go to page")
                    .width(goto_width)
                    .show(ui, &mut self.goto_page);
                // Enter in the field jumps to the typed page: the single-line
                // `TextEdit` surrenders focus on Enter, and egui does not consume
                // the key, so the press shows up on the response (as in search).
                if ui::enter_confirmed(ui, &field)
                    && let Ok(page) = self.goto_page.trim().parse::<usize>()
                    && (1..=total_pages).contains(&page)
                {
                    self.goto_page.clear();
                    if page != self.page {
                        self.open_page(page);
                    }
                }
            });
        }

        // Selection bar: ticks accumulate, so the count is the upload batch.
        if !self.selected_books.is_empty() {
            ui.horizontal(|ui| {
                ui.label(format!("{} selected", self.selected_books.len()));
            });
        }

        // The status bar is a separate panel, so the list fills the whole central pane.
        ui::fill_list(ui, "book_list", 0.0, |ui| {
            for (i, entry) in self.books.clone().into_iter().enumerate() {
                let open = entry.open_url();
                let selected = self.selected_books.contains(&i);
                let hovered = self.hovered_book == Some(i);
                let row_id = ui.id().with(("book_row", i));
                // The row is the selection toggle. Its clickable strip is reserved and
                // registered before the row is laid out, so a press on the Open button
                // inside the row reaches the button while any other press in the row
                // ticks the row. The strip spans the pane's full current width, so the
                // rows re-flow when the pane is resized; its height is the last frame's
                // band height, which is what the row was painted at behind the text.
                let prev_height = ui
                    .ctx()
                    .data(|d| d.get_temp::<egui::Rect>(row_id))
                    .map_or(0.0, |r| r.height());
                let (strip, row_resp) = {
                    let (_, rect) =
                        ui.allocate_space(egui::vec2(ui.available_width(), prev_height));
                    (rect, ui.interact(rect, row_id, egui::Sense::click()))
                };
                // The selection look is painted inside the band with `StrokeKind::Inside`,
                // so the frame's 1.5px stroke never changes the band's geometry: the band
                // is `ROW_PADDING` wide on every side in both states, and the content
                // laid out inside it is identical ticked or not. (`egui::Frame` grows its
                // rect by `stroke.width` on every side, which is what made a ticked row
                // narrow its inner width and feed a taller band to the next frame.)
                // The band is painted from its rect registered last frame, before the row
                // is laid out, so the fill and frame sit behind the row's text.
                ui::paint_row(ui, strip, &theme, selected, hovered);
                let pad = f32::from(ui::ROW_PADDING);
                let inner = egui::Rect::from_min_max(
                    strip.min + egui::vec2(pad, pad),
                    strip.max - egui::vec2(pad, pad),
                );
                let row = ui.scope_builder(
                    egui::UiBuilder::new()
                        .id_salt(("book_row_scope", i))
                        .max_rect(inner),
                    |ui| {
                        // Two sections: the title and full description on the left,
                        // growing to absorb every spare pixel, and the cover — the Open
                        // button on a feed link row — hugging the right border.
                        let cover_url = entry.cover_url();
                        let cover = cover_url.as_deref().and_then(|u| self.covers.get(u));
                        let cover_w = cover.as_ref().map(|c| c.size[0] as f32).unwrap_or(0.0);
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
                        let middle_w = (cover_x - ui.cursor().min.x - gap).max(120.0);
                        let top = ui.cursor().min.y;
                        let text = ui.horizontal(|ui| {
                            let mid = ui.allocate_ui_with_layout(
                                egui::Vec2::new(middle_w, ui.available_height()),
                                egui::Layout::top_down(egui::Align::LEFT),
                                |ui| {
                                    // Selectable: a press-drag over the title selects its
                                    // text; the row treats the label's click as a click
                                    // on the row (checked after the layout).
                                    let title = ui.add(egui::Label::new(
                                        egui::RichText::new(format!(
                                            "{} - {}",
                                            entry.title, entry.author
                                        ))
                                        .strong()
                                        .heading(),
                                    ));
                                    // Calibre summaries are HTML; the whole text is laid
                                    // out with its formatting, never truncated.
                                    let labels = crate::html::render_segments(
                                        ui,
                                        &crate::html::html_segments(&entry.summary),
                                    );
                                    (title, labels)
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
                            // The row's height is the tallest section as laid out: the
                            // cover (with its Open button below it on a feed row) or the
                            // text column. Nothing is padded.
                            mid.inner
                        });
                        text.inner
                    },
                );
                // The band this frame paints is the strip the next frame makes clickable:
                // its top is the strip's top, and its height is this row's own content
                // height plus the inset on both sides. Taking the strip's bottom as well
                // would make a row ratchet: the strip comes from last frame, so a row that
                // grew for a long annotation on page 3 would keep that height when page 4
                // puts a short annotation at the same index, since the strip never shrinks
                // below what it has already been. Padding the top as well would lift the
                // band 6px over the row above and cover that row's selection frame.
                let band = egui::Rect::from_min_max(
                    strip.min,
                    egui::pos2(strip.max.x, row.response.rect.max.y + pad),
                );
                // The scope consumed only the content's height, so step the cursor down to
                // the band's bottom: the next row must start below this band, not inside
                // its padding.
                let remain = band.max.y - ui.cursor().min.y;
                if remain > 0.0 {
                    ui.allocate_space(egui::Vec2::new(0.0, remain));
                }
                ui.ctx().data_mut(|d| d.insert_temp(row_id, band));
                // The row toggles on a press anywhere in it: the strip under the cover and
                // the gaps takes the click, the title and summary labels take their own
                // click (they are selectable for drag-to-select text), and a label click
                // counts as a press on the row too.
                let text_clicked = row.inner.0.clicked() || row.inner.1.iter().any(|r| r.clicked());
                if row_resp.clicked() || text_clicked {
                    if selected {
                        self.selected_books.retain(|x| *x != i);
                    } else {
                        self.selected_books.push(i);
                    }
                }
                if row_resp.hovered() && ui.rect_contains_pointer(row_resp.rect) {
                    // Repaint as the pointer leaves, so the tint clears.
                    ui.ctx().request_repaint();
                    self.hovered_book = Some(i);
                } else if self.hovered_book == Some(i) {
                    self.hovered_book = None;
                }
            }
        });
    }

    /// Move to `page` of the current feed and open its link. Page links are generated
    /// from the first `next` link, so any page is one hop away.
    fn open_page(&mut self, page: usize) {
        self.page = page;
        if let Some((tpl, from)) = self.first_next.clone()
            && let Some(url) = page_link(&tpl, from, page)
        {
            self.send(Cmd::OpenFeed {
                url,
                title: self.feed_title.clone(),
            });
        }
    }
}
