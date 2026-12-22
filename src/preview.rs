use crate::controls::ControlsPane;
use crate::lang::LangManager;
use crate::skip;
use crate::{accent_cyan, accent_orange, accent_purple, bg_dark, bg_panel, text_main};
use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, TextureHandle, Vec2,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const PREVIEW_MAX_W: f32 = 208.0;
const PREVIEW_MAX_H: f32 = 118.0;
const CACHE_CAPACITY: usize = 96;

struct PreviewRequest {
    path: PathBuf,
    bucket: u64,
    target_sec: f64,
    ctx: egui::Context,
}

struct PreviewResult {
    path: PathBuf,
    bucket: u64,
    image: Option<egui::ColorImage>,
}

/// Fast, non-blocking nearest-keyframe thumbnail previewer for the seek bar.
/// Uses system `ffmpeg` with `-noaccurate_seek -ss <t> -i ... -skip_frame nokey`
/// and raw PPM P6 pipe output (zero PNG/JPEG encode/decode overhead).
pub struct TimelinePreview {
    current_path: Option<PathBuf>,
    cache: HashMap<u64, TextureHandle>,
    order: VecDeque<u64>,
    failed_buckets: HashSet<u64>,
    last_req_bucket: Option<u64>,
    last_req_at: Option<Instant>,
    worker_req: Arc<(Mutex<Option<PreviewRequest>>, Condvar)>,
    worker_rx: mpsc::Receiver<PreviewResult>,
    worker_stop: Arc<AtomicBool>,
}

impl Drop for TimelinePreview {
    fn drop(&mut self) {
        self.worker_stop.store(true, Ordering::Relaxed);
        let (_, cvar) = &*self.worker_req;
        cvar.notify_all();
    }
}

impl TimelinePreview {
    pub fn new() -> Self {
        let worker_req = Arc::new((Mutex::new(None::<PreviewRequest>), Condvar::new()));
        let (worker_tx, worker_rx) = mpsc::channel::<PreviewResult>();
        let worker_stop = Arc::new(AtomicBool::new(false));

        let req_bg = Arc::clone(&worker_req);
        let stop_bg = Arc::clone(&worker_stop);
        std::thread::spawn(move || {
            let mut last_spawn: Option<Instant> = None;
            loop {
                let req = {
                    let (lock, cvar) = &*req_bg;
                    let Ok(mut guard) = lock.lock() else {
                        break;
                    };
                    while guard.is_none() && !stop_bg.load(Ordering::Relaxed) {
                        match cvar.wait(guard) {
                            Ok(g) => guard = g,
                            Err(_) => return,
                        }
                    }
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    guard.take()
                };
                let Some(req) = req else {
                    continue;
                };

                // Light pacing so fast mouse sweeps coalesce to the latest position
                if let Some(prev) = last_spawn {
                    let min_gap = Duration::from_millis(35);
                    let elapsed = prev.elapsed();
                    if elapsed < min_gap {
                        std::thread::sleep(min_gap - elapsed);
                        // Grab a newer request if one arrived during sleep
                        let newer = req_bg.0.lock().ok().and_then(|mut g| g.take());
                        let active = newer.unwrap_or(req);
                        if stop_bg.load(Ordering::Relaxed) {
                            break;
                        }
                        last_spawn = Some(Instant::now());
                        let img = extract_keyframe_ppm(&active.path, active.target_sec);
                        let ctx = active.ctx;
                        if worker_tx
                            .send(PreviewResult {
                                path: active.path,
                                bucket: active.bucket,
                                image: img,
                            })
                            .is_err()
                        {
                            break;
                        }
                        ctx.request_repaint();
                        continue;
                    }
                }

                last_spawn = Some(Instant::now());
                let img = extract_keyframe_ppm(&req.path, req.target_sec);
                let ctx = req.ctx;
                if worker_tx
                    .send(PreviewResult {
                        path: req.path,
                        bucket: req.bucket,
                        image: img,
                    })
                    .is_err()
                {
                    break;
                }
                ctx.request_repaint();
            }
        });

        Self {
            current_path: None,
            cache: HashMap::new(),
            order: VecDeque::new(),
            failed_buckets: HashSet::new(),
            last_req_bucket: None,
            last_req_at: None,
            worker_req,
            worker_rx,
            worker_stop,
        }
    }

    /// Clears stale cache on track change and uploads decoded frames from the worker thread.
    pub fn sync(&mut self, ctx: &egui::Context, current_path: Option<&Path>) {
        let next = current_path.map(Path::to_path_buf);
        if self.current_path != next {
            self.current_path = next;
            self.cache.clear();
            self.order.clear();
            self.failed_buckets.clear();
            self.last_req_bucket = None;
            self.last_req_at = None;
            if let Ok(mut guard) = self.worker_req.0.lock() {
                *guard = None;
            }
        }

        while let Ok(res) = self.worker_rx.try_recv() {
            if self.current_path.as_deref() != Some(res.path.as_path()) {
                continue;
            }
            match res.image {
                Some(img) => {
                    let tex = ctx.load_texture(
                        format!("spark_tl_preview_{}", res.bucket),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.insert_cached(res.bucket, tex);
                }
                None => {
                    self.failed_buckets.insert(res.bucket);
                }
            }
        }
    }

    fn insert_cached(&mut self, bucket: u64, tex: TextureHandle) {
        if let Some(pos) = self.order.iter().position(|&b| b == bucket) {
            self.order.remove(pos);
        }
        self.order.push_back(bucket);
        self.cache.insert(bucket, tex);
        while self.order.len() > CACHE_CAPACITY {
            if let Some(old) = self.order.pop_front() {
                self.cache.remove(&old);
            }
        }
    }

    fn nearest_cached(&self, target_bucket: u64, max_dist: u64) -> Option<&TextureHandle> {
        if let Some(tex) = self.cache.get(&target_bucket) {
            return Some(tex);
        }
        let mut best: Option<(u64, &TextureHandle)> = None;
        for (&b, tex) in &self.cache {
            let d = b.abs_diff(target_bucket);
            if d <= max_dist && best.is_none_or(|(bd, _)| d < bd) {
                best = Some((d, tex));
            }
        }
        best.map(|(_, tex)| tex)
    }

    fn request_bucket(&mut self, ctx: &egui::Context, path: &Path, bucket: u64, target_sec: f64) {
        if self.cache.contains_key(&bucket) || self.failed_buckets.contains(&bucket) {
            return;
        }
        let same_recent = self.last_req_bucket == Some(bucket)
            && self
                .last_req_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(250));
        if same_recent {
            return;
        }
        self.last_req_bucket = Some(bucket);
        self.last_req_at = Some(Instant::now());

        let (lock, cvar) = &*self.worker_req;
        if let Ok(mut guard) = lock.lock() {
            *guard = Some(PreviewRequest {
                path: path.to_path_buf(),
                bucket,
                target_sec,
                ctx: ctx.clone(),
            });
            cvar.notify_one();
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_hover_preview(
        &mut self,
        ctx: &egui::Context,
        track_rect: Rect,
        hover_pos: Pos2,
        hover_time: f64,
        dur: f64,
        current_path: Option<&Path>,
        has_video: bool,
        skip_ranges: &[(f64, f64)],
        bounds_rect: Rect,
        lang: &LangManager,
    ) {
        if dur <= 0.0 || !hover_time.is_finite() {
            return;
        }

        let step = bucket_step(dur);
        let bucket = (hover_time / step).round().max(0.0) as u64;
        let can_extract = has_video
            && current_path.is_some_and(|p| p.is_file() && !is_audio_only(p));

        if can_extract && let Some(path) = current_path {
            self.request_bucket(ctx, path, bucket, (bucket as f64) * step);
        }

        let chapter_hit = skip::build_skip_chapters(skip_ranges, dur)
            .into_iter()
            .find(|c| hover_time >= c.start && hover_time < c.end);

        let (border_col, time_col, chapter_label) = match chapter_hit {
            Some(entry) if entry.is_skip_zone() => (
                accent_orange(),
                accent_orange(),
                Some(format!("⏭ {}", entry.format_label(lang))),
            ),
            Some(entry) => (
                accent_purple(),
                accent_purple(),
                Some(format!("▸ {}", entry.format_label(lang))),
            ),
            None => (accent_cyan(), accent_cyan(), None),
        };

        let tex = if can_extract {
            self.nearest_cached(bucket, 6)
        } else {
            None
        };

        let img_size = if let Some(t) = tex {
            let sz = t.resolution_vec2();
            let scale =
                (PREVIEW_MAX_W / sz.x.max(1.0)).min(PREVIEW_MAX_H / sz.y.max(1.0));
            Vec2::new((sz.x * scale).round(), (sz.y * scale).round())
        } else if can_extract {
            Vec2::new(PREVIEW_MAX_W, PREVIEW_MAX_H)
        } else {
            Vec2::ZERO
        };

        let pad = 6.0_f32;
        let text_h = if chapter_label.is_some() { 34.0 } else { 18.0 };
        let card_w = if can_extract {
            img_size.x.max(120.0) + pad * 2.0
        } else if chapter_label.is_some() {
            156.0
        } else {
            76.0
        };
        let card_h = if can_extract {
            img_size.y + 4.0 + text_h + pad * 2.0
        } else {
            text_h + pad * 2.0
        };

        let min_x = bounds_rect.left() + 8.0;
        let max_x = (bounds_rect.right() - card_w - 8.0).max(min_x);
        let min_y = bounds_rect.top() + 8.0;
        let max_y = (bounds_rect.bottom() - card_h - 8.0).max(min_y);

        let popup_x = (hover_pos.x - card_w * 0.5).clamp(min_x, max_x);
        let popup_y = (track_rect.top() - card_h - 10.0).clamp(min_y, max_y);

        let panel_bg = bg_panel();
        let fill = Color32::from_rgba_unmultiplied(panel_bg.r(), panel_bg.g(), panel_bg.b(), 242);
        let time_text = ControlsPane::format_time(hover_time);

        egui::Area::new(egui::Id::unique("spark_timeline_preview"))
            .order(egui::Order::Tooltip)
            .fixed_pos(Pos2::new(popup_x, popup_y))
            .interactable(false)
            .show(ctx, |ui| {
                egui::Frame::new()
                    .fill(fill)
                    .corner_radius(CornerRadius::same(8))
                    .stroke(Stroke::new(1.5, border_col))
                    .inner_margin(Vec2::splat(pad))
                    .show(ui, |ui| {
                        ui.vertical_centered(|ui| {
                            ui.spacing_mut().item_spacing.y = 3.0;
                            if can_extract {
                                let (img_rect, _) =
                                    ui.allocate_exact_size(img_size, egui::Sense::hover());
                                ui.painter()
                                    .rect_filled(img_rect, CornerRadius::same(4), bg_dark());
                                if let Some(t) = tex {
                                    ui.painter().image(
                                        t.id(),
                                        img_rect,
                                        Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                                        Color32::WHITE,
                                    );
                                } else {
                                    ui.painter().text(
                                        img_rect.center(),
                                        egui::Align2::CENTER_CENTER,
                                        "…",
                                        egui::FontId::proportional(18.0),
                                        text_main(),
                                    );
                                }
                            }
                            ui.label(
                                RichText::new(time_text)
                                    .size(12.0)
                                    .strong()
                                    .color(time_col)
                                    .monospace(),
                            );
                            if let Some(ch_lbl) = chapter_label {
                                ui.label(
                                    RichText::new(ch_lbl)
                                        .size(10.5)
                                        .color(text_main()),
                                );
                            }
                        });
                    });
            });
    }
}

fn bucket_step(dur: f64) -> f64 {
    if dur <= 60.0 {
        1.0
    } else if dur <= 600.0 {
        2.0
    } else if dur <= 2400.0 {
        4.0
    } else {
        8.0
    }
}

fn is_audio_only(path: &Path) -> bool {
    matches!(
        crate::detect::detect_media_format(path),
        Some("MP3" | "FLAC" | "OGG" | "WAV" | "M4A" | "AAC" | "OPUS" | "WMA" | "MOD" | "XM" | "S3M" | "IT")
    )
}

fn extract_keyframe_ppm(path: &Path, target_sec: f64) -> Option<egui::ColorImage> {
    let path_str = path.to_str()?;
    let ss = format!("{:.2}", target_sec.max(0.0));
    let out = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-noaccurate_seek",
            "-ss",
            &ss,
            "-i",
            path_str,
            "-an",
            "-sn",
            "-dn",
            "-skip_frame",
            "nokey",
            "-frames:v",
            "1",
            "-vf",
            "scale=w=208:h=118:force_original_aspect_ratio=decrease",
            "-f",
            "image2pipe",
            "-vcodec",
            "ppm",
            "-",
        ])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    parse_ppm_p6(&out.stdout)
}

fn parse_ppm_p6(data: &[u8]) -> Option<egui::ColorImage> {
    if data.len() < 11 || &data[0..2] != b"P6" {
        return None;
    }
    let mut i = 2usize;

    let read_token = |buf: &[u8], idx: &mut usize| -> Option<usize> {
        while *idx < buf.len() {
            let b = buf[*idx];
            if b.is_ascii_whitespace() {
                *idx += 1;
            } else if b == b'#' {
                while *idx < buf.len() && buf[*idx] != b'\n' {
                    *idx += 1;
                }
            } else {
                break;
            }
        }
        let start = *idx;
        while *idx < buf.len() && buf[*idx].is_ascii_digit() {
            *idx += 1;
        }
        if *idx == start {
            return None;
        }
        let s = std::str::from_utf8(&buf[start..*idx]).ok()?;
        s.parse::<usize>().ok()
    };

    let w = read_token(data, &mut i)?;
    let h = read_token(data, &mut i)?;
    let maxval = read_token(data, &mut i)?;
    if maxval != 255 || w == 0 || h == 0 || w > 512 || h > 512 {
        return None;
    }
    // Skip single mandatory whitespace byte separating header and binary pixels
    if i >= data.len() || !data[i].is_ascii_whitespace() {
        return None;
    }
    i += 1;

    let rgb_len = w.checked_mul(h)?.checked_mul(3)?;
    let rgb = data.get(i..i.checked_add(rgb_len)?)?;
    let mut rgba = Vec::with_capacity(w * h * 4);
    for px in rgb.chunks_exact(3) {
        rgba.push(px[0]);
        rgba.push(px[1]);
        rgba.push(px[2]);
        rgba.push(255);
    }
    Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba))
}
