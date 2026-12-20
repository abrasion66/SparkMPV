#![allow(dead_code)]
use crate::{
    accent_cyan, accent_green, accent_orange, accent_purple, accent_red, bg_card, bg_dark,
    text_main,
};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, RichText, Stroke, Vec2};
use libmpv2::Mpv;
use std::io::Read;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

struct AudioCapture {
    samples: Vec<f32>,
    bands: [f32; NUM_BARS],
    pitch_hz: f32,
}

static SHARED_AUDIO: std::sync::OnceLock<(Arc<Mutex<AudioCapture>>, Arc<AtomicBool>)> =
    std::sync::OnceLock::new();

fn shared_audio() -> &'static (Arc<Mutex<AudioCapture>>, Arc<AtomicBool>) {
    SHARED_AUDIO.get_or_init(|| {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let audio = spawn_audio_thread(Arc::clone(&stop_flag));
        (audio, stop_flag)
    })
}

pub fn latest_audio_snapshot() -> Option<([f32; 256], f32, f32)> {
    let (audio, _) = shared_audio();
    let mut samples = [0.0_f32; 256];
    let g = audio.lock().ok()?;
    let n = g.samples.len().min(256);
    samples[..n].copy_from_slice(&g.samples[..n]);
    let bass = (g.bands[0] + g.bands[1] + g.bands[2] + g.bands[3]) * 0.25;
    Some((samples, g.pitch_hz, bass))
}

pub fn stop_shared_audio() {
    if let Some((_, stop_flag)) = SHARED_AUDIO.get() {
        stop_flag.store(true, Ordering::Relaxed);
    }
}

fn spawn_audio_thread(stop: Arc<AtomicBool>) -> Arc<Mutex<AudioCapture>> {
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
            let _ = child.kill();
            let _ = child.wait();
            return;
        };
        let mut buf = [0u8; 512];
        let mut ring = vec![0.0_f32; 256];
        while !stop.load(Ordering::Relaxed) && out.read_exact(&mut buf).is_ok() {
            for (dst, chunk) in ring.iter_mut().zip(buf.as_chunks::<2>().0) {
                *dst = i16::from_le_bytes([chunk[0], chunk[1]]) as f32 / 32768.0;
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
            if rms > 0.008 {
                let mut e0 = 0.0_f32;
                for &x in &ring { e0 += x * x; }
                for lag in 20..220 {
                    let mut c = 0.0_f32;
                    for i in 0..(256 - lag) {
                        c += ring[i] * ring[i + lag];
                    }
                    if c > best_corr {
                        best_corr = c;
                        best_lag = lag;
                    }
                }
                // Exige une vraie périodicité tonale (évite les sauts sur le bruit/voix)
                if e0 <= 0.0 || (best_corr / e0) < 0.22 {
                    best_lag = 0;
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
        let _ = child.kill();
        let _ = child.wait();
    });
    state
}

const NUM_BARS: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum VuMeterMode {
    Spectrum,
    Onde,
    Tuner,
}

impl VuMeterMode {
    pub fn label(self) -> &'static str {
        match self {
            VuMeterMode::Spectrum => "Spectrum",
            VuMeterMode::Onde => "Waveform",
            VuMeterMode::Tuner => "Tuner",
        }
    }
    pub fn all() -> [VuMeterMode; 3] {
        [VuMeterMode::Spectrum, VuMeterMode::Onde, VuMeterMode::Tuner]
    }
}

pub struct VuMeter {
    pub mode: VuMeterMode,
    bars: [f32; NUM_BARS],
    peaks: [f32; NUM_BARS],
    hold: [f32; NUM_BARS],
    pitch_hz: f32,
    audio: Arc<Mutex<AudioCapture>>,
    stop_flag: Arc<AtomicBool>,
}

impl Drop for VuMeter {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
    }
}

impl VuMeter {
    pub fn new() -> Self {
        let (audio, stop_flag) = shared_audio();
        let audio = Arc::clone(audio);
        let stop_flag = Arc::clone(stop_flag);
        Self {
            mode: VuMeterMode::Spectrum,
            bars: [0.0; NUM_BARS],
            peaks: [0.0; NUM_BARS],
            hold: [0.0; NUM_BARS],
            pitch_hz: 0.0,
            audio,
            stop_flag,
        }
    }

    fn update(&mut self, active: bool, dt: f32) {
        let (real_bands, pitch) = if active {
            self.audio
                .lock()
                .map(|g| (g.bands, g.pitch_hz))
                .unwrap_or(([0.0; NUM_BARS], 0.0))
        } else {
            ([0.0; NUM_BARS], 0.0)
        };
        if pitch > 32.0 && pitch < 1500.0 {
            if self.pitch_hz == 0.0 || (pitch - self.pitch_hz).abs() > self.pitch_hz * 0.18 {
                self.pitch_hz = pitch;
            } else {
                self.pitch_hz += (pitch - self.pitch_hz) * (dt * 6.0).min(1.0);
            }
        } else if !active {
            self.pitch_hz = 0.0;
        }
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
                    if self.peaks[i] > 0.82 { accent_red() } else { text_main() },
                );
            }
        }
    }

    fn draw_onde(&self, p: &egui::Painter, rect: Rect) {
        p.rect_filled(rect, CornerRadius::same(4), bg_dark().linear_multiply(0.85));
        let mid_y = rect.center().y;
        p.line_segment(
            [Pos2::new(rect.left(), mid_y), Pos2::new(rect.right(), mid_y)],
            Stroke::new(1.0, Color32::from_rgb(42, 48, 70)),
        );
        let samples = self.audio.lock().map(|g| g.samples.clone()).unwrap_or_default();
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

    fn draw_tuner(&self, p: &egui::Painter, rect: Rect) {
        p.rect_filled(rect, CornerRadius::same(4), bg_dark().linear_multiply(0.88));
        let c = rect.center();
        if self.pitch_hz < 32.0 || self.pitch_hz > 2000.0 {
            p.text(c, egui::Align2::CENTER_CENTER, "-- Hz  •  WAITING FOR SIGNAL --", egui::FontId::monospace(11.0), Color32::from_rgb(110, 120, 150));
            return;
        }
        let names = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
        let exact_midi = 69.0 + 12.0 * (self.pitch_hz / 440.0).log2();
        let midi = exact_midi.round() as i32;
        let cents = (exact_midi - midi as f32) * 100.0;
        let note = format!("{}{}", names[midi.rem_euclid(12) as usize], (midi / 12) - 1);

        p.text(Pos2::new(rect.left() + 14.0, c.y), egui::Align2::LEFT_CENTER, &note, egui::FontId::monospace(22.0), accent_green());
        p.text(Pos2::new(rect.right() - 14.0, c.y), egui::Align2::RIGHT_CENTER, format!("{:.1} Hz", self.pitch_hz), egui::FontId::monospace(13.0), accent_cyan());

        let bar = Rect::from_center_size(c, Vec2::new((rect.width() * 0.42).max(40.0), 8.0));
        p.rect_filled(bar, CornerRadius::same(4), bg_card());
        p.line_segment([Pos2::new(c.x, bar.top() - 4.0), Pos2::new(c.x, bar.bottom() + 4.0)], Stroke::new(1.5, text_main()));
        let offset = (cents / 50.0).clamp(-1.0, 1.0) * (bar.width() * 0.46);
        let ind_col = if cents.abs() < 8.0 { accent_green() } else { accent_orange() };
        p.circle_filled(Pos2::new(c.x + offset, c.y), 5.0, ind_col);
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, _mpv: &Mpv, is_playing: bool, is_paused: bool) {
        let active = is_playing && !is_paused;
        let dt = ui.ctx().input(|i| i.stable_dt).clamp(0.001, 0.1);
        self.update(active, dt);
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
                    VuMeterMode::Tuner => self.draw_tuner(ui.painter(), rect),
                }
            });
    }
}
