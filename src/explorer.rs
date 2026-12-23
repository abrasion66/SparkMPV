use crate::config::AppConfig;
use crate::detect::detect_media_format;
use crate::lang::LangManager;
use crate::search::ExplorerSearch;
use crate::{
    accent_cyan, accent_purple, accent_red, bg_card, border_inactive, text_main,
    text_muted,
};
use eframe::egui::{self, CornerRadius, CursorIcon, Key, RichText, Stroke, Vec2};
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::PathBuf;

#[cfg(target_os = "linux")]
pub fn detect_mounted_volumes() -> Vec<(String, PathBuf)> {
    let mut volumes = Vec::new();
    let local_fs = [
        "ext2", "ext3", "ext4", "btrfs", "xfs", "zfs", "ntfs", "ntfs3", "fuseblk", "vfat", "exfat",
    ];
    let sys_prefixes = [
        "/boot", "/efi", "/home", "/var", "/tmp", "/usr", "/opt", "/srv", "/etc", "/root",
        "/nix", "/snap", "/sys", "/proc", "/dev", "/lib",
    ];

    if let Ok(content) = fs::read_to_string("/proc/mounts") {
        for line in content.lines() {
            let parts: Vec<&str> = line.split_whitespace().collect();
            if parts.len() < 3 {
                continue;
            }
            let device = parts[0];
            let mount_point = parts[1].replace("\040", " ");
            let fs_type = parts[2];

            // Uniquement les périphériques blocs locaux (/dev/...)
            if !device.starts_with("/dev/") || device.starts_with("/dev/loop") {
                continue;
            }
            if !local_fs.contains(&fs_type) {
                continue;
            }
            if mount_point == "/" || sys_prefixes.iter().any(|p| mount_point.starts_with(p)) {
                continue;
            }
            // Dans /run, autoriser uniquement /run/media (clés USB / disques externes)
            if mount_point.starts_with("/run") && !mount_point.starts_with("/run/media") {
                continue;
            }

            let path = PathBuf::from(&mount_point);
            if path.is_dir() {
                let label = path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or(&mount_point)
                    .to_string();
                if !volumes.iter().any(|(_, p)| p == &path) {
                    volumes.push((label, path));
                }
            }
        }
    }

    volumes.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    volumes.insert(0, crate::detect::virtual_library_mount());
    volumes
}

#[derive(Clone)]
pub struct DirEntryItem {
    pub name: String,
    pub path: PathBuf,
    pub is_dir: bool,
    pub format_tag: Option<String>,
}

pub struct ExplorerPane {
    pub current_dir: PathBuf,
    pub entries: Vec<DirEntryItem>,
    pub selected_indices: BTreeSet<usize>,
    pub cursor_idx: usize,
    pub anchor_idx: Option<usize>,
    pub dragged_files: Vec<PathBuf>,
    scroll_to_cursor: bool,
    renaming_path: Option<PathBuf>,
    rename_buf: String,
    rename_focus: bool,
    confirm_del: Vec<PathBuf>,
    pub search: ExplorerSearch,
    last_selected_per_dir: HashMap<PathBuf, PathBuf>,
    pub filter_audio: bool,
    pub filter_video: bool,
    scan_gen: u64,
    scan_rx: Option<std::sync::mpsc::Receiver<(u64, PathBuf, Option<String>)>>,
}

fn is_format_allowed(fmt: &str, filter_audio: bool, filter_video: bool) -> bool {
    let is_audio = matches!(fmt, "MP3" | "FLAC" | "OGG" | "WAV" | "M4A" | "MOD" | "XM" | "IT" | "S3M");
    let is_video = matches!(fmt, "MKV" | "MP4" | "WEBM" | "MOV" | "AVI" | "MPEG" | "TS" | "FLV" | "WMV" | "3GP");
    !(is_audio && !filter_audio) && !(is_video && !filter_video)
}

fn has_matching_ext_hint(path: &std::path::Path, filter_audio: bool, filter_video: bool) -> bool {
    match path.extension().and_then(|e| e.to_str()) {
        None => true,
        Some(ext) => {
            let e = ext.to_ascii_lowercase();
            let is_aud = matches!(e.as_str(), "mp3" | "flac" | "ogg" | "opus" | "wav" | "m4a" | "aac" | "wma" | "mod" | "xm" | "it" | "s3m");
            let is_vid = matches!(e.as_str(), "mkv" | "mp4" | "m4v" | "webm" | "mov" | "avi" | "mpg" | "mpeg" | "ts" | "m2ts" | "mts" | "flv" | "wmv" | "3gp");
            (is_aud && filter_audio) || (is_vid && filter_video)
        }
    }
}

fn dir_has_matching_media(dir: &std::path::Path, filter_audio: bool, filter_video: bool, depth: usize) -> bool {
    if (!filter_audio && !filter_video) || depth > 2 {
        return false;
    }
    let Ok(rd) = fs::read_dir(dir) else {
        return false;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let raw = entry.file_name().to_string_lossy().to_string();
        if raw.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or_else(|_| path.is_dir());
        if is_dir {
            if dir_has_matching_media(&path, filter_audio, filter_video, depth + 1) {
                return true;
            }
        } else if has_matching_ext_hint(&path, filter_audio, filter_video)
            && let Some(fmt) = detect_media_format(&path)
            && fmt != "LIB"
            && is_format_allowed(fmt, filter_audio, filter_video)
        {
            return true;
        }
    }
    false
}

impl ExplorerPane {
    pub fn is_renaming(&self) -> bool {
        self.renaming_path.is_some()
    }

    pub fn new(initial_dir: Option<PathBuf>, filter_audio: bool, filter_video: bool) -> Self {
        let dir = initial_dir.filter(|d| d.is_dir()).unwrap_or_else(|| {
            std::env::var("HOME")
                .map(PathBuf::from)
                .unwrap_or_else(|_| PathBuf::from("/"))
        });

        let mut pane = Self {
            current_dir: dir,
            entries: Vec::new(),
            selected_indices: BTreeSet::new(),
            cursor_idx: 0,
            anchor_idx: None,
            dragged_files: Vec::new(),
            scroll_to_cursor: false,
            renaming_path: None,
            rename_buf: String::new(),
            rename_focus: false,
            confirm_del: Vec::new(),
            search: ExplorerSearch::new(),
            last_selected_per_dir: HashMap::new(),
            filter_audio,
            filter_video,
            scan_gen: 0,
            scan_rx: None,
        };
        pane.refresh();
        pane
    }

    pub fn refresh(&mut self) {
        self.entries.clear();
        self.selected_indices.clear();
        self.cursor_idx = 0;
        self.anchor_idx = None;
        self.scroll_to_cursor = false;

        if crate::detect::is_in_library(&self.current_dir) {
            crate::detect::sync_virtual_library();
        }
        if !crate::detect::is_library_mount(&self.current_dir)
            && let Some(parent) = self.current_dir.parent()
        {
            self.entries.push(DirEntryItem {
                name: "..".to_string(),
                path: parent.to_path_buf(),
                is_dir: true,
                format_tag: None,
            });
        }
        if false {
            let mut dirs = Vec::new();
            let mut files = Vec::new();
            for lib_dir in crate::library::load_library() {
                if let Ok(read_dir) = fs::read_dir(&lib_dir) {
                    for entry in read_dir.flatten() {
                        let path = entry.path();
                        let raw_name = entry.file_name().to_string_lossy().to_string();
                        if raw_name.starts_with('.') {
                            continue;
                        }
                        if path.is_dir() {
                            if dir_has_matching_media(&path, self.filter_audio, self.filter_video, 0) {
                                dirs.push(DirEntryItem {
                                    name: raw_name,
                                    path,
                                    is_dir: true,
                                    format_tag: None,
                                });
                            }
                        } else if let Some(fmt) = detect_media_format(&path) {
                            if !is_format_allowed(fmt, self.filter_audio, self.filter_video) {
                                continue;
                            }
                            let stem = path
                                .file_stem()
                                .and_then(|s| s.to_str())
                                .filter(|s| !s.is_empty())
                                .unwrap_or(&raw_name)
                                .to_string();
                            files.push(DirEntryItem {
                                name: stem,
                                path,
                                is_dir: false,
                                format_tag: Some(fmt.to_string()),
                            });
                        }
                    }
                }
            }
            dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
            self.entries.extend(dirs);
            self.entries.extend(files);
            if !self.entries.is_empty() {
                self.selected_indices.insert(0);
                self.anchor_idx = Some(0);
            }
            return;
        }


        if let Ok(read_dir) = fs::read_dir(&self.current_dir) {
        self.scan_gen = self.scan_gen.wrapping_add(1);
        let cur_gen = self.scan_gen;
        let (tx, rx) = std::sync::mpsc::channel();
        self.scan_rx = Some(rx);

        let mut dirs = Vec::new();
        let mut files = Vec::new();
        let mut to_scan = Vec::new();

        for entry in read_dir.flatten() {
            let path = entry.path();
            let raw_name = entry.file_name().to_string_lossy().to_string();
            if raw_name.starts_with('.') {
                continue;
            }
            if path.is_dir() {
                if crate::detect::is_in_library(&self.current_dir)
                    && !dir_has_matching_media(&path, self.filter_audio, self.filter_video, 0)
                {
                    continue;
                }
                dirs.push(DirEntryItem {
                    name: raw_name,
                    path,
                    is_dir: true,
                    format_tag: None,
                });
            } else {
                if crate::detect::is_in_library(&self.current_dir)
                    && !has_matching_ext_hint(&path, self.filter_audio, self.filter_video)
                {
                    continue;
                }
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(&raw_name)
                    .to_string();
                to_scan.push(path.clone());
                files.push(DirEntryItem {
                    name: stem,
                    path,
                    is_dir: false,
                    format_tag: None,
                });
            }
        }

        dirs.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        files.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        self.entries.extend(dirs);
        self.entries.extend(files);

        if !to_scan.is_empty() {
            std::thread::spawn(move || {
                for path in to_scan {
                    let tag = detect_media_format(&path).map(|s| s.to_string());
                    if tx.send((cur_gen, path, tag)).is_err() {
                        break;
                    }
                }
            });
        }
    }

        if !self.entries.is_empty() {
            self.selected_indices.insert(0);
            self.anchor_idx = Some(0);
        }
    }

    pub fn navigate_to(&mut self, mut dir: PathBuf, config: &mut AppConfig) {
        let (_, lib_mount) = crate::detect::virtual_library_mount();
        let lib_roots = crate::library::load_library();
        let was_in_lib_scope = self.current_dir == lib_mount
            || lib_roots.iter().any(|r| self.current_dir.starts_with(r));
        if was_in_lib_scope
            && dir != lib_mount
            && !lib_roots.iter().any(|r| dir.starts_with(r))
            && self.current_dir.parent() == Some(dir.as_path())
        {
            dir = lib_mount;
        }

        if dir.is_dir() {
            if let Some(cur_entry) = self.entries.get(self.cursor_idx) {
                self.last_selected_per_dir
                    .insert(self.current_dir.clone(), cur_entry.path.clone());
            }
            let prev_dir = self.current_dir.clone();
            self.search.close();
            self.current_dir = dir.clone();
            config.set_last_dir(dir);
            self.refresh();

            let target_path = if prev_dir.parent() == Some(self.current_dir.as_path()) {
                Some(prev_dir)
            } else {
                self.last_selected_per_dir.get(&self.current_dir).cloned()
            };

            if let Some(target) = target_path {
                if let Some(pos) = self.entries.iter().position(|e| e.path == target) {
                    self.select_single(pos);
                    self.scroll_to_cursor = true;
                }
            }
        }
    }

    pub fn all_media_files(&self) -> Vec<PathBuf> {
        self.entries
            .iter()
            .filter(|e| !e.is_dir)
            .map(|e| crate::detect::resolve_real_path(&e.path))
            .collect()
    }

    pub fn longest_entry_name(&self, _playlist_items: &[PathBuf]) -> Option<String> {
        self.entries
            .iter()
            .map(|e| {
                if e.is_dir {
                    if e.name == ".." {
                        "[UP] ..".to_string()
                    } else {
                        format!("[DIR] {}", e.name)
                    }
                } else {
                    let fmt = e.format_tag.as_deref().unwrap_or("...");
                    format!("[{}] {}", fmt, e.name)
                }
            })
            .max_by_key(|s| s.chars().count())
    }

    fn select_single(&mut self, idx: usize) {
        self.selected_indices.clear();
        self.selected_indices.insert(idx);
        self.cursor_idx = idx;
        self.anchor_idx = Some(idx);
    }

    fn toggle_select(&mut self, idx: usize) {
        if self.selected_indices.contains(&idx) {
            self.selected_indices.remove(&idx);
        } else {
            self.selected_indices.insert(idx);
        }
        self.cursor_idx = idx;
        self.anchor_idx = Some(idx);
    }

    fn select_range(&mut self, target: usize) {
        let anchor = self.anchor_idx.unwrap_or(self.cursor_idx);
        let (start, end) = if anchor <= target {
            (anchor, target)
        } else {
            (target, anchor)
        };
        self.selected_indices.clear();
        for i in start..=end {
            self.selected_indices.insert(i);
        }
        self.cursor_idx = target;
    }

    pub fn selected_media_files(&self) -> Vec<PathBuf> {
        self.selected_indices
            .iter()
            .filter_map(|&idx| self.entries.get(idx))
            .filter(|e| !e.is_dir)
            .map(|e| crate::detect::resolve_real_path(&e.path))
            .collect()
    }

    fn commit_rename(&mut self) {
        if let Some(old) = self.renaming_path.take() {
            let t = self.rename_buf.trim();
            if !t.is_empty() && !t.contains(47 as char) {
                let mut name = t.to_string();
                if old.is_file() {
                    if let Some(ext) = old.extension().and_then(|e| e.to_str()) {
                        name = format!("{t}.{ext}");
                    }
                }
                let np = self.current_dir.join(name);
                if np != old && !np.exists() {
                    let _ = fs::rename(&old, &np);
                    self.refresh();
                }
            }
        }
    }
    fn exec_delete(&mut self) {
        for path in std::mem::take(&mut self.confirm_del) {
            let _ = if path.is_dir() {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
        }
        self.refresh();
    }
    pub fn handle_keyboard(
        &mut self,
        i: &egui::InputState,
        config: &mut AppConfig,
    ) -> Option<Vec<PathBuf>> {
        if self.renaming_path.is_some() {
            if i.key_pressed(Key::Escape) {
                self.renaming_path = None;
            }
            return None;
        }
        if !self.search.active && i.key_pressed(Key::S) && !i.modifiers.ctrl && !i.modifiers.alt {
            self.search.open(&self.current_dir);
            return None;
        }
        if self.search.active && i.key_pressed(Key::Escape) {
            self.search.close();
            self.refresh();
            return None;
        }
        if i.key_pressed(Key::Delete) {
            self.confirm_del = self
                .selected_indices
                .iter()
                .filter_map(|&x| self.entries.get(x))
                .filter(|e| e.name != "..")
                .map(|e| crate::detect::resolve_real_path(&e.path))
                .collect();
            return None;
        }
        if !self.entries.is_empty() {
            if i.modifiers.ctrl && i.key_pressed(Key::A) {
                self.selected_indices = (0..self.entries.len()).collect();
            }

            if i.key_pressed(Key::ArrowDown) {
                let next = (self.cursor_idx + 1).min(self.entries.len() - 1);
                if i.modifiers.shift {
                    self.select_range(next);
                } else {
                    self.select_single(next);
                }
                self.scroll_to_cursor = true;
            }

            if i.key_pressed(Key::ArrowUp) {
                let prev = self.cursor_idx.saturating_sub(1);
                if i.modifiers.shift {
                    self.select_range(prev);
                } else {
                    self.select_single(prev);
                }
                self.scroll_to_cursor = true;
            }
        }

        if !self.search.active && !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command {
            if i.key_pressed(Key::ArrowLeft) && !crate::detect::is_library_mount(&self.current_dir) {
                if let Some(parent) = self.current_dir.parent() {
                    self.navigate_to(parent.to_path_buf(), config);
                }
            }
            if i.key_pressed(Key::ArrowRight) {
                if let Some(entry) = self.entries.get(self.cursor_idx).cloned() {
                    if entry.is_dir {
                        self.navigate_to(entry.path, config);
                    }
                }
            }
        }

        if i.key_pressed(Key::Enter) {
            let media = self.selected_media_files();
            if !media.is_empty() {
                return Some(media);
            }
            if let Some(entry) = self.entries.get(self.cursor_idx).cloned() {
                if entry.is_dir {
                    self.navigate_to(entry.path, config);
                }
            }
        }

        None
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        is_focused: bool,
        playlist_items: &[PathBuf],
        lang: &LangManager,
        config: &mut AppConfig,
    ) -> (bool, Option<Vec<PathBuf>>, Option<PathBuf>) {
        if crate::detect::is_library_mount(&self.current_dir) && crate::library::take_library_dirty() {
            self.refresh();
        }
        let added_files = None;
        let mut play_direct = None;
    let mut still_scanning = false;
    if let Some(ref rx) = self.scan_rx {
        while let Ok((g, target, detected)) = rx.try_recv() {
            if g != self.scan_gen { continue; }
            if let Some(idx) = self.entries.iter().position(|e| !e.is_dir && e.path == target) {
                if let Some(tag) = detected.filter(|t| {
                    !crate::detect::is_in_library(&self.current_dir)
                        || is_format_allowed(t, self.filter_audio, self.filter_video)
                }) {
                    self.entries[idx].format_tag = Some(tag);
                } else {
                    self.entries.remove(idx);
                    self.selected_indices.clear();
                    self.cursor_idx = self.cursor_idx.min(self.entries.len().saturating_sub(1));
                }
            }
        }
        still_scanning = self.entries.iter().any(|e| !e.is_dir && e.format_tag.is_none());
    }
    if still_scanning { ui.ctx().request_repaint(); }
        

        if ui.input(|i| !i.pointer.any_down() && !i.pointer.any_released()) {
            self.dragged_files.clear();
        }

        let border_color = if is_focused {
            accent_cyan()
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
                                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = Vec2::new(4.0, 4.0);

            let s_fg = if self.search.active { bg_card() } else { text_main() };
            let s_bg = if self.search.active { accent_cyan() } else { bg_card() };
            if ui
                .add(
                    egui::Button::new(
                        RichText::new(lang.t("Search"))
                            .size(11.0)
                            .monospace()
                            .color(s_fg),
                    )
                    .fill(s_bg),
                )
                .on_hover_text(lang.t("Recursive file search (S)"))
                .on_hover_cursor(CursorIcon::PointingHand)
            .clicked()
            {
                if self.search.active {
                    self.search.close();
                    self.refresh();
                } else {
                    self.search.open(&self.current_dir);
                }
            }


                    let volumes = {
                        #[cfg(target_os = "linux")]
                        {
                            detect_mounted_volumes()
                        }
                        #[cfg(not(target_os = "linux"))]
                        {
                            Vec::<(String, PathBuf)>::new()
                        }
                    };

                    let in_volume = volumes.iter().any(|(_, p)| self.current_dir.starts_with(p));
                    let home_dir = std::env::var("HOME").ok().map(PathBuf::from);
                    if let Some(ref home) = home_dir {
                        let active = !in_volume && self.current_dir.starts_with(home);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new("~")
                                        .size(11.0)
                                        .strong()
                                        .monospace()
                                        .color(if active { bg_card() } else { accent_cyan() }),
                                )
                                .fill(if active {
                                    accent_cyan()
                                } else {
                                    bg_card()
                                }),
                            )
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.navigate_to(home.clone(), config);
                        }
                    }

                    for (label, vol_path) in volumes {
                        let active = self.current_dir.starts_with(&vol_path);
                        if ui
                            .add(
                                egui::Button::new(
                                    RichText::new(&label)
                                        .size(11.0)
                                        .strong()
                                        .monospace()
                                        .color(if active { bg_card() } else { accent_cyan() }),
                                )
                                .fill(if active {
                                    accent_cyan()
                                } else {
                                    bg_card()
                                }),
                            )
                            .on_hover_text(vol_path.to_string_lossy().as_ref())
                            .on_hover_cursor(CursorIcon::PointingHand)
                            .clicked()
                        {
                            self.navigate_to(vol_path, config);
                        }
                    }
                });
                ui.add_space(4.0);

                let path_str = if crate::detect::is_library_mount(&self.current_dir) {
                lang.t("Library")
            } else {
                self.current_dir
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("/")
                    .to_string()
            };
                ui.horizontal(|ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(&path_str)
                            .size(11.0)
                            .color(accent_cyan())
                            .monospace(),
                    )
                    .truncate(),
                );
                if crate::detect::is_in_library(&self.current_dir) {
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let make_filter_btn = |ui: &mut egui::Ui, label: &str, active: bool, hint: &str| -> bool {
                    let (fg, stroke_col) = if active {
                        (crate::accent_green(), crate::accent_green())
                    } else {
                        (crate::accent_red(), crate::accent_red())
                    };
                    let mut rt = RichText::new(label).size(10.5).strong().monospace().color(fg);
                    if !active {
                        rt = rt.strikethrough();
                    }
                    ui.add(
                        egui::Button::new(rt)
                            .fill(bg_card())
                            .stroke(Stroke::new(1.2, stroke_col)),
                    )
                    .on_hover_text(hint)
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .clicked()
                };
                if make_filter_btn(ui, &lang.t("Video"), self.filter_video, &lang.t("Hide/Show video files")) {
                    self.filter_video = !self.filter_video;
                    config.set_library_filters(self.filter_audio, self.filter_video);
                    self.refresh();
                }
                if make_filter_btn(ui, &lang.t("Audio"), self.filter_audio, &lang.t("Hide/Show audio files")) {
                    self.filter_audio = !self.filter_audio;
                    config.set_library_filters(self.filter_audio, self.filter_video);
                    self.refresh();
                }
            });
                }
            });
                ui.add_space(4.0);

                if !self.confirm_del.is_empty() {
                    ui.horizontal(|ui| {
                        ui.label(
                            RichText::new(
                                lang.t("Delete {} item(s)?")
                                    .replace("{}", &self.confirm_del.len().to_string()),
                            )
                            .size(11.0)
                            .color(accent_red())
                            .strong(),
                        );
                        if ui.button(lang.t("Yes")).clicked() {
                            self.exec_delete();
                        }
                        if ui.button(lang.t("No")).clicked() {
                            self.confirm_del.clear();
                        }
                    });
                }
                let (search_changed, search_closed) = self.search.ui(ui, &self.current_dir, lang);
                if search_closed {
                    self.refresh();
                } else if search_changed {
                    if let Some(filtered) = self.search.filtered_entries(&self.current_dir) {
                        self.entries = filtered;
                        self.selected_indices.clear();
                        self.cursor_idx = 0;
                        if !self.entries.is_empty() {
                            self.selected_indices.insert(0);
                        }
                    } else {
                        self.refresh();
                    }
                }

                let list_height = ui.available_height().max(20.0);

                egui::ScrollArea::vertical()
                    .id_salt("explorer_scroll")
                    .max_height(list_height)
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        let mut nav_target = None;
                        let row_width = ui.available_width();
                        ui.spacing_mut().item_spacing.y = 2.0;
                        let row_height = 22.0;
                        let scroll_target = if self.scroll_to_cursor {
                            self.scroll_to_cursor = false;
                            Some(self.cursor_idx)
                        } else {
                            None
                        };

                        let (shift_down, ctrl_down) =
                            ui.input(|i| (i.modifiers.shift, i.modifiers.ctrl));

                        for i in 0..self.entries.len() {
                            let is_selected = self.selected_indices.contains(&i);
                            let is_cursor = is_focused && self.cursor_idx == i;

                            let (entry_name, entry_path, is_dir, format_tag) = {
                                let e = &self.entries[i];
                                (
                                    e.name.clone(),
                                    e.path.clone(),
                                    e.is_dir,
                                    e.format_tag.clone(),
                                )
                            };

                            let in_playlist =
                                !is_dir && playlist_items.iter().any(|p| p == &entry_path);

                            let (badge, badge_color, text_color) = if is_dir {
                                if entry_name == ".." {
                                    ("[UP]".to_string(), accent_cyan(), accent_cyan())
                                } else {
                                    ("[DIR]".to_string(), accent_cyan(), accent_cyan())
                                }
                            } else {
                                let fmt = format_tag.as_deref().unwrap_or("MED");
                                let col = if in_playlist {
                                    accent_purple()
                                } else {
                                    text_main()
                                };
                                (format!("[{}]", fmt), col, col)
                            };

                            let (rect, resp) = ui.allocate_exact_size(
                                Vec2::new(row_width, row_height),
                                egui::Sense::click_and_drag(),
                            );

                            if scroll_target == Some(i) {
                                resp.scroll_to_me(Some(egui::Align::Center));
                            }

                            let hovered = resp.hovered();
                            if hovered {
                                ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
                            }

                            if resp.clicked() {
                                if shift_down {
                                    self.select_range(i);
                                } else if ctrl_down {
                                    self.toggle_select(i);
                                } else {
                                    self.select_single(i);
                                }
                            }

                            if entry_name != ".." {
                                resp.context_menu(|ui| {
                                    if !self.selected_indices.contains(&i) {
                                        self.select_single(i);
                                    }
                                    if ui.button(lang.t("Rename")).clicked() {
                                        self.renaming_path = Some(entry_path.clone());
                                        self.rename_buf = entry_name.clone();
                                        self.rename_focus = true;
                                        ui.close();
                                    }
                                    if ui
                                        .button(RichText::new(lang.t("Delete")).color(accent_red()))
                                        .clicked()
                                    {
                                        self.confirm_del = self
                                            .selected_indices
                                            .iter()
                                            .filter_map(|&x| self.entries.get(x))
                                            .filter(|e| e.name != "..")
                                            .map(|e| crate::detect::resolve_real_path(&e.path))
                                            .collect();
                                        ui.close();
                                    }
                                });
                            }
                            if resp.double_clicked() {
                                if is_dir {
                                    nav_target = Some(entry_path.clone());
                                } else {
                                    play_direct = Some(crate::detect::resolve_real_path(&entry_path));
                                }
                            }

                            if resp.drag_started() && !is_dir {
                                if !self.selected_indices.contains(&i) {
                                    self.select_single(i);
                                }
                                let files = self.selected_media_files();
                                if !files.is_empty() {
                                    self.dragged_files = files;
                                }
                            }

                            let bg = if is_selected {
                                accent_cyan().linear_multiply(0.22)
                            } else if hovered {
                                bg_card()
                            } else {
                                egui::Color32::TRANSPARENT
                            };

                            if bg != egui::Color32::TRANSPARENT {
                                ui.painter().rect_filled(rect, CornerRadius::same(4), bg);
                            }
                            if is_selected || is_cursor {
                                ui.painter().rect_stroke(
                                    rect,
                                    CornerRadius::same(4),
                                    Stroke::new(1.0_f32, accent_cyan()),
                                    egui::StrokeKind::Inside,
                                );
                            }

                            let text_rect = rect.shrink2(Vec2::new(8.0, 2.0));
                            ui.scope_builder(egui::UiBuilder::new().max_rect(text_rect), |ui| {
                                ui.horizontal_centered(|ui| {
                                    ui.allocate_ui_with_layout(
                            Vec2::new(48.0, 16.0),
                            egui::Layout::left_to_right(egui::Align::Center),

                            |ui| {
                                ui.label(
                                    RichText::new(&badge)
                                        .size(11.5)
                                        .color(if is_selected {
                                            accent_cyan()
                                        } else {
                                            badge_color
                                        })
                                        .monospace()
                                        .strong(),
                                );
                            },
                        );
                                    ui.add_space(4.0);
                                    if self.renaming_path.as_ref() == Some(&entry_path) {
                                        let te = ui.add(
                                            egui::TextEdit::singleline(&mut self.rename_buf)
                                                .desired_width(ui.available_width() - 4.0),
                                        );
                                        if self.rename_focus {
                                            te.request_focus();
                                            self.rename_focus = false;
                                        }
                                        if ui.input(|k| k.key_pressed(Key::Enter)) {
                                            self.commit_rename();
                                        } else if ui.input(|k| k.key_pressed(Key::Escape))
                                            || te.lost_focus()
                                        {
                                            self.renaming_path = None;
                                        }
                                    } else {
                                        ui.add(
                                            egui::Label::new(
                                                RichText::new(&entry_name).size(12.5).color(
                                                    if is_selected {
                                                        accent_cyan()
                                                    } else {
                                                        text_color
                                                    },
                                                ),
                                            )
                                            .truncate(),
                                        );
                                    }
                                });
                            });
                        }

                        if self.entries.is_empty() {
                            ui.label(RichText::new(lang.t("Empty Folder")).color(text_muted()));
                        }

                        if let Some(dir) = nav_target {
                            self.navigate_to(dir, config);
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

        if !self.dragged_files.is_empty() {
            if let Some(pos) = ui.ctx().pointer_interact_pos() {
                let count = self.dragged_files.len();
                let label = if count == 1 {
                    format!("+ 1 {}", lang.t("File (f)"))
                } else {
                    format!("+ {} {}", count, lang.t("Files"))
                };

                egui::Area::new(egui::Id::unique("explorer_drag_badge"))
                    .order(egui::Order::Tooltip)
                    .fixed_pos(pos + Vec2::new(14.0, 14.0))
                    .interactable(false)
                    .show(ui.ctx(), |ui| {
                        egui::Frame::new()
                            .fill(bg_card())
                            .corner_radius(CornerRadius::same(6))
                            .stroke(Stroke::new(1.5, accent_purple()))
                            .inner_margin(Vec2::new(10.0, 5.0))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(label)
                                        .size(12.0)
                                        .color(accent_purple())
                                        .strong(),
                                );
                            });
                    });
            }
        }

        (clicked, added_files, play_direct)
    }
}
