use std::sync::{mpsc::{self, Receiver}, Arc, Mutex};
use std::thread;
use std::time::Instant;
use crate::detect::detect_media_format;
use crate::explorer::DirEntryItem;
use crate::{accent_cyan, accent_red, bg_card, text_main};
use eframe::egui::{self, CornerRadius, Key, RichText, Stroke, Vec2};
use std::fs;
use std::path::{Path, PathBuf};

pub struct ExplorerSearch {
    pub active: bool,
    pub query: String,
    focus_needed: bool,
    cached_dir: Option<PathBuf>,
    cached_items: Vec<DirEntryItem>,
    scan_rx: Option<Receiver<Vec<DirEntryItem>>>,
    scan_started: Option<Instant>,
    current_scan: Arc<Mutex<(usize, usize, String)>>,
}

impl ExplorerSearch {
    pub fn new() -> Self {
        Self {
            active: false,
            query: String::new(),
            focus_needed: false,
            cached_dir: None,
            cached_items: Vec::new(),
            scan_rx: None,
            scan_started: None,
            current_scan: Arc::new(Mutex::new((0, 0, String::new()))),
        }
    }

    pub fn open(&mut self, root: &Path) {
        self.active = true;
        self.focus_needed = true;
        self.ensure_cache(root);
    }

    pub fn close(&mut self) {
        self.active = false;
        self.query.clear();
        self.cached_dir = None;
        self.cached_items.clear();
        self.scan_rx = None;
        self.scan_started = None;
    }

    pub fn invalidate(&mut self) {
        self.cached_dir = None;
        self.cached_items.clear();
        self.scan_rx = None;
        self.scan_started = None;
    }

    fn ensure_cache(&mut self, root: &Path) {
        if let Some(rx) = &self.scan_rx {
            if let Ok(items) = rx.try_recv() {
                self.cached_items = items;
                self.scan_rx = None;
                self.scan_started = None;
            }
            return;
        }
        if self.cached_dir.as_deref() == Some(root) {
            return;
        }
        self.cached_dir = Some(root.to_path_buf());
        self.cached_items.clear();
        self.scan_started = Some(Instant::now());

        let root_clone = root.to_path_buf();
        let progress = Arc::clone(&self.current_scan);
        let (tx, rx) = mpsc::channel();
        self.scan_rx = Some(rx);

        thread::spawn(move || {
            let mut candidates = Vec::new();
            if crate::detect::is_library_mount(&root_clone) {
                for lib_dir in crate::library::load_library() {
                    Self::collect_candidates(&lib_dir, &lib_dir, 0, &mut candidates);
                }
            } else {
                Self::collect_candidates(&root_clone, &root_clone, 0, &mut candidates);
            }

            let total = candidates.len();
            if let Ok(mut st) = progress.lock() {
                *st = (0, total, String::new());
            }

            let mut out = Vec::new();
            for (idx, (label, path)) in candidates.into_iter().enumerate() {
                if let Ok(mut st) = progress.lock() {
                    *st = (idx + 1, total, label.clone());
                }
                if let Some(fmt) = detect_media_format(&path) && fmt != "LIB" {
                    out.push(DirEntryItem {
                        name: label,
                        path,
                        is_dir: false,
                        format_tag: Some(fmt.to_string()),
                    });
                }
            }
            out.sort_by_key(|a| a.name.to_lowercase());
            let _ = tx.send(out);
        });
    }

    fn has_candidate_media_ext(path: &Path) -> bool {
        match path.extension().and_then(|e| e.to_str()) {
            None => true,
            Some(ext) => matches!(
                ext.to_ascii_lowercase().as_str(),
                "mkv" | "webm" | "mp4" | "m4v" | "mov" | "3gp" | "avi" | "mpg" | "mpeg"

                | "ts" | "m2ts" | "mts" | "flv" | "wmv" | "asf" | "ogv" | "ogg" | "opus"
                | "mp3" | "flac" | "wav" | "m4a" | "aac" | "wma"
            ),
        }
    }

    fn collect_candidates(root: &Path, dir: &Path, depth: usize, out: &mut Vec<(String, PathBuf)>) {
        if depth > 4 || out.len() >= 3000 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            if out.len() >= 3000 {
                break;
            }
            let path = entry.path();
            let raw = entry.file_name().to_string_lossy().to_string();
            if raw.starts_with('.')
                || matches!(
                    raw.as_str(),
                    "lost+found" | "$RECYCLE.BIN" | "System Volume Information" | "node_modules"
                )
            {
                continue;
            }
            let is_dir = entry.file_type().map(|ft| ft.is_dir()).unwrap_or_else(|_| path.is_dir());
            if is_dir {
                Self::collect_candidates(root, &path, depth + 1, out);
            } else if Self::has_candidate_media_ext(&path) {
                let rel_prefix = path
                    .parent()
                    .and_then(|p| p.strip_prefix(root).ok())
                    .map(|p| p.to_string_lossy().to_string())
                    .unwrap_or_default();
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(&raw);
                let label = if rel_prefix.is_empty() {
                    stem.to_string()
                } else {
                    format!("{rel_prefix}/{stem}")
                };
                out.push((label, path));
            }
        }
    }


    fn wildcard_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    let (mut pi, mut ti) = (0, 0);
    let (mut star_p, mut star_t) = (None, 0);

    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star_p = Some(pi);
            star_t = ti;
            pi += 1;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

fn token_matches(tok: &str, hay: &str) -> bool {
    if tok.contains('*') || tok.contains('?') {
        let pat = if tok.starts_with('*') || tok.ends_with('*') {
            tok.to_string()
        } else {
            format!("*{tok}*")
        };
        Self::wildcard_match(&pat, hay)
    } else {
        hay.contains(tok)
    }
}

pub fn filtered_entries(&mut self, root: &Path) -> Option<Vec<DirEntryItem>> {
        if !self.active || self.query.trim().is_empty() {
            return None;
        }
        self.ensure_cache(root);
        if self.query.trim() == "*" {
            return Some(self.cached_items.clone());
        }

        let mut inc = Vec::new();
        let mut exc = Vec::new();

        for tok in self.query.split_whitespace() {
            if tok == "*" {
                continue;
            }
            if let Some(r) = tok.strip_prefix('-') {
                if !r.is_empty() {
                    exc.push(r.to_lowercase());
                }
            } else if let Some(r) = tok.strip_prefix('+') {
                if !r.is_empty() {
                    inc.push(r.to_lowercase());
                }
            } else {
                inc.push(tok.to_lowercase());
            }
        }

        let res = self
            .cached_items
            .iter()
            .filter(|item| {
                let hay = item.name.to_lowercase();
                !exc.iter().any(|e| Self::token_matches(e, &hay)) && inc.iter().all(|i| Self::token_matches(i, &hay))
            })
            .cloned()
            .collect();
        Some(res)
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        root: &Path,
        lang: &crate::lang::LangManager,
    ) -> (bool, bool) {
        if !self.active {
            return (false, false);
        }
        let mut changed = false;
        let mut closed = false;
        egui::Frame::new()
            .fill(bg_card())
            .corner_radius(CornerRadius::same(4))
            .stroke(Stroke::new(1.0, accent_cyan()))
            .inner_margin(Vec2::new(6.0, 4.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("🔍").size(11.5).color(accent_cyan()));
                    let te = ui.add(
                        egui::TextEdit::singleline(&mut self.query)
                            .hint_text(lang.t("+expression -expression"))
                            .desired_width((ui.available_width() - 28.0).max(40.0))
                            .text_color(text_main()),
                    );
                    if self.focus_needed {
                        te.request_focus();
                        self.focus_needed = false;
                    }
                    let was_scanning = self.scan_rx.is_some();
            self.ensure_cache(root);
            if was_scanning && self.scan_rx.is_none() && !self.query.trim().is_empty() {
                changed = true;
            }
            if te.changed() {
                changed = true;
            }
                    if ui.input(|i| i.key_pressed(Key::Escape))
                        || ui
                            .button(RichText::new("✕").size(11.0).color(accent_red()))
                            .clicked()
                    {
                        self.close();
                        closed = true;
                    }
                });
            });
        if let Some(started) = self.scan_started {
            ui.ctx().request_repaint_after(std::time::Duration::from_millis(200));
            if started.elapsed().as_secs_f32() >= 2.0 {
                let (done, total, current_name) = self
                    .current_scan
                    .lock()
                    .map(|s| s.clone())
                    .unwrap_or((0, 0, String::new()));
                let status = if total == 0 {
                    lang.t("Counting files...")
                } else {
                    let remaining = total.saturating_sub(done);
                    format!(
                        "{}: {} / {} - {}",
                        lang.t("Remaining"),
                        remaining,
                        total,
                        current_name
                    )
                };
                ui.add(
                    egui::Label::new(
                        RichText::new(status)
                            .size(11.0)
                            .color(accent_cyan())
                            .italics(),
                    )
                    .truncate(),
                );
            }
        }
        ui.add_space(4.0);
        (changed, closed)
    }
}
