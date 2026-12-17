use crate::player::PlayerPane;
use crate::{accent_purple, bg_card, bg_dark, bg_panel, text_main};
use eframe::egui::{self, Color32, CornerRadius, Key, Rect, Stroke};

pub struct FullscreenOverlay {
    pub active: bool,
    last_applied: Option<bool>,
}

impl FullscreenOverlay {
    pub fn new() -> Self {
        Self {
            active: false,
            last_applied: None,
        }
    }

    pub fn set_active(&mut self, ctx: &egui::Context, active: bool) {
        if self.active == active {
            return;
        }
        self.active = active;
        ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(active));
    }

    /// Détecte Ctrl+F (sans Shift/Alt) partout dans l'application
    pub fn handle_keyboard(&mut self, ui: &mut egui::Ui) -> bool {
        let mut toggle = false;
        ui.input_mut(|i| {
            if i.consume_key(egui::Modifiers::CTRL, Key::F)
                || i.consume_key(egui::Modifiers::COMMAND, Key::F)
            {
                toggle = true;
            }
        });

        if toggle {
            let next = !self.active;
            self.set_active(ui.ctx(), next);
            return true;
        }
        false
    }

    /// Applique des couleurs de fond semi-transparentes uniquement sur les 4 panneaux et cartes,
    /// tout en gardant le texte et les bordures à 100 % d'opacité.
    pub fn sync_visuals(&mut self, ctx: &egui::Context) {
        if self.last_applied == Some(self.active) {
            return;
        }

        let mut visuals = egui::Visuals::dark();

        if self.active {
            visuals.panel_fill = Color32::TRANSPARENT;
            visuals.window_fill = Color32::from_rgba_unmultiplied(28, 31, 44, 150);
            visuals.widgets.noninteractive.bg_fill =
                Color32::from_rgba_unmultiplied(28, 31, 44, 150);
            visuals.widgets.inactive.bg_fill = Color32::from_rgba_unmultiplied(38, 42, 58, 175);
            visuals.widgets.hovered.bg_fill = Color32::from_rgba_unmultiplied(52, 57, 78, 205);
        } else {
            visuals.panel_fill = bg_dark();
            visuals.window_fill = bg_panel();
            visuals.widgets.noninteractive.bg_fill = bg_panel();
            visuals.widgets.inactive.bg_fill = bg_card();
            visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 57, 78);
        }

        visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, text_main());
        visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
        visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
        visuals.widgets.active.bg_fill = accent_purple();
        visuals.widgets.active.corner_radius = CornerRadius::same(6);

        ctx.set_visuals(visuals);
        self.last_applied = Some(self.active);
    }

    /// Dessine la vidéo sur le painter courant AVANT les 4 panneaux (pour qu'elle reste DERRIÈRE l'UI)
    pub fn paint_background_video(
        &self,
        painter: &egui::Painter,
        ctx: &egui::Context,
        player: &mut PlayerPane,
        central_rect: Rect,
        is_playing: bool,
    ) {
        if !self.active {
            return;
        }

        if is_playing && !player.is_paused {
            player.paint_video_in_rect(painter, central_rect);
        } else {
            player.paint_mire(ctx, painter, central_rect);
        }
    }
}
