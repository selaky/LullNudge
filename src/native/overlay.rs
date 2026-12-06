use super::{App, BLUR, CANCEL_DRAG, CLOSE, gdi::Surface, geometry::monitor_rects, now, win};
use crate::{
    anim::{
        BedtimeVisual, MILESTONE_BEDTIME_LAST_CALL, MILESTONE_BEDTIME_OVERDUE,
        MILESTONE_BEDTIME_WINDDOWN, Palette, ease_out_cubic,
    },
    audio::EffectiveMode,
    bedtime::{
        BedtimePhase, FIRST_SNOOZE_SECS, HOLD_CONFIRM_SECS, LAST_CALL_SECS, LocalClock,
        format_overdue_duration, snooze_duration_secs, veil_intensity,
    },
};
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::GdiPlus::*,
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const SOUND_REST_DONE: usize = 5;
const SOUND_BEDTIME_WINDDOWN: usize = 6;
const SOUND_BEDTIME_LAST_CALL: usize = 7;
const SOUND_BEDTIME_CURTAIN: usize = 8;

#[derive(Clone, Copy)]
pub(super) struct OverlayFadeOut {
    alpha: f32,
}

impl App {
    pub(super) fn layout_overlay(&mut self) {
        unsafe {
            self.desktop = RECT {
                left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                right: GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                bottom: GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            };
            if self.veil_surface.is_some() {
                self.rebuild_veil_surface();
                if self.veil_shown {
                    let a = self.veil_presented_alpha.max(1);
                    if let Some(surface) = self.veil_surface.as_ref() {
                        surface.present_alpha(self.veil, self.desktop.left, self.desktop.top, a);
                    }
                }
            }
            if self.rest.is_some() || self.bedtime_curtain {
                self.prepare_overlay();
            }
        }
    }

    fn rebuild_veil_surface(&mut self) {
        let width = (self.desktop.right - self.desktop.left).max(1);
        let height = (self.desktop.bottom - self.desktop.top).max(1);
        let surface = Surface::new(width, height, 1.0);
        // Base deep twilight-indigo wash (modulated via SourceConstantAlpha by veil_intensity)
        surface.clear(0x76080716);

        // Per-monitor soft edge vignette so every screen gently dims inward like theater lights
        let monitors = monitor_rects(self.desktop);
        for rect in monitors {
            let mx = (rect.left - self.desktop.left) as f32;
            let my = (rect.top - self.desktop.top) as f32;
            let mw = (rect.right - rect.left).max(1) as f32;
            let mh = (rect.bottom - rect.top).max(1) as f32;
            let edge_x = (mw * 0.20).clamp(90.0, 320.0);
            let edge_y = (mh * 0.22).clamp(80.0, 260.0);
            let edge_color = 0x52050410u32;
            let edge_mid = 0x1a050410u32;
            let edge_zero = 0x00050410u32;

            surface.fill_linear_gradient_rect(
                mx,
                my,
                edge_x,
                mh,
                PointF { X: mx, Y: my },
                PointF {
                    X: mx + edge_x,
                    Y: my,
                },
                &[edge_color, edge_mid, edge_zero],
                &[0.0, 0.45, 1.0],
            );
            surface.fill_linear_gradient_rect(
                mx + mw - edge_x,
                my,
                edge_x,
                mh,
                PointF { X: mx + mw, Y: my },
                PointF {
                    X: mx + mw - edge_x,
                    Y: my,
                },
                &[edge_color, edge_mid, edge_zero],
                &[0.0, 0.45, 1.0],
            );
            surface.fill_linear_gradient_rect(
                mx,
                my,
                mw,
                edge_y,
                PointF { X: mx, Y: my },
                PointF {
                    X: mx,
                    Y: my + edge_y,
                },
                &[edge_color, edge_mid, edge_zero],
                &[0.0, 0.45, 1.0],
            );
            surface.fill_linear_gradient_rect(
                mx,
                my + mh - edge_y,
                mw,
                edge_y,
                PointF { X: mx, Y: my + mh },
                PointF {
                    X: mx,
                    Y: my + mh - edge_y,
                },
                &[edge_color, edge_mid, edge_zero],
                &[0.0, 0.45, 1.0],
            );
        }

        unsafe {
            win(SetWindowPos(
                self.veil,
                self.aura,
                self.desktop.left,
                self.desktop.top,
                surface.width,
                surface.height,
                SWP_NOACTIVATE,
            ));
        }
        self.veil_surface = Some(surface);
        self.veil_presented_alpha = 0;
    }

    fn set_veil_visible(&mut self, show: bool) {
        if self.veil_shown != show {
            self.veil_shown = show;
            unsafe {
                ShowWindow(self.veil, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
                if show {
                    // Keep capsule -> aura -> veil strictly ordered topmost so capsule shines cleanly above the veil
                    SetWindowPos(
                        self.monitor,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    SetWindowPos(
                        self.aura,
                        self.monitor,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    SetWindowPos(
                        self.veil,
                        self.aura,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                }
            }
        }
    }

    pub(super) fn tick_overlay(&mut self, tick_now: u64, dt: f32) -> bool {
        // Handle smooth fade-out of the overlay after finishing rest or snoozing bedtime
        if let Some(mut fade) = self.overlay_fade_out {
            fade.alpha -= dt / 0.19;
            if fade.alpha <= 0.0 {
                self.overlay_fade_out = None;
                if !self.overlay_active() {
                    unsafe {
                        ShowWindow(self.overlay, SW_HIDE);
                    }
                    self.shade = None;
                }
            } else {
                self.overlay_fade_out = Some(fade);
                if let Some(surface) = self.shade.as_ref() {
                    let a = (fade.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                    surface.present_alpha(self.overlay, self.desktop.left, self.desktop.top, a);
                }
            }
        }

        self.update_veil(dt);

        if self.bedtime_curtain {
            if self.overlay_alpha < 1.0 {
                self.overlay_alpha = (self.overlay_alpha + dt / 0.36).min(1.0);
            }
            if self.snooze_hold_mouse || self.snooze_hold_key {
                self.snooze_hold_progress =
                    (self.snooze_hold_progress + dt / HOLD_CONFIRM_SECS).min(1.0);
                if self.snooze_hold_progress >= 1.0 {
                    self.commit_bedtime_snooze();
                    return true;
                }
            } else if self.snooze_hold_progress > 0.0 {
                self.snooze_hold_progress = (self.snooze_hold_progress - dt / 0.22).max(0.0);
            }
            self.draw_bedtime_curtain();
            self.update_timer_cadence();
        } else if let Some((rest, start)) = self.rest.as_ref() {
            if self.overlay_alpha < 1.0 {
                self.overlay_alpha = (self.overlay_alpha + dt / 0.24).min(1.0);
            }
            if tick_now.saturating_sub(*start) >= rest.duration * 10_000_000 {
                self.finish_rest(true);
            } else {
                self.draw_overlay();
                self.update_timer_cadence();
            }
        } else {
            return false;
        }
        true
    }

    fn veil_target(&self) -> f32 {
        match self.bedtime.phase {
            BedtimePhase::PastBedtime { overdue_secs } if !self.overlay_active() => {
                veil_intensity(overdue_secs)
            }
            _ => 0.0,
        }
    }

    pub(super) fn veil_animating(&self) -> bool {
        (self.veil_alpha - self.veil_target()).abs() > 0.005
    }

    pub(super) fn update_veil(&mut self, dt: f32) {
        let target = self.veil_target();

        let speed = if target > self.veil_alpha {
            1.0 / 0.85
        } else {
            1.0 / 0.45
        };
        if (self.veil_alpha - target).abs() <= speed * dt {
            self.veil_alpha = target;
        } else if self.veil_alpha < target {
            self.veil_alpha += speed * dt;
        } else {
            self.veil_alpha -= speed * dt;
        }

        if self.veil_alpha <= 0.004 {
            self.veil_alpha = 0.0;
            self.veil_presented_alpha = 0;
            self.set_veil_visible(false);
            if !self.bedtime.phase.is_past() {
                self.veil_surface = None;
            }
            return;
        }

        if self.veil_surface.is_none() {
            self.rebuild_veil_surface();
        }
        self.set_veil_visible(true);
        let alpha_byte = (self.veil_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        if alpha_byte != self.veil_presented_alpha {
            self.veil_presented_alpha = alpha_byte;
            if let Some(surface) = self.veil_surface.as_ref() {
                surface.present_alpha(self.veil, self.desktop.left, self.desktop.top, alpha_byte);
            }
        }
    }

    pub(super) fn snooze_remaining_secs(&self, tick_now: u64) -> u64 {
        self.bedtime_snooze_until
            .map(|until| until.saturating_sub(tick_now) / 10_000_000)
            .unwrap_or(0)
    }

    pub(super) fn bedtime_visual(&self, tick_now: u64) -> BedtimeVisual {
        match self.bedtime.phase {
            BedtimePhase::Off | BedtimePhase::Daytime => BedtimeVisual::None,
            BedtimePhase::WindDown { .. } => BedtimeVisual::WindDown,
            BedtimePhase::LastCall { remaining_secs } => BedtimeVisual::LastCall {
                ratio: (remaining_secs as f32 / LAST_CALL_SECS as f32).clamp(0.0, 1.0),
            },
            BedtimePhase::PastBedtime { overdue_secs } => {
                let dur = self.bedtime_snooze_duration.max(1) as f32;
                let rem = self
                    .bedtime_snooze_until
                    .map(|until| until.saturating_sub(tick_now) as f32 / 10_000_000.0)
                    .unwrap_or(0.0);
                BedtimeVisual::PastBedtime {
                    snooze_ratio: (rem / dur).clamp(0.0, 1.0),
                    intensity: veil_intensity(overdue_secs),
                }
            }
        }
    }

    pub(super) fn overlay_active(&self) -> bool {
        self.rest.is_some() || self.bedtime_curtain
    }

    fn prepare_overlay(&mut self) {
        let width = self.desktop.right - self.desktop.left;
        let height = self.desktop.bottom - self.desktop.top;
        self.shade = Some(Surface::new(width, height, self.scale));
        unsafe {
            win(SetWindowPos(
                self.overlay,
                HWND_TOPMOST,
                self.desktop.left,
                self.desktop.top,
                width,
                height,
                SWP_NOACTIVATE,
            ));
        }
        if self.bedtime_curtain {
            self.draw_bedtime_curtain();
        } else if self.rest.is_some() {
            self.draw_overlay();
        }
    }

    pub(super) fn begin_rest(&mut self) {
        self.hide_menu();
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        self.set_aura_visible(false);
        self.overlay_fade_out = None;
        self.overlay_alpha = 0.04;
        self.rest = Some((self.session.rest(self.worked()), now()));
        self.close_hover = false;
        self.prepare_overlay();
        unsafe {
            ShowWindow(self.overlay, SW_SHOW);
            SetForegroundWindow(self.overlay);
            SetFocus(self.overlay);
        }
        self.update_timer_cadence();
    }

    fn finish_rest(&mut self, natural: bool) {
        let (rest, _) = self.rest.take().unwrap();
        self.session.finish(&rest);
        // Keep current rendered overlay surface briefly for a silky fade-out
        self.overlay_fade_out = Some(OverlayFadeOut {
            alpha: self.overlay_alpha.max(0.05),
        });
        self.reset();
        if natural {
            self.refresh_audio_state(true);
            if self.effective_mode() == EffectiveMode::Sound {
                self.sound.send(SOUND_REST_DONE).unwrap();
            }
        }
        self.update_timer_cadence();
    }

    pub(super) fn begin_bedtime_curtain(&mut self, play_sound: bool) {
        if self.bedtime_curtain || self.rest.is_some() {
            return;
        }
        self.hide_menu();
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        self.set_aura_visible(false);
        self.set_veil_visible(false);
        self.veil_alpha = 0.0;
        self.veil_presented_alpha = 0;
        self.overlay_fade_out = None;
        self.overlay_alpha = 0.04;
        self.bedtime_curtain = true;
        self.bedtime_startup_grace_until = None;
        self.curtain_open_ticks = now();
        self.snooze_hold_mouse = false;
        self.snooze_hold_key = false;
        self.snooze_hold_progress = 0.0;
        self.snooze_hover = false;
        self.prepare_overlay();
        unsafe {
            ShowWindow(self.overlay, SW_SHOW);
            SetForegroundWindow(self.overlay);
            SetFocus(self.overlay);
        }
        if play_sound {
            self.refresh_audio_state(true);
            if self.effective_mode() == EffectiveMode::Sound {
                self.sound.send(SOUND_BEDTIME_CURTAIN).unwrap();
            }
        }
        self.update_timer_cadence();
    }

    fn close_bedtime_curtain(&mut self) {
        if !self.bedtime_curtain {
            return;
        }
        self.bedtime_curtain = false;
        self.snooze_hold_mouse = false;
        self.snooze_hold_key = false;
        self.snooze_hold_progress = 0.0;
        self.snooze_hover = false;
        unsafe {
            if GetCapture() == self.overlay {
                ReleaseCapture();
            }
        }
        self.overlay_fade_out = Some(OverlayFadeOut {
            alpha: self.overlay_alpha.max(0.05),
        });
        self.update_timer_cadence();
    }

    fn commit_bedtime_snooze(&mut self) {
        let secs = snooze_duration_secs(self.bedtime_snooze_count);
        self.bedtime_snooze_duration = secs;
        self.bedtime_snooze_until = Some(now() + secs * 10_000_000);
        self.bedtime_snooze_count = self.bedtime_snooze_count.saturating_add(1);
        self.close_bedtime_curtain();
        self.anim
            .trigger_milestone(MILESTONE_BEDTIME_OVERDUE, self.effective_mode());
        self.render_work_frame(0.0);
        self.update_timer_cadence();
    }

    fn snooze_button_rect(width: f32, height: f32) -> (f32, f32, f32, f32) {
        let cx = width * 0.5;
        let cy = height * 0.48;
        let btn_w = 188.0;
        let btn_h = 44.0;
        (cx - btn_w * 0.5, cy + 162.0, btn_w, btn_h)
    }

    fn draw_bedtime_curtain(&self) {
        let Some(surface) = self.shade.as_ref() else {
            return;
        };
        let width = surface.width as f32 / surface.scale;
        let height = surface.height as f32 / surface.scale;
        let cx = width * 0.5;
        let cy = height * 0.48;

        // Deep serene starlight backdrop + gentle moonlit glow
        surface.clear(0xf2080714);
        let overdue_secs = match self.bedtime.phase {
            BedtimePhase::PastBedtime { overdue_secs } => overdue_secs,
            _ => 0,
        };
        let accent = if overdue_secs >= 15 * 60 {
            Palette::MIDNIGHT
        } else {
            Palette::TWILIGHT
        };
        surface.radial_glow(cx, cy - 28.0, 380.0, 290.0, accent.glow, 0.16);

        // Self-evident vector crescent moon above the clock
        surface.draw_crescent_moon(cx, cy - 134.0, 22.0);

        let line = |y, h| RectF {
            X: 11.0,
            Y: y,
            Width: width - 22.0,
            Height: h,
        };

        // Giant crisp local wall-clock time
        surface.text(
            &self.bedtime.clock.format_hm(),
            "Segoe UI",
            108.0,
            true,
            line(cy - 86.0, 132.0),
            0xfff6f4ff,
            true,
        );

        // Single honest status line
        let subtitle = if overdue_secs < 60 {
            "就寝时间".to_owned()
        } else {
            format!("已晚睡 {}", format_overdue_duration(overdue_secs))
        };
        surface.text(
            &subtitle,
            "Microsoft YaHei UI",
            18.0,
            false,
            line(cy + 56.0, 28.0),
            accent.accent_text.argb(0.95),
            true,
        );

        // Quiet today's score summary (only if earned today)
        if self.session.score > 0 {
            surface.text(
                &format!("今日积分 {}", self.session.score),
                "Microsoft YaHei UI",
                14.0,
                false,
                line(cy + 94.0, 22.0),
                0xff8e8ba6,
                true,
            );
        }

        // Hold-to-snooze pill button (frictioned 1.5s hold breaks autopilot dismissal)
        let (bx, by, bw, bh) = Self::snooze_button_rect(width, height);
        let radius = bh * 0.5;
        let hold_p = self.snooze_hold_progress.clamp(0.0, 1.0);
        let pill_bg = if self.snooze_hover || hold_p > 0.01 {
            0x28ffffff
        } else {
            0x16ffffff
        };
        surface.fill_rounded_rect(bx, by, bw, bh, radius, pill_bg);

        if hold_p > 0.004 {
            {
                let clip = surface.rounded_path(bx, by, bw, bh, radius);
                surface.clip_path(&clip);
                surface.fill_linear_gradient_rect(
                    bx,
                    by,
                    bw * hold_p,
                    bh,
                    PointF { X: bx, Y: by },
                    PointF { X: bx + bw, Y: by },
                    &[
                        Palette::TWILIGHT.mid.argb(0.86),
                        Palette::MIDNIGHT.mid.argb(0.92),
                    ],
                    &[0.0, 1.0],
                );
                surface.reset_clip();
            }
        }

        let rim_alpha = if hold_p > 0.01 {
            0.85
        } else if self.snooze_hover {
            0.55
        } else {
            0.28
        };
        surface.stroke_rounded_rect(
            bx + 0.5,
            by + 0.5,
            bw - 1.0,
            bh - 1.0,
            radius,
            accent.top.argb(rim_alpha),
            1.1,
        );

        let next_mins = snooze_duration_secs(self.bedtime_snooze_count) / 60;
        let btn_label = format!("按住延后 {next_mins} 分钟");
        surface.text(
            &btn_label,
            "Microsoft YaHei UI",
            14.0,
            hold_p > 0.01,
            RectF {
                X: bx,
                Y: by,
                Width: bw,
                Height: bh,
            },
            if self.snooze_hover || hold_p > 0.01 {
                0xfff8f6ff
            } else {
                0xffd6d2e8
            },
            true,
        );

        let alpha = (ease_out_cubic(self.overlay_alpha) * 255.0)
            .round()
            .clamp(1.0, 255.0) as u8;
        surface.present_alpha(self.overlay, self.desktop.left, self.desktop.top, alpha);
    }

    fn draw_overlay(&self) {
        let (rest, start) = self.rest.as_ref().unwrap();
        let surface = self.shade.as_ref().unwrap();
        let elapsed_f = now().saturating_sub(*start) as f32 / 10_000_000.0;
        let remaining = rest.duration.saturating_sub(elapsed_f as u64);
        let progress = (1.0 - elapsed_f / rest.duration.max(1) as f32).clamp(0.0, 1.0);
        let width = surface.width as f32 / surface.scale;
        let height = surface.height as f32 / surface.scale;
        let cx = width * 0.5;
        let cy = height * 0.48;

        // Deep serene backdrop + subtle ambient spotlight
        surface.clear(0xea0a0c12);
        let accent = if rest.is_double_bonus {
            Palette::GOLD
        } else {
            Palette::BLUE
        };
        surface.radial_glow(cx, cy, 340.0, 260.0, accent.glow, 0.14);

        // Delicate circular progress ring framing the countdown
        let ring_r = 168.0;
        surface.stroke_ellipse(cx, cy - 12.0, ring_r, ring_r, 0x16ffffff, 2.5);
        if progress > 0.002 {
            surface.draw_arc(
                cx - ring_r,
                cy - 12.0 - ring_r,
                ring_r * 2.0,
                ring_r * 2.0,
                -90.0,
                360.0 * progress,
                accent.top.argb(0.72),
                3.0,
            );
        }

        let line = |y, h| RectF {
            X: 11.0,
            Y: y,
            Width: width - 22.0,
            Height: h,
        };
        surface.text(
            &format!("{:02}:{:02}", remaining / 60, remaining % 60),
            "Segoe UI",
            108.0,
            true,
            line(cy - 88.0, 136.0),
            0xfff8fafc,
            true,
        );
        surface.text(
            &rest.title,
            "Microsoft YaHei UI",
            18.0,
            false,
            line(cy + 48.0, 26.0),
            0xffd4dae4,
            true,
        );
        surface.text(
            &format!("+{}", rest.points),
            "Segoe UI",
            32.0,
            true,
            line(cy + 188.0, 40.0),
            0xffffd700,
            true,
        );
        surface.text(
            &format!("当前已有积分: {}", self.session.score),
            "Microsoft YaHei UI",
            15.0,
            false,
            line(cy + 236.0, 22.0),
            0xff9aa3b2,
            true,
        );

        let x = width - 62.0;
        surface.ellipse(
            x,
            22.0,
            40.0,
            40.0,
            if self.close_hover {
                0xb4c83232
            } else {
                0x18ffffff
            },
        );
        surface.stroke_ellipse(
            x + 20.0,
            42.0,
            20.0,
            20.0,
            if self.close_hover {
                0x60ffffff
            } else {
                0x24ffffff
            },
            1.0,
        );
        surface.text(
            "×",
            "Microsoft YaHei UI",
            22.0,
            false,
            RectF {
                X: x,
                Y: 21.0,
                Width: 40.0,
                Height: 40.0,
            },
            if self.close_hover {
                0xffffffff
            } else {
                0x80ffffff
            },
            true,
        );
        let alpha = (ease_out_cubic(self.overlay_alpha) * 255.0)
            .round()
            .clamp(1.0, 255.0) as u8;
        surface.present_alpha(self.overlay, self.desktop.left, self.desktop.top, alpha);
    }

    pub(super) fn bedtime_stage_code(phase: BedtimePhase) -> u8 {
        match phase {
            BedtimePhase::Off | BedtimePhase::Daytime => 0,
            BedtimePhase::WindDown { .. } => 1,
            BedtimePhase::LastCall { .. } => 2,
            BedtimePhase::PastBedtime { .. } => 3,
        }
    }

    pub(super) fn update_bedtime(&mut self, tick_now: u64, allow_auto_trigger: bool) {
        let snap = self.bedtime_config.evaluate(LocalClock::now());
        self.bedtime = snap;

        // Reset nightly state when the local night cycle rolls over.
        if self.bedtime_night_id != Some(snap.night_id) {
            self.bedtime_night_id = Some(snap.night_id);
            self.bedtime_snooze_until = None;
            self.bedtime_snooze_count = 0;
            self.bedtime_snooze_duration = FIRST_SNOOZE_SECS;
            self.bedtime_prev_stage = 0;
            if self.bedtime_curtain && !snap.phase.is_past() {
                self.close_bedtime_curtain();
            }
        }

        let stage = Self::bedtime_stage_code(snap.phase);

        if stage < 3 {
            // Moving bedtime later can change the phase without ending a snooze.
            if snap.phase == BedtimePhase::Off {
                self.bedtime_snooze_until = None;
            }
            self.bedtime_startup_grace_until = None;
            if self.bedtime_curtain {
                self.close_bedtime_curtain();
            }
        }

        if allow_auto_trigger && !self.overlay_active() && self.popup.is_none() {
            if stage == 1 && self.bedtime_prev_stage < 1 {
                self.refresh_audio_state(true);
                let mode = self.effective_mode();
                if mode == EffectiveMode::Sound {
                    self.sound.send(SOUND_BEDTIME_WINDDOWN).unwrap();
                }
                self.anim
                    .trigger_milestone(MILESTONE_BEDTIME_WINDDOWN, mode);
            } else if stage == 2 && self.bedtime_prev_stage < 2 {
                self.refresh_audio_state(true);
                let mode = self.effective_mode();
                if mode == EffectiveMode::Sound {
                    self.sound.send(SOUND_BEDTIME_LAST_CALL).unwrap();
                }
                self.anim
                    .trigger_milestone(MILESTONE_BEDTIME_LAST_CALL, mode);
            } else if stage == 3 {
                let grace_done = self
                    .bedtime_startup_grace_until
                    .is_none_or(|until| tick_now >= until);
                let snooze_done = self
                    .bedtime_snooze_until
                    .is_none_or(|until| tick_now >= until);
                if grace_done && snooze_done {
                    self.begin_bedtime_curtain(true);
                }
            }
        }

        self.bedtime_prev_stage = stage;
    }

    pub(super) fn overlay_event(&mut self, message: &MSG, x: f32, y: f32) {
        let window = message.hwnd;
        match message.message {
            CLOSE if self.bedtime_curtain => self.commit_bedtime_snooze(),
            CLOSE if self.rest.is_some() => self.finish_rest(false),
            WM_LBUTTONDOWN if self.bedtime_curtain => {
                if let Some(surface) = self.shade.as_ref() {
                    let width = surface.width as f32 / self.scale;
                    let height = surface.height as f32 / self.scale;
                    let (bx, by, bw, bh) = Self::snooze_button_rect(width, height);
                    if (bx..bx + bw).contains(&x) && (by..by + bh).contains(&y) {
                        self.snooze_hold_mouse = true;
                        self.snooze_hover = true;
                        unsafe {
                            SetCapture(self.overlay);
                        }
                        self.update_timer_cadence();
                        self.draw_bedtime_curtain();
                    }
                }
            }
            WM_LBUTTONUP if self.bedtime_curtain => {
                if self.snooze_hold_mouse {
                    self.snooze_hold_mouse = false;
                    unsafe {
                        if GetCapture() == self.overlay {
                            ReleaseCapture();
                        }
                    }
                    self.update_timer_cadence();
                    self.draw_bedtime_curtain();
                }
            }
            CANCEL_DRAG if self.bedtime_curtain => {
                self.snooze_hold_mouse = false;
                self.update_timer_cadence();
            }
            BLUR if self.bedtime_curtain => {
                self.snooze_hold_mouse = false;
                self.snooze_hold_key = false;
                self.update_timer_cadence();
            }
            WM_LBUTTONUP if self.rest.is_some() => {
                let width = self.shade.as_ref().unwrap().width as f32 / self.scale;
                if (width - 62.0..width - 22.0).contains(&x) && (22.0..62.0).contains(&y) {
                    self.finish_rest(false);
                }
            }
            WM_MOUSEMOVE if self.bedtime_curtain => {
                if let Some(surface) = self.shade.as_ref() {
                    let width = surface.width as f32 / self.scale;
                    let height = surface.height as f32 / self.scale;
                    let (bx, by, bw, bh) = Self::snooze_button_rect(width, height);
                    let hover = (bx..bx + bw).contains(&x) && (by..by + bh).contains(&y);
                    if self.snooze_hold_mouse && !hover {
                        self.snooze_hold_mouse = false;
                        unsafe {
                            if GetCapture() == self.overlay {
                                ReleaseCapture();
                            }
                        }
                        self.update_timer_cadence();
                    }
                    unsafe {
                        SetCursor(LoadCursorW(
                            null_mut(),
                            if hover { IDC_HAND } else { IDC_ARROW },
                        ));
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: window,
                            dwHoverTime: 0,
                        });
                    }
                    if self.snooze_hover != hover {
                        self.snooze_hover = hover;
                        self.draw_bedtime_curtain();
                    }
                }
            }
            WM_MOUSELEAVE if self.bedtime_curtain => {
                if !self.snooze_hold_mouse && self.snooze_hover {
                    self.snooze_hover = false;
                    self.draw_bedtime_curtain();
                }
            }
            WM_MOUSEMOVE if self.rest.is_some() => {
                let width = self.shade.as_ref().unwrap().width as f32 / self.scale;
                let hover = (width - 62.0..width - 22.0).contains(&x) && (22.0..62.0).contains(&y);
                unsafe {
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if hover { IDC_HAND } else { IDC_ARROW },
                    ));
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    });
                }
                if self.close_hover != hover {
                    self.close_hover = hover;
                    self.draw_overlay();
                }
            }
            WM_MOUSELEAVE if self.rest.is_some() => {
                self.close_hover = false;
                self.draw_overlay();
            }
            WM_KEYDOWN if self.bedtime_curtain && message.wParam as u16 == VK_SPACE => {
                let is_repeat = (message.lParam & (1 << 30)) != 0;
                let ready = now().saturating_sub(self.curtain_open_ticks) >= 3_000_000;
                if ready && (!is_repeat || self.snooze_hold_key) {
                    if !self.snooze_hold_key {
                        self.snooze_hold_key = true;
                        self.update_timer_cadence();
                    }
                }
            }
            WM_KEYUP if self.bedtime_curtain && message.wParam as u16 == VK_SPACE => {
                if self.snooze_hold_key {
                    self.snooze_hold_key = false;
                    self.update_timer_cadence();
                }
            }
            WM_KEYDOWN if self.rest.is_some() && message.wParam as u16 == VK_SPACE => {
                self.finish_rest(false);
            }
            _ => (),
        }
    }
}
