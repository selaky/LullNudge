use super::{
    App, CANCEL_DRAG, Drag,
    gdi::Surface,
    geometry::{Dock, Edge, monitor_at},
    now, win,
};
use crate::{
    anim::{VisualFrame, WorkPhase},
    bedtime::{BedtimePhase, format_overdue_duration},
};
use std::result::Result::Ok;
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{POINT, RECT},
    Graphics::GdiPlus::*,
    UI::{
        Controls::WM_MOUSELEAVE,
        HiDpi::{GetDpiForWindow, GetSystemMetricsForDpi},
        Input::KeyboardAndMouse::*,
        WindowsAndMessaging::*,
    },
};

const AURA_DEPTH: f32 = 196.0;
const HUD_W: f32 = 192.0;
const HUD_H: f32 = 96.0;
const HUD_PAD: f32 = 10.0;

impl Drag {
    fn position_at(&mut self, point: POINT, dpi: u32) -> Option<POINT> {
        let dx = point.x - self.start.x;
        let dy = point.y - self.start.y;
        unsafe {
            self.moved |= dx.abs() >= GetSystemMetricsForDpi(SM_CXDRAG, dpi)
                || dy.abs() >= GetSystemMetricsForDpi(SM_CYDRAG, dpi);
        }
        self.moved.then_some(POINT {
            x: self.origin.x + dx,
            y: self.origin.y + dy,
        })
    }
}

impl App {
    pub(super) fn layout_widget(&mut self, rect: RECT) {
        let scale = self.scale;
        let work = self.work_area;
        let width = rect.right - rect.left;
        let height = rect.bottom - rect.top;
        unsafe {
            self.capsule = Surface::new(width, height, self.scale);
            // Fit the whole liquid column when the dock is shorter than 160 logical pixels.
            if self.dock.edge.horizontal() {
                let along = (width as f32 / 160.0).min(scale);
                self.capsule
                    .set_transform([0.0, scale, -along, 0.0, 160.0 * along, 0.0]);
            } else if height < (160.0 * scale).round() as i32 {
                self.capsule
                    .set_transform([scale, 0.0, 0.0, height as f32 / 160.0, 0.0, 0.0]);
            }

            // Ambient click-through aura strip covering the entire docked edge of this monitor
            let depth_px = (AURA_DEPTH * scale).round() as i32;
            let work_w = work.right - work.left;
            let work_h = work.bottom - work.top;
            self.aura_rect = match self.dock.edge {
                Edge::Left => RECT {
                    left: work.left,
                    top: work.top,
                    right: work.left + depth_px.min(work_w),
                    bottom: work.bottom,
                },
                Edge::Right => RECT {
                    left: work.right - depth_px.min(work_w),
                    top: work.top,
                    right: work.right,
                    bottom: work.bottom,
                },
                Edge::Top => RECT {
                    left: work.left,
                    top: work.top,
                    right: work.right,
                    bottom: work.top + depth_px.min(work_h),
                },
                Edge::Bottom => RECT {
                    left: work.left,
                    top: work.bottom - depth_px.min(work_h),
                    right: work.right,
                    bottom: work.bottom,
                },
            };
            self.aura_surface = Surface::new(
                self.aura_rect.right - self.aura_rect.left,
                self.aura_rect.bottom - self.aura_rect.top,
                self.scale,
            );
            win(SetWindowPos(
                self.aura,
                HWND_TOPMOST,
                self.aura_rect.left,
                self.aura_rect.top,
                self.aura_surface.width,
                self.aura_surface.height,
                SWP_NOACTIVATE,
            ));

            self.hud_surface = Surface::new(
                ((HUD_W + HUD_PAD * 2.0) * scale).round() as i32,
                ((HUD_H + HUD_PAD * 2.0) * scale).round() as i32,
                self.scale,
            );

            win(SetWindowPos(
                self.monitor,
                HWND_TOPMOST,
                self.position.x,
                self.position.y,
                width,
                height,
                SWP_NOACTIVATE,
            ));
            win(SetWindowPos(
                self.aura,
                self.monitor,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            ));
        }
    }

    fn patrol_bounds(&self) -> (f32, f32) {
        let margin = 12.0 * self.scale;
        if self.dock.edge.horizontal() {
            let min_px = (self.work_area.left as f32 + margin) - self.home_position.x as f32;
            let max_px = (self.work_area.right as f32 - margin - self.capsule.width as f32)
                - self.home_position.x as f32;
            (
                (min_px / self.scale).min(0.0),
                (max_px / self.scale).max(0.0),
            )
        } else {
            let min_px = (self.work_area.top as f32 + margin) - self.home_position.y as f32;
            let max_px = (self.work_area.bottom as f32 - margin - self.capsule.height as f32)
                - self.home_position.y as f32;
            (
                (min_px / self.scale).min(0.0),
                (max_px / self.scale).max(0.0),
            )
        }
    }

    fn cursor_near_capsule(&self) -> bool {
        let mut pt = POINT::default();
        unsafe {
            if GetCursorPos(&mut pt) == 0 {
                return false;
            }
        }
        let pad = (44.0 * self.scale).round() as i32;
        pt.x >= self.position.x - pad
            && pt.x <= self.position.x + self.capsule.width + pad
            && pt.y >= self.position.y - pad
            && pt.y <= self.position.y + self.capsule.height + pad
    }

    pub(super) fn set_aura_visible(&mut self, show: bool) {
        if self.aura_shown != show {
            self.aura_shown = show;
            unsafe {
                ShowWindow(self.aura, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
                if show {
                    // Keep ambient light layer strictly behind the crisp capsule while staying topmost
                    SetWindowPos(
                        self.monitor,
                        HWND_TOPMOST,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    SetWindowPos(
                        self.aura,
                        self.monitor,
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    );
                    if self.veil_shown {
                        SetWindowPos(
                            self.veil,
                            self.aura,
                            0,
                            0,
                            0,
                            0,
                            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                        );
                    }
                }
            }
        }
    }

    pub(super) fn set_hud_visible(&mut self, show: bool) {
        if self.hud_shown != show {
            self.hud_shown = show;
            unsafe {
                ShowWindow(self.hud, if show { SW_SHOWNOACTIVATE } else { SW_HIDE });
            }
        }
    }

    pub(super) fn render_work_frame(&mut self, dt: f32) {
        let tick_now = now();
        let worked = self.worked();
        let level = self.visual_cue_level();
        let dragging = self.drag.is_some();
        let cursor_near = if dragging {
            false
        } else {
            self.hovered || self.cursor_near_capsule()
        };
        let (pmin, pmax) = self.patrol_bounds();
        let hovered = self.hovered && self.popup.is_none() && !self.overlay_active();
        let bedtime_vis = self.bedtime_visual(tick_now);
        let frame = self.anim.step_with_bedtime(
            dt,
            worked,
            level,
            hovered,
            cursor_near,
            dragging,
            pmin,
            pmax,
            bedtime_vis,
        );

        if !dragging {
            let (ix, iy) = self.dock.edge.inward_vec();
            let (ax, ay) = self.dock.edge.along_vec();
            self.position = POINT {
                x: self.home_position.x
                    + ((ix * frame.capsule_inward + ax * frame.capsule_along) * self.scale).round()
                        as i32,
                y: self.home_position.y
                    + ((iy * frame.capsule_inward + ay * frame.capsule_along) * self.scale).round()
                        as i32,
            };
        }

        self.draw_capsule(&frame);

        if !self.overlay_active() && frame.aura_visible {
            self.set_aura_visible(true);
            self.draw_aura(&frame);
        } else {
            self.set_aura_visible(false);
        }

        if !self.prompt_shown
            && !self.overlay_active()
            && self.popup.is_none()
            && frame.hover_t > 0.01
        {
            self.set_hud_visible(true);
            self.draw_hud(&frame);
        } else {
            self.set_hud_visible(false);
        }
    }

    fn draw_capsule(&self, frame: &VisualFrame) {
        let surface = &self.capsule;
        surface.clear(0);
        let p = frame.palette;
        let glow_boost = frame.glow_level.clamp(0.0, 1.2);

        {
            let path = surface.rounded_path(0.5, 0.5, 13.0, 159.0, 6.5);

            // Frosted dark glass body with subtle vertical depth
            surface.clip_path(&path);
            surface.fill_linear_gradient_rect(
                0.0,
                0.0,
                14.0,
                160.0,
                PointF { X: 0.0, Y: 0.0 },
                PointF { X: 14.0, Y: 160.0 },
                &[0x7611131a, 0x5c1a1e28],
                &[0.0, 1.0],
            );

            // Liquid fill column
            // Give the shimmer a film to sweep across even just after a rest reset.
            let min_fill = if frame.shimmer.is_some() { 0.004 } else { 0.0 };
            let height = 160.0 * frame.fill_ratio.max(min_fill);
            if height > 0.5 {
                let top_y = 160.0 - height;
                let liq_alpha =
                    (0.90 + 0.08 * glow_boost.min(1.0) + 0.04 * frame.hover_boost).min(0.99);
                surface.fill_linear_gradient_rect(
                    0.0,
                    top_y,
                    14.0,
                    height,
                    PointF { X: 0.0, Y: top_y },
                    PointF { X: 0.0, Y: 160.0 },
                    &[
                        p.top.argb(liq_alpha),
                        p.mid.argb(liq_alpha),
                        p.bottom.argb(liq_alpha),
                    ],
                    &[0.0, 0.45, 1.0],
                );

                // Tactile glass specular highlight along one side of the liquid tube
                surface.fill_linear_gradient_rect(
                    1.6,
                    top_y,
                    3.2,
                    height,
                    PointF { X: 1.6, Y: top_y },
                    PointF { X: 4.8, Y: top_y },
                    &[0x48ffffff, 0x16ffffff, 0x00ffffff],
                    &[0.0, 0.5, 1.0],
                );

                // Luminous meniscus rim at the liquid surface
                if frame.fill_ratio < 0.995 {
                    surface.fill_linear_gradient_rect(
                        0.0,
                        top_y,
                        14.0,
                        4.0,
                        PointF { X: 0.0, Y: top_y },
                        PointF {
                            X: 0.0,
                            Y: top_y + 4.0,
                        },
                        &[p.meniscus.argb(0.72), p.meniscus.argb(0.0)],
                        &[0.0, 1.0],
                    );
                }

                // Shimmer sweep travelling up through the liquid
                if let Some(pos) = frame.shimmer {
                    let sy = 160.0 - pos * 160.0;
                    surface.fill_linear_gradient_rect(
                        0.0,
                        sy - 26.0,
                        14.0,
                        52.0,
                        PointF {
                            X: 0.0,
                            Y: sy - 26.0,
                        },
                        PointF {
                            X: 0.0,
                            Y: sy + 26.0,
                        },
                        &[0x00ffffff, 0xc4ffffff, 0x00ffffff],
                        &[0.0, 0.5, 1.0],
                    );
                }
            }

            // Subtle breathing inner sheen when in Golden/Overdue
            if glow_boost > 0.05 {
                let sheen_a = (0.14 * glow_boost).min(0.24);
                surface.fill_linear_gradient_rect(
                    0.0,
                    0.0,
                    14.0,
                    160.0,
                    PointF { X: 0.0, Y: 0.0 },
                    PointF { X: 14.0, Y: 0.0 },
                    &[p.meniscus.argb(sheen_a), p.meniscus.argb(0.0)],
                    &[0.0, 1.0],
                );
            }

            // Shrinking inner energy rail during the final 60s of Golden (mirrors outer fuse)
            if frame.golden_fuse_alpha > 0.01 {
                let fa = frame.golden_fuse_alpha.clamp(0.0, 1.0);
                let rail_h = 148.0 * frame.golden_fuse_ratio;
                if rail_h > 3.0 {
                    let rail_top = 154.0 - rail_h;
                    surface.fill_linear_gradient_rect(
                        10.6,
                        rail_top,
                        1.8,
                        rail_h,
                        PointF {
                            X: 10.6,
                            Y: rail_top,
                        },
                        PointF { X: 10.6, Y: 154.0 },
                        &[
                            p.meniscus.argb(0.92 * fa),
                            p.top.argb(0.62 * fa),
                            p.top.argb(0.16 * fa),
                        ],
                        &[0.0, 0.25, 1.0],
                    );
                    surface.ellipse(10.1, rail_top - 1.4, 2.8, 2.8, p.meniscus.argb(0.96 * fa));
                }
            }

            surface.reset_clip();

            // Hairline luminous glass rim
            let rim_color = if glow_boost > 0.05 || frame.hover_boost > 0.05 {
                p.top
                    .argb((0.26 + 0.36 * glow_boost.min(1.0) + 0.24 * frame.hover_boost).min(0.88))
            } else {
                0x3cffffff
            };
            surface.stroke_path(&path, rim_color, 1.0);
        }

        // Luminous pearl cycle dots (hidden during Bedtime LastCall / PastBedtime so sleep mode stays distinct)
        if !matches!(
            self.bedtime.phase,
            BedtimePhase::LastCall { .. } | BedtimePhase::PastBedtime { .. }
        ) {
            for dot in 0..u64::from(self.config.focus.long_rest_interval) {
                let cy = 148.0 - dot as f32 * 12.0;
                if self.session.cycle >= dot {
                    surface.ellipse(3.6, cy - 3.4, 6.8, 6.8, 0x38ffffff);
                    surface.ellipse(5.0, cy - 2.0, 4.0, 4.0, 0xf8ffffff);
                } else {
                    surface.ellipse(5.0, cy - 2.0, 4.0, 4.0, 0x5c000000);
                    surface.stroke_ellipse(7.0, cy, 2.0, 2.0, 0x32ffffff, 0.7);
                }
            }
        }

        surface.present(self.monitor, self.position.x, self.position.y);
    }

    fn edge_to_aura(&self, inward: f32, along: f32) -> (f32, f32) {
        let strip_w = self.aura_surface.width as f32 / self.scale;
        let strip_h = self.aura_surface.height as f32 / self.scale;
        let home_along = if self.dock.edge.horizontal() {
            (self.home_position.x - self.aura_rect.left + self.capsule.width / 2) as f32
                / self.scale
        } else {
            (self.home_position.y - self.aura_rect.top + self.capsule.height / 2) as f32
                / self.scale
        };
        match self.dock.edge {
            Edge::Left => (inward, home_along + along),
            Edge::Right => (strip_w - inward, home_along + along),
            Edge::Top => (home_along + along, inward),
            Edge::Bottom => (home_along + along, strip_h - inward),
        }
    }

    fn draw_aura(&self, frame: &VisualFrame) {
        let surface = &self.aura_surface;
        surface.clear(0);
        let strip_w = surface.width as f32 / self.scale;
        let strip_h = surface.height as f32 / self.scale;
        let horiz = self.dock.edge.horizontal();

        // 1. Ambient / Cue-Burst Full-Edge Light Ribbon
        if frame.edge_ribbon > 0.01 {
            let depth = 24.0 + 32.0 * frame.insistence.max(frame.edge_ribbon * 0.85);
            let a = (frame.edge_ribbon * 0.44).min(0.50);
            let rgb = frame.edge_ribbon_color;
            match self.dock.edge {
                Edge::Left => surface.fill_linear_gradient_rect(
                    0.0,
                    0.0,
                    depth,
                    strip_h,
                    PointF { X: 0.0, Y: 0.0 },
                    PointF { X: depth, Y: 0.0 },
                    &[rgb.argb(a), rgb.argb(a * 0.35), rgb.argb(0.0)],
                    &[0.0, 0.38, 1.0],
                ),
                Edge::Right => surface.fill_linear_gradient_rect(
                    strip_w - depth,
                    0.0,
                    depth,
                    strip_h,
                    PointF { X: strip_w, Y: 0.0 },
                    PointF {
                        X: strip_w - depth,
                        Y: 0.0,
                    },
                    &[rgb.argb(a), rgb.argb(a * 0.35), rgb.argb(0.0)],
                    &[0.0, 0.38, 1.0],
                ),
                Edge::Top => surface.fill_linear_gradient_rect(
                    0.0,
                    0.0,
                    strip_w,
                    depth,
                    PointF { X: 0.0, Y: 0.0 },
                    PointF { X: 0.0, Y: depth },
                    &[rgb.argb(a), rgb.argb(a * 0.35), rgb.argb(0.0)],
                    &[0.0, 0.38, 1.0],
                ),
                Edge::Bottom => surface.fill_linear_gradient_rect(
                    0.0,
                    strip_h - depth,
                    strip_w,
                    depth,
                    PointF { X: 0.0, Y: strip_h },
                    PointF {
                        X: 0.0,
                        Y: strip_h - depth,
                    },
                    &[rgb.argb(a), rgb.argb(a * 0.35), rgb.argb(0.0)],
                    &[0.0, 0.38, 1.0],
                ),
            }
        }

        // 1b. Shrinking Golden Fuse Edge Ribbon (final 60s of double-points window)
        if frame.golden_fuse_alpha > 0.01 {
            let fa = frame.golden_fuse_alpha.clamp(0.0, 1.15);
            let strip_len = if horiz { strip_w } else { strip_h };
            let (cap_ex, cap_ey) = self.edge_to_aura(0.0, frame.capsule_along);
            let center_al = if horiz { cap_ex } else { cap_ey };
            let max_half = (strip_len * 0.44).min(420.0).max(96.0);
            let min_half = 76.0;
            let half = min_half + (max_half - min_half) * frame.golden_fuse_ratio;
            let start_al = (center_al - half).max(4.0);
            let end_al = (center_al + half).min(strip_len - 4.0);
            let span = end_al - start_al;
            if span > 8.0 {
                let pulse = (0.74 + 0.26 * frame.glow_level.clamp(0.0, 1.3)).min(1.16);
                let bloom_in = (24.0 + 14.0 * frame.finale_urgency) * pulse;
                let bloom_al = half * 1.06;
                let (brx, bry) = if horiz {
                    (bloom_al, bloom_in)
                } else {
                    (bloom_in, bloom_al)
                };
                let (bcx, bcy) = self.edge_to_aura(2.0, frame.capsule_along);
                surface.radial_glow(
                    bcx,
                    bcy,
                    brx,
                    bry,
                    frame.palette.glow,
                    (0.28 * fa * pulse).min(0.42),
                );

                let thick = 2.8 + 0.8 * frame.finale_urgency;
                let edge_a = (0.76 * fa * pulse).min(0.92);
                let core_a = (0.94 * fa * pulse).min(0.98);
                let colors = [
                    frame.palette.glow.argb(0.0),
                    frame.palette.top.argb(edge_a),
                    frame.palette.meniscus.argb(core_a),
                    frame.palette.top.argb(edge_a),
                    frame.palette.glow.argb(0.0),
                ];
                let positions = [0.0f32, 0.06, 0.5, 0.94, 1.0];
                match self.dock.edge {
                    Edge::Left => surface.fill_linear_gradient_rect(
                        0.0,
                        start_al,
                        thick,
                        span,
                        PointF {
                            X: 0.0,
                            Y: start_al,
                        },
                        PointF { X: 0.0, Y: end_al },
                        &colors,
                        &positions,
                    ),
                    Edge::Right => surface.fill_linear_gradient_rect(
                        strip_w - thick,
                        start_al,
                        thick,
                        span,
                        PointF {
                            X: strip_w - thick,
                            Y: start_al,
                        },
                        PointF {
                            X: strip_w - thick,
                            Y: end_al,
                        },
                        &colors,
                        &positions,
                    ),
                    Edge::Top => surface.fill_linear_gradient_rect(
                        start_al,
                        0.0,
                        span,
                        thick,
                        PointF {
                            X: start_al,
                            Y: 0.0,
                        },
                        PointF { X: end_al, Y: 0.0 },
                        &colors,
                        &positions,
                    ),
                    Edge::Bottom => surface.fill_linear_gradient_rect(
                        start_al,
                        strip_h - thick,
                        span,
                        thick,
                        PointF {
                            X: start_al,
                            Y: strip_h - thick,
                        },
                        PointF {
                            X: end_al,
                            Y: strip_h - thick,
                        },
                        &colors,
                        &positions,
                    ),
                }

                // Luminous burning-tip beads sliding inward along the docked edge
                let tip_alpha = (0.86 * fa * pulse).min(0.96);
                let tip_glow_r = 12.0 + 4.0 * frame.finale_urgency;
                for tip_al in [start_al, end_al] {
                    let (tx, ty) = match self.dock.edge {
                        Edge::Left => (2.5, tip_al),
                        Edge::Right => (strip_w - 2.5, tip_al),
                        Edge::Top => (tip_al, 2.5),
                        Edge::Bottom => (tip_al, strip_h - 2.5),
                    };
                    surface.radial_glow(
                        tx,
                        ty,
                        tip_glow_r,
                        tip_glow_r,
                        frame.palette.glow,
                        tip_alpha * 0.62,
                    );
                    surface.ellipse(
                        tx - 2.2,
                        ty - 2.2,
                        4.4,
                        4.4,
                        frame.palette.meniscus.argb(tip_alpha),
                    );
                }
            }
        }

        // 2. Ambient Edge Ripples (silky expanding radial glow + luminous wavefront)
        for ripple in self.anim.ripples() {
            let alpha = ripple.alpha();
            if alpha <= 0.005 {
                continue;
            }
            let (cx, cy) = self.edge_to_aura(4.0, ripple.origin_along_offset);
            let r_in = ripple.radius_inward();
            let r_al = ripple.radius_along();
            let (rx, ry) = if horiz { (r_al, r_in) } else { (r_in, r_al) };
            surface.radial_glow(cx, cy, rx, ry, ripple.color, alpha * 0.48);
            // Soft outer wavefront ring
            let ring_alpha = (alpha * 0.55).min(0.65);
            surface.stroke_ellipse(
                cx,
                cy,
                rx * 0.92,
                ry * 0.92,
                ripple.color.argb(ring_alpha),
                2.2,
            );
            surface.stroke_ellipse(
                cx,
                cy,
                rx * 0.80,
                ry * 0.80,
                ripple.color.argb(ring_alpha * 0.35),
                1.2,
            );
        }

        // 3. Breathing Capsule Halo (tracks the capsule's live peek/patrol position)
        if frame.glow_level > 0.02 {
            let g = frame.glow_level;
            let (cx, cy) = self.edge_to_aura(frame.capsule_inward + 7.0, frame.capsule_along);
            let (outer_in, outer_al) = (44.0 + 26.0 * g, 118.0 + 34.0 * g);
            let (inner_in, inner_al) = (20.0 + 10.0 * g, 92.0 + 14.0 * g);
            let (orx, ory) = if horiz {
                (outer_al, outer_in)
            } else {
                (outer_in, outer_al)
            };
            let (irx, iry) = if horiz {
                (inner_al, inner_in)
            } else {
                (inner_in, inner_al)
            };
            surface.radial_glow(cx, cy, orx, ory, frame.palette.glow, (0.34 * g).min(0.56));
            surface.radial_glow(cx, cy, irx, iry, frame.palette.top, (0.44 * g).min(0.68));
        }

        // 4. Drifting Luminous Embers (Golden final 30s & Overdue2/Overdue3)
        for ember in self.anim.embers() {
            let a = ember.alpha();
            if a <= 0.01 {
                continue;
            }
            let (ex, ey) = self.edge_to_aura(ember.inward, ember.along);
            surface.radial_glow(
                ex,
                ey,
                ember.radius * 3.4,
                ember.radius * 3.4,
                ember.color,
                a * 0.72,
            );
            let core_r = (ember.radius * 0.72).max(1.2);
            surface.ellipse(
                ex - core_r,
                ey - core_r,
                core_r * 2.0,
                core_r * 2.0,
                ember.core_color.argb((a * 0.95).min(0.95)),
            );
        }

        surface.present(self.aura, self.aura_rect.left, self.aura_rect.top);
    }

    fn draw_hud(&self, frame: &VisualFrame) {
        let surface = &self.hud_surface;
        surface.clear(0);

        let x = HUD_PAD;
        let y = HUD_PAD;
        let w = HUD_W;
        let h = HUD_H;

        // Soft ambient drop shadow
        surface.fill_rounded_rect(x - 1.0, y + 3.0, w + 2.0, h + 2.0, 15.0, 0x38000000);
        surface.fill_rounded_rect(x - 3.0, y + 5.0, w + 6.0, h + 4.0, 17.0, 0x1e000000);

        // Frosted dark glass card (high opacity prevents bright background bleed-through)
        surface.fill_rounded_rect(x, y, w, h, 13.0, 0xf9151820);

        // Subtle inner top sheen
        {
            let clip = surface.rounded_path(x, y, w, h, 13.0);
            surface.clip_path(&clip);
            surface.fill_linear_gradient_rect(
                x,
                y,
                w,
                24.0,
                PointF { X: x, Y: y },
                PointF { X: x, Y: y + 24.0 },
                &[0x12ffffff, 0x00ffffff],
                &[0.0, 1.0],
            );
            // Gentle accent wash kept soft so status text contrast stays crisp
            surface.radial_glow(x + 18.0, y + 24.0, 56.0, 38.0, frame.palette.glow, 0.08);
            surface.reset_clip();
        }

        // Hair-thin luminous tinted border
        surface.stroke_rounded_rect(
            x + 0.5,
            y + 0.5,
            w - 1.0,
            h - 1.0,
            13.0,
            frame.palette.top.argb(0.42),
            1.0,
        );

        // Row 1: Crisp timer (elapsed focus time, bedtime countdown, or late-night clock)
        let headline = match self.bedtime.phase {
            BedtimePhase::PastBedtime { .. } => self.bedtime.clock.format_hm(),
            BedtimePhase::LastCall { remaining_secs } => {
                format!("{:02}:{:02}", remaining_secs / 60, remaining_secs % 60)
            }
            _ => format!("{:02}:{:02}", frame.worked / 60, frame.worked % 60),
        };
        surface.text_aligned(
            &headline,
            "Segoe UI",
            24.0,
            true,
            RectF {
                X: x + 16.0,
                Y: y + 10.0,
                Width: 108.0,
                Height: 30.0,
            },
            0xffffffff,
            StringAlignmentNear,
        );

        // Show a top-right badge only when enhanced visual cues are active.
        if self.visual_cue_level().is_enhanced() {
            let badge = RectF {
                X: x + w - 56.0,
                Y: y + 14.0,
                Width: 42.0,
                Height: 22.0,
            };
            surface.fill_rounded_rect(
                badge.X,
                badge.Y,
                badge.Width,
                badge.Height,
                7.0,
                frame.palette.glow.argb(0.20),
            );
            surface.stroke_rounded_rect(
                badge.X + 0.5,
                badge.Y + 0.5,
                badge.Width - 1.0,
                badge.Height - 1.0,
                7.0,
                frame.palette.accent_text.argb(0.45),
                1.0,
            );
            surface.text(
                "增强",
                "Microsoft YaHei UI",
                12.0,
                false,
                badge,
                frame.palette.accent_text.argb(1.0),
                true,
            );
        }

        // Row 2: Colored dot + phase status
        let status = match self.bedtime.phase {
            BedtimePhase::PastBedtime { overdue_secs } => {
                if overdue_secs < 60 {
                    "就寝时间".to_owned()
                } else {
                    format!("晚睡 {}", format_overdue_duration(overdue_secs))
                }
            }
            BedtimePhase::LastCall { .. } => "即将就寝".to_owned(),
            _ if self.presence.is_away() => "暂离暂停".to_owned(),
            BedtimePhase::WindDown { remaining_secs } if frame.phase == WorkPhase::Work => {
                let mins = remaining_secs.div_ceil(60);
                format!("距就寝 {mins} 分")
            }
            _ => match frame.phase {
                WorkPhase::Work => "专注中".to_owned(),
                WorkPhase::Golden => {
                    let rem = self.config.focus.limit_secs().saturating_sub(frame.worked);
                    if rem <= 60 {
                        format!("即将结束 · {:02}:{:02}", rem / 60, rem % 60)
                    } else {
                        format!("双倍 · 剩 {:02}:{:02}", rem / 60, rem % 60)
                    }
                }
                WorkPhase::Overdue1 | WorkPhase::Overdue2 | WorkPhase::Overdue3 => {
                    let over = frame.worked.saturating_sub(self.config.focus.limit_secs());
                    format!("已超时 +{:02}:{:02}", over / 60, over % 60)
                }
            },
        };
        surface.radial_glow(x + 19.5, y + 52.0, 6.5, 6.5, frame.palette.glow, 0.45);
        surface.ellipse(x + 16.0, y + 48.5, 7.0, 7.0, frame.palette.mid.argb(1.0));
        surface.text_aligned(
            &status,
            "Microsoft YaHei UI",
            13.5,
            true,
            RectF {
                X: x + 29.0,
                Y: y + 42.0,
                Width: w - 42.0,
                Height: 20.0,
            },
            frame.palette.accent_text.argb(1.0),
            StringAlignmentNear,
        );

        // Row 3: Cycle dots + next rest (or bedtime/snooze summary) + score
        match self.bedtime.phase {
            BedtimePhase::PastBedtime { .. } => {
                let tick_now = now();
                let label = if self.curtain.in_shutdown_grace(tick_now) {
                    "正在关机".to_owned()
                } else {
                    let rem = self.snooze_remaining_secs(tick_now);
                    format!("剩 {:02}:{:02}", rem / 60, rem % 60)
                };
                surface.text_aligned(
                    &label,
                    "Microsoft YaHei UI",
                    12.5,
                    false,
                    RectF {
                        X: x + 16.0,
                        Y: y + 67.0,
                        Width: 96.0,
                        Height: 20.0,
                    },
                    0xffc6cfdc,
                    StringAlignmentNear,
                );
            }
            BedtimePhase::LastCall { .. } => {
                surface.text_aligned(
                    &format!("就寝 {}", self.config.bedtime.format_time()),
                    "Microsoft YaHei UI",
                    12.5,
                    false,
                    RectF {
                        X: x + 16.0,
                        Y: y + 67.0,
                        Width: 96.0,
                        Height: 20.0,
                    },
                    0xffc6cfdc,
                    StringAlignmentNear,
                );
            }
            _ => {
                let interval = u64::from(self.config.focus.long_rest_interval);
                let spacing = if interval > 3 { 8.0 } else { 10.0 };
                for dot in 0..interval {
                    let dx = x + 16.0 + (dot % 4) as f32 * spacing;
                    let dy = if interval > 4 {
                        y + 70.0 + (dot / 4) as f32 * 8.0
                    } else {
                        y + 74.0
                    };
                    let lit = self.session.cycle >= dot;
                    surface.ellipse(dx, dy, 6.0, 6.0, if lit { 0xf2ffffff } else { 0x44ffffff });
                }
                let mid_label =
                    if self.bedtime.phase.is_winddown() && frame.phase != WorkPhase::Work {
                        format!("{} 睡", self.config.bedtime.format_time())
                    } else if self.session.cycle + 1 >= interval {
                        "大休息".to_owned()
                    } else {
                        "小休息".to_owned()
                    };
                surface.text_aligned(
                    &mid_label,
                    "Microsoft YaHei UI",
                    12.5,
                    false,
                    RectF {
                        X: x + 50.0,
                        Y: y + 67.0,
                        Width: 68.0,
                        Height: 20.0,
                    },
                    0xffc6cfdc,
                    StringAlignmentNear,
                );
            }
        }
        surface.text_aligned(
            &format!("{} 分", self.session.score),
            "Microsoft YaHei UI",
            12.5,
            false,
            RectF {
                X: x + w - 76.0,
                Y: y + 67.0,
                Width: 60.0,
                Height: 20.0,
            },
            0xffeef2f8,
            StringAlignmentFar,
        );

        // Compute smooth slide-in screen coordinates beside the capsule
        let slide = ((1.0 - frame.hover_t) * 6.0 * self.scale).round() as i32;
        let point = self.card_position(surface, HUD_PAD, slide);
        let alpha = (frame.hover_t * 255.0).round().clamp(0.0, 255.0) as u8;
        surface.present_alpha(self.hud, point.x, point.y, alpha);
    }

    pub(super) fn card_position(&self, surface: &Surface, pad: f32, slide: i32) -> POINT {
        let gap = (8.0 * self.scale).round() as i32;
        let pad_px = (pad * self.scale).round() as i32;
        let cap_cx = self.position.x + self.capsule.width / 2;
        let cap_cy = self.position.y + self.capsule.height / 2;

        let (x, y) = match self.dock.edge {
            Edge::Right => (
                self.position.x - gap - surface.width + pad_px + slide,
                cap_cy - surface.height / 2,
            ),
            Edge::Left => (
                self.position.x + self.capsule.width + gap - pad_px - slide,
                cap_cy - surface.height / 2,
            ),
            Edge::Top => (
                cap_cx - surface.width / 2,
                self.position.y + self.capsule.height + gap - pad_px - slide,
            ),
            Edge::Bottom => (
                cap_cx - surface.width / 2,
                self.position.y - gap - surface.height + pad_px + slide,
            ),
        };
        POINT {
            x: x.min(self.work_area.right - surface.width + pad_px)
                .max(self.work_area.left - pad_px),
            y: y.min(self.work_area.bottom - surface.height + pad_px)
                .max(self.work_area.top - pad_px),
        }
    }

    fn snap(&mut self) -> Result<(), String> {
        let center = POINT {
            x: self.position.x + self.capsule.width / 2,
            y: self.position.y + self.capsule.height / 2,
        };
        let (info, scale) = monitor_at(center);
        self.apply_dock(Dock::snap(info.rcWork, scale, center))
    }

    pub(super) fn reset_position(&mut self) -> Result<(), String> {
        self.apply_dock(Dock::default())
    }

    fn apply_dock(&mut self, dock: Dock) -> Result<(), String> {
        let mut next = self.config;
        next.dock = dock.to_config();
        if next.dock == self.config.dock {
            self.anim.clear_patrol();
            self.layout();
            return Ok(());
        }
        self.apply_config(next).inspect_err(|_| self.layout())
    }

    pub(super) fn cancel_drag(&mut self) {
        self.right_down = false;
        let moved = self.drag.take().is_some_and(|drag| drag.moved);
        unsafe {
            if GetCapture() == self.monitor {
                ReleaseCapture();
            }
        }
        if moved || self.pending_layout {
            self.layout();
        }
    }

    pub(super) fn widget_event(&mut self, message: &MSG) -> Result<(), String> {
        let window = message.hwnd;
        match message.message {
            WM_LBUTTONDOWN if !self.overlay_active() => {
                self.right_down = false;
                self.hide_menu();
                self.hovered = false;
                self.anim.clear_hover();
                self.set_hud_visible(false);
                self.drag = Some(Drag {
                    start: message.pt,
                    origin: self.position,
                    moved: false,
                });
                unsafe {
                    SetForegroundWindow(self.monitor);
                    SetCapture(self.monitor);
                }
            }
            WM_MOUSEMOVE if self.drag.is_some() => {
                let drag = self.drag.as_mut().unwrap();
                if let Some(position) =
                    drag.position_at(message.pt, unsafe { GetDpiForWindow(self.monitor) })
                {
                    self.set_aura_visible(false);
                    self.position = position;
                    self.capsule
                        .present(self.monitor, self.position.x, self.position.y);
                }
            }
            WM_MOUSEMOVE
                if self.drag.is_none() && !self.overlay_active() && self.popup.is_none() =>
            {
                unsafe {
                    SetCursor(LoadCursorW(null_mut(), IDC_HAND));
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    });
                }
                if !self.hovered {
                    self.hovered = true;
                    self.refresh_audio_state(false);
                    self.update_timer_cadence();
                    self.render_work_frame(0.016);
                }
            }
            WM_MOUSELEAVE => {
                if self.hovered {
                    self.hovered = false;
                    if self.presence.is_away() {
                        self.render_work_frame(0.0);
                    }
                    self.update_timer_cadence();
                }
            }
            CANCEL_DRAG => self.cancel_drag(),
            WM_LBUTTONUP if self.drag.is_some() => {
                let mut drag = self.drag.take().unwrap();
                unsafe {
                    if GetCapture() == self.monitor {
                        ReleaseCapture();
                    }
                }
                // A fast flick may reach button-up before the first mouse move.
                if let Some(position) =
                    drag.position_at(message.pt, unsafe { GetDpiForWindow(self.monitor) })
                {
                    self.position = position;
                    self.snap()?;
                } else {
                    if self.pending_layout {
                        self.layout();
                    }
                    if !self.overlay_active() {
                        let tick_now = now();
                        self.update_presence(tick_now);
                        self.update_bedtime(tick_now, false);
                        if self.bedtime_curtain_due(tick_now) {
                            self.try_begin_bedtime_curtain(tick_now, false);
                        } else {
                            self.begin_rest();
                        }
                    }
                }
            }
            WM_RBUTTONDOWN if !self.overlay_active() && self.drag.is_none() => {
                self.right_down = true;
                unsafe {
                    SetCapture(self.monitor);
                }
            }
            WM_RBUTTONUP if self.right_down => {
                self.right_down = false;
                unsafe {
                    if GetCapture() == self.monitor {
                        ReleaseCapture();
                    }
                }
                let margin = (6.0 * self.scale).round() as i32;
                let in_bounds = message.pt.x >= self.position.x - margin
                    && message.pt.x <= self.position.x + self.capsule.width + margin
                    && message.pt.y >= self.position.y - margin
                    && message.pt.y <= self.position.y + self.capsule.height + margin;
                if in_bounds && !self.overlay_active() && self.drag.is_none() {
                    self.show_menu();
                }
            }
            _ => (),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{PresenceState, tests::with_test_app};

    fn send(app: &mut App, message: u32, pt: POINT) {
        app.widget_event(&MSG {
            hwnd: app.monitor,
            message,
            pt,
            ..Default::default()
        })
        .unwrap();
    }

    #[test]
    fn cancel_drag_restores_saved_position_without_saving() {
        with_test_app(|app| {
            app.layout();
            let saved = app.config.dock;
            let origin = app.position;
            let dpi = unsafe { GetDpiForWindow(app.monitor) };
            let moved = POINT {
                x: origin.x - unsafe { GetSystemMetricsForDpi(SM_CXDRAG, dpi) }.max(100),
                y: origin.y + unsafe { GetSystemMetricsForDpi(SM_CYDRAG, dpi) }.max(60),
            };
            send(app, WM_LBUTTONDOWN, origin);
            send(app, WM_MOUSEMOVE, moved);
            assert_eq!((app.position.x, app.position.y), (moved.x, moved.y));
            // The test app rejects any attempt to persist a config change.
            send(app, CANCEL_DRAG, moved);
            assert!(app.drag.is_none());
            assert_ne!(unsafe { GetCapture() }, app.monitor);
            assert_eq!(app.config.dock, saved);
            assert_eq!((app.position.x, app.position.y), (origin.x, origin.y));
            send(app, WM_LBUTTONUP, moved);
            assert!(!app.overlay_active());
        });
    }

    #[test]
    fn release_below_drag_threshold_starts_rest() {
        with_test_app(|app| {
            let dpi = unsafe { GetDpiForWindow(app.monitor) };
            let pt = POINT {
                x: unsafe { GetSystemMetricsForDpi(SM_CXDRAG, dpi) } - 1,
                y: unsafe { GetSystemMetricsForDpi(SM_CYDRAG, dpi) } - 1,
            };
            send(app, WM_LBUTTONDOWN, POINT::default());
            send(app, WM_LBUTTONUP, pt);
            assert!(app.rest.is_some());
            assert!(!app.curtain.active);
        });
    }

    #[test]
    fn drag_stays_a_drag_when_released_back_at_the_start() {
        with_test_app(|app| {
            app.save_config = |_| Ok(());
            app.layout();
            let start = app.position;
            let dpi = unsafe { GetDpiForWindow(app.monitor) };
            let moved = POINT {
                y: start.y + unsafe { GetSystemMetricsForDpi(SM_CYDRAG, dpi) },
                ..start
            };
            send(app, WM_LBUTTONDOWN, start);
            send(app, WM_MOUSEMOVE, moved);
            assert_eq!(app.position.y, moved.y);
            send(app, WM_LBUTTONUP, start);
            assert!(app.drag.is_none());
            assert!(!app.overlay_active());
        });
    }

    #[test]
    fn drag_and_fast_flick_snap_to_the_release_point() {
        use std::sync::Mutex;
        static SAVED: Mutex<Option<crate::config::DockConfig>> = Mutex::new(None);
        for with_move in [false, true] {
            with_test_app(|app| {
                *SAVED.lock().unwrap() = None;
                app.save_config = |cfg| {
                    *SAVED.lock().unwrap() = Some(cfg.dock);
                    Ok(())
                };
                app.layout();
                let start = POINT {
                    x: app.position.x + app.capsule.width / 2,
                    y: app.position.y + app.capsule.height / 2,
                };
                // Pick a distinct vertical target (25% down the work area) so Y displacement is verified.
                let target_y =
                    app.work_area.top + (app.work_area.bottom - app.work_area.top) / 4;
                let end = POINT {
                    x: app.work_area.left + 1,
                    y: target_y,
                };
                send(app, WM_LBUTTONDOWN, start);
                if with_move {
                    send(
                        app,
                        WM_MOUSEMOVE,
                        POINT {
                            x: start.x - 60,
                            ..start
                        },
                    );
                }
                send(app, WM_LBUTTONUP, end);
                assert!(app.drag.is_none());
                assert!(!app.overlay_active());
                assert_eq!(app.dock.edge, Edge::Left);
                assert!(app.config.dock.offset < 4000, "offset={} should reflect upper quarter release", app.config.dock.offset);
                assert_eq!(*SAVED.lock().unwrap(), Some(app.dock.to_config()));
                assert_eq!(app.config.dock, app.dock.to_config());
            });
        }
    }

    #[test]
    fn stale_away_click_refreshes_presence_before_starting_due_curtain() {
        with_test_app(|app| {
            let mut away = app.sample_presence_signal(now());
            away.fullscreen_busy = false;
            away.idle_unavailable = false;
            away.idle_secs += app.config.presence.cycle_reset_secs();
            app.presence.update(away);
            assert!(app.presence.is_away());

            let clock = crate::bedtime::LocalClock::now();
            app.config.bedtime.enabled = true;
            app.config.bedtime.minutes = clock.hour * 60 + clock.minute;
            send(app, WM_LBUTTONDOWN, POINT::default());
            send(app, WM_LBUTTONUP, POINT::default());
            assert!(app.curtain.active);
            assert!(app.rest.is_none());
            assert_eq!(app.presence.state(), PresenceState::Active);
        });
    }
}
