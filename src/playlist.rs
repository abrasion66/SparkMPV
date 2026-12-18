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
    scroll_to_selected: bool,
    undo_stack: Vec<(Vec<PathBuf>, usize, Option<usize>)>,
}

impl PlaylistPane {
    pub fn new() -> Self {
        Self {
            items: Vec::new(),
            selected_idx: 0,
            current_index: None,
            scroll_to_selected: false,
            undo_stack: Vec::new(),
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
                return Some(PlaylistAction::Stopped);
            }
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

        let title = format!(
            "1. {} ({})",
            lang.t("Playlist (p)").to_uppercase(),
            self.items.len()
        );

        let is_selected = is_focused || drag_hover;
        let border_color = if is_selected {
            accent_purple()
        } else {
            border_inactive()
        };
        let border_width = if is_selected { 1.5 } else { 1.0 };
        let fill_color = ui.style().visuals.window_fill;

        let frame_resp = egui::Frame::new()
            .fill(fill_color)
            .stroke(Stroke::new(border_width, border_color))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Vec2::new(10.0, 8.0))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new(&title)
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
                });
                ui.add_space(4.0);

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
                                bg_card()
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
                                    accent_cyan()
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
                                    let prefix = if is_playing {
                                        RichText::new("▶").color(accent_green()).strong()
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
                        }
                    });
            });

        let rect = frame_resp.response.rect;
        let clicked = ui.input(|i| {
            (!crate::menu::is_menu_blocking_clicks() && i.pointer.primary_clicked())
                && i.pointer.interact_pos().map_or(false, |p| rect.contains(p))
        });

        (clicked || action.is_some(), action, dropped_here)
    }
}
