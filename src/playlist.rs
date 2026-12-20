use crate::config::AppConfig;
use crate::lang::LangManager;
use crate::{
    accent_cyan, accent_green, accent_orange, accent_purple, accent_red, bg_card, border_inactive,
    text_main, text_muted,
};
use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, InputState, Key, RichText, Stroke, Vec2,
};
use std::path::{Path, PathBuf};

pub enum PlaylistAction {
    Play(usize),
    Stopped,
    AddAllFromDir,
    AddSimilar,
}

pub struct PlaylistPane {
    pub items: Vec<PathBuf>,
    pub selected_idx: usize,
    pub current_index: Option<usize>,
    pub shuffle: bool,
    pub next_shuffle_idx: Option<usize>,
    scroll_to_selected: bool,
    undo_stack: Vec<(Vec<PathBuf>, usize, Option<usize>)>,
}

impl PlaylistPane {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            selected_idx: 0,
            current_index: None,
            shuffle: false,
            next_shuffle_idx: None,
            scroll_to_selected: false,
            undo_stack: Vec::new(),
        }
    }

    pub fn focus_selected(&mut self) {
        if !self.items.is_empty() {
            self.selected_idx = self.selected_idx.min(self.items.len() - 1);
            self.scroll_to_selected = true;
        }
    }

    pub fn pick_random_index(&self, exclude: Option<usize>) -> Option<usize> {
        let len = self.items.len();
        if len == 0 {
            return None;
        }
        if len == 1 {
            return Some(0);
        }
        use std::collections::hash_map::RandomState;
        use std::hash::{BuildHasher, Hasher};
        let mut hasher = RandomState::new().build_hasher();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        hasher.write_u128(nanos);
        hasher.write_usize(exclude.unwrap_or(usize::MAX));
        hasher.write_usize(self.selected_idx);
        let h = hasher.finish() as usize;
        if let Some(ex) = exclude.filter(|&e| e < len) {
            let r = h % (len - 1);
            Some(if r >= ex { r + 1 } else { r })
        } else {
            Some(h % len)
        }
    }

    pub fn ensure_next_shuffle(&mut self) {
        if !self.shuffle || self.items.is_empty() {
            self.next_shuffle_idx = None;
            return;
        }
        let len = self.items.len();
        if len == 1 {
            self.next_shuffle_idx = Some(0);
            return;
        }
        let valid = self
            .next_shuffle_idx
            .is_some_and(|idx| idx < len && Some(idx) != self.current_index);
        if !valid {
            self.next_shuffle_idx = self.pick_random_index(self.current_index);
        }
    }

    pub fn pick_next_index(&mut self, current: usize) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        if self.shuffle {
            let len = self.items.len();
            if let Some(next) = self
                .next_shuffle_idx
                .filter(|&n| n < len && (len == 1 || n != current))
            {
                Some(next)
            } else {
                self.pick_random_index(Some(current))
            }
        } else if current + 1 < self.items.len() {
            Some(current + 1)
        } else {
            None
        }
    }

    pub fn format_time(seconds: f64) -> String {
        let total = seconds.max(0.0) as u64;
        let h = total / 3600;
        let m = (total % 3600) / 60;
        let s = total % 60;
        if h > 0 {
            format!("{:02}:{:02}:{:02}", h, m, s)
        } else {
            format!("{:02}:{:02}", m, s)
        }
    }

    pub fn display_stem(path: &Path) -> &str {
        path.file_stem()
            .and_then(|s| s.to_str())
            .or_else(|| path.file_name().and_then(|n| n.to_str()))
            .unwrap_or("Unknown")
    }

    pub fn longest_entry_name(&self) -> Option<&str> {
        self.items
            .iter()
            .map(|p| Self::display_stem(p))
            .max_by_key(|s| s.chars().count())
    }
    fn push_undo(&mut self) {
        if !self.items.is_empty() {
            self.undo_stack.push((self.items.clone(), self.selected_idx, self.current_index));
        }
    }

    pub fn undo(&mut self) -> bool {
        if let Some((prev_items, prev_sel, prev_cur)) = self.undo_stack.pop() {
            self.items = prev_items;
            self.selected_idx = prev_sel.min(self.items.len().saturating_sub(1));
            self.current_index = prev_cur.filter(|&c| c < self.items.len());
            self.scroll_to_selected = true;
            true
        } else {
            false
        }
    }



    pub fn handle_keyboard(&mut self, i: &InputState) -> Option<PlaylistAction> {
        if self.items.is_empty() {
            return None;
        }

        if i.key_pressed(Key::ArrowDown) {
            self.selected_idx = (self.selected_idx + 1).min(self.items.len() - 1);
            self.scroll_to_selected = true;
        }
        if i.key_pressed(Key::ArrowUp) {
            self.selected_idx = self.selected_idx.saturating_sub(1);
            self.scroll_to_selected = true;
        }
        if i.key_pressed(Key::Enter) {
            return Some(PlaylistAction::Play(self.selected_idx));
        }
        if i.key_pressed(Key::Delete) {
            self.push_undo();
            let idx = self.selected_idx;
            self.items.remove(idx);
            let was_playing = self.current_index == Some(idx);
            if let Some(c) = self.current_index {
                if idx < c {
                    self.current_index = Some(c - 1);
                }
            }
            if !self.items.is_empty() {
                self.selected_idx = idx.min(self.items.len() - 1);
                self.scroll_to_selected = true;
            } else {
                self.selected_idx = 0;
            }
            if was_playing {
                self.next_shuffle_idx = None;
                self.ensure_next_shuffle();
                return Some(PlaylistAction::Stopped);
            }
            self.next_shuffle_idx = None;
            self.ensure_next_shuffle();
        }
        None
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        is_focused: bool,
        lang: &LangManager,
        is_dragging_files: bool,
        config: &AppConfig,
    ) -> (bool, Option<PlaylistAction>, bool) {
        self.ui_with_options(ui, is_focused, lang, is_dragging_files, config, false)
    }

    pub fn ui_with_options(
        &mut self,
        ui: &mut egui::Ui,
        is_focused: bool,
        lang: &LangManager,
        is_dragging_files: bool,
        config: &AppConfig,
        transparent: bool,
    ) -> (bool, Option<PlaylistAction>, bool) {
        if !ui.ctx().egui_wants_keyboard_input()
            && ui.input(|i| i.modifiers.ctrl && i.key_pressed(Key::Z))
        {
            self.undo();
        }
        let mut action = None;
        let mut dropped_here = false;
        let pane_rect = ui.max_rect();

        let pointer_over_pane = ui.input(|i| {
            i.pointer
                .hover_pos()
                .map(|p| pane_rect.contains(p))
                .unwrap_or(false)
        });

        let drag_hover = is_dragging_files && pointer_over_pane;
        if drag_hover && ui.input(|i| i.pointer.primary_released()) {
            dropped_here = true;
        }

        let title = lang.entry("Playlist").label;

        let is_selected = is_focused || drag_hover;
        let border_color = if is_selected {
            accent_purple()
        } else {
            border_inactive()
        };
        let border_width = if is_selected { 1.5 } else { 1.0 };
        let fill_color = if transparent {
            let base = ui.style().visuals.window_fill;
            Color32::from_rgba_unmultiplied(base.r(), base.g(), base.b(), 190)
        } else {
            ui.style().visuals.window_fill
        };

        let frame_resp = egui::Frame::new()
            .fill(fill_color)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Vec2::new(10.0, 8.0))
            .outer_margin(0.0)
            .show(ui, |ui| {
                let inner_sz = ui.available_size();
                ui.set_min_size(inner_sz);
                ui.set_max_size(inner_sz);
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(title)
                            .size(12.5)
                            .strong()
                            .color(if is_selected {
                                accent_purple()
                            } else {
                                text_main()
                            }),
                    );
                    ui.add_space(6.0);
                    let sim_btn = egui::Button::new(
                        RichText::new(format!("+ {}", lang.t("Similar")))
                            .size(11.0)
                            .strong()
                            .color(accent_orange()),
                    );
                    if ui
                        .add(sim_btn)
                        .on_hover_text("Add similar episodes or sequels")
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        action = Some(PlaylistAction::AddSimilar);
                    }
                    ui.add_space(6.0);
                    let shuffle_lbl = lang.entry("Shuffle").label;
                    let tooltip = if self.shuffle {
                        shuffle_lbl.clone()
                    } else {
                        lang.entry("Sequential").label
                    };
                    if ui
                        .radio(self.shuffle, shuffle_lbl)
                        .on_hover_text(tooltip)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.shuffle = !self.shuffle;
                        self.next_shuffle_idx = None;
                        self.ensure_next_shuffle();
                    }
                });
                ui.add_space(4.0);

                if self.shuffle {
                    self.ensure_next_shuffle();
                }

                ui.horizontal(|ui| {
                    let clear_btn = egui::Button::new(
                        RichText::new(format!("✕ {}", lang.t("Clear (c)"))).color(accent_red()),
                    );
                    if ui
                        .add(clear_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.push_undo();
                        self.items.clear();
                        self.selected_idx = 0;
                        self.current_index = None;
                        self.next_shuffle_idx = None;
                    }

                    let add_btn = egui::Button::new(
                        RichText::new(format!("+ {}", lang.t("Add Folder (a)")))
                            .color(accent_cyan()),
                    );
                    if ui
                        .add(add_btn)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        action = Some(PlaylistAction::AddAllFromDir);
                    }

                    if drag_hover {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(format!("↓ {}", lang.t("Drop here")))
                                    .size(11.0)
                                    .strong()
                                    .color(accent_purple()),
                            );
                        });
                    }
                });
                ui.add_space(4.0);

                let list_height = ui.available_height().max(20.0);

                egui::ScrollArea::vertical()
                    .id_salt("playlist_scroll")
                    .max_height(list_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut to_play = None;
                        let mut to_remove = None;
                        let row_width = ui.available_width();
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let row_height = 22.0;

                        let blink_on = if self.shuffle && self.next_shuffle_idx.is_some() {
                            ui.ctx()
                                .request_repaint_after(std::time::Duration::from_millis(180));
                            (ui.input(|inp| inp.time) * 2.5).sin() >= 0.0
                        } else {
                            false
                        };

                        for (i, path) in self.items.iter().enumerate() {
                            let name = Self::display_stem(path);
                            let is_playing = self.current_index == Some(i);
                            let is_selected = is_focused && self.selected_idx == i;
                            let saved_ts = config.get_timestamp(path);

                            let (rect, resp) = ui.allocate_exact_size(
                                Vec2::new(row_width, row_height),
                                egui::Sense::click(),
                            );

                            let hovered = resp.hovered();
                            if hovered {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }

                            if is_selected && self.scroll_to_selected {
                                resp.scroll_to_me(Some(egui::Align::Center));
                                self.scroll_to_selected = false;
                            }

                            if resp.clicked() {
                                self.selected_idx = i;
                            }
                            if resp.double_clicked() {
                                to_play = Some(i);
                            }

                            let row_bg = if is_selected {
                                accent_purple().linear_multiply(0.26)
                            } else if hovered {
                                if transparent {
                                    bg_card().linear_multiply(0.82)
                                } else {
                                    bg_card()
                                }
                            } else {
                                Color32::TRANSPARENT
                            };

                            if row_bg != Color32::TRANSPARENT {
                                ui.painter()
                                    .rect_filled(rect, CornerRadius::same(4), row_bg);
                            }
                            if is_selected {
                                ui.painter().rect_stroke(
                                    rect,
                                    CornerRadius::same(4),
                                    Stroke::new(1.0_f32, accent_purple()),
                                    egui::StrokeKind::Inside,
                                );
                            }

                            // 1. Red remove cross on the far left (before track number)
                            let remove_size = Vec2::new(18.0, 18.0);
                            let remove_rect = egui::Rect::from_center_size(
                                egui::pos2(rect.left() + 13.0, rect.center().y),
                                remove_size,
                            );
                            let remove_resp = ui.interact(
                                remove_rect,
                                ui.scope_id().with(("pl_remove", i)),
                                egui::Sense::click(),
                            );
                            if remove_resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                ui.painter().rect_filled(
                                    remove_rect,
                                    CornerRadius::same(3),
                                    bg_card(),
                                );
                            }
                            ui.painter().text(
                                remove_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                "✕",
                                egui::FontId::proportional(10.5),
                                accent_red(),
                            );
                            if remove_resp.clicked() {
                                to_remove = Some(i);
                            }

                            // 2. Saved timestamp aligned to the right edge
                            let mut right_limit = rect.right() - 8.0;
                            if let Some(ts) = saved_ts {
                                let time_str = Self::format_time(ts.pos);
                                let font_id = egui::FontId::monospace(10.5);
                                let color = if is_playing {
                                    accent_green()
                                } else {
                                    accent_purple()
                                };
                                let galley =
                                    ui.fonts_mut(|f| f.layout_no_wrap(time_str, font_id, color));
                                let text_w = galley.size().x;
                                let text_pos = egui::pos2(
                                    right_limit - text_w,
                                    rect.center().y - galley.size().y * 0.5,
                                );
                                ui.painter().galley(text_pos, galley, color);
                                right_limit = text_pos.x - 16.0;
                            }

                            // 3. Track index and filename without extension
                            let content_rect = egui::Rect::from_min_max(
                                egui::pos2(remove_rect.right() + 6.0, rect.top() + 2.0),
                                egui::pos2(
                                    right_limit.max(remove_rect.right() + 30.0),
                                    rect.bottom() - 2.0,
                                ),
                            );

                            ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                                ui.horizontal_centered(|ui| {
                                    let is_next_shuffle =
                                        self.shuffle && !is_playing && self.next_shuffle_idx == Some(i);
                                    let prefix = if is_playing {
                                        RichText::new("▶").color(accent_green()).strong()
                                    } else if is_next_shuffle {
                                        let col = if blink_on {
                                            accent_orange()
                                        } else {
                                            bg_card()
                                        };
                                        RichText::new(format!("{:02}.", i + 1))
                                            .color(col)
                                            .strong()
                                            .monospace()
                                    } else {
                                        RichText::new(format!("{:02}.", i + 1))
                                            .color(text_muted())
                                            .monospace()
                                    };
                                    ui.label(prefix);

                                    let color = if is_playing {
                                        accent_green()
                                    } else {
                                        accent_purple()
                                    };
                                    ui.add(
                                        egui::Label::new(RichText::new(name).color(color))
                                            .truncate(),
                                    );
                                });
                            });
                        }

                        if let Some(i) = to_play {
                            action = Some(PlaylistAction::Play(i));
                        }
                        if let Some(i) = to_remove {
                            self.push_undo();
                            self.items.remove(i);
                            if self.current_index == Some(i) {
                                action = Some(PlaylistAction::Stopped);
                            } else if let Some(c) = self.current_index {
                                if i < c {
                                    self.current_index = Some(c - 1);
                                }
                            }
                            self.next_shuffle_idx = None;
                            self.ensure_next_shuffle();
                        }
                    });
            });

        let rect = frame_resp.response.rect;
        ui.painter().rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(border_width, border_color),
            egui::StrokeKind::Inside,
        );
        let clicked = ui.input(|i| {
            (!crate::menu::is_menu_blocking_clicks() && i.pointer.primary_clicked())
                && i.pointer.interact_pos().map_or(false, |p| rect.contains(p))
        });

        (clicked || action.is_some(), action, dropped_here)
    }
}
