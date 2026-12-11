use super::{App, BLUR, CLOSE, gdi::Surface, now, report_error, show_update_error, win};
use crate::{
    anim::Palette,
    audio::{EffectiveMode, ReminderMode},
    autostart::State as StartupState,
    bedtime::{BedtimeConfig, BedtimeSnapshot, STEP_MINUTES},
    presence::AwayMode,
    updater::{CURRENT_VERSION, PollOutcome, State as UpdateState},
};
use std::result::Result::Ok;
use std::{collections::VecDeque, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::{Gdi::*, GdiPlus::*},
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const MENU_WIDTH: f32 = 220.0;
const CARD_RADIUS: f32 = 11.0;
const CONTROL_INSET: f32 = 12.0;
const ROW_INSET: f32 = 6.0;
const HEADER_HEIGHT: f32 = 20.0;
const TOGGLE_ROW_HEIGHT: f32 = 26.0;
const CONTROL_HEIGHT: f32 = 28.0;
const ROW_HEIGHT: f32 = 28.0;
const SWITCH_WIDTH: f32 = 32.0;
const SWITCH_HEIGHT: f32 = 18.0;
const STEPPER_BUTTON_WIDTH: f32 = 36.0;
const STEPPER_GAP: f32 = 2.0;
const MENU_GRACE_TICKS: u64 = 15 * 10_000_000;

pub(super) fn menu_blocks_bedtime(last_activity: Option<u64>, tick_now: u64) -> bool {
    last_activity.is_some_and(|last| tick_now.saturating_sub(last) < MENU_GRACE_TICKS)
}

const REMINDER_MODES: [(&str, ReminderMode); 3] = [
    ("自动", ReminderMode::Auto),
    ("声音", ReminderMode::Sound),
    ("静音", ReminderMode::SilentVisual),
];
const AWAY_MODES: [(&str, AwayMode); 3] = [
    ("自动", AwayMode::Auto),
    ("仅锁屏", AwayMode::LockOnly),
    ("关闭", AwayMode::Off),
];

pub(super) enum BackgroundError {
    Autostart(String),
    Update(String),
}

fn next_background_error(
    overlay_active: bool,
    overlay_fading_out: bool,
    shutdown_grace: bool,
    pending: &mut VecDeque<BackgroundError>,
) -> Option<BackgroundError> {
    if overlay_active || overlay_fading_out || shutdown_grace {
        return None;
    }
    pending.pop_front()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuAction {
    ReminderMode,
    BedtimeToggle,
    BedtimeTime,
    AwayMode,
    SkipTonight,
    ResumeTonight,
    ResetTimer,
    ResetPosition,
    Autostart,
    Update,
    Exit,
}

#[derive(Clone, Copy)]
struct MenuRow {
    action: MenuAction,
    y: f32,
    height: f32,
}

impl MenuRow {
    fn bounds(self, width: f32) -> RectF {
        let x = match self.action {
            MenuAction::ReminderMode | MenuAction::BedtimeTime | MenuAction::AwayMode => {
                CONTROL_INSET
            }
            _ => ROW_INSET,
        };
        RectF {
            X: x,
            Y: self.y,
            Width: width - x * 2.0,
            Height: self.height,
        }
    }
}

pub(super) struct MenuModel {
    rows: Vec<MenuRow>,
    reminder_header_y: f32,
    bedtime_stepper_y: f32,
    away_header_y: f32,
    dividers: [f32; 5],
    bedtime_enabled: bool,
    skip: Option<MenuAction>,
}

impl MenuModel {
    pub(super) fn new(config: BedtimeConfig, bedtime: BedtimeSnapshot) -> Self {
        let skip = Self::skip_action(config, bedtime);
        let mut rows = Vec::with_capacity(10);

        let reminder_header_y = 10.0;
        let reminder_control_y = reminder_header_y + HEADER_HEIGHT + 5.0;
        rows.push(MenuRow {
            action: MenuAction::ReminderMode,
            y: reminder_control_y,
            height: CONTROL_HEIGHT,
        });

        let divider_1 = reminder_control_y + CONTROL_HEIGHT + 8.0;
        let bedtime_toggle_y = divider_1 + 1.0 + 6.0;
        rows.push(MenuRow {
            action: MenuAction::BedtimeToggle,
            y: bedtime_toggle_y,
            height: TOGGLE_ROW_HEIGHT,
        });

        let bedtime_stepper_y = bedtime_toggle_y + TOGGLE_ROW_HEIGHT + 4.0;
        if config.enabled {
            rows.push(MenuRow {
                action: MenuAction::BedtimeTime,
                y: bedtime_stepper_y,
                height: CONTROL_HEIGHT,
            });
        }

        let mut cursor_y = bedtime_stepper_y + CONTROL_HEIGHT;
        if let Some(skip_action) = skip {
            cursor_y += 5.0;
            rows.push(MenuRow {
                action: skip_action,
                y: cursor_y,
                height: ROW_HEIGHT,
            });
            cursor_y += ROW_HEIGHT;
        }

        let divider_2 = cursor_y + 7.0;
        let away_header_y = divider_2 + 1.0 + reminder_header_y;
        let away_control_y = away_header_y + HEADER_HEIGHT + 5.0;
        rows.push(MenuRow {
            action: MenuAction::AwayMode,
            y: away_control_y,
            height: CONTROL_HEIGHT,
        });

        let divider_3 = away_control_y + CONTROL_HEIGHT + 8.0;
        cursor_y = divider_3 + 1.0 + 6.0;
        for action in [MenuAction::ResetTimer, MenuAction::ResetPosition] {
            rows.push(MenuRow {
                action,
                y: cursor_y,
                height: ROW_HEIGHT,
            });
            cursor_y += ROW_HEIGHT;
        }

        let divider_4 = cursor_y + 5.0;
        cursor_y = divider_4 + 1.0 + 5.0;
        for action in [MenuAction::Autostart, MenuAction::Update] {
            rows.push(MenuRow {
                action,
                y: cursor_y,
                height: ROW_HEIGHT,
            });
            cursor_y += ROW_HEIGHT;
        }

        let divider_5 = cursor_y + 5.0;
        cursor_y = divider_5 + 1.0 + 5.0;
        rows.push(MenuRow {
            action: MenuAction::Exit,
            y: cursor_y,
            height: ROW_HEIGHT,
        });

        Self {
            rows,
            reminder_header_y,
            bedtime_stepper_y,
            away_header_y,
            dividers: [divider_1, divider_2, divider_3, divider_4, divider_5],
            bedtime_enabled: config.enabled,
            skip,
        }
    }

    fn skip_action(config: BedtimeConfig, bedtime: BedtimeSnapshot) -> Option<MenuAction> {
        if !config.enabled {
            None
        } else if bedtime.skipped_tonight {
            Some(MenuAction::ResumeTonight)
        } else {
            bedtime.in_evening_window.then_some(MenuAction::SkipTonight)
        }
    }

    fn height(&self) -> f32 {
        let last = self.rows.last().unwrap();
        last.y + last.height + 6.0
    }

    fn index(&self, action: MenuAction) -> Option<usize> {
        self.rows.iter().position(|row| row.action == action)
    }

    fn row(&self, action: MenuAction) -> MenuRow {
        self.rows[self.index(action).unwrap()]
    }

    fn bedtime_stepper_bounds(&self, width: f32) -> RectF {
        RectF {
            X: CONTROL_INSET,
            Y: self.bedtime_stepper_y,
            Width: width - CONTROL_INSET * 2.0,
            Height: CONTROL_HEIGHT,
        }
    }

    fn hit(&self, width: f32, x: f32, y: f32) -> Option<MenuAction> {
        self.rows
            .iter()
            .find(|row| {
                let bounds = row.bounds(width);
                (bounds.X..bounds.X + bounds.Width).contains(&x)
                    && (bounds.Y..bounds.Y + bounds.Height).contains(&y)
            })
            .map(|row| row.action)
    }

    fn step(&self, selected: Option<MenuAction>, down: bool) -> MenuAction {
        let len = self.rows.len();
        let index = selected.and_then(|action| self.index(action));
        let next = match (index, down) {
            (Some(i), true) => (i + 1) % len,
            (Some(i), false) => (i + len - 1) % len,
            (None, true) => 0,
            (None, false) => len - 1,
        };
        self.rows[next].action
    }

    fn selection_after(&self, previous: &Self, action: MenuAction) -> MenuAction {
        if self.index(action).is_some() {
            action
        } else if previous.skip == Some(action)
            && let Some(skip) = self.skip
        {
            skip
        } else {
            self.rows[previous.index(action).unwrap().min(self.rows.len() - 1)].action
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum BedtimeSegment {
    Earlier,
    Later,
}

enum MenuPointer {
    Action(MenuAction),
    Reminder(ReminderMode),
    Bedtime(BedtimeSegment),
    Away(AwayMode),
}

fn three_segments(row: RectF) -> [RectF; 3] {
    let each = (row.Width - 4.0) / 3.0;
    let mut x = row.X + 2.0;
    [0, 1, 2].map(|_| {
        let rect = RectF {
            X: x,
            Width: each,
            ..row
        };
        x += each;
        rect
    })
}

fn draw_three_segments<T: Copy + PartialEq>(
    surface: &Surface,
    row: RectF,
    modes: [(&str, T); 3],
    active_mode: T,
    hovered_mode: Option<T>,
    selected: bool,
) {
    let RectF {
        X: seg_x,
        Y: seg_y,
        Width: seg_w,
        Height: seg_h,
    } = row;
    if selected {
        surface.stroke_rounded_rect(
            seg_x - 1.5,
            seg_y - 1.5,
            seg_w + 3.0,
            seg_h + 3.0,
            9.0,
            0x5272d8ff,
            1.0,
        );
    }
    surface.fill_rounded_rect(seg_x, seg_y, seg_w, seg_h, 7.5, 0xff111319);
    surface.stroke_rounded_rect(
        seg_x + 0.5,
        seg_y + 0.5,
        seg_w - 1.0,
        seg_h - 1.0,
        7.5,
        0x16ffffff,
        1.0,
    );
    for ((label, mode), rect) in modes.into_iter().zip(three_segments(row)) {
        let (bx, each_w) = (rect.X, rect.Width);
        let active = active_mode == mode;
        let hovered = hovered_mode == Some(mode);
        if active {
            surface.fill_rounded_rect(bx, seg_y + 2.0, each_w, seg_h - 4.0, 5.5, 0xff313746);
            surface.stroke_rounded_rect(
                bx + 0.5,
                seg_y + 2.5,
                each_w - 1.0,
                seg_h - 5.0,
                5.5,
                0x2cffffff,
                1.0,
            );
        } else if hovered {
            surface.fill_rounded_rect(bx, seg_y + 2.0, each_w, seg_h - 4.0, 5.5, 0x16ffffff);
        }
        surface.text(
            label,
            "Microsoft YaHei UI",
            11.5,
            active,
            RectF {
                X: bx,
                Y: seg_y + 1.0,
                Width: each_w,
                Height: seg_h - 2.0,
            },
            if active {
                0xffffffff
            } else if hovered {
                0xffd2d8e2
            } else {
                0xff949ca9
            },
            true,
        );
    }
}

fn bedtime_stepper_rects(row: RectF) -> (RectF, RectF, RectF) {
    let left = RectF {
        X: row.X + 2.0,
        Width: STEPPER_BUTTON_WIDTH,
        ..row
    };
    let right = RectF {
        X: row.X + row.Width - 2.0 - STEPPER_BUTTON_WIDTH,
        Width: STEPPER_BUTTON_WIDTH,
        ..row
    };
    let center = RectF {
        X: left.X + left.Width + STEPPER_GAP,
        Width: (right.X - STEPPER_GAP) - (left.X + left.Width + STEPPER_GAP),
        ..row
    };
    (left, center, right)
}

fn segment_hit<T, const N: usize>(rects: [RectF; N], values: [T; N], x: f32) -> Option<T> {
    rects
        .into_iter()
        .zip(values)
        .find_map(|(rect, value)| (rect.X..rect.X + rect.Width).contains(&x).then_some(value))
}

impl App {
    fn menu_layout_width(&self) -> f32 {
        MENU_WIDTH
    }

    fn clear_menu_segment_hover(&mut self) {
        self.hover_segment = None;
        self.hover_bedtime_seg = None;
        self.hover_away_seg = None;
    }

    pub(super) fn sync_open_menu_bedtime(&mut self) {
        let next_skip = MenuModel::skip_action(self.bedtime_config, self.bedtime);
        if self.popup.is_none()
            || (self.menu_model.bedtime_enabled == self.bedtime_config.enabled
                && self.menu_model.skip == next_skip)
        {
            return;
        }
        let model = MenuModel::new(self.bedtime_config, self.bedtime);
        self.selected = if self.menu_keyboard_selection {
            self.selected
                .map(|action| model.selection_after(&self.menu_model, action))
        } else {
            self.clear_menu_segment_hover();
            self.selected.and_then(|action| {
                let prev_y = self
                    .menu_model
                    .index(action)
                    .map(|i| self.menu_model.rows[i].y)?;
                let mapped = model.selection_after(&self.menu_model, action);
                let next_y = model.row(mapped).y;
                ((prev_y - next_y).abs() < 0.5).then_some(mapped)
            })
        };
        self.menu_model = model;
        self.resize_open_menu_if_needed();
        self.draw_menu();
    }

    fn resize_open_menu_if_needed(&mut self) {
        let Some(surface) = self.popup.as_ref() else {
            return;
        };
        let target_w = (self.menu_layout_width() * self.scale).round() as i32;
        let target_h = (self.menu_model.height() * self.scale).round() as i32;
        if surface.width == target_w && surface.height == target_h {
            return;
        }
        let mut rect = RECT::default();
        unsafe {
            win(GetWindowRect(self.menu, &mut rect));
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            win(GetMonitorInfoW(
                MonitorFromPoint(
                    POINT {
                        x: rect.left,
                        y: rect.top,
                    },
                    MONITOR_DEFAULTTONEAREST,
                ),
                &mut monitor,
            ));
            let x = rect
                .left
                .min(monitor.rcWork.right - target_w)
                .max(monitor.rcWork.left);
            let y = rect
                .top
                .min(monitor.rcWork.bottom - target_h)
                .max(monitor.rcWork.top);
            self.popup = Some(Surface::new(target_w, target_h, self.scale));
            win(SetWindowPos(
                self.menu,
                HWND_TOPMOST,
                x,
                y,
                target_w,
                target_h,
                SWP_NOACTIVATE,
            ));
        }
    }

    pub(super) fn show_menu(&mut self) {
        let mut point = POINT::default();
        unsafe {
            win(GetCursorPos(&mut point));
        }
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        self.autostart.refresh();
        self.update_bedtime(now(), false);
        self.menu_model = MenuModel::new(self.bedtime_config, self.bedtime);
        self.selected = None;
        self.menu_keyboard_selection = false;
        self.clear_menu_segment_hover();
        let width = self.menu_layout_width();
        let height = self.menu_model.height();
        self.popup = Some(Surface::new(
            (width * self.scale).round() as i32,
            (height * self.scale).round() as i32,
            self.scale,
        ));
        unsafe {
            let mut monitor = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            win(GetMonitorInfoW(
                MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST),
                &mut monitor,
            ));
            let surface = self.popup.as_ref().unwrap();
            point.x = point
                .x
                .min(monitor.rcWork.right - surface.width)
                .max(monitor.rcWork.left);
            point.y = point
                .y
                .min(monitor.rcWork.bottom - surface.height)
                .max(monitor.rcWork.top);
            win(SetWindowPos(
                self.menu,
                HWND_TOPMOST,
                point.x,
                point.y,
                surface.width,
                surface.height,
                SWP_NOACTIVATE,
            ));
            self.draw_menu();
            ShowWindow(self.menu, SW_SHOW);
            SetForegroundWindow(self.menu);
            SetFocus(self.menu);
        }
        self.menu_last_activity = Some(now());
    }

    pub(super) fn drain_background_completions(&mut self) -> bool {
        // A modal dialog can consume window notifications; re-poll both queues when it closes.
        loop {
            let previous = self.autostart.state();
            if let Some(err) = self.autostart.poll() {
                self.background_errors
                    .push_back(BackgroundError::Autostart(err));
            }
            let autostart_changed = self.autostart.state() != previous;

            let outcome = self.updater.poll();
            let update_changed = outcome != PollOutcome::None;
            let update_error = match outcome {
                PollOutcome::Restart(new_path) => match self.updater.apply_staged_update(&new_path)
                {
                    Ok(exe_path) => {
                        self.background_errors.clear();
                        self.hide_menu();
                        self.restart_after_exit = Some(exe_path);
                        return false;
                    }
                    Err(err) => Some(err),
                },
                PollOutcome::Error(err) => Some(err),
                PollOutcome::None | PollOutcome::Changed => None,
            };
            if let Some(err) = update_error {
                self.background_errors
                    .push_back(BackgroundError::Update(err));
            }
            if self.popup.is_some() && (autostart_changed || update_changed) {
                self.draw_menu();
            }
            match next_background_error(
                self.overlay_active(),
                self.overlay_fade_out.is_some(),
                self.curtain.in_shutdown_grace(now()),
                &mut self.background_errors,
            ) {
                Some(BackgroundError::Autostart(err)) => report_error(&err),
                Some(BackgroundError::Update(err)) => show_update_error(&err),
                None => return true,
            }
        }
    }

    pub(super) fn hide_menu(&mut self) {
        unsafe {
            ShowWindow(self.menu, SW_HIDE);
        }
        self.popup = None;
        self.menu_last_activity = None;
    }

    pub(super) fn draw_menu(&self) {
        let surface = self.popup.as_ref().unwrap();
        let width = surface.width as f32 / self.scale;
        let height = surface.height as f32 / self.scale;
        surface.clear(0);

        // Sleek frosted dark glass card matching the hover HUD aesthetic
        surface.fill_rounded_rect(0.0, 0.0, width, height, CARD_RADIUS, 0xf5191c24);
        {
            let card = surface.rounded_path(0.0, 0.0, width, height, CARD_RADIUS);
            surface.clip_path(&card);
            surface.fill_linear_gradient_rect(
                0.0,
                0.0,
                width,
                height,
                PointF { X: 0.0, Y: -1.0 },
                PointF {
                    X: 0.0,
                    Y: height + 1.0,
                },
                &[0xf61f222c, 0xf5161921],
                &[0.0, 1.0],
            );
            surface.fill_linear_gradient_rect(
                0.0,
                0.0,
                width,
                26.0,
                PointF { X: 0.0, Y: 0.0 },
                PointF { X: 0.0, Y: 26.0 },
                &[0x12ffffff, 0x00ffffff],
                &[0.0, 1.0],
            );
            surface.reset_clip();
        }
        surface.stroke_rounded_rect(
            0.5,
            0.5,
            width - 1.0,
            height - 1.0,
            CARD_RADIUS,
            0x30ffffff,
            1.0,
        );
        surface.line(14.0, 1.0, width - 14.0, 1.0, 0x18ffffff, 1.0);

        // Section 1: Reminder mode header + live effective status
        let reminder_header_y = self.menu_model.reminder_header_y;
        surface.text_aligned(
            "提醒模式",
            "Microsoft YaHei UI",
            11.5,
            false,
            RectF {
                X: CONTROL_INSET,
                Y: reminder_header_y,
                Width: 76.0,
                Height: HEADER_HEIGHT,
            },
            0xffcfd5df,
            StringAlignmentNear,
        );
        let live_hint = match self.reminder_mode {
            ReminderMode::Auto => match self.effective_mode() {
                EffectiveMode::Sound => "当前: 有声",
                EffectiveMode::SilentVisual => "当前: 静音",
            },
            ReminderMode::Sound => "固定有声",
            ReminderMode::SilentVisual => "固定静音",
        };
        surface.text_aligned(
            live_hint,
            "Microsoft YaHei UI",
            10.5,
            false,
            RectF {
                X: 88.0,
                Y: reminder_header_y,
                Width: width - 88.0 - CONTROL_INSET,
                Height: HEADER_HEIGHT,
            },
            if self.effective_mode() == EffectiveMode::SilentVisual {
                0xff72d8ff
            } else {
                0xff8b92a0
            },
            StringAlignmentFar,
        );

        draw_three_segments(
            surface,
            self.menu_model.row(MenuAction::ReminderMode).bounds(width),
            REMINDER_MODES,
            self.reminder_mode,
            self.hover_segment,
            self.selected == Some(MenuAction::ReminderMode),
        );

        // Section 2: Bedtime reminder header with real Toggle Switch
        let toggle_row = self.menu_model.row(MenuAction::BedtimeToggle).bounds(width);
        let toggle_hovered = self.selected == Some(MenuAction::BedtimeToggle);
        if toggle_hovered {
            surface.fill_rounded_rect(
                toggle_row.X,
                toggle_row.Y,
                toggle_row.Width,
                toggle_row.Height,
                6.5,
                if self.menu_keyboard_selection {
                    0x16ffffff
                } else {
                    0x12ffffff
                },
            );
            if self.menu_keyboard_selection {
                surface.stroke_rounded_rect(
                    toggle_row.X + 0.5,
                    toggle_row.Y + 0.5,
                    toggle_row.Width - 1.0,
                    toggle_row.Height - 1.0,
                    6.5,
                    Palette::TWILIGHT.top.argb(0.45),
                    1.0,
                );
            }
        }
        surface.text_aligned(
            "就寝提醒",
            "Microsoft YaHei UI",
            11.5,
            false,
            RectF {
                X: CONTROL_INSET,
                Y: toggle_row.Y,
                Width: 72.0,
                Height: toggle_row.Height,
            },
            if self.bedtime_config.enabled || toggle_hovered {
                0xffcfd5df
            } else {
                0xff949ca9
            },
            StringAlignmentNear,
        );

        let switch_x = width - CONTROL_INSET - SWITCH_WIDTH;
        let switch_y = toggle_row.Y + (toggle_row.Height - SWITCH_HEIGHT) * 0.5;
        if self.bedtime_config.enabled && self.bedtime.skipped_tonight {
            surface.text_aligned(
                "今晚跳过",
                "Microsoft YaHei UI",
                10.0,
                false,
                RectF {
                    X: 84.0,
                    Y: toggle_row.Y,
                    Width: switch_x - 84.0 - 7.0,
                    Height: toggle_row.Height,
                },
                0xffb6a4d8,
                StringAlignmentFar,
            );
        }
        Self::draw_toggle_switch(
            surface,
            switch_x,
            switch_y,
            self.bedtime_config.enabled,
            toggle_hovered,
        );

        // Bedtime Stepper: [ − | 23:00 | + ] (display-only center, dimmed when disabled)
        let bed_row = self.menu_model.bedtime_stepper_bounds(width);
        let RectF {
            X: seg_x,
            Y: bed_y,
            Width: seg_w,
            Height: seg_h,
        } = bed_row;
        let bed_enabled = self.bedtime_config.enabled;
        if bed_enabled && self.selected == Some(MenuAction::BedtimeTime) {
            surface.stroke_rounded_rect(
                seg_x - 1.5,
                bed_y - 1.5,
                seg_w + 3.0,
                seg_h + 3.0,
                9.0,
                Palette::TWILIGHT.top.argb(0.50),
                1.0,
            );
        }
        surface.fill_rounded_rect(
            seg_x,
            bed_y,
            seg_w,
            seg_h,
            7.5,
            if bed_enabled { 0xff111319 } else { 0x99111319 },
        );
        surface.stroke_rounded_rect(
            seg_x + 0.5,
            bed_y + 0.5,
            seg_w - 1.0,
            seg_h - 1.0,
            7.5,
            if bed_enabled { 0x16ffffff } else { 0x0effffff },
            1.0,
        );

        let (left_rect, center_rect, right_rect) = bedtime_stepper_rects(bed_row);
        if bed_enabled {
            let (mid_fill, mid_border) = if self.bedtime.skipped_tonight {
                (Palette::TWILIGHT.mid.argb(0.14), 0x24b6a4d8)
            } else {
                (
                    Palette::TWILIGHT.mid.argb(0.24),
                    Palette::TWILIGHT.top.argb(0.30),
                )
            };
            surface.fill_rounded_rect(
                center_rect.X,
                bed_y + 2.0,
                center_rect.Width,
                seg_h - 4.0,
                5.5,
                mid_fill,
            );
            surface.stroke_rounded_rect(
                center_rect.X + 0.5,
                bed_y + 2.5,
                center_rect.Width - 1.0,
                seg_h - 5.0,
                5.5,
                mid_border,
                1.0,
            );
        }
        let time_str = self.bedtime_config.format_time();
        let time_fg = if !bed_enabled {
            0xff5a606e
        } else if self.bedtime.skipped_tonight {
            0xffd0c9e3
        } else {
            0xffffffff
        };
        surface.text(
            &time_str,
            "Segoe UI",
            12.5,
            bed_enabled,
            RectF {
                X: center_rect.X,
                Y: bed_y + 0.5,
                Width: center_rect.Width,
                Height: seg_h - 1.0,
            },
            time_fg,
            true,
        );

        for (segment, rect, is_plus) in [
            (BedtimeSegment::Earlier, left_rect, false),
            (BedtimeSegment::Later, right_rect, true),
        ] {
            let hovered = bed_enabled && self.hover_bedtime_seg == Some(segment);
            if hovered {
                surface.fill_rounded_rect(
                    rect.X,
                    bed_y + 2.0,
                    rect.Width,
                    seg_h - 4.0,
                    5.5,
                    0x1cffffff,
                );
            }
            let glyph_color = if !bed_enabled {
                0xff4b515e
            } else if hovered {
                0xffffffff
            } else {
                0xff9aa1ad
            };
            let cx = rect.X + rect.Width * 0.5;
            let cy = bed_y + seg_h * 0.5;
            surface.line(cx - 4.0, cy, cx + 4.0, cy, glyph_color, 1.5);
            if is_plus {
                surface.line(cx, cy - 4.0, cx, cy + 4.0, glyph_color, 1.5);
            }
        }

        surface.text_aligned(
            "离开检测",
            "Microsoft YaHei UI",
            11.5,
            false,
            RectF {
                X: CONTROL_INSET,
                Y: self.menu_model.away_header_y,
                Width: 76.0,
                Height: HEADER_HEIGHT,
            },
            0xffcfd5df,
            StringAlignmentNear,
        );
        draw_three_segments(
            surface,
            self.menu_model.row(MenuAction::AwayMode).bounds(width),
            AWAY_MODES,
            self.presence.mode(),
            self.hover_away_seg,
            self.selected == Some(MenuAction::AwayMode),
        );

        // Semantic section dividers
        for divider_y in self.menu_model.dividers {
            surface.rect(
                CONTROL_INSET,
                divider_y,
                width - CONTROL_INSET * 2.0,
                1.0,
                0x18ffffff,
            );
        }

        // Action rows
        for row in &self.menu_model.rows {
            let selected = self.selected == Some(row.action);
            let (text, color, hover_fill, hint, check, dot) = match row.action {
                MenuAction::ReminderMode
                | MenuAction::BedtimeToggle
                | MenuAction::BedtimeTime
                | MenuAction::AwayMode => {
                    continue;
                }
                MenuAction::SkipTonight => (
                    "今晚跳过就寝".to_owned(),
                    if selected { 0xfff3ecff } else { 0xffd8d2ea },
                    Palette::TWILIGHT.mid.argb(0.28),
                    None,
                    false,
                    Some(Palette::TWILIGHT.top.argb(0.85)),
                ),
                MenuAction::ResumeTonight => (
                    "恢复今晚就寝".to_owned(),
                    if selected { 0xfff3ecff } else { 0xffd8d2ea },
                    Palette::TWILIGHT.mid.argb(0.28),
                    None,
                    false,
                    Some(0xff9f8fd1),
                ),
                MenuAction::ResetTimer => (
                    "重置计时".to_owned(),
                    0xffe4e8f0,
                    0x1cffffff,
                    None,
                    false,
                    None,
                ),
                MenuAction::ResetPosition => (
                    "重置位置".to_owned(),
                    0xffe4e8f0,
                    0x1cffffff,
                    None,
                    false,
                    None,
                ),
                MenuAction::Autostart => {
                    let (color, hint, check) = match self.autostart.state() {
                        StartupState::Loading => {
                            (0xff8b92a0, Some(("读取中…".to_owned(), 0xff8b92a0)), false)
                        }
                        StartupState::Applying => {
                            (0xff8b92a0, Some(("应用中…".to_owned(), 0xff72d8ff)), false)
                        }
                        StartupState::Ready(enabled) => (0xffe4e8f0, None, enabled),
                        StartupState::Unavailable => {
                            (0xff9aa1ad, Some(("不可用".to_owned(), 0xffd6a36c)), false)
                        }
                    };
                    (
                        "开机自启动".to_owned(),
                        color,
                        0x1cffffff,
                        hint,
                        check,
                        None,
                    )
                }
                MenuAction::Update => {
                    let (text, color, hint, dot) = match self.updater.state() {
                        UpdateState::Idle | UpdateState::UpToDate { manual: false } => (
                            "检查更新".to_owned(),
                            0xffe4e8f0,
                            Some((format!("v{CURRENT_VERSION}"), 0xff7e8694)),
                            None,
                        ),
                        UpdateState::Checking { .. } => (
                            "检查更新".to_owned(),
                            0xff8b92a0,
                            Some(("检查中…".to_owned(), 0xff8b92a0)),
                            None,
                        ),
                        UpdateState::UpToDate { manual: true } => (
                            "检查更新".to_owned(),
                            0xffe4e8f0,
                            Some(("已是最新".to_owned(), 0xff72d8ff)),
                            None,
                        ),
                        UpdateState::Available(info) => (
                            format!("更新到 v{}", info.version),
                            0xffa6ebff,
                            Some(("点击更新".to_owned(), 0xff72d8ff)),
                            Some(0xff72d8ff),
                        ),
                        UpdateState::Updating(ver) => (
                            format!("更新到 v{ver}"),
                            0xff8b92a0,
                            Some(("下载中…".to_owned(), 0xff72d8ff)),
                            Some(0xff72d8ff),
                        ),
                        UpdateState::ReadyToRestart(_) => {
                            ("正在重启…".to_owned(), 0xff72d8ff, None, Some(0xff72d8ff))
                        }
                        UpdateState::NoRelease => (
                            "检查更新".to_owned(),
                            0xffe4e8f0,
                            Some(("暂无发布".to_owned(), 0xff9aa1ad)),
                            None,
                        ),
                        UpdateState::CheckFailed(_) => (
                            "检查更新".to_owned(),
                            0xffe4e8f0,
                            Some(("检查失败".to_owned(), 0xffd6a36c)),
                            None,
                        ),
                        UpdateState::UpdateFailed(info, _) => (
                            format!("重试 v{}", info.version),
                            0xffe4e8f0,
                            Some(("更新失败".to_owned(), 0xffd6a36c)),
                            Some(0xffd6a36c),
                        ),
                    };
                    (text, color, 0x1cffffff, hint, false, dot)
                }
                MenuAction::Exit => (
                    "退出".to_owned(),
                    if selected { 0xffff867e } else { 0xffdce1ea },
                    0x26ff5c54,
                    None,
                    false,
                    None,
                ),
            };
            let bounds = row.bounds(width);
            let pill_y = bounds.Y + 1.0;
            let pill_h = bounds.Height - 2.0;
            if selected {
                surface.fill_rounded_rect(bounds.X, pill_y, bounds.Width, pill_h, 6.5, hover_fill);
            }
            surface.text(
                &text,
                "Microsoft YaHei UI",
                12.5,
                false,
                RectF {
                    X: 28.0,
                    Y: bounds.Y,
                    Width: width - 38.0,
                    Height: bounds.Height,
                },
                color,
                false,
            );
            if let Some((hint_text, hint_color)) = hint {
                surface.text_aligned(
                    &hint_text,
                    "Microsoft YaHei UI",
                    10.5,
                    false,
                    RectF {
                        X: 112.0,
                        Y: bounds.Y,
                        Width: width - 112.0 - CONTROL_INSET,
                        Height: bounds.Height,
                    },
                    hint_color,
                    StringAlignmentFar,
                );
            }
            let cy = bounds.Y + bounds.Height * 0.5;
            if check {
                surface.line(13.5, cy + 0.5, 16.5, cy + 3.5, 0xff72d8ff, 1.6);
                surface.line(16.5, cy + 3.5, 22.0, cy - 3.5, 0xff72d8ff, 1.6);
            } else if let Some(dot_color) = dot {
                surface.ellipse(15.0, cy - 2.5, 5.0, 5.0, dot_color);
            }
        }

        let mut rect = RECT::default();
        unsafe {
            win(GetWindowRect(self.menu, &mut rect));
        }
        surface.present(self.menu, rect.left, rect.top);
    }

    fn draw_toggle_switch(surface: &Surface, x: f32, y: f32, enabled: bool, hovered: bool) {
        let radius = SWITCH_HEIGHT * 0.5;
        let knob = SWITCH_HEIGHT - 6.0;
        let (track_fill, track_border, knob_x, knob_color) = if enabled {
            (
                if hovered {
                    Palette::TWILIGHT.top.argb(0.92)
                } else {
                    Palette::TWILIGHT.mid.argb(0.88)
                },
                Palette::TWILIGHT.top.argb(0.42),
                x + SWITCH_WIDTH - knob - 3.0,
                0xffffffff,
            )
        } else {
            (
                if hovered { 0xff323745 } else { 0xff252934 },
                if hovered { 0x30ffffff } else { 0x22ffffff },
                x + 3.0,
                if hovered { 0xffd2d8e2 } else { 0xff949ca9 },
            )
        };
        surface.fill_rounded_rect(x, y, SWITCH_WIDTH, SWITCH_HEIGHT, radius, track_fill);
        surface.stroke_rounded_rect(
            x + 0.5,
            y + 0.5,
            SWITCH_WIDTH - 1.0,
            SWITCH_HEIGHT - 1.0,
            radius,
            track_border,
            1.0,
        );
        let knob_y = y + 3.0;
        if enabled {
            surface.ellipse(knob_x, knob_y + 0.8, knob, knob, 0x30000000);
        }
        surface.ellipse(knob_x, knob_y, knob, knob, knob_color);
    }

    fn set_reminder_mode(&mut self, mode: ReminderMode) -> Result<(), String> {
        mode.save()?;
        self.reminder_mode = mode;
        self.refresh_audio_state(true);
        self.render_work_frame(0.0);
        if self.popup.is_some() {
            self.draw_menu();
        }
        Ok(())
    }

    fn set_away_mode(&mut self, mode: AwayMode) {
        if mode == self.presence.mode() {
            return;
        }
        if let Err(e) = mode.save() {
            report_error(&format!("保存离开检测设置失败：{e}"));
            return;
        }
        let tick_now = now();
        self.presence.set_mode(mode, tick_now);
        if self.presence.pending_return(tick_now).is_none() {
            self.hide_prompt();
        }
        self.anim.set_away(self.presence.is_away());
        self.previous_work = self.worked();
        self.render_work_frame(0.0);
        self.update_timer_cadence();
        if self.popup.is_some() {
            self.draw_menu();
        }
    }

    fn apply_bedtime_config(&mut self, config: BedtimeConfig) -> Result<(), String> {
        config.save()?;
        self.bedtime_config = config;
        let tick_now = now();
        self.update_bedtime(tick_now, false);
        self.update_veil(tick_now, 0.0);
        self.render_work_frame(0.0);
        self.update_timer_cadence();
        if self.popup.is_some() {
            self.draw_menu();
        }
        Ok(())
    }

    fn step_bedtime(&mut self, delta: i32) -> Result<(), String> {
        if !self.bedtime_config.enabled {
            return Ok(());
        }
        let mut cfg = self.bedtime_config;
        cfg.step_minutes(delta);
        self.apply_bedtime_config(cfg)
    }

    fn set_bedtime_enabled(&mut self, enabled: bool) -> Result<(), String> {
        if self.bedtime_config.enabled == enabled {
            return Ok(());
        }
        let mut cfg = self.bedtime_config;
        cfg.enabled = enabled;
        self.apply_bedtime_config(cfg)
    }

    fn toggle_bedtime_enabled(&mut self) -> Result<(), String> {
        self.set_bedtime_enabled(!self.bedtime_config.enabled)
    }

    fn activate_menu(&mut self, action: MenuAction) -> Result<bool, String> {
        match action {
            MenuAction::ReminderMode => self.set_reminder_mode(self.reminder_mode.next())?,
            MenuAction::BedtimeToggle => self.toggle_bedtime_enabled()?,
            MenuAction::BedtimeTime => (),
            MenuAction::AwayMode => self.set_away_mode(self.presence.mode().next()),
            MenuAction::Autostart => match self.autostart.state() {
                StartupState::Loading | StartupState::Applying => (),
                StartupState::Unavailable => {
                    self.autostart.refresh();
                    self.draw_menu();
                }
                StartupState::Ready(_) => {
                    self.autostart.toggle();
                    self.draw_menu();
                }
            },
            MenuAction::Update => match self.updater.state() {
                UpdateState::Checking { .. }
                | UpdateState::Updating(_)
                | UpdateState::ReadyToRestart(_) => (),
                UpdateState::Available(_) | UpdateState::UpdateFailed(_, _) => {
                    self.updater.install();
                    self.draw_menu();
                }
                UpdateState::Idle
                | UpdateState::UpToDate { .. }
                | UpdateState::NoRelease
                | UpdateState::CheckFailed(_) => {
                    self.updater.check(true);
                    self.draw_menu();
                }
            },
            MenuAction::SkipTonight | MenuAction::ResumeTonight => {
                let mut config = self.bedtime_config;
                config.skipped_night =
                    (action == MenuAction::SkipTonight).then_some(self.bedtime.night_id);
                self.apply_bedtime_config(config)?;
            }
            MenuAction::ResetTimer => {
                self.hide_menu();
                self.reset();
            }
            MenuAction::ResetPosition => {
                self.hide_menu();
                self.reset_position()?;
            }
            MenuAction::Exit => return Ok(false),
        }
        Ok(true)
    }

    fn menu_pointer_target(&self, x: f32, y: f32) -> Option<MenuPointer> {
        let surface = self.popup.as_ref().unwrap();
        let width = surface.width as f32 / surface.scale;
        let action = self.menu_model.hit(width, x, y)?;
        let row = self.menu_model.row(action).bounds(width);
        match action {
            MenuAction::ReminderMode => {
                segment_hit(three_segments(row), REMINDER_MODES.map(|(_, mode)| mode), x)
                    .map(MenuPointer::Reminder)
            }
            MenuAction::AwayMode => {
                segment_hit(three_segments(row), AWAY_MODES.map(|(_, mode)| mode), x)
                    .map(MenuPointer::Away)
            }
            MenuAction::BedtimeTime => {
                let (left, _, right) = bedtime_stepper_rects(row);
                segment_hit(
                    [left, right],
                    [BedtimeSegment::Earlier, BedtimeSegment::Later],
                    x,
                )
                .map(MenuPointer::Bedtime)
            }
            action => Some(MenuPointer::Action(action)),
        }
    }

    pub(super) fn menu_event(&mut self, message: &MSG, x: f32, y: f32) -> Result<bool, String> {
        let window = message.hwnd;
        if self.popup.is_some()
            && matches!(
                message.message,
                WM_MOUSEFIRST..=WM_MOUSELAST | WM_KEYDOWN | WM_KEYUP | WM_SYSKEYDOWN | WM_SYSKEYUP
            )
        {
            self.menu_last_activity = Some(now());
        }
        match message.message {
            CLOSE => self.hide_menu(),
            WM_LBUTTONUP if self.popup.is_some() => match self.menu_pointer_target(x, y) {
                Some(MenuPointer::Reminder(mode)) => self.set_reminder_mode(mode)?,
                Some(MenuPointer::Away(mode)) => self.set_away_mode(mode),
                Some(MenuPointer::Bedtime(BedtimeSegment::Earlier)) => {
                    self.step_bedtime(-STEP_MINUTES)?;
                }
                Some(MenuPointer::Bedtime(BedtimeSegment::Later)) => {
                    self.step_bedtime(STEP_MINUTES)?;
                }
                Some(MenuPointer::Action(action)) => return self.activate_menu(action),
                None => (),
            },
            BLUR if unsafe { GetForegroundWindow() } != self.menu => self.hide_menu(),
            WM_MOUSEMOVE if self.popup.is_some() => {
                let (action, mode, segment, away) = match self.menu_pointer_target(x, y) {
                    Some(MenuPointer::Action(action)) => (Some(action), None, None, None),
                    Some(MenuPointer::Reminder(mode)) => (None, Some(mode), None, None),
                    Some(MenuPointer::Bedtime(segment)) => (None, None, Some(segment), None),
                    Some(MenuPointer::Away(mode)) => (None, None, None, Some(mode)),
                    None => (None, None, None, None),
                };
                self.menu_keyboard_selection = false;
                if self.hover_segment != mode
                    || self.hover_bedtime_seg != segment
                    || self.hover_away_seg != away
                    || self.selected != action
                {
                    self.hover_segment = mode;
                    self.hover_bedtime_seg = segment;
                    self.hover_away_seg = away;
                    self.selected = action;
                    self.draw_menu();
                }
                let clickable = match action {
                    Some(MenuAction::Autostart) => matches!(
                        self.autostart.state(),
                        StartupState::Ready(_) | StartupState::Unavailable
                    ),
                    Some(MenuAction::Update) => !matches!(
                        self.updater.state(),
                        UpdateState::Checking { .. }
                            | UpdateState::Updating(_)
                            | UpdateState::ReadyToRestart(_)
                    ),
                    Some(_) => true,
                    None => mode.is_some() || segment.is_some() || away.is_some(),
                };
                unsafe {
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if clickable { IDC_HAND } else { IDC_ARROW },
                    ));
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    });
                }
            }
            WM_MOUSELEAVE if self.popup.is_some() && !self.menu_keyboard_selection => {
                if self.hover_segment.is_some()
                    || self.hover_bedtime_seg.is_some()
                    || self.hover_away_seg.is_some()
                    || self.selected.is_some()
                {
                    self.clear_menu_segment_hover();
                    self.selected = None;
                    self.draw_menu();
                }
            }
            WM_KEYDOWN if self.popup.is_some() => match (message.wParam as u16, self.selected) {
                (VK_ESCAPE, _) => self.hide_menu(),
                (key @ (VK_DOWN | VK_UP), selected) => {
                    self.menu_keyboard_selection = true;
                    self.clear_menu_segment_hover();
                    self.selected = Some(self.menu_model.step(selected, key == VK_DOWN));
                    self.draw_menu();
                }
                (VK_RIGHT, Some(MenuAction::ReminderMode)) => {
                    self.set_reminder_mode(self.reminder_mode.next())?
                }
                (VK_LEFT, Some(MenuAction::ReminderMode)) => {
                    self.set_reminder_mode(self.reminder_mode.prev())?
                }
                (VK_RIGHT, Some(MenuAction::AwayMode)) => {
                    self.set_away_mode(self.presence.mode().next())
                }
                (VK_LEFT, Some(MenuAction::AwayMode)) => {
                    self.set_away_mode(self.presence.mode().prev())
                }
                (VK_RIGHT, Some(MenuAction::BedtimeToggle)) => self.set_bedtime_enabled(true)?,
                (VK_LEFT, Some(MenuAction::BedtimeToggle)) => self.set_bedtime_enabled(false)?,
                (VK_RIGHT, Some(MenuAction::BedtimeTime)) => self.step_bedtime(STEP_MINUTES)?,
                (VK_LEFT, Some(MenuAction::BedtimeTime)) => self.step_bedtime(-STEP_MINUTES)?,
                (VK_RETURN | VK_SPACE, Some(action)) => return self.activate_menu(action),
                _ => (),
            },
            _ => (),
        }
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bedtime::LocalClock;

    #[test]
    fn background_errors_wait_until_the_overlay_has_finished_fading() {
        let mut pending = VecDeque::from([
            BackgroundError::Autostart("autostart error".into()),
            BackgroundError::Update("update error".into()),
        ]);
        assert!(next_background_error(true, false, false, &mut pending).is_none());
        assert!(next_background_error(false, true, false, &mut pending).is_none());
        assert!(next_background_error(false, false, true, &mut pending).is_none());
        assert!(matches!(
            next_background_error(false, false, false, &mut pending),
            Some(BackgroundError::Autostart(err)) if err == "autostart error"
        ));
        assert!(matches!(
            next_background_error(false, false, false, &mut pending),
            Some(BackgroundError::Update(err)) if err == "update error"
        ));
        assert!(next_background_error(false, false, false, &mut pending).is_none());
    }

    #[test]
    fn menu_grace_expires_fifteen_seconds_after_opening_or_last_input() {
        let second = 10_000_000;
        let opened = 10 * second;
        let input = opened + 12 * second;
        let first_deadline = opened + 15 * second;
        assert!(!menu_blocks_bedtime(None, opened));
        assert!(menu_blocks_bedtime(Some(opened), first_deadline - 1));
        assert!(!menu_blocks_bedtime(Some(opened), first_deadline));
        assert!(menu_blocks_bedtime(Some(input), first_deadline));
        assert!(menu_blocks_bedtime(Some(input), input + 15 * second - 1));
        assert!(!menu_blocks_bedtime(Some(input), input + 15 * second));
    }

    fn model_at(config: BedtimeConfig, day: u32, hour: u32, minute: u32, second: u32) -> MenuModel {
        let clock = LocalClock {
            year: 2026,
            month: 12,
            day,
            hour,
            minute,
            second,
        };
        MenuModel::new(config, config.evaluate(clock))
    }

    #[test]
    fn open_menu_rows_and_keyboard_selection_follow_bedtime_boundaries() {
        use MenuAction::*;
        let config = BedtimeConfig::default();
        let before = model_at(config, 4, 22, 29, 59);
        let evening = model_at(config, 4, 22, 30, 0);
        let late = model_at(config, 5, 4, 59, 59);
        let morning = model_at(config, 5, 5, 0, 0);
        for (model, actions) in [
            (
                &before,
                &[
                    ReminderMode,
                    BedtimeToggle,
                    BedtimeTime,
                    AwayMode,
                    ResetTimer,
                    ResetPosition,
                    Autostart,
                    Update,
                    Exit,
                ][..],
            ),
            (
                &evening,
                &[
                    ReminderMode,
                    BedtimeToggle,
                    BedtimeTime,
                    SkipTonight,
                    AwayMode,
                    ResetTimer,
                    ResetPosition,
                    Autostart,
                    Update,
                    Exit,
                ][..],
            ),
            (
                &late,
                &[
                    ReminderMode,
                    BedtimeToggle,
                    BedtimeTime,
                    SkipTonight,
                    AwayMode,
                    ResetTimer,
                    ResetPosition,
                    Autostart,
                    Update,
                    Exit,
                ][..],
            ),
            (
                &morning,
                &[
                    ReminderMode,
                    BedtimeToggle,
                    BedtimeTime,
                    AwayMode,
                    ResetTimer,
                    ResetPosition,
                    Autostart,
                    Update,
                    Exit,
                ][..],
            ),
        ] {
            let mut selected = None;
            for (row, action) in model.rows.iter().zip(actions) {
                assert_eq!(row.action, *action);
                assert_eq!(model.hit(MENU_WIDTH, 50.0, row.y + 1.0), Some(*action));
                selected = Some(model.step(selected, true));
                assert_eq!(selected, Some(*action));
            }
            assert_eq!(model.rows.len(), actions.len());
            assert_eq!(model.step(selected, true), ReminderMode);
            assert_eq!(model.step(Some(ReminderMode), false), Exit);
        }
        // SkipTonight sits inside the bedtime section with a 5px top gap + ROW_HEIGHT.
        assert_eq!(evening.height() - before.height(), ROW_HEIGHT + 5.0);
        assert_eq!(late.height() - morning.height(), ROW_HEIGHT + 5.0);
        assert!(evening.row(SkipTonight).y < evening.dividers[1]);
        assert!(evening.row(AwayMode).y > evening.dividers[1]);
        assert!(evening.row(ResetTimer).y > evening.dividers[2]);
        assert!(evening.row(Autostart).y > evening.dividers[3]);
        assert!(evening.row(Exit).y > evening.dividers[4]);
        assert_eq!(evening.selection_after(&before, Exit), Exit);
        assert_eq!(morning.selection_after(&late, Autostart), Autostart);
        assert_eq!(morning.selection_after(&late, SkipTonight), AwayMode);
    }

    #[test]
    fn disabled_bedtime_dims_stepper_without_height_jump_in_daytime() {
        use MenuAction::*;
        let enabled = BedtimeConfig::default();
        let disabled = BedtimeConfig {
            enabled: false,
            ..enabled
        };
        let on_model = model_at(enabled, 4, 15, 0, 0);
        let off_model = model_at(disabled, 4, 15, 0, 0);

        assert_eq!(on_model.height(), off_model.height());
        assert_eq!(on_model.bedtime_stepper_y, off_model.bedtime_stepper_y);
        assert_eq!(off_model.index(BedtimeTime), None);
        assert_eq!(
            off_model.hit(MENU_WIDTH, 50.0, off_model.bedtime_stepper_y + 10.0),
            None
        );
        assert_eq!(off_model.step(Some(BedtimeToggle), true), AwayMode);
        assert_eq!(off_model.step(Some(AwayMode), false), BedtimeToggle);
        assert_eq!(
            off_model.selection_after(&on_model, BedtimeToggle),
            BedtimeToggle
        );
    }

    #[test]
    fn bedtime_stepper_only_hits_minus_and_plus_buttons() {
        let model = model_at(BedtimeConfig::default(), 4, 15, 0, 0);
        let row = model.row(MenuAction::BedtimeTime).bounds(MENU_WIDTH);
        let (left, center, right) = bedtime_stepper_rects(row);
        let hit = |x| {
            segment_hit(
                [left, right],
                [BedtimeSegment::Earlier, BedtimeSegment::Later],
                x,
            )
        };
        assert_eq!(
            hit(left.X + left.Width * 0.5),
            Some(BedtimeSegment::Earlier)
        );
        assert_eq!(hit(center.X + center.Width * 0.5), None);
        assert_eq!(
            hit(right.X + right.Width * 0.5),
            Some(BedtimeSegment::Later)
        );
    }

    #[test]
    fn away_row_matches_reminder_geometry_and_hits_all_three_segments() {
        let model = model_at(BedtimeConfig::default(), 4, 23, 0, 0);
        let row = model.row(MenuAction::AwayMode).bounds(MENU_WIDTH);
        let reminder = model.row(MenuAction::ReminderMode).bounds(MENU_WIDTH);
        assert_eq!(
            (row.X, row.Width, row.Height),
            (reminder.X, reminder.Width, reminder.Height)
        );
        assert_eq!(
            row.Y - model.away_header_y,
            reminder.Y - model.reminder_header_y
        );
        assert!(model.away_header_y > model.dividers[1]);
        assert!(row.Y + row.Height < model.dividers[2]);

        let rects = three_segments(row);
        let values = AWAY_MODES.map(|(_, mode)| mode);
        let y = row.Y + row.Height / 2.0;
        for (rect, mode) in rects.into_iter().zip(values) {
            let x = rect.X + rect.Width / 2.0;
            assert_eq!(model.hit(MENU_WIDTH, x, y), Some(MenuAction::AwayMode));
            assert_eq!(segment_hit(rects, values, x), Some(mode));
            assert_ne!(
                model.hit(MENU_WIDTH, x, row.Y - 1.0),
                Some(MenuAction::AwayMode)
            );
            assert_ne!(
                model.hit(MENU_WIDTH, x, row.Y + row.Height),
                Some(MenuAction::AwayMode)
            );
        }
        assert_eq!(segment_hit(rects, values, row.X + 1.0), None);
        assert_eq!(segment_hit(rects, values, row.X + row.Width - 1.0), None);
    }

    #[test]
    fn skip_and_resume_keep_the_same_selection() {
        let config = BedtimeConfig::default();
        let evening = model_at(config, 4, 23, 0, 0);
        let skipped = BedtimeConfig {
            skipped_night: Some(
                config
                    .evaluate(LocalClock {
                        year: 2026,
                        month: 12,
                        day: 4,
                        hour: 23,
                        minute: 0,
                        second: 0,
                    })
                    .night_id,
            ),
            ..config
        };
        let resumed = model_at(skipped, 5, 0, 0, 0);
        assert_eq!(
            resumed.selection_after(&evening, MenuAction::SkipTonight),
            MenuAction::ResumeTonight
        );
        assert_eq!(resumed.height(), evening.height());
    }

    #[test]
    fn layout_rows_and_dividers_are_strictly_ordered_without_overlap() {
        let configs = [
            (BedtimeConfig::default(), 15, 0),
            (BedtimeConfig::default(), 23, 0),
            (
                BedtimeConfig {
                    enabled: false,
                    ..BedtimeConfig::default()
                },
                15,
                0,
            ),
            (
                BedtimeConfig {
                    enabled: false,
                    ..BedtimeConfig::default()
                },
                23,
                0,
            ),
        ];
        for (config, hour, minute) in configs {
            let model = model_at(config, 4, hour, minute, 0);
            assert!(model.dividers.windows(2).all(|w| w[0] < w[1]));
            for pair in model.rows.windows(2) {
                assert!(
                    pair[0].y + pair[0].height <= pair[1].y,
                    "Overlapping rows: {:?} and {:?}",
                    pair[0].action,
                    pair[1].action
                );
            }
            for &divider_y in &model.dividers {
                assert!(divider_y > 0.0 && divider_y < model.height());
                for row in &model.rows {
                    assert!(
                        divider_y < row.y || divider_y >= row.y + row.height,
                        "Divider at {divider_y} intersects row {:?}",
                        row.action
                    );
                }
            }
            let stepper = model.bedtime_stepper_bounds(MENU_WIDTH);
            assert!(
                stepper.Y > model.dividers[0] && stepper.Y + stepper.Height < model.dividers[1]
            );
        }
    }

    #[test]
    fn toggle_switch_renders_cleanly_at_all_states() {
        let _gdiplus = crate::native::gdi::GdiPlus::start().unwrap();
        let surface = Surface::new(96, 48, 1.5);
        for enabled in [false, true] {
            for hovered in [false, true] {
                surface.clear(0);
                App::draw_toggle_switch(&surface, 12.0, 8.0, enabled, hovered);
            }
        }
    }
}
