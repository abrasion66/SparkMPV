use crate::config::AppConfig;
use crate::lang::LangManager;
use crate::playlist::{PlaylistAction, PlaylistPane};
use crate::{accent_green, accent_purple, accent_red, bg_card, text_main, text_muted};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Rect, RichText, Stroke, Vec2};

pub struct PlaylistOverlay {
    pub visible: bool,
    pub last_hovered: bool,
}

impl PlaylistOverlay {
    pub fn new() -> Self {
        Self {
            visible: false,
            last_hovered: false,
        }
    }

    fn format_seconds(seconds: f64) -> String {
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

    /// Affiche la playlist semi-transparente sur le côté droit en mode plein écran
    /// uniquement lorsque les contrôles sont visibles (`controls_visible == true`).
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        screen_rect: Rect,
        controls_visible: bool,
        playlist: &mut PlaylistPane,
        lang: &LangManager,
        config: &AppConfig,
    ) -> Option<PlaylistAction> {
        if !self.visible || !controls_visible {
            self.last_hovered = false;
            return None;
        }

        let mut action = None;
        let panel_w = (screen_rect.width() * 0.28).clamp(270.0, 380.0);
        let margin_right = 24.0;
        let margin_top = 24.0;
        let margin_bottom = 98.0; // Au-dessus de la barre de contrôles flottante

        let panel_rect = Rect::from_min_max(
            egui::Pos2::new(
                screen_rect.right() - panel_w - margin_right,
                screen_rect.top() + margin_top,
            ),
            egui::Pos2::new(
                screen_rect.right() - margin_right,
                screen_rect.bottom() - margin_bottom,
            ),
        );

        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        self.last_hovered = pointer_pos.map(|p| panel_rect.contains(p)).unwrap_or(false);

        egui::Area::new(egui::Id::unique("fullscreen_playlist_overlay_right"))
            .order(egui::Order::Foreground)
            .fixed_pos(panel_rect.min)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(panel_rect.size());
                ui.set_max_size(panel_rect.size());

                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(28, 31, 44, 195))
                    .corner_radius(CornerRadius::same(8))
                    .stroke(Stroke::new(2.0_f32, accent_purple()))
                    .inner_margin(10.0)
                    .show(ui, |ui| {
                        ui.set_min_size(ui.available_size());

                        // En-tête identique au panneau 1. PLAYLIST
                        ui.horizontal(|ui| {
                            ui.label(RichText::new("▶ ").color(accent_purple()).strong());
                            let header = format!(
                                "1. {} ({})",
                                lang.t("Playlist (p)").to_uppercase(),
                                playlist.items.len()
                            );
                            ui.label(
                                RichText::new(header)
                                    .size(12.0)
                                    .strong()
                                    .color(accent_purple()),
                            );
                        });
                        ui.separator();

                        // Boutons d'action identiques à PlaylistPane
                        ui.horizontal(|ui| {
                            if ui
                                .small_button(format!("✕ {}", lang.t("Clear (c)")))
                                .clicked()
                            {
                                playlist.items.clear();
                                playlist.selected_idx = 0;
                                action = Some(PlaylistAction::Stopped);
                            }
                            if ui
                                .small_button(format!("+ {}", lang.t("Add Folder (a)")))
                                .clicked()
                            {
                                action = Some(PlaylistAction::AddAllFromDir);
                            }
                        });
                        ui.add_space(4.0);

                        let list_height = ui.available_height().max(20.0);

                        egui::ScrollArea::vertical()
                            .id_salt("fs_playlist_overlay_scroll")
                            .max_height(list_height)
                            .auto_shrink([false, false])
                            .show(ui, |ui| {
                                let mut to_play = None;
                                let mut to_remove = None;
                                let row_width = ui.available_width();
                                let row_height = 24.0;

                                for (i, path) in playlist.items.iter().enumerate() {
                                    let stem = PlaylistPane::display_stem(path);
                                    let is_playing = playlist.current_index == Some(i);
                                    let is_selected = playlist.selected_idx == i;
                                    let saved_ts = config
                                        .get_timestamp(path)
                                        .map(|ts| Self::format_seconds(ts.pos));

                                    let (rect, resp) = ui.allocate_exact_size(
                                        Vec2::new(row_width, row_height),
                                        egui::Sense::click(),
                                    );

                                    let hovered = resp.hovered();
                                    if hovered {
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    }

                                    let bg = if is_selected {
                                        accent_purple().linear_multiply(0.28)
                                    } else if hovered {
                                        bg_card()
                                    } else {
                                        Color32::TRANSPARENT
                                    };

                                    if bg != Color32::TRANSPARENT {
                                        ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
                                    }
                                    if is_selected {
                                        ui.painter().rect_stroke(
                                            rect,
                                            CornerRadius::same(4),
                                            Stroke::new(1.0_f32, accent_purple()),
                                            egui::StrokeKind::Inside,
                                        );
                                    }

                                    let inner_rect = rect.shrink2(Vec2::new(6.0, 2.0));
                                    let del_w = 18.0;
                                    let del_rect = Rect::from_min_size(
                                        inner_rect.min,
                                        Vec2::new(del_w, inner_rect.height()),
                                    );
                                    let del_resp = ui.interact(
                                        del_rect,
                                        ui.scope_id().with(("fs_pl_remove", i)),
                                        egui::Sense::click(),
                                    );
                                    if del_resp.hovered() {
                                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                                    }
                                    let del_col = if del_resp.hovered() {
                                        accent_red()
                                    } else {
                                        text_muted()
                                    };
                                    ui.painter().text(
                                        del_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "✕",
                                        egui::FontId::proportional(11.0),
                                        del_col,
                                    );
                                    if del_resp.clicked() {
                                        to_remove = Some(i);
                                    } else if resp.clicked() {
                                        playlist.selected_idx = i;
                                        to_play = Some(i);
                                    }

                                    let mut content_rect = inner_rect;
                                    content_rect.min.x += del_w + 4.0;

                                    if let Some(ref ts_str) = saved_ts {
                                        let ts_galley = ui.fonts_mut(|f| {
                                            f.layout_no_wrap(
                                                ts_str.clone(),
                                                egui::FontId::monospace(11.0),
                                                accent_purple(),
                                            )
                                        });
                                        let ts_w = ts_galley.size().x;
                                        let ts_pos = egui::Pos2::new(
                                            content_rect.right() - ts_w,
                                            content_rect.center().y - ts_galley.size().y * 0.5,
                                        );
                                        ui.painter().galley(ts_pos, ts_galley, accent_purple());
                                        content_rect.max.x = (content_rect.right() - ts_w - 14.0)
                                            .max(content_rect.min.x);
                                    }

                                    let title_col = if is_playing {
                                        accent_green()
                                    } else if is_selected {
                                        accent_purple()
                                    } else {
                                        text_main()
                                    };

                                    ui.scope_builder(
                                        egui::UiBuilder::new().max_rect(content_rect),
                                        |ui| {
                                            ui.horizontal_centered(|ui| {
                                                let prefix = if is_playing {
                                                    RichText::new("▶")
                                                        .color(accent_green())
                                                        .strong()
                                                } else {
                                                    RichText::new(format!("{:02}.", i + 1))
                                                        .color(text_muted())
                                                        .monospace()
                                                };
                                                ui.label(prefix);

                                                ui.add(
                                                    egui::Label::new(
                                                        RichText::new(stem)
                                                            .size(12.5)
                                                            .color(title_col),
                                                    )
                                                    .truncate(),
                                                );
                                            });
                                        },
                                    );

                                    ui.add_space(2.0);
                                }

                                if let Some(i) = to_play {
                                    action = Some(PlaylistAction::Play(i));
                                }
                                if let Some(i) = to_remove {
                                    playlist.items.remove(i);
                                    if playlist.current_index == Some(i) {
                                        action = Some(PlaylistAction::Stopped);
                                    } else if let Some(c) = playlist.current_index {
                                        if i < c {
                                            playlist.current_index = Some(c - 1);
                                        }
                                    }
                                    if playlist.items.is_empty() {
                                        playlist.selected_idx = 0;
                                    } else {
                                        playlist.selected_idx =
                                            playlist.selected_idx.min(playlist.items.len() - 1);
                                    }
                                }
                            });
                    });
            });

        action
    }
}
