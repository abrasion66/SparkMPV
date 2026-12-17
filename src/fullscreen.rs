use eframe::egui::{self, Key, Rect};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// Grille normale à 4 fenêtres
    Normal,
    /// 1er appui sur F : vidéo élargie sur toute la fenêtre
    WindowExpanded,
    /// 2e appui sur F : plein écran sans bordure
    Fullscreen,
}

pub struct FullscreenState {
    pub mode: ViewMode,
    pub video_rect: Option<Rect>,
}

impl FullscreenState {
    pub fn new() -> Self {
        Self {
            mode: ViewMode::Normal,
            video_rect: None,
        }
    }

    pub fn is_video_only(&self) -> bool {
        matches!(self.mode, ViewMode::WindowExpanded | ViewMode::Fullscreen)
    }

    pub fn set_video_rect(&mut self, rect: Rect) {
        self.video_rect = Some(rect);
    }

    pub fn set_mode(&mut self, ctx: &egui::Context, next: ViewMode) {
        if self.mode == next {
            return;
        }
        let was_fs = self.mode == ViewMode::Fullscreen;
        let is_fs = next == ViewMode::Fullscreen;
        self.mode = next;

        if was_fs != is_fs {
            ctx.send_viewport_cmd(egui::ViewportCommand::Fullscreen(is_fs));
        }
    }

    /// Cycle à 3 étapes avec F ou f (sans modificateur Shift/Ctrl/Alt) :
    /// Normal -> WindowExpanded -> Fullscreen -> Normal
    /// Échap revient directement en mode Normal.
    pub fn handle_keyboard(&mut self, ui: &mut egui::Ui) -> bool {
        let mut next_mode = None;

        ui.input(|i| {
            if self.is_video_only() && i.key_pressed(Key::Escape) {
                next_mode = Some(ViewMode::Normal);
                return;
            }

            let plain_f = i.key_pressed(Key::F)
                && !i.modifiers.shift
                && !i.modifiers.ctrl
                && !i.modifiers.alt
                && !i.modifiers.command;

            if plain_f {
                let next = match self.mode {
                    ViewMode::Normal => ViewMode::WindowExpanded,
                    ViewMode::WindowExpanded => ViewMode::Fullscreen,
                    ViewMode::Fullscreen => ViewMode::Normal,
                };
                next_mode = Some(next);
            }
        });

        if let Some(next) = next_mode {
            self.set_mode(ui.ctx(), next);
            return true;
        }
        false
    }
}
