use eframe::egui;
use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
use std::collections::HashMap;
use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;
use zbus::blocking::connection;
use zbus::interface;
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

const OBJECT_PATH: &str = "/org/mpris/MediaPlayer2";
const PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const PROPS_IFACE: &str = "org.freedesktop.DBus.Properties";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArtPalette {
    pub bg: [u8; 3],
    pub cyan: [u8; 3],
    pub purple: [u8; 3],
    pub red: [u8; 3],
    pub orange: [u8; 3],
    pub green: [u8; 3],
}

impl Default for ArtPalette {
    fn default() -> Self {
        Self {
            bg: [24, 24, 37],
            cyan: [137, 220, 235],
            purple: [203, 166, 247],
            red: [243, 139, 168],
            orange: [250, 179, 135],
            green: [166, 227, 161],
        }
    }
}

#[derive(Debug, Clone)]
pub enum MprisCommand {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Previous,
    SeekUs(i64),
    SetPositionUs(i64),
    SetVolume(f64),
    SetRate(f64),
    Raise,
    Quit,
}

#[derive(Debug, Clone, PartialEq)]
pub struct MprisSnapshot {
    pub status: MprisPlaybackStatus,
    pub track_id: u64,
    pub path: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_us: i64,
    pub position_us: i64,
    pub volume: f64,
    pub rate: f64,
    pub can_go_next: bool,
    pub can_go_previous: bool,
    pub art_url: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MprisPlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

impl MprisPlaybackStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Playing => "Playing",
            Self::Paused => "Paused",
            Self::Stopped => "Stopped",
        }
    }
}

impl Default for MprisSnapshot {
    fn default() -> Self {
        Self {
            status: MprisPlaybackStatus::Stopped,
            track_id: 0,
            path: String::new(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            duration_us: 0,
            position_us: 0,
            volume: 0.8,
            rate: 1.0,
            can_go_next: false,
            can_go_previous: false,
            art_url: None,
        }
    }
}

fn cover_prefix() -> String {
    format!("sparkmpv_mpris_cover_{}_", std::process::id())
}

fn cover_path_for(seq: u64) -> PathBuf {
    std::env::temp_dir().join(format!("{}{}.png", cover_prefix(), seq))
}

/// Remove old cached MPRIS artwork files owned by this process.
/// Keeps the latest two generations so MPRIS clients (Noctalia/Quickshell)
/// never hit a missing file while transitioning between frames.
pub fn cleanup_cover_cache_except(keep_seq: Option<u64>) {
    let prefix = cover_prefix();
    let keep_cur = keep_seq.map(|n| format!("{prefix}{n}.png"));
    let keep_prev = keep_seq.and_then(|n| (n > 1).then(|| format!("{prefix}{}.png", n - 1)));
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with(&prefix)
            && (name.ends_with(".png") || name.ends_with(".tmp"))
            && keep_cur.as_deref() != Some(name.as_str())
            && keep_prev.as_deref() != Some(name.as_str())
        {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

fn normalize_local_path(raw: &str) -> String {
    let trimmed = raw.strip_prefix("file://").unwrap_or(raw);
    let p = Path::new(trimmed);
    if p.exists() {
        std::fs::canonicalize(p)
            .map(|c| c.to_string_lossy().to_string())
            .unwrap_or_else(|_| trimmed.to_string())
    } else {
        trimmed.to_string()
    }
}

fn path_to_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy();
    let mut out = String::with_capacity(raw.len() + 8);
    out.push_str("file://");
    for b in raw.bytes() {
        let safe = b.is_ascii_alphanumeric() || matches!(b, b'/' | b'-' | b'_' | b'.' | b'~');
        if safe {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub fn is_tracker_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|ext| matches!(ext.as_str(), "mod" | "xm" | "it" | "s3m"))
}

fn is_audio_path(path: &str) -> bool {
    Path::new(path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .is_some_and(|ext| {
            matches!(
                ext.as_str(),
                "mp3" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wav" | "wma" | "alac"
            )
        })
}

fn mix_rgb(a: [u8; 3], b: [u8; 3], t: f32) -> [u8; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        (a[0] as f32 + (b[0] as f32 - a[0] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[1] as f32 + (b[1] as f32 - a[1] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
        (a[2] as f32 + (b[2] as f32 - a[2] as f32) * t)
            .round()
            .clamp(0.0, 255.0) as u8,
    ]
}

fn blend_px(img: &mut RgbaImage, x: i32, y: i32, rgb: [u8; 3], alpha: f32) {
    if x < 0 || y < 0 || x >= img.width() as i32 || y >= img.height() as i32 {
        return;
    }
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.001 {
        return;
    }
    let px = img.get_pixel_mut(x as u32, y as u32);
    let inv = 1.0 - a;
    px[0] = (px[0] as f32 * inv + rgb[0] as f32 * a).clamp(0.0, 255.0) as u8;
    px[1] = (px[1] as f32 * inv + rgb[1] as f32 * a).clamp(0.0, 255.0) as u8;
    px[2] = (px[2] as f32 * inv + rgb[2] as f32 * a).clamp(0.0, 255.0) as u8;
    px[3] = 255;
}

fn draw_disc(img: &mut RgbaImage, cx: f32, cy: f32, r: f32, rgb: [u8; 3], alpha: f32) {
    let min_x = (cx - r - 1.5).floor() as i32;
    let max_x = (cx + r + 1.5).ceil() as i32;
    let min_y = (cy - r - 1.5).floor() as i32;
    let max_y = (cy + r + 1.5).ceil() as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = (dx * dx + dy * dy).sqrt();
            let cov = (r + 0.6 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_px(img, x, y, rgb, alpha * cov);
            }
        }
    }
}

fn draw_ring(
    img: &mut RgbaImage,
    cx: f32,
    cy: f32,
    r: f32,
    thick: f32,
    rgb: [u8; 3],
    alpha: f32,
) {
    let half = thick * 0.5;
    let outer = r + half + 1.5;
    let min_x = (cx - outer).floor() as i32;
    let max_x = (cx + outer).ceil() as i32;
    let min_y = (cy - outer).floor() as i32;
    let max_y = (cy + outer).ceil() as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let dx = x as f32 + 0.5 - cx;
            let dy = y as f32 + 0.5 - cy;
            let d = ((dx * dx + dy * dy).sqrt() - r).abs();
            let cov = (half + 0.65 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_px(img, x, y, rgb, alpha * cov);
            }
        }
    }
}

fn draw_line(
    img: &mut RgbaImage,
    x0: f32,
    y0: f32,
    x1: f32,
    y1: f32,
    thick: f32,
    rgb: [u8; 3],
    alpha: f32,
) {
    let dx = x1 - x0;
    let dy = y1 - y0;
    let len2 = dx * dx + dy * dy;
    let half = thick * 0.5;
    let pad = half + 1.5;
    let min_x = (x0.min(x1) - pad).floor() as i32;
    let max_x = (x0.max(x1) + pad).ceil() as i32;
    let min_y = (y0.min(y1) - pad).floor() as i32;
    let max_y = (y0.max(y1) + pad).ceil() as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let t = if len2 > 0.0001 {
                (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0)
            } else {
                0.0
            };
            let cx = x0 + t * dx;
            let cy = y0 + t * dy;
            let d = ((px - cx) * (px - cx) + (py - cy) * (py - cy)).sqrt();
            let cov = (half + 0.65 - d).clamp(0.0, 1.0);
            if cov > 0.0 {
                blend_px(img, x, y, rgb, alpha * cov);
            }
        }
    }
}

fn draw_rect_filled(img: &mut RgbaImage, x0: i32, y0: i32, w: i32, h: i32, rgb: [u8; 3], alpha: f32) {
    for y in y0..(y0 + h) {
        for x in x0..(x0 + w) {
            blend_px(img, x, y, rgb, alpha);
        }
    }
}

fn draw_rect_stroke(img: &mut RgbaImage, x0: i32, y0: i32, w: i32, h: i32, rgb: [u8; 3], alpha: f32) {
    draw_rect_filled(img, x0, y0, w, 2, rgb, alpha);
    draw_rect_filled(img, x0, y0 + h - 2, w, 2, rgb, alpha);
    draw_rect_filled(img, x0, y0, 2, h, rgb, alpha);
    draw_rect_filled(img, x0 + w - 2, y0, 2, h, rgb, alpha);
}

fn glyph_5x7(ch: char) -> [u8; 7] {
    match ch.to_ascii_uppercase() {
        'M' => [0b10001, 0b11011, 0b10101, 0b10101, 0b10001, 0b10001, 0b10001],
        'O' => [0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110],
        'D' => [0b11100, 0b10010, 0b10001, 0b10001, 0b10001, 0b10010, 0b11100],
        'X' => [0b10001, 0b10001, 0b01010, 0b00100, 0b01010, 0b10001, 0b10001],
        'S' => [0b01111, 0b10000, 0b10000, 0b01110, 0b00001, 0b00001, 0b11110],
        '3' => [0b11110, 0b00001, 0b00001, 0b01110, 0b00001, 0b00001, 0b11110],
        'I' => [0b01110, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110],
        'T' => [0b11111, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100, 0b00100],
        _ => [0; 7],
    }
}

fn draw_badge_text(img: &mut RgbaImage, text: &str, x: i32, y: i32, scale: i32, rgb: [u8; 3]) {
    let mut cx = x;
    for ch in text.chars() {
        let rows = glyph_5x7(ch);
        for (ry, bits) in rows.iter().enumerate() {
            for rx in 0..5 {
                if (bits >> (4 - rx)) & 1 == 1 {
                    draw_rect_filled(
                        img,
                        cx + rx * scale,
                        y + ry as i32 * scale,
                        scale,
                        scale,
                        rgb,
                        0.96,
                    );
                }
            }
        }
        cx += 6 * scale;
    }
}

fn draw_shaded_ball(img: &mut RgbaImage, cx: f32, cy: f32, r: f32, base: [u8; 3]) {
    // Soft shadow under ball
    draw_disc(img, cx + 4.0, cy + 7.0, r * 1.04, [0, 0, 0], 0.42);
    let light_x = cx - r * 0.34;
    let light_y = cy - r * 0.34;
    let highlight = mix_rgb(base, [255, 255, 255], 0.62);
    let shadow = mix_rgb(base, [8, 8, 16], 0.72);
    let min_x = (cx - r - 1.5).floor() as i32;
    let max_x = (cx + r + 1.5).ceil() as i32;
    let min_y = (cy - r - 1.5).floor() as i32;
    let max_y = (cy + r + 1.5).ceil() as i32;
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let px = x as f32 + 0.5;
            let py = y as f32 + 0.5;
            let d = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt();
            let cov = (r + 0.65 - d).clamp(0.0, 1.0);
            if cov <= 0.0 {
                continue;
            }
            let ld = (((px - light_x).powi(2) + (py - light_y).powi(2)).sqrt() / (r * 1.45))
                .clamp(0.0, 1.0);
            let col = if ld < 0.42 {
                mix_rgb(highlight, base, ld / 0.42)
            } else {
                mix_rgb(base, shadow, (ld - 0.42) / 0.58)
            };
            blend_px(img, x, y, col, cov);
        }
    }
    // Crisp specular glint
    draw_disc(img, cx - r * 0.34, cy - r * 0.36, r * 0.16, [255, 255, 255], 0.78);
    draw_ring(img, cx, cy, r, 1.6, mix_rgb(base, [255, 255, 255], 0.35), 0.35);
}

fn project_cube(cx: f32, cy: f32, size: f32, ax: f32, ay: f32, az: f32) -> [(f32, f32, f32); 8] {
    let verts = [
        (-1.0_f32, -1.0_f32, -1.0_f32),
        (1.0, -1.0, -1.0),
        (1.0, 1.0, -1.0),
        (-1.0, 1.0, -1.0),
        (-1.0, -1.0, 1.0),
        (1.0, -1.0, 1.0),
        (1.0, 1.0, 1.0),
        (-1.0, 1.0, 1.0),
    ];
    let (sx, cxr) = ax.sin_cos();
    let (sy, cyr) = ay.sin_cos();
    let (sz, czr) = az.sin_cos();
    let mut out = [(0.0, 0.0, 0.0); 8];
    for (i, (vx, vy, vz)) in verts.into_iter().enumerate() {
        let (y1, z1) = (vy * cxr - vz * sx, vy * sx + vz * cxr);
        let (x2, z2) = (vx * cyr + z1 * sy, -vx * sy + z1 * cyr);
        let (x3, y3) = (x2 * czr - y1 * sz, x2 * sz + y1 * czr);
        let persp = 3.2 / (3.2 + z2 * 0.65);
        out[i] = (cx + x3 * size * persp, cy + y3 * size * persp, z2);
    }
    out
}

fn encode_png(img: RgbaImage) -> Option<Vec<u8>> {
    let mut buf = Vec::new();
    DynamicImage::ImageRgba8(img)
        .write_to(&mut Cursor::new(&mut buf), ImageFormat::Png)
        .ok()?;
    Some(buf)
}

/// Renders a sharp, theme-matched demoscene cover for MOD/XM/S3M/IT files
/// so Noctalia always displays a clean visual without MPRIS polling stutter.
fn render_tracker_cover(ext: &str, p: ArtPalette, phase_t: f32) -> Option<Vec<u8>> {
    let size = 384u32;
    let s = size as f32 / 384.0;
    let base_dark = mix_rgb(p.bg, [6, 8, 16], 0.65);
    let horizon = mix_rgb(p.bg, p.purple, 0.24);
    let mut img = RgbaImage::from_pixel(size, size, Rgba([base_dark[0], base_dark[1], base_dark[2], 255]));

    // Vertical atmosphere gradient
    for y in 0..size {
        let fy = y as f32 / (size - 1) as f32;
        let grad = if fy < 0.66 {
            mix_rgb(base_dark, horizon, (fy / 0.66).powf(1.6))
        } else {
            mix_rgb(horizon, base_dark, ((fy - 0.66) / 0.34).powf(0.8))
        };
        for x in 0..size {
            img.put_pixel(x, y, Rgba([grad[0], grad[1], grad[2], 255]));
        }
    }

    // Animated 3D dot tunnel
    let t_cx = size as f32 * 0.5;
    let t_cy = size as f32 * 0.43;
    let tunnel_scroll = (phase_t * 0.9).fract();
    for ring in 0..8 {
        let depth = ((ring as f32 + tunnel_scroll) / 8.0).clamp(0.05, 1.0);
        let r = (18.0 + depth * depth * 215.0) * s;
        let dots = 18;
        let twist = (ring as f32) * 0.14 + phase_t * 0.45;
        let dot_col = mix_rgb(p.purple, p.cyan, depth);
        let alpha = 0.16 + depth * 0.58;
        let dot_r = (1.1 + depth * 2.3) * s;
        for d in 0..dots {
            let a = (d as f32 / dots as f32) * std::f32::consts::TAU + twist;
            draw_disc(&mut img, t_cx + a.cos() * r, t_cy + a.sin() * r * 0.86, dot_r, dot_col, alpha);
        }
    }

    // Rotating phosphor-trailed 3D wireframe cube
    const EDGES: [(usize, usize); 12] = [
        (0, 1), (1, 2), (2, 3), (3, 0),
        (4, 5), (5, 6), (6, 7), (7, 4),
        (0, 4), (1, 5), (2, 6), (3, 7),
    ];
    let ax = phase_t * 0.95 + 0.52;
    let ay = phase_t * 1.25 + 0.72;
    let az = phase_t * 0.42 + 0.16;
    let cube_cx = (138.0 + (phase_t * 0.85).sin() * 20.0) * s;
    let cube_cy = (158.0 + (phase_t * 1.3).cos() * 14.0) * s;
    let cube_sz = 54.0 * s;
    for step in (1..=4).rev() {
        let k = step as f32;
        let pts = project_cube(cube_cx, cube_cy, cube_sz, ax - k * 0.14, ay - k * 0.18, az - k * 0.05);
        let alpha = 0.09 + (4.0 - k) * 0.09;
        for (a, b) in EDGES {
            draw_line(&mut img, pts[a].0, pts[a].1, pts[b].0, pts[b].1, (3.2 - k * 0.45) * s, p.cyan, alpha);
        }
    }
    let cube_pts = project_cube(cube_cx, cube_cy, cube_sz, ax, ay, az);
    for (a, b) in EDGES {
        let light = (1.0 - ((cube_pts[a].2 + cube_pts[b].2) * 0.25 + 0.5)).clamp(0.0, 1.0);
        let col = mix_rgb(mix_rgb(p.cyan, [10, 14, 24], 0.45), mix_rgb(p.cyan, [255, 255, 255], 0.45), light);
        draw_line(&mut img, cube_pts[a].0, cube_pts[a].1, cube_pts[b].0, cube_pts[b].1, 5.6 * s, p.cyan, 0.16);
        draw_line(&mut img, cube_pts[a].0, cube_pts[a].1, cube_pts[b].0, cube_pts[b].1, 2.4 * s, col, 0.96);
    }
    for (vx, vy, vz) in cube_pts {
        let glow = (1.0 - (vz * 0.4 + 0.5)).clamp(0.25, 1.0);
        draw_disc(&mut img, vx, vy, 5.0 * s, p.cyan, 0.28 * glow);
        draw_disc(&mut img, vx, vy, 2.5 * s, mix_rgb(p.cyan, [255, 255, 255], 0.65), 0.92);
    }

    // Bouncing shaded ball with orbiting orange sparks
    let ball_cx = (248.0 + (phase_t * 1.1).cos() * 20.0) * s;
    let bounce = (phase_t * 3.1).sin().abs();
    let ball_cy = (196.0 - bounce * 48.0) * s;
    for sp in 0..5 {
        let a = sp as f32 * 1.256 + phase_t * 1.9;
        draw_disc(
            &mut img,
            ball_cx + a.cos() * 60.0 * s,
            ball_cy + a.sin() * 42.0 * s,
            2.6 * s,
            p.orange,
            0.88,
        );
    }
    draw_shaded_ball(&mut img, ball_cx, ball_cy, 43.0 * s, p.red);

    // Lower tracker strip + pulsing channel bars + live oscilloscope waveform
    let strip_y = (272.0 * s) as i32;
    draw_rect_filled(&mut img, 0, strip_y, size as i32, size as i32 - strip_y, mix_rgb(p.bg, [4, 6, 12], 0.8), 0.86);
    draw_line(&mut img, 10.0, strip_y as f32 + 1.0, size as f32 - 10.0, strip_y as f32 + 1.0, 1.5, p.cyan, 0.55);

    for i in 0..8 {
        let bh = 0.25 + 0.68 * ((phase_t * (3.2 + i as f32 * 0.43) + i as f32 * 1.1).sin() * 0.5 + 0.5);
        let bx = ((28.0 + i as f32 * 42.0) * s) as i32;
        let bw = (28.0 * s).max(12.0) as i32;
        let h = (56.0 * s * bh) as i32;
        let bot = (358.0 * s) as i32;
        let col = if i % 2 == 0 { p.purple } else { p.cyan };
        draw_rect_filled(&mut img, bx, bot - h, bw, h, col, 0.26);
        draw_rect_filled(&mut img, bx, bot - h, bw, 3, col, 0.88);
    }

    let wave_y = 316.0 * s;
    let mut prev_x = 12.0;
    let mut prev_y = wave_y;
    for i in 1..=84 {
        let fx = i as f32 / 84.0;
        let x = 12.0 + fx * (size as f32 - 24.0);
        let env = (fx * std::f32::consts::PI).sin();
        let y = wave_y
            - ((fx * 22.0 + phase_t * 6.5).sin() * 18.0 * s
                + (fx * 47.0 - phase_t * 10.0).sin() * 8.0 * s)
                * env;
        draw_line(&mut img, prev_x, prev_y, x, y, 4.6 * s, p.purple, 0.34);
        draw_line(&mut img, prev_x, prev_y, x, y, 2.0 * s, p.green, 0.95);
        prev_x = x;
        prev_y = y;
    }

    // Subtle CRT scanlines
    for y in (0..size).step_by(3) {
        for x in 0..size {
            let px = img.get_pixel_mut(x, y);
            px[0] = (px[0] as f32 * 0.84) as u8;
            px[1] = (px[1] as f32 * 0.84) as u8;
            px[2] = (px[2] as f32 * 0.84) as u8;
        }
    }

    // Top-left format badge (MOD / XM / S3M / IT)
    let label = ext.trim().to_ascii_uppercase();
    let label_chars = label.chars().count().clamp(2, 4) as i32;
    let scale = 3;
    let badge_w = label_chars * 6 * scale + 16;
    draw_rect_filled(&mut img, 18, 18, badge_w, 34, base_dark, 0.88);
    draw_rect_stroke(&mut img, 18, 18, badge_w, 34, p.cyan, 0.88);
    draw_badge_text(&mut img, &label, 27, 25, scale, p.cyan);

    draw_rect_stroke(&mut img, 6, 6, size as i32 - 12, size as i32 - 12, p.cyan, 0.55);

    encode_png(img)
}

/// Fallback theme-matched CD disc cover for audio files with no embedded cover art.
fn render_disc_cover(p: ArtPalette) -> Option<Vec<u8>> {
    let size = 384u32;
    let base_dark = mix_rgb(p.bg, [6, 8, 16], 0.7);
    let mut img = RgbaImage::from_pixel(size, size, Rgba([base_dark[0], base_dark[1], base_dark[2], 255]));
    let cx = size as f32 * 0.5;
    let cy = size as f32 * 0.5;

    draw_disc(&mut img, cx + 6.0, cy + 8.0, 148.0, [0, 0, 0], 0.5);
    draw_disc(&mut img, cx, cy, 146.0, mix_rgb(p.bg, [42, 48, 70], 0.6), 1.0);
    for (frac, col) in [(0.92, p.cyan), (0.78, p.purple), (0.64, p.cyan), (0.50, p.purple)] {
        draw_ring(&mut img, cx, cy, 146.0 * frac, 1.8, col, 0.28);
    }
    draw_ring(&mut img, cx, cy, 146.0, 2.6, [225, 235, 255], 0.55);
    draw_disc(&mut img, cx, cy, 34.0, [215, 228, 245], 0.72);
    draw_ring(&mut img, cx, cy, 34.0, 2.0, [255, 255, 255], 0.75);
    draw_disc(&mut img, cx, cy, 14.0, base_dark, 1.0);

    // Subtle oscilloscope accent across the disc
    let mut prev_x = 24.0;
    let mut prev_y = cy;
    for i in 1..=80 {
        let fx = i as f32 / 80.0;
        let x = 24.0 + fx * (size as f32 - 48.0);
        let env = (fx * std::f32::consts::PI).sin();
        let y = cy - ((fx * 20.0).sin() * 24.0 + (fx * 37.0).sin() * 10.0) * env;
        draw_line(&mut img, prev_x, prev_y, x, y, 4.5, p.purple, 0.35);
        draw_line(&mut img, prev_x, prev_y, x, y, 2.0, p.cyan, 0.92);
        prev_x = x;
        prev_y = y;
    }

    draw_rect_stroke(&mut img, 6, 6, size as i32 - 12, size as i32 - 12, p.purple, 0.45);
    encode_png(img)
}

fn mean_luminance(bytes: &[u8]) -> Option<f32> {
    let img = image::load_from_memory(bytes).ok()?.to_rgb8();
    let w = img.width();
    let h = img.height();
    if w == 0 || h == 0 {
        return None;
    }
    let step_x = (w / 32).max(1) as usize;
    let step_y = (h / 32).max(1) as usize;
    let mut sum = 0.0_f64;
    let mut count = 0_u64;
    for y in (0..h).step_by(step_y) {
        for x in (0..w).step_by(step_x) {
            let px = img.get_pixel(x, y);
            sum += 0.2126 * px[0] as f64 + 0.7152 * px[1] as f64 + 0.0722 * px[2] as f64;
            count += 1;
        }
    }
    if count == 0 {
        None
    } else {
        Some((sum / count as f64) as f32)
    }
}

fn is_png_bytes(bytes: &[u8]) -> bool {
    bytes.len() > 64 && bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

fn extract_audio_cover_ffmpeg(path: &str) -> Option<Vec<u8>> {
    let out = std::process::Command::new("ffmpeg")
        .args([
            "-y",
            "-loglevel",
            "error",
            "-i",
            path,
            "-an",
            "-sn",
            "-vcodec",
            "png",
            "-frames:v",
            "1",
            "-f",
            "image2pipe",
            "-",
        ])
        .output()
        .ok()?;
    if out.status.success() && is_png_bytes(&out.stdout) {
        Some(out.stdout)
    } else {
        None
    }
}

fn extract_video_thumb_at_ffmpeg(path: &str, pos_s: Option<f64>) -> Option<Vec<u8>> {
    let mut offsets: Vec<String> = Vec::with_capacity(5);
    if let Some(p) = pos_s.filter(|v| v.is_finite() && *v >= 0.5) {
        offsets.push(format!("{:.1}", p));
    }
    for s in ["5", "15", "1", "0"] {
        offsets.push(s.to_string());
    }

    let mut fallback: Option<Vec<u8>> = None;
    for ss in offsets {
        let out = std::process::Command::new("ffmpeg")
            .args([
                "-y",
                "-loglevel",
                "error",
                "-ss",
                &ss,
                "-i",
                path,
                "-an",
                "-sn",
                "-vf",
                "scale=w=512:h=512:force_original_aspect_ratio=decrease",
                "-frames:v",
                "1",
                "-vcodec",
                "png",
                "-f",
                "image2pipe",
                "-",
            ])
            .output();
        let Ok(o) = out else {
            continue;
        };
        if !o.status.success() || !is_png_bytes(&o.stdout) {
            continue;
        }
        if let Some(lum) = mean_luminance(&o.stdout)
            && lum >= 10.0
        {
            return Some(o.stdout);
        }
        if fallback.is_none() {
            fallback = Some(o.stdout);
        }
    }
    fallback
}

enum WorkerMsg {
    Update(MprisSnapshot),
    Seeked(i64),
    Shutdown,
}

fn owned_str(s: &str) -> Option<OwnedValue> {
    Value::from(s).try_to_owned().ok()
}

fn owned_str_vec(v: Vec<String>) -> Option<OwnedValue> {
    Value::from(v).try_to_owned().ok()
}

fn owned_obj_path(p: OwnedObjectPath) -> Option<OwnedValue> {
    Value::from(p).try_to_owned().ok()
}

fn build_metadata(snap: &MprisSnapshot) -> HashMap<String, OwnedValue> {
    let mut meta: HashMap<String, OwnedValue> = HashMap::new();
    if snap.status == MprisPlaybackStatus::Stopped && snap.title.is_empty() && snap.path.is_empty() {
        return meta;
    }

    let id_str = format!("/org/sparkmpv/Track/{}", snap.track_id.max(1));
    if let Ok(obj_path) = OwnedObjectPath::try_from(id_str)
        && let Some(val) = owned_obj_path(obj_path)
    {
        meta.insert("mpris:trackid".to_string(), val);
    }

    if !snap.title.is_empty()
        && let Some(val) = owned_str(&snap.title)
    {
        meta.insert("xesam:title".to_string(), val);
    }
    if !snap.artist.is_empty()
        && let Some(val) = owned_str_vec(vec![snap.artist.clone()])
    {
        meta.insert("xesam:artist".to_string(), val);
    }
    if !snap.album.is_empty()
        && let Some(val) = owned_str(&snap.album)
    {
        meta.insert("xesam:album".to_string(), val);
    }
    if snap.duration_us > 0 {
        meta.insert("mpris:length".to_string(), OwnedValue::from(snap.duration_us));
    }
    if !snap.path.is_empty() {
        let url = if snap.path.contains("://") {
            snap.path.clone()
        } else {
            path_to_file_url(Path::new(&snap.path))
        };
        if let Some(val) = owned_str(&url) {
            meta.insert("xesam:url".to_string(), val);
        }
    }
    if let Some(art) = &snap.art_url
        && let Some(val) = owned_str(art)
    {
        meta.insert("mpris:artUrl".to_string(), val);
    }

    meta
}

struct MprisRoot {
    tx: mpsc::Sender<MprisCommand>,
}

#[interface(name = "org.mpris.MediaPlayer2")]
impl MprisRoot {
    fn raise(&self) {
        let _ = self.tx.send(MprisCommand::Raise);
    }

    fn quit(&self) {
        let _ = self.tx.send(MprisCommand::Quit);
    }

    #[zbus(property)]
    fn can_quit(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_raise(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn has_track_list(&self) -> bool {
        false
    }

    #[zbus(property)]
    fn identity(&self) -> &str {
        "SparkMPV"
    }

    #[zbus(property)]
    fn desktop_entry(&self) -> &str {
        "sparkmpv"
    }

    #[zbus(property)]
    fn supported_uri_schemes(&self) -> Vec<String> {
        vec!["file".to_string(), "http".to_string(), "https".to_string()]
    }

    #[zbus(property)]
    fn supported_mime_types(&self) -> Vec<String> {
        [
            "video/mp4",
            "video/x-matroska",
            "video/webm",
            "video/x-msvideo",
            "video/mpeg",
            "audio/mpeg",
            "audio/flac",
            "audio/ogg",
            "audio/opus",
            "audio/wav",
            "audio/mp4",
            "audio/aac",
            "audio/x-mod",
            "audio/x-xm",
            "audio/x-s3m",
            "audio/x-it",
        ]
        .into_iter()
        .map(String::from)
        .collect()
    }
}

struct MprisPlayer {
    state: Arc<Mutex<MprisSnapshot>>,
    tx: mpsc::Sender<MprisCommand>,
}

#[interface(name = "org.mpris.MediaPlayer2.Player")]
impl MprisPlayer {
    fn next(&self) {
        let _ = self.tx.send(MprisCommand::Next);
    }

    fn previous(&self) {
        let _ = self.tx.send(MprisCommand::Previous);
    }

    fn pause(&self) {
        let _ = self.tx.send(MprisCommand::Pause);
    }

    fn play_pause(&self) {
        let _ = self.tx.send(MprisCommand::PlayPause);
    }

    fn stop(&self) {
        let _ = self.tx.send(MprisCommand::Stop);
    }

    fn play(&self) {
        let _ = self.tx.send(MprisCommand::Play);
    }

    fn seek(&self, offset: i64) {
        let _ = self.tx.send(MprisCommand::SeekUs(offset));
    }

    fn set_position(&self, _track_id: OwnedObjectPath, position: i64) {
        let _ = self.tx.send(MprisCommand::SetPositionUs(position));
    }

    #[zbus(property)]
    fn playback_status(&self) -> String {
        self.state
            .lock()
            .map(|s| s.status.as_str().to_string())
            .unwrap_or_else(|_| "Stopped".to_string())
    }

    #[zbus(property)]
    fn rate(&self) -> f64 {
        self.state.lock().map(|s| s.rate).unwrap_or(1.0)
    }

    #[zbus(property)]
    fn set_rate(&self, rate: f64) {
        let _ = self.tx.send(MprisCommand::SetRate(rate.clamp(0.1, 4.0)));
    }

    #[zbus(property)]
    fn metadata(&self) -> HashMap<String, OwnedValue> {
        self.state
            .lock()
            .map(|s| build_metadata(&s))
            .unwrap_or_default()
    }

    #[zbus(property)]
    fn volume(&self) -> f64 {
        self.state.lock().map(|s| s.volume).unwrap_or(0.8)
    }

    #[zbus(property)]
    fn set_volume(&self, volume: f64) {
        let _ = self.tx.send(MprisCommand::SetVolume(volume.clamp(0.0, 1.0)));
    }

    #[zbus(property)]
    fn position(&self) -> i64 {
        self.state.lock().map(|s| s.position_us).unwrap_or(0)
    }

    #[zbus(property)]
    fn minimum_rate(&self) -> f64 {
        0.1
    }

    #[zbus(property)]
    fn maximum_rate(&self) -> f64 {
        4.0
    }

    #[zbus(property)]
    fn can_go_next(&self) -> bool {
        self.state.lock().map(|s| s.can_go_next).unwrap_or(false)
    }

    #[zbus(property)]
    fn can_go_previous(&self) -> bool {
        self.state
            .lock()
            .map(|s| s.can_go_previous)
            .unwrap_or(false)
    }

    #[zbus(property)]
    fn can_play(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_pause(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_seek(&self) -> bool {
        true
    }

    #[zbus(property)]
    fn can_control(&self) -> bool {
        true
    }
}

pub struct MprisService {
    cmd_rx: mpsc::Receiver<MprisCommand>,
    worker_tx: mpsc::Sender<WorkerMsg>,
    last_sent: MprisSnapshot,
    last_pos_emit: i64,
    art_state: Arc<Mutex<(u64, Option<String>)>>,
    art_latest_seq: Arc<AtomicU64>,
    art_busy: Arc<AtomicBool>,
    art_gen_counter: u64,
    last_art_path: String,
    last_art_palette: ArtPalette,
}

impl MprisService {
    pub fn start() -> Self {
        let (cmd_tx, cmd_rx) = mpsc::channel::<MprisCommand>();
        let (worker_tx, worker_rx) = mpsc::channel::<WorkerMsg>();
        let state = Arc::new(Mutex::new(MprisSnapshot::default()));
        let state_bg = Arc::clone(&state);

        let _ = std::thread::Builder::new()
            .name("sparkmpv-mpris".to_string())
            .spawn(move || {
                let primary_name = "org.mpris.MediaPlayer2.sparkmpv";
                let fallback_name =
                    format!("org.mpris.MediaPlayer2.sparkmpv.instance{}", std::process::id());

                let build_conn = |name: &str| {
                    connection::Builder::session()
                        .ok()?
                        .name(name)
                        .ok()?
                        .serve_at(OBJECT_PATH, MprisRoot { tx: cmd_tx.clone() })
                        .ok()?
                        .serve_at(
                            OBJECT_PATH,
                            MprisPlayer {
                                state: Arc::clone(&state_bg),
                                tx: cmd_tx.clone(),
                            },
                        )
                        .ok()?
                        .build()
                        .ok()
                };

                let Some(conn) = build_conn(primary_name).or_else(|| build_conn(&fallback_name))
                else {
                    return;
                };

                let mut prev = MprisSnapshot::default();
                loop {
                    match worker_rx.recv_timeout(Duration::from_millis(250)) {
                        Ok(WorkerMsg::Update(snap)) => {
                            if let Ok(mut g) = state_bg.lock() {
                                *g = snap.clone();
                            }

                            let mut changed: HashMap<String, OwnedValue> = HashMap::new();
                            if snap.status != prev.status
                                && let Some(v) = owned_str(snap.status.as_str())
                            {
                                changed.insert("PlaybackStatus".to_string(), v);
                            }
                            if (snap.volume - prev.volume).abs() > 0.005 {
                                changed.insert("Volume".to_string(), OwnedValue::from(snap.volume));
                            }
                            if (snap.rate - prev.rate).abs() > 0.005 {
                                changed.insert("Rate".to_string(), OwnedValue::from(snap.rate));
                            }
                            if snap.can_go_next != prev.can_go_next {
                                changed.insert(
                                    "CanGoNext".to_string(),
                                    OwnedValue::from(snap.can_go_next),
                                );
                            }
                            if snap.can_go_previous != prev.can_go_previous {
                                changed.insert(
                                    "CanGoPrevious".to_string(),
                                    OwnedValue::from(snap.can_go_previous),
                                );
                            }
                            let meta_changed = snap.track_id != prev.track_id
                                || snap.path != prev.path
                                || snap.title != prev.title
                                || snap.artist != prev.artist
                                || snap.album != prev.album
                                || snap.duration_us != prev.duration_us
                                || snap.art_url != prev.art_url;
                            if meta_changed
                                && let Ok(mv) = OwnedValue::try_from(build_metadata(&snap))
                            {
                                changed.insert("Metadata".to_string(), mv);
                            }

                            if !changed.is_empty() {
                                let invalidated: Vec<&str> = Vec::new();
                                let _ = conn.emit_signal(
                                    None::<&str>,
                                    OBJECT_PATH,
                                    PROPS_IFACE,
                                    "PropertiesChanged",
                                    &(PLAYER_IFACE, &changed, &invalidated),
                                );
                            }
                            prev = snap;
                        }
                        Ok(WorkerMsg::Seeked(pos_us)) => {
                            let _ = conn.emit_signal(
                                None::<&str>,
                                OBJECT_PATH,
                                PLAYER_IFACE,
                                "Seeked",
                                &(pos_us),
                            );
                        }
                        Ok(WorkerMsg::Shutdown) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                            break;
                        }
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                    }
                }
            });

        Self {
            cmd_rx,
            worker_tx,
            last_sent: MprisSnapshot::default(),
            last_pos_emit: 0,
            art_state: Arc::new(Mutex::new((0, None))),
            art_latest_seq: Arc::new(AtomicU64::new(0)),
            art_busy: Arc::new(AtomicBool::new(false)),
            art_gen_counter: 0,
            last_art_path: String::new(),
            last_art_palette: ArtPalette::default(),
        }
    }

    pub fn poll_commands(&self) -> Vec<MprisCommand> {
        let mut out = Vec::new();
        while let Ok(cmd) = self.cmd_rx.try_recv() {
            out.push(cmd);
        }
        out
    }

    /// Generates or extracts MPRIS artwork asynchronously using a unique filename
    /// per track (and on theme change for tracker modules) so Noctalia refreshes
    /// cleanly with zero CPU spikes, D-Bus spam, or frame flicker.
    pub fn ensure_artwork(
        &mut self,
        path: &str,
        position_s: f64,
        _is_playing: bool,
        palette: ArtPalette,
        ctx: &egui::Context,
    ) -> Option<String> {
        if path.is_empty() {
            if !self.last_art_path.is_empty() {
                self.last_art_path.clear();
                self.art_latest_seq.store(0, Ordering::SeqCst);
                if let Ok(mut g) = self.art_state.lock() {
                    *g = (0, None);
                }
                cleanup_cover_cache_except(None);
            }
            return None;
        }

        let norm_path = normalize_local_path(path);
        let is_tracker = is_tracker_path(&norm_path);
        let path_changed = norm_path != self.last_art_path;
        let theme_changed = palette != self.last_art_palette;
        let need_regen = path_changed || (is_tracker && theme_changed);

        if need_regen && (path_changed || !self.art_busy.load(Ordering::SeqCst)) {
            let keep_old = !path_changed;
            self.last_art_path = norm_path.clone();
            self.last_art_palette = palette;
            self.art_gen_counter = self.art_gen_counter.saturating_add(1);
            let seq = self.art_gen_counter;
            self.art_latest_seq.store(seq, Ordering::SeqCst);
            self.art_busy.store(true, Ordering::SeqCst);

            if !keep_old
                && let Ok(mut g) = self.art_state.lock()
            {
                *g = (seq, None);
            }

            let path_bg = norm_path;
            let art_state = Arc::clone(&self.art_state);
            let latest_seq = Arc::clone(&self.art_latest_seq);
            let art_busy = Arc::clone(&self.art_busy);
            let ctx_bg = ctx.clone();
            let phase_t = if position_s > 0.05 {
                position_s as f32
            } else {
                0.75
            };
            let video_pos = (position_s >= 0.5).then_some(position_s);

            let _ = std::thread::Builder::new()
                .name("sparkmpv-mpris-art".to_string())
                .spawn(move || {
                    let png_bytes = if is_tracker_path(&path_bg) {
                        let ext = Path::new(&path_bg)
                            .extension()
                            .and_then(|e| e.to_str())
                            .unwrap_or("MOD");
                        render_tracker_cover(ext, palette, phase_t)
                    } else if is_audio_path(&path_bg) {
                        if Path::new(&path_bg).is_file() {
                            extract_audio_cover_ffmpeg(&path_bg)
                                .or_else(|| render_disc_cover(palette))
                        } else {
                            render_disc_cover(palette)
                        }
                    } else if Path::new(&path_bg).is_file() {
                        extract_video_thumb_at_ffmpeg(&path_bg, video_pos)
                    } else {
                        None
                    };

                    if latest_seq.load(Ordering::SeqCst) == seq
                        && let Some(bytes) = png_bytes
                    {
                        let final_path = cover_path_for(seq);
                        let tmp_path =
                            std::env::temp_dir().join(format!("{}{}.tmp", cover_prefix(), seq));
                        if std::fs::write(&tmp_path, &bytes).is_ok()
                            && std::fs::rename(&tmp_path, &final_path).is_ok()
                        {
                            if latest_seq.load(Ordering::SeqCst) == seq {
                                cleanup_cover_cache_except(Some(seq));
                                let url = path_to_file_url(&final_path);
                                if let Ok(mut g) = art_state.lock() {
                                    *g = (seq, Some(url));
                                }
                                ctx_bg.request_repaint();
                            } else {
                                let _ = std::fs::remove_file(&final_path);
                            }
                        } else {
                            let _ = std::fs::remove_file(&tmp_path);
                        }
                    }

                    if latest_seq.load(Ordering::SeqCst) == seq {
                        art_busy.store(false, Ordering::SeqCst);
                    }
                });
        }

        self.art_state.lock().ok().and_then(|g| g.1.clone())
    }

    pub fn update(&mut self, snap: MprisSnapshot) {
        let pos_jump = (snap.position_us - self.last_pos_emit).abs();
        let meta_or_state_changed = snap.status != self.last_sent.status
            || snap.track_id != self.last_sent.track_id
            || snap.path != self.last_sent.path
            || snap.title != self.last_sent.title
            || snap.artist != self.last_sent.artist
            || snap.album != self.last_sent.album
            || snap.duration_us != self.last_sent.duration_us
            || (snap.volume - self.last_sent.volume).abs() > 0.005
            || (snap.rate - self.last_sent.rate).abs() > 0.005
            || snap.can_go_next != self.last_sent.can_go_next
            || snap.can_go_previous != self.last_sent.can_go_previous
            || snap.art_url != self.last_sent.art_url;

        if meta_or_state_changed || pos_jump >= 500_000 {
            let _ = self.worker_tx.send(WorkerMsg::Update(snap.clone()));
            self.last_pos_emit = snap.position_us;
            self.last_sent = snap;
        }
    }

    pub fn notify_seeked(&mut self, pos_us: i64) {
        self.last_pos_emit = pos_us;
        let _ = self.worker_tx.send(WorkerMsg::Seeked(pos_us));
    }
}

impl Drop for MprisService {
    fn drop(&mut self) {
        let _ = self.worker_tx.send(WorkerMsg::Shutdown);
        cleanup_cover_cache_except(None);
    }
}
