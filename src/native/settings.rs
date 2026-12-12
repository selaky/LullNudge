use super::{
    App, BLUR, CANCEL_DRAG, CLOSE, LAYOUT,
    gdi::Surface,
    geometry::{Edge, monitor_at},
    now,
    ui::{self, ButtonStyle, TabIcon},
    win,
};
use crate::{
    anim::{Palette, Rgb, ease_out_cubic},
    audio::{SoundCue, VisualCueLevel, VisualCueMode},
    autostart::State as StartupState,
    bedtime::{BedtimeSnapshot, LAST_CALL_SECS, STEP_MINUTES, WINDDOWN_SECS},
    config::{AppConfig, FocusConfig, FocusPreset},
    presence::AwayMode,
    updater::{CURRENT_VERSION, State as UpdateState},
};
use std::{
    mem::size_of,
    os::windows::process::CommandExt,
    process::Command,
    ptr::null_mut,
    result::Result::Ok,
};
use windows_sys::Win32::{
    Foundation::POINT,
    Graphics::GdiPlus::*,
    System::SystemServices::MK_LBUTTON,
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const WIN_W: f32 = 636.0;
const WIN_H: f32 = 482.0;
const WIN_H_MIN: f32 = 320.0;
const PAD: f32 = 14.0;
const RADIUS: f32 = 14.0;
const SIDEBAR_W: f32 = 150.0;
const HEADER_H: f32 = 48.0;
const CONTENT_X: f32 = PAD + SIDEBAR_W;
const CONTENT_Y: f32 = PAD + HEADER_H;
const CONTENT_W: f32 = WIN_W - SIDEBAR_W;
const INNER_PAD: f32 = 20.0;
const CARD_W: f32 = CONTENT_W - INNER_PAD * 2.0;
const STEPPER_W: f32 = 152.0;
const ROW_H: f32 = 44.0;
const NAV_ITEM_H: f32 = 34.0;
const NAV_GAP: f32 = 4.0;
const NAV_TOP: f32 = PAD + HEADER_H + 8.0;

const HOLD_INITIAL_TICKS: u64 = 3_800_000;
const HOLD_REPEAT_TICKS: u64 = 950_000;
const RESET_CONFIRM_TICKS: u64 = 30_000_000;
const WHEEL_NOTCH: i32 = 120;

const QUICK_BEDTIMES: [u32; 5] = [22 * 60 + 30, 23 * 60, 23 * 60 + 30, 0, 30];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum SettingsTab {
    Focus = 0,
    Cues = 1,
    Bedtime = 2,
    Presence = 3,
    General = 4,
}

impl SettingsTab {
    const ALL: [Self; 5] = [
        Self::Focus,
        Self::Cues,
        Self::Bedtime,
        Self::Presence,
        Self::General,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::Focus => "专注与休息",
            Self::Cues => "提醒与声音",
            Self::Bedtime => "就寝提醒",
            Self::Presence => "离开检测",
            Self::General => "常规",
        }
    }

    fn icon(self) -> TabIcon {
        match self {
            Self::Focus => TabIcon::Focus,
            Self::Cues => TabIcon::Cues,
            Self::Bedtime => TabIcon::Bedtime,
            Self::Presence => TabIcon::Presence,
            Self::General => TabIcon::General,
        }
    }

    fn accent(self) -> Rgb {
        match self {
            Self::Focus => Palette::BLUE.mid,
            Self::Cues => Palette::GOLD.mid,
            Self::Bedtime => Palette::TWILIGHT.mid,
            Self::Presence => Palette::AWAY.top,
            Self::General => Palette::BLUE.mid,
        }
    }

    fn glow(self) -> Rgb {
        match self {
            Self::Focus => Palette::BLUE.glow,
            Self::Cues => Palette::GOLD.glow,
            Self::Bedtime => Palette::TWILIGHT.glow,
            Self::Presence => Palette::AWAY.glow,
            Self::General => Palette::BLUE.glow,
        }
    }

    fn index(self) -> usize {
        self as usize
    }

    fn nav_rect(self) -> RectF {
        RectF {
            X: PAD + 10.0,
            Y: NAV_TOP + self.index() as f32 * (NAV_ITEM_H + NAV_GAP),
            Width: SIDEBAR_W - 20.0,
            Height: NAV_ITEM_H,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StepperId {
    WorkMins,
    BonusMins,
    ShortRestSecs,
    LongRestMins,
    LongRestInterval,
    BedtimeTime,
    FirstSnooze,
    RepeatSnooze,
    IdlePause,
    CycleReset,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Target {
    Close,
    Tab(SettingsTab),
    Preset(FocusPreset),
    Stepper(StepperId, i32),
    StepperBody(StepperId),
    VisualCue(usize),
    PreviewVisual,
    SoundToggle,
    VolumeSlider,
    PreviewFocusSound,
    PreviewBedtimeSound,
    BedtimeToggle,
    QuickBedtime(u32),
    SkipOrResumeTonight,
    VeilToggle,
    AwayMode(usize),
    IdleNudgeToggle,
    AutostartToggle,
    AutostartRetry,
    ResetPosition,
    UpdateAction,
    OpenConfigDir,
    ResetDefaults,
}

#[derive(Clone, Copy)]
struct HitRegion {
    rect: RectF,
    target: Target,
    scrollable: bool,
}

#[derive(Clone, Copy)]
struct WindowDrag {
    start_cursor: POINT,
    start_origin: POINT,
}

#[derive(Clone, Copy)]
struct StepperHold {
    id: StepperId,
    dir: i32,
    next_tick: u64,
}

pub(super) struct SettingsState {
    pub(super) shown: bool,
    surface: Option<Surface>,
    scale: f32,
    win_h: f32,
    position: Option<POINT>,
    tab: SettingsTab,
    open_alpha: f32,
    nav_y: f32,
    scroll_y: f32,
    scroll_target: f32,
    content_height: f32,
    hovered: Option<Target>,
    pressed: Option<Target>,
    window_drag: Option<WindowDrag>,
    slider_dragging: bool,
    slider_rect: RectF,
    draft_volume: Option<u8>,
    hold: Option<StepperHold>,
    wheel_accum: i32,
    wheel_target: Option<Target>,
    reset_confirm_until: Option<u64>,
    last_bedtime_evening: (bool, bool),
    pub(super) last_activity: Option<u64>,
    pub(super) autostart_error: Option<String>,
    pub(super) update_error: Option<String>,
    save_error: Option<String>,
    // Smooth control animation states
    anim_visual_seg: f32,
    anim_away_seg: f32,
    anim_sound_toggle: f32,
    anim_bedtime_toggle: f32,
    anim_veil_toggle: f32,
    anim_idle_nudge_toggle: f32,
    anim_autostart_toggle: f32,
}

impl Default for SettingsState {
    fn default() -> Self {
        Self {
            shown: false,
            surface: None,
            scale: 1.0,
            win_h: WIN_H,
            position: None,
            tab: SettingsTab::Focus,
            open_alpha: 0.0,
            nav_y: NAV_TOP,
            scroll_y: 0.0,
            scroll_target: 0.0,
            content_height: 0.0,
            hovered: None,
            pressed: None,
            window_drag: None,
            slider_dragging: false,
            slider_rect: RectF::default(),
            draft_volume: None,
            hold: None,
            wheel_accum: 0,
            wheel_target: None,
            reset_confirm_until: None,
            last_bedtime_evening: (false, false),
            last_activity: None,
            autostart_error: None,
            update_error: None,
            save_error: None,
            anim_visual_seg: 0.0,
            anim_away_seg: 0.0,
            anim_sound_toggle: 1.0,
            anim_bedtime_toggle: 1.0,
            anim_veil_toggle: 1.0,
            anim_idle_nudge_toggle: 1.0,
            anim_autostart_toggle: 0.0,
        }
    }
}

impl SettingsState {
    pub(super) fn is_animating(&self, tick_now: u64, config: AppConfig, autostart: StartupState) -> bool {
        if !self.shown {
            return false;
        }
        if self.open_alpha < 0.999
            || self.hold.is_some()
            || self.slider_dragging
            || self.reset_confirm_until.is_some_and(|until| tick_now < until)
        {
            return true;
        }
        let target_nav = self.tab.nav_rect().Y;
        let targets = [
            (self.nav_y, target_nav),
            (self.scroll_y, self.scroll_target),
            (self.anim_visual_seg, visual_mode_index(config.cues.visual_cue_mode) as f32),
            (self.anim_away_seg, away_mode_index(config.presence.mode) as f32),
            (self.anim_sound_toggle, bool_f32(config.cues.sound_enabled)),
            (self.anim_bedtime_toggle, bool_f32(config.bedtime.enabled)),
            (self.anim_veil_toggle, bool_f32(config.bedtime.veil_enabled)),
            (self.anim_idle_nudge_toggle, bool_f32(config.presence.idle_nudge_enabled)),
            (self.anim_autostart_toggle, bool_f32(matches!(autostart, StartupState::Ready(true)))),
        ];
        targets.into_iter().any(|(a, b)| (a - b).abs() > 0.004)
    }

    fn snap_animations(&mut self, config: AppConfig, autostart: StartupState) {
        self.nav_y = self.tab.nav_rect().Y;
        self.scroll_y = self.scroll_target;
        self.anim_visual_seg = visual_mode_index(config.cues.visual_cue_mode) as f32;
        self.anim_away_seg = away_mode_index(config.presence.mode) as f32;
        self.anim_sound_toggle = bool_f32(config.cues.sound_enabled);
        self.anim_bedtime_toggle = bool_f32(config.bedtime.enabled);
        self.anim_veil_toggle = bool_f32(config.bedtime.veil_enabled);
        self.anim_idle_nudge_toggle = bool_f32(config.presence.idle_nudge_enabled);
        self.anim_autostart_toggle = bool_f32(matches!(autostart, StartupState::Ready(true)));
    }

    fn advance_animations(&mut self, dt: f32, config: AppConfig, autostart: StartupState) {
        let rate = 1.0 - (-dt * 18.0).exp();
        let damp = |cur: &mut f32, target: f32| {
            if (*cur - target).abs() <= 0.004 {
                *cur = target;
            } else {
                *cur += (target - *cur) * rate;
            }
        };
        if self.open_alpha < 1.0 {
            self.open_alpha = (self.open_alpha + dt / 0.16).min(1.0);
        }
        damp(&mut self.nav_y, self.tab.nav_rect().Y);
        damp(&mut self.scroll_y, self.scroll_target);
        damp(
            &mut self.anim_visual_seg,
            visual_mode_index(config.cues.visual_cue_mode) as f32,
        );
        damp(
            &mut self.anim_away_seg,
            away_mode_index(config.presence.mode) as f32,
        );
        damp(
            &mut self.anim_sound_toggle,
            bool_f32(config.cues.sound_enabled),
        );
        damp(
            &mut self.anim_bedtime_toggle,
            bool_f32(config.bedtime.enabled),
        );
        damp(
            &mut self.anim_veil_toggle,
            bool_f32(config.bedtime.veil_enabled),
        );
        damp(
            &mut self.anim_idle_nudge_toggle,
            bool_f32(config.presence.idle_nudge_enabled),
        );
        damp(
            &mut self.anim_autostart_toggle,
            bool_f32(matches!(autostart, StartupState::Ready(true))),
        );
    }

    fn viewport_h(&self) -> f32 {
        let footer = if self.save_error.is_some() { 32.0 } else { 0.0 };
        (self.win_h - HEADER_H - footer).max(80.0)
    }

    fn max_scroll(&self) -> f32 {
        (self.content_height - self.viewport_h()).max(0.0)
    }

    fn clamp_scroll(&mut self) {
        let max = self.max_scroll();
        self.scroll_target = self.scroll_target.clamp(0.0, max);
        self.scroll_y = self.scroll_y.clamp(0.0, max);
    }

    fn physical_center(&self, pos: POINT) -> POINT {
        let (w, h) = self.surface.as_ref().map_or_else(
            || {
                (
                    ((WIN_W + PAD * 2.0) * self.scale).round() as i32,
                    ((self.win_h + PAD * 2.0) * self.scale).round() as i32,
                )
            },
            |s| (s.width, s.height),
        );
        POINT {
            x: pos.x + w / 2,
            y: pos.y + h / 2,
        }
    }
}

fn bool_f32(b: bool) -> f32 {
    if b { 1.0 } else { 0.0 }
}

fn visual_mode_index(mode: VisualCueMode) -> usize {
    match mode {
        VisualCueMode::Auto => 0,
        VisualCueMode::Standard => 1,
        VisualCueMode::Enhanced => 2,
    }
}

fn visual_mode_from_index(idx: usize) -> VisualCueMode {
    match idx {
        0 => VisualCueMode::Auto,
        1 => VisualCueMode::Standard,
        _ => VisualCueMode::Enhanced,
    }
}

fn away_mode_index(mode: AwayMode) -> usize {
    match mode {
        AwayMode::Auto => 0,
        AwayMode::LockOnly => 1,
        AwayMode::Off => 2,
    }
}

fn away_mode_from_index(idx: usize) -> AwayMode {
    match idx {
        0 => AwayMode::Auto,
        1 => AwayMode::LockOnly,
        _ => AwayMode::Off,
    }
}

fn close_button_rect() -> RectF {
    RectF {
        X: PAD + WIN_W - 38.0,
        Y: PAD + 10.0,
        Width: 28.0,
        Height: 28.0,
    }
}

fn format_mins_secs(secs: u64) -> String {
    format!("{:02}:{:02}", secs / 60, secs % 60)
}

fn format_short_rest(secs: u32) -> String {
    if secs < 60 {
        format!("{secs} 秒")
    } else if secs % 60 == 0 {
        format!("{} 分钟", secs / 60)
    } else {
        format!("{} 分 {} 秒", secs / 60, secs % 60)
    }
}

fn format_clock_minutes(total_mins: i32) -> String {
    let m = total_mins.rem_euclid(1440);
    format!("{:02}:{:02}", m / 60, m % 60)
}

fn preset_label(preset: FocusPreset) -> &'static str {
    match preset {
        FocusPreset::Classic => "经典",
        FocusPreset::Rule202020 => "20-20-20",
        FocusPreset::Pomodoro => "番茄钟",
        FocusPreset::DeepWork => "深度专注",
    }
}

fn edge_label(edge: Edge) -> &'static str {
    match edge {
        Edge::Left => "左侧边缘",
        Edge::Right => "右侧边缘",
        Edge::Top => "顶部边缘",
        Edge::Bottom => "底部边缘",
    }
}

fn fitted_win_height(work_height_px: i32, scale: f32) -> f32 {
    let logical_work = (work_height_px.max(1) as f32) / scale.max(0.5);
    WIN_H.min((logical_work - PAD * 2.0).max(WIN_H_MIN))
}

fn new_surface(scale: f32, win_h: f32) -> Surface {
    Surface::new(
        ((WIN_W + PAD * 2.0) * scale).round() as i32,
        ((win_h + PAD * 2.0) * scale).round() as i32,
        scale,
    )
}

fn stepper_rect(x: f32, row_y: f32) -> RectF {
    RectF {
        X: x + CARD_W - 16.0 - STEPPER_W,
        Y: row_y + 7.0,
        Width: STEPPER_W,
        Height: 30.0,
    }
}

fn consume_wheel_notches(accum: &mut i32, delta: i32) -> i32 {
    *accum += delta;
    let notches = *accum / WHEEL_NOTCH;
    *accum %= WHEEL_NOTCH;
    notches
}

fn section_header(surface: &Surface, x: f32, y: f32, title: &str) {
    surface.text_aligned(
        title,
        ui::FONT_UI,
        12.5,
        false,
        RectF {
            X: x + 2.0,
            Y: y,
            Width: CARD_W - 4.0,
            Height: 20.0,
        },
        0xffc4cfe0,
        StringAlignmentNear,
    );
}

fn row_label(surface: &Surface, x: f32, y: f32, label: &str, disabled: bool) {
    surface.text_aligned(
        label,
        ui::FONT_UI,
        13.5,
        false,
        RectF {
            X: x + 16.0,
            Y: y,
            Width: 168.0,
            Height: ROW_H,
        },
        if disabled {
            ui::TEXT_DISABLED
        } else {
            ui::TEXT_PRIMARY
        },
        StringAlignmentNear,
    );
}

fn row_divider(surface: &Surface, x: f32, y: f32) {
    surface.rect(x + 14.0, y, CARD_W - 28.0, 1.0, ui::DIVIDER);
}

fn push_stepper_hits(hits: &mut Vec<HitRegion>, rect: RectF, id: StepperId, disabled: bool) {
    if disabled {
        return;
    }
    let (left, _, right) = ui::stepper_rects(rect);
    hits.push(HitRegion {
        rect: left,
        target: Target::Stepper(id, -1),
        scrollable: true,
    });
    hits.push(HitRegion {
        rect: right,
        target: Target::Stepper(id, 1),
        scrollable: true,
    });
    hits.push(HitRegion {
        rect,
        target: Target::StepperBody(id),
        scrollable: true,
    });
}

impl App {
    pub(super) fn show_settings(&mut self) {
        self.autostart.refresh();
        self.refresh_audio_state(true);
        let tick_now = now();
        self.update_bedtime(tick_now, false);

        if self.settings_state.shown {
            self.settings_state.last_activity = Some(tick_now);
            self.draw_settings(tick_now);
            unsafe {
                ShowWindow(self.settings, SW_SHOW);
                SetForegroundWindow(self.settings);
                SetFocus(self.settings);
            }
            return;
        }

        let (anchor, initial_scale, initial_win_h) =
            if let Some(pos) = self.settings_state.position {
                let (info, scale) = monitor_at(self.settings_state.physical_center(pos));
                let win_h = fitted_win_height(info.rcWork.bottom - info.rcWork.top, scale);
                (pos, scale, win_h)
            } else {
                let (info, scale) = monitor_at(self.dock.anchor);
                let win_h = fitted_win_height(info.rcWork.bottom - info.rcWork.top, scale);
                let w = ((WIN_W + PAD * 2.0) * scale).round() as i32;
                let h = ((win_h + PAD * 2.0) * scale).round() as i32;
                let pos = POINT {
                    x: info.rcWork.left + (info.rcWork.right - info.rcWork.left - w) / 2,
                    y: info.rcWork.top + (info.rcWork.bottom - info.rcWork.top - h) / 2,
                };
                (pos, scale, win_h)
            };
        let (info, scale) = monitor_at(POINT {
            x: anchor.x + (((WIN_W + PAD * 2.0) * initial_scale * 0.5).round() as i32),
            y: anchor.y + (((initial_win_h + PAD * 2.0) * initial_scale * 0.5).round() as i32),
        });
        let win_h = fitted_win_height(info.rcWork.bottom - info.rcWork.top, scale);
        let surface = new_surface(scale, win_h);
        let pos = POINT {
            x: anchor
                .x
                .min(info.rcWork.right - surface.width)
                .max(info.rcWork.left),
            y: anchor
                .y
                .min(info.rcWork.bottom - surface.height)
                .max(info.rcWork.top),
        };
        self.settings_state.scale = scale;
        self.settings_state.win_h = win_h;
        self.settings_state.position = Some(pos);
        self.settings_state.surface = Some(surface);
        self.settings_state.shown = true;
        self.settings_state.open_alpha = 0.08;
        self.settings_state.scroll_y = 0.0;
        self.settings_state.scroll_target = 0.0;
        self.settings_state.hovered = None;
        self.settings_state.pressed = None;
        self.settings_state.window_drag = None;
        self.settings_state.slider_dragging = false;
        self.settings_state.draft_volume = None;
        self.settings_state.hold = None;
        self.settings_state.wheel_accum = 0;
        self.settings_state.wheel_target = None;
        self.settings_state.reset_confirm_until = None;
        self.settings_state.last_bedtime_evening =
            (self.bedtime.in_evening_window, self.bedtime.skipped_tonight);
        self.settings_state.save_error = None;
        self.settings_state.last_activity = Some(tick_now);
        self.settings_state
            .snap_animations(self.config, self.autostart.state());

        self.draw_settings(tick_now);
        unsafe {
            ShowWindow(self.settings, SW_SHOW);
            SetForegroundWindow(self.settings);
            SetFocus(self.settings);
        }
        self.update_timer_cadence();
    }

    pub(super) fn hide_settings(&mut self) {
        if !self.settings_state.shown {
            return;
        }
        self.cancel_settings_interaction();
        self.settings_state.shown = false;
        self.settings_state.open_alpha = 0.0;
        self.settings_state.surface = None;
        self.settings_state.last_activity = None;
        self.settings_state.reset_confirm_until = None;
        unsafe {
            ShowWindow(self.settings, SW_HIDE);
        }
        self.update_timer_cadence();
    }

    pub(super) fn cancel_settings_interaction(&mut self) {
        let had_drag = self.settings_state.window_drag.take().is_some();
        let had_slider = self.settings_state.slider_dragging;
        self.settings_state.slider_dragging = false;
        self.settings_state.hold = None;
        self.settings_state.pressed = None;
        unsafe {
            if GetCapture() == self.settings {
                ReleaseCapture();
            }
        }
        if had_slider {
            self.commit_draft_volume();
        }
        if had_drag {
            self.layout_settings();
        }
    }

    pub(super) fn sync_settings_bedtime(&mut self, tick_now: u64) {
        let cur = (self.bedtime.in_evening_window, self.bedtime.skipped_tonight);
        if self.settings_state.last_bedtime_evening != cur {
            self.settings_state.last_bedtime_evening = cur;
            if self.settings_state.shown && self.settings_state.tab == SettingsTab::Bedtime {
                self.draw_settings(tick_now);
            }
        }
    }

    pub(super) fn layout_settings(&mut self) {
        if !self.settings_state.shown {
            return;
        }
        let pos = self.settings_state.position.unwrap_or_default();
        let (info, scale) = monitor_at(self.settings_state.physical_center(pos));
        let win_h = fitted_win_height(info.rcWork.bottom - info.rcWork.top, scale);
        let surface = new_surface(scale, win_h);
        let clamped = POINT {
            x: pos
                .x
                .min(info.rcWork.right - surface.width)
                .max(info.rcWork.left),
            y: pos
                .y
                .min(info.rcWork.bottom - surface.height)
                .max(info.rcWork.top),
        };
        self.settings_state.scale = scale;
        self.settings_state.win_h = win_h;
        self.settings_state.position = Some(clamped);
        self.settings_state.surface = Some(surface);
        self.draw_settings(now());
    }

    pub(super) fn settings_is_animating(&self, tick_now: u64) -> bool {
        self.settings_state
            .is_animating(tick_now, self.config, self.autostart.state())
    }

    pub(super) fn tick_settings(&mut self, tick_now: u64, dt: f32) {
        if !self.settings_state.shown {
            return;
        }
        let mut needs_redraw = false;

        if let Some(until) = self.settings_state.reset_confirm_until
            && tick_now >= until
        {
            self.settings_state.reset_confirm_until = None;
            needs_redraw = true;
        }

        if let Some(mut hold) = self.settings_state.hold {
            if tick_now >= hold.next_tick {
                self.step_setting(hold.id, hold.dir, false);
                hold.next_tick = tick_now + HOLD_REPEAT_TICKS;
                self.settings_state.hold = Some(hold);
                self.settings_state.last_activity = Some(tick_now);
                needs_redraw = true;
            }
        }

        if self.settings_is_animating(tick_now) {
            self.settings_state
                .advance_animations(dt, self.config, self.autostart.state());
            needs_redraw = true;
        }

        if needs_redraw {
            self.draw_settings(tick_now);
        }
    }

    fn settings_paint_ctx(&self, tick_now: u64) -> SettingsPaintCtx<'_> {
        SettingsPaintCtx {
            settings_state: &self.settings_state,
            config: self.config,
            bedtime: self.bedtime,
            visual_cue_level: self.visual_cue_level(),
            autostart: self.autostart.state(),
            update_state: self.updater.state(),
            edge: self.dock.edge,
            tick_now,
        }
    }
}

struct SettingsPaintCtx<'a> {
    settings_state: &'a SettingsState,
    config: AppConfig,
    bedtime: BedtimeSnapshot,
    visual_cue_level: VisualCueLevel,
    autostart: StartupState,
    update_state: &'a UpdateState,
    edge: Edge,
    tick_now: u64,
}

impl SettingsPaintCtx<'_> {
    fn settings_hit_regions(&self) -> (Vec<HitRegion>, f32, RectF) {
        let mut hits = Vec::with_capacity(28);
        hits.push(HitRegion {
            rect: close_button_rect(),
            target: Target::Close,
            scrollable: false,
        });
        for tab in SettingsTab::ALL {
            hits.push(HitRegion {
                rect: tab.nav_rect(),
                target: Target::Tab(tab),
                scrollable: false,
            });
        }

        let x = CONTENT_X + INNER_PAD;
        let mut y = CONTENT_Y + 4.0;
        let mut slider_rect = RectF::default();

        match self.settings_state.tab {
            SettingsTab::Focus => {
                // Timeline card
                y += 76.0 + 14.0;
                // Section: 节奏
                y += 22.0;
                let card1_y = y;
                // Row 0: Presets
                let chip_y = card1_y + 9.0;
                let chip_h = 26.0;
                let chip_gap = 6.0;
                let chips_x = x + 98.0;
                let chips_w = CARD_W - 114.0;
                let chip_w = (chips_w - chip_gap * 3.0) / 4.0;
                for (i, preset) in FocusPreset::ALL.into_iter().enumerate() {
                    hits.push(HitRegion {
                        rect: RectF {
                            X: chips_x + i as f32 * (chip_w + chip_gap),
                            Y: chip_y,
                            Width: chip_w,
                            Height: chip_h,
                        },
                        target: Target::Preset(preset),
                        scrollable: true,
                    });
                }
                // Row 1: Work mins
                push_stepper_hits(
                    &mut hits,
                    stepper_rect(x, card1_y + ROW_H),
                    StepperId::WorkMins,
                    false,
                );
                // Row 2: Bonus mins
                push_stepper_hits(
                    &mut hits,
                    stepper_rect(x, card1_y + ROW_H * 2.0),
                    StepperId::BonusMins,
                    false,
                );
                y = card1_y + ROW_H * 3.0 + 14.0;

                // Section: 休息
                y += 22.0;
                let card2_y = y;
                for (row_idx, id) in [
                    (0, StepperId::ShortRestSecs),
                    (1, StepperId::LongRestMins),
                    (2, StepperId::LongRestInterval),
                ] {
                    push_stepper_hits(
                        &mut hits,
                        stepper_rect(x, card2_y + ROW_H * row_idx as f32),
                        id,
                        false,
                    );
                }
                y = card2_y + ROW_H * 3.0 + 16.0;
            }
            SettingsTab::Cues => {
                // Section: 视觉
                y += 22.0;
                let card1_y = y;
                let seg_rect = RectF {
                    X: x + CARD_W - 216.0,
                    Y: card1_y + 7.0,
                    Width: 200.0,
                    Height: 30.0,
                };
                for (i, cell) in ui::segmented_rects::<3>(seg_rect).into_iter().enumerate() {
                    hits.push(HitRegion {
                        rect: cell,
                        target: Target::VisualCue(i),
                        scrollable: true,
                    });
                }
                let auto_extra = if self.config.cues.visual_cue_mode == VisualCueMode::Auto {
                    22.0
                } else {
                    0.0
                };
                let preview_row_y = card1_y + ROW_H + auto_extra;
                hits.push(HitRegion {
                    rect: RectF {
                        X: x + CARD_W - 106.0,
                        Y: preview_row_y + 8.0,
                        Width: 90.0,
                        Height: 28.0,
                    },
                    target: Target::PreviewVisual,
                    scrollable: true,
                });
                y = preview_row_y + ROW_H + 14.0;

                // Section: 提示音
                y += 22.0;
                let card2_y = y;
                hits.push(HitRegion {
                    rect: RectF {
                        X: x + CARD_W - 16.0 - ui::TOGGLE_W - 6.0,
                        Y: card2_y + 6.0,
                        Width: ui::TOGGLE_W + 12.0,
                        Height: ROW_H - 12.0,
                    },
                    target: Target::SoundToggle,
                    scrollable: true,
                });
                let sound_on = self.config.cues.sound_enabled;
                slider_rect = RectF {
                    X: x + CARD_W - 214.0,
                    Y: card2_y + ROW_H + 8.0,
                    Width: 150.0,
                    Height: 28.0,
                };
                if sound_on {
                    hits.push(HitRegion {
                        rect: slider_rect,
                        target: Target::VolumeSlider,
                        scrollable: true,
                    });
                }
                let volume = self
                    .settings_state
                    .draft_volume
                    .unwrap_or(self.config.cues.sound_volume);
                if sound_on && volume > 0 {
                    let btn_y = card2_y + ROW_H * 2.0 + 8.0;
                    hits.push(HitRegion {
                        rect: RectF {
                            X: x + CARD_W - 156.0,
                            Y: btn_y,
                            Width: 66.0,
                            Height: 28.0,
                        },
                        target: Target::PreviewFocusSound,
                        scrollable: true,
                    });
                    hits.push(HitRegion {
                        rect: RectF {
                            X: x + CARD_W - 82.0,
                            Y: btn_y,
                            Width: 66.0,
                            Height: 28.0,
                        },
                        target: Target::PreviewBedtimeSound,
                        scrollable: true,
                    });
                }
                y = card2_y + ROW_H * 3.0 + 16.0;
            }
            SettingsTab::Bedtime => {
                let enabled = self.config.bedtime.enabled;
                let show_evening =
                    enabled && (self.bedtime.in_evening_window || self.bedtime.skipped_tonight);
                // Section: 计划
                y += 22.0;
                let card1_y = y;
                hits.push(HitRegion {
                    rect: RectF {
                        X: x + CARD_W - 16.0 - ui::TOGGLE_W - 6.0,
                        Y: card1_y + 6.0,
                        Width: ui::TOGGLE_W + 12.0,
                        Height: ROW_H - 12.0,
                    },
                    target: Target::BedtimeToggle,
                    scrollable: true,
                });
                push_stepper_hits(
                    &mut hits,
                    stepper_rect(x, card1_y + ROW_H),
                    StepperId::BedtimeTime,
                    !enabled,
                );
                let chips_y = card1_y + ROW_H * 2.0 + 2.0;
                if enabled {
                    let chip_gap = 6.0;
                    let chip_w = (CARD_W - 32.0 - chip_gap * 4.0) / 5.0;
                    for (i, mins) in QUICK_BEDTIMES.into_iter().enumerate() {
                        hits.push(HitRegion {
                            rect: RectF {
                                X: x + 16.0 + i as f32 * (chip_w + chip_gap),
                                Y: chips_y,
                                Width: chip_w,
                                Height: 26.0,
                            },
                            target: Target::QuickBedtime(mins),
                            scrollable: true,
                        });
                    }
                }
                let mut card1_h = ROW_H * 2.0 + 34.0 + 26.0;
                if show_evening {
                    let evening_y = card1_y + card1_h;
                    hits.push(HitRegion {
                        rect: RectF {
                            X: x + CARD_W - 102.0,
                            Y: evening_y + 8.0,
                            Width: 86.0,
                            Height: 28.0,
                        },
                        target: Target::SkipOrResumeTonight,
                        scrollable: true,
                    });
                    card1_h += ROW_H;
                }
                y = card1_y + card1_h + 14.0;

                // Section: 到点与延后
                y += 22.0;
                let card2_y = y;
                if enabled {
                    hits.push(HitRegion {
                        rect: RectF {
                            X: x + CARD_W - 16.0 - ui::TOGGLE_W - 6.0,
                            Y: card2_y + 6.0,
                            Width: ui::TOGGLE_W + 12.0,
                            Height: ROW_H - 12.0,
                        },
                        target: Target::VeilToggle,
                        scrollable: true,
                    });
                }
                push_stepper_hits(
                    &mut hits,
                    stepper_rect(x, card2_y + ROW_H),
                    StepperId::FirstSnooze,
                    !enabled,
                );
                push_stepper_hits(
                    &mut hits,
                    stepper_rect(x, card2_y + ROW_H * 2.0),
                    StepperId::RepeatSnooze,
                    !enabled,
                );
                y = card2_y + ROW_H * 3.0 + 16.0;
            }
            SettingsTab::Presence => {
                // Section: 检测模式
                y += 22.0;
                let card1_y = y;
                let seg_rect = RectF {
                    X: x + CARD_W - 216.0,
                    Y: card1_y + 7.0,
                    Width: 200.0,
                    Height: 30.0,
                };
                for (i, cell) in ui::segmented_rects::<3>(seg_rect).into_iter().enumerate() {
                    hits.push(HitRegion {
                        rect: cell,
                        target: Target::AwayMode(i),
                        scrollable: true,
                    });
                }
                y = card1_y + ROW_H + 26.0 + 14.0;

                // Section: 无操作判定
                y += 22.0;
                let card2_y = y;
                let auto_only = self.config.presence.mode == AwayMode::Auto;
                push_stepper_hits(
                    &mut hits,
                    stepper_rect(x, card2_y),
                    StepperId::IdlePause,
                    !auto_only,
                );
                push_stepper_hits(
                    &mut hits,
                    stepper_rect(x, card2_y + ROW_H),
                    StepperId::CycleReset,
                    !auto_only,
                );
                if auto_only {
                    hits.push(HitRegion {
                        rect: RectF {
                            X: x + CARD_W - 16.0 - ui::TOGGLE_W - 6.0,
                            Y: card2_y + ROW_H * 2.0 + 6.0,
                            Width: ui::TOGGLE_W + 12.0,
                            Height: ROW_H - 12.0,
                        },
                        target: Target::IdleNudgeToggle,
                        scrollable: true,
                    });
                }
                y = card2_y + ROW_H * 3.0 + 16.0;
            }
            SettingsTab::General => {
                // Section: 系统
                y += 22.0;
                let card1_y = y;
                match self.autostart {
                    StartupState::Ready(_) => {
                        hits.push(HitRegion {
                            rect: RectF {
                                X: x + CARD_W - 16.0 - ui::TOGGLE_W - 6.0,
                                Y: card1_y + 6.0,
                                Width: ui::TOGGLE_W + 12.0,
                                Height: ROW_H - 12.0,
                            },
                            target: Target::AutostartToggle,
                            scrollable: true,
                        });
                    }
                    StartupState::Unavailable => {
                        hits.push(HitRegion {
                            rect: RectF {
                                X: x + CARD_W - 76.0,
                                Y: card1_y + 8.0,
                                Width: 60.0,
                                Height: 28.0,
                            },
                            target: Target::AutostartRetry,
                            scrollable: true,
                        });
                    }
                    StartupState::Loading | StartupState::Applying => {}
                }
                let autostart_err_h = if self.settings_state.autostart_error.is_some() {
                    22.0
                } else {
                    0.0
                };
                let dock_row_y = card1_y + ROW_H + autostart_err_h;
                hits.push(HitRegion {
                    rect: RectF {
                        X: x + CARD_W - 96.0,
                        Y: dock_row_y + 8.0,
                        Width: 80.0,
                        Height: 28.0,
                    },
                    target: Target::ResetPosition,
                    scrollable: true,
                });
                y = dock_row_y + ROW_H + 14.0;

                // Section: 应用
                y += 22.0;
                let card2_y = y;
                let update_busy = matches!(
                    self.update_state,
                    UpdateState::Checking { .. }
                        | UpdateState::Updating(_)
                        | UpdateState::ReadyToRestart(_)
                );
                if !update_busy {
                    let btn_w = match self.update_state {
                        UpdateState::Available(_) => 106.0,
                        _ => 84.0,
                    };
                    hits.push(HitRegion {
                        rect: RectF {
                            X: x + CARD_W - 16.0 - btn_w,
                            Y: card2_y + 8.0,
                            Width: btn_w,
                            Height: 28.0,
                        },
                        target: Target::UpdateAction,
                        scrollable: true,
                    });
                }
                let update_err_h = if self.settings_state.update_error.is_some()
                    || matches!(
                        self.update_state,
                        UpdateState::CheckFailed(_) | UpdateState::UpdateFailed(_, _)
                    )
                {
                    22.0
                } else {
                    0.0
                };
                let cfg_row_y = card2_y + ROW_H + update_err_h;
                hits.push(HitRegion {
                    rect: RectF {
                        X: x + CARD_W - 96.0,
                        Y: cfg_row_y + 8.0,
                        Width: 80.0,
                        Height: 28.0,
                    },
                    target: Target::OpenConfigDir,
                    scrollable: true,
                });
                let reset_row_y = cfg_row_y + ROW_H;
                let confirming = self
                    .settings_state
                    .reset_confirm_until
                    .is_some_and(|until| self.tick_now < until);
                let reset_w = if confirming { 94.0 } else { 84.0 };
                hits.push(HitRegion {
                    rect: RectF {
                        X: x + CARD_W - 16.0 - reset_w,
                        Y: reset_row_y + 8.0,
                        Width: reset_w,
                        Height: 28.0,
                    },
                    target: Target::ResetDefaults,
                    scrollable: true,
                });
                y = reset_row_y + ROW_H + 16.0;
            }
        }

        let content_height = y - CONTENT_Y;
        (hits, content_height, slider_rect)
    }
}

impl App {
    fn settings_hit_at(&self, x: f32, y: f32, tick_now: u64) -> Option<Target> {
        let (hits, _, _) = self.settings_paint_ctx(tick_now).settings_hit_regions();
        let viewport_h = self.settings_state.viewport_h();
        let in_content = x >= CONTENT_X
            && x <= CONTENT_X + CONTENT_W
            && y >= CONTENT_Y
            && y <= CONTENT_Y + viewport_h;
        for region in hits {
            if region.scrollable {
                if !in_content {
                    continue;
                }
                let shifted = RectF {
                    Y: region.rect.Y - self.settings_state.scroll_y,
                    ..region.rect
                };
                if ui::rect_contains(shifted, x, y) {
                    return Some(region.target);
                }
            } else if ui::rect_contains(region.rect, x, y) {
                return Some(region.target);
            }
        }
        None
    }

    fn settings_can_drag_window(&self, x: f32, y: f32) -> bool {
        let win_h = self.settings_state.win_h;
        let in_shell = x >= PAD && x <= PAD + WIN_W && y >= PAD && y <= PAD + win_h;
        if !in_shell {
            return false;
        }
        let in_header = y <= PAD + HEADER_H;
        let in_sidebar = x <= PAD + SIDEBAR_W;
        in_header || in_sidebar
    }

    pub(super) fn draw_settings(&mut self, tick_now: u64) {
        if !self.settings_state.shown {
            return;
        }
        let (_, content_height, slider_rect) =
            self.settings_paint_ctx(tick_now).settings_hit_regions();
        self.settings_state.content_height = content_height;
        self.settings_state.slider_rect = slider_rect;
        self.settings_state.clamp_scroll();

        let Some(surface) = self.settings_state.surface.as_ref() else {
            return;
        };
        paint_settings_surface(surface, &self.settings_paint_ctx(tick_now));

        let pos = self.settings_state.position.unwrap_or_default();
        let t = ease_out_cubic(self.settings_state.open_alpha);
        let slide = ((1.0 - t) * 6.0 * self.settings_state.scale).round() as i32;
        let alpha = (t * 255.0).round().clamp(1.0, 255.0) as u8;
        surface.present_alpha(self.settings, pos.x, pos.y + slide, alpha);
    }
}

fn paint_settings_surface(surface: &Surface, ctx: &SettingsPaintCtx<'_>) {
    surface.clear(0);

    let win_h = ctx.settings_state.win_h;
    let viewport_h = ctx.settings_state.viewport_h();
    let tab = ctx.settings_state.tab;
    let accent = tab.accent();
    ui::draw_glass_shell(surface, PAD, WIN_W, win_h, RADIUS, Some(tab.glow()));

    // Sidebar recessed glass surface clipped to window shape
    {
        let shell = surface.rounded_path(PAD, PAD, WIN_W, win_h, RADIUS);
        surface.clip_path(&shell);
        surface.rect(PAD, PAD, SIDEBAR_W, win_h, 0x48090b10);
        surface.rect(PAD + SIDEBAR_W, PAD, 1.0, win_h, 0x18ffffff);
        surface.reset_clip();
    }

    // Brand title in sidebar header
    surface.text_aligned(
        "LullNudge",
        ui::FONT_NUM,
        14.5,
        true,
        RectF {
            X: PAD + 18.0,
            Y: PAD + 10.0,
            Width: SIDEBAR_W - 24.0,
            Height: 28.0,
        },
        0xffe4eaf4,
        StringAlignmentNear,
    );

    // Animated active nav pill
    let nav_pill = RectF {
        X: PAD + 10.0,
        Y: ctx.settings_state.nav_y,
        Width: SIDEBAR_W - 20.0,
        Height: NAV_ITEM_H,
    };
    surface.fill_rounded_rect(
        nav_pill.X,
        nav_pill.Y,
        nav_pill.Width,
        nav_pill.Height,
        8.0,
        accent.argb(0.18),
    );
    surface.stroke_rounded_rect(
        nav_pill.X + 0.5,
        nav_pill.Y + 0.5,
        nav_pill.Width - 1.0,
        nav_pill.Height - 1.0,
        8.0,
        accent.lerp(Rgb::new(255, 255, 255), 0.35).argb(0.32),
        1.0,
    );
    // Subtle left accent bar on active nav item
    surface.fill_rounded_rect(
        nav_pill.X + 2.5,
        nav_pill.Y + 8.0,
        2.5,
        nav_pill.Height - 16.0,
        1.25,
        accent.argb(0.95),
    );

    // Sidebar tab items
    for item in SettingsTab::ALL {
        let rect = item.nav_rect();
        let active = item == tab;
        let hovered = ctx.settings_state.hovered == Some(Target::Tab(item));
        if hovered && !active {
            surface.fill_rounded_rect(rect.X, rect.Y, rect.Width, rect.Height, 8.0, 0x12ffffff);
        }
        let icon_color = if active {
            accent.lerp(Rgb::new(255, 255, 255), 0.35).argb(1.0)
        } else if hovered {
            0xffe8eef6
        } else {
            ui::TEXT_MUTED
        };
        let text_color = if active {
            0xffffffff
        } else if hovered {
            0xffe8eef6
        } else {
            ui::TEXT_SECONDARY
        };
        ui::draw_tab_icon(
            surface,
            rect.X + 20.0,
            rect.Y + rect.Height * 0.5,
            item.icon(),
            icon_color,
        );
        surface.text_aligned(
            item.title(),
            ui::FONT_UI,
            13.5,
            active,
            RectF {
                X: rect.X + 35.0,
                Y: rect.Y,
                Width: rect.Width - 40.0,
                Height: rect.Height,
            },
            text_color,
            StringAlignmentNear,
        );
    }

    // Right header: active page title + close button
    surface.text_aligned(
        tab.title(),
        ui::FONT_UI,
        15.5,
        true,
        RectF {
            X: CONTENT_X + INNER_PAD,
            Y: PAD + 10.0,
            Width: 260.0,
            Height: 28.0,
        },
        0xffffffff,
        StringAlignmentNear,
    );
    let close_rect = close_button_rect();
    let close_hover = ctx.settings_state.hovered == Some(Target::Close);
    let close_press = ctx.settings_state.pressed == Some(Target::Close);
    if close_hover || close_press {
        surface.fill_rounded_rect(
            close_rect.X,
            close_rect.Y,
            close_rect.Width,
            close_rect.Height,
            7.0,
            if close_press { 0x30ffffff } else { 0x1cffffff },
        );
    }
    ui::draw_close_icon(
        surface,
        close_rect.X + close_rect.Width * 0.5,
        close_rect.Y + close_rect.Height * 0.5,
        4.5,
        if close_hover || close_press {
            0xffffffff
        } else {
            ui::TEXT_MUTED
        },
    );

    // Content viewport (clipped for smooth scroll)
    surface.clip_rect(CONTENT_X, CONTENT_Y, CONTENT_W, viewport_h);
    let x = CONTENT_X + INNER_PAD;
    let y0 = CONTENT_Y + 4.0 - ctx.settings_state.scroll_y;
    match tab {
        SettingsTab::Focus => ctx.paint_focus_tab(surface, x, y0),
        SettingsTab::Cues => ctx.paint_cues_tab(surface, x, y0),
        SettingsTab::Bedtime => ctx.paint_bedtime_tab(surface, x, y0),
        SettingsTab::Presence => ctx.paint_presence_tab(surface, x, y0),
        SettingsTab::General => ctx.paint_general_tab(surface, x, y0),
    }

    // Subtle scrollbar when content overflows
    let max_scroll = ctx.settings_state.max_scroll();
    if max_scroll > 1.0 {
        let track_h = (viewport_h - 16.0).max(24.0);
        let thumb_h =
            (track_h * (viewport_h / ctx.settings_state.content_height)).clamp(28.0, track_h);
        let ratio = (ctx.settings_state.scroll_y / max_scroll).clamp(0.0, 1.0);
        let thumb_y = CONTENT_Y + 8.0 + (track_h - thumb_h) * ratio;
        surface.fill_rounded_rect(
            CONTENT_X + CONTENT_W - 7.0,
            thumb_y,
            3.0,
            thumb_h,
            1.5,
            0x36ffffff,
        );
    }
    surface.reset_clip();

    // Inline save error footer if writing config.ini failed
    if let Some(err) = ctx.settings_state.save_error.as_deref() {
        let bar = RectF {
            X: CONTENT_X + INNER_PAD,
            Y: PAD + win_h - 28.0,
            Width: CARD_W,
            Height: 22.0,
        };
        surface.fill_rounded_rect(bar.X, bar.Y, bar.Width, bar.Height, 6.0, 0x38ff5c54);
        surface.text_aligned(
            &format!("保存失败：{err}"),
            ui::FONT_UI,
            12.0,
            false,
            RectF {
                X: bar.X + 10.0,
                Y: bar.Y,
                Width: bar.Width - 20.0,
                Height: bar.Height,
            },
            0xffffcac4,
            StringAlignmentNear,
        );
    }
}

impl SettingsPaintCtx<'_> {
    fn paint_focus_tab(&self, surface: &Surface, x: f32, mut y: f32) {
        let cfg = self.config.focus;
        let accent = SettingsTab::Focus.accent();

        // Liquid Focus Rhythm Timeline Card
        let tl_card = RectF {
            X: x,
            Y: y,
            Width: CARD_W,
            Height: 76.0,
        };
        ui::draw_group_card(surface, tl_card);
        self.paint_focus_timeline(surface, tl_card, cfg);
        y += 76.0 + 14.0;

        // Section 1: 节奏
        section_header(surface, x, y, "节奏");
        y += 22.0;
        let card1 = RectF {
            X: x,
            Y: y,
            Width: CARD_W,
            Height: ROW_H * 3.0,
        };
        ui::draw_group_card(surface, card1);

        // Row 0: Presets
        row_label(surface, x, y, "预设", false);
        let active_preset = cfg.matching_preset();
        let chip_y = y + 9.0;
        let chip_h = 26.0;
        let chip_gap = 6.0;
        let chips_x = x + 98.0;
        let chips_w = CARD_W - 114.0;
        let chip_w = (chips_w - chip_gap * 3.0) / 4.0;
        for (i, preset) in FocusPreset::ALL.into_iter().enumerate() {
            let rect = RectF {
                X: chips_x + i as f32 * (chip_w + chip_gap),
                Y: chip_y,
                Width: chip_w,
                Height: chip_h,
            };
            ui::draw_chip(
                surface,
                rect,
                preset_label(preset),
                active_preset == Some(preset),
                self.settings_state.hovered == Some(Target::Preset(preset)),
                false,
                accent,
                false,
            );
        }

        // Row 1: Work mins
        row_divider(surface, x, y + ROW_H);
        row_label(surface, x, y + ROW_H, "专注时长", false);
        self.paint_stepper(
            surface,
            stepper_rect(x, y + ROW_H),
            StepperId::WorkMins,
            &format!("{} 分钟", cfg.work_mins),
            cfg.work_mins <= 5,
            cfg.work_mins >= 120,
            false,
            accent,
            false,
        );

        // Row 2: Bonus mins
        row_divider(surface, x, y + ROW_H * 2.0);
        row_label(surface, x, y + ROW_H * 2.0, "双倍窗口", false);
        let max_bonus = 15.min(cfg.work_mins.saturating_sub(1));
        let bonus_text = if cfg.bonus_mins == 0 {
            "关闭".to_owned()
        } else {
            format!("±{} 分钟", cfg.bonus_mins)
        };
        self.paint_stepper(
            surface,
            stepper_rect(x, y + ROW_H * 2.0),
            StepperId::BonusMins,
            &bonus_text,
            cfg.bonus_mins == 0,
            cfg.bonus_mins >= max_bonus,
            false,
            Palette::GOLD.mid,
            false,
        );

        y += ROW_H * 3.0 + 14.0;

        // Section 2: 休息
        section_header(surface, x, y, "休息");
        y += 22.0;
        let card2 = RectF {
            X: x,
            Y: y,
            Width: CARD_W,
            Height: ROW_H * 3.0,
        };
        ui::draw_group_card(surface, card2);

        // Row 0: Short rest
        row_label(surface, x, y, "小休息", false);
        self.paint_stepper(
            surface,
            stepper_rect(x, y),
            StepperId::ShortRestSecs,
            &format_short_rest(cfg.short_rest_secs),
            cfg.short_rest_secs <= 10,
            cfg.short_rest_secs >= 600,
            false,
            accent,
            false,
        );

        // Row 1: Long rest
        row_divider(surface, x, y + ROW_H);
        row_label(surface, x, y + ROW_H, "大休息", false);
        self.paint_stepper(
            surface,
            stepper_rect(x, y + ROW_H),
            StepperId::LongRestMins,
            &format!("{} 分钟", cfg.long_rest_mins),
            cfg.long_rest_mins <= 1,
            cfg.long_rest_mins >= 60,
            false,
            accent,
            false,
        );

        // Row 2: Interval
        row_divider(surface, x, y + ROW_H * 2.0);
        row_label(surface, x, y + ROW_H * 2.0, "大休息间隔", false);
        let interval_text = if cfg.long_rest_interval == 1 {
            "每轮".to_owned()
        } else {
            format!("每 {} 轮", cfg.long_rest_interval)
        };
        self.paint_stepper(
            surface,
            stepper_rect(x, y + ROW_H * 2.0),
            StepperId::LongRestInterval,
            &interval_text,
            cfg.long_rest_interval <= 1,
            cfg.long_rest_interval >= 8,
            false,
            accent,
            false,
        );
    }

    fn paint_focus_timeline(&self, surface: &Surface, card: RectF, cfg: FocusConfig) {
        let bar_x = card.X + 16.0;
        let bar_y = card.Y + 29.0;
        let bar_w = card.Width - 32.0;
        let bar_h = 10.0;

        // Top compact legend: left phase summary, right rest cycle summary
        let cycle_summary = if cfg.long_rest_interval == 1 {
            format!("每轮 {} 分钟", cfg.long_rest_mins)
        } else {
            format!(
                "{} × {} → {} 分钟",
                format_short_rest(cfg.short_rest_secs),
                cfg.long_rest_interval - 1,
                cfg.long_rest_mins
            )
        };
        surface.text_aligned(
            "时间轴",
            ui::FONT_UI,
            12.0,
            false,
            RectF {
                X: bar_x,
                Y: card.Y + 6.0,
                Width: 80.0,
                Height: 18.0,
            },
            ui::TEXT_MUTED,
            StringAlignmentNear,
        );
        surface.text_aligned(
            &cycle_summary,
            ui::FONT_UI,
            12.0,
            false,
            RectF {
                X: bar_x + 90.0,
                Y: card.Y + 6.0,
                Width: bar_w - 90.0,
                Height: 18.0,
            },
            ui::TEXT_SECONDARY,
            StringAlignmentFar,
        );

        // Proportional liquid bar: Blue (0..golden_start) | Gold (golden_start..limit) | Red tail
        let tail_secs = (cfg.work_secs() / 4).clamp(3 * 60, 10 * 60);
        let total_secs = (cfg.limit_secs() + tail_secs).max(1) as f32;
        let blue_w = (cfg.golden_start_secs() as f32 / total_secs) * bar_w;
        let gold_w = ((cfg.limit_secs() - cfg.golden_start_secs()) as f32 / total_secs) * bar_w;
        let red_x = bar_x + blue_w + gold_w;
        let red_w = (bar_x + bar_w - red_x).max(0.0);

        let bar_path = surface.rounded_path(bar_x, bar_y, bar_w, bar_h, 5.0);
        let saved_clip = surface.save_graphics();
        surface.intersect_clip_path(&bar_path);
        if blue_w > 0.5 {
            surface.fill_linear_gradient_rect(
                bar_x,
                bar_y,
                blue_w + 1.0,
                bar_h,
                PointF { X: bar_x, Y: bar_y },
                PointF {
                    X: bar_x + blue_w,
                    Y: bar_y,
                },
                &[Palette::BLUE.bottom.argb(0.95), Palette::BLUE.top.argb(0.95)],
                &[0.0, 1.0],
            );
        }
        if gold_w > 0.5 {
            surface.fill_linear_gradient_rect(
                bar_x + blue_w,
                bar_y,
                gold_w + 1.0,
                bar_h,
                PointF {
                    X: bar_x + blue_w,
                    Y: bar_y,
                },
                PointF {
                    X: bar_x + blue_w + gold_w,
                    Y: bar_y,
                },
                &[
                    Palette::GOLD.mid.argb(0.96),
                    Palette::GOLD.top.argb(0.98),
                    Palette::AMBER.mid.argb(0.96),
                ],
                &[0.0, 0.55, 1.0],
            );
        }
        if red_w > 0.5 {
            surface.fill_linear_gradient_rect(
                red_x,
                bar_y,
                red_w,
                bar_h,
                PointF { X: red_x, Y: bar_y },
                PointF {
                    X: red_x + red_w,
                    Y: bar_y,
                },
                &[Palette::RED.mid.argb(0.90), Palette::RED.bottom.argb(0.55)],
                &[0.0, 1.0],
            );
        }
        // Subtle specular top line along the liquid bar
        surface.fill_linear_gradient_rect(
            bar_x,
            bar_y,
            bar_w,
            3.5,
            PointF { X: bar_x, Y: bar_y },
            PointF {
                X: bar_x,
                Y: bar_y + 3.5,
            },
            &[0x44ffffff, 0x00ffffff],
            &[0.0, 1.0],
        );
        surface.restore_graphics(saved_clip);

        // Crisp marker tick at optimal work_secs
        let opt_x = bar_x + (cfg.work_secs() as f32 / total_secs) * bar_w;
        surface.line(opt_x, bar_y - 2.0, opt_x, bar_y + bar_h + 2.0, 0xe8ffffff, 1.4);

        // Bottom timestamps: cleanly spaced without overlap
        let tick_y = bar_y + bar_h + 8.0;
        surface.text_aligned(
            "00:00",
            ui::FONT_NUM,
            12.0,
            false,
            RectF {
                X: bar_x,
                Y: tick_y,
                Width: 46.0,
                Height: 18.0,
            },
            ui::TEXT_MUTED,
            StringAlignmentNear,
        );
        let right_label = if cfg.bonus_mins > 0 {
            format!(
                "双倍 {}–{} · 超时 {}+",
                format_mins_secs(cfg.golden_start_secs()),
                format_mins_secs(cfg.limit_secs()),
                format_mins_secs(cfg.limit_secs())
            )
        } else {
            format!("专注 {} · 超时 {}+", format_mins_secs(cfg.work_secs()), format_mins_secs(cfg.work_secs()))
        };
        surface.text_aligned(
            &right_label,
            ui::FONT_UI,
            12.0,
            false,
            RectF {
                X: bar_x + 50.0,
                Y: tick_y,
                Width: bar_w - 50.0,
                Height: 18.0,
            },
            if cfg.bonus_mins > 0 {
                Palette::GOLD.accent_text.argb(1.0)
            } else {
                ui::TEXT_SECONDARY
            },
            StringAlignmentFar,
        );
    }

    fn paint_cues_tab(&self, surface: &Surface, x: f32, mut y: f32) {
        let cues = self.config.cues;
        let accent = SettingsTab::Cues.accent();
        let is_auto = cues.visual_cue_mode == VisualCueMode::Auto;
        let auto_extra = if is_auto { 22.0 } else { 0.0 };

        // Section 1: 视觉
        section_header(surface, x, y, "视觉");
        y += 22.0;
        let card1_h = ROW_H * 2.0 + auto_extra;
        ui::draw_group_card(
            surface,
            RectF {
                X: x,
                Y: y,
                Width: CARD_W,
                Height: card1_h,
            },
        );

        row_label(surface, x, y, "视觉增强", false);
        let hovered_seg = match self.settings_state.hovered {
            Some(Target::VisualCue(i)) => Some(i),
            _ => None,
        };
        ui::draw_segmented(
            surface,
            RectF {
                X: x + CARD_W - 216.0,
                Y: y + 7.0,
                Width: 200.0,
                Height: 30.0,
            },
            ["自动", "标准", "增强"],
            visual_mode_index(cues.visual_cue_mode),
            self.settings_state.anim_visual_seg,
            hovered_seg,
            false,
            accent,
        );

        if is_auto {
            let status = if self.visual_cue_level.is_enhanced() {
                "系统静音时自动增强（当前：增强）"
            } else {
                "系统静音时自动增强（当前：标准）"
            };
            surface.text_aligned(
                status,
                ui::FONT_UI,
                12.0,
                false,
                RectF {
                    X: x + 16.0,
                    Y: y + ROW_H - 4.0,
                    Width: CARD_W - 32.0,
                    Height: 20.0,
                },
                if self.visual_cue_level.is_enhanced() {
                    Palette::BLUE.accent_text.argb(1.0)
                } else {
                    ui::TEXT_MUTED
                },
                StringAlignmentNear,
            );
        }

        let preview_y = y + ROW_H + auto_extra;
        row_divider(surface, x, preview_y);
        row_label(surface, x, preview_y, "效果预览", false);
        ui::draw_button(
            surface,
            RectF {
                X: x + CARD_W - 106.0,
                Y: preview_y + 8.0,
                Width: 90.0,
                Height: 28.0,
            },
            "试看光效",
            ButtonStyle::Accent(accent),
            self.settings_state.hovered == Some(Target::PreviewVisual),
            self.settings_state.pressed == Some(Target::PreviewVisual),
            false,
        );

        y += card1_h + 14.0;

        // Section 2: 提示音
        section_header(surface, x, y, "提示音");
        y += 22.0;
        ui::draw_group_card(
            surface,
            RectF {
                X: x,
                Y: y,
                Width: CARD_W,
                Height: ROW_H * 3.0,
            },
        );

        // Row 0: Sound toggle
        row_label(surface, x, y, "提示音", false);
        ui::draw_toggle(
            surface,
            x + CARD_W - 16.0 - ui::TOGGLE_W,
            y + (ROW_H - ui::TOGGLE_H) * 0.5,
            self.settings_state.anim_sound_toggle,
            self.settings_state.hovered == Some(Target::SoundToggle),
            false,
            accent,
        );

        // Row 1: Volume slider
        let sound_on = cues.sound_enabled;
        let vol = self.settings_state.draft_volume.unwrap_or(cues.sound_volume);
        row_divider(surface, x, y + ROW_H);
        row_label(surface, x, y + ROW_H, "音量", !sound_on);
        ui::draw_slider(
            surface,
            RectF {
                X: x + CARD_W - 214.0,
                Y: y + ROW_H + 8.0,
                Width: 150.0,
                Height: 28.0,
            },
            f32::from(vol) / 100.0,
            self.settings_state.hovered == Some(Target::VolumeSlider),
            self.settings_state.slider_dragging,
            !sound_on,
            accent,
        );
        surface.text_aligned(
            &format!("{vol}%"),
            ui::FONT_NUM,
            13.0,
            false,
            RectF {
                X: x + CARD_W - 58.0,
                Y: y + ROW_H,
                Width: 42.0,
                Height: ROW_H,
            },
            if sound_on {
                ui::TEXT_SECONDARY
            } else {
                ui::TEXT_DISABLED
            },
            StringAlignmentFar,
        );

        // Row 2: Sound preview
        let can_preview = sound_on && vol > 0;
        row_divider(surface, x, y + ROW_H * 2.0);
        row_label(surface, x, y + ROW_H * 2.0, "试听", !can_preview);
        let btn_y = y + ROW_H * 2.0 + 8.0;
        ui::draw_button(
            surface,
            RectF {
                X: x + CARD_W - 156.0,
                Y: btn_y,
                Width: 66.0,
                Height: 28.0,
            },
            "专注",
            ButtonStyle::Secondary,
            self.settings_state.hovered == Some(Target::PreviewFocusSound),
            self.settings_state.pressed == Some(Target::PreviewFocusSound),
            !can_preview,
        );
        ui::draw_button(
            surface,
            RectF {
                X: x + CARD_W - 82.0,
                Y: btn_y,
                Width: 66.0,
                Height: 28.0,
            },
            "就寝",
            ButtonStyle::Secondary,
            self.settings_state.hovered == Some(Target::PreviewBedtimeSound),
            self.settings_state.pressed == Some(Target::PreviewBedtimeSound),
            !can_preview,
        );
    }

    fn paint_bedtime_tab(&self, surface: &Surface, x: f32, mut y: f32) {
        let cfg = self.config.bedtime;
        let enabled = cfg.enabled;
        let accent = SettingsTab::Bedtime.accent();
        let show_evening =
            enabled && (self.bedtime.in_evening_window || self.bedtime.skipped_tonight);

        // Section 1: 计划
        section_header(surface, x, y, "计划");
        y += 22.0;
        let card1_h = ROW_H * 2.0 + 34.0 + 26.0 + if show_evening { ROW_H } else { 0.0 };
        ui::draw_group_card(
            surface,
            RectF {
                X: x,
                Y: y,
                Width: CARD_W,
                Height: card1_h,
            },
        );

        // Row 0: Toggle
        row_label(surface, x, y, "就寝提醒", false);
        ui::draw_toggle(
            surface,
            x + CARD_W - 16.0 - ui::TOGGLE_W,
            y + (ROW_H - ui::TOGGLE_H) * 0.5,
            self.settings_state.anim_bedtime_toggle,
            self.settings_state.hovered == Some(Target::BedtimeToggle),
            false,
            accent,
        );

        // Row 1: Bedtime time stepper
        row_divider(surface, x, y + ROW_H);
        row_label(surface, x, y + ROW_H, "就寝时间", !enabled);
        self.paint_stepper(
            surface,
            stepper_rect(x, y + ROW_H),
            StepperId::BedtimeTime,
            &cfg.format_time(),
            false,
            false,
            !enabled,
            accent,
            true,
        );

        // Quick time chips
        let chips_y = y + ROW_H * 2.0 + 2.0;
        let chip_gap = 6.0;
        let chip_w = (CARD_W - 32.0 - chip_gap * 4.0) / 5.0;
        for (i, mins) in QUICK_BEDTIMES.into_iter().enumerate() {
            let rect = RectF {
                X: x + 16.0 + i as f32 * (chip_w + chip_gap),
                Y: chips_y,
                Width: chip_w,
                Height: 26.0,
            };
            ui::draw_chip(
                surface,
                rect,
                &format_clock_minutes(mins as i32),
                cfg.minutes % 1440 == mins,
                self.settings_state.hovered == Some(Target::QuickBedtime(mins)),
                !enabled,
                accent,
                true,
            );
        }

        // Concise schedule line
        let bed_mins = (cfg.minutes % 1440) as i32;
        let wind_str = format_clock_minutes(bed_mins - (WINDDOWN_SECS / 60) as i32);
        let last_str = format_clock_minutes(bed_mins - (LAST_CALL_SECS / 60) as i32);
        let schedule_str = format!("{wind_str} 收尾 · {last_str} 倒计时 · {} 提醒", cfg.format_time());
        surface.text_aligned(
            &schedule_str,
            ui::FONT_UI,
            12.0,
            false,
            RectF {
                X: x + 16.0,
                Y: chips_y + 30.0,
                Width: CARD_W - 32.0,
                Height: 20.0,
            },
            if enabled {
                ui::TEXT_MUTED
            } else {
                ui::TEXT_DISABLED
            },
            StringAlignmentNear,
        );

        // Optional evening skip/resume row
        if show_evening {
            let evening_y = y + ROW_H * 2.0 + 60.0;
            row_divider(surface, x, evening_y);
            row_label(surface, x, evening_y, "今晚状态", false);
            let status = if self.bedtime.skipped_tonight {
                "已跳过"
            } else {
                "按时提醒"
            };
            surface.text_aligned(
                status,
                ui::FONT_UI,
                12.5,
                false,
                RectF {
                    X: x + 140.0,
                    Y: evening_y,
                    Width: CARD_W - 252.0,
                    Height: ROW_H,
                },
                if self.bedtime.skipped_tonight {
                    Palette::TWILIGHT.accent_text.argb(1.0)
                } else {
                    ui::TEXT_MUTED
                },
                StringAlignmentFar,
            );
            ui::draw_button(
                surface,
                RectF {
                    X: x + CARD_W - 102.0,
                    Y: evening_y + 8.0,
                    Width: 86.0,
                    Height: 28.0,
                },
                if self.bedtime.skipped_tonight {
                    "恢复今晚"
                } else {
                    "跳过今晚"
                },
                ButtonStyle::Secondary,
                self.settings_state.hovered == Some(Target::SkipOrResumeTonight),
                self.settings_state.pressed == Some(Target::SkipOrResumeTonight),
                false,
            );
        }

        y += card1_h + 14.0;

        // Section 2: 到点与延后
        section_header(surface, x, y, "到点与延后");
        y += 22.0;
        ui::draw_group_card(
            surface,
            RectF {
                X: x,
                Y: y,
                Width: CARD_W,
                Height: ROW_H * 3.0,
            },
        );

        row_label(surface, x, y, "渐暗夜幕", !enabled);
        ui::draw_toggle(
            surface,
            x + CARD_W - 16.0 - ui::TOGGLE_W,
            y + (ROW_H - ui::TOGGLE_H) * 0.5,
            self.settings_state.anim_veil_toggle,
            self.settings_state.hovered == Some(Target::VeilToggle),
            !enabled,
            accent,
        );

        row_divider(surface, x, y + ROW_H);
        row_label(surface, x, y + ROW_H, "首次延后", !enabled);
        self.paint_stepper(
            surface,
            stepper_rect(x, y + ROW_H),
            StepperId::FirstSnooze,
            &format!("{} 分钟", cfg.first_snooze_mins),
            cfg.first_snooze_mins <= 1,
            cfg.first_snooze_mins >= 60,
            !enabled,
            accent,
            false,
        );

        row_divider(surface, x, y + ROW_H * 2.0);
        row_label(surface, x, y + ROW_H * 2.0, "再次延后", !enabled);
        self.paint_stepper(
            surface,
            stepper_rect(x, y + ROW_H * 2.0),
            StepperId::RepeatSnooze,
            &format!("{} 分钟", cfg.repeat_snooze_mins),
            cfg.repeat_snooze_mins <= 1,
            cfg.repeat_snooze_mins >= 60,
            !enabled,
            accent,
            false,
        );
    }

    fn paint_presence_tab(&self, surface: &Surface, x: f32, mut y: f32) {
        let cfg = self.config.presence;
        let accent = SettingsTab::Presence.accent();

        // Section 1: 检测模式
        section_header(surface, x, y, "检测模式");
        y += 22.0;
        let card1_h = ROW_H + 26.0;
        ui::draw_group_card(
            surface,
            RectF {
                X: x,
                Y: y,
                Width: CARD_W,
                Height: card1_h,
            },
        );
        row_label(surface, x, y, "模式", false);
        let hovered_seg = match self.settings_state.hovered {
            Some(Target::AwayMode(i)) => Some(i),
            _ => None,
        };
        ui::draw_segmented(
            surface,
            RectF {
                X: x + CARD_W - 216.0,
                Y: y + 7.0,
                Width: 200.0,
                Height: 30.0,
            },
            ["自动", "仅锁屏", "关闭"],
            away_mode_index(cfg.mode),
            self.settings_state.anim_away_seg,
            hovered_seg,
            false,
            accent,
        );

        let desc = match cfg.mode {
            AwayMode::Auto => "锁屏、熄屏、睡眠或无操作时暂停",
            AwayMode::LockOnly => "仅在锁屏或睡眠时暂停",
            AwayMode::Off => "始终连续计时",
        };
        surface.text_aligned(
            desc,
            ui::FONT_UI,
            12.0,
            false,
            RectF {
                X: x + 16.0,
                Y: y + ROW_H - 2.0,
                Width: CARD_W - 32.0,
                Height: 20.0,
            },
            ui::TEXT_MUTED,
            StringAlignmentNear,
        );

        y += card1_h + 14.0;

        // Section 2: 无操作判定
        let auto_only = cfg.mode == AwayMode::Auto;
        section_header(surface, x, y, "无操作判定");
        y += 22.0;
        ui::draw_group_card(
            surface,
            RectF {
                X: x,
                Y: y,
                Width: CARD_W,
                Height: ROW_H * 3.0,
            },
        );

        row_label(surface, x, y, "无操作暂停", !auto_only);
        self.paint_stepper(
            surface,
            stepper_rect(x, y),
            StepperId::IdlePause,
            &format!("{} 分钟", cfg.idle_pause_mins),
            cfg.idle_pause_mins <= 1,
            cfg.idle_pause_mins >= 30,
            !auto_only,
            accent,
            false,
        );

        row_divider(surface, x, y + ROW_H);
        row_label(surface, x, y + ROW_H, "重置轮次", !auto_only);
        self.paint_stepper(
            surface,
            stepper_rect(x, y + ROW_H),
            StepperId::CycleReset,
            &format!("{} 分钟", cfg.cycle_reset_mins),
            cfg.cycle_reset_mins <= cfg.idle_pause_mins,
            cfg.cycle_reset_mins >= 60,
            !auto_only,
            accent,
            false,
        );

        row_divider(surface, x, y + ROW_H * 2.0);
        row_label(surface, x, y + ROW_H * 2.0, "闲置提醒", !auto_only);
        ui::draw_toggle(
            surface,
            x + CARD_W - 16.0 - ui::TOGGLE_W,
            y + ROW_H * 2.0 + (ROW_H - ui::TOGGLE_H) * 0.5,
            self.settings_state.anim_idle_nudge_toggle,
            self.settings_state.hovered == Some(Target::IdleNudgeToggle),
            !auto_only,
            accent,
        );
    }

    fn paint_general_tab(&self, surface: &Surface, x: f32, mut y: f32) {
        let accent = SettingsTab::General.accent();

        // Section 1: 系统
        section_header(surface, x, y, "系统");
        y += 22.0;
        let autostart_err = self.settings_state.autostart_error.as_deref();
        let autostart_err_h = if autostart_err.is_some() { 22.0 } else { 0.0 };
        let card1_h = ROW_H * 2.0 + autostart_err_h;
        ui::draw_group_card(
            surface,
            RectF {
                X: x,
                Y: y,
                Width: CARD_W,
                Height: card1_h,
            },
        );

        row_label(surface, x, y, "开机自启动", false);
        match self.autostart {
            StartupState::Loading => {
                surface.text_aligned(
                    "读取中…",
                    ui::FONT_UI,
                    12.5,
                    false,
                    RectF {
                        X: x + 160.0,
                        Y: y,
                        Width: CARD_W - 176.0,
                        Height: ROW_H,
                    },
                    ui::TEXT_MUTED,
                    StringAlignmentFar,
                );
            }
            StartupState::Applying => {
                surface.text_aligned(
                    "应用中…",
                    ui::FONT_UI,
                    12.5,
                    false,
                    RectF {
                        X: x + 160.0,
                        Y: y,
                        Width: CARD_W - 176.0,
                        Height: ROW_H,
                    },
                    Palette::BLUE.accent_text.argb(1.0),
                    StringAlignmentFar,
                );
            }
            StartupState::Ready(_) => {
                ui::draw_toggle(
                    surface,
                    x + CARD_W - 16.0 - ui::TOGGLE_W,
                    y + (ROW_H - ui::TOGGLE_H) * 0.5,
                    self.settings_state.anim_autostart_toggle,
                    self.settings_state.hovered == Some(Target::AutostartToggle),
                    false,
                    accent,
                );
            }
            StartupState::Unavailable => {
                surface.text_aligned(
                    "不可用",
                    ui::FONT_UI,
                    12.5,
                    false,
                    RectF {
                        X: x + 160.0,
                        Y: y,
                        Width: CARD_W - 246.0,
                        Height: ROW_H,
                    },
                    0xffe8ba82,
                    StringAlignmentFar,
                );
                ui::draw_button(
                    surface,
                    RectF {
                        X: x + CARD_W - 76.0,
                        Y: y + 8.0,
                        Width: 60.0,
                        Height: 28.0,
                    },
                    "重试",
                    ButtonStyle::Secondary,
                    self.settings_state.hovered == Some(Target::AutostartRetry),
                    self.settings_state.pressed == Some(Target::AutostartRetry),
                    false,
                );
            }
        }
        if let Some(err) = autostart_err {
            surface.text_aligned(
                err,
                ui::FONT_UI,
                12.0,
                false,
                RectF {
                    X: x + 16.0,
                    Y: y + ROW_H - 4.0,
                    Width: CARD_W - 32.0,
                    Height: 20.0,
                },
                0xfff0c48a,
                StringAlignmentNear,
            );
        }

        let dock_y = y + ROW_H + autostart_err_h;
        row_divider(surface, x, dock_y);
        row_label(surface, x, dock_y, "胶囊位置", false);
        surface.text_aligned(
            edge_label(self.edge),
            ui::FONT_UI,
            12.5,
            false,
            RectF {
                X: x + 160.0,
                Y: dock_y,
                Width: CARD_W - 266.0,
                Height: ROW_H,
            },
            ui::TEXT_MUTED,
            StringAlignmentFar,
        );
        ui::draw_button(
            surface,
            RectF {
                X: x + CARD_W - 96.0,
                Y: dock_y + 8.0,
                Width: 80.0,
                Height: 28.0,
            },
            "重置位置",
            ButtonStyle::Secondary,
            self.settings_state.hovered == Some(Target::ResetPosition),
            self.settings_state.pressed == Some(Target::ResetPosition),
            false,
        );

        y += card1_h + 14.0;

        // Section 2: 应用
        section_header(surface, x, y, "应用");
        y += 22.0;
        let inline_update_err = self.settings_state.update_error.as_deref().or_else(|| {
            match self.update_state {
                UpdateState::CheckFailed(msg) | UpdateState::UpdateFailed(_, msg) => Some(msg.as_str()),
                _ => None,
            }
        });
        let update_err_h = if inline_update_err.is_some() { 22.0 } else { 0.0 };
        let card2_h = ROW_H * 3.0 + update_err_h;
        ui::draw_group_card(
            surface,
            RectF {
                X: x,
                Y: y,
                Width: CARD_W,
                Height: card2_h,
            },
        );

        // Row 0: Version & update
        row_label(surface, x, y, "版本", false);
        let (status_text, status_color, btn_label, btn_w, btn_style, btn_disabled) =
            match self.update_state {
                UpdateState::Idle | UpdateState::UpToDate { manual: false } => (
                    format!("v{CURRENT_VERSION}"),
                    ui::TEXT_MUTED,
                    "检查更新".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    false,
                ),
                UpdateState::Checking { .. } => (
                    format!("v{CURRENT_VERSION} · 检查中…"),
                    ui::TEXT_MUTED,
                    "检查中…".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    true,
                ),
                UpdateState::UpToDate { manual: true } => (
                    format!("v{CURRENT_VERSION} · 已是最新"),
                    Palette::BLUE.accent_text.argb(0.95),
                    "检查更新".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    false,
                ),
                UpdateState::Available(info) => (
                    format!("v{CURRENT_VERSION}"),
                    ui::TEXT_MUTED,
                    format!("更新到 v{}", info.version),
                    106.0,
                    ButtonStyle::Accent(accent),
                    false,
                ),
                UpdateState::Updating(ver) => (
                    format!("正在下载 v{ver}…"),
                    Palette::BLUE.accent_text.argb(0.95),
                    "下载中…".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    true,
                ),
                UpdateState::ReadyToRestart(_) => (
                    "正在重启…".to_owned(),
                    Palette::BLUE.accent_text.argb(1.0),
                    "重启中…".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    true,
                ),
                UpdateState::NoRelease => (
                    format!("v{CURRENT_VERSION} · 暂无发布"),
                    ui::TEXT_MUTED,
                    "检查更新".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    false,
                ),
                UpdateState::CheckFailed(_) => (
                    format!("v{CURRENT_VERSION} · 检查失败"),
                    0xffe8ba82,
                    "重试".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    false,
                ),
                UpdateState::UpdateFailed(info, _) => (
                    format!("v{} 更新失败", info.version),
                    0xffe8ba82,
                    "重试更新".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    false,
                ),
            };
        surface.text_aligned(
            &status_text,
            ui::FONT_UI,
            12.5,
            false,
            RectF {
                X: x + 110.0,
                Y: y,
                Width: CARD_W - 136.0 - btn_w,
                Height: ROW_H,
            },
            status_color,
            StringAlignmentFar,
        );
        ui::draw_button(
            surface,
            RectF {
                X: x + CARD_W - 16.0 - btn_w,
                Y: y + 8.0,
                Width: btn_w,
                Height: 28.0,
            },
            &btn_label,
            btn_style,
            self.settings_state.hovered == Some(Target::UpdateAction),
            self.settings_state.pressed == Some(Target::UpdateAction),
            btn_disabled,
        );
        if let Some(err) = inline_update_err {
            surface.text_aligned(
                err,
                ui::FONT_UI,
                12.0,
                false,
                RectF {
                    X: x + 16.0,
                    Y: y + ROW_H - 4.0,
                    Width: CARD_W - 32.0,
                    Height: 20.0,
                },
                0xfff0c48a,
                StringAlignmentNear,
            );
        }

        // Row 1: Config file
        let cfg_y = y + ROW_H + update_err_h;
        row_divider(surface, x, cfg_y);
        row_label(surface, x, cfg_y, "配置文件", false);
        surface.text_aligned(
            "config.ini",
            ui::FONT_NUM,
            12.5,
            false,
            RectF {
                X: x + 160.0,
                Y: cfg_y,
                Width: CARD_W - 266.0,
                Height: ROW_H,
            },
            ui::TEXT_MUTED,
            StringAlignmentFar,
        );
        ui::draw_button(
            surface,
            RectF {
                X: x + CARD_W - 96.0,
                Y: cfg_y + 8.0,
                Width: 80.0,
                Height: 28.0,
            },
            "打开目录",
            ButtonStyle::Secondary,
            self.settings_state.hovered == Some(Target::OpenConfigDir),
            self.settings_state.pressed == Some(Target::OpenConfigDir),
            false,
        );

        // Row 2: Reset defaults
        let reset_y = cfg_y + ROW_H;
        row_divider(surface, x, reset_y);
        row_label(surface, x, reset_y, "重置设置", false);
        let confirming = self
            .settings_state
            .reset_confirm_until
            .is_some_and(|until| self.tick_now < until);
        let reset_w = if confirming { 94.0 } else { 84.0 };
        ui::draw_button(
            surface,
            RectF {
                X: x + CARD_W - 16.0 - reset_w,
                Y: reset_y + 8.0,
                Width: reset_w,
                Height: 28.0,
            },
            if confirming { "确认恢复？" } else { "恢复默认" },
            if confirming {
                ButtonStyle::Danger
            } else {
                ButtonStyle::Secondary
            },
            self.settings_state.hovered == Some(Target::ResetDefaults),
            self.settings_state.pressed == Some(Target::ResetDefaults),
            false,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn paint_stepper(
        &self,
        surface: &Surface,
        rect: RectF,
        id: StepperId,
        text: &str,
        minus_disabled: bool,
        plus_disabled: bool,
        disabled: bool,
        accent: Rgb,
        numeric: bool,
    ) {
        ui::draw_stepper(
            surface,
            rect,
            text,
            self.settings_state.hovered == Some(Target::Stepper(id, -1)),
            self.settings_state.hovered == Some(Target::Stepper(id, 1)),
            self.settings_state.pressed == Some(Target::Stepper(id, -1)),
            self.settings_state.pressed == Some(Target::Stepper(id, 1)),
            minus_disabled,
            plus_disabled,
            disabled,
            accent,
            numeric,
        );
    }
}

impl App {
    fn apply_settings_config(&mut self, next: AppConfig) {
        match self.apply_config(next) {
            Ok(()) => self.settings_state.save_error = None,
            Err(err) => self.settings_state.save_error = Some(err),
        }
    }

    fn step_setting(&mut self, id: StepperId, dir: i32, fine: bool) {
        let mut next = self.config;
        match id {
            StepperId::WorkMins => {
                let delta = if fine { 1 } else { 5 } * dir;
                let v = (next.focus.work_mins as i32 + delta).clamp(5, 120) as u32;
                next.focus.work_mins = v;
            }
            StepperId::BonusMins => {
                let max_b = 15.min(next.focus.work_mins.saturating_sub(1)) as i32;
                next.focus.bonus_mins = (next.focus.bonus_mins as i32 + dir).clamp(0, max_b) as u32;
            }
            StepperId::ShortRestSecs => {
                let cur = next.focus.short_rest_secs as i32;
                let step = if fine {
                    10
                } else if cur > 60 || (cur == 60 && dir > 0) {
                    30
                } else {
                    10
                };
                next.focus.short_rest_secs = (cur + dir * step).clamp(10, 600) as u32;
            }
            StepperId::LongRestMins => {
                let cur = next.focus.long_rest_mins as i32;
                let step = if fine || (cur < 15 || (cur == 15 && dir < 0)) {
                    1
                } else {
                    5
                };
                next.focus.long_rest_mins = (cur + dir * step).clamp(1, 60) as u32;
            }
            StepperId::LongRestInterval => {
                next.focus.long_rest_interval =
                    (next.focus.long_rest_interval as i32 + dir).clamp(1, 8) as u32;
            }
            StepperId::BedtimeTime => {
                if !next.bedtime.enabled {
                    return;
                }
                let step = if fine { 5 } else { STEP_MINUTES };
                next.bedtime.step_minutes(dir * step);
            }
            StepperId::FirstSnooze => {
                if !next.bedtime.enabled {
                    return;
                }
                let step = if fine { 1 } else { 5 };
                next.bedtime.first_snooze_mins =
                    (next.bedtime.first_snooze_mins as i32 + dir * step).clamp(1, 60) as u32;
            }
            StepperId::RepeatSnooze => {
                if !next.bedtime.enabled {
                    return;
                }
                let step = if fine { 1 } else { 5 };
                next.bedtime.repeat_snooze_mins =
                    (next.bedtime.repeat_snooze_mins as i32 + dir * step).clamp(1, 60) as u32;
            }
            StepperId::IdlePause => {
                if next.presence.mode != AwayMode::Auto {
                    return;
                }
                next.presence.idle_pause_mins =
                    (next.presence.idle_pause_mins as i32 + dir).clamp(1, 30) as u32;
            }
            StepperId::CycleReset => {
                if next.presence.mode != AwayMode::Auto {
                    return;
                }
                let cur = next.presence.cycle_reset_mins as i32;
                let min_v = next.presence.idle_pause_mins as i32;
                let step = if fine || cur < 15 || (cur == 15 && dir < 0) {
                    1
                } else {
                    5
                };
                next.presence.cycle_reset_mins = (cur + dir * step).clamp(min_v, 60) as u32;
            }
        }
        next.normalize();
        if next != self.config {
            self.apply_settings_config(next);
        }
    }

    fn update_slider_from_x(&mut self, x: f32) {
        let rect = self.settings_state.slider_rect;
        let pad = 7.0;
        let track_x = rect.X + pad;
        let track_w = (rect.Width - pad * 2.0).max(1.0);
        let ratio = ((x - track_x) / track_w).clamp(0.0, 1.0);
        let volume = (ratio * 100.0).round() as u8;
        if self.settings_state.draft_volume != Some(volume) {
            self.settings_state.draft_volume = Some(volume);
            self.sound.set_config(self.config.cues.sound_enabled, volume);
        }
    }

    fn commit_draft_volume(&mut self) {
        if let Some(volume) = self.settings_state.draft_volume.take() {
            if volume != self.config.cues.sound_volume {
                let mut next = self.config;
                next.cues.sound_volume = volume;
                if let Err(err) = self.apply_config(next) {
                    self.settings_state.save_error = Some(err);
                    self.sound.set_config(
                        self.config.cues.sound_enabled,
                        self.config.cues.sound_volume,
                    );
                } else {
                    self.settings_state.save_error = None;
                }
            } else {
                self.sound
                    .set_config(self.config.cues.sound_enabled, self.config.cues.sound_volume);
            }
        }
    }

    fn activate_settings_target(&mut self, target: Target, tick_now: u64) {
        if !matches!(target, Target::ResetDefaults) {
            self.settings_state.reset_confirm_until = None;
        }
        match target {
            Target::Close => self.hide_settings(),
            Target::Tab(tab) => {
                self.cancel_settings_interaction();
                self.settings_state.wheel_accum = 0;
                self.settings_state.wheel_target = None;
                if self.settings_state.tab != tab {
                    self.settings_state.tab = tab;
                    self.settings_state.scroll_y = 0.0;
                    self.settings_state.scroll_target = 0.0;
                    if tab == SettingsTab::General {
                        self.autostart.refresh();
                    } else if tab == SettingsTab::Cues {
                        self.refresh_audio_state(true);
                    }
                }
            }
            Target::Preset(preset) => {
                let mut next = self.config;
                next.focus = preset.config();
                self.apply_settings_config(next);
            }
            Target::VisualCue(idx) => {
                let mut next = self.config;
                next.cues.visual_cue_mode = visual_mode_from_index(idx);
                self.apply_settings_config(next);
            }
            Target::PreviewVisual => {
                self.refresh_audio_state(true);
                self.anim.trigger_preview(self.visual_cue_level());
                self.render_work_frame(0.0);
                self.update_timer_cadence();
            }
            Target::SoundToggle => {
                let mut next = self.config;
                next.cues.sound_enabled = !next.cues.sound_enabled;
                self.apply_settings_config(next);
            }
            Target::PreviewFocusSound => {
                self.sound.preview(SoundCue::OptimalRest);
            }
            Target::PreviewBedtimeSound => {
                self.sound.preview(SoundCue::BedtimeWindDown);
            }
            Target::BedtimeToggle => {
                let mut next = self.config;
                next.bedtime.enabled = !next.bedtime.enabled;
                self.apply_settings_config(next);
            }
            Target::QuickBedtime(mins) => {
                if self.config.bedtime.enabled {
                    let mut next = self.config;
                    next.bedtime.minutes = mins % 1440;
                    self.apply_settings_config(next);
                }
            }
            Target::SkipOrResumeTonight => {
                let mut next = self.config;
                next.bedtime.skipped_night =
                    (!self.bedtime.skipped_tonight).then_some(self.bedtime.night_id);
                self.apply_settings_config(next);
            }
            Target::VeilToggle => {
                if self.config.bedtime.enabled {
                    let mut next = self.config;
                    next.bedtime.veil_enabled = !next.bedtime.veil_enabled;
                    self.apply_settings_config(next);
                }
            }
            Target::AwayMode(idx) => {
                let mut next = self.config;
                next.presence.mode = away_mode_from_index(idx);
                self.apply_settings_config(next);
            }
            Target::IdleNudgeToggle => {
                if self.config.presence.mode == AwayMode::Auto {
                    let mut next = self.config;
                    next.presence.idle_nudge_enabled = !next.presence.idle_nudge_enabled;
                    self.apply_settings_config(next);
                }
            }
            Target::AutostartToggle => {
                self.settings_state.autostart_error = None;
                self.autostart.toggle();
            }
            Target::AutostartRetry => {
                self.settings_state.autostart_error = None;
                self.autostart.refresh();
            }
            Target::ResetPosition => {
                if let Err(err) = self.reset_position() {
                    self.settings_state.save_error = Some(err);
                } else {
                    self.settings_state.save_error = None;
                }
            }
            Target::UpdateAction => {
                self.settings_state.update_error = None;
                match self.updater.state() {
                    UpdateState::Available(_) | UpdateState::UpdateFailed(_, _) => {
                        self.updater.install();
                    }
                    UpdateState::Idle
                    | UpdateState::UpToDate { .. }
                    | UpdateState::NoRelease
                    | UpdateState::CheckFailed(_) => {
                        self.updater.check(true);
                    }
                    _ => (),
                }
            }
            Target::OpenConfigDir => match AppConfig::default_path() {
                Ok(path) => {
                    if !path.exists()
                        && let Err(err) = self.config.save_to_path(&path)
                    {
                        self.settings_state.save_error = Some(err);
                        return;
                    }
                    let spawn = if path.exists() {
                        Command::new("explorer.exe")
                            .raw_arg(format!("/select,\"{}\"", path.display()))
                            .spawn()
                    } else if let Some(parent) = path.parent() {
                        Command::new("explorer.exe").arg(parent).spawn()
                    } else {
                        return;
                    };
                    match spawn {
                        Ok(_) => self.settings_state.save_error = None,
                        Err(err) => self.settings_state.save_error = Some(err.to_string()),
                    }
                }
                Err(err) => self.settings_state.save_error = Some(err),
            },
            Target::ResetDefaults => {
                let confirming = self
                    .settings_state
                    .reset_confirm_until
                    .is_some_and(|until| tick_now < until);
                if confirming {
                    self.settings_state.reset_confirm_until = None;
                    let mut next = AppConfig::default();
                    next.dock = self.config.dock;
                    self.apply_settings_config(next);
                } else {
                    self.settings_state.reset_confirm_until = Some(tick_now + RESET_CONFIRM_TICKS);
                }
            }
            Target::Stepper(_, _) | Target::StepperBody(_) | Target::VolumeSlider => (),
        }
    }

    pub(super) fn settings_event(&mut self, message: &MSG) {
        if !self.settings_state.shown {
            return;
        }
        let tick_now = now();
        if matches!(
            message.message,
            WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
        ) {
            self.settings_state.last_activity = Some(tick_now);
        }

        let scale = self.settings_state.scale;
        let client_xy = || {
            let x = (message.lParam as u16 as i16) as f32 / scale;
            let y = ((message.lParam >> 16) as u16 as i16) as f32 / scale;
            (x, y)
        };

        match message.message {
            CLOSE => self.hide_settings(),
            LAYOUT => {
                if self.settings_state.window_drag.is_none() {
                    self.layout_settings();
                }
            }
            WM_LBUTTONDOWN => {
                let (x, y) = client_xy();
                if let Some(target) = self.settings_hit_at(x, y, tick_now) {
                    match target {
                        Target::Stepper(id, dir) => {
                            self.settings_state.pressed = Some(target);
                            self.step_setting(id, dir, false);
                            self.settings_state.hold = Some(StepperHold {
                                id,
                                dir,
                                next_tick: tick_now + HOLD_INITIAL_TICKS,
                            });
                            unsafe { SetCapture(self.settings) };
                        }
                        Target::VolumeSlider => {
                            self.settings_state.slider_dragging = true;
                            self.settings_state.pressed = Some(target);
                            self.update_slider_from_x(x);
                            unsafe { SetCapture(self.settings) };
                        }
                        Target::StepperBody(_) => (),
                        _ => {
                            self.settings_state.pressed = Some(target);
                            unsafe { SetCapture(self.settings) };
                        }
                    }
                    self.draw_settings(tick_now);
                    self.update_timer_cadence();
                } else if self.settings_can_drag_window(x, y) {
                    let mut cursor = POINT::default();
                    unsafe {
                        win(GetCursorPos(&mut cursor));
                        SetCapture(self.settings);
                    }
                    self.settings_state.window_drag = Some(WindowDrag {
                        start_cursor: cursor,
                        start_origin: self.settings_state.position.unwrap_or_default(),
                    });
                }
            }
            WM_MOUSEMOVE => {
                let (x, y) = client_xy();
                if let Some(drag) = self.settings_state.window_drag {
                    if message.wParam & MK_LBUTTON as usize == 0 {
                        self.cancel_settings_interaction();
                        return;
                    }
                    let mut cursor = POINT::default();
                    unsafe {
                        win(GetCursorPos(&mut cursor));
                    }
                    let next_pos = POINT {
                        x: drag.start_origin.x + (cursor.x - drag.start_cursor.x),
                        y: drag.start_origin.y + (cursor.y - drag.start_cursor.y),
                    };
                    self.settings_state.position = Some(next_pos);
                    if let Some(surface) = self.settings_state.surface.as_ref() {
                        surface.present(self.settings, next_pos.x, next_pos.y);
                    }
                    return;
                }
                if self.settings_state.slider_dragging {
                    if message.wParam & MK_LBUTTON as usize == 0 {
                        self.cancel_settings_interaction();
                        self.draw_settings(tick_now);
                        return;
                    }
                    self.update_slider_from_x(x);
                    self.draw_settings(tick_now);
                    return;
                }
                if message.wParam & MK_LBUTTON as usize == 0
                    && (self.settings_state.pressed.is_some() || self.settings_state.hold.is_some())
                {
                    self.cancel_settings_interaction();
                }

                let hovered = self.settings_hit_at(x, y, tick_now);
                if let Some(hold) = self.settings_state.hold
                    && hovered != Some(Target::Stepper(hold.id, hold.dir))
                {
                    self.settings_state.hold = None;
                    self.settings_state.pressed = None;
                    unsafe {
                        if GetCapture() == self.settings {
                            ReleaseCapture();
                        }
                    }
                    self.update_timer_cadence();
                }
                let clickable = hovered.is_some_and(|t| !matches!(t, Target::StepperBody(_)));
                unsafe {
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if clickable { IDC_HAND } else { IDC_ARROW },
                    ));
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.settings,
                        dwHoverTime: 0,
                    });
                }
                if self.settings_state.hovered != hovered {
                    self.settings_state.hovered = hovered;
                    self.draw_settings(tick_now);
                }
            }
            WM_LBUTTONUP => {
                let (x, y) = client_xy();
                if self.settings_state.window_drag.take().is_some() {
                    unsafe {
                        if GetCapture() == self.settings {
                            ReleaseCapture();
                        }
                    }
                    self.layout_settings();
                    return;
                }
                if self.settings_state.slider_dragging {
                    self.settings_state.slider_dragging = false;
                    self.settings_state.pressed = None;
                    unsafe {
                        if GetCapture() == self.settings {
                            ReleaseCapture();
                        }
                    }
                    self.commit_draft_volume();
                    self.draw_settings(tick_now);
                    self.update_timer_cadence();
                    return;
                }
                let had_hold = self.settings_state.hold.take().is_some();
                let pressed = self.settings_state.pressed.take();
                unsafe {
                    if GetCapture() == self.settings {
                        ReleaseCapture();
                    }
                }
                let hovered = self.settings_hit_at(x, y, tick_now);
                self.settings_state.hovered = hovered;
                if !had_hold
                    && let Some(target) = pressed.filter(|&p| hovered == Some(p))
                {
                    self.activate_settings_target(target, tick_now);
                }
                if self.settings_state.shown {
                    self.draw_settings(tick_now);
                    self.update_timer_cadence();
                }
            }
            WM_MOUSEWHEEL => {
                let delta = ((message.wParam >> 16) as u16 as i16) as i32;
                if delta == 0 {
                    return;
                }
                let pos = self.settings_state.position.unwrap_or_default();
                let screen_x = (message.lParam as u16 as i16) as i32;
                let screen_y = ((message.lParam >> 16) as u16 as i16) as i32;
                let x = (screen_x - pos.x) as f32 / scale;
                let y = (screen_y - pos.y) as f32 / scale;
                match self.settings_hit_at(x, y, tick_now) {
                    Some(Target::Stepper(id, _) | Target::StepperBody(id)) => {
                        let norm = Some(Target::StepperBody(id));
                        if self.settings_state.wheel_target != norm {
                            self.settings_state.wheel_target = norm;
                            self.settings_state.wheel_accum = 0;
                        }
                        let notches = consume_wheel_notches(&mut self.settings_state.wheel_accum, delta);
                        if notches != 0 {
                            let dir = notches.signum();
                            for _ in 0..notches.abs() {
                                self.step_setting(id, dir, true);
                            }
                            self.draw_settings(tick_now);
                            self.update_timer_cadence();
                        }
                    }
                    Some(Target::VolumeSlider) if self.config.cues.sound_enabled => {
                        let norm = Some(Target::VolumeSlider);
                        if self.settings_state.wheel_target != norm {
                            self.settings_state.wheel_target = norm;
                            self.settings_state.wheel_accum = 0;
                        }
                        let notches = consume_wheel_notches(&mut self.settings_state.wheel_accum, delta);
                        if notches != 0 {
                            let mut next = self.config;
                            next.cues.sound_volume = (next.cues.sound_volume as i32 + notches * 5)
                                .clamp(0, 100)
                                as u8;
                            self.apply_settings_config(next);
                            self.draw_settings(tick_now);
                            self.update_timer_cadence();
                        }
                    }
                    _ => {
                        self.settings_state.wheel_target = None;
                        self.settings_state.wheel_accum = 0;
                        let max = self.settings_state.max_scroll();
                        if max > 0.5 {
                            self.settings_state.scroll_target = (self.settings_state.scroll_target
                                - (delta as f32 / WHEEL_NOTCH as f32) * 44.0)
                                .clamp(0.0, max);
                            self.draw_settings(tick_now);
                            self.update_timer_cadence();
                        }
                    }
                }
            }
            WM_MOUSELEAVE => {
                self.settings_state.wheel_accum = 0;
                self.settings_state.wheel_target = None;
                if self.settings_state.hovered.take().is_some() {
                    self.draw_settings(tick_now);
                }
            }
            BLUR => {
                let had_active = self.settings_state.window_drag.is_some()
                    || self.settings_state.slider_dragging
                    || self.settings_state.hold.is_some()
                    || self.settings_state.pressed.is_some();
                if had_active {
                    self.cancel_settings_interaction();
                    self.draw_settings(tick_now);
                    self.update_timer_cadence();
                }
            }
            WM_KEYDOWN => match message.wParam as u16 {
                VK_ESCAPE => self.hide_settings(),
                VK_UP | VK_DOWN => {
                    let down = message.wParam as u16 == VK_DOWN;
                    let idx = self.settings_state.tab.index();
                    let next_idx = if down {
                        (idx + 1) % SettingsTab::ALL.len()
                    } else {
                        (idx + SettingsTab::ALL.len() - 1) % SettingsTab::ALL.len()
                    };
                    self.activate_settings_target(
                        Target::Tab(SettingsTab::ALL[next_idx]),
                        tick_now,
                    );
                    self.draw_settings(tick_now);
                    self.update_timer_cadence();
                }
                key @ (0x31..=0x35) => {
                    let idx = (key - 0x31) as usize;
                    self.activate_settings_target(Target::Tab(SettingsTab::ALL[idx]), tick_now);
                    self.draw_settings(tick_now);
                    self.update_timer_cadence();
                }
                _ => (),
            },
            CANCEL_DRAG => {
                self.cancel_settings_interaction();
                self.draw_settings(tick_now);
                self.update_timer_cadence();
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod legibility;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::gdi::GdiPlus;

    #[test]
    fn formatting_helpers_handle_boundaries_cleanly() {
        assert_eq!(format_short_rest(20), "20 秒");
        assert_eq!(format_short_rest(60), "1 分钟");
        assert_eq!(format_short_rest(90), "1 分 30 秒");
        assert_eq!(format_short_rest(300), "5 分钟");
        assert_eq!(format_clock_minutes(23 * 60), "23:00");
        assert_eq!(format_clock_minutes(0), "00:00");
        assert_eq!(format_clock_minutes(-30), "23:30");
        assert_eq!(format_clock_minutes(24 * 60 + 15), "00:15");
    }

    #[test]
    fn wheel_accumulator_consumes_only_complete_notches() {
        let mut accum = 0;
        assert_eq!(consume_wheel_notches(&mut accum, 30), 0);
        assert_eq!(consume_wheel_notches(&mut accum, 30), 0);
        assert_eq!(consume_wheel_notches(&mut accum, 30), 0);
        assert_eq!(consume_wheel_notches(&mut accum, 30), 1);
        assert_eq!(accum, 0);
        assert_eq!(consume_wheel_notches(&mut accum, 240), 2);
        assert_eq!(consume_wheel_notches(&mut accum, -150), -1);
        assert_eq!(accum, -30);
    }

    #[test]
    fn small_high_dpi_work_area_enables_scrolling_and_reserves_error_footer() {
        // 1280x720 desktop at 150% DPI with taskbar leaves ~648px physical height.
        let win_h = fitted_win_height(648, 1.5);
        assert!(win_h < WIN_H && win_h >= WIN_H_MIN);
        let mut state = SettingsState {
            win_h,
            content_height: 430.0,
            ..Default::default()
        };
        let scroll_normal = state.max_scroll();
        assert!(scroll_normal > 20.0);
        state.save_error = Some("disk full".into());
        assert!(state.max_scroll() > scroll_normal + 25.0);
        // Physical center scales cleanly at 200% DPI.
        state.scale = 2.0;
        state.win_h = WIN_H;
        let center = state.physical_center(POINT { x: 100, y: 50 });
        assert_eq!(center.x, 100 + ((WIN_W + PAD * 2.0) * 2.0 * 0.5).round() as i32);
        assert_eq!(center.y, 50 + ((WIN_H + PAD * 2.0) * 2.0 * 0.5).round() as i32);
    }

    #[test]
    fn settings_window_shell_and_controls_render_across_dpi_scales() {
        let _gdiplus = GdiPlus::start().unwrap();
        for scale in [1.0f32, 1.5, 2.0] {
            let surface = new_surface(scale, WIN_H);
            surface.clear(0);
            ui::draw_glass_shell(
                &surface,
                PAD,
                WIN_W,
                WIN_H,
                RADIUS,
                Some(SettingsTab::Focus.glow()),
            );
            for tab in SettingsTab::ALL {
                let r = tab.nav_rect();
                ui::draw_tab_icon(
                    &surface,
                    r.X + 20.0,
                    r.Y + r.Height * 0.5,
                    tab.icon(),
                    0xffffffff,
                );
            }
            ui::draw_toggle(&surface, 200.0, 100.0, 0.5, true, false, Palette::BLUE.mid);
            ui::draw_segmented(
                &surface,
                RectF {
                    X: 200.0,
                    Y: 140.0,
                    Width: 200.0,
                    Height: 30.0,
                },
                ["自动", "标准", "增强"],
                1,
                0.7,
                Some(2),
                false,
                Palette::GOLD.mid,
            );
            ui::draw_slider(
                &surface,
                RectF {
                    X: 200.0,
                    Y: 190.0,
                    Width: 150.0,
                    Height: 28.0,
                },
                0.65,
                true,
                false,
                false,
                Palette::GOLD.mid,
            );
        }
    }
}
