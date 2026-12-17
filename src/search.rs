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
}

impl ExplorerSearch {
    pub fn new() -> Self {
        Self {
            active: false,
            query: String::new(),
            focus_needed: false,
            cached_dir: None,
            cached_items: Vec::new(),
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
    }

    pub fn invalidate(&mut self) {
        self.cached_dir = None;
        self.cached_items.clear();
    }

    fn ensure_cache(&mut self, root: &Path) {
        if self.cached_dir.as_deref() == Some(root) {
            return;
        }
        let mut out = Vec::new();
        Self::scan_dir(root, root, 0, &mut out);
        out.sort_by_key(|a| a.name.to_lowercase());
        self.cached_items = out;
        self.cached_dir = Some(root.to_path_buf());
    }

    fn scan_dir(root: &Path, dir: &Path, depth: usize, out: &mut Vec<DirEntryItem>) {
        if depth > 8 || out.len() >= 5000 {
            return;
        }
        let Ok(rd) = fs::read_dir(dir) else {
            return;
        };
        for entry in rd.flatten() {
            if out.len() >= 5000 {
                break;
            }
            let path = entry.path();
            let raw = entry.file_name().to_string_lossy().to_string();
            if raw.starts_with(46 as char) {
                continue;
            }
            let rel_prefix = path
                .parent()
                .and_then(|p| p.strip_prefix(root).ok())
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            if path.is_dir() {
                let label = if rel_prefix.is_empty() {
                    raw
                } else {
                    format!("{rel_prefix}/{raw}")
                };
                out.push(DirEntryItem {
                    name: label,
                    path: path.clone(),
                    is_dir: true,
                    format_tag: None,
                });
                Self::scan_dir(root, &path, depth + 1, out);
            } else if let Some(fmt) = detect_media_format(&path) {
                let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or(&raw);
                let label = if rel_prefix.is_empty() {
                    stem.to_string()
                } else {
                    format!("{rel_prefix}/{stem}")
                };
                out.push(DirEntryItem {
                    name: label,
                    path,
                    is_dir: false,
                    format_tag: Some(fmt.to_string()),
                });
            }
        }
    }

    pub fn filtered_entries(&mut self, root: &Path) -> Option<Vec<DirEntryItem>> {
        if !self.active || self.query.trim().is_empty() {
            return None;
        }
        self.ensure_cache(root);
        let mut inc = Vec::new();
        let mut exc = Vec::new();
        for tok in self.query.split_whitespace() {
            if let Some(r) = tok.strip_prefix(45 as char) {
                if !r.is_empty() {
                    exc.push(r.to_lowercase());
                }
            } else if let Some(r) = tok.strip_prefix(43 as char) {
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
                !exc.iter().any(|e| hay.contains(e)) && inc.iter().all(|i| hay.contains(i))
            })
            .cloned()
            .collect();
        Some(res)
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, root: &Path) -> (bool, bool) {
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
                            .hint_text("+expression -expression")
                            .desired_width((ui.available_width() - 28.0).max(40.0))
                            .text_color(text_main()),
                    );
                    if self.focus_needed {
                        te.request_focus();
                        self.focus_needed = false;
                    }
                    if te.changed() {
                        self.ensure_cache(root);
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
        ui.add_space(4.0);
        (changed, closed)
    }
}
