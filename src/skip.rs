use crate::controls::ControlsPane;
use crate::lang::LangManager;
use crate::{
    accent_cyan, accent_green, accent_orange, accent_purple, accent_red, bg_card, bg_dark,
    border_inactive, text_main, text_muted,
};
use eframe::egui::{self, Color32, CornerRadius, CursorIcon, Pos2, Rect, RichText, Stroke, Vec2};
use libmpv2::Mpv;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::Instant;

const SIG_IMG_W: usize = 16;
const SIG_IMG_H: usize = 9;
const SIG_IMG_LEN: usize = SIG_IMG_W * SIG_IMG_H; // 144 bytes per frame
const SIG_IMG_SEQ_MAX: usize = 3;
const SIG_IMG_STEP_SECS: f64 = 1.0;
const SIG_AUD_RATE: usize = 2000;
const SIG_AUD_WIN: usize = 500; // 0.25s per frame at 2000 Hz
const SIG_AUD_FRAME_SECS: f64 = SIG_AUD_WIN as f64 / SIG_AUD_RATE as f64;
const SIG_AUD_BANDS: usize = 4;
const SIG_AUD_MAX_SECS: f64 = 6.0;
const SCAN_STEP_SECS: f64 = 5.0;
const AUD_BAND_FREQS: [[f32; 2]; SIG_AUD_BANDS] = [
    [90.0, 140.0],
    [230.0, 320.0],
    [450.0, 570.0],
    [720.0, 860.0],
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ScopeTag {
    Similar,
    File,
    Folder,
}

impl ScopeTag {
    fn as_str(self) -> &'static str {
        match self {
            ScopeTag::Similar => "SIMILAR",
            ScopeTag::File => "FILE",
            ScopeTag::Folder => "FOLDER",
        }
    }

    fn from_str(s: &str) -> Option<Self> {
        match s {
            "SIMILAR" => Some(ScopeTag::Similar),
            "FILE" => Some(ScopeTag::File),
            "FOLDER" => Some(ScopeTag::Folder),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct SkipSignature {
    /// Offset (seconds) from `range.start` where `img` was sampled (avoids black fade-in frames).
    pub img_offset: f64,
    /// Duration (seconds) covered by `aud`.
    pub aud_dur: f64,
    /// 16×9 grayscale luma frame (empty if unavailable).
    pub img: Vec<u8>,
    /// Normalized 4-band log-energy sequence (`frames * 4` bytes, empty if silent/unavailable).
    pub aud: Vec<u8>,
    /// Canonical file key where this signature was captured.
    pub source_key: String,
}

impl SkipSignature {
    pub fn has_image(&self) -> bool {
        !self.img.is_empty() && self.img.len() % SIG_IMG_LEN == 0
    }

    pub fn image_frame_count(&self) -> usize {
        self.img.len() / SIG_IMG_LEN
    }

    pub fn first_image(&self) -> Option<&[u8]> {
        if self.has_image() {
            Some(&self.img[..SIG_IMG_LEN])
        } else {
            None
        }
    }

    pub fn has_audio(&self) -> bool {
        self.aud.len() >= SIG_AUD_BANDS * 4 && self.aud.len() % SIG_AUD_BANDS == 0
    }

    pub fn is_usable(&self) -> bool {
        self.has_image() || self.has_audio()
    }
}

#[derive(Clone, Debug)]
pub struct SkipRange {
    pub start: f64,
    pub end: f64,
    pub sig: Option<SkipSignature>,
}

struct SigCaptureResult {
    req_key: String,
    scope: ScopeTag,
    bucket_key: String,
    orig_start: f64,
    orig_end: f64,
    sig: Option<SkipSignature>,
}

enum ScanMsg {
    Matched {
        file_key: String,
        range_idx: usize,
        detected_start: f64,
        skip_len: f64,
    },
    Done {
        file_key: String,
    },
}

struct ScanJob {
    range_idx: usize,
    start: f64,
    end: f64,
    sig: SkipSignature,
    matched: bool,
    checked_up_to: usize,
}

#[derive(Clone, Copy)]
enum DragState {
    Handle {
        idx: usize,
        is_start: bool,
        grab_offset: f64,
    },
    Create {
        anchor_time: f64,
        current_time: f64,
        anchor_x: f32,
        moved: bool,
    },
}

pub struct SkipManager {
    pub open: bool,
    pub active: bool,
    per_file: HashMap<String, Vec<SkipRange>>,
    per_similar: HashMap<String, Vec<SkipRange>>,
    per_folder: HashMap<String, Vec<SkipRange>>,
    ref_durations: HashMap<String, f64>,
    /// Detected (start, skip_len) per canonical file_key and range index.
    detected: HashMap<String, HashMap<usize, (f64, f64)>>,
    dragging: Option<DragState>,
    pending_in_range: Option<usize>,
    pending_out_range: Option<usize>,
    saved_pos: Option<f64>,
    saved_was_paused: bool,
    saved_path: String,
    last_skip_at: Option<(String, Instant)>,
    last_target_path: String,
    last_preview_time: f64,
    last_preview_at: Option<Instant>,
    dirty: bool,
    // Background signature extraction
    sig_tx: mpsc::Sender<SigCaptureResult>,
    sig_rx: mpsc::Receiver<SigCaptureResult>,
    inflight_sigs: HashSet<String>,
    failed_sigs: HashSet<String>,
    // Background 5-second audio/video intro detector
    scan_tx: mpsc::Sender<ScanMsg>,
    scan_rx: mpsc::Receiver<ScanMsg>,
    scan_gen: Arc<AtomicU64>,
    last_scan_key: String,
    scanning_file: Option<String>,
}

fn cache_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME")
                .filter(|v| !v.is_empty())
                .map(|h| PathBuf::from(h).join(".cache"))
        })?;
    Some(base.join("sparkmpv").join("skips.sav"))
}

fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            _ => out.push(c),
        }
    }
    out
}

fn unescape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            match chars.next() {
                Some('t') => out.push('\t'),
                Some('n') => out.push('\n'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(other) => {
                    out.push('\\');
                    out.push(other);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn encode_hex(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(s: &str) -> Option<Vec<u8>> {
    if s.is_empty() {
        return Some(Vec::new());
    }
    if s.len() % 2 != 0 {
        return None;
    }
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let val = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(10 + c - b'a'),
            b'A'..=b'F' => Some(10 + c - b'A'),
            _ => None,
        }
    };
    for pair in bytes.chunks_exact(2) {
        out.push((val(pair[0])? << 4) | val(pair[1])?);
    }
    Some(out)
}

fn range_color(idx: usize) -> Color32 {
    match idx % 5 {
        0 => accent_orange(),
        1 => accent_purple(),
        2 => accent_cyan(),
        3 => accent_red(),
        _ => accent_green(),
    }
}

fn file_key(path: &Path) -> String {
    crate::detect::resolve_real_path(path)
        .to_string_lossy()
        .to_string()
}

fn similar_key(path: &Path) -> String {
    crate::SparkPlayerApp::extract_series_stem(path)
}

fn normalized_file_stem(path: &Path) -> String {
    let raw = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_lowercase();
    let cleaned: String = raw
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    cleaned.split_whitespace().collect::<Vec<&str>>().join(" ")
}

/// Builds a wildcard pattern directly from the output of `similar` (`extract_series_stem`).
fn similar_wildcard(path: &Path) -> String {
    let stem = similar_key(path);
    if stem.is_empty() {
        String::new()
    } else {
        format!("{stem}*")
    }
}

/// Case-insensitive glob matcher supporting `*` (0+ chars) and `?` (single char).
fn wildcard_matches(pattern: &str, text: &str) -> bool {
    let pat: Vec<char> = pattern.to_lowercase().chars().collect();
    let txt: Vec<char> = text.to_lowercase().chars().collect();
    let (mut pi, mut ti) = (0usize, 0usize);
    let mut star_idx: Option<usize> = None;
    let mut match_idx: usize = 0;

    while ti < txt.len() {
        if pi < pat.len() && (pat[pi] == '?' || pat[pi] == txt[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pat.len() && pat[pi] == '*' {
            star_idx = Some(pi);
            match_idx = ti;
            pi += 1;
        } else if let Some(si) = star_idx {
            pi = si + 1;
            match_idx += 1;
            ti = match_idx;
        } else {
            return false;
        }
    }
    while pi < pat.len() && pat[pi] == '*' {
        pi += 1;
    }
    pi == pat.len()
}

fn pattern_matches_path(pattern: &str, series_stem: &str, full_stem: &str) -> bool {
    if pattern.contains('*') || pattern.contains('?') {
        // Guard simple trailing-`*` patterns (e.g. `dark*`) on word boundaries so
        // short series titles match episodes without matching unrelated words (`darkness`).
        if let Some(prefix) = pattern.strip_suffix('*')
            && !prefix.is_empty()
            && !prefix.contains('*')
            && !prefix.contains('?')
        {
            let p_low = prefix.to_lowercase();
            let s_low = series_stem.to_lowercase();
            let f_low = full_stem.to_lowercase();
            let boundary_ok = |candidate: &str| {
                candidate
                    .strip_prefix(&p_low)
                    .is_some_and(|rest| rest.is_empty() || rest.starts_with(' '))
            };
            return boundary_ok(&s_low) || boundary_ok(&f_low);
        }
        wildcard_matches(pattern, full_stem) || wildcard_matches(pattern, series_stem)
    } else {
        pattern == series_stem || crate::SparkPlayerApp::is_similar_title(pattern, series_stem)
    }
}

fn folder_key(path: &Path) -> String {
    let real = crate::detect::resolve_real_path(path);
    real.parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_else(|| real.to_string_lossy().to_string())
}

// ---------------------------------------------------------------------------
// Audio + Video fingerprinting helpers (uses system `ffmpeg`, zero extra crates)
// ---------------------------------------------------------------------------

fn goertzel_mag(samples: &[f32], freq_hz: f32) -> f32 {
    let n = samples.len();
    if n < 2 {
        return 0.0;
    }
    let omega = 2.0 * std::f32::consts::PI * freq_hz / (SIG_AUD_RATE as f32);
    let coeff = 2.0 * omega.cos();
    let denom = (n - 1) as f32;
    let (mut s1, mut s2) = (0.0_f32, 0.0_f32);
    for (i, &x) in samples.iter().enumerate() {
        let w = 0.5 * (1.0 - (2.0 * std::f32::consts::PI * (i as f32) / denom).cos());
        let s0 = x * w + coeff * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    let power = (s1 * s1 + s2 * s2 - coeff * s1 * s2).max(0.0);
    power.sqrt() / (n as f32)
}

fn pcm_bytes_to_frames(bytes: &[u8], out_frames: &mut Vec<f32>) -> f32 {
    let mut max_rms = 0.0_f32;
    let frame_bytes = SIG_AUD_WIN * 2;
    let mut pos = 0usize;
    let mut buf = [0.0_f32; SIG_AUD_WIN];
    while pos + frame_bytes <= bytes.len() {
        let mut sum_sq = 0.0_f32;
        for (i, slot) in buf.iter_mut().enumerate() {
            let b0 = bytes[pos + i * 2];
            let b1 = bytes[pos + i * 2 + 1];
            let s = i16::from_le_bytes([b0, b1]) as f32 / 32768.0;
            *slot = s;
            sum_sq += s * s;
        }
        let rms = (sum_sq / (SIG_AUD_WIN as f32)).sqrt();
        if rms > max_rms {
            max_rms = rms;
        }
        for band in &AUD_BAND_FREQS {
            let e = 0.5 * (goertzel_mag(&buf, band[0]) + goertzel_mag(&buf, band[1]));
            out_frames.push((1.0 + e * 60.0).ln());
        }
        pos += frame_bytes;
    }
    max_rms
}

fn frame_stats_u8(data: &[u8]) -> (f32, f32) {
    if data.is_empty() {
        return (0.0, 0.0);
    }
    let n = data.len() as f32;
    let mean = data.iter().map(|&v| v as f32).sum::<f32>() / n;
    let var = data
        .iter()
        .map(|&v| {
            let d = v as f32 - mean;
            d * d
        })
        .sum::<f32>()
        / n;
    (mean, var.sqrt())
}

fn image_similarity(ref_img: &[u8], cand_img: &[u8]) -> f32 {
    if ref_img.len() != SIG_IMG_LEN || cand_img.len() != SIG_IMG_LEN {
        return 0.0;
    }
    let (mean_a, std_a) = frame_stats_u8(ref_img);
    let (mean_b, std_b) = frame_stats_u8(cand_img);
    if std_a < 6.0 && std_b < 6.0 {
        return if (mean_a - mean_b).abs() < 15.0 { 0.5 } else { 0.0 };
    }
    if std_a < 6.0 || std_b < 6.0 {
        return 0.0;
    }
    let mut dot = 0.0_f32;
    let mut l1 = 0.0_f32;
    for (&a, &b) in ref_img.iter().zip(cand_img.iter()) {
        let da = a as f32 - mean_a;
        let db = b as f32 - mean_b;
        dot += da * db;
        l1 += (da - db).abs();
    }
    let n = SIG_IMG_LEN as f32;
    let corr = (dot / (n * std_a * std_b)).clamp(0.0, 1.0);
    let l1_score = (1.0 - (l1 / (n * 64.0))).clamp(0.0, 1.0);
    0.65 * corr + 0.35 * l1_score
}

fn audio_similarity(ref_u8: &[u8], cand_f32: &[f32]) -> f32 {
    let n = ref_u8.len();
    if n < SIG_AUD_BANDS * 4 || cand_f32.len() != n {
        return 0.0;
    }
    let nf = n as f32;
    let mean_a = ref_u8.iter().map(|&v| v as f32).sum::<f32>() / nf;
    let mean_b = cand_f32.iter().sum::<f32>() / nf;
    let (mut dot, mut na, mut nb) = (0.0_f32, 0.0_f32, 0.0_f32);
    for (&a, &b) in ref_u8.iter().zip(cand_f32.iter()) {
        let da = a as f32 - mean_a;
        let db = b - mean_b;
        dot += da * db;
        na += da * da;
        nb += db * db;
    }
    if na < 1e-4 || nb < 1e-5 {
        return 0.0;
    }
    (dot / (na.sqrt() * nb.sqrt())).clamp(0.0, 1.0)
}

fn extract_image_frame(path: &Path, time_s: f64) -> Option<Vec<u8>> {
    let t = format!("{:.3}", time_s.max(0.0));
    let scale = format!("scale={SIG_IMG_W}:{SIG_IMG_H},format=gray");
    let out = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-ss",
            &t,
            "-i",
            &path.to_string_lossy(),
            "-an",
            "-frames:v",
            "1",
            "-vf",
            &scale,
            "-f",
            "rawvideo",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() < SIG_IMG_LEN {
        return None;
    }
    Some(out.stdout[..SIG_IMG_LEN].to_vec())
}

fn extract_audio_signature(path: &Path, start_s: f64, dur_s: f64) -> Option<Vec<u8>> {
    let t_start = format!("{:.3}", start_s.max(0.0));
    let t_dur = format!("{:.3}", dur_s.clamp(1.0, SIG_AUD_MAX_SECS));
    let rate = SIG_AUD_RATE.to_string();
    let out = Command::new("ffmpeg")
        .args([
            "-nostdin",
            "-loglevel",
            "error",
            "-ss",
            &t_start,
            "-t",
            &t_dur,
            "-i",
            &path.to_string_lossy(),
            "-vn",
            "-ac",
            "1",
            "-ar",
            &rate,
            "-f",
            "s16le",
            "pipe:1",
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .output()
        .ok()?;
    if !out.status.success() || out.stdout.len() < SIG_AUD_WIN * 2 * 4 {
        return None;
    }
    let mut frames = Vec::new();
    let max_rms = pcm_bytes_to_frames(&out.stdout, &mut frames);
    if max_rms < 0.002 || frames.len() < SIG_AUD_BANDS * 4 {
        return None;
    }
    let max_val = frames.iter().copied().fold(0.0_f32, f32::max);
    if max_val <= 1e-4 {
        return None;
    }
    let quantized: Vec<u8> = frames
        .iter()
        .map(|&v| ((v / max_val) * 255.0).clamp(0.0, 255.0) as u8)
        .collect();
    Some(quantized)
}

fn capture_signature(path: &Path, start: f64, end: f64) -> Option<SkipSignature> {
    let skip_len = (end - start).max(0.5);
    let max_off = (skip_len - 0.35).max(0.0);
    let mut chosen_img = Vec::new();
    let mut chosen_off = 0.0_f64;
    for off in [0.0_f64, 1.0, 2.0, 3.0] {
        if off > 0.0 && off >= max_off {
            break;
        }
        if let Some(frame) = extract_image_frame(path, start + off) {
            let (_, std) = frame_stats_u8(&frame);
            if std >= 8.0 {
                chosen_img = frame;
                chosen_off = off;
                break;
            }
            if chosen_img.is_empty() {
                chosen_img = frame;
                chosen_off = off;
            }
        } else {
            break;
        }
    }

    // Capture up to 2 follow-up frames (1s apart) to match a short image sequence
    if chosen_img.len() == SIG_IMG_LEN {
        for step in 1..SIG_IMG_SEQ_MAX {
            let off = chosen_off + (step as f64) * SIG_IMG_STEP_SECS;
            if off >= max_off {
                break;
            }
            if let Some(frame) = extract_image_frame(path, start + off) {
                chosen_img.extend_from_slice(&frame);
            } else {
                break;
            }
        }
    }

    let aud_dur = skip_len.clamp(1.0, SIG_AUD_MAX_SECS);
    let aud = if skip_len >= 1.0 {
        extract_audio_signature(path, start, aud_dur).unwrap_or_default()
    } else {
        Vec::new()
    };

    let sig = SkipSignature {
        img_offset: chosen_off,
        aud_dur,
        img: chosen_img,
        aud,
        source_key: file_key(path),
    };
    if sig.is_usable() { Some(sig) } else { None }
}

fn image_sequence_similarity(path: &Path, probe_t: f64, dur: f64, sig: &SkipSignature) -> f32 {
    let Some(first_ref) = sig.first_image() else {
        return 0.0;
    };
    let max_t = (dur - 0.1).max(0.0);
    let t0 = (probe_t + sig.img_offset).clamp(0.0, max_t);
    let Some(f0) = extract_image_frame(path, t0) else {
        return 0.0;
    };
    let s0 = image_similarity(first_ref, &f0);
    let count = sig.image_frame_count();
    if count <= 1 || s0 < 0.40 {
        return s0;
    }
    let mut sum = s0;
    let mut used = 1.0_f32;
    for step in 1..count {
        let ref_slice = &sig.img[step * SIG_IMG_LEN..(step + 1) * SIG_IMG_LEN];
        let ts = (t0 + (step as f64) * SIG_IMG_STEP_SECS).clamp(0.0, max_t);
        if let Some(fs) = extract_image_frame(path, ts) {
            sum += image_similarity(ref_slice, &fs);
            used += 1.0;
        }
    }
    sum / used
}

fn confirm_image_near(path: &Path, cand_t: f64, dur: f64, sig: &SkipSignature) -> (f64, f32) {
    let Some(first_ref) = sig.first_image() else {
        return (cand_t, 0.0);
    };
    let (_, ref_std) = frame_stats_u8(first_ref);
    if ref_std < 6.0 {
        return (cand_t, 0.5);
    }
    let mut best_t = cand_t;
    let mut best_score = 0.0_f32;
    for dt in [0.0_f64, -0.25, 0.25, -0.5, 0.5] {
        let probe_t = (cand_t + dt).clamp(0.0, (dur - 0.1).max(0.0));
        let score = image_sequence_similarity(path, probe_t, dur, sig);
        if score > best_score {
            best_score = score;
            best_t = probe_t;
        }
    }
    (best_t, best_score)
}

fn scan_video_every_5s(
    path: PathBuf,
    fk: String,
    dur: f64,
    mut jobs: Vec<ScanJob>,
    my_gen: u64,
    gen_ref: Arc<AtomicU64>,
    tx: mpsc::Sender<ScanMsg>,
) {
    let cancelled = || gen_ref.load(Ordering::Relaxed) != my_gen;

    // Pass 1: single fast streaming audio decode checked progressively in 5-second blocks
    let any_audio = jobs.iter().any(|j| j.sig.has_audio());
    if any_audio && !cancelled() {
        let rate = SIG_AUD_RATE.to_string();
        let spawned = Command::new("ffmpeg")
            .args([
                "-nostdin",
                "-loglevel",
                "error",
                "-i",
                &path.to_string_lossy(),
                "-vn",
                "-ac",
                "1",
                "-ar",
                &rate,
                "-f",
                "s16le",
                "pipe:1",
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();

        if let Ok(mut child) = spawned {
            if let Some(mut stdout) = child.stdout.take() {
                let chunk_bytes = (SCAN_STEP_SECS as usize) * SIG_AUD_RATE * 2;
                let mut chunk = vec![0u8; chunk_bytes];
                let mut carry: Vec<u8> = Vec::new();
                let mut frame_buf: Vec<f32> = Vec::new();
                let mut buf_base_frame: usize = 0;

                loop {
                    if cancelled() {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }

                    let mut filled = 0usize;
                    let mut eof = false;
                    while filled < chunk_bytes {
                        match stdout.read(&mut chunk[filled..chunk_bytes]) {
                            Ok(0) => {
                                eof = true;
                                break;
                            }
                            Ok(n) => filled += n,
                            Err(ref e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                            Err(_) => {
                                eof = true;
                                break;
                            }
                        }
                    }

                    if filled > 0 {
                        carry.extend_from_slice(&chunk[..filled]);
                        let frame_bytes = SIG_AUD_WIN * 2;
                        let usable = (carry.len() / frame_bytes) * frame_bytes;
                        if usable > 0 {
                            pcm_bytes_to_frames(&carry[..usable], &mut frame_buf);
                            carry.drain(..usable);
                        }
                    }

                    let total_abs_frames = buf_base_frame + (frame_buf.len() / SIG_AUD_BANDS);
                    for job in &mut jobs {
                        if job.matched || !job.sig.has_audio() {
                            continue;
                        }
                        let ref_floats = job.sig.aud.len();
                        let ref_frames = ref_floats / SIG_AUD_BANDS;
                        if total_abs_frames < job.checked_up_to + ref_frames {
                            continue;
                        }
                        let end_abs = total_abs_frames - ref_frames;
                        let mut best_score = 0.0_f32;
                        let mut best_frame = job.checked_up_to;

                        for abs_f in job.checked_up_to..=end_abs {
                            let rel_f = abs_f - buf_base_frame;
                            let start_i = rel_f * SIG_AUD_BANDS;
                            if start_i + ref_floats > frame_buf.len() {
                                break;
                            }
                            let score = audio_similarity(
                                &job.sig.aud,
                                &frame_buf[start_i..start_i + ref_floats],
                            );
                            if score > best_score {
                                best_score = score;
                                best_frame = abs_f;
                            }
                        }
                        job.checked_up_to = end_abs + 1;

                        if best_score >= 0.56 {
                            if cancelled() {
                                let _ = child.kill();
                                let _ = child.wait();
                                return;
                            }
                            let cand_t = best_frame as f64 * SIG_AUD_FRAME_SECS;
                            let (refined_t, img_score) =
                                confirm_image_near(&path, cand_t, dur, &job.sig);
                            let ref_has_real_img = job
                                .sig
                                .first_image()
                                .is_some_and(|f| frame_stats_u8(f).1 >= 6.0);
                            let accepted = if ref_has_real_img {
                                (best_score >= 0.58 && img_score >= 0.54)
                                    || (best_score >= 0.86 && img_score >= 0.40)
                            } else {
                                best_score >= 0.78
                            };
                            if accepted {
                                job.matched = true;
                                let _ = tx.send(ScanMsg::Matched {
                                    file_key: fk.clone(),
                                    range_idx: job.range_idx,
                                    detected_start: refined_t,
                                    skip_len: (job.end - job.start).max(0.5),
                                });
                            }
                        }
                    }

                    if jobs.iter().all(|j| j.matched) {
                        let _ = child.kill();
                        let _ = child.wait();
                        let _ = tx.send(ScanMsg::Done { file_key: fk });
                        return;
                    }

                    // Keep only enough trailing frames for unmatched audio jobs
                    let min_needed = jobs
                        .iter()
                        .filter(|j| !j.matched && j.sig.has_audio())
                        .map(|j| j.checked_up_to)
                        .min();
                    if let Some(keep_from) = min_needed
                        && keep_from > buf_base_frame + 40
                    {
                        let drop_frames = keep_from - buf_base_frame;
                        let drop_floats = drop_frames * SIG_AUD_BANDS;
                        if drop_floats < frame_buf.len() {
                            frame_buf.drain(..drop_floats);
                            buf_base_frame += drop_frames;
                        }
                    }

                    if eof {
                        break;
                    }
                }
            }
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    // Pass 2: image-sequence scan every 5 seconds from t = 0 for unmatched jobs with a non-flat reference frame
    let need_video: Vec<usize> = jobs
        .iter()
        .enumerate()
        .filter(|(_, j)| {
            !j.matched
                && j.sig
                    .first_image()
                    .is_some_and(|f| frame_stats_u8(f).1 >= 6.0)
        })
        .map(|(i, _)| i)
        .collect();

    if !need_video.is_empty() && !cancelled() {
        let mut t = 0.0_f64;
        while t < dur {
            if cancelled() {
                return;
            }
            for &ji in &need_video {
                if jobs[ji].matched {
                    continue;
                }
                let sig = &jobs[ji].sig;
                let score = image_sequence_similarity(&path, t, dur, sig);
                if score >= 0.76 {
                    // Refine around t in [-4.0 .. +4.0] step 0.5s
                    let mut best_t = t;
                    let mut best_score = score;
                    let r_start = (t - 4.0).max(0.0);
                    let r_end = (t + 4.0).min((dur - 0.1).max(0.0));
                    let mut rt = r_start;
                    while rt <= r_end {
                        if cancelled() {
                            return;
                        }
                        let rs = image_sequence_similarity(&path, rt, dur, sig);
                        if rs > best_score {
                            best_score = rs;
                            best_t = rt;
                        }
                        rt += 0.5;
                    }
                    jobs[ji].matched = true;
                    let skip_len = (jobs[ji].end - jobs[ji].start).max(0.5);
                    let _ = tx.send(ScanMsg::Matched {
                        file_key: fk.clone(),
                        range_idx: jobs[ji].range_idx,
                        detected_start: best_t,
                        skip_len,
                    });
                }
            }
            if need_video.iter().all(|&ji| jobs[ji].matched) {
                break;
            }
            t += SCAN_STEP_SECS;
        }
    }

    let _ = tx.send(ScanMsg::Done { file_key: fk });
}

impl SkipManager {
    pub fn load() -> Self {
        let (sig_tx, sig_rx) = mpsc::channel();
        let (scan_tx, scan_rx) = mpsc::channel();
        let mut mgr = Self {
            open: false,
            active: true,
            per_file: HashMap::new(),
            per_similar: HashMap::new(),
            per_folder: HashMap::new(),
            ref_durations: HashMap::new(),
            detected: HashMap::new(),
            dragging: None,
            pending_in_range: None,
            pending_out_range: None,
            saved_pos: None,
            saved_was_paused: false,
            saved_path: String::new(),
            last_skip_at: None,
            last_target_path: String::new(),
            last_preview_time: -1.0,
            last_preview_at: None,
            dirty: false,
            sig_tx,
            sig_rx,
            inflight_sigs: HashSet::new(),
            failed_sigs: HashSet::new(),
            scan_tx,
            scan_rx,
            scan_gen: Arc::new(AtomicU64::new(0)),
            last_scan_key: String::new(),
            scanning_file: None,
        };

        let Some(path) = cache_path() else {
            return mgr;
        };
        let Ok(content) = std::fs::read_to_string(path) else {
            return mgr;
        };

        // First pass: load ranges and settings
        let mut pending_sigs: Vec<(ScopeTag, String, f64, f64, SkipSignature)> = Vec::new();
        for line in content.lines() {
            let line = line.trim_end_matches(['\r', '\n']);
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let parts: Vec<&str> = line.split('\t').collect();
            match parts.as_slice() {
                ["ACTIVE", val] => {
                    mgr.active = matches!(*val, "1" | "true");
                }
                ["FILE", key, start_s, end_s] => {
                    if let (Ok(start), Ok(end)) = (start_s.parse::<f64>(), end_s.parse::<f64>())
                        && end > start + 0.25
                        && start >= 0.0
                    {
                        mgr.per_file
                            .entry(unescape_field(key))
                            .or_default()
                            .push(SkipRange {
                                start,
                                end,
                                sig: None,
                            });
                    }
                }
                ["SIMILAR", key, start_s, end_s] => {
                    if let (Ok(start), Ok(end)) = (start_s.parse::<f64>(), end_s.parse::<f64>())
                        && end > start + 0.25
                        && start >= 0.0
                    {
                        mgr.per_similar
                            .entry(unescape_field(key))
                            .or_default()
                            .push(SkipRange {
                                start,
                                end,
                                sig: None,
                            });
                    }
                }
                ["FOLDER", key, start_s, end_s] => {
                    if let (Ok(start), Ok(end)) = (start_s.parse::<f64>(), end_s.parse::<f64>())
                        && end > start + 0.25
                        && start >= 0.0
                    {
                        mgr.per_folder
                            .entry(unescape_field(key))
                            .or_default()
                            .push(SkipRange {
                                start,
                                end,
                                sig: None,
                            });
                    }
                }
                ["SIMDUR", key, dur_s] => {
                    if let Ok(d) = dur_s.parse::<f64>()
                        && d > 0.5
                    {
                        mgr.ref_durations.insert(unescape_field(key), d);
                    }
                }
                [
                    "SIG",
                    scope_s,
                    key,
                    start_s,
                    end_s,
                    img_off_s,
                    aud_dur_s,
                    img_hex,
                    aud_hex,
                    source_key,
                ] => {
                    if let (
                        Some(scope),
                        Ok(start),
                        Ok(end),
                        Ok(img_offset),
                        Ok(aud_dur),
                        Some(img),
                        Some(aud),
                    ) = (
                        ScopeTag::from_str(scope_s),
                        start_s.parse::<f64>(),
                        end_s.parse::<f64>(),
                        img_off_s.parse::<f64>(),
                        aud_dur_s.parse::<f64>(),
                        decode_hex(img_hex),
                        decode_hex(aud_hex),
                    ) {
                        let sig = SkipSignature {
                            img_offset,
                            aud_dur,
                            img,
                            aud,
                            source_key: unescape_field(source_key),
                        };
                        if sig.is_usable() {
                            pending_sigs.push((scope, unescape_field(key), start, end, sig));
                        }
                    }
                }
                _ => {}
            }
        }

        // Attach saved audio/video signatures to their matching ranges
        for (scope, key, start, end, sig) in pending_sigs {
            let map = match scope {
                ScopeTag::Similar => &mut mgr.per_similar,
                ScopeTag::File => &mut mgr.per_file,
                ScopeTag::Folder => &mut mgr.per_folder,
            };
            if let Some(list) = map.get_mut(&key)
                && let Some(r) = list
                    .iter_mut()
                    .find(|r| (r.start - start).abs() < 0.05 && (r.end - end).abs() < 0.05)
            {
                r.sig = Some(sig);
            }
        }

        for v in mgr.per_file.values_mut() {
            v.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        }
        for v in mgr.per_similar.values_mut() {
            v.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        }
        for v in mgr.per_folder.values_mut() {
            v.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
        }

        mgr
    }

    pub fn save(&mut self) {
        let Some(path) = cache_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let mut out = String::new();
        out.push_str(&format!("ACTIVE\t{}\n", if self.active { "1" } else { "0" }));

        let write_bucket = |out: &mut String, scope: ScopeTag, map: &HashMap<String, Vec<SkipRange>>| {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort();
            for k in keys {
                if let Some(ranges) = map.get(k) {
                    let ek = escape_field(k);
                    for r in ranges {
                        out.push_str(&format!(
                            "{}\t{}\t{:.3}\t{:.3}\n",
                            scope.as_str(),
                            ek,
                            r.start,
                            r.end
                        ));
                        if let Some(ref sig) = r.sig
                            && sig.is_usable()
                        {
                            out.push_str(&format!(
                                "SIG\t{}\t{}\t{:.3}\t{:.3}\t{:.2}\t{:.2}\t{}\t{}\t{}\n",
                                scope.as_str(),
                                ek,
                                r.start,
                                r.end,
                                sig.img_offset,
                                sig.aud_dur,
                                encode_hex(&sig.img),
                                encode_hex(&sig.aud),
                                escape_field(&sig.source_key),
                            ));
                        }
                    }
                }
            }
        };

        write_bucket(&mut out, ScopeTag::File, &self.per_file);
        write_bucket(&mut out, ScopeTag::Similar, &self.per_similar);
        write_bucket(&mut out, ScopeTag::Folder, &self.per_folder);

        let mut dur_keys: Vec<&String> = self.ref_durations.keys().collect();
        dur_keys.sort();
        for k in dur_keys {
            if let Some(&d) = self.ref_durations.get(k)
                && d > 0.5
            {
                out.push_str(&format!("SIMDUR\t{}\t{:.3}\n", escape_field(k), d));
            }
        }

        let _ = std::fs::write(path, out);
        self.dirty = false;
    }

    pub fn reset_skip_guard(&mut self) {
        self.last_skip_at = None;
    }

    pub fn cancel_scan(&mut self) {
        self.scan_gen.fetch_add(1, Ordering::Relaxed);
        self.last_scan_key.clear();
        self.scanning_file = None;
    }

    pub fn is_scanning(&self, path: Option<&Path>) -> bool {
        let Some(p) = path else {
            return false;
        };
        self.scanning_file.as_deref() == Some(file_key(p).as_str())
    }

    fn request_sig_capture(
        &mut self,
        path: &Path,
        scope: ScopeTag,
        bucket_key: &str,
        start: f64,
        end: f64,
    ) {
        let req_key = format!(
            "{}|{}|{:.2}|{:.2}|{}",
            scope.as_str(),
            bucket_key,
            start,
            end,
            file_key(path)
        );
        if self.inflight_sigs.contains(&req_key) || self.failed_sigs.contains(&req_key) {
            return;
        }
        self.inflight_sigs.insert(req_key.clone());
        let tx = self.sig_tx.clone();
        let path_buf = path.to_path_buf();
        let bkey = bucket_key.to_string();
        std::thread::spawn(move || {
            let sig = capture_signature(&path_buf, start, end);
            let _ = tx.send(SigCaptureResult {
                req_key,
                scope,
                bucket_key: bkey,
                orig_start: start,
                orig_end: end,
                sig,
            });
        });
    }

    /// Polls background signature capture & 5s detection results, and launches a scan when needed.
    pub fn sync_background(&mut self, path: Option<&Path>, dur: f64) {
        // 1. Drain captured reference signatures
        let mut need_save = false;
        while let Ok(res) = self.sig_rx.try_recv() {
            self.inflight_sigs.remove(&res.req_key);
            if let Some(sig) = res.sig {
                let map = match res.scope {
                    ScopeTag::Similar => &mut self.per_similar,
                    ScopeTag::File => &mut self.per_file,
                    ScopeTag::Folder => &mut self.per_folder,
                };
                if let Some(list) = map.get_mut(&res.bucket_key)
                    && let Some(r) = list.iter_mut().find(|r| {
                        (r.start - res.orig_start).abs() < 0.05
                            && (r.end - res.orig_end).abs() < 0.05
                    })
                {
                    r.sig = Some(sig);
                    need_save = true;
                    // Force re-scan for other episodes now that signature is available
                    self.last_scan_key.clear();
                }
            } else {
                self.failed_sigs.insert(res.req_key);
            }
        }
        if need_save {
            self.dirty = true;
            self.save();
        }

        // 2. Drain 5-second audio/video scan matches
        while let Ok(msg) = self.scan_rx.try_recv() {
            match msg {
                ScanMsg::Matched {
                    file_key: fk,
                    range_idx,
                    detected_start,
                    skip_len,
                } => {
                    self.detected
                        .entry(fk)
                        .or_default()
                        .insert(range_idx, (detected_start, skip_len));
                }
                ScanMsg::Done { file_key: fk } => {
                    if self.scanning_file.as_deref() == Some(fk.as_str()) {
                        self.scanning_file = None;
                    }
                }
            }
        }

        // 3. Ensure active video has signatures (upgrade legacy rules) & active 5s scan running
        let Some(p) = path else {
            if self.scanning_file.is_some() {
                self.cancel_scan();
            }
            return;
        };

        if !self.active || self.open || dur <= 0.5 {
            if self.scanning_file.is_some() {
                self.cancel_scan();
            }
            return;
        }

        let Some((scope, bkey)) = self.find_bucket_readonly(p) else {
            return;
        };
        let fk = file_key(p);
        let snapshot: Vec<SkipRange> = self
            .bucket_list(scope, &bkey)
            .cloned()
            .unwrap_or_default();
        if snapshot.is_empty() {
            return;
        }

        // Auto-capture missing signatures from the currently playing file (for legacy rules)
        for r in &snapshot {
            if r.sig.is_none() && r.end <= dur + 2.0 {
                self.request_sig_capture(p, scope, &bkey, r.start, r.end);
            }
        }

        // Build scan jobs for ranges with a usable signature that are NOT already matched on this file
        let mut jobs = Vec::new();
        let mut key_parts = format!("{fk}|{bkey}|{}", snapshot.len());
        for (i, r) in snapshot.iter().enumerate() {
            let has_sig = r.sig.as_ref().is_some_and(SkipSignature::is_usable);
            let is_ref_file = r
                .sig
                .as_ref()
                .is_some_and(|s| s.source_key == fk);
            key_parts.push_str(&format!(
                "|{:.2}:{:.2}:{}",
                r.start,
                r.end,
                if has_sig { 1 } else { 0 }
            ));
            if let Some(ref sig) = r.sig
                && sig.is_usable()
                && !is_ref_file
            {
                let already_found = self
                    .detected
                    .get(&fk)
                    .is_some_and(|m| m.contains_key(&i));
                if !already_found {
                    jobs.push(ScanJob {
                        range_idx: i,
                        start: r.start,
                        end: r.end,
                        sig: sig.clone(),
                        matched: false,
                        checked_up_to: 0,
                    });
                }
            }
        }

        if jobs.is_empty() || self.last_scan_key == key_parts {
            return;
        }

        self.last_scan_key = key_parts;
        let my_gen = self.scan_gen.fetch_add(1, Ordering::Relaxed) + 1;
        self.scanning_file = Some(fk.clone());
        let gen_ref = Arc::clone(&self.scan_gen);
        let tx = self.scan_tx.clone();
        let path_buf = p.to_path_buf();
        std::thread::spawn(move || {
            scan_video_every_5s(path_buf, fk, dur, jobs, my_gen, gen_ref, tx);
        });
    }

    pub fn toggle_open(
        &mut self,
        current_path: Option<&Path>,
        mpv: &Mpv,
        is_paused: &mut bool,
    ) {
        if !self.open {
            self.open = true;
            self.dragging = None;
            self.pending_in_range = None;
            self.pending_out_range = None;

            if let Some(p) = current_path {
                let fk = file_key(p);
                self.last_target_path = fk.clone();
                self.saved_path = fk.clone();
                self.saved_pos = mpv.get_property::<f64>("time-pos").ok();
                self.saved_was_paused = *is_paused;

                // Pause video while editing skip ranges
                let _ = mpv.set_property("pause", true);
                *is_paused = true;
            } else {
                self.saved_pos = None;
                self.saved_path.clear();
            }
        } else {
            self.close(current_path, mpv, is_paused);
        }
    }

    pub fn close(
        &mut self,
        current_path: Option<&Path>,
        mpv: &Mpv,
        is_paused: &mut bool,
    ) {
        if !self.open {
            return;
        }
        self.open = false;
        self.dragging = None;
        self.pending_in_range = None;
        self.pending_out_range = None;
        if self.dirty {
            self.save();
        }
        if let Some(p) = current_path
            && file_key(p) == self.saved_path
        {
            if let Some(pos) = self.saved_pos {
                let _ = mpv.set_property("time-pos", pos);
            }
            let _ = mpv.set_property("pause", self.saved_was_paused);
            *is_paused = self.saved_was_paused;
        }
        self.saved_pos = None;
    }

    fn find_similar_key(&self, path: &Path) -> Option<String> {
        let stem = similar_key(path);
        let full_stem = normalized_file_stem(path);
        if stem.is_empty() && full_stem.is_empty() {
            return None;
        }
        let wild = similar_wildcard(path);
        if !wild.is_empty() && self.per_similar.get(&wild).is_some_and(|v| !v.is_empty()) {
            return Some(wild);
        }
        if !stem.is_empty() && self.per_similar.get(&stem).is_some_and(|v| !v.is_empty()) {
            return Some(stem);
        }
        let mut keys: Vec<&String> = self.per_similar.keys().collect();
        keys.sort();
        for k in keys {
            if self.per_similar.get(k).is_some_and(|v| !v.is_empty())
                && pattern_matches_path(k, &stem, &full_stem)
            {
                return Some(k.clone());
            }
        }
        None
    }

    fn find_bucket_readonly(&self, path: &Path) -> Option<(ScopeTag, String)> {
        if let Some(sk) = self.find_similar_key(path) {
            return Some((ScopeTag::Similar, sk));
        }
        let fk = file_key(path);
        if self.per_file.get(&fk).is_some_and(|v| !v.is_empty()) {
            return Some((ScopeTag::File, fk));
        }
        let dk = folder_key(path);
        if self.per_folder.get(&dk).is_some_and(|v| !v.is_empty()) {
            return Some((ScopeTag::Folder, dk));
        }
        None
    }

    fn bucket_list(&self, scope: ScopeTag, key: &str) -> Option<&Vec<SkipRange>> {
        match scope {
            ScopeTag::Similar => self.per_similar.get(key),
            ScopeTag::File => self.per_file.get(key),
            ScopeTag::Folder => self.per_folder.get(key),
        }
    }

    /// Ranges used for seekbar rendering (prefers detected audio/video positions on each episode).
    pub fn effective_ranges(&self, path: Option<&Path>) -> Vec<(f64, f64)> {
        let Some(p) = path else {
            return Vec::new();
        };
        let Some((scope, key)) = self.find_bucket_readonly(p) else {
            return Vec::new();
        };
        let Some(list) = self.bucket_list(scope, &key) else {
            return Vec::new();
        };
        let fk = file_key(p);
        let det_map = self.detected.get(&fk);
        list.iter()
            .enumerate()
            .filter_map(|(i, r)| {
                if let Some(m) = det_map
                    && let Some(&(ds, len)) = m.get(&i)
                {
                    return Some((ds, ds + len));
                }
                if let Some(ref sig) = r.sig
                    && sig.is_usable()
                    && sig.source_key != fk
                {
                    // Waiting for 5s audio/video detection on this different episode
                    return None;
                }
                Some((r.start, r.end))
            })
            .collect()
    }

    pub fn has_ranges(&self, path: Option<&Path>) -> bool {
        path.and_then(|p| self.find_bucket_readonly(p)).is_some()
    }

    /// Returns a saved reference video duration for the matched skip rule (if any).
    pub fn reference_duration(&self, path: Option<&Path>) -> f64 {
        let Some(p) = path else {
            return 0.0;
        };
        if let Some(sk) = self.find_similar_key(p)
            && let Some(&d) = self.ref_durations.get(&sk)
            && d > 0.5
        {
            return d;
        }
        let fk = file_key(p);
        if let Some(&d) = self.ref_durations.get(&fk)
            && d > 0.5
        {
            return d;
        }
        let dk = folder_key(p);
        if let Some(&d) = self.ref_durations.get(&dk)
            && d > 0.5
        {
            return d;
        }
        0.0
    }

    /// Pure read-only check used before `loadfile` (does not arm `last_skip_at`).
    pub fn peek_autoskip(&self, path: &Path, pos: f64, dur: f64) -> Option<f64> {
        if !self.active || self.open || dur <= 0.5 {
            return None;
        }
        let ranges = self.effective_ranges(Some(path));
        if ranges.is_empty() {
            return None;
        }
        let pos = pos.max(0.0);
        for (start, end) in ranges {
            if end - start < 0.5 {
                continue;
            }
            let end_clamped = end.min(dur);
            if pos >= (start - 0.15).max(0.0) && pos < (end_clamped - 0.35) {
                let target = if end_clamped >= dur - 0.4 {
                    dur
                } else {
                    end_clamped
                };
                return Some(target);
            }
        }
        None
    }

    /// Returns `Some(target_pos)` when playback is currently inside an active (or detected) skip range.
    pub fn check_autoskip(&mut self, path: &Path, pos: f64, dur: f64) -> Option<f64> {
        if !self.active || self.open || dur <= 0.5 {
            return None;
        }
        let ranges = self.effective_ranges(Some(path));
        if ranges.is_empty() {
            return None;
        }
        let pos = pos.max(0.0);
        let pkey = file_key(path);
        for (start, end) in ranges {
            if end - start < 0.5 {
                continue;
            }
            let end_clamped = end.min(dur);
            if pos >= (start - 0.15).max(0.0) && pos < (end_clamped - 0.35) {
                let guard_key = format!("{}|{:.1}|{:.1}", pkey, start, end_clamped);
                if let Some((ref last_k, last_t)) = self.last_skip_at
                    && last_k == &guard_key
                    && last_t.elapsed().as_millis() < 600
                {
                    return None;
                }
                self.last_skip_at = Some((guard_key, Instant::now()));
                let target = if end_clamped >= dur - 0.4 {
                    dur
                } else {
                    end_clamped
                };
                return Some(target);
            }
        }
        None
    }

    /// Transparently resolves the shared wildcard Similar bucket derived from
    /// `extract_series_stem`, upgrading legacy plain keys and promoting legacy
    /// per-file entries automatically when editing.
    fn current_map_and_key(&mut self, path: &Path) -> (&mut HashMap<String, Vec<SkipRange>>, String) {
        if let Some(sk) = self.find_similar_key(path) {
            if !sk.contains('*') && !sk.contains('?') && !sk.is_empty() {
                let upgraded = format!("{sk}*");
                if let Some(legacy) = self.per_similar.remove(&sk) {
                    let entry = self.per_similar.entry(upgraded.clone()).or_default();
                    entry.extend(legacy);
                    entry.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
                    self.dirty = true;
                }
                return (&mut self.per_similar, upgraded);
            }
            return (&mut self.per_similar, sk);
        }
        let wild = similar_wildcard(path);
        let fk = file_key(path);
        if !wild.is_empty() {
            if let Some(legacy) = self.per_file.remove(&fk)
                && !legacy.is_empty()
            {
                let entry = self.per_similar.entry(wild.clone()).or_default();
                entry.extend(legacy);
                entry.sort_by(|a, b| a.start.partial_cmp(&b.start).unwrap_or(std::cmp::Ordering::Equal));
                self.dirty = true;
            }
            return (&mut self.per_similar, wild);
        }
        (&mut self.per_file, fk)
    }

    fn current_scope_and_key(&mut self, path: &Path) -> (ScopeTag, String) {
        if let Some(sk) = self.find_similar_key(path) {
            if !sk.contains('*') && !sk.contains('?') && !sk.is_empty() {
                return (ScopeTag::Similar, format!("{sk}*"));
            }
            return (ScopeTag::Similar, sk);
        }
        let wild = similar_wildcard(path);
        if !wild.is_empty() {
            (ScopeTag::Similar, wild)
        } else {
            (ScopeTag::File, file_key(path))
        }
    }

    fn seek_preview_throttled(&mut self, mpv: &Mpv, t: f64, force: bool) -> bool {
        let now = Instant::now();
        let time_moved = (t - self.last_preview_time).abs() >= 0.08;
        let cooled_down = self
            .last_preview_at
            .is_none_or(|prev| now.duration_since(prev).as_millis() >= 40);
        if force || (time_moved && cooled_down) {
            let _ = mpv.command("seek", &[&t.to_string(), "absolute+exact"]);
            self.last_preview_time = t;
            self.last_preview_at = Some(now);
            true
        } else {
            false
        }
    }

    fn invalidate_detection(&mut self) {
        self.detected.clear();
        self.cancel_scan();
    }

    fn add_range(&mut self, path: &Path, start: f64, end: f64, dur: f64) -> Option<usize> {
        let max_d = dur.max(1.0);
        let s = start.clamp(0.0, max_d);
        let e = end.clamp(0.0, max_d);
        let (a, b) = if e >= s { (s, e) } else { (e, s) };
        if b - a < 0.5 {
            return None;
        }
        let (key, idx) = {
            let (map, key) = self.current_map_and_key(path);
            let list = map.entry(key.clone()).or_default();
            list.push(SkipRange {
                start: a,
                end: b,
                sig: None,
            });
            (key, list.len() - 1)
        };
        if dur > 0.5 {
            self.ref_durations.insert(key, dur);
        }
        let (scope, bkey) = self.current_scope_and_key(path);
        self.request_sig_capture(path, scope, &bkey, a, b);
        self.invalidate_detection();
        self.dirty = true;
        Some(idx)
    }

    fn sort_ranges(&mut self, path: &Path) {
        let (map, key) = self.current_map_and_key(path);
        if let Some(list) = map.get_mut(&key) {
            list.sort_by(|x, y| x.start.partial_cmp(&y.start).unwrap_or(std::cmp::Ordering::Equal));
        }
    }

    /// Bottom-docked overlay positioned over the lower area of the video so the live frame
    /// remains visible above it while dragging/creating ranges.
    pub fn ui(
        &mut self,
        ui: &mut egui::Ui,
        video_rect: Rect,
        mpv: &Mpv,
        is_paused: &mut bool,
        current_path: Option<&Path>,
        bottom_offset: f32,
        lang: &LangManager,
    ) -> Option<f64> {
        if !self.open {
            return None;
        }

        let mut seek_preview: Option<f64> = None;
        let mut request_close = false;

        let panel_w = (video_rect.width() - 28.0).clamp(360.0, 780.0);
        let panel_h_est = 216.0_f32;
        let anchor_x = video_rect.center().x - panel_w * 0.5;
        let anchor_y = (video_rect.bottom() - bottom_offset - panel_h_est).max(video_rect.top() + 8.0);

        egui::Area::new(egui::Id::unique("skip_bottom_dock"))
            .order(egui::Order::Foreground)
            .fixed_pos(Pos2::new(anchor_x, anchor_y))
            .show(ui.ctx(), |ui| {
                ui.set_min_width(panel_w);
                ui.set_max_width(panel_w);

                egui::Frame::new()
                    .fill(Color32::from_rgba_unmultiplied(20, 22, 32, 232))
                    .stroke(Stroke::new(1.5, accent_orange().linear_multiply(0.85)))
                    .corner_radius(CornerRadius::same(10))
                    .inner_margin(Vec2::new(14.0, 10.0))
                    .show(ui, |ui| {
                        // Compact Header: Skip title | wildcard pattern | Saved pos return | Active/Inactive radio | Close
                        ui.horizontal(|ui| {
                            ui.label(
                                RichText::new(format!("⏭ {}", lang.entry("Skip").label))
                                    .size(13.5)
                                    .color(accent_orange())
                                    .strong(),
                            );
                            if let Some(path) = current_path {
                                let pat = self
                                    .find_similar_key(path)
                                    .unwrap_or_else(|| similar_wildcard(path));
                                if !pat.is_empty() {
                                    ui.label(
                                        RichText::new(pat)
                                            .size(10.5)
                                            .color(text_muted())
                                            .monospace(),
                                    );
                                }
                            }

                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                                if ui
                                    .button(
                                        RichText::new("✕")
                                            .size(12.0)
                                            .color(accent_cyan())
                                            .strong(),
                                    )
                                    .on_hover_text(lang.entry("Close").label)
                                    .clicked()
                                {
                                    request_close = true;
                                }

                                let state_lbl = if self.active {
                                    lang.entry("Active").label
                                } else {
                                    lang.entry("Inactive").label
                                };
                                let radio_col = if self.active {
                                    accent_green()
                                } else {
                                    text_muted()
                                };
                                if ui
                                    .radio(
                                        self.active,
                                        RichText::new(state_lbl).size(11.5).color(radio_col).strong(),
                                    )
                                    .on_hover_text(lang.entry("Enable or disable auto-skip").label)
                                    .clicked()
                                {
                                    self.active = !self.active;
                                    self.dirty = true;
                                    self.save();
                                }

                                if let Some(sp) = self.saved_pos {
                                    if ui
                                        .button(
                                            RichText::new(format!("↩ {}", ControlsPane::format_time(sp)))
                                                .size(10.5)
                                                .color(accent_cyan())
                                                .monospace(),
                                        )
                                        .on_hover_text(lang.entry("Return to playback position").label)
                                        .clicked()
                                    {
                                        let _ = mpv.set_property("time-pos", sp);
                                        seek_preview = Some(sp);
                                    }
                                }
                            });
                        });

                        let Some(path) = current_path else {
                            ui.add_space(10.0);
                            ui.vertical_centered(|ui| {
                                ui.label(
                                    RichText::new(lang.entry("No video playing").label)
                                        .size(12.0)
                                        .color(text_muted()),
                                );
                            });
                            return;
                        };

                        let pk = file_key(path);
                        if self.last_target_path != pk {
                            self.last_target_path = pk.clone();
                            self.dragging = None;
                            self.pending_in_range = None;
                            self.pending_out_range = None;
                        }

                        let pos: f64 = mpv.get_property("time-pos").unwrap_or(0.0).max(0.0);
                        let dur: f64 = mpv.get_property("duration").unwrap_or(0.0).max(0.0);
                        if dur > 0.5
                            && let Some(sk) = self.find_similar_key(path)
                        {
                            let needs_update = self
                                .ref_durations
                                .get(&sk)
                                .is_none_or(|&prev| (prev - dur).abs() > 1.0);
                            if needs_update {
                                self.ref_durations.insert(sk, dur);
                                self.dirty = true;
                            }
                        }

                        ui.add_space(6.0);

                        // Interactive Timeline Bar: drag start/end handles to trim, drag anywhere else to create (or click to preview)
                        let timeline_h = 38.0_f32;
                        let (tl_rect, tl_resp) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), timeline_h),
                            egui::Sense::click_and_drag(),
                        );

                        let track_rect = Rect::from_min_max(
                            Pos2::new(tl_rect.left() + 4.0, tl_rect.top() + 7.0),
                            Pos2::new(tl_rect.right() - 4.0, tl_rect.bottom() - 5.0),
                        );

                        let eff_dur = dur.max(1.0);
                        let time_to_x = |t: f64| -> f32 {
                            let ratio = (t / eff_dur).clamp(0.0, 1.0) as f32;
                            track_rect.left() + ratio * track_rect.width()
                        };
                        let x_to_time = |x: f32| -> f64 {
                            let ratio = ((x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0) as f64;
                            ratio * eff_dur
                        };

                        let pointer_pos = ui.input(|i| i.pointer.interact_pos());
                        let hover_pos = ui.input(|i| i.pointer.hover_pos());
                        let pointer_down = ui.input(|i| i.pointer.primary_down());
                        let pointer_pressed = ui.input(|i| i.pointer.primary_pressed());

                        let mut active_ranges: Vec<SkipRange> = {
                            let (map, key) = self.current_map_and_key(path);
                            map.get(&key).cloned().unwrap_or_default()
                        };

                        // Closest start/end handle hit-test (10px tolerance, no block-body drag)
                        let mut hit_handle: Option<(usize, bool)> = None; // (idx, is_start)
                        if let Some(hp) = hover_pos.or(pointer_pos)
                            && track_rect.expand(6.0).contains(hp)
                        {
                            let handle_tol = 10.0_f32;
                            let mut best_dist = handle_tol + 0.01;
                            for (i, r) in active_ranges.iter().enumerate() {
                                let d0 = (hp.x - time_to_x(r.start)).abs();
                                if d0 <= handle_tol && d0 < best_dist {
                                    best_dist = d0;
                                    hit_handle = Some((i, true));
                                }
                                let d1 = (hp.x - time_to_x(r.end)).abs();
                                if d1 <= handle_tol && d1 < best_dist {
                                    best_dist = d1;
                                    hit_handle = Some((i, false));
                                }
                            }
                        }

                        // Handle drag release
                        if !pointer_down
                            && let Some(prev_drag) = self.dragging.take()
                        {
                            match prev_drag {
                                DragState::Create {
                                    anchor_time,
                                    current_time,
                                    moved,
                                    ..
                                } => {
                                    if moved && (current_time - anchor_time).abs() >= 0.5 {
                                        self.add_range(path, anchor_time, current_time, dur);
                                        self.sort_ranges(path);
                                        self.pending_in_range = None;
                                        self.pending_out_range = None;
                                    } else if dur > 0.0 {
                                        self.seek_preview_throttled(mpv, anchor_time, true);
                                        seek_preview = Some(anchor_time);
                                    }
                                }
                                DragState::Handle { idx, is_start, .. } => {
                                    let trimmed = active_ranges.get(idx).map(|r| (r.start, r.end));
                                    if let Some((rs, re)) = trimmed {
                                        let final_t = if is_start { rs } else { re };
                                        if dur > 0.0 {
                                            self.seek_preview_throttled(mpv, final_t, true);
                                            seek_preview = Some(final_t);
                                        }
                                        // Re-capture audio/video signature at the trimmed position
                                        let (scope, bkey) = self.current_scope_and_key(path);
                                        self.request_sig_capture(path, scope, &bkey, rs, re);
                                        self.invalidate_detection();
                                    }
                                    self.sort_ranges(path);
                                    self.dirty = true;
                                }
                            }
                            let (map, key) = self.current_map_and_key(path);
                            active_ranges = map.get(&key).cloned().unwrap_or_default();
                        }

                        // Handle drag start on press
                        if pointer_pressed
                            && dur > 0.0
                            && let Some(pp) = pointer_pos
                            && track_rect.expand(6.0).contains(pp)
                        {
                            if let Some((idx, is_start)) = hit_handle {
                                let cur_t = if is_start {
                                    active_ranges[idx].start
                                } else {
                                    active_ranges[idx].end
                                };
                                let grab_offset = x_to_time(pp.x) - cur_t;
                                self.dragging = Some(DragState::Handle {
                                    idx,
                                    is_start,
                                    grab_offset,
                                });
                            } else {
                                let t = x_to_time(pp.x);
                                self.dragging = Some(DragState::Create {
                                    anchor_time: t,
                                    current_time: t,
                                    anchor_x: pp.x,
                                    moved: false,
                                });
                                self.seek_preview_throttled(mpv, t, true);
                                seek_preview = Some(t);
                            }
                        } else if let Some(mut drag) = self.dragging
                            && dur > 0.0
                            && let Some(pp) = pointer_pos
                        {
                            let t = x_to_time(pp.x);
                            match drag {
                                DragState::Handle {
                                    idx,
                                    is_start,
                                    grab_offset,
                                } => {
                                    if idx < active_ranges.len() {
                                        let target_t = t - grab_offset;
                                        let r = &mut active_ranges[idx];
                                        let new_pos = if is_start {
                                            r.start = target_t.clamp(0.0, (r.end - 0.5).max(0.0));
                                            r.start
                                        } else {
                                            r.end =
                                                target_t.clamp((r.start + 0.5).min(eff_dur), eff_dur);
                                            r.end
                                        };
                                        r.sig = None;
                                        if self.seek_preview_throttled(mpv, new_pos, false) {
                                            seek_preview = Some(new_pos);
                                        }
                                        let (map, key) = self.current_map_and_key(path);
                                        map.insert(key, active_ranges.clone());
                                        self.dirty = true;
                                    }
                                    self.dragging = Some(drag);
                                }
                                DragState::Create {
                                    ref mut current_time,
                                    anchor_x,
                                    ref mut moved,
                                    ..
                                } => {
                                    *current_time = t;
                                    if (pp.x - anchor_x).abs() > 4.0 {
                                        *moved = true;
                                    }
                                    if self.seek_preview_throttled(mpv, t, false) {
                                        seek_preview = Some(t);
                                    }
                                    self.dragging = Some(drag);
                                }
                            }
                        }

                        // Cursor feedback
                        if let Some(drag) = self.dragging {
                            let cur = match drag {
                                DragState::Handle { .. } => CursorIcon::ResizeHorizontal,
                                DragState::Create { .. } => CursorIcon::Crosshair,
                            };
                            ui.ctx().set_cursor_icon(cur);
                        } else if hit_handle.is_some() {
                            ui.ctx().set_cursor_icon(CursorIcon::ResizeHorizontal);
                        } else if tl_resp.hovered() && dur > 0.0 {
                            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
                        }

                        // Paint timeline track
                        let painter = ui.painter();
                        painter.rect_filled(track_rect, CornerRadius::same(6), bg_dark());
                        painter.rect_stroke(
                            track_rect,
                            CornerRadius::same(6),
                            Stroke::new(1.0, border_inactive()),
                            egui::StrokeKind::Inside,
                        );
                        for step in 1..10 {
                            let tx = track_rect.left() + track_rect.width() * (step as f32 / 10.0);
                            painter.line_segment(
                                [
                                    Pos2::new(tx, track_rect.top() + 3.0),
                                    Pos2::new(tx, track_rect.bottom() - 3.0),
                                ],
                                Stroke::new(1.0, Color32::from_rgba_unmultiplied(120, 130, 160, 45)),
                            );
                        }

                        // Paint saved ranges with crisp interactive start/end handles
                        let active_handle = match self.dragging {
                            Some(DragState::Handle { idx, is_start, .. }) => Some((idx, is_start)),
                            _ => hit_handle,
                        };
                        let mut handle_badge: Option<(f32, f64, Color32)> = None;
                        for (i, r) in active_ranges.iter().enumerate() {
                            let col = range_color(i);
                            let x0 = time_to_x(r.start);
                            let x1 = time_to_x(r.end).max(x0 + 6.0);
                            let block = Rect::from_min_max(
                                Pos2::new(x0, track_rect.top() + 2.0),
                                Pos2::new(x1, track_rect.bottom() - 2.0),
                            );
                            let alpha = if self.active { 125 } else { 70 };
                            painter.rect_filled(
                                block,
                                CornerRadius::same(4),
                                Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), alpha),
                            );
                            painter.rect_stroke(
                                block,
                                CornerRadius::same(4),
                                Stroke::new(1.5, col),
                                egui::StrokeKind::Inside,
                            );

                            let start_hot = active_handle == Some((i, true));
                            let end_hot = active_handle == Some((i, false));
                            let lw = if start_hot { 8.0_f32 } else { 6.0_f32 };
                            let rw = if end_hot { 8.0_f32 } else { 6.0_f32 };

                            let left_handle = Rect::from_min_max(
                                block.min,
                                Pos2::new((block.left() + lw).min(block.right()), block.bottom()),
                            );
                            let right_handle = Rect::from_min_max(
                                Pos2::new((block.right() - rw).max(block.left()), block.top()),
                                block.max,
                            );
                            painter.rect_filled(left_handle, CornerRadius::same(2), col);
                            painter.rect_filled(right_handle, CornerRadius::same(2), col);
                            // Crisp center grip line inside each handle
                            let grip_col = Color32::from_rgba_unmultiplied(24, 24, 37, 210);
                            painter.line_segment(
                                [
                                    Pos2::new(left_handle.center().x, left_handle.top() + 5.0),
                                    Pos2::new(left_handle.center().x, left_handle.bottom() - 5.0),
                                ],
                                Stroke::new(1.5, grip_col),
                            );
                            painter.line_segment(
                                [
                                    Pos2::new(right_handle.center().x, right_handle.top() + 5.0),
                                    Pos2::new(right_handle.center().x, right_handle.bottom() - 5.0),
                                ],
                                Stroke::new(1.5, grip_col),
                            );
                            if start_hot {
                                handle_badge = Some((x0, r.start, col));
                            } else if end_hot {
                                handle_badge = Some((x1, r.end, col));
                            }

                            if block.width() >= 28.0 {
                                painter.text(
                                    block.center(),
                                    egui::Align2::CENTER_CENTER,
                                    format!("#{}", i + 1),
                                    egui::FontId::monospace(10.5),
                                    text_main(),
                                );
                            }
                        }

                        // Floating timestamp badge over hovered/dragged start or end handle
                        if let Some((hx, ht, hcol)) = handle_badge {
                            let label = ControlsPane::format_time(ht);
                            let badge_x = hx.clamp(track_rect.left() + 24.0, track_rect.right() - 24.0);
                            let badge_rect = Rect::from_center_size(
                                Pos2::new(badge_x, tl_rect.top() - 4.0),
                                Vec2::new(46.0, 16.0),
                            );
                            painter.rect_filled(badge_rect, CornerRadius::same(4), bg_dark());
                            painter.rect_stroke(
                                badge_rect,
                                CornerRadius::same(4),
                                Stroke::new(1.0, hcol),
                                egui::StrokeKind::Inside,
                            );
                            painter.text(
                                badge_rect.center(),
                                egui::Align2::CENTER_CENTER,
                                label,
                                egui::FontId::monospace(10.0),
                                text_main(),
                            );
                        }

                        // Paint live drag-create preview band
                        if let Some(DragState::Create {
                            anchor_time,
                            current_time,
                            moved: true,
                            ..
                        }) = self.dragging
                        {
                            let a = anchor_time.min(current_time);
                            let b = anchor_time.max(current_time);
                            let x0 = time_to_x(a);
                            let x1 = time_to_x(b).max(x0 + 3.0);
                            let preview = Rect::from_min_max(
                                Pos2::new(x0, track_rect.top() + 1.0),
                                Pos2::new(x1, track_rect.bottom() - 1.0),
                            );
                            let g = accent_green();
                            painter.rect_filled(
                                preview,
                                CornerRadius::same(4),
                                Color32::from_rgba_unmultiplied(g.r(), g.g(), g.b(), 110),
                            );
                            painter.rect_stroke(
                                preview,
                                CornerRadius::same(4),
                                Stroke::new(1.5, g),
                                egui::StrokeKind::Inside,
                            );
                        }

                        // Paint playhead
                        if dur > 0.0 {
                            let px = time_to_x(pos);
                            painter.line_segment(
                                [
                                    Pos2::new(px, tl_rect.top()),
                                    Pos2::new(px, tl_rect.bottom()),
                                ],
                                Stroke::new(2.0, accent_cyan()),
                            );
                            painter.add(egui::Shape::convex_polygon(
                                vec![
                                    Pos2::new(px - 4.5, tl_rect.top()),
                                    Pos2::new(px + 4.5, tl_rect.top()),
                                    Pos2::new(px, tl_rect.top() + 6.5),
                                ],
                                accent_cyan(),
                                Stroke::NONE,
                            ));
                        }

                        // Left / Center / Right timestamps under timeline
                        let (ts_rect, _) = ui.allocate_exact_size(
                            Vec2::new(ui.available_width(), 14.0),
                            egui::Sense::hover(),
                        );
                        let tp = ui.painter();
                        tp.text(
                            Pos2::new(ts_rect.left() + 4.0, ts_rect.center().y),
                            egui::Align2::LEFT_CENTER,
                            "00:00",
                            egui::FontId::monospace(10.0),
                            text_muted(),
                        );
                        tp.text(
                            ts_rect.center(),
                            egui::Align2::CENTER_CENTER,
                            ControlsPane::format_time(pos),
                            egui::FontId::monospace(10.5),
                            accent_cyan(),
                        );
                        tp.text(
                            Pos2::new(ts_rect.right() - 4.0, ts_rect.center().y),
                            egui::Align2::RIGHT_CENTER,
                            ControlsPane::format_time(dur),
                            egui::FontId::monospace(10.0),
                            text_muted(),
                        );

                        ui.add_space(4.0);

                        // Action buttons: [ In, Out ], + Add range, Clear
                        ui.horizontal(|ui| {
                            if ui
                                .add_enabled(
                                    dur > 0.0,
                                    egui::Button::new(
                                        RichText::new(format!("[ {}", lang.entry("In").label))
                                            .size(11.0)
                                            .color(accent_green())
                                            .strong(),
                                    )
                                    .fill(bg_card()),
                                )
                                .on_hover_text(
                                    lang.entry("Set start (defaults end to video end)").label,
                                )
                                .clicked()
                            {
                                let mut recapt = None;
                                if let Some(idx) = self.pending_out_range.take() {
                                    let (map, key) = self.current_map_and_key(path);
                                    if let Some(list) = map.get_mut(&key)
                                        && let Some(r) = list.get_mut(idx)
                                    {
                                        let a = pos.min(r.end);
                                        let b = pos.max(r.end);
                                        r.start = a;
                                        r.end = b.max((a + 0.5).min(dur));
                                        r.sig = None;
                                        recapt = Some((r.start, r.end));
                                        self.dirty = true;
                                    }
                                    self.sort_ranges(path);
                                    if let Some((rs, re)) = recapt {
                                        let (scope, bkey) = self.current_scope_and_key(path);
                                        self.request_sig_capture(path, scope, &bkey, rs, re);
                                        self.invalidate_detection();
                                    }
                                } else {
                                    self.pending_in_range = self.add_range(path, pos, dur, dur);
                                    self.pending_out_range = None;
                                }
                            }

                            if ui
                                .add_enabled(
                                    dur > 0.0,
                                    egui::Button::new(
                                        RichText::new(format!("{} ]", lang.entry("Out").label))
                                            .size(11.0)
                                            .color(accent_orange())
                                            .strong(),
                                    )
                                    .fill(bg_card()),
                                )
                                .on_hover_text(
                                    lang.entry("Set end (defaults start to video start)").label,
                                )
                                .clicked()
                            {
                                let mut recapt = None;
                                if let Some(idx) = self.pending_in_range.take() {
                                    let (map, key) = self.current_map_and_key(path);
                                    if let Some(list) = map.get_mut(&key)
                                        && let Some(r) = list.get_mut(idx)
                                    {
                                        let a = r.start.min(pos);
                                        let b = r.start.max(pos);
                                        r.start = a;
                                        r.end = b.max((a + 0.5).min(dur));
                                        r.sig = None;
                                        recapt = Some((r.start, r.end));
                                        self.dirty = true;
                                    }
                                    self.sort_ranges(path);
                                    if let Some((rs, re)) = recapt {
                                        let (scope, bkey) = self.current_scope_and_key(path);
                                        self.request_sig_capture(path, scope, &bkey, rs, re);
                                        self.invalidate_detection();
                                    }
                                } else {
                                    self.pending_out_range = self.add_range(path, 0.0, pos, dur);
                                    self.pending_in_range = None;
                                }
                            }

                            if ui
                                .add_enabled(
                                    dur > 0.0,
                                    egui::Button::new(
                                        RichText::new(format!("+ {}", lang.entry("Add range").label))
                                            .size(11.0)
                                            .color(accent_cyan())
                                            .strong(),
                                    )
                                    .fill(bg_card()),
                                )
                                .on_hover_text(
                                    lang.entry("Add full-length range (drag handles to trim)").label,
                                )
                                .clicked()
                            {
                                self.add_range(path, 0.0, dur, dur);
                                self.pending_in_range = None;
                                self.pending_out_range = None;
                            }

                            if !active_ranges.is_empty() {
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .button(
                                                RichText::new(lang.entry("Clear").label)
                                                    .size(10.5)
                                                    .color(accent_red()),
                                            )
                                            .clicked()
                                        {
                                            let (map, key) = self.current_map_and_key(path);
                                            map.remove(&key);
                                            self.pending_in_range = None;
                                            self.pending_out_range = None;
                                            self.invalidate_detection();
                                            self.dirty = true;
                                        }
                                    },
                                );
                            }
                        });

                        ui.add_space(4.0);

                        // Compact scrollable range list with A/V fingerprint badge
                        let mut remove_idx: Option<usize> = None;
                        let ranges_snapshot: Vec<SkipRange> = {
                            let (map, key) = self.current_map_and_key(path);
                            map.get(&key).cloned().unwrap_or_default()
                        };
                        let det_snapshot = self.detected.get(&pk).cloned();

                        if ranges_snapshot.is_empty() {
                            ui.label(
                                RichText::new(
                                    lang.entry("Drag directly on the bar to select a range").label,
                                )
                                .size(11.0)
                                .color(text_muted()),
                            );
                        } else {
                            egui::ScrollArea::vertical()
                                .max_height(88.0)
                                .auto_shrink([false, true])
                                .show(ui, |ui| {
                                    for (i, r) in ranges_snapshot.iter().enumerate() {
                                        let col = range_color(i);
                                        let (badge_txt, badge_col, badge_tip) =
                                            match r.sig.as_ref() {
                                                Some(s) if s.has_audio() && s.has_image() => (
                                                    "● A/V",
                                                    accent_green(),
                                                    lang.entry("Audio/video signature ready").label,
                                                ),
                                                Some(s) if s.has_audio() => (
                                                    "● A",
                                                    accent_cyan(),
                                                    lang.entry("Audio/video signature ready").label,
                                                ),
                                                Some(s) if s.has_image() => (
                                                    "● V",
                                                    accent_cyan(),
                                                    lang.entry("Audio/video signature ready").label,
                                                ),
                                                _ => (
                                                    "○ …",
                                                    text_muted(),
                                                    lang.entry("Analyzing audio & image every 5s")
                                                        .label,
                                                ),
                                            };
                                        let (disp_start, disp_end) = det_snapshot
                                            .as_ref()
                                            .and_then(|m| m.get(&i).copied())
                                            .map(|(ds, len)| (ds, ds + len))
                                            .unwrap_or((r.start, r.end));
                                        ui.horizontal(|ui| {
                                            let (dot_r, _) = ui.allocate_exact_size(
                                                Vec2::splat(9.0),
                                                egui::Sense::hover(),
                                            );
                                            ui.painter().circle_filled(dot_r.center(), 4.0, col);
                                            ui.label(
                                                RichText::new(format!("#{}", i + 1))
                                                    .size(11.0)
                                                    .color(col)
                                                    .monospace()
                                                    .strong(),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "{} → {}",
                                                    ControlsPane::format_time(disp_start),
                                                    ControlsPane::format_time(disp_end)
                                                ))
                                                .size(11.0)
                                                .color(text_main())
                                                .monospace(),
                                            );
                                            ui.label(
                                                RichText::new(format!(
                                                    "({})",
                                                    ControlsPane::format_time(
                                                        (r.end - r.start).max(0.0)
                                                    )
                                                ))
                                                .size(10.0)
                                                .color(text_muted())
                                                .monospace(),
                                            );
                                            ui.label(
                                                RichText::new(badge_txt)
                                                    .size(9.5)
                                                    .color(badge_col)
                                                    .monospace(),
                                            )
                                            .on_hover_text(badge_tip);
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui
                                                        .button(
                                                            RichText::new("✕")
                                                                .size(10.5)
                                                                .color(accent_red()),
                                                        )
                                                        .on_hover_text(lang.entry("Delete").label)
                                                        .clicked()
                                                    {
                                                        remove_idx = Some(i);
                                                    }
                                                    if ui
                                                        .button(
                                                            RichText::new("▶")
                                                                .size(10.5)
                                                                .color(accent_cyan()),
                                                        )
                                                        .on_hover_text(
                                                            lang.entry("Jump to start").label,
                                                        )
                                                        .clicked()
                                                    {
                                                        let _ = mpv.set_property("time-pos", disp_start);
                                                        seek_preview = Some(disp_start);
                                                    }
                                                },
                                            );
                                        });
                                    }
                                });
                        }

                        if let Some(rm) = remove_idx {
                            let (map, key) = self.current_map_and_key(path);
                            if let Some(list) = map.get_mut(&key)
                                && rm < list.len()
                            {
                                list.remove(rm);
                                if list.is_empty() {
                                    map.remove(&key);
                                }
                                self.pending_in_range = None;
                                self.pending_out_range = None;
                                self.invalidate_detection();
                                self.dirty = true;
                            }
                        }
                    });
            });

        if self.dirty && self.dragging.is_none() {
            self.save();
        }

        if request_close {
            self.close(current_path, mpv, is_paused);
        }

        seek_preview
    }
}
