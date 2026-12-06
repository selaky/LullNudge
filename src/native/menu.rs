use super::{App, BLUR, CLOSE, gdi::Surface, now, report_error, show_update_error, win};
use crate::{
    anim::Palette,
    audio::{EffectiveMode, ReminderMode},
    autostart::State as StartupState,
    bedtime::{BedtimeConfig, BedtimeSnapshot, STEP_MINUTES},
    updater::{CURRENT_VERSION, PollOutcome, State as UpdateState},
};
use std::result::Result::Ok;
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::{Gdi::*, GdiPlus::*},
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const REMINDER_MODES: [(&str, ReminderMode); 3] = [
    ("自动", ReminderMode::Auto),
    ("声音", ReminderMode::Sound),
    ("静音", ReminderMode::SilentVisual),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum MenuAction {
    ReminderMode,
    BedtimeTime,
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
            MenuAction::ReminderMode | MenuAction::BedtimeTime => 10.0,
            _ => 6.0,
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
    skip: Option<MenuAction>,
}

impl MenuModel {
    pub(super) fn new(config: BedtimeConfig, bedtime: BedtimeSnapshot) -> Self {
        let skip = Self::skip_action(config, bedtime);
        let mut rows = vec![
            MenuRow {
                action: MenuAction::ReminderMode,
                y: 68.0,
                height: 26.0,
            },
            MenuRow {
                action: MenuAction::BedtimeTime,
                y: 132.0,
                height: 26.0,
            },
        ];
        rows.extend(
            skip.into_iter()
                .chain([
                    MenuAction::ResetTimer,
                    MenuAction::ResetPosition,
                    MenuAction::Autostart,
                    MenuAction::Update,
                    MenuAction::Exit,
                ])
                .enumerate()
                .map(|(index, action)| MenuRow {
                    action,
                    y: 172.0 + index as f32 * 27.0,
                    height: 27.0,
                }),
        );
        Self { rows, skip }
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum BedtimeSegment {
    Earlier,
    Toggle,
    Later,
}

const BEDTIME_SEGMENTS: [(BedtimeSegment, &str); 3] = [
    (BedtimeSegment::Earlier, "−"),
    (BedtimeSegment::Toggle, ""),
    (BedtimeSegment::Later, "+"),
];

fn segments(row: RectF, widths: [f32; 3]) -> [RectF; 3] {
    let mut x = row.X + 2.0;
    widths.map(|width| {
        let rect = RectF {
            X: x,
            Width: width,
            ..row
        };
        x += width;
        rect
    })
}

fn reminder_segments(row: RectF) -> [RectF; 3] {
    segments(row, [(row.Width - 4.0) / 3.0; 3])
}

fn bedtime_segments(row: RectF) -> [RectF; 3] {
    segments(row, [36.0, row.Width - 76.0, 36.0])
}

fn segment_hit<T>(rects: [RectF; 3], values: [T; 3], x: f32) -> Option<T> {
    rects
        .into_iter()
        .zip(values)
        .find_map(|(rect, value)| (rect.X..rect.X + rect.Width).contains(&x).then_some(value))
}

impl App {
    fn menu_layout_width(&self) -> f32 {
        self.capsule
            .menu_width(&format!("当前总积分  {}", self.session.score))
            .max(210.0)
    }

    pub(super) fn sync_open_menu_bedtime(&mut self) {
        if self.popup.is_none()
            || self.menu_model.skip == MenuModel::skip_action(self.bedtime_config, self.bedtime)
        {
            return;
        }
        let model = MenuModel::new(self.bedtime_config, self.bedtime);
        self.selected = if self.menu_keyboard_selection {
            self.selected
                .map(|action| model.selection_after(&self.menu_model, action))
        } else {
            self.hover_segment = None;
            self.hover_bedtime_seg = None;
            None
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
        self.hover_segment = None;
        self.hover_bedtime_seg = None;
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
    }

    pub(super) fn autostart_completed(&mut self) {
        let error = self.autostart.poll();
        if self.popup.is_some() {
            self.draw_menu();
        }
        if let Some(err) = error {
            report_error(&err);
        }
    }

    pub(super) fn update_completed(&mut self) -> Result<bool, String> {
        let outcome = self.updater.poll();
        match outcome {
            PollOutcome::Restart(exe_path) => {
                self.hide_menu();
                self.restart_after_exit = Some(exe_path);
                return Ok(false);
            }
            PollOutcome::Error(err) => {
                if self.popup.is_some() {
                    self.draw_menu();
                }
                show_update_error(&err);
            }
            PollOutcome::None => {
                if self.popup.is_some() {
                    self.draw_menu();
                }
            }
        }
        Ok(true)
    }

    pub(super) fn hide_menu(&mut self) {
        unsafe {
            ShowWindow(self.menu, SW_HIDE);
        }
        self.popup = None;
    }

    pub(super) fn draw_menu(&self) {
        let surface = self.popup.as_ref().unwrap();
        let width = surface.width as f32 / self.scale;
        let height = surface.height as f32 / self.scale;
        surface.clear(0);

        // Sleek rounded frosted dark menu card
        surface.fill_rounded_rect(0.0, 0.0, width, height, 10.0, 0xf51c1e26);
        surface.stroke_rounded_rect(0.5, 0.5, width - 1.0, height - 1.0, 10.0, 0x36ffffff, 1.0);

        // Score header
        surface.text_aligned(
            "当前总积分",
            "Microsoft YaHei UI",
            12.0,
            false,
            RectF {
                X: 14.0,
                Y: 8.0,
                Width: width - 70.0,
                Height: 24.0,
            },
            0xff9aa1ad,
            StringAlignmentNear,
        );
        surface.text_aligned(
            &self.session.score.to_string(),
            "Segoe UI",
            14.0,
            true,
            RectF {
                X: width - 78.0,
                Y: 7.0,
                Width: 64.0,
                Height: 25.0,
            },
            0xffffd700,
            StringAlignmentFar,
        );

        // Subtle divider 1
        surface.rect(10.0, 38.0, width - 20.0, 1.0, 0x1effffff);

        // Mode switcher label + live Auto status
        surface.text_aligned(
            "提醒模式",
            "Microsoft YaHei UI",
            12.0,
            false,
            RectF {
                X: 14.0,
                Y: 44.0,
                Width: 72.0,
                Height: 20.0,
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
                X: 84.0,
                Y: 44.0,
                Width: width - 98.0,
                Height: 20.0,
            },
            if self.effective_mode() == EffectiveMode::SilentVisual {
                0xff72d8ff
            } else {
                0xff8b92a0
            },
            StringAlignmentFar,
        );

        // 3-Way Segmented Pill Toggle: [ 自动 | 声音 | 静音 ]
        let reminder_row = self.menu_model.row(MenuAction::ReminderMode).bounds(width);
        let RectF {
            X: seg_x,
            Y: seg_y,
            Width: seg_w,
            Height: seg_h,
        } = reminder_row;
        if self.selected == Some(MenuAction::ReminderMode) {
            surface.stroke_rounded_rect(
                seg_x - 1.0,
                seg_y - 1.0,
                seg_w + 2.0,
                seg_h + 2.0,
                8.0,
                0x4572d8ff,
                1.0,
            );
        }
        surface.fill_rounded_rect(seg_x, seg_y, seg_w, seg_h, 7.0, 0xff12141a);
        for ((label, mode), rect) in REMINDER_MODES
            .into_iter()
            .zip(reminder_segments(reminder_row))
        {
            let (bx, each_w) = (rect.X, rect.Width);
            let active = self.reminder_mode == mode;
            if active {
                surface.fill_rounded_rect(bx, seg_y + 2.0, each_w, seg_h - 4.0, 5.5, 0xff323846);
                surface.stroke_rounded_rect(
                    bx + 0.5,
                    seg_y + 2.5,
                    each_w - 1.0,
                    seg_h - 5.0,
                    5.5,
                    0x2effffff,
                    1.0,
                );
            } else if self.hover_segment == Some(mode) {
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
                if active { 0xffffffff } else { 0xff98a0ae },
                true,
            );
        }

        // Subtle divider 2
        surface.rect(10.0, 102.0, width - 20.0, 1.0, 0x1effffff);

        // Bedtime reminder header + status
        surface.text_aligned(
            "就寝提醒",
            "Microsoft YaHei UI",
            12.0,
            false,
            RectF {
                X: 14.0,
                Y: 108.0,
                Width: 72.0,
                Height: 20.0,
            },
            0xffcfd5df,
            StringAlignmentNear,
        );
        let (bed_hint, bed_hint_color) = if !self.bedtime_config.enabled {
            ("已关闭", 0xff8b92a0)
        } else if self.bedtime.skipped_tonight {
            ("今晚跳过", 0xffb6a4d8)
        } else {
            ("已开启", Palette::TWILIGHT.accent_text.argb(1.0))
        };
        surface.text_aligned(
            bed_hint,
            "Microsoft YaHei UI",
            10.5,
            false,
            RectF {
                X: 84.0,
                Y: 108.0,
                Width: width - 98.0,
                Height: 20.0,
            },
            bed_hint_color,
            StringAlignmentFar,
        );

        // Bedtime Stepper Pill: [ − | 23:00 | + ]
        let bed_row = self.menu_model.row(MenuAction::BedtimeTime).bounds(width);
        let RectF {
            X: seg_x,
            Y: bed_y,
            Width: seg_w,
            Height: seg_h,
        } = bed_row;
        if self.selected == Some(MenuAction::BedtimeTime) {
            surface.stroke_rounded_rect(
                seg_x - 1.0,
                bed_y - 1.0,
                seg_w + 2.0,
                seg_h + 2.0,
                8.0,
                Palette::TWILIGHT.top.argb(0.45),
                1.0,
            );
        }
        surface.fill_rounded_rect(seg_x, bed_y, seg_w, seg_h, 7.0, 0xff12141a);
        let time_str = self.bedtime_config.format_time();
        for ((segment, label), rect) in BEDTIME_SEGMENTS.into_iter().zip(bedtime_segments(bed_row))
        {
            let (bx, bw) = (rect.X, rect.Width);
            let is_mid = segment == BedtimeSegment::Toggle;
            let hovered = self.hover_bedtime_seg == Some(segment);
            if is_mid && self.bedtime_config.enabled {
                let fill = if hovered {
                    Palette::TWILIGHT.mid.argb(0.42)
                } else {
                    Palette::TWILIGHT.mid.argb(0.28)
                };
                surface.fill_rounded_rect(bx, bed_y + 2.0, bw, seg_h - 4.0, 5.5, fill);
                surface.stroke_rounded_rect(
                    bx + 0.5,
                    bed_y + 2.5,
                    bw - 1.0,
                    seg_h - 5.0,
                    5.5,
                    Palette::TWILIGHT.top.argb(0.32),
                    1.0,
                );
            } else if hovered {
                surface.fill_rounded_rect(bx, bed_y + 2.0, bw, seg_h - 4.0, 5.5, 0x16ffffff);
            }
            let text = if is_mid { time_str.as_str() } else { label };
            let fg = if is_mid {
                if self.bedtime_config.enabled {
                    0xffffffff
                } else {
                    0xff747b8a
                }
            } else if hovered {
                0xffffffff
            } else {
                0xff9aa1ad
            };
            surface.text(
                text,
                "Segoe UI",
                if is_mid { 12.5 } else { 14.0 },
                is_mid && self.bedtime_config.enabled,
                RectF {
                    X: bx,
                    Y: bed_y + if is_mid { 0.5 } else { -0.5 },
                    Width: bw,
                    Height: seg_h - 2.0,
                },
                fg,
                true,
            );
        }

        // Subtle divider 3
        surface.rect(10.0, 166.0, width - 20.0, 1.0, 0x1effffff);

        // Action rows
        for row in &self.menu_model.rows {
            let (text, color, hint, check, dot) = match row.action {
                MenuAction::ReminderMode | MenuAction::BedtimeTime => continue,
                MenuAction::SkipTonight => ("今晚跳过就寝".to_owned(), 0xffe4e8f0, None, false, None),
                MenuAction::ResumeTonight => {
                    ("恢复今晚就寝".to_owned(), 0xffe4e8f0, None, false, None)
                }
                MenuAction::ResetTimer => ("重置计时".to_owned(), 0xffe4e8f0, None, false, None),
                MenuAction::ResetPosition => ("重置位置".to_owned(), 0xffe4e8f0, None, false, None),
                MenuAction::Autostart => {
                    let (color, hint, check) = match self.autostart.state() {
                        StartupState::Loading => {
                            (0xff8b92a0, Some(("读取中…".to_owned(), 0xff8b92a0)), false)
                        }
                        StartupState::Applying => {
                            (0xff8b92a0, Some(("应用中…".to_owned(), 0xff8b92a0)), false)
                        }
                        StartupState::Ready(enabled) => (0xffe4e8f0, None, enabled),
                        StartupState::Unavailable => {
                            (0xff9aa1ad, Some(("不可用".to_owned(), 0xffd6a36c)), false)
                        }
                    };
                    ("开机自启动".to_owned(), color, hint, check, None)
                }
                MenuAction::Update => match self.updater.state() {
                    UpdateState::Idle | UpdateState::UpToDate { manual: false } => (
                        "检查更新".to_owned(),
                        0xffe4e8f0,
                        Some((format!("v{CURRENT_VERSION}"), 0xff7e8694)),
                        false,
                        None,
                    ),
                    UpdateState::Checking { .. } => (
                        "检查更新".to_owned(),
                        0xff8b92a0,
                        Some(("检查中…".to_owned(), 0xff8b92a0)),
                        false,
                        None,
                    ),
                    UpdateState::UpToDate { manual: true } => (
                        "检查更新".to_owned(),
                        0xffe4e8f0,
                        Some(("已是最新".to_owned(), 0xff72d8ff)),
                        false,
                        None,
                    ),
                    UpdateState::Available(info) => (
                        format!("更新到 v{}", info.version),
                        0xffa6ebff,
                        Some(("点击更新".to_owned(), 0xff72d8ff)),
                        false,
                        Some(0xff72d8ff),
                    ),
                    UpdateState::Updating(ver) => (
                        format!("更新到 v{ver}"),
                        0xff8b92a0,
                        Some(("下载中…".to_owned(), 0xff72d8ff)),
                        false,
                        Some(0xff72d8ff),
                    ),
                    UpdateState::ReadyToRestart(_) => (
                        "正在重启…".to_owned(),
                        0xff72d8ff,
                        None,
                        false,
                        Some(0xff72d8ff),
                    ),
                    UpdateState::NoRelease => (
                        "检查更新".to_owned(),
                        0xffe4e8f0,
                        Some(("暂无发布".to_owned(), 0xff9aa1ad)),
                        false,
                        None,
                    ),
                    UpdateState::CheckFailed(_) => (
                        "检查更新".to_owned(),
                        0xffe4e8f0,
                        Some(("检查失败".to_owned(), 0xffd6a36c)),
                        false,
                        None,
                    ),
                    UpdateState::UpdateFailed(info, _) => (
                        format!("重试 v{}", info.version),
                        0xffe4e8f0,
                        Some(("更新失败".to_owned(), 0xffd6a36c)),
                        false,
                        Some(0xffd6a36c),
                    ),
                },
                MenuAction::Exit => (
                    "退出".to_owned(),
                    if self.selected == Some(MenuAction::Exit) {
                        0xffff8078
                    } else {
                        0xffe4e8f0
                    },
                    None,
                    false,
                    None,
                ),
            };
            let selected = self.selected == Some(row.action);
            let bounds = row.bounds(width);
            let y = bounds.Y;
            let h = bounds.Height - 1.0;
            if selected {
                surface.fill_rounded_rect(bounds.X, y, bounds.Width, h, 6.0, 0x22ffffff);
            }
            surface.text(
                &text,
                "Microsoft YaHei UI",
                12.5,
                false,
                RectF {
                    X: 28.0,
                    Y: y,
                    Width: width - 36.0,
                    Height: h,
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
                        Y: y,
                        Width: width - 126.0,
                        Height: h,
                    },
                    hint_color,
                    StringAlignmentFar,
                );
            }
            if check {
                surface.line(13.5, y + 13.5, 16.5, y + 16.5, 0xff72d8ff, 1.6);
                surface.line(16.5, y + 16.5, 22.0, y + 9.5, 0xff72d8ff, 1.6);
            } else if let Some(dot_color) = dot {
                surface.ellipse(14.5, y + (h - 6.0) * 0.5, 6.0, 6.0, dot_color);
            }
        }

        let mut rect = RECT::default();
        unsafe {
            win(GetWindowRect(self.menu, &mut rect));
        }
        surface.present(self.menu, rect.left, rect.top);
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

    fn apply_bedtime_config(&mut self, config: BedtimeConfig) -> Result<(), String> {
        config.save()?;
        self.bedtime_config = config;
        let tick_now = now();
        self.update_bedtime(tick_now, false);
        self.update_veil(0.0);
        self.render_work_frame(0.0);
        self.update_timer_cadence();
        if self.popup.is_some() {
            self.draw_menu();
        }
        Ok(())
    }

    fn step_bedtime(&mut self, delta: i32) -> Result<(), String> {
        let mut cfg = self.bedtime_config;
        cfg.enabled = true;
        cfg.step_minutes(delta);
        self.apply_bedtime_config(cfg)
    }

    fn toggle_bedtime_enabled(&mut self) -> Result<(), String> {
        let mut cfg = self.bedtime_config;
        cfg.enabled = !cfg.enabled;
        self.apply_bedtime_config(cfg)
    }

    fn activate_menu(&mut self, action: MenuAction) -> Result<bool, String> {
        match action {
            MenuAction::ReminderMode => self.set_reminder_mode(self.reminder_mode.next())?,
            MenuAction::BedtimeTime => self.toggle_bedtime_enabled()?,
            MenuAction::Autostart => match self.autostart.state() {
                StartupState::Loading | StartupState::Applying => (),
                StartupState::Unavailable => {
                    self.autostart.refresh();
                    self.draw_menu();
                }
                StartupState::Ready(_) => {
                    self.hide_menu();
                    self.autostart.toggle();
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
                self.hide_menu();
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

    fn menu_pointer_target(
        &self,
        x: f32,
        y: f32,
    ) -> (
        Option<MenuAction>,
        Option<ReminderMode>,
        Option<BedtimeSegment>,
    ) {
        let surface = self.popup.as_ref().unwrap();
        let width = surface.width as f32 / surface.scale;
        match self.menu_model.hit(width, x, y) {
            Some(MenuAction::ReminderMode) => {
                let row = self.menu_model.row(MenuAction::ReminderMode).bounds(width);
                let mode = segment_hit(
                    reminder_segments(row),
                    REMINDER_MODES.map(|(_, mode)| mode),
                    x,
                );
                (None, mode, None)
            }
            Some(MenuAction::BedtimeTime) => {
                let row = self.menu_model.row(MenuAction::BedtimeTime).bounds(width);
                let segment = segment_hit(
                    bedtime_segments(row),
                    BEDTIME_SEGMENTS.map(|(segment, _)| segment),
                    x,
                );
                (None, None, segment)
            }
            action => (action, None, None),
        }
    }

    pub(super) fn menu_event(&mut self, message: &MSG, x: f32, y: f32) -> Result<bool, String> {
        let window = message.hwnd;
        match message.message {
            CLOSE => self.hide_menu(),
            WM_LBUTTONUP if self.popup.is_some() => {
                let (action, mode, segment) = self.menu_pointer_target(x, y);
                if let Some(mode) = mode {
                    self.set_reminder_mode(mode)?;
                } else if let Some(segment) = segment {
                    match segment {
                        BedtimeSegment::Earlier => self.step_bedtime(-STEP_MINUTES)?,
                        BedtimeSegment::Toggle => self.toggle_bedtime_enabled()?,
                        BedtimeSegment::Later => self.step_bedtime(STEP_MINUTES)?,
                    }
                } else if let Some(action) = action {
                    return self.activate_menu(action);
                }
            }
            BLUR if unsafe { GetForegroundWindow() } != self.menu => self.hide_menu(),
            WM_MOUSEMOVE if self.popup.is_some() => {
                let (action, mode, segment) = self.menu_pointer_target(x, y);
                self.menu_keyboard_selection = false;
                if self.hover_segment != mode
                    || self.hover_bedtime_seg != segment
                    || self.selected != action
                {
                    self.hover_segment = mode;
                    self.hover_bedtime_seg = segment;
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
                    None => mode.is_some() || segment.is_some(),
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
                    || self.selected.is_some()
                {
                    self.hover_segment = None;
                    self.hover_bedtime_seg = None;
                    self.selected = None;
                    self.draw_menu();
                }
            }
            WM_KEYDOWN if self.popup.is_some() => match (message.wParam as u16, self.selected) {
                (VK_ESCAPE, _) => self.hide_menu(),
                (key @ (VK_DOWN | VK_UP), selected) => {
                    self.menu_keyboard_selection = true;
                    self.hover_segment = None;
                    self.hover_bedtime_seg = None;
                    self.selected = Some(self.menu_model.step(selected, key == VK_DOWN));
                    self.draw_menu();
                }
                (VK_RIGHT, Some(MenuAction::ReminderMode)) => {
                    self.set_reminder_mode(self.reminder_mode.next())?
                }
                (VK_LEFT, Some(MenuAction::ReminderMode)) => {
                    self.set_reminder_mode(self.reminder_mode.prev())?
                }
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
                    BedtimeTime,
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
                    BedtimeTime,
                    SkipTonight,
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
                    BedtimeTime,
                    SkipTonight,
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
                    BedtimeTime,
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
                assert_eq!(model.hit(198.0, 50.0, row.y + 1.0), Some(*action));
                selected = Some(model.step(selected, true));
                assert_eq!(selected, Some(*action));
            }
            assert_eq!(model.rows.len(), actions.len());
            assert_eq!(model.step(selected, true), ReminderMode);
            assert_eq!(model.step(Some(ReminderMode), false), Exit);
        }
        assert_eq!(evening.height() - before.height(), 27.0);
        assert_eq!(late.height() - morning.height(), 27.0);
        assert_eq!(evening.selection_after(&before, Exit), Exit);
        assert_eq!(morning.selection_after(&late, Autostart), Autostart);
        assert_eq!(morning.selection_after(&late, SkipTonight), ResetTimer);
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
}
