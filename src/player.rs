use eframe::egui::{self, Color32, CornerRadius, PaintCallback, Pos2, Rect, Stroke, TextureHandle};
use eframe::egui_glow;
use eframe::glow::HasContext;
use libmpv2::Mpv;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType};
use std::ffi::{CStr, CString, c_void};
use std::sync::{Arc, Mutex};

type GetProcAddrArc = Arc<dyn for<'a> Fn(&'a CStr) -> *const c_void + Send + Sync>;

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
    render_ctx: Option<Arc<Mutex<OwnedRenderContext>>>,
    mire_tex: Option<TextureHandle>,
    tracker_data: Option<ModTrackerData>,
    cd_cover: Arc<Mutex<(String, Option<egui::ColorImage>)>>,
    cd_tex: Option<(String, TextureHandle)>,
}

impl PlayerPane {
    pub fn new(cc: &eframe::CreationContext<'_>, mpv: Arc<Mpv>) -> Self {
        let mut render_ctx = None;
        let mpv_for_render = Arc::clone(&mpv);

        if let Some(get_proc_addr) = &cc.get_proc_address {
            let ctx_egui = cc.egui_ctx.clone();
            let gpa: GetProcAddrArc = Arc::clone(get_proc_addr);

            let mut mpv_gl = mpv
                .create_render_context(vec![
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
                ])
                .expect("Failed to initialize libmpv OpenGL context");

            mpv_gl.set_update_callback(move || {
                ctx_egui.request_repaint();
            });

            let static_ctx: RenderContext<'static> = unsafe { std::mem::transmute(mpv_gl) };

            render_ctx = Some(Arc::new(Mutex::new(OwnedRenderContext {
                _mpv: mpv_for_render,
                ctx: static_ctx,
                fbo: None,
                tex: None,
                fbo_size: (0, 0),
            })));
        }

        Self {
            is_paused: false,
            mpv,
            render_ctx,
            mire_tex: None,
            tracker_data: None,
            cd_cover: Arc::new(Mutex::new((String::new(), None))),
            cd_tex: None,
        }
    }

    pub fn paint_video_in_rect(&self, painter: &egui::Painter, rect: Rect) {
        painter.ctx().request_repaint_after(std::time::Duration::from_millis(16));
        painter.rect_filled(rect, CornerRadius::same(6), Color32::BLACK);
        let Some(r_ctx) = &self.render_ctx else {
            return;
        };
        let r_ctx_clone = Arc::clone(r_ctx);

        let callback = egui_glow::CallbackFn::new(move |info, gl_painter| {
            let gl = gl_painter.gl();
            let vp = info.viewport_in_pixels();
            let w = vp.width_px.max(1);
            let h = vp.height_px.max(1);

            if let Ok(mut owned) = r_ctx_clone.lock() {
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
    fn is_tracker_playing(&self) -> bool {
        let is_idle = self.mpv.get_property::<bool>("idle-active").unwrap_or(false);
        let is_eof = self.mpv.get_property::<bool>("eof-reached").unwrap_or(false);
        if is_idle || is_eof {
            return false;
        }
        self.mpv
            .get_property::<String>("path")
            .ok()
            .and_then(|p| {
                std::path::Path::new(&p)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| s.to_ascii_lowercase())
            })
            .is_some_and(|ext| matches!(ext.as_str(), "mod" | "xm" | "it" | "s3m"))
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
        let (rings, dots_per_ring) = (32usize, 96usize);
        let tunnel_r = rect.width().max(rect.height()) * (0.43 + 0.04 * (t * 2.2).sin());
        let speed_mul = self.current_tunnel_speed(t);
        let scroll = (t * speed_mul).fract();
        for r_i in 0..rings {
            let depth_norm = ((r_i as f32) + (1.0 - scroll)) / (rings as f32);
            let z = 0.55 + depth_norm.powf(1.55) * 21.0;
            let persp = 1.75 / z;
            let bend_x = (t * 1.65 - z * 0.28).sin() * rect.width() * 0.18 * depth_norm;
            let bend_y = (t * 1.30 - z * 0.24).cos() * rect.height() * 0.14 * depth_norm;
            let ring_cx = rect.center().x + bend_x;
            let ring_cy = rect.center().y + bend_y;
            let fade = (1.0 - depth_norm).powf(0.85) * (depth_norm * 18.0).clamp(0.0, 1.0);
            let alpha = (fade * 215.0) as u8;
            if alpha < 8 { continue; }
            let scale_ui = (rect.width() / 640.0).clamp(0.75, 2.0);
            let dot_rad = ((0.50 + persp.powf(1.35) * 5.8) * scale_ui).clamp(0.65, 22.0);
            for d_i in 0..dots_per_ring {
                let ang = (d_i as f32) * std::f32::consts::TAU / (dots_per_ring as f32);
                let dx = ring_cx + ang.cos() * tunnel_r * persp;
                let dy = ring_cy + ang.sin() * tunnel_r * persp;
                let cur_pos = Pos2::new(dx, dy);
                if rect.contains(cur_pos) {
                    let wave = (t * 1.6 - z * 0.55 + ang * 2.0).sin() * 0.5 + 0.5;
                    let warm = (t * 1.1 + z * 0.35 - ang).cos() * 0.5 + 0.5;
                    let r_u = (purple.r() as f32 * (1.0 - wave) + cyan.r() as f32 * wave + warm * 55.0).clamp(0.0, 255.0) as u8;
                    let g_u = (purple.g() as f32 * (1.0 - wave) + cyan.g() as f32 * wave + (1.0 - warm) * 35.0).clamp(0.0, 255.0) as u8;
                    let b_u = (purple.b() as f32 * (1.0 - wave) + cyan.b() as f32 * wave + 25.0).clamp(0.0, 255.0) as u8;
                    let col = Color32::from_rgba_unmultiplied(r_u, g_u, b_u, alpha);
                    for step in (1..=6_u32).rev() {
                        let frac = (step as f32) / 6.0;
                        let dt = frac * 0.10;
                        let p_scroll = ((t - dt).max(0.0) * speed_mul).fract();
                        let p_dn = ((r_i as f32) + (1.0 - p_scroll)) / (rings as f32);
                        if (p_dn - depth_norm).abs() > 0.25 { continue; }
                        let pz = 0.55 + p_dn.powf(1.55) * 21.0;
                        let ppersp = 1.75 / pz;
                        let pcx = rect.center().x + ((t - dt) * 1.65 - pz * 0.28).sin() * rect.width() * 0.18 * p_dn;
                        let pcy = rect.center().y + ((t - dt) * 1.30 - pz * 0.24).cos() * rect.height() * 0.14 * p_dn;
                        let ppos = Pos2::new(pcx + ang.cos() * tunnel_r * ppersp, pcy + ang.sin() * tunnel_r * ppersp);
                        let decay = (1.0 - frac).powf(2.1);
                        let p_alpha = (alpha as f32 * decay * 0.40) as u8;
                        if p_alpha > 4 {
                            let p_rad = (dot_rad * (0.45 + 0.55 * (1.0 - frac))).max(0.5);
                            let p_col = Color32::from_rgba_unmultiplied(
                                (r_u as f32 * 0.55) as u8,
                                (g_u as f32 * 0.85 + 35.0 * decay).min(255.0) as u8,
                                (b_u as f32 * 0.75 + 25.0 * decay).min(255.0) as u8,
                                p_alpha,
                            );
                            painter.circle_filled(ppos, p_rad, p_col);
                        }
                    }
                    painter.circle_filled(cur_pos, dot_rad, col);
                }
            }
        }

    }

    pub fn paint_shaded_cube(&self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        let painter = painter.with_clip_rect(rect);
        let paused = self.is_paused || self.mpv.get_property::<bool>("pause").unwrap_or(false) || self.mpv.get_property::<bool>("core-idle").unwrap_or(false);
        let t = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0) as f32;
        let (ax, ay, az) = (t * 0.75, t * 1.15, t * 0.45);
        let pts3 = [[-1.0_f32,-1.0,-1.0],[1.0,-1.0,-1.0],[1.0,1.0,-1.0],[-1.0,1.0,-1.0],[-1.0,-1.0,1.0],[1.0,-1.0,1.0],[1.0,1.0,1.0],[-1.0,1.0,1.0]];
        let orbit_angle = t * 0.95;
        let orbit_z = orbit_angle.sin();
        let depth_scale = 1.0 + 0.38 * orbit_z;
        let scale = rect.width().min(rect.height()) * 0.23 * depth_scale;
        let orbit_rx = rect.width() * 0.44;
        let ctr = Pos2::new(
            rect.center().x + orbit_angle.cos() * orbit_rx,
            rect.center().y + (t * 1.35).cos() * (rect.height() * 0.12),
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
        let faces = [[0,3,2,1],[4,5,6,7],[0,1,5,4],[2,3,7,6],[0,4,7,3],[1,2,6,5]];
        let mut f_light = [0.15_f32; 6];
        let mut f_front = [false; 6];
        for (idx, f) in faces.iter().enumerate() {
            let (v0, v1, v2, v3) = (rot[f[0]], rot[f[1]], rot[f[2]], rot[f[3]]);
            let (cx, cy, cz) = ((v0[0]+v1[0]+v2[0]+v3[0])*0.25, (v0[1]+v1[1]+v2[1]+v3[1])*0.25, (v0[2]+v1[2]+v2[2]+v3[2])*0.25);
            let len = (cx*cx + cy*cy + cz*cz).sqrt().max(1e-5);
            let (nx, ny, nz) = (cx/len, cy/len, cz/len);
            f_front[idx] = nx * (-cx) + ny * (-cy) + nz * (-4.8 - cz) > 0.0;
            f_light[idx] = (0.15 + 0.85 * (nx * -0.55 + ny * -0.65 + nz * -0.52).max(0.0)).clamp(0.0, 1.0);
            if f_front[idx] {
                let pts = vec![prj[f[0]], prj[f[1]], prj[f[2]], prj[f[3]]];
                painter.add(egui::Shape::convex_polygon(pts, Color32::from_rgba_unmultiplied(4, 6, 12, 191), Stroke::NONE));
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
        for layer in 0..7_usize {
            let f = 1.0 - (layer as f32) * 0.125;
            let off_x = -rx * 0.24 * (1.0 - f);
            let off_y = -ry * 0.26 * (1.0 - f);
            let t_col = (layer as f32) / 6.0;
            let col = Color32::from_rgb(
                (115.0 + 135.0 * t_col) as u8,
                (18.0 + 75.0 * t_col) as u8,
                (45.0 + 85.0 * t_col) as u8,
            );
            let mut pts = Vec::with_capacity(32);
            for k in 0..32 {
                let a = (k as f32) * std::f32::consts::TAU / 32.0;
                pts.push(Pos2::new(b_ctr.x + off_x + a.cos() * rx * f, b_ctr.y + off_y + a.sin() * ry * f));
            }
            painter.add(egui::Shape::convex_polygon(pts, col, Stroke::NONE));
        }
        painter.circle_filled(
            Pos2::new(b_ctr.x - rx * 0.32, b_ctr.y - ry * 0.34),
            (rx.min(ry) * 0.16).max(2.0),
            Color32::from_rgba_unmultiplied(255, 225, 235, 175),
        );
        let (bsin, bcos) = (t * 1.6).sin_cos();
        let (rx_s, ry_s) = (t * 0.9).sin_cos();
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
                painter.add(egui::Shape::convex_polygon(star_pts, Color32::from_rgb(255, 225, 95), Stroke::NONE));
            }
        }

        let edges: [(usize, usize, usize, usize); 12] = [
            (0,1,0,2),(1,2,0,5),(2,3,0,3),(3,0,0,4),
            (4,5,1,2),(5,6,1,5),(6,7,1,3),(7,4,1,4),
            (0,4,2,4),(1,5,2,5),(2,6,3,5),(3,7,3,4),
        ];
        let mut sorted: Vec<(f32, usize)> = edges.iter().enumerate().map(|(i,(a,b,_,_))| ((rot[*a][2]+rot[*b][2])*0.5, i)).collect();
        sorted.sort_by(|a,b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
        for (_, ei) in sorted {
            let (a, b, fa, fb) = edges[ei];
            let visible = f_front[fa] || f_front[fb];
            let light = f_light[fa].max(f_light[fb]);
            let shade = (35.0 + 220.0 * light) as u8;
            let alpha = if visible { 255 } else { 55 };
            let col = Color32::from_rgba_unmultiplied((shade as f32 * 0.35) as u8, (shade as f32 * 0.85) as u8, shade, alpha);
            let width = if visible { 1.4 + 1.8 * light } else { 1.0 };
            painter.line_segment([prj[a], prj[b]], Stroke::new(width, col));
        }
        if !paused { ctx.request_repaint(); }
    }

    pub fn paint_tracker_sheet(&mut self, painter: &egui::Painter, rect: Rect) {
        painter.rect_filled(rect, CornerRadius::same(6), Color32::from_rgb(8, 12, 20));
        let cyan = crate::accent_cyan();
        let purple = crate::accent_purple();
        painter.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(1.0, Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 90)),
            egui::StrokeKind::Inside,
        );

        let Ok(cur_path) = self.mpv.get_property::<String>("path") else { return; };
        if self.tracker_data.as_ref().map(|d| d.path.as_str()) != Some(cur_path.as_str()) {
            self.tracker_data = parse_mod_patterns(&cur_path);
        }
        let Some(ref data) = self.tracker_data else { return; };
        if data.timeline.is_empty() { return; }

        let time_pos = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0) as f32;
        let total_dur = data.timeline.last().map(|r| r.0 + 0.12).unwrap_or(1.0).max(0.1);
        let wrapped = time_pos % total_dur;
        let cur_idx = match data.timeline.binary_search_by(|r| {
            r.0.partial_cmp(&wrapped).unwrap_or(std::cmp::Ordering::Equal)
        }) {
            Ok(i) => i,
            Err(i) => i.saturating_sub(1),
        };

        let chans = data.timeline[0].3.len().max(1);
        // Responsive monospace sizing across full width
        let usable_w_est = (rect.width() - 16.0).max(40.0);
        let col_w_est = (usable_w_est * 0.88) / (chans as f32);
        let font_w = ((col_w_est - 4.0) / (10.0 * 0.61)).clamp(5.0, 26.0);
        let font_h = (rect.height() / 11.5).clamp(7.0, 24.0);
        let font_size = font_w.min(font_h);
        let row_h = (font_size * 1.42).max(11.0);
        let font = egui::FontId::monospace(font_size);

        let clipped = painter.with_clip_rect(rect.shrink(4.0));
        let half = (((rect.height() - 10.0) / row_h).floor().max(1.0) as isize) / 2;

        // Calculate exact horizontal column centers so channels never drift or overlap
        let usable_w = rect.width() - 16.0;
        let row_num_w = usable_w * 0.12;
        let chan_w = (usable_w - row_num_w) / (chans as f32);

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
                // Vertical separator line
                clipped.line_segment(
                    [
                        Pos2::new(rect.left() + 8.0 + row_num_w + chan_w * (c_i as f32), y - row_h * 0.5),
                        Pos2::new(rect.left() + 8.0 + row_num_w + chan_w * (c_i as f32), y + row_h * 0.5),
                    ],
                    Stroke::new(1.0, Color32::from_rgba_unmultiplied(cyan.r(), cyan.g(), cyan.b(), 40)),
                );

                let has_note = !cell.starts_with("---");
                let cell_col = if active {
                    Color32::WHITE
                } else if has_note {
                    Color32::from_rgb(110, 230, 255)
                } else {
                    Color32::from_rgba_unmultiplied(purple.r(), purple.g(), purple.b(), 150)
                };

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
                Pos2::new(left_x + 2.0, y + 2.0),
                egui::Align2::LEFT_CENTER,
                label,
                font.clone(),
                shadow,
            );
            clipped.text(
                Pos2::new(left_x + 0.8, y),
                egui::Align2::LEFT_CENTER,
                label,
                font.clone(),
                col,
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
        let mut y = rect.top();
        while y < rect.bottom() {
            clipped.line_segment([Pos2::new(rect.left(), y), Pos2::new(rect.right(), y)], Stroke::new(1.2, scan_col));
            y += 3.0;
        }
        clipped.rect_stroke(
            rect,
            CornerRadius::same(6),
            Stroke::new(6.0, Color32::from_rgba_unmultiplied(0, 12, 18, 110)),
            egui::StrokeKind::Inside,
        );
    }

    fn is_audio_playing(&self) -> bool {
        let idle = self.mpv.get_property::<bool>("idle-active").unwrap_or(false)
            || self.mpv.get_property::<bool>("eof-reached").unwrap_or(false);
        if idle { return false; }
        self.mpv
            .get_property::<String>("path")
            .ok()
            .and_then(|p| std::path::Path::new(&p).extension().and_then(|e| e.to_str()).map(|s| s.to_ascii_lowercase()))
            .is_some_and(|ext| matches!(ext.as_str(), "mp3" | "flac" | "ogg" | "opus" | "m4a" | "aac" | "wav" | "wma" | "alac"))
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
        let paused = self.is_paused || self.mpv.get_property::<bool>("pause").unwrap_or(false) || self.mpv.get_property::<bool>("core-idle").unwrap_or(false);
        let t = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0) as f32;
        let angle = t * 1.85;
        let ctr = rect.center();
        let radius = (rect.width().min(rect.height()) * 0.42).max(24.0);
        let cyan = crate::accent_cyan();
        let purple = crate::accent_purple();
        painter.circle_filled(ctr + egui::Vec2::new(6.0, 8.0), radius * 1.01, Color32::from_rgba_unmultiplied(0, 0, 0, 140));
        if let Some((_, ref tex)) = self.cd_tex {
            let mut mesh = egui::Mesh::with_texture(tex.id());
            let segs = 64usize;
            let (sa, ca) = angle.sin_cos();
            mesh.vertices.push(egui::epaint::Vertex { pos: ctr, uv: Pos2::new(0.5, 0.5), color: Color32::WHITE });
            for i in 0..=segs {
                let a = (i as f32) * std::f32::consts::TAU / (segs as f32);
                let (ux, uy) = (a.cos(), a.sin());
                let uv = Pos2::new(0.5 + 0.38 * (ux * ca + uy * sa), 0.5 + 0.38 * (-ux * sa + uy * ca));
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
        if !paused { ctx.request_repaint(); }
    }

    pub fn paint_playback(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        if self.is_tracker_playing() {
            let split_y = rect.top() + rect.height() * (2.0 / 3.0);
            let top_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, split_y));
            let bot_rect = Rect::from_min_max(Pos2::new(rect.min.x, split_y + 2.0), rect.max);
            let top_painter = painter.with_clip_rect(top_rect);
            let bot_painter = painter.with_clip_rect(bot_rect);
            let t = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0) as f32;
            self.paint_dot_tunnel(&top_painter, top_rect, t);
            if (t * 0.95).sin() >= 0.0 {
                self.paint_instrument_credits(&top_painter, top_rect, t);
                self.paint_shaded_cube(ctx, &top_painter, top_rect);
            } else {
                self.paint_shaded_cube(ctx, &top_painter, top_rect);
                self.paint_instrument_credits(&top_painter, top_rect, t);
            }
            self.paint_tracker_sheet(&bot_painter, bot_rect);
            self.paint_crt_overlay(painter, rect);
        } else if self.is_audio_playing() {
            self.paint_spinning_cd(ctx, painter, rect);
        } else {
            self.paint_video_in_rect(painter, rect);
        }
    }

    
    pub fn ui(&mut self, ui: &mut egui::Ui, is_playing: bool) -> bool {
        let (rect, response) = ui.allocate_exact_size(ui.available_size(), egui::Sense::click());
        if ui.ctx().input(|i| i.focused) && response.hovered() {
            if !ui.ctx().egui_wants_keyboard_input() {
                ui.ctx().input(|i| {
                    if i.key_pressed(egui::Key::ArrowLeft) { let _ = self.mpv.command("seek", &["-5", "relative"]); }
                    if i.key_pressed(egui::Key::ArrowRight) { let _ = self.mpv.command("seek", &["5", "relative"]); }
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
        response.double_clicked()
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


struct ModTrackerData {
    path: String,
    instruments: Vec<String>,
    timeline: Vec<(f32, usize, usize, Vec<String>)>,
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

fn parse_mod_patterns(path: &str) -> Option<ModTrackerData> {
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
