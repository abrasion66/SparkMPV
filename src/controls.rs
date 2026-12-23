use crate::config::SavedTimestamp;
use crate::{
    accent_cyan, accent_green, accent_purple, accent_red, bg_card, bg_dark, text_main, text_muted,
};
use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, Key, Pos2, Rect, RichText, Stroke, Vec2,
};
use libmpv2::Mpv;

pub enum ControlAction {
    TogglePause,
    Stop,
    Prev,
    Next,
    PrevChapter,
    NextChapter,
}

#[derive(Clone, Copy)]
pub enum TransportIcon {
    Prev,
    PrevChapter,
    Play,
    Pause,
    Stop,
    NextChapter,
    Next,
    Fullscreen,
    Speaker { muted: bool },
}

#[derive(Clone, Copy)]
pub struct ProgressBarOutput {
    pub seek_to: Option<f64>,
    pub hover: Option<(f64, Pos2, Rect)>,
}

pub struct ControlsPane {
    pub volume: f64,
    pub prev_volume: f64,
}

impl ControlsPane {
    pub fn new() -> Self {
        Self { volume: 80.0, prev_volume: 80.0 }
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

    pub fn handle_keyboard(&mut self, i: &egui::InputState, mpv: &Mpv) {
        if i.modifiers.ctrl || i.modifiers.alt || i.modifiers.command {
            return;
        }
        if i.key_pressed(Key::ArrowLeft) {
            let _ = mpv.command("seek", &["-5", "relative"]);
        }
        if i.key_pressed(Key::ArrowRight) {
            let _ = mpv.command("seek", &["5", "relative"]);
        }
    }

    pub fn draw_transport_button(
        ui: &mut egui::Ui,
        size: Vec2,
        icon: TransportIcon,
        bg_color: Color32,
        fg_color: Color32,
    ) -> bool {
        let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::click());
        let hovered = resp.hovered();
        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let fill = if hovered {
            bg_color.linear_multiply(1.22)
        } else {
            bg_color
        };

        let painter = ui.painter();
        painter.rect_filled(rect, CornerRadius::same(6), fill);
        if hovered {
            painter.rect_stroke(
                rect,
                CornerRadius::same(6),
                Stroke::new(1.0, fg_color.linear_multiply(0.6)),
                egui::StrokeKind::Inside,
            );
        }

        let c = rect.center();
        let r = (size.y * 0.25).min(6.0);

        match icon {
            TransportIcon::Prev => {
                let bar =
                    Rect::from_center_size(Pos2::new(c.x - r * 0.75, c.y), Vec2::new(2.0, r * 1.9));
                painter.rect_filled(bar, CornerRadius::ZERO, fg_color);
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - r * 0.45, c.y),
                        Pos2::new(c.x + r * 0.85, c.y - r * 0.95),
                        Pos2::new(c.x + r * 0.85, c.y + r * 0.95),
                    ],
                    fg_color,
                    Stroke::NONE,
                ));
            }
            TransportIcon::Play => {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - r * 0.65, c.y - r * 0.95),
                        Pos2::new(c.x + r * 0.95, c.y),
                        Pos2::new(c.x - r * 0.65, c.y + r * 0.95),
                    ],
                    fg_color,
                    Stroke::NONE,
                ));
            }
            TransportIcon::Pause => {
                let w = 2.6;
                let h = r * 1.85;
                let b1 = Rect::from_center_size(Pos2::new(c.x - r * 0.45, c.y), Vec2::new(w, h));
                let b2 = Rect::from_center_size(Pos2::new(c.x + r * 0.45, c.y), Vec2::new(w, h));
                painter.rect_filled(b1, CornerRadius::same(1), fg_color);
                painter.rect_filled(b2, CornerRadius::same(1), fg_color);
            }
            TransportIcon::Stop => {
                let sq = Rect::from_center_size(c, Vec2::splat(r * 1.65));
                painter.rect_filled(sq, CornerRadius::same(1), fg_color);
            }
            TransportIcon::Next => {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - r * 0.85, c.y - r * 0.95),
                        Pos2::new(c.x + r * 0.45, c.y),
                        Pos2::new(c.x - r * 0.85, c.y + r * 0.95),
                    ],
                    fg_color,
                    Stroke::NONE,
                ));
                let bar =
                    Rect::from_center_size(Pos2::new(c.x + r * 0.75, c.y), Vec2::new(2.0, r * 1.9));
                painter.rect_filled(bar, CornerRadius::ZERO, fg_color);
            }
            TransportIcon::Fullscreen => {
                let s = Stroke::new(1.6, fg_color);
                let arm = r * 0.65;
                let x0 = c.x - r;
                let x1 = c.x + r;
                let y0 = c.y - r * 0.8;
                let y1 = c.y + r * 0.8;
                painter.line_segment([Pos2::new(x0, y0 + arm), Pos2::new(x0, y0)], s);
                painter.line_segment([Pos2::new(x0, y0), Pos2::new(x0 + arm, y0)], s);
                painter.line_segment([Pos2::new(x1 - arm, y0), Pos2::new(x1, y0)], s);
                painter.line_segment([Pos2::new(x1, y0), Pos2::new(x1, y0 + arm)], s);
                painter.line_segment([Pos2::new(x0, y1 - arm), Pos2::new(x0, y1)], s);
                painter.line_segment([Pos2::new(x0, y1), Pos2::new(x0 + arm, y1)], s);
                painter.line_segment([Pos2::new(x1 - arm, y1), Pos2::new(x1, y1)], s);
                painter.line_segment([Pos2::new(x1, y1), Pos2::new(x1, y1 - arm)], s);
            }
            TransportIcon::Speaker { muted } => {
                let body = Rect::from_center_size(Pos2::new(c.x - r * 0.55, c.y), Vec2::new(r * 0.55, r * 0.85));
                painter.rect_filled(body, CornerRadius::same(1), fg_color);
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - r * 0.35, c.y - r * 0.42),
                        Pos2::new(c.x + r * 0.25, c.y - r * 0.95),
                        Pos2::new(c.x + r * 0.25, c.y + r * 0.95),
                        Pos2::new(c.x - r * 0.35, c.y + r * 0.42),
                    ],
                    fg_color,
                    Stroke::NONE,
                ));
                let st = Stroke::new(1.5, fg_color);
                if muted {
                    let x0 = c.x + r * 0.45;
                    let x1 = c.x + r * 1.05;
                    let dy = r * 0.35;
                    painter.line_segment([Pos2::new(x0, c.y - dy), Pos2::new(x1, c.y + dy)], st);
                    painter.line_segment([Pos2::new(x0, c.y + dy), Pos2::new(x1, c.y - dy)], st);
                } else {
                    painter.line_segment([Pos2::new(c.x + r * 0.55, c.y - r * 0.4), Pos2::new(c.x + r * 0.55, c.y + r * 0.4)], st);
                    painter.line_segment([Pos2::new(c.x + r * 0.9, c.y - r * 0.75), Pos2::new(c.x + r * 0.9, c.y + r * 0.75)], st);
                }
            }
            TransportIcon::PrevChapter => {
                let bar =
                    Rect::from_center_size(Pos2::new(c.x - r * 0.85, c.y), Vec2::new(1.8, r * 1.8));
                painter.rect_filled(bar, CornerRadius::ZERO, fg_color);
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - r * 0.60, c.y),
                        Pos2::new(c.x + r * 0.15, c.y - r * 0.82),
                        Pos2::new(c.x + r * 0.15, c.y + r * 0.82),
                    ],
                    fg_color,
                    Stroke::NONE,
                ));
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x + r * 0.10, c.y),
                        Pos2::new(c.x + r * 0.88, c.y - r * 0.82),
                        Pos2::new(c.x + r * 0.88, c.y + r * 0.82),
                    ],
                    fg_color,
                    Stroke::NONE,
                ));
            }
            TransportIcon::NextChapter => {
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - r * 0.88, c.y - r * 0.82),
                        Pos2::new(c.x - r * 0.10, c.y),
                        Pos2::new(c.x - r * 0.88, c.y + r * 0.82),
                    ],
                    fg_color,
                    Stroke::NONE,
                ));
                painter.add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(c.x - r * 0.15, c.y - r * 0.82),
                        Pos2::new(c.x + r * 0.60, c.y),
                        Pos2::new(c.x - r * 0.15, c.y + r * 0.82),
                    ],
                    fg_color,
                    Stroke::NONE,
                ));
                let bar =
                    Rect::from_center_size(Pos2::new(c.x + r * 0.85, c.y), Vec2::new(1.8, r * 1.8));
                painter.rect_filled(bar, CornerRadius::ZERO, fg_color);
            }
        }

        resp.clicked()
    }

    /// Barre de progression visuelle avec jauge remplie et curseur positionné
    pub fn draw_progress_bar(
        ui: &mut egui::Ui,
        width: f32,
        pos: f64,
        dur: f64,
        is_playing: bool,
    ) -> Option<f64> {
        Self::draw_progress_bar_with_skips(ui, width, pos, dur, is_playing, &[], false, 0.0)
    }

    /// Barre de progression visuelle affichant également les plages Skip éventuelles.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_progress_bar_with_skips(
        ui: &mut egui::Ui,
        width: f32,
        pos: f64,
        dur: f64,
        is_playing: bool,
        skip_ranges: &[(f64, f64)],
        skip_active: bool,
        skip_dur: f64,
    ) -> Option<f64> {
        Self::draw_progress_bar_interactive(
            ui,
            width,
            pos,
            dur,
            is_playing,
            skip_ranges,
            skip_active,
            skip_dur,
        )
        .seek_to
    }

    /// Barre de progression avec plages Skip et coordonnées de survol pour la miniature.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_progress_bar_interactive(
        ui: &mut egui::Ui,
        width: f32,
        pos: f64,
        dur: f64,
        is_playing: bool,
        skip_ranges: &[(f64, f64)],
        skip_active: bool,
        skip_dur: f64,
    ) -> ProgressBarOutput {
        let height = 18.0;
        let sense = if is_playing && dur > 0.0 {
            egui::Sense::click_and_drag()
        } else {
            egui::Sense::hover()
        };
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(width.max(40.0), height), sense);

        if is_playing && dur > 0.0 && resp.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let ratio = if dur > 0.0 {
            (pos / dur).clamp(0.0, 1.0) as f32
        } else {
            0.0
        };

        let track_h = 6.0;
        let track_rect = Rect::from_center_size(rect.center(), Vec2::new(rect.width(), track_h));
        let painter = ui.painter();

        // Rail de fond
        painter.rect_filled(track_rect, CornerRadius::same(3), bg_dark());
        painter.rect_stroke(
            track_rect,
            CornerRadius::same(3),
            Stroke::new(1.0, Color32::from_rgb(56, 61, 84)),
            egui::StrokeKind::Inside,
        );

        // Jauge remplie (effet de progression coloré)
        let fill_w = track_rect.width() * ratio;
        if fill_w > 0.5 {
            let fill_rect = Rect::from_min_size(track_rect.min, Vec2::new(fill_w, track_h));
            let fill_col = if is_playing {
                accent_cyan()
            } else {
                accent_purple()
            };
            painter.rect_filled(fill_rect, CornerRadius::same(3), fill_col);
        }

        // Bandes visuelles pour les plages Skip (y compris si la vidéo n'a pas encore de timestamp)
        let band_dur = if dur > 0.0 { dur } else { skip_dur };
        if band_dur > 0.0 && !skip_ranges.is_empty() {
            let oc = crate::accent_orange();
            let alpha = if skip_active { 190 } else { 95 };
            let band_col = Color32::from_rgba_unmultiplied(oc.r(), oc.g(), oc.b(), alpha);
            for &(s, e) in skip_ranges {
                let r0 = (s / band_dur).clamp(0.0, 1.0) as f32;
                let r1 = (e / band_dur).clamp(0.0, 1.0) as f32;
                if r1 > r0 {
                    let x0 = track_rect.left() + track_rect.width() * r0;
                    let x1 = (track_rect.left() + track_rect.width() * r1).max(x0 + 3.0);
                    let band = Rect::from_min_max(
                        Pos2::new(x0, track_rect.top() - 2.0),
                        Pos2::new(x1, track_rect.bottom() + 2.0),
                    );
                    painter.rect_filled(band, CornerRadius::same(2), band_col);
                    painter.rect_stroke(
                        band,
                        CornerRadius::same(2),
                        Stroke::new(1.0, Color32::from_rgba_unmultiplied(oc.r(), oc.g(), oc.b(), 235)),
                        egui::StrokeKind::Inside,
                    );
                }
            }
        }

        // Curseur de positionnement exact
        let knob_x = track_rect.left() + fill_w;
        let knob_center = Pos2::new(knob_x, rect.center().y);
        let knob_radius = if resp.hovered() || resp.dragged() {
            6.5
        } else {
            5.2
        };
        painter.circle_filled(knob_center, knob_radius, text_main());
        painter.circle_stroke(knob_center, knob_radius, Stroke::new(1.5, accent_purple()));

        // Indicateur vertical de survol pour la prévisualisation rapide
        let mut hover = None;
        if is_playing
            && dur > 0.0
            && (resp.hovered() || resp.dragged())
            && !crate::menu::is_menu_blocking_clicks()
            && let Some(pointer_pos) = resp.hover_pos().or_else(|| resp.interact_pointer_pos())
        {
            let clamped_x = pointer_pos.x.clamp(track_rect.left(), track_rect.right());
            let t = ((clamped_x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0) as f64;
            painter.line_segment(
                [
                    Pos2::new(clamped_x, track_rect.top() - 4.0),
                    Pos2::new(clamped_x, track_rect.bottom() + 4.0),
                ],
                Stroke::new(1.5, text_main().linear_multiply(0.85)),
            );
            hover = Some((t * dur, Pos2::new(clamped_x, rect.center().y), track_rect));
        }

        // Interaction de recherche (seek)
        let seek_to = if is_playing
            && dur > 0.0
            && (resp.clicked() || resp.dragged())
            && let Some(pointer_pos) = resp.interact_pointer_pos()
        {
            let t =
                ((pointer_pos.x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0) as f64;
            Some(t * dur)
        } else {
            None
        };

        ProgressBarOutput { seek_to, hover }
    }

    pub fn draw_speed_control(ui: &mut egui::Ui, mpv: &Mpv, btn_bg: Color32) {
        let current_speed = mpv.get_property::<f64>("speed").unwrap_or(1.0);
        let display_speed = (current_speed * 10.0).round() / 10.0;

        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 2.0;

            let btn_plus = egui::Button::new(
                RichText::new("+").size(11.0).strong().color(text_main()).monospace(),
            )
            .fill(btn_bg)
            .corner_radius(CornerRadius::same(4));
            if ui
                .add_sized([20.0, 22.0], btn_plus)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Speed +0.1")
                .clicked()
            {
                let next = ((display_speed + 0.1).clamp(0.1, 4.0) * 10.0).round() / 10.0;
                let _ = mpv.set_property("speed", next);
            }

            let speed_col = if (display_speed - 1.0).abs() > 0.01 {
                accent_purple()
            } else {
                accent_cyan()
            };
            let btn_reset = egui::Button::new(
                RichText::new(format!("{:.1}x", display_speed))
                    .size(10.0)
                    .strong()
                    .color(speed_col)
                    .monospace(),
            )
            .fill(btn_bg)
            .corner_radius(CornerRadius::same(4));
            if ui
                .add_sized([38.0, 22.0], btn_reset)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Reset speed (1.0x)")
                .clicked()
            {
                let _ = mpv.set_property("speed", 1.0_f64);
            }

            let btn_minus = egui::Button::new(
                RichText::new("-").size(11.0).strong().color(text_main()).monospace(),
            )
            .fill(btn_bg)
            .corner_radius(CornerRadius::same(4));
            if ui
                .add_sized([20.0, 22.0], btn_minus)
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Speed -0.1")
                .clicked()
            {
                let next = ((display_speed - 0.1).clamp(0.1, 4.0) * 10.0).round() / 10.0;
                let _ = mpv.set_property("speed", next);
            }
        });
    }

    /// Une seule ligne compacte de boutons de lecture standards + barre de progression + volume
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        mpv: &Mpv,
        is_playing: bool,
        is_paused: bool,
        preview_ts: Option<SavedTimestamp>,
        skip_ranges: &[(f64, f64)],
        skip_active: bool,
        skip_dur: f64,
        hover_out: &mut Option<(f64, Pos2, Rect, f64)>,
        seek_out: &mut Option<f64>,
    ) -> Option<ControlAction> {
        let mut action = None;
        let btn_bg = bg_dark();

        egui::Frame::new()
            .fill(bg_card())
            .corner_radius(CornerRadius::same(6))
            .inner_margin(4.0)
            .show(ui, |ui| {
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        // Position et durée : actives en lecture, ou mémorisées depuis timestamps.sav
                        let (pos, dur) = if is_playing {
                            let p: f64 = mpv.get_property("time-pos").unwrap_or(0.0);
                            let d: f64 = mpv.get_property("duration").unwrap_or(0.0);
                            if p == 0.0 && d == 0.0 {
                                if let Some(ts) = preview_ts {
                                    (ts.pos, ts.duration)
                                } else {
                                    (0.0, 0.0)
                                }
                            } else {
                                (p, d)
                            }
                        } else if let Some(ts) = preview_ts {
                            (ts.pos, ts.duration)
                        } else {
                            (0.0, 0.0)
                        };

                        ui.label(
                            RichText::new(Self::format_time(pos))
                                .size(10.0)
                                .color(accent_cyan())
                                .monospace(),
                        );

                        let bar_w = (ui.available_width() - 48.0).max(60.0);
                        let pb_out = Self::draw_progress_bar_interactive(
                            ui,
                            bar_w,
                            pos,
                            dur,
                            is_playing,
                            skip_ranges,
                            skip_active,
                            skip_dur,
                        );
                        if let Some(new_pos) = pb_out.seek_to {
                            let _ = mpv.set_property("time-pos", new_pos);
                            *seek_out = Some(new_pos);
                        }
                        if let Some((ht, hpos, trect)) = pb_out.hover {
                            *hover_out = Some((ht, hpos, trect, dur));
                        }

                        ui.label(
                            RichText::new(Self::format_time(dur))
                                .size(10.0)
                                .color(text_muted())
                                .monospace(),
                        );
                    });
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        if Self::draw_transport_button(
                            ui,
                            Vec2::new(26.0, 24.0),
                            TransportIcon::Prev,
                            btn_bg,
                            text_main(),
                        ) {
                            action = Some(ControlAction::Prev);
                        }

                        if Self::draw_transport_button(
                            ui,
                            Vec2::new(26.0, 24.0),
                            TransportIcon::PrevChapter,
                            btn_bg,
                            accent_cyan(),
                        ) {
                            action = Some(ControlAction::PrevChapter);
                        }

                        let (play_icon, play_bg) = if is_playing && !is_paused {
                            (TransportIcon::Pause, accent_purple())
                        } else {
                            (TransportIcon::Play, accent_green())
                        };
                        if Self::draw_transport_button(
                            ui,
                            Vec2::new(34.0, 24.0),
                            play_icon,
                            play_bg,
                            bg_dark(),
                        ) {
                            action = Some(ControlAction::TogglePause);
                        }

                        if Self::draw_transport_button(
                            ui,
                            Vec2::new(26.0, 24.0),
                            TransportIcon::Stop,
                            btn_bg,
                            accent_red(),
                        ) {
                            action = Some(ControlAction::Stop);
                        }

                        if Self::draw_transport_button(
                            ui,
                            Vec2::new(26.0, 24.0),
                            TransportIcon::NextChapter,
                            btn_bg,
                            accent_cyan(),
                        ) {
                            action = Some(ControlAction::NextChapter);
                        }

                        if Self::draw_transport_button(
                            ui,
                            Vec2::new(26.0, 24.0),
                            TransportIcon::Next,
                            btn_bg,
                            text_main(),
                        ) {
                            action = Some(ControlAction::Next);
                        }

                        // Volume compact à droite
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let vol_w = 75.0;
                            let vol_h = 18.0;
                            let (v_rect, v_resp) = ui.allocate_exact_size(Vec2::new(vol_w, vol_h), egui::Sense::click_and_drag());
                            if v_resp.hovered() {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }
                            let v_track = Rect::from_center_size(v_rect.center(), Vec2::new(v_rect.width(), 6.0));
                            let v_painter = ui.painter();
                            v_painter.rect_filled(v_track, CornerRadius::same(3), bg_dark());
                            v_painter.rect_stroke(
                                v_track,
                                CornerRadius::same(3),
                                Stroke::new(1.0, Color32::from_rgb(56, 61, 84)),
                                egui::StrokeKind::Inside,
                            );
                            let v_ratio = (self.volume / 100.0).clamp(0.0, 1.0) as f32;
                            let v_fill_w = v_track.width() * v_ratio;
                            if v_fill_w > 0.5 {
                                let v_fill_col = if is_playing { accent_cyan() } else { accent_purple() };
                                v_painter.rect_filled(
                                    Rect::from_min_size(v_track.min, Vec2::new(v_fill_w, 6.0)),
                                    CornerRadius::same(3),
                                    v_fill_col,
                                );
                            }
                            let v_knob = Pos2::new(v_track.left() + v_fill_w, v_rect.center().y);
                            let v_radius = if v_resp.hovered() || v_resp.dragged() { 6.5 } else { 5.2 };
                            v_painter.circle_filled(v_knob, v_radius, text_main());
                            v_painter.circle_stroke(v_knob, v_radius, Stroke::new(1.5, accent_purple()));
                            if (v_resp.clicked() || v_resp.dragged())
                                && let Some(ptr) = v_resp.interact_pointer_pos()
                            {
                                let t = ((ptr.x - v_track.left()) / v_track.width()).clamp(0.0, 1.0) as f64;
                                self.volume = (t * 100.0).round();
                                if self.volume > 0.0 {
                                    self.prev_volume = self.volume;
                                    let _ = mpv.set_property("mute", false);
                                }
                                let _ = mpv.set_property("volume", self.volume);
                            }
                            let is_muted = self.volume <= 0.01;
                            let spk_col = if is_muted { accent_red() } else { accent_cyan() };
                            if Self::draw_transport_button(
                                ui,
                                Vec2::new(26.0, 22.0),
                                TransportIcon::Speaker { muted: is_muted },
                                btn_bg,
                                spk_col,
                            ) {
                                if is_muted {
                                    self.volume = if self.prev_volume > 1.0 { self.prev_volume } else { 80.0 };
                                    let _ = mpv.set_property("mute", false);
                                } else {
                                    self.prev_volume = self.volume;
                                    self.volume = 0.0;
                                    let _ = mpv.set_property("mute", true);
                                }
                                let _ = mpv.set_property("volume", self.volume);
                            }
                            ui.add_space(6.0);
                            Self::draw_speed_control(ui, mpv, btn_bg);
                        });
                    });
                });
            });
        action
    }
}
