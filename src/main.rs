#![allow(dead_code)]
pub mod theme;
pub use theme::*;

mod config;
mod controls;
mod detect;
mod explorer;
mod fullscreen;
mod fullscreen_control;
mod fullscreen_overlay;
mod lang;
mod library;
mod menu;
mod other;
mod player;
mod playlist;
mod playlist_overlay;
mod search;
mod vu_meter;

use config::AppConfig;
use controls::{ControlAction, ControlsPane};
use explorer::ExplorerPane;
use fullscreen::{FullscreenState, ViewMode};
use fullscreen_control::FullscreenControls;
use fullscreen_overlay::FullscreenOverlay;
use lang::LangManager;
use menu::{MenuAction, MenuBar};
use other::OtherPane;
use player::PlayerPane;
use playlist::{PlaylistAction, PlaylistPane};
use playlist_overlay::PlaylistOverlay;

use eframe::egui::{self, Color32, Key, Vec2};
use libmpv2::Mpv;
use std::path::PathBuf;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivePane {
    Playlist,
    Explorer,
    Player,
    Other,
}

impl ActivePane {
    pub fn next(self) -> Self {
        match self {
            ActivePane::Playlist => ActivePane::Explorer,
            ActivePane::Explorer => ActivePane::Player,
            ActivePane::Player => ActivePane::Other,
            ActivePane::Other => ActivePane::Playlist,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            ActivePane::Playlist => ActivePane::Other,
            ActivePane::Explorer => ActivePane::Playlist,
            ActivePane::Player => ActivePane::Explorer,
            ActivePane::Other => ActivePane::Player,
        }
    }
}

pub struct SparkPlayerApp {
    mpv: Arc<Mpv>,
    config: AppConfig,
    lang: LangManager,
    menu: MenuBar,
    playlist: PlaylistPane,
    explorer: ExplorerPane,
    player: PlayerPane,
    controls: ControlsPane,
    other: OtherPane,
    fullscreen: FullscreenState,
    fs_controls: FullscreenControls,
    fs_overlay: FullscreenOverlay,
    pl_overlay: PlaylistOverlay,
    active_pane: ActivePane,
    pending_seek: Option<f64>,
    last_saved_pos: f64,
}

impl SparkPlayerApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let config = AppConfig::load();
        set_active_theme(&config.theme);
        setup_theme(&cc.egui_ctx);
        let lang = LangManager::new(&config.language);

        let mpv = Mpv::with_initializer(|init| {
            init.set_property("vo", "libmpv")?;
            init.set_property("hwdec", "auto-copy")?;
            init.set_property("keep-open", "yes")?;
            Ok(())
        })
        .expect("Failed to initialize libmpv");
        let mpv = Arc::new(mpv);

        let controls = ControlsPane::new();
        let _ = mpv.set_property("volume", controls.volume as i64);

        let player = PlayerPane::new(cc, Arc::clone(&mpv));
        let explorer = ExplorerPane::new(Some(config.last_dir.clone()), config.filter_audio, config.filter_video);
        let mut playlist = PlaylistPane::new();
        let (saved_items, saved_sel) = AppConfig::load_playlist();
        playlist.items = saved_items;
        playlist.selected_idx = saved_sel;

        Self {
            mpv,
            config,
            lang,
            menu: MenuBar::new(),
            playlist,
            explorer,
            player,
            controls,
            other: OtherPane::new(),
            fullscreen: FullscreenState::new(),
            fs_controls: FullscreenControls::new(),
            fs_overlay: FullscreenOverlay::new(),
            pl_overlay: PlaylistOverlay::new(),
            active_pane: ActivePane::Explorer,
            pending_seek: None,
            last_saved_pos: -1.0,
        }
    }

    fn compute_left_col_width(&self, ctx: &egui::Context, total_width: f32) -> f32 {
        let half_width = (total_width - 10.0) * 0.5;
        let max_width = (total_width * 0.65).max(half_width);

        let pl_longest = self.playlist.longest_entry_name();
        let ex_longest = self.explorer.longest_entry_name(&self.playlist.items);

        let has_any_ts = self
            .playlist
            .items
            .iter()
            .any(|p| self.config.get_timestamp(p).is_some());

        let (pl_px, ex_px) = ctx.fonts_mut(|f| {
            let font = egui::FontId::proportional(13.0);
            let p_w = if let Some(name) = pl_longest {
                f.layout_no_wrap(name.to_string(), font.clone(), text_main())
                    .size()
                    .x
            } else {
                0.0
            };
            let e_w = if let Some(name) = ex_longest {
                f.layout_no_wrap(name, font, text_main()).size().x
            } else {
                0.0
            };
            (p_w, e_w)
        });

        let pl_extra = if has_any_ts { 155.0 } else { 85.0 };
        let ex_extra = 75.0;

        let needed = (pl_px + pl_extra).max(ex_px + ex_extra);
        if needed <= half_width {
            half_width
        } else {
            needed.min(max_width)
        }
    }

    fn add_files_to_playlist(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        let was_empty = self.playlist.items.is_empty();
        for path in paths {
            if !self.playlist.items.contains(&path) {
                self.playlist.items.push(path);
            }
        }
        if was_empty && !self.playlist.items.is_empty() {
            self.playlist.selected_idx = 0;
        }
        self.config
            .save_playlist(&self.playlist.items, self.playlist.selected_idx);
    }

    fn collect_explorer_media(&self) -> Vec<PathBuf> {
        self.explorer
            .entries
            .iter()
            .filter(|e| !e.is_dir && e.format_tag.is_some())
            .map(|e| detect::resolve_real_path(&e.path))
            .collect()
    }

    fn extract_series_stem(path: &std::path::Path) -> String {
        let raw_full = path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_lowercase();

        let mut base = raw_full.as_str();
        for sep in [":", " - ", " – ", " — "] {
            if let Some((prefix, _)) = base.split_once(sep)
                && !prefix.trim().is_empty()
            {
                base = prefix;
            }
        }

        let cleaned: String = base
            .chars()
            .map(|c| if c.is_alphanumeric() { c } else { ' ' })
            .collect();

        let tokens: Vec<&str> = cleaned.split_whitespace().collect();
        let stop_words = [
            "saison",
            "season",
            "episode",
            "ep",
            "part",
            "partie",
            "vol",
            "volume",
            "tome",
            "chapitre",
            "chapter",
            "1080p",
            "720p",
            "2160p",
            "4k",
            "x264",
            "x265",
            "hevc",
            "h264",
            "h265",
            "bluray",
            "bdrip",
            "webrip",
            "web",
            "hdtv",
            "dvdrip",
            "vostfr",
            "truefrench",
            "french",
            "multi",
            "vf",
            "vo",
        ];
        let romans = ["i", "ii", "iii", "iv", "v", "vi", "vii", "viii", "ix", "x"];

        let mut kept = Vec::new();
        for tok in tokens {
            if !kept.is_empty() {
                let is_se = (tok.starts_with("s") || tok.starts_with("e"))
                    && tok.len() >= 2
                    && tok[1..].chars().any(|c| c.is_ascii_digit());
                let is_nxn = tok.contains('x')
                    && tok
                        .split('x')
                        .all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
                let is_num = tok.chars().all(|c| c.is_ascii_digit());
                let is_roman = romans.contains(&tok);

                if is_se || is_nxn || is_num || is_roman || stop_words.contains(&tok) {
                    break;
                }
            }
            kept.push(tok);
        }

        if kept.is_empty() {
            base.trim().to_string()
        } else {
            kept.join(" ")
        }
    }

    fn is_similar_title(stem_a: &str, stem_b: &str) -> bool {
        if stem_a == stem_b {
            return true;
        }

        let articles = [
            "le", "la", "les", "l", "un", "une", "des", "du", "de", "the", "a", "an",
        ];
        let words_a: Vec<&str> = stem_a.split_whitespace().collect();
        let words_b: Vec<&str> = stem_b.split_whitespace().collect();

        let common_prefix: Vec<&str> = words_a
            .iter()
            .zip(words_b.iter())
            .take_while(|(a, b)| a == b)
            .map(|(a, _)| *a)
            .collect();

        if common_prefix.is_empty() {
            return false;
        }

        let meaningful_count = common_prefix
            .iter()
            .filter(|w| !articles.contains(w) && w.chars().count() >= 4)
            .count();

        common_prefix.len() >= 2 || meaningful_count >= 1
    }

    fn collect_similar_media(&self) -> Vec<PathBuf> {
        let mpv_path = self.mpv.get_property::<String>("path").unwrap_or_default();
        let ref_path = if !mpv_path.is_empty() && std::path::Path::new(&mpv_path).exists() {
            Some(PathBuf::from(mpv_path))
        } else if let Some(idx) = self.playlist.current_index {
            self.playlist.items.get(idx).cloned()
        } else if !self.playlist.items.is_empty() {
            let sel = self
                .playlist
                .selected_idx
                .min(self.playlist.items.len() - 1);
            self.playlist.items.get(sel).cloned()
        } else {
            self.explorer
                .entries
                .get(self.explorer.cursor_idx)
                .filter(|e| !e.is_dir)
                .map(|e| e.path.clone())
        };

        let Some(ref_file) = ref_path else {
            return Vec::new();
        };

        let target_stem = Self::extract_series_stem(&ref_file);
        if target_stem.is_empty() {
            return Vec::new();
        }

        let mut search_dirs = Vec::new();
        if let Some(parent) = ref_file.parent() {
            search_dirs.push(detect::resolve_real_path(parent));
        }
        let exp_dir = detect::resolve_real_path(&self.explorer.current_dir);
        if !search_dirs.contains(&exp_dir) {
            search_dirs.push(exp_dir);
        }
        let mut matches = Vec::new();
        for dir in search_dirs {
            if let Ok(rd) = std::fs::read_dir(&dir) {
                for entry in rd.flatten() {
                    let p = detect::resolve_real_path(&entry.path());
                    if p.is_file() && detect::detect_media_format(&p).is_some() {
                        let candidate_stem = Self::extract_series_stem(&p);
                        if Self::is_similar_title(&target_stem, &candidate_stem)
                            && !matches.contains(&p)
                        {
                            matches.push(p);
                        }
                    }
                }
            }
        }
        if matches.len() <= 1 && matches.first() == Some(&ref_file) {
            return Vec::new();
        }
        matches.sort_by(|a, b| {
            a.file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_lowercase()
                .cmp(
                    &b.file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .to_lowercase(),
                )
        });
        matches
    }

    fn save_current_timestamp(&mut self) {
        let active_path = if let Some(idx) = self.playlist.current_index {
            self.playlist.items.get(idx).cloned()
        } else {
            let raw = self.mpv.get_property::<String>("path").unwrap_or_default();
            if raw.is_empty() {
                None
            } else {
                Some(detect::resolve_real_path(std::path::Path::new(&raw)))
            }
        };
        if let Some(path) = active_path {
            let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
            let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
            if dur > 0.0 && pos > 1.0 {
                self.config.update_timestamp(&path, pos, dur);
                self.last_saved_pos = pos;
            }
        }
    }

    fn play_index(&mut self, idx: usize) {
        self.save_current_timestamp();
        if let Some(path) = self.playlist.items.get(idx).cloned() {
            self.playlist.current_index = Some(idx);
            self.playlist.selected_idx = idx;
            let _ = self
                .mpv
                .command("loadfile", &[&path.to_string_lossy(), "replace"]);
            let _ = self.mpv.set_property("pause", false);
            self.player.is_paused = false;
            self.pending_seek = self
                .config
                .get_timestamp(&path)
                .filter(|t| t.pos > 1.0)
                .map(|t| t.pos);
            self.last_saved_pos = -1.0;
        }
    }

    fn play_direct_file(&mut self, path: PathBuf) {
        self.save_current_timestamp();
        self.playlist.current_index = None;
        let _ = self
            .mpv
            .command("loadfile", &[&path.to_string_lossy(), "replace"]);
        let _ = self.mpv.set_property("pause", false);
        self.player.is_paused = false;
        self.pending_seek = self
            .config
            .get_timestamp(&path)
            .filter(|t| t.pos > 1.0)
            .map(|t| t.pos);
        self.last_saved_pos = -1.0;
    }

    fn stop_playback(&mut self) {
        self.save_current_timestamp();
        let _ = self.mpv.command("stop", &[]);
        self.playlist.current_index = None;
        self.player.is_paused = false;
        self.pending_seek = None;
    }

    fn handle_control_action(&mut self, action: ControlAction) {
        match action {
            ControlAction::TogglePause => {
                let has_media = !self
                    .mpv
                    .get_property::<String>("path")
                    .unwrap_or_default()
                    .is_empty();
                if self.playlist.current_index.is_none() && !has_media {
                    if self.playlist.selected_idx < self.playlist.items.len() {
                        self.play_index(self.playlist.selected_idx);
                    }
                } else {
                    let p = !self.player.is_paused;
                    let _ = self.mpv.set_property("pause", p);
                    self.player.is_paused = p;
                    if p {
                        self.save_current_timestamp();
                    }
                }
            }
            ControlAction::Stop => self.stop_playback(),
            ControlAction::Prev => {
                if let Some(c) = self.playlist.current_index
                    && c > 0
                {
                    self.play_index(c - 1);
                }
            }
            ControlAction::Next => {
                if let Some(c) = self.playlist.current_index {
                    if c + 1 < self.playlist.items.len() {
                        self.play_index(c + 1);
                    }
                } else if !self.playlist.items.is_empty() {
                    self.play_index(
                        self.playlist
                            .selected_idx
                            .min(self.playlist.items.len() - 1),
                    );
                }
            }
        }
    }

    fn handle_playlist_action(&mut self, action: PlaylistAction) {
        match action {
            PlaylistAction::Play(idx) => self.play_index(idx),
            PlaylistAction::Stopped => self.stop_playback(),
            PlaylistAction::AddAllFromDir => {
                let files = self.collect_explorer_media();
                self.add_files_to_playlist(files);
            }
            PlaylistAction::AddSimilar => {
                let files = self.collect_similar_media();
                self.add_files_to_playlist(files);
            }
        }
    }

    fn sync_playback_state(&mut self) {
        if let Some(seek_target) = self.pending_seek {
            let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
            let cur_pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
            let seeking = self.mpv.get_property::<bool>("seeking").unwrap_or(false);
            if dur > 0.0 && !seeking && cur_pos < 1.5 {
                let _ = self
                    .mpv
                    .command("seek", &[&seek_target.to_string(), "absolute"]);
                self.pending_seek = None;
            }
        }

        if let Some(idx) = self.playlist.current_index {
            let eof = self
                .mpv
                .get_property::<bool>("eof-reached")
                .unwrap_or(false);
            if eof {
                if let Some(path) = self.playlist.items.get(idx).cloned() {
                    let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
                    self.config.update_timestamp(&path, dur, dur);
                }
                if idx + 1 < self.playlist.items.len() {
                    self.play_index(idx + 1);
                } else {
                    self.stop_playback();
                }
                return;
            }

            if !self.player.is_paused {
                let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
                let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
                if dur > 0.0
                    && (pos - self.last_saved_pos).abs() >= 3.0
                    && let Some(path) = self.playlist.items.get(idx).cloned()
                {
                    self.config.update_timestamp(&path, pos, dur);
                    self.last_saved_pos = pos;
                }
            }
        }
    }

    fn handle_global_keyboard(&mut self, ui: &mut egui::Ui) {
        self.fs_overlay.handle_keyboard(ui);
        if !self.fs_overlay.active && !self.explorer.search.active && !self.explorer.is_renaming()
        {
            self.fullscreen.handle_keyboard(ui);
        }

        let in_expanded_view = self.fullscreen.mode != ViewMode::Normal;

        if !ui.ctx().egui_wants_keyboard_input() {
            ui.input_mut(|i| {
                if i.consume_key(egui::Modifiers::NONE, Key::Space) {
                    self.handle_control_action(ControlAction::TogglePause);
                }

                if !in_expanded_view {
                    if i.consume_key(egui::Modifiers::SHIFT, Key::Tab) {
                        self.active_pane = self.active_pane.prev();
                    } else if i.consume_key(egui::Modifiers::NONE, Key::Tab) {
                        self.active_pane = self.active_pane.next();
                    }
                }
            });
        }

        if in_expanded_view {
            if self.pl_overlay.visible && self.fs_controls.controls_visible {
                let act = ui.input_mut(|i| { if i.modifiers.ctrl && i.key_pressed(egui::Key::Z) { self.playlist.undo(); } self.playlist.handle_keyboard(i) });
                if let Some(a) = act {
                    self.handle_playlist_action(a);
                }
            }
            return;
        }

        match self.active_pane {
            ActivePane::Playlist => {
                let act = ui.input_mut(|i| self.playlist.handle_keyboard(i));
                if let Some(a) = act {
                    self.handle_playlist_action(a);
                }
            }
            ActivePane::Explorer => {
                let added = ui.input_mut(|i| self.explorer.handle_keyboard(i, &mut self.config));
                if let Some(paths) = added {
                    self.add_files_to_playlist(paths);
                }
            }
            ActivePane::Player | ActivePane::Other => {}
        }
    }
}

impl Drop for SparkPlayerApp {
    fn drop(&mut self) {
        self.save_current_timestamp();
        self.config
            .save_playlist(&self.playlist.items, self.playlist.selected_idx);
    }
}

impl eframe::App for SparkPlayerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if theme::is_noctalia_active() {
            setup_theme(ui.ctx());
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(400));
        }
        self.sync_playback_state();

        if self.playlist.current_index.is_some() && !self.player.is_paused {
            ui.ctx().request_repaint();
        }

        self.fs_overlay.sync_visuals(ui.ctx());
        if self.fs_overlay.active {
            ui.ctx().all_styles_mut(|s| {
                s.visuals.window_fill = s.visuals.window_fill.linear_multiply(0.65);
                s.visuals.panel_fill = s.visuals.panel_fill.linear_multiply(0.65);
                s.visuals.faint_bg_color = s.visuals.faint_bg_color.linear_multiply(0.65);
            });
        }
        self.handle_global_keyboard(ui);

        let is_playing = self.playlist.current_index.is_some()
            || !self
                .mpv
                .get_property::<String>("path")
                .unwrap_or_default()
                .is_empty();

        if self.fullscreen.mode != ViewMode::Normal {
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
                .show(ui, |ui| {
                    let screen_rect = ui.max_rect();
                let video_resp = ui.allocate_rect(screen_rect, egui::Sense::click());
                    if is_playing {
                        self.player.paint_playback(ui.ctx(), ui.painter(), screen_rect);
                    } else {
                        self.player.paint_mire(ui.ctx(), ui.painter(), screen_rect);
                    }

                    let current_title: String = self
                        .playlist
                        .current_index
                        .and_then(|idx| self.playlist.items.get(idx))
                        .and_then(|p| p.file_stem())
                        .map(|s| s.to_string_lossy().to_string())
                        .unwrap_or_default();

                    let preview_ts = if self.playlist.current_index.is_none() {
                        self.playlist
                            .items
                            .get(self.playlist.selected_idx)
                            .and_then(|p| self.config.get_timestamp(p))
                    } else {
                        None
                    };

                    let pl_action = self.pl_overlay.ui(
                        ui,
                        screen_rect,
                        self.fs_controls.controls_visible,
                        &mut self.playlist,
                        &self.lang,
                        &self.config,
                    );
                    if let Some(act) = pl_action {
                        self.handle_playlist_action(act);
                    }

                    let (ctrl_act, exit_fs, toggle_pl) = self.fs_controls.ui(
                        ui,
                        screen_rect,
                        &self.mpv,
                        &mut self.controls,
                        &current_title,
                        is_playing,
                        self.player.is_paused,
                        preview_ts,
                        self.pl_overlay.visible,
                        self.pl_overlay.last_hovered,
                        &self.lang,
                    );

                    if let Some(act) = ctrl_act {
                        self.handle_control_action(act);
                    }
                    if toggle_pl {
                        self.pl_overlay.visible = !self.pl_overlay.visible;
                    }
                    if exit_fs || video_resp.double_clicked() {
                    self.fullscreen.set_mode(ui.ctx(), ViewMode::Normal);
                }
                });
            return;
        }

        let active_stem = if is_playing {
            self.playlist
                .current_index
                .and_then(|idx| self.playlist.items.get(idx))
                .and_then(|p| p.file_stem())
                .map(|s| s.to_string_lossy().to_string())
                .or_else(|| {
                    let raw = self.mpv.get_property::<String>("path").unwrap_or_default();
                    std::path::Path::new(&raw)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                })
        } else {
            None
        };

        if let Some(MenuAction::Quit) =
            self.menu
                .ui(ui, &mut self.lang, &mut self.config, active_stem.as_deref())
        {
            ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
        }

        let central_bg = if self.fs_overlay.active {
            Color32::TRANSPARENT
        } else {
            bg_dark()
        };

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(central_bg).inner_margin(10.0))
            .show(ui, |ui| {
                if self.fs_overlay.active {
                    self.fs_overlay.paint_background_video(
                        ui.painter(),
                        ui.ctx(),
                        &mut self.player,
                        ui.max_rect(),
                        is_playing,
                    );
                }

                let avail = ui.available_size();
            let left_w = ((avail.x - 10.0) * 0.5).floor();
            let right_w = (avail.x - left_w - 10.0).max(200.0);
            let top_h = ((avail.y - 10.0) * 0.5).floor();
            let bot_h = (avail.y - top_h - 10.0).max(100.0);

                let is_dragging_files = !self.explorer.dragged_files.is_empty();

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);

                        ui.allocate_ui(Vec2::new(left_w, top_h), |ui| {
                            let (clicked, action, dropped) = self.playlist.ui(
                                ui,
                                self.active_pane == ActivePane::Playlist,
                                &self.lang,
                                is_dragging_files,
                                &self.config,
                            );
                            if clicked {
                                self.active_pane = ActivePane::Playlist;
                            }
                            if dropped {
                                let files = std::mem::take(&mut self.explorer.dragged_files);
                                self.add_files_to_playlist(files);
                            }
                            if let Some(act) = action {
                                self.handle_playlist_action(act);
                            }
                        });

                        ui.allocate_ui(Vec2::new(left_w, bot_h), |ui| {
                            let (clicked, added_files, play_direct) = self.explorer.ui(
                                ui,
                                self.active_pane == ActivePane::Explorer,
                                &self.playlist.items,
                                &self.lang,
                                &mut self.config,
                            );
                            if clicked {
                                self.active_pane = ActivePane::Explorer;
                            }
                            if let Some(paths) = added_files {
                                self.add_files_to_playlist(paths);
                            }
                            if let Some(path) = play_direct {
                                self.play_direct_file(path);
                            }
                        });
                    });

                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing = Vec2::new(10.0, 10.0);

                        ui.allocate_ui(Vec2::new(right_w, top_h), |ui| {
                            let player_rect = ui.max_rect();
                            let player_drop_hover = is_dragging_files
                                && ui.input(|i| {
                                    i.pointer
                                        .hover_pos()
                                        .is_some_and(|pos| player_rect.contains(pos))
                                });
                            if player_drop_hover && ui.input(|i| i.pointer.primary_released()) {
                                let files = std::mem::take(&mut self.explorer.dragged_files);
                                if let Some(first) = files.into_iter().next() {
                                    self.play_direct_file(first);
                                }
                            }

                            let is_player_sel = self.active_pane == ActivePane::Player || player_drop_hover;
                    let p_border_col = if is_player_sel { accent_green() } else { border_inactive() };
                    let p_border_w = if is_player_sel { 1.5 } else { 1.0 };
                    let p_fill = ui.style().visuals.window_fill;
                    let frame_resp = egui::Frame::new()
                        .fill(p_fill)
                        .stroke(egui::Stroke::new(p_border_w, p_border_col))
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(Vec2::new(10.0, 8.0))
                        .show(ui, |ui| {
                                    let preview_ts = if self.playlist.current_index.is_none() {
                                        self.playlist
                                            .items
                                            .get(self.playlist.selected_idx)
                                            .and_then(|p| self.config.get_timestamp(p))
                                    } else {
                                        None
                                    };

                                    let video_h = (ui.available_height() - 78.0).max(40.0);
                                    ui.allocate_ui(
                                        Vec2::new(ui.available_width(), video_h),
                                        |ui| {
                                            if !self.fs_overlay.active && self.player.ui(ui, is_playing) {
                                    self.fullscreen.set_mode(ui.ctx(), ViewMode::Fullscreen);
                                }
                                        },
                                    );

                                    ui.add_space(4.0);

                                    if let Some(act) = self.controls.ui(
                                        ui,
                                        &self.mpv,
                                        is_playing,
                                        self.player.is_paused,
                                        preview_ts,
                                    ) {
                                        self.handle_control_action(act);
                                    }
                                });
                    let p_rect = frame_resp.response.rect;
                    let clicked = ui.input(|i| {
                        (!crate::menu::is_menu_blocking_clicks() && i.pointer.primary_clicked())
                            && i.pointer.interact_pos().map_or(false, |pos| p_rect.contains(pos))
                    });
                    if clicked {
                        self.active_pane = ActivePane::Player;
                    }
                        });

                        ui.allocate_ui(Vec2::new(right_w, ui.available_height().max(40.0)), |ui| {
                        ui.set_max_size(ui.available_size());
                            let clicked = self.other.ui(
                                ui,
                                &self.mpv,
                                self.active_pane == ActivePane::Other,
                                &self.lang,
                            );
                            if clicked {
                                self.active_pane = ActivePane::Other;
                            }
                        });
                    });
                });
            });
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1280.0, 760.0])
            .with_min_inner_size([840.0, 520.0])
            .with_title("SPARK-MPV"),
        renderer: eframe::Renderer::Glow,
        multisampling: 0,
        ..Default::default()
    };

    eframe::run_native(
        "SPARK-MPV",
        options,
        Box::new(|cc| Ok(Box::new(SparkPlayerApp::new(cc)))),
    )
}
