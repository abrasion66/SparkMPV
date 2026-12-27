use eframe::egui;
use libmpv2::Mpv;
use libmpv2::render::{OpenGLInitParams, RenderParam, RenderParamApiType};
use std::ffi::{CString, c_char, c_int, c_void};
use std::os::fd::AsRawFd;
use std::sync::{Arc, Mutex};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use wayland_client::protocol::{
    wl_compositor, wl_keyboard, wl_output, wl_pointer, wl_registry, wl_seat, wl_surface,
};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, WEnum};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1, zwp_relative_pointer_v1,
};
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::{self, Layer},
    zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity},
};

unsafe extern "C" {
    fn spark_pip_egl_create(
        wl_display: *mut c_void,
        wl_surface: *mut c_void,
        width: c_int,
        height: c_int,
    ) -> *mut c_void;
    fn spark_pip_egl_resize(handle: *mut c_void, width: c_int, height: c_int);
    fn spark_pip_egl_make_current(handle: *mut c_void);
    fn spark_pip_egl_swap(handle: *mut c_void);
    fn spark_pip_egl_get_proc(name: *const c_char) -> *mut c_void;
    fn spark_pip_egl_fill_rect(
        handle: *mut c_void,
        x: c_int,
        y_top: c_int,
        w: c_int,
        h_rect: c_int,
        r: f32,
        g: f32,
        b: f32,
        a: f32,
    );
    fn spark_pip_egl_apply_opacity(handle: *mut c_void, alpha: f32);
    fn spark_pip_egl_draw_rgba(handle: *mut c_void, rgba: *const u8, tex_w: c_int, tex_h: c_int);
    fn spark_pip_egl_destroy(handle: *mut c_void);
    fn spark_pip_poll_fd(fd: c_int, timeout_ms: c_int) -> c_int;
}

const BTN_LEFT: u32 = 272;
const BTN_RIGHT: u32 = 273;
const KEY_SPACE: u32 = 57;
const KEY_UP: u32 = 103;
const KEY_LEFT: u32 = 105;
const KEY_RIGHT: u32 = 106;
const KEY_DOWN: u32 = 108;
// Linux evdev codes from <linux/input-event-codes.h>
const KEY_MUTE: u32 = 113;
const KEY_VOLUMEDOWN: u32 = 114;
const KEY_VOLUMEUP: u32 = 115;
const KEY_PAUSE: u32 = 119;
const KEY_STOP: u32 = 128;
const KEY_NEXTSONG: u32 = 163;
const KEY_PLAYPAUSE: u32 = 164;
const KEY_PREVIOUSSONG: u32 = 165;
const KEY_STOPCD: u32 = 166;
const KEY_REWIND: u32 = 168;
const KEY_PLAYCD: u32 = 200;
const KEY_PAUSECD: u32 = 201;
const KEY_PLAY: u32 = 207;
const KEY_FASTFORWARD: u32 = 208;
const CLOSE_SIZE: i32 = 22;
const CLOSE_PAD: i32 = 20;
const VOL_SLIDER_W: i32 = 52;
const VOL_SLIDER_H: i32 = 5;
const MUTE_SIZE: i32 = 18;
const MUTE_GAP: i32 = 4;
const SEEK_VOL_GAP: i32 = 8;
const SEEK_BAR_H: i32 = 5;
const SEEK_BAR_PAD_B: i32 = 8;
const SEEK_HIT_H: i32 = 22;
const CORNER_HIT: i32 = 28;
const MIN_PIP_W: i32 = 180;
const MIN_OPACITY: f32 = 0.20;
const MAX_OPACITY: f32 = 1.00;
const OPACITY_STEP: f32 = 0.05;

#[derive(Clone, Copy, PartialEq, Eq)]
enum ResizeCorner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

struct ProbeState {
    found: bool,
}

impl Dispatch<wl_registry::WlRegistry, ()> for ProbeState {
    fn event(
        state: &mut Self,
        _: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { interface, .. } = event
            && interface == "zwlr_layer_shell_v1"
        {
            state.found = true;
        }
    }
}

/// Fast check to verify the active Wayland compositor exposes `zwlr_layer_shell_v1`
/// (supported by Umbriel, Niri, Hyprland, Sway, KDE KWin, River, LabWC, Wayfire).
pub fn has_layer_shell() -> bool {
    let Ok(conn) = Connection::connect_to_env() else {
        return false;
    };
    let display = conn.display();
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();
    let mut state = ProbeState { found: false };
    let _registry = display.get_registry(&qh, ());
    if queue.roundtrip(&mut state).is_err() {
        return false;
    }
    state.found
}

struct PipState {
    compositor: Option<wl_compositor::WlCompositor>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    seat: Option<wl_seat::WlSeat>,
    pointer: Option<wl_pointer::WlPointer>,
    keyboard: Option<wl_keyboard::WlKeyboard>,
    relative_pointer_mgr: Option<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1>,
    relative_pointer: Option<zwp_relative_pointer_v1::ZwpRelativePointerV1>,
    surface: Option<wl_surface::WlSurface>,
    layer_surface: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    configured: bool,
    closed: bool,
    enter_fullscreen: bool,
    width: i32,
    height: i32,
    aspect: f64,
    opacity: f32,
    opacity_hud_until: Option<Instant>,
    vol_hud_until: Option<Instant>,
    seek_hud_until: Option<Instant>,
    repeat_rate_ms: u64,
    repeat_delay_ms: u64,
    held_key: Option<(u32, Instant)>,
    margin_right: i32,
    margin_bottom: i32,
    output_phys_w: i32,
    output_phys_h: i32,
    output_scale: i32,
    hovering: bool,
    pointer_x: f64,
    pointer_y: f64,
    left_down: bool,
    dragging: bool,
    dragging_volume: bool,
    active_resize: Option<ResizeCorner>,
    resize_start_w: i32,
    resize_start_h: i32,
    resize_start_mr: i32,
    resize_start_mb: i32,
    rel_press_dx: f64,
    rel_press_dy: f64,
    drag_last_x: f64,
    drag_last_y: f64,
    drag_await_x: f64,
    drag_await_y: f64,
    drag_accum_x: f64,
    drag_accum_y: f64,
    press_x: f64,
    press_y: f64,
    last_click_at: Option<Instant>,
    mpv: Arc<Mpv>,
    media_actions: Arc<Mutex<Vec<PipMediaAction>>>,
    egui_ctx: egui::Context,
    dirty_size: bool,
    dirty_margin: bool,
    dirty_overlay: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum PipMediaAction {
    Next,
    Prev,
    Stop,
}

/// Subtract the expected surface-local coordinate jump caused by our own prior
/// `set_margin` commits so stale or gradual compositor Motion events never
/// amplify drag movement or cause snap-back.
fn consume_await(raw_delta: f64, await_delta: &mut f64) -> f64 {
    if (*await_delta > 0.0 && raw_delta > 0.0) || (*await_delta < 0.0 && raw_delta < 0.0) {
        let absorbed = if raw_delta.abs() <= await_delta.abs() {
            raw_delta
        } else {
            *await_delta
        };
        *await_delta -= absorbed;
        raw_delta - absorbed
    } else {
        raw_delta
    }
}

impl PipState {
    fn logical_output_size(&self) -> (i32, i32) {
        let scale = self.output_scale.max(1);
        let logical_w = if self.output_phys_w > 0 {
            self.output_phys_w / scale
        } else {
            1920
        };
        let logical_h = if self.output_phys_h > 0 {
            self.output_phys_h / scale
        } else {
            1080
        };
        (logical_w, logical_h)
    }

    fn clamp_margins(&mut self) {
        let (logical_w, logical_h) = self.logical_output_size();
        let max_r = (logical_w - self.width).max(0);
        let max_b = (logical_h - self.height).max(0);
        self.margin_right = self.margin_right.clamp(0, max_r);
        self.margin_bottom = self.margin_bottom.clamp(0, max_b);
    }

    fn ensure_relative_pointer(&mut self, qh: &QueueHandle<Self>) {
        if self.relative_pointer.is_none()
            && let (Some(mgr), Some(ptr)) = (&self.relative_pointer_mgr, &self.pointer)
        {
            self.relative_pointer = Some(mgr.get_relative_pointer(ptr, qh, ()));
        }
    }

    fn apply_drag_accum(&mut self) -> (i32, i32) {
        let step_x = self.drag_accum_x.trunc() as i32;
        let step_y = self.drag_accum_y.trunc() as i32;
        if step_x != 0 || step_y != 0 {
            self.drag_accum_x -= step_x as f64;
            self.drag_accum_y -= step_y as f64;
            let prev_r = self.margin_right;
            let prev_b = self.margin_bottom;
            self.margin_right -= step_x;
            self.margin_bottom -= step_y;
            self.clamp_margins();
            let mr_delta = self.margin_right - prev_r;
            let mb_delta = self.margin_bottom - prev_b;
            if mr_delta != 0 || mb_delta != 0 {
                self.dirty_margin = true;
            }
            (mr_delta, mb_delta)
        } else {
            (0, 0)
        }
    }

    fn apply_resize_delta(&mut self, corner: ResizeCorner, dx: f64, dy: f64) {
        let aspect = self.aspect.max(0.2);
        let (logical_w, logical_h) = self.logical_output_size();
        let sw = self.resize_start_w;
        let sh = self.resize_start_h;
        let smr = self.resize_start_mr;
        let smb = self.resize_start_mb;

        let (dw_x, dw_y, max_w_screen, max_h_screen) = match corner {
            ResizeCorner::TopLeft => (-dx, -dy * aspect, logical_w - smr, logical_h - smb),
            ResizeCorner::TopRight => (dx, -dy * aspect, smr + sw, logical_h - smb),
            ResizeCorner::BottomLeft => (-dx, dy * aspect, logical_w - smr, smb + sh),
            ResizeCorner::BottomRight => (dx, dy * aspect, smr + sw, smb + sh),
        };

        let dw = if dw_x.abs() >= dw_y.abs() { dw_x } else { dw_y };

        let max_w_from_h = (max_h_screen.max(100) as f64 * aspect).floor() as i32;
        let max_w = max_w_screen.min(max_w_from_h).max(MIN_PIP_W);
        let min_w = MIN_PIP_W.max((100.0 * aspect).ceil() as i32).min(max_w);

        let new_w = (sw as f64 + dw).round().clamp(min_w as f64, max_w as f64) as i32;
        let new_h = (new_w as f64 / aspect).round().max(100.0) as i32;

        let (new_mr, new_mb) = match corner {
            ResizeCorner::TopLeft => (smr, smb),
            ResizeCorner::TopRight => (smr + sw - new_w, smb),
            ResizeCorner::BottomLeft => (smr, smb + sh - new_h),
            ResizeCorner::BottomRight => (smr + sw - new_w, smb + sh - new_h),
        };

        let clamped_mr = new_mr.clamp(0, (logical_w - new_w).max(0));
        let clamped_mb = new_mb.clamp(0, (logical_h - new_h).max(0));

        if new_w != self.width || new_h != self.height {
            self.width = new_w;
            self.height = new_h;
            self.dirty_size = true;
            self.dirty_overlay = true;
        }
        if clamped_mr != self.margin_right || clamped_mb != self.margin_bottom {
            self.margin_right = clamped_mr;
            self.margin_bottom = clamped_mb;
            self.dirty_margin = true;
        }
    }

    fn reset_drag_state(&mut self) {
        self.dragging = false;
        self.dragging_volume = false;
        self.active_resize = None;
        self.rel_press_dx = 0.0;
        self.rel_press_dy = 0.0;
        self.drag_await_x = 0.0;
        self.drag_await_y = 0.0;
        self.drag_accum_x = 0.0;
        self.drag_accum_y = 0.0;
    }

    fn in_close_btn(&self, x: f64, y: f64) -> bool {
        let left = (self.width - CLOSE_PAD - CLOSE_SIZE) as f64;
        let right = (self.width - CLOSE_PAD) as f64;
        let top = CLOSE_PAD as f64;
        let bottom = (CLOSE_PAD + CLOSE_SIZE) as f64;
        x >= left && x <= right && y >= top && y <= bottom
    }

    fn vol_slider_bounds(&self) -> (i32, i32, i32, i32) {
        let sx = self.width - CORNER_HIT - VOL_SLIDER_W;
        let sy = self.height - SEEK_BAR_H - SEEK_BAR_PAD_B;
        (sx, sy, VOL_SLIDER_W, VOL_SLIDER_H)
    }

    fn mute_btn_bounds(&self) -> (i32, i32, i32, i32) {
        let (sx, sy, _, sh) = self.vol_slider_bounds();
        let mx = sx - MUTE_GAP - MUTE_SIZE;
        let my = sy + sh / 2 - MUTE_SIZE / 2;
        (mx, my, MUTE_SIZE, MUTE_SIZE)
    }

    fn seek_bar_bounds(&self) -> (i32, i32, i32, i32) {
        let (mx, _, _, _) = self.mute_btn_bounds();
        let bx = CORNER_HIT;
        let by = self.height - SEEK_BAR_H - SEEK_BAR_PAD_B;
        let bw = (mx - SEEK_VOL_GAP - bx).max(20);
        (bx, by, bw, SEEK_BAR_H)
    }

    fn in_vol_slider(&self, x: f64, y: f64) -> bool {
        let (sx, _, sw, _) = self.vol_slider_bounds();
        let top = (self.height - SEEK_HIT_H) as f64;
        let bottom = self.height as f64;
        x >= sx as f64 && x <= (sx + sw) as f64 && y >= top && y <= bottom
    }

    fn in_mute_btn(&self, x: f64, y: f64) -> bool {
        let (mx, my, mw, mh) = self.mute_btn_bounds();
        x >= mx as f64 && x <= (mx + mw) as f64 && y >= (my - 2) as f64 && y <= (my + mh + 2) as f64
    }

    fn set_volume_from_x(&mut self, x: f64) {
        let (sx, _, sw, _) = self.vol_slider_bounds();
        let ratio = ((x - sx as f64) / sw.max(1) as f64).clamp(0.0, 1.0);
        let vol = (ratio * 100.0).round();
        let _ = self.mpv.set_property("volume", vol);
        if vol > 0.0 && self.mpv.get_property::<bool>("mute").unwrap_or(false) {
            let _ = self.mpv.set_property("mute", false);
        }
        self.dirty_overlay = true;
    }

    fn push_media_action(&self, action: PipMediaAction) {
        if let Ok(mut queue) = self.media_actions.lock() {
            queue.push(action);
        }
        self.egui_ctx.request_repaint();
    }

    fn handle_repeatable_key(&mut self, key: u32) -> bool {
        let now = Instant::now();
        match key {
            KEY_LEFT | KEY_REWIND => {
                let arg = if key == KEY_REWIND { "-10" } else { "-5" };
                let _ = self.mpv.command("seek", &[arg, "relative"]);
                self.seek_hud_until = Some(now + Duration::from_millis(900));
                self.dirty_overlay = true;
                true
            }
            KEY_RIGHT | KEY_FASTFORWARD => {
                let arg = if key == KEY_FASTFORWARD { "10" } else { "5" };
                let _ = self.mpv.command("seek", &[arg, "relative"]);
                self.seek_hud_until = Some(now + Duration::from_millis(900));
                self.dirty_overlay = true;
                true
            }
            KEY_UP | KEY_DOWN | KEY_VOLUMEUP | KEY_VOLUMEDOWN => {
                let cur = self.mpv.get_property::<f64>("volume").unwrap_or(100.0);
                let delta = if key == KEY_UP || key == KEY_VOLUMEUP {
                    5.0
                } else {
                    -5.0
                };
                let next = (cur + delta).clamp(0.0, 100.0).round();
                let _ = self.mpv.set_property("volume", next);
                if next > 0.0 {
                    let _ = self.mpv.set_property("mute", false);
                } else {
                    let _ = self.mpv.set_property("mute", true);
                }
                self.vol_hud_until = Some(now + Duration::from_millis(900));
                self.dirty_overlay = true;
                true
            }
            _ => false,
        }
    }

    fn corner_at(&self, x: f64, y: f64) -> Option<ResizeCorner> {
        if self.in_close_btn(x, y) || self.in_mute_btn(x, y) || self.in_vol_slider(x, y) {
            return None;
        }
        let w = self.width as f64;
        let h = self.height as f64;
        let r = CORNER_HIT as f64;
        let left = x <= r;
        let right = x >= w - r;
        let top = y <= r;
        let bottom = y >= h - r;
        match (left, right, top, bottom) {
            (true, _, true, _) => Some(ResizeCorner::TopLeft),
            (_, true, true, _) => Some(ResizeCorner::TopRight),
            (true, _, _, true) => Some(ResizeCorner::BottomLeft),
            (_, true, _, true) => Some(ResizeCorner::BottomRight),
            _ => None,
        }
    }

    fn in_seek_bar(&self, x: f64, y: f64) -> bool {
        let (bx, _, bw, _) = self.seek_bar_bounds();
        let top = (self.height - SEEK_HIT_H) as f64;
        let bottom = self.height as f64;
        x >= bx as f64 && x <= (bx + bw) as f64 && y >= top && y <= bottom
    }

    fn draw_overlay(&self, egl: *mut c_void) {
        let w = self.width;
        let h = self.height;
        let (br, bg, bb) = (0.49, 0.81, 1.0);
        unsafe {
            // Subtle paused badge in center when paused
            let paused = self.mpv.get_property::<bool>("pause").unwrap_or(false);
            if paused {
                let cx = w / 2;
                let cy = h / 2;
                spark_pip_egl_fill_rect(egl, cx - 22, cy - 22, 44, 44, 0.08, 0.09, 0.14, 1.0);
                spark_pip_egl_fill_rect(egl, cx - 10, cy - 12, 7, 24, 0.82, 0.86, 0.96, 1.0);
                spark_pip_egl_fill_rect(egl, cx + 3, cy - 12, 7, 24, 0.82, 0.86, 0.96, 1.0);
            }

            if self.hovering || self.active_resize.is_some() {
                // Corner L-bracket grips (subtle, brightens when hovered/active)
                let hot_corner = self
                    .active_resize
                    .or_else(|| self.corner_at(self.pointer_x, self.pointer_y));
                let arm = 16;
                let t = 2;
                for c in [
                    ResizeCorner::TopLeft,
                    ResizeCorner::TopRight,
                    ResizeCorner::BottomLeft,
                    ResizeCorner::BottomRight,
                ] {
                    let (cr, cg, cb) = if hot_corner == Some(c) {
                        (br, bg, bb)
                    } else {
                        (0.85, 0.88, 0.95)
                    };
                    match c {
                        ResizeCorner::TopLeft => {
                            spark_pip_egl_fill_rect(egl, 0, 0, arm, t, cr, cg, cb, 1.0);
                            spark_pip_egl_fill_rect(egl, 0, 0, t, arm, cr, cg, cb, 1.0);
                        }
                        ResizeCorner::TopRight => {
                            spark_pip_egl_fill_rect(egl, w - arm, 0, arm, t, cr, cg, cb, 1.0);
                            spark_pip_egl_fill_rect(egl, w - t, 0, t, arm, cr, cg, cb, 1.0);
                        }
                        ResizeCorner::BottomLeft => {
                            spark_pip_egl_fill_rect(egl, 0, h - t, arm, t, cr, cg, cb, 1.0);
                            spark_pip_egl_fill_rect(egl, 0, h - arm, t, arm, cr, cg, cb, 1.0);
                        }
                        ResizeCorner::BottomRight => {
                            spark_pip_egl_fill_rect(egl, w - arm, h - t, arm, t, cr, cg, cb, 1.0);
                            spark_pip_egl_fill_rect(egl, w - t, h - arm, t, arm, cr, cg, cb, 1.0);
                        }
                    }
                }
            }

            if self.hovering && self.active_resize.is_none() {
                // Top-right close button box with crisp X (inset from resize corner)
                let bx = w - CLOSE_PAD - CLOSE_SIZE;
                let by = CLOSE_PAD;
                let over_close = self.in_close_btn(self.pointer_x, self.pointer_y);
                if over_close {
                    spark_pip_egl_fill_rect(egl, bx, by, CLOSE_SIZE, CLOSE_SIZE, 0.88, 0.32, 0.42, 1.0);
                } else {
                    spark_pip_egl_fill_rect(egl, bx, by, CLOSE_SIZE, CLOSE_SIZE, 0.08, 0.09, 0.14, 1.0);
                }
                for d in 0..10 {
                    spark_pip_egl_fill_rect(egl, bx + 5 + d, by + 5 + d, 2, 2, 0.95, 0.96, 0.99, 1.0);
                    spark_pip_egl_fill_rect(egl, bx + 15 - d, by + 5 + d, 2, 2, 0.95, 0.96, 0.99, 1.0);
                }
            }

            // Unified bottom control bar: seek progress bar + mute button + volume slider
            // Shown on hover, or transiently when seeking / changing volume with arrow keys.
            let now = Instant::now();
            let show_bottom_bar = (self.hovering && self.active_resize.is_none())
                || self.dragging_volume
                || self.seek_hud_until.is_some_and(|t| now < t)
                || self.vol_hud_until.is_some_and(|t| now < t);

            if show_bottom_bar {
                let (bar_x, bar_y, bar_w, bar_h) = self.seek_bar_bounds();
                let dur = self.mpv.get_property::<f64>("duration").unwrap_or(0.0);
                let pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
                spark_pip_egl_fill_rect(egl, bar_x - 2, bar_y - 3, bar_w + 4, bar_h + 6, 0.08, 0.09, 0.14, 1.0);
                spark_pip_egl_fill_rect(egl, bar_x, bar_y, bar_w, bar_h, 0.22, 0.25, 0.34, 1.0);
                if dur > 0.0 {
                    let ratio = (pos / dur).clamp(0.0, 1.0);
                    let fill_w = (bar_w as f64 * ratio) as i32;
                    if fill_w > 0 {
                        spark_pip_egl_fill_rect(egl, bar_x, bar_y, fill_w, bar_h, br, bg, bb, 1.0);
                    }
                }

                // Unified mute button + speaker icon right beside the seek bar
                let vol = self.mpv.get_property::<f64>("volume").unwrap_or(100.0).clamp(0.0, 100.0);
                let muted = self.mpv.get_property::<bool>("mute").unwrap_or(false) || vol <= 0.1;
                let (mx, my, mw, mh) = self.mute_btn_bounds();
                let over_mute = self.hovering && self.in_mute_btn(self.pointer_x, self.pointer_y);
                if over_mute {
                    spark_pip_egl_fill_rect(egl, mx, my, mw, mh, 0.18, 0.21, 0.30, 1.0);
                } else {
                    spark_pip_egl_fill_rect(egl, mx, my, mw, mh, 0.08, 0.09, 0.14, 1.0);
                }
                let (ir, ig, ib) = if muted {
                    (0.65, 0.68, 0.76)
                } else {
                    (0.95, 0.96, 0.99)
                };
                spark_pip_egl_fill_rect(egl, mx + 3, my + 6, 2, 6, ir, ig, ib, 1.0);
                spark_pip_egl_fill_rect(egl, mx + 5, my + 5, 1, 8, ir, ig, ib, 1.0);
                spark_pip_egl_fill_rect(egl, mx + 6, my + 4, 1, 10, ir, ig, ib, 1.0);
                spark_pip_egl_fill_rect(egl, mx + 7, my + 3, 2, 12, ir, ig, ib, 1.0);
                if muted {
                    for d in 0..7 {
                        spark_pip_egl_fill_rect(egl, mx + 10 + d / 2, my + 5 + d, 2, 2, 0.88, 0.32, 0.42, 1.0);
                    }
                    spark_pip_egl_fill_rect(egl, mx + 11, my + 8, 4, 2, 0.88, 0.32, 0.42, 1.0);
                } else {
                    spark_pip_egl_fill_rect(egl, mx + 11, my + 6, 2, 6, br, bg, bb, 1.0);
                    if vol > 50.0 {
                        spark_pip_egl_fill_rect(egl, mx + 14, my + 4, 2, 10, br, bg, bb, 1.0);
                    }
                }

                // Unified horizontal volume slider (mouse + keyboard Up/Down)
                let (sx, sy, sw, sh) = self.vol_slider_bounds();
                spark_pip_egl_fill_rect(egl, sx - 2, sy - 3, sw + 4, sh + 6, 0.08, 0.09, 0.14, 1.0);
                spark_pip_egl_fill_rect(egl, sx, sy, sw, sh, 0.22, 0.25, 0.34, 1.0);
                let vol_ratio = (vol / 100.0).clamp(0.0, 1.0);
                let vol_fill_w = (sw as f64 * vol_ratio).round() as i32;
                let (fr, fg, fb) = if muted { (0.45, 0.48, 0.56) } else { (br, bg, bb) };
                if vol_fill_w > 0 {
                    spark_pip_egl_fill_rect(egl, sx, sy, vol_fill_w, sh, fr, fg, fb, 1.0);
                }
                let knob_x = (sx + vol_fill_w - 2).clamp(sx, sx + sw - 4);
                spark_pip_egl_fill_rect(egl, knob_x, sy - 3, 4, sh + 6, 0.95, 0.96, 0.99, 1.0);
            }

            // Transient vertical opacity indicator on left edge after scrolling
            if self.opacity_hud_until.is_some_and(|t| now < t) {
                let hud_w = 4;
                let hud_h = (h - 48).max(40);
                let hud_x = 10;
                let hud_y = (h - hud_h) / 2;
                let norm = ((self.opacity - MIN_OPACITY) / (MAX_OPACITY - MIN_OPACITY)).clamp(0.0, 1.0);
                let fill_h = (hud_h as f32 * norm).round() as i32;
                spark_pip_egl_fill_rect(egl, hud_x - 1, hud_y - 1, hud_w + 2, hud_h + 2, 0.06, 0.07, 0.11, 1.0);
                if fill_h > 0 {
                    spark_pip_egl_fill_rect(egl, hud_x, hud_y + hud_h - fill_h, hud_w, fill_h, br, bg, bb, 1.0);
                }
            }
        }
    }
}

impl Dispatch<wl_registry::WlRegistry, ()> for PipState {
    fn event(
        s: &mut Self,
        reg: &wl_registry::WlRegistry,
        ev: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_registry::Event::Global { name, interface, version } = ev {
            match interface.as_str() {
                "wl_compositor" if s.compositor.is_none() => {
                    s.compositor = Some(reg.bind(name, version.min(5), qh, ()));
                }
                "zwlr_layer_shell_v1" if s.layer_shell.is_none() => {
                    s.layer_shell = Some(reg.bind(name, version.min(4), qh, ()));
                }
                "wl_seat" if s.seat.is_none() => {
                    s.seat = Some(reg.bind(name, version.min(7), qh, ()));
                }
                "zwp_relative_pointer_manager_v1" if s.relative_pointer_mgr.is_none() => {
                    s.relative_pointer_mgr = Some(reg.bind(name, version.min(1), qh, ()));
                    s.ensure_relative_pointer(qh);
                }
                "wl_output" => {
                    let _: wl_output::WlOutput = reg.bind(name, version.min(4), qh, ());
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1, ()> for PipState {
    fn event(
        _: &mut Self,
        _: &zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1,
        _: zwp_relative_pointer_manager_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<zwp_relative_pointer_v1::ZwpRelativePointerV1, ()> for PipState {
    fn event(
        s: &mut Self,
        _: &zwp_relative_pointer_v1::ZwpRelativePointerV1,
        ev: zwp_relative_pointer_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let zwp_relative_pointer_v1::Event::RelativeMotion { dx, dy, .. } = ev
            && s.left_down
            && !s.dragging_volume
        {
            if let Some(corner) = s.active_resize {
                s.rel_press_dx += dx;
                s.rel_press_dy += dy;
                s.apply_resize_delta(corner, s.rel_press_dx, s.rel_press_dy);
            } else {
                if !s.dragging {
                    s.rel_press_dx += dx;
                    s.rel_press_dy += dy;
                    if s.rel_press_dx * s.rel_press_dx + s.rel_press_dy * s.rel_press_dy > 16.0 {
                        s.dragging = true;
                        s.drag_accum_x = s.rel_press_dx;
                        s.drag_accum_y = s.rel_press_dy;
                    }
                } else {
                    s.drag_accum_x += dx;
                    s.drag_accum_y += dy;
                }
                if s.dragging {
                    s.apply_drag_accum();
                }
            }
        }
    }
}

impl Dispatch<wl_compositor::WlCompositor, ()> for PipState {
    fn event(_: &mut Self, _: &wl_compositor::WlCompositor, _: wl_compositor::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_surface::WlSurface, ()> for PipState {
    fn event(_: &mut Self, _: &wl_surface::WlSurface, _: wl_surface::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}
impl Dispatch<wl_output::WlOutput, ()> for PipState {
    fn event(
        s: &mut Self,
        _: &wl_output::WlOutput,
        ev: wl_output::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            wl_output::Event::Mode {
                flags: WEnum::Value(flags),
                width,
                height,
                ..
            } if flags.contains(wl_output::Mode::Current) => {
                if width > s.output_phys_w {
                    s.output_phys_w = width;
                }
                if height > s.output_phys_h {
                    s.output_phys_h = height;
                }
            }
            wl_output::Event::Scale { factor } => {
                if factor > 0 {
                    s.output_scale = factor;
                }
            }
            _ => {}
        }
    }
}
impl Dispatch<zwlr_layer_shell_v1::ZwlrLayerShellV1, ()> for PipState {
    fn event(_: &mut Self, _: &zwlr_layer_shell_v1::ZwlrLayerShellV1, _: zwlr_layer_shell_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<wl_seat::WlSeat, ()> for PipState {
    fn event(
        s: &mut Self,
        seat: &wl_seat::WlSeat,
        ev: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = ev
        {
            if caps.contains(wl_seat::Capability::Pointer) && s.pointer.is_none() {
                s.pointer = Some(seat.get_pointer(qh, ()));
                s.ensure_relative_pointer(qh);
            }
            if caps.contains(wl_seat::Capability::Keyboard) && s.keyboard.is_none() {
                s.keyboard = Some(seat.get_keyboard(qh, ()));
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for PipState {
    fn event(
        s: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        ev: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            wl_keyboard::Event::RepeatInfo { rate, delay } => {
                if rate > 0 {
                    s.repeat_rate_ms = (1000 / rate as u64).max(20);
                } else {
                    s.repeat_rate_ms = 0;
                }
                if delay >= 0 {
                    s.repeat_delay_ms = delay as u64;
                }
            }
            wl_keyboard::Event::Leave { .. } => {
                s.held_key = None;
            }
            wl_keyboard::Event::Key { key, state: WEnum::Value(state), .. } => match state {
                wl_keyboard::KeyState::Pressed => {
                    match key {
                        KEY_SPACE | KEY_PLAYPAUSE => {
                            let _ = s.mpv.command("cycle", &["pause"]);
                            s.dirty_overlay = true;
                        }
                        KEY_PLAY | KEY_PLAYCD => {
                            let _ = s.mpv.set_property("pause", false);
                            s.dirty_overlay = true;
                        }
                        KEY_PAUSE | KEY_PAUSECD => {
                            let _ = s.mpv.set_property("pause", true);
                            s.dirty_overlay = true;
                        }
                        KEY_MUTE => {
                            let muted = s.mpv.get_property::<bool>("mute").unwrap_or(false);
                            if muted {
                                let vol = s.mpv.get_property::<f64>("volume").unwrap_or(80.0);
                                if vol <= 0.01 {
                                    let _ = s.mpv.set_property("volume", 80.0_f64);
                                }
                                let _ = s.mpv.set_property("mute", false);
                            } else {
                                let _ = s.mpv.set_property("mute", true);
                            }
                            s.vol_hud_until = Some(Instant::now() + Duration::from_millis(900));
                            s.dirty_overlay = true;
                        }
                        KEY_NEXTSONG => s.push_media_action(PipMediaAction::Next),
                        KEY_PREVIOUSSONG => s.push_media_action(PipMediaAction::Prev),
                        KEY_STOP | KEY_STOPCD => s.push_media_action(PipMediaAction::Stop),
                        _ if s.handle_repeatable_key(key) => {
                            if s.repeat_rate_ms > 0 {
                                s.held_key = Some((
                                    key,
                                    Instant::now() + Duration::from_millis(s.repeat_delay_ms),
                                ));
                            }
                        }
                        _ => {}
                    }
                }
                wl_keyboard::KeyState::Released => {
                    if s.held_key.is_some_and(|(k, _)| k == key) {
                        s.held_key = None;
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }
}

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, ()> for PipState {
    fn event(
        s: &mut Self,
        layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        ev: zwlr_layer_surface_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer_surface.ack_configure(serial);
                if s.active_resize.is_none() && !s.dirty_size {
                    if width > 0 {
                        s.width = width as i32;
                    }
                    if height > 0 {
                        s.height = height as i32;
                    }
                }
                s.configured = true;
            }
            zwlr_layer_surface_v1::Event::Closed => {
                s.closed = true;
            }
            _ => {}
        }
    }
}

impl Dispatch<wl_pointer::WlPointer, ()> for PipState {
    fn event(
        s: &mut Self,
        _: &wl_pointer::WlPointer,
        ev: wl_pointer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match ev {
            wl_pointer::Event::Enter { surface_x, surface_y, .. } => {
                s.hovering = true;
                s.pointer_x = surface_x;
                s.pointer_y = surface_y;
                s.dirty_overlay = true;
            }
            wl_pointer::Event::Leave { .. } => {
                s.hovering = false;
                if !s.left_down || s.relative_pointer.is_none() {
                    s.left_down = false;
                    s.reset_drag_state();
                }
                s.dirty_overlay = true;
            }
            wl_pointer::Event::Motion { surface_x, surface_y, .. } => {
                let prev_close = s.in_close_btn(s.pointer_x, s.pointer_y);
                let prev_mute = s.in_mute_btn(s.pointer_x, s.pointer_y);
                let prev_corner = s.corner_at(s.pointer_x, s.pointer_y);
                s.pointer_x = surface_x;
                s.pointer_y = surface_y;
                if prev_close != s.in_close_btn(surface_x, surface_y)
                    || prev_mute != s.in_mute_btn(surface_x, surface_y)
                    || prev_corner != s.corner_at(surface_x, surface_y)
                {
                    s.dirty_overlay = true;
                }
                if s.dragging_volume {
                    s.set_volume_from_x(surface_x);
                    return;
                }
                // When zwp_relative_pointer_v1 is bound, RelativeMotion handles drag/resize 1:1 with zero drift.
                if s.left_down && s.relative_pointer.is_none() {
                    if let Some(corner) = s.active_resize {
                        let real_dx = consume_await(surface_x - s.drag_last_x, &mut s.drag_await_x);
                        let real_dy = consume_await(surface_y - s.drag_last_y, &mut s.drag_await_y);
                        s.drag_last_x = surface_x;
                        s.drag_last_y = surface_y;
                        let prev_r = s.margin_right;
                        let prev_b = s.margin_bottom;
                        s.rel_press_dx += real_dx;
                        s.rel_press_dy += real_dy;
                        s.apply_resize_delta(corner, s.rel_press_dx, s.rel_press_dy);
                        s.drag_await_x += (s.margin_right - prev_r) as f64;
                        s.drag_await_y += (s.margin_bottom - prev_b) as f64;
                    } else {
                        if !s.dragging {
                            let dx = surface_x - s.press_x;
                            let dy = surface_y - s.press_y;
                            if dx * dx + dy * dy > 16.0 {
                                s.dragging = true;
                                s.drag_last_x = s.press_x;
                                s.drag_last_y = s.press_y;
                                s.drag_await_x = 0.0;
                                s.drag_await_y = 0.0;
                                s.drag_accum_x = 0.0;
                                s.drag_accum_y = 0.0;
                            }
                        }
                        if s.dragging {
                            let real_dx = consume_await(surface_x - s.drag_last_x, &mut s.drag_await_x);
                            let real_dy = consume_await(surface_y - s.drag_last_y, &mut s.drag_await_y);
                            s.drag_last_x = surface_x;
                            s.drag_last_y = surface_y;
                            s.drag_accum_x += real_dx;
                            s.drag_accum_y += real_dy;
                            let (mr_delta, mb_delta) = s.apply_drag_accum();
                            if mr_delta != 0 || mb_delta != 0 {
                                s.drag_await_x += mr_delta as f64;
                                s.drag_await_y += mb_delta as f64;
                            }
                        }
                    }
                }
            }
            wl_pointer::Event::Button { button, state: WEnum::Value(state), .. } => {
                if button == BTN_RIGHT && state == wl_pointer::ButtonState::Pressed {
                    s.closed = true;
                    return;
                }
                if button == BTN_LEFT {
                    match state {
                        wl_pointer::ButtonState::Pressed => {
                            if s.in_close_btn(s.pointer_x, s.pointer_y) {
                                s.closed = true;
                                return;
                            }
                            if s.in_mute_btn(s.pointer_x, s.pointer_y) {
                                let _ = s.mpv.command("cycle", &["mute"]);
                                s.last_click_at = None;
                                s.dirty_overlay = true;
                                return;
                            }
                            if s.in_vol_slider(s.pointer_x, s.pointer_y) {
                                s.left_down = true;
                                s.reset_drag_state();
                                s.dragging_volume = true;
                                s.last_click_at = None;
                                s.set_volume_from_x(s.pointer_x);
                                return;
                            }
                            s.left_down = true;
                            s.reset_drag_state();
                            s.press_x = s.pointer_x;
                            s.press_y = s.pointer_y;
                            s.drag_last_x = s.pointer_x;
                            s.drag_last_y = s.pointer_y;
                            if let Some(corner) = s.corner_at(s.pointer_x, s.pointer_y) {
                                s.active_resize = Some(corner);
                                s.resize_start_w = s.width;
                                s.resize_start_h = s.height;
                                s.resize_start_mr = s.margin_right;
                                s.resize_start_mb = s.margin_bottom;
                                s.dirty_overlay = true;
                            }
                        }
                        wl_pointer::ButtonState::Released => {
                            let was_drag = s.dragging;
                            let was_vol_drag = s.dragging_volume;
                            let was_resize = s.active_resize.is_some();
                            s.left_down = false;
                            s.reset_drag_state();
                            if was_resize || was_vol_drag {
                                s.dirty_overlay = true;
                            } else if !was_drag {
                                if s.in_seek_bar(s.pointer_x, s.pointer_y) {
                                    let dur = s.mpv.get_property::<f64>("duration").unwrap_or(0.0);
                                    if dur > 0.0 {
                                        let (bx, _, bw, _) = s.seek_bar_bounds();
                                        let ratio = ((s.pointer_x - bx as f64) / bw.max(1) as f64)
                                            .clamp(0.0, 1.0);
                                        let target = ratio * dur;
                                        let _ = s.mpv.set_property("time-pos", target);
                                    }
                                    s.last_click_at = None;
                                    s.dirty_overlay = true;
                                } else {
                                    let now = Instant::now();
                                    let is_dbl = s
                                        .last_click_at
                                        .is_some_and(|prev| now.duration_since(prev).as_millis() < 300);
                                    if is_dbl {
                                        // Undo the pause toggled by the first click of the double-click
                                        let _ = s.mpv.command("cycle", &["pause"]);
                                        s.enter_fullscreen = true;
                                        s.closed = true;
                                        s.last_click_at = None;
                                    } else {
                                        let _ = s.mpv.command("cycle", &["pause"]);
                                        s.last_click_at = Some(now);
                                        s.dirty_overlay = true;
                                    }
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            wl_pointer::Event::Axis {
                axis: WEnum::Value(wl_pointer::Axis::VerticalScroll),
                value,
                ..
            } => {
                if value.abs() > 0.01 {
                    let delta = if value.abs() >= 5.0 {
                        if value < 0.0 { OPACITY_STEP } else { -OPACITY_STEP }
                    } else {
                        ((-value / 15.0) as f32 * OPACITY_STEP).clamp(-0.10, 0.10)
                    };
                    let next = (s.opacity + delta).clamp(MIN_OPACITY, MAX_OPACITY);
                    if (next - s.opacity).abs() > 0.001 {
                        s.opacity = next;
                        s.opacity_hud_until = Some(Instant::now() + Duration::from_millis(900));
                        s.dirty_overlay = true;
                    }
                }
            }
            _ => {}
        }
    }
}

pub struct WaylandPipSession {
    stop_flag: Arc<AtomicBool>,
    closed_flag: Arc<AtomicBool>,
    fullscreen_flag: Arc<AtomicBool>,
    media_actions: Arc<Mutex<Vec<PipMediaAction>>>,
    thread: Option<JoinHandle<()>>,
}

impl WaylandPipSession {
    pub fn start(
        mpv: Arc<Mpv>,
        egui_ctx: egui::Context,
        width: i32,
        height: i32,
        saved_vid: String,
    ) -> Option<Self> {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let closed_flag = Arc::new(AtomicBool::new(false));
        let fullscreen_flag = Arc::new(AtomicBool::new(false));
        let media_actions = Arc::new(Mutex::new(Vec::new()));
        let (tx_ok, rx_ok) = std::sync::mpsc::channel::<bool>();

        let stop_t = Arc::clone(&stop_flag);
        let closed_t = Arc::clone(&closed_flag);
        let fs_t = Arc::clone(&fullscreen_flag);
        let ma_t = Arc::clone(&media_actions);

        let handle = thread::Builder::new()
            .name("sparkmpv-wl-pip".to_string())
            .spawn(move || {
                let _ = run_pip_loop(
                    mpv,
                    egui_ctx.clone(),
                    width,
                    height,
                    saved_vid,
                    stop_t,
                    fs_t,
                    ma_t,
                    tx_ok,
                );
                closed_t.store(true, Ordering::Release);
                egui_ctx.request_repaint();
            })
            .ok()?;

        match rx_ok.recv() {
            Ok(true) => Some(Self {
                stop_flag,
                closed_flag,
                fullscreen_flag,
                media_actions,
                thread: Some(handle),
            }),
            _ => {
                stop_flag.store(true, Ordering::Release);
                let _ = handle.join();
                None
            }
        }
    }

    pub fn is_closed(&self) -> bool {
        self.closed_flag.load(Ordering::Acquire)
    }

    pub fn wants_fullscreen(&self) -> bool {
        self.fullscreen_flag.load(Ordering::Acquire)
    }

    pub fn take_media_actions(&self) -> Vec<PipMediaAction> {
        self.media_actions
            .lock()
            .map(|mut q| std::mem::take(&mut *q))
            .unwrap_or_default()
    }

    pub fn stop_and_join(mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

impl Drop for WaylandPipSession {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PipMediaKind {
    Video,
    Audio,
    Tracker,
}

fn detect_media_kind(mpv: &Mpv) -> (PipMediaKind, Option<String>) {
    let idle = mpv.get_property::<bool>("idle-active").unwrap_or(false)
        || mpv.get_property::<bool>("eof-reached").unwrap_or(false);
    if idle {
        return (PipMediaKind::Video, None);
    }
    let Ok(path) = mpv.get_property::<String>("path") else {
        return (PipMediaKind::Video, None);
    };
    let (is_tracker, is_audio) =
        crate::player::classify_audio_or_tracker(std::path::Path::new(&path));
    let kind = if is_tracker {
        PipMediaKind::Tracker
    } else if is_audio {
        PipMediaKind::Audio
    } else {
        PipMediaKind::Video
    };
    (kind, Some(path))
}

struct RgbaCanvas {
    w: i32,
    h: i32,
    pixels: Vec<u8>,
}

impl RgbaCanvas {
    fn new(w: i32, h: i32) -> Self {
        let w = w.max(1);
        let h = h.max(1);
        Self {
            w,
            h,
            pixels: vec![0u8; (w * h * 4) as usize],
        }
    }

    fn resize_if_needed(&mut self, w: i32, h: i32) {
        let w = w.max(1);
        let h = h.max(1);
        if self.w != w || self.h != h {
            self.w = w;
            self.h = h;
            self.pixels.resize((w * h * 4) as usize, 0);
        }
    }

    fn clear(&mut self, r: u8, g: u8, b: u8) {
        for px in self.pixels.chunks_exact_mut(4) {
            px[0] = r;
            px[1] = g;
            px[2] = b;
            px[3] = 255;
        }
    }

    #[inline]
    fn blend_px(&mut self, x: i32, y: i32, r: u8, g: u8, b: u8, a: u8) {
        if x < 0 || y < 0 || x >= self.w || y >= self.h || a == 0 {
            return;
        }
        let idx = ((y * self.w + x) * 4) as usize;
        if a == 255 {
            self.pixels[idx] = r;
            self.pixels[idx + 1] = g;
            self.pixels[idx + 2] = b;
            self.pixels[idx + 3] = 255;
        } else {
            let af = a as u32;
            let ia = 255 - af;
            self.pixels[idx] = ((r as u32 * af + self.pixels[idx] as u32 * ia) / 255) as u8;
            self.pixels[idx + 1] =
                ((g as u32 * af + self.pixels[idx + 1] as u32 * ia) / 255) as u8;
            self.pixels[idx + 2] =
                ((b as u32 * af + self.pixels[idx + 2] as u32 * ia) / 255) as u8;
            self.pixels[idx + 3] = 255;
        }
    }

    fn fill_rect_blend(&mut self, x0: i32, y0: i32, w: i32, h: i32, r: u8, g: u8, b: u8, a: u8) {
        if w <= 0 || h <= 0 || a == 0 {
            return;
        }
        let sx = x0.max(0);
        let sy = y0.max(0);
        let ex = (x0 + w).min(self.w);
        let ey = (y0 + h).min(self.h);
        for y in sy..ey {
            for x in sx..ex {
                self.blend_px(x, y, r, g, b, a);
            }
        }
    }

    fn draw_rect_stroke(&mut self, x0: i32, y0: i32, w: i32, h: i32, r: u8, g: u8, b: u8, a: u8) {
        if w <= 0 || h <= 0 {
            return;
        }
        self.fill_rect_blend(x0, y0, w, 1, r, g, b, a);
        self.fill_rect_blend(x0, y0 + h - 1, w, 1, r, g, b, a);
        self.fill_rect_blend(x0, y0, 1, h, r, g, b, a);
        self.fill_rect_blend(x0 + w - 1, y0, 1, h, r, g, b, a);
    }

    fn fill_circle_blend(&mut self, cx: f32, cy: f32, rad: f32, r: u8, g: u8, b: u8, a: u8) {
        if rad <= 0.0 || a == 0 {
            return;
        }
        let sx = (cx - rad - 1.0).floor().max(0.0) as i32;
        let ex = (cx + rad + 1.0).ceil().min((self.w - 1) as f32) as i32;
        let sy = (cy - rad - 1.0).floor().max(0.0) as i32;
        let ey = (cy + rad + 1.0).ceil().min((self.h - 1) as f32) as i32;
        for y in sy..=ey {
            let dy = y as f32 + 0.5 - cy;
            for x in sx..=ex {
                let dx = x as f32 + 0.5 - cx;
                let d = (dx * dx + dy * dy).sqrt();
                let cov = (rad + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, r, g, b, (a as f32 * cov) as u8);
                }
            }
        }
    }

    fn draw_circle_stroke(
        &mut self,
        cx: f32,
        cy: f32,
        rad: f32,
        thick: f32,
        r: u8,
        g: u8,
        b: u8,
        a: u8,
    ) {
        if rad <= 0.0 || a == 0 {
            return;
        }
        let half = (thick * 0.5).max(0.5);
        let sx = (cx - rad - half - 1.0).floor().max(0.0) as i32;
        let ex = (cx + rad + half + 1.0).ceil().min((self.w - 1) as f32) as i32;
        let sy = (cy - rad - half - 1.0).floor().max(0.0) as i32;
        let ey = (cy + rad + half + 1.0).ceil().min((self.h - 1) as f32) as i32;
        for y in sy..=ey {
            let dy = y as f32 + 0.5 - cy;
            for x in sx..=ex {
                let dx = x as f32 + 0.5 - cx;
                let dist = ((dx * dx + dy * dy).sqrt() - rad).abs();
                let cov = (half + 0.5 - dist).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, r, g, b, (a as f32 * cov) as u8);
                }
            }
        }
    }

    fn draw_line_blend(
        &mut self,
        x0: f32,
        y0: f32,
        x1: f32,
        y1: f32,
        thick: f32,
        r: u8,
        g: u8,
        b: u8,
        a: u8,
    ) {
        let half = (thick * 0.5).max(0.5);
        let min_x = x0.min(x1) - half - 1.0;
        let max_x = x0.max(x1) + half + 1.0;
        let min_y = y0.min(y1) - half - 1.0;
        let max_y = y0.max(y1) + half + 1.0;
        let sx = min_x.floor().max(0.0) as i32;
        let ex = max_x.ceil().min((self.w - 1) as f32) as i32;
        let sy = min_y.floor().max(0.0) as i32;
        let ey = max_y.ceil().min((self.h - 1) as f32) as i32;
        let vx = x1 - x0;
        let vy = y1 - y0;
        let len2 = vx * vx + vy * vy;
        for y in sy..=ey {
            let py = y as f32 + 0.5;
            for x in sx..=ex {
                let px = x as f32 + 0.5;
                let d = if len2 < 1e-4 {
                    ((px - x0) * (px - x0) + (py - y0) * (py - y0)).sqrt()
                } else {
                    let t = (((px - x0) * vx + (py - y0) * vy) / len2).clamp(0.0, 1.0);
                    let qx = x0 + t * vx;
                    let qy = y0 + t * vy;
                    ((px - qx) * (px - qx) + (py - qy) * (py - qy)).sqrt()
                };
                let cov = (half + 0.5 - d).clamp(0.0, 1.0);
                if cov > 0.0 {
                    self.blend_px(x, y, r, g, b, (a as f32 * cov) as u8);
                }
            }
        }
    }

    fn draw_text_3x5(&mut self, text: &str, x: i32, y: i32, scale: i32, r: u8, g: u8, b: u8, a: u8) {
        let s = scale.max(1);
        let mut cx = x;
        for ch in text.chars() {
            let rows = glyph_3x5(ch.to_ascii_uppercase());
            for (ry, row) in rows.iter().enumerate() {
                for rx in 0..3 {
                    if (row >> (2 - rx)) & 1 != 0 {
                        self.fill_rect_blend(
                            cx + rx * s,
                            y + ry as i32 * s,
                            s,
                            s,
                            r,
                            g,
                            b,
                            a,
                        );
                    }
                }
            }
            cx += 4 * s;
        }
    }
}

fn glyph_3x5(c: char) -> [u8; 5] {
    match c {
        '0' => [0b111, 0b101, 0b101, 0b101, 0b111],
        '1' => [0b010, 0b110, 0b010, 0b010, 0b111],
        '2' => [0b111, 0b001, 0b111, 0b100, 0b111],
        '3' => [0b111, 0b001, 0b111, 0b001, 0b111],
        '4' => [0b101, 0b101, 0b111, 0b001, 0b001],
        '5' => [0b111, 0b100, 0b111, 0b001, 0b111],
        '6' => [0b111, 0b100, 0b111, 0b101, 0b111],
        '7' => [0b111, 0b001, 0b001, 0b010, 0b010],
        '8' => [0b111, 0b101, 0b111, 0b101, 0b111],
        '9' => [0b111, 0b101, 0b111, 0b001, 0b111],
        'A' => [0b111, 0b101, 0b111, 0b101, 0b101],
        'B' => [0b110, 0b101, 0b110, 0b101, 0b110],
        'C' => [0b111, 0b100, 0b100, 0b100, 0b111],
        'D' => [0b110, 0b101, 0b101, 0b101, 0b110],
        'E' => [0b111, 0b100, 0b110, 0b100, 0b111],
        'F' => [0b111, 0b100, 0b110, 0b100, 0b100],
        'G' => [0b111, 0b100, 0b101, 0b101, 0b111],
        'H' => [0b101, 0b101, 0b111, 0b101, 0b101],
        'I' => [0b111, 0b010, 0b010, 0b010, 0b111],
        'J' => [0b001, 0b001, 0b001, 0b101, 0b111],
        'K' => [0b101, 0b101, 0b110, 0b101, 0b101],
        'L' => [0b100, 0b100, 0b100, 0b100, 0b111],
        'M' => [0b101, 0b111, 0b111, 0b101, 0b101],
        'N' => [0b111, 0b101, 0b101, 0b101, 0b101],
        'O' => [0b111, 0b101, 0b101, 0b101, 0b111],
        'P' => [0b111, 0b101, 0b111, 0b100, 0b100],
        'Q' => [0b111, 0b101, 0b101, 0b111, 0b001],
        'R' => [0b110, 0b101, 0b110, 0b101, 0b101],
        'S' => [0b111, 0b100, 0b111, 0b001, 0b111],
        'T' => [0b111, 0b010, 0b010, 0b010, 0b010],
        'U' => [0b101, 0b101, 0b101, 0b101, 0b111],
        'V' => [0b101, 0b101, 0b101, 0b101, 0b010],
        'W' => [0b101, 0b101, 0b111, 0b111, 0b101],
        'X' => [0b101, 0b101, 0b010, 0b101, 0b101],
        'Y' => [0b101, 0b101, 0b010, 0b010, 0b010],
        'Z' => [0b111, 0b001, 0b010, 0b100, 0b111],
        '-' => [0b000, 0b000, 0b111, 0b000, 0b000],
        '#' => [0b101, 0b111, 0b101, 0b111, 0b101],
        '=' => [0b000, 0b111, 0b000, 0b111, 0b000],
        '.' => [0b000, 0b000, 0b000, 0b000, 0b010],
        ':' => [0b000, 0b010, 0b000, 0b010, 0b000],
        _ => [0, 0, 0, 0, 0],
    }
}

struct CoverRgba {
    dim: usize,
    rgba: Vec<u8>,
}

struct CdPipState {
    cover_slot: Arc<Mutex<(String, Option<CoverRgba>)>>,
    active_cover: Option<(String, CoverRgba)>,
    pitch_hz: f32,
}

impl CdPipState {
    fn new() -> Self {
        Self {
            cover_slot: Arc::new(Mutex::new((String::new(), None))),
            active_cover: None,
            pitch_hz: 0.0,
        }
    }

    fn ensure_cover(&mut self, cur_path: &str) {
        let need_spawn = self
            .cover_slot
            .lock()
            .map(|g| g.0 != cur_path)
            .unwrap_or(false);
        if need_spawn {
            if let Ok(mut g) = self.cover_slot.lock() {
                g.0 = cur_path.to_string();
                g.1 = None;
            }
            self.active_cover = None;
            let slot = Arc::clone(&self.cover_slot);
            let path_bg = cur_path.to_string();
            let _ = thread::Builder::new()
                .name("sparkmpv-pip-cover".to_string())
                .spawn(move || {
                    let out = std::process::Command::new("ffmpeg")
                        .args([
                            "-y",
                            "-i",
                            &path_bg,
                            "-an",
                            "-vcodec",
                            "png",
                            "-frames:v",
                            "1",
                            "-f",
                            "image2pipe",
                            "-",
                        ])
                        .output();
                    if let Ok(o) = out
                        && o.status.success()
                        && let Ok(img) = image::load_from_memory(&o.stdout)
                    {
                        let img = crate::player::trim_black_bars(img);
                        let side = img.width().min(img.height());
                        if side > 0 {
                            let square = img.crop_imm(
                                (img.width() - side) / 2,
                                (img.height() - side) / 2,
                                side,
                                side,
                            );
                            let dim = side.clamp(64, 384);
                            let scaled = if side == dim {
                                square.to_rgba8()
                            } else {
                                square
                                    .resize_exact(dim, dim, image::imageops::FilterType::Triangle)
                                    .to_rgba8()
                            };
                            let mut rgba = scaled.into_raw();
                            let half = dim as f32 * 0.5;
                            for y in 0..dim {
                                for x in 0..dim {
                                    let dx = (x as f32 + 0.5 - half) / half;
                                    let dy = (y as f32 + 0.5 - half) / half;
                                    let r2 = dx * dx + dy * dy;
                                    let idx = ((y * dim + x) * 4) as usize;
                                    if r2 > 1.0 || r2 < 0.036 {
                                        rgba[idx + 3] = 0;
                                    }
                                }
                            }
                            if let Ok(mut g) = slot.lock()
                                && g.0 == path_bg
                            {
                                g.1 = Some(CoverRgba {
                                    dim: dim as usize,
                                    rgba,
                                });
                            }
                        }
                    }
                });
        }
        if self.active_cover.as_ref().map(|(p, _)| p.as_str()) != Some(cur_path)
            && let Ok(mut g) = self.cover_slot.lock()
            && let Some(cov) = g.1.take()
        {
            self.active_cover = Some((cur_path.to_string(), cov));
        }
    }

    fn render(&mut self, canvas: &mut RgbaCanvas, cur_path: Option<&str>, t: f32, paused: bool) {
        canvas.clear(8, 10, 18);
        if let Some(p) = cur_path {
            self.ensure_cover(p);
        }
        let cyan = crate::accent_cyan();
        let purple = crate::accent_purple();
        let green = crate::accent_green();
        let orange = crate::accent_orange();
        let dark_bg = crate::bg_dark();

        let (samples, raw_pitch, _bass) = if paused {
            ([0.0_f32; 256], 0.0_f32, 0.0_f32)
        } else {
            crate::vu_meter::latest_audio_snapshot().unwrap_or(([0.0_f32; 256], 0.0, 0.0))
        };
        if paused {
            self.pitch_hz = 0.0;
        } else if raw_pitch > 32.0 && raw_pitch < 1500.0 {
            if self.pitch_hz == 0.0 || (raw_pitch - self.pitch_hz).abs() > self.pitch_hz * 0.18 {
                self.pitch_hz = raw_pitch;
            } else {
                self.pitch_hz += (raw_pitch - self.pitch_hz) * 0.22;
            }
        }

        let w = canvas.w as f32;
        let h = canvas.h as f32;
        let show_hud = h >= 190.0 && w >= 200.0;
        let cx = w * 0.5;
        let cy = if show_hud { (h - 32.0) * 0.5 } else { h * 0.5 };
        let radius = (w.min(if show_hud { h - 44.0 } else { h }) * 0.43).max(24.0);
        let angle = t * 1.85;
        let (sa, ca) = angle.sin_cos();

        canvas.fill_circle_blend(cx + 5.0, cy + 7.0, radius * 1.01, 0, 0, 0, 140);

        if let Some((_, ref cov)) = self.active_cover {
            let sx = (cx - radius - 1.0).floor().max(0.0) as i32;
            let ex = (cx + radius + 1.0).ceil().min(w - 1.0) as i32;
            let sy = (cy - radius - 1.0).floor().max(0.0) as i32;
            let ey = (cy + radius + 1.0).ceil().min(h - 1.0) as i32;
            let dim_f = cov.dim as f32;
            let max_i = (cov.dim - 1) as i32;
            for y in sy..=ey {
                let dy = (y as f32 + 0.5 - cy) / radius;
                for x in sx..=ex {
                    let dx = (x as f32 + 0.5 - cx) / radius;
                    let r = (dx * dx + dy * dy).sqrt();
                    if r <= 1.0 + 1.0 / radius {
                        let cov_a = ((1.0 - r) * radius + 0.5).clamp(0.0, 1.0);
                        let u = (0.5 + 0.34 * (dx * ca + dy * sa)).clamp(0.0, 1.0);
                        let v = (0.5 + 0.34 * (-dx * sa + dy * ca)).clamp(0.0, 1.0);
                        let tx = (u * (dim_f - 1.0)).round() as i32;
                        let ty = (v * (dim_f - 1.0)).round() as i32;
                        let tidx = ((ty.clamp(0, max_i) as usize * cov.dim)
                            + tx.clamp(0, max_i) as usize)
                            * 4;
                        let a = (cov.rgba[tidx + 3] as f32 * cov_a) as u8;
                        canvas.blend_px(x, y, cov.rgba[tidx], cov.rgba[tidx + 1], cov.rgba[tidx + 2], a);
                    }
                }
            }
        } else {
            canvas.fill_circle_blend(cx, cy, radius, 24, 30, 46, 255);
            for ring in [0.88_f32, 0.72, 0.56, 0.40] {
                canvas.draw_circle_stroke(cx, cy, radius * ring, 1.0, cyan.r(), cyan.g(), cyan.b(), 50);
            }
            let spx = cx + ca * radius * 0.62;
            let spy = cy + sa * radius * 0.62;
            canvas.fill_circle_blend(spx, spy, radius * 0.08, purple.r(), purple.g(), purple.b(), 255);
        }

        // Fixed iridescent cyan & purple sheen wedges
        let sx = (cx - radius).floor().max(0.0) as i32;
        let ex = (cx + radius).ceil().min(w - 1.0) as i32;
        let sy = (cy - radius).floor().max(0.0) as i32;
        let ey = (cy + radius).ceil().min(h - 1.0) as i32;
        for y in sy..=ey {
            let dy = y as f32 + 0.5 - cy;
            for x in sx..=ex {
                let dx = x as f32 + 0.5 - cx;
                let r = (dx * dx + dy * dy).sqrt();
                if r > radius * 0.19 && r < radius * 0.98 {
                    let ang = dy.atan2(dx);
                    let d1 = (ang - 0.45).sin().abs();
                    let c1 = (ang - 0.45).cos();
                    if c1 > 0.88 && d1 < 0.30 {
                        canvas.blend_px(x, y, cyan.r(), cyan.g(), cyan.b(), 28);
                    } else if c1 < -0.88 && d1 < 0.30 {
                        canvas.blend_px(x, y, purple.r(), purple.g(), purple.b(), 28);
                    }
                }
            }
        }

        canvas.draw_circle_stroke(cx, cy, radius, 1.8, 220, 235, 255, 115);
        canvas.fill_circle_blend(cx, cy, radius * 0.19, 210, 225, 240, 175);
        canvas.draw_circle_stroke(cx, cy, radius * 0.19, 1.4, 255, 255, 255, 185);
        canvas.fill_circle_blend(cx, cy, radius * 0.085, 10, 12, 20, 255);

        // Live horizontal oscilloscope waveform overlaid on the spinning CD
        let wave_l = 8.0_f32;
        let wave_r = (w - 8.0).max(wave_l + 8.0);
        let wave_w = wave_r - wave_l;
        let wave_amp = (h * 0.14).max(12.0);
        let wave_top = 8.0_f32;
        let wave_bot = if show_hud { h - 46.0 } else { h - 10.0 };
        canvas.draw_line_blend(wave_l, cy, wave_r, cy, 1.0, cyan.r(), cyan.g(), cyan.b(), 50);
        let step = 4usize;
        let mut prev: Option<(f32, f32)> = None;
        for idx in (0..samples.len()).step_by(step) {
            let x = wave_l + (idx as f32 / (samples.len() - 1) as f32) * wave_w;
            let y = (cy - samples[idx] * wave_amp * 1.45).clamp(wave_top, wave_bot.max(wave_top));
            if let Some((px, py)) = prev {
                canvas.draw_line_blend(px, py, x, y, 4.0, purple.r(), purple.g(), purple.b(), 80);
                canvas.draw_line_blend(px, py, x, y, 1.8, cyan.r(), cyan.g(), cyan.b(), 255);
            }
            prev = Some((x, y));
        }

        // Compact musical note & Hz readout beneath the disc
        if show_hud {
            let hud_w = (w - 36.0).clamp(156.0, 280.0) as i32;
            let hud_h = 26i32;
            let hx = (canvas.w - hud_w) / 2;
            let hy = canvas.h - hud_h - 22;
            canvas.fill_rect_blend(hx, hy, hud_w, hud_h, dark_bg.r(), dark_bg.g(), dark_bg.b(), 218);
            canvas.draw_rect_stroke(hx, hy, hud_w, hud_h, cyan.r(), cyan.g(), cyan.b(), 95);
            if self.pitch_hz >= 32.0 && self.pitch_hz <= 2000.0 {
                const NAMES: [&str; 12] = [
                    "C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B",
                ];
                let exact_midi = 69.0 + 12.0 * (self.pitch_hz / 440.0).log2();
                let midi = exact_midi.round() as i32;
                let cents = (exact_midi - midi as f32) * 100.0;
                let note = format!("{}{}", NAMES[midi.rem_euclid(12) as usize], (midi / 12) - 1);
                let nc = if cents.abs() < 10.0 { green } else { orange };
                canvas.draw_text_3x5(&note, hx + 10, hy + 8, 2, nc.r(), nc.g(), nc.b(), 255);
                let hz_txt = format!("{:.1} HZ", self.pitch_hz);
                let tw = hz_txt.len() as i32 * 8;
                canvas.draw_text_3x5(
                    &hz_txt,
                    hx + hud_w - tw - 8,
                    hy + 8,
                    2,
                    cyan.r(),
                    cyan.g(),
                    cyan.b(),
                    255,
                );
            } else {
                let txt = "--  --.- HZ";
                let tw = txt.len() as i32 * 8;
                canvas.draw_text_3x5(txt, hx + (hud_w - tw) / 2, hy + 8, 2, 130, 140, 170, 255);
            }
        }
    }
}

struct TrackerPipState {
    data: Option<crate::player::ModTrackerData>,
}

impl TrackerPipState {
    fn new() -> Self {
        Self { data: None }
    }

    fn render(&mut self, canvas: &mut RgbaCanvas, cur_path: Option<&str>, t: f32) {
        canvas.clear(0, 0, 0);
        let cyan = crate::accent_cyan();
        let purple = crate::accent_purple();
        let green = crate::accent_green();
        let orange = crate::accent_orange();
        let red = crate::accent_red();

        let w = canvas.w as f32;
        let h = canvas.h as f32;
        let split_y = (h * (2.0 / 3.0)) as i32;
        let top_h = split_y.max(40) as f32;
        let cx0 = w * 0.5;
        let cy0 = top_h * 0.5;

        // Animated dot tunnel
        let (cr, cg, cb) = (cyan.r() as f32, cyan.g() as f32, cyan.b() as f32);
        let (pr, pg, pb) = (purple.r() as f32, purple.g() as f32, purple.b() as f32);
        const RINGS: usize = 18;
        const DOTS: usize = 36;
        let tunnel_r = w.max(top_h) * (0.43 + 0.04 * (t * 2.2).sin());
        let scroll = (t * 3.8).fract();
        let scale_ui = (w / 520.0).clamp(0.65, 1.4);
        for r_i in 0..RINGS {
            let depth_norm = ((r_i as f32) + (1.0 - scroll)) / (RINGS as f32);
            let z = 0.55 + depth_norm.powf(1.55) * 21.0;
            let persp = 1.75 / z;
            let ring_r = tunnel_r * persp;
            let ring_cx = cx0 + (t * 1.65 - z * 0.28).sin() * w * 0.18 * depth_norm;
            let ring_cy = cy0 + (t * 1.30 - z * 0.24).cos() * top_h * 0.14 * depth_norm;
            let fade = (1.0 - depth_norm).powf(0.85) * (depth_norm * 18.0).clamp(0.0, 1.0);
            let alpha = (fade * 215.0) as u8;
            if alpha < 10 {
                continue;
            }
            let dot_rad = ((0.65 + persp.powf(1.35) * 5.2) * scale_ui).clamp(0.8, 10.0);
            let z_w = t * 1.6 - z * 0.55;
            let z_m = t * 1.1 + z * 0.35;
            for d_i in 0..DOTS {
                let ang = d_i as f32 * std::f32::consts::TAU / DOTS as f32;
                let px = ring_cx + ang.cos() * ring_r;
                let py = ring_cy + ang.sin() * ring_r;
                if px < 0.0 || px >= w || py < 0.0 || py >= top_h {
                    continue;
                }
                let wave = (z_w + ang * 2.0).sin() * 0.5 + 0.5;
                let warm = (z_m - ang).cos() * 0.5 + 0.5;
                let rf = (pr * (1.0 - wave) + cr * wave + warm * 55.0).clamp(0.0, 255.0) as u8;
                let gf = (pg * (1.0 - wave) + cg * wave + (1.0 - warm) * 35.0).clamp(0.0, 255.0) as u8;
                let bf = (pb * (1.0 - wave) + cb * wave + 25.0).clamp(0.0, 255.0) as u8;
                if dot_rad < 1.6 {
                    canvas.blend_px(px as i32, py as i32, rf, gf, bf, alpha);
                } else {
                    canvas.fill_circle_blend(px, py, dot_rad, rf, gf, bf, alpha);
                }
            }
        }

        // Orbiting 3D wireframe cube with phosphor afterimage trails
        let pts3 = [
            [-1.0_f32, -1.0, -1.0],
            [1.0, -1.0, -1.0],
            [1.0, 1.0, -1.0],
            [-1.0, 1.0, -1.0],
            [-1.0, -1.0, 1.0],
            [1.0, -1.0, 1.0],
            [1.0, 1.0, 1.0],
            [-1.0, 1.0, 1.0],
        ];
        let edges: [(usize, usize); 12] = [
            (0, 1), (1, 2), (2, 3), (3, 0),
            (4, 5), (5, 6), (6, 7), (7, 4),
            (0, 4), (1, 5), (2, 6), (3, 7),
        ];
        let base_dim = w.min(top_h);
        let orbit_rx = w * 0.36;
        let orbit_ry = top_h * 0.12;
        let project = |tt: f32| -> [(f32, f32); 8] {
            let (ax, ay, az) = (tt * 0.75, tt * 1.15, tt * 0.45);
            let oa = tt * 0.95;
            let scale = base_dim * 0.24 * (1.0 + 0.35 * oa.sin());
            let ctr_x = cx0 + oa.cos() * orbit_rx;
            let ctr_y = cy0 + (tt * 1.35).cos() * orbit_ry;
            let ((sx, cx), (sy, cy), (sz, cz)) = (ax.sin_cos(), ay.sin_cos(), az.sin_cos());
            let mut out = [(0.0_f32, 0.0_f32); 8];
            for (i, &[x0, y0, z0]) in pts3.iter().enumerate() {
                let (y1, z1) = (y0 * cx - z0 * sx, y0 * sx + z0 * cx);
                let (x2, z2) = (x0 * cy + z1 * sy, -x0 * sy + z1 * cy);
                let (x3, y3) = (x2 * cz - y1 * sz, x2 * sz + y1 * cz);
                let fov = 3.8 / (z2 + 4.8);
                out[i] = (ctr_x + x3 * scale * fov, ctr_y + y3 * scale * fov);
            }
            out
        };
        for &(dt, a_mul, thick) in &[
            (0.20_f32, 0.09_f32, 1.0_f32),
            (0.11, 0.22, 1.2),
            (0.045, 0.42, 1.4),
            (0.0, 1.0, 2.0),
        ] {
            let prj = project((t - dt).max(0.0));
            let a = (255.0 * a_mul) as u8;
            for &(ea, eb) in &edges {
                let (x0, y0) = prj[ea];
                let (x1, y1) = prj[eb];
                if y0 < top_h || y1 < top_h {
                    canvas.draw_line_blend(x0, y0, x1, y1, thick, cyan.r(), cyan.g(), cyan.b(), a);
                }
            }
        }

        // Bottom 1/3: tracker pattern sheet with live per-channel VU meters
        let bot_y = split_y + 2;
        let bot_h = (canvas.h - bot_y).max(16);
        canvas.fill_rect_blend(0, bot_y, canvas.w, bot_h, 8, 12, 20, 255);
        canvas.draw_rect_stroke(0, bot_y, canvas.w, bot_h, cyan.r(), cyan.g(), cyan.b(), 100);

        if let Some(p) = cur_path
            && self.data.as_ref().map(|d| d.path.as_str()) != Some(p)
        {
            self.data = crate::player::parse_mod_patterns(p);
        }
        if let Some(ref data) = self.data
            && !data.timeline.is_empty()
        {
            let total_dur = data
                .timeline
                .last()
                .map(|r| r.0 + 0.12)
                .unwrap_or(1.0)
                .max(0.1);
            let wrapped = t % total_dur;
            let cur_idx = match data
                .timeline
                .binary_search_by(|r| r.0.partial_cmp(&wrapped).unwrap_or(std::cmp::Ordering::Equal))
            {
                Ok(i) => i,
                Err(i) => i.saturating_sub(1),
            };
            let chans = data.timeline[0].3.len().max(1);
            let usable_w = (canvas.w - 16).max(40);
            let row_num_w = (usable_w as f32 * 0.11) as i32;
            let chan_w = (usable_w - row_num_w) as f32 / chans as f32;
            let seg_gap = 2i32;
            let seg_h = 4i32;
            let step = seg_h + seg_gap;
            let seg_count = ((bot_h - 8) / step).max(4) as usize;
            let bar_w = (chan_w * 0.34).clamp(6.0, 24.0) as i32;

            for c_i in 0..chans {
                let col_left = 8.0 + row_num_w as f32 + chan_w * c_i as f32;
                let bx = (col_left + (chan_w - bar_w as f32) * 0.5) as i32;
                let (lvl, peak) =
                    crate::player::tracker_channel_vu(&data.timeline, cur_idx, c_i, wrapped);
                let lit = (lvl * seg_count as f32).round() as usize;
                let peak_idx = if peak > 0.04 {
                    Some(
                        ((peak * seg_count as f32).ceil() as usize)
                            .saturating_sub(1)
                            .min(seg_count - 1),
                    )
                } else {
                    None
                };
                for s in 0..seg_count {
                    let sy = bot_y + bot_h - 4 - seg_h - (s as i32) * step;
                    let ratio = s as f32 / seg_count.max(1) as f32;
                    let (mr, mg, mb) = if ratio > 0.80 {
                        (red.r(), red.g(), red.b())
                    } else if ratio > 0.58 {
                        (orange.r(), orange.g(), orange.b())
                    } else {
                        (green.r(), green.g(), green.b())
                    };
                    if s < lit || peak_idx == Some(s) {
                        canvas.fill_rect_blend(bx, sy, bar_w, seg_h, mr, mg, mb, 120);
                    } else {
                        canvas.fill_rect_blend(bx, sy, bar_w, seg_h, 30, 40, 56, 55);
                    }
                }
            }

            let row_h = 10i32;
            let mid_y = bot_y + bot_h / 2 - row_h / 2;
            canvas.fill_rect_blend(2, mid_y - 1, canvas.w - 4, row_h + 1, purple.r(), purple.g(), purple.b(), 65);
            canvas.draw_rect_stroke(2, mid_y - 1, canvas.w - 4, row_h + 1, cyan.r(), cyan.g(), cyan.b(), 145);

            let half = ((bot_h - 10) / (row_h * 2)).max(1) as isize;
            let show_ch = chans.min(8);
            for off in -half..=half {
                let idx = cur_idx as isize + off;
                if idx < 0 || idx as usize >= data.timeline.len() {
                    continue;
                }
                let entry = &data.timeline[idx as usize];
                let ry = mid_y + off as i32 * row_h + 2;
                if ry < bot_y + 2 || ry + 6 > bot_y + bot_h - 2 {
                    continue;
                }
                let (tr, tg, tb, ta) = if off == 0 {
                    (245, 250, 255, 255)
                } else {
                    (cyan.r(), cyan.g(), cyan.b(), (180 - off.abs() * 28).max(55) as u8)
                };
                let rtxt = format!("{:02X}", entry.2);
                canvas.draw_text_3x5(&rtxt, 8, ry, 1, tr, tg, tb, ta);
                for c_i in 0..show_ch {
                    let cell = entry.3.get(c_i).map(|s| s.as_str()).unwrap_or("---");
                    let short = if cell.len() >= 6 && chan_w >= 42.0 {
                        &cell[..6]
                    } else if cell.len() >= 3 {
                        &cell[..3]
                    } else {
                        cell
                    };
                    let col_x = (8.0 + row_num_w as f32 + chan_w * c_i as f32 + 2.0) as i32;
                    canvas.draw_text_3x5(short, col_x, ry, 1, tr, tg, tb, ta);
                }
            }
        }

        // Subtle CRT scanlines across the whole tracker PiP
        for y in (0..canvas.h).step_by(2) {
            let row_start = (y * canvas.w * 4) as usize;
            let row_end = row_start + (canvas.w * 4) as usize;
            for px in canvas.pixels[row_start..row_end].chunks_exact_mut(4) {
                px[0] = (px[0] as u16 * 82 / 100) as u8;
                px[1] = (px[1] as u16 * 82 / 100) as u8;
                px[2] = (px[2] as u16 * 86 / 100) as u8;
            }
        }
    }
}

fn run_pip_loop(
    mpv: Arc<Mpv>,
    egui_ctx: egui::Context,
    width: i32,
    height: i32,
    saved_vid: String,
    stop_flag: Arc<AtomicBool>,
    fullscreen_flag: Arc<AtomicBool>,
    media_actions: Arc<Mutex<Vec<PipMediaAction>>>,
    tx_ok: std::sync::mpsc::Sender<bool>,
) -> Result<(), ()> {
    let conn = Connection::connect_to_env().map_err(|_| {
        let _ = tx_ok.send(false);
    })?;
    let display = conn.display();
    let mut queue = conn.new_event_queue();
    let qh = queue.handle();

    let init_w = width.max(MIN_PIP_W);
    let init_h = height.max(135);

    let mut state = PipState {
        compositor: None,
        layer_shell: None,
        seat: None,
        pointer: None,
        keyboard: None,
        relative_pointer_mgr: None,
        relative_pointer: None,
        surface: None,
        layer_surface: None,
        configured: false,
        closed: false,
        enter_fullscreen: false,
        width: init_w,
        height: init_h,
        aspect: init_w as f64 / init_h as f64,
        opacity: 1.0,
        opacity_hud_until: None,
        vol_hud_until: None,
        seek_hud_until: None,
        repeat_rate_ms: 40,
        repeat_delay_ms: 400,
        held_key: None,
        margin_right: 24,
        margin_bottom: 24,
        output_phys_w: 0,
        output_phys_h: 0,
        output_scale: 1,
        hovering: false,
        pointer_x: 0.0,
        pointer_y: 0.0,
        left_down: false,
        dragging: false,
        dragging_volume: false,
        active_resize: None,
        resize_start_w: init_w,
        resize_start_h: init_h,
        resize_start_mr: 24,
        resize_start_mb: 24,
        rel_press_dx: 0.0,
        rel_press_dy: 0.0,
        drag_last_x: 0.0,
        drag_last_y: 0.0,
        drag_await_x: 0.0,
        drag_await_y: 0.0,
        drag_accum_x: 0.0,
        drag_accum_y: 0.0,
        press_x: 0.0,
        press_y: 0.0,
        last_click_at: None,
        mpv: Arc::clone(&mpv),
        media_actions,
        egui_ctx: egui_ctx.clone(),
        dirty_size: false,
        dirty_margin: false,
        dirty_overlay: true,
    };

    let _registry = display.get_registry(&qh, ());
    queue.roundtrip(&mut state).map_err(|_| {
        let _ = tx_ok.send(false);
    })?;

    let (Some(compositor), Some(layer_shell)) = (state.compositor.clone(), state.layer_shell.clone()) else {
        let _ = tx_ok.send(false);
        return Err(());
    };

    let surface = compositor.create_surface(&qh, ());
    let layer_surface = layer_shell.get_layer_surface(
        &surface,
        None,
        Layer::Overlay,
        "sparkmpv-pip".to_string(),
        &qh,
        (),
    );
    layer_surface.set_anchor(Anchor::Bottom | Anchor::Right);
    layer_surface.set_size(state.width as u32, state.height as u32);
    layer_surface.set_margin(0, state.margin_right, state.margin_bottom, 0);
    layer_surface.set_exclusive_zone(0);
    layer_surface.set_keyboard_interactivity(KeyboardInteractivity::OnDemand);
    surface.commit();

    state.surface = Some(surface.clone());
    state.layer_surface = Some(layer_surface.clone());

    // Wait for initial configure event
    for _ in 0..8 {
        if state.configured || state.closed {
            break;
        }
        let _ = queue.roundtrip(&mut state);
    }
    if !state.configured || state.closed {
        layer_surface.destroy();
        surface.destroy();
        let _ = conn.flush();
        let _ = tx_ok.send(false);
        return Err(());
    }

    let egl = unsafe {
        spark_pip_egl_create(
            conn.backend().display_ptr() as *mut c_void,
            surface.id().as_ptr() as *mut c_void,
            state.width,
            state.height,
        )
    };
    if egl.is_null() {
        layer_surface.destroy();
        surface.destroy();
        let _ = conn.flush();
        let _ = tx_ok.send(false);
        return Err(());
    }

    unsafe { spark_pip_egl_make_current(egl) };

    let (mut cur_kind, mut cur_path) = detect_media_kind(&mpv);
    if cur_kind != PipMediaKind::Video {
        let _ = mpv.set_property("vid", "no");
    }

    let mpv_gl_res = mpv.create_render_context(vec![
        RenderParam::ApiType(RenderParamApiType::OpenGl),
        RenderParam::InitParams(OpenGLInitParams {
            get_proc_address: |_: &(), name: &str| {
                if let Ok(c_name) = CString::new(name) {
                    unsafe { spark_pip_egl_get_proc(c_name.as_ptr()) }
                } else {
                    std::ptr::null_mut()
                }
            },
            ctx: (),
        }),
    ]);

    let mut mpv_gl = match mpv_gl_res {
        Ok(ctx) => Some(ctx),
        Err(e) => {
            eprintln!("[sparkmpv-pip] create_render_context failed: {e:?}");
            if cur_kind == PipMediaKind::Video {
                unsafe { spark_pip_egl_destroy(egl) };
                layer_surface.destroy();
                surface.destroy();
                let _ = conn.flush();
                let _ = tx_ok.send(false);
                return Err(());
            }
            None
        }
    };

    let dirty_frame = Arc::new(AtomicBool::new(true));
    let dirty_cb = Arc::clone(&dirty_frame);
    let first_cb = Arc::new(AtomicBool::new(false));
    let first_cb_flag = Arc::clone(&first_cb);
    if let Some(gl) = mpv_gl.as_mut() {
        gl.set_update_callback(move || {
            if !first_cb_flag.swap(true, Ordering::AcqRel) {
                eprintln!("[sparkmpv-pip] first mpv update callback received");
            }
            dirty_cb.store(true, Ordering::Release);
        });
    }

    if cur_kind == PipMediaKind::Video && mpv_gl.is_some() {
        crate::player::kick_vo_after_ctx_swap(&mpv, &saved_vid, "pip");
    }

    let _ = tx_ok.send(true);
    egui_ctx.request_repaint();

    let mut last_size = (state.width, state.height);
    let mut logged_render_err = false;
    let mut canvas = RgbaCanvas::new(state.width, state.height);
    let mut cd_state = CdPipState::new();
    let mut tracker_state = TrackerPipState::new();
    let mut last_kind_check = Instant::now();
    let mut last_anim_draw = Instant::now() - Duration::from_secs(1);

    while !stop_flag.load(Ordering::Acquire) && !state.closed {
        let _ = conn.flush();
        let _ = queue.dispatch_pending(&mut state);

        if let Some(guard) = queue.prepare_read() {
            let fd = guard.connection_fd().as_raw_fd();
            let timeout_ms = if state.dragging || state.active_resize.is_some() {
                4
            } else if state.held_key.is_some() {
                8
            } else if cur_kind != PipMediaKind::Video {
                12
            } else {
                16
            };
            let n = unsafe { spark_pip_poll_fd(fd, timeout_ms) };
            if n > 0 {
                let _ = guard.read();
            } else {
                drop(guard);
            }
        }
        let _ = queue.dispatch_pending(&mut state);

        let now = Instant::now();
        if now.duration_since(last_kind_check) >= Duration::from_millis(120) {
            last_kind_check = now;
            let (next_kind, next_path) = detect_media_kind(&mpv);
            if next_kind != cur_kind {
                cur_kind = next_kind;
                if cur_kind == PipMediaKind::Video {
                    let _ = mpv.set_property("vid", "auto");
                    let vw = mpv.get_property::<i64>("video-params/w").unwrap_or(0);
                    let vh = mpv.get_property::<i64>("video-params/h").unwrap_or(0);
                    if vw > 0 && vh > 0 {
                        state.aspect = (vw as f64 / vh as f64).clamp(0.25, 4.0);
                    }
                } else {
                    let _ = mpv.set_property("vid", "no");
                }
                state.dirty_overlay = true;
            }
            cur_path = next_path;
        }
        if let Some((key, next_at)) = state.held_key
            && now >= next_at
        {
            state.handle_repeatable_key(key);
            if state.repeat_rate_ms > 0 {
                state.held_key = Some((key, now + Duration::from_millis(state.repeat_rate_ms)));
            } else {
                state.held_key = None;
            }
        }
        if let Some(until) = state.opacity_hud_until && now >= until {
            state.opacity_hud_until = None;
            state.dirty_overlay = true;
        }
        if let Some(until) = state.vol_hud_until && now >= until {
            state.vol_hud_until = None;
            state.dirty_overlay = true;
        }
        if let Some(until) = state.seek_hud_until && now >= until {
            state.seek_hud_until = None;
            state.dirty_overlay = true;
        }

        let need_resize = state.dirty_size || (state.width, state.height) != last_size;
        let frame_dirty = dirty_frame.swap(false, Ordering::AcqRel);
        let anim_due = cur_kind != PipMediaKind::Video
            && now.duration_since(last_anim_draw) >= Duration::from_millis(33);
        let need_render = need_resize || frame_dirty || state.dirty_overlay || anim_due;

        if !need_resize && state.dirty_margin {
            layer_surface.set_margin(0, state.margin_right, state.margin_bottom, 0);
            surface.commit();
            state.dirty_margin = false;
            let _ = conn.flush();
        }

        if need_render {
            state.dirty_overlay = false;
            // Bundle set_size + set_margin with the resized eglSwapBuffers commit so
            // the compositor never translates the old-size frame before the new buffer arrives.
            if state.dirty_size {
                layer_surface.set_size(state.width as u32, state.height as u32);
                state.dirty_size = false;
            }
            if state.dirty_margin {
                layer_surface.set_margin(0, state.margin_right, state.margin_bottom, 0);
                state.dirty_margin = false;
            }
            if (state.width, state.height) != last_size {
                unsafe { spark_pip_egl_resize(egl, state.width, state.height) };
                last_size = (state.width, state.height);
            }
            unsafe { spark_pip_egl_make_current(egl) };
            match cur_kind {
                PipMediaKind::Audio => {
                    let paused = mpv.get_property::<bool>("pause").unwrap_or(false)
                        || mpv.get_property::<bool>("core-idle").unwrap_or(false);
                    let t = mpv.get_property::<f64>("time-pos").unwrap_or(0.0) as f32;
                    canvas.resize_if_needed(state.width, state.height);
                    cd_state.render(&mut canvas, cur_path.as_deref(), t, paused);
                    unsafe {
                        spark_pip_egl_draw_rgba(
                            egl,
                            canvas.pixels.as_ptr(),
                            canvas.w,
                            canvas.h,
                        );
                    }
                    last_anim_draw = now;
                }
                PipMediaKind::Tracker => {
                    let t = mpv.get_property::<f64>("time-pos").unwrap_or(0.0) as f32;
                    canvas.resize_if_needed(state.width, state.height);
                    tracker_state.render(&mut canvas, cur_path.as_deref(), t);
                    unsafe {
                        spark_pip_egl_draw_rgba(
                            egl,
                            canvas.pixels.as_ptr(),
                            canvas.w,
                            canvas.h,
                        );
                    }
                    last_anim_draw = now;
                }
                PipMediaKind::Video => {
                    if let Some(gl) = mpv_gl.as_mut()
                        && let Err(e) = gl.render::<()>(0, state.width, state.height, true)
                        && !logged_render_err
                    {
                        eprintln!("[sparkmpv-pip] render failed: {e:?}");
                        logged_render_err = true;
                    }
                }
            }
            state.draw_overlay(egl);
            unsafe {
                spark_pip_egl_apply_opacity(egl, state.opacity);
                spark_pip_egl_swap(egl);
            }
            let _ = conn.flush();
        }
    }

    if state.enter_fullscreen {
        fullscreen_flag.store(true, Ordering::Release);
    }

    // Strict teardown order: drop libmpv RenderContext while EGL context is still current
    drop(mpv_gl);
    unsafe { spark_pip_egl_destroy(egl) };
    layer_surface.destroy();
    surface.destroy();
    let _ = conn.flush();
    Ok(())
}
