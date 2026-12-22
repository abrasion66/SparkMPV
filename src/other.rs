use crate::lang::LangManager;
use crate::{
    accent_cyan, accent_green, accent_orange, accent_purple, accent_red, bg_card, border_inactive, text_main,
    text_muted,
};
use eframe::egui::{self, CornerRadius, CursorIcon, RichText, Stroke, Vec2};
use libmpv2::Mpv;

pub struct MediaTrack {
    pub id: i64,
    pub lang: String,
    pub title: String,
    pub extra: String,
}

pub struct ChapterItem {
    pub index: i64,
    pub title: String,
    pub time_sec: f64,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveTab {
    Subtitles,
    Audio,
    Chapters,
    Output,
}

pub struct OtherPane {
    pub subtitles: Vec<MediaTrack>,
    pub selected_sub_id: i64,
    pub audio_tracks: Vec<MediaTrack>,
    pub selected_audio_id: i64,
    pub chapters: Vec<ChapterItem>,
    pub current_chapter: i64,
    active_tab: ActiveTab,
    last_path: String,
    last_sync_time: f64,
    file_format: String,
    video_codec: String,
    video_details: String,
    audio_codec: String,
    audio_channels: String,
    hwdec_mode: String,
}

impl OtherPane {
    pub fn new() -> Self {
        Self {
            subtitles: Vec::new(),
            selected_sub_id: 0,
            audio_tracks: Vec::new(),
            selected_audio_id: 0,
            chapters: Vec::new(),
            current_chapter: -1,
            active_tab: ActiveTab::Subtitles,
            last_path: String::new(),
            last_sync_time: -1.0,
            file_format: "-".into(),
            video_codec: "-".into(),
            video_details: String::new(),
            audio_codec: "-".into(),
            audio_channels: String::new(),
            hwdec_mode: "auto-copy".into(),
        }
    }

    fn format_time(seconds: f64) -> String {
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

    fn format_container(raw: &str) -> String {
        let first = raw.split(',').next().unwrap_or(raw).trim().to_lowercase();
        match first.as_str() {
            "matroska" => "MKV".into(),
            "mov" => "MOV".into(),
            "mp4" | "m4v" | "mj2" => "MP4".into(),
            "m4a" => "M4A".into(),
            "3gp" | "3g2" => "3GP".into(),
            "mpegts" => "TS".into(),
            "mpeg" | "svcd" | "vob" => "MPEG".into(),
            "avi" => "AVI".into(),
            "webm" => "WEBM".into(),
            "flv" => "FLV".into(),
            "asf" => "WMV".into(),
            "ogg" => "OGG".into(),
            "mp3" => "MP3".into(),
            "flac" => "FLAC".into(),
            "wav" => "WAV".into(),
            "" => "-".into(),
            other => other.to_uppercase(),
        }
    }

    fn format_codec(raw: &str) -> String {
        let c = raw.trim().to_lowercase();
        if c.is_empty() {
            return "-".into();
        }
        if c.contains("h264") || c.contains("avc") {
            "H.264".into()
        } else if c.contains("hevc") || c.contains("h265") {
            "H.265".into()
        } else if c.contains("av1") {
            "AV1".into()
        } else if c.contains("vp9") {
            "VP9".into()
        } else if c.contains("vp8") {
            "VP8".into()
        } else if c.contains("prores") {
            "ProRes".into()
        } else if c.contains("dnxhd") {
            "DNxHD".into()
        } else if c.contains("vc1") || c.contains("wmv") {
            "VC-1".into()
        } else if c.contains("alac") {
            "ALAC".into()
        } else if c.contains("wma") {
            "WMA".into()
        } else if c.contains("mpeg2") {
            "MPEG-2".into()
        } else if c.contains("mpeg4") {
            "MPEG-4".into()
        } else if c.contains("aac") {
            "AAC".into()
        } else if c.contains("eac3") {
            "E-AC3".into()
        } else if c.contains("ac3") {
            "AC3".into()
        } else if c.contains("dts") {
            "DTS".into()
        } else if c.contains("opus") {
            "Opus".into()
        } else if c.contains("vorbis") {
            "Vorbis".into()
        } else if c.contains("flac") {
            "FLAC".into()
        } else if c.contains("mp3") {
            "MP3".into()
        } else if c.contains("truehd") {
            "TrueHD".into()
        } else if c.contains("pcm") {
            "PCM".into()
        } else {
            raw.to_uppercase()
        }
    }

    fn format_channels(layout: &str, count: i64) -> String {
        let l = layout.trim().to_lowercase();
        match l.as_str() {
            "mono" => "Mono".into(),
            "stereo" => "Stereo".into(),
            "2.1" | "3.0" | "3.1" | "4.0" | "5.0" | "5.1" | "6.1" | "7.1" => l,
            "5.1(side)" => "5.1".into(),
            "7.1(wide)" => "7.1".into(),
            _ => match count {
                1 => "Mono".into(),
                2 => "Stereo".into(),
                3 => "2.1".into(),
                4 => "3.1".into(),
                6 => "5.1".into(),
                8 => "7.1".into(),
                n if n > 0 => format!("{}ch", n),
                _ => String::new(),
            },
        }
    }

    pub fn sync_from_mpv(&mut self, mpv: &Mpv, lang: &LangManager) {
        let now = mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
        if (now - self.last_sync_time).abs() < 0.25 && !self.last_path.is_empty() {
            return;
        }
        self.last_sync_time = now;
        let path: String = mpv.get_property("path").unwrap_or_default();
        let filename: String = mpv.get_property("filename").unwrap_or_default();
        let key = if !path.is_empty() {
            path
        } else {
            filename.clone()
        };

        if key != self.last_path {
            self.last_path = key.clone();
            self.subtitles.clear();
            self.selected_sub_id = 0;
            self.audio_tracks.clear();
            self.selected_audio_id = 0;
            self.chapters.clear();
            self.current_chapter = -1;
            self.file_format = "-".into();
            self.video_codec = "-".into();
            self.video_details.clear();
            self.audio_codec = "-".into();
            self.audio_channels.clear();
        }

        if key.is_empty() {
            return;
        }

        if self.file_format == "-" {
            if let Some(det) = crate::detect::detect_media_format(std::path::Path::new(&key)) {
                self.file_format = det.to_string();
            } else if let Ok(fmt) = mpv.get_property::<String>("file-format") {
                let parsed = Self::format_container(&fmt);
                if parsed != "-" {
                    self.file_format = parsed;
                }
            }
            if self.file_format == "-" {
                if let Some(ext) = std::path::Path::new(&filename)
                    .extension()
                    .and_then(|e| e.to_str())
                {
                    if !ext.is_empty() {
                        self.file_format = ext.to_uppercase();
                    }
                }
            }
        }

        if self.video_codec == "-" {
            let v_raw: String = mpv
                .get_property("video-format")
                .or_else(|_| mpv.get_property("video-codec"))
                .unwrap_or_default();
            if !v_raw.is_empty() {
                self.video_codec = Self::format_codec(&v_raw);
            }
        }

        if self.audio_codec == "-" {
            let a_raw: String = mpv
                .get_property("audio-codec-name")
                .or_else(|_| mpv.get_property("audio-codec"))
                .unwrap_or_default();
            if !a_raw.is_empty() {
                self.audio_codec = Self::format_codec(&a_raw);
            }
        }

        if self.video_details.is_empty() && self.video_codec != "-" {
            let w: i64 = mpv.get_property("width").unwrap_or(0);
            let h: i64 = mpv.get_property("height").unwrap_or(0);
            let fps: f64 = mpv.get_property("container-fps").unwrap_or(0.0);
            let res = match h {
                2160 => "4K".into(), 1440 => "1440p".into(), 1080 => "1080p".into(), 720 => "720p".into(),
                _ if w > 0 && h > 0 => format!("{}x{}", w, h),
                _ => String::new(),
            };
            if !res.is_empty() && fps > 1.0 { self.video_details = format!("{} • {:.0}fps", res, fps.round()); }
            else if !res.is_empty() { self.video_details = res; }
        }
        let ch_layout: String = mpv
            .get_property("audio-params/channels")
            .unwrap_or_default();
        let ch_count: i64 = mpv.get_property("audio-params/channel-count").unwrap_or(0);
        let formatted_ch = Self::format_channels(&ch_layout, ch_count);
        if !formatted_ch.is_empty() {
            self.audio_channels = formatted_ch;
        }

        // Synchronisation des pistes (sous-titres et audio)
        if self.subtitles.is_empty() && self.audio_tracks.is_empty() {
            if let Ok(count) = mpv.get_property::<i64>("track-list/count") {
                if count > 0 {
                    for i in 0..count {
                        let track_type: String = mpv
                            .get_property(&format!("track-list/{}/type", i))
                            .unwrap_or_default();
                        let id: i64 = mpv
                            .get_property(&format!("track-list/{}/id", i))
                            .unwrap_or(0);
                        let tr_lang: String = mpv
                            .get_property(&format!("track-list/{}/lang", i))
                            .unwrap_or_else(|_| "UND".into());
                        let title: String = mpv
                            .get_property(&format!("track-list/{}/title", i))
                            .unwrap_or_else(|_| format!("{} #{}", lang.t("Track"), id));

                        if track_type == "sub" {
                            self.subtitles.push(MediaTrack {
                                id,
                                lang: tr_lang.to_uppercase(),
                                title,
                                extra: String::new(),
                            });
                        } else if track_type == "audio" {
                            let codec: String = mpv
                                .get_property(&format!("track-list/{}/codec", i))
                                .unwrap_or_default();
                            let demux_ch: i64 = mpv
                                .get_property(&format!("track-list/{}/demux-channel-count", i))
                                .unwrap_or(0);
                            let ch_str = Self::format_channels("", demux_ch);
                            let codec_str = Self::format_codec(&codec);
                            let extra = match (codec_str.as_str(), ch_str.is_empty()) {
                                ("-", true) => String::new(),
                                ("-", false) => ch_str,
                                (_, true) => codec_str,
                                (_, false) => format!("{} {}", codec_str, ch_str),
                            };

                            self.audio_tracks.push(MediaTrack {
                                id,
                                lang: tr_lang.to_uppercase(),
                                title,
                                extra,
                            });
                        }
                    }
                }
            }
        }

        // Synchronisation des chapitres
        if self.chapters.is_empty() {
            if let Ok(ch_count) = mpv.get_property::<i64>("chapter-list/count") {
                if ch_count > 0 {
                    for i in 0..ch_count {
                        let title: String = mpv
                            .get_property(&format!("chapter-list/{}/title", i))
                            .unwrap_or_else(|_| format!("{} {:02}", lang.t("Chapter"), i + 1));
                        let time_sec: f64 = mpv
                            .get_property(&format!("chapter-list/{}/time", i))
                            .unwrap_or(0.0);
                        self.chapters.push(ChapterItem {
                            index: i,
                            title: if title.trim().is_empty() {
                                format!("{} {:02}", lang.t("Chapter"), i + 1)
                            } else {
                                title
                            },
                            time_sec,
                        });
                    }
                }
            }
        }

        self.selected_sub_id = mpv.get_property("sid").unwrap_or(0);
        self.selected_audio_id = mpv.get_property("aid").unwrap_or(0);
        self.current_chapter = mpv.get_property("chapter").unwrap_or(-1);
        if let Ok(hw) = mpv.get_property::<String>("hwdec") {
            let trimmed = hw.trim();
            if !trimmed.is_empty() {
                self.hwdec_mode = trimmed.to_string();
            }
        }
    }

    pub fn set_subtitle(&mut self, mpv: &Mpv, id: i64) {
        self.selected_sub_id = id;
        if id == 0 {
            let _ = mpv.set_property("sid", "no");
        } else {
            let _ = mpv.set_property("sid", id);
        }
    }

    pub fn set_audio(&mut self, mpv: &Mpv, id: i64) {
        self.selected_audio_id = id;
        if id > 0 {
            let _ = mpv.set_property("aid", id);
            self.audio_codec = "-".into();
            self.audio_channels.clear();
        }
    }

    pub fn set_chapter(&mut self, mpv: &Mpv, index: i64) {
        self.current_chapter = index;
        let _ = mpv.set_property("chapter", index);
    }

    fn draw_meta_badge(ui: &mut egui::Ui, label: &str, value: &str, accent: egui::Color32) {
        egui::Frame::new()
            .fill(accent.linear_multiply(0.12))
            .corner_radius(CornerRadius::same(4))
            .stroke(Stroke::new(1.0_f32, accent.linear_multiply(0.45)))
            .inner_margin(Vec2::new(7.0, 3.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 4.0;
                    ui.label(RichText::new(label).size(10.0).color(text_muted()));
                    ui.label(
                        RichText::new(value)
                            .size(11.0)
                            .strong()
                            .color(accent)
                            .monospace(),
                    );
                });
            });
    }

    fn draw_track_row(
        ui: &mut egui::Ui,
        is_selected: bool,
        accent: egui::Color32,
        tag: Option<&str>,
        title: &str,
        right_badge: Option<&str>,
    ) -> bool {
        let row_w = ui.available_width();
        let row_h = 24.0;
        let (rect, resp) = ui.allocate_exact_size(Vec2::new(row_w, row_h), egui::Sense::click());
        let hovered = resp.hovered();

        if hovered {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }

        let bg = if is_selected {
            accent.linear_multiply(0.22)
        } else if hovered {
            bg_card()
        } else {
            egui::Color32::TRANSPARENT
        };

        if bg != egui::Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
        }
        if is_selected {
            ui.painter().rect_stroke(
                rect,
                CornerRadius::same(4),
                Stroke::new(1.0_f32, accent),
                egui::StrokeKind::Inside,
            );
        }

        let inner = rect.shrink2(Vec2::new(8.0, 2.0));
        ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
            ui.horizontal_centered(|ui| {
                let bullet = if is_selected { "●" } else { "○" };
                ui.label(RichText::new(bullet).size(11.0).color(if is_selected {
                    accent
                } else {
                    text_muted()
                }));

                if let Some(t) = tag {
                    ui.label(
                        RichText::new(format!("[{}]", t))
                            .size(10.5)
                            .color(accent)
                            .monospace()
                            .strong(),
                    );
                }

                ui.add(
                    egui::Label::new(RichText::new(title).size(12.0).color(if is_selected {
                        text_main()
                    } else {
                        text_muted()
                    }))
                    .truncate(),
                );

                if let Some(extra) = right_badge {
                    if !extra.is_empty() {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                RichText::new(extra)
                                    .size(10.0)
                                    .color(text_muted())
                                    .monospace(),
                            );
                        });
                    }
                }
            });
        });

        resp.clicked()
    }

    /// Cadre 4 (Bas-Droite, 1/4 de l'écran) : Informations techniques, sous-titres, pistes audio & chapitres
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        mpv: &Mpv,
        is_focused: bool,
        skip_ranges: &[(f64, f64)],
        skip_bypass: Option<(f64, f64)>,
        lang: &LangManager,
    ) -> (bool, Option<crate::skip::SkipChapterEntry>) {
        self.sync_from_mpv(mpv, lang);
        let cur_dur: f64 = mpv.get_property("duration").unwrap_or(0.0);
        let cur_pos: f64 = mpv.get_property("time-pos").unwrap_or(0.0);
        let homemade_chapters = crate::skip::build_skip_chapters(skip_ranges, cur_dur);
        let mut picked_skip: Option<crate::skip::SkipChapterEntry> = None;

        let is_playing = !self.last_path.is_empty();
        let border_color = if is_focused {
            accent_orange()
        } else {
            border_inactive()
        };
        let border_width = if is_focused { 1.5 } else { 1.0 };
        let fill_color = ui.style().visuals.window_fill;

        let frame_resp = egui::Frame::new()
            .fill(fill_color)
            .corner_radius(CornerRadius::same(8))
            .inner_margin(Vec2::new(10.0, 8.0))
            .outer_margin(0.0)
            .show(ui, |ui| {
                let inner_sz = ui.available_size();
                ui.set_min_size(inner_sz);
                ui.set_max_size(inner_sz);
                let top_h = ui.available_height().max(60.0);

                ui.allocate_ui(Vec2::new(ui.available_width(), top_h), |ui| {
                    ui.set_min_size(Vec2::new(ui.available_width(), top_h));
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(6.0, 4.0);
                        if is_playing {
                            Self::draw_meta_badge(
                                ui,
                                &lang.t("Format"),
                                &self.file_format,
                                accent_orange(),
                            );
                            let v_disp = if self.video_details.is_empty() { self.video_codec.clone() } else { format!("{} • {}", self.video_codec, self.video_details) };
                            Self::draw_meta_badge(ui, &lang.t("Video"), &v_disp, accent_purple());
                            let audio_display = if self.audio_channels.is_empty() {
                                self.audio_codec.clone()
                            } else {
                                format!("{} • {}", self.audio_codec, self.audio_channels)
                            };
                            Self::draw_meta_badge(
                                ui,
                                &lang.t("Audio"),
                                &audio_display,
                                accent_cyan(),
                            );
                    let active_hw = mpv
                        .get_property::<String>("hwdec-current")
                        .ok()
                        .filter(|s| !s.is_empty() && s != "no")
                        .unwrap_or_else(|| self.hwdec_mode.clone());
                    Self::draw_meta_badge(
                        ui,
                        "GPU",
                        &active_hw.to_uppercase(),
                        accent_green(),
                    );
                        }

                    });

                    // 2. Sélecteur d'onglets (Sous-titres / Audio / Chapitres) & Liste
                    if is_playing {
                        ui.add_space(6.0);

                        ui.horizontal(|ui| {
                            let sub_active = self.active_tab == ActiveTab::Subtitles;
                            let sub_lbl =
                                format!("{} ({})", lang.t("Subtitles"), self.subtitles.len());
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(sub_lbl).size(11.0).strong().color(
                                            if sub_active { bg_card() } else { accent_cyan() },
                                        ),
                                    )
                                    .fill(if sub_active {
                                        accent_cyan()
                                    } else {
                                        bg_card()
                                    }),
                                )
                                .clicked()
                            {
                                self.active_tab = ActiveTab::Subtitles;
                            }

                            let aud_active = self.active_tab == ActiveTab::Audio;
                            let aud_lbl =
                                format!("{} ({})", lang.t("Audio"), self.audio_tracks.len());
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(aud_lbl).size(11.0).strong().color(
                                            if aud_active {
                                                bg_card()
                                            } else {
                                                accent_green()
                                            },
                                        ),
                                    )
                                    .fill(if aud_active {
                                        accent_green()
                                    } else {
                                        bg_card()
                                    }),
                                )
                                .clicked()
                            {
                                self.active_tab = ActiveTab::Audio;
                            }

                            let ch_active = self.active_tab == ActiveTab::Chapters;
                            let ch_lbl = format!(
                                "{} ({})",
                                lang.t("Chapters"),
                                self.chapters.len() + homemade_chapters.len()
                            );
                            if ui
                                .add(
                                    egui::Button::new(
                                        RichText::new(ch_lbl).size(11.0).strong().color(
                                            if ch_active {
                                                bg_card()
                                            } else {
                                                accent_purple()
                                            },
                                        ),
                                    )
                                    .fill(if ch_active {
                                        accent_purple()
                                    } else {
                                        bg_card()
                                    }),
                                )
                                .on_hover_cursor(CursorIcon::PointingHand)
                                .clicked()
                            {
                                self.active_tab = ActiveTab::Chapters;
                            }
                    let out_active = self.active_tab == ActiveTab::Output;
                    if ui
                        .add(
                            egui::Button::new(
                                RichText::new("GPU").size(11.0).strong().color(
                                    if out_active {
                                        bg_card()
                                    } else {
                                        accent_orange()
                                    },
                                ),
                            )
                            .fill(if out_active {
                                accent_orange()
                            } else {
                                bg_card()
                            }),
                        )
                        .on_hover_cursor(CursorIcon::PointingHand)
                        .clicked()
                    {
                        self.active_tab = ActiveTab::Output;
                    }
                        });

                        ui.add_space(4.0);

                        let list_h = ui.available_height().max(24.0);
                        egui::ScrollArea::vertical()
                            .id_salt("other_tracks_scroll")
                            .max_height(list_h)
                            .auto_shrink([false, false])
                            .show(ui, |ui| match self.active_tab {
                                ActiveTab::Subtitles => {
                                    if self.subtitles.is_empty() {
                                        ui.label(
                                            RichText::new(lang.t("None"))
                                                .size(11.5)
                                                .color(text_muted()),
                                        );
                                    } else {
                                        if Self::draw_track_row(
                                            ui,
                                            self.selected_sub_id == 0,
                                            accent_cyan(),
                                            None,
                                            &lang.t("None"),
                                            None,
                                        ) {
                                            self.set_subtitle(mpv, 0);
                                        }
                                        ui.add_space(2.0);

                                        let mut clicked_sub = None;
                                        for s in &self.subtitles {
                                            if Self::draw_track_row(
                                                ui,
                                                self.selected_sub_id == s.id,
                                                accent_cyan(),
                                                Some(&s.lang),
                                                &s.title,
                                                None,
                                            ) {
                                                clicked_sub = Some(s.id);
                                            }
                                            ui.add_space(2.0);
                                        }
                                        if let Some(id) = clicked_sub {
                                            self.set_subtitle(mpv, id);
                                        }
                                    }
                                }
                                ActiveTab::Audio => {
                                    let mut clicked_audio = None;
                                    for a in &self.audio_tracks {
                                        if Self::draw_track_row(
                                            ui,
                                            self.selected_audio_id == a.id,
                                            accent_green(),
                                            Some(&a.lang),
                                            &a.title,
                                            Some(&a.extra),
                                        ) {
                                            clicked_audio = Some(a.id);
                                        }
                                        ui.add_space(2.0);
                                    }
                                    if let Some(id) = clicked_audio {
                                        self.set_audio(mpv, id);
                                    }
                                }
                                ActiveTab::Chapters => {
                                    if self.chapters.is_empty() && homemade_chapters.is_empty() {
                                        ui.label(
                                            RichText::new(lang.t("None"))
                                                .size(11.5)
                                                .color(text_muted()),
                                        );
                                    }
                                    let mut clicked_chapter = None;
                                    for ch in &self.chapters {
                                        let num_tag = format!("{:02}", ch.index + 1);
                                        let time_str = Self::format_time(ch.time_sec);
                                        if Self::draw_track_row(
                                            ui,
                                            self.current_chapter == ch.index,
                                            accent_purple(),
                                            Some(&num_tag),
                                            &ch.title,
                                            Some(&time_str),
                                        ) {
                                            clicked_chapter = Some(ch.index);
                                        }
                                        ui.add_space(2.0);
                                    }
                                    if let Some(idx) = clicked_chapter {
                                        self.set_chapter(mpv, idx);
                                    }
                                    if !homemade_chapters.is_empty() {
                                        if !self.chapters.is_empty() {
                                            ui.add_space(4.0);
                                        }
                                        for entry in &homemade_chapters {
                                            let is_skip = entry.is_skip_zone();
                                            let is_bypassed = entry.skip_range.is_some_and(|(s, e)| {
                                                skip_bypass.is_some_and(|(bs, be)| {
                                                    (bs - s).abs() < 0.25 && (be - e).abs() < 0.25
                                                })
                                            });
                                            let is_current =
                                                cur_pos >= entry.start && cur_pos < entry.end;
                                            let is_active = if is_skip {
                                                is_bypassed || is_current
                                            } else {
                                                is_current
                                            };
                                            let accent = if is_skip {
                                                accent_orange()
                                            } else {
                                                accent_purple()
                                            };
                                            let badge = if is_skip { "⏭" } else { "▸" };
                                            let label = entry.format_label(lang);
                                            let time_str = if entry.end > entry.start + 0.1 {
                                                format!(
                                                    "{} – {}",
                                                    Self::format_time(entry.start),
                                                    Self::format_time(entry.end)
                                                )
                                            } else {
                                                Self::format_time(entry.start)
                                            };
                                            if Self::draw_track_row(
                                                ui,
                                                is_active,
                                                accent,
                                                Some(badge),
                                                &label,
                                                Some(&time_str),
                                            ) {
                                                picked_skip = Some(*entry);
                                            }
                                            ui.add_space(2.0);
                                        }
                                    }
                                }
                    ActiveTab::Output => {
                        let real_hw = mpv
                            .get_property::<String>("hwdec-current")
                            .unwrap_or_else(|_| "no".into());
                        let wanted = self.hwdec_mode.as_str();
                        let (status_txt, status_col) = if wanted == "no" {
                            ("Active: Software (CPU)".to_string(), accent_green())
                        } else if !real_hw.is_empty() && real_hw != "no" {
                            (format!("Active: {} ({})", real_hw.to_uppercase(), wanted), accent_green())
                        } else {
                            (format!("Unavailable: {} -> Fallback CPU", wanted), accent_red())
                        };
                        ui.label(
                            RichText::new(status_txt)
                                .size(11.0)
                                .strong()
                                .color(status_col)
                                .monospace(),
                        );
                        ui.add_space(4.0);
                        let modes = [
                            ("auto-copy", "AUTO", "Auto Hardware Copy (Recommended)"),
                            ("vaapi-copy", "VAAPI", "Intel / AMD VA-API"),
                            ("nvdec-copy", "NVDEC", "NVIDIA Hardware Decoder"),
                            ("vulkan-copy", "VULKAN", "Vulkan Video Decode"),
                            ("vdpau-copy", "VDPAU", "Legacy NVIDIA / Mesa VDPAU"),
                            ("no", "CPU", "Software Decoding (No GPU)"),
                        ];
                        for (val, tag, desc) in modes {
                            let is_sel = self.hwdec_mode == val;
                            if Self::draw_track_row(
                                ui,
                                is_sel,
                                accent_orange(),
                                Some(tag),
                                desc,
                                Some(val),
                            ) {
                                self.hwdec_mode = val.to_string();
                                let _ = mpv.set_property("hwdec", val);
                            }
                            ui.add_space(2.0);
                        }
                    }
                            });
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
        (clicked, picked_skip)
    }
}
