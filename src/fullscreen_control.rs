use crate::config::SavedTimestamp;
use crate::controls::{ControlAction, ControlsPane, TransportIcon};
use crate::lang::LangManager;
use crate::other::OtherPane;
use crate::{
    accent_cyan, accent_green, accent_orange, accent_purple, accent_red, bg_card, bg_dark,
    text_main, text_muted,
};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, RichText, Stroke, Vec2};
use libmpv2::Mpv;
use std::time::{Duration, Instant};

pub struct UnifiedBarOutcome {
    pub action: Option<ControlAction>,
    pub toggle_fullscreen: bool,
    pub toggle_playlist: bool,
    pub toggle_skip: bool,
    pub toggle_pip: bool,
    pub dropped_on_playlist: bool,
    pub seeked_to: Option<f64>,
    pub skip_chapter_picked: Option<crate::skip::SkipChapterEntry>,
    pub hover_preview: Option<(f64, Pos2, Rect, f64)>,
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

    pub fn show(&mut self) {
        self.last_activity = Instant::now();
        self.controls_visible = true;
    }

    fn draw_exit_fullscreen_button(
        ui: &mut egui::Ui,
        size: Vec2,
        fill: Color32,
        icon_color: Color32,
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

        if !tooltip.is_empty() {
            resp.on_hover_text(tooltip).clicked()
        } else {
            resp.clicked()
        }
    }

    /// Unified control bar shared by Classic windowed and Fullscreen views.
    /// Does NOT affect the minimal 2x2 SparkGrid view (`ControlsPane::ui`).
    /// No `Playing` status readout or filename is rendered in this bar.
    #[allow(clippy::too_many_arguments)]
    pub fn draw_unified_bar(
        ui: &mut egui::Ui,
        mpv: &Mpv,
        controls: &mut ControlsPane,
        other: &mut OtherPane,
        is_playing: bool,
        is_paused: bool,
        preview_ts: Option<SavedTimestamp>,
        playlist_visible: bool,
        is_dragging_files: bool,
        in_fullscreen: bool,
        skip_ranges: &[(f64, f64)],
        skip_bypass: Option<(f64, f64)>,
        skip_active: bool,
        skip_open: bool,
        pip_active: bool,
        skip_preview_dur: f64,
        lang: &LangManager,
    ) -> UnifiedBarOutcome {
        let mut outcome = UnifiedBarOutcome {
            action: None,
            toggle_fullscreen: false,
            toggle_playlist: false,
            toggle_skip: false,
            toggle_pip: false,
            dropped_on_playlist: false,
            seeked_to: None,
            skip_chapter_picked: None,
            hover_preview: None,
        };

        let (pos, dur) = if is_playing {
            let p: f64 = mpv.get_property("time-pos").unwrap_or(0.0);
            let d: f64 = mpv.get_property("duration").unwrap_or(0.0);
            if p == 0.0 && d == 0.0 {
                preview_ts.map(|ts| (ts.pos, ts.duration)).unwrap_or((0.0, 0.0))
            } else {
                (p, d)
            }
        } else {
            preview_ts.map(|ts| (ts.pos, ts.duration)).unwrap_or((0.0, 0.0))
        };

        ui.vertical(|ui| {
            // Row 1: Full-width seek bar with optional Skip range bands
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(ControlsPane::format_time(pos))
                        .size(11.0)
                        .color(accent_cyan())
                        .monospace(),
                );

                let dur_reserve = if dur >= 3600.0 { 66.0 } else { 48.0 };
                let bar_w = (ui.available_width() - dur_reserve - 8.0).max(80.0);
                let pb_out = ControlsPane::draw_progress_bar_interactive(
                    ui,
                    bar_w,
                    pos,
                    dur,
                    is_playing,
                    skip_ranges,
                    skip_active,
                    skip_preview_dur,
                );
                if let Some(new_pos) = pb_out.seek_to {
                    let _ = mpv.set_property("time-pos", new_pos);
                    outcome.seeked_to = Some(new_pos);
                }
                if let Some((ht, hpos, trect)) = pb_out.hover {
                    outcome.hover_preview = Some((ht, hpos, trect, dur));
                }

                ui.label(
                    RichText::new(ControlsPane::format_time(dur))
                        .size(11.0)
                        .color(text_muted())
                        .monospace(),
                );
            });

            ui.add_space(4.0);

            // Row 2: Transport (left) + Skip / Chapters / Audio / Subtitles | Speed / Mute+Vol / Playlist / Fullscreen (right)
            ui.horizontal(|ui| {
                let btn_bg = bg_card();
                if ControlsPane::draw_transport_button(
                    ui,
                    Vec2::new(32.0, 26.0),
                    TransportIcon::Prev,
                    btn_bg,
                    text_main(),
                ) {
                    outcome.action = Some(ControlAction::Prev);
                }

                if ControlsPane::draw_transport_button(
                    ui,
                    Vec2::new(30.0, 26.0),
                    TransportIcon::PrevChapter,
                    btn_bg,
                    accent_cyan(),
                ) {
                    outcome.action = Some(ControlAction::PrevChapter);
                }

                let (play_icon, play_bg) = if is_playing && !is_paused {
                    (TransportIcon::Pause, accent_purple())
                } else {
                    (TransportIcon::Play, accent_green())
                };
                if ControlsPane::draw_transport_button(
                    ui,
                    Vec2::new(40.0, 26.0),
                    play_icon,
                    play_bg,
                    bg_dark(),
                ) {
                    outcome.action = Some(ControlAction::TogglePause);
                }

                if ControlsPane::draw_transport_button(
                    ui,
                    Vec2::new(32.0, 26.0),
                    TransportIcon::Stop,
                    btn_bg,
                    accent_red(),
                ) {
                    outcome.action = Some(ControlAction::Stop);
                }

                if ControlsPane::draw_transport_button(
                    ui,
                    Vec2::new(30.0, 26.0),
                    TransportIcon::NextChapter,
                    btn_bg,
                    accent_cyan(),
                ) {
                    outcome.action = Some(ControlAction::NextChapter);
                }

                if ControlsPane::draw_transport_button(
                    ui,
                    Vec2::new(32.0, 26.0),
                    TransportIcon::Next,
                    btn_bg,
                    text_main(),
                ) {
                    outcome.action = Some(ControlAction::Next);
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    // Rightmost: Fullscreen / Exit Fullscreen button
                    if in_fullscreen {
                        if Self::draw_exit_fullscreen_button(
                            ui,
                            Vec2::new(28.0, 24.0),
                            btn_bg,
                            accent_cyan(),
                            &lang.t("Exit Fullscreen (f)"),
                        ) {
                            outcome.toggle_fullscreen = true;
                        }
                    } else if ControlsPane::draw_transport_button(
                        ui,
                        Vec2::new(28.0, 24.0),
                        TransportIcon::Fullscreen,
                        btn_bg,
                        accent_cyan(),
                    ) {
                        outcome.toggle_fullscreen = true;
                    }

                    ui.add_space(4.0);

                    // Playlist toggle button (between Volume and Fullscreen), also accepts drops from Explorer
                    let pl_label = lang.entry("Playlist").label;
                    let pl_btn = egui::Button::new(
                        RichText::new(pl_label)
                            .size(11.0)
                            .color(if playlist_visible {
                                bg_dark()
                            } else {
                                text_main()
                            })
                            .strong(),
                    )
                    .fill(if playlist_visible {
                        accent_purple()
                    } else {
                        btn_bg
                    })
                    .corner_radius(CornerRadius::same(4));
                    let pl_resp = ui
                        .add_sized(Vec2::new(0.0, 24.0), pl_btn)
                        .on_hover_text(lang.t("Playlist (p)"))
                        .on_hover_cursor(CursorIcon::PointingHand);
                    let pl_drop_hover = is_dragging_files
                        && ui.input(|i| {
                            i.pointer
                                .hover_pos()
                                .or_else(|| i.pointer.interact_pos())
                                .or_else(|| i.pointer.latest_pos())
                                .is_some_and(|p| pl_resp.rect.contains(p))
                        });
                    if pl_drop_hover {
                        let g = accent_green();
                        ui.painter().rect_filled(
                            pl_resp.rect,
                            CornerRadius::same(4),
                            Color32::from_rgba_unmultiplied(g.r(), g.g(), g.b(), 75),
                        );
                        ui.painter().rect_stroke(
                            pl_resp.rect,
                            CornerRadius::same(4),
                            Stroke::new(2.0_f32, g),
                            egui::StrokeKind::Inside,
                        );
                        if ui.input(|i| i.pointer.primary_released()) {
                            outcome.dropped_on_playlist = true;
                        }
                    } else if pl_resp.clicked() {
                        outcome.toggle_playlist = true;
                    }

                    ui.add_space(6.0);

                    // Volume slider + Mute button
                    let vol_w = 84.0;
                    let (v_rect, v_resp) = ui.allocate_exact_size(
                        Vec2::new(vol_w, 18.0),
                        egui::Sense::click_and_drag(),
                    );
                    if v_resp.hovered() {
                        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                    }
                    let v_track =
                        Rect::from_center_size(v_rect.center(), Vec2::new(v_rect.width(), 6.0));
                    let vp = ui.painter();
                    vp.rect_filled(v_track, CornerRadius::same(3), bg_dark());
                    vp.rect_stroke(
                        v_track,
                        CornerRadius::same(3),
                        Stroke::new(1.0_f32, Color32::from_rgb(56, 61, 84)),
                        egui::StrokeKind::Inside,
                    );
                    let v_ratio = (controls.volume / 100.0).clamp(0.0, 1.0) as f32;
                    let v_fill_w = v_track.width() * v_ratio;
                    if v_fill_w > 0.5 {
                        vp.rect_filled(
                            Rect::from_min_size(v_track.min, Vec2::new(v_fill_w, 6.0)),
                            CornerRadius::same(3),
                            if is_playing {
                                accent_cyan()
                            } else {
                                accent_purple()
                            },
                        );
                    }
                    let v_knob = Pos2::new(v_track.left() + v_fill_w, v_rect.center().y);
                    let v_rad = if v_resp.hovered() || v_resp.dragged() {
                        6.5
                    } else {
                        5.2
                    };
                    vp.circle_filled(v_knob, v_rad, text_main());
                    vp.circle_stroke(v_knob, v_rad, Stroke::new(1.5_f32, accent_purple()));
                    if (v_resp.clicked() || v_resp.dragged())
                        && let Some(ptr) = v_resp.interact_pointer_pos()
                    {
                        let t = ((ptr.x - v_track.left()) / v_track.width()).clamp(0.0, 1.0) as f64;
                        controls.volume = (t * 100.0).round();
                        if controls.volume > 0.0 {
                            controls.prev_volume = controls.volume;
                            let _ = mpv.set_property("mute", false);
                        }
                        let _ = mpv.set_property("volume", controls.volume);
                    }

                    let is_muted = controls.volume <= 0.01;
                    if ControlsPane::draw_transport_button(
                        ui,
                        Vec2::new(26.0, 24.0),
                        TransportIcon::Speaker { muted: is_muted },
                        btn_bg,
                        if is_muted {
                            accent_red()
                        } else {
                            accent_cyan()
                        },
                    ) {
                        if is_muted {
                            controls.volume = if controls.prev_volume > 1.0 {
                                controls.prev_volume
                            } else {
                                80.0
                            };
                            let _ = mpv.set_property("mute", false);
                        } else {
                            controls.prev_volume = controls.volume;
                            controls.volume = 0.0;
                            let _ = mpv.set_property("mute", true);
                        }
                        let _ = mpv.set_property("volume", controls.volume);
                    }

                    ui.add_space(6.0);
                    ControlsPane::draw_speed_control(ui, mpv, btn_bg, lang);

                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);

                    // Visual left-to-right order: Chapters Audio Subtitles | Speed Mute Vol Playlist Fullscreen
                    // Direct Subtitles dropdown
                    let sub_label = lang.entry("Subtitles").label;
                    ui.menu_button(
                        RichText::new(sub_label)
                            .size(11.0)
                            .color(accent_cyan())
                            .strong(),
                        |ui| {
                            ui.set_min_width(180.0);
                            if other.subtitles.is_empty() {
                                ui.label(
                                    RichText::new(lang.entry("None").label)
                                        .size(11.5)
                                        .color(text_muted()),
                                );
                            } else {
                                let none_lbl = lang.entry("None").label;
                                if ui
                                    .selectable_label(other.selected_sub_id == 0, none_lbl)
                                    .clicked()
                                {
                                    other.set_subtitle(mpv, 0);
                                    ui.close();
                                }
                                ui.separator();
                                let mut picked: Option<i64> = None;
                                for s in &other.subtitles {
                                    let selected = other.selected_sub_id == s.id;
                                    let label = format!("[{}] {}", s.lang, s.title);
                                    if ui.selectable_label(selected, label).clicked() {
                                        picked = Some(s.id);
                                        ui.close();
                                    }
                                }
                                if let Some(id) = picked {
                                    other.set_subtitle(mpv, id);
                                }
                            }
                        },
                    );

                    // Direct Audio track dropdown
                    let aud_label = lang.entry("Audio").label;
                    ui.menu_button(
                        RichText::new(aud_label)
                            .size(11.0)
                            .color(accent_green())
                            .strong(),
                        |ui| {
                            ui.set_min_width(190.0);
                            if other.audio_tracks.is_empty() {
                                ui.label(
                                    RichText::new(lang.entry("None").label)
                                        .size(11.5)
                                        .color(text_muted()),
                                );
                            } else {
                                let mut picked: Option<i64> = None;
                                for a in &other.audio_tracks {
                                    let selected = other.selected_audio_id == a.id;
                                    let label = if a.extra.is_empty() {
                                        format!("[{}] {}", a.lang, a.title)
                                    } else {
                                        format!("[{}] {} ({})", a.lang, a.title, a.extra)
                                    };
                                    if ui.selectable_label(selected, label).clicked() {
                                        picked = Some(a.id);
                                        ui.close();
                                    }
                                }
                                if let Some(id) = picked {
                                    other.set_audio(mpv, id);
                                }
                            }
                        },
                    );

                    // Direct Chapters dropdown (native chapters + homemade chapters built from skip zones)
                    let homemade_chapters = crate::skip::build_skip_chapters(skip_ranges, dur);
                    let ch_label = lang.entry("Chapters").label;
                    ui.menu_button(
                        RichText::new(ch_label)
                            .size(11.0)
                            .color(accent_purple())
                            .strong(),
                        |ui| {
                            ui.set_min_width(220.0);
                            if other.chapters.is_empty() && homemade_chapters.is_empty() {
                                ui.label(
                                    RichText::new(lang.entry("None").label)
                                        .size(11.5)
                                        .color(text_muted()),
                                );
                            } else {
                                let mut picked: Option<i64> = None;
                                for ch in &other.chapters {
                                    let selected = other.current_chapter == ch.index;
                                    let label = format!(
                                        "{:02}  {}  ({})",
                                        ch.index + 1,
                                        ch.title,
                                        ControlsPane::format_time(ch.time_sec)
                                    );
                                    if ui.selectable_label(selected, label).clicked() {
                                        picked = Some(ch.index);
                                        ui.close();
                                    }
                                }
                                if let Some(idx) = picked {
                                    other.set_chapter(mpv, idx);
                                }
                                if !homemade_chapters.is_empty() {
                                    if !other.chapters.is_empty() {
                                        ui.separator();
                                    }
                                    for entry in &homemade_chapters {
                                        let is_skip = entry.is_skip_zone();
                                        let is_bypassed = entry.skip_range.is_some_and(|(s, e)| {
                                            skip_bypass.is_some_and(|(bs, be)| {
                                                (bs - s).abs() < 0.25 && (be - e).abs() < 0.25
                                            })
                                        });
                                        let is_current = pos >= entry.start && pos < entry.end;
                                        let selected = if is_skip {
                                            is_bypassed || is_current
                                        } else {
                                            is_current
                                        };
                                        let icon = if is_skip { "⏭" } else { "▸" };
                                        let color = if is_skip {
                                            accent_orange()
                                        } else {
                                            accent_purple()
                                        };
                                        let time_range = if entry.end > entry.start + 0.1 {
                                            format!(
                                                "{} – {}",
                                                ControlsPane::format_time(entry.start),
                                                ControlsPane::format_time(entry.end)
                                            )
                                        } else {
                                            ControlsPane::format_time(entry.start)
                                        };
                                        let label = format!(
                                            "{icon}  {}  ({time_range})",
                                            entry.format_label(lang)
                                        );
                                        let rt = RichText::new(label).color(color);
                                        if ui.selectable_label(selected, rt).clicked() {
                                            outcome.skip_chapter_picked = Some(*entry);
                                            ui.close();
                                        }
                                    }
                                }
                            }
                        },
                    );
                    // Skip ranges button (to the left of Chapters) — displays Skip ON / Skip OFF
                    ui.add_space(4.0);
                    let skip_lbl = if skip_active {
                        lang.entry("Skip ON").label
                    } else {
                        lang.entry("Skip OFF").label
                    };
                    let skip_fg = if skip_open {
                        bg_dark()
                    } else if skip_active {
                        accent_orange()
                    } else {
                        text_muted()
                    };
                    let skip_fill = if skip_open {
                        if skip_active {
                            accent_orange()
                        } else {
                            accent_orange().linear_multiply(0.75)
                        }
                    } else if skip_active {
                        accent_orange().linear_multiply(0.24)
                    } else {
                        btn_bg
                    };
                    let mut skip_btn = egui::Button::new(
                        RichText::new(skip_lbl).size(11.0).color(skip_fg).strong(),
                    )
                    .fill(skip_fill)
                    .corner_radius(CornerRadius::same(4));
                    if skip_active && !skip_open {
                        skip_btn = skip_btn.stroke(Stroke::new(
                            1.0_f32,
                            accent_orange().linear_multiply(0.65),
                        ));
                    }
                    if ui
                        .add_sized(Vec2::new(0.0, 24.0), skip_btn)
                        .on_hover_text(lang.entry("Configure skip ranges").label)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        outcome.toggle_skip = true;
                    }
                    // Picture-in-Picture button (visually to the left of Skip ON/OFF)
                    ui.add_space(4.0);
                    let pip_fg = if pip_active {
                        accent_cyan()
                    } else {
                        text_muted()
                    };
                    let pip_fill = if pip_active {
                        accent_cyan().linear_multiply(0.24)
                    } else {
                        btn_bg
                    };
                    let mut pip_btn = egui::Button::new(
                        RichText::new(lang.entry("PiP").label)
                            .size(11.0)
                            .color(pip_fg)
                            .strong(),
                    )
                    .fill(pip_fill)
                    .corner_radius(CornerRadius::same(4));
                    if pip_active {
                        pip_btn = pip_btn.stroke(Stroke::new(
                            1.0_f32,
                            accent_cyan().linear_multiply(0.65),
                        ));
                    }
                    if ui
                        .add_sized(Vec2::new(0.0, 24.0), pip_btn)
                        .on_hover_text(lang.entry("Picture-in-Picture").label)
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        outcome.toggle_pip = true;
                    }
                });
            });
        });

        outcome
    }

    /// Floating auto-hide overlay wrapper for Fullscreen view.
    #[allow(clippy::too_many_arguments)]
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        screen_rect: Rect,
        mpv: &Mpv,
        controls: &mut ControlsPane,
        other: &mut OtherPane,
        is_playing: bool,
        is_paused: bool,
        preview_ts: Option<SavedTimestamp>,
        playlist_visible: bool,
        playlist_hovered: bool,
        is_dragging_files: bool,
        skip_ranges: &[(f64, f64)],
        skip_bypass: Option<(f64, f64)>,
        skip_active: bool,
        skip_open: bool,
        pip_active: bool,
        skip_preview_dur: f64,
        lang: &LangManager,
    ) -> UnifiedBarOutcome {
        let bar_height = 74.0;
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

        let popup_open = egui::Popup::is_any_open(ui.ctx());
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
        if pointer_moved
            || hovering_controls
            || playlist_hovered
            || popup_open
            || is_dragging_files
            || skip_open
        {
            self.last_activity = Instant::now();
        }

        let visible = self.last_activity.elapsed() < Duration::from_millis(2500)
            || hovering_controls
            || playlist_hovered
            || popup_open
            || is_dragging_files
            || skip_open;
        self.controls_visible = visible;

        if !visible {
            ui.ctx().set_cursor_icon(CursorIcon::None);
            return UnifiedBarOutcome {
                action: None,
                toggle_fullscreen: false,
                toggle_playlist: false,
                toggle_skip: false,
                toggle_pip: false,
                dropped_on_playlist: false,
                seeked_to: None,
                skip_chapter_picked: None,
                hover_preview: None,
            };
        }

        other.sync_from_mpv(mpv, lang);
        ui.ctx().request_repaint_after(Duration::from_millis(120));

        let mut outcome = UnifiedBarOutcome {
            action: None,
            toggle_fullscreen: false,
            toggle_playlist: false,
            toggle_skip: false,
            toggle_pip: false,
            dropped_on_playlist: false,
            seeked_to: None,
            skip_chapter_picked: None,
            hover_preview: None,
        };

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
                        outcome = Self::draw_unified_bar(
                            ui,
                            mpv,
                            controls,
                            other,
                            is_playing,
                            is_paused,
                            preview_ts,
                            playlist_visible,
                            is_dragging_files,
                            true,
                            skip_ranges,
                            skip_bypass,
                            skip_active,
                            skip_open,
                            pip_active,
                            skip_preview_dur,
                            lang,
                        );
                    });
            });

        outcome
    }
}
