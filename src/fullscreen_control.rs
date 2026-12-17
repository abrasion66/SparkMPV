use crate::config::SavedTimestamp;
use crate::controls::{ControlAction, ControlsPane};
use crate::lang::LangManager;
use crate::{
    accent_cyan, accent_green, accent_purple, accent_red, bg_card, bg_dark, text_main, text_muted,
};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, RichText, Stroke, Vec2};
use libmpv2::Mpv;
use std::time::{Duration, Instant};

#[derive(Clone, Copy)]
enum VectorIcon {
    Prev,
    Play,
    Pause,
    Stop,
    Next,
    ExitFullscreen,
}

pub struct FullscreenControls {
    last_mouse_pos: Option<Pos2>,
    last_activity: Instant,
    pub controls_visible: bool,
}

impl FullscreenControls {
    pub fn new() -> Self {
        Self {
            last_mouse_pos: None,
            last_activity: Instant::now(),
            controls_visible: true,
        }
    }

    fn format_time(seconds: f64) -> String {
        let total = seconds.max(0.0) as u64;
        let m = total / 60;
        let s = total % 60;
        format!("{:02}:{:02}", m, s)
    }

    fn draw_vector_button(
        ui: &mut egui::Ui,
        size: Vec2,
        fill: Color32,
        icon_color: Color32,
        icon: VectorIcon,
        tooltip: &str,
    ) -> bool {
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
        let hovered = resp.hovered();
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let bg = if hovered {
            fill.linear_multiply(1.18)
        } else {
            fill
        };

        ui.painter().rect_filled(rect, CornerRadius::same(6), bg);
        if hovered {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(6),
                Stroke::new(1.0_f32, icon_color.linear_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
        }

        let c = rect.center();
        let p = ui.painter();

        match icon {
            VectorIcon::Prev => {
                p.rect_filled(
                    Rect::from_center_size(Pos2::new(c.x - 4.5, c.y), Vec2::new(2.0, 10.0)),
                    CornerRadius::ZERO,
                    icon_color,
                );
                p.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x + 5.0, c.y - 5.0),
                        Pos2::new(c.x + 5.0, c.y + 5.0),
                        Pos2::new(c.x - 2.5, c.y),
                    ],
                    icon_color,
                    Stroke::NONE,
                ));
            }
            VectorIcon::Play => {
                p.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - 4.0, c.y - 6.0),
                        Pos2::new(c.x - 4.0, c.y + 6.0),
                        Pos2::new(c.x + 6.0, c.y),
                    ],
                    icon_color,
                    Stroke::NONE,
                ));
            }
            VectorIcon::Pause => {
                p.rect_filled(
                    Rect::from_center_size(Pos2::new(c.x - 3.2, c.y), Vec2::new(3.0, 11.0)),
                    CornerRadius::same(1),
                    icon_color,
                );
                p.rect_filled(
                    Rect::from_center_size(Pos2::new(c.x + 3.2, c.y), Vec2::new(3.0, 11.0)),
                    CornerRadius::same(1),
                    icon_color,
                );
            }
            VectorIcon::Stop => {
                p.rect_filled(
                    Rect::from_center_size(c, Vec2::new(9.5, 9.5)),
                    CornerRadius::same(1),
                    icon_color,
                );
            }
            VectorIcon::Next => {
                p.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - 5.0, c.y - 5.0),
                        Pos2::new(c.x - 5.0, c.y + 5.0),
                        Pos2::new(c.x + 2.5, c.y),
                    ],
                    icon_color,
                    Stroke::NONE,
                ));
                p.rect_filled(
                    Rect::from_center_size(Pos2::new(c.x + 4.5, c.y), Vec2::new(2.0, 10.0)),
                    CornerRadius::ZERO,
                    icon_color,
                );
            }
            VectorIcon::ExitFullscreen => {
                let s = 4.5;
                let arm = 3.0;
                let st = Stroke::new(1.6_f32, icon_color);
                // Top-left inward
                p.line_segment(
                    [
                        Pos2::new(c.x - s, c.y - s + arm),
                        Pos2::new(c.x - s + arm, c.y - s + arm),
                    ],
                    st,
                );
                p.line_segment(
                    [
                        Pos2::new(c.x - s + arm, c.y - s),
                        Pos2::new(c.x - s + arm, c.y - s + arm),
                    ],
                    st,
                );
                // Top-right inward
                p.line_segment(
                    [
                        Pos2::new(c.x + s, c.y - s + arm),
                        Pos2::new(c.x + s - arm, c.y - s + arm),
                    ],
                    st,
                );
                p.line_segment(
                    [
                        Pos2::new(c.x + s - arm, c.y - s),
                        Pos2::new(c.x + s - arm, c.y - s + arm),
                    ],
                    st,
                );
                // Bottom-left inward
                p.line_segment(
                    [
                        Pos2::new(c.x - s, c.y + s - arm),
                        Pos2::new(c.x - s + arm, c.y + s - arm),
                    ],
                    st,
                );
                p.line_segment(
                    [
                        Pos2::new(c.x - s + arm, c.y + s),
                        Pos2::new(c.x - s + arm, c.y + s - arm),
                    ],
                    st,
                );
                // Bottom-right inward
                p.line_segment(
                    [
                        Pos2::new(c.x + s, c.y + s - arm),
                        Pos2::new(c.x + s - arm, c.y + s - arm),
                    ],
                    st,
                );
                p.line_segment(
                    [
                        Pos2::new(c.x + s - arm, c.y + s),
                        Pos2::new(c.x + s - arm, c.y + s - arm),
                    ],
                    st,
                );
            }
        }

        if !tooltip.is_empty() {
            resp.on_hover_text(tooltip).clicked()
        } else {
            resp.clicked()
        }
    }

    fn draw_progress_bar(
        ui: &mut egui::Ui,
        width: f32,
        pos: f64,
        dur: f64,
        is_playing: bool,
    ) -> Option<f64> {
        let (rect, resp) =
            ui.allocate_exact_size(Vec2::new(width, 20.0), egui::Sense::click_and_drag());
        let ratio = if dur > 0.0 {
            (pos / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        let track_h = 6.0;
        let track_rect = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), track_h));
        let p = ui.painter();

        // Fond de piste
        p.rect_filled(
            track_rect,
            CornerRadius::same(3),
            Color32::from_rgb(52, 57, 78),
        );

        // Remplissage de progression
        if ratio > 0.0 {
            let filled_w = track_rect.width() * ratio;
            let filled_rect = Rect::from_min_size(track_rect.min, Vec2::new(filled_w, track_h));
            let fill_col = if is_playing {
                accent_cyan()
            } else {
                accent_purple()
            };
            p.rect_filled(filled_rect, CornerRadius::same(3), fill_col);
        }

        // Curseur circulaire
        let knob_x = track_rect.left() + track_rect.width() * ratio;
        let knob_center = Pos2::new(knob_x, rect.center().y);
        let knob_radius = if resp.hovered() || resp.dragged() {
            7.0
        } else {
            5.5
        };
        p.circle_filled(knob_center, knob_radius, text_main());
        p.circle_stroke(
            knob_center,
            knob_radius,
            Stroke::new(1.5_f32, accent_purple()),
        );

        if resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        if (resp.clicked() || resp.dragged())
            && dur > 0.0
            && let Some(pointer_pos) = resp.interact_pointer_pos()
        {
            let click_ratio =
                ((pointer_pos.x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0) as f64;
            return Some(click_ratio * dur);
        }
        None
    }

    /// Retourne `(Option<ControlAction>, exit_fullscreen_clicked, toggle_playlist_clicked)`
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        screen_rect: Rect,
        mpv: &Mpv,
        controls: &mut ControlsPane,
        title: &str,
        is_playing: bool,
        is_paused: bool,
        preview_ts: Option<SavedTimestamp>,
        playlist_visible: bool,
        playlist_hovered: bool,
        lang: &LangManager,
    ) -> (Option<ControlAction>, bool, bool) {
        let mut action = None;
        let mut exit_fs = false;
        let mut toggle_playlist = false;

        let bar_height = 68.0;
        let margin_h = 24.0;
        let margin_bottom = 18.0;
        let bar_rect = Rect::from_min_max(
            Pos2::new(
                screen_rect.left() + margin_h,
                screen_rect.bottom() - bar_height - margin_bottom,
            ),
            Pos2::new(
                screen_rect.right() - margin_h,
                screen_rect.bottom() - margin_bottom,
            ),
        );

        let pointer_pos = ui.input(|i| i.pointer.hover_pos());
        let pointer_moved = match (pointer_pos, self.last_mouse_pos) {
            (Some(curr), Some(prev)) => curr.distance(prev) > 1.5,
            (Some(_), None) => true,
            _ => false,
        };
        if pointer_pos.is_some() {
            self.last_mouse_pos = pointer_pos;
        }

        let hovering_controls = pointer_pos.map(|p| bar_rect.contains(p)).unwrap_or(false);
        if pointer_moved || hovering_controls || playlist_hovered {
            self.last_activity = Instant::now();
        }

        let visible = self.last_activity.elapsed() < Duration::from_millis(2500)
            || hovering_controls
            || playlist_hovered;
        self.controls_visible = visible;

        if !visible {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            return (None, false, false);
        }

        ui.ctx().request_repaint_after(Duration::from_millis(120));

        egui::Area::new(egui::Id::unique("fullscreen_overlay_controls"))
            .order(egui::Order::Foreground)
            .fixed_pos(bar_rect.min)
            .show(ui.ctx(), |ui| {
                ui.set_min_size(bar_rect.size());
                ui.set_max_size(bar_rect.size());

                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(20, 22, 32, 220))
                    .corner_radius(CornerRadius::same(10))
                    .stroke(Stroke::new(1.0_f32, accent_purple().linear_multiply(0.55)))
                    .inner_margin(Vec2::new(14.0, 8.0))
                    .show(ui, |ui| {
                        let (pos, dur) = if is_playing {
                            (
                                mpv.get_property::<f64>("time-pos").unwrap_or(0.0),
                                mpv.get_property::<f64>("duration").unwrap_or(0.0),
                            )
                        } else if let Some(ts) = preview_ts {
                            (ts.pos, ts.duration)
                        } else {
                            (0.0, 0.0)
                        };

                        // Ligne 1 : Temps + Barre de progression + Durée
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(Self::format_time(pos))
                                    .size(11.0)
                                    .color(accent_cyan())
                                    .monospace(),
                            );

                            let slider_w = (ui.available_width() - 52.0).max(60.0);
                            if let Some(new_pos) =
                                Self::draw_progress_bar(ui, slider_w, pos, dur, is_playing)
                                && is_playing
                                && dur > 0.0
                            {
                                let _ = mpv.set_property("time-pos", new_pos);
                            }

                            ui.label(
                                RichText::new(Self::format_time(dur))
                                    .size(11.0)
                                    .color(text_muted())
                                    .monospace(),
                            );
                        });

                        ui.add_space(4.0);

                        // Ligne 2 : Boutons de transport + Titre + Bouton Playlist + Volume + Sortie
                        ui.horizontal(|ui| {
                            if Self::draw_vector_button(
                                ui,
                                Vec2::new(30.0, 24.0),
                                bg_card(),
                                text_main(),
                                VectorIcon::Prev,
                                "",
                            ) {
                                action = Some(ControlAction::Prev);
                            }

                            let (play_icon, col) = if is_playing && !is_paused {
                                (VectorIcon::Pause, accent_purple())
                            } else {
                                (VectorIcon::Play, accent_green())
                            };
                            if Self::draw_vector_button(
                                ui,
                                Vec2::new(38.0, 24.0),
                                col,
                                bg_dark(),
                                play_icon,
                                "",
                            ) {
                                action = Some(ControlAction::TogglePause);
                            }

                            if Self::draw_vector_button(
                                ui,
                                Vec2::new(30.0, 24.0),
                                bg_card(),
                                accent_red(),
                                VectorIcon::Stop,
                                "",
                            ) {
                                action = Some(ControlAction::Stop);
                            }

                            if Self::draw_vector_button(
                                ui,
                                Vec2::new(30.0, 24.0),
                                bg_card(),
                                text_main(),
                                VectorIcon::Next,
                                "",
                            ) {
                                action = Some(ControlAction::Next);
                            }

                            ui.add_space(10.0);
                            ui.add(
                                egui::Label::new(
                                    RichText::new(title).size(12.5).strong().color(text_main()),
                                )
                                .truncate(),
                            );

                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if Self::draw_vector_button(
                                        ui,
                                        Vec2::new(30.0, 24.0),
                                        bg_card(),
                                        accent_cyan(),
                                        VectorIcon::ExitFullscreen,
                                        &lang.t("Exit Fullscreen (f)"),
                                    ) {
                                        exit_fs = true;
                                    }

                                    ui.add_space(6.0);

                                    // Bouton d'activation / désactivation de la playlist overlay
                                    let pl_label = lang.t("Playlist (p)");
                                    let pl_btn = if playlist_visible {
                                        egui::Button::new(
                                            RichText::new(&pl_label)
                                                .size(11.0)
                                                .strong()
                                                .color(bg_dark()),
                                        )
                                        .fill(accent_purple())
                                    } else {
                                        egui::Button::new(
                                            RichText::new(&pl_label)
                                                .size(11.0)
                                                .color(accent_purple()),
                                        )
                                        .fill(bg_card())
                                    };
                                    if ui
                                        .add_sized([92.0, 24.0], pl_btn)
                                        .on_hover_cursor(CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        toggle_playlist = true;
                                    }

                                    ui.add_space(8.0);

                                    ui.style_mut().spacing.slider_width = 75.0;
                                    if ui
                                        .add(
                                            egui::Slider::new(&mut controls.volume, 0.0..=100.0)
                                                .show_value(false),
                                        )
                                        .changed()
                                    {
                                        let _ = mpv.set_property("volume", controls.volume);
                                    }
                                    let vol_tag = if controls.volume == 0.0 {
                                        "MUTE"
                                    } else {
                                        "VOL"
                                    };
                                    ui.label(
                                        RichText::new(vol_tag)
                                            .size(10.0)
                                            .strong()
                                            .color(accent_cyan())
                                            .monospace(),
                                    );
                                    ui.add_space(8.0);
                                    ControlsPane::draw_speed_control(ui, mpv, bg_card());
                                },
                            );
                        });
                    });
            });

        (action, exit_fs, toggle_playlist)
    }
}
