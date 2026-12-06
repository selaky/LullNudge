use super::win;
use std::{
    mem::size_of,
    ptr::{null, null_mut},
};
use windows_sys::{
    Win32::{Foundation::*, Graphics::Gdi::*, System::Registry::*, UI::HiDpi::*},
    core::{BOOL, w},
};

struct RegistryKey(HKEY);

impl Drop for RegistryKey {
    fn drop(&mut self) {
        unsafe { RegCloseKey(self.0) };
    }
}

const SETTINGS_KEY: *const u16 = w!("Software\\LullNudge");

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
        Self {
            edge: Edge::Right,
            anchor: POINT::default(),
            offset: 5000,
        }
    }
}

impl Dock {
    pub(super) fn load() -> Self {
        let mut data = [0u32; 4];
        let mut bytes = size_of_val(&data) as u32;
        let status = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                SETTINGS_KEY,
                w!("Position"),
                RRF_RT_REG_BINARY,
                null_mut(),
                data.as_mut_ptr().cast(),
                &mut bytes,
            )
        };
        Self::decode(status, bytes, data)
    }

    fn decode(status: u32, bytes: u32, data: [u32; 4]) -> Self {
        if status != ERROR_SUCCESS || bytes as usize != size_of_val(&data) || data[3] > 10000 {
            return Self::default();
        }
        Self {
            edge: match data[0] {
                0 => Edge::Left,
                1 => Edge::Right,
                2 => Edge::Top,
                3 => Edge::Bottom,
                _ => return Self::default(),
            },
            anchor: POINT {
                x: data[1] as i32,
                y: data[2] as i32,
            },
            offset: data[3],
        }
    }

    pub(super) fn save(&self) -> Result<(), String> {
        let mut key = null_mut();
        registry_result(unsafe {
            RegCreateKeyExW(
                HKEY_CURRENT_USER,
                SETTINGS_KEY,
                0,
                null(),
                0,
                KEY_SET_VALUE,
                null(),
                &mut key,
                null_mut(),
            )
        })?;
        let key = RegistryKey(key);
        let data = [
            self.edge as u32,
            self.anchor.x as u32,
            self.anchor.y as u32,
            self.offset,
        ];
        let status = unsafe {
            RegSetValueExW(
                key.0,
                w!("Position"),
                0,
                REG_BINARY,
                data.as_ptr().cast(),
                size_of_val(&data) as u32,
            )
        };
        registry_result(status)
    }

    pub(super) fn rect(&self, work: RECT, scale: f32) -> RECT {
        let short = (14.0 * scale).round() as i32;
        let long = (160.0 * scale).round() as i32;
        let (width, height) = if self.edge.horizontal() {
            (long, short)
        } else {
            (short, long)
        };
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
        let monitor = MonitorFromPoint(point, fallback);
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        win(GetMonitorInfoW(monitor, &mut info));
        let (mut x, mut y) = (0, 0);
        assert_eq!(
            GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y),
            0
        );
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

fn registry_result(status: u32) -> Result<(), String> {
    if status == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!(
            "Windows 设置失败：{}",
            std::io::Error::from_raw_os_error(status as i32)
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn corrupt_saved_dock_falls_back_to_default() {
        let valid = [3, (-1600i32) as u32, 120, 10000];
        let dock = Dock::decode(ERROR_SUCCESS, 16, valid);
        assert_eq!(dock.edge, Edge::Bottom);
        assert_eq!(
            (dock.anchor.x, dock.anchor.y, dock.offset),
            (-1600, 120, 10000)
        );

        for (status, bytes, data) in [
            (ERROR_FILE_NOT_FOUND, 16, valid),
            (ERROR_UNSUPPORTED_TYPE, 16, valid),
            (ERROR_MORE_DATA, 20, valid),
            (ERROR_SUCCESS, 12, valid),
            (ERROR_SUCCESS, 16, [4, 0, 0, 5000]),
            (ERROR_SUCCESS, 16, [1, 0, 0, 10001]),
        ] {
            let dock = Dock::decode(status, bytes, data);
            assert_eq!(
                (dock.edge, dock.anchor.x, dock.anchor.y, dock.offset),
                (Edge::Right, 0, 0, 5000)
            );
        }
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
