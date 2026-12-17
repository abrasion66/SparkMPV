use crate::lang::LangManager;
use eframe::egui::{self, Color32, CornerRadius, PaintCallback, Pos2, Rect, TextureHandle};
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
        }
    }

    pub fn paint_video_in_rect(&self, painter: &egui::Painter, rect: Rect) {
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

                    if owned.fbo.is_none() || owned.fbo_size != (w, h) {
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

    pub fn ui(&mut self, ui: &mut egui::Ui, is_playing: bool, _lang: &LangManager) {
        let avail = ui.available_size();
        let (rect, response) = ui.allocate_exact_size(avail, egui::Sense::hover());

        // Actif uniquement si la fenêtre a le focus ET que la souris survole le Player
        if ui.ctx().input(|i| i.focused) && response.hovered() {
            if !ui.ctx().egui_wants_keyboard_input() {
                ui.ctx().input(|i| {
                    if i.key_pressed(egui::Key::ArrowLeft) {
                        let _ = self.mpv.command("seek", &["-5", "relative"]);
                    }
                    if i.key_pressed(egui::Key::ArrowRight) {
                        let _ = self.mpv.command("seek", &["5", "relative"]);
                    }
                    if i.key_pressed(egui::Key::ArrowUp) {
                        self.adjust_volume(5.0);
                    }
                    if i.key_pressed(egui::Key::ArrowDown) {
                        self.adjust_volume(-5.0);
                    }
                    if i.key_pressed(egui::Key::Plus) || i.key_pressed(egui::Key::Equals) || i.key_pressed(egui::Key::CloseBracket) {
                        self.adjust_speed(0.1);
                    }
                    if i.key_pressed(egui::Key::Minus) || i.key_pressed(egui::Key::OpenBracket) {
                        self.adjust_speed(-0.1);
                    }
                    if i.key_pressed(egui::Key::Backspace) {
                        let _ = self.mpv.set_property("speed", 1.0_f64);
                    }
                });
            }

            let scroll_y = ui.ctx().input(|i| i.smooth_scroll_delta.y);
            if scroll_y != 0.0 {
                let delta = if scroll_y > 0.0 { 5.0 } else { -5.0 };
                self.adjust_volume(delta);
            }
        }

        if is_playing {
            self.paint_video_in_rect(ui.painter(), rect);
        } else {
            self.paint_mire(ui.ctx(), ui.painter(), rect);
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
