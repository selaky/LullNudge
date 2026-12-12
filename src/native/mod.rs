mod gdi;
mod geometry;
mod menu;
mod overlay;
mod prompt;
mod settings;
mod ui;
mod widget;

use self::{
    gdi::{GdiPlus, Surface},
    geometry::{Dock, monitor_at},
    menu::{BackgroundError, MenuAction, MenuModel},
    overlay::{CurtainState, Overlay, OverlayFadeOut},
    prompt::PromptButton,
    settings::SettingsState,
};
use crate::{
    anim::{
        Animator, MILESTONE_GOLDEN_ENTER, MILESTONE_GOLDEN_LAST_30S, MILESTONE_GOLDEN_LAST_MIN,
        MILESTONE_OPTIMAL, MILESTONE_OVERDUE,
    },
    audio::{SoundCue, SoundPlayer, VisualCueLevel, VisualCueMode},
    autostart,
    bedtime::{BedtimePhase, BedtimeSnapshot, LocalClock},
    config::{AppConfig, FocusConfig},
    model::{Rest, Session},
    presence::{
        self, DisplayPowerGuard, PresenceEvent, PresenceSignal, PresenceState, PresenceTracker,
        SessionNotificationGuard,
    },
    updater,
};
use std::{
    collections::VecDeque,
    ffi::OsStr,
    os::windows::{
        ffi::OsStrExt,
        io::{FromRawHandle, OwnedHandle},
    },
    path::PathBuf,
    ptr::{null, null_mut},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::ValidateRect,
        System::{
            LibraryLoader::GetModuleHandleW, Threading::CreateMutexW,
            WindowsProgramming::QueryUnbiasedInterruptTime,
        },
        UI::{
            HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext},
            WindowsAndMessaging::*,
        },
    },
    core::{BOOL, w},
};

const CLASS: *const u16 = w!("LullNudge.Native.Window");
const LAYOUT: u32 = WM_APP + 1;
const CLOSE: u32 = WM_APP + 2;
const BLUR: u32 = WM_APP + 3;
const CANCEL_DRAG: u32 = WM_APP + 4;
const AUTOSTART_COMPLETED: u32 = WM_APP + 5;
const UPDATE_COMPLETED: u32 = WM_APP + 6;
const SESSION_CHANGE: u32 = WM_APP + 7;
const DISPLAY_POWER: u32 = WM_APP + 8;
const PRESENCE_SAMPLE_MS: u32 = 500;
const PRESENCE_SAMPLE_TICKS: u64 = PRESENCE_SAMPLE_MS as u64 * 10_000;

fn work_milestones(cfg: FocusConfig) -> impl DoubleEndedIterator<Item = (usize, SoundCue, u64)> {
    [
        (
            MILESTONE_GOLDEN_ENTER,
            SoundCue::GoldenEnter,
            cfg.golden_start_secs(),
        ),
        (MILESTONE_OPTIMAL, SoundCue::OptimalRest, cfg.work_secs()),
        (
            MILESTONE_GOLDEN_LAST_MIN,
            SoundCue::GoldenLastMin,
            cfg.golden_finale_start_secs(),
        ),
        (
            MILESTONE_GOLDEN_LAST_30S,
            SoundCue::GoldenLast30s,
            cfg.golden_final_30_start_secs(),
        ),
        (MILESTONE_OVERDUE, SoundCue::Overdue, cfg.limit_secs()),
    ]
    .into_iter()
    .filter(move |&(index, _, threshold)| match index {
        MILESTONE_OVERDUE => true,
        // A one-minute bonus puts the last-minute cue exactly at the optimal rest point.
        MILESTONE_GOLDEN_LAST_MIN => threshold > cfg.work_secs(),
        _ => cfg.bonus_mins > 0,
    })
}

fn crossed_work_milestones(
    cfg: FocusConfig,
    prior: u64,
    worked: u64,
) -> impl DoubleEndedIterator<Item = (usize, SoundCue)> {
    work_milestones(cfg).filter_map(move |(index, cue, threshold)| {
        (prior < threshold && threshold <= worked).then_some((index, cue))
    })
}

struct Drag {
    start: POINT,
    origin: POINT,
    moved: bool,
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
fn win(ok: BOOL) {
    assert!(ok != 0, "Windows: {}", std::io::Error::last_os_error());
}
fn now() -> u64 {
    let mut ticks = 0;
    unsafe {
        win(QueryUnbiasedInterruptTime(&mut ticks));
    }
    ticks
}

pub fn report_error(error: &str) {
    let message = match std::env::var_os("LOCALAPPDATA").filter(|dir| !dir.is_empty()) {
        Some(dir) => {
            let dir = PathBuf::from(dir).join("LullNudge");
            let path = dir.join("error.log");
            let stamp = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
            match std::fs::create_dir_all(&dir)
                .and_then(|_| std::fs::write(&path, format!("{stamp}\n{error}\n")))
            {
                Ok(()) => format!("{error}\n\n错误记录：{}", path.display()),
                Err(e) => format!("{error}\n\n写入错误记录失败：{e}"),
            }
        }
        None => format!("{error}\n\n写入错误记录失败：LOCALAPPDATA 未设置"),
    };
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            w!("LullNudge — 程序发生错误"),
            MB_OK | MB_ICONERROR | MB_SETFOREGROUND,
        );
    }
}

pub(super) fn show_update_error(error: &str) {
    let message = format!("{error}\n\n可稍后在设置中重试。");
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            w!("LullNudge — 更新失败"),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

pub(super) fn show_shutdown_error(error: &str) {
    let message = format!("{error}\n\n可手动通过开始菜单关机，或按住延后继续使用。");
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            w!("LullNudge — 关机失败"),
            MB_OK | MB_ICONWARNING | MB_SETFOREGROUND,
        );
    }
}

struct App {
    monitor: HWND,
    aura: HWND,
    veil: HWND,
    hud: HWND,
    prompt: HWND,
    overlay: HWND,
    menu: HWND,
    settings: HWND,
    capsule: Surface,
    aura_surface: Surface,
    veil_surface: Option<Surface>,
    hud_surface: Surface,
    prompt_surface: Option<Surface>,
    shade: Option<Overlay>,
    popup: Option<Surface>,
    home_position: POINT,
    position: POINT,
    work_area: RECT,
    aura_rect: RECT,
    dock: Dock,
    drag: Option<Drag>,
    right_down: bool,
    pending_layout: bool,
    desktop: RECT,
    scale: f32,
    session: Session,
    rest: Option<(Rest, u64)>,
    config: AppConfig,
    bedtime: BedtimeSnapshot,
    bedtime_night_id: Option<i64>,
    bedtime_prev_stage: u8,
    bedtime_snooze_until: Option<u64>,
    bedtime_snooze_duration: u64,
    bedtime_snooze_count: u32,
    bedtime_startup_grace_until: Option<u64>,
    curtain: CurtainState,
    veil_shown: bool,
    veil_alpha: f32,
    veil_presented_alpha: u8,
    overlay_alpha: f32,
    overlay_fade_out: Option<OverlayFadeOut>,
    presence: PresenceTracker,
    session_locked: bool,
    display_off: bool,
    last_presence_sample: u64,
    last_fullscreen_sample: u64,
    fullscreen_busy: bool,
    last_frame_tick: u64,
    previous_work: u64,
    close_hover: bool,
    hovered: bool,
    aura_shown: bool,
    hud_shown: bool,
    prompt_shown: bool,
    prompt_alpha: f32,
    prompt_hovered: Option<PromptButton>,
    prompt_pressed: Option<PromptButton>,
    high_fps: bool,
    menu_model: MenuModel,
    menu_last_activity: Option<u64>,
    selected: Option<MenuAction>,
    menu_pressed: Option<MenuAction>,
    menu_keyboard_selection: bool,
    settings_state: SettingsState,
    autostart: autostart::Worker,
    updater: updater::Worker,
    background_errors: VecDeque<BackgroundError>,
    next_update_check: u64,
    restart_after_exit: Option<PathBuf>,
    system_muted: bool,
    last_audio_check: u64,
    anim: Animator,
    sound: SoundPlayer,
}

impl App {
    fn apply_config(&mut self, mut next: AppConfig) -> Result<(), String> {
        next.normalize();
        next.save()?;
        let previous = self.config;
        self.config = next;
        let tick_now = now();
        if next.cues != previous.cues {
            self.sound
                .set_config(next.cues.sound_enabled, next.cues.sound_volume);
            self.refresh_audio_state(true);
        }
        if next.focus != previous.focus {
            self.session.clamp_cycle(next.focus);
            self.anim.set_focus_config(next.focus);
            self.presence.set_focus_config(next.focus);
        }
        let presence_changed = next.presence != self.presence.config();
        if presence_changed {
            self.presence.set_config(next.presence, tick_now);
            if self.presence.pending_return(tick_now).is_none() {
                self.hide_prompt();
            }
            self.anim.set_away(self.presence.is_away());
        }
        if next.focus != previous.focus || presence_changed {
            // Start crossing from here, not from the old schedule or rolled-back clock.
            self.previous_work = self.worked();
        }
        if next.bedtime != previous.bedtime {
            self.update_bedtime(tick_now, false);
            self.update_veil(tick_now, 0.0);
        }
        if next.dock != previous.dock {
            self.dock = Dock::from_config(next.dock);
            self.anim.clear_patrol();
            self.layout();
        } else {
            self.render_work_frame(0.0);
        }
        self.update_timer_cadence();
        if self.popup.is_some() {
            self.draw_menu();
        }
        if self.settings_state.shown {
            self.draw_settings(tick_now);
        }
        Ok(())
    }

    fn visual_cue_level(&self) -> VisualCueLevel {
        self.config.cues.visual_cue_mode.resolve(self.system_muted)
    }

    fn refresh_audio_state(&mut self, force: bool) {
        if self.config.cues.visual_cue_mode != VisualCueMode::Auto && !force {
            return;
        }
        let current = now();
        if !force && current.saturating_sub(self.last_audio_check) < 20_000_000 {
            return;
        }
        self.last_audio_check = current;
        self.system_muted = crate::audio::is_system_muted();
    }

    fn set_timer_rate(&mut self, high: bool) {
        if self.high_fps != high {
            self.high_fps = high;
            if high {
                self.last_frame_tick = now();
            }
            unsafe {
                assert_ne!(
                    SetTimer(self.monitor, 1, if high { 25 } else { 1000 }, None),
                    0
                );
            }
        }
    }

    fn layout(&mut self) {
        self.pending_layout = false;
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        let (info, scale) = monitor_at(self.dock.anchor);
        self.scale = scale;
        self.work_area = info.rcWork;
        let rect = self.dock.rect(info.rcWork, scale);
        self.home_position = POINT {
            x: rect.left,
            y: rect.top,
        };
        self.position = self.home_position;
        self.layout_widget(rect);
        self.layout_overlay();
        self.render_work_frame(0.0);
        self.layout_prompt(now());
        self.layout_settings();
    }

    fn worked(&self) -> u64 {
        self.presence.worked_secs(now())
    }

    fn reset(&mut self) {
        self.presence.reset_work(now());
        self.hide_prompt();
        self.previous_work = 0;
        self.anim.reset();
        self.anim.set_away(self.presence.is_away());
        self.render_work_frame(0.0);
        self.update_timer_cadence();
    }

    fn update_timer_cadence(&mut self) {
        let tick_now = now();
        let overlay_animating = if self.overlay_active() {
            self.overlay_alpha < 1.0 || self.curtain.is_animating()
        } else {
            self.overlay_fade_out.is_some() || self.veil_animating(tick_now)
        };
        let high = if self.prompt_shown {
            true
        } else if self.curtain.active {
            overlay_animating
        } else if self.rest.is_some() {
            // Smooth ring + fade-in
            self.overlay_alpha < 1.0
        } else {
            self.settings_is_animating(tick_now)
                || self.anim.needs_high_fps_with_bedtime(
                    self.worked(),
                    self.hovered,
                    overlay_animating,
                    self.bedtime_visual(tick_now),
                )
        };
        self.set_timer_rate(high);
    }

    fn sample_presence_signal(&mut self, tick_now: u64) -> PresenceSignal {
        if tick_now.saturating_sub(self.last_fullscreen_sample) >= PRESENCE_SAMPLE_TICKS {
            self.last_fullscreen_sample = tick_now;
            self.fullscreen_busy = presence::is_fullscreen_busy();
        }
        PresenceSignal {
            now_ticks: tick_now,
            uptime_ms: presence::uptime_ms(),
            idle_secs: presence::idle_seconds(),
            session_locked: self.session_locked,
            display_off: self.display_off,
            fullscreen_busy: self.fullscreen_busy,
        }
    }

    fn update_presence(&mut self, tick_now: u64) {
        self.last_presence_sample = tick_now;
        let signal = self.sample_presence_signal(tick_now);
        let event = self.presence.update(signal);
        self.anim.set_away(self.presence.is_away());
        match event {
            Some(PresenceEvent::IdleNudge { .. }) => {
                if !self.curtain.in_shutdown_grace(tick_now) {
                    self.refresh_audio_state(true);
                    let level = self.visual_cue_level();
                    self.sound.play(SoundCue::IdleNudge);
                    self.anim.trigger_idle_nudge(level);
                }
            }
            Some(PresenceEvent::SilentReset { reset_cycle, .. }) => {
                if reset_cycle {
                    self.session.cycle = 0;
                }
                self.previous_work = 0;
                self.anim.reset();
                if !self.bedtime.phase.is_past() && !self.curtain.in_shutdown_grace(tick_now) {
                    self.anim.trigger_return_shimmer();
                }
            }
            Some(PresenceEvent::StartedAfterRest) => {
                self.previous_work = 0;
                self.anim.reset();
            }
            Some(PresenceEvent::Resumed) => self.previous_work = self.worked(),
            Some(PresenceEvent::ReturnPromptOpened) => {
                self.previous_work = 0;
                // Bedtime gets first chance to settle the return before showing the card.
            }
            Some(
                PresenceEvent::PromptTimedOut { reset_cycle }
                | PresenceEvent::PromptInterrupted { reset_cycle },
            ) => {
                if reset_cycle {
                    self.session.cycle = 0;
                }
                self.hide_prompt();
                self.previous_work = self.worked();
            }
            None => (),
        }
    }

    fn work_milestones_allowed(&self) -> bool {
        !self.presence.is_away()
            && !matches!(
                self.bedtime.phase,
                BedtimePhase::LastCall { .. } | BedtimePhase::PastBedtime { .. }
            )
    }

    fn trigger_work_milestone(&mut self, index: usize, cue: SoundCue) {
        self.refresh_audio_state(true);
        let level = self.visual_cue_level();
        self.sound.play(cue);
        self.anim.trigger_milestone(index, level);
    }

    fn tick(&mut self, force_presence_sample: bool) -> bool {
        let sample_tick = now();
        self.bedtime = self.config.bedtime.evaluate(LocalClock::now());
        if force_presence_sample
            || sample_tick.saturating_sub(self.last_presence_sample) >= PRESENCE_SAMPLE_TICKS
            || self.presence.state() == PresenceState::PendingReturn
        {
            self.update_presence(sample_tick);
        }
        if !self.drain_background_completions() {
            return false;
        }
        let tick_now = now();
        let dt = (tick_now.saturating_sub(self.last_frame_tick) as f32 / 10_000_000.0)
            .clamp(0.001, 0.12);
        self.last_frame_tick = tick_now;

        if !self.curtain.in_shutdown_grace(tick_now) && tick_now >= self.next_update_check {
            self.next_update_check = tick_now + updater::PERIODIC_CHECK_INTERVAL_TICKS;
            self.updater.check(false);
        }

        self.apply_bedtime(tick_now, true);

        if self.curtain.active {
            self.settle_return_for_bedtime(tick_now);
        } else if self.prompt_shown {
            self.prompt_alpha = (self.prompt_alpha + dt / 0.18).min(1.0);
            self.draw_prompt(tick_now);
        } else if !self.curtain.in_shutdown_grace(tick_now)
            && self.presence.state() == PresenceState::PendingReturn
        {
            self.show_prompt(tick_now);
        }

        if self.tick_overlay(tick_now, dt) {
            return true;
        }

        let previous_level = self.visual_cue_level();
        self.refresh_audio_state(false);
        let level_changed = self.visual_cue_level() != previous_level;
        if self.popup.is_some() && level_changed {
            self.draw_menu();
        }
        self.tick_settings(tick_now, dt);
        if self.settings_state.shown && level_changed {
            self.draw_settings(tick_now);
        }
        let worked = self.worked();
        if self.work_milestones_allowed() {
            for (index, cue) in
                crossed_work_milestones(self.config.focus, self.previous_work, worked)
            {
                self.trigger_work_milestone(index, cue);
            }
        }
        self.previous_work = worked;
        self.render_work_frame(dt);
        self.update_timer_cadence();
        // The fading window or shutdown grace may have just ended.
        if !self.dialogs_deferred(tick_now) && !self.background_errors.is_empty() {
            return self.drain_background_completions();
        }
        true
    }

    fn event(&mut self, message: &MSG) -> Result<bool, String> {
        let window = message.hwnd;
        if window == self.menu {
            let x = (message.lParam as u16 as i16) as f32 / self.scale;
            let y = ((message.lParam >> 16) as u16 as i16) as f32 / self.scale;
            return self.menu_event(message, x, y);
        }
        if window == self.overlay {
            self.overlay_event(message);
            return Ok(true);
        }
        if window == self.prompt {
            self.prompt_event(message);
            return Ok(true);
        }
        if window == self.settings {
            self.settings_event(message);
            return Ok(true);
        }
        match message.message {
            WM_TIMER if window == self.monitor => return Ok(self.tick(false)),
            SESSION_CHANGE if window == self.monitor => match message.wParam as u32 {
                WTS_SESSION_LOCK => {
                    self.session_locked = true;
                    self.hide_menu();
                    self.cancel_drag();
                    self.cancel_settings_interaction();
                    return Ok(self.tick(true));
                }
                WTS_SESSION_UNLOCK => {
                    self.session_locked = false;
                    return Ok(self.tick(true));
                }
                _ => (),
            },
            DISPLAY_POWER if window == self.monitor => {
                self.display_off = message.wParam != 0;
                return Ok(self.tick(true));
            }
            AUTOSTART_COMPLETED | UPDATE_COMPLETED if window == self.monitor => {
                return Ok(self.drain_background_completions());
            }
            CLOSE if window == self.monitor => return Ok(false),
            LAYOUT if window == self.monitor => {
                if self.drag.is_some() {
                    self.pending_layout = true;
                } else {
                    self.hide_menu();
                    self.layout();
                }
            }
            _ if window == self.monitor => self.widget_event(message)?,
            _ => (),
        }
        Ok(true)
    }
}

// Window callbacks only enqueue work; application state has one owner in the message loop.
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                PostMessageW(window, CLOSE, 0, 0);
                0
            }
            WM_KILLFOCUS => {
                PostMessageW(window, BLUR, wparam, 0);
                0
            }
            WM_CAPTURECHANGED | WM_CANCELMODE => {
                PostMessageW(window, CANCEL_DRAG, message as usize, 0);
                0
            }
            WM_MOUSEACTIVATE
                if GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_NOACTIVATE != 0 =>
            {
                MA_NOACTIVATE as isize
            }
            WM_WTSSESSION_CHANGE => {
                PostMessageW(window, SESSION_CHANGE, wparam, 0);
                0
            }
            WM_POWERBROADCAST if wparam == PBT_POWERSETTINGCHANGE as usize => {
                // Windows owns the payload; copy the display state before returning.
                if let Some(off) = presence::parse_display_state_lparam(lparam) {
                    PostMessageW(window, DISPLAY_POWER, off as usize, 0);
                }
                1
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
                PostMessageW(window, LAYOUT, 0, 0);
                0
            }
            WM_PAINT => {
                ValidateRect(window, null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_SYSCOMMAND
                if wparam as u32 & 0xfff0 == SC_MINIMIZE
                    || wparam as u32 & 0xfff0 == SC_MAXIMIZE =>
            {
                0
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

struct Window(HWND);

impl Drop for Window {
    fn drop(&mut self) {
        // DestroyWindow also removes timers associated with this HWND.
        unsafe { DestroyWindow(self.0) };
    }
}

struct Icon(HICON);

impl Icon {
    fn load(size: i32) -> Result<Self, String> {
        let icon = unsafe {
            LoadImageW(
                GetModuleHandleW(null()),
                1 as *const u16,
                IMAGE_ICON,
                size,
                size,
                if size == 0 { LR_DEFAULTSIZE } else { 0 },
            )
        };
        if icon.is_null() {
            return Err(format!("LoadImageW: {}", std::io::Error::last_os_error()));
        }
        Ok(Self(icon))
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        unsafe { DestroyIcon(self.0) };
    }
}

struct WindowClass {
    // The registered class borrows the icon until UnregisterClassW.
    _icon: Icon,
    instance: HINSTANCE,
}

impl WindowClass {
    fn register() -> Result<Self, String> {
        let icon = Icon::load(0)?;
        let instance = unsafe { GetModuleHandleW(null()) };
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: icon.0,
            lpszClassName: CLASS,
            hCursor: unsafe { LoadCursorW(null_mut(), IDC_ARROW) },
            ..Default::default()
        };
        if unsafe { RegisterClassW(&class) } == 0 {
            return Err(format!(
                "RegisterClassW: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Self {
            _icon: icon,
            instance,
        })
    }

    fn window(
        &self,
        title: *const u16,
        owner: HWND,
        tool: bool,
        interaction_style: u32,
    ) -> Result<Window, String> {
        self.create_window(title, owner, tool, true, interaction_style)
    }

    fn settings_window(&self, title: *const u16) -> Result<Window, String> {
        self.create_window(title, null_mut(), false, false, 0)
    }

    fn create_window(
        &self,
        title: *const u16,
        owner: HWND,
        tool: bool,
        topmost: bool,
        interaction_style: u32,
    ) -> Result<Window, String> {
        let style = WS_EX_LAYERED
            | if topmost { WS_EX_TOPMOST } else { 0 }
            | interaction_style
            | if tool {
                WS_EX_TOOLWINDOW
            } else {
                WS_EX_APPWINDOW
            };
        let window = unsafe {
            CreateWindowExW(
                style,
                CLASS,
                title,
                WS_POPUP,
                0,
                0,
                1,
                1,
                owner,
                null_mut(),
                self.instance,
                null(),
            )
        };
        if window.is_null() {
            return Err(format!(
                "CreateWindowExW: {}",
                std::io::Error::last_os_error()
            ));
        }
        Ok(Window(window))
    }
}

impl Drop for WindowClass {
    fn drop(&mut self) {
        unsafe { UnregisterClassW(CLASS, self.instance) };
    }
}

fn acquire_instance_mutex(relaunched: bool) -> Result<Option<OwnedHandle>, String> {
    let attempts = if relaunched { 25 } else { 1 };
    for attempt in 0..attempts {
        unsafe {
            let mutex = CreateMutexW(null(), 0, w!("Local\\LullNudge.Native"));
            if mutex.is_null() {
                return Err(std::io::Error::last_os_error().to_string());
            }
            let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
            let handle = OwnedHandle::from_raw_handle(mutex);
            if !already_running {
                return Ok(Some(handle));
            }
            drop(handle);
        }
        if attempt + 1 < attempts {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    Ok(None)
}

pub fn run() -> Result<(), String> {
    let relaunched = std::env::args_os().any(|arg| arg == "--updated");
    let Some(instance_mutex) = acquire_instance_mutex(relaunched)? else {
        return Ok(());
    };
    let restart_exe = run_session()?;
    // Release the single-instance mutex before launching the updated executable.
    drop(instance_mutex);
    if let Some(exe) = restart_exe {
        std::process::Command::new(&exe)
            .arg("--updated")
            .spawn()
            .map_err(|e| format!("更新已完成，但重新启动失败：{e}"))?;
    }
    Ok(())
}

fn run_session() -> Result<Option<PathBuf>, String> {
    unsafe {
        if SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        // Declare owners before App so its surfaces and borrowed window handles expire first.
        let _gdiplus = GdiPlus::start()?;
        let class = WindowClass::register()?;
        // Debug builds expose a taskbar window so desktop automation can inspect the narrow capsule.
        let monitor = class.window(w!("LullNudge"), null_mut(), !cfg!(debug_assertions), 0)?;
        let _session_notifications = SessionNotificationGuard::register(monitor.0).ok();
        let _display_power = DisplayPowerGuard::register(monitor.0).ok();
        let click_through = WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        let aura = class.window(w!("LullNudge — 光效"), null_mut(), true, click_through)?;
        let veil = class.window(w!("LullNudge — 夜幕"), null_mut(), true, click_through)?;
        let hud = class.window(w!("LullNudge — 状态"), monitor.0, true, click_through)?;
        let prompt = class.window(
            w!("LullNudge — 归来确认"),
            monitor.0,
            true,
            WS_EX_NOACTIVATE,
        )?;
        let overlay = class.window(w!("LullNudge — 休息"), monitor.0, false, 0)?;
        let menu = class.window(
            w!("LullNudge — 菜单"),
            monitor.0,
            !cfg!(debug_assertions),
            0,
        )?;
        let settings = class.settings_window(w!("LullNudge — 设置"))?;
        let config = AppConfig::load();
        let sound = SoundPlayer::spawn();
        sound.set_config(config.cues.sound_enabled, config.cues.sound_volume);
        let mut anim = Animator::new();
        anim.set_focus_config(config.focus);
        let tick = now();
        let bedtime = config.bedtime.evaluate(LocalClock::now());
        let notify_hwnd = monitor.0 as usize;
        let autostart = autostart::Worker::start(move || {
            PostMessageW(notify_hwnd as HWND, AUTOSTART_COMPLETED, 0, 0);
        });
        let updater = updater::Worker::start(move || {
            PostMessageW(notify_hwnd as HWND, UPDATE_COMPLETED, 0, 0);
        });
        let bedtime_prev_stage = App::bedtime_stage_code(bedtime.phase);
        let bedtime_startup_grace_until = if bedtime.phase.is_past() {
            Some(tick + 3 * 10_000_000)
        } else {
            None
        };
        let mut app = App {
            monitor: monitor.0,
            aura: aura.0,
            veil: veil.0,
            hud: hud.0,
            prompt: prompt.0,
            overlay: overlay.0,
            menu: menu.0,
            settings: settings.0,
            capsule: Surface::try_new(14, 160, 1.0)?,
            aura_surface: Surface::try_new(1, 1, 1.0)?,
            veil_surface: None,
            hud_surface: Surface::try_new(1, 1, 1.0)?,
            prompt_surface: None,
            shade: None,
            popup: None,
            home_position: POINT::default(),
            position: POINT::default(),
            work_area: RECT::default(),
            aura_rect: RECT::default(),
            dock: Dock::from_config(config.dock),
            drag: None,
            right_down: false,
            pending_layout: false,
            desktop: RECT::default(),
            scale: 1.0,
            session: Session::default(),
            rest: None,
            config,
            bedtime,
            bedtime_night_id: Some(bedtime.night_id),
            bedtime_prev_stage,
            bedtime_snooze_until: None,
            bedtime_snooze_duration: config.bedtime.snooze_duration_secs(0),
            bedtime_snooze_count: 0,
            bedtime_startup_grace_until,
            curtain: CurtainState::default(),
            veil_shown: false,
            veil_alpha: 0.0,
            veil_presented_alpha: 0,
            overlay_alpha: 0.0,
            overlay_fade_out: None,
            presence: PresenceTracker::new(config.presence, config.focus, tick),
            session_locked: false,
            display_off: false,
            last_presence_sample: tick,
            last_fullscreen_sample: tick,
            fullscreen_busy: presence::is_fullscreen_busy(),
            last_frame_tick: tick,
            previous_work: 0,
            close_hover: false,
            hovered: false,
            aura_shown: false,
            hud_shown: false,
            prompt_shown: false,
            prompt_alpha: 0.0,
            prompt_hovered: None,
            prompt_pressed: None,
            high_fps: false,
            menu_model: MenuModel::new(config.bedtime, bedtime, updater.state()),
            menu_last_activity: None,
            selected: None,
            menu_pressed: None,
            menu_keyboard_selection: false,
            settings_state: SettingsState::default(),
            autostart,
            updater,
            background_errors: VecDeque::new(),
            next_update_check: tick + updater::STARTUP_CHECK_DELAY_TICKS,
            restart_after_exit: None,
            system_muted: crate::audio::is_system_muted(),
            last_audio_check: tick,
            anim,
            sound,
        };
        app.update_presence(now());
        app.layout();
        app.autostart.refresh();
        ShowWindow(monitor.0, SW_SHOWNOACTIVATE);
        if SetTimer(monitor.0, 1, PRESENCE_SAMPLE_MS, None) == 0 {
            return Err(std::io::Error::last_os_error().to_string());
        }
        app.update_timer_cadence();
        app.updater.cleanup_after_startup();
        let mut message = MSG::default();
        loop {
            let status = GetMessageW(&mut message, null_mut(), 0, 0);
            if status == -1 {
                return Err(std::io::Error::last_os_error().to_string());
            }
            if status == 0 {
                return Ok(app.restart_after_exit.take());
            }
            match app.event(&message) {
                Ok(false) => return Ok(app.restart_after_exit.take()),
                Ok(true) => (),
                Err(error) => {
                    report_error(&error);
                    if !app.drain_background_completions() {
                        return Ok(app.restart_after_exit.take());
                    }
                }
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::System::SystemServices::{
        GUID_CONSOLE_DISPLAY_STATE, PowerMonitorDim, PowerMonitorOff, PowerMonitorOn,
    };
    use windows_sys::core::GUID;

    static WINDOW_CLASS_TEST: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn owned_windows_and_class_are_released_on_early_return() {
        let _serial = WINDOW_CLASS_TEST.lock().unwrap();
        let mut owner_hwnd = null_mut();
        let mut child_hwnd = null_mut();
        let result = (|| -> Result<(), String> {
            let class = WindowClass::register()?;
            let owner = class.window(w!("LullNudge"), null_mut(), true, 0)?;
            let child = class.window(w!("LullNudge"), owner.0, true, 0)?;
            owner_hwnd = owner.0;
            child_hwnd = child.0;
            Err("early return".to_owned())
        })();

        assert_eq!(result.unwrap_err(), "early return");
        assert_eq!(unsafe { IsWindow(owner_hwnd) }, 0);
        assert_eq!(unsafe { IsWindow(child_hwnd) }, 0);
        let _class = WindowClass::register().unwrap();
    }

    #[test]
    fn return_card_delivers_clicks_without_activation() {
        let _serial = WINDOW_CLASS_TEST.lock().unwrap();
        let class = WindowClass::register().unwrap();
        let owner = class.window(w!("LullNudge"), null_mut(), true, 0).unwrap();
        let prompt = class
            .window(w!("LullNudge — 归来确认"), owner.0, true, WS_EX_NOACTIVATE)
            .unwrap();
        let required = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        unsafe {
            assert_eq!(GetWindow(prompt.0, GW_OWNER), owner.0);
            let style = GetWindowLongW(prompt.0, GWL_EXSTYLE) as u32;
            assert_eq!(style & (required | WS_EX_TRANSPARENT), required);
            assert_eq!(
                SendMessageW(prompt.0, WM_MOUSEACTIVATE, owner.0 as usize, 0),
                MA_NOACTIVATE as isize
            );
        }
    }

    #[test]
    fn window_proc_enqueues_session_and_copies_display_state() {
        #[repr(C)]
        struct DisplaySetting {
            setting: GUID,
            len: u32,
            state: i32,
        }
        let _serial = WINDOW_CLASS_TEST.lock().unwrap();
        let class = WindowClass::register().unwrap();
        let owner = class.window(w!("LullNudge"), null_mut(), true, 0).unwrap();
        let mut posted = MSG::default();
        unsafe {
            for action in [WTS_SESSION_LOCK, WTS_SESSION_UNLOCK] {
                SendMessageW(owner.0, WM_WTSSESSION_CHANGE, action as usize, 0);
                assert_ne!(
                    PeekMessageW(
                        &mut posted,
                        owner.0,
                        SESSION_CHANGE,
                        SESSION_CHANGE,
                        PM_REMOVE
                    ),
                    0
                );
                assert_eq!((posted.wParam, posted.lParam), (action as usize, 0));
            }
            for (state, off) in [
                (PowerMonitorOff, 1),
                (PowerMonitorDim, 0),
                (PowerMonitorOn, 0),
            ] {
                {
                    let setting = DisplaySetting {
                        setting: GUID_CONSOLE_DISPLAY_STATE,
                        len: 4,
                        state,
                    };
                    SendMessageW(
                        owner.0,
                        WM_POWERBROADCAST,
                        PBT_POWERSETTINGCHANGE as usize,
                        &raw const setting as isize,
                    );
                }
                assert_ne!(
                    PeekMessageW(
                        &mut posted,
                        owner.0,
                        DISPLAY_POWER,
                        DISPLAY_POWER,
                        PM_REMOVE
                    ),
                    0
                );
                assert_eq!((posted.wParam, posted.lParam), (off, 0));
            }
        }
    }

    #[test]
    fn milestones_skip_disabled_or_coincident_golden_cues() {
        let mut cfg = FocusConfig {
            work_mins: 10,
            bonus_mins: 0,
            ..Default::default()
        };
        let cues = |cfg, from, to| {
            crossed_work_milestones(cfg, from, to)
                .map(|(_, cue)| cue)
                .collect::<Vec<_>>()
        };
        assert!(cues(cfg, 0, 599).is_empty());
        assert_eq!(cues(cfg, 0, 999), [SoundCue::Overdue]);
        cfg.bonus_mins = 1;
        assert_eq!(
            cues(cfg, 539, 660),
            [
                SoundCue::GoldenEnter,
                SoundCue::OptimalRest,
                SoundCue::GoldenLast30s,
                SoundCue::Overdue
            ]
        );
        assert!(cues(cfg, 660, 661).is_empty());
    }

    #[test]
    fn stayed_selects_only_the_highest_crossed_work_milestone() {
        use crate::model::{BONUS, LIMIT, WORK};
        let highest = |prior, worked| {
            crossed_work_milestones(FocusConfig::default(), prior, worked)
                .next_back()
                .map(|(index, _)| index)
        };
        assert_eq!(highest(0, WORK - BONUS - 1), None);
        assert_eq!(highest(0, WORK), Some(MILESTONE_OPTIMAL));
        assert_eq!(highest(WORK, LIMIT - 30), Some(MILESTONE_GOLDEN_LAST_30S));
        assert_eq!(highest(0, LIMIT), Some(MILESTONE_OVERDUE));
        assert_eq!(highest(LIMIT, LIMIT + 1), None);
    }

    #[test]
    fn embedded_icon_loads_at_all_supplied_sizes() {
        for size in [16, 24, 32, 48, 64, 128, 256] {
            let _icon = Icon::load(size)
                .unwrap_or_else(|error| panic!("Cannot load {size}px application icon: {error}"));
        }
    }
}
