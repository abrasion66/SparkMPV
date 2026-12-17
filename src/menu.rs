use crate::config::AppConfig;
use crate::lang::LangManager;
use crate::{ACCENT_CYAN, ACCENT_ORANGE, ACCENT_PURPLE, ACCENT_RED, BG_CARD, BG_PANEL, BORDER_INACTIVE, TEXT_MAIN, TEXT_MUTED};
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
}

impl MenuBar {
    pub fn new() -> Self {
        Self {
            is_menu_open: false,
            phase: 0.0,
            scroll_x: 0.0,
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

        // Détection du survol en haut de l'écran (ou menu déroulant ouvert)
        let pointer_near_top = ui.input(|i| {
            i.pointer
                .hover_pos()
                .map(|p| p.y <= 68.0)
                .unwrap_or(false)
        });
        let popup_open = egui::Popup::is_any_open(ui.ctx());
        self.is_menu_open = pointer_near_top || popup_open;

        egui::Panel::top("top_menu_header")
            .exact_size(64.0)
            .frame(
                egui::Frame::new()
                    .fill(BG_PANEL)
                    .stroke(Stroke::new(1.0_f32, BORDER_INACTIVE))
                    .inner_margin(Vec2::new(10.0, 6.0)),
            )
            .show(ui, |ui| {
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
ACCENT_CYAN
} else {
ACCENT_PURPLE
};

let card_h = base_h * scale_y;
let card = Rect::from_center_size(Pos2::new(x, mid_y), Vec2::new(cell_w - 3.0, card_h));
painter.rect_filled(card, CornerRadius::same(3), BG_CARD.linear_multiply(if front { 1.15 } else { 0.85 }));
painter.rect_stroke(card, CornerRadius::same(3), Stroke::new(1.0, col.linear_multiply(0.5)), egui::StrokeKind::Inside);

if scale_y > 0.24 {
let font_sz = (base_h * 0.78 * scale_y.sqrt()).clamp(8.0, 32.0);
painter.text(Pos2::new(x, mid_y), egui::Align2::CENTER_CENTER, ch.to_string(), egui::FontId::proportional(font_sz), if front { TEXT_MAIN } else { ACCENT_ORANGE });
} else {
painter.line_segment([Pos2::new(x - cell_w * 0.4, mid_y), Pos2::new(x + cell_w * 0.4, mid_y)], Stroke::new(2.5, Color32::WHITE));
}
}
} else {
// Affichage par défaut : bannière ASCII centrée
                        let rect = ui.available_rect_before_wrap();
                        let font_sz = (rect.height() * 0.30).clamp(13.5, 16.5);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new(SPARK_BANNER)
                                    .size(font_sz)
                                    .color(ACCENT_PURPLE)
                                    .monospace()
                                    .strong(),
                            );
                        });
                    }
                } else {
                    // Affichage au survol de la souris en haut : barre de menus complète
                    ui.vertical(|ui| {
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new("⚡ SPARK-MPV")
                                    .size(12.0)
                                    .color(ACCENT_PURPLE)
                                    .strong()
                                    .monospace(),
                            );
                                                    });

                        ui.separator();

                        egui::MenuBar::new().ui(ui, |ui| {
                            // --- FILE ---
                            ui.menu_button(lang.t("File (f)"), |ui| {
                                ui.add_enabled(false, egui::Button::new("Open File... (Ctrl+O)"));
                                ui.add_enabled(false, egui::Button::new("Open Folder..."));
                                ui.separator();
                                if ui
                                    .button(
                                        RichText::new(format!("🚪 {}", lang.t("Quit (q)")))
                                            .color(ACCENT_RED),
                                    )
                                    .clicked()
                                {
                                    action = Some(MenuAction::Quit);
                                    ui.close();
                                }
                            });

                            // --- UI CONFIG (Language actif, reste informatif) ---
                            ui.menu_button(lang.t("UI Config (u)"), |ui| {
                                ui.menu_button(format!("🌐 {}", lang.t("Language (l)")), |ui| {
                                    let current = lang.current_lang.clone();
                                    let langs = lang.available_langs.clone();
                                    for l in langs {
                                        if ui.selectable_label(current == l, &l).clicked() {
                                            lang.load_language(&l);
                                            config.set_language(&lang.current_lang);
                                            ui.close();
                                        }
                                    }
                                });

                                ui.separator();
                                ui.menu_button(format!("🎨 {}", lang.t("Theme (t)")), |ui| {
                                    ui.add_enabled(false, egui::Button::new("● Tokyo Night (Active)"));
                                    ui.add_enabled(false, egui::Button::new("Catppuccin Mocha"));
                                    ui.add_enabled(false, egui::Button::new("Gruvbox Dark"));
                                });

                                ui.menu_button(format!("📐 {}", lang.t("Layout (y)")), |ui| {
                                    ui.add_enabled(false, egui::Button::new("● 4 Equal Panes"));
                                    ui.add_enabled(false, egui::Button::new("Theater Mode"));
                                });

                                ui.add_enabled(
                                    false,
                                    egui::Button::new(format!("🔤 {}", lang.t("Font Size (s)"))),
                                );
                            });

                            // --- VIDEO (Informatif) ---
                            ui.menu_button(lang.t("Video (v)"), |ui| {
                                ui.add_enabled(false, egui::Button::new("Hardware Decoding: auto-safe"));
                                ui.add_enabled(false, egui::Button::new("Aspect Ratio: Auto"));
                                ui.add_enabled(false, egui::Button::new("Deinterlace: Off"));
                            });

                            // --- AUDIO (Informatif) ---
                            ui.menu_button(lang.t("Audio (a)"), |ui| {
                                ui.add_enabled(false, egui::Button::new("Output Device: Default"));
                                ui.add_enabled(false, egui::Button::new("Audio Delay: 0 ms"));
                            });

                            // --- HELP (Informatif) ---
                            ui.menu_button(lang.t("Help (h)"), |ui| {
                                ui.add_enabled(
                                    false,
                                    egui::Button::new(
                                        RichText::new(lang.t("About")).color(TEXT_MUTED),
                                    ),
                                );
                            });
                        });
                    });
                }
            });

        action
    }
}
