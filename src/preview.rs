use crate::controls::ControlsPane;
use crate::lang::LangManager;
use crate::skip;
use crate::{accent_cyan, accent_orange, accent_purple, bg_dark, bg_panel, text_main};
use eframe::egui::{
    self, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, TextureHandle, Vec2,
};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const PREVIEW_MAX_W: f32 = 208.0;
const PREVIEW_MAX_H: f32 = 118.0;
/// Maximum in-memory keyframe thumbnails retained for the currently loaded video.
/// Never written to disk; freed immediately when the video stops or changes.
const CACHE_CAPACITY: usize = 640;
/// Number of neighbor buckets queued per directional expansion batch while hovering.
const PREFETCH_BATCH: usize = 12;
/// How long after the last hover frame before pending on-demand prefetch pauses.
const HOVER_ACTIVE_TIMEOUT: Duration = Duration::from_millis(220);

struct PreviewRequest {
    path: PathBuf,
    bucket: u64,
    target_sec: f64,
    low_cpu: bool,
    ctx: egui::Context,
}

struct PreviewResult {
    path: PathBuf,
    bucket: u64,
    image: Option<egui::ColorImage>,
    from_stream: bool,
}

#[derive(Default)]
struct WorkerQueue {
    /// Highest priority: exact frame N currently under the pointer.
    primary: Option<PreviewRequest>,
    /// Directional expanding ring around N (N±1, N±2, ...).
    prefetch: VecDeque<PreviewRequest>,
    /// Currently decoding item (path, bucket).
    inflight: Option<(PathBuf, u64)>,
}

impl WorkerQueue {
    fn is_empty(&self) -> bool {
        self.primary.is_none() && self.prefetch.is_empty()
    }

    fn pop_next(&mut self) -> Option<PreviewRequest> {
        if let Some(req) = self.primary.take() {
            return Some(req);
        }
        self.prefetch.pop_front()
    }
}

struct StreamHandle {
    stop: Arc<AtomicBool>,
    child: Arc<Mutex<Option<Child>>>,
}

impl StreamHandle {
    fn cancel(&self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Ok(mut guard) = self.child.lock()
            && let Some(ref mut c) = *guard
        {
            let _ = c.kill();
        }
    }
}

/// Pure in-memory, non-blocking nearest-keyframe thumbnail previewer for the seek bar.
///
/// Lifetime strictly follows the loaded video (loading / playing / paused):
/// - On stop or video change, any active background stream is killed and all RAM textures are dropped.
/// - Zero disk cache is ever created.
///
/// Uses two complementary layers:
/// 1. One low-CPU single-pass `ffmpeg` stream (`-skip_frame nokey`) decoding the video once
///    straight into memory (eliminating per-frame process spawn overhead).
/// 2. An on-demand priority worker for instant frame `N`, then `N±1` and directional outward
///    neighbors while the pointer hovers areas the single-pass stream hasn't reached yet.
pub struct TimelinePreview {
    current_path: Option<PathBuf>,
    cache: HashMap<u64, TextureHandle>,
    failed_buckets: HashSet<u64>,
    active_bucket: Option<u64>,
    prev_hover_bucket: Option<u64>,
    /// -1 moving left, +1 moving right, 0 stationary.
    hover_dir: i8,
    hover_active_at: Option<Instant>,
    prefetch_ring_next: u64,
    prefetch_exhausted: bool,
    last_primary_req_bucket: Option<u64>,
    last_primary_req_at: Option<Instant>,
    worker_state: Arc<(Mutex<WorkerQueue>, Condvar)>,
    worker_tx: mpsc::Sender<PreviewResult>,
    worker_rx: mpsc::Receiver<PreviewResult>,
    worker_stop: Arc<AtomicBool>,
    stream_started_for: Option<PathBuf>,
    stream_handle: Option<StreamHandle>,
}

impl Drop for TimelinePreview {
    fn drop(&mut self) {
        self.cancel_stream();
        self.worker_stop.store(true, Ordering::Relaxed);
        let (_, cvar) = &*self.worker_state;
        cvar.notify_all();
    }
}

impl TimelinePreview {
    pub fn new() -> Self {
        let worker_state = Arc::new((Mutex::new(WorkerQueue::default()), Condvar::new()));
        let (worker_tx, worker_rx) = mpsc::channel::<PreviewResult>();
        let worker_stop = Arc::new(AtomicBool::new(false));

        let state_bg = Arc::clone(&worker_state);
        let stop_bg = Arc::clone(&worker_stop);
        let tx_bg = worker_tx.clone();
        std::thread::spawn(move || {
            let mut last_spawn: Option<Instant> = None;
            loop {
                let req = {
                    let (lock, cvar) = &*state_bg;
                    let Ok(mut guard) = lock.lock() else {
                        break;
                    };
                    while guard.is_empty() && !stop_bg.load(Ordering::Relaxed) {
                        match cvar.wait(guard) {
                            Ok(g) => guard = g,
                            Err(_) => return,
                        }
                    }
                    if stop_bg.load(Ordering::Relaxed) {
                        break;
                    }
                    let next = guard.pop_next();
                    if let Some(ref r) = next {
                        guard.inflight = Some((r.path.clone(), r.bucket));
                    }
                    next
                };
                let Some(req) = req else {
                    continue;
                };

                let min_gap = if req.low_cpu {
                    Duration::from_millis(55)
                } else {
                    Duration::from_millis(25)
                };
                if let Some(prev) = last_spawn {
                    let elapsed = prev.elapsed();
                    if elapsed < min_gap {
                        std::thread::sleep(min_gap - elapsed);
                    }
                }
                if stop_bg.load(Ordering::Relaxed) {
                    break;
                }

                // Yield immediately if a newer primary frame N arrived while waiting to prefetch.
                let active = if req.low_cpu {
                    if let Ok(mut guard) = state_bg.0.lock() {
                        if let Some(prio) = guard.primary.take() {
                            guard.prefetch.push_front(req);
                            guard.inflight = Some((prio.path.clone(), prio.bucket));
                            prio
                        } else {
                            req
                        }
                    } else {
                        break;
                    }
                } else {
                    req
                };

                last_spawn = Some(Instant::now());
                let img = extract_keyframe_ppm(&active.path, active.target_sec, active.low_cpu);
                let ctx = active.ctx;
                if let Ok(mut guard) = state_bg.0.lock() {
                    guard.inflight = None;
                }
                if tx_bg
                    .send(PreviewResult {
                        path: active.path,
                        bucket: active.bucket,
                        image: img,
                        from_stream: false,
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
            failed_buckets: HashSet::new(),
            active_bucket: None,
            prev_hover_bucket: None,
            hover_dir: 0,
            hover_active_at: None,
            prefetch_ring_next: 1,
            prefetch_exhausted: false,
            last_primary_req_bucket: None,
            last_primary_req_at: None,
            worker_state,
            worker_tx,
            worker_rx,
            worker_stop,
            stream_started_for: None,
            stream_handle: None,
        }
    }

    fn cancel_stream(&mut self) {
        if let Some(handle) = self.stream_handle.take() {
            handle.cancel();
        }
        self.stream_started_for = None;
    }

    fn maybe_start_stream(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        dur: f64,
        has_video: bool,
    ) {
        if !has_video || dur <= 0.5 || !path.is_file() || is_audio_only(path) {
            return;
        }
        if self.stream_started_for.as_deref() == Some(path) {
            return;
        }
        self.cancel_stream();
        self.stream_started_for = Some(path.to_path_buf());

        let step = bucket_step(dur);
        let max_frames = (dur / step).ceil().max(1.0).min(CACHE_CAPACITY as f64) as u64;
        let stop = Arc::new(AtomicBool::new(false));
        let child_slot = Arc::new(Mutex::new(None::<Child>));

        let stop_bg = Arc::clone(&stop);
        let child_bg = Arc::clone(&child_slot);
        let path_bg = path.to_path_buf();
        let tx_bg = self.worker_tx.clone();
        let ctx_bg = ctx.clone();

        let _ = std::thread::Builder::new()
            .name("spark-preview-stream".into())
            .spawn(move || {
                stream_keyframes_single_pass(
                    path_bg,
                    step,
                    max_frames,
                    stop_bg,
                    child_bg,
                    tx_bg,
                    ctx_bg,
                );
            });

        self.stream_handle = Some(StreamHandle {
            stop,
            child: child_slot,
        });
    }

    /// Synchronizes cache lifetime with the active video (loading / playing / paused),
    /// starts the single-pass in-memory keyframe stream once metadata is ready,
    /// pauses on-demand prefetch when the pointer leaves the seek bar, and uploads textures.
    pub fn sync(
        &mut self,
        ctx: &egui::Context,
        current_path: Option<&Path>,
        dur: f64,
        has_video: bool,
    ) {
        let next = current_path.map(Path::to_path_buf);
        if self.current_path != next {
            self.cancel_stream();
            self.current_path = next;
            self.cache.clear();
            self.failed_buckets.clear();
            self.active_bucket = None;
            self.prev_hover_bucket = None;
            self.hover_dir = 0;
            self.hover_active_at = None;
            self.prefetch_ring_next = 1;
            self.prefetch_exhausted = false;
            self.last_primary_req_bucket = None;
            self.last_primary_req_at = None;
            if let Ok(mut guard) = self.worker_state.0.lock() {
                guard.primary = None;
                guard.prefetch.clear();
            }
        }

        if let Some(p) = current_path {
            self.maybe_start_stream(ctx, p, dur, has_video);
        }

        if self
            .hover_active_at
            .is_some_and(|t| t.elapsed() > HOVER_ACTIVE_TIMEOUT)
        {
            self.hover_active_at = None;
            self.prefetch_ring_next = 1;
            self.prefetch_exhausted = false;
            if let Ok(mut guard) = self.worker_state.0.lock() {
                guard.prefetch.clear();
            }
        }

        while let Ok(res) = self.worker_rx.try_recv() {
            if self.current_path.as_deref() != Some(res.path.as_path()) {
                continue;
            }
            match res.image {
                Some(img) => {
                    // Never let the background stream overwrite an already cached on-demand frame.
                    if res.from_stream && self.cache.contains_key(&res.bucket) {
                        continue;
                    }
                    // When memory cap is reached, let stream stop evicting hot frames near the pointer.
                    if res.from_stream && self.cache.len() >= CACHE_CAPACITY {
                        continue;
                    }
                    let tex = ctx.load_texture(
                        format!("spark_tl_preview_{}", res.bucket),
                        img,
                        egui::TextureOptions::LINEAR,
                    );
                    self.insert_cached(res.bucket, tex);
                }
                None => {
                    if !res.from_stream {
                        self.failed_buckets.insert(res.bucket);
                    }
                }
            }
        }
    }

    /// Inserts a texture into cache, evicting the bucket farthest from the current pointer
    /// so `N`, `N-1`, `N+1`, and nearby frames stay pinned in memory.
    fn insert_cached(&mut self, bucket: u64, tex: TextureHandle) {
        self.cache.insert(bucket, tex);
        let center = self.active_bucket.unwrap_or(bucket);
        while self.cache.len() > CACHE_CAPACITY {
            let farthest = self
                .cache
                .keys()
                .copied()
                .filter(|&k| k != bucket)
                .max_by_key(|&k| k.abs_diff(center));
            if let Some(old) = farthest {
                self.cache.remove(&old);
            } else {
                break;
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

    #[allow(clippy::too_many_arguments)]
    fn collect_neighbor_batch(
        cache: &HashMap<u64, TextureHandle>,
        failed_buckets: &HashSet<u64>,
        prefetch_ring_next: &mut u64,
        prefetch_exhausted: &mut bool,
        hover_dir: i8,
        ctx: &egui::Context,
        path: &Path,
        center: u64,
        max_bucket: u64,
        step: f64,
        existing_in_queue: &HashSet<u64>,
        inflight_bucket: Option<u64>,
        budget: usize,
    ) -> Vec<PreviewRequest> {
        let mut batch = Vec::new();
        while batch.len() < budget {
            let d = *prefetch_ring_next;
            let has_left = d <= center;
            let has_right = center.saturating_add(d) <= max_bucket && d <= max_bucket;
            if !has_left && !has_right {
                *prefetch_exhausted = true;
                break;
            }
            *prefetch_ring_next = d.saturating_add(1);

            let left = if has_left { Some(center - d) } else { None };
            let right = if has_right {
                let r = center + d;
                if r <= max_bucket { Some(r) } else { None }
            } else {
                None
            };

            // Bias order toward the pointer's current sweep direction while always keeping N±1 immediate.
            let candidates: [Option<u64>; 2] = if hover_dir > 0 {
                [right, left]
            } else {
                [left, right]
            };
            for cand in candidates.into_iter().flatten() {
                if cache.contains_key(&cand)
                    || failed_buckets.contains(&cand)
                    || existing_in_queue.contains(&cand)
                    || inflight_bucket == Some(cand)
                {
                    continue;
                }
                batch.push(PreviewRequest {
                    path: path.to_path_buf(),
                    bucket: cand,
                    target_sec: (cand as f64) * step,
                    low_cpu: true,
                    ctx: ctx.clone(),
                });
                if batch.len() >= budget {
                    break;
                }
            }
        }
        batch
    }

    fn schedule_around(
        &mut self,
        ctx: &egui::Context,
        path: &Path,
        bucket: u64,
        max_bucket: u64,
        step: f64,
    ) {
        let center_changed = self.active_bucket != Some(bucket);
        if center_changed {
            if let Some(prev) = self.prev_hover_bucket {
                self.hover_dir = if bucket > prev {
                    1
                } else if bucket < prev {
                    -1
                } else {
                    0
                };
            }
            self.prev_hover_bucket = Some(bucket);
            self.active_bucket = Some(bucket);
            self.prefetch_ring_next = 1;
            self.prefetch_exhausted = false;
        }

        let need_primary =
            !self.cache.contains_key(&bucket) && !self.failed_buckets.contains(&bucket);
        let same_recent_primary = self.last_primary_req_bucket == Some(bucket)
            && self
                .last_primary_req_at
                .is_some_and(|t| t.elapsed() < Duration::from_millis(250));

        let (lock, cvar) = &*self.worker_state;
        let Ok(mut guard) = lock.lock() else {
            return;
        };

        let mut woke = false;
        let inflight_here = guard
            .inflight
            .as_ref()
            .filter(|(p, _)| p == path)
            .map(|(_, b)| *b);

        if need_primary && inflight_here != Some(bucket) && !same_recent_primary {
            self.last_primary_req_bucket = Some(bucket);
            self.last_primary_req_at = Some(Instant::now());
            guard.primary = Some(PreviewRequest {
                path: path.to_path_buf(),
                bucket,
                target_sec: (bucket as f64) * step,
                low_cpu: false,
                ctx: ctx.clone(),
            });
            woke = true;
        }

        if center_changed {
            guard.prefetch.clear();
        }

        let should_top_up = !self.prefetch_exhausted
            && (center_changed || guard.prefetch.len() < 4);
        if should_top_up {
            let queued_count = guard.prefetch.len() + usize::from(guard.primary.is_some());
            let room = CACHE_CAPACITY.saturating_sub(self.cache.len() + queued_count);
            if room == 0 && !center_changed {
                self.prefetch_exhausted = true;
            } else {
                let budget = if center_changed {
                    PREFETCH_BATCH
                } else {
                    PREFETCH_BATCH.min(room)
                };
                if budget > 0 {
                    let existing: HashSet<u64> =
                        guard.prefetch.iter().map(|r| r.bucket).collect();
                    let batch = Self::collect_neighbor_batch(
                        &self.cache,
                        &self.failed_buckets,
                        &mut self.prefetch_ring_next,
                        &mut self.prefetch_exhausted,
                        self.hover_dir,
                        ctx,
                        path,
                        bucket,
                        max_bucket,
                        step,
                        &existing,
                        inflight_here,
                        budget,
                    );
                    if !batch.is_empty() {
                        guard.prefetch.extend(batch);
                        woke = true;
                    }
                }
            }
        }

        if woke {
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
        let max_bucket = (dur / step).floor().max(0.0) as u64;
        let bucket = (hover_time / step).round().max(0.0).min(max_bucket as f64) as u64;
        let can_extract =
            has_video && current_path.is_some_and(|p| p.is_file() && !is_audio_only(p));

        if can_extract && let Some(path) = current_path {
            self.hover_active_at = Some(Instant::now());
            self.schedule_around(ctx, path, bucket, max_bucket, step);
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
            let scale = (PREVIEW_MAX_W / sz.x.max(1.0)).min(PREVIEW_MAX_H / sz.y.max(1.0));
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
    } else if dur <= 4800.0 {
        8.0
    } else {
        12.0
    }
}

fn is_audio_only(path: &Path) -> bool {
    matches!(
        crate::detect::detect_media_format(path),
        Some(
            "MP3"
                | "FLAC"
                | "OGG"
                | "WAV"
                | "M4A"
                | "AAC"
                | "OPUS"
                | "WMA"
                | "MOD"
                | "XM"
                | "S3M"
                | "IT"
        )
    )
}

/// Decodes keyframes for the entire video in a single low-CPU `ffmpeg` process,
/// streaming raw PPM P6 frames directly into memory without touching disk.
fn stream_keyframes_single_pass(
    path: PathBuf,
    step: f64,
    max_frames: u64,
    stop: Arc<AtomicBool>,
    child_slot: Arc<Mutex<Option<Child>>>,
    tx: mpsc::Sender<PreviewResult>,
    ctx: egui::Context,
) {
    let Some(path_str) = path.to_str() else {
        return;
    };
    let step_int = step.round().max(1.0) as u32;
    let vf = format!(
        "fps=1/{step_int}:start_time=0:round=near,scale=w=208:h=118:force_original_aspect_ratio=decrease"
    );

    let spawned = Command::new("ffmpeg")
        .args([
            "-hide_banner",
            "-loglevel",
            "error",
            "-nostdin",
            "-threads",
            "1",
            "-skip_frame",
            "nokey",
            "-i",
            path_str,
            "-an",
            "-sn",
            "-dn",
            "-vf",
            &vf,
            "-f",
            "image2pipe",
            "-vcodec",
            "ppm",
            "-",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn();

    let Ok(mut child) = spawned else {
        return;
    };
    let Some(mut stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return;
    };

    if let Ok(mut guard) = child_slot.lock() {
        if stop.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        *guard = Some(child);
    }

    let mut buf: Vec<u8> = Vec::with_capacity(128 * 1024);
    let mut bucket: u64 = 0;

    while !stop.load(Ordering::Relaxed) && bucket < max_frames {
        match read_next_ppm_frame(&mut stdout, &mut buf, &stop) {
            Some(img) => {
                if tx
                    .send(PreviewResult {
                        path: path.clone(),
                        bucket,
                        image: Some(img),
                        from_stream: true,
                    })
                    .is_err()
                {
                    break;
                }
                if bucket % 4 == 0 {
                    ctx.request_repaint();
                }
                bucket += 1;
                std::thread::sleep(Duration::from_millis(8));
            }
            None => break,
        }
    }
    ctx.request_repaint();

    if let Ok(mut guard) = child_slot.lock()
        && let Some(mut c) = guard.take()
    {
        let _ = c.kill();
        let _ = c.wait();
    }
}

fn read_next_ppm_frame(
    reader: &mut impl Read,
    buf: &mut Vec<u8>,
    stop: &AtomicBool,
) -> Option<egui::ColorImage> {
    let mut chunk = [0u8; 16 * 1024];

    loop {
        if stop.load(Ordering::Relaxed) {
            return None;
        }
        if let Some((w, h, header_end)) = parse_ppm_header(buf) {
            let rgb_len = w.checked_mul(h)?.checked_mul(3)?;
            let total_len = header_end.checked_add(rgb_len)?;
            if buf.len() >= total_len {
                let rgb = &buf[header_end..total_len];
                let mut rgba = Vec::with_capacity(w * h * 4);
                for px in rgb.chunks_exact(3) {
                    rgba.push(px[0]);
                    rgba.push(px[1]);
                    rgba.push(px[2]);
                    rgba.push(255);
                }
                buf.drain(..total_len);
                return Some(egui::ColorImage::from_rgba_unmultiplied([w, h], &rgba));
            }
        } else if buf.len() > 4096 && !buf.starts_with(b"P6") {
            return None;
        }

        match reader.read(&mut chunk) {
            Ok(0) => return None,
            Ok(n) => buf.extend_from_slice(&chunk[..n]),
            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(_) => return None,
        }
    }
}

fn extract_keyframe_ppm(path: &Path, target_sec: f64, low_cpu: bool) -> Option<egui::ColorImage> {
    let path_str = path.to_str()?;
    let ss = format!("{:.2}", target_sec.max(0.0));
    let mut cmd = Command::new("ffmpeg");
    cmd.args(["-hide_banner", "-loglevel", "error", "-nostdin"]);
    if low_cpu {
        cmd.args(["-threads", "1"]);
    }
    let out = cmd
        .args([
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

fn parse_ppm_header(data: &[u8]) -> Option<(usize, usize, usize)> {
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
    if i >= data.len() || !data[i].is_ascii_whitespace() {
        return None;
    }
    Some((w, h, i + 1))
}

fn parse_ppm_p6(data: &[u8]) -> Option<egui::ColorImage> {
    let (w, h, i) = parse_ppm_header(data)?;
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
