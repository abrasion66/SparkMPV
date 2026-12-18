use eframe::egui::{self, Color32, CornerRadius, PaintCallback, Pos2, Rect, Stroke, TextureHandle};
use eframe::egui_glow;
use eframe::glow::HasContext;
use libmpv2::Mpv;
use libmpv2::render::{OpenGLInitParams, RenderContext, RenderParam, RenderParamApiType};
use std::ffi::{CStr, CString, c_void};
use std::sync::{Arc, Mutex};

type GetProcAddrArc = Arc<dyn for<'a> Fn(&'a CStr) -> *const c_void + Send + Sync>;

/// Wrapper propriétaire qui garantit que RenderContext est libéré AVANT Mpv
struct OwnedRenderContext {
    _mpv: Arc<Mpv>,
    ctx: RenderContext<'static>,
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
                .expect("Impossible d'initialiser le contexte OpenGL de libmpv");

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



    pub fn paint_shaded_cube(&self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        painter.rect_filled(rect, CornerRadius::same(6), Color32::BLACK);
        let paused = self.is_paused
            || self.mpv.get_property::<bool>("pause").unwrap_or(false)
            || self.mpv.get_property::<bool>("core-idle").unwrap_or(false);
        let t = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0) as f32;
        let (ax, ay, az) = (t * 0.75, t * 1.15, t * 0.45);

        let vertices: [[f32; 3]; 8] = [
            [-1.0, -1.0, -1.0], [ 1.0, -1.0, -1.0],
            [ 1.0,  1.0, -1.0], [-1.0,  1.0, -1.0],
            [-1.0, -1.0,  1.0], [ 1.0, -1.0,  1.0],
            [ 1.0,  1.0,  1.0], [-1.0,  1.0,  1.0],
        ];

        let faces: [[usize; 4]; 6] = [
            [0, 3, 2, 1], // Back
            [4, 5, 6, 7], // Front
            [0, 1, 5, 4], // Bottom
            [2, 3, 7, 6], // Top
            [0, 4, 7, 3], // Left
            [1, 2, 6, 5], // Right
        ];

        let base_scale = rect.width().min(rect.height()) * 0.24;
        let scale = base_scale * (1.0 + 0.10 * (t * 1.6).sin());
        let max_dx = (rect.width() * 0.28 - scale * 0.5).max(0.0);
        let max_dy = (rect.height() * 0.14 - scale * 0.2).max(0.0);
        let center = Pos2::new(
            rect.center().x + (t * 0.95).sin() * max_dx,
            rect.center().y + (t * 1.45).cos() * max_dy,
        );
        let (sx, cx) = ax.sin_cos();
        let (sy, cy) = ay.sin_cos();
        let (sz, cz) = az.sin_cos();

        let mut rotated = [[0.0_f32; 3]; 8];
        let mut projected = [Pos2::ZERO; 8];

        for (i, &[x0, y0, z0]) in vertices.iter().enumerate() {
            // Strict orthogonal 3D rotation (X -> Y -> Z)
            let y1 = y0 * cx - z0 * sx;
            let z1 = y0 * sx + z0 * cx;

            let x2 = x0 * cy + z1 * sy;
            let z2 = -x0 * sy + z1 * cy;

            let x3 = x2 * cz - y1 * sz;
            let y3 = x2 * sz + y1 * cz;

            rotated[i] = [x3, y3, z2];
            let fov = 3.8 / (z2 + 4.8);
            projected[i] = Pos2::new(center.x + x3 * scale * fov, center.y + y3 * scale * fov);
        }

        // Normalized directional lightsource (top-left-front)
        let lx: f32 = -0.55;
        let ly: f32 = -0.65;
        let lz: f32 = -0.52;

        let mut visible_faces: Vec<(usize, f32, f32)> = Vec::with_capacity(6);

        for (idx, f) in faces.iter().enumerate() {
            let v0 = rotated[f[0]];
            let v1 = rotated[f[1]];
            let v2 = rotated[f[2]];
            let v3 = rotated[f[3]];

            // Face centroid points strictly outward from origin
            let cx_f = (v0[0] + v1[0] + v2[0] + v3[0]) * 0.25;
            let cy_f = (v0[1] + v1[1] + v2[1] + v3[1]) * 0.25;
            let cz_f = (v0[2] + v1[2] + v2[2] + v3[2]) * 0.25;

            // Outward normal is simply the normalized face centroid for a centered cube
            let len = (cx_f * cx_f + cy_f * cy_f + cz_f * cz_f).sqrt().max(1e-5);
            let nx = cx_f / len;
            let ny = cy_f / len;
            let nz = cz_f / len;

            // Perspective backface culling: camera sits at (0, 0, -4.8)
            let view_dot = nx * (-cx_f) + ny * (-cy_f) + nz * (-4.8 - cz_f);
            if view_dot <= 0.0 {
                continue;
            }

            let ndotl = (nx * lx + ny * ly + nz * lz).max(0.0);
            let intensity = (0.14 + 0.86 * ndotl).clamp(0.0, 1.0);

            visible_faces.push((idx, cz_f, intensity));
        }

        visible_faces.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));

        for (face_idx, _, light) in visible_faces {
            let f = faces[face_idx];
            let pts = vec![
                projected[f[0]],
                projected[f[1]],
                projected[f[2]],
                projected[f[3]],
            ];

            let shade = (24.0 + 231.0 * light) as u8;
            let fill = Color32::from_rgb((shade as f32 * 0.35) as u8, (shade as f32 * 0.82) as u8, shade);

            painter.add(egui::Shape::convex_polygon(pts, fill, Stroke::NONE));
        }

        if !paused {
            ctx.request_repaint();
        }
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
        let total_chars = (8 + chans * 12) as f32;
        let font_w = ((rect.width() - 20.0) / (total_chars * 0.61)).clamp(10.0, 26.0);
        let font_h = (rect.height() / 11.5).clamp(10.0, 24.0);
        let font_size = font_w.min(font_h);
        let row_h = (font_size * 1.40).max(15.0);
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


    pub fn paint_playback(&mut self, ctx: &egui::Context, painter: &egui::Painter, rect: Rect) {
        if self.is_tracker_playing() {
            let split_y = rect.top() + rect.height() * (2.0 / 3.0);
            let top_rect = Rect::from_min_max(rect.min, Pos2::new(rect.max.x, split_y));
            let bot_rect = Rect::from_min_max(Pos2::new(rect.min.x, split_y + 2.0), rect.max);
            let t = self.mpv.get_property::<f64>("time-pos").unwrap_or(0.0) as f32;
            self.paint_shaded_cube(ctx, painter, top_rect);
            self.paint_instrument_credits(painter, top_rect, t);
            self.paint_tracker_sheet(painter, bot_rect);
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
