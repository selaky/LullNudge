use super::{wide, win};
use crate::anim::Palette;
use std::result::Result::Ok;
use std::{mem::size_of, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::{HWND, POINT, SIZE},
    Graphics::{Gdi::*, GdiPlus::*},
    UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow},
};

fn gdip(status: Status) {
    assert_eq!(status, 0, "GDI+ status {status}");
}
pub(super) struct GdiPlus(usize);

impl GdiPlus {
    pub(super) fn start() -> Result<Self, String> {
        let mut token = 0;
        check_gdip(unsafe {
            GdiplusStartup(
                &mut token,
                &GdiplusStartupInput {
                    GdiplusVersion: 1,
                    ..Default::default()
                },
                null_mut(),
            )
        })?;
        Ok(Self(token))
    }
}

impl Drop for GdiPlus {
    fn drop(&mut self) {
        unsafe { GdiplusShutdown(self.0) }
    }
}

fn check_gdip(status: Status) -> Result<(), String> {
    if status == 0 {
        Ok(())
    } else {
        Err(format!("GDI+ status {status}"))
    }
}

fn handle_error(operation: &str) -> String {
    format!("{operation}: {}", std::io::Error::last_os_error())
}

unsafe extern "system" fn delete_brush<T>(brush: *mut T) -> Status {
    unsafe { GdipDeleteBrush(brush.cast()) }
}

struct GdipResource<T> {
    ptr: *mut T,
    destroy: unsafe extern "system" fn(*mut T) -> Status,
}

impl<T> GdipResource<T> {
    fn try_create(
        create: impl FnOnce(*mut *mut T) -> Status,
        destroy: unsafe extern "system" fn(*mut T) -> Status,
    ) -> Result<Self, Status> {
        let mut ptr = null_mut();
        let status = create(&mut ptr);
        if status == 0 {
            Ok(Self { ptr, destroy })
        } else {
            Err(status)
        }
    }

    fn create(
        create: impl FnOnce(*mut *mut T) -> Status,
        destroy: unsafe extern "system" fn(*mut T) -> Status,
    ) -> Self {
        Self::try_create(create, destroy).unwrap_or_else(|status| panic!("GDI+ status {status}"))
    }
}

impl<T> Drop for GdipResource<T> {
    fn drop(&mut self) {
        unsafe { (self.destroy)(self.ptr) };
    }
}

pub(super) struct Path(GdipResource<GpPath>);

impl Path {
    fn new() -> Self {
        Self(GdipResource::create(
            |out| unsafe { GdipCreatePath(FillModeAlternate, out) },
            GdipDeletePath,
        ))
    }

    fn ptr(&self) -> *mut GpPath {
        self.0.ptr
    }
}

#[cfg(test)]
mod audit;
#[cfg(test)]
pub(super) use audit::TextAudit;

pub(super) struct Surface {
    #[cfg(test)]
    pixels: *mut u32,
    #[cfg(test)]
    audit: std::cell::RefCell<Option<Vec<TextAudit>>>,
    dc: HDC,
    bitmap: HBITMAP,
    previous: HGDIOBJ,
    image: *mut GpBitmap,
    graphics: *mut GpGraphics,
    pub(super) width: i32,
    pub(super) height: i32,
}

impl Surface {
    pub(super) fn new(width: i32, height: i32, scale: f32) -> Self {
        Self::try_new(width, height, scale).unwrap_or_else(|error| panic!("{error}"))
    }

    pub(super) fn try_new(width: i32, height: i32, scale: f32) -> Result<Self, String> {
        let width = width.max(1);
        let height = height.max(1);
        let mut surface = Self {
            #[cfg(test)]
            pixels: null_mut(),
            #[cfg(test)]
            audit: Default::default(),
            dc: null_mut(),
            bitmap: null_mut(),
            previous: null_mut(),
            image: null_mut(),
            graphics: null_mut(),
            width,
            height,
        };
        unsafe {
            surface.dc = CreateCompatibleDC(null_mut());
            if surface.dc.is_null() {
                return Err(handle_error("CreateCompatibleDC"));
            }
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: width,
                    biHeight: -height,
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut pixels = null_mut();
            surface.bitmap = CreateDIBSection(
                surface.dc,
                &info,
                DIB_RGB_COLORS,
                &mut pixels,
                null_mut(),
                0,
            );
            if surface.bitmap.is_null() {
                return Err(handle_error("CreateDIBSection"));
            }
            #[cfg(test)]
            {
                surface.pixels = pixels.cast();
            }
            surface.previous = SelectObject(surface.dc, surface.bitmap);
            if surface.previous.is_null() {
                return Err(handle_error("SelectObject"));
            }

            check_gdip(GdipCreateBitmapFromScan0(
                width,
                height,
                width * 4,
                0x000e200b,
                pixels.cast(),
                &mut surface.image,
            ))?;
            check_gdip(GdipGetImageGraphicsContext(
                surface.image.cast(),
                &mut surface.graphics,
            ))?;
            check_gdip(GdipSetSmoothingMode(
                surface.graphics,
                SmoothingModeAntiAlias,
            ))?;
            check_gdip(GdipSetPixelOffsetMode(
                surface.graphics,
                PixelOffsetModeHalf,
            ))?;
            check_gdip(GdipSetTextRenderingHint(
                surface.graphics,
                TextRenderingHintAntiAliasGridFit,
            ))?;
            // Counteract GDI+ linear-space stroke thinning for light text on dark glass
            // without introducing ClearType color fringes on layered windows.
            check_gdip(GdipSetTextContrast(surface.graphics, 0))?;
            check_gdip(GdipScaleWorldTransform(
                surface.graphics,
                scale,
                scale,
                MatrixOrderPrepend,
            ))?;
        }
        Ok(surface)
    }

    #[cfg(test)]
    pub(super) fn enable_text_audit(&self) {
        self.audit.replace(Some(Vec::new()));
    }

    #[cfg(test)]
    pub(super) fn take_text_audit(&self) -> Vec<TextAudit> {
        self.audit.take().expect("text audit not enabled")
    }

    pub(super) fn set_transform(&self, [m11, m12, m21, m22, dx, dy]: [f32; 6]) {
        unsafe {
            let matrix = GdipResource::create(
                |out| GdipCreateMatrix2(m11, m12, m21, m22, dx, dy, out),
                GdipDeleteMatrix,
            );
            gdip(GdipSetWorldTransform(self.graphics, matrix.ptr));
        }
    }

    pub(super) fn clip_path(&self, path: &Path) {
        unsafe {
            gdip(GdipSetClipPath(
                self.graphics,
                path.ptr(),
                CombineModeReplace,
            ))
        }
    }

    pub(super) fn intersect_clip_path(&self, path: &Path) {
        unsafe {
            gdip(GdipSetClipPath(
                self.graphics,
                path.ptr(),
                CombineModeIntersect,
            ))
        }
    }

    pub(super) fn save_graphics(&self) -> u32 {
        let mut state = 0;
        unsafe {
            gdip(GdipSaveGraphics(self.graphics, &mut state));
        }
        state
    }

    pub(super) fn restore_graphics(&self, state: u32) {
        unsafe {
            gdip(GdipRestoreGraphics(self.graphics, state));
        }
    }

    pub(super) fn clip_rect(&self, x: f32, y: f32, w: f32, h: f32) {
        unsafe {
            gdip(GdipSetClipRect(
                self.graphics,
                x,
                y,
                w,
                h,
                CombineModeReplace,
            ))
        }
    }

    pub(super) fn reset_clip(&self) {
        unsafe { gdip(GdipResetClip(self.graphics)) }
    }

    pub(super) fn stroke_path(&self, path: &Path, color: u32, stroke: f32) {
        unsafe {
            let pen = Self::pen(color, stroke);
            gdip(GdipDrawPath(self.graphics, pen.ptr, path.ptr()));
        }
    }

    pub(super) fn clear(&self, color: u32) {
        unsafe {
            gdip(GdipGraphicsClear(self.graphics, color));
        }
    }

    fn brush(color: u32) -> GdipResource<GpSolidFill> {
        GdipResource::create(
            |out| unsafe { GdipCreateSolidFill(color, out) },
            delete_brush,
        )
    }

    fn pen(color: u32, width: f32) -> GdipResource<GpPen> {
        GdipResource::create(
            |out| unsafe { GdipCreatePen1(color, width, UnitPixel, out) },
            GdipDeletePen,
        )
    }

    pub(super) fn rect(&self, x: f32, y: f32, width: f32, height: f32, color: u32) {
        unsafe {
            let brush = Self::brush(color);
            gdip(GdipFillRectangle(
                self.graphics,
                brush.ptr.cast(),
                x,
                y,
                width,
                height,
            ));
        }
    }

    pub(super) fn ellipse(&self, x: f32, y: f32, width: f32, height: f32, color: u32) {
        unsafe {
            let brush = Self::brush(color);
            gdip(GdipFillEllipse(
                self.graphics,
                brush.ptr.cast(),
                x,
                y,
                width,
                height,
            ));
        }
    }

    pub(super) fn rounded_path(&self, x: f32, y: f32, w: f32, h: f32, radius: f32) -> Path {
        let r = radius.min(w * 0.5).min(h * 0.5).max(0.5);
        let d = r * 2.0;
        unsafe {
            let path = Path::new();
            gdip(GdipAddPathArc(path.ptr(), x, y, d, d, 180.0, 90.0));
            gdip(GdipAddPathArc(path.ptr(), x + w - d, y, d, d, 270.0, 90.0));
            gdip(GdipAddPathArc(
                path.ptr(),
                x + w - d,
                y + h - d,
                d,
                d,
                0.0,
                90.0,
            ));
            gdip(GdipAddPathArc(path.ptr(), x, y + h - d, d, d, 90.0, 90.0));
            gdip(GdipClosePathFigure(path.ptr()));
            path
        }
    }

    pub(super) fn fill_rounded_rect(
        &self,
        x: f32,
        y: f32,
        w: f32,
        h: f32,
        radius: f32,
        color: u32,
    ) {
        unsafe {
            let path = self.rounded_path(x, y, w, h, radius);
            let brush = Self::brush(color);
            gdip(GdipFillPath(self.graphics, brush.ptr.cast(), path.ptr()));
        }
    }

    pub(super) fn stroke_rounded_rect(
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
            let pen = Self::pen(color, stroke);
            gdip(GdipDrawPath(self.graphics, pen.ptr, path.ptr()));
        }
    }

    pub(super) fn fill_linear_gradient_rect(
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
        // GdipSetLinePresetBlend uses one count for both input arrays.
        if colors.len() > 2 && colors.len() != positions.len() {
            return;
        }
        unsafe {
            let brush = GdipResource::create(
                |out| {
                    GdipCreateLineBrush(
                        &p1,
                        &p2,
                        colors[0],
                        colors[colors.len() - 1],
                        WrapModeTileFlipXY,
                        out,
                    )
                },
                delete_brush,
            );
            if colors.len() > 2 {
                gdip(GdipSetLinePresetBlend(
                    brush.ptr,
                    colors.as_ptr(),
                    positions.as_ptr(),
                    colors.len() as i32,
                ));
            }
            gdip(GdipFillRectangle(
                self.graphics,
                brush.ptr.cast(),
                x,
                y,
                w,
                h,
            ));
        }
    }

    /// Draws a smooth Gaussian-like radial bloom using GDI+ PathGradient (no dark fringes).
    pub(super) fn radial_glow(
        &self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        rgb: crate::anim::Rgb,
        alpha: f32,
    ) {
        if rx <= 1.0 || ry <= 1.0 || alpha <= 0.004 {
            return;
        }
        unsafe {
            let path = Path::new();
            gdip(GdipAddPathEllipse(
                path.ptr(),
                cx - rx,
                cy - ry,
                rx * 2.0,
                ry * 2.0,
            ));
            let brush = GdipResource::create(
                |out| GdipCreatePathGradientFromPath(path.ptr(), out),
                delete_brush,
            );
            let colors = [
                rgb.argb(0.0),
                rgb.argb(alpha * 0.14),
                rgb.argb(alpha * 0.48),
                rgb.argb(alpha),
            ];
            let positions = [0.0f32, 0.36, 0.72, 1.0];
            gdip(GdipSetPathGradientPresetBlend(
                brush.ptr,
                colors.as_ptr(),
                positions.as_ptr(),
                colors.len() as i32,
            ));
            gdip(GdipFillPath(self.graphics, brush.ptr.cast(), path.ptr()));
        }
    }

    pub(super) fn stroke_ellipse(
        &self,
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        color: u32,
        width: f32,
    ) {
        if rx <= 1.0 || ry <= 1.0 {
            return;
        }
        unsafe {
            let pen = Self::pen(color, width);
            gdip(GdipDrawEllipse(
                self.graphics,
                pen.ptr,
                cx - rx,
                cy - ry,
                rx * 2.0,
                ry * 2.0,
            ));
        }
    }

    pub(super) fn draw_arc(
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
            let pen = Self::pen(color, stroke);
            gdip(GdipSetPenStartCap(pen.ptr, LineCapRound));
            gdip(GdipSetPenEndCap(pen.ptr, LineCapRound));
            gdip(GdipDrawArc(
                self.graphics,
                pen.ptr,
                x,
                y,
                w,
                h,
                start_angle,
                sweep_angle,
            ));
        }
    }

    pub(super) fn line(&self, x1: f32, y1: f32, x2: f32, y2: f32, color: u32, stroke: f32) {
        unsafe {
            let pen = Self::pen(color, stroke);
            gdip(GdipSetPenStartCap(pen.ptr, LineCapRound));
            gdip(GdipSetPenEndCap(pen.ptr, LineCapRound));
            gdip(GdipDrawLine(self.graphics, pen.ptr, x1, y1, x2, y2));
        }
    }

    /// Draws an anti-aliased luminous crescent moon using GDI+ path exclusion.
    pub(super) fn draw_crescent_moon(&self, cx: f32, cy: f32, radius: f32) {
        self.radial_glow(
            cx,
            cy,
            radius * 2.6,
            radius * 2.6,
            Palette::TWILIGHT.glow,
            0.24,
        );
        unsafe {
            let outer = Path::new();
            gdip(GdipAddPathEllipse(
                outer.ptr(),
                cx - radius,
                cy - radius,
                radius * 2.0,
                radius * 2.0,
            ));

            let cut_r = radius * 0.90;
            let cut_cx = cx + radius * 0.44;
            let cut_cy = cy - radius * 0.24;
            let cutout = Path::new();
            gdip(GdipAddPathEllipse(
                cutout.ptr(),
                cut_cx - cut_r,
                cut_cy - cut_r,
                cut_r * 2.0,
                cut_r * 2.0,
            ));

            gdip(GdipSetClipPath(
                self.graphics,
                outer.ptr(),
                CombineModeReplace,
            ));
            gdip(GdipSetClipPath(
                self.graphics,
                cutout.ptr(),
                CombineModeExclude,
            ));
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
        }
    }

    /// Draws a crisp anti-aliased vector power symbol centered at `(cx, cy)`.
    pub(super) fn draw_power_icon(&self, cx: f32, cy: f32, radius: f32, color: u32, stroke: f32) {
        self.draw_arc(
            cx - radius,
            cy - radius,
            radius * 2.0,
            radius * 2.0,
            -52.0,
            284.0,
            color,
            stroke,
        );
        self.line(
            cx,
            cy - radius * 1.2,
            cx,
            cy - radius * 0.1,
            color,
            stroke,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn text_aligned(
        &self,
        text: &str,
        family: &str,
        size: f32,
        bold: bool,
        rect: RectF,
        color: u32,
        align: StringAlignment,
    ) {
        self.text_with_families(
            text,
            [family, "Microsoft YaHei UI", "Segoe UI"],
            size,
            bold,
            rect,
            color,
            align,
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn text_with_families<'a>(
        &self,
        text: &str,
        families: impl IntoIterator<Item = &'a str>,
        size: f32,
        bold: bool,
        rect: RectF,
        color: u32,
        align: StringAlignment,
    ) {
        let style = if bold {
            FontStyleBold
        } else {
            FontStyleRegular
        };
        let Some(font) = Self::font(families, size, style) else {
            #[cfg(test)]
            assert!(self.audit.borrow().is_none(), "no font for {text:?}");
            return;
        };
        unsafe {
            let format = GdipResource::create(
                |out| GdipCreateStringFormat(StringFormatFlagsNoWrap, 0, out),
                GdipDeleteStringFormat,
            );
            gdip(GdipSetStringFormatAlign(format.ptr, align));
            gdip(GdipSetStringFormatLineAlign(
                format.ptr,
                StringAlignmentCenter,
            ));
            gdip(GdipSetStringFormatTrimming(
                format.ptr,
                StringTrimmingEllipsisCharacter,
            ));
            let brush = Self::brush(color);
            let string = wide(text);
            #[cfg(test)]
            let before = self.audit.borrow().is_some().then(|| {
                let snapshot = audit::Snapshot::capture(self, rect);
                let mut fitted = 0;
                gdip(GdipMeasureString(
                    self.graphics,
                    string.as_ptr(),
                    (string.len() - 1) as i32,
                    font.ptr,
                    &rect,
                    format.ptr,
                    &mut RectF::default(),
                    &mut fitted,
                    null_mut(),
                ));
                (snapshot, fitted)
            });
            gdip(GdipDrawString(
                self.graphics,
                string.as_ptr(),
                (string.len() - 1) as i32,
                font.ptr,
                &rect,
                format.ptr,
                brush.ptr.cast(),
            ));
            #[cfg(test)]
            if let Some((snapshot, fitted)) = before {
                let (ink_pixels, white, black) = snapshot.diff(color);
                self.audit.borrow_mut().as_mut().unwrap().push(TextAudit {
                    text: text.to_owned(),
                    size,
                    rect,
                    fg_color: color,
                    chars_fitted: fitted as usize,
                    utf16_len: string.len() - 1,
                    ink_pixels,
                    fully_onscreen: snapshot.fully_onscreen,
                    white,
                    black,
                });
            }
        }
    }

    fn font<'a>(
        families: impl IntoIterator<Item = &'a str>,
        size: f32,
        style: FontStyle,
    ) -> Option<GdipResource<GpFont>> {
        let create_font = |family: GdipResource<GpFontFamily>, style| {
            GdipResource::try_create(
                |out| unsafe { GdipCreateFont(family.ptr, size, style, UnitPixel, out) },
                GdipDeleteFont,
            )
        };
        for name in families {
            let family = GdipResource::try_create(
                |out| unsafe { GdipCreateFontFamilyFromName(wide(name).as_ptr(), null_mut(), out) },
                GdipDeleteFontFamily,
            );
            if let Ok(font) = family.and_then(|family| create_font(family, style)) {
                return Some(font);
            }
        }

        let generic = |style| {
            GdipResource::try_create(
                |out| unsafe { GdipGetGenericFontFamilySansSerif(out) },
                GdipDeleteFontFamily,
            )
            .and_then(|family| create_font(family, style))
        };
        generic(style)
            .or_else(|status| {
                if style == FontStyleRegular {
                    Err(status)
                } else {
                    generic(FontStyleRegular)
                }
            })
            .ok()
    }

    pub(super) fn text(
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

    pub(super) fn present_alpha(&self, window: HWND, x: i32, y: i32, alpha: u8) {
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

    pub(super) fn present(&self, window: HWND, x: i32, y: i32) {
        self.present_alpha(window, x, y, 255);
    }
}

impl Drop for Surface {
    fn drop(&mut self) {
        unsafe {
            // GDI+ draws into the DIB's backing memory, so release it before the bitmap.
            if !self.graphics.is_null() {
                GdipDeleteGraphics(self.graphics);
            }
            if !self.image.is_null() {
                GdipDisposeImage(self.image.cast());
            }
            if !self.previous.is_null() {
                SelectObject(self.dc, self.previous);
            }
            if !self.bitmap.is_null() {
                DeleteObject(self.bitmap);
            }
            if !self.dc.is_null() {
                DeleteDC(self.dc);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mismatched_gradient_stops_leave_the_surface_untouched() {
        let _gdiplus = GdiPlus::start().unwrap();
        let surface = Surface::new(8, 8, 1.0);
        surface.clear(0);
        for positions in [&[][..], &[0.0, 1.0], &[0.0, 0.5, 1.0, 1.0]] {
            surface.fill_linear_gradient_rect(
                0.0,
                0.0,
                8.0,
                8.0,
                PointF { X: 0.0, Y: 0.0 },
                PointF { X: 8.0, Y: 0.0 },
                &[0xffffffff; 3],
                positions,
            );
        }
        unsafe {
            gdip(GdipFlush(surface.graphics, FlushIntentionSync));
            let mut pixel = 0;
            gdip(GdipBitmapGetPixel(surface.image, 4, 4, &mut pixel));
            assert_eq!(pixel, 0);
        }
    }

    #[test]
    fn rest_done_shimmer_lights_the_middle_of_an_empty_capsule() {
        crate::native::tests::with_test_app(|app| {
            let center_alpha = |surface: &Surface| unsafe {
                let mut pixel = 0;
                gdip(GdipBitmapGetPixel(surface.image, 7, 80, &mut pixel));
                pixel >> 24
            };
            app.presence.reset_work(crate::native::now());
            app.render_work_frame(0.0);
            let empty = center_alpha(&app.capsule);
            app.anim
                .trigger_rest_done(crate::audio::VisualCueLevel::Standard);
            // Halfway through the 1.1s sweep.
            for _ in 0..5 {
                app.render_work_frame(0.11);
            }
            assert!(center_alpha(&app.capsule) > empty + 80);
        });
    }

    #[test]
    fn missing_font_renders_via_named_or_generic_fallback() {
        let _gdiplus = GdiPlus::start().unwrap();
        let surface = Surface::new(160, 48, 1.0);
        let missing = "LullNudge Missing Font 8b64";
        let rect = RectF {
            X: 4.0,
            Y: 4.0,
            Width: 152.0,
            Height: 40.0,
        };
        for generic_only in [false, true] {
            surface.clear(0);
            if generic_only {
                surface.text_with_families(
                    "Fallback 18:42",
                    [missing],
                    20.0,
                    true,
                    rect,
                    0xffffffff,
                    StringAlignmentNear,
                );
            } else {
                surface.text_aligned(
                    "Fallback 18:42",
                    missing,
                    20.0,
                    false,
                    rect,
                    0xffffffff,
                    StringAlignmentNear,
                );
            }
            unsafe {
                gdip(GdipFlush(surface.graphics, FlushIntentionSync));
                let has_ink = (0..surface.height).any(|y| {
                    (0..surface.width).any(|x| {
                        let mut pixel = 0;
                        gdip(GdipBitmapGetPixel(surface.image, x, y, &mut pixel));
                        pixel >> 24 != 0
                    })
                });
                assert!(
                    has_ink,
                    "Fallback text did not render (generic_only={generic_only})"
                );
            }
        }
    }

    #[test]
    fn gdiplus_aesthetic_primitives_render_without_error() {
        unsafe {
            let _gdiplus = GdiPlus::start().unwrap();

            // Exercise all new Surface drawing helpers (gradients, radial glows, arcs, rounded rects, lines)
            let surface = Surface::new(220, 260, 1.5);
            surface.clear(0);
            surface.fill_rounded_rect(8.0, 8.0, 120.0, 80.0, 12.0, 0xea16181f);
            surface.stroke_rounded_rect(
                8.5,
                8.5,
                119.0,
                79.0,
                12.0,
                Palette::GOLD.top.argb(0.5),
                1.0,
            );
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
            surface.draw_arc(
                20.0,
                20.0,
                100.0,
                100.0,
                -90.0,
                240.0,
                Palette::GOLD.top.argb(0.8),
                3.0,
            );
            surface.draw_crescent_moon(110.0, 120.0, 22.0);
            surface.draw_power_icon(110.0, 160.0, 5.5, 0xffffffff, 1.55);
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
                surface.reset_clip();
                surface.stroke_path(&path, 0x3cffffff, 1.0);
                gdip(GdipFlush(surface.graphics, FlushIntentionSync));
                let mut left_px = 0u32;
                let mut right_px = 0u32;
                gdip(GdipBitmapGetPixel(surface.image, 0, h / 2, &mut left_px));
                gdip(GdipBitmapGetPixel(
                    surface.image,
                    w - 1,
                    h / 2,
                    &mut right_px,
                ));
                assert!(
                    (left_px >> 24) > 0 && (right_px >> 24) > 0,
                    "Vertical edge pixels must be hit-testable at scale={scale}: left=0x{left_px:08x}, right=0x{right_px:08x}"
                );
                drop(surface);

                // Horizontal dock (Top/Bottom) rotated transform
                let surface = Surface::new(h, w, scale);
                surface.set_transform([0.0, scale, -scale, 0.0, 160.0 * scale, 0.0]);
                surface.clear(0);
                let path = surface.rounded_path(0.5, 0.5, 13.0, 159.0, 6.5);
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
                surface.reset_clip();
                surface.stroke_path(&path, 0x3cffffff, 1.0);
                gdip(GdipFlush(surface.graphics, FlushIntentionSync));
                let mut top_px = 0u32;
                let mut bottom_px = 0u32;
                gdip(GdipBitmapGetPixel(surface.image, h / 2, 0, &mut top_px));
                gdip(GdipBitmapGetPixel(
                    surface.image,
                    h / 2,
                    w - 1,
                    &mut bottom_px,
                ));
                assert!(
                    (top_px >> 24) > 0 && (bottom_px >> 24) > 0,
                    "Horizontal edge pixels must be hit-testable at scale={scale}: top=0x{top_px:08x}, bottom=0x{bottom_px:08x}"
                );
                drop(surface);
            }
        }
        // Verify audio mute detection runs safely without panicking
        let _ = crate::audio::is_system_muted();
    }
}
