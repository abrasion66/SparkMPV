use std::sync::atomic::{AtomicBool, Ordering};
static MENU_BLOCKS_CLICKS: AtomicBool = AtomicBool::new(false);
pub fn is_menu_blocking_clicks() -> bool {
    MENU_BLOCKS_CLICKS.load(Ordering::Relaxed)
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

pub enum MenuAction {
    Quit,
}

pub struct MenuBar {
    is_menu_open: bool,
    phase: f32,
    scroll_x: f32,
    show_about: bool,
    library: crate::library::LibraryWindow,
}

impl MenuBar {
    pub fn new() -> Self {
        Self {
            is_menu_open: false,
            phase: 0.0,
            scroll_x: 0.0,
            show_about: false,
            library: crate::library::LibraryWindow::new(),
        }
    }

    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        lang: &mut LangManager,
        config: &mut AppConfig,
        active_title: Option<&str>,
    ) -> Option<MenuAction> {
        let mut action = None;

        // Detect top hover or open dropdown
        let pointer_near_top =
            ui.input(|i| i.pointer.hover_pos().map(|p| p.y <= 68.0).unwrap_or(false));
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        let was_open = self.is_menu_open || popup_open || self.show_about || self.library.open;
        self.is_menu_open = pointer_near_top || popup_open;
        MENU_BLOCKS_CLICKS.store(
            was_open || self.is_menu_open || self.show_about,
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

                        egui::MenuBar::new().ui(ui, |ui| {
                    if ui.button("📚 Library").clicked() { self.library.open = true; }
                            // --- UI CONFIG ---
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
                                            if ui
                                                .selectable_label(config.theme == t_name, &t_name)
                                                .clicked()
                                            {
                                                crate::set_active_theme(&t_name);
                                                crate::setup_theme(ui.ctx());
                                                config.set_theme(t_name);
                                                ui.close();
                                            }
                                        }
                                    },
                                );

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
                                            RichText::new(format!(
                                                "🚪 {}",
                                                lang.entry("Quit (q)").label
                                            ))
                                            .color(accent_red()),
                                        )
                                        .clicked()
                                    {
                                        action = Some(MenuAction::Quit);
                                    }
                                },
                            );
                        });
                    });
                }
            });

        self.library.ui(ui);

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
        action
    }
}
