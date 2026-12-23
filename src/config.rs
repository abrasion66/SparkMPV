use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, Default)]
pub struct SavedTimestamp {
    pub pos: f64,
    pub duration: f64,
}

pub struct AppConfig {
    pub language: String,
    pub theme: String,
    pub last_dir: PathBuf,
    pub filter_audio: bool,
    pub filter_video: bool,
    pub osd_show_clock: bool,
    pub osd_show_remaining: bool,
    pub osd_clock_analog: bool,
    pub timestamps: HashMap<String, SavedTimestamp>,
}

impl AppConfig {
    fn config_path() -> PathBuf {
        if let Ok(home) = std::env::var("HOME") {
            return PathBuf::from(home).join(".spark_mpv.conf");
        }
        PathBuf::from("spark_mpv.conf")
    }

    fn timestamps_path() -> PathBuf {
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            let candidate = dir.join(get_timestamps_path());
            if candidate.exists() {
                return candidate;
            }
        }
        PathBuf::from(&get_timestamps_path())
    }

    pub fn load() -> Self {
        let default_dir = std::env::var("HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| PathBuf::from("/"));

        let mut cfg = Self {
            language: "default".to_string(),
            theme: "Tokyo Night".to_string(),
            last_dir: default_dir,
            filter_audio: true,
            filter_video: true,
            osd_show_clock: false,
            osd_show_remaining: false,
            osd_clock_analog: false,
            timestamps: Self::load_timestamps(),
        };

        if let Ok(content) = fs::read_to_string(Self::config_path()) {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = line.split_once('=') {
                    let key = k.trim();
                    let val = v.trim();
                    match key {
                        "language" if !val.is_empty() => {
                            cfg.language = val.to_string();
                        }
                        "theme" if !val.is_empty() => {
                            cfg.theme = val.to_string();
                        }
                        "filter_audio" => { cfg.filter_audio = val != "false"; }
                        "filter_video" => { cfg.filter_video = val != "false"; }
                        "osd_show_clock" => { cfg.osd_show_clock = val == "true"; }
                        "osd_show_remaining" => { cfg.osd_show_remaining = val == "true"; }
                        "osd_clock_analog" => { cfg.osd_clock_analog = val == "true"; }
                    "last_dir" if !val.is_empty() => {
                            let p = PathBuf::from(val);
                            if p.is_dir() {
                                cfg.last_dir = p;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }

        cfg
    }

    pub fn save(&self) {
        let content = format!(
            "# Spark-MPV Configuration
language = {}
theme = {}
last_dir = {}
filter_audio = {}
filter_video = {}
osd_show_clock = {}
osd_show_remaining = {}
osd_clock_analog = {}
",
            self.language,
            self.theme,
            self.last_dir.to_string_lossy(),
            self.filter_audio,
            self.filter_video,
            self.osd_show_clock,
            self.osd_show_remaining,
            self.osd_clock_analog
        );
        let _ = fs::write(Self::config_path(), content);
    }

    pub fn set_language(&mut self, lang: impl Into<String>) {
        self.language = lang.into();
        self.save();
    }

    pub fn set_library_filters(&mut self, audio: bool, video: bool) {
        self.filter_audio = audio;
        self.filter_video = video;
        self.save();
    }

    pub fn set_last_dir(&mut self, dir: PathBuf) {
        if dir.is_dir() {
            self.last_dir = dir;
            self.save();
        }
    }

    fn load_timestamps() -> HashMap<String, SavedTimestamp> {
        let mut map = HashMap::new();
        if let Ok(content) = fs::read_to_string(Self::timestamps_path()) {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((path_str, vals)) = line.rsplit_once('=') {
                    let path_key = path_str.trim();
                    let vals = vals.trim();
                    let (pos_s, dur_s) = vals.split_once('|').unwrap_or((vals, "0"));
                    if let (Ok(pos), Ok(duration)) =
                        (pos_s.trim().parse::<f64>(), dur_s.trim().parse::<f64>())
                        && pos > 1.0
                        && !path_key.is_empty()
                    {
                        map.insert(path_key.to_string(), SavedTimestamp { pos, duration });
                    }
                }
            }
        }
        map
    }

    pub fn save_timestamps(&self) {
        let mut lines = vec![String::from("# Spark-MPV Saved Playback Timestamps")];
        let mut keys: Vec<&String> = self.timestamps.keys().collect();
        keys.sort();
        for k in keys {
            if let Some(ts) = self.timestamps.get(k) {
                lines.push(format!("{} = {:.2}|{:.2}", k, ts.pos, ts.duration));
            }
        }
        let _ = fs::write(
            Self::timestamps_path(),
            lines.join(
                "
",
            ) + "
",
        );
    }

    pub fn get_timestamp(&self, path: &Path) -> Option<SavedTimestamp> {
        let key = path.to_string_lossy();
        self.timestamps.get(key.as_ref()).copied()
    }

    pub fn update_timestamp(&mut self, path: &Path, pos: f64, duration: f64) {
        let key = path.to_string_lossy().to_string();
        if key.is_empty() {
            return;
        }
        if duration > 0.0 && pos >= (duration - 3.0).max(duration * 0.98) {
            if self.timestamps.remove(&key).is_some() {
                self.save_timestamps();
            }
            return;
        }
        if pos >= 2.0 {
            let should_write = match self.timestamps.get(&key) {
                Some(prev) => {
                    (prev.pos - pos).abs() >= 1.5 || (prev.duration - duration).abs() >= 1.0
                }
                None => true,
            };
            if should_write {
                self.timestamps
                    .insert(key, SavedTimestamp { pos, duration });
                self.save_timestamps();
            }
        }
    }

    pub fn clear_timestamp(&mut self, path: &Path) {
        let key = path.to_string_lossy();
        if self.timestamps.remove(key.as_ref()).is_some() {
            self.save_timestamps();
        }
    }

    pub fn delete_timestamps(&mut self, keys: &[String]) {
        let mut changed = false;
        for k in keys {
            if self.timestamps.remove(k).is_some() {
                changed = true;
            }
        }
        if changed {
            self.save_timestamps();
        }
    }

    pub fn clear_all_timestamps(&mut self) {
        if !self.timestamps.is_empty() {
            self.timestamps.clear();
            self.save_timestamps();
        }
    }
}

impl AppConfig {
    pub fn set_theme(&mut self, t: impl Into<String>) {
        self.theme = t.into();
        self.save();
    }
}

fn get_timestamps_path() -> std::path::PathBuf {
    let base = std::env::var("XDG_DATA_HOME")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|_| {
            let mut h =
                std::path::PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
            h.push(".local/share");
            h
        });
    let dir = base.join("sparkmpv");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join("timestamps.sav");
    if !file.exists() {
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .write(true)
            .open(&file);
    }
    file
}

impl AppConfig {
    pub fn playlist_path() -> PathBuf {
        let base = std::env::var("XDG_DATA_HOME")
            .map(PathBuf::from)
            .unwrap_or_else(|_| {
                let mut h = PathBuf::from(std::env::var("HOME").unwrap_or_else(|_| ".".into()));
                h.push(".local/share");
                h
            });
        let dir = base.join("sparkmpv");
        let _ = fs::create_dir_all(&dir);
        dir.join("playlist.sav")
    }

    pub fn save_playlist(&self, items: &[PathBuf], selected_idx: usize) {
        Self::save_playlist_file(items, selected_idx);
    }

    pub fn save_playlist_file(items: &[PathBuf], selected_idx: usize) {
        let mut lines = vec![
            String::from("# Spark-MPV Saved Playlist"),
            format!("# selected = {}", selected_idx),
        ];
        for path in items {
            let s = path.to_string_lossy();
            if !s.is_empty() {
                lines.push(s.to_string());
            }
        }
        let _ = fs::write(
            Self::playlist_path(),
            lines.join(
                "
",
            ) + "
",
        );
    }

    pub fn load_playlist() -> (Vec<PathBuf>, usize) {
        let mut items = Vec::new();
        let mut selected = 0usize;
        if let Ok(content) = fs::read_to_string(Self::playlist_path()) {
            for line in content.lines() {
                let line = line.trim();
                if line.is_empty() {
                    continue;
                }
                if let Some(rest) = line.strip_prefix("# selected =") {
                    if let Ok(idx) = rest.trim().parse::<usize>() {
                        selected = idx;
                    }
                    continue;
                }
                if line.starts_with('#') {
                    continue;
                }
                let p = PathBuf::from(line);
                if p.exists() && !items.contains(&p) {
                    items.push(p);
                }
            }
        }
        if !items.is_empty() {
            selected = selected.min(items.len() - 1);
        } else {
            selected = 0;
        }
        (items, selected)
    }
}
