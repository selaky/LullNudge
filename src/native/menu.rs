use super::{App, BLUR, CLOSE, gdi::Surface, now, win};
use crate::{
    anim::Palette,
    audio::{EffectiveMode, ReminderMode},
    bedtime::{BedtimeConfig, STEP_MINUTES},
};
use std::result::Result::Ok;
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::{Gdi::*, GdiPlus::*},
    UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};

impl App {
    fn menu_layout_width(&self) -> f32 {
        self.capsule
            .menu_width(&format!("当前总积分  {}", self.session.score))
            .max(198.0)
    }

    fn menu_has_skip_row(&self) -> bool {
        self.bedtime_config.enabled
            && (self.bedtime.in_evening_window || self.bedtime.skipped_tonight)
    }

    fn menu_action_count(&self) -> i32 {
        if self.menu_has_skip_row() { 5 } else { 4 }
    }

    fn menu_max_selected(&self) -> i32 {
        1 + self.menu_action_count()
    }

    fn menu_layout_height(&self) -> f32 {
        172.0 + self.menu_action_count() as f32 * 27.0 + 6.0
    }

    fn resize_open_menu_if_needed(&mut self) {
        let Some(surface) = self.popup.as_ref() else {
            return;
        };
        let target_w = (self.menu_layout_width() * self.scale).round() as i32;
        let target_h = (self.menu_layout_height() * self.scale).round() as i32;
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

    pub(super) fn show_menu(&mut self) -> Result<(), String> {
        let mut point = POINT::default();
        unsafe {
            win(GetCursorPos(&mut point));
        }
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        self.startup_enabled = crate::autostart::enabled()?;
        self.refresh_audio_state(true);
        self.update_bedtime(now(), false);
        self.selected = -1;
        self.hover_segment = -1;
        self.hover_bedtime_seg = -1;
        let width = self.menu_layout_width();
        let height = self.menu_layout_height();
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
        Ok(())
    }

    pub(super) fn hide_menu(&mut self) {
        unsafe {
            ShowWindow(self.menu, SW_HIDE);
        }
        self.popup = None;
    }

    fn draw_menu(&self) {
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
        let seg_x = 10.0;
        let seg_y = 68.0;
        let seg_w = width - 20.0;
        let seg_h = 26.0;
        if self.selected == 0 {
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
        let each_w = (seg_w - 4.0) / 3.0;
        for (idx, (label, mode)) in [
            ("自动", ReminderMode::Auto),
            ("声音", ReminderMode::Sound),
            ("静音", ReminderMode::SilentVisual),
        ]
        .into_iter()
        .enumerate()
        {
            let bx = seg_x + 2.0 + idx as f32 * each_w;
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
            } else if self.hover_segment == idx as i32 {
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
        let bed_y = 132.0;
        if self.selected == 1 {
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
        let step_w = 36.0;
        let mid_w = seg_w - 4.0 - step_w * 2.0;
        let zones = [
            (seg_x + 2.0, step_w, "−"),
            (seg_x + 2.0 + step_w, mid_w, ""),
            (seg_x + 2.0 + step_w + mid_w, step_w, "+"),
        ];
        let time_str = self.bedtime_config.format_time();
        for (idx, (bx, bw, label)) in zones.into_iter().enumerate() {
            let is_mid = idx == 1;
            let hovered = self.hover_bedtime_seg == idx as i32;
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
        let has_skip = self.menu_has_skip_row();
        let mut rows: Vec<(&str, bool, bool)> = Vec::with_capacity(5);
        if has_skip {
            let skip_label = if self.bedtime.skipped_tonight {
                "恢复今晚就寝"
            } else {
                "今晚跳过就寝"
            };
            rows.push((skip_label, false, false));
        }
        rows.push(("重置计时", false, false));
        rows.push(("重置位置", false, false));
        rows.push(("开机自启动", true, false));
        rows.push(("退出", false, true));

        for (index, (text, is_autostart, is_exit)) in rows.into_iter().enumerate() {
            let y = 172.0 + index as f32 * 27.0;
            let item_id = index as i32 + 2;
            if self.selected == item_id {
                surface.fill_rounded_rect(6.0, y, width - 12.0, 26.0, 6.0, 0x22ffffff);
            }
            surface.text(
                text,
                "Microsoft YaHei UI",
                12.5,
                false,
                RectF {
                    X: 28.0,
                    Y: y,
                    Width: width - 36.0,
                    Height: 26.0,
                },
                if is_exit && self.selected == item_id {
                    0xffff8078
                } else {
                    0xffe4e8f0
                },
                false,
            );
            if is_autostart && self.startup_enabled {
                surface.line(13.5, y + 13.5, 16.5, y + 16.5, 0xff72d8ff, 1.6);
                surface.line(16.5, y + 16.5, 22.0, y + 9.5, 0xff72d8ff, 1.6);
            }
        }

        let mut rect = RECT::default();
        unsafe {
            win(GetWindowRect(self.menu, &mut rect));
        }
        surface.present(self.menu, rect.left, rect.top);
    }

    fn menu_segment(&self, x: f32, y: f32) -> i32 {
        let Some(surface) = self.popup.as_ref() else {
            return -1;
        };
        let width = surface.width as f32 / self.scale;
        let seg_x = 10.0;
        let seg_w = width - 20.0;
        if (66.0..96.0).contains(&y) && (seg_x..seg_x + seg_w).contains(&x) {
            let idx = (((x - seg_x) / seg_w) * 3.0).floor() as i32;
            idx.clamp(0, 2)
        } else {
            -1
        }
    }

    fn menu_bedtime_segment(&self, x: f32, y: f32) -> i32 {
        let Some(surface) = self.popup.as_ref() else {
            return -1;
        };
        let width = surface.width as f32 / self.scale;
        let seg_x = 10.0;
        let seg_w = width - 20.0;
        let step_w = 36.0;
        if (130.0..160.0).contains(&y) && (seg_x..seg_x + seg_w).contains(&x) {
            if x < seg_x + 2.0 + step_w {
                0
            } else if x > seg_x + seg_w - 2.0 - step_w {
                2
            } else {
                1
            }
        } else {
            -1
        }
    }

    fn menu_item(&self, y: f32) -> i32 {
        let count = self.menu_action_count();
        let bottom = 172.0 + count as f32 * 27.0;
        if (172.0..bottom).contains(&y) {
            (((y - 172.0) / 27.0) as i32 + 2).clamp(2, 1 + count)
        } else {
            -1
        }
    }

    fn set_reminder_mode(&mut self, mode: ReminderMode) -> Result<(), String> {
        self.reminder_mode = mode;
        mode.save()?;
        self.refresh_audio_state(true);
        self.render_work_frame(0.0);
        if self.popup.is_some() {
            self.draw_menu();
        }
        Ok(())
    }

    fn apply_bedtime_config(&mut self, config: BedtimeConfig) -> Result<(), String> {
        self.bedtime_config = config;
        config.save()?;
        let tick_now = now();
        self.update_bedtime(tick_now, false);
        self.update_veil(0.0);
        self.render_work_frame(0.0);
        self.update_timer_cadence();
        if self.popup.is_some() {
            self.resize_open_menu_if_needed();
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

    fn toggle_skip_tonight(&mut self) -> Result<(), String> {
        let mut cfg = self.bedtime_config;
        if self.bedtime.skipped_tonight {
            cfg.skipped_night = None;
        } else {
            cfg.skipped_night = Some(self.bedtime.night_id);
        }
        self.apply_bedtime_config(cfg)
    }

    fn activate_menu(&mut self, item: i32) -> Result<bool, String> {
        let has_skip = self.menu_has_skip_row();
        self.hide_menu();
        let offset = if has_skip { 1 } else { 0 };
        if has_skip && item == 2 {
            self.toggle_skip_tonight()?;
            return Ok(true);
        }
        match item - offset {
            2 => self.reset(),
            3 => self.reset_position()?,
            4 => crate::autostart::set_enabled(!self.startup_enabled)?,
            5 => return Ok(false),
            _ => unreachable!("unknown menu action"),
        }
        Ok(true)
    }

    pub(super) fn menu_event(&mut self, message: &MSG, x: f32, y: f32) -> Result<bool, String> {
        let window = message.hwnd;
        match message.message {
            CLOSE => self.hide_menu(),
            WM_LBUTTONUP if self.popup.is_some() => {
                let seg = self.menu_segment(x, y);
                if seg >= 0 {
                    let mode = ReminderMode::from_u32(seg as u32).unwrap_or_default();
                    self.set_reminder_mode(mode)?;
                    return Ok(true);
                }
                let bed_seg = self.menu_bedtime_segment(x, y);
                if bed_seg >= 0 {
                    match bed_seg {
                        0 => self.step_bedtime(-STEP_MINUTES)?,
                        1 => self.toggle_bedtime_enabled()?,
                        2 => self.step_bedtime(STEP_MINUTES)?,
                        _ => (),
                    }
                    return Ok(true);
                }
                let item = self.menu_item(y);
                if item >= 2 {
                    return self.activate_menu(item);
                }
            }
            BLUR if unsafe { GetForegroundWindow() } != self.menu => self.hide_menu(),
            WM_MOUSEMOVE if self.popup.is_some() => {
                let seg = self.menu_segment(x, y);
                let bed_seg = self.menu_bedtime_segment(x, y);
                let item = self.menu_item(y);
                if self.hover_segment != seg
                    || self.hover_bedtime_seg != bed_seg
                    || self.selected != item
                {
                    self.hover_segment = seg;
                    self.hover_bedtime_seg = bed_seg;
                    self.selected = item;
                    self.draw_menu();
                }
                unsafe {
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if seg >= 0 || bed_seg >= 0 || item >= 2 {
                            IDC_HAND
                        } else {
                            IDC_ARROW
                        },
                    ));
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    });
                }
            }
            WM_MOUSELEAVE if self.popup.is_some() => {
                if self.hover_segment != -1 || self.hover_bedtime_seg != -1 || self.selected != -1 {
                    self.hover_segment = -1;
                    self.hover_bedtime_seg = -1;
                    self.selected = -1;
                    self.draw_menu();
                }
            }
            WM_KEYDOWN if self.popup.is_some() => {
                let max_sel = self.menu_max_selected();
                match message.wParam as u16 {
                    VK_ESCAPE => self.hide_menu(),
                    VK_DOWN => {
                        self.selected = if self.selected >= max_sel {
                            0
                        } else {
                            self.selected + 1
                        };
                        self.draw_menu();
                    }
                    VK_UP => {
                        self.selected = if self.selected <= 0 {
                            max_sel
                        } else {
                            self.selected - 1
                        };
                        self.draw_menu();
                    }
                    VK_RIGHT if self.selected == 0 => {
                        self.set_reminder_mode(self.reminder_mode.next())?;
                    }
                    VK_LEFT if self.selected == 0 => {
                        self.set_reminder_mode(self.reminder_mode.prev())?;
                    }
                    VK_RIGHT if self.selected == 1 => {
                        self.step_bedtime(STEP_MINUTES)?;
                    }
                    VK_LEFT if self.selected == 1 => {
                        self.step_bedtime(-STEP_MINUTES)?;
                    }
                    VK_RETURN | VK_SPACE => {
                        if self.selected == 0 {
                            self.set_reminder_mode(self.reminder_mode.next())?;
                        } else if self.selected == 1 {
                            self.toggle_bedtime_enabled()?;
                        } else if self.selected >= 2 {
                            return self.activate_menu(self.selected);
                        }
                    }
                    _ => (),
                }
            }
            _ => (),
        }
        Ok(true)
    }
}
