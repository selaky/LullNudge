use crate::{
    anim::{
        Animator, BedtimeVisual, GOLDEN_FINAL_30_START, GOLDEN_FINALE_START,
        MILESTONE_BEDTIME_LAST_CALL, MILESTONE_BEDTIME_OVERDUE, MILESTONE_BEDTIME_WINDDOWN,
        MILESTONE_GOLDEN_ENTER, MILESTONE_GOLDEN_LAST_30S, MILESTONE_GOLDEN_LAST_MIN,
        MILESTONE_OPTIMAL, MILESTONE_OVERDUE, Palette, VisualFrame, WorkPhase, ease_out_cubic,
    },
    audio::{EffectiveMode, ReminderMode},
    bedtime::{
        BedtimeConfig, BedtimePhase, BedtimeSnapshot, FIRST_SNOOZE_SECS, HOLD_CONFIRM_SECS,
        LAST_CALL_SECS, LocalClock, STEP_MINUTES, format_overdue_duration, snooze_duration_secs,
        veil_intensity,
    },
    model::{BONUS, LIMIT, Rest, Session, WORK},
};
use std::result::Result::Ok;
use std::{
    ffi::OsStr,
    mem::size_of,
    os::windows::ffi::OsStrExt,
    ptr::{null, null_mut},
    sync::mpsc,
    time::{SystemTime, UNIX_EPOCH},
};
use windows_sys::{
    Win32::{
        Foundation::*,
        Graphics::{Gdi::*, GdiPlus::*},
        System::{
            Diagnostics::Debug::Beep, LibraryLoader::GetModuleHandleW, Registry::*,
            Threading::CreateMutexW, WindowsProgramming::QueryUnbiasedInterruptTime,
        },
        UI::{
            Controls::WM_MOUSELEAVE, HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*,
        },
    },
    core::{BOOL, w},
};

const CLASS: *const u16 = w!("EyeGuard.Native.Window");
const LAYOUT: u32 = WM_APP + 1;
const CLOSE: u32 = WM_APP + 2;
const BLUR: u32 = WM_APP + 3;
const CANCEL_DRAG: u32 = WM_APP + 4;
const SETTINGS_KEY: *const u16 = w!("Software\\EyeGuard");

const AURA_DEPTH: f32 = 196.0;
const HUD_W: f32 = 160.0;
const HUD_H: f32 = 82.0;
const HUD_PAD: f32 = 10.0;
const SOUND_REST_DONE: usize = 5;
const SOUND_BEDTIME_WINDDOWN: usize = 6;
const SOUND_BEDTIME_LAST_CALL: usize = 7;
const SOUND_BEDTIME_CURTAIN: usize = 8;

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

fn monitor_rects(fallback: RECT) -> Vec<RECT> {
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
enum Edge {
    Left,
    Right,
    Top,
    Bottom,
}

impl Edge {
    fn horizontal(self) -> bool {
        matches!(self, Self::Top | Self::Bottom)
    }

    fn inward_vec(self) -> (f32, f32) {
        match self {
            Self::Left => (1.0, 0.0),
            Self::Right => (-1.0, 0.0),
            Self::Top => (0.0, 1.0),
            Self::Bottom => (0.0, -1.0),
        }
    }

    fn along_vec(self) -> (f32, f32) {
        if self.horizontal() {
            (1.0, 0.0)
        } else {
            (0.0, 1.0)
        }
    }
}

struct Dock {
    edge: Edge,
    anchor: POINT,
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
    fn load() -> Result<Self, String> {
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
        if status == ERROR_FILE_NOT_FOUND {
            return Ok(Self::default());
        }
        registry_result(status)?;
        if bytes != 16 || data[3] > 10000 {
            return Err("保存的位置数据无效".to_owned());
        }
        Ok(Self {
            edge: match data[0] {
                0 => Edge::Left,
                1 => Edge::Right,
                2 => Edge::Top,
                3 => Edge::Bottom,
                _ => return Err("保存的吸附边缘无效".to_owned()),
            },
            anchor: POINT {
                x: data[1] as i32,
                y: data[2] as i32,
            },
            offset: data[3],
        })
    }

    fn save(&self) -> Result<(), String> {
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
        let data = [
            self.edge as u32,
            self.anchor.x as u32,
            self.anchor.y as u32,
            self.offset,
        ];
        let status = unsafe {
            let status = RegSetValueExW(
                key,
                w!("Position"),
                0,
                REG_BINARY,
                data.as_ptr().cast(),
                size_of_val(&data) as u32,
            );
            RegCloseKey(key);
            status
        };
        registry_result(status)
    }

    fn rect(&self, work: RECT, scale: f32) -> RECT {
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

    fn snap(work: RECT, scale: f32, center: POINT) -> Self {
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

fn monitor_at(point: POINT) -> (MONITORINFO, f32) {
    unsafe {
        let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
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

struct Drag {
    start: POINT,
    origin: POINT,
    moved: bool,
}

#[derive(Clone, Copy)]
struct OverlayFadeOut {
    alpha: f32,
}

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain(Some(0)).collect()
}
fn win(ok: BOOL) {
    assert!(ok != 0, "Windows: {}", std::io::Error::last_os_error());
}
fn gdip(status: Status) {
    assert_eq!(status, 0, "GDI+ status {status}");
}
fn now() -> u64 {
    let mut ticks = 0;
    unsafe {
        win(QueryUnbiasedInterruptTime(&mut ticks));
    }
    ticks
}

pub fn report_error(error: &str) {
    let dir = std::path::PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap()).join("EyeGuard");
    let path = dir.join("error.log");
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let saved = std::fs::create_dir_all(&dir)
        .and_then(|_| std::fs::write(&path, format!("{stamp}\n{error}\n")));
    let message = match saved {
        Ok(()) => format!("{error}\n\n错误记录：{}", path.display()),
        Err(e) => format!("{error}\n\n写入错误记录失败：{e}"),
    };
    unsafe {
        MessageBoxW(
            null_mut(),
            wide(message).as_ptr(),
            w!("EyeGuard — 程序发生错误"),
            MB_OK | MB_ICONERROR,
        );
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

struct Surface {
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    image: *mut GpBitmap,
    graphics: *mut GpGraphics,
    width: i32,
    height: i32,
    scale: f32,
}

impl Surface {
    fn new(width: i32, height: i32, scale: f32) -> Self {
        let width = width.max(1);
        let height = height.max(1);
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(
                !dc.is_null(),
                "CreateCompatibleDC: {}",
                std::io::Error::last_os_error()
            );
            let mut info = BITMAPINFO::default();
            info.bmiHeader = BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: width,
                biHeight: -height,
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB,
                ..Default::default()
            };
            let mut pixels = null_mut();
            let bitmap = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut pixels, null_mut(), 0);
            assert!(
                !bitmap.is_null(),
                "CreateDIBSection: {}",
                std::io::Error::last_os_error()
            );
            let previous = SelectObject(dc, bitmap);
            let mut image = null_mut();
            gdip(GdipCreateBitmapFromScan0(
                width,
                height,
                width * 4,
                0x000e200b,
                pixels.cast(),
                &mut image,
            ));
            let mut graphics = null_mut();
            gdip(GdipGetImageGraphicsContext(image.cast(), &mut graphics));
            gdip(GdipSetSmoothingMode(graphics, SmoothingModeAntiAlias));
            gdip(GdipSetPixelOffsetMode(graphics, PixelOffsetModeHalf));
            gdip(GdipSetTextRenderingHint(
                graphics,
                TextRenderingHintAntiAliasGridFit,
            ));
            gdip(GdipScaleWorldTransform(
                graphics,
                scale,
                scale,
                MatrixOrderPrepend,
            ));
            Self {
                dc,
                bitmap,
                previous,
                image,
                graphics,
                width,
                height,
                scale,
            }
        }
    }

    fn clear(&self, color: u32) {
        unsafe {
            gdip(GdipGraphicsClear(self.graphics, color));
        }
    }

    fn brush(&self, color: u32) -> *mut GpBrush {
        let mut brush = null_mut();
        unsafe {
            gdip(GdipCreateSolidFill(color, &mut brush));
        }
        brush.cast()
    }

    fn rect(&self, x: f32, y: f32, width: f32, height: f32, color: u32) {
        unsafe {
            let brush = self.brush(color);
            gdip(GdipFillRectangle(self.graphics, brush, x, y, width, height));
            GdipDeleteBrush(brush);
        }
    }

    fn ellipse(&self, x: f32, y: f32, width: f32, height: f32, color: u32) {
        unsafe {
            let brush = self.brush(color);
            gdip(GdipFillEllipse(self.graphics, brush, x, y, width, height));
            GdipDeleteBrush(brush);
        }
    }

    fn rounded_path(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) -> *mut GpPath {
        let r = radius.min(w * 0.5).min(h * 0.5).max(0.5);
        let d = r * 2.0;
        unsafe {
            let mut path = null_mut();
            gdip(GdipCreatePath(FillModeAlternate, &mut path));
            gdip(GdipAddPathArc(path, x, y, d, d, 180.0, 90.0));
            gdip(GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0));
            gdip(GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0));
            gdip(GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0));
            gdip(GdipClosePathFigure(path));
            path
        }
    }

    fn fill_rounded_rect(&self, x: f32, y: f32, w: f32, h: f32, radius: f32, color: u32) {
        unsafe {
            let path = self.rounded_path(x, y, w, h, radius);
            let brush = self.brush(color);
            gdip(GdipFillPath(self.graphics, brush, path));
            GdipDeleteBrush(brush);
            GdipDeletePath(path);
        }
    }

    fn stroke_rounded_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: u32,
        stroke: f32,
    ) {
        unsafe {
            let path = self.rounded_path(x, y, w, h, radius);
            let mut pen = null_mut();
            gdip(GdipCreatePen1(color, stroke, UnitPixel, &mut pen));
            gdip(GdipDrawPath(self.graphics, pen, path));
            GdipDeletePen(pen);
            GdipDeletePath(path);
        }
    }

    fn fill_linear_gradient_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        p1: PointF,
        p2: PointF,
        colors: &[u32],
        positions: &[f32],
    ) {
        if w <= 0.1 || h <= 0.1 || colors.len() < 2 {
            return;
        }
        unsafe {
            let mut brush = null_mut();
            gdip(GdipCreateLineBrush(
                &p1,
                &p2,
                colors[0],
                colors[colors.len() - 1],
                WrapModeTileFlipXY,
                &mut brush,
            ));
            if colors.len() > 2 {
                gdip(GdipSetLinePresetBlend(
                    brush,
                    colors.as_ptr(),
                    positions.as_ptr(),
                    colors.len() as i32,
                ));
            }
            gdip(GdipFillRectangle(self.graphics, brush.cast(), x, y, w, h));
            GdipDeleteBrush(brush.cast());
        }
    }

    /// Draws a smooth Gaussian-like radial bloom using GDI+ PathGradient (no dark fringes).
    fn radial_glow(&self, cx: f32, cy: f32, rx: f32, ry: f32, rgb: crate::anim::Rgb, alpha: f32) {
        if rx <= 1.0 || ry <= 1.0 || alpha <= 0.004 {
            return;
        }
        unsafe {
            let mut path = null_mut();
            gdip(GdipCreatePath(FillModeAlternate, &mut path));
            gdip(GdipAddPathEllipse(
                path,
                cx - rx,
                cy - ry,
                rx * 2.0,
                ry * 2.0,
            ));
            let mut brush = null_mut();
            gdip(GdipCreatePathGradientFromPath(path, &mut brush));
            let colors = [
                rgb.argb(0.0),
                rgb.argb(alpha * 0.14),
                rgb.argb(alpha * 0.48),
                rgb.argb(alpha),
            ];
            let positions = [0.0f32, 0.36, 0.72, 1.0];
            gdip(GdipSetPathGradientPresetBlend(
                brush,
                colors.as_ptr(),
                positions.as_ptr(),
                colors.len() as i32,
            ));
            gdip(GdipFillPath(self.graphics, brush.cast(), path));
            GdipDeleteBrush(brush.cast());
            GdipDeletePath(path);
        }
    }

    fn stroke_ellipse(&self, cx: f32, cy: f32, rx: f32, ry: f32, color: u32, width: f32) {
        if rx <= 1.0 || ry <= 1.0 {
            return;
        }
        unsafe {
            let mut pen = null_mut();
            gdip(GdipCreatePen1(color, width, UnitPixel, &mut pen));
            gdip(GdipDrawEllipse(
                self.graphics,
                pen,
                cx - rx,
                cy - ry,
                rx * 2.0,
                ry * 2.0,
            ));
            GdipDeletePen(pen);
        }
    }

    fn draw_arc(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        start_angle: f32,
        sweep_angle: f32,
        color: u32,
        stroke: f32,
    ) {
        unsafe {
            let mut pen = null_mut();
            gdip(GdipCreatePen1(color, stroke, UnitPixel, &mut pen));
            gdip(GdipSetPenStartCap(pen, LineCapRound));
            gdip(GdipSetPenEndCap(pen, LineCapRound));
            gdip(GdipDrawArc(
                self.graphics,
                pen,
                x,
                y,
                w,
                h,
                start_angle,
                sweep_angle,
            ));
            GdipDeletePen(pen);
        }
    }

    fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: u32, stroke: f32) {
        unsafe {
            let mut pen = null_mut();
            gdip(GdipCreatePen1(color, stroke, UnitPixel, &mut pen));
            gdip(GdipSetPenStartCap(pen, LineCapRound));
            gdip(GdipSetPenEndCap(pen, LineCapRound));
            gdip(GdipDrawLine(self.graphics, pen, x1, y1, x2, y2));
            GdipDeletePen(pen);
        }
    }

    /// Draws an anti-aliased luminous crescent moon using GDI+ path exclusion.
    fn draw_crescent_moon(&self, cx: f32, cy: f32, radius: f32) {
        self.radial_glow(
            cx,
            cy,
            radius * 2.6,
            radius * 2.6,
            Palette::TWILIGHT.glow,
            0.24,
        );
        unsafe {
            let mut outer = null_mut();
            gdip(GdipCreatePath(FillModeAlternate, &mut outer));
            gdip(GdipAddPathEllipse(
                outer,
                cx - radius,
                cy - radius,
                radius * 2.0,
                radius * 2.0,
            ));

            let cut_r = radius * 0.90;
            let cut_cx = cx + radius * 0.44;
            let cut_cy = cy - radius * 0.24;
            let mut cutout = null_mut();
            gdip(GdipCreatePath(FillModeAlternate, &mut cutout));
            gdip(GdipAddPathEllipse(
                cutout,
                cut_cx - cut_r,
                cut_cy - cut_r,
                cut_r * 2.0,
                cut_r * 2.0,
            ));

            gdip(GdipSetClipPath(self.graphics, outer, CombineModeReplace));
            gdip(GdipSetClipPath(self.graphics, cutout, CombineModeExclude));
            self.fill_linear_gradient_rect(
                cx - radius,
                cy - radius,
                radius * 2.0,
                radius * 2.0,
                PointF {
                    X: cx - radius,
                    Y: cy - radius,
                },
                PointF {
                    X: cx + radius,
                    Y: cy + radius,
                },
                &[0xfff8f4ff, 0xffd2beff, 0xff9e82f0],
                &[0.0, 0.52, 1.0],
            );
            gdip(GdipResetClip(self.graphics));
            GdipDeletePath(cutout);
            GdipDeletePath(outer);
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn text_aligned(
        &self,
        text: &str,
        family: &str,
        size: f32,
        bold: bool,
        rect: RectF,
        color: u32,
        align: StringAlignment,
    ) {
        unsafe {
            let mut font_family = null_mut();
            gdip(GdipCreateFontFamilyFromName(
                wide(family).as_ptr(),
                null_mut(),
                &mut font_family,
            ));
            let mut font = null_mut();
            gdip(GdipCreateFont(
                font_family,
                size,
                if bold {
                    FontStyleBold
                } else {
                    FontStyleRegular
                },
                UnitPixel,
                &mut font,
            ));
            let mut format = null_mut();
            gdip(GdipCreateStringFormat(
                StringFormatFlagsNoWrap,
                0,
                &mut format,
            ));
            gdip(GdipSetStringFormatAlign(format, align));
            gdip(GdipSetStringFormatLineAlign(format, StringAlignmentCenter));
            let brush = self.brush(color);
            let string = wide(text);
            gdip(GdipDrawString(
                self.graphics,
                string.as_ptr(),
                (string.len() - 1) as i32,
                font,
                &rect,
                format,
                brush,
            ));
            GdipDeleteBrush(brush);
            GdipDeleteStringFormat(format);
            GdipDeleteFont(font);
            GdipDeleteFontFamily(font_family);
        }
    }

    fn text(
        &self,
        text: &str,
        family: &str,
        size: f32,
        bold: bool,
        rect: RectF,
        color: u32,
        center: bool,
    ) {
        self.text_aligned(
            text,
            family,
            size,
            bold,
            rect,
            color,
            if center {
                StringAlignmentCenter
            } else {
                StringAlignmentNear
            },
        );
    }

    fn present_alpha(&self, window: HWND, x: i32, y: i32, alpha: u8) {
        unsafe {
            gdip(GdipFlush(self.graphics, FlushIntentionSync));
            win(UpdateLayeredWindow(
                window,
                null_mut(),
                &POINT { x, y },
                &SIZE {
                    cx: self.width,
                    cy: self.height,
                },
                self.dc,
                &POINT::default(),
                0,
                &BLENDFUNCTION {
                    BlendOp: AC_SRC_OVER as u8,
                    BlendFlags: 0,
                    SourceConstantAlpha: alpha,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
                ULW_ALPHA,
            ));
        }
    }

    fn present(&self, window: HWND, x: i32, y: i32) {
        self.present_alpha(window, x, y, 255);
    }

    fn menu_width(&self, text: &str) -> f32 {
        unsafe {
            let font = CreateFontW(
                -(13.0 * self.scale).round() as i32,
                0,
                0,
                0,
                FW_NORMAL as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET as u32,
                0,
                0,
                0,
                0,
                w!("Microsoft YaHei UI"),
            );
            assert!(!font.is_null());
            let old = SelectObject(self.dc, font);
            let text = wide(text);
            let mut extent = SIZE::default();
            win(GetTextExtentPoint32W(
                self.dc,
                text.as_ptr(),
                (text.len() - 1) as i32,
                &mut extent,
            ));
            SelectObject(self.dc, old);
            DeleteObject(font);
            extent.cx as f32 / self.scale + 48.0
        }
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            GdipDeleteGraphics(self.graphics);
            GdipDisposeImage(self.image.cast());
            SelectObject(self.dc, self.previous);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

struct App {
    monitor: HWND,
    aura: HWND,
    veil: HWND,
    hud: HWND,
    overlay: HWND,
    menu: HWND,
    capsule: Surface,
    aura_surface: Surface,
    veil_surface: Option<Surface>,
    hud_surface: Surface,
    shade: Option<Surface>,
    popup: Option<Surface>,
    home_position: POINT,
    position: POINT,
    work_area: RECT,
    aura_rect: RECT,
    dock: Dock,
    drag: Option<Drag>,
    desktop: RECT,
    scale: f32,
    session: Session,
    rest: Option<(Rest, u64)>,
    bedtime_config: BedtimeConfig,
    bedtime: BedtimeSnapshot,
    bedtime_night_id: Option<i64>,
    bedtime_prev_stage: u8,
    bedtime_curtain: bool,
    bedtime_snooze_until: Option<u64>,
    bedtime_snooze_duration: u64,
    bedtime_snooze_count: u32,
    bedtime_startup_grace_until: Option<u64>,
    curtain_open_ticks: u64,
    snooze_hold_mouse: bool,
    snooze_hold_key: bool,
    snooze_hold_progress: f32,
    snooze_hover: bool,
    veil_shown: bool,
    veil_alpha: f32,
    veil_presented_alpha: u8,
    overlay_alpha: f32,
    overlay_fade_out: Option<OverlayFadeOut>,
    started: u64,
    last_frame_tick: u64,
    previous_work: u64,
    close_hover: bool,
    hovered: bool,
    aura_shown: bool,
    hud_shown: bool,
    high_fps: bool,
    selected: i32,
    hover_segment: i32,
    hover_bedtime_seg: i32,
    startup_enabled: bool,
    reminder_mode: ReminderMode,
    system_muted: bool,
    last_audio_check: u64,
    anim: Animator,
    sound: mpsc::Sender<usize>,
}

impl App {
    fn effective_mode(&self) -> EffectiveMode {
        self.reminder_mode.resolve(self.system_muted)
    }

    fn refresh_audio_state(&mut self, force: bool) {
        if self.reminder_mode != ReminderMode::Auto && !force {
            return;
        }
        let current = now();
        if !force && current.saturating_sub(self.last_audio_check) < 20_000_000 {
            return;
        }
        self.last_audio_check = current;
        self.system_muted = crate::audio::is_system_muted();
    }

    fn set_timer_rate(&mut self, high: bool) {
        if self.high_fps != high {
            self.high_fps = high;
            if high {
                self.last_frame_tick = now();
            }
            unsafe {
                assert_ne!(
                    SetTimer(self.monitor, 1, if high { 25 } else { 1000 }, None),
                    0
                );
            }
        }
    }

    fn layout(&mut self) {
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        unsafe {
            let (info, scale) = monitor_at(self.dock.anchor);
            self.scale = scale;
            self.work_area = info.rcWork;
            let rect = self.dock.rect(info.rcWork, scale);
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            self.home_position = POINT {
                x: rect.left,
                y: rect.top,
            };
            self.position = self.home_position;
            self.capsule = Surface::new(width, height, self.scale);
            if self.dock.edge.horizontal() {
                let mut matrix = null_mut();
                gdip(GdipCreateMatrix2(
                    0.0,
                    scale,
                    -scale,
                    0.0,
                    160.0 * scale,
                    0.0,
                    &mut matrix,
                ));
                gdip(GdipSetWorldTransform(self.capsule.graphics, matrix));
                GdipDeleteMatrix(matrix);
            }

            // Ambient click-through aura strip covering the entire docked edge of this monitor
            let depth_px = (AURA_DEPTH * scale).round() as i32;
            let work_w = info.rcWork.right - info.rcWork.left;
            let work_h = info.rcWork.bottom - info.rcWork.top;
            self.aura_rect = match self.dock.edge {
                Edge::Left => RECT {
                    left: info.rcWork.left,
                    top: info.rcWork.top,
                    right: info.rcWork.left + depth_px.min(work_w),
                    bottom: info.rcWork.bottom,
                },
                Edge::Right => RECT {
                    left: info.rcWork.right - depth_px.min(work_w),
                    top: info.rcWork.top,
                    right: info.rcWork.right,
                    bottom: info.rcWork.bottom,
                },
                Edge::Top => RECT {
                    left: info.rcWork.left,
                    top: info.rcWork.top,
                    right: info.rcWork.right,
                    bottom: info.rcWork.top + depth_px.min(work_h),
                },
                Edge::Bottom => RECT {
                    left: info.rcWork.left,
                    top: info.rcWork.bottom - depth_px.min(work_h),
                    right: info.rcWork.right,
                    bottom: info.rcWork.bottom,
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

            self.desktop = RECT {
                left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                right: GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                bottom: GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            };
            if self.veil_surface.is_some() {
                self.rebuild_veil_surface();
                if self.veil_shown {
                    let a = self.veil_presented_alpha.max(1);
                    if let Some(surface) = self.veil_surface.as_ref() {
                        surface.present_alpha(self.veil, self.desktop.left, self.desktop.top, a);
                    }
                }
            }
            if self.rest.is_some() || self.bedtime_curtain {
                self.prepare_overlay();
            }
        }
        self.render_work_frame(0.0);
    }

    fn snap(&mut self) -> Result<(), String> {
        let center = POINT {
            x: self.position.x + self.capsule.width / 2,
            y: self.position.y + self.capsule.height / 2,
        };
        let (info, scale) = monitor_at(center);
        self.dock = Dock::snap(info.rcWork, scale, center);
        self.anim.clear_patrol();
        self.layout();
        self.dock.save()
    }

    fn reset_position(&mut self) -> Result<(), String> {
        self.dock = Dock::default();
        self.anim.clear_patrol();
        self.layout();
        self.dock.save()
    }

    fn worked(&self) -> u64 {
        now().saturating_sub(self.started) / 10_000_000
    }

    fn reset(&mut self) {
        self.started = now();
        self.previous_work = 0;
        self.anim.reset();
        self.render_work_frame(0.0);
        self.update_timer_cadence();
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

    fn set_aura_visible(&mut self, show: bool) {
        if self.aura_shown != show {
            self.aura_shown = show;
            unsafe {
                ShowWindow(
                    self.aura,
                    if show { SW_SHOWNOACTIVATE } else { SW_HIDE },
                );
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

    fn set_hud_visible(&mut self, show: bool) {
        if self.hud_shown != show {
            self.hud_shown = show;
            unsafe {
                ShowWindow(
                    self.hud,
                    if show { SW_SHOWNOACTIVATE } else { SW_HIDE },
                );
            }
        }
    }

    fn rebuild_veil_surface(&mut self) {
        let width = (self.desktop.right - self.desktop.left).max(1);
        let height = (self.desktop.bottom - self.desktop.top).max(1);
        let surface = Surface::new(width, height, 1.0);
        // Base deep twilight-indigo wash (modulated via SourceConstantAlpha by veil_intensity)
        surface.clear(0x76080716);

        // Per-monitor soft edge vignette so every screen gently dims inward like theater lights
        let monitors = monitor_rects(self.desktop);
        for rect in monitors {
            let mx = (rect.left - self.desktop.left) as f32;
            let my = (rect.top - self.desktop.top) as f32;
            let mw = (rect.right - rect.left).max(1) as f32;
            let mh = (rect.bottom - rect.top).max(1) as f32;
            let edge_x = (mw * 0.20).clamp(90.0, 320.0);
            let edge_y = (mh * 0.22).clamp(80.0, 260.0);
            let edge_color = 0x52050410u32;
            let edge_mid = 0x1a050410u32;
            let edge_zero = 0x00050410u32;

            surface.fill_linear_gradient_rect(
                mx,
                my,
                edge_x,
                mh,
                PointF { X: mx, Y: my },
                PointF {
                    X: mx + edge_x,
                    Y: my,
                },
                &[edge_color, edge_mid, edge_zero],
                &[0.0, 0.45, 1.0],
            );
            surface.fill_linear_gradient_rect(
                mx + mw - edge_x,
                my,
                edge_x,
                mh,
                PointF {
                    X: mx + mw,
                    Y: my,
                },
                PointF {
                    X: mx + mw - edge_x,
                    Y: my,
                },
                &[edge_color, edge_mid, edge_zero],
                &[0.0, 0.45, 1.0],
            );
            surface.fill_linear_gradient_rect(
                mx,
                my,
                mw,
                edge_y,
                PointF { X: mx, Y: my },
                PointF {
                    X: mx,
                    Y: my + edge_y,
                },
                &[edge_color, edge_mid, edge_zero],
                &[0.0, 0.45, 1.0],
            );
            surface.fill_linear_gradient_rect(
                mx,
                my + mh - edge_y,
                mw,
                edge_y,
                PointF {
                    X: mx,
                    Y: my + mh,
                },
                PointF {
                    X: mx,
                    Y: my + mh - edge_y,
                },
                &[edge_color, edge_mid, edge_zero],
                &[0.0, 0.45, 1.0],
            );
        }

        unsafe {
            win(SetWindowPos(
                self.veil,
                self.aura,
                self.desktop.left,
                self.desktop.top,
                surface.width,
                surface.height,
                SWP_NOACTIVATE,
            ));
        }
        self.veil_surface = Some(surface);
        self.veil_presented_alpha = 0;
    }

    fn set_veil_visible(&mut self, show: bool) {
        if self.veil_shown != show {
            self.veil_shown = show;
            unsafe {
                ShowWindow(
                    self.veil,
                    if show { SW_SHOWNOACTIVATE } else { SW_HIDE },
                );
                if show {
                    // Keep capsule -> aura -> veil strictly ordered topmost so capsule shines cleanly above the veil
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

    fn update_veil(&mut self, dt: f32) {
        let target = if self.rest.is_none() && !self.bedtime_curtain {
            if let BedtimePhase::PastBedtime { overdue_secs } = self.bedtime.phase {
                veil_intensity(overdue_secs)
            } else {
                0.0
            }
        } else {
            0.0
        };

        let speed = if target > self.veil_alpha {
            1.0 / 0.85
        } else {
            1.0 / 0.45
        };
        if (self.veil_alpha - target).abs() <= speed * dt {
            self.veil_alpha = target;
        } else if self.veil_alpha < target {
            self.veil_alpha += speed * dt;
        } else {
            self.veil_alpha -= speed * dt;
        }

        if self.veil_alpha <= 0.004 {
            self.veil_alpha = 0.0;
            self.veil_presented_alpha = 0;
            self.set_veil_visible(false);
            if !self.bedtime.phase.is_past() {
                self.veil_surface = None;
            }
            return;
        }

        if self.veil_surface.is_none() {
            self.rebuild_veil_surface();
        }
        self.set_veil_visible(true);
        let alpha_byte = (self.veil_alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
        if alpha_byte != self.veil_presented_alpha {
            self.veil_presented_alpha = alpha_byte;
            if let Some(surface) = self.veil_surface.as_ref() {
                surface.present_alpha(self.veil, self.desktop.left, self.desktop.top, alpha_byte);
            }
        }
    }

    fn snooze_remaining_secs(&self, tick_now: u64) -> u64 {
        self.bedtime_snooze_until
            .map(|until| until.saturating_sub(tick_now) / 10_000_000)
            .unwrap_or(0)
    }

    fn bedtime_visual(&self, tick_now: u64) -> BedtimeVisual {
        match self.bedtime.phase {
            BedtimePhase::Off | BedtimePhase::Daytime => BedtimeVisual::None,
            BedtimePhase::WindDown { .. } => BedtimeVisual::WindDown,
            BedtimePhase::LastCall { remaining_secs } => BedtimeVisual::LastCall {
                ratio: (remaining_secs as f32 / LAST_CALL_SECS as f32).clamp(0.0, 1.0),
            },
            BedtimePhase::PastBedtime { overdue_secs } => {
                let dur = self.bedtime_snooze_duration.max(1) as f32;
                let rem = self
                    .bedtime_snooze_until
                    .map(|until| until.saturating_sub(tick_now) as f32 / 10_000_000.0)
                    .unwrap_or(0.0);
                BedtimeVisual::PastBedtime {
                    snooze_ratio: (rem / dur).clamp(0.0, 1.0),
                    intensity: veil_intensity(overdue_secs),
                }
            }
        }
    }

    fn overlay_active(&self) -> bool {
        self.rest.is_some() || self.bedtime_curtain
    }

    fn render_work_frame(&mut self, dt: f32) {
        let tick_now = now();
        let worked = self.worked();
        let mode = self.effective_mode();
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
            mode,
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

        if !self.overlay_active() && self.popup.is_none() && frame.hover_t > 0.01 {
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

        unsafe {
            let path = surface.rounded_path(0.5, 0.5, 13.0, 159.0, 6.5);

            // Frosted dark glass body with subtle vertical depth
            gdip(GdipSetClipPath(surface.graphics, path, CombineModeReplace));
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
            let height = 160.0 * frame.fill_ratio;
            if height > 0.5 {
                let top_y = 160.0 - height;
                let liq_alpha = (0.90 + 0.08 * glow_boost.min(1.0) + 0.04 * frame.hover_boost).min(0.99);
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
                        PointF { X: 0.0, Y: sy - 26.0 },
                        PointF { X: 0.0, Y: sy + 26.0 },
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
                        PointF { X: 10.6, Y: rail_top },
                        PointF { X: 10.6, Y: 154.0 },
                        &[
                            p.meniscus.argb(0.92 * fa),
                            p.top.argb(0.62 * fa),
                            p.top.argb(0.16 * fa),
                        ],
                        &[0.0, 0.25, 1.0],
                    );
                    surface.ellipse(
                        10.1,
                        rail_top - 1.4,
                        2.8,
                        2.8,
                        p.meniscus.argb(0.96 * fa),
                    );
                }
            }

            gdip(GdipResetClip(surface.graphics));

            // Hairline luminous glass rim
            let rim_color = if glow_boost > 0.05 || frame.hover_boost > 0.05 {
                p.top.argb((0.26 + 0.36 * glow_boost.min(1.0) + 0.24 * frame.hover_boost).min(0.88))
            } else {
                0x3cffffff
            };
            let mut pen = null_mut();
            gdip(GdipCreatePen1(rim_color, 1.0, UnitPixel, &mut pen));
            gdip(GdipDrawPath(surface.graphics, pen, path));
            GdipDeletePen(pen);
            GdipDeletePath(path);
        }

        // Luminous pearl cycle dots (hidden during Bedtime LastCall / PastBedtime so sleep mode stays distinct)
        if !matches!(
            self.bedtime.phase,
            BedtimePhase::LastCall { .. } | BedtimePhase::PastBedtime { .. }
        ) {
            for dot in 0..3 {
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

        // 1. Ambient Edge Crimson Light Ribbon (Overdue2 / Overdue3)
        if frame.edge_ribbon > 0.01 {
            let depth = 22.0 + 30.0 * frame.insistence;
            let a = (frame.edge_ribbon * 0.42).min(0.46);
            let rgb = frame.palette.glow;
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
                        PointF { X: 0.0, Y: start_al },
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
                        PointF { X: start_al, Y: 0.0 },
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
            surface.radial_glow(ex, ey, ember.radius * 3.4, ember.radius * 3.4, ember.color, a * 0.72);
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
        surface.fill_rounded_rect(x - 1.0, y + 3.0, w + 2.0, h + 2.0, 14.0, 0x38000000);
        surface.fill_rounded_rect(x - 3.0, y + 5.0, w + 6.0, h + 4.0, 16.0, 0x1e000000);

        // Frosted dark glass card
        surface.fill_rounded_rect(x, y, w, h, 12.0, 0xea16181f);

        // Subtle inner top sheen
        unsafe {
            let clip = surface.rounded_path(x, y, w, h, 12.0);
            gdip(GdipSetClipPath(surface.graphics, clip, CombineModeReplace));
            surface.fill_linear_gradient_rect(
                x,
                y,
                w,
                26.0,
                PointF { X: x, Y: y },
                PointF { X: x, Y: y + 26.0 },
                &[0x16ffffff, 0x00ffffff],
                &[0.0, 1.0],
            );
            // Tiny subtle color wash near the accent side
            surface.radial_glow(x + 24.0, y + 40.0, 56.0, 42.0, frame.palette.glow, 0.14);
            gdip(GdipResetClip(surface.graphics));
            GdipDeletePath(clip);
        }

        // Hair-thin luminous tinted border
        surface.stroke_rounded_rect(
            x + 0.5,
            y + 0.5,
            w - 1.0,
            h - 1.0,
            12.0,
            frame.palette.top.argb(0.32),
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
            22.0,
            true,
            RectF {
                X: x + 14.0,
                Y: y + 8.0,
                Width: 96.0,
                Height: 28.0,
            },
            0xfff5f7fa,
            StringAlignmentNear,
        );

        // Subtle top-right mode badge (silent visual vs sound)
        let mode_label = match self.effective_mode() {
            EffectiveMode::SilentVisual => "静音",
            EffectiveMode::Sound => "有声",
        };
        let badge_bg = match self.effective_mode() {
            EffectiveMode::SilentVisual => frame.palette.glow.argb(0.18),
            EffectiveMode::Sound => 0x16ffffff,
        };
        let badge_fg = match self.effective_mode() {
            EffectiveMode::SilentVisual => frame.palette.accent_text.argb(0.95),
            EffectiveMode::Sound => 0xff9aa1ad,
        };
        surface.fill_rounded_rect(x + w - 46.0, y + 12.0, 34.0, 18.0, 6.0, badge_bg);
        surface.text(
            mode_label,
            "Microsoft YaHei UI",
            10.0,
            false,
            RectF {
                X: x + w - 46.0,
                Y: y + 12.0,
                Width: 34.0,
                Height: 18.0,
            },
            badge_fg,
            true,
        );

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
            BedtimePhase::WindDown { remaining_secs } if frame.phase == WorkPhase::Work => {
                let mins = remaining_secs.div_ceil(60);
                format!("距就寝 {mins} 分")
            }
            _ => match frame.phase {
                WorkPhase::Work => "专注中".to_owned(),
                WorkPhase::Golden => {
                    let rem = LIMIT.saturating_sub(frame.worked);
                    if rem <= 60 {
                        format!("即将结束 · {:02}:{:02}", rem / 60, rem % 60)
                    } else {
                        format!("双倍 · 剩 {:02}:{:02}", rem / 60, rem % 60)
                    }
                }
                WorkPhase::Overdue1 | WorkPhase::Overdue2 | WorkPhase::Overdue3 => {
                    let over = frame.worked.saturating_sub(LIMIT);
                    format!("已超时 +{:02}:{:02}", over / 60, over % 60)
                }
            },
        };
        surface.radial_glow(x + 18.0, y + 44.5, 6.5, 6.5, frame.palette.glow, 0.55);
        surface.ellipse(x + 15.0, y + 41.5, 6.0, 6.0, frame.palette.mid.argb(1.0));
        surface.text_aligned(
            &status,
            "Microsoft YaHei UI",
            12.0,
            false,
            RectF {
                X: x + 26.0,
                Y: y + 36.0,
                Width: w - 38.0,
                Height: 18.0,
            },
            frame.palette.accent_text.argb(0.98),
            StringAlignmentNear,
        );

        // Row 3: Cycle dots + next rest (or bedtime/snooze summary) + score
        match self.bedtime.phase {
            BedtimePhase::PastBedtime { .. } => {
                let rem = self.snooze_remaining_secs(now());
                surface.text_aligned(
                    &format!("剩 {:02}:{:02}", rem / 60, rem % 60),
                    "Microsoft YaHei UI",
                    11.0,
                    false,
                    RectF {
                        X: x + 14.0,
                        Y: y + 57.0,
                        Width: 78.0,
                        Height: 18.0,
                    },
                    0xff9aa1ad,
                    StringAlignmentNear,
                );
            }
            BedtimePhase::LastCall { .. } => {
                surface.text_aligned(
                    &format!("就寝 {}", self.bedtime_config.format_time()),
                    "Microsoft YaHei UI",
                    11.0,
                    false,
                    RectF {
                        X: x + 14.0,
                        Y: y + 57.0,
                        Width: 78.0,
                        Height: 18.0,
                    },
                    0xff9aa1ad,
                    StringAlignmentNear,
                );
            }
            _ => {
                for dot in 0..3 {
                    let dx = x + 15.0 + dot as f32 * 9.0;
                    let dy = y + 63.0;
                    let lit = self.session.cycle >= dot;
                    surface.ellipse(
                        dx,
                        dy,
                        5.0,
                        5.0,
                        if lit { 0xe8ffffff } else { 0x32ffffff },
                    );
                }
                let mid_label = if self.bedtime.phase.is_winddown() && frame.phase != WorkPhase::Work {
                    format!("{} 睡", self.bedtime_config.format_time())
                } else if self.session.cycle == 2 {
                    "大休息".to_owned()
                } else {
                    "小休息".to_owned()
                };
                surface.text_aligned(
                    &mid_label,
                    "Microsoft YaHei UI",
                    11.0,
                    false,
                    RectF {
                        X: x + 46.0,
                        Y: y + 57.0,
                        Width: 54.0,
                        Height: 18.0,
                    },
                    0xff9aa1ad,
                    StringAlignmentNear,
                );
            }
        }
        surface.text_aligned(
            &format!("{} 分", self.session.score),
            "Microsoft YaHei UI",
            11.0,
            false,
            RectF {
                X: x + w - 68.0,
                Y: y + 57.0,
                Width: 54.0,
                Height: 18.0,
            },
            0xffc6ccd6,
            StringAlignmentFar,
        );

        // Compute smooth slide-in screen coordinates beside the capsule
        let slide = ((1.0 - frame.hover_t) * 6.0 * self.scale).round() as i32;
        let gap = (8.0 * self.scale).round() as i32;
        let pad_px = (HUD_PAD * self.scale).round() as i32;
        let cap_cx = self.position.x + self.capsule.width / 2;
        let cap_cy = self.position.y + self.capsule.height / 2;

        let (mut hx, mut hy) = match self.dock.edge {
            Edge::Right => (
                self.position.x - gap - self.hud_surface.width + pad_px + slide,
                cap_cy - self.hud_surface.height / 2,
            ),
            Edge::Left => (
                self.position.x + self.capsule.width + gap - pad_px - slide,
                cap_cy - self.hud_surface.height / 2,
            ),
            Edge::Top => (
                cap_cx - self.hud_surface.width / 2,
                self.position.y + self.capsule.height + gap - pad_px - slide,
            ),
            Edge::Bottom => (
                cap_cx - self.hud_surface.width / 2,
                self.position.y - gap - self.hud_surface.height + pad_px + slide,
            ),
        };
        hx = hx
            .min(self.work_area.right - self.hud_surface.width + pad_px)
            .max(self.work_area.left - pad_px);
        hy = hy
            .min(self.work_area.bottom - self.hud_surface.height + pad_px)
            .max(self.work_area.top - pad_px);

        let alpha = (frame.hover_t * 255.0).round().clamp(0.0, 255.0) as u8;
        surface.present_alpha(self.hud, hx, hy, alpha);
    }

    fn prepare_overlay(&mut self) {
        let width = self.desktop.right - self.desktop.left;
        let height = self.desktop.bottom - self.desktop.top;
        self.shade = Some(Surface::new(width, height, self.scale));
        unsafe {
            win(SetWindowPos(
                self.overlay,
                HWND_TOPMOST,
                self.desktop.left,
                self.desktop.top,
                width,
                height,
                SWP_NOACTIVATE,
            ));
        }
        if self.bedtime_curtain {
            self.draw_bedtime_curtain();
        } else if self.rest.is_some() {
            self.draw_overlay();
        }
    }

    fn begin_rest(&mut self) {
        self.hide_menu();
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        self.set_aura_visible(false);
        self.overlay_fade_out = None;
        self.overlay_alpha = 0.04;
        self.rest = Some((self.session.rest(self.worked()), now()));
        self.close_hover = false;
        self.prepare_overlay();
        unsafe {
            ShowWindow(self.overlay, SW_SHOW);
            SetForegroundWindow(self.overlay);
            SetFocus(self.overlay);
        }
        self.update_timer_cadence();
    }

    fn finish_rest(&mut self, natural: bool) {
        let (rest, _) = self.rest.take().unwrap();
        self.session.finish(&rest);
        // Keep current rendered overlay surface briefly for a silky fade-out
        self.overlay_fade_out = Some(OverlayFadeOut {
            alpha: self.overlay_alpha.max(0.05),
        });
        self.reset();
        if natural {
            self.refresh_audio_state(true);
            if self.effective_mode() == EffectiveMode::Sound {
                self.sound.send(SOUND_REST_DONE).unwrap();
            }
        }
        self.update_timer_cadence();
    }

    fn begin_bedtime_curtain(&mut self, play_sound: bool) {
        if self.bedtime_curtain || self.rest.is_some() {
            return;
        }
        self.hide_menu();
        self.hovered = false;
        self.anim.clear_hover();
        self.set_hud_visible(false);
        self.set_aura_visible(false);
        self.set_veil_visible(false);
        self.veil_alpha = 0.0;
        self.veil_presented_alpha = 0;
        self.overlay_fade_out = None;
        self.overlay_alpha = 0.04;
        self.bedtime_curtain = true;
        self.bedtime_startup_grace_until = None;
        self.curtain_open_ticks = now();
        self.snooze_hold_mouse = false;
        self.snooze_hold_key = false;
        self.snooze_hold_progress = 0.0;
        self.snooze_hover = false;
        self.prepare_overlay();
        unsafe {
            ShowWindow(self.overlay, SW_SHOW);
            SetForegroundWindow(self.overlay);
            SetFocus(self.overlay);
        }
        if play_sound {
            self.refresh_audio_state(true);
            if self.effective_mode() == EffectiveMode::Sound {
                self.sound.send(SOUND_BEDTIME_CURTAIN).unwrap();
            }
        }
        self.update_timer_cadence();
    }

    fn close_bedtime_curtain(&mut self) {
        if !self.bedtime_curtain {
            return;
        }
        self.bedtime_curtain = false;
        self.snooze_hold_mouse = false;
        self.snooze_hold_key = false;
        self.snooze_hold_progress = 0.0;
        self.snooze_hover = false;
        unsafe {
            if GetCapture() == self.overlay {
                ReleaseCapture();
            }
        }
        self.overlay_fade_out = Some(OverlayFadeOut {
            alpha: self.overlay_alpha.max(0.05),
        });
        self.update_timer_cadence();
    }

    fn commit_bedtime_snooze(&mut self) {
        let secs = snooze_duration_secs(self.bedtime_snooze_count);
        self.bedtime_snooze_duration = secs;
        self.bedtime_snooze_until = Some(now() + secs * 10_000_000);
        self.bedtime_snooze_count = self.bedtime_snooze_count.saturating_add(1);
        self.close_bedtime_curtain();
        self.anim
            .trigger_milestone(MILESTONE_BEDTIME_OVERDUE, self.effective_mode());
        self.render_work_frame(0.0);
        self.update_timer_cadence();
    }

    fn snooze_button_rect(width: f32, height: f32) -> (f32, f32, f32, f32) {
        let cx = width * 0.5;
        let cy = height * 0.48;
        let btn_w = 188.0;
        let btn_h = 44.0;
        (cx - btn_w * 0.5, cy + 162.0, btn_w, btn_h)
    }

    fn draw_bedtime_curtain(&self) {
        let Some(surface) = self.shade.as_ref() else {
            return;
        };
        let width = surface.width as f32 / surface.scale;
        let height = surface.height as f32 / surface.scale;
        let cx = width * 0.5;
        let cy = height * 0.48;

        // Deep serene starlight backdrop + gentle moonlit glow
        surface.clear(0xf2080714);
        let overdue_secs = match self.bedtime.phase {
            BedtimePhase::PastBedtime { overdue_secs } => overdue_secs,
            _ => 0,
        };
        let accent = if overdue_secs >= 15 * 60 {
            Palette::MIDNIGHT
        } else {
            Palette::TWILIGHT
        };
        surface.radial_glow(cx, cy - 28.0, 380.0, 290.0, accent.glow, 0.16);

        // Self-evident vector crescent moon above the clock
        surface.draw_crescent_moon(cx, cy - 134.0, 22.0);

        let line = |y, h| RectF {
            X: 11.0,
            Y: y,
            Width: width - 22.0,
            Height: h,
        };

        // Giant crisp local wall-clock time
        surface.text(
            &self.bedtime.clock.format_hm(),
            "Segoe UI",
            108.0,
            true,
            line(cy - 86.0, 132.0),
            0xfff6f4ff,
            true,
        );

        // Single honest status line
        let subtitle = if overdue_secs < 60 {
            "就寝时间".to_owned()
        } else {
            format!("已晚睡 {}", format_overdue_duration(overdue_secs))
        };
        surface.text(
            &subtitle,
            "Microsoft YaHei UI",
            18.0,
            false,
            line(cy + 56.0, 28.0),
            accent.accent_text.argb(0.95),
            true,
        );

        // Quiet today's score summary (only if earned today)
        if self.session.score > 0 {
            surface.text(
                &format!("今日积分 {}", self.session.score),
                "Microsoft YaHei UI",
                14.0,
                false,
                line(cy + 94.0, 22.0),
                0xff8e8ba6,
                true,
            );
        }

        // Hold-to-snooze pill button (frictioned 1.5s hold breaks autopilot dismissal)
        let (bx, by, bw, bh) = Self::snooze_button_rect(width, height);
        let radius = bh * 0.5;
        let hold_p = self.snooze_hold_progress.clamp(0.0, 1.0);
        let pill_bg = if self.snooze_hover || hold_p > 0.01 {
            0x28ffffff
        } else {
            0x16ffffff
        };
        surface.fill_rounded_rect(bx, by, bw, bh, radius, pill_bg);

        if hold_p > 0.004 {
            unsafe {
                let clip = surface.rounded_path(bx, by, bw, bh, radius);
                gdip(GdipSetClipPath(surface.graphics, clip, CombineModeReplace));
                surface.fill_linear_gradient_rect(
                    bx,
                    by,
                    bw * hold_p,
                    bh,
                    PointF { X: bx, Y: by },
                    PointF { X: bx + bw, Y: by },
                    &[
                        Palette::TWILIGHT.mid.argb(0.86),
                        Palette::MIDNIGHT.mid.argb(0.92),
                    ],
                    &[0.0, 1.0],
                );
                gdip(GdipResetClip(surface.graphics));
                GdipDeletePath(clip);
            }
        }

        let rim_alpha = if hold_p > 0.01 {
            0.85
        } else if self.snooze_hover {
            0.55
        } else {
            0.28
        };
        surface.stroke_rounded_rect(
            bx + 0.5,
            by + 0.5,
            bw - 1.0,
            bh - 1.0,
            radius,
            accent.top.argb(rim_alpha),
            1.1,
        );

        let next_mins = snooze_duration_secs(self.bedtime_snooze_count) / 60;
        let btn_label = format!("按住延后 {next_mins} 分钟");
        surface.text(
            &btn_label,
            "Microsoft YaHei UI",
            14.0,
            hold_p > 0.01,
            RectF {
                X: bx,
                Y: by,
                Width: bw,
                Height: bh,
            },
            if self.snooze_hover || hold_p > 0.01 {
                0xfff8f6ff
            } else {
                0xffd6d2e8
            },
            true,
        );

        let alpha = (ease_out_cubic(self.overlay_alpha) * 255.0)
            .round()
            .clamp(1.0, 255.0) as u8;
        surface.present_alpha(self.overlay, self.desktop.left, self.desktop.top, alpha);
    }

    fn draw_overlay(&self) {
        let (rest, start) = self.rest.as_ref().unwrap();
        let surface = self.shade.as_ref().unwrap();
        let elapsed_f = now().saturating_sub(*start) as f32 / 10_000_000.0;
        let remaining = rest.duration.saturating_sub(elapsed_f as u64);
        let progress = (1.0 - elapsed_f / rest.duration.max(1) as f32).clamp(0.0, 1.0);
        let width = surface.width as f32 / surface.scale;
        let height = surface.height as f32 / surface.scale;
        let cx = width * 0.5;
        let cy = height * 0.48;

        // Deep serene backdrop + subtle ambient spotlight
        surface.clear(0xea0a0c12);
        let is_double = rest.title.contains("双倍");
        let accent = if is_double {
            Palette::GOLD
        } else {
            Palette::BLUE
        };
        surface.radial_glow(cx, cy, 340.0, 260.0, accent.glow, 0.14);

        // Delicate circular progress ring framing the countdown
        let ring_r = 168.0;
        surface.stroke_ellipse(cx, cy - 12.0, ring_r, ring_r, 0x16ffffff, 2.5);
        if progress > 0.002 {
            surface.draw_arc(
                cx - ring_r,
                cy - 12.0 - ring_r,
                ring_r * 2.0,
                ring_r * 2.0,
                -90.0,
                360.0 * progress,
                accent.top.argb(0.72),
                3.0,
            );
        }

        let line = |y, h| RectF {
            X: 11.0,
            Y: y,
            Width: width - 22.0,
            Height: h,
        };
        surface.text(
            &format!("{:02}:{:02}", remaining / 60, remaining % 60),
            "Segoe UI",
            108.0,
            true,
            line(cy - 88.0, 136.0),
            0xfff8fafc,
            true,
        );
        surface.text(
            &rest.title,
            "Microsoft YaHei UI",
            18.0,
            false,
            line(cy + 48.0, 26.0),
            0xffd4dae4,
            true,
        );
        surface.text(
            &format!("+{}", rest.points),
            "Segoe UI",
            32.0,
            true,
            line(cy + 188.0, 40.0),
            0xffffd700,
            true,
        );
        surface.text(
            &format!("当前已有积分: {}", self.session.score),
            "Microsoft YaHei UI",
            15.0,
            false,
            line(cy + 236.0, 22.0),
            0xff9aa3b2,
            true,
        );

        let x = width - 62.0;
        surface.ellipse(
            x,
            22.0,
            40.0,
            40.0,
            if self.close_hover {
                0xb4c83232
            } else {
                0x18ffffff
            },
        );
        surface.stroke_ellipse(
            x + 20.0,
            42.0,
            20.0,
            20.0,
            if self.close_hover {
                0x60ffffff
            } else {
                0x24ffffff
            },
            1.0,
        );
        surface.text(
            "×",
            "Microsoft YaHei UI",
            22.0,
            false,
            RectF {
                X: x,
                Y: 21.0,
                Width: 40.0,
                Height: 40.0,
            },
            if self.close_hover {
                0xffffffff
            } else {
                0x80ffffff
            },
            true,
        );
        let alpha = (ease_out_cubic(self.overlay_alpha) * 255.0)
            .round()
            .clamp(1.0, 255.0) as u8;
        surface.present_alpha(self.overlay, self.desktop.left, self.desktop.top, alpha);
    }

    fn bedtime_stage_code(phase: BedtimePhase) -> u8 {
        match phase {
            BedtimePhase::Off | BedtimePhase::Daytime => 0,
            BedtimePhase::WindDown { .. } => 1,
            BedtimePhase::LastCall { .. } => 2,
            BedtimePhase::PastBedtime { .. } => 3,
        }
    }

    fn update_bedtime(&mut self, tick_now: u64, allow_auto_trigger: bool) {
        let snap = self.bedtime_config.evaluate(LocalClock::now());
        self.bedtime = snap;

        // Reset nightly state cleanly whenever a new evening cycle starts
        if self.bedtime_night_id != Some(snap.night_id) {
            self.bedtime_night_id = Some(snap.night_id);
            self.bedtime_snooze_until = None;
            self.bedtime_snooze_count = 0;
            self.bedtime_snooze_duration = FIRST_SNOOZE_SECS;
            self.bedtime_prev_stage = 0;
            if self.bedtime_curtain && !snap.phase.is_past() {
                self.close_bedtime_curtain();
            }
        }

        let stage = Self::bedtime_stage_code(snap.phase);

        if stage == 0 {
            self.bedtime_snooze_until = None;
            self.bedtime_startup_grace_until = None;
            if self.bedtime_curtain {
                self.close_bedtime_curtain();
            }
            self.bedtime_prev_stage = 0;
            return;
        }

        if stage < 3 {
            // Back before bedtime (e.g. user shifted bedtime later)
            self.bedtime_snooze_until = None;
            self.bedtime_startup_grace_until = None;
            if self.bedtime_curtain {
                self.close_bedtime_curtain();
            }
        }

        if allow_auto_trigger && !self.overlay_active() && self.popup.is_none() {
            if stage == 1 && self.bedtime_prev_stage < 1 {
                self.refresh_audio_state(true);
                let mode = self.effective_mode();
                if mode == EffectiveMode::Sound {
                    self.sound.send(SOUND_BEDTIME_WINDDOWN).unwrap();
                }
                self.anim.trigger_milestone(MILESTONE_BEDTIME_WINDDOWN, mode);
            } else if stage == 2 && self.bedtime_prev_stage < 2 {
                self.refresh_audio_state(true);
                let mode = self.effective_mode();
                if mode == EffectiveMode::Sound {
                    self.sound.send(SOUND_BEDTIME_LAST_CALL).unwrap();
                }
                self.anim
                    .trigger_milestone(MILESTONE_BEDTIME_LAST_CALL, mode);
            } else if stage == 3 {
                let grace_done = self
                    .bedtime_startup_grace_until
                    .is_none_or(|until| tick_now >= until);
                let snooze_done = self
                    .bedtime_snooze_until
                    .is_none_or(|until| tick_now >= until);
                if grace_done && snooze_done {
                    self.begin_bedtime_curtain(true);
                }
            }
        }

        self.bedtime_prev_stage = stage;
    }

    fn update_timer_cadence(&mut self) {
        let veil_target = if !self.overlay_active() {
            if let BedtimePhase::PastBedtime { overdue_secs } = self.bedtime.phase {
                veil_intensity(overdue_secs)
            } else {
                0.0
            }
        } else {
            0.0
        };
        let veil_animating = (self.veil_alpha - veil_target).abs() > 0.005;
        let overlay_animating = if self.overlay_active() {
            self.overlay_alpha < 1.0
                || self.snooze_hold_mouse
                || self.snooze_hold_key
                || self.snooze_hold_progress > 0.001
        } else {
            self.overlay_fade_out.is_some() || veil_animating
        };
        let high = if self.bedtime_curtain {
            overlay_animating
        } else if self.rest.is_some() {
            // Smooth ring + fade-in
            self.overlay_alpha < 1.0
        } else {
            self.anim.needs_high_fps_with_bedtime(
                self.worked(),
                self.hovered,
                overlay_animating,
                self.bedtime_visual(now()),
            )
        };
        self.set_timer_rate(high);
    }

    fn tick(&mut self) {
        let tick_now = now();
        let dt = (tick_now.saturating_sub(self.last_frame_tick) as f32 / 10_000_000.0)
            .clamp(0.001, 0.12);
        self.last_frame_tick = tick_now;

        self.update_bedtime(tick_now, true);

        // Handle smooth fade-out of the overlay after finishing rest or snoozing bedtime
        if let Some(mut fade) = self.overlay_fade_out {
            fade.alpha -= dt / 0.19;
            if fade.alpha <= 0.0 {
                self.overlay_fade_out = None;
                if !self.overlay_active() {
                    unsafe {
                        ShowWindow(self.overlay, SW_HIDE);
                    }
                    self.shade = None;
                }
            } else {
                self.overlay_fade_out = Some(fade);
                if let Some(surface) = self.shade.as_ref() {
                    let a = (fade.alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
                    surface.present_alpha(self.overlay, self.desktop.left, self.desktop.top, a);
                }
            }
        }

        self.update_veil(dt);

        if self.bedtime_curtain {
            if self.overlay_alpha < 1.0 {
                self.overlay_alpha = (self.overlay_alpha + dt / 0.36).min(1.0);
            }
            if self.snooze_hold_mouse || self.snooze_hold_key {
                self.snooze_hold_progress =
                    (self.snooze_hold_progress + dt / HOLD_CONFIRM_SECS).min(1.0);
                if self.snooze_hold_progress >= 1.0 {
                    self.commit_bedtime_snooze();
                    return;
                }
            } else if self.snooze_hold_progress > 0.0 {
                self.snooze_hold_progress = (self.snooze_hold_progress - dt / 0.22).max(0.0);
            }
            self.draw_bedtime_curtain();
            self.update_timer_cadence();
        } else if let Some((rest, start)) = self.rest.as_ref() {
            if self.overlay_alpha < 1.0 {
                self.overlay_alpha = (self.overlay_alpha + dt / 0.24).min(1.0);
            }
            if tick_now.saturating_sub(*start) >= rest.duration * 10_000_000 {
                self.finish_rest(true);
            } else {
                self.draw_overlay();
                self.update_timer_cadence();
            }
        } else {
            self.refresh_audio_state(false);
            let worked = self.worked();
            let suppress_eye_milestones = matches!(
                self.bedtime.phase,
                BedtimePhase::LastCall { .. } | BedtimePhase::PastBedtime { .. }
            );
            if !suppress_eye_milestones {
                for (index, threshold) in [
                    (MILESTONE_GOLDEN_ENTER, WORK - BONUS),
                    (MILESTONE_OPTIMAL, WORK),
                    (MILESTONE_GOLDEN_LAST_MIN, GOLDEN_FINALE_START),
                    (MILESTONE_GOLDEN_LAST_30S, GOLDEN_FINAL_30_START),
                    (MILESTONE_OVERDUE, LIMIT),
                ] {
                    if self.previous_work < threshold && worked >= threshold {
                        self.refresh_audio_state(true);
                        let mode = self.effective_mode();
                        if mode == EffectiveMode::Sound {
                            self.sound.send(index).unwrap();
                        }
                        self.anim.trigger_milestone(index, mode);
                    }
                }
            }
            self.previous_work = worked;
            self.render_work_frame(dt);
            self.update_timer_cadence();
        }
    }

    fn menu_layout_width(&self) -> f32 {
        self.capsule
            .menu_width(&format!("当前总积分  {}", self.session.score))
            .max(198.0)
    }

    fn menu_has_skip_row(&self) -> bool {
        self.bedtime_config.enabled && self.bedtime.in_evening_window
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

    fn show_menu(&mut self) -> Result<(), String> {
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

    fn hide_menu(&mut self) {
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

    fn event(&mut self, message: &MSG) -> Result<bool, String> {
        let window = message.hwnd;
        let x = (message.lParam as u16 as i16) as f32 / self.scale;
        let y = ((message.lParam >> 16) as u16 as i16) as f32 / self.scale;
        match message.message {
            WM_TIMER if window == self.monitor => self.tick(),
            LAYOUT if window == self.monitor && self.drag.is_none() => {
                self.hide_menu();
                self.layout();
            }
            CLOSE if window == self.overlay && self.bedtime_curtain => self.commit_bedtime_snooze(),
            CLOSE if window == self.overlay && self.rest.is_some() => self.finish_rest(false),
            CLOSE if window == self.menu => self.hide_menu(),
            WM_LBUTTONDOWN if window == self.monitor && !self.overlay_active() => {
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
            WM_MOUSEMOVE if window == self.monitor && self.drag.is_some() => {
                let (moved, origin, dx, dy) = {
                    let drag = self.drag.as_mut().unwrap();
                    let dx = message.pt.x - drag.start.x;
                    let dy = message.pt.y - drag.start.y;
                    unsafe {
                        let dpi = GetDpiForWindow(self.monitor);
                        drag.moved |= dx.abs() >= GetSystemMetricsForDpi(SM_CXDRAG, dpi)
                            || dy.abs() >= GetSystemMetricsForDpi(SM_CYDRAG, dpi);
                    }
                    (drag.moved, drag.origin, dx, dy)
                };
                if moved {
                    self.set_aura_visible(false);
                    self.position = POINT {
                        x: origin.x + dx,
                        y: origin.y + dy,
                    };
                    self.capsule
                        .present(self.monitor, self.position.x, self.position.y);
                }
            }
            WM_MOUSEMOVE
                if window == self.monitor
                    && self.drag.is_none()
                    && !self.overlay_active()
                    && self.popup.is_none() =>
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
            WM_MOUSELEAVE if window == self.monitor => {
                if self.hovered {
                    self.hovered = false;
                    self.update_timer_cadence();
                }
            }
            WM_LBUTTONUP if window == self.monitor && self.drag.is_some() => {
                let drag = self.drag.take().unwrap();
                unsafe {
                    if GetCapture() == self.monitor {
                        ReleaseCapture();
                    }
                }
                if drag.moved {
                    self.snap()?;
                } else if self.bedtime.phase.is_past() {
                    self.begin_bedtime_curtain(false);
                } else {
                    self.begin_rest();
                }
            }
            CANCEL_DRAG if window == self.monitor => {
                if let Some(drag) = self.drag.take() {
                    if drag.moved {
                        self.snap()?;
                    }
                }
            }
            WM_RBUTTONDOWN
                if window == self.monitor && !self.overlay_active() && self.drag.is_none() =>
            {
                self.show_menu()?
            }
            WM_LBUTTONUP if window == self.menu && self.popup.is_some() => {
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
            WM_LBUTTONDOWN if window == self.overlay && self.bedtime_curtain => {
                if let Some(surface) = self.shade.as_ref() {
                    let width = surface.width as f32 / self.scale;
                    let height = surface.height as f32 / self.scale;
                    let (bx, by, bw, bh) = Self::snooze_button_rect(width, height);
                    if (bx..bx + bw).contains(&x) && (by..by + bh).contains(&y) {
                        self.snooze_hold_mouse = true;
                        self.snooze_hover = true;
                        unsafe {
                            SetCapture(self.overlay);
                        }
                        self.update_timer_cadence();
                        self.draw_bedtime_curtain();
                    }
                }
            }
            WM_LBUTTONUP if window == self.overlay && self.bedtime_curtain => {
                if self.snooze_hold_mouse {
                    self.snooze_hold_mouse = false;
                    unsafe {
                        if GetCapture() == self.overlay {
                            ReleaseCapture();
                        }
                    }
                    self.update_timer_cadence();
                    self.draw_bedtime_curtain();
                }
            }
            CANCEL_DRAG if window == self.overlay && self.bedtime_curtain => {
                self.snooze_hold_mouse = false;
                self.update_timer_cadence();
            }
            BLUR if window == self.overlay && self.bedtime_curtain => {
                self.snooze_hold_mouse = false;
                self.snooze_hold_key = false;
                self.update_timer_cadence();
            }
            WM_LBUTTONUP if window == self.overlay && self.rest.is_some() => {
                let width = self.shade.as_ref().unwrap().width as f32 / self.scale;
                if (width - 62.0..width - 22.0).contains(&x) && (22.0..62.0).contains(&y) {
                    self.finish_rest(false);
                }
            }
            BLUR if window == self.menu && unsafe { GetForegroundWindow() } != self.menu => {
                self.hide_menu()
            }
            WM_MOUSEMOVE if window == self.menu && self.popup.is_some() => {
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
            WM_MOUSELEAVE if window == self.menu && self.popup.is_some() => {
                if self.hover_segment != -1 || self.hover_bedtime_seg != -1 || self.selected != -1 {
                    self.hover_segment = -1;
                    self.hover_bedtime_seg = -1;
                    self.selected = -1;
                    self.draw_menu();
                }
            }
            WM_MOUSEMOVE if window == self.overlay && self.bedtime_curtain => {
                if let Some(surface) = self.shade.as_ref() {
                    let width = surface.width as f32 / self.scale;
                    let height = surface.height as f32 / self.scale;
                    let (bx, by, bw, bh) = Self::snooze_button_rect(width, height);
                    let hover = (bx..bx + bw).contains(&x) && (by..by + bh).contains(&y);
                    if self.snooze_hold_mouse && !hover {
                        self.snooze_hold_mouse = false;
                        unsafe {
                            if GetCapture() == self.overlay {
                                ReleaseCapture();
                            }
                        }
                        self.update_timer_cadence();
                    }
                    unsafe {
                        SetCursor(LoadCursorW(
                            null_mut(),
                            if hover { IDC_HAND } else { IDC_ARROW },
                        ));
                        TrackMouseEvent(&mut TRACKMOUSEEVENT {
                            cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                            dwFlags: TME_LEAVE,
                            hwndTrack: window,
                            dwHoverTime: 0,
                        });
                    }
                    if self.snooze_hover != hover {
                        self.snooze_hover = hover;
                        self.draw_bedtime_curtain();
                    }
                }
            }
            WM_MOUSELEAVE if window == self.overlay && self.bedtime_curtain => {
                if !self.snooze_hold_mouse && self.snooze_hover {
                    self.snooze_hover = false;
                    self.draw_bedtime_curtain();
                }
            }
            WM_MOUSEMOVE if window == self.overlay && self.rest.is_some() => {
                let width = self.shade.as_ref().unwrap().width as f32 / self.scale;
                let hover =
                    (width - 62.0..width - 22.0).contains(&x) && (22.0..62.0).contains(&y);
                unsafe {
                    SetCursor(LoadCursorW(
                        null_mut(),
                        if hover { IDC_HAND } else { IDC_ARROW },
                    ));
                    TrackMouseEvent(&mut TRACKMOUSEEVENT {
                        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
                        dwFlags: TME_LEAVE,
                        hwndTrack: window,
                        dwHoverTime: 0,
                    });
                }
                if self.close_hover != hover {
                    self.close_hover = hover;
                    self.draw_overlay();
                }
            }
            WM_MOUSELEAVE if window == self.overlay && self.rest.is_some() => {
                self.close_hover = false;
                self.draw_overlay();
            }
            WM_KEYDOWN if window == self.menu && self.popup.is_some() => {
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
            WM_KEYDOWN
                if window == self.overlay
                    && self.bedtime_curtain
                    && message.wParam as u16 == VK_SPACE =>
            {
                let is_repeat = (message.lParam & (1 << 30)) != 0;
                let ready = now().saturating_sub(self.curtain_open_ticks) >= 3_000_000;
                if ready && (!is_repeat || self.snooze_hold_key) {
                    if !self.snooze_hold_key {
                        self.snooze_hold_key = true;
                        self.update_timer_cadence();
                    }
                }
            }
            WM_KEYUP
                if window == self.overlay
                    && self.bedtime_curtain
                    && message.wParam as u16 == VK_SPACE =>
            {
                if self.snooze_hold_key {
                    self.snooze_hold_key = false;
                    self.update_timer_cadence();
                }
            }
            WM_KEYDOWN
                if window == self.overlay
                    && self.rest.is_some()
                    && message.wParam as u16 == VK_SPACE =>
            {
                self.finish_rest(false);
            }
            _ => (),
        }
        Ok(true)
    }
}

// Window callbacks only enqueue work; application state has one owner in the message loop.
unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        match message {
            WM_CLOSE => {
                PostMessageW(window, CLOSE, 0, 0);
                0
            }
            WM_KILLFOCUS => {
                PostMessageW(window, BLUR, wparam, 0);
                0
            }
            WM_CAPTURECHANGED => {
                PostMessageW(window, CANCEL_DRAG, 0, 0);
                0
            }
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE | WM_DPICHANGED => {
                PostMessageW(window, LAYOUT, 0, 0);
                0
            }
            WM_PAINT => {
                ValidateRect(window, null());
                0
            }
            WM_ERASEBKGND => 1,
            WM_SYSCOMMAND
                if wparam as u32 & 0xfff0 == SC_MINIMIZE
                    || wparam as u32 & 0xfff0 == SC_MAXIMIZE =>
            {
                0
            }
            _ => DefWindowProcW(window, message, wparam, lparam),
        }
    }
}

fn window(title: *const u16, owner: HWND, tool: bool, click_through: bool) -> HWND {
    let mut style = WS_EX_LAYERED
        | WS_EX_TOPMOST
        | if tool {
            WS_EX_TOOLWINDOW
        } else {
            WS_EX_APPWINDOW
        };
    if click_through {
        style |= WS_EX_TRANSPARENT | WS_EX_NOACTIVATE;
    }
    let window = unsafe {
        CreateWindowExW(
            style,
            CLASS,
            title,
            WS_POPUP,
            0,
            0,
            1,
            1,
            owner,
            null_mut(),
            GetModuleHandleW(null()),
            null(),
        )
    };
    assert!(
        !window.is_null(),
        "CreateWindowExW: {}",
        std::io::Error::last_os_error()
    );
    window
}

pub fn run() -> Result<(), String> {
    unsafe {
        let mutex = CreateMutexW(null(), 0, w!("Local\\EyeGuard.Native"));
        if mutex.is_null() {
            return Err(std::io::Error::last_os_error().to_string());
        }
        if GetLastError() == ERROR_ALREADY_EXISTS {
            CloseHandle(mutex);
            return Ok(());
        }
        win(SetProcessDpiAwarenessContext(
            DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2,
        ));
        let mut gdiplus = 0;
        gdip(GdiplusStartup(
            &mut gdiplus,
            &GdiplusStartupInput {
                GdiplusVersion: 1,
                ..Default::default()
            },
            null_mut(),
        ));
        let icon = LoadIconW(GetModuleHandleW(null()), 1 as *const u16);
        assert!(
            !icon.is_null(),
            "LoadIconW: {}",
            std::io::Error::last_os_error()
        );
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(null()),
            hIcon: icon,
            lpszClassName: CLASS,
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..Default::default()
        };
        assert_ne!(
            RegisterClassW(&class),
            0,
            "RegisterClassW: {}",
            std::io::Error::last_os_error()
        );
        // Debug builds expose a taskbar window so desktop automation can inspect the narrow capsule.
        let monitor = window(w!("EyeGuard"), null_mut(), !cfg!(debug_assertions), false);
        let aura = window(w!("EyeGuard — 光效"), null_mut(), true, true);
        let veil = window(w!("EyeGuard — 夜幕"), null_mut(), true, true);
        let hud = window(w!("EyeGuard — 状态"), monitor, true, true);
        let overlay = window(w!("EyeGuard — 休息"), monitor, false, false);
        let menu = window(w!("EyeGuard — 菜单"), monitor, !cfg!(debug_assertions), false);
        let (sound, receiver) = mpsc::channel::<usize>();
        std::thread::spawn(move || {
            let tones: [&[(u32, u32)]; 9] = [
                &[(880, 150)],
                &[(880, 100), (1100, 100)],
                &[(1047, 85), (1319, 85), (1568, 120)],
                &[(1319, 75), (1568, 100)],
                &[(440, 300)],
                &[(1000, 400)],
                // Descending soft lullaby intervals for bedtime wind-down / last call / curtain
                &[(659, 120), (523, 180)],
                &[(659, 100), (587, 100), (523, 180)],
                &[(523, 130), (440, 130), (392, 240)],
            ];
            for kind in receiver {
                if let Some(seq) = tones.get(kind) {
                    for &(frequency, duration) in *seq {
                        Beep(frequency, duration);
                    }
                }
            }
        });
        let tick = now();
        let bedtime_config = BedtimeConfig::load();
        let bedtime = bedtime_config.evaluate(LocalClock::now());
        let bedtime_prev_stage = App::bedtime_stage_code(bedtime.phase);
        let bedtime_startup_grace_until = if bedtime.phase.is_past() {
            Some(tick + 3 * 10_000_000)
        } else {
            None
        };
        let mut app = App {
            monitor,
            aura,
            veil,
            hud,
            overlay,
            menu,
            capsule: Surface::new(14, 160, 1.0),
            aura_surface: Surface::new(1, 1, 1.0),
            veil_surface: None,
            hud_surface: Surface::new(1, 1, 1.0),
            shade: None,
            popup: None,
            home_position: POINT::default(),
            position: POINT::default(),
            work_area: RECT::default(),
            aura_rect: RECT::default(),
            dock: Dock::load()?,
            drag: None,
            desktop: RECT::default(),
            scale: 1.0,
            session: Session::default(),
            rest: None,
            bedtime_config,
            bedtime,
            bedtime_night_id: Some(bedtime.night_id),
            bedtime_prev_stage,
            bedtime_curtain: false,
            bedtime_snooze_until: None,
            bedtime_snooze_duration: FIRST_SNOOZE_SECS,
            bedtime_snooze_count: 0,
            bedtime_startup_grace_until,
            curtain_open_ticks: 0,
            snooze_hold_mouse: false,
            snooze_hold_key: false,
            snooze_hold_progress: 0.0,
            snooze_hover: false,
            veil_shown: false,
            veil_alpha: 0.0,
            veil_presented_alpha: 0,
            overlay_alpha: 0.0,
            overlay_fade_out: None,
            started: tick,
            last_frame_tick: tick,
            previous_work: 0,
            close_hover: false,
            hovered: false,
            aura_shown: false,
            hud_shown: false,
            high_fps: false,
            selected: -1,
            hover_segment: -1,
            hover_bedtime_seg: -1,
            startup_enabled: false,
            reminder_mode: ReminderMode::load(),
            system_muted: crate::audio::is_system_muted(),
            last_audio_check: tick,
            anim: Animator::new(),
            sound,
        };
        app.layout();
        ShowWindow(monitor, SW_SHOWNOACTIVATE);
        assert_ne!(SetTimer(monitor, 1, 1000, None), 0);
        app.update_timer_cadence();
        let result = (|| {
            let mut message = MSG::default();
            loop {
                let status = GetMessageW(&mut message, null_mut(), 0, 0);
                if status == -1 {
                    return Err(std::io::Error::last_os_error().to_string());
                }
                if status == 0 {
                    return Ok(());
                }
                match app.event(&message) {
                    Ok(false) => return Ok(()),
                    Ok(true) => (),
                    Err(error) => report_error(&error),
                }
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        })();
        KillTimer(monitor, 1);
        DestroyWindow(menu);
        DestroyWindow(overlay);
        DestroyWindow(hud);
        DestroyWindow(veil);
        DestroyWindow(aura);
        DestroyWindow(monitor);
        drop(app);
        GdiplusShutdown(gdiplus);
        CloseHandle(mutex);
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_icon_loads_at_all_supplied_sizes() {
        unsafe {
            for size in [16, 24, 32, 48, 64, 128, 256] {
                let icon = LoadImageW(
                    GetModuleHandleW(null()),
                    1 as *const u16,
                    IMAGE_ICON,
                    size,
                    size,
                    0,
                );
                assert!(!icon.is_null(), "Cannot load {size}px application icon");
                win(DestroyIcon(icon));
            }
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

    #[test]
    fn gdiplus_aesthetic_primitives_render_without_error() {
        unsafe {
            let mut token = 0;
            gdip(GdiplusStartup(
                &mut token,
                &GdiplusStartupInput {
                    GdiplusVersion: 1,
                    ..Default::default()
                },
                null_mut(),
            ));

            // Exercise all new Surface drawing helpers (gradients, radial glows, arcs, rounded rects, lines)
            let surface = Surface::new(220, 260, 1.5);
            surface.clear(0);
            surface.fill_rounded_rect(8.0, 8.0, 120.0, 80.0, 12.0, 0xea16181f);
            surface.stroke_rounded_rect(8.5, 8.5, 119.0, 79.0, 12.0, Palette::GOLD.top.argb(0.5), 1.0);
            surface.fill_linear_gradient_rect(
                10.0,
                10.0,
                14.0,
                160.0,
                PointF { X: 10.0, Y: 10.0 },
                PointF { X: 10.0, Y: 170.0 },
                &[
                    Palette::BLUE.top.argb(0.95),
                    Palette::BLUE.mid.argb(0.95),
                    Palette::BLUE.bottom.argb(0.95),
                ],
                &[0.0, 0.45, 1.0],
            );
            surface.radial_glow(80.0, 90.0, 60.0, 90.0, Palette::GOLD.glow, 0.6);
            surface.radial_glow(80.0, 90.0, 10.0, 10.0, Palette::RED.glow, 0.8);
            surface.fill_linear_gradient_rect(
                216.0,
                20.0,
                3.2,
                200.0,
                PointF { X: 216.0, Y: 20.0 },
                PointF { X: 216.0, Y: 220.0 },
                &[
                    Palette::AMBER.glow.argb(0.0),
                    Palette::AMBER.top.argb(0.8),
                    Palette::AMBER.meniscus.argb(0.95),
                    Palette::AMBER.top.argb(0.8),
                    Palette::AMBER.glow.argb(0.0),
                ],
                &[0.0, 0.06, 0.5, 0.94, 1.0],
            );
            surface.stroke_ellipse(80.0, 90.0, 50.0, 75.0, Palette::RED.glow.argb(0.5), 2.2);
            surface.draw_arc(20.0, 20.0, 100.0, 100.0, -90.0, 240.0, Palette::GOLD.top.argb(0.8), 3.0);
            surface.draw_crescent_moon(110.0, 120.0, 22.0);
            surface.line(12.0, 140.0, 18.0, 146.0, 0xff72d8ff, 1.6);
            surface.text_aligned(
                "18:42",
                "Segoe UI",
                22.0,
                true,
                RectF {
                    X: 12.0,
                    Y: 12.0,
                    Width: 96.0,
                    Height: 28.0,
                },
                0xffffffff,
                StringAlignmentNear,
            );
            gdip(GdipFlush(surface.graphics, FlushIntentionSync));
            drop(surface);

            // Verify capsule renders non-zero alpha on its outermost docked-edge pixels across DPI scales
            for scale in [1.0f32, 1.25, 1.5, 1.75, 2.0, 2.5] {
                let w = (14.0 * scale).round() as i32;
                let h = (160.0 * scale).round() as i32;
                let surface = Surface::new(w, h, scale);
                surface.clear(0);
                let path = surface.rounded_path(0.5, 0.5, 13.0, 159.0, 6.5);
                gdip(GdipSetClipPath(surface.graphics, path, CombineModeReplace));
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
                gdip(GdipResetClip(surface.graphics));
                let mut pen = null_mut();
                gdip(GdipCreatePen1(0x3cffffff, 1.0, UnitPixel, &mut pen));
                gdip(GdipDrawPath(surface.graphics, pen, path));
                GdipDeletePen(pen);
                GdipDeletePath(path);
                gdip(GdipFlush(surface.graphics, FlushIntentionSync));
                let mut left_px = 0u32;
                let mut right_px = 0u32;
                gdip(GdipBitmapGetPixel(surface.image, 0, h / 2, &mut left_px));
                gdip(GdipBitmapGetPixel(surface.image, w - 1, h / 2, &mut right_px));
                assert!(
                    (left_px >> 24) > 0 && (right_px >> 24) > 0,
                    "Vertical edge pixels must be hit-testable at scale={scale}: left=0x{left_px:08x}, right=0x{right_px:08x}"
                );
                drop(surface);

                // Horizontal dock (Top/Bottom) rotated transform
                let surface = Surface::new(h, w, scale);
                let mut matrix = null_mut();
                gdip(GdipCreateMatrix2(
                    0.0,
                    scale,
                    -scale,
                    0.0,
                    160.0 * scale,
                    0.0,
                    &mut matrix,
                ));
                gdip(GdipSetWorldTransform(surface.graphics, matrix));
                GdipDeleteMatrix(matrix);
                surface.clear(0);
                let path = surface.rounded_path(0.5, 0.5, 13.0, 159.0, 6.5);
                gdip(GdipSetClipPath(surface.graphics, path, CombineModeReplace));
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
                gdip(GdipResetClip(surface.graphics));
                let mut pen = null_mut();
                gdip(GdipCreatePen1(0x3cffffff, 1.0, UnitPixel, &mut pen));
                gdip(GdipDrawPath(surface.graphics, pen, path));
                GdipDeletePen(pen);
                GdipDeletePath(path);
                gdip(GdipFlush(surface.graphics, FlushIntentionSync));
                let mut top_px = 0u32;
                let mut bottom_px = 0u32;
                gdip(GdipBitmapGetPixel(surface.image, h / 2, 0, &mut top_px));
                gdip(GdipBitmapGetPixel(surface.image, h / 2, w - 1, &mut bottom_px));
                assert!(
                    (top_px >> 24) > 0 && (bottom_px >> 24) > 0,
                    "Horizontal edge pixels must be hit-testable at scale={scale}: top=0x{top_px:08x}, bottom=0x{bottom_px:08x}"
                );
                drop(surface);
            }

            GdiplusShutdown(token);
        }
        // Verify audio mute detection runs safely without panicking
        let _ = crate::audio::is_system_muted();
    }
}
