use std::sync::atomic::{AtomicBool, Ordering};

static LIBRARY_DIRTY: AtomicBool = AtomicBool::new(false);

pub fn take_library_dirty() -> bool {
    LIBRARY_DIRTY.swap(false, Ordering::Relaxed)
}
use crate::{accent_cyan, accent_purple, accent_red, bg_panel, text_main, text_muted};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
use std::collections::BTreeSet;
use std::fs;
use std::path::PathBuf;

pub fn cache_file() -> PathBuf {
    let base = std::env::var("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            let h = std::env::var("HOME").unwrap_or_else(|_| ".".into());
            PathBuf::from(h).join(".cache")
        });
    let dir = base.join("sparkmpv");
    let _ = fs::create_dir_all(&dir);
    dir.join("library.sav")
}

pub fn load_library() -> Vec<PathBuf> {
    fs::read_to_string(cache_file())
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

pub fn save_library(dirs: &[PathBuf]) {
    let data: String = dirs.iter().map(|p| format!("{}
", p.display())).collect();
    let _ = fs::write(cache_file(), data);
    LIBRARY_DIRTY.store(true, Ordering::Relaxed);
}

pub struct LibraryWindow {
    pub open: bool,
    pub dirs: Vec<PathBuf>,
    pub adding: bool,
    pub browse_dir: PathBuf,
    pub checked: BTreeSet<PathBuf>,
}

impl LibraryWindow {
    pub fn new() -> Self {
        let home = std::env::var("HOME").map(PathBuf::from).unwrap_or_else(|_| PathBuf::from("/"));
        let dirs = load_library();
        let checked = dirs.iter().cloned().collect();
        Self { open: false, dirs, adding: false, browse_dir: home, checked }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui) {
        if !self.open { return; }
        let modal = egui::Modal::new(egui::Id::unique("library_modal"))
            .backdrop_color(Color32::from_black_alpha(175))
            .frame(
                egui::Frame::window(ui.style())
                    .fill(bg_panel())
                    .stroke(Stroke::new(1.5, accent_purple()))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Vec2::new(20.0, 16.0)),
            )
            .show(ui.ctx(), |ui| {
                ui.set_min_width(420.0);
                ui.label(RichText::new("Library").size(18.0).color(accent_cyan()).strong());
                ui.separator();
                self.render_body(ui);
            });
        if modal.should_close() {
            self.open = false;
            self.adding = false;
        }
    }

    fn render_body(&mut self, ui: &mut egui::Ui) {
        if self.adding {
            self.render_picker(ui);
            return;
        }
        if self.dirs.is_empty() {
            ui.label(RichText::new("No folders saved in library.sav").color(text_muted()));
        } else {
            let mut to_remove = None;
            for (idx, path) in self.dirs.iter().enumerate() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(path.to_string_lossy()).color(text_main()));
                    if ui.button(RichText::new("Remove").color(accent_red())).clicked() {
                        to_remove = Some(idx);
                    }
                });
            }
            if let Some(i) = to_remove {
                self.dirs.remove(i);
                save_library(&self.dirs);
            }
        }
        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Add").clicked() {
                self.checked = self.dirs.iter().cloned().collect();
                self.adding = true;
            }
            if ui.button("Close").clicked() {
                ui.close();
            }
        });
    }

    fn render_picker(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.button("~").clicked() {
                if let Ok(h) = std::env::var("HOME") {
                    self.browse_dir = PathBuf::from(h);
                }
            }
            if ui.button("..").clicked() {
                if let Some(parent) = self.browse_dir.parent() {
                    self.browse_dir = parent.to_path_buf();
                }
            }
            ui.label(RichText::new(self.browse_dir.to_string_lossy()).color(accent_cyan()).monospace());
        });
        ui.separator();

        let mut subdirs = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.browse_dir) {
            for entry in rd.flatten() {
                let path = entry.path();
                let name = entry.file_name().to_string_lossy().to_string();
                if path.is_dir() && !name.starts_with('.') {
                    subdirs.push((name, path));
                }
            }
        }
        subdirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));

        let mut next_dir = None;
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for (name, path) in subdirs {
                ui.horizontal(|ui| {
                    let mut is_checked = self.checked.contains(&path);
                    if ui.checkbox(&mut is_checked, "").changed() {
                        if is_checked {
                            self.checked.insert(path.clone());
                        } else {
                            self.checked.remove(&path);
                        }
                    }
                    if ui.button(RichText::new(format!("[DIR] {}", name)).color(text_main())).clicked() {
                        next_dir = Some(path);
                    }
                });
            }
        });

        if let Some(d) = next_dir {
            self.browse_dir = d;
        }

        ui.add_space(10.0);
        ui.horizontal(|ui| {
            if ui.button("Save").clicked() {
                self.dirs = self.checked.iter().cloned().collect();
                save_library(&self.dirs);
                self.adding = false;
            }
            if ui.button("Cancel").clicked() {
                self.adding = false;
            }
        });
    }
}
