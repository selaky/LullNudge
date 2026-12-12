use super::{
    App, BLUR, CLOSE, gdi::Surface, geometry::monitor_at, now, report_error, show_update_error, ui,
    win,
};
use crate::{
    anim::Palette,
    bedtime::{BedtimeConfig, BedtimeSnapshot},
    updater::{PollOutcome, State as UpdateState, Version},
};
use std::result::Result::Ok;
use std::{collections::VecDeque, mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::GdiPlus::*,
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

const MENU_WIDTH: f32 = 188.0;
const CARD_RADIUS: f32 = 12.0;
const ROW_INSET: f32 = 7.0;
const DIVIDER_INSET: f32 = 13.0;
const ROW_HEIGHT: f32 = 31.0;
const MENU_GRACE_TICKS: u64 = 15 * 10_000_000;

pub(super) fn menu_blocks_bedtime(last_activity: Option<u64>, tick_now: u64) -> bool {
    last_activity.is_some_and(|last| tick_now.saturating_sub(last) < MENU_GRACE_TICKS)
}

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
    SkipTonight,
    ResumeTonight,
    ResetTimer,
    ResetPosition,
    Update,
    Settings,
    Exit,
}

impl MenuAction {
    fn press_key(self, state: &UpdateState) -> (Self, Option<Version>) {
        let version = match (self, state) {
            (Self::Update, UpdateState::Available(info) | UpdateState::UpdateFailed(info, _)) => {
                Some(info.version)
            }
            _ => None,
        };
        (self, version)
    }
}

#[derive(Clone, Copy)]
struct MenuRow {
    action: MenuAction,
    y: f32,
    height: f32,
}

impl MenuRow {
    fn bounds(self, width: f32) -> RectF {
        RectF {
            X: ROW_INSET,
            Y: self.y,
            Width: width - ROW_INSET * 2.0,
            Height: self.height,
        }
    }
}

pub(super) struct MenuModel {
    rows: Vec<MenuRow>,
    dividers: Vec<f32>,
    skip: Option<MenuAction>,
    show_update: bool,
}

impl MenuModel {
    pub(super) fn new(
        config: BedtimeConfig,
        bedtime: BedtimeSnapshot,
        update_state: &UpdateState,
    ) -> Self {
        let skip = Self::skip_action(config, bedtime);
        let show_update = Self::should_show_update(update_state);
        let mut rows = Vec::with_capacity(6);
        let mut dividers = Vec::with_capacity(3);
        let mut cursor_y = 7.0;

        if let Some(skip_action) = skip {
            rows.push(MenuRow {
                action: skip_action,
                y: cursor_y,
                height: ROW_HEIGHT,
            });
            cursor_y += ROW_HEIGHT + 5.0;
            dividers.push(cursor_y);
            cursor_y += 6.0;
        }

        for action in [MenuAction::ResetTimer, MenuAction::ResetPosition] {
            rows.push(MenuRow {
                action,
                y: cursor_y,
                height: ROW_HEIGHT,
            });
            cursor_y += ROW_HEIGHT;
        }

        cursor_y += 5.0;
        dividers.push(cursor_y);
        cursor_y += 6.0;

        if show_update {
            rows.push(MenuRow {
                action: MenuAction::Update,
                y: cursor_y,
                height: ROW_HEIGHT,
            });
            cursor_y += ROW_HEIGHT;
        }

        rows.push(MenuRow {
            action: MenuAction::Settings,
            y: cursor_y,
            height: ROW_HEIGHT,
        });
        cursor_y += ROW_HEIGHT + 5.0;

        dividers.push(cursor_y);
        cursor_y += 6.0;

        rows.push(MenuRow {
            action: MenuAction::Exit,
            y: cursor_y,
            height: ROW_HEIGHT,
        });

        Self {
            rows,
            dividers,
            skip,
            show_update,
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

    fn should_show_update(state: &UpdateState) -> bool {
        matches!(
            state,
            UpdateState::Available(_)
                | UpdateState::Updating(_)
                | UpdateState::ReadyToRestart(_)
                | UpdateState::UpdateFailed(_, _)
        )
    }

    fn height(&self) -> f32 {
        let last = self.rows.last().unwrap();
        last.y + last.height + 7.0
    }

    fn index(&self, action: MenuAction) -> Option<usize> {
        self.rows.iter().position(|row| row.action == action)
    }

    fn hit(&self, width: f32, x: f32, y: f32) -> Option<MenuAction> {
        self.rows
            .iter()
            .find(|row| ui::rect_contains(row.bounds(width), x, y))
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

fn paint_menu_surface(
    surface: &Surface,
    width: f32,
    height: f32,
    model: &MenuModel,
    selection: Option<MenuAction>,
    update_state: &UpdateState,
) {
    surface.clear(0);

    ui::draw_glass_shell(surface, 0.0, width, height, CARD_RADIUS, None);

    for &divider_y in &model.dividers {
        surface.rect(
            DIVIDER_INSET,
            divider_y,
            width - DIVIDER_INSET * 2.0,
            1.0,
            ui::DIVIDER,
        );
    }

    for row in &model.rows {
        let selected = selection == Some(row.action);
        let (text, color, hover_fill, dot) = match row.action {
            MenuAction::SkipTonight => (
                "今晚跳过就寝".to_owned(),
                if selected { 0xfff8f3ff } else { 0xffe6e0f6 },
                Palette::TWILIGHT.mid.argb(0.32),
                Some(Palette::TWILIGHT.top.argb(0.92)),
            ),
            MenuAction::ResumeTonight => (
                "恢复今晚就寝".to_owned(),
                if selected { 0xfff8f3ff } else { 0xffe6e0f6 },
                Palette::TWILIGHT.mid.argb(0.32),
                Some(0xffb8a8e8),
            ),
            MenuAction::ResetTimer => ("重置计时".to_owned(), ui::TEXT_PRIMARY, 0x20ffffff, None),
            MenuAction::ResetPosition => {
                ("重置位置".to_owned(), ui::TEXT_PRIMARY, 0x20ffffff, None)
            }
            MenuAction::Update => match update_state {
                UpdateState::Available(info) => (
                    format!("更新到 v{}", info.version),
                    0xffb4efff,
                    0x20ffffff,
                    Some(0xff8ee2ff),
                ),
                UpdateState::Updating(ver) => (
                    format!("下载 v{ver}…"),
                    0xffb4bece,
                    0x14ffffff,
                    Some(0xff8ee2ff),
                ),
                UpdateState::ReadyToRestart(_) => (
                    "正在重启…".to_owned(),
                    0xff8ee2ff,
                    0x14ffffff,
                    Some(0xff8ee2ff),
                ),
                UpdateState::UpdateFailed(info, _) => (
                    format!("重试 v{}", info.version),
                    ui::TEXT_PRIMARY,
                    0x20ffffff,
                    Some(0xffe8ba82),
                ),
                _ => continue,
            },
            MenuAction::Settings => ("设置…".to_owned(), ui::TEXT_PRIMARY, 0x20ffffff, None),
            MenuAction::Exit => (
                "退出".to_owned(),
                if selected { 0xffffb0a8 } else { 0xffeef2f8 },
                0x2cff5c54,
                None,
            ),
        };
        let bounds = row.bounds(width);
        if selected {
            surface.fill_rounded_rect(
                bounds.X,
                bounds.Y + 1.0,
                bounds.Width,
                bounds.Height - 2.0,
                6.5,
                hover_fill,
            );
        }
        let text_x = if dot.is_some() { 28.0 } else { 18.0 };
        surface.text(
            &text,
            ui::FONT_UI,
            13.5,
            false,
            RectF {
                X: text_x,
                Y: bounds.Y,
                Width: width - text_x - 14.0,
                Height: bounds.Height,
            },
            color,
            false,
        );
        if let Some(dot_color) = dot {
            let cy = bounds.Y + bounds.Height * 0.5;
            surface.ellipse(15.0, cy - 2.75, 5.5, 5.5, dot_color);
        }
    }
}

impl App {
    pub(super) fn sync_open_menu_bedtime(&mut self) {
        self.sync_open_menu_structure();
    }

    fn sync_open_menu_structure(&mut self) {
        let next_skip = MenuModel::skip_action(self.config.bedtime, self.bedtime);
        let next_update = MenuModel::should_show_update(self.updater.state());
        if self.popup.is_none()
            || (self.menu_model.skip == next_skip && self.menu_model.show_update == next_update)
        {
            return;
        }
        let model = MenuModel::new(self.config.bedtime, self.bedtime, self.updater.state());
        self.selected = if self.menu_keyboard_selection {
            self.selected
                .map(|action| model.selection_after(&self.menu_model, action))
        } else {
            self.selected.and_then(|action| {
                let prev_y = self
                    .menu_model
                    .index(action)
                    .map(|i| self.menu_model.rows[i].y)?;
                let mapped = model.selection_after(&self.menu_model, action);
                let next_y = model.rows[model.index(mapped)?].y;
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
        let target_w = (MENU_WIDTH * self.scale).round() as i32;
        let target_h = (self.menu_model.height() * self.scale).round() as i32;
        if surface.width == target_w && surface.height == target_h {
            return;
        }
        let mut rect = RECT::default();
        unsafe {
            win(GetWindowRect(self.menu, &mut rect));
            let (monitor, _) = monitor_at(POINT {
                x: rect.left,
                y: rect.top,
            });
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
        self.update_bedtime(now(), false);
        self.menu_model = MenuModel::new(self.config.bedtime, self.bedtime, self.updater.state());
        self.selected = None;
        self.menu_pressed = None;
        self.menu_keyboard_selection = false;
        let height = self.menu_model.height();
        self.popup = Some(Surface::new(
            (MENU_WIDTH * self.scale).round() as i32,
            (height * self.scale).round() as i32,
            self.scale,
        ));
        unsafe {
            let (monitor, _) = monitor_at(point);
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
                if self.settings_state.shown {
                    self.settings_state.autostart_error = Some(err);
                } else {
                    self.background_errors
                        .push_back(BackgroundError::Autostart(err));
                }
            } else if previous == crate::autostart::State::Applying
                && matches!(self.autostart.state(), crate::autostart::State::Ready(_))
            {
                self.settings_state.autostart_error = None;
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
                        self.hide_settings();
                        self.restart_after_exit = Some(exe_path);
                        return false;
                    }
                    Err(err) => Some(err),
                },
                PollOutcome::Error(err) => Some(err),
                PollOutcome::None | PollOutcome::Changed => None,
            };
            if let Some(err) = update_error {
                if self.settings_state.shown {
                    self.settings_state.update_error = Some(err);
                } else {
                    self.background_errors
                        .push_back(BackgroundError::Update(err));
                }
            } else if update_changed
                && !matches!(
                    self.updater.state(),
                    UpdateState::CheckFailed(_) | UpdateState::UpdateFailed(_, _)
                )
            {
                self.settings_state.update_error = None;
            }
            if self.popup.is_some() && update_changed {
                self.sync_open_menu_structure();
                if self.popup.is_some() {
                    self.draw_menu();
                }
            }
            if self.settings_state.shown && (autostart_changed || update_changed) {
                self.draw_settings(now());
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
            self.sync_window_events();
        }
    }

    pub(super) fn hide_menu(&mut self) {
        unsafe {
            ShowWindow(self.menu, SW_HIDE);
        }
        self.popup = None;
        self.menu_pressed = None;
        self.menu_last_activity = None;
    }

    pub(super) fn draw_menu(&self) {
        let surface = self.popup.as_ref().unwrap();
        let width = surface.width as f32 / self.scale;
        let height = surface.height as f32 / self.scale;
        paint_menu_surface(
            surface,
            width,
            height,
            &self.menu_model,
            self.selected,
            self.updater.state(),
        );

        let mut rect = RECT::default();
        unsafe {
            win(GetWindowRect(self.menu, &mut rect));
        }
        surface.present(self.menu, rect.left, rect.top);
    }

    fn activate_menu(&mut self, action: MenuAction) -> Result<bool, String> {
        match action {
            MenuAction::SkipTonight | MenuAction::ResumeTonight => {
                let mut next = self.config;
                next.bedtime.skipped_night =
                    (action == MenuAction::SkipTonight).then_some(self.bedtime.night_id);
                self.hide_menu();
                self.apply_config(next)?;
            }
            MenuAction::ResetTimer => {
                self.hide_menu();
                self.reset();
            }
            MenuAction::ResetPosition => {
                self.hide_menu();
                self.reset_position()?;
            }
            MenuAction::Update => match self.updater.state() {
                UpdateState::Available(_) | UpdateState::UpdateFailed(_, _) => {
                    self.settings_state.update_error = None;
                    self.updater.install();
                    if self.settings_state.shown {
                        self.draw_settings(now());
                    }
                    self.draw_menu();
                }
                _ => (),
            },
            MenuAction::Settings => {
                self.hide_menu();
                self.show_settings();
            }
            MenuAction::Exit => return Ok(false),
        }
        Ok(true)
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
            WM_LBUTTONDOWN if self.popup.is_some() => {
                let width = self.popup.as_ref().unwrap().width as f32 / self.scale;
                self.menu_pressed = self
                    .menu_model
                    .hit(width, x, y)
                    .map(|action| action.press_key(self.updater.state()));
            }
            WM_LBUTTONUP if self.popup.is_some() => {
                let width = self.popup.as_ref().unwrap().width as f32 / self.scale;
                let pressed = self.menu_pressed.take();
                if let Some(action) = self
                    .menu_model
                    .hit(width, x, y)
                    .filter(|&a| pressed == Some(a.press_key(self.updater.state())))
                {
                    return self.activate_menu(action);
                }
            }
            BLUR if unsafe { GetForegroundWindow() } != self.menu => self.hide_menu(),
            WM_MOUSEMOVE if self.popup.is_some() => {
                let width = self.popup.as_ref().unwrap().width as f32 / self.scale;
                let action = self.menu_model.hit(width, x, y);
                self.menu_keyboard_selection = false;
                if self.selected != action {
                    self.selected = action;
                    self.draw_menu();
                }
                let clickable = match action {
                    Some(MenuAction::Update) => !matches!(
                        self.updater.state(),
                        UpdateState::Updating(_) | UpdateState::ReadyToRestart(_)
                    ),
                    Some(_) => true,
                    None => false,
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
                if self.selected.take().is_some() {
                    self.draw_menu();
                }
            }
            WM_KEYDOWN if self.popup.is_some() => match (message.wParam as u16, self.selected) {
                (VK_ESCAPE, _) => self.hide_menu(),
                (key @ (VK_DOWN | VK_UP), selected) => {
                    self.menu_keyboard_selection = true;
                    self.selected = Some(self.menu_model.step(selected, key == VK_DOWN));
                    self.draw_menu();
                }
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
    use crate::{bedtime::LocalClock, updater::ReleaseInfo};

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

    fn model_at(
        config: BedtimeConfig,
        day: u32,
        hour: u32,
        minute: u32,
        update_state: &UpdateState,
    ) -> MenuModel {
        let clock = LocalClock {
            year: 2026,
            month: 12,
            day,
            hour,
            minute,
            second: 0,
        };
        MenuModel::new(config, config.evaluate(clock), update_state)
    }

    fn available_update() -> UpdateState {
        UpdateState::Available(ReleaseInfo {
            version: Version::parse("1.2.0").unwrap(),
            download_url: String::new(),
            sha256: None,
            checksum_url: None,
        })
    }

    #[test]
    fn update_press_is_bound_to_the_offered_version() {
        let mut state = available_update();
        let pressed = MenuAction::Update.press_key(&state);
        assert_eq!(pressed.1, Version::parse("1.2.0"));
        let UpdateState::Available(info) = &mut state else {
            unreachable!()
        };
        info.version.patch += 1;
        assert_ne!(pressed, MenuAction::Update.press_key(&state));
        assert_ne!(pressed, MenuAction::Update.press_key(&UpdateState::Idle));
        assert_eq!(
            MenuAction::Exit.press_key(&state),
            MenuAction::Exit.press_key(&UpdateState::Idle)
        );
    }

    #[test]
    fn menu_release_ignores_update_row_when_offered_version_changed_mid_click() {
        crate::native::tests::with_test_app(|app| {
            app.menu_model = model_at(BedtimeConfig::default(), 0, 15, 0, &available_update());
            let width = 180.0;
            app.popup = Some(Surface::new(width as i32, 240, 1.0));
            let update_row = app
                .menu_model
                .rows
                .iter()
                .find(|r| r.action == MenuAction::Update)
                .unwrap();
            let y = update_row.y + update_row.height * 0.5;
            // Record a press bound to v1.2.0, while app.updater is Idle (changed state).
            app.menu_pressed = Some((MenuAction::Update, Version::parse("1.2.0")));
            let up = MSG {
                message: WM_LBUTTONUP,
                ..Default::default()
            };
            assert!(app.menu_event(&up, width * 0.5, y).unwrap());
            // Popup stays open (did not activate update) because the release version no longer matches.
            assert!(app.popup.is_some());
        });
    }

    #[test]
    fn menu_legibility() {
        use crate::native::gdi::{GdiPlus, TextAudit};

        let _gdiplus = GdiPlus::start().unwrap();
        let mut failures = Vec::new();
        for (hour, update, expected) in [
            (15, UpdateState::Idle, "设置…"),
            (22, UpdateState::Idle, "今晚跳过就寝"),
            (15, available_update(), "更新到 v1.2.0"),
        ] {
            let model = model_at(BedtimeConfig::default(), 4, hour, 30, &update);
            for scale in [1.0, 1.25] {
                let surface = Surface::new(
                    (MENU_WIDTH * scale).round() as i32,
                    (model.height() * scale).round() as i32,
                    scale,
                );
                // Mouse and keyboard selection share the same highlighted row.
                for selected in
                    std::iter::once(None).chain(model.rows.iter().map(|r| Some(r.action)))
                {
                    surface.enable_text_audit();
                    paint_menu_surface(
                        &surface,
                        surface.width as f32 / scale,
                        surface.height as f32 / scale,
                        &model,
                        selected,
                        &update,
                    );
                    let calls = surface.take_text_audit();
                    let scene = format!("Menu {expected} {selected:?} @{scale}");
                    assert_eq!(calls.len(), model.rows.len(), "{scene}");
                    assert!(calls.iter().any(|c| c.text == expected), "{scene}");
                    assert!(
                        calls.iter().all(|c| c.fully_onscreen),
                        "{scene}: clipped row"
                    );
                    failures.extend(TextAudit::violations(&scene, &calls, &[], &[]));
                }
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }

    #[test]
    fn slim_menu_contains_only_immediate_actions_and_dynamic_evening_or_update_rows() {
        use MenuAction::*;
        let cfg = BedtimeConfig::default();
        let daytime = model_at(cfg, 4, 15, 0, &UpdateState::Idle);
        let actions: Vec<_> = daytime.rows.iter().map(|r| r.action).collect();
        assert_eq!(actions, vec![ResetTimer, ResetPosition, Settings, Exit]);

        let evening = model_at(cfg, 4, 22, 30, &UpdateState::Idle);
        let evening_actions: Vec<_> = evening.rows.iter().map(|r| r.action).collect();
        assert_eq!(
            evening_actions,
            vec![SkipTonight, ResetTimer, ResetPosition, Settings, Exit]
        );

        let update_available = available_update();
        let with_update = model_at(cfg, 4, 15, 0, &update_available);
        let update_actions: Vec<_> = with_update.rows.iter().map(|r| r.action).collect();
        assert_eq!(
            update_actions,
            vec![ResetTimer, ResetPosition, Update, Settings, Exit]
        );
        assert_eq!(with_update.step(None, true), ResetTimer);
        assert_eq!(with_update.step(Some(Exit), true), ResetTimer);
        assert_eq!(with_update.step(Some(ResetTimer), false), Exit);
    }
}
