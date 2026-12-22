use crate::config::AppConfig;
use crate::lang::LangManager;
use eframe::egui::{self, Color32, FontId, Order, Pos2, Rect, Stroke, Vec2};
use libmpv2::Mpv;
use std::f32::consts::TAU;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const TV_GREEN: Color32 = Color32::from_rgb(150, 255, 55);
const TV_GREEN_BRIGHT: Color32 = Color32::from_rgb(205, 255, 95);
const TV_YELLOW: Color32 = Color32::from_rgb(255, 232, 60);
const TV_RED: Color32 = Color32::from_rgb(255, 70, 70);
const TV_RED_BRIGHT: Color32 = Color32::from_rgb(255, 118, 118);

/// Scheduled auto-quit time shown on the OSD clock.
#[derive(Clone, Copy, Debug)]
pub struct QuitTarget {
    pub hour: u8,
    pub minute: u8,
    pub skip_current_min: Option<(i32, i32)>,
}

#[cfg(unix)]
#[repr(C)]
struct LibcTm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    tm_gmtoff: isize,
    tm_zone: *const std::ffi::c_char,
}

#[cfg(unix)]
unsafe extern "C" {
    fn localtime_r(timep: *const i64, result: *mut LibcTm) -> *mut LibcTm;
}

/// Returns current local `(hour, minute, second)`.
pub fn local_hour_min_sec() -> (i32, i32, i32) {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);

    #[cfg(unix)]
    unsafe {
        let mut tm: LibcTm = std::mem::zeroed();
        if !localtime_r(&secs, &mut tm).is_null() {
            return (tm.tm_hour, tm.tm_min, tm.tm_sec);
        }
    }

    let day_secs = secs.rem_euclid(86_400);
    let h = (day_secs / 3_600) as i32;
    let m = ((day_secs % 3_600) / 60) as i32;
    let s = (day_secs % 60) as i32;
    (h, m, s)
}

/// Returns current local `(hour, minute)` without seconds.
pub fn local_hour_min() -> (i32, i32) {
    let (h, m, _) = local_hour_min_sec();
    (h, m)
}

fn seconds_until_quit(now_hms: (i32, i32, i32), target: QuitTarget) -> Option<i32> {
    if target.skip_current_min == Some((now_hms.0, now_hms.1)) {
        return None;
    }
    let now_s = now_hms.0 * 3_600 + now_hms.1 * 60 + now_hms.2;
    let tgt_s = target.hour as i32 * 3_600 + target.minute as i32 * 60;
    let mut diff = tgt_s - now_s;
    if diff < 0 {
        diff += 86_400;
    }
    Some(diff)
}

/// Formats remaining playback duration as `-MM:SS` or `-H:MM:SS`.
fn format_remaining(remaining_secs: f64) -> String {
    let total = remaining_secs.max(0.0).ceil() as u64;
    let h = total / 3_600;
    let m = (total % 3_600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("-{h}:{m:02}:{s:02}")
    } else {
        format!("-{m:02}:{s:02}")
    }
}

/// Renders the `OSD` dropdown menu entry with checkboxes and clock style selector.
pub fn menu_ui(ui: &mut egui::Ui, lang: &LangManager, config: &mut AppConfig) {
    ui.menu_button(format!("⏱ {}", lang.entry("OSD").label), |ui| {
        let mut changed = false;
        changed |= ui
            .checkbox(&mut config.osd_show_clock, lang.entry("Show clock").label)
            .changed();
        changed |= ui
            .checkbox(
                &mut config.osd_show_remaining,
                lang.entry("Show remaining time").label,
            )
            .changed();
        ui.separator();
        ui.label(
            egui::RichText::new(lang.entry("Clock style").label)
                .size(11.0)
                .color(ui.visuals().weak_text_color()),
        );
        if ui
            .radio_value(
                &mut config.osd_clock_analog,
                false,
                lang.entry("Digital").label,
            )
            .changed()
        {
            changed = true;
        }
        if ui
            .radio_value(
                &mut config.osd_clock_analog,
                true,
                lang.entry("Analog").label,
            )
            .changed()
        {
            changed = true;
        }
        if changed {
            config.save();
            ui.ctx().request_repaint();
        }
    });
}

/// Draws bold TV-style outlined text (thick dark halo + drop shadow + faux-bold fill) with no box.
fn paint_tv_text_bold(
    painter: &egui::Painter,
    pos: Pos2,
    text: &str,
    font: FontId,
    color: Color32,
) {
    let scale = (font.size / 36.0).clamp(0.7, 2.5);
    let halo = Color32::from_black_alpha(200);
    let shadow = Color32::from_black_alpha(235);
    let o = 2.2 * scale;

    for (dx, dy) in [
        (-o, 0.0),
        (o, 0.0),
        (0.0, -o),
        (0.0, o),
        (-o * 0.7, -o * 0.7),
        (o * 0.7, -o * 0.7),
        (-o * 0.7, o * 0.7),
        (o * 0.7, o * 0.7),
    ] {
        let g = painter.layout_no_wrap(text.to_string(), font.clone(), halo);
        painter.galley(pos + Vec2::new(dx, dy), g, halo);
    }

    let s_off = 3.2 * scale;
    let gs = painter.layout_no_wrap(text.to_string(), font.clone(), shadow);
    painter.galley(pos + Vec2::new(s_off, s_off), gs, shadow);

    // Faux-bold pass for extra weight from across the room
    let b = 0.85 * scale;
    for (dx, dy) in [(0.0, 0.0), (b, 0.0), (-b * 0.5, 0.0), (0.0, b * 0.5)] {
        let g = painter.layout_no_wrap(text.to_string(), font.clone(), color);
        painter.galley(pos + Vec2::new(dx, dy), g, color);
    }
}

/// Draws a TV-style analog clock (hour & minute hands only, no second hand).
/// When `quit_target` is set, overlays the target time in red (hands + `HH:MM` label).
/// When `alert_red` is true (last 5 minutes before auto-quit), renders the whole clock in red.
fn paint_analog_clock(
    painter: &egui::Painter,
    center: Pos2,
    radius: f32,
    hour: i32,
    minute: i32,
    quit_target: Option<QuitTarget>,
    alert_red: bool,
) {
    let shadow_off = Vec2::new(2.5, 2.5);
    let shadow_col = Color32::from_black_alpha(200);
    let rim_w = (radius * 0.11).clamp(3.0, 6.5);

    let tick_col = if alert_red { TV_RED } else { TV_GREEN };
    let cardinal_col = if alert_red { TV_RED_BRIGHT } else { TV_YELLOW };
    let hour_col = if alert_red { TV_RED } else { TV_GREEN };
    let min_col = if alert_red { TV_RED_BRIGHT } else { TV_GREEN_BRIGHT };
    let hub_col = if alert_red { TV_RED_BRIGHT } else { TV_YELLOW };

    // 12 floating hour tick marks (no outer circle; emphasize 12, 3, 6, 9)
    for i in 0..12 {
        let angle = (i as f32 / 12.0) * TAU - TAU * 0.25;
        let dir = Vec2::new(angle.cos(), angle.sin());
        let cardinal = i % 3 == 0;
        let outer = radius - rim_w * 0.9;
        let inner = if cardinal {
            radius * 0.68
        } else {
            radius * 0.80
        };
        let tick_w = if cardinal {
            (radius * 0.09).clamp(2.5, 5.5)
        } else {
            (radius * 0.05).clamp(1.5, 3.0)
        };
        let p0 = center + dir * inner;
        let p1 = center + dir * outer;
        painter.line_segment(
            [p0 + Vec2::new(1.5, 1.5), p1 + Vec2::new(1.5, 1.5)],
            Stroke::new(tick_w + 1.5, shadow_col),
        );
        painter.line_segment(
            [p0, p1],
            Stroke::new(tick_w, if cardinal { cardinal_col } else { tick_col }),
        );
    }

    // Scheduled auto-quit time in red (drawn behind current-time hands)
    if let Some(qt) = quit_target {
        if !alert_red {
            let qh_frac = ((qt.hour % 12) as f32 + qt.minute as f32 / 60.0) / 12.0;
            let qh_angle = qh_frac * TAU - TAU * 0.25;
            let qh_dir = Vec2::new(qh_angle.cos(), qh_angle.sin());
            let qh_end = center + qh_dir * (radius * 0.56);
            let qh_w = (radius * 0.09).clamp(2.5, 5.2);
            painter.line_segment(
                [center + shadow_off, qh_end + shadow_off],
                Stroke::new(qh_w + 1.8, shadow_col),
            );
            painter.line_segment([center, qh_end], Stroke::new(qh_w, TV_RED));

            let qm_frac = qt.minute as f32 / 60.0;
            let qm_angle = qm_frac * TAU - TAU * 0.25;
            let qm_dir = Vec2::new(qm_angle.cos(), qm_angle.sin());
            let qm_end = center + qm_dir * (radius * 0.84);
            let qm_w = (radius * 0.065).clamp(2.0, 4.0);
            painter.line_segment(
                [center + shadow_off, qm_end + shadow_off],
                Stroke::new(qm_w + 1.6, shadow_col),
            );
            painter.line_segment([center, qm_end], Stroke::new(qm_w, TV_RED_BRIGHT));

            let tip_r = (radius * 0.075).clamp(2.5, 4.6);
            painter.circle_filled(qm_end + Vec2::new(1.5, 1.5), tip_r + 1.0, shadow_col);
            painter.circle_filled(qm_end, tip_r, TV_RED);
        }

        let qt_text = format!("{:02}:{:02}", qt.hour, qt.minute);
        let qt_font = FontId::monospace((radius * 0.42).clamp(15.0, 26.0));
        let measured = painter.layout_no_wrap(qt_text.clone(), qt_font.clone(), TV_RED);
        let qt_pos = Pos2::new(center.x - measured.size().x * 0.5, center.y + radius + 4.0);
        paint_tv_text_bold(painter, qt_pos, &qt_text, qt_font, TV_RED);
    }

    // Hour hand (smoothly tracks minutes)
    let h_frac = ((hour % 12) as f32 + minute as f32 / 60.0) / 12.0;
    let h_angle = h_frac * TAU - TAU * 0.25;
    let h_dir = Vec2::new(h_angle.cos(), h_angle.sin());
    let h_end = center + h_dir * (radius * 0.52);
    let h_w = (radius * 0.13).clamp(3.5, 8.0);
    painter.line_segment(
        [center + shadow_off, h_end + shadow_off],
        Stroke::new(h_w + 2.0, shadow_col),
    );
    painter.line_segment([center, h_end], Stroke::new(h_w, hour_col));

    // Minute hand
    let m_frac = minute as f32 / 60.0;
    let m_angle = m_frac * TAU - TAU * 0.25;
    let m_dir = Vec2::new(m_angle.cos(), m_angle.sin());
    let m_end = center + m_dir * (radius * 0.78);
    let m_w = (radius * 0.09).clamp(2.5, 5.5);
    painter.line_segment(
        [center + shadow_off, m_end + shadow_off],
        Stroke::new(m_w + 2.0, shadow_col),
    );
    painter.line_segment([center, m_end], Stroke::new(m_w, min_col));

    // Center hub dot
    let hub_r = (radius * 0.10).clamp(3.0, 6.0);
    painter.circle_filled(center + Vec2::new(1.5, 1.5), hub_r + 1.0, shadow_col);
    painter.circle_filled(center, hub_r, hub_col);
}

/// Paints TV-style OSD: remaining time at top-left, clock (digital `HH:MM` or analog) at top-right.
/// When any auto-quit trigger (`quit_target` or `extra_quit_secs` from file/playlist end) is within
/// 5 minutes, the analog clock turns red and the digital clock switches to a red `MM:SS` countdown.
pub fn paint(
    ctx: &egui::Context,
    rect: Rect,
    mpv: &Mpv,
    config: &AppConfig,
    is_playing: bool,
    top_offset: f32,
    quit_target: Option<QuitTarget>,
    extra_quit_secs: Option<i32>,
) {
    if !config.osd_show_clock && !config.osd_show_remaining {
        return;
    }
    if rect.width() < 80.0 || rect.height() < 40.0 {
        return;
    }

    let painter = ctx.layer_painter(egui::LayerId::new(
        Order::Background,
        egui::Id::unique("spark_osd_overlay"),
    ));

    let clock_size = if rect.width() >= 1100.0 {
        72.0
    } else if rect.width() >= 640.0 {
        56.0
    } else {
        38.0
    };
    let rem_size = if rect.width() >= 1100.0 {
        56.0
    } else if rect.width() >= 640.0 {
        44.0
    } else {
        30.0
    };
    let margin = if rect.width() >= 900.0 { 26.0 } else { 14.0 };
    let top_y = rect.top() + top_offset.max(8.0);

    // Remaining time: top-left corner (TV yellow, bold)
    if config.osd_show_remaining && is_playing {
        let dur = mpv.get_property::<f64>("duration").unwrap_or(0.0);
        if dur > 0.0 {
            let pos = mpv.get_property::<f64>("time-pos").unwrap_or(0.0);
            let rem_text = format_remaining(dur - pos);
            let font = FontId::monospace(rem_size);
            let left_pos = Pos2::new(rect.left() + margin, top_y);
            paint_tv_text_bold(&painter, left_pos, &rem_text, font, TV_YELLOW);
        }
    }

    // Clock: top-right corner (no seconds normally; turns red / MM:SS countdown <= 5 min before quit)
    if config.osd_show_clock {
        let (hour, minute, sec) = local_hour_min_sec();
        let time_secs_left =
            quit_target.and_then(|qt| seconds_until_quit((hour, minute, sec), qt));
        let secs_left = match (time_secs_left, extra_quit_secs) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let alert_red = secs_left.is_some_and(|s| s <= 300);
        let in_countdown = !config.osd_clock_analog && alert_red;

        let repaint_delay = if in_countdown {
            Duration::from_millis(250)
        } else if quit_target.is_some() || extra_quit_secs.is_some() {
            Duration::from_secs(1)
        } else {
            Duration::from_secs(2)
        };
        ctx.request_repaint_after(repaint_delay);

        if config.osd_clock_analog {
            let radius = if rect.width() >= 1100.0 {
                56.0
            } else if rect.width() >= 640.0 {
                44.0
            } else {
                30.0
            };
            let center = Pos2::new(rect.right() - margin - radius, top_y + radius);
            paint_analog_clock(&painter, center, radius, hour, minute, quit_target, alert_red);
        } else if let Some(s) = secs_left
            && s <= 300
        {
            let countdown_text = format!("{:02}:{:02}", s / 60, s % 60);
            let font = FontId::monospace(clock_size);
            let measured = painter.layout_no_wrap(countdown_text.clone(), font.clone(), TV_RED);
            let pos = Pos2::new(rect.right() - margin - measured.size().x, top_y);
            paint_tv_text_bold(&painter, pos, &countdown_text, font, TV_RED);
        } else {
            let clock_text = format!("{hour:02}:{minute:02}");
            let font = FontId::monospace(clock_size);
            let measured = painter.layout_no_wrap(clock_text.clone(), font.clone(), TV_GREEN);
            let pos = Pos2::new(rect.right() - margin - measured.size().x, top_y);
            paint_tv_text_bold(&painter, pos, &clock_text, font, TV_GREEN);
        }
    }
}
