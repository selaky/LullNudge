use super::{
    App, BLUR, CANCEL_DRAG, CLOSE,
    gdi::Surface,
    geometry::{OverlayViewport, monitor_rects},
    menu::menu_blocks_bedtime,
    now, show_shutdown_error, win,
};
use crate::{
    anim::{
        BedtimeVisual, MILESTONE_BEDTIME_LAST_CALL, MILESTONE_BEDTIME_OVERDUE,
        MILESTONE_BEDTIME_WINDDOWN, Palette, ease_out_cubic,
    },
    audio::SoundCue,
    bedtime::{
        BedtimePhase, BedtimeSnapshot, HOLD_CONFIRM_SECS, LAST_CALL_SECS, LocalClock,
        format_overdue_duration, veil_intensity,
    },
    power,
};
use std::{mem::size_of, ptr::null_mut, result::Result::Ok};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::GdiPlus::*,
    System::SystemInformation::GetTickCount,
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

fn event_tick(msg_time_ms: u32, now_ticks: u64) -> u64 {
    if msg_time_ms == 0 {
        return now_ticks;
    }
    let lag_ms = unsafe { GetTickCount().wrapping_sub(msg_time_ms) };
    if lag_ms <= i32::MAX as u32 {
        now_ticks.saturating_sub(u64::from(lag_ms) * 10_000)
    } else {
        now_ticks
    }
}

const HOLD_CONFIRM_TICKS: u64 = (HOLD_CONFIRM_SECS * 10_000_000.0) as u64;
const HOLD_PROGRESS_STEPS: f32 = 1000.0;
const CURTAIN_INTERACT_GUARD_TICKS: u64 = 3_000_000;
const SHUTDOWN_COUNTDOWN_SECS: u64 = 3;
const SHUTDOWN_COUNTDOWN_TICKS: u64 = SHUTDOWN_COUNTDOWN_SECS * 10_000_000;
const SHUTDOWN_GRACE_SECS: u64 = 120;
const CURTAIN_BUTTON_WIDTH: f32 = 200.0;
const CURTAIN_BUTTON_HEIGHT: f32 = 46.0;
const CURTAIN_BUTTON_GAP: f32 = 14.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum CurtainInteraction {
    #[default]
    Idle,
    ShutdownPressed,
    ShutdownCountdown {
        started: u64,
    },
    SnoozeHold {
        started: u64,
        via_mouse: bool,
    },
}

use CurtainInteraction::{Idle, ShutdownCountdown, ShutdownPressed, SnoozeHold};

impl CurtainInteraction {
    fn shutdown_start(self) -> Option<u64> {
        match self {
            ShutdownCountdown { started } => Some(started),
            _ => None,
        }
    }

    fn snooze_start(self) -> Option<u64> {
        match self {
            SnoozeHold { started, .. } => Some(started),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Default)]
pub(super) struct CurtainState {
    pub(super) active: bool,
    opened_at: u64,
    interaction: CurtainInteraction,
    snooze_hold_progress: f32,
    snooze_hover: bool,
    shutdown_hover: bool,
    pub(super) shutdown_grace_until: Option<u64>,
}

impl CurtainState {
    pub(super) fn is_animating(&self) -> bool {
        matches!(
            self.interaction,
            SnoozeHold { .. } | ShutdownCountdown { .. }
        ) || self.snooze_hold_progress > 0.001
    }

    pub(super) fn in_shutdown_grace(&self, tick_now: u64) -> bool {
        in_shutdown_grace(self.shutdown_grace_until, tick_now)
    }

    fn reset_interaction(&mut self) {
        self.interaction = Idle;
        self.snooze_hold_progress = 0.0;
        self.snooze_hover = false;
        self.shutdown_hover = false;
    }
}

#[derive(Clone, Copy)]
pub(super) struct OverlayFadeOut {
    alpha: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CurtainContent {
    clock: (u32, u32),
    overdue_minutes: u64,
    score: u64,
    snooze_mins: u64,
    hover: bool,
    hold_step: u16,
    shutdown_hover: bool,
    shutdown_pressed: bool,
    shutdown_remaining_secs: u8,
    shutdown_step: u16,
}

impl CurtainContent {
    fn new(
        bedtime: BedtimeSnapshot,
        score: u64,
        snooze_mins: u64,
        curtain: &CurtainState,
        tick_now: u64,
    ) -> Self {
        let (shutdown_remaining_secs, shutdown_step) =
            match shutdown_countdown_state(curtain.interaction.shutdown_start(), tick_now) {
                Some((secs, ratio)) => (
                    secs,
                    (ratio.clamp(0.0, 1.0) * HOLD_PROGRESS_STEPS).round() as u16,
                ),
                None => (0, 0),
            };
        Self {
            clock: (bedtime.clock.hour, bedtime.clock.minute),
            overdue_minutes: match bedtime.phase {
                BedtimePhase::PastBedtime { overdue_secs } => overdue_secs / 60,
                _ => 0,
            },
            score,
            snooze_mins,
            hover: curtain.snooze_hover,
            hold_step: (curtain.snooze_hold_progress.clamp(0.0, 1.0) * HOLD_PROGRESS_STEPS).round()
                as u16,
            shutdown_hover: curtain.shutdown_hover,
            shutdown_pressed: curtain.interaction == ShutdownPressed,
            shutdown_remaining_secs,
            shutdown_step,
        }
    }
}

#[derive(Default)]
struct OverlayFrameCache {
    curtain: Option<CurtainContent>,
    alpha: Option<u8>,
}

impl OverlayFrameCache {
    fn update_curtain(&mut self, content: CurtainContent) -> bool {
        self.curtain.replace(content) != Some(content)
    }

    fn update_presentation(&mut self, alpha: u8, redrawn: bool) -> bool {
        self.alpha.replace(alpha) != Some(alpha) || redrawn
    }
}

pub(super) struct Overlay {
    surface: Surface,
    viewport: OverlayViewport,
    frame: OverlayFrameCache,
}

impl Overlay {
    fn present(&mut self, window: HWND, alpha: u8, redrawn: bool) {
        if self.frame.update_presentation(alpha, redrawn) {
            let origin = self.viewport.desktop_origin;
            self.surface
                .present_alpha(window, origin.x, origin.y, alpha);
        }
    }
}

impl OverlayViewport {
    fn close_button(&self) -> RectF {
        RectF {
            X: self.width - 62.0,
            Y: 22.0,
            Width: 40.0,
            Height: 40.0,
        }
    }

    fn shutdown_button(&self) -> RectF {
        RectF {
            X: self.width * 0.5 - CURTAIN_BUTTON_WIDTH - CURTAIN_BUTTON_GAP * 0.5,
            Y: self.height * 0.48 + 162.0,
            Width: CURTAIN_BUTTON_WIDTH,
            Height: CURTAIN_BUTTON_HEIGHT,
        }
    }

    fn snooze_button(&self) -> RectF {
        RectF {
            X: self.width * 0.5 + CURTAIN_BUTTON_GAP * 0.5,
            Y: self.height * 0.48 + 162.0,
            Width: CURTAIN_BUTTON_WIDTH,
            Height: CURTAIN_BUTTON_HEIGHT,
        }
    }

    fn hits(&self, rect: RectF, point: POINT) -> bool {
        let (x, y) = self.logical_point(point);
        (rect.X..rect.X + rect.Width).contains(&x) && (rect.Y..rect.Y + rect.Height).contains(&y)
    }
}

fn curtain_interact_ready(opened_at: u64, tick: u64) -> bool {
    tick.saturating_sub(opened_at) >= CURTAIN_INTERACT_GUARD_TICKS
}

fn shutdown_confirmed(start: Option<u64>, tick: u64) -> bool {
    start.is_some_and(|start| tick.saturating_sub(start) >= SHUTDOWN_COUNTDOWN_TICKS)
}

fn shutdown_countdown_state(start: Option<u64>, tick: u64) -> Option<(u8, f32)> {
    let start = start?;
    let elapsed = tick.saturating_sub(start);
    let remaining_ticks = SHUTDOWN_COUNTDOWN_TICKS.saturating_sub(elapsed);
    let remaining_secs = remaining_ticks
        .div_ceil(10_000_000)
        .clamp(1, SHUTDOWN_COUNTDOWN_SECS) as u8;
    let ratio = (remaining_ticks as f32 / SHUTDOWN_COUNTDOWN_TICKS as f32).clamp(0.0, 1.0);
    Some((remaining_secs, ratio))
}

fn snooze_confirmed(start: Option<u64>, tick: u64) -> bool {
    start.is_some_and(|start| tick.saturating_sub(start) >= HOLD_CONFIRM_TICKS)
}

fn snooze_progress(fill: f32, start: Option<u64>, tick: u64, dt: f32) -> f32 {
    let target = start.map_or(0.0, |start| {
        (tick.saturating_sub(start) as f32 / HOLD_CONFIRM_TICKS as f32).min(1.0)
    });
    (fill - dt / 0.22).max(target)
}

fn in_shutdown_grace(grace_until: Option<u64>, tick_now: u64) -> bool {
    grace_until.is_some_and(|until| tick_now < until)
}

fn bedtime_curtain_due(
    phase: BedtimePhase,
    snooze_until: Option<u64>,
    shutdown_grace_until: Option<u64>,
    tick_now: u64,
) -> bool {
    phase.is_past()
        && snooze_until.is_none_or(|until| tick_now >= until)
        && !in_shutdown_grace(shutdown_grace_until, tick_now)
}

fn veil_target_intensity(phase: BedtimePhase, suppress_veil: bool, shutdown_grace: bool) -> f32 {
    match phase {
        BedtimePhase::PastBedtime { overdue_secs } if !suppress_veil && !shutdown_grace => {
            veil_intensity(overdue_secs)
        }
        _ => 0.0,
    }
}

fn rest_close_requested(message: &MSG, rest_active: bool) -> bool {
    rest_active
        && (message.message == CLOSE
            || (message.message == WM_KEYDOWN && message.wParam as u16 == VK_SPACE))
}

fn bedtime_stage_cue(previous: &mut u8, stage: u8, can_play: bool) -> Option<(SoundCue, usize)> {
    let cue = match stage {
        1 if *previous < stage => Some((SoundCue::BedtimeWindDown, MILESTONE_BEDTIME_WINDDOWN)),
        2 if *previous < stage => Some((SoundCue::BedtimeLastCall, MILESTONE_BEDTIME_LAST_CALL)),
        _ => None,
    };
    if !can_play && cue.is_some() {
        return None;
    }
    *previous = stage;
    cue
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
                    if let Some(surface) = self.veil_surface.as_ref() {
                        surface.present_alpha(
                            self.veil,
                            self.desktop.left,
                            self.desktop.top,
                            self.veil_presented_alpha,
                        );
                    }
                }
            }
            if self.rest.is_some() || self.curtain.active {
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
        if !show {
            self.veil_surface = None;
            self.veil_alpha = 0.0;
            self.veil_presented_alpha = 0;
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
                if let Some(overlay) = self.shade.as_mut() {
                    let a = (fade.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                    overlay.present(self.overlay, a, false);
                }
            }
        }

        self.update_veil(tick_now, dt);

        if self.curtain.active {
            if self.overlay_alpha < 1.0 {
                self.overlay_alpha = (self.overlay_alpha + dt / 0.36).min(1.0);
            }
            if shutdown_confirmed(self.curtain.interaction.shutdown_start(), tick_now) {
                self.commit_bedtime_shutdown(tick_now);
                return true;
            }
            if let SnoozeHold { via_mouse, .. } = self.curtain.interaction
                && !self.snooze_input_active(via_mouse)
            {
                self.cancel_curtain_interaction();
            }
            let start = self.curtain.interaction.snooze_start();
            self.curtain.snooze_hold_progress =
                snooze_progress(self.curtain.snooze_hold_progress, start, tick_now, dt);
            if snooze_confirmed(start, tick_now) {
                self.commit_bedtime_snooze();
                return true;
            }
            self.draw_bedtime_curtain(tick_now);
            self.update_timer_cadence();
        } else if let Some((rest, start)) = self.rest.as_ref() {
            if self.overlay_alpha < 1.0 {
                self.overlay_alpha = (self.overlay_alpha + dt / 0.24).min(1.0);
            }
            if tick_now.saturating_sub(*start) >= rest.duration * 10_000_000 {
                self.finish_rest(tick_now, true);
            } else {
                self.draw_overlay();
                self.update_timer_cadence();
            }
        } else {
            return false;
        }
        true
    }

    fn veil_target(&self, tick_now: u64) -> f32 {
        veil_target_intensity(
            self.bedtime.phase,
            !self.config.bedtime.veil_enabled || self.overlay_active() || self.presence.is_away(),
            self.curtain.in_shutdown_grace(tick_now),
        )
    }

    pub(super) fn veil_animating(&self, tick_now: u64) -> bool {
        (self.veil_alpha - self.veil_target(tick_now)).abs() > 0.005
    }

    pub(super) fn update_veil(&mut self, tick_now: u64, dt: f32) {
        let target = self.veil_target(tick_now);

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
            self.set_veil_visible(false);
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
        self.rest.is_some() || self.curtain.active
    }

    pub(super) fn dialogs_deferred(&self, tick_now: u64) -> bool {
        self.overlay_active()
            || self.overlay_fade_out.is_some()
            || self.curtain.in_shutdown_grace(tick_now)
    }

    fn prepare_overlay(&mut self) {
        let width = self.desktop.right - self.desktop.left;
        let height = self.desktop.bottom - self.desktop.top;
        let viewport = OverlayViewport::for_capsule(
            self.desktop,
            POINT {
                x: self.position.x + self.capsule.width / 2,
                y: self.position.y + self.capsule.height / 2,
            },
        );
        let surface = Surface::new(width, height, 1.0);
        surface.set_transform(viewport.transform());
        self.shade = Some(Overlay {
            surface,
            viewport,
            frame: OverlayFrameCache::default(),
        });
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
        if self.curtain.active {
            self.draw_bedtime_curtain(now());
        } else if self.rest.is_some() {
            self.draw_overlay();
        }
    }

    pub(super) fn begin_rest(&mut self) {
        let tick_now = now();
        self.settle_return_for_bedtime(tick_now);
        let rest = self
            .session
            .rest_with_config(self.worked(), self.config.focus);
        self.hide_prompt();
        self.presence.begin_rest();
        self.hide_menu();
        self.cancel_settings_interaction();
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        self.set_aura_visible(false);
        self.overlay_fade_out = None;
        self.overlay_alpha = 0.04;
        self.rest = Some((rest, tick_now));
        self.close_hover = false;
        self.prepare_overlay();
        unsafe {
            ShowWindow(self.overlay, SW_SHOW);
            SetForegroundWindow(self.overlay);
            SetFocus(self.overlay);
        }
        self.update_timer_cadence();
    }

    fn finish_rest(&mut self, tick_now: u64, natural: bool) {
        let (rest, _) = self.rest.take().unwrap();
        self.session.finish_with_config(&rest, self.config.focus);
        // Keep current rendered overlay surface briefly for a silky fade-out
        self.overlay_fade_out = Some(OverlayFadeOut {
            alpha: self.overlay_alpha.max(0.05),
        });
        let signal = self.sample_presence_signal(tick_now);
        self.presence.finish_rest(signal);
        self.last_presence_sample = tick_now;
        self.previous_work = 0;
        self.anim.reset();
        self.anim.set_away(self.presence.is_away());
        if natural {
            self.refresh_audio_state(true);
            let level = self.visual_cue_level();
            self.sound.play(SoundCue::RestDone);
            self.anim.trigger_rest_done(level);
        }
        self.render_work_frame(0.0);
        self.update_timer_cadence();
    }

    pub(super) fn bedtime_curtain_due(&self, tick_now: u64) -> bool {
        bedtime_curtain_due(
            self.bedtime.phase,
            self.bedtime_snooze_until,
            self.curtain.shutdown_grace_until,
            tick_now,
        )
    }

    pub(super) fn try_begin_bedtime_curtain(&mut self, tick_now: u64, play_sound: bool) {
        if self.overlay_active() || self.presence.is_away() || !self.bedtime_curtain_due(tick_now) {
            return;
        }
        self.settle_return_for_bedtime(tick_now);
        self.hide_menu();
        self.cancel_settings_interaction();
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        self.set_aura_visible(false);
        self.set_veil_visible(false);
        self.overlay_fade_out = None;
        self.overlay_alpha = 0.04;
        self.bedtime_startup_grace_until = None;
        self.curtain.shutdown_grace_until = None;
        self.curtain.active = true;
        self.curtain.opened_at = now();
        self.curtain.reset_interaction();
        self.prepare_overlay();
        unsafe {
            ShowWindow(self.overlay, SW_SHOW);
            SetForegroundWindow(self.overlay);
            SetFocus(self.overlay);
        }
        if play_sound {
            self.refresh_audio_state(true);
            self.sound.play(SoundCue::BedtimeCurtain);
        }
        self.update_timer_cadence();
    }

    fn close_bedtime_curtain(&mut self) {
        if !self.curtain.active {
            return;
        }
        self.curtain.active = false;
        self.shade.as_mut().unwrap().frame.curtain = None;
        self.release_overlay_capture();
        self.curtain.reset_interaction();
        self.overlay_fade_out = Some(OverlayFadeOut {
            alpha: self.overlay_alpha.max(0.05),
        });
        self.update_timer_cadence();
    }

    fn dismiss_bedtime_curtain_immediately(&mut self) {
        self.curtain.active = false;
        self.release_overlay_capture();
        self.curtain.reset_interaction();
        self.overlay_fade_out = None;
        self.shade = None;
        unsafe {
            ShowWindow(self.overlay, SW_HIDE);
        }
        self.set_veil_visible(false);
    }

    fn commit_bedtime_shutdown(&mut self, tick_now: u64) {
        self.sync_window_events();
        if self.session_locked
            || self.display_off
            || !matches!(self.curtain.interaction, ShutdownCountdown { .. })
            || unsafe { GetForegroundWindow() != self.overlay || GetFocus() != self.overlay }
        {
            self.cancel_shutdown_countdown();
            self.draw_bedtime_curtain(tick_now);
            self.update_timer_cadence();
            return;
        }
        // Hide the topmost curtain and suppress the nightfall veil/background dialogs for a
        // short grace period so Windows's "apps preventing shutdown" prompt and unsaved dialogs
        // are never covered or interrupted.
        self.curtain.shutdown_grace_until = Some(tick_now + SHUTDOWN_GRACE_SECS * 10_000_000);
        self.dismiss_bedtime_curtain_immediately();
        match power::shutdown_now() {
            Ok(()) => {
                self.render_work_frame(0.0);
                self.update_timer_cadence();
            }
            Err(err) => {
                self.curtain.shutdown_grace_until = None;
                self.render_work_frame(0.0);
                self.update_timer_cadence();
                show_shutdown_error(&err);
                self.sync_window_events();
                let after_dialog = now();
                self.update_bedtime(after_dialog, false);
                self.try_begin_bedtime_curtain(after_dialog, false);
            }
        }
    }

    fn commit_bedtime_snooze(&mut self) {
        let secs = self
            .config
            .bedtime
            .snooze_duration_secs(self.bedtime_snooze_count);
        self.bedtime_snooze_duration = secs;
        self.bedtime_snooze_until = Some(now() + secs * 10_000_000);
        self.bedtime_snooze_count = self.bedtime_snooze_count.saturating_add(1);
        self.close_bedtime_curtain();
        self.anim
            .trigger_milestone(MILESTONE_BEDTIME_OVERDUE, self.visual_cue_level());
        self.render_work_frame(0.0);
        self.update_timer_cadence();
    }

    fn draw_bedtime_curtain(&mut self, tick_now: u64) {
        let content = CurtainContent::new(
            self.bedtime,
            self.session.score,
            self.config
                .bedtime
                .snooze_duration_secs(self.bedtime_snooze_count)
                / 60,
            &self.curtain,
            tick_now,
        );
        let overlay = self.shade.as_mut().unwrap();
        let redraw = overlay.frame.update_curtain(content);
        if redraw {
            Self::paint_bedtime_curtain(overlay, content);
        }
        let alpha = (ease_out_cubic(self.overlay_alpha) * 255.0)
            .round()
            .clamp(1.0, 255.0) as u8;
        overlay.present(self.overlay, alpha, redraw);
    }

    fn draw_progress_pill(
        surface: &Surface,
        rect: RectF,
        base_bg: u32,
        fill_ratio: f32,
        fill_gradient: [u32; 2],
        border_color: u32,
        border_width: f32,
    ) {
        let RectF {
            X: x,
            Y: y,
            Width: w,
            Height: h,
        } = rect;
        let radius = h * 0.5;
        surface.fill_rounded_rect(x, y, w, h, radius, base_bg);
        if fill_ratio > 0.004 {
            let clip = surface.rounded_path(x, y, w, h, radius);
            surface.clip_path(&clip);
            surface.fill_linear_gradient_rect(
                x,
                y,
                w * fill_ratio,
                h,
                PointF { X: x, Y: y },
                PointF { X: x + w, Y: y },
                &fill_gradient,
                &[0.0, 1.0],
            );
            surface.reset_clip();
        }
        surface.stroke_rounded_rect(
            x + 0.5,
            y + 0.5,
            w - 1.0,
            h - 1.0,
            radius,
            border_color,
            border_width,
        );
    }

    fn paint_bedtime_curtain(overlay: &Overlay, content: CurtainContent) {
        let Overlay {
            surface, viewport, ..
        } = overlay;
        let (width, height) = (viewport.width, viewport.height);
        let cx = width * 0.5;
        let cy = height * 0.48;

        // Deep serene starlight backdrop + gentle moonlit glow
        surface.clear(0xf6080714);
        let accent = if content.overdue_minutes >= 15 {
            Palette::MIDNIGHT
        } else {
            Palette::TWILIGHT
        };
        surface.radial_glow(cx, cy - 28.0, 380.0, 290.0, accent.glow, 0.14);

        // Self-evident vector crescent moon above the clock
        surface.draw_crescent_moon(cx, cy - 134.0, 22.0);

        let line = |y, h| RectF {
            X: 11.0,
            Y: y,
            Width: width - 22.0,
            Height: h,
        };

        // Giant crisp local wall-clock time
        let (hour, minute) = content.clock;
        surface.text(
            &format!("{hour:02}:{minute:02}"),
            "Segoe UI",
            108.0,
            true,
            line(cy - 86.0, 132.0),
            0xfff8f6ff,
            true,
        );

        // Single honest status line
        let subtitle = if content.overdue_minutes == 0 {
            "就寝时间".to_owned()
        } else {
            format!(
                "已晚睡 {}",
                format_overdue_duration(content.overdue_minutes * 60)
            )
        };
        surface.text(
            &subtitle,
            "Microsoft YaHei UI",
            20.0,
            false,
            line(cy + 56.0, 30.0),
            accent.accent_text.argb(1.0),
            true,
        );

        // Quiet today's score summary (only if earned today)
        if content.score > 0 {
            surface.text(
                &format!("今日积分 {}", content.score),
                "Microsoft YaHei UI",
                15.0,
                false,
                line(cy + 96.0, 24.0),
                0xffb8b5cc,
                true,
            );
        }

        // Primary shutdown pill button (click to start 3s cancelable countdown)
        let shutdown_rect = viewport.shutdown_button();
        if content.shutdown_remaining_secs > 0 {
            let rem_ratio = f32::from(content.shutdown_step) / HOLD_PROGRESS_STEPS;
            Self::draw_progress_pill(
                surface,
                shutdown_rect,
                if content.shutdown_hover {
                    0x44ff5c54
                } else {
                    0x30ff5c54
                },
                rem_ratio,
                [0xdcff6b63, 0xe4d93848],
                if content.shutdown_hover {
                    0xffffa8a2
                } else {
                    0xd8ff8078
                },
                1.2,
            );
            let countdown_label =
                format!("{} 秒后关机 · 点击取消", content.shutdown_remaining_secs);
            surface.text(
                &countdown_label,
                "Microsoft YaHei UI",
                14.5,
                true,
                shutdown_rect,
                0xffffffff,
                true,
            );
        } else {
            let idle_bg = if content.shutdown_pressed {
                Palette::TWILIGHT.mid.argb(0.58)
            } else if content.shutdown_hover {
                Palette::TWILIGHT.mid.argb(0.44)
            } else {
                Palette::TWILIGHT.mid.argb(0.30)
            };
            let idle_rim = if content.shutdown_pressed {
                Palette::TWILIGHT.top.argb(0.95)
            } else if content.shutdown_hover {
                Palette::TWILIGHT.top.argb(0.88)
            } else {
                Palette::TWILIGHT.top.argb(0.60)
            };
            let idle_fg = if content.shutdown_hover || content.shutdown_pressed {
                0xffffffff
            } else {
                0xfff6f4ff
            };
            Self::draw_progress_pill(surface, shutdown_rect, idle_bg, 0.0, [0, 0], idle_rim, 1.1);
            surface.draw_power_icon(
                shutdown_rect.X + 66.0,
                shutdown_rect.Y + shutdown_rect.Height * 0.5 + 0.5,
                5.8,
                idle_fg,
                1.6,
            );
            surface.text_aligned(
                "立即关机",
                "Microsoft YaHei UI",
                15.0,
                false,
                RectF {
                    X: shutdown_rect.X + 80.0,
                    Y: shutdown_rect.Y,
                    Width: shutdown_rect.Width - 80.0,
                    Height: shutdown_rect.Height,
                },
                idle_fg,
                StringAlignmentNear,
            );
        }

        // Hold-to-snooze pill button (frictioned 1.5s hold breaks autopilot dismissal)
        let snooze_rect = viewport.snooze_button();
        let hold_p = f32::from(content.hold_step) / HOLD_PROGRESS_STEPS;
        let rim_alpha = if hold_p > 0.01 {
            0.88
        } else if content.hover {
            0.62
        } else {
            0.38
        };
        Self::draw_progress_pill(
            surface,
            snooze_rect,
            if content.hover || hold_p > 0.01 {
                0x2cffffff
            } else {
                0x1effffff
            },
            hold_p,
            [
                Palette::TWILIGHT.mid.argb(0.86),
                Palette::MIDNIGHT.mid.argb(0.92),
            ],
            accent.top.argb(rim_alpha),
            1.1,
        );

        let next_mins = content.snooze_mins;
        let btn_label = format!("按住延后 {next_mins} 分钟");
        surface.text(
            &btn_label,
            "Microsoft YaHei UI",
            15.0,
            hold_p > 0.01,
            snooze_rect,
            if content.hover || hold_p > 0.01 {
                0xffffffff
            } else {
                0xffe8e5f5
            },
            true,
        );
    }

    fn draw_overlay(&mut self) {
        let (rest, start) = self.rest.as_ref().unwrap();
        let overlay = self.shade.as_mut().unwrap();
        let Overlay {
            surface, viewport, ..
        } = overlay;
        let elapsed_f = now().saturating_sub(*start) as f32 / 10_000_000.0;
        let remaining = rest.duration.saturating_sub(elapsed_f as u64);
        let progress = (1.0 - elapsed_f / rest.duration.max(1) as f32).clamp(0.0, 1.0);
        let (width, height) = (viewport.width, viewport.height);
        let cx = width * 0.5;
        let cy = height * 0.48;

        // Deep serene backdrop + subtle ambient spotlight
        surface.clear(0xf30a0c12);
        let accent = if rest.is_double_bonus {
            Palette::GOLD
        } else {
            Palette::BLUE
        };
        surface.radial_glow(cx, cy, 340.0, 260.0, accent.glow, 0.12);

        // Delicate circular progress ring framing the countdown
        let ring_r = 168.0;
        surface.stroke_ellipse(cx, cy - 12.0, ring_r, ring_r, 0x1effffff, 2.5);
        if progress > 0.002 {
            surface.draw_arc(
                cx - ring_r,
                cy - 12.0 - ring_r,
                ring_r * 2.0,
                ring_r * 2.0,
                -90.0,
                360.0 * progress,
                accent.top.argb(0.76),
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
            0xffffffff,
            true,
        );
        surface.text(
            &rest.title,
            "Microsoft YaHei UI",
            20.0,
            false,
            line(cy + 48.0, 28.0),
            0xffedf1f7,
            true,
        );
        surface.text(
            &format!("+{}", rest.points),
            "Segoe UI",
            32.0,
            true,
            line(cy + 188.0, 40.0),
            0xffffde3b,
            true,
        );
        surface.text(
            &format!("当前已有积分: {}", self.session.score),
            "Microsoft YaHei UI",
            16.0,
            false,
            line(cy + 236.0, 24.0),
            0xffbcc6d6,
            true,
        );

        let button = viewport.close_button();
        surface.ellipse(
            button.X,
            button.Y,
            button.Width,
            button.Height,
            if self.close_hover {
                0xc8c83232
            } else {
                0x22ffffff
            },
        );
        surface.stroke_ellipse(
            button.X + button.Width * 0.5,
            button.Y + button.Height * 0.5,
            button.Width * 0.5,
            button.Height * 0.5,
            if self.close_hover {
                0x78ffffff
            } else {
                0x38ffffff
            },
            1.0,
        );
        surface.text(
            "×",
            "Microsoft YaHei UI",
            22.0,
            false,
            RectF {
                Y: button.Y - 1.0,
                ..button
            },
            if self.close_hover {
                0xffffffff
            } else {
                0xccffffff
            },
            true,
        );
        let alpha = (ease_out_cubic(self.overlay_alpha) * 255.0)
            .round()
            .clamp(1.0, 255.0) as u8;
        overlay.present(self.overlay, alpha, true);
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
        self.bedtime = self.config.bedtime.evaluate(LocalClock::now());
        self.apply_bedtime(tick_now, allow_auto_trigger);
    }

    pub(super) fn apply_bedtime(&mut self, tick_now: u64, allow_auto_trigger: bool) {
        if self.curtain.in_shutdown_grace(tick_now) {
            self.sync_open_menu_bedtime();
            return;
        }
        let snap = self.bedtime;

        // Reset nightly state when the local night cycle rolls over.
        if self.bedtime_night_id != Some(snap.night_id) {
            self.bedtime_night_id = Some(snap.night_id);
            self.bedtime_snooze_until = None;
            self.bedtime_snooze_count = 0;
            self.bedtime_snooze_duration = self.config.bedtime.snooze_duration_secs(0);
            self.bedtime_prev_stage = 0;
            self.curtain.shutdown_grace_until = None;
            if self.curtain.active && !snap.phase.is_past() {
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
            self.curtain.shutdown_grace_until = None;
            if self.curtain.active {
                self.close_bedtime_curtain();
            }
        }

        let can_play = allow_auto_trigger
            && !self.presence.is_away()
            && !self.overlay_active()
            && self.popup.is_none();
        if let Some((sound, milestone)) =
            bedtime_stage_cue(&mut self.bedtime_prev_stage, stage, can_play)
        {
            self.refresh_audio_state(true);
            let level = self.visual_cue_level();
            self.sound.play(sound);
            self.anim.trigger_milestone(milestone, level);
        }
        if allow_auto_trigger
            && self.overlay_fade_out.is_none()
            && !menu_blocks_bedtime(self.menu_last_activity, tick_now)
            && !menu_blocks_bedtime(self.settings_state.last_activity, tick_now)
            && self
                .bedtime_startup_grace_until
                .is_none_or(|until| tick_now >= until)
        {
            self.try_begin_bedtime_curtain(tick_now, true);
        }
        self.sync_open_menu_bedtime();
        self.sync_settings_bedtime(tick_now);
    }

    fn release_overlay_capture(&self) {
        unsafe {
            if GetCapture() == self.overlay {
                ReleaseCapture();
            }
        }
    }

    fn cancel_curtain_interaction(&mut self) {
        self.curtain.interaction = Idle;
        self.release_overlay_capture();
    }

    pub(super) fn cancel_shutdown_countdown(&mut self) -> bool {
        if matches!(
            self.curtain.interaction,
            ShutdownPressed | ShutdownCountdown { .. }
        ) {
            self.cancel_curtain_interaction();
            true
        } else {
            false
        }
    }

    fn shutdown_hit(&self, point: POINT) -> bool {
        let viewport = &self.shade.as_ref().unwrap().viewport;
        let rect = viewport.shutdown_button();
        let (x, y) = viewport.logical_point(point);
        let radius = rect.Height * 0.5;
        let dx = x - x.clamp(rect.X + radius, rect.X + rect.Width - radius);
        let dy = y - (rect.Y + radius);
        dx * dx + dy * dy < radius * radius
    }

    fn snooze_hit(&self, point: POINT) -> bool {
        let viewport = &self.shade.as_ref().unwrap().viewport;
        viewport.hits(viewport.snooze_button(), point)
    }

    fn close_hit(&self, point: POINT) -> bool {
        let viewport = &self.shade.as_ref().unwrap().viewport;
        viewport.hits(viewport.close_button(), point)
    }

    fn begin_snooze_hold(&mut self, via_mouse: bool) {
        let started = now();
        if matches!(self.curtain.interaction, SnoozeHold { .. })
            || !curtain_interact_ready(self.curtain.opened_at, started)
        {
            return;
        }
        self.curtain.interaction = SnoozeHold { started, via_mouse };
        if via_mouse {
            self.curtain.snooze_hover = true;
            unsafe {
                SetForegroundWindow(self.overlay);
                SetFocus(self.overlay);
                SetCapture(self.overlay);
            }
        }
        self.update_timer_cadence();
        self.draw_bedtime_curtain(started);
    }

    fn snooze_input_active(&self, via_mouse: bool) -> bool {
        unsafe {
            if via_mouse {
                let mut point = POINT::default();
                GetCapture() == self.overlay
                    && GetCursorPos(&mut point) != 0
                    && self.snooze_hit(point)
            } else {
                GetFocus() == self.overlay
            }
        }
    }

    fn track_overlay_hover(&self, hover: bool) {
        unsafe {
            SetCursor(LoadCursorW(
                null_mut(),
                if hover { IDC_HAND } else { IDC_ARROW },
            ));
            TrackMouseEvent(&mut TRACKMOUSEEVENT {
                cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                dwFlags: TME_LEAVE,
                hwndTrack: self.overlay,
                dwHoverTime: 0,
            });
        }
    }

    pub(super) fn overlay_event(&mut self, message: &MSG) {
        match message.message {
            _ if rest_close_requested(message, self.rest.is_some()) => {
                self.finish_rest(now(), false)
            }
            WM_LBUTTONDOWN if self.curtain.active && self.shutdown_hit(message.pt) => {
                let tick = now();
                if matches!(self.curtain.interaction, ShutdownCountdown { .. }) {
                    self.cancel_curtain_interaction();
                } else if curtain_interact_ready(self.curtain.opened_at, tick) {
                    self.cancel_curtain_interaction();
                    self.curtain.interaction = ShutdownPressed;
                    self.curtain.shutdown_hover = true;
                    unsafe {
                        SetForegroundWindow(self.overlay);
                        SetFocus(self.overlay);
                    }
                } else {
                    return;
                }
                self.update_timer_cadence();
                self.draw_bedtime_curtain(tick);
            }
            WM_LBUTTONDOWN if self.curtain.active && self.snooze_hit(message.pt) => {
                self.begin_snooze_hold(true);
            }
            WM_LBUTTONUP if self.curtain.active => {
                let tick = now();
                match self.curtain.interaction {
                    ShutdownPressed if self.shutdown_hit(message.pt) => {
                        self.curtain.interaction = ShutdownCountdown { started: tick };
                    }
                    ShutdownPressed => self.cancel_curtain_interaction(),
                    SnoozeHold {
                        started,
                        via_mouse: true,
                    } => {
                        if snooze_confirmed(Some(started), event_tick(message.time, tick))
                            && self.snooze_hit(message.pt)
                        {
                            self.commit_bedtime_snooze();
                            return;
                        }
                        self.cancel_curtain_interaction();
                    }
                    _ => return,
                }
                self.update_timer_cadence();
                self.draw_bedtime_curtain(tick);
            }
            WM_CLOSE | CLOSE | BLUR | CANCEL_DRAG if self.curtain.active => {
                self.cancel_curtain_interaction();
                self.update_timer_cadence();
                self.draw_bedtime_curtain(now());
            }
            WM_LBUTTONUP if self.rest.is_some() && self.close_hit(message.pt) => {
                self.finish_rest(now(), false);
            }
            WM_MOUSEMOVE | WM_MOUSELEAVE if self.curtain.active => {
                let moving = message.message == WM_MOUSEMOVE;
                let snooze_hover = moving && self.snooze_hit(message.pt);
                let shutdown_hover = moving && self.shutdown_hit(message.pt);
                let cancel = match self.curtain.interaction {
                    SnoozeHold {
                        via_mouse: true, ..
                    } => !snooze_hover,
                    ShutdownPressed => !shutdown_hover,
                    _ => false,
                };
                if cancel {
                    self.cancel_curtain_interaction();
                    self.update_timer_cadence();
                }
                if moving {
                    self.track_overlay_hover(snooze_hover || shutdown_hover);
                }
                if cancel
                    || self.curtain.snooze_hover != snooze_hover
                    || self.curtain.shutdown_hover != shutdown_hover
                {
                    self.curtain.snooze_hover = snooze_hover;
                    self.curtain.shutdown_hover = shutdown_hover;
                    self.draw_bedtime_curtain(now());
                }
            }
            WM_MOUSEMOVE if self.rest.is_some() => {
                let hover = self.close_hit(message.pt);
                self.track_overlay_hover(hover);
                if self.close_hover != hover {
                    self.close_hover = hover;
                    self.draw_overlay();
                }
            }
            WM_MOUSELEAVE if self.rest.is_some() => {
                self.close_hover = false;
                self.draw_overlay();
            }
            WM_KEYDOWN if self.curtain.active && message.wParam as u16 == VK_ESCAPE => {
                if self.cancel_shutdown_countdown() {
                    self.update_timer_cadence();
                    self.draw_bedtime_curtain(now());
                }
            }
            WM_KEYDOWN if self.curtain.active && message.wParam as u16 == VK_SPACE => {
                if message.lParam & (1 << 30) == 0 {
                    self.begin_snooze_hold(false);
                }
            }
            WM_KEYUP if self.curtain.active && message.wParam as u16 == VK_SPACE => {
                if let SnoozeHold {
                    started,
                    via_mouse: false,
                } = self.curtain.interaction
                {
                    if snooze_confirmed(Some(started), event_tick(message.time, now())) {
                        self.commit_bedtime_snooze();
                    } else {
                        self.cancel_curtain_interaction();
                        self.update_timer_cadence();
                    }
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bedtime::BedtimeConfig;
    use crate::native::tests::{pixel_contrast, send_display_state, take_posted, with_test_app};
    use windows_sys::Win32::System::SystemServices::{PowerMonitorOff, PowerMonitorOn};

    fn with_curtain(test: impl FnOnce(&mut App)) {
        with_test_app(|app| {
            let desktop = RECT {
                right: 800,
                bottom: 600,
                ..Default::default()
            };
            app.shade = Some(Overlay {
                surface: Surface::new(800, 600, 1.0),
                viewport: OverlayViewport::new(desktop, desktop, 1.0),
                frame: OverlayFrameCache::default(),
            });
            app.overlay_alpha = 1.0;
            app.bedtime.phase = BedtimePhase::PastBedtime { overdue_secs: 60 };
            app.curtain.active = true;
            test(app);
        });
    }

    #[test]
    fn alt_f4_capture_loss_and_blur_disarm_without_dismissing_the_curtain() {
        with_curtain(|app| {
            for (input, posted) in [
                (WM_CLOSE, CLOSE),
                (WM_CANCELMODE, CANCEL_DRAG),
                (WM_KILLFOCUS, BLUR),
            ] {
                for interaction in [
                    ShutdownPressed,
                    ShutdownCountdown { started: now() },
                    SnoozeHold {
                        started: now(),
                        via_mouse: false,
                    },
                ] {
                    app.curtain.interaction = interaction;
                    unsafe {
                        SendMessageW(app.overlay, input, 0, 0);
                    }
                    app.overlay_event(&take_posted(app.overlay, posted));
                    assert!(app.curtain.active);
                    assert_eq!(app.curtain.interaction, Idle);
                }
            }
        });
    }

    #[test]
    fn lock_and_display_off_disarm_even_if_the_display_recovers_before_sync() {
        with_curtain(|app| {
            app.curtain.interaction = ShutdownCountdown { started: now() };
            unsafe {
                SendMessageW(
                    app.monitor,
                    WM_WTSSESSION_CHANGE,
                    WTS_SESSION_LOCK as usize,
                    0,
                );
            }
            app.sync_window_events();
            assert!(app.session_locked && app.curtain.active);
            assert_eq!(app.curtain.interaction, Idle);
            unsafe {
                SendMessageW(
                    app.monitor,
                    WM_WTSSESSION_CHANGE,
                    WTS_SESSION_UNLOCK as usize,
                    0,
                );
            }
            app.sync_window_events();
            for recovered in [false, true] {
                app.curtain.interaction = ShutdownCountdown { started: now() };
                send_display_state(app.monitor, PowerMonitorOff);
                if recovered {
                    send_display_state(app.monitor, PowerMonitorOn);
                }
                app.sync_window_events();
                assert_eq!(app.display_off, !recovered);
                assert_eq!(app.curtain.interaction, Idle);
                assert!(app.curtain.active);
                send_display_state(app.monitor, PowerMonitorOn);
                app.sync_window_events();
            }
        });
    }

    #[test]
    fn shutdown_requires_a_press_and_release_inside_the_pill() {
        with_curtain(|app| {
            let corner = POINT { x: 194, y: 451 };
            let inside = POINT { x: 196, y: 473 };
            let viewport = &app.shade.as_ref().unwrap().viewport;
            assert!(viewport.hits(viewport.shutdown_button(), corner));
            assert!(!app.shutdown_hit(corner));
            assert!(app.shutdown_hit(inside));
            let click = |app: &mut App, down, up| {
                for (message, pt) in [(WM_LBUTTONDOWN, down), (WM_LBUTTONUP, up)] {
                    app.overlay_event(&MSG {
                        message,
                        pt,
                        ..Default::default()
                    });
                }
            };
            click(app, corner, inside);
            assert_eq!(app.curtain.interaction, Idle);
            click(app, inside, corner);
            assert_eq!(app.curtain.interaction, Idle);
            click(app, inside, inside);
            assert!(matches!(app.curtain.interaction, ShutdownCountdown { .. }));
            click(app, inside, inside);
            assert_eq!(app.curtain.interaction, Idle);
        });
    }

    #[test]
    fn releasing_mouse_or_space_just_after_threshold_commits_before_next_tick() {
        for mouse in [true, false] {
            with_curtain(|app| {
                let mut release = MSG {
                    message: if mouse { WM_LBUTTONUP } else { WM_KEYUP },
                    pt: POINT { x: 500, y: 470 },
                    ..Default::default()
                };
                if mouse {
                    assert!(app.snooze_hit(release.pt));
                    app.curtain.opened_at = now();
                    app.overlay_event(&MSG {
                        message: WM_LBUTTONDOWN,
                        pt: release.pt,
                        ..Default::default()
                    });
                    assert_eq!(app.curtain.interaction, Idle);
                    // Past the open guard, mouse press starts a real hold.
                    app.curtain.opened_at = now() - CURTAIN_INTERACT_GUARD_TICKS - 1;
                    app.overlay_event(&MSG {
                        message: WM_LBUTTONDOWN,
                        pt: release.pt,
                        ..Default::default()
                    });
                    assert!(matches!(
                        app.curtain.interaction,
                        SnoozeHold {
                            via_mouse: true,
                            ..
                        }
                    ));
                    app.cancel_curtain_interaction();
                } else {
                    release.wParam = VK_SPACE as usize;
                }
                // A physically short 1.4s release delayed 200ms in the queue must not commit.
                let stalled_time = unsafe { GetTickCount().wrapping_sub(200) };
                if stalled_time != 0 {
                    app.curtain.interaction = SnoozeHold {
                        started: now().saturating_sub(HOLD_CONFIRM_TICKS + 1_000_000),
                        via_mouse: mouse,
                    };
                    app.overlay_event(&MSG {
                        time: stalled_time,
                        ..release
                    });
                    assert!(app.curtain.active);
                    assert!(app.bedtime_snooze_until.is_none());
                }
                for elapsed in [0, HOLD_CONFIRM_TICKS + 1] {
                    app.curtain.interaction = SnoozeHold {
                        started: now() - elapsed,
                        via_mouse: mouse,
                    };
                    app.overlay_event(&release);
                    assert_eq!(app.curtain.active, elapsed == 0);
                    assert_eq!(app.curtain.interaction, Idle);
                    assert_eq!(app.bedtime_snooze_until.is_some(), elapsed != 0);
                }
                assert_eq!(app.bedtime_snooze_count, 1);
            });
        }
    }

    #[test]
    fn commit_bedtime_shutdown_refuses_without_overlay_focus_or_when_locked() {
        with_curtain(|app| {
            let tick = now();
            app.curtain.interaction = ShutdownCountdown {
                started: tick.saturating_sub(SHUTDOWN_COUNTDOWN_TICKS + 1),
            };
            // Test window is not foreground/focused, so commit must disarm instead of shutting down.
            app.commit_bedtime_shutdown(tick);
            assert!(app.curtain.active);
            assert_eq!(app.curtain.interaction, Idle);
            assert!(app.curtain.shutdown_grace_until.is_none());
        });
    }

    #[test]
    fn curtain_cache_draws_once_and_only_presents_changes() {
        let content = CurtainContent {
            clock: (23, 45),
            overdue_minutes: 15,
            score: 10,
            snooze_mins: 10,
            hover: false,
            hold_step: 0,
            shutdown_hover: false,
            shutdown_pressed: false,
            shutdown_remaining_secs: 0,
            shutdown_step: 0,
        };
        let mut cache = OverlayFrameCache::default();
        let frame = |cache: &mut OverlayFrameCache, content, alpha| {
            let redraw = cache.update_curtain(content);
            (redraw, cache.update_presentation(alpha, redraw))
        };
        assert_eq!(frame(&mut cache, content, 40), (true, true));
        assert_eq!(frame(&mut cache, content, 180), (false, true));
        assert_eq!(frame(&mut cache, content, 180), (false, false));
        let hovered = CurtainContent {
            hover: true,
            ..content
        };
        assert_eq!(frame(&mut cache, hovered, 180), (true, true));
        let shutdown_hovered = CurtainContent {
            shutdown_hover: true,
            ..content
        };
        assert_eq!(frame(&mut cache, shutdown_hovered, 180), (true, true));
        let shutdown_pressed = CurtainContent {
            shutdown_pressed: true,
            ..shutdown_hovered
        };
        assert_eq!(frame(&mut cache, shutdown_pressed, 180), (true, true));
        assert_eq!(
            frame(&mut OverlayFrameCache::default(), hovered, 180),
            (true, true)
        );
    }

    #[test]
    fn curtain_content_ignores_seconds_and_substep_hold_progress() {
        let config = BedtimeConfig {
            minutes: 23 * 60 + 30,
            ..BedtimeConfig::default()
        };
        let bedtime_at = |minute, second| {
            config.evaluate(LocalClock {
                year: 2026,
                month: 12,
                day: 4,
                hour: 23,
                minute,
                second,
            })
        };
        let bedtime = bedtime_at(44, 58);
        let base_state = CurtainState {
            snooze_hold_progress: 0.25,
            ..CurtainState::default()
        };
        let content = CurtainContent::new(bedtime, 10, 10, &base_state, 0);
        assert_eq!(
            content,
            CurtainContent::new(
                bedtime_at(44, 59),
                10,
                10,
                &CurtainState {
                    snooze_hold_progress: 0.2504,
                    ..base_state
                },
                0,
            )
        );
        let new_minute = CurtainContent::new(bedtime_at(45, 0), 10, 10, &base_state, 0);
        assert_eq!(
            (content.overdue_minutes, new_minute.overdue_minutes),
            (14, 15)
        );
        assert_eq!(new_minute.clock, (23, 45));
        assert_ne!(
            content,
            CurtainContent::new(bedtime, 20, 10, &base_state, 0)
        );
        assert_ne!(content, CurtainContent::new(bedtime, 10, 5, &base_state, 0));
        assert_ne!(
            content,
            CurtainContent::new(
                bedtime,
                10,
                10,
                &CurtainState {
                    snooze_hold_progress: 0.251,
                    ..base_state
                },
                0,
            )
        );
        assert_ne!(
            content,
            CurtainContent::new(
                bedtime,
                10,
                10,
                &CurtainState {
                    shutdown_hover: true,
                    ..base_state
                },
                0,
            )
        );
        assert_ne!(
            content,
            CurtainContent::new(
                bedtime,
                10,
                10,
                &CurtainState {
                    interaction: ShutdownPressed,
                    ..base_state
                },
                0,
            )
        );
        assert_ne!(
            content,
            CurtainContent::new(
                bedtime,
                10,
                10,
                &CurtainState {
                    interaction: ShutdownCountdown { started: 1_000_000 },
                    ..base_state
                },
                1_300_000,
            )
        );
    }

    #[test]
    fn capsule_can_start_normal_rest_until_bedtime_snooze_expires() {
        let past = BedtimePhase::PastBedtime { overdue_secs: 15 };
        let deadline = 10_000_000;
        assert!(bedtime_curtain_due(past, None, None, deadline - 1));
        assert!(!bedtime_curtain_due(
            past,
            Some(deadline),
            None,
            deadline - 1
        ));
        assert!(bedtime_curtain_due(past, Some(deadline), None, deadline));
        assert!(bedtime_curtain_due(
            past,
            Some(deadline),
            None,
            deadline + 1
        ));
        assert!(!bedtime_curtain_due(
            past,
            None,
            Some(deadline),
            deadline - 1
        ));
        assert!(bedtime_curtain_due(past, None, Some(deadline), deadline));
        assert!(!bedtime_curtain_due(
            BedtimePhase::Daytime,
            None,
            None,
            deadline
        ));
        assert!(!bedtime_curtain_due(
            BedtimePhase::Off,
            None,
            None,
            deadline
        ));
    }

    #[test]
    fn shutdown_grace_suppresses_curtain_and_nightfall_veil() {
        let past = BedtimePhase::PastBedtime { overdue_secs: 900 };
        assert!(veil_target_intensity(past, false, false) > 0.16);
        assert_eq!(veil_target_intensity(past, true, false), 0.0);
        assert_eq!(veil_target_intensity(past, false, true), 0.0);

        let grace = Some(50_000_000);
        assert!(in_shutdown_grace(grace, 49_999_999));
        assert!(!in_shutdown_grace(grace, 50_000_000));
        assert!(!in_shutdown_grace(None, 0));
    }

    #[test]
    fn close_ends_normal_rest_but_cannot_dismiss_bedtime_curtain() {
        let close = MSG {
            message: CLOSE,
            ..Default::default()
        };
        assert!(rest_close_requested(&close, true));
        assert!(!rest_close_requested(&close, false));

        let space = MSG {
            message: WM_KEYDOWN,
            wParam: VK_SPACE as usize,
            ..Default::default()
        };
        assert!(rest_close_requested(&space, true));
        assert!(!rest_close_requested(&space, false));
    }

    #[test]
    fn both_overlay_buttons_fit_and_hit_on_their_own_monitor() {
        for (desktop, monitors) in [
            (
                RECT {
                    left: 0,
                    top: 0,
                    right: 3200,
                    bottom: 1924,
                },
                [
                    (
                        RECT {
                            left: 0,
                            top: 0,
                            right: 1920,
                            bottom: 1080,
                        },
                        1.0,
                    ),
                    (
                        RECT {
                            left: 1920,
                            top: 900,
                            right: 3200,
                            bottom: 1924,
                        },
                        1.5,
                    ),
                ],
            ),
            (
                RECT {
                    left: -1280,
                    top: -900,
                    right: 1920,
                    bottom: 1080,
                },
                [
                    (
                        RECT {
                            left: 0,
                            top: 0,
                            right: 1920,
                            bottom: 1080,
                        },
                        1.0,
                    ),
                    (
                        RECT {
                            left: -1280,
                            top: -900,
                            right: 0,
                            bottom: 124,
                        },
                        2.5,
                    ),
                ],
            ),
        ] {
            for (monitor, dpi) in monitors {
                let viewport = OverlayViewport::new(desktop, monitor, dpi);
                let [scale, _, _, _, dx, dy] = viewport.transform();
                if dpi <= 1.5 {
                    assert_eq!(scale, dpi);
                }
                let shutdown_rect = viewport.shutdown_button();
                let snooze_rect = viewport.snooze_button();
                assert!(shutdown_rect.X + shutdown_rect.Width < snooze_rect.X);
                for rect in [viewport.close_button(), shutdown_rect, snooze_rect] {
                    let left = desktop.left as f32 + dx + scale * rect.X;
                    let top = desktop.top as f32 + dy + scale * rect.Y;
                    let right = left + scale * rect.Width;
                    let bottom = top + scale * rect.Height;
                    assert!(left > monitor.left as f32 && right < monitor.right as f32);
                    assert!(top > monitor.top as f32 && bottom < monitor.bottom as f32);
                    let center = POINT {
                        x: ((left + right) * 0.5) as i32,
                        y: ((top + bottom) * 0.5) as i32,
                    };
                    assert!(viewport.hits(rect, center));
                    assert!(!viewport.hits(
                        rect,
                        POINT {
                            x: monitor.right,
                            y: center.y
                        }
                    ));
                }
            }
        }
    }

    #[test]
    fn only_a_continuous_monotonic_hold_confirms() {
        let start = 10_000_000;
        assert!(!snooze_confirmed(Some(start), start + 14_999_999));
        assert!(snooze_confirmed(Some(start), start + 15_000_000));

        let release = start + 13_000_000;
        assert!(!snooze_confirmed(Some(start), release));
        let fill = snooze_progress(0.0, Some(start), release, 0.025);
        let decaying = snooze_progress(fill, None, release + 250_000, 0.025);
        assert!(decaying > 0.0 && decaying < fill);
        assert!(!snooze_confirmed(None, release + 5_000_000));
        assert!(!snooze_confirmed(Some(release), release + 5_000_000));
        assert!(snooze_confirmed(Some(release), release + 15_000_000));
    }

    #[test]
    fn shutdown_countdown_ticks_three_seconds_and_respects_open_guard() {
        let opened = 5_000_000;
        assert!(!curtain_interact_ready(opened, opened + 2_999_999));
        assert!(curtain_interact_ready(opened, opened + 3_000_000));

        let start = 20_000_000;
        assert_eq!(shutdown_countdown_state(None, start), None);
        assert!(!shutdown_confirmed(None, start + 50_000_000));

        let (secs0, ratio0) = shutdown_countdown_state(Some(start), start).unwrap();
        assert_eq!(secs0, 3);
        assert!((ratio0 - 1.0).abs() < 1e-5);

        let (secs1, _) = shutdown_countdown_state(Some(start), start + 10_000_000).unwrap();
        assert_eq!(secs1, 2);

        let (secs2, _) = shutdown_countdown_state(Some(start), start + 20_000_000).unwrap();
        assert_eq!(secs2, 1);

        assert!(!shutdown_confirmed(Some(start), start + 29_999_999));
        assert!(shutdown_confirmed(Some(start), start + 30_000_000));
    }

    #[test]
    fn bedtime_curtain_renders_shutdown_idle_and_countdown_cleanly() {
        let _gdiplus = crate::native::gdi::GdiPlus::start().unwrap();
        let desktop = RECT {
            left: 0,
            top: 0,
            right: 800,
            bottom: 600,
        };
        let viewport = OverlayViewport::new(desktop, desktop, 1.0);
        let surface = Surface::new(800, 600, 1.0);
        surface.set_transform(viewport.transform());
        let overlay = Overlay {
            surface,
            viewport,
            frame: OverlayFrameCache::default(),
        };
        let idle = CurtainContent {
            clock: (23, 15),
            overdue_minutes: 15,
            score: 40,
            snooze_mins: 10,
            hover: false,
            hold_step: 0,
            shutdown_hover: true,
            shutdown_pressed: false,
            shutdown_remaining_secs: 0,
            shutdown_step: 0,
        };
        let paint = |content| {
            App::paint_bedtime_curtain(&overlay, content);
            [
                overlay.viewport.shutdown_button(),
                overlay.viewport.snooze_button(),
            ]
            .map(|rect| pixel_contrast(&overlay.surface, rect.X + 24.0, rect.Y + 12.0))
        };
        let base = paint(idle);
        let pressed = paint(CurtainContent {
            shutdown_pressed: true,
            ..idle
        });
        let countdown = paint(CurtainContent {
            shutdown_remaining_secs: 2,
            shutdown_step: 667,
            ..idle
        });
        let hold = paint(CurtainContent {
            hold_step: 500,
            ..idle
        });
        assert_ne!(pressed[0], base[0]);
        assert_ne!(countdown[0], base[0]);
        assert_ne!(countdown[0], pressed[0]);
        assert_eq!(countdown[1], base[1]);
        assert_eq!(hold[0], base[0]);
        assert_ne!(hold[1], base[1]);
        // At 5% progress the fill has not yet reached the sample on either pill.
        let low = paint(CurtainContent {
            shutdown_remaining_secs: 1,
            shutdown_step: 50,
            ..idle
        });
        assert_ne!(low[0], countdown[0]);
        let early_hold = paint(CurtainContent {
            hold_step: 50,
            ..idle
        });
        assert_ne!(early_hold[1], hold[1]);
    }

    #[test]
    fn suppressed_cues_play_once_in_the_current_stage() {
        let mut previous = 0;
        assert_eq!(bedtime_stage_cue(&mut previous, 1, false), None);
        assert_eq!(previous, 0);
        assert_eq!(
            bedtime_stage_cue(&mut previous, 1, true),
            Some((SoundCue::BedtimeWindDown, MILESTONE_BEDTIME_WINDDOWN))
        );
        assert_eq!(bedtime_stage_cue(&mut previous, 1, true), None);

        assert_eq!(bedtime_stage_cue(&mut previous, 2, false), None);
        assert_eq!(previous, 1);
        assert_eq!(
            bedtime_stage_cue(&mut previous, 2, true),
            Some((SoundCue::BedtimeLastCall, MILESTONE_BEDTIME_LAST_CALL))
        );

        assert_eq!(bedtime_stage_cue(&mut previous, 1, true), None);
        assert!(bedtime_stage_cue(&mut previous, 2, true).is_some());
        assert_eq!(bedtime_stage_cue(&mut previous, 0, false), None);
        assert_eq!(previous, 0);

        assert_eq!(bedtime_stage_cue(&mut previous, 1, false), None);
        assert_eq!(bedtime_stage_cue(&mut previous, 2, false), None);
        assert_eq!(
            bedtime_stage_cue(&mut previous, 2, true),
            Some((SoundCue::BedtimeLastCall, MILESTONE_BEDTIME_LAST_CALL))
        );
    }
}
