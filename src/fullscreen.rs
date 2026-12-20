use eframe::egui::{self, Key};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ViewMode {
    /// Normal layout (2×2 SparkGrid or Classic windowed)
    Normal,
    /// Borderless fullscreen with unified Classic controls & hover menu
    Fullscreen,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FullscreenKeyAction {
    CycleNext,
    ExitFullscreen,
}

pub struct FullscreenState {
    pub mode: ViewMode,
}

impl FullscreenState {
    pub fn new() -> Self {
        Self {
            mode: ViewMode::Normal,
        }
    }

    pub fn is_fullscreen(&self) -> bool {
        self.mode == ViewMode::Fullscreen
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

    /// Reads `F` (cycle 2×2 → Windowed → Fullscreen → 2×2) and `Esc` (exit Fullscreen).
    pub fn handle_keyboard(&mut self, ui: &mut egui::Ui) -> Option<FullscreenKeyAction> {
        let mut action = None;

        ui.input_mut(|i| {
            if self.is_fullscreen() && i.consume_key(egui::Modifiers::NONE, Key::Escape) {
                action = Some(FullscreenKeyAction::ExitFullscreen);
                return;
            }
            if i.consume_key(egui::Modifiers::NONE, Key::F) {
                action = Some(FullscreenKeyAction::CycleNext);
            }
        });

        action
    }
}
