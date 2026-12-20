use std::sync::atomic::{AtomicBool, Ordering};

static LIBRARY_DIRTY: AtomicBool = AtomicBool::new(false);

pub fn take_library_dirty() -> bool {
    LIBRARY_DIRTY.swap(false, Ordering::Relaxed)
}
use crate::{accent_cyan, accent_purple, accent_red, bg_panel, text_main, text_muted};
use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Vec2};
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
    pub browse_dir: PathBuf,
}

impl LibraryWindow {
    pub fn new() -> Self {
        let (_, lib_mount) = crate::detect::virtual_library_mount();
        let dirs = load_library();
        Self { open: false, dirs, browse_dir: lib_mount }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, lang: &crate::lang::LangManager) {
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
                ui.label(RichText::new(lang.t("Library")).size(18.0).color(accent_cyan()).strong());
                ui.separator();
                self.render_body(ui, lang);
            });
        if modal.should_close() {
            self.open = false;
        }
    }

    fn render_body(&mut self, ui: &mut egui::Ui, lang: &crate::lang::LangManager) {
        ui.horizontal_wrapped(|ui| {
            let (_, lib_p) = crate::detect::virtual_library_mount();
            let vols = {
                #[cfg(target_os = "linux")]
                { crate::explorer::detect_mounted_volumes() }
                #[cfg(not(target_os = "linux"))]
                { vec![(lang.t("Library"), lib_p.clone())] }
            };
            if let Ok(h) = std::env::var("HOME") {
                let hp = PathBuf::from(h);
                if ui.selectable_label(self.browse_dir == hp, "~").clicked() {
                    self.browse_dir = hp;
                }
            }
            for (lbl, vp) in vols {
                let on = self.browse_dir == vp || (vp != lib_p && self.browse_dir.starts_with(&vp));
                let shown = if vp == lib_p { lang.t("Library") } else { lbl };
                if ui.selectable_label(on, &shown).clicked() {
                    self.browse_dir = vp;
                }
            }
        });
        ui.separator();
        self.render_list(ui, lang);
        ui.add_space(8.0);
        if ui.button(lang.t("Close")).clicked() {
            ui.close();
        }
    }

    fn render_list(&mut self, ui: &mut egui::Ui, lang: &crate::lang::LangManager) {
        if crate::detect::is_library_mount(&self.browse_dir) {
            if self.dirs.is_empty() {
                ui.label(RichText::new(lang.t("No folders in library")).color(text_muted()));
                return;
            }
            let mut rem = None;
            for (i, p) in self.dirs.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.button(RichText::new("X").color(accent_red())).clicked() {
                        rem = Some(i);
                    }
                    let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("?");
                    ui.label(RichText::new(format!("[DIR] {}", name)).color(text_main()));
                });
            }
            if let Some(i) = rem {
                self.dirs.remove(i);
                save_library(&self.dirs);
            }
            return;
        }

        if ui.button("..").clicked() {
            if let Some(p) = self.browse_dir.parent() {
                self.browse_dir = p.to_path_buf();
            }
        }
        let mut subdirs = Vec::new();
        if let Ok(rd) = fs::read_dir(&self.browse_dir) {
            for e in rd.flatten() {
                let p = e.path();
                let n = e.file_name().to_string_lossy().to_string();
                if p.is_dir() && !n.starts_with('.') {
                    subdirs.push((n, p));
                }
            }
        }
        subdirs.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
            for (n, p) in subdirs {
                ui.horizontal(|ui| {
                    let mut on = self.dirs.contains(&p);
                    if ui.checkbox(&mut on, "").changed() {
                        if on {
                            if !self.dirs.contains(&p) { self.dirs.push(p.clone()); }
                        } else {
                            self.dirs.retain(|x| x != &p);
                        }
                        save_library(&self.dirs);
                    }
                    if ui.button(RichText::new(format!("[DIR] {}", n)).color(text_main())).clicked() {
                        self.browse_dir = p;
                    }
                });
            }
        });
    }
}
