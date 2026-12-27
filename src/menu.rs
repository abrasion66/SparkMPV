use std::sync::atomic::{AtomicBool, Ordering};
static MENU_BLOCKS_CLICKS: AtomicBool = AtomicBool::new(false);
pub fn is_menu_blocking_clicks() -> bool {
    MENU_BLOCKS_CLICKS.load(Ordering::Relaxed) || crate::cleanup::is_open()
}

use crate::config::AppConfig;
use crate::lang::LangManager;
use crate::{
    accent_cyan, accent_orange, accent_purple, accent_red, bg_card, bg_panel, border_inactive,
    text_main, text_muted,
};
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};

const SPARK_BANNER: &str = "╔═╗╔═╗╔═╗╦═╗╦╔═   ╔╦╗╔═╗╦  ╦
╚═╗╠═╝╠═╣╠╦╝╠╩╗───║║║╠═╝╚╗╔╝
╚═╝╩  ╩ ╩╩╚═╩ ╩   ╩ ╩╩   ╚╝ ";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UiLayout {
    SparkGrid,
    Classic,
}

fn cache_dir() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| std::path::PathBuf::from(h).join(".cache"))
        })?;
    Some(base.join("sparkmpv"))
}

pub fn load_playlist_open() -> bool {
    let Some(p) = cache_dir().map(|d| d.join("playlist_open.sav")) else {
        return false;
    };
    matches!(
        std::fs::read_to_string(p).ok().as_deref().map(str::trim),
        Some("1") | Some("true")
    )
}

pub fn save_playlist_open(open: bool) {
    let Some(dir) = cache_dir() else {
        return;
    };
    let _ = std::fs::create_dir_all(&dir);
    let _ = std::fs::write(dir.join("playlist_open.sav"), if open { "1" } else { "0" });
}

impl UiLayout {
    fn save_path() -> Option<std::path::PathBuf> {
        Some(cache_dir()?.join("layout.sav"))
    }

    pub fn load() -> Self {
        let Some(p) = Self::save_path() else {
            return Self::SparkGrid;
        };
        match std::fs::read_to_string(p).ok().as_deref().map(str::trim) {
            Some("classic") => Self::Classic,
            _ => Self::SparkGrid,
        }
    }

    pub fn save(self) {
        let Some(p) = Self::save_path() else {
            return;
        };
        if let Some(parent) = p.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let val = match self {
            Self::SparkGrid => "spark",
            Self::Classic => "classic",
        };
        let _ = std::fs::write(p, val);
    }
}

pub enum MenuAction {
    Quit,
    SetGrid,
    SetWindowed,
    SetOverlay,
    SetFullscreen,
    OpenCleanup,
}

#[derive(Clone, Debug, Default)]
pub struct AutoQuit {
    pub at_file_end: bool,
    pub at_playlist_end: bool,
    pub at_time: bool,
    pub hour: u8,
    pub minute: u8,
    /// When set, ignores the current minute so arming the timer never closes immediately.
    pub skip_current_min: Option<(i32, i32)>,
    /// Modal dialog state for entering the quit time (never saved to disk).
    pub show_time_dialog: bool,
    edit_digits: [u8; 4],
    edit_from_enable: bool,
    hold_btn: Option<(usize, i8)>,
    hold_started_at: Option<std::time::Instant>,
    hold_last_step_at: Option<std::time::Instant>,
}

impl AutoQuit {
    pub fn quit_target(&self) -> Option<crate::osd::QuitTarget> {
        (self.at_time && !self.show_time_dialog).then_some(crate::osd::QuitTarget {
            hour: self.hour,
            minute: self.minute,
            skip_current_min: self.skip_current_min,
        })
    }

    pub fn open_time_dialog(&mut self, from_enable: bool) {
        let (ch, cm) = crate::osd::local_hour_min();
        let total = ((ch * 60 + cm + 2).rem_euclid(1440)) as u32;
        let h = (total / 60) as u8;
        let m = (total % 60) as u8;
        self.edit_digits = [h / 10, h % 10, m / 10, m % 10];
        self.edit_from_enable = from_enable;
        self.hold_btn = None;
        self.hold_started_at = None;
        self.hold_last_step_at = None;
        self.show_time_dialog = true;
    }

    fn step_digit(&mut self, idx: usize, delta: i8) {
        let d = &mut self.edit_digits;
        match idx {
            0 => {
                let next = (d[0] as i8 + delta).rem_euclid(3) as u8;
                d[0] = next;
                if d[0] == 2 && d[1] > 3 {
                    d[1] = 3;
                }
            }
            1 => {
                let max = if d[0] == 2 { 4 } else { 10 };
                d[1] = (d[1] as i8 + delta).rem_euclid(max) as u8;
            }
            2 => {
                d[2] = (d[2] as i8 + delta).rem_euclid(6) as u8;
            }
            3 => {
                d[3] = (d[3] as i8 + delta).rem_euclid(10) as u8;
            }
            _ => {}
        }
    }

    fn confirm_dialog(&mut self) {
        let d = self.edit_digits;
        let h = (d[0] * 10 + d[1]).min(23);
        let m = (d[2] * 10 + d[3]).min(59);
        self.at_file_end = false;
        self.at_playlist_end = false;
        self.hour = h;
        self.minute = m;
        self.at_time = true;
        self.skip_current_min = Some(crate::osd::local_hour_min());
        self.edit_from_enable = false;
        self.hold_btn = None;
        self.hold_started_at = None;
        self.hold_last_step_at = None;
        self.show_time_dialog = false;
    }

    fn cancel_dialog(&mut self) {
        if self.edit_from_enable {
            self.at_time = false;
            self.skip_current_min = None;
        }
        self.edit_from_enable = false;
        self.hold_btn = None;
        self.hold_started_at = None;
        self.hold_last_step_at = None;
        self.show_time_dialog = false;
    }
}

pub struct MenuBar {
    is_menu_open: bool,
    phase: f32,
    scroll_x: f32,
    show_about: bool,
    pub show_help: bool,
    help_tab: usize,
    pub layout: UiLayout,
    pub auto_quit: AutoQuit,
    library: crate::library::LibraryWindow,
}

impl MenuBar {
    pub fn new() -> Self {
        Self {
            is_menu_open: false,
            phase: 0.0,
            scroll_x: 0.0,
            show_about: false,
            show_help: false,
            help_tab: 0,
            layout: UiLayout::load(),
            auto_quit: AutoQuit::default(),
            library: crate::library::LibraryWindow::new(),
        }
    }

    pub fn toggle_help(&mut self) {
        self.show_help = !self.show_help;
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        lang: &mut LangManager,
        config: &mut AppConfig,
        active_title: Option<&str>,
        overlay_active: bool,
    ) -> Option<MenuAction> {
        let mut action = None;

        // Detect top hover or open dropdown
        let pointer_near_top =
            ui.input(|i| i.pointer.hover_pos().map(|p| p.y <= 68.0).unwrap_or(false));
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        let was_open = self.is_menu_open
            || popup_open
            || self.show_about
            || self.show_help
            || self.library.open
            || self.auto_quit.show_time_dialog;
        self.is_menu_open = pointer_near_top || popup_open;
        MENU_BLOCKS_CLICKS.store(
            was_open
                || self.is_menu_open
                || self.show_about
                || self.show_help
                || self.auto_quit.show_time_dialog,
            Ordering::Relaxed,
        );

        egui::Panel::top("top_menu_header")
            .exact_size(64.0)
            .frame(
                egui::Frame::new()
                    .fill(bg_panel())
                    .stroke(Stroke::new(1.0_f32, border_inactive()))
                    .inner_margin(Vec2::new(10.0, 6.0)),
            )
            .show(ui, |ui| {
                ui.interact(
                    ui.max_rect(),
                    ui.scope_id().with("bg_blocker"),
                    egui::Sense::click(),
                );
                if !self.is_menu_open {
                    if let Some(title) = active_title.filter(|t| !t.trim().is_empty()) {
                        let dt = ui.ctx().input(|i| i.stable_dt).clamp(0.001, 0.1);
                        self.phase += dt * 1.15;
                        self.scroll_x += dt * 20.0;
                        ui.ctx().request_repaint();

                        let rect = ui.available_rect_before_wrap();
                        let mid_y = rect.center().y;
                        let chars: Vec<char> = title.to_uppercase().chars().collect();
                        let cell_w = 24.0_f32;
                        let total_w = chars.len() as f32 * cell_w;
                        let start_x = if total_w <= rect.width() - 16.0 {
                            rect.center().x - total_w * 0.5
                        } else {
                            let wrap = total_w + 64.0;
                            rect.left() + 8.0 - (self.scroll_x % wrap)
                        };
                        let base_h = (rect.height() * 0.84).clamp(24.0, 44.0);
                        let painter = ui.painter();

                        for (idx, &ch) in chars.iter().enumerate() {
                            let mut x = start_x + idx as f32 * cell_w + cell_w * 0.5;
                            if total_w > rect.width() - 16.0 && x < rect.left() - cell_w {
                                x += total_w + 64.0;
                            }
                            if x < rect.left() + 8.0 || x > rect.right() - 8.0 || ch == ' ' {
                                continue;
                            }
                            let angle = self.phase - idx as f32 * 0.34;
                            let cos_a = angle.cos();
                            let scale_y = cos_a.abs().max(0.08);
                            let front = cos_a >= 0.0;

                            let col = if scale_y < 0.22 {
                                Color32::WHITE
                            } else if front {
                                accent_cyan()
                            } else {
                                accent_purple()
                            };

                            let card_h = base_h * scale_y;
                            let card = Rect::from_center_size(
                                Pos2::new(x, mid_y),
                                Vec2::new(cell_w - 3.0, card_h),
                            );
                            painter.rect_filled(
                                card,
                                CornerRadius::same(3),
                                bg_card().linear_multiply(if front { 1.15 } else { 0.85 }),
                            );
                            painter.rect_stroke(
                                card,
                                CornerRadius::same(3),
                                Stroke::new(1.0, col.linear_multiply(0.5)),
                                egui::StrokeKind::Inside,
                            );

                            if scale_y > 0.24 {
                                let font_sz = (base_h * 0.78 * scale_y.sqrt()).clamp(8.0, 32.0);
                                painter.text(
                                    Pos2::new(x, mid_y),
                                    egui::Align2::CENTER_CENTER,
                                    ch.to_string(),
                                    egui::FontId::proportional(font_sz),
                                    if front { text_main() } else { accent_orange() },
                                );
                            } else {
                                painter.line_segment(
                                    [
                                        Pos2::new(x - cell_w * 0.4, mid_y),
                                        Pos2::new(x + cell_w * 0.4, mid_y),
                                    ],
                                    Stroke::new(2.5, Color32::WHITE),
                                );
                            }
                        }
                    } else {
                        // Default display: centered ASCII banner
                        let rect = ui.available_rect_before_wrap();
                        let font_sz = (rect.height() * 0.30).clamp(13.5, 16.5);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(SPARK_BANNER)
                                    .size(font_sz)
                                    .color(accent_purple())
                                    .monospace()
                                    .strong(),
                            );
                        });
                    }
                } else {
                    // Full menu bar on top hover
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("⚡ SPARK-MPV")
                                    .size(12.0)
                                    .color(accent_purple())
                                    .strong()
                                    .monospace(),
                            );
                        });

                        ui.separator();
                        action = self.draw_menu_items(ui, lang, config, overlay_active, false);
                    });
                }
            });

        self.draw_modals(ui, lang);
        action
    }

    /// Floating top menu bar revealed on hover near the top edge in Fullscreen mode.
    pub fn ui_fullscreen_hover(
        &mut self,
        ui: &mut egui::Ui,
        screen_rect: Rect,
        lang: &mut LangManager,
        config: &mut AppConfig,
    ) -> (Option<MenuAction>, bool) {
        let mut action = None;
        let pointer_near_top = ui.input(|i| {
            i.pointer
                .hover_pos()
                .is_some_and(|p| p.y <= screen_rect.top() + 56.0)
        });
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        let visible = pointer_near_top || popup_open;
        let blocking = visible
            || self.show_about
            || self.show_help
            || self.library.open
            || self.auto_quit.show_time_dialog;
        self.is_menu_open = visible;
        MENU_BLOCKS_CLICKS.store(blocking, Ordering::Relaxed);

        if visible {
            let area_rect = Rect::from_min_size(
                screen_rect.min,
                Vec2::new(screen_rect.width(), 56.0),
            );
            egui::Area::new(egui::Id::unique("fullscreen_top_menu_hover"))
                .order(egui::Order::Foreground)
                .fixed_pos(area_rect.min)
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(area_rect.width());
                    ui.set_max_width(area_rect.width());
                    egui::Frame::new()
                        .fill(Color32::from_rgba_unmultiplied(20, 22, 32, 225))
                        .stroke(Stroke::new(1.0_f32, accent_purple().linear_multiply(0.55)))
                        .inner_margin(Vec2::new(12.0, 6.0))
                        .show(ui, |ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        RichText::new("⚡ SPARK-MPV")
                                            .size(11.5)
                                            .color(accent_purple())
                                            .strong()
                                            .monospace(),
                                    );
                                });
                                ui.separator();
                                action = self.draw_menu_items(ui, lang, config, false, true);
                            });
                        });
                });
        }

        self.draw_modals(ui, lang);
        (action, visible)
    }

    fn draw_menu_items(
        &mut self,
        ui: &mut egui::Ui,
        lang: &mut LangManager,
        config: &mut AppConfig,
        overlay_active: bool,
        in_fullscreen: bool,
    ) -> Option<MenuAction> {
        let mut action = None;
        egui::MenuBar::new().ui(ui, |ui| {
            if ui
                .button(format!("📚 {}", lang.entry("Library").label))
                .clicked()
            {
                self.library.open = true;
            }
            ui.menu_button(format!("⚙ {}", lang.entry("Options").label), |ui| {
                ui.menu_button(
                    format!("🪟 {}", lang.entry("Layout").label),
                    |ui| {
                        if ui
                            .selectable_label(
                                !in_fullscreen
                                    && !overlay_active
                                    && self.layout == UiLayout::SparkGrid,
                                lang.entry("2×2").label,
                            )
                            .clicked()
                        {
                            action = Some(MenuAction::SetGrid);
                            ui.close();
                        }
                        if ui
                            .selectable_label(
                                !in_fullscreen
                                    && !overlay_active
                                    && self.layout == UiLayout::Classic,
                                lang.entry("Windowed").label,
                            )
                            .clicked()
                        {
                            action = Some(MenuAction::SetWindowed);
                            ui.close();
                        }
                        if ui
                            .selectable_label(
                                !in_fullscreen && overlay_active,
                                lang.entry("Overlay").label,
                            )
                            .clicked()
                        {
                            action = Some(MenuAction::SetOverlay);
                            ui.close();
                        }
                        if ui
                            .selectable_label(in_fullscreen, lang.entry("Fullscreen").label)
                            .clicked()
                        {
                            action = Some(MenuAction::SetFullscreen);
                            ui.close();
                        }
                    },
                );
                ui.menu_button(
                    format!("🌐 {}", lang.entry("Language (l)").label),
                    |ui| {
                        let current = lang.current_lang.clone();
                        let langs = lang.available_langs.clone();
                        for l in langs {
                            if ui.selectable_label(current == l, &l).clicked() {
                                lang.load_language(&l);
                                config.set_language(&lang.current_lang);
                                ui.close();
                            }
                        }
                    },
                );
                ui.menu_button(
                    format!("🎨 {}", lang.entry("Theme (t)").label),
                    |ui| {
                        for t_name in crate::available_themes() {
                            if ui.selectable_label(config.theme == t_name, &t_name).clicked() {
                                crate::set_active_theme(&t_name);
                                crate::setup_theme(ui.ctx());
                                config.set_theme(t_name);
                                ui.close();
                            }
                        }
                    },
                );
                crate::osd::menu_ui(ui, lang, config);
                if ui
                    .button(format!("🧹 {}", lang.entry("Cleanup").label))
                    .clicked()
                {
                    action = Some(MenuAction::OpenCleanup);
                    ui.close();
                }
                ui.separator();
                ui.menu_button(
                    format!("⏰ {}", lang.entry("Auto-quit").label),
                    |ui| {
                        let file_changed = ui
                            .checkbox(
                                &mut self.auto_quit.at_file_end,
                                lang.entry("End of file").label,
                            )
                            .changed();
                        if file_changed && self.auto_quit.at_file_end {
                            self.auto_quit.at_playlist_end = false;
                            self.auto_quit.at_time = false;
                            self.auto_quit.skip_current_min = None;
                            self.auto_quit.show_time_dialog = false;
                        }
                        let pl_changed = ui
                            .checkbox(
                                &mut self.auto_quit.at_playlist_end,
                                lang.entry("End of playlist").label,
                            )
                            .changed();
                        if pl_changed && self.auto_quit.at_playlist_end {
                            self.auto_quit.at_file_end = false;
                            self.auto_quit.at_time = false;
                            self.auto_quit.skip_current_min = None;
                            self.auto_quit.show_time_dialog = false;
                        }
                        let was_at_time = self.auto_quit.at_time;
                        let toggled_time = ui
                            .checkbox(
                                &mut self.auto_quit.at_time,
                                lang.entry("Specific time").label,
                            )
                            .changed();
                        if toggled_time {
                            if self.auto_quit.at_time && !was_at_time {
                                self.auto_quit.open_time_dialog(true);
                                ui.close();
                            } else {
                                self.auto_quit.skip_current_min = None;
                                self.auto_quit.show_time_dialog = false;
                            }
                        }
                        if self.auto_quit.at_time && !self.auto_quit.show_time_dialog {
                            let label = format!(
                                "⏰ {:02}:{:02}  —  {}",
                                self.auto_quit.hour,
                                self.auto_quit.minute,
                                lang.entry("Quit time").label
                            );
                            if ui.button(label).clicked() {
                                self.auto_quit.open_time_dialog(false);
                                ui.close();
                            }
                        }
                    },
                );
            });
            if ui
                .button(format!("❓ {}", lang.entry("Help (F1)").label))
                .clicked()
            {
                self.show_help = true;
            }
            if ui
                .button(format!("ℹ {}", lang.entry("About").label))
                .clicked()
            {
                self.show_about = true;
            }
            ui.with_layout(
                egui::Layout::right_to_left(egui::Align::Center),
                |ui| {
                    if ui
                        .button(
                            RichText::new(format!("🚪 {}", lang.entry("Quit (q)").label))
                                .color(accent_red()),
                        )
                        .clicked()
                    {
                        action = Some(MenuAction::Quit);
                    }
                },
            );
        });
        action
    }

    fn draw_auto_quit_modal(&mut self, ui: &mut egui::Ui, lang: &LangManager) {
        if !self.auto_quit.show_time_dialog {
            return;
        }
        MENU_BLOCKS_CLICKS.store(true, Ordering::Relaxed);

        let mut do_confirm = false;
        let mut do_cancel = false;

        let modal = egui::Modal::new(egui::Id::unique("auto_quit_time_modal"))
            .backdrop_color(Color32::from_black_alpha(175))
            .frame(
                egui::Frame::window(ui.style())
                    .fill(bg_panel())
                    .stroke(Stroke::new(1.5, accent_red()))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Vec2::new(22.0, 18.0)),
            )
            .show(ui.ctx(), |ui| {
                ui.set_min_width(290.0);
                ui.vertical_centered(|ui| {
                    ui.label(
                        RichText::new(format!("⏰ {}", lang.entry("Set quit time").label))
                            .size(16.0)
                            .color(accent_red())
                            .strong(),
                    );
                });
                ui.add_space(12.0);

                // 4 individual digit columns with press-and-hold auto-scrolling arrow buttons
                let mut held_now: Option<(usize, i8)> = None;
                ui.horizontal(|ui| {
                    ui.add_space((ui.available_width() - 226.0).max(0.0) * 0.5);
                    for col in 0..4usize {
                        if col == 2 {
                            ui.vertical(|ui| {
                                ui.add_space(34.0);
                                ui.label(
                                    RichText::new(":")
                                        .size(32.0)
                                        .monospace()
                                        .strong()
                                        .color(accent_red()),
                                );
                            });
                        }
                        ui.vertical(|ui| {
                            ui.set_width(48.0);
                            let up_resp = ui.add_sized(
                                [44.0, 26.0],
                                egui::Button::new(RichText::new("▲").size(13.0)),
                            );
                            if up_resp.is_pointer_button_down_on() {
                                held_now = Some((col, 1));
                            }
                            ui.add_space(4.0);
                            egui::Frame::new()
                                .fill(bg_card())
                                .stroke(Stroke::new(1.0, border_inactive()))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Vec2::new(0.0, 6.0))
                                .show(ui, |ui| {
                                    ui.set_min_width(44.0);
                                    ui.vertical_centered(|ui| {
                                        ui.label(
                                            RichText::new(format!(
                                                "{}",
                                                self.auto_quit.edit_digits[col]
                                            ))
                                            .size(30.0)
                                            .monospace()
                                            .strong()
                                            .color(text_main()),
                                        );
                                    });
                                });
                            ui.add_space(4.0);
                            let down_resp = ui.add_sized(
                                [44.0, 26.0],
                                egui::Button::new(RichText::new("▼").size(13.0)),
                            );
                            if down_resp.is_pointer_button_down_on() {
                                held_now = Some((col, -1));
                            }
                        });
                    }
                });

                if let Some((col, delta)) = held_now {
                    let now = std::time::Instant::now();
                    if self.auto_quit.hold_btn != Some((col, delta)) {
                        self.auto_quit.step_digit(col, delta);
                        self.auto_quit.hold_btn = Some((col, delta));
                        self.auto_quit.hold_started_at = Some(now);
                        self.auto_quit.hold_last_step_at = Some(now);
                    } else if let (Some(started), Some(last)) = (
                        self.auto_quit.hold_started_at,
                        self.auto_quit.hold_last_step_at,
                    ) && started.elapsed().as_millis() >= 350
                        && last.elapsed().as_millis() >= 110
                    {
                        self.auto_quit.step_digit(col, delta);
                        self.auto_quit.hold_last_step_at = Some(now);
                    }
                    ui.ctx()
                        .request_repaint_after(std::time::Duration::from_millis(50));
                } else {
                    self.auto_quit.hold_btn = None;
                    self.auto_quit.hold_started_at = None;
                    self.auto_quit.hold_last_step_at = None;
                }

                if ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                    do_confirm = true;
                }
                if ui.input(|i| i.key_pressed(egui::Key::Escape)) {
                    do_cancel = true;
                }

                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.add_space((ui.available_width() - 190.0).max(0.0) * 0.5);
                    if ui
                        .add_sized([90.0, 30.0], egui::Button::new(lang.entry("Cancel").label))
                        .clicked()
                    {
                        do_cancel = true;
                    }
                    ui.add_space(10.0);
                    if ui
                        .add_sized(
                            [90.0, 30.0],
                            egui::Button::new(
                                RichText::new(lang.entry("OK").label)
                                    .color(accent_red())
                                    .strong(),
                            ),
                        )
                        .clicked()
                    {
                        do_confirm = true;
                    }
                });
            });

        if do_confirm {
            self.auto_quit.confirm_dialog();
            ui.ctx().request_repaint();
        } else if do_cancel || modal.should_close() {
            self.auto_quit.cancel_dialog();
            ui.ctx().request_repaint();
        }
    }

    fn draw_modals(&mut self, ui: &mut egui::Ui, lang: &LangManager) {
        self.library.ui(ui, lang);
        self.draw_auto_quit_modal(ui, lang);

        if self.show_about {
            let modal = egui::Modal::new(egui::Id::unique("about_modal"))
                .backdrop_color(Color32::from_black_alpha(175))
                .frame(
                    egui::Frame::window(ui.style())
                        .fill(bg_panel())
                        .stroke(Stroke::new(1.5, accent_purple()))
                        .corner_radius(CornerRadius::same(10))
                        .inner_margin(Vec2::new(22.0, 18.0)),
                )
                .show(ui.ctx(), |ui| {
                    ui.set_min_width(310.0);
                    egui::Frame::new()
                        .fill(bg_card())
                        .stroke(Stroke::new(1.0, accent_cyan()))
                        .corner_radius(CornerRadius::same(6))
                        .inner_margin(Vec2::new(16.0, 10.0))
                        .show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new("⚡ SparkMPV")
                                        .size(24.0)
                                        .color(accent_cyan())
                                        .strong(),
                                );
                                ui.label(
                                    RichText::new(format!(
                                        "v{} • {} • abrasion66",
                                        env!("CARGO_PKG_VERSION"),
                                        lang.entry("December 2026").label
                                    ))
                                    .size(11.5)
                                    .color(text_muted()),
                                );
                            });
                        });
                    ui.add_space(10.0);
                    ui.vertical_centered(|ui| {
                        ui.label(
                            RichText::new(lang.entry("Simple media player for Linux").label)
                                .size(12.5)
                                .color(text_main()),
                        );
                        ui.label(
                            RichText::new(lang.entry("Inspired by SparkPlayer").label)
                                .size(12.0)
                                .color(accent_orange()),
                        );
                    });
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(lang.entry("Core libraries:").label)
                            .size(12.5)
                            .color(accent_purple())
                            .strong(),
                    );
                    ui.add_space(4.0);
                    for lib in [
                        "Rust (Edition 2024)",
                        "egui / eframe 0.38",
                        "libmpv2 7.0",
                        "rfd 0.18",
                        "image 0.25",
                        "PipeWire / PulseAudio",
                    ] {
                        ui.label(
                            RichText::new(format!("• {}", lib))
                                .size(12.0)
                                .color(accent_cyan())
                                .monospace(),
                        );
                    }
                    ui.add_space(14.0);
                    ui.vertical_centered(|ui| {
                        if ui
                            .button(
                                RichText::new(format!("  {}  ", lang.entry("Close").label))
                                    .size(12.5)
                                    .color(accent_cyan())
                                    .strong(),
                            )
                            .clicked()
                        {
                            ui.close();
                        }
                    });
                });

            if modal.should_close() {
                self.show_about = false;
            }
        }
        self.ui_help_modal(ui, lang);
    }

    pub fn ui_help_modal(&mut self, ui: &mut egui::Ui, lang: &LangManager) {
        if !self.show_help {
            return;
        }
        MENU_BLOCKS_CLICKS.store(true, Ordering::Relaxed);

        let modal = egui::Modal::new(egui::Id::unique("help_modal"))
            .backdrop_color(Color32::from_black_alpha(185))
            .frame(
                egui::Frame::window(ui.style())
                    .fill(bg_panel())
                    .stroke(Stroke::new(1.5, accent_cyan()))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Vec2::new(22.0, 18.0)),
            )
            .show(ui.ctx(), |ui| {
                ui.set_min_width(560.0);
                ui.set_max_width(660.0);

                egui::Frame::new()
                    .fill(bg_card())
                    .stroke(Stroke::new(1.0, accent_purple()))
                    .corner_radius(CornerRadius::same(6))
                    .inner_margin(Vec2::new(16.0, 10.0))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(format!(
                                    "⚡ SparkMPV — {}",
                                    lang.entry("Keyboard Shortcuts & Guide").label
                                ))
                                .size(17.0)
                                .color(accent_purple())
                                .strong(),
                            );
                        });
                    });

                ui.add_space(8.0);

                // Two-tab switcher: Shortcuts | Guide (50/50 split)
                let total_w = ui.available_width();
                let tab_gap = 6.0_f32;
                let half_w = (total_w - tab_gap) * 0.5;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = tab_gap;
                    let on_shortcuts = self.help_tab == 0;
                    if ui
                        .add_sized(
                            Vec2::new(half_w, 28.0),
                            egui::Button::new(
                                RichText::new(lang.entry("Shortcuts").label)
                                    .size(12.5)
                                    .color(if on_shortcuts { bg_panel() } else { text_main() })
                                    .strong(),
                            )
                            .fill(if on_shortcuts { accent_cyan() } else { bg_card() })
                            .corner_radius(CornerRadius::same(5)),
                        )
                        .clicked()
                    {
                        self.help_tab = 0;
                    }
                    let on_guide = self.help_tab == 1;
                    if ui
                        .add_sized(
                            Vec2::new(half_w, 28.0),
                            egui::Button::new(
                                RichText::new(lang.entry("Guide").label)
                                    .size(12.5)
                                    .color(if on_guide { bg_panel() } else { text_main() })
                                    .strong(),
                            )
                            .fill(if on_guide { accent_purple() } else { bg_card() })
                            .corner_radius(CornerRadius::same(5)),
                        )
                        .clicked()
                    {
                        self.help_tab = 1;
                    }
                });

                ui.add_space(6.0);
                ui.separator();
                ui.add_space(4.0);

                egui::ScrollArea::vertical()
                    .max_height(400.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if self.help_tab == 0 {
                            help_section_header(
                                ui,
                                lang.entry("Playback & Fullscreen").label,
                                accent_orange(),
                            );
                            help_row(ui, "Space", lang.entry("Play / Pause").label);
                            help_row(ui, "F", lang.entry("Cycle 2×2 → Windowed → Fullscreen").label);
                            help_row(
                                ui,
                                "Esc",
                                lang.entry("Close Skip editor / dialog / Exit Fullscreen").label,
                            );
                            help_row(
                                ui,
                                "Ctrl + F",
                                lang.entry("Fullscreen with overlay controls").label,
                            );
                            help_row(
                                ui,
                                "← / →",
                                lang.entry("Seek -/+ (5 to 30 s, accelerates)").label,
                            );
                            help_row(
                                ui,
                                "← / →",
                                lang.entry("Step frame by frame (Skip editor)").label,
                            );
                            help_row(ui, "↑ / ↓", lang.entry("Volume ±5% (TV-style bar)").label);
                            help_row(ui, "+ / -", lang.entry("Playback speed ±0.1x").label);
                            help_row(ui, "0 / Backspace", lang.entry("Reset speed to 1.0x").label);
                            help_row(ui, "M", lang.entry("Mute / Unmute (MUTE badge)").label);
                            help_row(
                                ui,
                                &lang.entry("Media keys").label,
                                lang.entry("Play/Pause, Stop, Prev/Next, Volume ±5%, Mute").label,
                            );
                            help_row(
                                ui,
                                "Double-click",
                                lang.entry("Toggle Fullscreen").label,
                            );

                            ui.add_space(4.0);
                            ui.separator();

                            help_section_header(
                                ui,
                                lang.entry("Navigation & Files").label,
                                accent_cyan(),
                            );
                            help_row(
                                ui,
                                "Tab / Shift+Tab",
                                lang.entry("Switch active pane").label,
                            );
                            help_row(ui, "Enter", lang.entry("Open folder or play file").label);
                            help_row(
                                ui,
                                "Double-click",
                                lang.entry("Add to playlist and play").label,
                            );
                            help_row(
                                ui,
                                "Drag & Drop",
                                lang.entry("Drop files onto Playlist tab or button").label,
                            );
                            help_row(
                                ui,
                                "← / →",
                                lang.entry("Parent / Enter folder (Explorer)").label,
                            );
                            help_row(
                                ui,
                                "S",
                                lang.entry("Recursive search (+inc -exc, *, ?)").label,
                            );
                            help_row(
                                ui,
                                "Ctrl + A",
                                lang.entry("Select all items (Explorer)").label,
                            );
                            help_row(
                                ui,
                                "Delete",
                                lang.entry("Delete selected item(s)").label,
                            );
                            help_row(
                                ui,
                                "Ctrl + Z",
                                lang.entry("Undo last playlist removal").label,
                            );
                            help_row(
                                ui,
                                "Enter / Esc",
                                lang.entry("Confirm / Cancel (Quit time dialog)").label,
                            );
                            help_row(
                                ui,
                                "Right-click",
                                lang.entry("Context menu (Rename / Delete)").label,
                            );
                            help_row(
                                ui,
                                "F1",
                                lang.entry("Open / close this help window").label,
                            );
                            help_row(ui, "Q", lang.entry("Quit application").label);
                        } else {
                            help_section_header(
                                ui,
                                lang.entry("Layouts & Fullscreen").label,
                                accent_cyan(),
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Four layouts are available in Options → Layout: 2×2, Windowed, Overlay, and Fullscreen.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Double-click toggles Fullscreen and returns to your starting view (2×2 or Windowed). Only F cycles 2×2 → Windowed → Fullscreen → 2×2.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("In Fullscreen, move the mouse to the top edge to reveal the menu bar and to the bottom edge for playback controls.").label,
                            );

                            ui.add_space(4.0);
                            ui.separator();

                            help_section_header(
                                ui,
                                lang.entry("Playlist, Explorer & Drag-and-Drop").label,
                                accent_purple(),
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Clicking Playlist opens a side drawer (opaque in Windowed mode, semi-transparent in Fullscreen) with two split tabs: Playlist and Explorer.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Drag files from Explorer or Library and drop them onto the Playlist tab or the Playlist button in the control bar to enqueue them.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("The drawer open/closed state and the focus on the last played file are saved automatically between sessions.").label,
                            );

                            ui.add_space(4.0);
                            ui.separator();

                            help_section_header(
                                ui,
                                lang.entry("Shuffle Mode").label,
                                accent_orange(),
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Toggle the Shuffle / Sequential radio button next to Similar in the playlist header.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("When Shuffle is active, the next randomly chosen track blinks its number in orange so you know what plays next.").label,
                            );

                            ui.add_space(4.0);
                            ui.separator();

                            help_section_header(
                                ui,
                                lang.entry("Skip Ranges (Intros & Outros)").label,
                                accent_orange(),
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Click Skip left of Chapters to pause playback and open the bottom-docked editor directly over the video.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Use the timeline bar to scrub, [ In / Out ] on each entry to capture the current frame, and ← / → to step frame by frame.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Skip ranges are shared automatically across similar episodes of the same series.").label,
                            );

                            ui.add_space(4.0);
                            ui.separator();

                            help_section_header(
                                ui,
                                lang.entry("Options, OSD & Auto-quit").label,
                                accent_purple(),
                            );
                            help_doc_item(
                                ui,
                                lang.entry("The Options menu groups Layout, Language, Theme, OSD, and Auto-quit into a single dropdown.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("OSD displays a TV-style floating clock at top-right (Digital HH:MM or minimalist Analog) and remaining time at top-left, shifted clear of the Playlist drawer in Fullscreen.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Auto-quit offers three mutually exclusive modes (End of file, End of playlist, Specific time) that reset on restart. The time picker starts at now + 2 min with press-and-hold ▲ / ▼ arrows.").label,
                            );
                            help_doc_item(
                                ui,
                                lang.entry("Within 5 minutes of quitting, the analog clock turns red and the digital clock switches to a red MM:SS countdown across all three modes.").label,
                            );

                            ui.add_space(4.0);
                            ui.separator();

                            help_section_header(
                                ui,
                                lang.entry("Key Features").label,
                                accent_cyan(),
                            );
                            for feat in [
                                "Virtual Library with Audio/Video filters",
                                "MOD/XM/S3M/IT visualizer & spinning CD",
                                "MPRIS2 integration for Noctalia & playerctl",
                                "Multimedia keys support (window, fullscreen, PiP)",
                                "Real-time Spectrum, Waveform & Tuner",
                                "Automatic sleep/screensaver inhibitor during playback",
                                "Single-instance warning (Open anyway / Cancel)",
                                "Background playlist advance, Skip jumps, and Auto-quit",
                            ] {
                                help_doc_item(ui, lang.entry(feat).label);
                            }
                        }
                    });

                ui.add_space(12.0);
                ui.vertical_centered(|ui| {
                    if ui
                        .button(
                            RichText::new(format!(
                                "  {} (Esc / F1)  ",
                                lang.entry("Close").label
                            ))
                            .size(12.5)
                            .color(accent_cyan())
                            .strong(),
                        )
                        .clicked()
                    {
                        ui.close();
                    }
                });
            });

        if modal.should_close() {
            self.show_help = false;
        }
    }
}

fn help_doc_item(ui: &mut egui::Ui, text: impl Into<String>) {
    ui.label(
        RichText::new(format!("• {}", text.into()))
            .size(12.0)
            .color(text_main()),
    );
    ui.add_space(3.0);
}

fn help_section_header(ui: &mut egui::Ui, title: impl Into<String>, col: Color32) {
    ui.add_space(6.0);
    ui.label(RichText::new(title.into()).size(13.0).color(col).strong());
    ui.add_space(3.0);
}

fn help_row(ui: &mut egui::Ui, key: &str, desc: impl Into<String>) {
    ui.horizontal(|ui| {
        ui.allocate_ui_with_layout(
            Vec2::new(190.0, 20.0),
            egui::Layout::left_to_right(egui::Align::Center),
            |ui| {
                egui::Frame::new()
                    .fill(bg_card())
                    .stroke(Stroke::new(1.0, border_inactive()))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Vec2::new(6.0, 2.0))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(key)
                                .size(11.5)
                                .color(accent_cyan())
                                .monospace()
                                .strong(),
                        );
                    });
            },
        );
        ui.label(RichText::new(desc.into()).size(12.0).color(text_main()));
    });
    ui.add_space(2.0);
}
