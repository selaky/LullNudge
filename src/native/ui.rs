use super::gdi::Surface;
use crate::anim::Rgb;
use windows_sys::Win32::Graphics::GdiPlus::{PointF, RectF, StringAlignmentCenter};

pub(super) const FONT_UI: &str = "Microsoft YaHei UI";
pub(super) const FONT_NUM: &str = "Segoe UI";

pub(super) const TEXT_PRIMARY: u32 = 0xfff4f7fc;
pub(super) const TEXT_SECONDARY: u32 = 0xffcfd8e6;
pub(super) const TEXT_MUTED: u32 = 0xffb4c0d2;
pub(super) const TEXT_DISABLED: u32 = 0xff8a95a8;
pub(super) const DIVIDER: u32 = 0x1affffff;

pub(super) const TOGGLE_W: f32 = 38.0;
pub(super) const TOGGLE_H: f32 = 21.0;
pub(super) const STEPPER_BTN_W: f32 = 30.0;

#[derive(Clone, Copy)]
pub(super) enum ButtonStyle {
    Secondary,
    Accent(Rgb),
    Danger,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TabIcon {
    Focus,
    Cues,
    Bedtime,
    Presence,
    General,
}

pub(super) fn rect_contains(rect: RectF, x: f32, y: f32) -> bool {
    (rect.X..rect.X + rect.Width).contains(&x) && (rect.Y..rect.Y + rect.Height).contains(&y)
}

pub(super) fn draw_glass_shell(
    surface: &Surface,
    pad: f32,
    width: f32,
    height: f32,
    radius: f32,
    accent_glow: Option<Rgb>,
) {
    if pad > 0.5 {
        surface.fill_rounded_rect(
            pad - 4.0,
            pad + 7.0,
            width + 8.0,
            height + 5.0,
            radius + 5.0,
            0x0e000000,
        );
        surface.fill_rounded_rect(
            pad - 2.0,
            pad + 4.5,
            width + 4.0,
            height + 3.0,
            radius + 3.0,
            0x1c000000,
        );
        surface.fill_rounded_rect(
            pad - 0.5,
            pad + 2.0,
            width + 1.0,
            height + 1.5,
            radius + 1.5,
            0x2a000000,
        );
    }

    let shell = surface.rounded_path(pad, pad, width, height, radius);
    surface.clip_path(&shell);
    surface.fill_linear_gradient_rect(
        pad,
        pad,
        width,
        height,
        PointF { X: pad, Y: pad },
        PointF {
            X: pad,
            Y: pad + height,
        },
        &[0xfc1b1f29, 0xfb13161e],
        &[0.0, 1.0],
    );
    surface.fill_linear_gradient_rect(
        pad,
        pad,
        width,
        28.0,
        PointF { X: pad, Y: pad },
        PointF {
            X: pad,
            Y: pad + 28.0,
        },
        &[0x12ffffff, 0x00ffffff],
        &[0.0, 1.0],
    );
    if let Some(glow) = accent_glow {
        surface.radial_glow(pad + width - 72.0, pad + 34.0, 170.0, 96.0, glow, 0.09);
    }
    surface.reset_clip();

    surface.stroke_rounded_rect(
        pad + 0.5,
        pad + 0.5,
        width - 1.0,
        height - 1.0,
        radius,
        0x34ffffff,
        1.0,
    );
    surface.line(
        pad + 16.0,
        pad + 1.0,
        pad + width - 16.0,
        pad + 1.0,
        0x22ffffff,
        1.0,
    );
}

pub(super) fn draw_group_card(surface: &Surface, rect: RectF) {
    surface.fill_rounded_rect(rect.X, rect.Y, rect.Width, rect.Height, 10.0, 0xb8222734);
    surface.stroke_rounded_rect(
        rect.X + 0.5,
        rect.Y + 0.5,
        rect.Width - 1.0,
        rect.Height - 1.0,
        10.0,
        0x24ffffff,
        1.0,
    );
}

pub(super) fn draw_toggle(
    surface: &Surface,
    x: f32,
    y: f32,
    anim_t: f32,
    hovered: bool,
    disabled: bool,
    accent: Rgb,
) {
    let t = anim_t.clamp(0.0, 1.0);
    let radius = TOGGLE_H * 0.5;
    let knob = TOGGLE_H - 6.0;
    let off_rgb = if hovered && !disabled {
        Rgb::new(56, 62, 76)
    } else {
        Rgb::new(40, 45, 56)
    };
    let on_rgb = if hovered && !disabled {
        accent.lerp(Rgb::new(255, 255, 255), 0.14)
    } else {
        accent
    };
    let track_rgb = off_rgb.lerp(on_rgb, t);
    let track_alpha = if disabled { 0.45 } else { 0.94 };
    let border_color = if disabled {
        0x14ffffff
    } else if t > 0.5 {
        accent.lerp(Rgb::new(255, 255, 255), 0.35).argb(0.42)
    } else if hovered {
        0x34ffffff
    } else {
        0x22ffffff
    };

    surface.fill_rounded_rect(
        x,
        y,
        TOGGLE_W,
        TOGGLE_H,
        radius,
        track_rgb.argb(track_alpha),
    );
    surface.stroke_rounded_rect(
        x + 0.5,
        y + 0.5,
        TOGGLE_W - 1.0,
        TOGGLE_H - 1.0,
        radius,
        border_color,
        1.0,
    );

    let knob_x = x + 3.0 + (TOGGLE_W - knob - 6.0) * t;
    let knob_y = y + 3.0;
    if !disabled {
        surface.ellipse(knob_x, knob_y + 0.8, knob, knob, 0x32000000);
    }
    let knob_color = if disabled {
        0xff7d8594
    } else if t > 0.35 || hovered {
        0xffffffff
    } else {
        0xffcfd7e3
    };
    surface.ellipse(knob_x, knob_y, knob, knob, knob_color);
}

pub(super) fn segmented_rects<const N: usize>(rect: RectF) -> [RectF; N] {
    let each = (rect.Width - 4.0) / N as f32;
    std::array::from_fn(|i| RectF {
        X: rect.X + 2.0 + each * i as f32,
        Y: rect.Y + 2.0,
        Width: each,
        Height: rect.Height - 4.0,
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_segmented<const N: usize>(
    surface: &Surface,
    rect: RectF,
    labels: [&str; N],
    active_idx: usize,
    anim_idx: f32,
    hovered_idx: Option<usize>,
    disabled: bool,
    accent: Rgb,
) {
    surface.fill_rounded_rect(
        rect.X,
        rect.Y,
        rect.Width,
        rect.Height,
        8.0,
        if disabled { 0xe00f1117 } else { 0xff0e1016 },
    );
    surface.stroke_rounded_rect(
        rect.X + 0.5,
        rect.Y + 0.5,
        rect.Width - 1.0,
        rect.Height - 1.0,
        8.0,
        if disabled { 0x18ffffff } else { 0x24ffffff },
        1.0,
    );

    let cells = segmented_rects::<N>(rect);
    let each_w = (rect.Width - 4.0) / N as f32;
    let pill_x = rect.X + 2.0 + each_w * anim_idx.clamp(0.0, (N - 1) as f32);
    let pill_fill = if disabled {
        0x2affffff
    } else {
        Rgb::new(44, 52, 68).lerp(accent, 0.18).argb(0.98)
    };
    let pill_border = if disabled {
        0x20ffffff
    } else {
        accent.lerp(Rgb::new(255, 255, 255), 0.45).argb(0.48)
    };
    surface.fill_rounded_rect(pill_x, rect.Y + 2.0, each_w, rect.Height - 4.0, 6.0, pill_fill);
    surface.stroke_rounded_rect(
        pill_x + 0.5,
        rect.Y + 2.5,
        each_w - 1.0,
        rect.Height - 5.0,
        6.0,
        pill_border,
        1.0,
    );

    for (i, (label, cell)) in labels.into_iter().zip(cells).enumerate() {
        let active = i == active_idx;
        let hovered = !disabled && hovered_idx == Some(i) && !active;
        if hovered {
            surface.fill_rounded_rect(cell.X, cell.Y, cell.Width, cell.Height, 6.0, 0x1effffff);
        }
        let color = if disabled {
            TEXT_DISABLED
        } else if active {
            0xffffffff
        } else if hovered {
            0xfff2f6fc
        } else {
            TEXT_SECONDARY
        };
        surface.text(label, FONT_UI, 13.0, active, cell, color, true);
    }
}

pub(super) fn stepper_rects(rect: RectF) -> (RectF, RectF, RectF) {
    let left = RectF {
        X: rect.X + 2.0,
        Y: rect.Y + 2.0,
        Width: STEPPER_BTN_W,
        Height: rect.Height - 4.0,
    };
    let right = RectF {
        X: rect.X + rect.Width - 2.0 - STEPPER_BTN_W,
        Y: rect.Y + 2.0,
        Width: STEPPER_BTN_W,
        Height: rect.Height - 4.0,
    };
    let center = RectF {
        X: left.X + left.Width + 2.0,
        Y: rect.Y + 2.0,
        Width: (right.X - 2.0) - (left.X + left.Width + 2.0),
        Height: rect.Height - 4.0,
    };
    (left, center, right)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_stepper(
    surface: &Surface,
    rect: RectF,
    value_text: &str,
    minus_hovered: bool,
    plus_hovered: bool,
    minus_pressed: bool,
    plus_pressed: bool,
    minus_disabled: bool,
    plus_disabled: bool,
    disabled: bool,
    accent: Rgb,
    numeric_font: bool,
) {
    surface.fill_rounded_rect(
        rect.X,
        rect.Y,
        rect.Width,
        rect.Height,
        8.0,
        if disabled { 0xe00f1117 } else { 0xff0e1016 },
    );
    surface.stroke_rounded_rect(
        rect.X + 0.5,
        rect.Y + 0.5,
        rect.Width - 1.0,
        rect.Height - 1.0,
        8.0,
        if disabled { 0x1affffff } else { 0x24ffffff },
        1.0,
    );

    let (left, center, right) = stepper_rects(rect);
    if !disabled {
        surface.fill_rounded_rect(
            center.X,
            center.Y,
            center.Width,
            center.Height,
            6.0,
            accent.argb(0.14),
        );
    }
    surface.text(
        value_text,
        if numeric_font { FONT_NUM } else { FONT_UI },
        13.5,
        !disabled,
        center,
        if disabled { TEXT_DISABLED } else { 0xffffffff },
        true,
    );

    for (btn_rect, hovered, pressed, btn_disabled, is_plus) in [
        (left, minus_hovered, minus_pressed, disabled || minus_disabled, false),
        (right, plus_hovered, plus_pressed, disabled || plus_disabled, true),
    ] {
        if !btn_disabled && (hovered || pressed) {
            surface.fill_rounded_rect(
                btn_rect.X,
                btn_rect.Y,
                btn_rect.Width,
                btn_rect.Height,
                6.0,
                if pressed { 0x30ffffff } else { 0x20ffffff },
            );
        }
        let glyph_color = if btn_disabled {
            0xff727b8b
        } else if hovered || pressed {
            0xffffffff
        } else {
            TEXT_SECONDARY
        };
        let cx = btn_rect.X + btn_rect.Width * 0.5;
        let cy = btn_rect.Y + btn_rect.Height * 0.5;
        surface.line(cx - 4.0, cy, cx + 4.0, cy, glyph_color, 1.5);
        if is_plus {
            surface.line(cx, cy - 4.0, cx, cy + 4.0, glyph_color, 1.5);
        }
    }
}

pub(super) fn slider_track(rect: RectF) -> (f32, f32) {
    const PAD: f32 = 7.0;
    (rect.X + PAD, (rect.Width - PAD * 2.0).max(1.0))
}

pub(super) fn draw_slider(
    surface: &Surface,
    rect: RectF,
    ratio: f32,
    hovered: bool,
    dragging: bool,
    disabled: bool,
    accent: Rgb,
) {
    let r = ratio.clamp(0.0, 1.0);
    let track_h = 4.0;
    let (track_x, track_w) = slider_track(rect);
    let cy = rect.Y + rect.Height * 0.5;
    let track_y = cy - track_h * 0.5;

    surface.fill_rounded_rect(
        track_x,
        track_y,
        track_w,
        track_h,
        track_h * 0.5,
        if disabled { 0x16ffffff } else { 0x26ffffff },
    );
    let fill_w = track_w * r;
    if fill_w > 1.0 {
        surface.fill_rounded_rect(
            track_x,
            track_y,
            fill_w,
            track_h,
            track_h * 0.5,
            if disabled {
                0x44808a9a
            } else {
                accent.argb(0.92)
            },
        );
    }

    let thumb_cx = track_x + fill_w;
    let thumb_r = if dragging {
        7.5
    } else if hovered && !disabled {
        7.0
    } else {
        6.2
    };
    if !disabled && (hovered || dragging) {
        surface.radial_glow(thumb_cx, cy, 13.0, 13.0, accent, if dragging { 0.36 } else { 0.22 });
    }
    if !disabled {
        surface.ellipse(
            thumb_cx - thumb_r,
            cy - thumb_r + 0.8,
            thumb_r * 2.0,
            thumb_r * 2.0,
            0x36000000,
        );
    }
    surface.ellipse(
        thumb_cx - thumb_r,
        cy - thumb_r,
        thumb_r * 2.0,
        thumb_r * 2.0,
        if disabled { 0xff788090 } else { 0xffffffff },
    );
    if !disabled {
        surface.stroke_ellipse(
            thumb_cx,
            cy,
            thumb_r,
            thumb_r,
            accent.argb(if dragging { 0.72 } else { 0.32 }),
            1.0,
        );
    }
}

pub(super) fn draw_button(
    surface: &Surface,
    rect: RectF,
    label: &str,
    style: ButtonStyle,
    hovered: bool,
    pressed: bool,
    disabled: bool,
) {
    let (fill, border, fg) = if disabled {
        (0x12ffffff, 0x1cffffff, TEXT_DISABLED)
    } else {
        match style {
            ButtonStyle::Secondary => match (hovered, pressed) {
                (true, true) => (0x34ffffff, 0x52ffffff, 0xffffffff),
                (true, false) => (0x28ffffff, 0x44ffffff, 0xffffffff),
                (false, _) => (0x1cffffff, 0x32ffffff, TEXT_PRIMARY),
            },
            ButtonStyle::Accent(rgb) => match (hovered, pressed) {
                (true, true) => (rgb.argb(0.42), rgb.argb(0.84), 0xffffffff),
                (true, false) => (rgb.argb(0.32), rgb.argb(0.68), 0xffffffff),
                (false, _) => (rgb.argb(0.24), rgb.argb(0.54), 0xffffffff),
            },
            ButtonStyle::Danger => match (hovered, pressed) {
                (true, true) => (0x54ff5c54, 0xacff8a82, 0xffffffff),
                (true, false) => (0x40ff5c54, 0x8cff7b73, 0xffffecea),
                (false, _) => (0x2cff5c54, 0x64ff746c, 0xffffc0ba),
            },
        }
    };

    if (fill >> 24) != 0 {
        surface.fill_rounded_rect(rect.X, rect.Y, rect.Width, rect.Height, 7.5, fill);
    }
    if (border >> 24) != 0 {
        surface.stroke_rounded_rect(
            rect.X + 0.5,
            rect.Y + 0.5,
            rect.Width - 1.0,
            rect.Height - 1.0,
            7.5,
            border,
            1.0,
        );
    }
    surface.text(
        label,
        FONT_UI,
        13.0,
        matches!(style, ButtonStyle::Accent(_) | ButtonStyle::Danger) && !disabled,
        rect,
        fg,
        true,
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_chip(
    surface: &Surface,
    rect: RectF,
    label: &str,
    active: bool,
    hovered: bool,
    disabled: bool,
    accent: Rgb,
    numeric: bool,
) {
    let (fill, border, fg) = if disabled {
        (0x10ffffff, 0x1affffff, TEXT_DISABLED)
    } else if active {
        (
            accent.argb(0.28),
            accent.lerp(Rgb::new(255, 255, 255), 0.35).argb(0.62),
            0xffffffff,
        )
    } else if hovered {
        (0x22ffffff, 0x3affffff, 0xffffffff)
    } else {
        (0x15ffffff, 0x26ffffff, TEXT_SECONDARY)
    };
    surface.fill_rounded_rect(rect.X, rect.Y, rect.Width, rect.Height, 7.0, fill);
    surface.stroke_rounded_rect(
        rect.X + 0.5,
        rect.Y + 0.5,
        rect.Width - 1.0,
        rect.Height - 1.0,
        7.0,
        border,
        1.0,
    );
    surface.text_aligned(
        label,
        if numeric { FONT_NUM } else { FONT_UI },
        12.5,
        active && !disabled,
        rect,
        fg,
        StringAlignmentCenter,
    );
}

pub(super) fn draw_close_icon(surface: &Surface, cx: f32, cy: f32, radius: f32, color: u32) {
    surface.line(cx - radius, cy - radius, cx + radius, cy + radius, color, 1.55);
    surface.line(cx + radius, cy - radius, cx - radius, cy + radius, color, 1.55);
}

pub(super) fn draw_tab_icon(surface: &Surface, cx: f32, cy: f32, icon: TabIcon, color: u32) {
    match icon {
        TabIcon::Focus => {
            surface.stroke_ellipse(cx, cy, 6.2, 6.2, color, 1.45);
            surface.line(cx, cy - 3.6, cx, cy, color, 1.45);
            surface.line(cx, cy, cx + 2.8, cy + 1.6, color, 1.45);
        }
        TabIcon::Cues => {
            surface.draw_arc(cx - 5.5, cy - 5.5, 11.0, 11.0, -45.0, 90.0, color, 1.45);
            surface.draw_arc(cx - 2.6, cy - 2.6, 5.2, 5.2, -45.0, 90.0, color, 1.45);
            surface.line(cx - 5.2, cy - 2.2, cx - 2.2, cy - 2.2, color, 1.45);
            surface.line(cx - 5.2, cy + 2.2, cx - 2.2, cy + 2.2, color, 1.45);
            surface.line(cx - 5.2, cy - 2.2, cx - 5.2, cy + 2.2, color, 1.45);
            surface.line(cx - 2.2, cy - 2.2, cx + 0.5, cy - 4.4, color, 1.45);
            surface.line(cx - 2.2, cy + 2.2, cx + 0.5, cy + 4.4, color, 1.45);
            surface.line(cx + 0.5, cy - 4.4, cx + 0.5, cy + 4.4, color, 1.45);
        }
        TabIcon::Bedtime => {
            surface.draw_arc(cx - 5.8, cy - 5.8, 11.6, 11.6, 38.0, 232.0, color, 1.5);
            surface.draw_arc(cx - 2.4, cy - 5.6, 8.8, 8.8, 102.0, 154.0, color, 1.45);
        }
        TabIcon::Presence => {
            surface.stroke_ellipse(cx, cy - 2.4, 2.7, 2.7, color, 1.45);
            surface.draw_arc(cx - 5.6, cy + 0.6, 11.2, 8.6, 195.0, 150.0, color, 1.45);
        }
        TabIcon::General => {
            surface.line(cx - 6.0, cy - 3.0, cx + 6.0, cy - 3.0, color, 1.4);
            surface.line(cx - 6.0, cy + 3.0, cx + 6.0, cy + 3.0, color, 1.4);
            surface.ellipse(cx - 3.6, cy - 5.2, 4.4, 4.4, color);
            surface.ellipse(cx + 0.2, cy + 0.8, 4.4, 4.4, color);
        }
    }
}
