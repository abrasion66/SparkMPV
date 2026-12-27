use eframe::egui::{self, Color32, CornerRadius, PaintCallback, Pos2, Rect, Stroke, TextureHandle};
use eframe::egui_glow;
use eframe::glow::HasContext;
use libmpv2::Mpv;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType};
use std::ffi::{CStr, CString, c_void};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub type GetProcAddrArc = Arc<dyn for<'a> Fn(&'a CStr) -> *const c_void + Send + Sync>;

#[derive(Debug, Clone, Copy, Default)]
pub struct PlayerInteraction {
    pub clicked: bool,
    pub double_clicked: bool,
    pub drag_started: bool,
}

/// Wrapper propriétaire qui garantit que RenderContext est libéré AVANT Mpv
/// (en Rust, les champs sont droppés dans l'ordre de déclaration).
struct OwnedRenderContext {
    ctx: RenderContext<'static>,
    _mpv: Arc<Mpv>,
    fbo: Option<eframe::glow::NativeFramebuffer>,
    tex: Option<eframe::glow::NativeTexture>,
    fbo_size: (i32, i32),
}

unsafe impl Send for OwnedRenderContext {}
unsafe impl Sync for OwnedRenderContext {}

pub struct PlayerPane {
    pub is_paused: bool,
    mpv: Arc<Mpv>,
    get_proc_address: Option<GetProcAddrArc>,
    egui_ctx: egui::Context,
    render_ctx: Arc<Mutex<Option<OwnedRenderContext>>>,
    render_suspend_req: Arc<AtomicBool>,
    render_resume_req: Arc<AtomicBool>,
    render_suspended: Arc<AtomicBool>,
    vo_reload_req: Arc<AtomicBool>,
    saved_vid: String,
    mire_tex: Option<TextureHandle>,
    tracker_data: Option<ModTrackerData>,
    cd_cover: Arc<Mutex<(String, Option<egui::ColorImage>)>>,
    cd_tex: Option<(String, TextureHandle)>,
    cd_pitch_hz: f32,
    smooth_t: f32,
    last_mpv_t: f64,
    last_frame: Option<std::time::Instant>,
    last_vid_enabled: Option<bool>,
}

impl Drop for PlayerPane {
    fn drop(&mut self) {
        crate::vu_meter::stop_shared_audio();
    }
}

/// Force libmpv's `vo_libmpv` to restore the video track and reconfigure its
/// backend after a `RenderContext` swap without interrupting audio playback.
pub(crate) fn kick_vo_after_ctx_swap(mpv: &Mpv, target_vid: &str, label: &str) {
    let cur_vid = mpv
        .get_property::<String>("vid")
        .unwrap_or_else(|_| "?".to_string());
    let vo = mpv.get_property::<String>("vo").unwrap_or_default();
    let vw = mpv.get_property::<i64>("video-params/w").unwrap_or(0);
    let vh = mpv.get_property::<i64>("video-params/h").unwrap_or(0);
    let restore = if target_vid.is_empty() || target_vid == "no" {
        "auto"
    } else {
        target_vid
    };

    if cur_vid == "no" || cur_vid == "?" {
        let _ = mpv.set_property("vid", restore);
    }
    if mpv.command("video-reload", &[]).is_ok() {
        eprintln!(
            "[sparkmpv-{label}] vo kick: video-reload ok (vo={vo}, vid={cur_vid}->{restore}, {vw}x{vh})"
        );
    } else {
        let _ = mpv.set_property("vid", "no");
        let _ = mpv.set_property("vid", restore);
        eprintln!(
            "[sparkmpv-{label}] vo kick: vid cycle (vo={vo}, vid={cur_vid}->{restore}, {vw}x{vh})"
        );
    }
}

fn create_render_ctx(
    mpv: &Arc<Mpv>,
    get_proc_address: Option<&GetProcAddrArc>,
    egui_ctx: &egui::Context,
) -> Option<OwnedRenderContext> {
    let get_proc_addr = get_proc_address?;
    let ctx_egui = egui_ctx.clone();
    let gpa: GetProcAddrArc = Arc::clone(get_proc_addr);

    let mut mpv_gl = match mpv.create_render_context(vec![
        RenderParam::ApiType(RenderParamApiType::OpenGl),
        RenderParam::InitParams(OpenGLInitParams {
            get_proc_address: |ctx: &GetProcAddrArc, name: &str| {
                if let Ok(c_name) = CString::new(name) {
                    (ctx)(&c_name) as *mut c_void
                } else {
                    std::ptr::null_mut()
                }
            },
            ctx: gpa,
        }),
    ]) {
        Ok(ctx) => ctx,
        Err(e) => {
            eprintln!("[sparkmpv] create_render_context failed: {e:?}");
            return None;
        }
    };

    mpv_gl.set_update_callback(move || {
        ctx_egui.request_repaint();
    });

    let static_ctx: RenderContext<'static> = unsafe { std::mem::transmute(mpv_gl) };

    Some(OwnedRenderContext {
        _mpv: Arc::clone(mpv),
        ctx: static_ctx,
        fbo: None,
        tex: None,
        fbo_size: (0, 0),
    })
}

impl PlayerPane {
    pub fn new(cc: &eframe::CreationContext<'_>, mpv: Arc<Mpv>) -> Self {
        Self::new_from_parts(cc.get_proc_address.clone(), cc.egui_ctx.clone(), mpv)
    }

    pub fn new_from_parts(
        get_proc_address: Option<GetProcAddrArc>,
        egui_ctx: egui::Context,
        mpv: Arc<Mpv>,
    ) -> Self {
        let initial_ctx = create_render_ctx(&mpv, get_proc_address.as_ref(), &egui_ctx);

        Self {
            is_paused: false,
            mpv,
            get_proc_address,
            egui_ctx,
            render_ctx: Arc::new(Mutex::new(initial_ctx)),
            render_suspend_req: Arc::new(AtomicBool::new(false)),
            render_resume_req: Arc::new(AtomicBool::new(false)),
            render_suspended: Arc::new(AtomicBool::new(false)),
            vo_reload_req: Arc::new(AtomicBool::new(false)),
            saved_vid: "auto".to_string(),
            mire_tex: None,
            tracker_data: None,
            cd_cover: Arc::new(Mutex::new((String::new(), None))),
            cd_tex: None,
            cd_pitch_hz: 0.0,
            smooth_t: 0.0,
            last_mpv_t: 0.0,
            last_frame: None,
            last_vid_enabled: None,
        }
    }

    /// Ask the next GL paint callback to free libmpv's OpenGL RenderContext
    /// while the main OpenGL context is guaranteed current.
    pub fn request_suspend_render_ctx(&mut self) {
        if self.get_proc_address.is_none() {
            return;
        }
        self.render_resume_req.store(false, Ordering::Release);
        if self.render_suspended.load(Ordering::Acquire) {
            return;
        }
        self.render_suspend_req.store(true, Ordering::Release);
        self.egui_ctx.request_repaint();
    }

    pub fn cancel_suspend_render_ctx(&mut self) {
        self.render_suspend_req.store(false, Ordering::Release);
        if self.render_suspended.load(Ordering::Acquire) {
            self.request_resume_render_ctx();
        }
    }

    /// Ask the next GL paint callback to recreate libmpv's OpenGL RenderContext
    /// while the main OpenGL context is guaranteed current.
    pub fn request_resume_render_ctx(&mut self) {
        if self.get_proc_address.is_none() {
            return;
        }
        self.render_suspend_req.store(false, Ordering::Release);
        self.render_resume_req.store(true, Ordering::Release);
        self.egui_ctx.request_repaint();
    }

    pub fn set_saved_vid(&mut self, vid: String) {
        self.saved_vid = if vid.is_empty() || vid == "no" {
            "auto".to_string()
        } else {
            vid
        };
    }

    pub fn saved_vid(&self) -> String {
        self.saved_vid.clone()
    }

    pub fn is_render_suspended(&self) -> bool {
        self.render_suspended.load(Ordering::Acquire)
    }

    pub fn paint_video_in_rect(&self, painter: &egui::Painter, rect: Rect) {
        if self.vo_reload_req.swap(false, Ordering::AcqRel) {
            kick_vo_after_ctx_swap(&self.mpv, &self.saved_vid, "main");
        }
        let suspended = self.render_suspended.load(Ordering::Acquire);
        let resume_pending = self.render_resume_req.load(Ordering::Acquire);
        let suspend_pending = self.render_suspend_req.load(Ordering::Acquire);
        if suspended && !resume_pending && !suspend_pending {
            painter.rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(10, 12, 18));
            let badge_col = crate::accent_cyan();
            let badge = Rect::from_center_size(rect.center(), egui::Vec2::new(76.0, 34.0));
            painter.rect_filled(
                badge,
                CornerRadius::same(6),
                Color32::from_rgba_unmultiplied(badge_col.r(), badge_col.g(), badge_col.b(), 26),
            );
            painter.rect_stroke(
                badge,
                CornerRadius::same(6),
                Stroke::new(
                    1.0,
                    Color32::from_rgba_unmultiplied(
                        badge_col.r(),
                        badge_col.g(),
                        badge_col.b(),
                        140,
                    ),
                ),
                egui::StrokeKind::Inside,
            );
            painter.text(
                badge.center(),
                egui::Align2::CENTER_CENTER,
                "PiP",
                egui::FontId::proportional(14.0),
                badge_col,
            );
            return;
        }

        painter
            .ctx()
            .request_repaint_after(std::time::Duration::from_millis(16));
        painter.rect_filled(rect, CornerRadius::same(6), Color32::BLACK);

        let r_ctx_clone = Arc::clone(&self.render_ctx);
        let suspend_req = Arc::clone(&self.render_suspend_req);
        let resume_req = Arc::clone(&self.render_resume_req);
        let suspended_flag = Arc::clone(&self.render_suspended);
        let vo_reload_req = Arc::clone(&self.vo_reload_req);
        let mpv_clone = Arc::clone(&self.mpv);
        let gpa_clone = self.get_proc_address.clone();
        let egui_ctx_clone = self.egui_ctx.clone();

        let callback = egui_glow::CallbackFn::new(move |info, gl_painter| {
            let gl = gl_painter.gl();
            let vp = info.viewport_in_pixels();
            let w = vp.width_px.max(1);
            let h = vp.height_px.max(1);

            if let Ok(mut slot) = r_ctx_clone.lock() {
                // Safe GL-current teardown before handing libmpv over to Wayland PiP
                if suspend_req.swap(false, Ordering::AcqRel) {
                    if let Some(mut owned) = slot.take() {
                        unsafe {
                            if let Some(old_fbo) = owned.fbo.take() {
                                gl.delete_framebuffer(old_fbo);
                            }
                            if let Some(old_tex) = owned.tex.take() {
                                gl.delete_texture(old_tex);
                            }
                        }
                        drop(owned);
                    }
                    suspended_flag.store(true, Ordering::Release);
                    egui_ctx_clone.request_repaint();
                    return;
                }

                // Safe GL-current recreation after Wayland PiP releases libmpv
                if resume_req.load(Ordering::Acquire) && slot.is_none() {
                    if let Some(new_owned) =
                        create_render_ctx(&mpv_clone, gpa_clone.as_ref(), &egui_ctx_clone)
                    {
                        *slot = Some(new_owned);
                        resume_req.store(false, Ordering::Release);
                        suspended_flag.store(false, Ordering::Release);
                        vo_reload_req.store(true, Ordering::Release);
                        egui_ctx_clone.request_repaint();
                    } else {
                        resume_req.store(false, Ordering::Release);
                        return;
                    }
                } else if suspended_flag.load(Ordering::Acquire) {
                    return;
                }

                let Some(owned) = slot.as_mut() else {
                    return;
                };

                unsafe {
                    let prev_fbo = gl.get_parameter_i32(eframe::glow::DRAW_FRAMEBUFFER_BINDING);
                let mut prev_vp = [0i32; 4];
                gl.get_parameter_i32_slice(eframe::glow::VIEWPORT, &mut prev_vp);

                    // Reuse existing FBO across minor split-pane layout jitter; reallocate only when larger or shrunk > 32px
                    let need_realloc = owned.fbo.is_none()
                        || w > owned.fbo_size.0
                        || h > owned.fbo_size.1
                        || (owned.fbo_size.0 - w) > 32
                        || (owned.fbo_size.1 - h) > 32;
                    if need_realloc {
                        if let Some(old_fbo) = owned.fbo.take() {
                            gl.delete_framebuffer(old_fbo);
                        }
                        if let Some(old_tex) = owned.tex.take() {
                            gl.delete_texture(old_tex);
                        }

                        if let (Ok(fbo), Ok(tex)) = (gl.create_framebuffer(), gl.create_texture()) {
                            gl.bind_texture(eframe::glow::TEXTURE_2D, Some(tex));
                            gl.tex_image_2d(
                                eframe::glow::TEXTURE_2D,
                                0,
                                eframe::glow::RGBA8 as i32,
                                w,
                                h,
                                0,
                                eframe::glow::RGBA,
                                eframe::glow::UNSIGNED_BYTE,
                                eframe::glow::PixelUnpackData::Slice(None),
                            );
                            gl.tex_parameter_i32(
                                eframe::glow::TEXTURE_2D,
                                eframe::glow::TEXTURE_MIN_FILTER,
                                eframe::glow::LINEAR as i32,
                            );
                            gl.tex_parameter_i32(
                                eframe::glow::TEXTURE_2D,
                                eframe::glow::TEXTURE_MAG_FILTER,
                                eframe::glow::LINEAR as i32,
                            );

                            gl.bind_framebuffer(eframe::glow::FRAMEBUFFER, Some(fbo));
                            gl.framebuffer_texture_2d(
                                eframe::glow::FRAMEBUFFER,
                                eframe::glow::COLOR_ATTACHMENT0,
                                eframe::glow::TEXTURE_2D,
                                Some(tex),
                                0,
                            );

                            owned.fbo = Some(fbo);
                            owned.tex = Some(tex);
                            owned.fbo_size = (w, h);
                        }
                    }

                    if let Some(fbo) = owned.fbo {
                        let fbo_id = fbo.0.get() as i32;
                        let _ = owned.ctx.render::<GetProcAddrArc>(fbo_id, w, h, true);

                        gl.bind_framebuffer(eframe::glow::READ_FRAMEBUFFER, Some(fbo));
                        let target_fbo = std::num::NonZeroU32::new(prev_fbo as u32)
                            .map(eframe::glow::NativeFramebuffer);
                        gl.bind_framebuffer(eframe::glow::DRAW_FRAMEBUFFER, target_fbo);

                        gl.blit_framebuffer(
                            0,
                            0,
                            w,
                            h,
                            vp.left_px,
                            vp.from_bottom_px,
                            vp.left_px + w,
                            vp.from_bottom_px + h,
                            eframe::glow::COLOR_BUFFER_BIT,
                            eframe::glow::LINEAR,
                        );

                        gl.bind_framebuffer(eframe::glow::FRAMEBUFFER, target_fbo);
                    }
                }
            }
        });

        painter.add(PaintCallback {
            rect,
            callback: Arc::new(callback),
        });
    }

    /// Rendu pur de la surface vidéo GPU dans le cadre 3
    pub fn paint_mire(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        painter.rect_filled(rect, CornerRadius::same(6), Color32::BLACK);
        if self.mire_tex.is_none()
            && let Ok(img) = image::load_from_memory(include_bytes!("bitmap/mir.jpeg"))
        {
            let rgba = img.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            let color_img = egui::ColorImage::from_rgba_unmultiplied(size, &rgba);
            self.mire_tex =
                Some(ctx.load_texture("spark_mire", color_img, egui::TextureOptions::LINEAR));
        }
        if let Some(tex) = &self.mire_tex {
            let sz = tex.resolution_vec2();
            let scale = (rect.width() / sz.x.max(1.0)).min(rect.height() / sz.y.max(1.0));
            let img_rect = Rect::from_center_size(rect.center(), sz * scale);
            painter.image(
                tex.id(),
                img_rect,
                Rect::from_min_max(Pos2::ZERO, Pos2::new(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }
    fn current_tunnel_speed(&self, t: f32) -> f32 {
        let Some(ref data) = self.tracker_data else { return 3.8; };
        if data.timeline.len() < 2 { return 3.8; }
        let total_dur = data.timeline.last().map(|r| r.0 + 0.12).unwrap_or(1.0).max(0.1);
        let wrapped = t % total_dur;
        let idx = match data.timeline.binary_search_by(|r| {
            r.0.partial_cmp(&wrapped).unwrap_or(std::cmp::Ordering::Equal)
        }) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };
        let dt_row = if idx + 1 < data.timeline.len() {
            (data.timeline[idx + 1].0 - data.timeline[idx].0).max(0.02)
        } else if idx > 0 {
            (data.timeline[idx].0 - data.timeline[idx - 1].0).max(0.02)
        } else {
            0.12
        };
        // Standard 125 BPM / Speed 6 gives dt_row = 0.12s -> speed 3.8
        let tempo_ratio = (0.12 / dt_row).clamp(0.45, 2.8);
        3.8 * tempo_ratio
    }

    pub fn paint_dot_tunnel(&self, painter: &egui::Painter, rect: Rect, t: f32) {
        let painter = painter.with_clip_rect(rect);
        painter.rect_filled(rect, CornerRadius::same(6), Color32::BLACK);
        let cyan = crate::accent_cyan();
        let purple = crate::accent_purple();
        let (cr, cg, cb) = (cyan.r() as f32, cyan.g() as f32, cyan.b() as f32);
        let (pr, pg, pb) = (purple.r() as f32, purple.g() as f32, purple.b() as f32);
        const RINGS: usize = 24;
        const DOTS_PER_RING: usize = 56;
        let mut dirs = [(0.0_f32, 0.0_f32); DOTS_PER_RING];
        for (d_i, slot) in dirs.iter_mut().enumerate() {
            let ang = (d_i as f32) * std::f32::consts::TAU / (DOTS_PER_RING as f32);
            *slot = (ang.cos(), ang.sin());
        }
        let w = rect.width();
        let h = rect.height();
        let cx0 = rect.center().x;
        let cy0 = rect.center().y;
        let tunnel_r = w.max(h) * (0.43 + 0.04 * (t * 2.2).sin());
        let speed_mul = self.current_tunnel_speed(t);
        let scroll = (t * speed_mul).fract();
        let scale_ui = (w / 640.0).clamp(0.75, 2.0);
        // Precompute phosphor trail step scalars once per frame
        let trail_dt = [0.095_f32, 0.062, 0.031];
        let trail_scroll = [
            ((t - trail_dt[0]).max(0.0) * speed_mul).fract(),
            ((t - trail_dt[1]).max(0.0) * speed_mul).fract(),
            ((t - trail_dt[2]).max(0.0) * speed_mul).fract(),
        ];
        let trail_decay = [0.12_f32, 0.28, 0.56];
        let trail_rad_mul = [0.48_f32, 0.66, 0.84];

        for r_i in 0..RINGS {
            let depth_norm = ((r_i as f32) + (1.0 - scroll)) / (RINGS as f32);
            let z = 0.55 + depth_norm.powf(1.55) * 21.0;
            let persp = 1.75 / z;
            let radius = tunnel_r * persp;
            let ring_cx = cx0 + (t * 1.65 - z * 0.28).sin() * w * 0.18 * depth_norm;
            let ring_cy = cy0 + (t * 1.30 - z * 0.24).cos() * h * 0.14 * depth_norm;
            let fade = (1.0 - depth_norm).powf(0.85) * (depth_norm * 18.0).clamp(0.0, 1.0);
            let alpha = (fade * 215.0) as u8;
            if alpha < 8 { continue; }
            let dot_rad = ((0.60 + persp.powf(1.35) * 6.0) * scale_ui).clamp(0.75, 22.0);
            let use_rect = dot_rad < 2.2;

            // Hoist trail ring geometry out of the inner dot loop
            let mut trails = [(0.0_f32, 0.0_f32, 0.0_f32, 0.0_f32, 0u8, 0.0_f32); 3];
            for s in 0..3 {
                let p_dn = ((r_i as f32) + (1.0 - trail_scroll[s])) / (RINGS as f32);
                if (p_dn - depth_norm).abs() > 0.25 { continue; }
                let pz = 0.55 + p_dn.powf(1.55) * 21.0;
                let ppersp = 1.75 / pz;
                let td = t - trail_dt[s];
                let pcx = cx0 + (td * 1.65 - pz * 0.28).sin() * w * 0.18 * p_dn;
                let pcy = cy0 + (td * 1.30 - pz * 0.24).cos() * h * 0.14 * p_dn;
                let p_alpha = (alpha as f32 * trail_decay[s] * 0.55) as u8;
                if p_alpha > 4 {
                    let p_rad = (dot_rad * trail_rad_mul[s]).max(0.6);
                    trails[s] = (pcx, pcy, tunnel_r * ppersp, trail_decay[s], p_alpha, p_rad);
                }
            }

            let z_w = t * 1.6 - z * 0.55;
            let z_m = t * 1.1 + z * 0.35;
            let mut ang = 0.0_f32;
            let d_ang = std::f32::consts::TAU / (DOTS_PER_RING as f32);
            for &(ca, sa) in &dirs {
                let cur_pos = Pos2::new(ring_cx + ca * radius, ring_cy + sa * radius);
                if rect.contains(cur_pos) {
                    let wave = (z_w + ang * 2.0).sin() * 0.5 + 0.5;
                    let warm = (z_m - ang).cos() * 0.5 + 0.5;
                    let r_f = (pr * (1.0 - wave) + cr * wave + warm * 55.0).clamp(0.0, 255.0);
                    let g_f = (pg * (1.0 - wave) + cg * wave + (1.0 - warm) * 35.0).clamp(0.0, 255.0);
                    let b_f = (pb * (1.0 - wave) + cb * wave + 25.0).clamp(0.0, 255.0);
                    for &(pcx, pcy, p_rad_ring, decay, p_alpha, p_rad) in &trails {
                        if p_alpha == 0 { continue; }
                        let ppos = Pos2::new(pcx + ca * p_rad_ring, pcy + sa * p_rad_ring);
                        let p_col = Color32::from_rgba_unmultiplied(
                            (r_f * 0.55) as u8,
                            (g_f * 0.85 + 35.0 * decay).min(255.0) as u8,
                            (b_f * 0.75 + 25.0 * decay).min(255.0) as u8,
                            p_alpha,
                        );
                        if p_rad < 2.2 {
                            painter.rect_filled(Rect::from_center_size(ppos, egui::Vec2::splat(p_rad * 2.0)), CornerRadius::ZERO, p_col);
                        } else {
                            painter.circle_filled(ppos, p_rad, p_col);
                        }
                    }
                    let col = Color32::from_rgba_unmultiplied(r_f as u8, g_f as u8, b_f as u8, alpha);
                    if use_rect {
                        painter.rect_filled(Rect::from_center_size(cur_pos, egui::Vec2::splat(dot_rad * 2.0)), CornerRadius::ZERO, col);
                    } else {
                        painter.circle_filled(cur_pos, dot_rad, col);
                    }
                }
                ang += d_ang;
            }
        }
    }

    fn paint_shaded_cube_at(&self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect, t: f32, paused: bool) {
        let painter = painter.with_clip_rect(rect);
        let cube_col = crate::accent_cyan();
        let ball_col = crate::accent_red();
        let star_col = crate::accent_orange();
        let pts3 = [[-1.0_f32,-1.0,-1.0],[1.0,-1.0,-1.0],[1.0,1.0,-1.0],[-1.0,1.0,-1.0],[-1.0,-1.0,1.0],[1.0,-1.0,1.0],[1.0,1.0,1.0],[-1.0,1.0,1.0]];
        let edges: [(usize, usize, usize, usize); 12] = [
            (0,1,0,2),(1,2,0,5),(2,3,0,3),(3,0,0,4),
            (4,5,1,2),(5,6,1,5),(6,7,1,3),(7,4,1,4),
            (0,4,2,4),(1,5,2,5),(2,6,3,5),(3,7,3,4),
        ];
        let base_dim = rect.width().min(rect.height());
        let orbit_rx = rect.width() * 0.44;
        let orbit_ry = rect.height() * 0.12;
        let center_pt = rect.center();

        let project_cube = |tt: f32| -> ([[f32; 3]; 8], [Pos2; 8], f32, Pos2, f32, f32, f32, f32, f32, f32) {
            let (ax, ay, az) = (tt * 0.75, tt * 1.15, tt * 0.45);
            let orbit_angle = tt * 0.95;
            let depth_scale = 1.0 + 0.38 * orbit_angle.sin();
            let scale = base_dim * 0.23 * depth_scale;
            let ctr = Pos2::new(
                center_pt.x + orbit_angle.cos() * orbit_rx,
                center_pt.y + (tt * 1.35).cos() * orbit_ry,
            );
            let ((sx, cx), (sy, cy), (sz, cz)) = (ax.sin_cos(), ay.sin_cos(), az.sin_cos());
            let mut rot = [[0.0_f32; 3]; 8];
            let mut prj = [Pos2::ZERO; 8];
            for (i, &[x0, y0, z0]) in pts3.iter().enumerate() {
                let (y1, z1) = (y0 * cx - z0 * sx, y0 * sx + z0 * cx);
                let (x2, z2) = (x0 * cy + z1 * sy, -x0 * sy + z1 * cy);
                let (x3, y3) = (x2 * cz - y1 * sz, x2 * sz + y1 * cz);
                rot[i] = [x3, y3, z2];
                let fov = 3.8 / (z2 + 4.8);
                prj[i] = Pos2::new(ctr.x + x3 * scale * fov, ctr.y + y3 * scale * fov);
            }
            (rot, prj, scale, ctr, sx, cx, sy, cy, sz, cz)
        };

        // Phosphor persistence afterimage trail behind the orbiting cube
        let trail_steps: [(f32, f32, f32); 4] = [
            (0.225, 0.06, 1.0),
            (0.155, 0.12, 1.2),
            (0.095, 0.22, 1.4),
            (0.045, 0.36, 1.6),
        ];
        for (idx, &(dt, a_mul, w_core)) in trail_steps.iter().enumerate() {
            let tt = (t - dt).max(0.0);
            let (_, t_prj, _, _, _, _, _, _, _, _) = project_cube(tt);
            let g_col = Color32::from_rgba_unmultiplied(
                cube_col.r(),
                cube_col.g(),
                cube_col.b(),
                (255.0 * a_mul) as u8,
            );
            let g_halo = if idx >= 2 {
                Some(Color32::from_rgba_unmultiplied(
                    cube_col.r(),
                    cube_col.g(),
                    cube_col.b(),
                    (255.0 * a_mul * 0.28) as u8,
                ))
            } else {
                None
            };
            for &(a, b, _, _) in &edges {
                if let Some(hc) = g_halo {
                    painter.line_segment([t_prj[a], t_prj[b]], Stroke::new(w_core + 3.4, hc));
                }
                painter.line_segment([t_prj[a], t_prj[b]], Stroke::new(w_core, g_col));
            }
        }

        let (rot, prj, scale, ctr, sx, cx, sy, cy, sz, cz) = project_cube(t);
        let faces = [[0,3,2,1],[4,5,6,7],[0,1,5,4],[2,3,7,6],[0,4,7,3],[1,2,6,5]];
        let cube_dark = mix_color(Color32::from_rgb(10, 10, 16), cube_col, 0.42);
        let cube_bright = mix_color(cube_col, Color32::WHITE, 0.28);
        let cube_spec = mix_color(cube_col, Color32::WHITE, 0.82);
        let face_shadow = mix_color(Color32::from_rgb(10, 10, 16), cube_col, 0.14);
        let mut f_light = [0.15_f32; 6];
        let mut f_front = [false; 6];
        for (idx, f) in faces.iter().enumerate() {
            let (v0, v1, v2, v3) = (rot[f[0]], rot[f[1]], rot[f[2]], rot[f[3]]);
            let (fcx, fcy, fcz) = ((v0[0]+v1[0]+v2[0]+v3[0])*0.25, (v0[1]+v1[1]+v2[1]+v3[1])*0.25, (v0[2]+v1[2]+v2[2]+v3[2])*0.25);
            let len = (fcx*fcx + fcy*fcy + fcz*fcz).sqrt().max(1e-5);
            let (nx, ny, nz) = (fcx/len, fcy/len, fcz/len);
            f_front[idx] = nx * (-fcx) + ny * (-fcy) + nz * (-4.8 - fcz) > 0.0;
            f_light[idx] = (0.15 + 0.85 * (nx * -0.55 + ny * -0.65 + nz * -0.52).max(0.0)).clamp(0.0, 1.0);
            if f_front[idx] {
                let l = f_light[idx];
                let f_base = mix_color(face_shadow, cube_bright, (l * 0.56).clamp(0.0, 1.0));
                let f_alpha = (152.0 + 48.0 * l) as u8;
                let pts = vec![prj[f[0]], prj[f[1]], prj[f[2]], prj[f[3]]];
                painter.add(egui::Shape::convex_polygon(
                    pts,
                    Color32::from_rgba_unmultiplied(f_base.r(), f_base.g(), f_base.b(), f_alpha),
                    Stroke::NONE,
                ));
                if l > 0.52 {
                    let s_fac = ((l - 0.52) / 0.48).clamp(0.0, 1.0);
                    let fc_2d = Pos2::new(
                        (prj[f[0]].x + prj[f[1]].x + prj[f[2]].x + prj[f[3]].x) * 0.25,
                        (prj[f[0]].y + prj[f[1]].y + prj[f[2]].y + prj[f[3]].y) * 0.25,
                    );
                    let f_span = ((prj[f[0]].x - prj[f[2]].x).hypot(prj[f[0]].y - prj[f[2]].y)
                        .min((prj[f[1]].x - prj[f[3]].x).hypot(prj[f[1]].y - prj[f[3]].y))) * 0.5;
                    let spec_pos = Pos2::new(fc_2d.x - f_span * 0.24, fc_2d.y - f_span * 0.26);
                    painter.circle_filled(
                        spec_pos,
                        (f_span * 0.34).max(3.0),
                        Color32::from_rgba_unmultiplied(
                            cube_spec.r(),
                            cube_spec.g(),
                            cube_spec.b(),
                            (34.0 * s_fac) as u8,
                        ),
                    );
                    painter.circle_filled(
                        spec_pos,
                        (f_span * 0.14).max(2.0),
                        Color32::from_rgba_unmultiplied(
                            cube_spec.r(),
                            cube_spec.g(),
                            cube_spec.b(),
                            (68.0 * s_fac) as u8,
                        ),
                    );
                }
            }
        }
        let rad_b = 0.34_f32;
        let lim = 1.0 - rad_b;
        let tri = |v: f32| -> f32 { 1.0 - 4.0 * ((v * 0.5).fract() - 0.5).abs() };
        let (bx, by, bz) = (tri(t * 1.35 + 0.15) * lim, tri(t * 1.72 + 0.48) * lim, tri(t * 1.15 + 0.81) * lim);
        let sq = |c: f32| -> f32 {
            let u = ((c.abs() - (lim - 0.26)).max(0.0) / 0.26).clamp(0.0, 1.0);
            u * u * (3.0 - 2.0 * u) * 0.22
        };
        let (sx_b, sy_b, _sz_b) = (1.0 - sq(bx) + 0.45 * (sq(by) + sq(bz)), 1.0 - sq(by) + 0.45 * (sq(bx) + sq(bz)), 1.0 - sq(bz) + 0.45 * (sq(bx) + sq(by)));
        let rot3 = |x: f32, y: f32, z: f32| -> [f32; 3] {
            let (y1, z1) = (y * cx - z * sx, y * sx + z * cx);
            let (x2, z2) = (x * cy + z1 * sy, -x * sy + z1 * cy);
            [x2 * cz - y1 * sz, x2 * sz + y1 * cz, z2]
        };
        let b_pos = rot3(bx, by, bz);
        let b_fov = 3.8 / (b_pos[2] + 4.8);
        let b_ctr = Pos2::new(ctr.x + b_pos[0] * scale * b_fov, ctr.y + b_pos[1] * scale * b_fov);
        let rx = rad_b * scale * b_fov * sx_b;
        let ry = rad_b * scale * b_fov * sy_b;
        let ball_dark = mix_color(Color32::from_rgb(10, 10, 16), ball_col, 0.42);
        let ball_bright = mix_color(ball_col, Color32::WHITE, 0.28);
        let ball_spec = mix_color(ball_col, Color32::WHITE, 0.82);
        for layer in 0..7_usize {
            let f = 1.0 - (layer as f32) * 0.125;
            let off_x = -rx * 0.24 * (1.0 - f);
            let off_y = -ry * 0.26 * (1.0 - f);
            let t_col = (layer as f32) / 6.0;
            let col = mix_color(ball_dark, ball_bright, t_col);
            let mut pts = Vec::with_capacity(24);
            for k in 0..24 {
                let a = (k as f32) * std::f32::consts::TAU / 24.0;
                pts.push(Pos2::new(b_ctr.x + off_x + a.cos() * rx * f, b_ctr.y + off_y + a.sin() * ry * f));
            }
            painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        painter.circle_filled(
            Pos2::new(b_ctr.x - rx * 0.32, b_ctr.y - ry * 0.34),
            (rx.min(ry) * 0.16).max(2.0),
            Color32::from_rgba_unmultiplied(ball_spec.r(), ball_spec.g(), ball_spec.b(), 185),
        );
        let (bsin, bcos) = (t * 1.6).sin_cos();
        let (rx_s, ry_s) = (t * 0.9).sin_cos();
        let star_bright = mix_color(star_col, Color32::WHITE, 0.32);
        for s_i in 0..14_usize {
            let fi = s_i as f32 + 0.5;
            let phi = (1.0 - 2.0 * fi / 14.0).acos();
            let theta = fi * 2.3999632;
            let (nx0, ny0, nz0) = (phi.sin() * theta.cos(), phi.cos(), phi.sin() * theta.sin());
            let (nx1, nz1) = (nx0 * bcos - nz0 * bsin, nx0 * bsin + nz0 * bcos);
            let (ny2, nz2) = (ny0 * ry_s - nz1 * rx_s, ny0 * rx_s + nz1 * ry_s);
            if nz2 < -0.08 {
                let sc = Pos2::new(b_ctr.x + nx1 * rx * 0.90, b_ctr.y + ny2 * ry * 0.90);
                let depth = (-nz2).clamp(0.0, 1.0);
                let sr = (rx.min(ry) * 0.21 * depth.sqrt()).max(2.0);
                let mut star_pts = Vec::with_capacity(10);
                for v in 0..10 {
                    let ang = (v as f32) * std::f32::consts::TAU / 10.0 - std::f32::consts::FRAC_PI_2 + t * 0.8;
                    let r_v = if v % 2 == 0 { sr } else { sr * 0.42 };
                    star_pts.push(Pos2::new(sc.x + ang.cos() * r_v * sx_b, sc.y + ang.sin() * r_v * sy_b));
                }
                painter.add(egui::Shape::convex_polygon(star_pts, star_bright, Stroke::NONE));
            }
        }

        let mut sorted = [(0.0_f32, 0usize); 12];
        for (i, &(a, b, _, _)) in edges.iter().enumerate() {
            sorted[i] = ((rot[a][2] + rot[b][2]) * 0.5, i);
        }
        sorted.sort_unstable_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, ei) in sorted {
            let (a, b, fa, fb) = edges[ei];
            let visible = f_front[fa] || f_front[fb];
            let light = f_light[fa].max(f_light[fb]);
            let base = mix_color(cube_dark, mix_color(cube_bright, cube_spec, 0.45 * light), light);
            let width = if visible { 1.5 + 1.8 * light } else { 1.0 };
            if visible {
                let outer_glow = Color32::from_rgba_unmultiplied(
                    cube_col.r(),
                    cube_col.g(),
                    cube_col.b(),
                    (46.0 * (0.5 + 0.5 * light)) as u8,
                );
                let inner_glow = Color32::from_rgba_unmultiplied(
                    cube_bright.r(),
                    cube_bright.g(),
                    cube_bright.b(),
                    (110.0 * (0.55 + 0.45 * light)) as u8,
                );
                painter.line_segment([prj[a], prj[b]], Stroke::new(width + 5.2, outer_glow));
                painter.line_segment([prj[a], prj[b]], Stroke::new(width + 2.2, inner_glow));
                painter.line_segment([prj[a], prj[b]], Stroke::new(width, base));
            } else {
                let back_col = Color32::from_rgba_unmultiplied(cube_dark.r(), cube_dark.g(), cube_dark.b(), 80);
                painter.line_segment([prj[a], prj[b]], Stroke::new(width, back_col));
            }
        }
        // Subtle phosphor beam dwell dots on cube corners matching the ball's specular tone
        let corner_glow = Color32::from_rgba_unmultiplied(cube_bright.r(), cube_bright.g(), cube_bright.b(), 90);
        for &p in &prj {
            painter.circle_filled(p, 4.2, corner_glow);
            painter.circle_filled(p, 1.8, cube_spec);
        }
        if !paused { ctx.request_repaint(); }
    }

    fn paint_tracker_sheet_at(&mut self, painter: &egui::Painter, rect: Rect, cur_path: &str, time_pos: f32) {
        painter.rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(8, 12, 20));
        let cyan = crate::accent_cyan();
        let purple = crate::accent_purple();
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 90)),
            egui::StrokeKind::Inside,
        );

        if self.tracker_data.as_ref().map(|d| d.path.as_str()) != Some(cur_path) {
            self.tracker_data = parse_mod_patterns(cur_path);
        }
        let Some(ref data) = self.tracker_data else { return; };
        if data.timeline.is_empty() { return; }

        let total_dur = data.timeline.last().map(|r| r.0 + 0.12).unwrap_or(1.0).max(0.1);
        let wrapped = time_pos % total_dur;
        let cur_idx = match data.timeline.binary_search_by(|r| {
            r.0.partial_cmp(&wrapped).unwrap_or(std::cmp::Ordering::Equal)
        }) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };

        let chans = data.timeline[0].3.len().max(1);
        let usable_w = (rect.width() - 16.0).max(40.0);
        let row_num_w = usable_w * 0.12;
        let chan_w = (usable_w - row_num_w) / (chans as f32);

        // Responsive monospace sizing across full width
        let col_w_est = (usable_w * 0.88) / (chans as f32);
        let font_w = ((col_w_est - 4.0) / (10.0 * 0.61)).clamp(5.0, 26.0);
        let font_h = (rect.height() / 11.5).clamp(7.0, 24.0);
        let font_size = font_w.min(font_h);
        let row_h = (font_size * 1.42).max(11.0);
        let font = egui::FontId::monospace(font_size);

        let clipped = painter.with_clip_rect(rect.shrink(4.0));
        let half = (((rect.height() - 10.0) / row_h).floor().max(1.0) as isize) / 2;

        // Background retro segmented VU meters rising from the bottom behind each voice column
        let col_green = crate::accent_green();
        let col_orange = crate::accent_orange();
        let col_yellow = mix_color(col_green, col_orange, 0.55);
        let col_red = crate::accent_red();
        let meter_bot = rect.bottom() - 4.0;
        let meter_top = rect.top() + 4.0;
        let meter_h = (meter_bot - meter_top).max(12.0);
        let seg_gap = 2.5_f32;
        let seg_h = (meter_h / 18.0 - seg_gap).clamp(3.0, 7.0);
        let step = seg_h + seg_gap;
        let seg_count = ((meter_h + seg_gap) / step).floor().max(4.0) as usize;
        let bar_w = (chan_w * 0.28).clamp(6.0, 28.0).min((chan_w - 4.0).max(3.0));

        for c_i in 0..chans {
            let col_left = rect.left() + 8.0 + row_num_w + chan_w * (c_i as f32);
            let bx = col_left + (chan_w - bar_w) * 0.5;
            let (lvl, peak) = tracker_channel_vu(&data.timeline, cur_idx, c_i, wrapped);
            let peak_idx = if peak > 0.04 {
                Some(((peak * seg_count as f32).ceil() as usize).saturating_sub(1).min(seg_count - 1))
            } else {
                None
            };

            for s in 0..seg_count {
                let frac = (s as f32 + 0.5) / (seg_count as f32);
                let base_col = if frac >= 0.80 {
                    col_red
                } else if frac >= 0.54 {
                    col_yellow
                } else {
                    col_green
                };
                let y_bot = meter_bot - (s as f32) * step;
                let seg_rect = Rect::from_min_size(Pos2::new(bx, y_bot - seg_h), egui::Vec2::new(bar_w, seg_h));
                let lit = lvl > 0.02 && frac <= lvl + (0.5 / seg_count as f32);
                let is_peak = peak_idx == Some(s);
                let alpha = if is_peak && !lit {
                    165
                } else if lit {
                    105
                } else {
                    16
                };
                let seg_col = Color32::from_rgba_unmultiplied(base_col.r(), base_col.g(), base_col.b(), alpha);
                clipped.rect_filled(seg_rect, CornerRadius::same(1), seg_col);
            }
        }

        // Draw one continuous vertical separator per channel instead of one per cell
        let sep_stroke = Stroke::new(1.0, Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 40));
        let sep_top = rect.top() + 4.0;
        let sep_bot = rect.bottom() - 4.0;
        for c_i in 0..chans {
            let sx = rect.left() + 8.0 + row_num_w + chan_w * (c_i as f32);
            clipped.line_segment([Pos2::new(sx, sep_top), Pos2::new(sx, sep_bot)], sep_stroke);
        }

        let text_shadow = Color32::from_rgba_unmultiplied(0, 0, 0, 185);
        for off in -half..=half {
            let idx = cur_idx as isize + off;
            if idx < 0 || (idx as usize) >= data.timeline.len() { continue; }
            let (_, pat, row, ref cols) = data.timeline[idx as usize];
            let y = rect.center().y + (off as f32) * row_h;
            let active = off == 0;

            if active {
                clipped.rect_filled(
                    Rect::from_center_size(Pos2::new(rect.center().x, y), egui::Vec2::new(usable_w, row_h)),
                    CornerRadius::same(3),
                    Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 55),
                );
            } else if row % 4 == 0 {
                clipped.rect_filled(
                    Rect::from_center_size(Pos2::new(rect.center().x, y), egui::Vec2::new(usable_w, row_h)),
                    CornerRadius::ZERO,
                    Color32::from_rgba_unmultiplied(255, 255, 255, 8),
                );
            }

            // Pattern:Row index on the left
            let row_col = if active { Color32::WHITE } else if row % 4 == 0 { cyan } else { Color32::from_gray(130) };
            clipped.text(
                Pos2::new(rect.left() + 8.0 + row_num_w * 0.5, y),
                egui::Align2::CENTER_CENTER,
                format!("{:02X}:{:02X}", pat, row),
                font.clone(),
                row_col,
            );

            // Each tracker channel centered in its own column
            for (c_i, cell) in cols.iter().enumerate() {
                let cx = rect.left() + 8.0 + row_num_w + chan_w * (c_i as f32 + 0.5);
                let has_note = !cell.starts_with("---");
                let cell_col = if active {
                    Color32::WHITE
                } else if has_note {
                    Color32::from_rgb(130, 238, 255)
                } else {
                    Color32::from_rgba_unmultiplied(purple.r(), purple.g(), purple.b(), 170)
                };

                if active || has_note {
                    clipped.text(
                        Pos2::new(cx + 1.0, y + 1.0),
                        egui::Align2::CENTER_CENTER,
                        cell,
                        font.clone(),
                        text_shadow,
                    );
                }
                clipped.text(
                    Pos2::new(cx, y),
                    egui::Align2::CENTER_CENTER,
                    cell,
                    font.clone(),
                    cell_col,
                );
            }
        }
    }
    pub fn paint_instrument_credits(&self, painter: &egui::Painter, rect: Rect, t: f32) {
        let Some(ref data) = self.tracker_data else { return; };
        if data.instruments.is_empty() { return; }

        let clipped = painter.with_clip_rect(rect.shrink(6.0));

        // Clean, comfortably large monospace font centered by actual text block width
        let font_size = (rect.height() / 16.0).clamp(16.0, 24.0);
        let max_chars = data
            .instruments
            .iter()
            .map(|s| s.chars().count())
            .max()
            .unwrap_or(22)
            .max(12) as f32;
        let block_w = (max_chars * font_size * 0.61).min(rect.width() - 24.0);
        let left_x = rect.center().x - block_w * 0.5;
        let line_h = font_size * 1.45;
        let font = egui::FontId::monospace(font_size);

        let total_block_h = (data.instruments.len() as f32 + 2.0) * line_h;
        let cycle_h = rect.height().max(total_block_h);
        let scroll_speed = 28.0_f32;
        let scroll_offset = t * scroll_speed;

        let cyan = crate::accent_cyan();
        for (i, label) in data.instruments.iter().enumerate() {
            let rel_y = ((i as f32) * line_h - scroll_offset).rem_euclid(cycle_h);
            let y = rect.top() + rel_y;
            if y < rect.top() - line_h || y > rect.bottom() + line_h {
                continue;
            }

            let norm_y = ((y - rect.top()) / rect.height().max(1.0)).clamp(0.0, 1.0);
            let edge_fade = (norm_y * std::f32::consts::PI).sin().clamp(0.0, 1.0);
            let alpha = (35.0 + 150.0 * edge_fade) as u8;
            let col = Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), alpha);
            let shadow = Color32::from_rgba_unmultiplied(0, 0, 0, alpha);

            clipped.text(
                Pos2::new(left_x + 1.5, y + 1.5),
                egui::Align2::LEFT_CENTER,
                label,
                font.clone(),
                shadow,
            );
            clipped.text(
                Pos2::new(left_x, y),
                egui::Align2::LEFT_CENTER,
                label,
                font.clone(),
                col,
            );
        }
    }


    pub fn paint_crt_overlay(&self, painter: &egui::Painter, rect: Rect) {
        let clipped = painter.with_clip_rect(rect);
        let scan_col = Color32::from_rgba_unmultiplied(0, 0, 0, 56);
        let scan_w = rect.width();
        let mut y = rect.top();
        while y < rect.bottom() {
            clipped.rect_filled(
                Rect::from_min_size(Pos2::new(rect.left(), y), egui::Vec2::new(scan_w, 1.0)),
                CornerRadius::ZERO,
                scan_col,
            );
            y += 3.0;
        }
        clipped.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(6.0, Color32::from_rgba_unmultiplied(0, 12, 18, 110)),
            egui::StrokeKind::Inside,
        );
    }

    pub fn paint_spinning_cd(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        painter.rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(8, 10, 18));
        let Ok(cur_path) = self.mpv.get_property::<String>("path") else { return; };
        let need_spawn = self.cd_cover.lock().map(|g| g.0 != cur_path).unwrap_or(false);
        if need_spawn {
            if let Ok(mut g) = self.cd_cover.lock() {
                g.0 = cur_path.clone();
                g.1 = None;
            }
            self.cd_tex = None;
            let slot = Arc::clone(&self.cd_cover);
            let path_bg = cur_path.clone();
            std::thread::spawn(move || {
                let out = std::process::Command::new("ffmpeg")
                    .args(["-y", "-i", &path_bg, "-an", "-vcodec", "png", "-frames:v", "1", "-f", "image2pipe", "-"])
                    .output();
                if let Ok(o) = out && o.status.success() && let Ok(img) = image::load_from_memory(&o.stdout) {
                    let img = trim_black_bars(img);
                    let side = img.width().min(img.height());
                    let square = img.crop_imm((img.width() - side) / 2, (img.height() - side) / 2, side, side);
                    let dim = side.clamp(64, 512);
                    let scaled = if side == dim {
                        square.to_rgba8()
                    } else {
                        square.resize_exact(dim, dim, image::imageops::FilterType::Triangle).to_rgba8()
                    };
                    let mut rgba = scaled.into_raw();
                    let half = (dim as f32) * 0.5;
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
                    let cimg = egui::ColorImage::from_rgba_unmultiplied([dim as usize, dim as usize], &rgba);
                    if let Ok(mut g) = slot.lock() && g.0 == path_bg {
                        g.1 = Some(cimg);
                    }
                }
            });
        }
        if self.cd_tex.as_ref().map(|t| t.0.as_str()) != Some(cur_path.as_str())
            && let Ok(mut g) = self.cd_cover.lock()
            && let Some(cimg) = g.1.take()
        {
            self.cd_tex = Some((cur_path, ctx.load_texture("spark_cd_cover", cimg, egui::TextureOptions::LINEAR)));
        }
        let painter = painter.with_clip_rect(rect);
        let paused = self.is_paused || self.mpv.get_property::<bool>("pause").unwrap_or(false) || self.mpv.get_property::<bool>("core-idle").unwrap_or(false);
        let mpv_t = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
        let speed = self.mpv.get_property::<f64>("speed").unwrap_or(1.0);
        let t = self.smooth_time(mpv_t, paused, speed);
        let angle = t * 1.85;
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
            self.cd_pitch_hz = 0.0;
        } else if raw_pitch > 32.0 && raw_pitch < 1500.0 {
            if self.cd_pitch_hz == 0.0 || (raw_pitch - self.cd_pitch_hz).abs() > self.cd_pitch_hz * 0.18 {
                self.cd_pitch_hz = raw_pitch;
            } else {
                let dt = ctx.input(|i| i.stable_dt).clamp(0.001, 0.1);
                self.cd_pitch_hz += (raw_pitch - self.cd_pitch_hz) * (dt * 6.0).min(1.0);
            }
        }

        let show_hud = rect.height() >= 140.0 && rect.width() >= 220.0;
        let hud_h = 54.0_f32;
        let ctr = rect.center();
        let radius = (rect.width().min(rect.height()) * 0.42).max(24.0);

        painter.circle_filled(ctr + egui::Vec2::new(6.0, 8.0), radius * 1.01, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
        if let Some((_, ref tex)) = self.cd_tex {
            let mut mesh = egui::Mesh::with_texture(tex.id());
            let segs = 64usize;
            let (sa, ca) = angle.sin_cos();
            mesh.vertices.push(egui::epaint::Vertex { pos: ctr, uv: Pos2::new(0.5, 0.5), color: Color32::WHITE });
            for i in 0..=segs {
                let a = (i as f32) * std::f32::consts::TAU / (segs as f32);
                let (ux, uy) = (a.cos(), a.sin());
                let uv = Pos2::new(0.5 + 0.34 * (ux * ca + uy * sa), 0.5 + 0.34 * (-ux * sa + uy * ca));
                mesh.vertices.push(egui::epaint::Vertex { pos: Pos2::new(ctr.x + ux * radius, ctr.y + uy * radius), uv, color: Color32::WHITE });
                if i < segs {
                    mesh.add_triangle(0, (i + 1) as u32, (i + 2) as u32);
                }
            }
            painter.add(egui::Shape::mesh(mesh));
        } else {
            painter.circle_filled(ctr, radius, Color32::from_rgb(24, 30, 46));
            for ring in [0.88_f32, 0.72, 0.56, 0.40] {
                painter.circle_stroke(ctr, radius * ring, Stroke::new(1.0, Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 45)));
            }
            let sp = Pos2::new(ctr.x + angle.cos() * radius * 0.62, ctr.y + angle.sin() * radius * 0.62);
            painter.circle_filled(sp, radius * 0.08, purple);
        }
        // Fixed iridescent CD light sheen & chrome center hub
        for (a_off, col) in [(0.45_f32, cyan), (3.59, purple)] {
            let mut fan = vec![ctr];
            for k in 0..=10 {
                let a = a_off - 0.28 + (k as f32) * 0.056;
                fan.push(Pos2::new(ctr.x + a.cos() * radius * 0.98, ctr.y + a.sin() * radius * 0.98));
            }
            painter.add(egui::Shape::convex_polygon(fan, Color32::from_rgba_unmultiplied(col.r(), col.g(), col.b(), 26), Stroke::NONE));
        }
        painter.circle_stroke(ctr, radius, Stroke::new(2.0, Color32::from_rgba_unmultiplied(220, 235, 255, 110)));
        painter.circle_filled(ctr, radius * 0.19, Color32::from_rgba_unmultiplied(210, 225, 240, 170));
        painter.circle_stroke(ctr, radius * 0.19, Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 180)));
        painter.circle_filled(ctr, radius * 0.085, Color32::from_rgb(10, 12, 20));

        // Classic horizontal oscilloscope waveform line overlaid on top of the spinning CD
        let wave_left = rect.left() + 8.0;
        let wave_right = rect.right() - 8.0;
        let wave_w = (wave_right - wave_left).max(16.0);
        let wave_mid_y = ctr.y;
        let wave_amp = (rect.height() * 0.14).max(12.0);
        let wave_top_lim = rect.top() + 10.0;
        let wave_bot_lim = if show_hud { rect.bottom() - hud_h - 6.0 } else { rect.bottom() - 10.0 };
        painter.line_segment(
            [Pos2::new(wave_left, wave_mid_y), Pos2::new(wave_right, wave_mid_y)],
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 48)),
        );
        let mut wave_pts = Vec::with_capacity(samples.len());
        let denom = (samples.len() - 1) as f32;
        for (idx, &smp) in samples.iter().enumerate() {
            let x = wave_left + (idx as f32 / denom) * wave_w;
            let y = (wave_mid_y - smp * wave_amp * 1.45).clamp(wave_top_lim, wave_bot_lim.max(wave_top_lim));
            if y.is_finite() {
                wave_pts.push(Pos2::new(x, y));
            }
        }
        if wave_pts.len() >= 2 {
            painter.add(egui::Shape::line(
                wave_pts.clone(),
                Stroke::new(4.5, Color32::from_rgba_unmultiplied(purple.r(), purple.g(), purple.b(), 90)),
            ));
            painter.add(egui::Shape::line(wave_pts, Stroke::new(2.0, cyan)));
        }

        // Musical note & frequency readout underneath the CD
        if show_hud {
            let hud_w = (rect.width() - 28.0).clamp(210.0, 380.0);
            let hud_rect = Rect::from_center_size(
                Pos2::new(rect.center().x, rect.bottom() - hud_h * 0.5 - 4.0),
                egui::Vec2::new(hud_w, 44.0),
            );
            painter.rect_filled(hud_rect, CornerRadius::same(8), dark_bg.linear_multiply(0.86));
            painter.rect_stroke(
                hud_rect,
                CornerRadius::same(8),
                Stroke::new(1.2, Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 85)),
                egui::StrokeKind::Inside,
            );
            if self.cd_pitch_hz >= 32.0 && self.cd_pitch_hz <= 2000.0 {
                const NAMES: [&str; 12] = ["C", "C#", "D", "D#", "E", "F", "F#", "G", "G#", "A", "A#", "B"];
                let exact_midi = 69.0 + 12.0 * (self.cd_pitch_hz / 440.0).log2();
                let midi = exact_midi.round() as i32;
                let cents = (exact_midi - midi as f32) * 100.0;
                let note = format!("{}{}", NAMES[midi.rem_euclid(12) as usize], (midi / 12) - 1);
                let note_col = if cents.abs() < 10.0 { green } else { orange };

                painter.text(
                    Pos2::new(hud_rect.left() + 18.0, hud_rect.center().y),
                    egui::Align2::LEFT_CENTER,
                    &note,
                    egui::FontId::monospace(28.0),
                    note_col,
                );
                let bar_w = (hud_rect.width() - 196.0).clamp(36.0, 140.0);
                let bar = Rect::from_center_size(hud_rect.center(), egui::Vec2::new(bar_w, 7.0));
                painter.rect_filled(bar, CornerRadius::same(4), Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 38));
                painter.line_segment(
                    [Pos2::new(bar.center().x, bar.top() - 4.0), Pos2::new(bar.center().x, bar.bottom() + 4.0)],
                    Stroke::new(1.5, Color32::from_rgba_unmultiplied(255, 255, 255, 175)),
                );
                let off = (cents / 50.0).clamp(-1.0, 1.0) * (bar.width() * 0.46);
                painter.circle_filled(Pos2::new(bar.center().x + off, bar.center().y), 6.0, note_col);

                painter.text(
                    Pos2::new(hud_rect.right() - 16.0, hud_rect.center().y),
                    egui::Align2::RIGHT_CENTER,
                    format!("{:.1} Hz", self.cd_pitch_hz),
                    egui::FontId::monospace(16.0),
                    cyan,
                );
            } else {
                painter.text(
                    hud_rect.center(),
                    egui::Align2::CENTER_CENTER,
                    "--  •  --.- Hz",
                    egui::FontId::monospace(16.0),
                    Color32::from_rgb(130, 140, 170),
                );
            }
        }
        if !paused { ctx.request_repaint(); }
    }

    fn smooth_time(&mut self, mpv_t: f64, paused: bool, speed: f64) -> f32 {
        let now = std::time::Instant::now();
        let dt = self
            .last_frame
            .replace(now)
            .map(|prev| (now - prev).as_secs_f32().clamp(0.0, 0.05))
            .unwrap_or(0.0);
        if paused || (mpv_t - self.last_mpv_t).abs() > 0.18 || self.smooth_t <= 0.0 {
            self.smooth_t = mpv_t as f32;
        } else {
            let predicted = self.smooth_t + dt * (speed.clamp(0.1, 4.0) as f32);
            let target = mpv_t as f32;
            self.smooth_t = predicted + (target - predicted) * 0.20;
        }
        self.last_mpv_t = mpv_t;
        self.smooth_t.max(0.0)
    }

    pub fn paint_playback(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        let idle = self.mpv.get_property::<bool>("idle-active").unwrap_or(false)
            || self.mpv.get_property::<bool>("eof-reached").unwrap_or(false);
        let path_opt = if idle { None } else { self.mpv.get_property::<String>("path").ok() };
        let (is_tracker, is_audio) = path_opt
            .as_deref()
            .map(|p| classify_audio_or_tracker(std::path::Path::new(p)))
            .unwrap_or((false, false));

        if self.render_suspend_req.load(Ordering::Acquire)
            || self.render_resume_req.load(Ordering::Acquire)
            || self.render_suspended.load(Ordering::Acquire)
        {
            if is_tracker || is_audio {
                self.vo_reload_req.store(false, Ordering::Release);
            }
            self.paint_video_in_rect(painter, rect);
            return;
        }

        if is_tracker || is_audio {
            self.vo_reload_req.store(false, Ordering::Release);
            if self.last_vid_enabled != Some(false) {
                let _ = self.mpv.set_property("vid", "no");
                self.last_vid_enabled = Some(false);
            }
        } else if !idle && self.last_vid_enabled != Some(true) {
            let _ = self.mpv.set_property("vid", "auto");
            self.last_vid_enabled = Some(true);
        } else if idle {
            self.last_vid_enabled = None;
        }

        if is_tracker {
            let split_y = rect.top() + rect.height() * (2.0 / 3.0);
            let top_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, split_y));
            let bot_rect = Rect::from_min_max(Pos2::new(rect.min.x, split_y + 2.0), rect.max);
            let top_painter = painter.with_clip_rect(top_rect);
            let bot_painter = painter.with_clip_rect(bot_rect);
            let paused = self.is_paused
                || self.mpv.get_property::<bool>("pause").unwrap_or(false)
                || self.mpv.get_property::<bool>("core-idle").unwrap_or(false);
            let mpv_t = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
            let speed = self.mpv.get_property::<f64>("speed").unwrap_or(1.0);
            let t = self.smooth_time(mpv_t, paused, speed);
            self.paint_dot_tunnel(&top_painter, top_rect, t);
            if (t * 0.95).sin() >= 0.0 {
                self.paint_instrument_credits(&top_painter, top_rect, t);
                self.paint_shaded_cube_at(ctx, &top_painter, top_rect, t, paused);
            } else {
                self.paint_shaded_cube_at(ctx, &top_painter, top_rect, t, paused);
                self.paint_instrument_credits(&top_painter, top_rect, t);
            }
            if let Some(ref cur_path) = path_opt {
                self.paint_tracker_sheet_at(&bot_painter, bot_rect, cur_path, t);
            }
            self.paint_crt_overlay(painter, rect);
        } else if is_audio {
            self.paint_spinning_cd(ctx, painter, rect);
        } else {
            self.paint_video_in_rect(painter, rect);
        }
    }

    
    pub fn ui(&mut self, ui: &mut egui::Ui, is_playing: bool) -> PlayerInteraction {
        let (rect, response) =
            ui.allocate_exact_size(ui.available_size(), egui::Sense::click_and_drag());
        if ui.ctx().input(|i| i.focused) && response.hovered() {
            if !ui.ctx().egui_wants_keyboard_input() {
                ui.ctx().input(|i| {
                    let no_mod = !i.modifiers.ctrl && !i.modifiers.alt && !i.modifiers.command;
                    if no_mod {
                        if i.key_pressed(egui::Key::ArrowLeft) { let _ = self.mpv.command("seek", &["-5", "relative"]); }
                        if i.key_pressed(egui::Key::ArrowRight) { let _ = self.mpv.command("seek", &["5", "relative"]); }
                    }
                    if i.key_pressed(egui::Key::ArrowUp) { self.adjust_volume(5.0); }
                    if i.key_pressed(egui::Key::ArrowDown) { self.adjust_volume(-5.0); }
                    if i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) { self.adjust_speed(0.1); }
                    if i.key_pressed(egui::Key::Minus) { self.adjust_speed(-0.1); }
                    if i.key_pressed(egui::Key::Backspace) { let _ = self.mpv.set_property("speed", 1.0_f64); }
                });
            }
            let sy = ui.ctx().input(|i| i.smooth_scroll_delta.y);
            if sy != 0.0 { self.adjust_volume(if sy > 0.0 { 5.0 } else { -5.0 }); }
        }
        let idle = self.mpv.get_property::<bool>("idle-active").unwrap_or(false)
            || self.mpv.get_property::<bool>("eof-reached").unwrap_or(false);
        if is_playing && !idle {
            self.paint_playback(ui.ctx(), ui.painter(), rect);
        } else {
            self.paint_mire(ui.ctx(), ui.painter(), rect);
        }
        PlayerInteraction {
            clicked: response.clicked_by(egui::PointerButton::Primary),
            double_clicked: response.double_clicked(),
            drag_started: response.drag_started_by(egui::PointerButton::Primary),
        }
    }

    fn adjust_volume(&self, delta: f64) {
        if let Ok(current_vol) = self.mpv.get_property::<f64>("volume") {
            let new_vol = (current_vol + delta).clamp(0.0, 100.0);
            let _ = self.mpv.set_property("volume", new_vol);
        }
    }

    pub fn adjust_speed(&self, delta: f64) {
        if let Ok(current_speed) = self.mpv.get_property::<f64>("speed") {
            let raw = (current_speed + delta).clamp(0.1, 4.0);
            let new_speed = (raw * 10.0).round() / 10.0;
            let _ = self.mpv.set_property("speed", new_speed);
        }
    }
}


pub(crate) struct ModTrackerData {
    pub(crate) path: String,
    #[allow(dead_code)]
    instruments: Vec<String>,
    pub(crate) timeline: Vec<(f32, usize, usize, Vec<String>)>,
}

pub(crate) fn trim_black_bars(img: image::DynamicImage) -> image::DynamicImage {
    let (w, h) = (img.width(), img.height());
    if w < 16 || h < 16 {
        return img;
    }
    let rgb = img.to_rgb8();
    let is_row_dark = |y: u32| -> bool {
        let step = (w / 32).max(1);
        let mut bright = 0u32;
        let mut total = 0u32;
        let mut x = 0u32;
        while x < w {
            let p = rgb.get_pixel(x, y);
            let luma = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
            if luma > 24 {
                bright += 1;
            }
            total += 1;
            x += step;
        }
        bright * 100 < total * 6
    };
    let is_col_dark = |x: u32| -> bool {
        let step = (h / 32).max(1);
        let mut bright = 0u32;
        let mut total = 0u32;
        let mut y = 0u32;
        while y < h {
            let p = rgb.get_pixel(x, y);
            let luma = (p[0] as u32 * 299 + p[1] as u32 * 587 + p[2] as u32 * 114) / 1000;
            if luma > 24 {
                bright += 1;
            }
            total += 1;
            y += step;
        }
        bright * 100 < total * 6
    };

    let max_y_trim = (h * 28) / 100;
    let max_x_trim = (w * 28) / 100;
    let mut top = 0u32;
    while top < max_y_trim && is_row_dark(top) {
        top += 1;
    }
    let mut bot = h;
    while bot > h.saturating_sub(max_y_trim) && bot > top + 16 && is_row_dark(bot - 1) {
        bot -= 1;
    }
    let mut left = 0u32;
    while left < max_x_trim && is_col_dark(left) {
        left += 1;
    }
    let mut right = w;
    while right > w.saturating_sub(max_x_trim) && right > left + 16 && is_col_dark(right - 1) {
        right -= 1;
    }

    let tw = right.saturating_sub(left);
    let th = bot.saturating_sub(top);
    drop(rgb);
    if tw >= 32 && th >= 32 && (top > 0 || bot < h || left > 0 || right < w) {
        img.crop_imm(left, top, tw, th)
    } else {
        img
    }
}

fn mix_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let inv = 1.0 - t;
    Color32::from_rgb(
        (a.r() as f32 * inv + b.r() as f32 * t).round().clamp(0.0, 255.0) as u8,
        (a.g() as f32 * inv + b.g() as f32 * t).round().clamp(0.0, 255.0) as u8,
        (a.b() as f32 * inv + b.b() as f32 * t).round().clamp(0.0, 255.0) as u8,
    )
}

fn tracker_channel_level(
    timeline: &[(f32, usize, usize, Vec<String>)],
    sample_idx: usize,
    ch: usize,
    t: f32,
) -> f32 {
    let mut i = sample_idx as isize;
    let mut vol_mul = 1.0_f32;
    let mut saw_vol = false;
    let mut stepped = 0usize;
    while i >= 0 && stepped < 24 {
        let (row_t, _, _, ref cols) = timeline[i as usize];
        let age = t - row_t;
        if age > 1.8 {
            break;
        }
        if age >= 0.0 {
            if let Some(cell) = cols.get(ch) {
                if cell == "--- -- ---" {
                    i -= 1;
                    stepped += 1;
                    continue;
                }
                let mut parts = cell.split_whitespace();
                let note = parts.next().unwrap_or("---");
                let smp = parts.next().unwrap_or("--");
                let fx = parts.next().unwrap_or("---");

                if !saw_vol && fx.starts_with('C') {
                    if let Some(hex) = fx.get(1..3) {
                        if let Ok(v) = u8::from_str_radix(hex, 16) {
                            vol_mul = (v as f32 / 64.0).clamp(0.0, 1.0);
                            saw_vol = true;
                        }
                    }
                }

                if note.starts_with("===") {
                    let rel = (-age * 9.5).exp() * 0.25 * vol_mul;
                    return rel.clamp(0.0, 1.0);
                }
                if !note.starts_with("---") {
                    let attack = if age < 0.025 { 0.72 + (age / 0.025) * 0.28 } else { 1.0 };
                    let base = if saw_vol {
                        vol_mul
                    } else {
                        let s_hash = smp
                            .bytes()
                            .fold(0u32, |acc, b| acc.wrapping_mul(31).wrapping_add(b as u32));
                        0.78 + ((s_hash % 5) as f32) * 0.05
                    };
                    let vibrato = if fx.starts_with('0') || fx.starts_with('4') || fx.starts_with('7') {
                        0.04 * (t * 18.0 + ch as f32).sin()
                    } else {
                        0.0
                    };
                    let env = (-age * 2.15).exp();
                    return ((base * attack * env) + vibrato * env).clamp(0.0, 1.0);
                }
            }
        }
        i -= 1;
        stepped += 1;
    }
    0.0
}

pub(crate) fn tracker_channel_vu(
    timeline: &[(f32, usize, usize, Vec<String>)],
    cur_idx: usize,
    ch: usize,
    wrapped: f32,
) -> (f32, f32) {
    let cur = tracker_channel_level(timeline, cur_idx, ch, wrapped);
    let mut peak = cur;
    let mut p_idx = cur_idx;
    for k in 1..=4_u32 {
        let dt = (k as f32) * 0.08;
        let pt = wrapped - dt;
        if pt < 0.0 {
            break;
        }
        while p_idx > 0 && timeline[p_idx].0 > pt {
            p_idx -= 1;
        }
        let lvl = tracker_channel_level(timeline, p_idx, ch, pt);
        let decayed = if dt <= 0.22 {
            lvl
        } else {
            (lvl - (dt - 0.22) * 1.35).max(0.0)
        };
        if decayed > peak {
            peak = decayed;
        }
    }
    (cur, peak.clamp(0.0, 1.0))
}

fn period_to_note(period: u16) -> &'static str {
    const TABLE: &[(u16, &str)] = &[
        (856, "C-1"), (808, "C#1"), (762, "D-1"), (720, "D#1"), (678, "E-1"), (640, "F-1"),
        (604, "F#1"), (570, "G-1"), (538, "G#1"), (508, "A-1"), (480, "A#1"), (453, "B-1"),
        (428, "C-2"), (404, "C#2"), (381, "D-2"), (360, "D#2"), (339, "E-2"), (320, "F-2"),
        (302, "F#2"), (285, "G-2"), (269, "G#2"), (254, "A-2"), (240, "A#2"), (226, "B-2"),
        (214, "C-3"), (202, "C#3"), (190, "D-3"), (180, "D#3"), (170, "E-3"), (160, "F-3"),
        (151, "F#3"), (143, "G-3"), (135, "G#3"), (127, "A-3"), (120, "A#3"), (113, "B-3"),
    ];
    if period == 0 { return "---"; }
    TABLE.iter().min_by_key(|(p, _)| (*p as i32 - period as i32).abs()).map(|(_, n)| *n).unwrap_or("???")
}

pub(crate) fn parse_mod_patterns(path: &str) -> Option<ModTrackerData> {
    let data = std::fs::read(path).ok()?;
    if data.starts_with(b"Extended Module:") { return parse_xm(&data, path); }
    if data.len() >= 48 && &data[44..48] == b"SCRM" { return parse_s3m(&data, path); }
    if data.starts_with(b"IMPM") { return parse_it(&data, path); }
    if data.len() < 1084 { return None; }
    let (chans, hdr, slen_off, ord_off) = match &data[1080..1084] {
        b"M.K." | b"M!K!" | b"FLT4" | b"4CHN" => (4, 1084, 950, 952),
        b"6CHN" => (6, 1084, 950, 952),
        b"8CHN" | b"FLT8" | b"OCTA" | b"CD81" => (8, 1084, 950, 952),
        _ if path.to_ascii_lowercase().ends_with(".mod") => (4, 600, 470, 472),
        _ => return None,
    };
    let song_len = (data[slen_off] as usize).clamp(1, 128);
    let orders = &data[ord_off..ord_off + song_len];
    let max_pat = orders.iter().copied().max().unwrap_or(0) as usize;
    let pat_bytes = 64 * chans * 4;
    if data.len() < hdr + (max_pat + 1) * pat_bytes { return None; }

    let (mut speed, mut bpm, mut cur_time, mut ord_idx, mut start_row) = (6.0_f32, 125.0_f32, 0.0_f32, 0usize, 0usize);
    let mut timeline = Vec::with_capacity(song_len * 64);

    while ord_idx < song_len {
        let pat = orders[ord_idx] as usize;
        let base = hdr + pat * pat_bytes;
        let mut jump_to: Option<usize> = None;
        let mut next_start_row: usize = 0;
        let mut did_break = false;

        for row in start_row..64 {
            let mut cols = Vec::with_capacity(chans);
            for ch in 0..chans {
                let o = base + (row * chans + ch) * 4;
                if o + 4 > data.len() { break; }
                let (b0, b1, b2, b3) = (data[o], data[o + 1], data[o + 2], data[o + 3]);
                let smp = (b0 & 0xF0) | (b2 >> 4);
                let period = (((b0 & 0x0F) as u16) << 8) | (b1 as u16);
                let (cmd, val) = (b2 & 0x0F, b3);
                if cmd == 0x0F && val > 0 {
                    if val < 0x20 { speed = val as f32; } else { bpm = val as f32; }
                } else if cmd == 0x0B {
                    jump_to = Some(val as usize);
                } else if cmd == 0x0D {
                    let target = (((val >> 4) as usize) * 10 + ((val & 0x0F) as usize)).min(63);
                    next_start_row = target;
                    did_break = true;
                }

                let s_str = if smp == 0 { "--".to_string() } else { format!("{:02X}", smp) };
                let e_str = if cmd == 0 && val == 0 { "---".to_string() } else { format!("{:X}{:02X}", cmd, val) };
                cols.push(format!("{} {} {}", period_to_note(period), s_str, e_str));
            }
            timeline.push((cur_time, pat, row, cols));
            cur_time += speed * (2.5 / bpm);
            if jump_to.is_some() || did_break { break; }
        }
        start_row = next_start_row;
        if let Some(t) = jump_to {
            if t <= ord_idx { break; }
            ord_idx = t;
        } else {
            ord_idx += 1;
        }
    }

    let sample_count = if hdr == 1084 { 31 } else { 15 };
    let mut instruments = Vec::with_capacity(sample_count);
    for s in 0..sample_count {
        let off = 20 + s * 30;
        if off + 22 <= data.len() {
            let raw = &data[off..off + 22];
            let end = raw.iter().position(|&b| b == 0).unwrap_or(22);
            let name = String::from_utf8_lossy(&raw[..end]).trim_end().to_string();
            if !name.is_empty() {
                instruments.push(name);
            }
        }
    }
    Some(ModTrackerData { path: path.to_string(), instruments, timeline })
}

fn note_idx_to_name(n: u8) -> String {
    const NAMES: [&str; 12] = ["C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-"];
    if n == 0 || n > 119 { return "---".into(); }
    let idx = (n - 1) as usize;
    format!("{}{}", NAMES[idx % 12], idx / 12)
}

fn parse_xm(data: &[u8], path: &str) -> Option<ModTrackerData> {
    if data.len() < 336 || !data.starts_with(b"Extended Module:") { return None; }
    let hdr_sz = u32::from_le_bytes(data[60..64].try_into().ok()?) as usize;
    let song_len = (u16::from_le_bytes(data[64..66].try_into().ok()?) as usize).clamp(1, 256);
    let chans = (u16::from_le_bytes(data[68..70].try_into().ok()?) as usize).clamp(1, 32);
    let num_pat = u16::from_le_bytes(data[70..72].try_into().ok()?) as usize;
    let num_ins = u16::from_le_bytes(data[72..74].try_into().ok()?) as usize;
    let mut speed = (u16::from_le_bytes(data[76..78].try_into().ok()?) as f32).max(1.0);
    let mut bpm = (u16::from_le_bytes(data[78..80].try_into().ok()?) as f32).max(32.0);
    let mut pos = 60 + hdr_sz;
    let mut patterns = Vec::with_capacity(num_pat);
    for _ in 0..num_pat {
        if pos + 9 > data.len() { break; }
        let ph_len = u32::from_le_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let rows = u16::from_le_bytes(data[pos + 5..pos + 7].try_into().ok()?) as usize;
        let p_sz = u16::from_le_bytes(data[pos + 7..pos + 9].try_into().ok()?) as usize;
        let Some(p_start) = pos.checked_add(ph_len) else { break; };
        let p_end = p_start.saturating_add(p_sz).min(data.len());
        let mut grid = vec![vec!["--- -- ---".to_string(); chans]; rows];
        let mut cur = p_start;
        for r in 0..rows {
            for c in 0..chans {
                if cur >= p_end { break; }
                let b = data[cur];
                cur += 1;
                let (mut note, mut ins, mut fx, mut param) = (0u8, 0u8, 0u8, 0u8);
                if b & 0x80 != 0 {
                    if b & 1 != 0 && cur < p_end { note = data[cur]; cur += 1; }
                    if b & 2 != 0 && cur < p_end { ins = data[cur]; cur += 1; }
                    if b & 4 != 0 && cur < p_end { cur += 1; }
                    if b & 8 != 0 && cur < p_end { fx = data[cur]; cur += 1; }
                    if b & 16 != 0 && cur < p_end { param = data[cur]; cur += 1; }
                } else {
                    note = b;
                    if cur + 3 < p_end {
                        ins = data[cur]; fx = data[cur + 2]; param = data[cur + 3];
                        cur += 4;
                    } else {
                        break;
                    }
                }
                let n_s = if note == 97 { "===".into() } else { note_idx_to_name(note) };
                let i_s = if ins == 0 { "--".into() } else { format!("{:02X}", ins) };
                let e_s = if fx == 0 && param == 0 { "---".into() } else { format!("{:X}{:02X}", fx & 0x0F, param) };
                grid[r][c] = format!("{} {} {}", n_s, i_s, e_s);
            }
        }
        patterns.push(grid);
        pos = p_end;
    }
    let mut instruments = Vec::new();
    for _ in 0..num_ins {
        if pos + 29 > data.len() { break; }
        let ih_sz = u32::from_le_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
        let raw = &data[pos + 4..pos + 26];
        let end = raw.iter().position(|&b| b == 0).unwrap_or(22);
        let name = String::from_utf8_lossy(&raw[..end]).trim_end().to_string();
        if !name.is_empty() { instruments.push(name); }
        let smp_cnt = u16::from_le_bytes(data[pos + 27..pos + 29].try_into().ok()?) as usize;
        let Some(next_pos) = pos.checked_add(ih_sz) else { break; };
        pos = next_pos;
        for _ in 0..smp_cnt {
            if pos + 40 > data.len() { break; }
            let slen = u32::from_le_bytes(data[pos..pos + 4].try_into().ok()?) as usize;
            let Some(after_smp) = pos.checked_add(40).and_then(|v| v.checked_add(slen)) else { break; };
            pos = after_smp;
        }
    }
    let mut timeline = Vec::new();
    let mut cur_time = 0.0_f32;
    for i in 0..song_len {
        let pat = data[80 + i] as usize;
        let Some(grid) = patterns.get(pat) else { continue; };
        for (r, cols) in grid.iter().enumerate() {
            for cell in cols {
                if let Some(fx_str) = cell.split_whitespace().nth(2) {
                    if let Ok(v) = u8::from_str_radix(&fx_str[1..], 16) {
                        if fx_str.starts_with("F") && v > 0 {
                            if v < 0x20 { speed = v as f32; } else { bpm = v as f32; }
                        }
                    }
                }
            }
            timeline.push((cur_time, pat, r, cols.clone()));
            cur_time += speed * (2.5 / bpm);
        }
    }
    Some(ModTrackerData { path: path.to_string(), instruments, timeline })
}

fn s3m_note_to_name(n: u8) -> String {
    const NAMES: [&str; 12] = ["C-", "C#", "D-", "D#", "E-", "F-", "F#", "G-", "G#", "A-", "A#", "B-"];
    if n == 254 { return "===".into(); }
    if n >= 250 { return "---".into(); }
    let hi = (n >> 4) as usize;
    let lo = (n & 0x0F) as usize;
    if lo >= 12 { return "---".into(); }
    format!("{}{}", NAMES[lo], hi)
}

fn parse_s3m(data: &[u8], path: &str) -> Option<ModTrackerData> {
    if data.len() < 96 || &data[44..48] != b"SCRM" { return None; }
    let ord_num = u16::from_le_bytes(data[32..34].try_into().ok()?) as usize;
    let ins_num = u16::from_le_bytes(data[34..36].try_into().ok()?) as usize;
    let pat_num = u16::from_le_bytes(data[36..38].try_into().ok()?) as usize;
    let speed = (data[49] as f32).max(1.0);
    let bpm = (data[50] as f32).max(32.0);
    let mut ch_map = [255usize; 32];
    let mut chans = 0usize;
    for i in 0..32 {
        if data[64 + i] < 16 { ch_map[i] = chans; chans += 1; }
    }
    if chans == 0 { return None; }
    let ptr_base = 96 + ord_num;
    let mut instruments = Vec::new();
    for i in 0..ins_num {
        let off = ptr_base + i * 2;
        if off + 2 > data.len() { break; }
        let para = (u16::from_le_bytes(data[off..off + 2].try_into().ok()?) as usize) * 16;
        if para + 80 <= data.len() {
            let raw = &data[para + 48..para + 76];
            let end = raw.iter().position(|&b| b == 0).unwrap_or(28);
            let name = String::from_utf8_lossy(&raw[..end]).trim_end().to_string();
            if !name.is_empty() { instruments.push(name); }
        }
    }
    let mut patterns = Vec::with_capacity(pat_num);
    for i in 0..pat_num {
        let off = ptr_base + (ins_num + i) * 2;
        if off + 2 > data.len() { patterns.push(Vec::new()); continue; }
        let para = (u16::from_le_bytes(data[off..off + 2].try_into().ok()?) as usize) * 16;
        if para + 2 > data.len() { patterns.push(Vec::new()); continue; }
        let plen = u16::from_le_bytes(data[para..para + 2].try_into().ok()?) as usize;
        let end = (para + 2 + plen).min(data.len());
        let mut cur = para + 2;
        let mut grid = vec![vec!["--- -- ---".to_string(); chans]; 64];
        let mut row = 0usize;
        while row < 64 && cur < end {
            let b = data[cur]; cur += 1;
            if b == 0 { row += 1; continue; }
            let ch = ch_map[(b & 31) as usize];
            let (mut note, mut ins, mut cmd, mut info) = (255u8, 0u8, 0u8, 0u8);
            if b & 32 != 0 && cur + 1 < end { note = data[cur]; ins = data[cur + 1]; cur += 2; }
            if b & 64 != 0 && cur < end { cur += 1; }
            if b & 128 != 0 && cur + 1 < end { cmd = data[cur]; info = data[cur + 1]; cur += 2; }
            if ch < chans {
                let n_s = s3m_note_to_name(note);
                let i_s = if ins == 0 { "--".into() } else { format!("{:02X}", ins) };
                let e_s = if cmd == 0 && info == 0 { "---".into() } else { format!("{:X}{:02X}", cmd & 0x0F, info) };
                grid[row][ch] = format!("{} {} {}", n_s, i_s, e_s);
            }
        }
        patterns.push(grid);
    }
    let mut timeline = Vec::new();
    let mut cur_time = 0.0_f32;
    for i in 0..ord_num {
        if 96 + i >= data.len() { break; }
        let pat = data[96 + i] as usize;
        if pat == 255 { break; }
        if pat == 254 { continue; }
        let Some(grid) = patterns.get(pat) else { continue; };
        for (r, cols) in grid.iter().enumerate() {
            timeline.push((cur_time, pat, r, cols.clone()));
            cur_time += speed * (2.5 / bpm);
        }
    }
    Some(ModTrackerData { path: path.to_string(), instruments, timeline })
}

fn parse_it(data: &[u8], path: &str) -> Option<ModTrackerData> {
    if data.len() < 192 || !data.starts_with(b"IMPM") { return None; }
    let ord_num = u16::from_le_bytes(data[32..34].try_into().ok()?) as usize;
    let ins_num = u16::from_le_bytes(data[36..38].try_into().ok()?) as usize;
    let smp_num = u16::from_le_bytes(data[38..40].try_into().ok()?) as usize;
    let pat_num = u16::from_le_bytes(data[40..42].try_into().ok()?) as usize;
    let speed = (data[50] as f32).max(1.0);
    let bpm = (data[51] as f32).max(32.0);
    let ptr_base = 192 + ord_num;
    let mut instruments = Vec::new();
    let (item_cnt, item_base, name_off) = if ins_num > 0 {
        (ins_num, ptr_base, 32)
    } else {
        (smp_num, ptr_base + ins_num * 4, 20)
    };
    for i in 0..item_cnt {
        let off = item_base + i * 4;
        if off + 4 > data.len() { break; }
        let ptr = u32::from_le_bytes(data[off..off + 4].try_into().ok()?) as usize;
        if ptr + name_off + 26 <= data.len() {
            let raw = &data[ptr + name_off..ptr + name_off + 26];
            let end = raw.iter().position(|&b| b == 0).unwrap_or(26);
            let name = String::from_utf8_lossy(&raw[..end]).trim_end().to_string();
            if !name.is_empty() { instruments.push(name); }
        }
    }
    let pat_base = ptr_base + (ins_num + smp_num) * 4;
    let mut max_ch = 4usize;
    let mut patterns = Vec::with_capacity(pat_num);
    for i in 0..pat_num {
        let off = pat_base + i * 4;
        if off + 4 > data.len() { patterns.push((0, Vec::new())); continue; }
        let ptr = u32::from_le_bytes(data[off..off + 4].try_into().ok()?) as usize;
        if ptr == 0 || ptr + 8 > data.len() { patterns.push((0, Vec::new())); continue; }
        let plen = u16::from_le_bytes(data[ptr..ptr + 2].try_into().ok()?) as usize;
        let rows = (u16::from_le_bytes(data[ptr + 2..ptr + 4].try_into().ok()?) as usize).clamp(1, 200);
        let end = (ptr + 8 + plen).min(data.len());
        let mut cur = ptr + 8;
        let mut raw_rows = vec![Vec::new(); rows];
        let mut last_mask = [0u8; 64];
        let mut last_val = [(0u8, 0u8, 0u8, 0u8); 64];
        let mut r = 0usize;
        while r < rows && cur < end {
            let b = data[cur]; cur += 1;
            if b == 0 { r += 1; continue; }
            let ch = ((b - 1) & 63) as usize;
            if ch + 1 > max_ch { max_ch = ch + 1; }
            let mask = if b & 128 != 0 {
                if cur >= end { break; }
                let m = data[cur]; cur += 1;
                last_mask[ch] = m; m
            } else { last_mask[ch] };
            let (mut n, mut ins, mut fx, mut prm) = last_val[ch];
            if mask & 1 != 0 && cur < end { n = data[cur]; cur += 1; }
            if mask & 2 != 0 && cur < end { ins = data[cur]; cur += 1; }
            if mask & 4 != 0 && cur < end { cur += 1; }
            if mask & 8 != 0 && cur + 1 < end { fx = data[cur]; prm = data[cur + 1]; cur += 2; }
            last_val[ch] = (n, ins, fx, prm);
            let n_s = if n == 254 { "===".into() } else if n >= 120 { "---".into() } else { note_idx_to_name(n + 1) };
            let i_s = if ins == 0 { "--".into() } else { format!("{:02X}", ins) };
            let e_s = if fx == 0 && prm == 0 { "---".into() } else { format!("{:X}{:02X}", fx & 0x0F, prm) };
            raw_rows[r].push((ch, format!("{} {} {}", n_s, i_s, e_s)));
        }
        patterns.push((rows, raw_rows));
    }
    let chans = max_ch.min(16);
    let mut timeline = Vec::new();
    let mut cur_time = 0.0_f32;
    for i in 0..ord_num {
        if 192 + i >= data.len() { break; }
        let pat = data[192 + i] as usize;
        if pat == 255 { break; }
        if pat == 254 { continue; }
        let Some((rows, raw_rows)) = patterns.get(pat) else { continue; };
        for r in 0..*rows {
            let mut cols = vec!["--- -- ---".to_string(); chans];
            for (ch, cell) in &raw_rows[r] {
                if *ch < chans { cols[*ch] = cell.clone(); }
            }
            timeline.push((cur_time, pat, r, cols));
            cur_time += speed * (2.5 / bpm);
        }
    }
    Some(ModTrackerData { path: path.to_string(), instruments, timeline })
}

pub fn classify_audio_or_tracker(path: &std::path::Path) -> (bool, bool) {
    let ext_lower = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase());
    let is_tracker = ext_lower
        .as_deref()
        .is_some_and(|ext| matches!(ext, "mod" | "xm" | "it" | "s3m"));
    let is_audio = ext_lower.as_deref().is_some_and(|ext| {
        matches!(
            ext,
            "mp3" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wav" | "wma" | "alac"
        )
    });
    (is_tracker, is_audio)
}
