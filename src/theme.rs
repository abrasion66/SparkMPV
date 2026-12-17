use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Theme, Vec2};
use std::path::PathBuf;
use std::sync::{OnceLock, RwLock};

#[derive(Clone, Copy)]
pub struct ThemePalette {
    pub bg_dark: Color32,
    pub bg_panel: Color32,
    pub bg_card: Color32,
    pub border_inactive: Color32,
    pub accent_purple: Color32,
    pub accent_cyan: Color32,
    pub accent_green: Color32,
    pub accent_orange: Color32,
    pub accent_red: Color32,
    pub text_main: Color32,
    pub text_muted: Color32,
}

impl Default for ThemePalette {
    fn default() -> Self {
        Self {
            bg_dark: Color32::from_rgb(13, 14, 21),
            bg_panel: Color32::from_rgb(20, 22, 33),
            bg_card: Color32::from_rgb(29, 32, 47),
            border_inactive: Color32::from_rgb(48, 52, 74),
            accent_purple: Color32::from_rgb(187, 154, 247),
            accent_cyan: Color32::from_rgb(125, 207, 255),
            accent_green: Color32::from_rgb(158, 206, 106),
            accent_orange: Color32::from_rgb(255, 158, 100),
            accent_red: Color32::from_rgb(247, 118, 142),
            text_main: Color32::from_rgb(205, 214, 244),
            text_muted: Color32::from_rgb(127, 132, 156),
        }
    }
}

static STATE: OnceLock<RwLock<(String, ThemePalette)>> = OnceLock::new();
fn state() -> &'static RwLock<(String, ThemePalette)> {
    STATE.get_or_init(|| RwLock::new(("Tokyo Night".into(), ThemePalette::default())))
}
pub fn is_noctalia_active() -> bool {
    state().read().unwrap().0 == "Noctalia"
}

pub fn theme_dir() -> PathBuf {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(d) = exe.parent().map(|p| p.join("theme")) {
            if d.is_dir() {
                return d;
            }
        }
    }
    if PathBuf::from("theme").is_dir() {
        PathBuf::from("theme")
    } else {
        PathBuf::from("src/theme")
    }
}

pub fn available_themes() -> Vec<String> {
    let mut list: Vec<String> = std::fs::read_dir(theme_dir())
        .ok()
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().and_then(|x| x.to_str()) == Some("theme"))
        .filter_map(|e| {
            e.path()
                .file_stem()
                .and_then(|s| s.to_str())
                .map(String::from)
        })
        .collect();
    list.sort();
    list.push("Noctalia".into());
    list
}

fn parse_hex(h: &str) -> Option<Color32> {
    let h = h.trim().trim_start_matches(35 as char);
    if h.len() != 6 {
        return None;
    }
    Some(Color32::from_rgb(
        u8::from_str_radix(&h[0..2], 16).ok()?,
        u8::from_str_radix(&h[2..4], 16).ok()?,
        u8::from_str_radix(&h[4..6], 16).ok()?,
    ))
}

fn apply_kv(p: &mut ThemePalette, k: &str, c: Color32) {
    match k {
        "bg_dark" | "surface_container_low" => p.bg_dark = c,
        "bg_panel" | "surface" => p.bg_panel = c,
        "bg_card" | "surface_container_high" => p.bg_card = c,
        "border_inactive" | "outline" => p.border_inactive = c,
        "accent_purple" | "tertiary" => p.accent_purple = c,
        "accent_cyan" | "primary" => p.accent_cyan = c,
        "accent_green" | "secondary" => p.accent_green = c,
        "accent_orange" | "primary_container" => p.accent_orange = c,
        "accent_red" | "error" => p.accent_red = c,
        "text_main" | "on_surface" => p.text_main = c,
        "text_muted" | "on_surface_variant" => p.text_muted = c,
        _ => {}
    }
}

pub fn set_active_theme(name: &str) {
    let mut pal = ThemePalette::default();
    if name == "Noctalia" {
        if let Ok(home) = std::env::var("HOME") {
            let p = PathBuf::from(home).join(".cache/noctalia/blender_theme_rendered.py");
            if let Ok(txt) = std::fs::read_to_string(p) {
                for l in txt.lines() {
                    if let Some((k, v)) = l.trim().split_once(58 as char) {
                        if let Some(c) = parse_hex(
                            v.trim()
                                .trim_end_matches(44 as char)
                                .trim()
                                .trim_matches(34 as char),
                        ) {
                            apply_kv(&mut pal, k.trim().trim_matches(34 as char), c);
                        }
                    }
                }
            }
        }
    } else if let Ok(txt) = std::fs::read_to_string(theme_dir().join(format!("{name}.theme"))) {
        for l in txt.lines() {
            if let Some((k, v)) = l.trim().split_once(61 as char) {
                if let Some(c) = parse_hex(v) {
                    apply_kv(&mut pal, k.trim(), c);
                }
            }
        }
    }
    *state().write().unwrap() = (name.to_string(), pal);
}

pub fn bg_dark() -> Color32 {
    state().read().unwrap().1.bg_dark
}
pub fn bg_panel() -> Color32 {
    state().read().unwrap().1.bg_panel
}
pub fn bg_card() -> Color32 {
    state().read().unwrap().1.bg_card
}
pub fn border_inactive() -> Color32 {
    state().read().unwrap().1.border_inactive
}
pub fn accent_purple() -> Color32 {
    state().read().unwrap().1.accent_purple
}
pub fn accent_cyan() -> Color32 {
    state().read().unwrap().1.accent_cyan
}
pub fn accent_green() -> Color32 {
    state().read().unwrap().1.accent_green
}
pub fn accent_orange() -> Color32 {
    state().read().unwrap().1.accent_orange
}
pub fn accent_red() -> Color32 {
    state().read().unwrap().1.accent_red
}
pub fn text_main() -> Color32 {
    state().read().unwrap().1.text_main
}
pub fn text_muted() -> Color32 {
    state().read().unwrap().1.text_muted
}

pub fn setup_theme(ctx: &egui::Context) {
    ctx.set_theme(Theme::Dark);
    ctx.style_mut_of(Theme::Dark, |s| {
        s.visuals.dark_mode = true;
        s.visuals.window_fill = bg_panel();
        s.visuals.panel_fill = bg_dark();
        s.visuals.faint_bg_color = bg_card();
        s.visuals.override_text_color = Some(text_main());
        s.visuals.widgets.inactive.bg_fill = bg_card();
        s.interaction.selectable_labels = false;
    });
}

pub fn render_panel_frame(
    title: &str,
    accent: Color32,
    sel: bool,
    ui: &mut egui::Ui,
    add: impl FnOnce(&mut egui::Ui),
) -> bool {
    let r = egui::Frame::new()
        .fill(ui.style().visuals.window_fill)
        .stroke(Stroke::new(
            if sel { 1.5 } else { 1.0 },
            if sel { accent } else { border_inactive() },
        ))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Vec2::new(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.horizontal(|ui| {
                ui.label(RichText::new(title).size(12.5).strong().color(if sel {
                    accent
                } else {
                    text_main()
                }));
            });
            ui.add_space(4.0);
            add(ui);
        })
        .response
        .rect;
    ui.input(|i| {
        (!crate::menu::is_menu_blocking_clicks() && i.pointer.primary_clicked())
            && i.pointer.interact_pos().map_or(false, |p| r.contains(p))
    })
}
