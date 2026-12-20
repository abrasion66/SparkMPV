use crate::controls::ControlsPane;
use crate::lang::LangManager;
use crate::{
    accent_cyan, accent_green, accent_orange, accent_purple, accent_red, bg_card, bg_dark,
    border_inactive, text_main, text_muted,
};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, RichText, Stroke, Vec2};
use libmpv2::Mpv;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Clone, Debug)]
pub struct SkipRange {
    pub start: f64,
    pub end: f64,
}

#[derive(Clone, Copy)]
enum DragState {
    Handle {
        idx: usize,
        is_start: bool,
    },
    Body {
        idx: usize,
        offset: f64,
    },
    Create {
        anchor_time: f64,
        current_time: f64,
        anchor_x: f32,
        moved: bool,
    },
}

pub struct SkipManager {
    pub open: bool,
    pub active: bool,
    per_file: HashMap<String, Vec<SkipRange>>,
    per_similar: HashMap<String, Vec<SkipRange>>,
    per_folder: HashMap<String, Vec<SkipRange>>,
    dragging: Option<DragState>,
    pending_in_range: Option<usize>,
    pending_out_range: Option<usize>,
    saved_pos: Option<f64>,
    saved_was_paused: bool,
    saved_path: String,
    last_skip_at: Option<(String, Instant)>,
    last_target_path: String,
    dirty: bool,
}

fn cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".cache"))
        })?;
    Some(base.join("sparkmpv").join("skips.sav"))
}

fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn range_color(idx: usize) -> Color32 {
    match idx % 5 {
        0 => accent_orange(),
        1 => accent_purple(),
        2 => accent_cyan(),
        3 => accent_red(),
        _ => accent_green(),
    }
}

fn file_key(path: &Path) -> String {
    crate::detect::resolve_real_path(path)
        .to_string_lossy()
        .to_string()
}

fn similar_key(path: &Path) -> String {
    crate::SparkPlayerApp::extract_series_stem(path)
}

fn folder_key(path: &Path) -> String {
    let real = crate::detect::resolve_real_path(path);
    real.parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| real.to_string_lossy().to_string())
}

impl SkipManager {
    pub fn load() -> Self {
        let mut mgr = Self {
            open: false,
            active: true,
            per_file: HashMap::new(),
            per_similar: HashMap::new(),
            per_folder: HashMap::new(),
            dragging: None,
            pending_in_range: None,
            pending_out_range: None,
            saved_pos: None,
            saved_was_paused: false,
            saved_path: String::new(),
            last_skip_at: None,
            last_target_path: String::new(),
            dirty: false,
        };

        let Some(path) = cache_path() else {
            return mgr;
        };
        let Ok(content) = std::fs::read_to_string(path) else {
            return mgr;
        };

        for line in content.lines() {
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.as_slice() {
                ["ACTIVE", val] => {
                    mgr.active = matches!(*val, "1" | "true");
                }
                ["FILE", key, start_s, end_s] => {
                    if let (Ok(start), Ok(end)) = (start_s.parse::<f64>(), end_s.parse::<f64>())
                        && end > start + 0.25
                        && start >= 0.0
                    {
                        mgr.per_file
                            .entry(unescape_field(key))
                            .or_default()
                            .push(SkipRange { start, end });
                    }
                }
                ["SIMILAR", key, start_s, end_s] => {
                    if let (Ok(start), Ok(end)) = (start_s.parse::<f64>(), end_s.parse::<f64>())
                        && end > start + 0.25
                        && start >= 0.0
                    {
                        mgr.per_similar
                            .entry(unescape_field(key))
                            .or_default()
                            .push(SkipRange { start, end });
                    }
                }
                ["FOLDER", key, start_s, end_s] => {
                    if let (Ok(start), Ok(end)) = (start_s.parse::<f64>(), end_s.parse::<f64>())
                        && end > start + 0.25
                        && start >= 0.0
                    {
                        mgr.per_folder
                            .entry(unescape_field(key))
                            .or_default()
                            .push(SkipRange { start, end });
                    }
                }
                _ => {}
            }
        }

        for v in mgr.per_file.values_mut() {
            v.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        }
        for v in mgr.per_similar.values_mut() {
            v.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        }
        for v in mgr.per_folder.values_mut() {
            v.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        }

        mgr
    }

    pub fn save(&mut self) {
        let Some(path) = cache_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut out = String::new();
        out.push_str(&format!("ACTIVE\t{}\n", if self.active { "1" } else { "0" }));

        let mut file_keys: Vec<&String> = self.per_file.keys().collect();
        file_keys.sort();
        for k in file_keys {
            if let Some(ranges) = self.per_file.get(k) {
                for r in ranges {
                    out.push_str(&format!(
                        "FILE\t{}\t{:.3}\t{:.3}\n",
                        escape_field(k),
                        r.start,
                        r.end
                    ));
                }
            }
        }

        let mut sim_keys: Vec<&String> = self.per_similar.keys().collect();
        sim_keys.sort();
        for k in sim_keys {
            if let Some(ranges) = self.per_similar.get(k) {
                for r in ranges {
                    out.push_str(&format!(
                        "SIMILAR\t{}\t{:.3}\t{:.3}\n",
                        escape_field(k),
                        r.start,
                        r.end
                    ));
                }
            }
        }

        let mut folder_keys: Vec<&String> = self.per_folder.keys().collect();
        folder_keys.sort();
        for k in folder_keys {
            if let Some(ranges) = self.per_folder.get(k) {
                for r in ranges {
                    out.push_str(&format!(
                        "FOLDER\t{}\t{:.3}\t{:.3}\n",
                        escape_field(k),
                        r.start,
                        r.end
                    ));
                }
            }
        }

        let _ = std::fs::write(path, out);
        self.dirty = false;
    }

    pub fn reset_skip_guard(&mut self) {
        self.last_skip_at = None;
    }

    pub fn toggle_open(
        &mut self,
        current_path: Option<&Path>,
        mpv: &Mpv,
        is_paused: &mut bool,
    ) {
        if !self.open {
            self.open = true;
            self.dragging = None;
            self.pending_in_range = None;
            self.pending_out_range = None;

            if let Some(p) = current_path {
                let fk = file_key(p);
                self.last_target_path = fk.clone();
                self.saved_path = fk.clone();
                self.saved_pos = mpv.get_property::<f64>("time-pos").ok();
                self.saved_was_paused = *is_paused;

                // Pause video while editing skip ranges
                let _ = mpv.set_property("pause", true);
                *is_paused = true;
            } else {
                self.saved_pos = None;
                self.saved_path.clear();
            }
        } else {
            self.close(current_path, mpv, is_paused);
        }
    }

    pub fn close(
        &mut self,
        current_path: Option<&Path>,
        mpv: &Mpv,
        is_paused: &mut bool,
    ) {
        if !self.open {
            return;
        }
        self.open = false;
        self.dragging = None;
        self.pending_in_range = None;
        self.pending_out_range = None;
        if self.dirty {
            self.save();
        }
        if let Some(p) = current_path
            && file_key(p) == self.saved_path
        {
            if let Some(pos) = self.saved_pos {
                let _ = mpv.set_property("time-pos", pos);
            }
            let _ = mpv.set_property("pause", self.saved_was_paused);
            *is_paused = self.saved_was_paused;
        }
        self.saved_pos = None;
    }

    fn find_similar_key(&self, path: &Path) -> Option<String> {
        let stem = similar_key(path);
        if stem.is_empty() {
            return None;
        }
        if self.per_similar.get(&stem).is_some_and(|v| !v.is_empty()) {
            return Some(stem);
        }
        let mut keys: Vec<&String> = self.per_similar.keys().collect();
        keys.sort();
        for k in keys {
            if self.per_similar.get(k).is_some_and(|v| !v.is_empty())
                && crate::SparkPlayerApp::is_similar_title(k, &stem)
            {
                return Some(k.clone());
            }
        }
        None
    }

    pub fn effective_ranges(&self, path: Option<&Path>) -> Vec<(f64, f64)> {
        let Some(p) = path else {
            return Vec::new();
        };
        if let Some(sk) = self.find_similar_key(p)
            && let Some(list) = self.per_similar.get(&sk).filter(|v| !v.is_empty())
        {
            return list.iter().map(|r| (r.start, r.end)).collect();
        }
        let fk = file_key(p);
        if let Some(list) = self.per_file.get(&fk).filter(|v| !v.is_empty()) {
            return list.iter().map(|r| (r.start, r.end)).collect();
        }
        let dk = folder_key(p);
        if let Some(list) = self.per_folder.get(&dk).filter(|v| !v.is_empty()) {
            return list.iter().map(|r| (r.start, r.end)).collect();
        }
        Vec::new()
    }

    pub fn has_ranges(&self, path: Option<&Path>) -> bool {
        !self.effective_ranges(path).is_empty()
    }

    /// Returns `Some(target_pos)` when playback is currently inside an active skip range.
    pub fn check_autoskip(&mut self, path: &Path, pos: f64, dur: f64) -> Option<f64> {
        if !self.active || self.open || dur <= 0.5 {
            return None;
        }
        let ranges = self.effective_ranges(Some(path));
        if ranges.is_empty() {
            return None;
        }
        let pkey = file_key(path);
        for (start, end) in ranges {
            if end - start < 0.5 {
                continue;
            }
            let end_clamped = end.min(dur);
            if pos >= start && pos < (end_clamped - 0.35) {
                let guard_key = format!("{}|{:.1}|{:.1}", pkey, start, end_clamped);
                if let Some((ref last_k, last_t)) = self.last_skip_at
                    && last_k == &guard_key
                    && last_t.elapsed().as_millis() < 600
                {
                    return None;
                }
                self.last_skip_at = Some((guard_key, Instant::now()));
                let target = if end_clamped >= dur - 0.4 {
                    dur
                } else {
                    end_clamped
                };
                return Some(target);
            }
        }
        None
    }

    /// Transparently resolves the shared Similar bucket for the current video,
    /// seamlessly promoting legacy per-file entries when present so editing
    /// always stays unified without exposing a scope selector.
    fn current_map_and_key(&mut self, path: &Path) -> (&mut HashMap<String, Vec<SkipRange>>, String) {
        if let Some(sk) = self.find_similar_key(path) {
            return (&mut self.per_similar, sk);
        }
        let stem = similar_key(path);
        let fk = file_key(path);
        if !stem.is_empty() {
            if let Some(legacy) = self.per_file.remove(&fk)
                && !legacy.is_empty()
            {
                let entry = self.per_similar.entry(stem.clone()).or_default();
                entry.extend(legacy);
                entry.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
                self.dirty = true;
            }
            return (&mut self.per_similar, stem);
        }
        (&mut self.per_file, fk)
    }

    fn add_range(&mut self, path: &Path, start: f64, end: f64, dur: f64) -> Option<usize> {
        let max_d = dur.max(1.0);
        let s = start.clamp(0.0, max_d);
        let e = end.clamp(0.0, max_d);
        let (a, b) = if e >= s { (s, e) } else { (e, s) };
        if b - a < 0.5 {
            return None;
        }
        let (map, key) = self.current_map_and_key(path);
        let list = map.entry(key).or_default();
        list.push(SkipRange { start: a, end: b });
        let idx = list.len() - 1;
        self.dirty = true;
        Some(idx)
    }

    fn sort_ranges(&mut self, path: &Path) {
        let (map, key) = self.current_map_and_key(path);
        if let Some(list) = map.get_mut(&key) {
            list.sort_by(|x, y| x.start.partial_cmp(&y.start).unwrap_or(std::cmp::Ordering::Equal));
        }
    }

    /// Bottom-docked overlay positioned over the lower area of the video so the live frame
    /// remains visible above it while dragging/creating ranges.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        video_rect: Rect,
        mpv: &Mpv,
        is_paused: &mut bool,
        current_path: Option<&Path>,
        bottom_offset: f32,
        lang: &LangManager,
    ) -> Option<f64> {
        if !self.open {
            return None;
        }

        let mut seek_preview: Option<f64> = None;
        let mut request_close = false;

        let panel_w = (video_rect.width() - 28.0).clamp(360.0, 780.0);
        let panel_h_est = 216.0_f32;
        let anchor_x = video_rect.center().x - panel_w * 0.5;
        let anchor_y = (video_rect.bottom() - bottom_offset - panel_h_est).max(video_rect.top() + 8.0);

        egui::Area::new(egui::Id::unique("skip_bottom_dock"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(anchor_x, anchor_y))
            .show(ui.ctx(), |ui| {
                ui.set_min_width(panel_w);
                ui.set_max_width(panel_w);

                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(20, 22, 32, 232))
                    .stroke(Stroke::new(1.5, accent_orange().linear_multiply(0.85)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Vec2::new(14.0, 10.0))
                    .show(ui, |ui| {
                        // Compact Header: Skip title | Saved pos return | Global Active/Inactive radio | Close
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("⏭ {}", lang.entry("Skip").label))
                                    .size(13.5)
                                    .color(accent_orange())
                                    .strong(),
                            );

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .button(
                                        RichText::new("✕")
                                            .size(12.0)
                                            .color(accent_cyan())
                                            .strong(),
                                    )
                                    .on_hover_text(lang.entry("Close").label)
                                    .clicked()
                                {
                                    request_close = true;
                                }

                                let state_lbl = if self.active {
                                    lang.entry("Active").label
                                } else {
                                    lang.entry("Inactive").label
                                };
                                let radio_col = if self.active {
                                    accent_green()
                                } else {
                                    text_muted()
                                };
                                if ui
                                    .radio(
                                        self.active,
                                        RichText::new(state_lbl).size(11.5).color(radio_col).strong(),
                                    )
                                    .on_hover_text(lang.entry("Enable or disable auto-skip").label)
                                    .clicked()
                                {
                                    self.active = !self.active;
                                    self.dirty = true;
                                    self.save();
                                }

                                if let Some(sp) = self.saved_pos {
                                    if ui
                                        .button(
                                            RichText::new(format!("↩ {}", ControlsPane::format_time(sp)))
                                                .size(10.5)
                                                .color(accent_cyan())
                                                .monospace(),
                                        )
                                        .on_hover_text(lang.entry("Return to playback position").label)
                                        .clicked()
                                    {
                                        let _ = mpv.set_property("time-pos", sp);
                                        seek_preview = Some(sp);
                                    }
                                }
                            });
                        });

                        let Some(path) = current_path else {
                            ui.add_space(10.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(lang.entry("No video playing").label)
                                        .size(12.0)
                                        .color(text_muted()),
                                );
                            });
                            return;
                        };

                        let pk = file_key(path);
                        if self.last_target_path != pk {
                            self.last_target_path = pk;
                            self.dragging = None;
                            self.pending_in_range = None;
                            self.pending_out_range = None;
                        }

                        let pos: f64 = mpv.get_property("time-pos").unwrap_or(0.0).max(0.0);
                        let dur: f64 = mpv.get_property("duration").unwrap_or(0.0).max(0.0);

                        ui.add_space(6.0);

                        // Interactive Timeline Bar: drag empty space to create range, drag handles to resize, drag body to move
                        let timeline_h = 38.0_f32;
                        let (tl_rect, tl_resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), timeline_h),
                            egui::Sense::click_and_drag(),
                        );

                        let track_rect = Rect::from_min_max(
                            Pos2::new(tl_rect.left() + 4.0, tl_rect.top() + 7.0),
                            Pos2::new(tl_rect.right() - 4.0, tl_rect.bottom() - 5.0),
                        );

                        let eff_dur = dur.max(1.0);
                        let time_to_x = |t: f64| -> f32 {
                            let ratio = (t / eff_dur).clamp(0.0, 1.0) as f32;
                            track_rect.left() + ratio * track_rect.width()
                        };
                        let x_to_time = |x: f32| -> f64 {
                            let ratio = ((x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0) as f64;
                            ratio * eff_dur
                        };

                        let pointer_pos = ui.input(|i| i.pointer.interact_pos());
                        let hover_pos = ui.input(|i| i.pointer.hover_pos());
                        let pointer_down = ui.input(|i| i.pointer.primary_down());
                        let pointer_pressed = ui.input(|i| i.pointer.primary_pressed());

                        let mut active_ranges: Vec<SkipRange> = {
                            let (map, key) = self.current_map_and_key(path);
                            map.get(&key).cloned().unwrap_or_default()
                        };

                        // Detect hover hit target
                        let mut hit_info: Option<(usize, bool, bool)> = None; // (idx, is_handle, is_start)
                        if let Some(hp) = hover_pos
                            && track_rect.expand(4.0).contains(hp)
                        {
                            let handle_tol = 7.0_f32;
                            for (i, r) in active_ranges.iter().enumerate() {
                                let x0 = time_to_x(r.start);
                                let x1 = time_to_x(r.end);
                                if (hp.x - x0).abs() <= handle_tol {
                                    hit_info = Some((i, true, true));
                                    break;
                                }
                                if (hp.x - x1).abs() <= handle_tol {
                                    hit_info = Some((i, true, false));
                                    break;
                                }
                                if hp.x > x0 && hp.x < x1 {
                                    hit_info = Some((i, false, false));
                                }
                            }
                        }

                        // Handle drag release
                        if !pointer_down
                            && let Some(prev_drag) = self.dragging.take()
                        {
                            match prev_drag {
                                DragState::Create {
                                    anchor_time,
                                    current_time,
                                    moved,
                                    ..
                                } => {
                                    if moved && (current_time - anchor_time).abs() >= 0.5 {
                                        self.add_range(path, anchor_time, current_time, dur);
                                        self.sort_ranges(path);
                                        self.pending_in_range = None;
                                        self.pending_out_range = None;
                                    } else if dur > 0.0 {
                                        let _ = mpv.set_property("time-pos", anchor_time);
                                        seek_preview = Some(anchor_time);
                                    }
                                }
                                DragState::Handle { .. } | DragState::Body { .. } => {
                                    self.sort_ranges(path);
                                    self.dirty = true;
                                }
                            }
                            let (map, key) = self.current_map_and_key(path);
                            active_ranges = map.get(&key).cloned().unwrap_or_default();
                        }

                        // Handle drag start on press
                        if pointer_pressed
                            && dur > 0.0
                            && let Some(pp) = pointer_pos
                            && track_rect.expand(4.0).contains(pp)
                        {
                            if let Some((idx, is_handle, is_start)) = hit_info {
                                if is_handle {
                                    self.dragging = Some(DragState::Handle { idx, is_start });
                                } else {
                                    let offset = x_to_time(pp.x) - active_ranges[idx].start;
                                    self.dragging = Some(DragState::Body { idx, offset });
                                }
                            } else {
                                let t = x_to_time(pp.x);
                                self.dragging = Some(DragState::Create {
                                    anchor_time: t,
                                    current_time: t,
                                    anchor_x: pp.x,
                                    moved: false,
                                });
                                let _ = mpv.set_property("time-pos", t);
                                seek_preview = Some(t);
                            }
                        } else if let Some(mut drag) = self.dragging
                            && dur > 0.0
                            && let Some(pp) = pointer_pos
                        {
                            let t = x_to_time(pp.x);
                            match drag {
                                DragState::Handle { idx, is_start } => {
                                    if idx < active_ranges.len() {
                                        let r = &mut active_ranges[idx];
                                        if is_start {
                                            r.start = t.clamp(0.0, (r.end - 0.5).max(0.0));
                                            let _ = mpv.set_property("time-pos", r.start);
                                            seek_preview = Some(r.start);
                                        } else {
                                            r.end = t.clamp((r.start + 0.5).min(eff_dur), eff_dur);
                                            let _ = mpv.set_property("time-pos", r.end);
                                            seek_preview = Some(r.end);
                                        }
                                        let (map, key) = self.current_map_and_key(path);
                                        map.insert(key, active_ranges.clone());
                                        self.dirty = true;
                                    }
                                    self.dragging = Some(drag);
                                }
                                DragState::Body { idx, offset } => {
                                    if idx < active_ranges.len() {
                                        let r = &mut active_ranges[idx];
                                        let span = r.end - r.start;
                                        let new_start =
                                            (t - offset).clamp(0.0, (eff_dur - span).max(0.0));
                                        r.start = new_start;
                                        r.end = new_start + span;
                                        let _ = mpv.set_property("time-pos", new_start);
                                        seek_preview = Some(new_start);
                                        let (map, key) = self.current_map_and_key(path);
                                        map.insert(key, active_ranges.clone());
                                        self.dirty = true;
                                    }
                                    self.dragging = Some(drag);
                                }
                                DragState::Create {
                                    ref mut current_time,
                                    anchor_x,
                                    ref mut moved,
                                    ..
                                } => {
                                    *current_time = t;
                                    if (pp.x - anchor_x).abs() > 4.0 {
                                        *moved = true;
                                    }
                                    let _ = mpv.set_property("time-pos", t);
                                    seek_preview = Some(t);
                                    self.dragging = Some(drag);
                                }
                            }
                        }

                        // Cursor feedback
                        if let Some(drag) = self.dragging {
                            let cur = match drag {
                                DragState::Handle { .. } => CursorIcon::ResizeHorizontal,
                                DragState::Body { .. } => CursorIcon::Grab,
                                DragState::Create { .. } => CursorIcon::Crosshair,
                            };
                            ui.ctx().set_cursor_icon(cur);
                        } else if let Some((_, is_handle, _)) = hit_info {
                            ui.ctx().set_cursor_icon(if is_handle {
                                CursorIcon::ResizeHorizontal
                            } else {
                                CursorIcon::Grab
                            });
                        } else if tl_resp.hovered() && dur > 0.0 {
                            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                        }

                        // Paint timeline track
                        let painter = ui.painter();
                        painter.rect_filled(track_rect, CornerRadius::same(6), bg_dark());
                        painter.rect_stroke(
                            track_rect,
                            CornerRadius::same(6),
                            Stroke::new(1.0, border_inactive()),
                            egui::StrokeKind::Inside,
                        );
                        for step in 1..10 {
                            let tx = track_rect.left() + track_rect.width() * (step as f32 / 10.0);
                            painter.line_segment(
                                [
                                    Pos2::new(tx, track_rect.top() + 3.0),
                                    Pos2::new(tx, track_rect.bottom() - 3.0),
                                ],
                                Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 130, 160, 45)),
                            );
                        }

                        // Paint saved ranges
                        for (i, r) in active_ranges.iter().enumerate() {
                            let col = range_color(i);
                            let x0 = time_to_x(r.start);
                            let x1 = time_to_x(r.end).max(x0 + 6.0);
                            let block = Rect::from_min_max(
                                Pos2::new(x0, track_rect.top() + 2.0),
                                Pos2::new(x1, track_rect.bottom() - 2.0),
                            );
                            let alpha = if self.active { 125 } else { 70 };
                            painter.rect_filled(
                                block,
                                CornerRadius::same(4),
                                Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha),
                            );
                            painter.rect_stroke(
                                block,
                                CornerRadius::same(4),
                                Stroke::new(1.5, col),
                                egui::StrokeKind::Inside,
                            );
                            let h_w = 5.0_f32;
                            painter.rect_filled(
                                Rect::from_min_max(
                                    block.min,
                                    Pos2::new(block.left() + h_w, block.bottom()),
                                ),
                                CornerRadius::same(2),
                                col,
                            );
                            painter.rect_filled(
                                Rect::from_min_max(
                                    Pos2::new(block.right() - h_w, block.top()),
                                    block.max,
                                ),
                                CornerRadius::same(2),
                                col,
                            );
                            if block.width() >= 24.0 {
                                painter.text(
                                    block.center(),
                                    egui::Align2::CENTER_CENTER,
                                    format!("#{}", i + 1),
                                    egui::FontId::monospace(10.5),
                                    text_main(),
                                );
                            }
                        }

                        // Paint live drag-create preview band
                        if let Some(DragState::Create {
                            anchor_time,
                            current_time,
                            moved: true,
                            ..
                        }) = self.dragging
                        {
                            let a = anchor_time.min(current_time);
                            let b = anchor_time.max(current_time);
                            let x0 = time_to_x(a);
                            let x1 = time_to_x(b).max(x0 + 3.0);
                            let preview = Rect::from_min_max(
                                Pos2::new(x0, track_rect.top() + 1.0),
                                Pos2::new(x1, track_rect.bottom() - 1.0),
                            );
                            let g = accent_green();
                            painter.rect_filled(
                                preview,
                                CornerRadius::same(4),
                                Color32::from_rgba_unmultiplied(g.r(), g.g(), g.b(), 110),
                            );
                            painter.rect_stroke(
                                preview,
                                CornerRadius::same(4),
                                Stroke::new(1.5, g),
                                egui::StrokeKind::Inside,
                            );
                        }

                        // Paint playhead
                        if dur > 0.0 {
                            let px = time_to_x(pos);
                            painter.line_segment(
                                [
                                    Pos2::new(px, tl_rect.top()),
                                    Pos2::new(px, tl_rect.bottom()),
                                ],
                                Stroke::new(2.0, accent_cyan()),
                            );
                            painter.add(egui::Shape::convex_polygon(
                                vec![
                                    Pos2::new(px - 4.5, tl_rect.top()),
                                    Pos2::new(px + 4.5, tl_rect.top()),
                                    Pos2::new(px, tl_rect.top() + 6.5),
                                ],
                                accent_cyan(),
                                Stroke::NONE,
                            ));
                        }

                        // Left / Center / Right timestamps under timeline
                        let (ts_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 14.0),
                            egui::Sense::hover(),
                        );
                        let tp = ui.painter();
                        tp.text(
                            Pos2::new(ts_rect.left() + 4.0, ts_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            "00:00",
                            egui::FontId::monospace(10.0),
                            text_muted(),
                        );
                        tp.text(
                            ts_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            ControlsPane::format_time(pos),
                            egui::FontId::monospace(10.5),
                            accent_cyan(),
                        );
                        tp.text(
                            Pos2::new(ts_rect.right() - 4.0, ts_rect.center().y),
                            egui::Align2::RIGHT_CENTER,
                            ControlsPane::format_time(dur),
                            egui::FontId::monospace(10.0),
                            text_muted(),
                        );

                        ui.add_space(4.0);

                        // Action buttons: [ In (default end = video end), Out ] (default start = 00:00), + Add range (default 00:00 → end)
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    dur > 0.0,
                                    egui::Button::new(
                                        RichText::new(format!("[ {}", lang.entry("In").label))
                                            .size(11.0)
                                            .color(accent_green())
                                            .strong(),
                                    )
                                    .fill(bg_card()),
                                )
                                .on_hover_text(
                                    lang.entry("Set start (defaults end to video end)").label,
                                )
                                .clicked()
                            {
                                if let Some(idx) = self.pending_out_range.take() {
                                    let (map, key) = self.current_map_and_key(path);
                                    if let Some(list) = map.get_mut(&key)
                                        && let Some(r) = list.get_mut(idx)
                                    {
                                        let a = pos.min(r.end);
                                        let b = pos.max(r.end);
                                        r.start = a;
                                        r.end = b.max((a + 0.5).min(dur));
                                        self.dirty = true;
                                    }
                                    self.sort_ranges(path);
                                } else {
                                    // Start at current pos, end defaults to end of video
                                    self.pending_in_range = self.add_range(path, pos, dur, dur);
                                    self.pending_out_range = None;
                                }
                            }

                            if ui
                                .add_enabled(
                                    dur > 0.0,
                                    egui::Button::new(
                                        RichText::new(format!("{} ]", lang.entry("Out").label))
                                            .size(11.0)
                                            .color(accent_orange())
                                            .strong(),
                                    )
                                    .fill(bg_card()),
                                )
                                .on_hover_text(
                                    lang.entry("Set end (defaults start to video start)").label,
                                )
                                .clicked()
                            {
                                if let Some(idx) = self.pending_in_range.take() {
                                    let (map, key) = self.current_map_and_key(path);
                                    if let Some(list) = map.get_mut(&key)
                                        && let Some(r) = list.get_mut(idx)
                                    {
                                        let a = r.start.min(pos);
                                        let b = r.start.max(pos);
                                        r.start = a;
                                        r.end = b.max((a + 0.5).min(dur));
                                        self.dirty = true;
                                    }
                                    self.sort_ranges(path);
                                } else {
                                    // Start defaults to 00:00, end at current pos
                                    self.pending_out_range = self.add_range(path, 0.0, pos, dur);
                                    self.pending_in_range = None;
                                }
                            }

                            if ui
                                .add_enabled(
                                    dur > 0.0,
                                    egui::Button::new(
                                        RichText::new(format!("+ {}", lang.entry("Add range").label))
                                            .size(11.0)
                                            .color(accent_cyan())
                                            .strong(),
                                    )
                                    .fill(bg_card()),
                                )
                                .on_hover_text(
                                    lang.entry("Add full-length range (drag handles to trim)").label,
                                )
                                .clicked()
                            {
                                // Default new range spans from start to end of video
                                self.add_range(path, 0.0, dur, dur);
                                self.pending_in_range = None;
                                self.pending_out_range = None;
                            }

                            if !active_ranges.is_empty() {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .button(
                                                RichText::new(lang.entry("Clear").label)
                                                    .size(10.5)
                                                    .color(accent_red()),
                                            )
                                            .clicked()
                                        {
                                            let (map, key) = self.current_map_and_key(path);
                                            map.remove(&key);
                                            self.pending_in_range = None;
                                            self.pending_out_range = None;
                                            self.dirty = true;
                                        }
                                    },
                                );
                            }
                        });

                        ui.add_space(4.0);

                        // Compact scrollable range list
                        let mut remove_idx: Option<usize> = None;
                        let ranges_snapshot: Vec<SkipRange> = {
                            let (map, key) = self.current_map_and_key(path);
                            map.get(&key).cloned().unwrap_or_default()
                        };

                        if ranges_snapshot.is_empty() {
                            ui.label(
                                RichText::new(
                                    lang.entry("Drag directly on the bar to select a range").label,
                                )
                                .size(11.0)
                                .color(text_muted()),
                            );
                        } else {
                            egui::ScrollArea::vertical()
                                .max_height(88.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for (i, r) in ranges_snapshot.iter().enumerate() {
                                        let col = range_color(i);
                                        ui.horizontal(|ui| {
                                            let (dot_r, _) = ui.allocate_exact_size(
                                                Vec2::splat(9.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().circle_filled(dot_r.center(), 4.0, col);
                                            ui.label(
                                                RichText::new(format!("#{}", i + 1))
                                                    .size(11.0)
                                                    .color(col)
                                                    .monospace()
                                                    .strong(),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} → {}",
                                                    ControlsPane::format_time(r.start),
                                                    ControlsPane::format_time(r.end)
                                                ))
                                                .size(11.0)
                                                .color(text_main())
                                                .monospace(),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "({})",
                                                    ControlsPane::format_time(
                                                        (r.end - r.start).max(0.0)
                                                    )
                                                ))
                                                .size(10.0)
                                                .color(text_muted())
                                                .monospace(),
                                            );
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .button(
                                                            RichText::new("✕")
                                                                .size(10.5)
                                                                .color(accent_red()),
                                                        )
                                                        .on_hover_text(lang.entry("Delete").label)
                                                        .clicked()
                                                    {
                                                        remove_idx = Some(i);
                                                    }
                                                    if ui
                                                        .button(
                                                            RichText::new("▶")
                                                                .size(10.5)
                                                                .color(accent_cyan()),
                                                        )
                                                        .on_hover_text(
                                                            lang.entry("Jump to start").label,
                                                        )
                                                        .clicked()
                                                    {
                                                        let _ = mpv.set_property("time-pos", r.start);
                                                        seek_preview = Some(r.start);
                                                    }
                                                },
                                            );
                                        });
                                    }
                                });
                        }

                        if let Some(rm) = remove_idx {
                            let (map, key) = self.current_map_and_key(path);
                            if let Some(list) = map.get_mut(&key)
                                && rm < list.len()
                            {
                                list.remove(rm);
                                if list.is_empty() {
                                    map.remove(&key);
                                }
                                self.pending_in_range = None;
                                self.pending_out_range = None;
                                self.dirty = true;
                            }
                        }
                    });
            });

        if self.dirty && self.dragging.is_none() {
            self.save();
        }

        if request_close {
            self.close(current_path, mpv, is_paused);
        }

        seek_preview
    }
}
