use super::{
    App, BLUR, CANCEL_DRAG, CLOSE, LAYOUT,
    gdi::Surface,
    geometry::{Edge, monitor_at},
    now,
    ui::{self, ButtonStyle, TabIcon},
};
use crate::{
    anim::{Palette, Rgb, ease_out_cubic},
    audio::{SoundCue, VisualCueLevel, VisualCueMode},
    autostart::State as StartupState,
    bedtime::{BedtimeSnapshot, LAST_CALL_SECS, STEP_MINUTES, WINDDOWN_SECS},
    config::{AppConfig, FocusConfig, FocusPreset},
    presence::AwayMode,
    updater::{CURRENT_VERSION, State as UpdateState, Version},
};
use std::{
    mem::size_of, os::windows::process::CommandExt, process::Command, ptr::null_mut,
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
// Keep the last sidebar tab and its bottom inset inside the shell.
const WIN_H_MIN: f32 =
    NAV_TOP - PAD + (SettingsTab::ALL.len() - 1) as f32 * (NAV_ITEM_H + NAV_GAP) + NAV_ITEM_H + 8.0;

const HOLD_INITIAL_TICKS: u64 = 3_800_000;
const HOLD_REPEAT_TICKS: u64 = 950_000;
const RESET_CONFIRM_TICKS: u64 = 30_000_000;
const SCROLL_LOCK_TICKS: u64 = 3_500_000;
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
    ScrollbarThumb,
    ScrollbarTrack,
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
    UpdateCheck,
    UpdateInstall(Version),
    OpenConfigDir,
    ResetDefaults,
}

#[derive(Clone, Copy, Default)]
enum Interaction {
    #[default]
    None,
    Pressed(Target),
    WindowDrag {
        start_cursor: POINT,
        start_origin: POINT,
    },
    SliderDrag {
        draft_volume: u8,
    },
    StepperHold(HoldRepeat),
    ScrollbarDrag {
        grab_offset: f32,
    },
}

#[derive(Clone, Copy)]
struct HoldRepeat {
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
    page: PageLayout,
    hovered: Option<Target>,
    interaction: Interaction,
    wheel_accum: i32,
    wheel_target: Option<Target>,
    page_wheel: Option<(i32, i32, u64)>,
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
            page: PageLayout::default(),
            hovered: None,
            interaction: Interaction::None,
            wheel_accum: 0,
            wheel_target: None,
            page_wheel: None,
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
    pub(super) fn is_animating(
        &self,
        tick_now: u64,
        config: AppConfig,
        autostart: StartupState,
    ) -> bool {
        if !self.shown {
            return false;
        }
        if self.open_alpha < 0.999
            || matches!(
                self.interaction,
                Interaction::StepperHold(_) | Interaction::SliderDrag { .. }
            )
            || self
                .reset_confirm_until
                .is_some_and(|until| tick_now < until)
        {
            return true;
        }
        let target_nav = self.tab.nav_rect().Y;
        let targets = [
            (self.nav_y, target_nav),
            (self.scroll_y, self.scroll_target),
            (
                self.anim_visual_seg,
                visual_mode_index(config.cues.visual_cue_mode) as f32,
            ),
            (
                self.anim_away_seg,
                away_mode_index(config.presence.mode) as f32,
            ),
            (self.anim_sound_toggle, bool_f32(config.cues.sound_enabled)),
            (self.anim_bedtime_toggle, bool_f32(config.bedtime.enabled)),
            (self.anim_veil_toggle, bool_f32(config.bedtime.veil_enabled)),
            (
                self.anim_idle_nudge_toggle,
                bool_f32(config.presence.idle_nudge_enabled),
            ),
            (
                self.anim_autostart_toggle,
                bool_f32(matches!(autostart, StartupState::Ready(true))),
            ),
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
        let overflow = self.page.height - self.viewport_h();
        if overflow > 0.5 { overflow } else { 0.0 }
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
    (logical_work - PAD * 2.0).clamp(WIN_H_MIN, WIN_H)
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

        let (anchor, initial_scale, initial_win_h) = if let Some(pos) = self.settings_state.position
        {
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
        self.settings_state.clear_press();
        self.settings_state.reset_wheel();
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
        self.settings_state.shown = false;
        self.cancel_settings_interaction();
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
        if !self.settings_state.capturing() {
            return;
        }
        let draft = self.settings_state.draft_volume();
        let action = self.settings_state.cancel_press();
        self.sync_settings_capture(true);
        self.sync_settings_preview(draft);
        if action == SettingsAction::Layout {
            self.layout_settings();
        } else if self.settings_state.shown {
            self.draw_settings(now());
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

        if self.settings_is_animating(tick_now) {
            self.settings_state
                .advance_animations(dt, self.config, self.autostart.state());
            needs_redraw = true;
        }

        if matches!(self.settings_state.interaction, Interaction::StepperHold(_)) {
            let mut point = POINT::default();
            if unsafe { GetCursorPos(&mut point) } == 0 {
                self.cancel_settings_interaction();
            } else {
                match self.settings_state.repeat(self.config, tick_now, point) {
                    SettingsAction::Save(next) => {
                        self.save_settings_edit(next, tick_now);
                        return;
                    }
                    SettingsAction::Redraw => {
                        self.sync_settings_capture(true);
                        self.set_settings_cursor();
                        self.update_timer_cadence();
                    }
                    _ => {}
                }
            }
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

struct ScrollbarGeometry {
    track: RectF,
    thumb: RectF,
}

impl ScrollbarGeometry {
    fn scroll_fraction(&self, y: f32, grab_offset: f32) -> f32 {
        ((y - self.track.Y - grab_offset) / (self.track.Height - self.thumb.Height)).clamp(0.0, 1.0)
    }
}

impl SettingsState {
    fn scrollbar_geometry(&self) -> Option<ScrollbarGeometry> {
        let max = self.max_scroll();
        if max == 0.0 {
            return None;
        }
        let viewport = self.viewport_h();
        // Keep a generous hit area around the narrow glass thumb in the empty gutter.
        let track = rect(
            CONTENT_X + CONTENT_W - 11.0,
            CONTENT_Y + 8.0,
            11.0,
            viewport - 16.0,
        );
        let height = (track.Height * viewport / self.page.height).max(28.0);
        let top = track.Y + (track.Height - height) * (self.scroll_y / max).clamp(0.0, 1.0);
        let thumb = rect(track.X + (track.Width - 3.0) * 0.5, top, 3.0, height);
        Some(ScrollbarGeometry { track, thumb })
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Target> {
        if ui::rect_contains(close_button_rect(), x, y) {
            return Some(Target::Close);
        }
        if let Some(tab) = SettingsTab::ALL
            .into_iter()
            .find(|tab| ui::rect_contains(tab.nav_rect(), x, y))
        {
            return Some(Target::Tab(tab));
        }
        if !ui::rect_contains(
            rect(CONTENT_X, CONTENT_Y, CONTENT_W, self.viewport_h()),
            x,
            y,
        ) {
            return None;
        }
        if let Some(bar) = self.scrollbar_geometry()
            && ui::rect_contains(bar.track, x, y)
        {
            return Some(
                if (bar.thumb.Y..bar.thumb.Y + bar.thumb.Height).contains(&y) {
                    Target::ScrollbarThumb
                } else {
                    Target::ScrollbarTrack
                },
            );
        }
        self.page
            .items
            .iter()
            .find_map(|item| item.hit(x, y + self.scroll_y))
    }

    fn can_drag_window(&self, x: f32, y: f32) -> bool {
        ui::rect_contains(rect(PAD, PAD, WIN_W, self.win_h), x, y)
            && (y <= CONTENT_Y || x <= CONTENT_X)
    }
}

impl App {
    pub(super) fn draw_settings(&mut self, tick_now: u64) {
        if !self.settings_state.shown {
            return;
        }
        self.settings_state.page = self.settings_paint_ctx(tick_now).page_layout();
        self.settings_state.clamp_scroll();

        let Some(surface) = self.settings_state.surface.as_ref() else {
            return;
        };
        paint_settings_surface(surface, &self.settings_paint_ctx(tick_now));

        let pos = self.settings_state.presented_origin();
        let t = ease_out_cubic(self.settings_state.open_alpha);
        let alpha = (t * 255.0).round().clamp(1.0, 255.0) as u8;
        surface.present_alpha(self.settings, pos.x, pos.y, alpha);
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
    let close_press = ctx.settings_state.pressed() == Some(Target::Close);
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
    let saved = surface.save_graphics();
    let scale = ctx.settings_state.scale;
    surface.set_transform([
        scale,
        0.0,
        0.0,
        scale,
        0.0,
        -ctx.settings_state.scroll_y * scale,
    ]);
    ctx.paint_page(surface);
    surface.restore_graphics(saved);

    // Subtle scrollbar when content overflows
    if let Some(bar) = ctx.settings_state.scrollbar_geometry() {
        let thumb = bar.thumb;
        let color = if matches!(
            ctx.settings_state.interaction,
            Interaction::ScrollbarDrag { .. }
        ) {
            0x80ffffff
        } else if ctx.settings_state.hovered == Some(Target::ScrollbarThumb) {
            0x58ffffff
        } else {
            0x36ffffff
        };
        surface.fill_rounded_rect(thumb.X, thumb.Y, thumb.Width, thumb.Height, 1.5, color);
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

// The page is laid out in unscrolled logical coordinates. Input uses the same
// items that were presented, even while the viewport is moving.
#[derive(Default)]
struct PageLayout {
    items: Vec<PageItem>,
    height: f32,
}

enum PageItem {
    Timeline(RectF),
    Section(RectF, &'static str),
    Row {
        y: f32,
        label: &'static str,
        enabled: bool,
        divider: bool,
    },
    Note {
        rect: RectF,
        text: String,
        color: u32,
    },
    Value {
        rect: RectF,
        text: String,
        color: u32,
        font: &'static str,
        size: f32,
    },
    Stepper {
        rect: RectF,
        id: StepperId,
        text: String,
        minus: bool,
        plus: bool,
    },
    Chip {
        rect: RectF,
        target: Target,
        text: String,
        selected: bool,
        enabled: bool,
    },
    Button {
        rect: RectF,
        target: Option<Target>,
        text: String,
        style: ButtonStyle,
    },
    Toggle {
        rect: RectF,
        target: Target,
        enabled: bool,
        animation: f32,
    },
    Segments {
        rect: RectF,
        targets: [Target; 3],
        labels: [&'static str; 3],
        active: usize,
        animation: f32,
    },
    Slider {
        rect: RectF,
        enabled: bool,
        volume: u8,
    },
}

impl PageItem {
    fn hit(&self, x: f32, y: f32) -> Option<Target> {
        let contains = |rect| ui::rect_contains(rect, x, y);
        match *self {
            Self::Stepper {
                rect,
                id,
                minus,
                plus,
                ..
            } if contains(rect) => {
                let (left, _, right) = ui::stepper_rects(rect);
                if contains(left) {
                    minus.then_some(Target::Stepper(id, -1))
                } else if contains(right) {
                    plus.then_some(Target::Stepper(id, 1))
                } else {
                    (minus || plus).then_some(Target::StepperBody(id))
                }
            }
            Self::Chip {
                rect,
                target,
                enabled,
                ..
            }
            | Self::Toggle {
                rect,
                target,
                enabled,
                ..
            } => (enabled && contains(rect)).then_some(target),
            Self::Button { rect, target, .. } if contains(rect) => target,
            Self::Segments { rect, targets, .. } => ui::segmented_rects::<3>(rect)
                .into_iter()
                .position(contains)
                .map(|i| targets[i]),
            Self::Slider { rect, enabled, .. } => {
                (enabled && contains(rect)).then_some(Target::VolumeSlider)
            }
            _ => None,
        }
    }
}

const CARD_X: f32 = CONTENT_X + INNER_PAD;
const RIGHT: f32 = CARD_X + CARD_W - 16.0;

fn rect(x: f32, y: f32, width: f32, height: f32) -> RectF {
    RectF {
        X: x,
        Y: y,
        Width: width,
        Height: height,
    }
}

impl PageLayout {
    fn section(&mut self, title: &'static str, height: f32) -> f32 {
        let y = CONTENT_Y + self.height + 22.0;
        self.items
            .push(PageItem::Section(rect(CARD_X, y, CARD_W, height), title));
        self.height += 22.0 + height + 14.0;
        y
    }

    fn row(&mut self, y: f32, label: &'static str, enabled: bool, divider: bool) {
        self.items.push(PageItem::Row {
            y,
            label,
            enabled,
            divider,
        });
    }

    fn note(&mut self, y: f32, text: impl Into<String>, color: u32) {
        self.items.push(PageItem::Note {
            rect: rect(CARD_X + 16.0, y, CARD_W - 32.0, 20.0),
            text: text.into(),
            color,
        });
    }

    fn status(&mut self, y: f32, reserved: f32, text: impl Into<String>, color: u32) {
        self.items.push(PageItem::Value {
            rect: rect(CARD_X + 160.0, y, CARD_W - 176.0 - reserved, ROW_H),
            text: text.into(),
            color,
            font: ui::FONT_UI,
            size: 12.5,
        });
    }

    fn stepper(
        &mut self,
        y: f32,
        label: &'static str,
        divider: bool,
        id: StepperId,
        config: AppConfig,
        text: String,
    ) {
        // Use the actual edit rules for both end stops, including dependent bounds.
        let minus = stepped_config(config, id, -1, false) != config;
        let plus = stepped_config(config, id, 1, false) != config;
        self.row(y, label, minus || plus, divider);
        self.items.push(PageItem::Stepper {
            rect: stepper_rect(CARD_X, y),
            id,
            text,
            minus,
            plus,
        });
    }

    fn button(
        &mut self,
        y: f32,
        width: f32,
        target: Option<Target>,
        text: impl Into<String>,
        style: ButtonStyle,
    ) {
        self.items.push(PageItem::Button {
            rect: rect(RIGHT - width, y + 8.0, width, 28.0),
            target,
            text: text.into(),
            style,
        });
    }

    fn toggle(&mut self, y: f32, target: Target, enabled: bool, animation: f32) {
        self.items.push(PageItem::Toggle {
            rect: rect(
                RIGHT - ui::TOGGLE_W - 6.0,
                y + 6.0,
                ui::TOGGLE_W + 12.0,
                ROW_H - 12.0,
            ),
            target,
            enabled,
            animation,
        });
    }

    fn segments(
        &mut self,
        y: f32,
        target: fn(usize) -> Target,
        labels: [&'static str; 3],
        active: usize,
        animation: f32,
    ) {
        self.items.push(PageItem::Segments {
            rect: rect(RIGHT - 200.0, y + 7.0, 200.0, 30.0),
            targets: std::array::from_fn(target),
            labels,
            active,
            animation,
        });
    }
}

impl SettingsPaintCtx<'_> {
    fn page_layout(&self) -> PageLayout {
        let mut page = PageLayout {
            items: Vec::with_capacity(20),
            height: 4.0,
        };
        match self.settings_state.tab {
            SettingsTab::Focus => self.layout_focus(&mut page),
            SettingsTab::Cues => self.layout_cues(&mut page),
            SettingsTab::Bedtime => self.layout_bedtime(&mut page),
            SettingsTab::Presence => self.layout_presence(&mut page),
            SettingsTab::General => self.layout_general(&mut page),
        }
        page.height += 2.0; // Last card has 16px bottom padding instead of a 14px gap.
        page
    }

    fn layout_focus(&self, page: &mut PageLayout) {
        let cfg = self.config.focus;
        page.items.push(PageItem::Timeline(rect(
            CARD_X,
            CONTENT_Y + page.height,
            CARD_W,
            76.0,
        )));
        page.height += 76.0 + 14.0;
        let y = page.section("节奏", ROW_H * 3.0);
        page.row(y, "预设", true, false);
        let active = cfg.matching_preset();
        let width = (CARD_W - 114.0 - 6.0 * 3.0) / 4.0;
        for (i, preset) in FocusPreset::ALL.into_iter().enumerate() {
            page.items.push(PageItem::Chip {
                rect: rect(
                    CARD_X + 98.0 + i as f32 * (width + 6.0),
                    y + 9.0,
                    width,
                    26.0,
                ),
                target: Target::Preset(preset),
                text: preset_label(preset).into(),
                selected: active == Some(preset),
                enabled: true,
            });
        }
        page.stepper(
            y + ROW_H,
            "专注时长",
            true,
            StepperId::WorkMins,
            self.config,
            format!("{} 分钟", cfg.work_mins),
        );
        let bonus_text = if cfg.bonus_mins == 0 {
            "关闭".to_owned()
        } else {
            format!("±{} 分钟", cfg.bonus_mins)
        };
        page.stepper(
            y + ROW_H * 2.0,
            "双倍窗口",
            true,
            StepperId::BonusMins,
            self.config,
            bonus_text,
        );

        let y = page.section("休息", ROW_H * 3.0);
        page.stepper(
            y,
            "小休息",
            false,
            StepperId::ShortRestSecs,
            self.config,
            format_short_rest(cfg.short_rest_secs),
        );
        page.stepper(
            y + ROW_H,
            "大休息",
            true,
            StepperId::LongRestMins,
            self.config,
            format!("{} 分钟", cfg.long_rest_mins),
        );
        let interval_text = if cfg.long_rest_interval == 1 {
            "每轮".to_owned()
        } else {
            format!("每 {} 轮", cfg.long_rest_interval)
        };
        page.stepper(
            y + ROW_H * 2.0,
            "大休息间隔",
            true,
            StepperId::LongRestInterval,
            self.config,
            interval_text,
        );
    }

    fn layout_cues(&self, page: &mut PageLayout) {
        let cues = self.config.cues;
        let state = self.settings_state;
        let is_auto = cues.visual_cue_mode == VisualCueMode::Auto;
        let extra = if is_auto { 22.0 } else { 0.0 };
        let y = page.section("视觉", ROW_H * 2.0 + extra);
        page.row(y, "视觉增强", true, false);
        page.segments(
            y,
            Target::VisualCue,
            ["自动", "标准", "增强"],
            visual_mode_index(cues.visual_cue_mode),
            state.anim_visual_seg,
        );
        if is_auto {
            let (status, color) = if self.visual_cue_level.is_enhanced() {
                (
                    "系统静音时自动增强（当前：增强）",
                    Palette::BLUE.accent_text.argb(1.0),
                )
            } else {
                ("系统静音时自动增强（当前：标准）", ui::TEXT_MUTED)
            };
            page.note(y + ROW_H - 4.0, status, color);
        }
        let preview_y = y + ROW_H + extra;
        page.row(preview_y, "效果预览", true, true);
        page.button(
            preview_y,
            90.0,
            Some(Target::PreviewVisual),
            "试看光效",
            ButtonStyle::Accent(SettingsTab::Cues.accent()),
        );

        let y = page.section("提示音", ROW_H * 3.0);
        page.row(y, "提示音", true, false);
        page.toggle(y, Target::SoundToggle, true, state.anim_sound_toggle);
        let enabled = cues.sound_enabled;
        let volume = state.volume(self.config);
        page.row(y + ROW_H, "音量", enabled, true);
        page.items.push(PageItem::Slider {
            rect: rect(RIGHT - 198.0, y + ROW_H + 8.0, 150.0, 28.0),
            enabled,
            volume,
        });
        page.items.push(PageItem::Value {
            rect: rect(RIGHT - 42.0, y + ROW_H, 42.0, ROW_H),
            text: format!("{volume}%"),
            color: if enabled {
                ui::TEXT_SECONDARY
            } else {
                ui::TEXT_DISABLED
            },
            font: ui::FONT_NUM,
            size: 13.0,
        });
        let can_preview = enabled && volume > 0;
        let y = y + ROW_H * 2.0;
        page.row(y, "试听", can_preview, true);
        for (target, text, offset) in [
            (Target::PreviewFocusSound, "专注", 140.0),
            (Target::PreviewBedtimeSound, "就寝", 66.0),
        ] {
            page.items.push(PageItem::Button {
                rect: rect(RIGHT - offset, y + 8.0, 66.0, 28.0),
                target: can_preview.then_some(target),
                text: text.into(),
                style: ButtonStyle::Secondary,
            });
        }
    }

    fn layout_bedtime(&self, page: &mut PageLayout) {
        let cfg = self.config.bedtime;
        let enabled = cfg.enabled;
        let show_evening =
            enabled && (self.bedtime.in_evening_window || self.bedtime.skipped_tonight);
        let base_h = ROW_H * 2.0 + 60.0;
        let y = page.section("计划", base_h + if show_evening { ROW_H } else { 0.0 });
        page.row(y, "就寝提醒", true, false);
        page.toggle(
            y,
            Target::BedtimeToggle,
            true,
            self.settings_state.anim_bedtime_toggle,
        );
        page.stepper(
            y + ROW_H,
            "就寝时间",
            true,
            StepperId::BedtimeTime,
            self.config,
            cfg.format_time(),
        );

        let chips_y = y + ROW_H * 2.0 + 2.0;
        let width = (CARD_W - 32.0 - 6.0 * 4.0) / 5.0;
        for (i, mins) in QUICK_BEDTIMES.into_iter().enumerate() {
            page.items.push(PageItem::Chip {
                rect: rect(
                    CARD_X + 16.0 + i as f32 * (width + 6.0),
                    chips_y,
                    width,
                    26.0,
                ),
                target: Target::QuickBedtime(mins),
                text: format_clock_minutes(mins as i32),
                selected: cfg.minutes % 1440 == mins,
                enabled,
            });
        }
        let bed_mins = (cfg.minutes % 1440) as i32;
        let wind_str = format_clock_minutes(bed_mins - (WINDDOWN_SECS / 60) as i32);
        let last_str = format_clock_minutes(bed_mins - (LAST_CALL_SECS / 60) as i32);
        let schedule_str = format!(
            "{wind_str} 收尾 · {last_str} 倒计时 · {} 提醒",
            cfg.format_time()
        );
        page.note(
            chips_y + 30.0,
            schedule_str,
            if enabled {
                ui::TEXT_MUTED
            } else {
                ui::TEXT_DISABLED
            },
        );
        if show_evening {
            let y = y + base_h;
            page.row(y, "今晚状态", true, true);
            let (text, color, button) = if self.bedtime.skipped_tonight {
                (
                    "已跳过",
                    Palette::TWILIGHT.accent_text.argb(1.0),
                    "恢复今晚",
                )
            } else {
                ("按时提醒", ui::TEXT_MUTED, "跳过今晚")
            };
            page.items.push(PageItem::Value {
                rect: rect(CARD_X + 140.0, y, CARD_W - 252.0, ROW_H),
                text: text.into(),
                color,
                font: ui::FONT_UI,
                size: 12.5,
            });
            page.button(
                y,
                86.0,
                Some(Target::SkipOrResumeTonight),
                button,
                ButtonStyle::Secondary,
            );
        }

        let y = page.section("到点与延后", ROW_H * 3.0);
        page.row(y, "渐暗夜幕", enabled, false);
        page.toggle(
            y,
            Target::VeilToggle,
            enabled,
            self.settings_state.anim_veil_toggle,
        );
        page.stepper(
            y + ROW_H,
            "首次延后",
            true,
            StepperId::FirstSnooze,
            self.config,
            format!("{} 分钟", cfg.first_snooze_mins),
        );
        page.stepper(
            y + ROW_H * 2.0,
            "再次延后",
            true,
            StepperId::RepeatSnooze,
            self.config,
            format!("{} 分钟", cfg.repeat_snooze_mins),
        );
    }

    fn layout_presence(&self, page: &mut PageLayout) {
        let cfg = self.config.presence;
        let y = page.section("检测模式", ROW_H + 26.0);
        page.row(y, "模式", true, false);
        page.segments(
            y,
            Target::AwayMode,
            ["自动", "仅锁屏", "关闭"],
            away_mode_index(cfg.mode),
            self.settings_state.anim_away_seg,
        );
        let desc = match cfg.mode {
            AwayMode::Auto => "锁屏、熄屏、睡眠或无操作时暂停",
            AwayMode::LockOnly => "仅在锁屏或睡眠时暂停",
            AwayMode::Off => "始终连续计时",
        };
        page.note(y + ROW_H - 2.0, desc, ui::TEXT_MUTED);

        let y = page.section("无操作判定", ROW_H * 3.0);
        page.stepper(
            y,
            "无操作暂停",
            false,
            StepperId::IdlePause,
            self.config,
            format!("{} 分钟", cfg.idle_pause_mins),
        );
        page.stepper(
            y + ROW_H,
            "重置轮次",
            true,
            StepperId::CycleReset,
            self.config,
            format!("{} 分钟", cfg.cycle_reset_mins),
        );
        let enabled = cfg.mode == AwayMode::Auto;
        page.row(y + ROW_H * 2.0, "闲置提醒", enabled, true);
        page.toggle(
            y + ROW_H * 2.0,
            Target::IdleNudgeToggle,
            enabled,
            self.settings_state.anim_idle_nudge_toggle,
        );
    }

    fn layout_general(&self, page: &mut PageLayout) {
        let accent = SettingsTab::General.accent();
        let autostart_err = self.settings_state.autostart_error.as_deref();
        let autostart_err_h = if autostart_err.is_some() { 22.0 } else { 0.0 };
        let y = page.section("系统", ROW_H * 2.0 + autostart_err_h);
        page.row(y, "开机自启动", true, false);
        match self.autostart {
            StartupState::Loading => page.status(y, 0.0, "读取中…", ui::TEXT_MUTED),
            StartupState::Applying => {
                page.status(y, 0.0, "应用中…", Palette::BLUE.accent_text.argb(1.0))
            }
            StartupState::Ready(_) => page.toggle(
                y,
                Target::AutostartToggle,
                true,
                self.settings_state.anim_autostart_toggle,
            ),
            StartupState::Unavailable => {
                page.status(y, 70.0, "不可用", 0xffe8ba82);
                page.button(
                    y,
                    60.0,
                    Some(Target::AutostartRetry),
                    "重试",
                    ButtonStyle::Secondary,
                );
            }
        }
        if let Some(err) = autostart_err {
            page.note(y + ROW_H - 4.0, err, 0xfff0c48a);
        }
        let dock_y = y + ROW_H + autostart_err_h;
        page.row(dock_y, "胶囊位置", true, true);
        page.status(dock_y, 90.0, edge_label(self.edge), ui::TEXT_MUTED);
        page.button(
            dock_y,
            80.0,
            Some(Target::ResetPosition),
            "重置位置",
            ButtonStyle::Secondary,
        );

        let inline_update_err = self
            .settings_state
            .update_error
            .as_deref()
            .or_else(|| match self.update_state {
                UpdateState::CheckFailed(msg) | UpdateState::UpdateFailed(_, msg) => {
                    Some(msg.as_str())
                }
                _ => None,
            });
        let update_err_h = if inline_update_err.is_some() {
            22.0
        } else {
            0.0
        };
        let y = page.section("应用", ROW_H * 3.0 + update_err_h);
        page.row(y, "版本", true, false);
        let (status_text, status_color, btn_label, btn_w, btn_style, target) =
            match self.update_state {
                UpdateState::Idle | UpdateState::UpToDate { manual: false } => (
                    format!("v{CURRENT_VERSION}"),
                    ui::TEXT_MUTED,
                    "检查更新".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    Some(Target::UpdateCheck),
                ),
                UpdateState::Checking { .. } => (
                    format!("v{CURRENT_VERSION} · 检查中…"),
                    ui::TEXT_MUTED,
                    "检查中…".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    None,
                ),
                UpdateState::UpToDate { manual: true } => (
                    format!("v{CURRENT_VERSION} · 已是最新"),
                    Palette::BLUE.accent_text.argb(0.95),
                    "检查更新".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    Some(Target::UpdateCheck),
                ),
                UpdateState::Available(info) => (
                    format!("v{CURRENT_VERSION}"),
                    ui::TEXT_MUTED,
                    format!("更新到 v{}", info.version),
                    106.0,
                    ButtonStyle::Accent(accent),
                    Some(Target::UpdateInstall(info.version)),
                ),
                UpdateState::Updating(ver) => (
                    format!("正在下载 v{ver}…"),
                    Palette::BLUE.accent_text.argb(0.95),
                    "下载中…".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    None,
                ),
                UpdateState::ReadyToRestart(_) => (
                    "正在重启…".to_owned(),
                    Palette::BLUE.accent_text.argb(1.0),
                    "重启中…".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    None,
                ),
                UpdateState::NoRelease => (
                    format!("v{CURRENT_VERSION} · 暂无发布"),
                    ui::TEXT_MUTED,
                    "检查更新".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    Some(Target::UpdateCheck),
                ),
                UpdateState::CheckFailed(_) => (
                    format!("v{CURRENT_VERSION} · 检查失败"),
                    0xffe8ba82,
                    "重试".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    Some(Target::UpdateCheck),
                ),
                UpdateState::UpdateFailed(info, _) => (
                    format!("v{} 更新失败", info.version),
                    0xffe8ba82,
                    "重试更新".to_owned(),
                    84.0,
                    ButtonStyle::Secondary,
                    Some(Target::UpdateInstall(info.version)),
                ),
            };
        page.items.push(PageItem::Value {
            rect: rect(CARD_X + 110.0, y, CARD_W - 136.0 - btn_w, ROW_H),
            text: status_text,
            color: status_color,
            font: ui::FONT_UI,
            size: 12.5,
        });
        page.button(y, btn_w, target, btn_label, btn_style);
        if let Some(err) = inline_update_err {
            page.note(y + ROW_H - 4.0, err, 0xfff0c48a);
        }
        let cfg_y = y + ROW_H + update_err_h;
        page.row(cfg_y, "配置文件", true, true);
        page.items.push(PageItem::Value {
            rect: rect(CARD_X + 160.0, cfg_y, CARD_W - 266.0, ROW_H),
            text: "config.ini".into(),
            color: ui::TEXT_MUTED,
            font: ui::FONT_NUM,
            size: 12.5,
        });
        page.button(
            cfg_y,
            80.0,
            Some(Target::OpenConfigDir),
            "打开目录",
            ButtonStyle::Secondary,
        );

        let reset_y = cfg_y + ROW_H;
        page.row(reset_y, "重置设置", true, true);
        let confirming = self
            .settings_state
            .reset_confirm_until
            .is_some_and(|until| self.tick_now < until);
        page.button(
            reset_y,
            if confirming { 94.0 } else { 84.0 },
            Some(Target::ResetDefaults),
            if confirming {
                "确认恢复？"
            } else {
                "恢复默认"
            },
            if confirming {
                ButtonStyle::Danger
            } else {
                ButtonStyle::Secondary
            },
        );
    }

    fn paint_page(&self, surface: &Surface) {
        let state = self.settings_state;
        let accent = state.tab.accent();
        let hovered = |t| state.hovered == Some(t);
        let pressed = |t| state.pressed() == Some(t);
        for item in &state.page.items {
            match *item {
                PageItem::Timeline(card) => {
                    ui::draw_group_card(surface, card);
                    self.paint_focus_timeline(surface, card, self.config.focus);
                }
                PageItem::Section(card, title) => {
                    section_header(surface, card.X, card.Y - 22.0, title);
                    ui::draw_group_card(surface, card);
                }
                PageItem::Row {
                    y,
                    label,
                    enabled,
                    divider,
                } => {
                    if divider {
                        row_divider(surface, CARD_X, y);
                    }
                    row_label(surface, CARD_X, y, label, !enabled);
                }
                PageItem::Note {
                    rect,
                    ref text,
                    color,
                } => surface.text_aligned(
                    text,
                    ui::FONT_UI,
                    12.0,
                    false,
                    rect,
                    color,
                    StringAlignmentNear,
                ),
                PageItem::Value {
                    rect,
                    ref text,
                    color,
                    font,
                    size,
                } => surface.text_aligned(text, font, size, false, rect, color, StringAlignmentFar),
                PageItem::Stepper {
                    rect,
                    id,
                    ref text,
                    minus,
                    plus,
                } => {
                    let left = Target::Stepper(id, -1);
                    let right = Target::Stepper(id, 1);
                    ui::draw_stepper(
                        surface,
                        rect,
                        text,
                        hovered(left),
                        hovered(right),
                        pressed(left),
                        pressed(right),
                        !minus,
                        !plus,
                        !minus && !plus,
                        if id == StepperId::BonusMins {
                            Palette::GOLD.mid
                        } else {
                            accent
                        },
                        id == StepperId::BedtimeTime,
                    );
                }
                PageItem::Chip {
                    rect,
                    target,
                    ref text,
                    selected,
                    enabled,
                } => ui::draw_chip(
                    surface,
                    rect,
                    text,
                    selected,
                    hovered(target),
                    !enabled,
                    accent,
                    matches!(target, Target::QuickBedtime(_)),
                ),
                PageItem::Button {
                    rect,
                    target,
                    ref text,
                    style,
                } => ui::draw_button(
                    surface,
                    rect,
                    text,
                    style,
                    target.is_some_and(hovered),
                    target.is_some_and(pressed),
                    target.is_none(),
                ),
                PageItem::Toggle {
                    rect,
                    target,
                    enabled,
                    animation,
                } => ui::draw_toggle(
                    surface,
                    rect.X + 6.0,
                    rect.Y + (rect.Height - ui::TOGGLE_H) * 0.5,
                    animation,
                    hovered(target),
                    !enabled,
                    accent,
                ),
                PageItem::Segments {
                    rect,
                    targets,
                    labels,
                    active,
                    animation,
                } => ui::draw_segmented(
                    surface,
                    rect,
                    labels,
                    active,
                    animation,
                    targets.into_iter().position(hovered),
                    false,
                    accent,
                ),
                PageItem::Slider {
                    rect,
                    enabled,
                    volume,
                } => ui::draw_slider(
                    surface,
                    rect,
                    f32::from(volume) / 100.0,
                    hovered(Target::VolumeSlider),
                    state.draft_volume().is_some(),
                    !enabled,
                    accent,
                ),
            }
        }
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
                &[
                    Palette::BLUE.bottom.argb(0.95),
                    Palette::BLUE.top.argb(0.95),
                ],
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
        surface.line(
            opt_x,
            bar_y - 2.0,
            opt_x,
            bar_y + bar_h + 2.0,
            0xe8ffffff,
            1.4,
        );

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
            format!(
                "专注 {} · 超时 {}+",
                format_mins_secs(cfg.work_secs()),
                format_mins_secs(cfg.work_secs())
            )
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
}

fn stepped_config(config: AppConfig, id: StepperId, steps: i32, fine: bool) -> AppConfig {
    let mut next = config;
    // Fine (wheel) increments are constant, so a multi-notch edit is one delta.
    let add = |value: &mut u32, stride: i32| {
        *value = value.saturating_add_signed(steps * stride);
    };
    match id {
        StepperId::WorkMins => add(&mut next.focus.work_mins, if fine { 1 } else { 5 }),
        StepperId::BonusMins => add(&mut next.focus.bonus_mins, 1),
        StepperId::ShortRestSecs => {
            let cur = next.focus.short_rest_secs;
            let large = !fine && (cur > 60 || (cur == 60 && steps > 0));
            add(&mut next.focus.short_rest_secs, if large { 30 } else { 10 });
        }
        StepperId::LongRestMins | StepperId::CycleReset => {
            let value = if id == StepperId::LongRestMins {
                &mut next.focus.long_rest_mins
            } else if next.presence.mode == AwayMode::Auto {
                &mut next.presence.cycle_reset_mins
            } else {
                return config;
            };
            let large = !fine && (*value > 15 || (*value == 15 && steps > 0));
            add(value, if large { 5 } else { 1 });
        }
        StepperId::LongRestInterval => add(&mut next.focus.long_rest_interval, 1),
        StepperId::BedtimeTime if next.bedtime.enabled => next
            .bedtime
            .step_minutes(steps * if fine { 5 } else { STEP_MINUTES }),
        StepperId::FirstSnooze if next.bedtime.enabled => add(
            &mut next.bedtime.first_snooze_mins,
            if fine { 1 } else { 5 },
        ),
        StepperId::RepeatSnooze if next.bedtime.enabled => add(
            &mut next.bedtime.repeat_snooze_mins,
            if fine { 1 } else { 5 },
        ),
        StepperId::IdlePause if next.presence.mode == AwayMode::Auto => {
            add(&mut next.presence.idle_pause_mins, 1)
        }
        _ => return config,
    }
    next.normalize();
    next
}

impl App {
    fn apply_settings_config(&mut self, next: AppConfig) {
        self.settings_state.save_error = None;
        if let Err(err) = self.apply_config(next) {
            self.settings_state.save_error = Some(err);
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
                self.settings_state.reset_wheel();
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
            Target::UpdateCheck => {
                self.settings_state.update_error = None;
                self.updater.check(true);
            }
            Target::UpdateInstall(version) => {
                if matches!(self.updater.state(), UpdateState::Available(info) | UpdateState::UpdateFailed(info, _) if info.version == version)
                {
                    self.settings_state.update_error = None;
                    self.updater.install();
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
            Target::Stepper(_, _)
            | Target::StepperBody(_)
            | Target::VolumeSlider
            | Target::ScrollbarThumb
            | Target::ScrollbarTrack => (),
        }
    }

    pub(super) fn settings_event(&mut self, message: &MSG) {
        if !self.settings_state.shown {
            return;
        }
        let tick_now = now();
        let captured = self.settings_state.capturing();
        let draft = self.settings_state.draft_volume();
        let action = self.settings_state.dispatch(message, self.config, tick_now);
        self.sync_settings_capture(captured);

        if message.message == WM_MOUSEMOVE && !self.settings_state.capturing() {
            self.set_settings_cursor();
            unsafe {
                TrackMouseEvent(&mut TRACKMOUSEEVENT {
                    cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                    dwFlags: TME_LEAVE,
                    hwndTrack: self.settings,
                    dwHoverTime: 0,
                });
            }
        }
        match action {
            SettingsAction::Ignore => return,
            SettingsAction::MoveWindow => {
                if let (Some(surface), Some(pos)) =
                    (&self.settings_state.surface, self.settings_state.position)
                {
                    surface.present(self.settings, pos.x, pos.y);
                }
                return;
            }
            SettingsAction::Layout => self.layout_settings(),
            SettingsAction::Save(next) => self.save_settings_edit(next, tick_now),
            SettingsAction::Activate(target) => {
                self.activate_settings_target(target, tick_now);
                self.draw_settings(tick_now);
            }
            SettingsAction::Redraw => self.draw_settings(tick_now),
        }
        self.sync_settings_preview(draft);
        self.update_timer_cadence();
    }

    fn save_settings_edit(&mut self, next: AppConfig, tick_now: u64) {
        // apply_config redraws the settings window on success.
        self.apply_settings_config(next);
        if self.settings_state.save_error.is_some() {
            self.draw_settings(tick_now);
        } else if let Some(Target::Stepper(id, dir)) = self.settings_state.hovered
            && stepped_config(next, id, dir, false) == next
        {
            // The end stop just became disabled without a mouse-move message.
            self.settings_state.hovered = None;
            self.set_settings_cursor();
        }
    }

    fn set_settings_cursor(&self) {
        unsafe {
            SetCursor(LoadCursorW(
                null_mut(),
                if self.settings_state.clickable() {
                    IDC_HAND
                } else {
                    IDC_ARROW
                },
            ));
        }
    }

    fn sync_settings_capture(&self, captured: bool) {
        let state = &self.settings_state;
        if captured != state.capturing() {
            unsafe {
                if state.capturing() {
                    SetCapture(self.settings);
                } else if GetCapture() == self.settings {
                    ReleaseCapture();
                }
            }
        }
    }

    fn sync_settings_preview(&self, previous: Option<u8>) {
        let state = &self.settings_state;
        if previous != state.draft_volume() {
            self.sound
                .set_config(self.config.cues.sound_enabled, state.volume(self.config));
        }
    }
}

// One message can request at most one persisted edit. OS capture and audio preview
// follow the interaction state; neither is needed to dispatch input.
#[derive(Debug, PartialEq, Eq)]
enum SettingsAction {
    Ignore,
    Redraw,
    MoveWindow,
    Layout,
    Activate(Target),
    Save(AppConfig),
}

impl SettingsState {
    fn capturing(&self) -> bool {
        !matches!(self.interaction, Interaction::None)
    }

    fn pressed(&self) -> Option<Target> {
        match self.interaction {
            Interaction::Pressed(target) => Some(target),
            Interaction::StepperHold(hold) => Some(Target::Stepper(hold.id, hold.dir)),
            _ => None,
        }
    }

    fn draft_volume(&self) -> Option<u8> {
        match self.interaction {
            Interaction::SliderDrag { draft_volume } => Some(draft_volume),
            _ => None,
        }
    }

    fn clickable(&self) -> bool {
        self.hovered
            .is_some_and(|t| !matches!(t, Target::StepperBody(_)))
    }

    fn clear_press(&mut self) -> Interaction {
        std::mem::take(&mut self.interaction)
    }

    fn cancel_press(&mut self) -> SettingsAction {
        self.hovered = None;
        match self.clear_press() {
            Interaction::WindowDrag { .. } => SettingsAction::Layout,
            _ => SettingsAction::Redraw,
        }
    }

    fn volume(&self, config: AppConfig) -> u8 {
        self.draft_volume().unwrap_or(config.cues.sound_volume)
    }

    fn drag_slider(&mut self, x: f32) {
        if let Some(rect) = self.page.items.iter().find_map(|item| match item {
            PageItem::Slider { rect, .. } => Some(*rect),
            _ => None,
        }) {
            let (start, width) = ui::slider_track(rect);
            self.interaction = Interaction::SliderDrag {
                draft_volume: (((x - start) / width).clamp(0.0, 1.0) * 100.0).round() as u8,
            };
        }
    }

    fn drag_scrollbar(&mut self, y: f32, grab_offset: f32) {
        if let Some(bar) = self.scrollbar_geometry() {
            self.scroll_y = bar.scroll_fraction(y, grab_offset) * self.max_scroll();
            self.scroll_target = self.scroll_y;
        }
    }

    fn presented_origin(&self) -> POINT {
        let mut pos = self.position.unwrap_or_default();
        let t = ease_out_cubic(self.open_alpha);
        pos.y += ((1.0 - t) * 6.0 * self.scale).round() as i32;
        pos
    }

    fn screen_to_logical(&self, x: i32, y: i32) -> (f32, f32) {
        let pos = self.presented_origin();
        (
            (x - pos.x) as f32 / self.scale,
            (y - pos.y) as f32 / self.scale,
        )
    }

    fn repeat(&mut self, config: AppConfig, tick_now: u64, point: POINT) -> SettingsAction {
        let Interaction::StepperHold(hold) = self.interaction else {
            return SettingsAction::Ignore;
        };
        let (x, y) = self.screen_to_logical(point.x, point.y);
        self.hovered = self.hit_at(x, y);
        if self.hovered != Some(Target::Stepper(hold.id, hold.dir)) {
            self.clear_press();
            return SettingsAction::Redraw;
        }
        if tick_now < hold.next_tick {
            return SettingsAction::Ignore;
        }
        self.interaction = Interaction::StepperHold(HoldRepeat {
            next_tick: tick_now + HOLD_REPEAT_TICKS,
            ..hold
        });
        self.last_activity = Some(tick_now);
        SettingsAction::Save(stepped_config(config, hold.id, hold.dir, false))
    }

    fn reset_wheel(&mut self) {
        self.wheel_target = None;
        self.wheel_accum = 0;
        self.page_wheel = None;
    }

    fn wheel(
        &mut self,
        config: AppConfig,
        tick_now: u64,
        sx: i32,
        sy: i32,
        delta: i32,
    ) -> SettingsAction {
        if delta == 0
            || matches!(
                self.interaction,
                Interaction::SliderDrag { .. } | Interaction::ScrollbarDrag { .. }
            )
        {
            return SettingsAction::Ignore;
        }
        let (x, y) = self.screen_to_logical(sx, sy);
        // A row moving under a stationary pointer is not a change of wheel intent.
        let scrolling = (self.scroll_target - self.scroll_y).abs() > 0.004
            || self
                .page_wheel
                .is_some_and(|(px, py, until)| (px, py) == (sx, sy) && tick_now < until);
        let target = match self.hit_at(x, y) {
            Some(Target::Stepper(id, _) | Target::StepperBody(id)) if !scrolling => {
                Target::StepperBody(id)
            }
            Some(Target::VolumeSlider) if !scrolling => Target::VolumeSlider,
            _ => {
                self.reset_wheel();
                let max = self.max_scroll();
                if max == 0.0 {
                    return SettingsAction::Ignore;
                }
                self.page_wheel = Some((sx, sy, tick_now + SCROLL_LOCK_TICKS));
                self.scroll_target = (self.scroll_target
                    - delta as f32 / WHEEL_NOTCH as f32 * ROW_H)
                    .clamp(0.0, max);
                return SettingsAction::Redraw;
            }
        };
        self.page_wheel = None;
        if self.wheel_target != Some(target) {
            self.wheel_target = Some(target);
            self.wheel_accum = 0;
        }
        let notches = consume_wheel_notches(&mut self.wheel_accum, delta);
        if notches == 0 {
            return SettingsAction::Ignore;
        }
        let next = if let Target::StepperBody(id) = target {
            stepped_config(config, id, notches, true)
        } else {
            let mut next = config;
            next.cues.sound_volume =
                (config.cues.sound_volume as i32 + notches * 5).clamp(0, 100) as u8;
            next
        };
        if next == config {
            SettingsAction::Ignore
        } else {
            SettingsAction::Save(next)
        }
    }

    fn dispatch(&mut self, message: &MSG, config: AppConfig, tick_now: u64) -> SettingsAction {
        use SettingsAction::*;
        if matches!(
            message.message,
            WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
        ) {
            self.last_activity = Some(tick_now);
        }
        let px = message.lParam as i16 as i32;
        let py = (message.lParam >> 16) as i16 as i32;
        let (x, y) = (px as f32 / self.scale, py as f32 / self.scale);
        let key = message.wParam as u16;
        if message.message == CLOSE || (message.message == WM_KEYDOWN && key == VK_ESCAPE) {
            self.clear_press();
            return Activate(Target::Close);
        }
        match message.message {
            LAYOUT if !matches!(self.interaction, Interaction::WindowDrag { .. }) => Layout,
            WM_LBUTTONDOWN if !self.capturing() => {
                let Some(target) = self.hit_at(x, y) else {
                    if self.can_drag_window(x, y) {
                        self.interaction = Interaction::WindowDrag {
                            start_cursor: message.pt,
                            start_origin: self.position.unwrap_or_default(),
                        };
                    }
                    return Ignore;
                };
                match target {
                    Target::StepperBody(_) => Ignore,
                    Target::ScrollbarThumb | Target::ScrollbarTrack => {
                        let Some(bar) = self.scrollbar_geometry() else {
                            return Ignore;
                        };
                        self.reset_wheel();
                        if target == Target::ScrollbarThumb {
                            // Grab the displayed thumb, even mid-wheel animation.
                            self.scroll_target = self.scroll_y;
                            self.interaction = Interaction::ScrollbarDrag {
                                grab_offset: y - bar.thumb.Y,
                            };
                        } else {
                            self.drag_scrollbar(y, bar.thumb.Height * 0.5);
                        }
                        self.hovered = Some(Target::ScrollbarThumb);
                        Redraw
                    }
                    Target::Stepper(id, dir) => {
                        self.interaction = Interaction::StepperHold(HoldRepeat {
                            id,
                            dir,
                            next_tick: tick_now + HOLD_INITIAL_TICKS,
                        });
                        Save(stepped_config(config, id, dir, false))
                    }
                    Target::VolumeSlider => {
                        self.reset_wheel();
                        self.drag_slider(x);
                        Redraw
                    }
                    _ => {
                        self.interaction = Interaction::Pressed(target);
                        Redraw
                    }
                }
            }
            WM_MOUSEMOVE => {
                let origin = self.presented_origin();
                if self
                    .page_wheel
                    .is_some_and(|(sx, sy, _)| (sx, sy) != (px + origin.x, py + origin.y))
                {
                    self.page_wheel = None;
                }
                if message.wParam & MK_LBUTTON as usize == 0 && self.capturing() {
                    return self.cancel_press();
                }
                match self.interaction {
                    Interaction::WindowDrag {
                        start_cursor,
                        start_origin,
                    } => {
                        self.position = Some(POINT {
                            x: start_origin.x + message.pt.x - start_cursor.x,
                            y: start_origin.y + message.pt.y - start_cursor.y,
                        });
                        return MoveWindow;
                    }
                    Interaction::SliderDrag { .. } => {
                        self.drag_slider(x);
                        return Redraw;
                    }
                    Interaction::ScrollbarDrag { grab_offset } => {
                        self.drag_scrollbar(y, grab_offset);
                        return Redraw;
                    }
                    _ => {}
                }
                let previous = self.hovered;
                self.hovered = self.hit_at(x, y);
                if matches!(self.interaction, Interaction::StepperHold(_))
                    && self.hovered != self.pressed()
                {
                    self.clear_press();
                    return Redraw;
                }
                if previous != self.hovered {
                    Redraw
                } else {
                    Ignore
                }
            }
            WM_LBUTTONUP => {
                let interaction = self.clear_press();
                if let Interaction::ScrollbarDrag { grab_offset } = interaction {
                    self.drag_scrollbar(y, grab_offset);
                }
                self.hovered = self.hit_at(x, y);
                match interaction {
                    Interaction::WindowDrag { .. } => Layout,
                    Interaction::SliderDrag { draft_volume }
                        if draft_volume != config.cues.sound_volume =>
                    {
                        let mut next = config;
                        next.cues.sound_volume = draft_volume;
                        Save(next)
                    }
                    Interaction::Pressed(target) if self.hovered == Some(target) => {
                        Activate(target)
                    }
                    _ => Redraw,
                }
            }
            WM_MOUSEWHEEL => self.wheel(
                config,
                tick_now,
                px,
                py,
                (message.wParam >> 16) as i16 as i32,
            ),
            WM_MOUSELEAVE => {
                self.reset_wheel();
                if self.hovered.take().is_some() {
                    Redraw
                } else {
                    Ignore
                }
            }
            BLUR | CANCEL_DRAG if self.capturing() => self.cancel_press(),
            WM_KEYDOWN if matches!(key, VK_PRIOR | VK_NEXT | VK_HOME | VK_END) => {
                let max = self.max_scroll();
                if self.capturing() || max == 0.0 {
                    return Ignore;
                }
                // Leave one row of context visible across page turns.
                let step = self.viewport_h() - ROW_H;
                self.scroll_target = match key {
                    VK_PRIOR => (self.scroll_target - step).max(0.0),
                    VK_NEXT => (self.scroll_target + step).min(max),
                    VK_HOME => 0.0,
                    _ => max,
                };
                self.reset_wheel();
                self.hovered = None;
                Redraw
            }
            WM_KEYDOWN => {
                let idx = self.tab.index();
                let count = SettingsTab::ALL.len();
                let next = match key {
                    VK_DOWN => (idx + 1) % count,
                    VK_UP => (idx + count - 1) % count,
                    0x31..=0x35 => (key - 0x31) as usize,
                    _ => return Ignore,
                };
                self.clear_press();
                Activate(Target::Tab(SettingsTab::ALL[next]))
            }
            _ => Ignore,
        }
    }
}

#[cfg(test)]
mod legibility;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::gdi::GdiPlus;

    use crate::{bedtime::LocalClock, updater::ReleaseInfo};
    use SettingsAction::*;

    fn layout(state: &mut SettingsState, config: AppConfig, update: &UpdateState, hour: u32) {
        let clock = LocalClock {
            year: 2026,
            month: 12,
            day: 4,
            hour,
            minute: 30,
            second: 0,
        };
        state.page = SettingsPaintCtx {
            settings_state: state,
            config,
            bedtime: config.bedtime.evaluate(clock),
            visual_cue_level: config.cues.visual_cue_mode.resolve(false),
            autostart: StartupState::Ready(true),
            update_state: update,
            edge: Edge::Right,
            tick_now: 1,
        }
        .page_layout();
        state.clamp_scroll();
    }

    fn page(tab: SettingsTab, config: AppConfig) -> SettingsState {
        let mut state = SettingsState {
            tab,
            shown: true,
            open_alpha: 1.0,
            ..Default::default()
        };
        layout(&mut state, config, &UpdateState::Idle, 15);
        state
    }

    // Use actual Win32 message packing and independent client pixel positions.
    fn mouse(message: u32, x: i32, y: i32) -> MSG {
        MSG {
            message,
            lParam: ((y as u16 as isize) << 16) | x as u16 as isize,
            ..Default::default()
        }
    }

    fn wheel(x: i32, y: i32, delta: i16) -> MSG {
        MSG {
            wParam: (delta as u16 as usize) << 16,
            ..mouse(WM_MOUSEWHEEL, x, y)
        }
    }

    fn key_down(key: u16) -> MSG {
        MSG {
            message: WM_KEYDOWN,
            wParam: key as usize,
            ..Default::default()
        }
    }

    fn drag(x: i32, y: i32) -> MSG {
        MSG {
            wParam: MK_LBUTTON as usize,
            ..mouse(WM_MOUSEMOVE, x, y)
        }
    }

    #[test]
    fn thumb_drag_grabs_the_displayed_position_and_tracks_outside_the_gutter() {
        let cfg = AppConfig::default();
        let mut state = page(SettingsTab::Focus, cfg);
        state.scale = 2.0;
        state.win_h = fitted_win_height(648, state.scale);
        state.dispatch(&wheel(600, 200, -120), cfg, 0);
        assert!(state.scroll_target > state.scroll_y);
        assert_eq!(
            state.dispatch(&mouse(WM_MOUSEMOVE, 1289, 200), cfg, 1),
            Redraw
        );
        assert_eq!(state.hovered, Some(Target::ScrollbarThumb));
        assert_eq!(
            state.dispatch(&mouse(WM_LBUTTONDOWN, 1289, 200), cfg, 2),
            Redraw
        );
        assert!(state.capturing());
        assert_eq!(state.scroll_target, 0.0);
        assert_eq!(state.dispatch(&drag(1100, 281), cfg, 3), Redraw);
        // The grabbed point was 30 logical pixels below the top, not the center.
        let bar = state.scrollbar_geometry().unwrap();
        assert!((bar.thumb.Y + 30.0 - 140.5).abs() < 0.001);
        assert_eq!(state.scroll_y, state.scroll_target);
        assert_eq!(state.dispatch(&wheel(1100, 281, -120), cfg, 4), Ignore);
        assert_eq!(state.dispatch(&key_down(VK_END), cfg, 5), Ignore);
        state.dispatch(&drag(1000, -30), cfg, 6);
        assert_eq!(state.scroll_y, 0.0);
        // Release at a moved Y coordinate without a prior move at that position.
        assert_eq!(
            state.dispatch(&mouse(WM_LBUTTONUP, 1000, 700), cfg, 7),
            Redraw
        );
        assert!(!state.capturing());
        assert_eq!(state.scroll_y, state.max_scroll());
        assert_eq!(state.scroll_target, state.max_scroll());
    }

    #[test]
    fn scrollbar_track_click_jumps_in_both_directions_without_activating_controls() {
        let cfg = AppConfig::default();
        let mut state = page(SettingsTab::Focus, cfg);
        assert_eq!(state.hit_at(644.0, 210.0), None);
        state.win_h = fitted_win_height(648, 2.0);
        for y in [210, 71] {
            assert_eq!(state.hit_at(644.0, y as f32), Some(Target::ScrollbarTrack));
            assert_eq!(
                state.dispatch(&mouse(WM_LBUTTONDOWN, 644, y), cfg, 1),
                Redraw
            );
            assert_eq!(state.scroll_target, state.scroll_y);
            assert_eq!(state.hit_at(644.0, y as f32), Some(Target::ScrollbarThumb));
            assert_eq!(state.dispatch(&mouse(WM_LBUTTONUP, 644, y), cfg, 2), Redraw);
            assert!(!state.capturing());
            if y == 210 {
                assert!(state.scroll_y > 0.0 && state.scroll_y < state.max_scroll());
            } else {
                assert_eq!(state.scroll_y, 0.0);
            }
        }
    }

    #[test]
    fn cancelled_scrollbar_drag_stops_tracking_and_never_activates_a_row() {
        let cfg = AppConfig::default();
        for cancel in [BLUR, CANCEL_DRAG, WM_MOUSEMOVE] {
            let mut state = page(SettingsTab::Focus, cfg);
            state.win_h = WIN_H_MIN;
            state.dispatch(&mouse(WM_LBUTTONDOWN, 644, 90), cfg, 0);
            state.dispatch(&drag(644, 120), cfg, 1);
            let stopped = state.scroll_y;
            assert!(stopped > 0.0 && state.capturing());
            assert_eq!(state.dispatch(&mouse(cancel, 0, 0), cfg, 2), Redraw);
            assert!(!state.capturing());
            state.dispatch(&drag(644, 200), cfg, 3);
            assert_eq!(
                state.dispatch(&mouse(WM_LBUTTONUP, 597, 160), cfg, 4),
                Redraw
            );
            assert_eq!((state.scroll_y, state.scroll_target), (stopped, stopped));
        }
    }

    #[test]
    fn paging_keys_scroll_only_overflowing_content_and_preserve_tab_navigation() {
        let cfg = AppConfig::default();
        let mut state = page(SettingsTab::Focus, cfg);
        for key in [VK_PRIOR, VK_NEXT, VK_HOME, VK_END] {
            assert_eq!(state.dispatch(&key_down(key), cfg, 0), Ignore);
        }
        state.win_h = WIN_H_MIN;
        let step = state.viewport_h() - ROW_H;
        let max = state.max_scroll();
        assert!(max > step);
        for (key, expected) in [
            (VK_NEXT, step),
            (VK_NEXT, max),
            (VK_PRIOR, max - step),
            (VK_HOME, 0.0),
            (VK_END, max),
        ] {
            assert_eq!(state.dispatch(&key_down(key), cfg, 1), Redraw);
            assert_eq!(state.scroll_target, expected);
            state.snap_animations(cfg, StartupState::Ready(true));
            assert_eq!(state.scroll_y, expected);
        }
        assert_eq!(
            state.dispatch(&key_down(VK_DOWN), cfg, 2),
            Activate(Target::Tab(SettingsTab::Cues))
        );
        assert_eq!(
            state.dispatch(&key_down(VK_UP), cfg, 3),
            Activate(Target::Tab(SettingsTab::General))
        );
        assert_eq!(
            state.dispatch(&key_down(VK_ESCAPE), cfg, 4),
            Activate(Target::Close)
        );
    }

    #[test]
    fn disabled_ends_never_hover_capture_or_repeat() {
        for (work, x, other) in [(5, 479, 597), (120, 597, 479)] {
            let mut cfg = AppConfig::default();
            cfg.focus.work_mins = work;
            cfg.normalize();
            let mut state = page(SettingsTab::Focus, cfg);
            state.dispatch(&mouse(WM_MOUSEMOVE, x, 244), cfg, 1);
            assert_eq!(state.hovered, None);
            assert!(!state.clickable());
            assert_eq!(
                state.dispatch(&mouse(WM_LBUTTONDOWN, x, 244), cfg, 2),
                Ignore
            );
            assert!(!state.capturing());
            assert_eq!(
                state.repeat(cfg, HOLD_INITIAL_TICKS + 2, POINT { x, y: 244 }),
                Ignore
            );
            assert!(matches!(
                state.dispatch(&mouse(WM_LBUTTONDOWN, other, 244), cfg, 3),
                Save(_)
            ));
            assert!(matches!(state.interaction, Interaction::StepperHold(_)));
        }
        let mut cfg = AppConfig::default();
        cfg.presence.cycle_reset_mins = cfg.presence.idle_pause_mins;
        let mut state = page(SettingsTab::Presence, cfg);
        assert_eq!(
            state.dispatch(&mouse(WM_LBUTTONDOWN, 479, 260), cfg, 0),
            Ignore
        );
        assert_eq!(
            state.hit_at(597.0, 260.0),
            Some(Target::Stepper(StepperId::CycleReset, 1))
        );
        cfg.presence.mode = AwayMode::Off;
        layout(&mut state, cfg, &UpdateState::Idle, 15);
        assert_eq!(state.hit_at(597.0, 260.0), None);
        assert_eq!(state.dispatch(&wheel(530, 260, 120), cfg, 1), Ignore);
    }

    #[test]
    fn check_press_cannot_install_and_install_is_bound_to_version() {
        let cfg = AppConfig::default();
        let mut state = page(SettingsTab::General, cfg);
        let down = mouse(WM_LBUTTONDOWN, 570, 234);
        let up = mouse(WM_LBUTTONUP, 570, 234);
        let release = |patch| {
            UpdateState::Available(ReleaseInfo {
                version: Version {
                    major: 2,
                    minor: 0,
                    patch,
                },
                download_url: String::new(),
                sha256: None,
                checksum_url: None,
            })
        };
        state.dispatch(&down, cfg, 0);
        assert_eq!(state.pressed(), Some(Target::UpdateCheck));
        layout(&mut state, cfg, &release(1), 15);
        assert_eq!(state.dispatch(&up, cfg, 1), Redraw);
        state.dispatch(&down, cfg, 2);
        layout(&mut state, cfg, &release(2), 15);
        assert_eq!(state.dispatch(&up, cfg, 3), Redraw);
        state.dispatch(&down, cfg, 4);
        assert_eq!(
            state.dispatch(&up, cfg, 5),
            Activate(Target::UpdateInstall(Version {
                major: 2,
                minor: 0,
                patch: 2
            }))
        );
        layout(&mut state, cfg, &UpdateState::Checking { manual: true }, 15);
        assert_eq!(state.dispatch(&down, cfg, 6), Ignore);
        assert!(!state.capturing());
    }

    #[test]
    fn wheel_follows_page_during_animation_and_stationary_grace_period() {
        let cfg = AppConfig::default();
        let mut state = page(SettingsTab::Focus, cfg);
        state.win_h = 320.0;
        state.scale = 1.5;
        state.position = Some(POINT { x: -1200, y: 50 });
        let notch = wheel(-390, 284, -120); // logical (540, 156)
        assert_eq!(state.dispatch(&wheel(-390, 284, -240), cfg, 0), Redraw);
        assert_eq!(state.scroll_target, 88.0);
        state.scroll_y = 80.0;
        assert_eq!(
            state.hit_at(540.0, 156.0),
            Some(Target::StepperBody(StepperId::WorkMins))
        );
        // Still animating even after the time-based lock expires.
        assert_eq!(state.dispatch(&notch, cfg, 4_000_000), Redraw);
        assert_eq!(state.scroll_target, 132.0);
        state.scroll_y = 132.0;
        state.dispatch(&mouse(WM_MOUSEMOVE, 810, 234), cfg, 4_100_000);
        assert_eq!(
            state.hit_at(540.0, 156.0),
            Some(Target::StepperBody(StepperId::BonusMins))
        );
        assert_eq!(state.dispatch(&notch, cfg, 6_000_000), Redraw);
        assert_eq!(state.scroll_target, state.max_scroll());
        state.scroll_y = state.scroll_target;
        // Intentional move to the work stepper unlocks control editing.
        state.dispatch(&mouse(WM_MOUSEMOVE, 810, 126), cfg, 6_100_000);
        let mut next = cfg;
        next.focus.work_mins -= 1;
        assert_eq!(
            state.dispatch(&wheel(-390, 176, -120), cfg, 6_200_000),
            Save(next)
        );
    }

    #[test]
    fn settled_scroll_unlocks_after_timeout_and_wheel_batches_fine_steps() {
        let cfg = AppConfig::default();
        let mut state = page(SettingsTab::Focus, cfg);
        state.win_h = 320.0;
        state.dispatch(&wheel(540, 156, -240), cfg, 0);
        state.scroll_y = 88.0;
        assert_eq!(state.dispatch(&wheel(540, 156, 60), cfg, 4_000_000), Ignore);
        let mut next = cfg;
        next.focus.work_mins += 5;
        assert_eq!(
            state.dispatch(&wheel(597, 156, 540), cfg, 4_100_000),
            Save(next)
        );
        assert_eq!(state.wheel_accum, 0);
        let mut bed = page(SettingsTab::Bedtime, cfg);
        let mut next = cfg;
        next.bedtime.minutes = 23 * 60 + 25;
        assert_eq!(bed.dispatch(&wheel(540, 154, 600), cfg, 1), Save(next));
    }

    #[test]
    fn hold_rechecks_pointer_after_scroll_or_evening_row_insertion() {
        let cfg = AppConfig::default();
        let mut state = page(SettingsTab::Focus, cfg);
        state.win_h = 320.0;
        let point = POINT { x: 597, y: 244 };
        let Save(first) = state.dispatch(&mouse(WM_LBUTTONDOWN, 597, 244), cfg, 0) else {
            panic!()
        };
        assert_eq!(first.focus.work_mins, cfg.focus.work_mins + 5);
        layout(&mut state, first, &UpdateState::Idle, 15);
        let Save(second) = state.repeat(first, HOLD_INITIAL_TICKS, point) else {
            panic!()
        };
        assert_eq!(second.focus.work_mins, cfg.focus.work_mins + 10);
        state.scroll_y = 44.0;
        assert_eq!(
            state.repeat(second, HOLD_INITIAL_TICKS + HOLD_REPEAT_TICKS, point),
            Redraw
        );
        assert_eq!(
            state.hovered,
            Some(Target::Stepper(StepperId::BonusMins, 1))
        );
        assert!(!state.capturing());

        let mut bed = page(SettingsTab::Bedtime, cfg);
        let Save(next) = bed.dispatch(&mouse(WM_LBUTTONDOWN, 597, 338), cfg, 0) else {
            panic!()
        };
        assert_eq!(next.bedtime.first_snooze_mins, 15);
        layout(&mut bed, next, &UpdateState::Idle, 22);
        assert_eq!(
            bed.repeat(next, HOLD_INITIAL_TICKS, POINT { x: 597, y: 338 }),
            Redraw
        );
        assert!(!bed.capturing());
    }

    #[test]
    fn slider_previews_ignore_wheel_and_only_button_up_saves() {
        let mut cfg = AppConfig::default();
        cfg.cues.sound_volume = 80;
        let mut state = page(SettingsTab::Cues, cfg);
        let down = mouse(WM_LBUTTONDOWN, 491, 300);
        let up = mouse(WM_LBUTTONUP, 525, 300);
        for cancel in [
            key_down(VK_ESCAPE),
            mouse(BLUR, 0, 0),
            mouse(CANCEL_DRAG, 0, 0),
            mouse(WM_MOUSEMOVE, 510, 300),
        ] {
            assert_eq!(state.dispatch(&down, cfg, 0), Redraw);
            assert_eq!(state.volume(cfg), 50);
            assert_eq!(state.dispatch(&wheel(491, 300, -360), cfg, 1), Ignore);
            assert_eq!(state.volume(cfg), 50);
            let action = state.dispatch(&cancel, cfg, 2);
            assert_eq!(
                action,
                if cancel.message == WM_KEYDOWN {
                    Activate(Target::Close)
                } else {
                    Redraw
                }
            );
            assert_eq!(state.draft_volume(), None);
            assert_eq!(state.volume(cfg), 80);
            assert!(!state.capturing());
            assert_eq!(state.dispatch(&up, cfg, 3), Redraw);
        }
        state.dispatch(&down, cfg, 4);
        state.dispatch(&drag(525, 300), cfg, 5);
        assert_eq!(state.volume(cfg), 75);
        let mut next = cfg;
        next.cues.sound_volume = 75;
        assert_eq!(state.dispatch(&up, cfg, 6), Save(next));
        assert!(!state.capturing() && state.draft_volume().is_none());
        next.cues.sound_volume = 65;
        assert_eq!(state.dispatch(&wheel(491, 300, -360), cfg, 7), Save(next));
    }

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
            page: PageLayout {
                height: 430.0,
                ..Default::default()
            },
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
        assert_eq!(
            center.x,
            100 + ((WIN_W + PAD * 2.0) * 2.0 * 0.5).round() as i32
        );
        assert_eq!(
            center.y,
            50 + ((WIN_H + PAD * 2.0) * 2.0 * 0.5).round() as i32
        );
    }

    #[test]
    fn short_work_area_fits_the_padded_settings_surface_at_double_dpi() {
        let _gdiplus = GdiPlus::start().unwrap();
        let win_h = fitted_win_height(648, 2.0);
        assert_eq!(win_h, 296.0);
        assert_eq!(new_surface(2.0, win_h).height, 648);
        let last = SettingsTab::General.nav_rect();
        assert!(last.Y + last.Height <= PAD + fitted_win_height(1, 2.0));
    }

    #[test]
    fn settings_window_shell_and_controls_render_across_dpi_scales() {
        let _gdiplus = GdiPlus::start().unwrap();
        for scale in [1.0f32, 1.5, 2.0] {
            let surface = new_surface(scale, WIN_H);
            surface.clear(0);
            surface.enable_text_audit();
            ui::draw_glass_shell(
                &surface,
                PAD,
                WIN_W,
                WIN_H,
                RADIUS,
                Some(SettingsTab::Focus.glow()),
            );
            surface.text(
                "LullNudge",
                ui::FONT_NUM,
                14.5,
                true,
                rect(PAD + 18.0, PAD + 10.0, SIDEBAR_W - 24.0, 28.0),
                0xffffffff,
                true,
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
            let calls = surface.take_text_audit();
            assert_eq!(calls.len(), 4, "shell title and three segments at {scale}x");
            for call in calls {
                // The audit diffs real DIB pixels. On a transparent background
                // light ink would have near-1:1 contrast over a white desktop.
                assert!(
                    call.ink_pixels > 0 && call.fg_color >> 24 != 0,
                    "no visible ink for {:?} at {scale}x",
                    call.text
                );
                assert!(
                    call.white > 3.0,
                    "transparent backing under {:?} at {scale}x",
                    call.text
                );
            }
        }
    }
}
