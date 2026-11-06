use crate::model::{BONUS, LIMIT, Rest, Session, WORK};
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
const RUN_KEY: *const u16 = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_NAME: *const u16 = w!("EyeGuard");
const SETTINGS_KEY: *const u16 = w!("Software\\EyeGuard");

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
        let travel = end - start - long;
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

fn autostart() -> Result<bool, String> {
    let mut bytes = 0;
    let status = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_NAME,
            RRF_RT_REG_SZ,
            null_mut(),
            null_mut(),
            &mut bytes,
        )
    };
    if status == ERROR_FILE_NOT_FOUND {
        return Ok(false);
    }
    registry_result(status)?;
    let mut value = vec![0u16; bytes as usize / 2];
    registry_result(unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            RUN_NAME,
            RRF_RT_REG_SZ,
            null_mut(),
            value.as_mut_ptr().cast(),
            &mut bytes,
        )
    })?;
    value.truncate(bytes as usize / 2);
    Ok(value == launch_command()?)
}

fn launch_command() -> Result<Vec<u16>, String> {
    Ok(wide(format!(
        "\"{}\"",
        std::env::current_exe()
            .map_err(|e| e.to_string())?
            .display()
    )))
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

fn set_autostart(enabled: bool) -> Result<(), String> {
    let mut key = null_mut();
    registry_result(unsafe {
        RegCreateKeyExW(
            HKEY_CURRENT_USER,
            RUN_KEY,
            0,
            null(),
            0,
            KEY_SET_VALUE,
            null(),
            &mut key,
            null_mut(),
        )
    })?;
    let result = if enabled {
        let command = launch_command()?;
        unsafe {
            RegSetValueExW(
                key,
                RUN_NAME,
                0,
                REG_SZ,
                command.as_ptr().cast(),
                (command.len() * 2) as u32,
            )
        }
    } else {
        unsafe { RegDeleteValueW(key, RUN_NAME) }
    };
    unsafe {
        RegCloseKey(key);
    }
    registry_result(result)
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
            if center {
                gdip(GdipSetStringFormatAlign(format, StringAlignmentCenter));
            }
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

    fn present(&self, window: HWND, x: i32, y: i32) {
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
                    SourceConstantAlpha: 255,
                    AlphaFormat: AC_SRC_ALPHA as u8,
                },
                ULW_ALPHA,
            ));
        }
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
            extent.cx as f32 / self.scale + 42.0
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
    overlay: HWND,
    menu: HWND,
    capsule: Surface,
    shade: Option<Surface>,
    popup: Option<Surface>,
    position: POINT,
    dock: Dock,
    drag: Option<Drag>,
    desktop: RECT,
    scale: f32,
    session: Session,
    rest: Option<(Rest, u64)>,
    started: u64,
    previous_work: u64,
    close_hover: bool,
    selected: i32,
    startup_enabled: bool,
    sound: mpsc::Sender<usize>,
}

impl App {
    fn layout(&mut self) {
        unsafe {
            let (info, scale) = monitor_at(self.dock.anchor);
            self.scale = scale;
            let rect = self.dock.rect(info.rcWork, scale);
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            self.position = POINT {
                x: rect.left,
                y: rect.top,
            };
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
            win(SetWindowPos(
                self.monitor,
                HWND_TOPMOST,
                self.position.x,
                self.position.y,
                width,
                height,
                SWP_NOACTIVATE,
            ));
            self.desktop = RECT {
                left: GetSystemMetrics(SM_XVIRTUALSCREEN),
                top: GetSystemMetrics(SM_YVIRTUALSCREEN),
                right: GetSystemMetrics(SM_XVIRTUALSCREEN) + GetSystemMetrics(SM_CXVIRTUALSCREEN),
                bottom: GetSystemMetrics(SM_YVIRTUALSCREEN) + GetSystemMetrics(SM_CYVIRTUALSCREEN),
            };
            if self.rest.is_some() {
                self.prepare_overlay();
            }
        }
        self.draw_capsule();
    }

    fn snap(&mut self) -> Result<(), String> {
        let center = POINT {
            x: self.position.x + self.capsule.width / 2,
            y: self.position.y + self.capsule.height / 2,
        };
        let (info, scale) = monitor_at(center);
        self.dock = Dock::snap(info.rcWork, scale, center);
        self.layout();
        self.dock.save()
    }

    fn reset_position(&mut self) -> Result<(), String> {
        self.dock = Dock::default();
        self.layout();
        self.dock.save()
    }

    fn worked(&self) -> u64 {
        (now() - self.started) / 10_000_000
    }

    fn reset(&mut self) {
        self.started = now();
        self.previous_work = 0;
        self.draw_capsule();
    }

    fn draw_capsule(&self) {
        let surface = &self.capsule;
        surface.clear(0);
        unsafe {
            let mut path = null_mut();
            gdip(GdipCreatePath(FillModeAlternate, &mut path));
            for (x, y, start) in [
                (0.0, 0.0, 180.0),
                (0.0, 0.0, 270.0),
                (0.0, 146.0, 0.0),
                (0.0, 146.0, 90.0),
            ] {
                gdip(GdipAddPathArc(path, x, y, 14.0, 14.0, start, 90.0));
            }
            gdip(GdipClosePathFigure(path));
            let brush = surface.brush(0x3c141414);
            gdip(GdipFillPath(surface.graphics, brush, path));
            GdipDeleteBrush(brush);
            let mut pen = null_mut();
            gdip(GdipCreatePen1(0x32ffffff, 1.0, UnitPixel, &mut pen));
            gdip(GdipDrawPath(surface.graphics, pen, path));
            GdipDeletePen(pen);
            gdip(GdipSetClipPath(surface.graphics, path, CombineModeReplace));
            let worked = self.worked();
            let height = 160.0 * (worked as f32 / LIMIT as f32).min(1.0);
            let color = if worked > LIMIT {
                0xf0ff453a
            } else if worked.abs_diff(WORK) <= BONUS {
                0xf0ffd700
            } else {
                0xf000bfff
            };
            surface.rect(0.0, 160.0 - height, 14.0, height, color);
            gdip(GdipResetClip(surface.graphics));
            GdipDeletePath(path);
        }
        for dot in 0..3 {
            surface.ellipse(
                5.0,
                146.0 - dot as f32 * 12.0,
                4.0,
                4.0,
                if self.session.cycle >= dot {
                    0xffffffff
                } else {
                    0x64000000
                },
            );
        }
        surface.present(self.monitor, self.position.x, self.position.y);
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
        self.draw_overlay();
    }

    fn begin_rest(&mut self) {
        self.hide_menu();
        self.rest = Some((self.session.rest(self.worked()), now()));
        self.close_hover = false;
        self.prepare_overlay();
        unsafe {
            ShowWindow(self.overlay, SW_SHOW);
            SetForegroundWindow(self.overlay);
            SetFocus(self.overlay);
        }
    }

    fn finish_rest(&mut self, natural: bool) {
        let (rest, _) = self.rest.take().unwrap();
        self.session.finish(&rest);
        unsafe {
            ShowWindow(self.overlay, SW_HIDE);
        }
        self.shade = None;
        self.reset();
        if natural {
            self.sound.send(3).unwrap();
        }
    }

    fn draw_overlay(&self) {
        let (rest, start) = self.rest.as_ref().unwrap();
        let surface = self.shade.as_ref().unwrap();
        let remaining = rest.duration.saturating_sub((now() - start) / 10_000_000);
        let width = surface.width as f32 / surface.scale;
        let height = surface.height as f32 / surface.scale;
        surface.clear(0xeb000000);
        let top = (height - 299.0) / 2.0;
        let line = |y, height| RectF {
            X: 11.0,
            Y: y,
            Width: width - 22.0,
            Height: height,
        };
        surface.text(
            &format!("{:02}:{:02}", remaining / 60, remaining % 60),
            "Segoe UI",
            120.0,
            true,
            line(top + 6.0, 160.0),
            0xffffffff,
            true,
        );
        surface.text(
            &rest.title,
            "Microsoft YaHei",
            19.0,
            false,
            line(top + 166.0, 26.0),
            0xffdddddd,
            true,
        );
        surface.text(
            &format!("+{}", rest.points),
            "Microsoft YaHei",
            32.0,
            true,
            line(top + 208.0, 43.0),
            0xffffd700,
            true,
        );
        surface.text(
            &format!("当前已有积分: {}", self.session.score),
            "Microsoft YaHei",
            16.0,
            false,
            line(top + 277.0, 22.0),
            0xffbbbbbb,
            true,
        );
        let x = width - 60.0;
        surface.ellipse(
            x,
            20.0,
            40.0,
            40.0,
            if self.close_hover {
                0xb4c83232
            } else {
                0x14ffffff
            },
        );
        surface.text(
            "×",
            "Microsoft YaHei UI",
            24.0,
            false,
            RectF {
                X: x,
                Y: 20.0,
                Width: 40.0,
                Height: 40.0,
            },
            if self.close_hover {
                0xffffffff
            } else {
                0x64ffffff
            },
            true,
        );
        surface.present(self.overlay, self.desktop.left, self.desktop.top);
    }

    fn tick(&mut self) {
        if let Some((rest, start)) = self.rest.as_ref() {
            if now() - start >= rest.duration * 10_000_000 {
                self.finish_rest(true);
            } else {
                self.draw_overlay();
            }
        } else {
            let worked = self.worked();
            for (index, threshold) in [WORK - BONUS, WORK, LIMIT].into_iter().enumerate() {
                if self.previous_work < threshold && worked >= threshold {
                    self.sound.send(index).unwrap();
                }
            }
            self.previous_work = worked;
            self.draw_capsule();
        }
    }

    fn show_menu(&mut self) -> Result<(), String> {
        self.startup_enabled = autostart()?;
        self.selected = -1;
        let width = self
            .capsule
            .menu_width(&format!("当前总积分: {}", self.session.score))
            .max(122.0);
        self.popup = Some(Surface::new(
            (width * self.scale).round() as i32,
            (135.0 * self.scale).round() as i32,
            self.scale,
        ));
        let mut point = POINT::default();
        unsafe {
            win(GetCursorPos(&mut point));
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
        surface.clear(0xff444444);
        surface.rect(1.0, 1.0, width - 2.0, 133.0, 0xff2b2b2b);
        surface.rect(1.0, 27.0, width - 2.0, 3.0, 0xff444444);
        for (index, (text, y)) in [
            (format!("当前总积分: {}", self.session.score), 1.0),
            ("重置计时".to_owned(), 30.0),
            ("重置位置".to_owned(), 56.0),
            ("开机自启动".to_owned(), 82.0),
            ("退出".to_owned(), 108.0),
        ]
        .into_iter()
        .enumerate()
        {
            if self.selected == index as i32 && index != 0 {
                surface.rect(1.0, y, width - 2.0, 26.0, 0xff444444);
            }
            surface.text(
                &text,
                "Microsoft YaHei UI",
                13.0,
                false,
                RectF {
                    X: 18.0,
                    Y: y,
                    Width: width - 20.0,
                    Height: 26.0,
                },
                0xffdddddd,
                false,
            );
        }
        if self.startup_enabled {
            surface.text(
                "✓",
                "Segoe UI",
                13.0,
                false,
                RectF {
                    X: 0.0,
                    Y: 82.0,
                    Width: 20.0,
                    Height: 26.0,
                },
                0xffdddddd,
                true,
            );
        }
        let mut rect = RECT::default();
        unsafe {
            win(GetWindowRect(self.menu, &mut rect));
        }
        surface.present(self.menu, rect.left, rect.top);
    }

    fn menu_item(&self, y: f32) -> i32 {
        if (30.0..134.0).contains(&y) {
            ((y - 30.0) / 26.0) as i32 + 1
        } else {
            -1
        }
    }

    fn activate_menu(&mut self, item: i32) -> Result<bool, String> {
        self.hide_menu();
        match item {
            1 => self.reset(),
            2 => self.reset_position()?,
            3 => set_autostart(!self.startup_enabled)?,
            4 => return Ok(false),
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
            CLOSE if window == self.overlay && self.rest.is_some() => self.finish_rest(false),
            CLOSE if window == self.menu => self.hide_menu(),
            WM_LBUTTONDOWN if window == self.monitor && self.rest.is_none() => {
                self.hide_menu();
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
                let drag = self.drag.as_mut().unwrap();
                let dx = message.pt.x - drag.start.x;
                let dy = message.pt.y - drag.start.y;
                unsafe {
                    let dpi = GetDpiForWindow(self.monitor);
                    drag.moved |= dx.abs() >= GetSystemMetricsForDpi(SM_CXDRAG, dpi)
                        || dy.abs() >= GetSystemMetricsForDpi(SM_CYDRAG, dpi);
                }
                if drag.moved {
                    self.position = POINT {
                        x: drag.origin.x + dx,
                        y: drag.origin.y + dy,
                    };
                    self.capsule
                        .present(self.monitor, self.position.x, self.position.y);
                }
            }
            WM_LBUTTONUP if window == self.monitor && self.drag.is_some() => {
                let drag = self.drag.take().unwrap();
                unsafe {
                    win(ReleaseCapture());
                }
                if drag.moved {
                    self.snap()?;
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
            WM_RBUTTONDOWN if window == self.monitor && self.rest.is_none() => self.show_menu()?,
            WM_LBUTTONUP if window == self.menu && self.popup.is_some() => {
                let item = self.menu_item(y);
                if item > 0 {
                    return self.activate_menu(item);
                }
            }
            WM_LBUTTONUP if window == self.overlay && self.rest.is_some() => {
                let width = self.shade.as_ref().unwrap().width as f32 / self.scale;
                if (width - 60.0..width - 20.0).contains(&x) && (20.0..60.0).contains(&y) {
                    self.finish_rest(false);
                }
            }
            BLUR if window == self.menu && unsafe { GetForegroundWindow() } != self.menu => {
                self.hide_menu()
            }
            WM_MOUSEMOVE if window == self.menu && self.popup.is_some() => {
                let item = self.menu_item(y);
                if self.selected != item {
                    self.selected = item;
                    self.draw_menu();
                }
            }
            WM_MOUSEMOVE if window == self.overlay && self.rest.is_some() => {
                let width = self.shade.as_ref().unwrap().width as f32 / self.scale;
                let hover = (width - 60.0..width - 20.0).contains(&x) && (20.0..60.0).contains(&y);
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
                match message.wParam as u16 {
                    VK_ESCAPE => self.hide_menu(),
                    VK_DOWN => {
                        self.selected = if self.selected >= 4 {
                            1
                        } else {
                            self.selected.max(0) + 1
                        };
                        self.draw_menu();
                    }
                    VK_UP => {
                        self.selected = if self.selected <= 1 {
                            4
                        } else {
                            self.selected - 1
                        };
                        self.draw_menu();
                    }
                    VK_RETURN | VK_SPACE if self.selected > 0 => {
                        return self.activate_menu(self.selected);
                    }
                    _ => (),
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

fn window(title: *const u16, owner: HWND, tool: bool) -> HWND {
    let style = WS_EX_LAYERED
        | WS_EX_TOPMOST
        | if tool {
            WS_EX_TOOLWINDOW
        } else {
            WS_EX_APPWINDOW
        };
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
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: GetModuleHandleW(null()),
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
        let monitor = window(w!("EyeGuard"), null_mut(), !cfg!(debug_assertions));
        let overlay = window(w!("EyeGuard — 休息"), monitor, false);
        let menu = window(w!("EyeGuard — 菜单"), monitor, !cfg!(debug_assertions));
        let (sound, receiver) = mpsc::channel::<usize>();
        std::thread::spawn(move || {
            let tones: [&[(u32, u32)]; 4] = [
                &[(880, 150)],
                &[(880, 100), (1100, 100)],
                &[(440, 300)],
                &[(1000, 400)],
            ];
            for kind in receiver {
                for &(frequency, duration) in tones[kind] {
                    Beep(frequency, duration);
                }
            }
        });
        let mut app = App {
            monitor,
            overlay,
            menu,
            capsule: Surface::new(14, 160, 1.0),
            shade: None,
            popup: None,
            position: POINT::default(),
            dock: Dock::load()?,
            drag: None,
            desktop: RECT::default(),
            scale: 1.0,
            session: Session::default(),
            rest: None,
            started: now(),
            previous_work: 0,
            close_hover: false,
            selected: -1,
            startup_enabled: false,
            sound,
        };
        app.layout();
        ShowWindow(monitor, SW_SHOWNOACTIVATE);
        assert_ne!(SetTimer(monitor, 1, 1000, None), 0);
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
        assert!(
            corner.left >= 0 && corner.top >= 0 && corner.right <= 3200 && corner.bottom <= 1904
        );
    }
}
