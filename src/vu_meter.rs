use crate::{
    accent_cyan, accent_green, accent_orange, accent_purple, accent_red, bg_card, bg_dark,
    text_main,
};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, RichText, Stroke, Vec2};
use libmpv2::Mpv;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

struct AudioCapture {
    samples: Vec<f32>,
    bands: [f32; NUM_BARS],
    pitch_hz: f32,
}

fn spawn_audio_thread() -> Arc<Mutex<AudioCapture>> {
    let state = Arc::new(Mutex::new(AudioCapture {
        samples: vec![0.0; 256],
        bands: [0.0; NUM_BARS],
        pitch_hz: 0.0,
    }));
    let st = Arc::clone(&state);
    std::thread::spawn(move || {
        let Ok(mut child) = Command::new("parec")
            .args([
                "--device=@DEFAULT_MONITOR@",
                "--format=s16le",
                "--rate=16000",
                "--channels=1",
                "--latency-msec=30",
            ])
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            return;
        };
        let Some(mut out) = child.stdout.take() else {
            return;
        };
        let mut buf = [0u8; 512];
        let mut ring = vec![0.0_f32; 256];
        while out.read_exact(&mut buf).is_ok() {
            for chunk in buf.as_chunks::<2>().0 {
                let s = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
                ring.remove(0);
                ring.push(s);
            }
            let rms = (ring.iter().map(|x| x * x).sum::<f32>() / 256.0).sqrt();
            let mut bands = [0.0_f32; NUM_BARS];
            if rms > 0.003 {
                for b in 0..NUM_BARS {
                    let freq = 55.0 * (135.0_f32).powf(b as f32 / (NUM_BARS as f32 - 1.0));
                    let w = 2.0 * std::f32::consts::PI * freq / 16000.0;
                    let (mut re, mut im) = (0.0_f32, 0.0_f32);
                    for (n, &x) in ring.iter().enumerate() {
                        let win = 0.5 - 0.5 * (2.0 * std::f32::consts::PI * n as f32 / 255.0).cos();
                        let a = w * n as f32;
                        re += x * win * a.cos();
                        im -= x * win * a.sin();
                    }
                    let mag = ((re * re + im * im).sqrt() / 16.0) * (1.0 + b as f32 * 0.08);
                    bands[b] = mag.clamp(0.0, 1.0);
                }
            }
            let mut best_lag = 0usize;
            let mut best_corr = 0.0_f32;
            if rms > 0.012 {
                for lag in 18..200 {
                    let mut c = 0.0_f32;
                    for i in 0..(256 - lag) {
                        c += ring[i] * ring[i + lag];
                    }
                    if c > best_corr {
                        best_corr = c;
                        best_lag = lag;
                    }
                }
            }
            let pitch = if best_lag > 0 {
                16000.0 / best_lag as f32
            } else {
                0.0
            };
            if let Ok(mut g) = st.lock() {
                g.samples.copy_from_slice(&ring);
                g.bands = bands;
                g.pitch_hz = pitch;
            }
        }
    });
    state
}

const NUM_BARS: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum VuMeterMode {
    Spectrum,
    Onde,
    Flip3D,
}

impl VuMeterMode {
    pub fn label(self) -> &'static str {
        match self {
            VuMeterMode::Spectrum => "Spectrum",
            VuMeterMode::Onde => "Onde",
            VuMeterMode::Flip3D => "Flip 3D",
        }
    }
    pub fn all() -> [VuMeterMode; 3] {
        [
            VuMeterMode::Spectrum,
            VuMeterMode::Onde,
            VuMeterMode::Flip3D,
        ]
    }
}

pub struct VuMeter {
    pub mode: VuMeterMode,
    bars: [f32; NUM_BARS],
    peaks: [f32; NUM_BARS],
    hold: [f32; NUM_BARS],
    phase: f32,
    row_timer: f32,
    row_idx: u8,
    scroll_x: f32,
    title: String,
    audio: Arc<Mutex<AudioCapture>>,
}

impl VuMeter {
    pub fn new() -> Self {
        Self {
            mode: VuMeterMode::Spectrum,
            bars: [0.0; NUM_BARS],
            peaks: [0.0; NUM_BARS],
            hold: [0.0; NUM_BARS],
            phase: 0.0,
            row_timer: 0.0,
            row_idx: 0,
            scroll_x: 0.0,
            title: String::new(),
            audio: spawn_audio_thread(),
        }
    }

    fn update(&mut self, _mpv: &Mpv, active: bool, dt: f32) {
        self.phase += dt * 6.0;
        let (real_bands, _pitch) = if active {
            if let Ok(g) = self.audio.lock() {
                (g.bands, g.pitch_hz)
            } else {
                ([0.0; NUM_BARS], 0.0)
            }
        } else {
            ([0.0; NUM_BARS], 0.0)
        };
        for b in 0..NUM_BARS {
            let t = real_bands[b];
            if t > self.bars[b] {
                self.bars[b] += (t - self.bars[b]) * (dt * 28.0).min(1.0);
            } else {
                self.bars[b] = (self.bars[b] - dt * 3.2).max(t);
            }
            if self.bars[b] >= self.peaks[b] {
                self.peaks[b] = self.bars[b];
                self.hold[b] = 0.30;
            } else if self.hold[b] > 0.0 {
                self.hold[b] -= dt;
            } else {
                self.peaks[b] = (self.peaks[b] - dt * 1.1).max(self.bars[b]);
            }
        }
        if self.mode == VuMeterMode::Flip3D {
            let t = _mpv
                .get_property::<String>("media-title")
                .or_else(|_| _mpv.get_property::<String>("filename"))
                .unwrap_or_else(|_| "SPARK-MPV AMIGA DEMO".into());
            if !t.is_empty() {
                self.title = t.to_uppercase();
            }
            self.scroll_x += dt * 32.0;
        }
    }

    fn note_name(freq: f32) -> String {
        let names = [
            "C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-",
        ];
        let midi = (69.0 + 12.0 * (freq.max(30.0) / 440.0).log2()).round() as i32;
        let m = midi.clamp(24, 107);
        format!("{}{}", names[m.rem_euclid(12) as usize], (m / 12) - 1)
    }

    fn draw_spectrum(&self, p: &egui::Painter, rect: Rect) {
        let gap = 3.0;
        let bar_w = ((rect.width() - gap * (NUM_BARS as f32 - 1.0)) / NUM_BARS as f32).max(2.0);
        let seg_h = 3.0;
        for i in 0..NUM_BARS {
            let x = rect.left() + i as f32 * (bar_w + gap);
            let active_h = rect.height() * self.bars[i];
            p.rect_filled(
                Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(bar_w, rect.height())),
                CornerRadius::same(2),
                bg_dark().linear_multiply(0.75),
            );
            let mut y = rect.bottom();
            while y - seg_h >= rect.top() {
                let h_from_bot = rect.bottom() - y;
                if h_from_bot < active_h {
                    let r = (h_from_bot / rect.height()).clamp(0.0, 1.0);
                    let col = if r > 0.82 {
                        accent_red()
                    } else if r > 0.62 {
                        accent_orange()
                    } else if r > 0.35 {
                        accent_green()
                    } else {
                        accent_cyan()
                    };
                    p.rect_filled(
                        Rect::from_min_size(Pos2::new(x, y - seg_h), Vec2::new(bar_w, seg_h)),
                        CornerRadius::same(1),
                        col,
                    );
                }
                y -= seg_h + 1.5;
            }
            if self.peaks[i] > 0.02 {
                let py = (rect.bottom() - rect.height() * self.peaks[i])
                    .clamp(rect.top(), rect.bottom() - 2.0);
                p.rect_filled(
                    Rect::from_min_size(Pos2::new(x, py), Vec2::new(bar_w, 2.0)),
                    CornerRadius::same(1),
                    if self.peaks[i] > 0.82 {
                        accent_red()
                    } else {
                        text_main()
                    },
                );
            }
        }
    }

    fn draw_onde(&self, p: &egui::Painter, rect: Rect) {
        p.rect_filled(rect, CornerRadius::same(4), bg_dark().linear_multiply(0.85));
        let mid_y = rect.center().y;
        p.line_segment(
            [
                Pos2::new(rect.left(), mid_y),
                Pos2::new(rect.right(), mid_y),
            ],
            Stroke::new(1.0, Color32::from_rgb(42, 48, 70)),
        );
        let samples = self
            .audio
            .lock()
            .map(|g| g.samples.clone())
            .unwrap_or_default();
        if samples.len() < 2 {
            return;
        }
        let mut pts = Vec::with_capacity(samples.len());
        let half_h = rect.height() * 0.46;
        for (idx, &smp) in samples.iter().enumerate() {
            let t = idx as f32 / (samples.len() as f32 - 1.0);
            let x = rect.left() + t * rect.width();
            let y = (mid_y - smp * half_h * 4.8).clamp(rect.top() + 2.0, rect.bottom() - 2.0);
            if y.is_finite() {
                pts.push(Pos2::new(x, y));
            }
        }
        if pts.len() >= 2 {
            p.add(egui::Shape::line(pts, Stroke::new(2.0, accent_cyan())));
        }
    }

    fn draw_flip_3d(&self, p: &egui::Painter, rect: Rect) {
        p.rect_filled(rect, CornerRadius::same(4), bg_dark().linear_multiply(0.88));
        let mid_y = rect.center().y;
        p.line_segment(
            [
                Pos2::new(rect.left() + 8.0, mid_y),
                Pos2::new(rect.right() - 8.0, mid_y),
            ],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(100, 120, 160, 45)),
        );

        let raw = if self.title.is_empty() {
            "SPARK-MPV"
        } else {
            self.title.trim()
        };
        let chars: Vec<char> = raw.chars().collect();
        if chars.is_empty() {
            return;
        }

        let cell_w = 18.0_f32;
        let total_w = chars.len() as f32 * cell_w;
        let start_x = if total_w <= rect.width() - 16.0 {
            rect.center().x - total_w * 0.5
        } else {
            let wrap = total_w + 48.0;
            rect.left() + 8.0 - (self.scroll_x % wrap)
        };

        let energy = (self.bars.iter().sum::<f32>() / NUM_BARS as f32).clamp(0.0, 1.0);
        let base_h = (rect.height() * 0.56).clamp(16.0, 34.0);

        for (idx, &ch) in chars.iter().enumerate() {
            let mut x = start_x + idx as f32 * cell_w + cell_w * 0.5;
            if total_w > rect.width() - 16.0 && x < rect.left() - cell_w {
                x += total_w + 48.0;
            }
            if x < rect.left() + 6.0 || x > rect.right() - 6.0 || ch == ' ' {
                continue;
            }

            let band = ((idx * NUM_BARS) / chars.len().max(1)).min(NUM_BARS - 1);
            let lvl = self.bars[band];
            let angle = self.phase * (1.2 + energy * 2.2) - idx as f32 * 0.38 + lvl * 2.4;
            let cos_a = angle.cos();
            let scale_y = cos_a.abs().max(0.08);
            let front = cos_a >= 0.0;

            let col = if scale_y < 0.22 {
                Color32::WHITE
            } else if front {
                if lvl > 0.45 {
                    accent_cyan()
                } else {
                    text_main()
                }
            } else {
                if lvl > 0.45 {
                    accent_orange()
                } else {
                    accent_purple()
                }
            };

            let card_h = base_h * scale_y;
            let card = Rect::from_center_size(Pos2::new(x, mid_y), Vec2::new(cell_w - 3.0, card_h));
            p.rect_filled(
                card,
                CornerRadius::same(2),
                bg_card().linear_multiply(if front { 1.15 } else { 0.85 }),
            );
            p.rect_stroke(
                card,
                CornerRadius::same(2),
                Stroke::new(1.0, col.linear_multiply(0.45)),
                egui::StrokeKind::Inside,
            );

            // Rendu de la lettre comprimée verticalement via glyphe texte + barre d'axe
            if scale_y > 0.25 {
                let font_sz = (base_h * 0.78 * scale_y.sqrt()).clamp(6.0, 26.0);
                p.text(
                    Pos2::new(x, mid_y),
                    egui::Align2::CENTER_CENTER,
                    ch.to_string(),
                    egui::FontId::proportional(font_sz),
                    col,
                );
            } else {
                p.line_segment(
                    [
                        Pos2::new(x - cell_w * 0.38, mid_y),
                        Pos2::new(x + cell_w * 0.38, mid_y),
                    ],
                    Stroke::new(2.5, Color32::WHITE),
                );
            }
        }
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, mpv: &Mpv, is_playing: bool, is_paused: bool) {
        let active = is_playing && !is_paused;
        let dt = ui.ctx().input(|i| i.stable_dt).clamp(0.001, 0.1);
        self.update(mpv, active, dt);
        if active {
            ui.ctx().request_repaint();
        }

        egui::Frame::new()
            .fill(bg_card())
            .corner_radius(CornerRadius::same(6))
            .stroke(Stroke::new(1.0, accent_cyan().linear_multiply(0.30)))
            .inner_margin(Vec2::new(8.0, 6.0))
            .show(ui, |ui| {
                ui.set_min_size(ui.available_size());
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("VU-METER")
                            .size(10.5)
                            .strong()
                            .color(accent_cyan())
                            .monospace(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        egui::ComboBox::from_id_salt("vu_meter_mode")
                            .selected_text(
                                RichText::new(self.mode.label())
                                    .size(10.5)
                                    .strong()
                                    .color(accent_purple()),
                            )
                            .width(125.0)
                            .show_ui(ui, |ui| {
                                for m in VuMeterMode::all() {
                                    ui.selectable_value(&mut self.mode, m, m.label())
                                        .on_hover_cursor(CursorIcon::PointingHand);
                                }
                            });
                    });
                });
                ui.add_space(4.0);
                let avail = ui.available_size();
                let (rect, _) = ui.allocate_exact_size(
                    Vec2::new(avail.x.max(20.0), avail.y.max(16.0)),
                    egui::Sense::hover(),
                );
                match self.mode {
                    VuMeterMode::Spectrum => self.draw_spectrum(ui.painter(), rect),
                    VuMeterMode::Onde => self.draw_onde(ui.painter(), rect),
                    VuMeterMode::Flip3D => self.draw_flip_3d(ui.painter(), rect),
                }
            });
    }
}
