#![allow(dead_code)]
pub mod theme;
pub use theme::*;

mod cleanup;
mod config;
mod controls;
mod detect;
mod explorer;
mod fullscreen;
mod fullscreen_control;
mod fullscreen_overlay;
mod inhibit;
mod instance;
mod lang;
mod library;
mod menu;
mod mpris;
mod osd;
mod other;
mod player;
mod playlist;
mod playlist_overlay;
mod preview;
mod search;
mod skip;
mod vu_meter;
#[cfg(target_os = "linux")]
mod wayland_dnd;
#[cfg(target_os = "linux")]
mod wayland_pip;

use config::AppConfig;
use controls::{ControlAction, ControlsPane};
use explorer::ExplorerPane;
use fullscreen::{FullscreenKeyAction, FullscreenState, ViewMode};
use fullscreen_control::FullscreenControls;
use fullscreen_overlay::FullscreenOverlay;
use lang::LangManager;
use menu::{MenuAction, MenuBar, UiLayout};
use mpris::{ArtPalette, MprisCommand, MprisPlaybackStatus, MprisService, MprisSnapshot};
use other::OtherPane;
use player::PlayerPane;
use playlist::{PlaylistAction, PlaylistPane};
use playlist_overlay::PlaylistOverlay;
use preview::TimelinePreview;
use skip::SkipManager;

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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClassicSidePanel {
    None,
    Playlist,
    Explorer,
}

struct OsdMessage {
    text: String,
    bar_ratio: Option<f32>,
    accent: Color32,
    shown_at: std::time::Instant,
}

struct BgPlaylistState {
    items: Vec<PathBuf>,
    items_hash: u64,
    current_index: Option<usize>,
    current_path: Option<PathBuf>,
    shuffle: bool,
    next_index: Option<usize>,
    skip_active: bool,
    skip_ranges: Vec<(f64, f64)>,
    skip_bypass: Option<(f64, f64)>,
    skip_bypass_seen_inside: bool,
    skip_bypass_cleared: bool,
    last_skip_at: Option<std::time::Instant>,
    pending_skip_osd: Option<&'static str>,
    last_switch_at: std::time::Instant,
    pending_advance: Option<(usize, PathBuf)>,
    pending_stop: bool,
    pending_quit: bool,
    quit_at_file_end: bool,
    quit_at_playlist_end: bool,
    quit_at_time: Option<(u8, u8)>,
    quit_skip_min: Option<(i32, i32)>,
    cleared_paths: Vec<PathBuf>,
    pending_ipc_sync: Option<(usize, PathBuf, std::time::Instant)>,
    pending_ipc_focus: bool,
    shutdown: bool,
}

enum BgTrackEnd {
    Load(PathBuf),
    Stop,
    Quit,
}

fn bg_finish_track(state: &mut BgPlaylistState, cur_idx: usize) -> BgTrackEnd {
    if let Some(finished) = state
        .current_path
        .clone()
        .or_else(|| state.items.get(cur_idx).cloned())
    {
        state.cleared_paths.push(finished);
    }
    state.skip_ranges.clear();
    state.last_skip_at = None;

    if state.quit_at_file_end {
        state.current_index = None;
        state.current_path = None;
        state.next_index = None;
        state.pending_advance = None;
        state.pending_stop = false;
        state.pending_quit = true;
        state.last_switch_at = std::time::Instant::now();
        return BgTrackEnd::Quit;
    }

    if let Some(next_idx) =
        bg_pick_next_index(state.items.len(), cur_idx, state.shuffle, state.next_index)
    {
        let next_path = state.items[next_idx].clone();
        let following = bg_pick_next_index(state.items.len(), next_idx, state.shuffle, None);
        state.current_index = Some(next_idx);
        state.current_path = Some(next_path.clone());
        state.next_index = following;
        state.pending_advance = Some((next_idx, next_path.clone()));
        state.pending_stop = false;
        state.last_switch_at = std::time::Instant::now();
        BgTrackEnd::Load(next_path)
    } else if state.quit_at_playlist_end {
        state.current_index = None;
        state.current_path = None;
        state.next_index = None;
        state.pending_advance = None;
        state.pending_stop = false;
        state.pending_quit = true;
        state.last_switch_at = std::time::Instant::now();
        BgTrackEnd::Quit
    } else {
        state.current_index = None;
        state.current_path = None;
        state.next_index = None;
        state.pending_advance = None;
        state.pending_stop = true;
        state.last_switch_at = std::time::Instant::now();
        BgTrackEnd::Stop
    }
}

fn bg_items_hash(items: &[PathBuf]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    items.hash(&mut h);
    h.finish()
}

fn bg_pick_next_index(
    len: usize,
    current: usize,
    shuffle: bool,
    preselected: Option<usize>,
) -> Option<usize> {
    if len == 0 {
        return None;
    }
    if shuffle {
        if let Some(next) = preselected.filter(|&n| n < len && (len == 1 || n != current)) {
            Some(next)
        } else if len == 1 {
            Some(0)
        } else {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.subsec_nanos() as usize)
                .unwrap_or(0);
            let r = nanos % (len - 1);
            Some(if r >= current { r + 1 } else { r })
        }
    } else if current + 1 < len {
        Some(current + 1)
    } else {
        None
    }
}

pub struct SparkPlayerApp {
    mpv: Arc<Mpv>,
    inhibitor: Arc<inhibit::Inhibitor>,
    _instance_lock: Option<instance::InstanceLock>,
    bg_playlist: Arc<std::sync::Mutex<BgPlaylistState>>,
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
    pending_start_reset: Option<(PathBuf, std::time::Instant)>,
    last_saved_pos: f64,
    osd: Option<OsdMessage>,
    seek_dir: i8,
    seek_streak: u32,
    last_seek_at: Option<std::time::Instant>,
    mpris: MprisService,
    mpris_track_seq: u64,
    mpris_last_path: String,
    classic_side: ClassicSidePanel,
    skip: SkipManager,
    fs_return_layout: UiLayout,
    last_classic_video_rect: Option<egui::Rect>,
    pending_video_click_at: Option<std::time::Instant>,
    timeline_preview: TimelinePreview,
    cleanup: cleanup::CleanupWindow,
    _ipc_server: Option<instance::IpcServer>,
    pending_dropped_files: Vec<PathBuf>,
    last_playlist_rect: Option<egui::Rect>,
    last_player_rect: Option<egui::Rect>,
    pip_active: bool,
    pip_prev_size: Option<Vec2>,
    pip_return_layout: UiLayout,
    pip_return_fs: bool,
    fs_return_to_pip: bool,
    #[cfg(target_os = "linux")]
    wayland_dnd: Option<wayland_dnd::WaylandDnd>,
    #[cfg(target_os = "linux")]
    wayland_pip: Option<wayland_pip::WaylandPipSession>,
    #[cfg(target_os = "linux")]
    pip_pending_start: Option<(i32, i32, std::time::Instant)>,
}

impl SparkPlayerApp {
    pub fn new(
        cc: &eframe::CreationContext<'_>,
        cli: CliArgs,
        instance_lock: Option<instance::InstanceLock>,
    ) -> Self {
        #[cfg(target_os = "linux")]
        let wdnd = wayland_dnd::WaylandDnd::from_creation_context(cc);
        let mut app = Self::new_from_parts(
            cc.get_proc_address.clone(),
            cc.egui_ctx.clone(),
            cli,
            instance_lock,
        );
        #[cfg(target_os = "linux")]
        { app.wayland_dnd = wdnd; }
        app
    }

    pub fn new_from_parts(
        get_proc_address: Option<player::GetProcAddrArc>,
        egui_ctx: egui::Context,
        cli: CliArgs,
        instance_lock: Option<instance::InstanceLock>,
    ) -> Self {
        let config = AppConfig::load();
        set_active_theme(&config.theme);
        setup_theme(&egui_ctx);
        let lang = LangManager::new(&config.language);

        let mpv = Mpv::with_initializer(|init| {
            init.set_property("vo", "libmpv")?;
            init.set_property("hwdec", "auto-copy")?;
            init.set_property("keep-open", "yes")?;
            init.set_property("hr-seek", "yes")?;
            Ok(())
        })
        .expect("Failed to initialize libmpv");
        let mpv = Arc::new(mpv);

        let controls = ControlsPane::new();
        let _ = mpv.set_property("volume", controls.volume as i64);

        let player = PlayerPane::new_from_parts(get_proc_address, egui_ctx.clone(), Arc::clone(&mpv));
        let start_dir = cli
            .initial_dir
            .clone()
            .unwrap_or_else(|| config.last_dir.clone());
        let explorer = ExplorerPane::new(Some(start_dir), config.filter_audio, config.filter_video);
        let mut playlist = PlaylistPane::new();
        let (saved_items, saved_sel) = AppConfig::load_playlist();
        playlist.items = saved_items;
        playlist.selected_idx = saved_sel.min(playlist.items.len().saturating_sub(1));
        playlist.focus_selected();

        let saved_pl_open = menu::load_playlist_open();
        let mut pl_overlay = PlaylistOverlay::new();
        pl_overlay.visible = saved_pl_open;
        let initial_active_pane = if !playlist.items.is_empty() {
            ActivePane::Playlist
        } else {
            ActivePane::Explorer
        };

        let menu = MenuBar::new();
        let initial_layout = menu.layout;

        let init_items_hash = bg_items_hash(&playlist.items);
        let inhibitor = Arc::new(inhibit::Inhibitor::start());
        let bg_playlist = Arc::new(std::sync::Mutex::new(BgPlaylistState {
            items: playlist.items.clone(),
            items_hash: init_items_hash,
            current_index: None,
            current_path: None,
            shuffle: playlist.shuffle,
            next_index: None,
            skip_active: false,
            skip_ranges: Vec::new(),
            skip_bypass: None,
            skip_bypass_seen_inside: false,
            skip_bypass_cleared: false,
            last_skip_at: None,
            pending_skip_osd: None,
            last_switch_at: std::time::Instant::now(),
            pending_advance: None,
            pending_stop: false,
            pending_quit: false,
            quit_at_file_end: false,
            quit_at_playlist_end: false,
            quit_at_time: None,
            quit_skip_min: None,
            cleared_paths: Vec::new(),
            pending_ipc_sync: None,
            pending_ipc_focus: false,
            shutdown: false,
        }));

        {
            let mpv_bg = Arc::clone(&mpv);
            let inhib_bg = Arc::clone(&inhibitor);
            let bg_state = Arc::clone(&bg_playlist);
            let ctx_bg = egui_ctx.clone();
            std::thread::spawn(move || {
                enum BgAction {
                    None,
                    Seek(f64),
                    Load(PathBuf),
                    Stop,
                    Quit,
                }

                loop {
                    std::thread::sleep(std::time::Duration::from_millis(250));

                    // Keep screensaver/sleep inhibited strictly while actively playing (unpaused).
                    let idle = mpv_bg.get_property::<bool>("idle-active").unwrap_or(true);
                    let eof_now = mpv_bg.get_property::<bool>("eof-reached").unwrap_or(false);
                    let paused_now = mpv_bg.get_property::<bool>("pause").unwrap_or(true);
                    inhib_bg.set_active(!idle && !eof_now && !paused_now);

                    let now_hm = osd::local_hour_min();
                    let (check_skip, can_check, timer_hit) = {
                        let Ok(mut state) = bg_state.lock() else {
                            break;
                        };
                        if state.shutdown {
                            break;
                        }
                        if state.quit_skip_min.is_some_and(|sm| sm != now_hm) {
                            state.quit_skip_min = None;
                        }
                        let hit = if let Some((th, tm)) = state.quit_at_time
                            && state.quit_skip_min.is_none()
                            && now_hm == (th as i32, tm as i32)
                        {
                            state.quit_at_time = None;
                            state.pending_quit = true;
                            true
                        } else {
                            false
                        };
                        let ready = state.current_index.is_some()
                            && state.last_switch_at.elapsed().as_millis() >= 600;
                        let cs = ready
                            && state.skip_active
                            && !state.skip_ranges.is_empty()
                            && state
                                .last_skip_at
                                .is_none_or(|t| t.elapsed().as_millis() >= 1500);
                        (cs, ready, hit)
                    };

                    if timer_hit {
                        inhib_bg.set_active(false);
                        let _ = mpv_bg.command("stop", &[]);
                        let _ = mpv_bg.set_property("start", "none");
                        let _ = mpv_bg.set_property("pause", false);
                        ctx_bg.send_viewport_cmd(egui::ViewportCommand::Close);
                        ctx_bg.request_repaint();
                        std::thread::sleep(std::time::Duration::from_millis(600));
                        let still_alive = bg_state.lock().map(|s| !s.shutdown).unwrap_or(false);
                        if still_alive {
                            std::process::exit(0);
                        }
                        break;
                    }

                    if !can_check {
                        continue;
                    }

                    let eof = mpv_bg
                        .get_property::<bool>("eof-reached")
                        .unwrap_or(false);

                    let mut bg_action = BgAction::None;

                    if eof {
                        let raw_path = mpv_bg.get_property::<String>("path").unwrap_or_default();
                        let Ok(mut state) = bg_state.lock() else {
                            break;
                        };
                        if state.shutdown {
                            break;
                        }
                        let Some(cur_idx) = state.current_index else {
                            continue;
                        };
                        if state.last_switch_at.elapsed().as_millis() < 600 {
                            continue;
                        }
                        if let Some(ref cp) = state.current_path
                            && !raw_path.is_empty()
                        {
                            let real_mpv =
                                detect::resolve_real_path(std::path::Path::new(&raw_path));
                            let real_cur = detect::resolve_real_path(cp);
                            if real_mpv != real_cur {
                                continue;
                            }
                        }

                        bg_action = match bg_finish_track(&mut state, cur_idx) {
                            BgTrackEnd::Load(p) => BgAction::Load(p),
                            BgTrackEnd::Stop => BgAction::Stop,
                            BgTrackEnd::Quit => BgAction::Quit,
                        };
                    } else if check_skip {
                        let paused = mpv_bg.get_property::<bool>("pause").unwrap_or(true);
                        if !paused {
                            let dur = mpv_bg.get_property::<f64>("duration").unwrap_or(0.0);
                            if dur > 0.0 {
                                let pos = mpv_bg.get_property::<f64>("time-pos").unwrap_or(0.0);
                                let raw_path =
                                    mpv_bg.get_property::<String>("path").unwrap_or_default();
                                let Ok(mut state) = bg_state.lock() else {
                                    break;
                                };
                                if state.shutdown {
                                    break;
                                }
                                let Some(cur_idx) = state.current_index else {
                                    continue;
                                };
                                if !state.skip_active
                                    || state.last_switch_at.elapsed().as_millis() < 600
                                    || state
                                        .last_skip_at
                                        .is_some_and(|t| t.elapsed().as_millis() < 1500)
                                {
                                    continue;
                                }
                                if let Some(ref cp) = state.current_path
                                    && !raw_path.is_empty()
                                {
                                    let real_mpv =
                                        detect::resolve_real_path(std::path::Path::new(&raw_path));
                                    let real_cur = detect::resolve_real_path(cp);
                                    if real_mpv != real_cur {
                                        continue;
                                    }
                                }
                                let valid: Vec<(f64, f64)> = state
                                    .skip_ranges
                                    .iter()
                                    .copied()
                                    .filter(|&(s, e)| e - s >= 0.5)
                                    .collect();
                                if let Some((bs, be)) = state.skip_bypass {
                                    let inside_bypass =
                                        pos >= (bs - 0.5).max(0.0) && pos <= be + 0.5;
                                    if inside_bypass {
                                        state.skip_bypass_seen_inside = true;
                                    } else if state.skip_bypass_seen_inside {
                                        state.skip_bypass = None;
                                        state.skip_bypass_seen_inside = false;
                                        state.skip_bypass_cleared = true;
                                    }
                                }
                                let valid_total = valid.len();
                                let hit = valid
                                    .into_iter()
                                    .enumerate()
                                    .find(|&(_, (s, e))| {
                                        if let Some((bs, be)) = state.skip_bypass
                                            && (bs - s).abs() < 0.25
                                            && (be - e).abs() < 0.25
                                        {
                                            return false;
                                        }
                                        pos >= s && pos < e - 0.15
                                    })
                                    .map(|(idx, (_, e))| (e, skip::skip_label_key(idx, valid_total)));
                                if let Some((end_t, label_key)) = hit {
                                    if end_t >= dur - 0.1 {
                                        bg_action = match bg_finish_track(&mut state, cur_idx) {
                                            BgTrackEnd::Load(p) => BgAction::Load(p),
                                            BgTrackEnd::Stop => BgAction::Stop,
                                            BgTrackEnd::Quit => BgAction::Quit,
                                        };
                                    } else {
                                        state.last_skip_at = Some(std::time::Instant::now());
                                        state.pending_skip_osd = Some(label_key);
                                        bg_action = BgAction::Seek(end_t);
                                    }
                                }
                            }
                        }
                    }

                    match bg_action {
                        BgAction::Seek(target) => {
                            if mpv_bg.set_property("time-pos", target).is_err() {
                                let arg = format!("{target:.3}");
                                let _ = mpv_bg.command("seek", &[arg.as_str(), "absolute+exact"]);
                            }
                            ctx_bg.request_repaint();
                        }
                        BgAction::Load(next_path) => {
                            inhib_bg.set_active(true);
                            let _ = mpv_bg.set_property("start", "none");
                            let _ = mpv_bg.command(
                                "loadfile",
                                &[&next_path.to_string_lossy(), "replace"],
                            );
                            let _ = mpv_bg.set_property("pause", false);
                            ctx_bg.request_repaint();
                        }
                        BgAction::Stop => {
                            inhib_bg.set_active(false);
                            let _ = mpv_bg.command("stop", &[]);
                            let _ = mpv_bg.set_property("start", "none");
                            let _ = mpv_bg.set_property("pause", false);
                            ctx_bg.request_repaint();
                        }
                        BgAction::Quit => {
                            inhib_bg.set_active(false);
                            let _ = mpv_bg.command("stop", &[]);
                            let _ = mpv_bg.set_property("start", "none");
                            let _ = mpv_bg.set_property("pause", false);
                            ctx_bg.send_viewport_cmd(egui::ViewportCommand::Close);
                            ctx_bg.request_repaint();
                            std::thread::sleep(std::time::Duration::from_millis(600));
                            let still_alive = bg_state.lock().map(|s| !s.shutdown).unwrap_or(false);
                            if still_alive {
                                std::process::exit(0);
                            }
                            break;
                        }
                        BgAction::None => {}
                    }
                }
            });
        }

        let ipc_server = {
            let mpv_ipc = Arc::clone(&mpv);
            let inhib_ipc = Arc::clone(&inhibitor);
            let bg_ipc = Arc::clone(&bg_playlist);
            let ctx_ipc = egui_ctx.clone();
            instance::IpcServer::start(move |cmd| {
                if cmd.files.is_empty() {
                    return;
                }
                let first_path = cmd.files[0].clone();
                let (start_idx, items_snapshot) = {
                    let Ok(mut state) = bg_ipc.lock() else {
                        return;
                    };
                    let idx = if cmd.replace {
                        state.items = cmd.files;
                        0
                    } else {
                        let first_new = state.items.len();
                        for path in cmd.files {
                            if !state.items.contains(&path) {
                                state.items.push(path);
                            }
                        }
                        state
                            .items
                            .iter()
                            .position(|p| p == &first_path)
                            .unwrap_or(first_new.min(state.items.len().saturating_sub(1)))
                    };
                    state.items_hash = bg_items_hash(&state.items);
                    state.current_index = Some(idx);
                    state.current_path = Some(first_path.clone());
                    state.next_index = None;
                    state.pending_advance = None;
                    state.pending_stop = false;
                    state.pending_skip_osd = None;
                    state.skip_active = false;
                    state.skip_ranges.clear();
                    state.skip_bypass = None;
                    state.skip_bypass_seen_inside = false;
                    state.skip_bypass_cleared = false;
                    state.last_skip_at = None;
                    state.last_switch_at = std::time::Instant::now();
                    state.pending_ipc_sync =
                        Some((idx, first_path.clone(), std::time::Instant::now()));
                    state.pending_ipc_focus = true;
                    (idx, state.items.clone())
                };

                // Persist playlist and start playback immediately even if the window is off-screen.
                AppConfig::save_playlist_file(&items_snapshot, start_idx);
                inhib_ipc.set_active(true);
                let _ = mpv_ipc.set_property("start", "none");
                let _ = mpv_ipc.command("loadfile", &[&first_path.to_string_lossy(), "replace"]);
                let _ = mpv_ipc.set_property("pause", false);
                ctx_ipc.request_repaint();
            })
        };

        let mut app = Self {
            mpv,
            inhibitor,
            _instance_lock: instance_lock,
            bg_playlist,
            config,
            lang,
            menu,
            playlist,
            explorer,
            player,
            controls,
            other: OtherPane::new(),
            fullscreen: FullscreenState::new(),
            fs_controls: FullscreenControls::new(),
            fs_overlay: FullscreenOverlay::new(),
            pl_overlay,
            active_pane: initial_active_pane,
            pending_seek: None,
            pending_start_reset: None,
            last_saved_pos: -1.0,
            osd: None,
            seek_dir: 0,
            seek_streak: 0,
            last_seek_at: None,
            mpris: MprisService::start(),
            mpris_track_seq: 0,
            mpris_last_path: String::new(),
            classic_side: if saved_pl_open {
                ClassicSidePanel::Playlist
            } else {
                ClassicSidePanel::None
            },
            skip: SkipManager::load(),
            fs_return_layout: initial_layout,
            last_classic_video_rect: None,
            pending_video_click_at: None,
            timeline_preview: TimelinePreview::new(),
            cleanup: cleanup::CleanupWindow::new(),
            _ipc_server: ipc_server,
            pending_dropped_files: Vec::new(),
            last_playlist_rect: None,
            last_player_rect: None,
            pip_active: false,
            pip_prev_size: None,
            pip_return_layout: initial_layout,
            pip_return_fs: false,
            fs_return_to_pip: false,
            #[cfg(target_os = "linux")]
            wayland_dnd: None,
            #[cfg(target_os = "linux")]
            wayland_pip: None,
            #[cfg(target_os = "linux")]
            pip_pending_start: None,
        };

        if !cli.files.is_empty() {
            let start_idx = if cli.append {
                let first_new = app.playlist.items.len();
                let first_path = cli.files[0].clone();
                for path in cli.files {
                    if !app.playlist.items.contains(&path) {
                        app.playlist.items.push(path);
                    }
                }
                app.playlist
                    .items
                    .iter()
                    .position(|p| p == &first_path)
                    .unwrap_or(first_new.min(app.playlist.items.len().saturating_sub(1)))
            } else {
                app.playlist.items = cli.files;
                0
            };
            app.playlist.selected_idx = start_idx;
            app.config
                .save_playlist(&app.playlist.items, app.playlist.selected_idx);
            app.play_index(start_idx);
        } else if !app.playlist.items.is_empty() {
            let idx = app
                .playlist
                .selected_idx
                .min(app.playlist.items.len() - 1);
            app.load_index_paused(idx);
        }

        app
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

    pub(crate) fn extract_series_stem(path: &std::path::Path) -> String {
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

    pub(crate) fn is_similar_title(stem_a: &str, stem_b: &str) -> bool {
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
            let eof = self
                .mpv
                .get_property::<bool>("eof-reached")
                .unwrap_or(false);
            if eof {
                self.config.clear_timestamp(&path);
                self.last_saved_pos = -1.0;
                return;
            }
            let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
            let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
            if dur > 0.0 && pos > 1.0 {
                self.config.update_timestamp(&path, pos, dur);
                self.last_saved_pos = pos;
            }
        }
    }

    fn play_index(&mut self, idx: usize) {
        self.play_index_impl(idx, true);
    }

    fn play_index_impl(&mut self, idx: usize, save_prev: bool) {
        if save_prev {
            self.save_current_timestamp();
        }
        if let Some(path) = self.playlist.items.get(idx).cloned() {
            self.playlist.current_index = Some(idx);
            self.playlist.selected_idx = idx;
            self.playlist.focus_selected();
            self.playlist.next_shuffle_idx = None;
            self.playlist.ensure_next_shuffle();
            self.config.save_playlist(&self.playlist.items, idx);
            self.skip.reset_skip_guard();
            self.skip.clear_bypass();
            self.skip.cancel_scan();
            let resume_pos = self
                .config
                .get_timestamp(&path)
                .filter(|t| t.pos > 1.0)
                .map(|t| t.pos);
            let own_dur = self
                .config
                .get_timestamp(&path)
                .map(|t| t.duration)
                .filter(|&d| d > 0.5);
            let start_check = resume_pos.unwrap_or(0.0);
            if let Some((skip_to, label_key)) =
                self.skip.peek_autoskip(&path, start_check, own_dur.unwrap_or(f64::INFINITY))
            {
                if let Some(real_dur) = own_dur
                    && skip_to >= real_dur - 0.1
                {
                    let _ = self.mpv.set_property("start", "none");
                    self.pending_start_reset = None;
                    self.config.clear_timestamp(&path);
                    if let Some(next_idx) = self.playlist.pick_next_index(idx) {
                        self.play_index_impl(next_idx, false);
                    } else {
                        self.stop_playback();
                    }
                    return;
                }
                let _ = self.mpv.set_property("start", format!("{skip_to:.3}"));
                self.pending_start_reset = Some((
                    detect::resolve_real_path(&path),
                    std::time::Instant::now(),
                ));
                self.pending_seek = None;
                self.last_saved_pos = skip_to;
                self.show_osd(
                    format!("⏭ {}", self.lang.entry(label_key).label),
                    None,
                    accent_orange(),
                );
            } else {
                let _ = self.mpv.set_property("start", "none");
                self.pending_start_reset = None;
                self.pending_seek = resume_pos;
                self.last_saved_pos = -1.0;
            }
            let _ = self
                .mpv
                .command("loadfile", &[&path.to_string_lossy(), "replace"]);
            let _ = self.mpv.set_property("pause", false);
            self.player.is_paused = false;
            self.push_bg_playlist_state(true);
        }
    }

    fn play_direct_file(&mut self, path: PathBuf) {
        self.play_direct_files(vec![path]);
    }

    fn play_direct_files(&mut self, files: Vec<PathBuf>) {
        let Some(first_path) = files.first().cloned() else {
            return;
        };
        let first_new = self.playlist.items.len();
        for path in files {
            if !self.playlist.items.contains(&path) {
                self.playlist.items.push(path);
            }
        }
        let idx = self
            .playlist
            .items
            .iter()
            .position(|p| p == &first_path)
            .unwrap_or(first_new.min(self.playlist.items.len().saturating_sub(1)));
        self.playlist.selected_idx = idx;
        self.config.save_playlist(&self.playlist.items, idx);
        self.play_index(idx);
    }

    fn stop_playback(&mut self) {
        let stop_path = self
            .current_media_path()
            .or_else(|| self.playlist.items.get(self.playlist.selected_idx).cloned());
        if let Some(path) = stop_path {
            self.config.clear_timestamp(&path);
            let real = detect::resolve_real_path(&path);
            if real != path {
                self.config.clear_timestamp(&real);
            }
        }
        let _ = self.mpv.command("stop", &[]);
        let _ = self.mpv.set_property("start", "none");
        let _ = self.mpv.set_property("pause", false);
        self.pending_start_reset = None;
        self.skip.cancel_scan();
        self.skip.reset_skip_guard();
        self.skip.clear_bypass();
        self.playlist.current_index = None;
        self.player.is_paused = false;
        self.pending_seek = None;
        self.last_saved_pos = -1.0;
        self.push_bg_playlist_state(true);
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
                    if let Some(next_idx) = self.playlist.pick_next_index(c) {
                        self.play_index(next_idx);
                    }
                } else if !self.playlist.items.is_empty() {
                    if self.playlist.shuffle {
                        self.playlist.ensure_next_shuffle();
                        if let Some(idx) = self
                            .playlist
                            .next_shuffle_idx
                            .or_else(|| self.playlist.pick_random_index(None))
                        {
                            self.play_index(idx);
                        }
                    } else {
                        self.play_index(
                            self.playlist
                                .selected_idx
                                .min(self.playlist.items.len() - 1),
                        );
                    }
                }
            }
            ControlAction::PrevChapter => self.jump_relative_chapter(-1),
            ControlAction::NextChapter => self.jump_relative_chapter(1),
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

    fn current_media_path(&self) -> Option<PathBuf> {
        if let Some(idx) = self.playlist.current_index
            && let Some(p) = self.playlist.items.get(idx)
        {
            return Some(p.clone());
        }
        let raw = self.mpv.get_property::<String>("path").unwrap_or_default();
        if raw.is_empty() {
            None
        } else {
            Some(detect::resolve_real_path(std::path::Path::new(&raw)))
        }
    }

    fn bar_preview_path(&self) -> Option<PathBuf> {
        self.current_media_path()
            .or_else(|| self.playlist.items.get(self.playlist.selected_idx).cloned())
    }

    fn seek_exact(&self, target: f64) {
        let t = target.max(0.0);
        if self.mpv.set_property("time-pos", t).is_err() {
            let arg = format!("{t:.3}");
            let _ = self.mpv.command("seek", &[arg.as_str(), "absolute+exact"]);
        }
    }

    fn skip_preview_duration(
        &self,
        path: Option<&std::path::Path>,
        skip_ranges: &[(f64, f64)],
    ) -> f64 {
        if skip_ranges.is_empty() {
            return 0.0;
        }
        let Some(p) = path else {
            return 0.0;
        };
        if let Some(ts) = self.config.get_timestamp(p)
            && ts.duration > 0.5
        {
            return ts.duration;
        }
        let ref_dur = self.skip.reference_duration(Some(p));
        if ref_dur > 0.5 {
            return ref_dur;
        }
        let target_stem = Self::extract_series_stem(p);
        if !target_stem.is_empty() {
            let mut best = 0.0_f64;
            for (k, ts) in &self.config.timestamps {
                if ts.duration > best {
                    let cand_stem = Self::extract_series_stem(std::path::Path::new(k));
                    if !cand_stem.is_empty() && Self::is_similar_title(&target_stem, &cand_stem) {
                        best = ts.duration;
                    }
                }
            }
            if best > 0.5 {
                return best;
            }
        }
        skip_ranges
            .iter()
            .map(|(_, e)| *e)
            .fold(0.0_f64, f64::max)
    }

    fn handle_menu_action(&mut self, ctx: &egui::Context, menu_action: MenuAction) {
        match menu_action {
            MenuAction::Quit => {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            MenuAction::SetGrid => {
                self.menu.layout = UiLayout::SparkGrid;
                self.menu.layout.save();
                self.fs_return_to_pip = false;
                self.fs_overlay.set_active(ctx, false);
                self.fullscreen.set_mode(ctx, ViewMode::Normal);
            }
            MenuAction::SetWindowed => {
                self.menu.layout = UiLayout::Classic;
                self.menu.layout.save();
                self.fs_return_to_pip = false;
                self.fs_overlay.set_active(ctx, false);
                self.fullscreen.set_mode(ctx, ViewMode::Normal);
            }
            MenuAction::SetOverlay => {
                self.menu.layout = UiLayout::SparkGrid;
                self.fs_return_to_pip = false;
                self.fullscreen.set_mode(ctx, ViewMode::Normal);
                self.fs_overlay.set_active(ctx, true);
            }
            MenuAction::SetFullscreen => {
                self.fs_return_to_pip = false;
                self.fs_return_layout = self.menu.layout;
                self.fs_overlay.set_active(ctx, false);
                self.fullscreen.set_mode(ctx, ViewMode::Fullscreen);
            }
            MenuAction::OpenCleanup => {
                self.cleanup.open = true;
            }
        }
    }

    fn push_bg_playlist_state(&self, reset_switch_timer: bool) {
        let Ok(mut state) = self.bg_playlist.lock() else {
            return;
        };
        let hash = bg_items_hash(&self.playlist.items);
        let cur_idx = self.playlist.current_index;
        let cur_path = cur_idx.and_then(|i| self.playlist.items.get(i).cloned());
        let next_idx = cur_idx.and_then(|c| {
            bg_pick_next_index(
                self.playlist.items.len(),
                c,
                self.playlist.shuffle,
                self.playlist.next_shuffle_idx,
            )
        });
        let eff_skip_active = self.skip.active && !self.skip.open;
        let eff_ranges: Vec<(f64, f64)> = if eff_skip_active && cur_path.is_some() {
            self.skip.effective_ranges(cur_path.as_deref())
        } else {
            Vec::new()
        };
        let bypass = self.skip.bypass_range();
        let quit_time = self
            .menu
            .auto_quit
            .quit_target()
            .map(|qt| (qt.hour, qt.minute));
        let bypass_changed = state.skip_bypass != bypass;
        let changed = reset_switch_timer
            || state.items_hash != hash
            || state.current_index != cur_idx
            || state.shuffle != self.playlist.shuffle
            || state.next_index != next_idx
            || state.skip_active != eff_skip_active
            || state.skip_ranges != eff_ranges
            || bypass_changed
            || state.quit_at_file_end != self.menu.auto_quit.at_file_end
            || state.quit_at_playlist_end != self.menu.auto_quit.at_playlist_end
            || state.quit_at_time != quit_time
            || state.quit_skip_min != self.menu.auto_quit.skip_current_min;
        if !changed {
            return;
        }
        if state.items_hash != hash {
            state.items = self.playlist.items.clone();
            state.items_hash = hash;
        }
        state.current_index = cur_idx;
        state.current_path = cur_path;
        state.shuffle = self.playlist.shuffle;
        state.next_index = next_idx;
        state.skip_active = eff_skip_active;
        state.skip_ranges = eff_ranges;
        if bypass_changed {
            state.skip_bypass = bypass;
            state.skip_bypass_seen_inside = false;
            state.skip_bypass_cleared = false;
            state.last_skip_at = None;
        }
        state.quit_at_file_end = self.menu.auto_quit.at_file_end;
        state.quit_at_playlist_end = self.menu.auto_quit.at_playlist_end;
        state.quit_at_time = quit_time;
        state.quit_skip_min = self.menu.auto_quit.skip_current_min;
        if reset_switch_timer {
            state.pending_advance = None;
            state.pending_stop = false;
            state.pending_skip_osd = None;
            state.skip_bypass = None;
            state.skip_bypass_seen_inside = false;
            state.skip_bypass_cleared = false;
            state.last_skip_at = None;
            state.last_switch_at = std::time::Instant::now();
        }
    }

    fn sync_bg_playlist_state(&mut self, ctx: Option<&egui::Context>) -> bool {
        let now_hm = osd::local_hour_min();
        if self
            .menu
            .auto_quit
            .skip_current_min
            .is_some_and(|sm| sm != now_hm)
        {
            self.menu.auto_quit.skip_current_min = None;
        }

        let (
            cleared,
            pending_adv,
            pending_stop,
            pending_quit,
            pending_skip_osd,
            skip_bypass_cleared,
            bg_next,
            ipc_sync,
            ipc_focus,
            ipc_items,
        ) = {
            let Ok(mut state) = self.bg_playlist.lock() else {
                return false;
            };
            let cleared = std::mem::take(&mut state.cleared_paths);
            let pending_adv = state.pending_advance.take();
            let pending_stop = std::mem::take(&mut state.pending_stop);
            let pending_quit = std::mem::take(&mut state.pending_quit);
            let pending_skip_osd = state.pending_skip_osd.take();
            let skip_bypass_cleared = std::mem::take(&mut state.skip_bypass_cleared);
            let bg_next = state.next_index;
            let ipc_sync = state.pending_ipc_sync.take();
            let ipc_focus = std::mem::take(&mut state.pending_ipc_focus);
            let ipc_items = if ipc_sync.is_some() {
                Some(state.items.clone())
            } else {
                None
            };
            (
                cleared,
                pending_adv,
                pending_stop,
                pending_quit,
                pending_skip_osd,
                skip_bypass_cleared,
                bg_next,
                ipc_sync,
                ipc_focus,
                ipc_items,
            )
        };

        if skip_bypass_cleared {
            self.skip.clear_bypass();
        }

        for p in cleared {
            self.config.clear_timestamp(&p);
            let real = detect::resolve_real_path(&p);
            if real != p {
                self.config.clear_timestamp(&real);
            }
        }

        if pending_quit {
            self.inhibitor.set_active(false);
            self.playlist.current_index = None;
            self.player.is_paused = false;
            self.pending_seek = None;
            self.pending_start_reset = None;
            self.skip.cancel_scan();
            self.skip.reset_skip_guard();
            self.skip.clear_bypass();
            return true;
        }

        if let Some(label_key) = pending_skip_osd {
            self.skip.reset_skip_guard();
            self.show_osd(
                format!("⏭ {}", self.lang.entry(label_key).label),
                None,
                accent_orange(),
            );
        }

        if let Some((idx, target_path, loaded_at)) = ipc_sync {
            if let Some(items) = ipc_items {
                self.playlist.items = items;
            }
            let resolved_idx = if self.playlist.items.get(idx) == Some(&target_path) {
                idx
            } else {
                self.playlist
                    .items
                    .iter()
                    .position(|p| p == &target_path)
                    .unwrap_or(idx.min(self.playlist.items.len().saturating_sub(1)))
            };
            self.playlist.current_index = Some(resolved_idx);
            self.playlist.selected_idx = resolved_idx;
            self.playlist.focus_selected();
            self.playlist.next_shuffle_idx = None;
            self.playlist.ensure_next_shuffle();
            self.player.is_paused = false;
            self.pending_start_reset = None;
            self.last_saved_pos = -1.0;
            self.pending_seek = if loaded_at.elapsed().as_millis() < 2000 {
                self.config
                    .get_timestamp(&target_path)
                    .filter(|t| t.pos > 1.0)
                    .map(|t| t.pos)
            } else {
                None
            };
            self.skip.reset_skip_guard();
            self.skip.clear_bypass();
            self.skip.cancel_scan();
            self.config.save_playlist(&self.playlist.items, resolved_idx);
        } else if pending_stop {
            self.pending_start_reset = None;
            self.skip.cancel_scan();
            self.skip.reset_skip_guard();
            self.skip.clear_bypass();
            self.playlist.current_index = None;
            self.player.is_paused = false;
            self.pending_seek = None;
            self.last_saved_pos = -1.0;
        } else if let Some((new_idx, new_path)) = pending_adv {
            let resolved_idx = if self.playlist.items.get(new_idx) == Some(&new_path) {
                Some(new_idx)
            } else {
                self.playlist.items.iter().position(|p| p == &new_path)
            };
            if let Some(idx) = resolved_idx {
                self.playlist.current_index = Some(idx);
                self.playlist.selected_idx = idx;
                self.playlist.focus_selected();
                self.playlist.next_shuffle_idx = if self.playlist.shuffle {
                    bg_next
                } else {
                    None
                };
                self.playlist.ensure_next_shuffle();
                self.config.save_playlist(&self.playlist.items, idx);
                self.player.is_paused = false;
                self.pending_seek = None;
                self.pending_start_reset = None;
                self.last_saved_pos = -1.0;
                self.skip.reset_skip_guard();
                self.skip.clear_bypass();
                self.skip.cancel_scan();
            }
        }

        if ipc_focus
            && let Some(ctx) = ctx
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            ctx.request_repaint();
        }

        self.push_bg_playlist_state(false);
        false
    }

    fn jump_to_chapter_entry(&mut self, entry: skip::SkipChapterEntry) {
        let accent = if let Some((s, e)) = entry.skip_range {
            self.skip.force_watch_range(s, e);
            accent_orange()
        } else {
            self.skip.clear_bypass();
            accent_purple()
        };
        self.pending_seek = None;
        self.seek_exact(entry.start);
        let _ = self.mpv.set_property("pause", false);
        self.player.is_paused = false;
        self.last_saved_pos = entry.start;
        self.push_bg_playlist_state(false);
        self.mpris
            .notify_seeked((entry.start.max(0.0) * 1_000_000.0) as i64);
        self.show_osd(
            format!(
                "▶ {} ({})",
                entry.format_label(&self.lang),
                ControlsPane::format_time(entry.start)
            ),
            None,
            accent,
        );
    }

    fn jump_relative_chapter(&mut self, dir: i32) {
        let Some(path) = self.current_media_path() else {
            return;
        };
        let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
        let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);

        enum UnifiedChapter {
            Native {
                start: f64,
                title: String,
                skip_range: Option<(f64, f64)>,
            },
            Skip(skip::SkipChapterEntry),
        }

        impl UnifiedChapter {
            fn start(&self) -> f64 {
                match self {
                    UnifiedChapter::Native { start, .. } => *start,
                    UnifiedChapter::Skip(e) => e.start,
                }
            }
        }

        let skip_ranges = self.skip.effective_ranges(Some(&path));
        let skip_chapters = skip::build_skip_chapters(&skip_ranges, dur);

        // Start from homemade chapters (including every skip zone with its force-watch range).
        let mut unified: Vec<UnifiedChapter> = skip_chapters
            .into_iter()
            .map(UnifiedChapter::Skip)
            .collect();

        // Merge native container chapters without ever dropping or hiding a skip-zone chapter.
        for ch in &self.other.chapters {
            let t = ch.time_sec.max(0.0);
            let hits_skip_start = unified.iter().any(|u| match u {
                UnifiedChapter::Skip(e) => e.is_skip_zone() && (e.start - t).abs() <= 0.5,
                _ => false,
            });
            if hits_skip_start {
                continue;
            }
            // Replace a non-skip homemade label sitting at the exact same timestamp with the native title.
            if let Some(pos_idx) = unified.iter().position(|u| match u {
                UnifiedChapter::Skip(e) => !e.is_skip_zone() && (e.start - t).abs() <= 0.5,
                _ => false,
            }) {
                let inside_skip = skip_ranges
                    .iter()
                    .copied()
                    .find(|&(s, e)| t >= (s - 0.15).max(0.0) && t < e - 0.35);
                unified[pos_idx] = UnifiedChapter::Native {
                    start: t,
                    title: ch.title.clone(),
                    skip_range: inside_skip,
                };
                continue;
            }
            // Avoid duplicate native chapters at identical timestamps.
            if unified.iter().any(|u| (u.start() - t).abs() <= 0.25) {
                continue;
            }
            let inside_skip = skip_ranges
                .iter()
                .copied()
                .find(|&(s, e)| t >= (s - 0.15).max(0.0) && t < e - 0.35);
            unified.push(UnifiedChapter::Native {
                start: t,
                title: ch.title.clone(),
                skip_range: inside_skip,
            });
        }

        unified.sort_by(|a, b| a.start().total_cmp(&b.start()));

        if unified.is_empty() {
            self.show_osd(self.lang.entry("No chapters").label, None, accent_orange());
            return;
        }

        // Always navigate strictly from the current chapter index to the exact start of prev/next chapter.
        let cur_idx = unified.iter().rposition(|c| c.start() <= pos + 0.5);
        let target_idx = if dir > 0 {
            match cur_idx {
                Some(i) if i + 1 < unified.len() => Some(i + 1),
                None => Some(0),
                _ => None,
            }
        } else {
            cur_idx.and_then(|i| i.checked_sub(1))
        };

        let Some(idx) = target_idx else {
            let msg = if dir > 0 {
                self.lang.entry("No next chapter").label
            } else {
                self.lang.entry("No previous chapter").label
            };
            self.show_osd(msg, None, accent_orange());
            return;
        };

        match &unified[idx] {
            UnifiedChapter::Skip(entry) => {
                self.jump_to_chapter_entry(*entry);
            }
            UnifiedChapter::Native {
                start,
                title,
                skip_range,
            } => {
                let t = *start;
                let accent = if let Some((s, e)) = *skip_range {
                    self.skip.force_watch_range(s, e);
                    accent_orange()
                } else {
                    self.skip.clear_bypass();
                    accent_purple()
                };
                self.pending_seek = None;
                self.seek_exact(t);
                let _ = self.mpv.set_property("pause", false);
                self.player.is_paused = false;
                self.last_saved_pos = t;
                self.push_bg_playlist_state(false);
                self.mpris.notify_seeked((t.max(0.0) * 1_000_000.0) as i64);
                let label = if title.trim().is_empty() {
                    ControlsPane::format_time(t)
                } else {
                    format!("{} ({})", title, ControlsPane::format_time(t))
                };
                self.show_osd(format!("▶ {}", label), None, accent);
            }
        }
    }

    /// Opens a playlist item in paused state on startup so the user can immediately
    /// scrub, preview keyframes, and generate/view skip chapters without auto-playing.
    fn load_index_paused(&mut self, idx: usize) {
        let Some(path) = self.playlist.items.get(idx).cloned() else {
            return;
        };
        if !path.is_file() {
            return;
        }
        self.playlist.current_index = Some(idx);
        self.playlist.selected_idx = idx;
        self.playlist.focus_selected();
        self.playlist.next_shuffle_idx = None;
        self.playlist.ensure_next_shuffle();
        self.skip.reset_skip_guard();
        self.skip.clear_bypass();
        self.skip.cancel_scan();
        let resume_pos = self
            .config
            .get_timestamp(&path)
            .filter(|t| t.pos > 1.0)
            .map(|t| t.pos);
        if let Some(pos) = resume_pos {
            let _ = self.mpv.set_property("start", format!("{pos:.3}"));
            self.pending_start_reset = Some((
                detect::resolve_real_path(&path),
                std::time::Instant::now(),
            ));
            self.last_saved_pos = pos;
        } else {
            let _ = self.mpv.set_property("start", "none");
            self.pending_start_reset = None;
            self.last_saved_pos = -1.0;
        }
        self.pending_seek = None;
        let _ = self.mpv.set_property("pause", true);
        let _ = self
            .mpv
            .command("loadfile", &[&path.to_string_lossy(), "replace"]);
        let _ = self.mpv.set_property("pause", true);
        self.player.is_paused = true;
        self.push_bg_playlist_state(true);
    }

    /// Handles an explicit click/drag on the seek bar: if the target lands inside an
    /// already-existing skip zone, bypass auto-skip for that specific zone so the user
    /// can watch it; zones created/detected afterwards remain active automatically.
    fn on_manual_seek(&mut self, new_pos: f64, skip_ranges: &[(f64, f64)]) {
        let target = new_pos.max(0.0);
        let hit_range = skip_ranges
            .iter()
            .copied()
            .find(|&(s, e)| e - s >= 0.5 && target >= (s - 0.15).max(0.0) && target < e);
        if let Some((s, e)) = hit_range {
            self.skip.force_watch_range(s, e);
        } else {
            self.skip.clear_bypass();
        }
        self.pending_seek = None;
        self.last_saved_pos = target;
        self.push_bg_playlist_state(false);
        self.mpris.notify_seeked((target * 1_000_000.0) as i64);
    }

    fn tick_pending_video_click(&mut self, ctx: &egui::Context) {
        let Some(clicked_at) = self.pending_video_click_at else {
            return;
        };
        const DOUBLE_CLICK_DELAY: std::time::Duration = std::time::Duration::from_millis(260);
        let elapsed = clicked_at.elapsed();
        if elapsed >= DOUBLE_CLICK_DELAY {
            self.pending_video_click_at = None;
            self.handle_control_action(ControlAction::TogglePause);
        } else {
            ctx.request_repaint_after(
                DOUBLE_CLICK_DELAY
                    .saturating_sub(elapsed)
                    .max(std::time::Duration::from_millis(10)),
            );
        }
    }

    fn handle_video_interaction(
        &mut self,
        ctx: &egui::Context,
        clicked: bool,
        double_clicked: bool,
        drag_started: bool,
        in_fullscreen_view: bool,
        return_layout: UiLayout,
    ) {
        if menu::is_menu_blocking_clicks() || self.skip.open {
            return;
        }
        if drag_started {
            self.pending_video_click_at = None;
            if in_fullscreen_view || self.fullscreen.mode != ViewMode::Normal || self.fs_overlay.active {
                self.menu.layout = UiLayout::Classic;
                self.menu.layout.save();
                self.fs_return_layout = UiLayout::Classic;
                self.fs_return_to_pip = false;
                self.fs_overlay.set_active(ctx, false);
                self.fullscreen.set_mode(ctx, ViewMode::Normal);
            }
            ctx.send_viewport_cmd(egui::ViewportCommand::StartDrag);
            return;
        }
        if double_clicked {
            self.pending_video_click_at = None;
            if in_fullscreen_view {
                self.exit_fullscreen_smart(ctx);
            } else {
                self.fs_return_to_pip = false;
                self.fs_return_layout = return_layout;
                self.fs_overlay.set_active(ctx, false);
                self.fullscreen.set_mode(ctx, ViewMode::Fullscreen);
            }
            return;
        }
        if clicked {
            self.pending_video_click_at = Some(std::time::Instant::now());
            ctx.request_repaint_after(std::time::Duration::from_millis(270));
        }
    }

    fn is_pip_any(&self) -> bool {
        #[cfg(target_os = "linux")]
        if self.wayland_pip.is_some() || self.pip_pending_start.is_some() {
            return true;
        }
        self.pip_active
    }

    fn enter_pip_fallback(&mut self, ctx: &egui::Context, pip_w: f32, pip_h: f32) {
        self.pip_return_fs = self.fullscreen.mode != ViewMode::Normal;
        self.pip_return_layout = if self.pip_return_fs {
            self.fs_return_layout
        } else {
            self.menu.layout
        };
        if !self.pip_return_fs {
            self.pip_prev_size = ctx.input(|i| i.viewport().inner_rect.map(|r| r.size()));
        }
        self.fs_overlay.set_active(ctx, false);
        self.fullscreen.set_mode(ctx, ViewMode::Normal);
        self.pip_active = true;

        ctx.send_viewport_cmd(egui::ViewportCommand::Title(
            "Picture-in-Picture".to_string(),
        ));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
            egui::WindowLevel::AlwaysOnTop,
        ));
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(false));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(240.0, 135.0)));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(pip_w, pip_h)));
    }

    fn enter_pip(&mut self, ctx: &egui::Context) {
        self.fs_return_to_pip = false;
        if self.is_pip_any() {
            self.exit_pip(ctx);
            return;
        }
        if self.skip.open {
            let cur = self.current_media_path();
            self.skip
                .close(cur.as_deref(), &self.mpv, &mut self.player.is_paused);
        }

        let (is_tracker, is_audio) = self
            .current_media_path()
            .as_deref()
            .map(player::classify_audio_or_tracker)
            .unwrap_or((false, false));
        let w = self.mpv.get_property::<i64>("video-params/w").unwrap_or(0);
        let h = self.mpv.get_property::<i64>("video-params/h").unwrap_or(0);
        let (pip_w, pip_h) = if is_tracker {
            (420.0_f32, 340.0_f32)
        } else if is_audio {
            (320.0_f32, 320.0_f32)
        } else {
            let pw = 420.0_f32;
            let ph = if w > 0 && h > 0 {
                (pw * (h as f32 / w as f32)).clamp(180.0, 360.0)
            } else {
                236.0
            };
            (pw, ph)
        };

        // Native Wayland Layer::Overlay PiP (Umbriel, Niri, Hyprland, Sway, KDE KWin, River, LabWC, Wayfire)
        // Used for video, CD (audio), AND tracker so the PiP always floats freely and is never tiled.
        // Wait 1 GL paint frame so libmpv's main RenderContext is freed with the OpenGL context current.
        #[cfg(target_os = "linux")]
        if wayland_pip::has_layer_shell() && (is_tracker || is_audio || (w > 0 && h > 0)) {
            let cur_vid = if is_tracker || is_audio {
                "auto".to_string()
            } else {
                self.mpv
                    .get_property::<String>("vid")
                    .unwrap_or_else(|_| "auto".to_string())
            };
            self.player.set_saved_vid(cur_vid);
            self.player.request_suspend_render_ctx();
            self.pip_pending_start = Some((pip_w as i32, pip_h as i32, std::time::Instant::now()));
            ctx.request_repaint();
            return;
        }

        // Fallback for GNOME Mutter / X11 / XWayland
        self.enter_pip_fallback(ctx, pip_w, pip_h);
    }

    fn exit_pip(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "linux")]
        {
            if self.pip_pending_start.take().is_some() {
                self.player.cancel_suspend_render_ctx();
                ctx.request_repaint();
                return;
            }
            if let Some(session) = self.wayland_pip.take() {
                session.stop_and_join();
                if let Ok(v) = self.mpv.get_property::<f64>("volume") {
                    let muted = self.mpv.get_property::<bool>("mute").unwrap_or(false);
                    self.controls.volume = if muted { 0.0 } else { v.clamp(0.0, 100.0) };
                    if v > 0.0 {
                        self.controls.prev_volume = v.clamp(0.0, 100.0);
                    }
                }
                self.player.request_resume_render_ctx();
                ctx.request_repaint();
                return;
            }
        }
        if !self.pip_active {
            return;
        }
        self.pip_active = false;
        ctx.send_viewport_cmd(egui::ViewportCommand::Title("SPARK-MPV".to_string()));
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
            egui::WindowLevel::Normal,
        ));
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(true));
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(840.0, 520.0)));
        let restore = self.pip_prev_size.take().unwrap_or(Vec2::new(1280.0, 760.0));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(
            restore.x.max(840.0),
            restore.y.max(520.0),
        )));
        self.menu.layout = self.pip_return_layout;
        if self.pip_return_fs {
            self.fs_return_layout = self.pip_return_layout;
            self.fullscreen.set_mode(ctx, ViewMode::Fullscreen);
        }
    }

    fn exit_fullscreen_smart(&mut self, ctx: &egui::Context) {
        let return_to_pip = self.fs_return_to_pip;
        self.fs_return_to_pip = false;
        self.menu.layout = self.fs_return_layout;
        self.fullscreen.set_mode(ctx, ViewMode::Normal);
        if return_to_pip {
            self.enter_pip(ctx);
        }
    }

    fn exit_pip_to_fullscreen(&mut self, ctx: &egui::Context) {
        if self.fullscreen.mode == ViewMode::Normal {
            self.fs_return_layout = self.menu.layout;
        }
        self.exit_pip(ctx);
        self.fs_return_to_pip = true;
        self.fs_overlay.set_active(ctx, false);
        self.fullscreen.set_mode(ctx, ViewMode::Fullscreen);
        self.fs_controls.show();
        ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
        ctx.request_repaint();
    }

    fn render_pip_ui(&mut self, ui: &mut egui::Ui, is_playing: bool) {
        let preview_path = self.bar_preview_path();
        let skip_ranges = self.skip.effective_ranges(preview_path.as_deref());
        let skip_preview_dur = self.skip_preview_duration(preview_path.as_deref(), &skip_ranges);
        let mut exit_req = false;
        let mut exit_to_fs = false;
        let mut toggle_pause_req = false;
        let mut seek_req: Option<f64> = None;

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
            .show(ui, |ui| {
                let rect = ui.max_rect();
                self.last_player_rect = Some(rect);
                let video_resp = ui.allocate_rect(rect, egui::Sense::click_and_drag());

                if is_playing {
                    self.player.paint_playback(ui.ctx(), ui.painter(), rect);
                } else {
                    self.player.paint_mire(ui.ctx(), ui.painter(), rect);
                }

                let hovered = ui
                    .input(|i| i.pointer.hover_pos())
                    .is_some_and(|p| rect.contains(p));
                let mut over_controls = false;

                if hovered {
                    let top_bar_rect = egui::Rect::from_min_max(
                        egui::Pos2::new(rect.right() - 146.0, rect.top() + 6.0),
                        egui::Pos2::new(rect.right() - 6.0, rect.top() + 34.0),
                    );
                    let bot_bar_rect = egui::Rect::from_min_max(
                        egui::Pos2::new(rect.left() + 8.0, rect.bottom() - 36.0),
                        egui::Pos2::new(rect.right() - 8.0, rect.bottom() - 6.0),
                    );
                    if let Some(p) = ui.input(|i| i.pointer.hover_pos()) {
                        over_controls = top_bar_rect.contains(p) || bot_bar_rect.contains(p);
                    }

                    egui::Area::new(egui::Id::unique("pip_top_controls"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(top_bar_rect.min)
                        .show(ui.ctx(), |ui| {
                            ui.set_min_size(top_bar_rect.size());
                            ui.set_max_size(top_bar_rect.size());
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    let btn = egui::Button::new(
                                        egui::RichText::new(self.lang.entry("Exit PiP").label)
                                            .size(11.0)
                                            .color(text_main())
                                            .strong(),
                                    )
                                    .fill(Color32::from_rgba_unmultiplied(18, 20, 30, 215))
                                    .stroke(egui::Stroke::new(
                                        1.0,
                                        accent_cyan().linear_multiply(0.55),
                                    ))
                                    .corner_radius(egui::CornerRadius::same(4));
                                    if ui
                                        .add_sized([0.0, 24.0], btn)
                                        .on_hover_cursor(egui::CursorIcon::PointingHand)
                                        .clicked()
                                    {
                                        exit_req = true;
                                    }
                                },
                            );
                        });

                    egui::Area::new(egui::Id::unique("pip_bottom_controls"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(bot_bar_rect.min)
                        .show(ui.ctx(), |ui| {
                            ui.set_min_size(bot_bar_rect.size());
                            ui.set_max_size(bot_bar_rect.size());
                            egui::Frame::new()
                                .fill(Color32::from_rgba_unmultiplied(18, 20, 30, 215))
                                .corner_radius(egui::CornerRadius::same(6))
                                .stroke(egui::Stroke::new(
                                    1.0,
                                    accent_cyan().linear_multiply(0.45),
                                ))
                                .inner_margin(Vec2::new(6.0, 3.0))
                                .show(ui, |ui| {
                                    ui.horizontal(|ui| {
                                        let (play_icon, play_bg) =
                                            if is_playing && !self.player.is_paused {
                                                (
                                                    controls::TransportIcon::Pause,
                                                    accent_purple(),
                                                )
                                            } else {
                                                (controls::TransportIcon::Play, accent_green())
                                            };
                                        if ControlsPane::draw_transport_button(
                                            ui,
                                            Vec2::new(24.0, 20.0),
                                            play_icon,
                                            play_bg,
                                            bg_dark(),
                                        ) {
                                            toggle_pause_req = true;
                                        }

                                        let pos: f64 =
                                            self.mpv.get_property("time-pos").unwrap_or(0.0);
                                        let dur: f64 =
                                            self.mpv.get_property("duration").unwrap_or(0.0);
                                        let bar_w = (ui.available_width() - 34.0).max(40.0);
                                        let pb_out = ControlsPane::draw_progress_bar_interactive(
                                            ui,
                                            bar_w,
                                            pos,
                                            dur,
                                            is_playing,
                                            &skip_ranges,
                                            self.skip.active,
                                            skip_preview_dur,
                                        );
                                        if let Some(np) = pb_out.seek_to {
                                            seek_req = Some(np);
                                        }

                                        let is_muted = self.controls.volume <= 0.01;
                                        let spk_col = if is_muted {
                                            accent_red()
                                        } else {
                                            accent_cyan()
                                        };
                                        if ControlsPane::draw_transport_button(
                                            ui,
                                            Vec2::new(22.0, 20.0),
                                            controls::TransportIcon::Speaker { muted: is_muted },
                                            bg_dark(),
                                            spk_col,
                                        ) {
                                            if is_muted {
                                                self.controls.volume =
                                                    if self.controls.prev_volume > 1.0 {
                                                        self.controls.prev_volume
                                                    } else {
                                                        80.0
                                                    };
                                                let _ = self.mpv.set_property("mute", false);
                                            } else {
                                                self.controls.prev_volume = self.controls.volume;
                                                self.controls.volume = 0.0;
                                                let _ = self.mpv.set_property("mute", true);
                                            }
                                            let _ = self
                                                .mpv
                                                .set_property("volume", self.controls.volume);
                                        }
                                    });
                                });
                        });
                }

                if !over_controls {
                    if video_resp.drag_started_by(egui::PointerButton::Primary) {
                        self.pending_video_click_at = None;
                        ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                    } else if video_resp.double_clicked() {
                        self.pending_video_click_at = None;
                        exit_to_fs = true;
                    } else if video_resp.clicked_by(egui::PointerButton::Primary) {
                        self.pending_video_click_at = Some(std::time::Instant::now());
                        ui.ctx()
                            .request_repaint_after(std::time::Duration::from_millis(270));
                    }
                }

                self.paint_video_osd(ui.ctx(), rect);
            });

        if let Some(np) = seek_req {
            self.on_manual_seek(np, &skip_ranges);
        }
        if toggle_pause_req {
            self.handle_control_action(ControlAction::TogglePause);
        }
        if exit_to_fs {
            self.exit_pip_to_fullscreen(ui.ctx());
        } else if exit_req {
            self.exit_pip(ui.ctx());
        }
    }

    fn auto_quit_extra_secs(&self, is_playing: bool) -> Option<i32> {
        if !is_playing
            || (!self.menu.auto_quit.at_file_end && !self.menu.auto_quit.at_playlist_end)
        {
            return None;
        }
        let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
        if dur <= 0.0 {
            return None;
        }
        let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
        let cur_rem = (dur - pos).max(0.0);

        let mut best: Option<f64> = None;
        if self.menu.auto_quit.at_file_end {
            best = Some(cur_rem);
        }
        if self.menu.auto_quit.at_playlist_end {
            let pl_rem = match self.playlist.current_index {
                None => Some(cur_rem),
                Some(_) if self.playlist.shuffle => {
                    (self.playlist.items.len() <= 1).then_some(cur_rem)
                }
                Some(idx) => {
                    if idx + 1 >= self.playlist.items.len() {
                        Some(cur_rem)
                    } else {
                        let mut sum = cur_rem;
                        let mut all_known = true;
                        for p in &self.playlist.items[idx + 1..] {
                            if let Some(ts) = self.config.get_timestamp(p)
                                && ts.duration > 0.5
                            {
                                sum += ts.duration;
                            } else {
                                all_known = false;
                                break;
                            }
                        }
                        all_known.then_some(sum)
                    }
                }
            };
            if let Some(r) = pl_rem {
                best = Some(best.map_or(r, |b| b.min(r)));
            }
        }
        best.map(|s| s.ceil() as i32)
    }

    fn quit_app(&mut self, ctx: &egui::Context) {
        #[cfg(target_os = "linux")]
        {
            self.pip_pending_start = None;
            if let Some(session) = self.wayland_pip.take() {
                session.stop_and_join();
            }
        }
        self.inhibitor.set_active(false);
        let _ = self.mpv.command("stop", &[]);
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }

    fn sync_playback_state(&mut self, ctx: &egui::Context) {
        if self.sync_bg_playlist_state(Some(ctx)) {
            self.quit_app(ctx);
            return;
        }
        let cur_bg_path = self.current_media_path();
        let raw_mpv_path = self.mpv.get_property::<String>("path").unwrap_or_default();
        let switching_file = self.pending_start_reset.as_ref().is_some_and(|(tp, t)| {
            let matches = !raw_mpv_path.is_empty()
                && detect::resolve_real_path(std::path::Path::new(&raw_mpv_path)) == *tp;
            !matches && t.elapsed().as_millis() < 1500
        });
        let cur_bg_dur = if switching_file {
            0.0
        } else {
            self.mpv.get_property::<f64>("duration").unwrap_or(0.0)
        };
        self.skip.sync_background(cur_bg_path.as_deref(), cur_bg_dur);
        self.skip
            .sync_playlist_prescan(&self.playlist.items, cur_bg_path.as_deref());

        if let Some((ref target_path, set_at)) = self.pending_start_reset {
            let raw = self.mpv.get_property::<String>("path").unwrap_or_default();
            let path_matches =
                !raw.is_empty() && detect::resolve_real_path(std::path::Path::new(&raw)) == *target_path;
            let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
            if !path_matches && set_at.elapsed().as_millis() < 1500 {
                return;
            }
            if path_matches && dur > 0.0 && set_at.elapsed().as_millis() >= 500 {
                let _ = self.mpv.set_property("start", "none");
                self.pending_start_reset = None;
            } else if set_at.elapsed().as_millis() >= 1500 {
                let _ = self.mpv.set_property("start", "none");
                self.pending_start_reset = None;
            }
        }
        if let Some(seek_target) = self.pending_seek {
            let mpv_ready = self
                .playlist
                .current_index
                .and_then(|idx| self.playlist.items.get(idx))
                .is_none_or(|cur_p| {
                    !raw_mpv_path.is_empty()
                        && detect::resolve_real_path(std::path::Path::new(&raw_mpv_path))
                            == detect::resolve_real_path(cur_p)
                });
            let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
            let cur_pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
            let seeking = self.mpv.get_property::<bool>("seeking").unwrap_or(false);
            if mpv_ready && dur > 0.0 && !seeking {
                if cur_pos < 1.5 {
                    let effective_target = if let Some(path) = self.current_media_path()
                        && let Some((skip_to, label_key)) =
                            self.skip.check_autoskip(&path, seek_target, dur)
                    {
                        if skip_to >= dur - 0.1 {
                            self.pending_seek = None;
                            self.config.clear_timestamp(&path);
                            if let Some(idx) = self.playlist.current_index
                                && let Some(next_idx) = self.playlist.pick_next_index(idx)
                            {
                                self.play_index_impl(next_idx, false);
                            } else {
                                self.stop_playback();
                            }
                            return;
                        }
                        self.show_osd(
                            format!("⏭ {}", self.lang.entry(label_key).label),
                            None,
                            accent_orange(),
                        );
                        skip_to
                    } else {
                        seek_target
                    };
                    self.seek_exact(effective_target);
                    self.mpris
                        .notify_seeked((effective_target.max(0.0) * 1_000_000.0) as i64);
                    self.last_saved_pos = effective_target;
                }
                self.pending_seek = None;
                return;
            }
        }

        if let Some(idx) = self.playlist.current_index {
            // Ignore stale eof-reached from the previous file while libmpv completes an async loadfile.
            let recently_switched = self
                .bg_playlist
                .lock()
                .map(|s| s.last_switch_at.elapsed().as_millis() < 800)
                .unwrap_or(false);
            let mpv_matches_current = self.playlist.items.get(idx).is_some_and(|cur_p| {
                !raw_mpv_path.is_empty()
                    && detect::resolve_real_path(std::path::Path::new(&raw_mpv_path))
                        == detect::resolve_real_path(cur_p)
            });
            let eof = !recently_switched
                && mpv_matches_current
                && self
                    .mpv
                    .get_property::<bool>("eof-reached")
                    .unwrap_or(false);
            if eof {
                if let Some(path) = self.playlist.items.get(idx).cloned() {
                    self.config.clear_timestamp(&path);
                }
                if self.menu.auto_quit.at_file_end {
                    self.quit_app(ctx);
                } else if let Some(next_idx) = self.playlist.pick_next_index(idx) {
                    self.play_index_impl(next_idx, false);
                } else if self.menu.auto_quit.at_playlist_end {
                    self.quit_app(ctx);
                } else {
                    self.stop_playback();
                }
                return;
            }

            let mpv_paused = self
                .mpv
                .get_property::<bool>("pause")
                .unwrap_or(self.player.is_paused);
            if !mpv_paused {
                let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
                let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
                if let Some(path) = self.playlist.items.get(idx).cloned() {
                    if self.pending_seek.is_none()
                        && let Some((target, label_key)) =
                            self.skip.check_autoskip(&path, pos, dur)
                    {
                        if target >= dur - 0.1 {
                            self.config.clear_timestamp(&path);
                            if self.menu.auto_quit.at_file_end {
                                self.quit_app(ctx);
                            } else if let Some(next_idx) = self.playlist.pick_next_index(idx) {
                                self.play_index_impl(next_idx, false);
                            } else if self.menu.auto_quit.at_playlist_end {
                                self.quit_app(ctx);
                            } else {
                                self.stop_playback();
                            }
                            return;
                        }
                        self.seek_exact(target);
                        self.mpris
                            .notify_seeked((target.max(0.0) * 1_000_000.0) as i64);
                        self.show_osd(
                            format!("⏭ {}", self.lang.entry(label_key).label),
                            None,
                            accent_orange(),
                        );
                        self.last_saved_pos = target;
                        return;
                    }
                    if dur > 0.0 && (pos - self.last_saved_pos).abs() >= 3.0 {
                        self.config.update_timestamp(&path, pos, dur);
                        self.last_saved_pos = pos;
                    }
                }
            }
        } else {
            let raw = self.mpv.get_property::<String>("path").unwrap_or_default();
            if !raw.is_empty() {
                let path = detect::resolve_real_path(std::path::Path::new(&raw));
                let eof = self
                    .mpv
                    .get_property::<bool>("eof-reached")
                    .unwrap_or(false);
                if eof {
                    self.config.clear_timestamp(&path);
                    if self.menu.auto_quit.at_file_end || self.menu.auto_quit.at_playlist_end {
                        self.quit_app(ctx);
                    } else {
                        self.stop_playback();
                    }
                    return;
                }
                let mpv_paused = self
                    .mpv
                    .get_property::<bool>("pause")
                    .unwrap_or(self.player.is_paused);
                if !mpv_paused {
                    let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
                    let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
                    if self.pending_seek.is_none()
                        && let Some((target, label_key)) =
                            self.skip.check_autoskip(&path, pos, dur)
                    {
                        if target >= dur - 0.1 {
                            self.config.clear_timestamp(&path);
                            if self.menu.auto_quit.at_file_end
                                || self.menu.auto_quit.at_playlist_end
                            {
                                self.quit_app(ctx);
                            } else {
                                self.stop_playback();
                            }
                            return;
                        }
                        self.seek_exact(target);
                        self.mpris
                            .notify_seeked((target.max(0.0) * 1_000_000.0) as i64);
                        self.show_osd(
                            format!("⏭ {}", self.lang.entry(label_key).label),
                            None,
                            accent_orange(),
                        );
                        self.last_saved_pos = target;
                        return;
                    }
                    if dur > 0.0 && (pos - self.last_saved_pos).abs() >= 3.0 {
                        self.config.update_timestamp(&path, pos, dur);
                        self.last_saved_pos = pos;
                    }
                }
            }
        }
    }

    fn adjust_volume_step(&mut self, delta: f64) {
        let base_vol = if self.is_pip_any() {
            self.mpv
                .get_property::<f64>("volume")
                .unwrap_or(self.controls.volume)
        } else {
            self.controls.volume
        };
        let new_vol = (base_vol + delta).clamp(0.0, 100.0).round();
        self.controls.volume = new_vol;
        if new_vol > 0.0 {
            self.controls.prev_volume = new_vol;
            let _ = self.mpv.set_property("mute", false);
        } else {
            let _ = self.mpv.set_property("mute", true);
        }
        let _ = self.mpv.set_property("volume", new_vol);
        let accent = if new_vol <= 0.01 {
            accent_red()
        } else {
            Color32::from_rgb(64, 224, 96)
        };
        self.show_osd(
            format!("{}%", new_vol as i32),
            Some((new_vol / 100.0).clamp(0.0, 1.0) as f32),
            accent,
        );
    }

    fn toggle_mute_with_osd(&mut self) {
        let mpv_muted = self.mpv.get_property::<bool>("mute").unwrap_or(false);
        let is_muted = mpv_muted || self.controls.volume <= 0.01;
        if is_muted {
            self.controls.volume = if self.controls.prev_volume > 1.0 {
                self.controls.prev_volume
            } else {
                80.0
            };
            let _ = self.mpv.set_property("mute", false);
            self.show_osd(
                format!("{}%", self.controls.volume as i32),
                Some((self.controls.volume / 100.0).clamp(0.0, 1.0) as f32),
                Color32::from_rgb(64, 224, 96),
            );
        } else {
            self.controls.prev_volume = self.controls.volume;
            self.controls.volume = 0.0;
            let _ = self.mpv.set_property("mute", true);
            let muted_label = self.lang.t("MUTED");
            self.show_osd(muted_label, Some(0.0), accent_red());
        }
        let _ = self.mpv.set_property("volume", self.controls.volume);
    }

    fn handle_media_keys(&mut self, ui: &mut egui::Ui) -> bool {
        let mut play_pause = false;
        let mut stop = false;
        let mut next = false;
        let mut prev = false;
        let mut toggle_mute = false;
        let mut vol_delta = 0.0_f64;

        ui.input(|i| {
            for ev in &i.events {
                if let egui::Event::Key {
                    key,
                    pressed: true,
                    repeat,
                    ..
                } = ev
                {
                    match key {
                        Key::MediaPlayPause if !repeat => play_pause = true,
                        Key::MediaStop if !repeat => stop = true,
                        Key::MediaTrackNext if !repeat => next = true,
                        Key::MediaTrackPrevious if !repeat => prev = true,
                        Key::AudioVolumeMute if !repeat => toggle_mute = true,
                        Key::AudioVolumeUp => vol_delta += 5.0,
                        Key::AudioVolumeDown => vol_delta -= 5.0,
                        _ => {}
                    }
                }
            }
        });

        let mut handled = false;
        if play_pause {
            self.handle_control_action(ControlAction::TogglePause);
            let has_media = !self
                .mpv
                .get_property::<String>("path")
                .unwrap_or_default()
                .is_empty();
            if has_media {
                let label = if self.player.is_paused {
                    self.lang.t("Paused")
                } else {
                    self.lang.t("Playing")
                };
                self.show_osd(label, None, accent_cyan());
            }
            handled = true;
        }
        if stop {
            self.handle_control_action(ControlAction::Stop);
            handled = true;
        }
        if next {
            self.handle_control_action(ControlAction::Next);
            handled = true;
        }
        if prev {
            self.handle_control_action(ControlAction::Prev);
            handled = true;
        }
        if toggle_mute {
            self.toggle_mute_with_osd();
            handled = true;
        }
        if vol_delta != 0.0 {
            self.adjust_volume_step(vol_delta);
            handled = true;
        }
        handled
    }

    fn handle_global_keyboard(&mut self, ui: &mut egui::Ui) {
        if self.handle_media_keys(ui) {
            ui.ctx().request_repaint();
            return;
        }
        let toggle_help = ui.input(|i| {
            i.key_pressed(Key::F1) && !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command
        });
        if toggle_help {
            self.menu.toggle_help();
            return;
        }
        if self.menu.show_help {
            return;
        }

        // Global chapter navigation: Ctrl+Left / Ctrl+Right works everywhere
        // (video, control bar, playlist, explorer, classic, 2×2 grid, overlay, fullscreen).
        if !self.skip.open
            && !self.cleanup.open
            && !self.explorer.search.active
            && !self.explorer.is_renaming()
        {
            let chapter_dir = ui.input_mut(|i| {
                let ctrl_only = (i.modifiers.ctrl || i.modifiers.command)
                    && !i.modifiers.alt
                    && !i.modifiers.shift;
                if !ctrl_only {
                    return 0;
                }
                let mods = i.modifiers;
                if i.consume_key(mods, Key::ArrowLeft) {
                    -1
                } else if i.consume_key(mods, Key::ArrowRight) {
                    1
                } else {
                    0
                }
            });
            if chapter_dir != 0 {
                self.jump_relative_chapter(chapter_dir);
                ui.ctx().request_repaint();
                return;
            }
        }

        if self.skip.open {
            let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
            if esc {
                let current_path = self.current_media_path();
                self.skip
                    .close(current_path.as_deref(), &self.mpv, &mut self.player.is_paused);
                return;
            }
            if self.current_media_path().is_some() {
                let (step_back, step_fwd) = ui.input_mut(|i| {
                    (
                        i.consume_key(egui::Modifiers::NONE, Key::ArrowLeft),
                        i.consume_key(egui::Modifiers::NONE, Key::ArrowRight),
                    )
                });
                if step_back {
                    let _ = self.mpv.command("frame-back-step", &[]);
                    self.player.is_paused = true;
                    ui.ctx().request_repaint();
                } else if step_fwd {
                    let _ = self.mpv.command("frame-step", &[]);
                    self.player.is_paused = true;
                    ui.ctx().request_repaint();
                }
            }
        }

        if self.pip_active {
            let esc = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape));
            if esc {
                self.exit_pip(ui.ctx());
                return;
            }
        }

        self.fs_overlay.handle_keyboard(ui);
        if !self.pip_active
            && !self.fs_overlay.active
            && !self.skip.open
            && !self.explorer.search.active
            && !self.explorer.is_renaming()
            && let Some(key_act) = self.fullscreen.handle_keyboard(ui)
        {
            match key_act {
                FullscreenKeyAction::ExitFullscreen => {
                    self.exit_fullscreen_smart(ui.ctx());
                }
                FullscreenKeyAction::CycleNext => {
                    if self.fullscreen.is_fullscreen() {
                        // Fullscreen -> 2×2
                        self.fs_return_to_pip = false;
                        self.menu.layout = UiLayout::SparkGrid;
                        self.menu.layout.save();
                        self.fs_return_layout = UiLayout::SparkGrid;
                        self.fullscreen.set_mode(ui.ctx(), ViewMode::Normal);
                    } else if self.menu.layout == UiLayout::SparkGrid {
                        // 2×2 -> Windowed (Classic)
                        self.menu.layout = UiLayout::Classic;
                        self.menu.layout.save();
                    } else {
                        // Windowed (Classic) -> Fullscreen
                        self.fs_return_to_pip = false;
                        self.fs_return_layout = UiLayout::Classic;
                        self.fullscreen.set_mode(ui.ctx(), ViewMode::Fullscreen);
                    }
                }
            }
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

        let pip_active_any = self.is_pip_any();
        if in_expanded_view || pip_active_any {
            let pl_overlay_active =
                !pip_active_any && self.pl_overlay.visible && self.fs_controls.controls_visible;
            if pl_overlay_active && !self.pl_overlay.show_explorer {
                let act = ui.input_mut(|i| {
                    if i.modifiers.ctrl && i.key_pressed(egui::Key::Z) {
                        self.playlist.undo();
                    }
                    self.playlist.handle_keyboard(i)
                });
                if let Some(a) = act {
                    self.handle_playlist_action(a);
                }
            }

            if !ui.ctx().egui_wants_keyboard_input() {
                let mut seek_dir_req: i8 = 0;
                let mut vol_delta = 0.0_f64;
                let mut toggle_mute = false;
                let mut speed_delta = 0.0_f64;
                let mut reset_speed = false;

                ui.input(|i| {
                    let no_mod = !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command;
                    if !no_mod {
                        return;
                    }

                    if i.key_pressed(Key::ArrowLeft) {
                        seek_dir_req = -1;
                    } else if i.key_pressed(Key::ArrowRight) {
                        seek_dir_req = 1;
                    }

                    if !pl_overlay_active {
                        if i.key_pressed(Key::ArrowUp) {
                            vol_delta = 5.0;
                        } else if i.key_pressed(Key::ArrowDown) {
                            vol_delta = -5.0;
                        }
                    }

                    for ev in &i.events {
                        match ev {
                            egui::Event::Key {
                                key: Key::M,
                                pressed: true,
                                repeat: false,
                                modifiers,
                                ..
                            } if !modifiers.ctrl && !modifiers.alt && !modifiers.command => {
                                toggle_mute = true;
                            }
                            egui::Event::Key {
                                key: Key::Plus | Key::Equals,
                                pressed: true,
                                modifiers,
                                ..
                            } if !modifiers.ctrl && !modifiers.alt && !modifiers.command => {
                                speed_delta = 0.1;
                            }
                            egui::Event::Key {
                                key: Key::Minus,
                                pressed: true,
                                modifiers,
                                ..
                            } if !modifiers.ctrl && !modifiers.alt && !modifiers.command => {
                                speed_delta = -0.1;
                            }
                            egui::Event::Key {
                                key: Key::Num0,
                                pressed: true,
                                repeat: false,
                                modifiers,
                                ..
                            } if !modifiers.ctrl && !modifiers.alt && !modifiers.command => {
                                reset_speed = true;
                            }
                            egui::Event::Text(text) => match text.as_str() {
                                "+" => speed_delta = 0.1,
                                "-" => speed_delta = -0.1,
                                "0" => reset_speed = true,
                                _ => {}
                            },
                            _ => {}
                        }
                    }
                });

                let mut changed = false;

                if seek_dir_req != 0 {
                    const SEEK_ESCALATE_WINDOW_SECS: f32 = 0.55;
                    let continuing = self.seek_dir == seek_dir_req
                        && self
                            .last_seek_at
                            .is_some_and(|t| t.elapsed().as_secs_f32() <= SEEK_ESCALATE_WINDOW_SECS);
                    if continuing {
                        self.seek_streak = (self.seek_streak + 1).min(6);
                    } else {
                        self.seek_dir = seek_dir_req;
                        self.seek_streak = 1;
                    }
                    self.last_seek_at = Some(std::time::Instant::now());

                    let step_secs = (self.seek_streak as i64) * 5;
                    let arg = (step_secs * (seek_dir_req as i64)).to_string();
                    let _ = self.mpv.command("seek", &[arg.as_str(), "relative"]);
                    let pos_s = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
                    self.mpris.notify_seeked((pos_s.max(0.0) * 1_000_000.0) as i64);
                    let label = if seek_dir_req > 0 {
                        format!("{} +{}s", self.lang.t("Forward"), step_secs)
                    } else {
                        format!("{} -{}s", self.lang.t("Back"), step_secs)
                    };
                    self.show_osd(label, None, accent_cyan());
                    changed = true;
                }

                if vol_delta != 0.0 {
                    self.adjust_volume_step(vol_delta);
                    changed = true;
                }

                if toggle_mute {
                    self.toggle_mute_with_osd();
                    changed = true;
                }

                if reset_speed {
                    let _ = self.mpv.set_property("speed", 1.0_f64);
                    let label = format!("{} 1.0x", self.lang.t("Speed"));
                    self.show_osd(label, None, accent_cyan());
                    changed = true;
                } else if speed_delta != 0.0 {
                    let current_speed = self.mpv.get_property::<f64>("speed").unwrap_or(1.0);
                    let new_speed =
                        ((current_speed + speed_delta).clamp(0.1, 4.0) * 10.0).round() / 10.0;
                    let _ = self.mpv.set_property("speed", new_speed);
                    let label = format!("{} {:.1}x", self.lang.t("Speed"), new_speed);
                    self.show_osd(label, None, accent_cyan());
                    changed = true;
                }

                if changed {
                    ui.ctx().request_repaint();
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

    fn show_osd(&mut self, text: impl Into<String>, bar_ratio: Option<f32>, accent: Color32) {
        self.osd = Some(OsdMessage {
            text: text.into(),
            bar_ratio,
            accent,
            shown_at: std::time::Instant::now(),
        });
    }

    fn paint_video_osd(&mut self, ctx: &egui::Context, rect: egui::Rect) {
        fn with_alpha(c: Color32, a: f32) -> Color32 {
            Color32::from_rgba_unmultiplied(
                c.r(),
                c.g(),
                c.b(),
                (c.a() as f32 * a.clamp(0.0, 1.0)) as u8,
            )
        }

        let painter = ctx.layer_painter(egui::LayerId::new(
            egui::Order::Foreground,
            egui::Id::unique("spark_video_osd"),
        ));

        // Persistent TV-style MUTE indicator in the top-right corner
        if self.controls.volume <= 0.01 {
            let badge_size = Vec2::new(112.0, 36.0);
            let badge_rect = egui::Rect::from_min_size(
                egui::Pos2::new(rect.right() - badge_size.x - 24.0, rect.top() + 24.0),
                badge_size,
            );
            let red = accent_red();
            painter.rect_filled(
                badge_rect,
                egui::CornerRadius::same(8),
                Color32::from_rgba_unmultiplied(18, 18, 28, 220),
            );
            painter.rect_stroke(
                badge_rect,
                egui::CornerRadius::same(8),
                egui::Stroke::new(1.5, with_alpha(red, 0.9)),
                egui::StrokeKind::Inside,
            );

            // Minimal speaker-off vector icon
            let ic = egui::Pos2::new(badge_rect.left() + 22.0, badge_rect.center().y);
            painter.rect_filled(
                egui::Rect::from_center_size(ic + Vec2::new(-5.0, 0.0), Vec2::new(5.0, 8.0)),
                egui::CornerRadius::same(1),
                red,
            );
            painter.add(egui::Shape::convex_polygon(
                vec![
                    ic + Vec2::new(-3.0, -4.0),
                    ic + Vec2::new(2.0, -8.0),
                    ic + Vec2::new(2.0, 8.0),
                    ic + Vec2::new(-3.0, 4.0),
                ],
                red,
                egui::Stroke::NONE,
            ));
            let x_c = ic + Vec2::new(7.5, 0.0);
            let slash = egui::Stroke::new(2.0, red);
            painter.line_segment([x_c + Vec2::new(-3.5, -3.5), x_c + Vec2::new(3.5, 3.5)], slash);
            painter.line_segment([x_c + Vec2::new(-3.5, 3.5), x_c + Vec2::new(3.5, -3.5)], slash);

            let mute_text = self.lang.t("MUTE");
            painter.text(
                egui::Pos2::new(badge_rect.left() + 44.0, badge_rect.center().y),
                egui::Align2::LEFT_CENTER,
                &mute_text,
                egui::FontId::proportional(16.0),
                Color32::from_rgb(250, 250, 255),
            );
        }

        // Temporary center OSD banner
        const OSD_DURATION: f32 = 1.4;
        const OSD_FADE: f32 = 0.4;

        let mut clear_osd = false;
        if let Some(osd) = &self.osd {
            let elapsed = osd.shown_at.elapsed().as_secs_f32();
            if elapsed >= OSD_DURATION {
                clear_osd = true;
            } else {
                let alpha = if elapsed > OSD_DURATION - OSD_FADE {
                    ((OSD_DURATION - elapsed) / OSD_FADE).clamp(0.0, 1.0)
                } else {
                    1.0
                };
                ctx.request_repaint_after(std::time::Duration::from_millis(33));

                if let Some(ratio) = osd.bar_ratio {
                    // Frameless TV-style volume OSD: just the percentage and 20 vertical green bars
                    const SEGMENTS: usize = 20;
                    let active_count =
                        (ratio.clamp(0.0, 1.0) * SEGMENTS as f32).round() as usize;
                    let max_w = (rect.width() - 48.0).max(100.0);
                    let gap = 5.0_f32;
                    let seg_w = ((max_w - gap * (SEGMENTS as f32 - 1.0)) / SEGMENTS as f32)
                        .clamp(3.0, 8.0);
                    let total_bars_w =
                        SEGMENTS as f32 * seg_w + (SEGMENTS as f32 - 1.0) * gap;
                    let bar_h = 26.0_f32;
                    let start_x = rect.center().x - total_bars_w * 0.5;
                    let bar_top = rect.center().y + 4.0;
                    let text_pos = egui::Pos2::new(rect.center().x, bar_top - 22.0);
                    let tv_green = Color32::from_rgb(64, 232, 98);
                    let shadow_col =
                        Color32::from_rgba_unmultiplied(0, 0, 0, (195.0 * alpha) as u8);
                    let muted_text = self.lang.t("MUTED");
                    let text_col = if active_count == 0 && osd.text == muted_text {
                        with_alpha(accent_red(), alpha)
                    } else {
                        Color32::from_rgba_unmultiplied(238, 255, 240, (255.0 * alpha) as u8)
                    };

                    painter.text(
                        text_pos + Vec2::new(1.5, 1.5),
                        egui::Align2::CENTER_CENTER,
                        &osd.text,
                        egui::FontId::proportional(26.0),
                        shadow_col,
                    );
                    painter.text(
                        text_pos,
                        egui::Align2::CENTER_CENTER,
                        &osd.text,
                        egui::FontId::proportional(26.0),
                        text_col,
                    );

                    for idx in 0..SEGMENTS {
                        let seg_rect = egui::Rect::from_min_size(
                            egui::Pos2::new(start_x + idx as f32 * (seg_w + gap), bar_top),
                            Vec2::new(seg_w, bar_h),
                        );
                        painter.rect_filled(
                            seg_rect.translate(Vec2::new(1.5, 1.5)),
                            egui::CornerRadius::same(2),
                            Color32::from_rgba_unmultiplied(0, 0, 0, (150.0 * alpha) as u8),
                        );
                        let col = if idx < active_count {
                            with_alpha(tv_green, alpha)
                        } else {
                            Color32::from_rgba_unmultiplied(24, 34, 28, (140.0 * alpha) as u8)
                        };
                        painter.rect_filled(seg_rect, egui::CornerRadius::same(2), col);
                    }
                } else {
                    let osd_font = egui::FontId::proportional(24.0);
                    let text_col =
                        Color32::from_rgba_unmultiplied(245, 245, 252, (255.0 * alpha) as u8);
                    let measured =
                        painter.layout_no_wrap(osd.text.clone(), osd_font.clone(), text_col);
                    let box_w = (measured.size().x + 48.0)
                        .max(200.0)
                        .min((rect.width() - 32.0).max(120.0));
                    let box_h = 60.0_f32;
                    let box_rect =
                        egui::Rect::from_center_size(rect.center(), Vec2::new(box_w, box_h));

                    painter.rect_filled(
                        box_rect,
                        egui::CornerRadius::same(12),
                        Color32::from_rgba_unmultiplied(18, 18, 28, (222.0 * alpha) as u8),
                    );
                    painter.rect_stroke(
                        box_rect,
                        egui::CornerRadius::same(12),
                        egui::Stroke::new(1.5, with_alpha(osd.accent, 0.85 * alpha)),
                        egui::StrokeKind::Inside,
                    );
                    painter.text(
                        box_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        &osd.text,
                        osd_font,
                        text_col,
                    );
                }
            }
        }
        if clear_osd {
            self.osd = None;
        }
    }

    fn handle_mpris_commands(&mut self, ui: &mut egui::Ui) {
        for cmd in self.mpris.poll_commands() {
            match cmd {
                MprisCommand::Play => {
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
                        let _ = self.mpv.set_property("pause", false);
                        self.player.is_paused = false;
                    }
                    ui.ctx().request_repaint();
                }
                MprisCommand::Pause => {
                    let _ = self.mpv.set_property("pause", true);
                    self.player.is_paused = true;
                    self.save_current_timestamp();
                    ui.ctx().request_repaint();
                }
                MprisCommand::PlayPause => {
                    self.handle_control_action(ControlAction::TogglePause);
                    ui.ctx().request_repaint();
                }
                MprisCommand::Stop => {
                    self.stop_playback();
                    ui.ctx().request_repaint();
                }
                MprisCommand::Next => {
                    self.handle_control_action(ControlAction::Next);
                    ui.ctx().request_repaint();
                }
                MprisCommand::Previous => {
                    self.handle_control_action(ControlAction::Prev);
                    ui.ctx().request_repaint();
                }
                MprisCommand::SeekUs(offset_us) => {
                    let offset_s = offset_us as f64 / 1_000_000.0;
                    let arg = format!("{:.3}", offset_s);
                    let _ = self.mpv.command("seek", &[arg.as_str(), "relative"]);
                    let pos_s = (self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0)
                        + offset_s)
                        .max(0.0);
                    self.mpris.notify_seeked((pos_s * 1_000_000.0) as i64);
                    ui.ctx().request_repaint();
                }
                MprisCommand::SetPositionUs(pos_us) => {
                    let pos_s = (pos_us as f64 / 1_000_000.0).max(0.0);
                    let arg = format!("{:.3}", pos_s);
                    let _ = self.mpv.command("seek", &[arg.as_str(), "absolute"]);
                    self.mpris.notify_seeked((pos_s * 1_000_000.0) as i64);
                    ui.ctx().request_repaint();
                }
                MprisCommand::SetVolume(vol_0_1) => {
                    let new_vol = (vol_0_1.clamp(0.0, 1.0) * 100.0).round();
                    self.controls.volume = new_vol;
                    if new_vol > 0.0 {
                        self.controls.prev_volume = new_vol;
                        let _ = self.mpv.set_property("mute", false);
                    } else {
                        let _ = self.mpv.set_property("mute", true);
                    }
                    let _ = self.mpv.set_property("volume", new_vol);
                    ui.ctx().request_repaint();
                }
                MprisCommand::SetRate(rate) => {
                    let r = (rate.clamp(0.1, 4.0) * 10.0).round() / 10.0;
                    let _ = self.mpv.set_property("speed", r);
                    ui.ctx().request_repaint();
                }
                MprisCommand::Raise => {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Focus);
                    ui.ctx()
                        .send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                }
                MprisCommand::Quit => {
                    ui.ctx().send_viewport_cmd(egui::ViewportCommand::Close);
                }
            }
        }
    }

    fn sync_mpris(&mut self, ctx: &egui::Context) {
        let path = self.mpv.get_property::<String>("path").unwrap_or_default();
        let has_media = !path.is_empty();
        if path != self.mpris_last_path {
            self.mpris_last_path = path.clone();
            if has_media {
                self.mpris_track_seq = self.mpris_track_seq.saturating_add(1);
            }
        }

        let status = if !has_media {
            MprisPlaybackStatus::Stopped
        } else if self.player.is_paused {
            MprisPlaybackStatus::Paused
        } else {
            MprisPlaybackStatus::Playing
        };

        let title = if has_media {
            self.mpv
                .get_property::<String>("media-title")
                .ok()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    std::path::Path::new(&path)
                        .file_stem()
                        .map(|s| s.to_string_lossy().to_string())
                })
                .unwrap_or_default()
        } else {
            String::new()
        };

        let artist = if has_media {
            self.mpv
                .get_property::<String>("metadata/by-key/artist")
                .or_else(|_| self.mpv.get_property::<String>("metadata/by-key/ARTIST"))
                .unwrap_or_default()
        } else {
            String::new()
        };

        let album = if has_media {
            self.mpv
                .get_property::<String>("metadata/by-key/album")
                .or_else(|_| self.mpv.get_property::<String>("metadata/by-key/ALBUM"))
                .unwrap_or_default()
        } else {
            String::new()
        };

        let duration_us = if has_media {
            (self.mpv.get_property::<f64>("duration").unwrap_or(0.0).max(0.0) * 1_000_000.0) as i64
        } else {
            0
        };
        let position_us = if has_media {
            (self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0).max(0.0) * 1_000_000.0) as i64
        } else {
            0
        };
        let rate = self.mpv.get_property::<f64>("speed").unwrap_or(1.0);
        let volume = (self.controls.volume / 100.0).clamp(0.0, 1.0);
        let can_go_previous = self.playlist.current_index.is_some_and(|i| i > 0);
        let can_go_next = self
            .playlist
            .current_index
            .is_some_and(|i| i + 1 < self.playlist.items.len());

        let bg = bg_dark();
        let cy = accent_cyan();
        let pu = accent_purple();
        let rd = accent_red();
        let or = accent_orange();
        let gr = accent_green();
        let palette = ArtPalette {
            bg: [bg.r(), bg.g(), bg.b()],
            cyan: [cy.r(), cy.g(), cy.b()],
            purple: [pu.r(), pu.g(), pu.b()],
            red: [rd.r(), rd.g(), rd.b()],
            orange: [or.r(), or.g(), or.b()],
            green: [gr.r(), gr.g(), gr.b()],
        };
        let pos_s = if has_media {
            self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0).max(0.0)
        } else {
            0.0
        };
        let is_actively_playing = has_media && !self.player.is_paused;
        let art_url = self.mpris.ensure_artwork(
            if has_media { &path } else { "" },
            pos_s,
            is_actively_playing,
            palette,
            ctx,
        );

        self.mpris.update(MprisSnapshot {
            status,
            track_id: self.mpris_track_seq,
            path,
            title,
            artist,
            album,
            duration_us,
            position_us,
            volume,
            rate,
            can_go_next,
            can_go_previous,
            art_url,
        });
    }

    fn render_classic_ui(&mut self, ui: &mut egui::Ui, is_playing: bool, _active_stem: Option<&str>) {
        let classic_bounds = ui.max_rect();
        self.other.sync_from_mpv(&self.mpv, &self.lang);
        let preview_ts = if self.playlist.current_index.is_none() {
            self.playlist
                .items
                .get(self.playlist.selected_idx)
                .and_then(|p| self.config.get_timestamp(p))
        } else {
            None
        };

        let is_dragging_files = !self.explorer.dragged_files.is_empty();
        let current_path = self.current_media_path();
        let preview_path = self.bar_preview_path();
        let skip_ranges = self.skip.effective_ranges(preview_path.as_deref());
        let skip_preview_dur = self.skip_preview_duration(preview_path.as_deref(), &skip_ranges);
        let mut bar_outcome: Option<fullscreen_control::UnifiedBarOutcome> = None;

        // Unified control bar docked at the bottom in Classic windowed mode
        egui::Panel::bottom("classic_transport_bar")
            .exact_size(74.0)
            .frame(
                egui::Frame::new()
                    .fill(bg_panel())
                    .stroke(egui::Stroke::new(1.0, border_inactive()))
                    .inner_margin(Vec2::new(12.0, 6.0)),
            )
            .show(ui, |ui| {
                let pip_any = self.is_pip_any();
                bar_outcome = Some(FullscreenControls::draw_unified_bar(
                    ui,
                    &self.mpv,
                    &mut self.controls,
                    &mut self.other,
                    is_playing,
                    self.player.is_paused,
                    preview_ts,
                    self.classic_side == ClassicSidePanel::Playlist,
                    is_dragging_files,
                    false,
                    &skip_ranges,
                    self.skip.bypass_range(),
                    self.skip.active,
                    self.skip.open,
                    pip_any,
                    skip_preview_dur,
                    &self.lang,
                ));
            });

        if let Some(outcome) = bar_outcome {
            if let Some(new_pos) = outcome.seeked_to {
                self.on_manual_seek(new_pos, &skip_ranges);
            }
            if let Some(entry) = outcome.skip_chapter_picked {
                self.jump_to_chapter_entry(entry);
            }
            if let Some((ht, hpos, trect, dur)) = outcome.hover_preview
                && !self.skip.open
            {
                let has_video = is_playing
                    && self.mpv.get_property::<i64>("video-params/w").unwrap_or(0) > 0;
                self.timeline_preview.show_hover_preview(
                    ui.ctx(),
                    trect,
                    hpos,
                    ht,
                    dur,
                    current_path.as_deref(),
                    has_video,
                    &skip_ranges,
                    classic_bounds,
                    &self.lang,
                );
            }
            if let Some(act) = outcome.action {
                self.handle_control_action(act);
            }
            if outcome.dropped_on_playlist {
                let files = std::mem::take(&mut self.explorer.dragged_files);
                self.add_files_to_playlist(files);
            }
            if outcome.toggle_playlist {
                self.classic_side = if self.classic_side == ClassicSidePanel::Playlist {
                    ClassicSidePanel::None
                } else {
                    ClassicSidePanel::Playlist
                };
                menu::save_playlist_open(self.classic_side != ClassicSidePanel::None);
            }
            if outcome.toggle_skip {
                self.skip
                    .toggle_open(current_path.as_deref(), &self.mpv, &mut self.player.is_paused);
            }
            if outcome.toggle_pip {
                self.enter_pip(ui.ctx());
            }
            if outcome.toggle_fullscreen {
                self.fs_return_to_pip = false;
                self.fs_return_layout = UiLayout::Classic;
                self.fullscreen.set_mode(ui.ctx(), ViewMode::Fullscreen);
            }
        }

        // Main classic player area + optional right-side drawer
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(bg_dark()).inner_margin(6.0))
            .show(ui, |ui| {
                let total_rect = ui.available_rect_before_wrap();
                let gap = 8.0_f32;
                let side_w = if self.classic_side != ClassicSidePanel::None {
                    340.0_f32.min((total_rect.width() * 0.42).max(220.0))
                } else {
                    0.0
                };
                let video_w = if side_w > 0.0 {
                    (total_rect.width() - side_w - gap).max(260.0)
                } else {
                    total_rect.width()
                };

                let video_rect =
                    egui::Rect::from_min_size(total_rect.min, Vec2::new(video_w, total_rect.height()));
                self.last_classic_video_rect = Some(video_rect);
                self.last_player_rect = Some(video_rect);

                ui.scope_builder(egui::UiBuilder::new().max_rect(video_rect), |ui| {
                    ui.set_clip_rect(video_rect);
                    let drop_hover = is_dragging_files
                        && ui.input(|i| {
                            i.pointer
                                .interact_pos()
                                .or_else(|| i.pointer.hover_pos())
                                .is_some_and(|pos| video_rect.contains(pos))
                        });
                    if drop_hover && ui.input(|i| i.pointer.primary_released()) {
                        let files = std::mem::take(&mut self.explorer.dragged_files);
                        if !files.is_empty() {
                            self.play_direct_files(files);
                        }
                    }

                    egui::Frame::new()
                        .fill(Color32::BLACK)
                        .corner_radius(egui::CornerRadius::same(4))
                        .inner_margin(0.0)
                        .outer_margin(0.0)
                        .show(ui, |ui| {
                            let sz = ui.available_size();
                            ui.set_min_size(sz);
                            ui.set_max_size(sz);
                            let p_int = self.player.ui(ui, is_playing);
                            self.handle_video_interaction(
                                ui.ctx(),
                                p_int.clicked,
                                p_int.double_clicked,
                                p_int.drag_started,
                                false,
                                UiLayout::Classic,
                            );
                        });

                    ui.painter().rect_stroke(
                        video_rect,
                        egui::CornerRadius::same(4),
                        egui::Stroke::new(
                            if drop_hover { 2.0 } else { 1.0 },
                            if drop_hover { accent_green() } else { border_inactive() },
                        ),
                        egui::StrokeKind::Inside,
                    );
                });

                if side_w > 0.0 {
                    let side_rect = egui::Rect::from_min_size(
                        egui::Pos2::new(total_rect.left() + video_w + gap, total_rect.top()),
                        Vec2::new(side_w, total_rect.height()),
                    );
                    let tabs_rect = egui::Rect::from_min_size(
                        side_rect.min,
                        Vec2::new(side_rect.width(), playlist_overlay::SIDE_TAB_HEIGHT),
                    );
                    let content_rect = egui::Rect::from_min_max(
                        egui::Pos2::new(
                            side_rect.left(),
                            tabs_rect.bottom() + playlist_overlay::SIDE_TAB_GAP,
                        ),
                        side_rect.max,
                    );

                    ui.scope_builder(egui::UiBuilder::new().max_rect(side_rect), |ui| {
                        ui.set_clip_rect(side_rect);
                        let is_explorer_tab = self.classic_side == ClassicSidePanel::Explorer;
                        let (clicked_tab, dropped_on_tab) = PlaylistOverlay::draw_side_tabs(
                            ui,
                            tabs_rect,
                            is_explorer_tab,
                            &self.lang,
                            false,
                            is_dragging_files,
                        );
                        if dropped_on_tab {
                            let files = std::mem::take(&mut self.explorer.dragged_files);
                            self.add_files_to_playlist(files);
                        } else if let Some(target_explorer) = clicked_tab {
                            self.classic_side = if target_explorer {
                                self.active_pane = ActivePane::Explorer;
                                ClassicSidePanel::Explorer
                            } else {
                                self.active_pane = ActivePane::Playlist;
                                ClassicSidePanel::Playlist
                            };
                        }

                        ui.scope_builder(egui::UiBuilder::new().max_rect(content_rect), |ui| {
                            ui.set_clip_rect(content_rect);
                            match self.classic_side {
                                ClassicSidePanel::Playlist => {
                                    self.last_playlist_rect = Some(content_rect);
                                    let (clicked, action, dropped) = self.playlist.ui_with_options(
                                        ui,
                                        self.active_pane == ActivePane::Playlist,
                                        &self.lang,
                                        is_dragging_files,
                                        &self.config,
                                        false,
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
                                }
                                ClassicSidePanel::Explorer => {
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
                                }
                                ClassicSidePanel::None => {}
                            }
                        });
                    });
                }
            });
    }
}

impl Drop for SparkPlayerApp {
    fn drop(&mut self) {
        #[cfg(target_os = "linux")]
        {
            self.pip_pending_start = None;
            if let Some(session) = self.wayland_pip.take() {
                session.stop_and_join();
            }
        }
        self.inhibitor.set_active(false);
        let _ = self.sync_bg_playlist_state(None);
        if let Ok(mut state) = self.bg_playlist.lock() {
            state.shutdown = true;
        }
        self.save_current_timestamp();
        self.config
            .save_playlist(&self.playlist.items, self.playlist.selected_idx);
        self.menu.layout.save();
        let pl_open = if self.fullscreen.mode != ViewMode::Normal {
            self.pl_overlay.visible
        } else {
            self.classic_side != ClassicSidePanel::None
        };
        menu::save_playlist_open(pl_open);
        self.skip.save();
    }
}

impl SparkPlayerApp {
    fn collect_dropped_path(path: &std::path::Path, out: &mut Vec<PathBuf>) {
        if path.as_os_str().is_empty() {
            return;
        }
        let real_direct = detect::resolve_real_path(path);
        if real_direct.is_dir() {
            collect_media_in_dir(&real_direct, true, out);
            return;
        }
        if real_direct.is_file() {
            if !out.contains(&real_direct) {
                out.push(real_direct);
            }
            return;
        }
        let raw = path.to_string_lossy();
        let trimmed = raw.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            return;
        }
        let decoded = decode_file_uri(trimmed);
        for candidate in [PathBuf::from(&decoded), PathBuf::from(trimmed)] {
            let real = detect::resolve_real_path(&candidate);
            if real.is_dir() {
                collect_media_in_dir(&real, true, out);
                return;
            }
            if real.is_file() {
                if !out.contains(&real) {
                    out.push(real);
                }
                return;
            }
        }
    }

    fn capture_dropped_files(&mut self, ctx: &egui::Context, raw_input: &egui::RawInput) {
        if raw_input.dropped_files.is_empty() {
            return;
        }
        for df in &raw_input.dropped_files {
            Self::collect_dropped_path(df.path(), &mut self.pending_dropped_files);
        }
        ctx.request_repaint();
    }

    fn handle_external_file_drop(&mut self, ctx: &egui::Context, _win_rect: egui::Rect) {
        let mut files = std::mem::take(&mut self.pending_dropped_files);
        let (dropped, mut hovered_count, mut drop_pos) = ctx.input(|i| {
            (
                i.raw.dropped_files.clone(),
                i.raw.hovered_files.len(),
                i.pointer.interact_pos().or_else(|| i.pointer.hover_pos()),
            )
        });

        for df in dropped {
            Self::collect_dropped_path(df.path(), &mut files);
        }

        #[cfg(target_os = "linux")]
        if let Some(ref mut wdnd) = self.wayland_dnd {
            let ev = wdnd.poll();
            for p in ev.dropped_files {
                Self::collect_dropped_path(&p, &mut files);
            }
            if ev.hovering {
                hovered_count = hovered_count.max(1);
                ctx.request_repaint_after(std::time::Duration::from_millis(50));
            }
            if let Some((x, y)) = ev.drop_pos.or(ev.hover_pos) {
                drop_pos = Some(egui::pos2(x, y));
            }
        }

        let on_playlist = self
            .last_playlist_rect
            .is_some_and(|r| drop_pos.is_some_and(|p| r.contains(p)));
        let on_player = !on_playlist
            && self
                .last_player_rect
                .is_some_and(|r| drop_pos.is_some_and(|p| r.contains(p)));

        if !files.is_empty() {
            if on_playlist {
                self.add_files_to_playlist(files);
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            } else if on_player {
                self.play_direct_files(files);
                ctx.send_viewport_cmd(egui::ViewportCommand::Minimized(false));
                ctx.send_viewport_cmd(egui::ViewportCommand::Focus);
            }
            ctx.request_repaint();
            return;
        }

        let draw_rect = if on_playlist {
            self.last_playlist_rect.unwrap_or(egui::Rect::NOTHING)
        } else if on_player {
            self.last_player_rect.unwrap_or(egui::Rect::NOTHING)
        } else {
            egui::Rect::NOTHING
        };
        if hovered_count > 0 && draw_rect.width() > 20.0 && draw_rect.height() > 20.0 {
            let painter = ctx.layer_painter(egui::LayerId::new(
                egui::Order::Tooltip,
                egui::Id::unique("external_file_drop_overlay"),
            ));
            painter.rect_filled(
                draw_rect,
                egui::CornerRadius::same(8),
                Color32::from_rgba_unmultiplied(0, 0, 0, 75),
            );
            painter.rect_stroke(
                draw_rect.shrink(2.0),
                egui::CornerRadius::same(8),
                egui::Stroke::new(3.0, accent_green()),
                egui::StrokeKind::Inside,
            );
            let label = if hovered_count == 1 {
                format!("+ 1 {}", self.lang.t("File (f)").replace(" (f)", ""))
            } else {
                format!("+ {} {}", hovered_count, self.lang.t("Files"))
            };
            let badge_rect = egui::Rect::from_center_size(draw_rect.center(), Vec2::new(200.0, 48.0));
            painter.rect_filled(
                badge_rect,
                egui::CornerRadius::same(10),
                Color32::from_rgba_unmultiplied(18, 18, 28, 230),
            );
            painter.rect_stroke(
                badge_rect,
                egui::CornerRadius::same(10),
                egui::Stroke::new(2.0, accent_green()),
                egui::StrokeKind::Inside,
            );
            painter.text(
                badge_rect.center(),
                egui::Align2::CENTER_CENTER,
                label,
                egui::FontId::proportional(17.0),
                accent_green(),
            );
            ctx.request_repaint();
        }
    }
}

impl eframe::App for SparkPlayerApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        if theme::is_noctalia_active() {
            setup_theme(ui.ctx());
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(400));
        }
        self.sync_playback_state(ui.ctx());
        self.handle_external_file_drop(ui.ctx(), ui.max_rect());
        #[cfg(target_os = "linux")]
        if self.wayland_dnd.is_some() { ui.ctx().request_repaint_after(std::time::Duration::from_millis(100)); }
        #[cfg(target_os = "linux")]
        if let Some((pw, ph, started_at)) = self.pip_pending_start {
            if self.player.is_render_suspended() {
                self.pip_pending_start = None;
                if let Some(session) = wayland_pip::WaylandPipSession::start(
                    Arc::clone(&self.mpv),
                    ui.ctx().clone(),
                    pw,
                    ph,
                    self.player.saved_vid(),
                ) {
                    self.wayland_pip = Some(session);
                } else {
                    eprintln!("[sparkmpv-pip] WaylandPipSession::start failed, falling back to egui PiP");
                    self.player.request_resume_render_ctx();
                    self.enter_pip_fallback(ui.ctx(), pw as f32, ph as f32);
                }
            } else if started_at.elapsed().as_millis() > 500 {
                eprintln!("[sparkmpv-pip] render suspend timed out (>500ms), falling back to egui PiP");
                self.pip_pending_start = None;
                self.player.cancel_suspend_render_ctx();
                self.enter_pip_fallback(ui.ctx(), pw as f32, ph as f32);
            } else {
                ui.ctx().request_repaint();
            }
        }
        #[cfg(target_os = "linux")]
        if self.wayland_pip.is_some() {
            let media_actions = self
                .wayland_pip
                .as_ref()
                .map(|s| s.take_media_actions())
                .unwrap_or_default();
            for act in media_actions {
                match act {
                    wayland_pip::PipMediaAction::Next => {
                        self.handle_control_action(ControlAction::Next);
                    }
                    wayland_pip::PipMediaAction::Prev => {
                        self.handle_control_action(ControlAction::Prev);
                    }
                    wayland_pip::PipMediaAction::Stop => {
                        self.handle_control_action(ControlAction::Stop);
                    }
                }
            }
            if let Ok(v) = self.mpv.get_property::<f64>("volume") {
                let muted = self.mpv.get_property::<bool>("mute").unwrap_or(false);
                self.controls.volume = if muted { 0.0 } else { v.clamp(0.0, 100.0) };
                if v > 0.0 {
                    self.controls.prev_volume = v.clamp(0.0, 100.0);
                }
            }
            if self.wayland_pip.as_ref().is_some_and(|s| s.is_closed()) {
                let to_fs = self
                    .wayland_pip
                    .as_ref()
                    .is_some_and(|s| s.wants_fullscreen());
                if to_fs {
                    self.exit_pip_to_fullscreen(ui.ctx());
                } else {
                    self.exit_pip(ui.ctx());
                }
            } else {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        self.last_playlist_rect = None;
        self.last_player_rect = None;
        self.handle_mpris_commands(ui);
        self.sync_mpris(ui.ctx());

        let is_playing = self.playlist.current_index.is_some()
            || !self
                .mpv
                .get_property::<String>("path")
                .unwrap_or_default()
                .is_empty();

        if is_playing && !self.player.is_paused {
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
        self.tick_pending_video_click(ui.ctx());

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

        let current_path = self.current_media_path();
        let has_video =
            is_playing && self.mpv.get_property::<i64>("video-params/w").unwrap_or(0) > 0;
        let cur_preview_dur = if is_playing {
            self.mpv.get_property::<f64>("duration").unwrap_or(0.0)
        } else {
            0.0
        };
        self.timeline_preview
            .sync(ui.ctx(), current_path.as_deref(), cur_preview_dur, has_video);
        if self
            .cleanup
            .ui(ui.ctx(), ui.max_rect(), &mut self.config, &mut self.skip, &self.lang)
        {
            self.push_bg_playlist_state(false);
        }
        if self.pip_active {
            self.render_pip_ui(ui, is_playing);
            return;
        }
        if self.fullscreen.mode != ViewMode::Normal {
            let preview_path = self.bar_preview_path();
            let skip_ranges = self.skip.effective_ranges(preview_path.as_deref());
            let skip_preview_dur = self.skip_preview_duration(preview_path.as_deref(), &skip_ranges);
            let mut fs_menu_action: Option<MenuAction> = None;
            egui::CentralPanel::default()
                .frame(egui::Frame::new().fill(Color32::BLACK).inner_margin(0.0))
                .show(ui, |ui| {
                    let screen_rect = ui.max_rect();
                    self.last_player_rect = Some(screen_rect);
                    let video_resp =
                        ui.allocate_rect(screen_rect, egui::Sense::click_and_drag());
                    if is_playing {
                        self.player.paint_playback(ui.ctx(), ui.painter(), screen_rect);
                    } else {
                        self.player.paint_mire(ui.ctx(), ui.painter(), screen_rect);
                    }

                    let (menu_act, top_menu_visible) = self.menu.ui_fullscreen_hover(
                        ui,
                        screen_rect,
                        &mut self.lang,
                        &mut self.config,
                    );
                    fs_menu_action = menu_act;

                    let preview_ts = if self.playlist.current_index.is_none() {
                        self.playlist
                            .items
                            .get(self.playlist.selected_idx)
                            .and_then(|p| self.config.get_timestamp(p))
                    } else {
                        None
                    };

                    let (pl_action, ex_added, ex_direct, pl_dropped) = self.pl_overlay.ui(
                        ui,
                        screen_rect,
                        self.fs_controls.controls_visible,
                        &mut self.playlist,
                        &mut self.explorer,
                        &self.lang,
                        &mut self.config,
                    );
                    if pl_dropped {
                        let files = std::mem::take(&mut self.explorer.dragged_files);
                        self.add_files_to_playlist(files);
                    }
                    if let Some(paths) = ex_added {
                        self.add_files_to_playlist(paths);
                    }
                    if let Some(path) = ex_direct {
                        self.play_direct_file(path);
                    }
                    if let Some(act) = pl_action {
                        self.handle_playlist_action(act);
                    }

                    let is_dragging_files = !self.explorer.dragged_files.is_empty();
                    let pip_any = self.is_pip_any();
                    let outcome = self.fs_controls.ui(
                        ui,
                        screen_rect,
                        &self.mpv,
                        &mut self.controls,
                        &mut self.other,
                        is_playing,
                        self.player.is_paused,
                        preview_ts,
                        self.pl_overlay.visible && !self.pl_overlay.show_explorer,
                        self.pl_overlay.last_hovered || top_menu_visible,
                        is_dragging_files,
                        &skip_ranges,
                        self.skip.bypass_range(),
                        self.skip.active,
                        self.skip.open,
                        pip_any,
                        skip_preview_dur,
                        &self.lang,
                    );

                    if let Some(new_pos) = outcome.seeked_to {
                        self.on_manual_seek(new_pos, &skip_ranges);
                    }
                    if let Some(entry) = outcome.skip_chapter_picked {
                        self.jump_to_chapter_entry(entry);
                    }
                    if let Some((ht, hpos, trect, dur)) = outcome.hover_preview
                        && !self.skip.open
                    {
                        self.timeline_preview.show_hover_preview(
                            ui.ctx(),
                            trect,
                            hpos,
                            ht,
                            dur,
                            current_path.as_deref(),
                            has_video,
                            &skip_ranges,
                            screen_rect,
                            &self.lang,
                        );
                    }
                    if outcome.dropped_on_playlist {
                        let files = std::mem::take(&mut self.explorer.dragged_files);
                        self.add_files_to_playlist(files);
                    }
                    if let Some(act) = outcome.action {
                        self.handle_control_action(act);
                    }
                    if outcome.toggle_playlist {
                        if !self.pl_overlay.visible {
                            self.pl_overlay.visible = true;
                            self.pl_overlay.show_explorer = false;
                        } else if self.pl_overlay.show_explorer {
                            self.pl_overlay.show_explorer = false;
                        } else {
                            self.pl_overlay.visible = false;
                        }
                        menu::save_playlist_open(self.pl_overlay.visible);
                    }
                    if outcome.toggle_skip {
                        self.skip.toggle_open(
                            current_path.as_deref(),
                            &self.mpv,
                            &mut self.player.is_paused,
                        );
                    }
                    if outcome.toggle_pip {
                        self.enter_pip(ui.ctx());
                    }
                    if outcome.toggle_fullscreen {
                        self.exit_fullscreen_smart(ui.ctx());
                    } else {
                        self.handle_video_interaction(
                            ui.ctx(),
                            video_resp.clicked_by(egui::PointerButton::Primary),
                            video_resp.double_clicked(),
                            video_resp.drag_started_by(egui::PointerButton::Primary),
                            true,
                            self.fs_return_layout,
                        );
                    }
                    if let Some(seek_pos) = self.skip.ui(
                        ui,
                        screen_rect,
                        &self.mpv,
                        &mut self.player.is_paused,
                        current_path.as_deref(),
                        102.0,
                        &self.lang,
                    ) {
                        self.mpris
                            .notify_seeked((seek_pos.max(0.0) * 1_000_000.0) as i64);
                    }
                    self.paint_video_osd(ui.ctx(), screen_rect);
                    let osd_top = if top_menu_visible { 36.0 } else { 12.0 };
                    let osd_rect = if self.pl_overlay.visible && self.fs_controls.controls_visible {
                        let panel_w = 340.0_f32.min((screen_rect.width() * 0.42).max(260.0));
                        egui::Rect::from_min_max(
                            screen_rect.min,
                            egui::Pos2::new(
                                (screen_rect.right() - panel_w - 24.0)
                                    .max(screen_rect.left() + 120.0),
                                screen_rect.bottom(),
                            ),
                        )
                    } else {
                        screen_rect
                    };
                    osd::paint(
                        ui.ctx(),
                        osd_rect,
                        &self.mpv,
                        &self.config,
                        is_playing,
                        osd_top,
                        self.menu.auto_quit.quit_target(),
                        self.auto_quit_extra_secs(is_playing),
                    );
                });
            if let Some(menu_action) = fs_menu_action {
                self.handle_menu_action(ui.ctx(), menu_action);
            }
            return;
        }

        if let Some(menu_action) = self.menu.ui(
            ui,
            &mut self.lang,
            &mut self.config,
            active_stem.as_deref(),
            self.fs_overlay.active,
        ) {
            self.handle_menu_action(ui.ctx(), menu_action);
        }

        if self.menu.layout == UiLayout::Classic {
            self.render_classic_ui(ui, is_playing, active_stem.as_deref());
            let dock_rect = self
                .last_classic_video_rect
                .unwrap_or_else(|| ui.max_rect());
            if let Some(seek_pos) = self.skip.ui(
                ui,
                dock_rect,
                &self.mpv,
                &mut self.player.is_paused,
                current_path.as_deref(),
                10.0,
                &self.lang,
            ) {
                self.mpris
                    .notify_seeked((seek_pos.max(0.0) * 1_000_000.0) as i64);
            }
            self.paint_video_osd(ui.ctx(), dock_rect);
            osd::paint(
                ui.ctx(),
                dock_rect,
                &self.mpv,
                &self.config,
                is_playing,
                10.0,
                self.menu.auto_quit.quit_target(),
                self.auto_quit_extra_secs(is_playing),
            );
            return;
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
                    self.last_player_rect = Some(ui.max_rect());
                    self.fs_overlay.paint_background_video(
                        ui.painter(),
                        ui.ctx(),
                        &mut self.player,
                        ui.max_rect(),
                        is_playing,
                    );
                    let ov_bg_resp = ui.interact(
                        ui.max_rect(),
                        egui::Id::unique("overlay_bg_video"),
                        egui::Sense::click_and_drag(),
                    );
                    self.handle_video_interaction(
                        ui.ctx(),
                        ov_bg_resp.clicked_by(egui::PointerButton::Primary),
                        ov_bg_resp.double_clicked(),
                        ov_bg_resp.drag_started_by(egui::PointerButton::Primary),
                        false,
                        UiLayout::SparkGrid,
                    );
                    self.paint_video_osd(ui.ctx(), ui.max_rect());
                    osd::paint(
                        ui.ctx(),
                        ui.max_rect(),
                        &self.mpv,
                        &self.config,
                        is_playing,
                        10.0,
                        self.menu.auto_quit.quit_target(),
                        self.auto_quit_extra_secs(is_playing),
                    );
                }

                let panel_rect = ui.available_rect_before_wrap();
                let gap = 10.0_f32;
                let left_w = ((panel_rect.width() - gap) * 0.5).floor();
                let right_w = (panel_rect.width() - left_w - gap).max(200.0);
                let top_h = ((panel_rect.height() - gap) * 0.5).floor();
                let bot_h = (panel_rect.height() - top_h - gap).max(100.0);

                let playlist_rect =
                    egui::Rect::from_min_size(panel_rect.min, Vec2::new(left_w, top_h));
                let explorer_rect = egui::Rect::from_min_size(
                    egui::Pos2::new(panel_rect.left(), panel_rect.top() + top_h + gap),
                    Vec2::new(left_w, bot_h),
                );
                let player_rect = egui::Rect::from_min_size(
                    egui::Pos2::new(panel_rect.left() + left_w + gap, panel_rect.top()),
                    Vec2::new(right_w, top_h),
                );
                let other_rect = egui::Rect::from_min_size(
                    egui::Pos2::new(
                        panel_rect.left() + left_w + gap,
                        panel_rect.top() + top_h + gap,
                    ),
                    Vec2::new(right_w, bot_h),
                );

                let is_dragging_files = !self.explorer.dragged_files.is_empty();

                ui.scope_builder(egui::UiBuilder::new().max_rect(playlist_rect), |ui| {
                    ui.set_clip_rect(playlist_rect);
                    self.last_playlist_rect = Some(playlist_rect);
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

                ui.scope_builder(egui::UiBuilder::new().max_rect(explorer_rect), |ui| {
                    ui.set_clip_rect(explorer_rect);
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

                ui.scope_builder(egui::UiBuilder::new().max_rect(player_rect), |ui| {
                    ui.set_clip_rect(player_rect);
                    self.last_player_rect = Some(player_rect);
                    let player_drop_hover = is_dragging_files
                        && ui.input(|i| {
                            i.pointer
                                .interact_pos()
                                .or_else(|| i.pointer.hover_pos())
                                .is_some_and(|pos| player_rect.contains(pos))
                        });
                    if player_drop_hover && ui.input(|i| i.pointer.primary_released()) {
                        let files = std::mem::take(&mut self.explorer.dragged_files);
                        if !files.is_empty() {
                            self.play_direct_files(files);
                        }
                    }

                    let is_player_sel =
                        self.active_pane == ActivePane::Player || player_drop_hover;
                    let p_border_col = if is_player_sel {
                        accent_green()
                    } else {
                        border_inactive()
                    };
                    let p_border_w = if is_player_sel { 1.5 } else { 1.0 };
                    let p_fill = ui.style().visuals.window_fill;
                    let frame_resp = egui::Frame::new()
                        .fill(p_fill)
                        .corner_radius(egui::CornerRadius::same(8))
                        .inner_margin(Vec2::new(10.0, 8.0))
                        .outer_margin(0.0)
                        .show(ui, |ui| {
                            let inner_sz = ui.available_size();
                            ui.set_min_size(inner_sz);
                            ui.set_max_size(inner_sz);
                            let preview_ts = if self.playlist.current_index.is_none() {
                                self.playlist
                                    .items
                                    .get(self.playlist.selected_idx)
                                    .and_then(|p| self.config.get_timestamp(p))
                            } else {
                                None
                            };

                            let video_h = (ui.available_height() - 78.0).max(40.0);
                            let mut grid_osd_rect = egui::Rect::NOTHING;
                            ui.allocate_ui(Vec2::new(ui.available_width(), video_h), |ui| {
                                grid_osd_rect = ui.max_rect();
                                if !self.fs_overlay.active {
                                    let p_int = self.player.ui(ui, is_playing);
                                    self.handle_video_interaction(
                                        ui.ctx(),
                                        p_int.clicked,
                                        p_int.double_clicked,
                                        p_int.drag_started,
                                        false,
                                        UiLayout::SparkGrid,
                                    );
                                } else {
                                    let (_, ov_resp) = ui.allocate_exact_size(
                                        ui.available_size(),
                                        egui::Sense::click_and_drag(),
                                    );
                                    self.handle_video_interaction(
                                        ui.ctx(),
                                        ov_resp.clicked_by(egui::PointerButton::Primary),
                                        ov_resp.double_clicked(),
                                        ov_resp.drag_started_by(egui::PointerButton::Primary),
                                        false,
                                        UiLayout::SparkGrid,
                                    );
                                }
                            });
                            if !self.fs_overlay.active {
                                self.paint_video_osd(ui.ctx(), grid_osd_rect);
                                osd::paint(
                                    ui.ctx(),
                                    grid_osd_rect,
                                    &self.mpv,
                                    &self.config,
                                    is_playing,
                                    6.0,
                                    self.menu.auto_quit.quit_target(),
                                    self.auto_quit_extra_secs(is_playing),
                                );
                            }

                            ui.add_space(4.0);

                            let preview_path = self.bar_preview_path();
                            let skip_ranges = self.skip.effective_ranges(preview_path.as_deref());
                            let skip_preview_dur = self.skip_preview_duration(preview_path.as_deref(), &skip_ranges);
                            let mut grid_hover = None;
                            let mut grid_seek = None;
                            if let Some(act) = self.controls.ui(
                                ui,
                                &self.mpv,
                                is_playing,
                                self.player.is_paused,
                                preview_ts,
                                &skip_ranges,
                                self.skip.active,
                                skip_preview_dur,
                                &mut grid_hover,
                                &mut grid_seek,
                                &self.lang,
                            ) {
                                self.handle_control_action(act);
                            }
                            if let Some(new_pos) = grid_seek {
                                self.on_manual_seek(new_pos, &skip_ranges);
                            }
                            if let Some((ht, hpos, trect, dur)) = grid_hover
                                && !self.skip.open
                            {
                                self.timeline_preview.show_hover_preview(
                                    ui.ctx(),
                                    trect,
                                    hpos,
                                    ht,
                                    dur,
                                    current_path.as_deref(),
                                    has_video,
                                    &skip_ranges,
                                    panel_rect,
                                    &self.lang,
                                );
                            }
                        });
                    let p_rect = frame_resp.response.rect;
                    ui.painter().rect_stroke(
                        p_rect,
                        egui::CornerRadius::same(8),
                        egui::Stroke::new(p_border_w, p_border_col),
                        egui::StrokeKind::Inside,
                    );
                    let clicked = ui.input(|i| {
                        (!crate::menu::is_menu_blocking_clicks() && i.pointer.primary_clicked())
                            && i.pointer
                                .interact_pos()
                                .map_or(false, |pos| p_rect.contains(pos))
                    });
                    if clicked {
                        self.active_pane = ActivePane::Player;
                    }
                });

                ui.scope_builder(egui::UiBuilder::new().max_rect(other_rect), |ui| {
                    ui.set_clip_rect(other_rect);
                    let other_skip_ranges = self.skip.effective_ranges(current_path.as_deref());
                    let (clicked, picked_skip) = self.other.ui(
                        ui,
                        &self.mpv,
                        self.active_pane == ActivePane::Other,
                        &other_skip_ranges,
                        self.skip.bypass_range(),
                        &self.lang,
                    );
                    if clicked {
                        self.active_pane = ActivePane::Other;
                    }
                    if let Some(entry) = picked_skip {
                        self.jump_to_chapter_entry(entry);
                    }
                });
            });
    }
}

pub struct CliArgs {
    pub files: Vec<PathBuf>,
    pub initial_dir: Option<PathBuf>,
    pub from_dir: bool,
    pub append: bool,
    pub show_help: bool,
}

fn decode_file_uri(raw: &str) -> String {
    let Some(rest) = raw.strip_prefix("file://") else {
        return raw.to_string();
    };
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(hex_str) = std::str::from_utf8(&bytes[i + 1..i + 3])
            && let Ok(b) = u8::from_str_radix(hex_str, 16)
        {
            out.push(b);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn collect_media_in_dir(dir: &std::path::Path, recursive: bool, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort_by(|a, b| {
        let an = a
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let bn = b
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        an.cmp(&bn)
    });
    for p in paths {
        let real = detect::resolve_real_path(&p);
        if real.is_dir() {
            if recursive {
                collect_media_in_dir(&real, true, out);
            }
        } else if real.is_file() && detect::detect_media_format(&real).is_some() && !out.contains(&real) {
            out.push(real);
        }
    }
}

fn parse_cli_args() -> CliArgs {
    let mut files: Vec<PathBuf> = Vec::new();
    let mut explicit_dirs: Vec<PathBuf> = Vec::new();
    let mut raw_paths: Vec<String> = Vec::new();
    let mut recursive = false;
    let mut append = true;
    let mut show_help = false;
    let mut after_double_dash = false;
    let mut args = std::env::args().skip(1);

    while let Some(arg) = args.next() {
        if !after_double_dash {
            match arg.as_str() {
                "--" => {
                    after_double_dash = true;
                    continue;
                }
                "-h" | "--help" => {
                    show_help = true;
                    continue;
                }
                "-r" | "--recursive" => {
                    recursive = true;
                    continue;
                }
                "-a" | "--append" => {
                    append = true;
                    continue;
                }
                "--replace" => {
                    append = false;
                    continue;
                }
                "-f" | "--file" => {
                    if let Some(file_arg) = args.next() {
                        raw_paths.push(file_arg);
                    }
                    continue;
                }
                "-d" | "--dir" | "--playlist" => {
                    if let Some(dir_arg) = args.next() {
                        let decoded = decode_file_uri(&dir_arg);
                        let p = PathBuf::from(&decoded);
                        let abs = std::fs::canonicalize(&p).unwrap_or(p);
                        explicit_dirs.push(abs);
                    }
                    continue;
                }
                _ => {}
            }
        }
        raw_paths.push(arg);
    }

    let mut initial_dir: Option<PathBuf> = None;
    let mut from_dir = false;

    for d in explicit_dirs {
        if d.is_dir() {
            from_dir = true;
            if initial_dir.is_none() {
                initial_dir = Some(d.clone());
            }
            collect_media_in_dir(&d, recursive, &mut files);
        }
    }

    for raw in raw_paths {
        let decoded = decode_file_uri(&raw);
        let p = PathBuf::from(&decoded);
        let abs = std::fs::canonicalize(&p).unwrap_or(p);
        if abs.is_dir() {
            from_dir = true;
            if initial_dir.is_none() {
                initial_dir = Some(abs.clone());
            }
            collect_media_in_dir(&abs, recursive, &mut files);
        } else if abs.is_file() {
            if initial_dir.is_none() {
                initial_dir = abs.parent().map(PathBuf::from);
            }
            if !files.contains(&abs) {
                files.push(abs);
            }
        }
    }

    CliArgs {
        files,
        initial_dir,
        from_dir,
        append,
        show_help,
    }
}

enum AppShell {
    ConfirmInstance {
        cli: Option<CliArgs>,
        lang: LangManager,
        gpa: Option<player::GetProcAddrArc>,
    },
    Running(Box<SparkPlayerApp>),
}

impl eframe::App for AppShell {
    fn raw_input_hook(&mut self, ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let AppShell::Running(app) = self {
            app.capture_dropped_files(ctx, raw_input);
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, frame: &mut eframe::Frame) {
        let mut launch_now = false;
        match self {
            AppShell::Running(app) => {
                app.ui(ui, frame);
                return;
            }
            AppShell::ConfirmInstance { lang, .. } => {
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::new()
                            .fill(bg_panel())
                            .inner_margin(Vec2::new(24.0, 20.0)),
                    )
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.add_space(6.0);
                            ui.label(
                                egui::RichText::new(format!(
                                    "⚠ {}",
                                    lang.entry("Instance already running").label
                                ))
                                .size(17.0)
                                .color(accent_orange())
                                .strong(),
                            );
                            ui.add_space(10.0);
                            ui.label(
                                egui::RichText::new(lang.entry("Another instance warning").label)
                                    .size(13.0)
                                    .color(text_main()),
                            );
                            ui.add_space(18.0);
                            ui.horizontal(|ui| {
                                ui.add_space((ui.available_width() - 256.0).max(0.0) * 0.5);
                                if ui
                                    .add_sized(
                                        [116.0, 32.0],
                                        egui::Button::new(lang.entry("Cancel").label),
                                    )
                                    .clicked()
                                {
                                    ui.ctx()
                                        .send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                                ui.add_space(16.0);
                                if ui
                                    .add_sized(
                                        [124.0, 32.0],
                                        egui::Button::new(
                                            egui::RichText::new(
                                                lang.entry("Open anyway").label,
                                            )
                                            .color(accent_orange())
                                            .strong(),
                                        ),
                                    )
                                    .clicked()
                                {
                                    launch_now = true;
                                }
                            });
                        });
                    });
            }
        }

        if launch_now
            && let AppShell::ConfirmInstance { cli, gpa, .. } = self
            && let Some(cli) = cli.take()
        {
            let gpa_owned = gpa.take();
            let lock = instance::acquire();
            let ctx = ui.ctx().clone();
            ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(Vec2::new(840.0, 520.0)));
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(Vec2::new(1280.0, 760.0)));
            *self = AppShell::Running(Box::new(SparkPlayerApp::new_from_parts(
                gpa_owned, ctx, cli, lock,
            )));
            ui.ctx().request_repaint();
        }
    }
}

fn main() -> eframe::Result {

    let cli = parse_cli_args();
    if cli.show_help {
        println!(
            "Usage: sparkmpv [OPTIONS] [FILE | DIR ...]\n\
             \n\
             Options:\n\
             \t-f, --file <FILE>             Add a media file to the end of the playlist and play (repeatable)\n\
             \t-d, --dir, --playlist <DIR>   Load all media files in DIR\n\
             \t-r, --recursive               Include subdirectories when loading a DIR\n\
             \t-a, --append                  Append to existing playlist and play (default)\n\
             \t--replace                     Replace existing playlist instead of appending\n\
             \t-h, --help                    Show this help message"
        );
        return Ok(());
    }

    let already_running = instance::has_running_instance();
    if already_running
        && !cli.files.is_empty()
        && instance::try_send_files(&cli.files, cli.append)
    {
        return Ok(());
    }
    let show_instance_warning = already_running && cli.files.is_empty();
    let (init_size, min_size) = if show_instance_warning {
        ([460.0, 195.0], [380.0, 165.0])
    } else {
        ([1280.0, 760.0], [840.0, 520.0])
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(init_size)
            .with_min_inner_size(min_size)
            .with_drag_and_drop(false)
            .with_title("SPARK-MPV"),
        renderer: eframe::Renderer::Glow,
        multisampling: 0,
        ..Default::default()
    };

    eframe::run_native(
        "SPARK-MPV",
        options,
        Box::new(move |cc| {
            if show_instance_warning {
                let config = AppConfig::load();
                set_active_theme(&config.theme);
                setup_theme(&cc.egui_ctx);
                let lang = LangManager::new(&config.language);
                Ok(Box::new(AppShell::ConfirmInstance {
                    cli: Some(cli),
                    lang,
                    gpa: cc.get_proc_address.clone(),
                }))
            } else {
                let lock = instance::acquire();
                Ok(Box::new(AppShell::Running(Box::new(
                    SparkPlayerApp::new(cc, cli, lock),
                ))))
            }
        }),
    )
}
