use crate::config::AppConfig;
use crate::explorer::ExplorerPane;
use crate::lang::LangManager;
use crate::playlist::{PlaylistAction, PlaylistPane};
use crate::{accent_green, accent_purple, bg_card, bg_dark, border_inactive, text_main};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, Stroke, Vec2};
use std::path::PathBuf;

pub const SIDE_TAB_HEIGHT: f32 = 28.0;
pub const SIDE_TAB_GAP: f32 = 6.0;

pub struct PlaylistOverlay {
    pub visible: bool,
    pub show_explorer: bool,
    pub last_hovered: bool,
}

impl PlaylistOverlay {
    pub fn new() -> Self {
        Self {
            visible: false,
            show_explorer: false,
            last_hovered: false,
        }
    }

    /// Renders a 50/50 split two-tab header ("Playlist" | "Explorer") above the
    /// standard PlaylistPane / ExplorerPane. Returns `(clicked_explorer_tab, dropped_on_playlist)`.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_side_tabs(
        ui: &mut egui::Ui,
        rect: Rect,
        show_explorer: bool,
        lang: &LangManager,
        transparent: bool,
        is_dragging_files: bool,
    ) -> (Option<bool>, bool) {
        let mut clicked_explorer: Option<bool> = None;
        let mut dropped_on_playlist = false;
        let inner_gap = 6.0_f32;
        let tab_w = ((rect.width() - inner_gap) * 0.5).max(40.0);
        let tab_h = rect.height();

        let pl_rect = Rect::from_min_size(rect.min, Vec2::new(tab_w, tab_h));
        let ex_rect = Rect::from_min_size(
            Pos2::new(rect.left() + tab_w + inner_gap, rect.top()),
            Vec2::new(tab_w, tab_h),
        );

        let ptr_pos = ui.input(|i| {
            i.pointer
                .hover_pos()
                .or_else(|| i.pointer.interact_pos())
                .or_else(|| i.pointer.latest_pos())
        });
        let primary_released = ui.input(|i| i.pointer.primary_released());

        let tabs = [
            (pl_rect, lang.entry("Playlist").label, !show_explorer, false),
            (ex_rect, lang.entry("Explorer").label, show_explorer, true),
        ];

        for (tab_rect, label, active, target_explorer) in tabs {
            let resp = ui.allocate_rect(tab_rect, egui::Sense::click());
            let hovered = resp.hovered();
            let drop_hover =
                !target_explorer && is_dragging_files && ptr_pos.is_some_and(|p| tab_rect.contains(p));
            if hovered || drop_hover {
                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
            }

            let fill = if drop_hover {
                let g = accent_green();
                if transparent {
                    Color32::from_rgba_unmultiplied(g.r(), g.g(), g.b(), 150)
                } else {
                    g.linear_multiply(0.32)
                }
            } else if active {
                if transparent {
                    Color32::from_rgba_unmultiplied(
                        accent_purple().r(),
                        accent_purple().g(),
                        accent_purple().b(),
                        220,
                    )
                } else {
                    accent_purple()
                }
            } else if hovered {
                let c = bg_card();
                if transparent {
                    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 210)
                } else {
                    c.linear_multiply(1.15)
                }
            } else {
                let c = bg_card();
                if transparent {
                    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), 180)
                } else {
                    c
                }
            };

            let stroke_col = if drop_hover {
                accent_green()
            } else if active || hovered {
                accent_purple()
            } else {
                border_inactive()
            };
            let text_col = if drop_hover {
                accent_green()
            } else if active {
                bg_dark()
            } else {
                text_main()
            };

            ui.painter()
                .rect_filled(tab_rect, CornerRadius::same(6), fill);
            ui.painter().rect_stroke(
                tab_rect,
                CornerRadius::same(6),
                Stroke::new(if active || drop_hover { 2.0 } else { 1.0 }, stroke_col),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                tab_rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(12.0),
                text_col,
            );

            if drop_hover && primary_released {
                dropped_on_playlist = true;
            } else if resp.clicked() {
                clicked_explorer = Some(target_explorer);
            }
        }

        (clicked_explorer, dropped_on_playlist)
    }

    /// Renders the exact same 50/50 tabbed Playlist / Explorer panel as Classic
    /// windowed mode, with a semi-transparent background floating on the right
    /// side in fullscreen mode.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        screen_rect: Rect,
        controls_visible: bool,
        playlist: &mut PlaylistPane,
        explorer: &mut ExplorerPane,
        lang: &LangManager,
        config: &mut AppConfig,
    ) -> (Option<PlaylistAction>, Option<Vec<PathBuf>>, Option<PathBuf>, bool) {
        if !self.visible || !controls_visible {
            self.last_hovered = false;
            return (None, None, None, false);
        }

        let mut playlist_action = None;
        let mut added_files = None;
        let mut play_direct = None;
        let mut dropped_to_playlist = false;

        let panel_w = 340.0_f32.min((screen_rect.width() * 0.42).max(260.0));
        let margin_right = 24.0;
        let margin_top = 24.0;
        let margin_bottom = 102.0; // Above floating fullscreen control bar

        let panel_rect = Rect::from_min_max(
            Pos2::new(
                screen_rect.right() - panel_w - margin_right,
                screen_rect.top() + margin_top,
            ),
            Pos2::new(
                screen_rect.right() - margin_right,
                screen_rect.bottom() - margin_bottom,
            ),
        );

        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        self.last_hovered = pointer_pos.map(|p| panel_rect.contains(p)).unwrap_or(false);

        let is_dragging_files = !explorer.dragged_files.is_empty();

        egui::Area::new(egui::Id::unique("fullscreen_playlist_overlay_right"))
            .order(egui::Order::Foreground)
            .fixed_pos(panel_rect.min)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(panel_rect.size());
                ui.set_max_size(panel_rect.size());
                ui.set_clip_rect(panel_rect);

                let tabs_rect =
                    Rect::from_min_size(panel_rect.min, Vec2::new(panel_rect.width(), SIDE_TAB_HEIGHT));
                let content_rect = Rect::from_min_max(
                    Pos2::new(panel_rect.left(), tabs_rect.bottom() + SIDE_TAB_GAP),
                    panel_rect.max,
                );

                let (clicked_tab, dropped_on_tab) = Self::draw_side_tabs(
                    ui,
                    tabs_rect,
                    self.show_explorer,
                    lang,
                    true,
                    is_dragging_files,
                );
                if let Some(target_explorer) = clicked_tab {
                    self.show_explorer = target_explorer;
                }
                if dropped_on_tab {
                    dropped_to_playlist = true;
                }

                // Make pane fill translucent while keeping active theme hue
                let base_win = ui.style().visuals.window_fill;
                let base_panel = ui.style().visuals.panel_fill;
                let base_faint = ui.style().visuals.faint_bg_color;
                let visuals = &mut ui.style_mut().visuals;
                visuals.window_fill = Color32::from_rgba_unmultiplied(
                    base_win.r(),
                    base_win.g(),
                    base_win.b(),
                    190,
                );
                visuals.panel_fill = Color32::from_rgba_unmultiplied(
                    base_panel.r(),
                    base_panel.g(),
                    base_panel.b(),
                    190,
                );
                visuals.faint_bg_color = Color32::from_rgba_unmultiplied(
                    base_faint.r(),
                    base_faint.g(),
                    base_faint.b(),
                    175,
                );

                ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                    ui.set_clip_rect(content_rect);
                    if self.show_explorer {
                        let (_clicked, added, direct) =
                            explorer.ui(ui, true, &playlist.items, lang, config);
                        added_files = added;
                        play_direct = direct;
                    } else {
                        let (_clicked, action, dropped) = playlist.ui_with_options(
                            ui,
                            true,
                            lang,
                            is_dragging_files,
                            config,
                            true,
                        );
                        if dropped {
                            dropped_to_playlist = true;
                        }
                        playlist_action = action;
                    }
                });
            });

        (playlist_action, added_files, play_direct, dropped_to_playlist)
    }
}
