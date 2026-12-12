use super::{App, CANCEL_DRAG, crossed_work_milestones, gdi::Surface, now};
use crate::{
    anim::{Palette, ease_out_cubic},
    presence::{ReturnPromptSnapshot, ReturnResolution},
};
use std::ptr::null_mut;
use windows_sys::Win32::{
    Graphics::GdiPlus::{PointF, RectF, StringAlignmentNear},
    System::SystemServices::MK_LBUTTON,
    UI::{
        Controls::WM_MOUSELEAVE,
        Input::KeyboardAndMouse::{
            GetCapture, ReleaseCapture, SetCapture, TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent,
        },
        WindowsAndMessaging::*,
    },
};

const WIDTH: f32 = 268.0;
const HEIGHT: f32 = 128.0;
const PAD: f32 = 12.0;
const CARD_RADIUS: f32 = 14.0;
const INSET: f32 = 18.0;
const CONTENT_WIDTH: f32 = WIDTH - INSET * 2.0;
const BUTTON_Y: f32 = 76.0;
const BUTTON_H: f32 = 36.0;
const BUTTON_GAP: f32 = 10.0;
const BUTTON_W: f32 = (CONTENT_WIDTH - BUTTON_GAP) / 2.0;
const FONT: &str = "Microsoft YaHei UI";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PromptButton {
    Left,
    Stayed,
}

const BUTTONS: [PromptButton; 2] = [PromptButton::Left, PromptButton::Stayed];

impl PromptButton {
    fn bounds(self) -> RectF {
        RectF {
            X: PAD
                + match self {
                    Self::Left => INSET,
                    Self::Stayed => INSET + BUTTON_W + BUTTON_GAP,
                },
            Y: PAD + BUTTON_Y,
            Width: BUTTON_W,
            Height: BUTTON_H,
        }
    }

    fn style(self, hovered: bool, pressed: bool) -> (&'static str, u32, u32, u32) {
        match (self, hovered, pressed) {
            (Self::Left, true, true) => ("刚才离开了", 0x34ffffff, 0x52ffffff, 0xffffffff),
            (Self::Left, true, false) => ("刚才离开了", 0x28ffffff, 0x44ffffff, 0xffffffff),
            (Self::Left, false, _) => ("刚才离开了", 0x1cffffff, 0x30ffffff, 0xfff0f4fa),
            (Self::Stayed, true, true) => ("没离开", 0x6000b8ff, 0xa492ecff, 0xffffffff),
            (Self::Stayed, true, false) => ("没离开", 0x4e00b8ff, 0x8c7ee4ff, 0xffffffff),
            (Self::Stayed, false, _) => ("没离开", 0x3c00b4ff, 0x685ce0ff, 0xffffffff),
        }
    }
}

pub(super) fn format_idle_headline(idle_secs: u64) -> String {
    let mins = (idle_secs / 60).max(1);
    if mins < 60 {
        format!("刚刚 {mins} 分钟未操作")
    } else if mins % 60 == 0 {
        format!("刚刚 {} 小时未操作", mins / 60)
    } else {
        format!("刚刚 {} 小时 {} 分钟未操作", mins / 60, mins % 60)
    }
}

fn button_at(x: f32, y: f32) -> Option<PromptButton> {
    BUTTONS.into_iter().find(|button| {
        let rect = button.bounds();
        (rect.X..rect.X + rect.Width).contains(&x) && (rect.Y..rect.Y + rect.Height).contains(&y)
    })
}

fn new_surface(scale: f32) -> Surface {
    Surface::new(
        ((WIDTH + PAD * 2.0) * scale).round() as i32,
        ((HEIGHT + PAD * 2.0) * scale).round() as i32,
        scale,
    )
}

fn paint_card(
    surface: &Surface,
    snapshot: ReturnPromptSnapshot,
    hovered: Option<PromptButton>,
    pressed: Option<PromptButton>,
) {
    surface.clear(0);

    // Soft three-layer ambient shadow matching the frosted dark glass depth
    surface.fill_rounded_rect(
        PAD - 3.5,
        PAD + 6.0,
        WIDTH + 7.0,
        HEIGHT + 4.0,
        CARD_RADIUS + 4.0,
        0x0c000000,
    );
    surface.fill_rounded_rect(
        PAD - 2.0,
        PAD + 4.0,
        WIDTH + 4.0,
        HEIGHT + 2.5,
        CARD_RADIUS + 2.5,
        0x18000000,
    );
    surface.fill_rounded_rect(
        PAD - 0.5,
        PAD + 2.0,
        WIDTH + 1.0,
        HEIGHT + 1.0,
        CARD_RADIUS + 1.0,
        0x26000000,
    );

    // Frosted dark glass card body + subtle top sheen + soft sky wash + flush bottom countdown bar
    let card = surface.rounded_path(PAD, PAD, WIDTH, HEIGHT, CARD_RADIUS);
    surface.clip_path(&card);
    surface.fill_linear_gradient_rect(
        PAD,
        PAD,
        WIDTH,
        HEIGHT,
        PointF { X: PAD, Y: PAD },
        PointF {
            X: PAD,
            Y: PAD + HEIGHT,
        },
        &[0xfa1d212b, 0xf9151820],
        &[0.0, 1.0],
    );
    surface.fill_linear_gradient_rect(
        PAD,
        PAD,
        WIDTH,
        24.0,
        PointF { X: PAD, Y: PAD },
        PointF {
            X: PAD,
            Y: PAD + 24.0,
        },
        &[0x10ffffff, 0x00ffffff],
        &[0.0, 1.0],
    );
    surface.radial_glow(
        PAD + WIDTH - 44.0,
        PAD + 20.0,
        88.0,
        52.0,
        Palette::AWAY.glow,
        0.09,
    );

    // Flush-clipped 30s auto-settle hairline along the bottom edge of the card
    let bar_h = 2.5;
    let bar_y = PAD + HEIGHT - bar_h;
    surface.rect(PAD, bar_y, WIDTH, bar_h, 0x14ffffff);
    let remaining_width = WIDTH * snapshot.progress.clamp(0.0, 1.0);
    if remaining_width > 0.5 {
        surface.rect(PAD, bar_y, remaining_width, bar_h, 0x968cc0f0);
    }
    surface.reset_clip();

    // Specular rim + subtle top edge highlight
    surface.stroke_rounded_rect(
        PAD + 0.5,
        PAD + 0.5,
        WIDTH - 1.0,
        HEIGHT - 1.0,
        CARD_RADIUS,
        0x36ffffff,
        1.0,
    );
    surface.line(
        PAD + 14.0,
        PAD + 1.0,
        PAD + WIDTH - 14.0,
        PAD + 1.0,
        0x22ffffff,
        1.0,
    );

    // Title & prior focus context
    surface.text_aligned(
        &format_idle_headline(snapshot.idle_secs),
        FONT,
        14.5,
        true,
        RectF {
            X: PAD + INSET,
            Y: PAD + 16.0,
            Width: CONTENT_WIDTH,
            Height: 24.0,
        },
        0xffffffff,
        StringAlignmentNear,
    );
    surface.text_aligned(
        &format!(
            "此前已专注 {:02}:{:02}",
            snapshot.prior_work_secs / 60,
            snapshot.prior_work_secs % 60
        ),
        FONT,
        12.5,
        false,
        RectF {
            X: PAD + INSET,
            Y: PAD + 43.0,
            Width: CONTENT_WIDTH,
            Height: 20.0,
        },
        0xffbcc6d6,
        StringAlignmentNear,
    );

    // Action buttons
    for button in BUTTONS {
        let bounds = button.bounds();
        let (label, fill, border, color) =
            button.style(hovered == Some(button), pressed == Some(button));
        let RectF {
            X: x,
            Y: y,
            Width: w,
            Height: h,
        } = bounds;
        surface.fill_rounded_rect(x, y, w, h, 8.0, fill);
        surface.stroke_rounded_rect(x + 0.5, y + 0.5, w - 1.0, h - 1.0, 8.0, border, 1.0);
        surface.text(
            label,
            FONT,
            13.0,
            button == PromptButton::Stayed,
            bounds,
            color,
            true,
        );
    }
}

impl App {
    pub(super) fn show_prompt(&mut self, tick_now: u64) {
        self.set_hud_visible(false);
        self.prompt_surface = Some(new_surface(self.scale));
        self.prompt_shown = true;
        self.prompt_alpha = 0.08;
        self.draw_prompt(tick_now);
        unsafe { ShowWindow(self.prompt, SW_SHOWNOACTIVATE) };
    }

    pub(super) fn hide_prompt(&mut self) {
        if self.prompt_shown {
            self.prompt_shown = false;
            self.prompt_alpha = 0.0;
            self.prompt_hovered = None;
            self.prompt_pressed = None;
            self.prompt_surface = None;
            self.release_prompt_capture();
            unsafe { ShowWindow(self.prompt, SW_HIDE) };
        }
    }

    pub(super) fn layout_prompt(&mut self, tick_now: u64) {
        if self.prompt_shown {
            self.prompt_surface = Some(new_surface(self.scale));
            self.draw_prompt(tick_now);
        }
    }

    pub(super) fn draw_prompt(&self, tick_now: u64) {
        if let (Some(surface), Some(snapshot)) = (
            self.prompt_surface.as_ref(),
            self.presence.pending_return(tick_now),
        ) {
            paint_card(surface, snapshot, self.prompt_hovered, self.prompt_pressed);
            let t = ease_out_cubic(self.prompt_alpha);
            let slide = ((1.0 - t) * 6.0 * self.scale).round() as i32;
            let point = self.card_position(surface, PAD, slide);
            let alpha = (t * 255.0).round().clamp(1.0, 255.0) as u8;
            surface.present_alpha(self.prompt, point.x, point.y, alpha);
        }
    }

    pub(super) fn settle_return_for_bedtime(&mut self, tick_now: u64) {
        if self.resolve_prompt_left(tick_now) {
            self.hide_prompt();
            self.previous_work = self.worked();
        }
    }

    fn resolve_prompt_left(&mut self, tick_now: u64) -> bool {
        match self.presence.resolve_return_left(tick_now) {
            ReturnResolution::ConfirmedLeft { reset_cycle } => {
                if reset_cycle {
                    self.session.cycle = 0;
                }
                true
            }
            _ => false,
        }
    }

    fn activate_prompt_button(&mut self, button: PromptButton, tick_now: u64) {
        let Some(snapshot) = self.presence.pending_return(tick_now) else {
            return;
        };
        if snapshot.remaining_timeout_secs == 0 {
            self.update_presence(tick_now);
        } else {
            match button {
                PromptButton::Left => {
                    self.resolve_prompt_left(tick_now);
                    self.hide_prompt();
                    if !self.bedtime.phase.is_past() {
                        self.anim.trigger_return_shimmer();
                    }
                }
                PromptButton::Stayed => {
                    self.presence.resolve_return_stayed(tick_now);
                    self.hide_prompt();
                    let worked = self.worked();
                    if self.work_milestones_allowed()
                        && let Some((index, cue)) = crossed_work_milestones(
                            self.config.focus,
                            snapshot.prior_work_secs,
                            worked,
                        )
                        .next_back()
                    {
                        self.trigger_work_milestone(index, cue);
                    }
                }
            }
        }
        self.previous_work = self.worked();
        self.render_work_frame(0.0);
        self.update_timer_cadence();
    }

    fn release_prompt_capture(&self) {
        unsafe {
            if GetCapture() == self.prompt {
                ReleaseCapture();
            }
        }
    }

    pub(super) fn prompt_event(&mut self, message: &MSG) {
        if !self.prompt_shown {
            return;
        }
        let pointer = || {
            let x = (message.lParam as u16 as i16) as f32 / self.scale;
            let y = ((message.lParam >> 16) as u16 as i16) as f32 / self.scale;
            button_at(x, y)
        };
        let tick_now = now();
        match message.message {
            WM_MOUSEMOVE => {
                let hovered = pointer();
                // A background window can miss a release outside its visible area.
                let released_outside = message.wParam & MK_LBUTTON as usize == 0
                    && self.prompt_pressed.take().is_some();
                if released_outside {
                    self.release_prompt_capture();
                }
                unsafe {
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if hovered.is_some() {
                            IDC_HAND
                        } else {
                            IDC_ARROW
                        },
                    ));
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: self.prompt,
                        dwHoverTime: 0,
                    });
                }
                if self.prompt_hovered != hovered || released_outside {
                    self.prompt_hovered = hovered;
                    self.draw_prompt(tick_now);
                }
            }
            WM_MOUSELEAVE => {
                if self.prompt_hovered.take().is_some() {
                    self.draw_prompt(tick_now);
                }
            }
            WM_LBUTTONDOWN => {
                if let Some(button) = pointer() {
                    self.prompt_hovered = Some(button);
                    self.prompt_pressed = Some(button);
                    unsafe { SetCapture(self.prompt) };
                    self.draw_prompt(tick_now);
                }
            }
            WM_LBUTTONUP => {
                let hovered = pointer();
                let pressed = self.prompt_pressed.take();
                self.prompt_hovered = hovered;
                self.release_prompt_capture();
                if let Some(button) = pressed.filter(|&button| hovered == Some(button)) {
                    self.activate_prompt_button(button, tick_now);
                } else {
                    self.draw_prompt(tick_now);
                }
            }
            CANCEL_DRAG => {
                let canceled = message.wParam == WM_CANCELMODE as usize;
                if (canceled || unsafe { GetCapture() } != self.prompt)
                    && self.prompt_pressed.take().is_some()
                {
                    if canceled {
                        self.release_prompt_capture();
                    }
                    self.draw_prompt(tick_now);
                }
            }
            _ => (),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{gdi::GdiPlus, tests::pixel_contrast};

    #[test]
    fn idle_headline_uses_minutes_then_hours_and_minutes() {
        assert_eq!(format_idle_headline(0), "刚刚 1 分钟未操作");
        assert_eq!(format_idle_headline(181), "刚刚 3 分钟未操作");
        assert_eq!(format_idle_headline(3599), "刚刚 59 分钟未操作");
        assert_eq!(format_idle_headline(3600), "刚刚 1 小时未操作");
        assert_eq!(format_idle_headline(7260), "刚刚 2 小时 1 分钟未操作");
    }

    #[test]
    fn hit_testing_excludes_padding_gap_and_countdown() {
        let left = PromptButton::Left.bounds();
        let stayed = PromptButton::Stayed.bounds();
        assert_eq!(button_at(left.X, left.Y), Some(PromptButton::Left));
        assert_eq!(
            button_at(left.X + left.Width - 0.1, left.Y + left.Height - 0.1),
            Some(PromptButton::Left)
        );
        assert_eq!(button_at(left.X + left.Width, left.Y + 10.0), None);
        assert_eq!(button_at(stayed.X - 0.1, left.Y + 10.0), None);
        assert_eq!(button_at(stayed.X, stayed.Y), Some(PromptButton::Stayed));
        assert_eq!(
            button_at(
                stayed.X + stayed.Width - 0.1,
                stayed.Y + stayed.Height - 0.1
            ),
            Some(PromptButton::Stayed)
        );
        assert_eq!(button_at(stayed.X + stayed.Width, stayed.Y + 10.0), None);
        assert_eq!(button_at(left.X + 1.0, left.Y - 0.1), None);
        assert_eq!(button_at(left.X + 1.0, left.Y + left.Height), None);
        assert_eq!(button_at(left.X + 1.0, PAD + HEIGHT - 1.0), None);
    }

    #[test]
    fn prompt_legibility() {
        use crate::native::gdi::TextAudit;

        let _gdiplus = GdiPlus::start().unwrap();
        for scale in [1.0, 1.25] {
            let surface = new_surface(scale);
            for (idle_secs, headline) in [
                (181, "刚刚 3 分钟未操作"),
                (7260, "刚刚 2 小时 1 分钟未操作"),
            ] {
                let snapshot = ReturnPromptSnapshot {
                    idle_secs,
                    prior_work_secs: 1425,
                    returned_at_ticks: 0,
                    elapsed_since_return_secs: 0,
                    remaining_timeout_secs: 30,
                    progress: 1.0,
                };
                surface.enable_text_audit();
                paint_card(&surface, snapshot, None, None);
                let calls = surface.take_text_audit();
                let scene = format!("Prompt {headline} @{scale}");
                assert_eq!(calls.len(), 4, "{scene}");
                assert_eq!(calls[0].text, headline);
                assert!(
                    calls.iter().all(|c| c.fully_onscreen),
                    "{scene}: clipped text"
                );
                let failures = TextAudit::violations(&scene, &calls, &[], &[]);
                assert!(failures.is_empty(), "{}", failures.join("\n"));
            }
        }
    }

    #[test]
    fn card_renders_all_button_states_and_countdown_extents() {
        let _gdiplus = GdiPlus::start().unwrap();
        for scale in [1.0, 1.5] {
            let surface = new_surface(scale);
            let mut snapshot = ReturnPromptSnapshot {
                idle_secs: 7260,
                prior_work_secs: 1425,
                returned_at_ticks: 0,
                elapsed_since_return_secs: 0,
                remaining_timeout_secs: 30,
                progress: 1.0,
            };
            for button in BUTTONS {
                let rect = button.bounds();
                let sample = || pixel_contrast(&surface, rect.X + 9.0, rect.Y + BUTTON_H * 0.5);
                paint_card(&surface, snapshot, None, None);
                let idle = sample();
                paint_card(&surface, snapshot, Some(button), None);
                let hover = sample();
                paint_card(&surface, snapshot, Some(button), Some(button));
                let pressed = sample();
                assert!(
                    idle > hover && hover > pressed,
                    "{button:?} @{scale}: {idle}, {hover}, {pressed}"
                );
            }
            let mut bar = |progress| {
                snapshot.progress = progress;
                paint_card(&surface, snapshot, None, None);
                [0.25, 0.75].map(|x| pixel_contrast(&surface, PAD + WIDTH * x, PAD + HEIGHT - 2.0))
            };
            let full = bar(1.0);
            let half = bar(0.5);
            let low = bar(0.0001);
            assert!(full[0] < low[0] && full[1] < low[1], "countdown @{scale}");
            assert_eq!(half, [full[0], low[1]]);
            assert_eq!(bar(0.0), low);
        }
    }
}
