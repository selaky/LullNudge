use crate::config::DockConfig;
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        UI::{
            HiDpi::*,
            WindowsAndMessaging::{GetSystemMetrics, SM_CXSCREEN, SM_CYSCREEN},
        },
    },
    core::BOOL,
};

unsafe extern "system" fn collect_monitor_rect(
    _monitor: HMONITOR,
    _dc: HDC,
    rect: *mut RECT,
    data: LPARAM,
) -> BOOL {
    unsafe {
        if !rect.is_null() && data != 0 {
            let list = &mut *(data as *mut Vec<RECT>);
            list.push(*rect);
        }
    }
    1
}

pub(super) fn monitor_rects(fallback: RECT) -> Vec<RECT> {
    let mut rects = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            null(),
            Some(collect_monitor_rect),
            (&mut rects as *mut Vec<RECT>) as LPARAM,
        );
    }
    if rects.is_empty() {
        rects.push(fallback);
    }
    rects
}

#[derive(Clone, Copy, PartialEq, Debug)]
#[repr(u32)]
pub(super) enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    pub(super) fn horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    pub(super) fn inward_vec(self) -> (f32, f32) {
        match self {
            Self::Left => (1.0, 0.0),
            Self::Right => (-1.0, 0.0),
            Self::Top => (0.0, 1.0),
            Self::Bottom => (0.0, -1.0),
        }
    }

    pub(super) fn along_vec(self) -> (f32, f32) {
        if self.horizontal() {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        }
    }
}

pub(super) struct Dock {
    pub(super) edge: Edge,
    pub(super) anchor: POINT,
    offset: u32,
}

impl Default for Dock {
    fn default() -> Self {
        Self::from_config(DockConfig::default())
    }
}

impl Dock {
    pub(super) fn from_config(config: DockConfig) -> Self {
        Self {
            edge: match config.edge {
                0 => Edge::Left,
                2 => Edge::Top,
                3 => Edge::Bottom,
                _ => Edge::Right,
            },
            anchor: POINT {
                x: config.anchor_x,
                y: config.anchor_y,
            },
            offset: config.offset.min(10000),
        }
    }

    pub(super) fn to_config(&self) -> DockConfig {
        DockConfig {
            edge: self.edge as u32,
            anchor_x: self.anchor.x,
            anchor_y: self.anchor.y,
            offset: self.offset,
        }
    }

    pub(super) fn rect(&self, work: RECT, scale: f32) -> RECT {
        let short = (14.0 * scale).round() as i32;
        let long = (160.0 * scale).round() as i32;
        let (width, height) = if self.edge.horizontal() {
            (long, short)
        } else {
            (short, long)
        };
        let width = width.min(work.right - work.left);
        let height = height.min(work.bottom - work.top);
        let along = |start, end, size| {
            start + (((end - start - size) as i64 * self.offset as i64 + 5000) / 10000) as i32
        };
        let x = match self.edge {
            Edge::Left => work.left,
            Edge::Right => work.right - width,
            _ => along(work.left, work.right, width),
        };
        let y = match self.edge {
            Edge::Top => work.top,
            Edge::Bottom => work.bottom - height,
            _ => along(work.top, work.bottom, height),
        };
        RECT {
            left: x,
            top: y,
            right: x + width,
            bottom: y + height,
        }
    }

    pub(super) fn snap(work: RECT, scale: f32, center: POINT) -> Self {
        let edge = [
            (Edge::Left, (center.x - work.left).abs()),
            (Edge::Right, (center.x - work.right).abs()),
            (Edge::Top, (center.y - work.top).abs()),
            (Edge::Bottom, (center.y - work.bottom).abs()),
        ]
        .into_iter()
        .min_by_key(|(_, distance)| *distance)
        .unwrap()
        .0;
        let long = (160.0 * scale).round() as i32;
        let (start, end, center) = if edge.horizontal() {
            (work.left, work.right, center.x)
        } else {
            (work.top, work.bottom, center.y)
        };
        let travel = (end - start - long).max(1);
        Self {
            edge,
            anchor: POINT {
                x: (work.left + work.right) / 2,
                y: (work.top + work.bottom) / 2,
            },
            offset: (((center - start - long / 2).clamp(0, travel) as i64 * 10000
                + travel as i64 / 2)
                / travel as i64) as u32,
        }
    }
}

pub(super) fn monitor_at(point: POINT) -> (MONITORINFO, f32) {
    monitor_info(point, MONITOR_DEFAULTTONEAREST)
}

fn monitor_info(point: POINT, fallback: MONITOR_FROM_FLAGS) -> (MONITORINFO, f32) {
    unsafe {
        let mut monitor = MonitorFromPoint(point, fallback);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if GetMonitorInfoW(monitor, &mut info) == 0 {
            // The monitor can disappear between lookup and query.
            monitor = MonitorFromPoint(POINT::default(), MONITOR_DEFAULTTOPRIMARY);
            if GetMonitorInfoW(monitor, &mut info) == 0 {
                let primary = RECT {
                    right: GetSystemMetrics(SM_CXSCREEN).max(1),
                    bottom: GetSystemMetrics(SM_CYSCREEN).max(1),
                    ..Default::default()
                };
                info.rcMonitor = primary;
                info.rcWork = primary;
                return (info, 1.0);
            }
        }
        let (mut x, mut y) = (0, 0);
        if GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y) != 0 || x == 0 {
            x = 96;
        }
        (info, x as f32 / 96.0)
    }
}

pub(super) struct OverlayViewport {
    pub(super) desktop_origin: POINT,
    origin: POINT,
    scale: f32,
    pub(super) width: f32,
    pub(super) height: f32,
}

impl OverlayViewport {
    pub(super) fn for_capsule(desktop: RECT, center: POINT) -> Self {
        let (monitor, dpi_scale) = monitor_info(center, MONITOR_DEFAULTTOPRIMARY);
        Self::new(desktop, monitor.rcMonitor, dpi_scale)
    }

    pub(super) fn new(desktop: RECT, monitor: RECT, dpi_scale: f32) -> Self {
        let width = (monitor.right - monitor.left) as f32;
        let height = (monitor.bottom - monitor.top) as f32;
        // Keep the ring, countdown, and lower status lines visible on small, high-DPI displays.
        let scale = dpi_scale.min(width / 420.0).min(height / 520.0);
        Self {
            desktop_origin: POINT {
                x: desktop.left,
                y: desktop.top,
            },
            origin: POINT {
                x: monitor.left,
                y: monitor.top,
            },
            scale,
            width: width / scale,
            height: height / scale,
        }
    }

    pub(super) fn transform(&self) -> [f32; 6] {
        [
            self.scale,
            0.0,
            0.0,
            self.scale,
            (self.origin.x - self.desktop_origin.x) as f32,
            (self.origin.y - self.desktop_origin.y) as f32,
        ]
    }

    pub(super) fn logical_point(&self, point: POINT) -> (f32, f32) {
        (
            (point.x - self.origin.x) as f32 / self.scale,
            (point.y - self.origin.y) as f32 / self.scale,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_dock_stays_within_the_work_area_on_every_edge() {
        let work = RECT {
            left: -120,
            top: 30,
            right: 0,
            bottom: 110,
        };
        for edge in [Edge::Left, Edge::Right, Edge::Top, Edge::Bottom] {
            let dock = Dock {
                edge,
                offset: 10000,
                ..Dock::default()
            };
            let r = dock.rect(work, 2.0);
            assert!(r.left >= work.left && r.top >= work.top);
            assert!(r.right <= work.right && r.bottom <= work.bottom);
            let size = (r.right - r.left, r.bottom - r.top);
            assert_eq!(
                size,
                if edge.horizontal() {
                    (120, 28)
                } else {
                    (28, 80)
                }
            );
        }
    }

    #[test]
    fn dock_preserves_negative_coordinates_and_repairs_invalid_fields_individually() {
        let valid = DockConfig {
            edge: 3,
            anchor_x: -1600,
            anchor_y: 120,
            offset: 10000,
        };
        let dock = Dock::from_config(valid);
        assert_eq!(dock.edge, Edge::Bottom);
        assert_eq!(dock.to_config(), valid);
        let invalid = DockConfig {
            edge: 4,
            offset: 10001,
            ..valid
        };
        assert_eq!(
            Dock::from_config(invalid).to_config(),
            DockConfig { edge: 1, ..valid }
        );
    }

    #[test]
    fn dock_to_four_edges_and_reset() {
        let work = RECT {
            left: -1600,
            top: 0,
            right: 0,
            bottom: 952,
        };
        for (edge, center, expected) in [
            (
                Edge::Left,
                POINT { x: -1590, y: 476 },
                (-1600, 396, -1586, 556),
            ),
            (Edge::Right, POINT { x: -10, y: 476 }, (-14, 396, 0, 556)),
            (Edge::Top, POINT { x: -800, y: 10 }, (-880, 0, -720, 14)),
            (
                Edge::Bottom,
                POINT { x: -800, y: 940 },
                (-880, 938, -720, 952),
            ),
        ] {
            let dock = Dock::snap(work, 1.0, center);
            assert_eq!(dock.edge, edge);
            let rect = dock.rect(work, 1.0);
            assert_eq!((rect.left, rect.top, rect.right, rect.bottom), expected);
        }
        let primary = RECT {
            left: 0,
            top: 0,
            right: 3200,
            bottom: 1904,
        };
        let reset = Dock::default().rect(primary, 2.0);
        assert_eq!(
            (reset.left, reset.top, reset.right, reset.bottom),
            (3172, 792, 3200, 1112)
        );
        let corner = Dock::snap(primary, 2.0, POINT { x: 3200, y: 0 }).rect(primary, 2.0);
        assert_eq!(
            (corner.left, corner.top, corner.right, corner.bottom),
            (3172, 0, 3200, 320)
        );
    }
}
