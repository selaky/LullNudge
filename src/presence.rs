use crate::config::FocusConfig;
use std::io;
use windows_sys::{
    Win32::{
        Foundation::HWND,
        System::{
            Power::{
                HPOWERNOTIFY, POWERBROADCAST_SETTING, RegisterPowerSettingNotification,
                UnregisterPowerSettingNotification,
            },
            RemoteDesktop::{
                NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
                WTSUnRegisterSessionNotification,
            },
            SystemInformation::{GetTickCount, GetTickCount64},
            SystemServices::{
                GUID_CONSOLE_DISPLAY_STATE, PowerMonitorDim as POWER_MONITOR_DIM,
                PowerMonitorOff as POWER_MONITOR_OFF, PowerMonitorOn as POWER_MONITOR_ON,
            },
        },
        UI::{
            Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO},
            Shell::{
                QUNS_BUSY, QUNS_PRESENTATION_MODE, QUNS_RUNNING_D3D_FULL_SCREEN,
                SHQueryUserNotificationState,
            },
            WindowsAndMessaging::DEVICE_NOTIFY_WINDOW_HANDLE,
        },
    },
    core::GUID,
};

const TICKS_PER_SEC: u64 = 10_000_000;
const TICKS_PER_MS: u64 = TICKS_PER_SEC / 1_000;
const SLEEP_GAP_TICKS: u64 = 5 * TICKS_PER_SEC;
const PROMPT_TIMEOUT_TICKS: u64 = RETURN_PROMPT_TIMEOUT_SECS * TICKS_PER_SEC;

pub const RETURN_PROMPT_TIMEOUT_SECS: u64 = 30;
pub const IDLE_NUDGE_NORMAL_SECS: [u64; 2] = [10 * 60, 20 * 60];
pub const IDLE_NUDGE_URGENT_SECS: [u64; 2] = [5 * 60, 15 * 60];
pub const POST_REST_IDLE_SECS: u64 = 30;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
#[repr(u32)]
pub enum AwayMode {
    #[default]
    Auto = 0,
    LockOnly = 1,
    Off = 2,
}

impl AwayMode {
    pub fn from_u32(value: u32) -> Option<Self> {
        match value {
            0 => Some(Self::Auto),
            1 => Some(Self::LockOnly),
            2 => Some(Self::Off),
            _ => None,
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Auto => Self::LockOnly,
            Self::LockOnly => Self::Off,
            Self::Off => Self::Auto,
        }
    }

    pub fn prev(self) -> Self {
        match self {
            Self::Auto => Self::Off,
            Self::LockOnly => Self::Auto,
            Self::Off => Self::LockOnly,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct PresenceConfig {
    pub mode: AwayMode,
    pub idle_pause_mins: u32,
    pub cycle_reset_mins: u32,
    pub idle_nudge_enabled: bool,
}

impl Default for PresenceConfig {
    fn default() -> Self {
        Self {
            mode: AwayMode::Auto,
            idle_pause_mins: 3,
            cycle_reset_mins: 10,
            idle_nudge_enabled: true,
        }
    }
}

impl PresenceConfig {
    pub fn idle_pause_secs(self) -> u64 {
        u64::from(self.idle_pause_mins) * 60
    }

    pub fn cycle_reset_secs(self) -> u64 {
        u64::from(self.cycle_reset_mins) * 60
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PresenceSignal {
    /// Unbiased interrupt time in 100 ns ticks, excluding sleep.
    pub now_ticks: u64,
    /// System uptime in milliseconds, including sleep.
    pub uptime_ms: u64,
    pub idle_secs: u64,
    pub idle_unavailable: bool,
    pub session_locked: bool,
    pub display_off: bool,
    pub fullscreen_busy: bool,
}

impl PresenceSignal {
    fn elapsed(self, previous: Option<Self>) -> (u64, u64) {
        let Some(previous) = previous else {
            return (0, 0);
        };
        let awake_ticks = self.now_ticks.saturating_sub(previous.now_ticks);
        let uptime_ticks = self
            .uptime_ms
            .saturating_sub(previous.uptime_ms)
            .saturating_mul(TICKS_PER_MS);
        let gap = uptime_ticks.saturating_sub(awake_ticks);
        let sleep_ticks = if gap >= SLEEP_GAP_TICKS { gap } else { 0 };
        (awake_ticks, sleep_ticks)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenceState {
    Active,
    SuspectedAway {
        since_ticks: u64,
        idle_secs: u64,
        prior_work_secs: u64,
        nudges_sent: usize,
    },
    ConfirmedAway {
        since_ticks: u64,
        away_secs: u64,
        prior_work_secs: u64,
    },
    WaitingAfterRest,
    PendingReturn,
    Resting,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresenceEvent {
    IdleNudge { idle_secs: u64, nudge_index: usize },
    StartedAfterRest,
    Resumed,
    SilentReset { away_secs: u64, reset_cycle: bool },
    ReturnPromptOpened,
    PromptTimedOut { reset_cycle: bool },
    PromptInterrupted { reset_cycle: bool },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReturnResolution {
    NoPendingReturn,
    ConfirmedLeft { reset_cycle: bool },
    ConfirmedStayed,
}

#[derive(Clone, Copy, Debug)]
struct ReturnPrompt {
    idle_ticks: u64,
    prior_work_ticks: u64,
    returned_at_ticks: u64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ReturnPromptSnapshot {
    pub idle_secs: u64,
    pub prior_work_secs: u64,
    pub returned_at_ticks: u64,
    pub elapsed_since_return_secs: u64,
    pub remaining_timeout_secs: u64,
    pub progress: f32,
}

#[derive(Clone, Copy, Debug)]
struct AwaySpan {
    since_ticks: u64,
    duration_ticks: u64,
}

impl AwaySpan {
    fn advance(&mut self, ticks: u64) {
        self.duration_ticks = self.duration_ticks.saturating_add(ticks);
    }

    fn secs(self) -> u64 {
        self.duration_ticks / TICKS_PER_SEC
    }
}

#[derive(Clone, Copy, Debug)]
enum State {
    Active,
    SuspectedAway {
        span: AwaySpan,
        prior_work_ticks: u64,
        nudges_sent: usize,
    },
    ConfirmedAway {
        span: AwaySpan,
        prior_work_ticks: u64,
    },
    WaitingAfterRest,
    PendingReturn(ReturnPrompt),
    Resting,
}

pub struct PresenceTracker {
    config: PresenceConfig,
    focus: FocusConfig,
    state: State,
    // Keep the active clock intact so "stayed" or a mode change can undo the rollback.
    work_anchor_ticks: u64,
    work_base_ticks: u64,
    idle_floor_secs: u64,
    previous: Option<PresenceSignal>,
    last_valid_idle_secs: Option<u64>,
    rest_pending_sleep: bool,
}

impl PresenceTracker {
    /// Send the first sample at startup to establish the baseline for sleep detection.
    pub fn new(config: PresenceConfig, focus: FocusConfig, now_ticks: u64) -> Self {
        Self {
            config,
            focus,
            state: State::Active,
            work_anchor_ticks: now_ticks,
            work_base_ticks: 0,
            idle_floor_secs: 0,
            previous: None,
            last_valid_idle_secs: None,
            rest_pending_sleep: false,
        }
    }

    pub fn config(&self) -> PresenceConfig {
        self.config
    }

    pub fn set_config(&mut self, config: PresenceConfig, now_ticks: u64) {
        self.config = config;
        match (config.mode, self.state) {
            (AwayMode::Off, State::Active | State::Resting) => {}
            (AwayMode::Off, _) => self.start_work(now_ticks, self.worked_ticks(now_ticks)),
            (AwayMode::LockOnly, State::SuspectedAway { .. }) => self.state = State::Active,
            (AwayMode::Auto, State::SuspectedAway { span, .. })
                if span.secs() < config.idle_pause_secs() =>
            {
                self.state = State::Active;
            }
            _ => {}
        }
    }

    pub fn set_focus_config(&mut self, focus: FocusConfig) {
        self.focus = focus;
    }

    pub fn state(&self) -> PresenceState {
        match self.state {
            State::Active => PresenceState::Active,
            State::SuspectedAway {
                span,
                prior_work_ticks,
                nudges_sent,
            } => PresenceState::SuspectedAway {
                since_ticks: span.since_ticks,
                idle_secs: span.secs(),
                prior_work_secs: prior_work_ticks / TICKS_PER_SEC,
                nudges_sent,
            },
            State::ConfirmedAway {
                span,
                prior_work_ticks,
            } => PresenceState::ConfirmedAway {
                since_ticks: span.since_ticks,
                away_secs: span.secs(),
                prior_work_secs: prior_work_ticks / TICKS_PER_SEC,
            },
            State::WaitingAfterRest => PresenceState::WaitingAfterRest,
            State::PendingReturn(_) => PresenceState::PendingReturn,
            State::Resting => PresenceState::Resting,
        }
    }

    pub fn is_away(&self) -> bool {
        matches!(
            self.state,
            State::SuspectedAway { .. } | State::ConfirmedAway { .. } | State::WaitingAfterRest
        )
    }

    pub fn worked_secs(&self, now_ticks: u64) -> u64 {
        self.worked_ticks(now_ticks) / TICKS_PER_SEC
    }

    fn worked_ticks(&self, now_ticks: u64) -> u64 {
        match self.state {
            State::Active => self
                .work_base_ticks
                .saturating_add(now_ticks.saturating_sub(self.work_anchor_ticks)),
            State::SuspectedAway {
                prior_work_ticks, ..
            }
            | State::ConfirmedAway {
                prior_work_ticks, ..
            } => prior_work_ticks,
            State::PendingReturn(prompt) => now_ticks.saturating_sub(prompt.returned_at_ticks),
            State::WaitingAfterRest | State::Resting => 0,
        }
    }

    fn start_work(&mut self, now_ticks: u64, worked_ticks: u64) {
        self.state = State::Active;
        self.work_anchor_ticks = now_ticks;
        self.work_base_ticks = worked_ticks;
        self.idle_floor_secs = 0;
    }

    pub fn reset_work(&mut self, now_ticks: u64) {
        if !matches!(self.state, State::Resting) {
            self.start_work(now_ticks, 0);
        }
    }

    pub fn begin_rest(&mut self) {
        self.state = State::Resting;
        self.idle_floor_secs = 0;
        self.rest_pending_sleep = false;
    }

    pub fn finish_rest(&mut self, signal: PresenceSignal) {
        self.idle_floor_secs = 0;
        let pending_sleep = std::mem::take(&mut self.rest_pending_sleep);
        let (_, sleep_ticks) = signal.elapsed(self.previous.replace(signal));
        if !signal.idle_unavailable {
            self.last_valid_idle_secs = Some(signal.idle_secs);
        }
        let woke = sleep_ticks != 0 || pending_sleep;
        if (self.config.mode != AwayMode::Off && (self.strong_signal(signal, sleep_ticks) || woke))
            || (self.config.mode == AwayMode::Auto
                && !signal.idle_unavailable
                && signal.idle_secs >= POST_REST_IDLE_SECS)
        {
            self.state = State::WaitingAfterRest;
        } else {
            self.start_work(signal.now_ticks, 0);
        }
    }

    pub fn pending_return(&self, now_ticks: u64) -> Option<ReturnPromptSnapshot> {
        let State::PendingReturn(prompt) = self.state else {
            return None;
        };
        let elapsed = now_ticks.saturating_sub(prompt.returned_at_ticks);
        let remaining = PROMPT_TIMEOUT_TICKS.saturating_sub(elapsed);
        Some(ReturnPromptSnapshot {
            idle_secs: prompt.idle_ticks / TICKS_PER_SEC,
            prior_work_secs: prompt.prior_work_ticks / TICKS_PER_SEC,
            returned_at_ticks: prompt.returned_at_ticks,
            elapsed_since_return_secs: elapsed / TICKS_PER_SEC,
            remaining_timeout_secs: remaining.div_ceil(TICKS_PER_SEC),
            progress: remaining as f32 / PROMPT_TIMEOUT_TICKS as f32,
        })
    }

    pub fn resolve_return_left(&mut self, now_ticks: u64) -> ReturnResolution {
        let State::PendingReturn(prompt) = self.state else {
            return ReturnResolution::NoPendingReturn;
        };
        let reset_cycle = self.confirm_left(now_ticks, prompt);
        ReturnResolution::ConfirmedLeft { reset_cycle }
    }

    fn confirm_left(&mut self, now_ticks: u64, prompt: ReturnPrompt) -> bool {
        self.start_work(
            now_ticks,
            now_ticks.saturating_sub(prompt.returned_at_ticks),
        );
        prompt.idle_ticks / TICKS_PER_SEC >= self.config.cycle_reset_secs()
    }

    pub fn resolve_return_stayed(&mut self, now_ticks: u64) -> ReturnResolution {
        let State::PendingReturn(prompt) = self.state else {
            return ReturnResolution::NoPendingReturn;
        };
        if now_ticks.saturating_sub(prompt.returned_at_ticks) >= PROMPT_TIMEOUT_TICKS {
            return self.resolve_return_left(now_ticks);
        }
        // The OS idle span can predate startup or the last rest. Resume the original
        // clock rather than adding the observed span back as work.
        self.state = State::Active;
        self.idle_floor_secs = 0;
        ReturnResolution::ConfirmedStayed
    }

    fn strong_signal(&self, signal: PresenceSignal, sleep_ticks: u64) -> bool {
        self.config.mode != AwayMode::Off
            && (signal.session_locked
                || sleep_ticks != 0
                || (self.config.mode == AwayMode::Auto && signal.display_off))
    }

    /// Incorporates one sample and emits at most one event. Nudge indices are zero-based.
    pub fn update(&mut self, signal: PresenceSignal) -> Option<PresenceEvent> {
        let previous = self.previous.replace(signal);
        let prev_valid_idle = self.last_valid_idle_secs;
        if !signal.idle_unavailable {
            self.last_valid_idle_secs = Some(signal.idle_secs);
        }
        let (awake_ticks, sleep_ticks) = signal.elapsed(previous);
        let input_resumed = !signal.idle_unavailable
            && (signal.idle_secs < 5 || prev_valid_idle.is_some_and(|prev| signal.idle_secs < prev));
        if matches!(self.state, State::Resting) {
            if sleep_ticks != 0 {
                self.rest_pending_sleep = true;
            } else if input_resumed {
                self.rest_pending_sleep = false;
            }
            return None;
        }
        if self.config.mode == AwayMode::Off {
            return None;
        }

        let elapsed_ticks = awake_ticks.saturating_add(sleep_ticks);
        let strong = self.strong_signal(signal, sleep_ticks);
        let now = signal.now_ticks;
        let effective_idle_secs = if signal.idle_unavailable {
            0
        } else {
            if signal.fullscreen_busy {
                self.idle_floor_secs = signal.idle_secs;
            } else if input_resumed || signal.idle_secs < self.idle_floor_secs {
                self.idle_floor_secs = 0;
            }
            signal.idle_secs.saturating_sub(self.idle_floor_secs)
        };
        let effective_idle_ticks = effective_idle_secs.saturating_mul(TICKS_PER_SEC);

        match self.state {
            State::Active if strong => {
                self.enter_confirmed(signal, sleep_ticks, previous);
            }
            State::Active
                if self.config.mode == AwayMode::Auto
                    && !signal.fullscreen_busy
                    && effective_idle_secs >= self.config.idle_pause_secs() =>
            {
                self.state = State::SuspectedAway {
                    span: AwaySpan {
                        since_ticks: now.saturating_sub(effective_idle_ticks),
                        duration_ticks: effective_idle_ticks,
                    },
                    prior_work_ticks: self.worked_ticks(now).saturating_sub(effective_idle_ticks),
                    nudges_sent: 0,
                };
            }
            State::SuspectedAway {
                mut span,
                prior_work_ticks,
                nudges_sent,
            } => {
                span.advance(elapsed_ticks);
                span.duration_ticks = span.duration_ticks.max(effective_idle_ticks);
                if strong {
                    self.state = State::ConfirmedAway {
                        span,
                        prior_work_ticks,
                    };
                } else if input_resumed {
                    self.state = State::PendingReturn(ReturnPrompt {
                        idle_ticks: span.duration_ticks,
                        prior_work_ticks,
                        returned_at_ticks: now,
                    });
                    return Some(PresenceEvent::ReturnPromptOpened);
                } else {
                    self.state = State::SuspectedAway {
                        span,
                        prior_work_ticks,
                        nudges_sent,
                    };
                }
            }
            State::ConfirmedAway {
                mut span,
                prior_work_ticks,
            } => {
                span.advance(elapsed_ticks);
                if strong || !input_resumed {
                    self.state = State::ConfirmedAway {
                        span,
                        prior_work_ticks,
                    };
                } else if span.secs() < self.config.idle_pause_secs() {
                    self.start_work(now, prior_work_ticks);
                    return Some(PresenceEvent::Resumed);
                } else {
                    self.start_work(now, 0);
                    return Some(PresenceEvent::SilentReset {
                        away_secs: span.secs(),
                        reset_cycle: span.secs() >= self.config.cycle_reset_secs(),
                    });
                }
            }
            State::WaitingAfterRest if !strong && input_resumed => {
                self.start_work(now, 0);
                return Some(PresenceEvent::StartedAfterRest);
            }
            State::PendingReturn(prompt) if strong => {
                let reset_cycle = self.confirm_left(now, prompt);
                self.enter_confirmed(signal, sleep_ticks, previous);
                return Some(PresenceEvent::PromptInterrupted { reset_cycle });
            }
            State::PendingReturn(prompt)
                if now.saturating_sub(prompt.returned_at_ticks) >= PROMPT_TIMEOUT_TICKS =>
            {
                let reset_cycle = self.confirm_left(now, prompt);
                return Some(PresenceEvent::PromptTimedOut { reset_cycle });
            }
            _ => {}
        }
        if signal.fullscreen_busy || signal.idle_unavailable {
            return None;
        }
        self.maybe_nudge()
    }

    fn enter_confirmed(
        &mut self,
        signal: PresenceSignal,
        sleep_ticks: u64,
        previous: Option<PresenceSignal>,
    ) {
        let now = signal.now_ticks;
        self.state = State::ConfirmedAway {
            span: AwaySpan {
                since_ticks: if sleep_ticks == 0 {
                    now
                } else {
                    previous.map_or(now, |prev| prev.now_ticks)
                },
                duration_ticks: sleep_ticks,
            },
            prior_work_ticks: self.worked_ticks(now),
        };
    }

    fn maybe_nudge(&mut self) -> Option<PresenceEvent> {
        let State::SuspectedAway {
            span,
            prior_work_ticks,
            nudges_sent,
        } = &mut self.state
        else {
            return None;
        };
        let thresholds = if *prior_work_ticks >= self.focus.golden_start_secs() * TICKS_PER_SEC {
            IDLE_NUDGE_URGENT_SECS
        } else {
            IDLE_NUDGE_NORMAL_SECS
        };
        let idle_secs = span.secs();
        let next_count = thresholds.iter().filter(|&&t| idle_secs >= t).count();
        if next_count <= *nudges_sent {
            return None;
        }
        let nudge_index = next_count - 1;
        *nudges_sent = next_count;
        // Consume muted thresholds too, so re-enabling never replays an old nudge.
        self.config
            .idle_nudge_enabled
            .then_some(PresenceEvent::IdleNudge {
                idle_secs,
                nudge_index,
            })
    }
}

#[allow(dead_code)] // Compatibility for callers that treat a failed sample as zero.
pub fn idle_seconds() -> u64 {
    idle_seconds_opt().unwrap_or_default()
}

pub fn idle_seconds_opt() -> Option<u64> {
    let mut info = LASTINPUTINFO {
        cbSize: size_of::<LASTINPUTINFO>() as u32,
        dwTime: 0,
    };
    unsafe {
        if GetLastInputInfo(&mut info) == 0 {
            return None;
        }
        Some(u64::from(GetTickCount().wrapping_sub(info.dwTime)) / 1_000)
    }
}

pub fn uptime_ms() -> u64 {
    unsafe { GetTickCount64() }
}

pub fn is_fullscreen_busy() -> bool {
    let mut state = 0;
    (unsafe { SHQueryUserNotificationState(&mut state) }) >= 0
        && matches!(
            state,
            QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE
        )
}

pub struct SessionNotificationGuard(HWND);

impl SessionNotificationGuard {
    /// Drop the guard before destroying the registered window.
    pub fn register(hwnd: HWND) -> io::Result<Self> {
        if unsafe { WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION) } == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(hwnd))
    }
}

impl Drop for SessionNotificationGuard {
    fn drop(&mut self) {
        unsafe { WTSUnRegisterSessionNotification(self.0) };
    }
}

pub struct DisplayPowerGuard(HPOWERNOTIFY);

impl DisplayPowerGuard {
    pub fn register(hwnd: HWND) -> io::Result<Self> {
        let handle = unsafe {
            RegisterPowerSettingNotification(
                hwnd,
                &GUID_CONSOLE_DISPLAY_STATE,
                DEVICE_NOTIFY_WINDOW_HANDLE,
            )
        };
        if handle == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(Self(handle))
    }
}

impl Drop for DisplayPowerGuard {
    fn drop(&mut self) {
        unsafe { UnregisterPowerSettingNotification(self.0) };
    }
}

/// # Safety
/// A nonzero lParam must point to a readable PBT_POWERSETTINGCHANGE payload,
/// including the bytes specified by its DataLength, for the duration of the call.
pub unsafe fn parse_display_state_lparam(lparam: isize) -> Option<bool> {
    let setting = lparam as *const POWERBROADCAST_SETTING;
    if setting.is_null() {
        return None;
    }
    let GUID {
        data1,
        data2,
        data3,
        data4,
    } = unsafe { (&raw const (*setting).PowerSetting).read_unaligned() };
    let expected = GUID_CONSOLE_DISPLAY_STATE;
    if (data1, data2, data3, data4)
        != (
            expected.data1,
            expected.data2,
            expected.data3,
            expected.data4,
        )
        || unsafe { (&raw const (*setting).DataLength).read_unaligned() } != size_of::<u32>() as u32
    {
        return None;
    }
    let data = unsafe { (&raw const (*setting).Data).cast::<i32>().read_unaligned() };
    match data {
        POWER_MONITOR_OFF => Some(true),
        POWER_MONITOR_ON | POWER_MONITOR_DIM => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample(secs: u64, idle_secs: u64) -> PresenceSignal {
        PresenceSignal {
            now_ticks: secs * TICKS_PER_SEC,
            uptime_ms: secs * 1_000,
            idle_secs,
            ..PresenceSignal::default()
        }
    }

    fn slept(secs: u64, sleep_secs: u64, idle_secs: u64) -> PresenceSignal {
        PresenceSignal {
            uptime_ms: (secs + sleep_secs) * 1_000,
            ..sample(secs, idle_secs)
        }
    }

    fn tracker(mode: AwayMode) -> PresenceTracker {
        let mut tracker = PresenceTracker::new(
            PresenceConfig {
                mode,
                ..Default::default()
            },
            FocusConfig::default(),
            0,
        );
        assert_eq!(tracker.update(sample(0, 0)), None);
        tracker
    }

    #[test]
    fn away_mode_cycles_and_matches_numeric_values() {
        use AwayMode::*;
        assert_eq!(AwayMode::default(), Auto);
        for (value, mode, next, prev) in [
            (0, Auto, LockOnly, Off),
            (1, LockOnly, Off, Auto),
            (2, Off, Auto, LockOnly),
        ] {
            assert_eq!(AwayMode::from_u32(value), Some(mode));
            assert_eq!(mode as u32, value);
            assert_eq!(mode.next(), next);
            assert_eq!(mode.prev(), prev);
        }
        assert_eq!(AwayMode::from_u32(3).unwrap_or_default(), Auto);
    }

    #[test]
    fn editing_idle_threshold_restores_clock_and_changes_return_reset() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(480, 180));
        assert_eq!(tracker.worked_secs(480 * TICKS_PER_SEC), 300);
        let mut config = tracker.config();
        config.idle_pause_mins = 4;
        config.cycle_reset_mins = 5;
        tracker.set_config(config, 480 * TICKS_PER_SEC);
        assert_eq!(tracker.worked_secs(480 * TICKS_PER_SEC), 480);
        tracker.update(sample(539, 239));
        assert!(!tracker.is_away());
        tracker.update(sample(540, 240));
        assert!(tracker.is_away());
        assert_eq!(tracker.worked_secs(540 * TICKS_PER_SEC), 300);
        assert_eq!(
            tracker.update(sample(600, 0)),
            Some(PresenceEvent::ReturnPromptOpened)
        );
        assert_eq!(
            tracker.resolve_return_left(601 * TICKS_PER_SEC),
            ReturnResolution::ConfirmedLeft { reset_cycle: true }
        );
    }

    #[test]
    fn muted_nudge_is_not_replayed_and_urgency_follows_custom_focus() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.set_focus_config(FocusConfig {
            work_mins: 6,
            bonus_mins: 0,
            ..Default::default()
        });
        let mut cfg = tracker.config();
        cfg.idle_nudge_enabled = false;
        tracker.set_config(cfg, 0);
        assert_eq!(tracker.update(sample(660, 300)), None);
        cfg.idle_nudge_enabled = true;
        tracker.set_config(cfg, 660 * TICKS_PER_SEC);
        assert_eq!(tracker.update(sample(661, 301)), None);
        assert_eq!(
            tracker.update(sample(1260, 900)),
            Some(PresenceEvent::IdleNudge {
                idle_secs: 900,
                nudge_index: 1
            })
        );
    }

    #[test]
    fn weak_idle_rolls_back_three_minutes_and_freezes_the_work_clock() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(479, 179));
        assert_eq!(tracker.state(), PresenceState::Active);
        assert_eq!(tracker.worked_secs(479 * TICKS_PER_SEC), 479);

        tracker.update(sample(480, 180));
        assert_eq!(
            tracker.state(),
            PresenceState::SuspectedAway {
                since_ticks: 300 * TICKS_PER_SEC,
                idle_secs: 180,
                prior_work_secs: 300,
                nudges_sent: 0,
            }
        );
        tracker.update(sample(500, 180));
        assert!(matches!(
            tracker.state(),
            PresenceState::SuspectedAway { idle_secs: 200, .. }
        ));
        assert_eq!(tracker.worked_secs(500 * TICKS_PER_SEC), 300);
    }

    #[test]
    fn startup_idle_is_observed_but_only_time_since_startup_is_work() {
        let mut tracker = PresenceTracker::new(
            PresenceConfig::default(),
            FocusConfig::default(),
            3600 * TICKS_PER_SEC,
        );
        assert_eq!(
            tracker.update(sample(3600, 1800)),
            Some(PresenceEvent::IdleNudge {
                idle_secs: 1800,
                nudge_index: 1,
            })
        );
        assert_eq!(
            tracker.update(sample(3610, 0)),
            Some(PresenceEvent::ReturnPromptOpened)
        );
        assert_eq!(
            tracker
                .pending_return(3610 * TICKS_PER_SEC)
                .unwrap()
                .idle_secs,
            1810
        );
        assert_eq!(
            tracker.resolve_return_stayed(3613 * TICKS_PER_SEC),
            ReturnResolution::ConfirmedStayed
        );
        assert_eq!(tracker.worked_secs(3613 * TICKS_PER_SEC), 13);
    }

    #[test]
    fn uninterrupted_idle_does_not_turn_a_short_rest_into_work() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(300, 0));
        tracker.begin_rest();
        tracker.finish_rest(sample(320, 20));
        tracker.update(sample(480, 180));
        assert_eq!(
            tracker.update(sample(490, 0)),
            Some(PresenceEvent::ReturnPromptOpened)
        );
        assert_eq!(
            tracker.resolve_return_stayed(492 * TICKS_PER_SEC),
            ReturnResolution::ConfirmedStayed
        );
        assert_eq!(tracker.worked_secs(492 * TICKS_PER_SEC), 172);
    }

    #[test]
    fn unavailable_idle_neither_starts_suspicion_nor_signals_a_return() {
        let unavailable = |secs, idle_secs| PresenceSignal {
            idle_unavailable: true,
            ..sample(secs, idle_secs)
        };
        let mut tracker = tracker(AwayMode::Auto);
        assert_eq!(tracker.update(unavailable(200, 1800)), None);
        assert_eq!(tracker.state(), PresenceState::Active);
        tracker.update(sample(210, 210));
        assert_eq!(tracker.update(unavailable(600, 0)), None);
        assert!(matches!(
            tracker.state(),
            PresenceState::SuspectedAway { idle_secs: 600, .. }
        ));
        tracker.update(PresenceSignal {
            session_locked: true,
            ..unavailable(601, 0)
        });
        assert_eq!(tracker.update(unavailable(602, 0)), None);
        assert!(matches!(
            tracker.state(),
            PresenceState::ConfirmedAway { .. }
        ));
        assert_eq!(
            tracker.update(sample(603, 0)),
            Some(PresenceEvent::SilentReset {
                away_secs: 603,
                reset_cycle: true,
            })
        );

        tracker.begin_rest();
        tracker.finish_rest(unavailable(640, 640));
        assert_eq!(tracker.state(), PresenceState::Active);
        tracker.begin_rest();
        tracker.finish_rest(sample(680, 40));
        assert_eq!(tracker.update(unavailable(681, 0)), None);
        assert_eq!(tracker.state(), PresenceState::WaitingAfterRest);
    }

    #[test]
    fn entering_fullscreen_after_suspicion_suppresses_idle_nudges() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(180, 180));
        for secs in [600, 1200] {
            assert_eq!(
                tracker.update(PresenceSignal {
                    fullscreen_busy: true,
                    ..sample(secs, secs)
                }),
                None
            );
        }
        assert!(matches!(
            tracker.state(),
            PresenceState::SuspectedAway { nudges_sent: 0, .. }
        ));
    }

    #[test]
    fn fullscreen_blocks_weak_idle_but_not_lock_display_off_or_sleep() {
        for (session_locked, display_off, sleep_secs) in
            [(true, false, 0), (false, true, 0), (false, false, 5)]
        {
            let mut tracker = tracker(AwayMode::Auto);
            tracker.update(PresenceSignal {
                fullscreen_busy: true,
                ..sample(200, 200)
            });
            assert_eq!(tracker.state(), PresenceState::Active);
            tracker.update(PresenceSignal {
                fullscreen_busy: true,
                session_locked,
                display_off,
                ..slept(201, sleep_secs, 201)
            });
            assert!(matches!(
                tracker.state(),
                PresenceState::ConfirmedAway { .. }
            ));
        }
    }

    #[test]
    fn lock_only_ignores_idle_and_display_but_detects_lock_and_sleep() {
        for sleep_secs in [0, 5] {
            let mut tracker = tracker(AwayMode::LockOnly);
            tracker.update(PresenceSignal {
                display_off: true,
                ..sample(600, 600)
            });
            assert_eq!(tracker.state(), PresenceState::Active);
            tracker.update(PresenceSignal {
                display_off: true,
                session_locked: sleep_secs == 0,
                ..slept(601, sleep_secs, 601)
            });
            assert!(matches!(
                tracker.state(),
                PresenceState::ConfirmedAway {
                    prior_work_secs: 601,
                    ..
                }
            ));
        }
    }

    #[test]
    fn switching_to_lock_only_restores_the_uninterrupted_clock() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(180, 180));
        assert_eq!(tracker.worked_secs(210 * TICKS_PER_SEC), 0);
        tracker.set_config(
            PresenceConfig {
                mode: AwayMode::LockOnly,
                ..tracker.config()
            },
            210 * TICKS_PER_SEC,
        );
        assert_eq!(tracker.config().mode, AwayMode::LockOnly);
        assert_eq!(tracker.state(), PresenceState::Active);
        assert_eq!(tracker.worked_secs(210 * TICKS_PER_SEC), 210);
    }

    #[test]
    fn switching_off_preserves_the_current_clock_and_ignores_every_signal() {
        for (locked, return_to_prompt, remaining_work) in
            [(true, false, 480), (false, false, 300), (false, true, 4)]
        {
            let mut tracker = tracker(AwayMode::Auto);
            tracker.update(PresenceSignal {
                session_locked: locked,
                ..sample(480, 180)
            });
            assert!(tracker.is_away());
            if return_to_prompt {
                assert_eq!(
                    tracker.update(sample(481, 0)),
                    Some(PresenceEvent::ReturnPromptOpened)
                );
            }
            tracker.set_config(
                PresenceConfig {
                    mode: AwayMode::Off,
                    ..tracker.config()
                },
                485 * TICKS_PER_SEC,
            );
            assert!(!tracker.is_away());
            assert_eq!(tracker.pending_return(485 * TICKS_PER_SEC), None);
            assert_eq!(tracker.worked_secs(485 * TICKS_PER_SEC), remaining_work);
            assert_eq!(
                tracker.update(PresenceSignal {
                    session_locked: true,
                    display_off: true,
                    ..slept(500, 700, 900)
                }),
                None
            );
            assert_eq!(tracker.state(), PresenceState::Active);
            assert_eq!(
                tracker.worked_secs(500 * TICKS_PER_SEC),
                remaining_work + 15
            );
        }
    }

    #[test]
    fn sleep_gap_counts_even_with_a_flat_work_clock() {
        let mut below_threshold = tracker(AwayMode::Auto);
        below_threshold.update(slept(40, 4, 44));
        assert_eq!(below_threshold.state(), PresenceState::Active);
        for (sleep_secs, event, work_secs) in [
            (5, PresenceEvent::Resumed, 80),
            (179, PresenceEvent::Resumed, 80),
            (
                180,
                PresenceEvent::SilentReset {
                    away_secs: 180,
                    reset_cycle: false,
                },
                0,
            ),
            (
                599,
                PresenceEvent::SilentReset {
                    away_secs: 599,
                    reset_cycle: false,
                },
                0,
            ),
            (
                600,
                PresenceEvent::SilentReset {
                    away_secs: 600,
                    reset_cycle: true,
                },
                0,
            ),
        ] {
            let mut tracker = tracker(AwayMode::Auto);
            tracker.update(sample(80, 20));
            assert_eq!(tracker.update(slept(80, sleep_secs, sleep_secs + 20)), None);
            assert_eq!(
                tracker.state(),
                PresenceState::ConfirmedAway {
                    since_ticks: 80 * TICKS_PER_SEC,
                    away_secs: sleep_secs,
                    prior_work_secs: 80,
                }
            );
            assert_eq!(tracker.update(slept(80, sleep_secs, 0)), Some(event));
            assert_eq!(tracker.worked_secs(80 * TICKS_PER_SEC), work_secs);
        }
    }

    #[test]
    fn each_idle_nudge_fires_once_at_the_correct_threshold() {
        for (prior_work, thresholds) in [(1019, [600, 1200]), (1020, [300, 900])] {
            let mut tracker = tracker(AwayMode::Auto);
            tracker.update(sample(prior_work + 180, 180));
            for (nudge_index, idle_secs) in thresholds.into_iter().enumerate() {
                assert_eq!(
                    tracker.update(sample(prior_work + idle_secs - 1, idle_secs - 1)),
                    None
                );
                let at_threshold = sample(prior_work + idle_secs, idle_secs);
                assert_eq!(
                    tracker.update(at_threshold),
                    Some(PresenceEvent::IdleNudge {
                        idle_secs,
                        nudge_index
                    })
                );
                assert_eq!(tracker.update(at_threshold), None);
            }
        }
    }

    #[test]
    fn lock_promotes_suspicion_and_cuts_off_nudges() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(480, 180));
        assert!(matches!(
            tracker.update(sample(900, 600)),
            Some(PresenceEvent::IdleNudge { .. })
        ));
        assert_eq!(
            tracker.update(PresenceSignal {
                session_locked: true,
                ..sample(1500, 1200)
            }),
            None
        );
        assert_eq!(
            tracker.state(),
            PresenceState::ConfirmedAway {
                since_ticks: 300 * TICKS_PER_SEC,
                away_secs: 1200,
                prior_work_secs: 300,
            }
        );
        assert_eq!(
            tracker.update(sample(1500, 1200)),
            None,
            "clearing a strong signal without input does not resume"
        );
        assert_eq!(
            tracker.update(sample(1500, 0)),
            Some(PresenceEvent::SilentReset {
                away_secs: 1200,
                reset_cycle: true
            })
        );
        assert_eq!(tracker.pending_return(1500 * TICKS_PER_SEC), None);
    }

    #[test]
    fn sleep_promotes_suspicion_without_losing_or_double_counting_idle() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(480, 180));
        tracker.update(slept(480, 420, 600));
        assert_eq!(
            tracker.update(slept(480, 420, 0)),
            Some(PresenceEvent::SilentReset {
                away_secs: 600,
                reset_cycle: true
            })
        );
    }

    fn open_prompt(idle_secs: u64) -> (PresenceTracker, u64) {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(360, 180));
        tracker.update(sample(180 + idle_secs, idle_secs));
        let returned = sample(180 + idle_secs, 0);
        assert_eq!(
            tracker.update(returned),
            Some(PresenceEvent::ReturnPromptOpened)
        );
        (tracker, returned.now_ticks)
    }

    #[test]
    fn weak_return_always_opens_a_prompt_and_starts_the_tentative_clock() {
        let (tracker, returned_at_ticks) = open_prompt(30 * 60);
        assert_eq!(
            tracker.pending_return(returned_at_ticks),
            Some(ReturnPromptSnapshot {
                idle_secs: 1800,
                prior_work_secs: 180,
                returned_at_ticks,
                elapsed_since_return_secs: 0,
                remaining_timeout_secs: 30,
                progress: 1.0,
            })
        );
        assert_eq!(tracker.state(), PresenceState::PendingReturn);
        assert!(!tracker.is_away());
        let halfway = returned_at_ticks + 15 * TICKS_PER_SEC;
        let prompt = tracker.pending_return(halfway).unwrap();
        assert_eq!(prompt.elapsed_since_return_secs, 15);
        assert_eq!(prompt.remaining_timeout_secs, 15);
        assert_eq!(prompt.progress, 0.5);
        assert_eq!(tracker.worked_secs(halfway), 15);
        assert_eq!(
            tracker
                .pending_return(halfway + 15 * TICKS_PER_SEC)
                .unwrap()
                .progress,
            0.0
        );
    }

    #[test]
    fn confirming_left_keeps_tentative_work_and_applies_the_cycle_threshold() {
        for (idle_secs, reset_cycle) in [(599, false), (600, true)] {
            let (mut tracker, returned_at) = open_prompt(idle_secs);
            let now = returned_at + 7 * TICKS_PER_SEC;
            assert_eq!(
                tracker.resolve_return_left(now),
                ReturnResolution::ConfirmedLeft { reset_cycle }
            );
            assert_eq!(tracker.pending_return(now), None);
            assert_eq!(tracker.worked_secs(now + TICKS_PER_SEC), 8);
            assert_eq!(
                tracker.resolve_return_left(now),
                ReturnResolution::NoPendingReturn
            );
        }
    }

    #[test]
    fn confirming_stayed_restores_the_entire_idle_span() {
        let (mut tracker, returned_at) = open_prompt(600);
        let now = returned_at + 7 * TICKS_PER_SEC;
        assert_eq!(
            tracker.resolve_return_stayed(now),
            ReturnResolution::ConfirmedStayed
        );
        assert_eq!(tracker.pending_return(now), None);
        assert_eq!(tracker.worked_secs(now), 180 + 600 + 7);
    }

    #[test]
    fn manual_resolution_at_or_after_the_deadline_always_counts_as_left() {
        for delay in [30, 31] {
            for stayed in [true, false] {
                let (mut tracker, returned_at) = open_prompt(600);
                let now = returned_at + delay * TICKS_PER_SEC;
                let resolution = if stayed {
                    tracker.resolve_return_stayed(now)
                } else {
                    tracker.resolve_return_left(now)
                };
                assert_eq!(
                    resolution,
                    ReturnResolution::ConfirmedLeft { reset_cycle: true }
                );
                assert_eq!(tracker.worked_secs(now), delay);
                assert_eq!(tracker.state(), PresenceState::Active);
            }
        }
    }

    #[test]
    fn prompt_times_out_at_thirty_seconds_and_only_once() {
        for (idle_secs, reset_cycle) in [(599, false), (600, true)] {
            let (mut tracker, returned_at) = open_prompt(idle_secs);
            let timeout = sample(returned_at / TICKS_PER_SEC + 30, 30);
            assert_eq!(
                tracker.update(PresenceSignal {
                    now_ticks: timeout.now_ticks - 1,
                    ..timeout
                }),
                None
            );
            assert_eq!(
                tracker.update(timeout),
                Some(PresenceEvent::PromptTimedOut { reset_cycle })
            );
            assert_eq!(tracker.worked_secs(timeout.now_ticks), 30);
            assert_eq!(tracker.update(timeout), None);
            assert_eq!(tracker.pending_return(timeout.now_ticks), None);
        }
    }

    #[test]
    fn strong_signal_settles_prompt_and_pauses_tentative_work() {
        for (session_locked, display_off, sleep_secs) in
            [(true, false, 0), (false, true, 0), (false, false, 10)]
        {
            let (mut tracker, returned_at) = open_prompt(600);
            let signal = PresenceSignal {
                session_locked,
                display_off,
                ..slept(returned_at / TICKS_PER_SEC + 7, sleep_secs, sleep_secs + 7)
            };
            assert_eq!(
                tracker.update(signal),
                Some(PresenceEvent::PromptInterrupted { reset_cycle: true })
            );
            assert_eq!(tracker.pending_return(signal.now_ticks), None);
            assert!(matches!(
                tracker.state(),
                PresenceState::ConfirmedAway { away_secs, prior_work_secs: 7, .. }
                    if away_secs == sleep_secs
            ));
        }
    }

    #[test]
    fn manual_reset_clears_the_prompt() {
        let (mut tracker, returned_at) = open_prompt(300);
        let now = returned_at + 4 * TICKS_PER_SEC;
        tracker.reset_work(now);
        assert_eq!(tracker.pending_return(now), None);
        assert_eq!(tracker.worked_secs(now), 0);
        assert_eq!(tracker.state(), PresenceState::Active);
    }

    #[test]
    fn rest_waits_for_input_only_when_the_mode_and_signals_require_it() {
        use AwayMode::*;
        for (mode, session_locked, display_off, idle_secs, wait) in [
            (Auto, true, false, 10, true),
            (Auto, false, true, 10, true),
            (Auto, false, false, 30, true),
            (Auto, false, false, 29, false),
            (LockOnly, true, false, 30, true),
            (LockOnly, false, true, 30, false),
            (Off, true, true, 30, false),
        ] {
            let mut tracker = tracker(mode);
            tracker.begin_rest();
            assert_eq!(
                tracker.update(PresenceSignal {
                    session_locked: true,
                    ..sample(120, 90)
                }),
                None
            );
            assert_eq!(tracker.state(), PresenceState::Resting);
            let finished = PresenceSignal {
                session_locked,
                display_off,
                ..sample(150, idle_secs)
            };
            tracker.finish_rest(finished);
            assert_eq!(tracker.worked_secs(finished.now_ticks), 0);
            assert_eq!(tracker.is_away(), wait);
            let returned = sample(155, 0);
            assert_eq!(
                tracker.update(returned),
                wait.then_some(PresenceEvent::StartedAfterRest)
            );
            assert_eq!(tracker.state(), PresenceState::Active);
            assert_eq!(
                tracker.worked_secs(returned.now_ticks),
                if wait { 0 } else { 5 }
            );
            assert_eq!(tracker.pending_return(returned.now_ticks), None);
        }
    }

    #[test]
    fn rest_finishing_on_wake_can_wait_even_in_lock_only_mode() {
        let mut tracker = tracker(AwayMode::LockOnly);
        tracker.begin_rest();
        let wake = slept(30, 180, 60);
        assert_eq!(tracker.update(wake), None);
        tracker.finish_rest(wake);
        assert_eq!(tracker.state(), PresenceState::WaitingAfterRest);
        assert_eq!(tracker.update(slept(31, 180, 61)), None);
        assert_eq!(
            tracker.update(slept(32, 180, 0)),
            Some(PresenceEvent::StartedAfterRest)
        );
        assert_eq!(tracker.worked_secs(32 * TICKS_PER_SEC), 0);
    }

    #[test]
    fn early_sleep_followed_by_activity_during_rest_does_not_freeze_next_work() {
        let mut tracker = tracker(AwayMode::LockOnly);
        tracker.begin_rest();
        // Slept early during a 10-minute rest, then woke and moved the mouse, then sat still at the end.
        assert_eq!(tracker.update(slept(60, 180, 60)), None);
        assert_eq!(tracker.update(slept(120, 180, 0)), None);
        assert_eq!(tracker.update(slept(600, 180, 60)), None);
        tracker.finish_rest(slept(600, 180, 60));
        assert_eq!(tracker.state(), PresenceState::Active);
    }

    #[test]
    fn return_is_detected_even_after_an_intervening_unavailable_idle_sample() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(sample(600, 600));
        assert!(matches!(
            tracker.state(),
            PresenceState::SuspectedAway { .. }
        ));
        assert_eq!(
            tracker.update(PresenceSignal {
                idle_unavailable: true,
                ..sample(605, 0)
            }),
            None
        );
        // User moved the mouse 8 seconds ago (>= 5s, but < previous valid 600s).
        assert_eq!(
            tracker.update(sample(610, 8)),
            Some(PresenceEvent::ReturnPromptOpened)
        );
    }

    #[test]
    fn exiting_fullscreen_does_not_backdate_weak_idle_or_double_count() {
        let mut tracker = tracker(AwayMode::Auto);
        tracker.update(PresenceSignal {
            fullscreen_busy: true,
            ..sample(1500, 1500)
        });
        assert_eq!(tracker.state(), PresenceState::Active);

        // Fullscreen exits while user still hasn't moved mouse: weak idle starts counting from exit.
        assert_eq!(tracker.update(sample(1501, 1501)), None);
        assert_eq!(tracker.state(), PresenceState::Active);
        assert_eq!(tracker.update(sample(1679, 1679)), None);
        assert_eq!(tracker.state(), PresenceState::Active);

        // Three full minutes after fullscreen ended -> SuspectedAway rolls back only those 180s.
        assert_eq!(tracker.update(sample(1680, 1680)), None);
        assert_eq!(
            tracker.state(),
            PresenceState::SuspectedAway {
                since_ticks: 1500 * TICKS_PER_SEC,
                idle_secs: 180,
                prior_work_secs: 1500,
                nudges_sent: 0,
            }
        );

        // Returning and clicking "没离开" totals 1500 + 180 = 1680s (no double-counting).
        assert_eq!(
            tracker.update(sample(1680, 0)),
            Some(PresenceEvent::ReturnPromptOpened)
        );
        assert_eq!(
            tracker.resolve_return_stayed(1680 * TICKS_PER_SEC),
            ReturnResolution::ConfirmedStayed
        );
        assert_eq!(tracker.worked_secs(1680 * TICKS_PER_SEC), 1680);
    }

    #[test]
    fn parses_only_console_display_notifications_with_a_known_dword() {
        #[repr(C)]
        struct DisplaySetting {
            guid: GUID,
            length: u32,
            state: i32,
        }

        assert_eq!(unsafe { parse_display_state_lparam(0) }, None);
        for (guid, length, state, expected) in [
            (GUID_CONSOLE_DISPLAY_STATE, 4, POWER_MONITOR_OFF, Some(true)),
            (GUID_CONSOLE_DISPLAY_STATE, 4, POWER_MONITOR_ON, Some(false)),
            (
                GUID_CONSOLE_DISPLAY_STATE,
                4,
                POWER_MONITOR_DIM,
                Some(false),
            ),
            (GUID_CONSOLE_DISPLAY_STATE, 4, 3, None),
            (GUID_CONSOLE_DISPLAY_STATE, 1, POWER_MONITOR_OFF, None),
            (GUID::from_u128(0), 4, POWER_MONITOR_OFF, None),
        ] {
            let message = DisplaySetting {
                guid,
                length,
                state,
            };
            assert_eq!(
                unsafe { parse_display_state_lparam(&message as *const DisplaySetting as isize) },
                expected
            );
        }
    }
}
