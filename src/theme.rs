use eframe::egui::{self, Color32, CornerRadius, RichText, Stroke, Theme, Vec2};

pub const BG_DARK: Color32 = Color32::from_rgb(13, 14, 21);
pub const BG_PANEL: Color32 = Color32::from_rgb(20, 22, 33);
pub const BG_CARD: Color32 = Color32::from_rgb(29, 32, 47);
pub const BORDER_INACTIVE: Color32 = Color32::from_rgb(48, 52, 74);

pub const ACCENT_PURPLE: Color32 = Color32::from_rgb(187, 154, 247);
pub const ACCENT_CYAN: Color32 = Color32::from_rgb(125, 207, 255);
pub const ACCENT_GREEN: Color32 = Color32::from_rgb(158, 206, 106);
pub const ACCENT_ORANGE: Color32 = Color32::from_rgb(255, 158, 100);
pub const ACCENT_RED: Color32 = Color32::from_rgb(247, 118, 142);

pub const TEXT_MAIN: Color32 = Color32::from_rgb(205, 214, 244);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(127, 132, 156);

pub fn setup_theme(ctx: &egui::Context) {
    ctx.set_theme(Theme::Dark);
    ctx.style_mut_of(Theme::Dark, |style| {
        style.visuals.dark_mode = true;
        style.visuals.window_fill = BG_PANEL;
        style.visuals.panel_fill = BG_DARK;
        style.visuals.faint_bg_color = BG_CARD;
        style.visuals.extreme_bg_color = Color32::from_rgb(9, 10, 15);
        style.visuals.override_text_color = Some(TEXT_MAIN);
        style.visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER_INACTIVE);
        style.visuals.widgets.inactive.bg_fill = BG_CARD;
        style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(40, 44, 64);
        style.visuals.widgets.active.bg_fill = Color32::from_rgb(52, 57, 82);
        style.interaction.selectable_labels = false;
    });
}

pub fn render_panel_frame(
    title: &str,
    accent: Color32,
    is_selected: bool,
    ui: &mut egui::Ui,
    add_contents: impl FnOnce(&mut egui::Ui),
) -> bool {
    let border_color = if is_selected { accent } else { BORDER_INACTIVE };
    let border_width = if is_selected { 1.5 } else { 1.0 };
    let fill_color = ui.style().visuals.window_fill;

    let frame_resp = egui::Frame::new()
        .fill(fill_color)
        .stroke(Stroke::new(border_width, border_color))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(Vec2::new(10.0, 8.0))
        .show(ui, |ui| {
            ui.set_min_size(ui.available_size());
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(title)
                        .size(12.5)
                        .strong()
                        .color(if is_selected { accent } else { TEXT_MAIN }),
                );
            });
            ui.add_space(4.0);
            add_contents(ui);
        });

    let rect = frame_resp.response.rect;
    ui.input(|i| i.pointer.primary_clicked() && i.pointer.interact_pos().map_or(false, |p| rect.contains(p)))
}
