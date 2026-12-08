mod gdi;
mod geometry;
mod menu;
mod overlay;
mod widget;

use self::{
    gdi::{GdiPlus, Surface},
    geometry::{Dock, monitor_at},
    menu::{BackgroundError, BedtimeSegment, MenuAction, MenuModel},
    overlay::{CurtainState, Overlay, OverlayFadeOut},
};
use crate::{
    anim::{
        Animator, GOLDEN_FINAL_30_START, GOLDEN_FINALE_START, MILESTONE_GOLDEN_ENTER,
        MILESTONE_GOLDEN_LAST_30S, MILESTONE_GOLDEN_LAST_MIN, MILESTONE_OPTIMAL, MILESTONE_OVERDUE,
    },
    audio::{EffectiveMode, ReminderMode, SoundCue, SoundPlayer},
    autostart,
    bedtime::{BedtimeConfig, BedtimePhase, BedtimeSnapshot, FIRST_SNOOZE_SECS, LocalClock},
    model::{BONUS, LIMIT, Rest, Session, WORK},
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
    let message = format!("{error}\n\n可稍后在右键菜单中点击重试。");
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
    overlay: HWND,
    menu: HWND,
    capsule: Surface,
    aura_surface: Surface,
    veil_surface: Option<Surface>,
    hud_surface: Surface,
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
    bedtime_config: BedtimeConfig,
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
    started: u64,
    last_frame_tick: u64,
    previous_work: u64,
    close_hover: bool,
    hovered: bool,
    aura_shown: bool,
    hud_shown: bool,
    high_fps: bool,
    menu_model: MenuModel,
    menu_last_activity: Option<u64>,
    selected: Option<MenuAction>,
    menu_keyboard_selection: bool,
    hover_segment: Option<ReminderMode>,
    hover_bedtime_seg: Option<BedtimeSegment>,
    autostart: autostart::Worker,
    updater: updater::Worker,
    background_errors: VecDeque<BackgroundError>,
    next_update_check: u64,
    restart_after_exit: Option<PathBuf>,
    reminder_mode: ReminderMode,
    system_muted: bool,
    last_audio_check: u64,
    anim: Animator,
    sound: SoundPlayer,
}

impl App {
    fn effective_mode(&self) -> EffectiveMode {
        self.reminder_mode.resolve(self.system_muted)
    }

    fn refresh_audio_state(&mut self, force: bool) {
        if self.reminder_mode != ReminderMode::Auto && !force {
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
    }

    fn worked(&self) -> u64 {
        now().saturating_sub(self.started) / 10_000_000
    }

    fn reset(&mut self) {
        self.started = now();
        self.previous_work = 0;
        self.anim.reset();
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
        let high = if self.curtain.active {
            overlay_animating
        } else if self.rest.is_some() {
            // Smooth ring + fade-in
            self.overlay_alpha < 1.0
        } else {
            self.anim.needs_high_fps_with_bedtime(
                self.worked(),
                self.hovered,
                overlay_animating,
                self.bedtime_visual(tick_now),
            )
        };
        self.set_timer_rate(high);
    }

    fn tick(&mut self) -> bool {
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

        self.update_bedtime(tick_now, true);

        if self.tick_overlay(tick_now, dt) {
            return true;
        }

        let previous_mode = self.effective_mode();
        self.refresh_audio_state(false);
        if self.popup.is_some() && self.effective_mode() != previous_mode {
            self.draw_menu();
        }
        let worked = self.worked();
        let suppress_work_milestones = matches!(
            self.bedtime.phase,
            BedtimePhase::LastCall { .. } | BedtimePhase::PastBedtime { .. }
        );
        if !suppress_work_milestones {
            for (index, cue, threshold) in [
                (MILESTONE_GOLDEN_ENTER, SoundCue::GoldenEnter, WORK - BONUS),
                (MILESTONE_OPTIMAL, SoundCue::OptimalRest, WORK),
                (
                    MILESTONE_GOLDEN_LAST_MIN,
                    SoundCue::GoldenLastMin,
                    GOLDEN_FINALE_START,
                ),
                (
                    MILESTONE_GOLDEN_LAST_30S,
                    SoundCue::GoldenLast30s,
                    GOLDEN_FINAL_30_START,
                ),
                (MILESTONE_OVERDUE, SoundCue::Overdue, LIMIT),
            ] {
                if self.previous_work < threshold && worked >= threshold {
                    self.refresh_audio_state(true);
                    let mode = self.effective_mode();
                    if mode == EffectiveMode::Sound {
                        self.sound.play(cue);
                    }
                    self.anim.trigger_milestone(index, mode);
                }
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
        match message.message {
            WM_TIMER if window == self.monitor => return Ok(self.tick()),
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
                PostMessageW(window, CANCEL_DRAG, 0, 0);
                0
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
        click_through: bool,
    ) -> Result<Window, String> {
        let mut style = WS_EX_LAYERED
            | WS_EX_TOPMOST
            | if tool {
                WS_EX_TOOLWINDOW
            } else {
                WS_EX_APPWINDOW
            };
        if click_through {
            style |= WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
        }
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
        let monitor = class.window(w!("LullNudge"), null_mut(), !cfg!(debug_assertions), false)?;
        let aura = class.window(w!("LullNudge — 光效"), null_mut(), true, true)?;
        let veil = class.window(w!("LullNudge — 夜幕"), null_mut(), true, true)?;
        let hud = class.window(w!("LullNudge — 状态"), monitor.0, true, true)?;
        let overlay = class.window(w!("LullNudge — 休息"), monitor.0, false, false)?;
        let menu = class.window(
            w!("LullNudge — 菜单"),
            monitor.0,
            !cfg!(debug_assertions),
            false,
        )?;
        let sound = SoundPlayer::spawn();
        let tick = now();
        let bedtime_config = BedtimeConfig::load();
        let bedtime = bedtime_config.evaluate(LocalClock::now());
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
            overlay: overlay.0,
            menu: menu.0,
            capsule: Surface::try_new(14, 160, 1.0)?,
            aura_surface: Surface::try_new(1, 1, 1.0)?,
            veil_surface: None,
            hud_surface: Surface::try_new(1, 1, 1.0)?,
            shade: None,
            popup: None,
            home_position: POINT::default(),
            position: POINT::default(),
            work_area: RECT::default(),
            aura_rect: RECT::default(),
            dock: Dock::load(),
            drag: None,
            right_down: false,
            pending_layout: false,
            desktop: RECT::default(),
            scale: 1.0,
            session: Session::default(),
            rest: None,
            bedtime_config,
            bedtime,
            bedtime_night_id: Some(bedtime.night_id),
            bedtime_prev_stage,
            bedtime_snooze_until: None,
            bedtime_snooze_duration: FIRST_SNOOZE_SECS,
            bedtime_snooze_count: 0,
            bedtime_startup_grace_until,
            curtain: CurtainState::default(),
            veil_shown: false,
            veil_alpha: 0.0,
            veil_presented_alpha: 0,
            overlay_alpha: 0.0,
            overlay_fade_out: None,
            started: tick,
            last_frame_tick: tick,
            previous_work: 0,
            close_hover: false,
            hovered: false,
            aura_shown: false,
            hud_shown: false,
            high_fps: false,
            menu_model: MenuModel::new(bedtime_config, bedtime),
            menu_last_activity: None,
            selected: None,
            menu_keyboard_selection: false,
            hover_segment: None,
            hover_bedtime_seg: None,
            autostart,
            updater,
            background_errors: VecDeque::new(),
            next_update_check: tick + updater::STARTUP_CHECK_DELAY_TICKS,
            restart_after_exit: None,
            reminder_mode: ReminderMode::load(),
            system_muted: crate::audio::is_system_muted(),
            last_audio_check: tick,
            anim: Animator::new(),
            sound,
        };
        app.layout();
        app.autostart.refresh();
        ShowWindow(monitor.0, SW_SHOWNOACTIVATE);
        if SetTimer(monitor.0, 1, 1000, None) == 0 {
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

    #[test]
    fn owned_windows_and_class_are_released_on_early_return() {
        let mut owner_hwnd = null_mut();
        let mut child_hwnd = null_mut();
        let result = (|| -> Result<(), String> {
            let class = WindowClass::register()?;
            let owner = class.window(w!("LullNudge"), null_mut(), true, false)?;
            let child = class.window(w!("LullNudge"), owner.0, true, false)?;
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
    fn embedded_icon_loads_at_all_supplied_sizes() {
        for size in [16, 24, 32, 48, 64, 128, 256] {
            let _icon = Icon::load(size)
                .unwrap_or_else(|error| panic!("Cannot load {size}px application icon: {error}"));
        }
    }
}
