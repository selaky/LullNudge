use super::*;

pub struct TextAudit {
    pub text: String,
    pub size: f32,
    pub rect: RectF,
    pub fg_color: u32,
    pub chars_fitted: usize,
    pub utf16_len: usize,
    pub ink_pixels: usize,
    pub fully_onscreen: bool,
    pub white: f64,
    pub black: f64,
}

pub(super) struct Snapshot<'a> {
    surface: &'a Surface,
    x: usize,
    y: usize,
    width: usize,
    height: usize,
    before: Vec<u32>,
    pub(super) fully_onscreen: bool,
}

impl<'a> Snapshot<'a> {
    pub(super) fn capture(surface: &'a Surface, rect: RectF) -> Self {
        let mut elements = [0.0; 6];
        let mut clip = RectF::default();
        unsafe {
            let matrix = GdipResource::create(|out| GdipCreateMatrix(out), GdipDeleteMatrix);
            gdip(GdipGetWorldTransform(surface.graphics, matrix.ptr));
            gdip(GdipGetMatrixElements(matrix.ptr, elements.as_mut_ptr()));
            gdip(GdipGetVisibleClipBounds(surface.graphics, &mut clip));
        }
        let [a, b, c, d, dx, dy] = elements;
        let mut left = surface.width;
        let mut top = surface.height;
        let (mut right, mut bottom) = (0, 0);
        for x in [rect.X, rect.X + rect.Width] {
            for y in [rect.Y, rect.Y + rect.Height] {
                let px = (a * x + c * y + dx).clamp(0.0, surface.width as f32);
                let py = (b * x + d * y + dy).clamp(0.0, surface.height as f32);
                left = left.min(px.floor() as i32);
                top = top.min(py.floor() as i32);
                right = right.max(px.ceil() as i32);
                bottom = bottom.max(py.ceil() as i32);
            }
        }
        // The settings viewport can clip rows even inside the backing bitmap.
        let fully_onscreen = rect.X >= clip.X
            && rect.Y >= clip.Y
            && rect.X + rect.Width <= clip.X + clip.Width
            && rect.Y + rect.Height <= clip.Y + clip.Height;
        let mut snapshot = Self {
            surface,
            x: left as usize,
            y: top as usize,
            width: (right - left) as usize,
            height: (bottom - top) as usize,
            before: Vec::new(),
            fully_onscreen,
        };
        snapshot.before = snapshot.pixels().collect();
        snapshot
    }

    fn pixels(&self) -> impl Iterator<Item = u32> {
        let surface = self.surface;
        unsafe { gdip(GdipFlush(surface.graphics, FlushIntentionSync)) };
        (self.y..self.y + self.height).flat_map(move |row| {
            let start = row * surface.width as usize + self.x;
            // The top-down, 32-bit DIB has no row padding. Read only the clamped
            // region while the surface owns the bitmap, never across a draw.
            (start..start + self.width).map(|i| unsafe { *surface.pixels.add(i) })
        })
    }

    pub(super) fn diff(&self, color: u32) -> (usize, f64, f64) {
        let mut white = Vec::new();
        let mut black = Vec::new();
        for (&before, after) in self.before.iter().zip(self.pixels()) {
            if before != after {
                // Coverage selects the background sample, not the intended text color.
                white.push(contrast(before, color, 1.0));
                black.push(contrast(before, color, 0.0));
            }
        }
        (white.len(), p10(&mut white), p10(&mut black))
    }
}

fn p10(samples: &mut [f64]) -> f64 {
    if samples.is_empty() {
        return 0.0;
    }
    // Nearest-rank 10th percentile; each changed pixel contributes one sample.
    let index = (samples.len() - 1) / 10;
    *samples.select_nth_unstable_by(index, f64::total_cmp).1
}

fn contrast(background: u32, foreground: u32, desktop: f64) -> f64 {
    fn luminance([r, g, b]: [f64; 3]) -> f64 {
        let linear = |v: f64| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(r) + 0.7152 * linear(g) + 0.0722 * linear(b)
    }
    // DIB channels are premultiplied; the GDI+ brush is straight ARGB.
    let [a, r, g, b] = background.to_be_bytes().map(|v| v as f64 / 255.0);
    let bg = [r, g, b].map(|p| p + (1.0 - a) * desktop);
    let [alpha, r, g, b] = foreground.to_be_bytes().map(|v| v as f64 / 255.0);
    let fg = std::array::from_fn(|i| [r, g, b][i] * alpha + bg[i] * (1.0 - alpha));
    let (l1, l2) = (luminance(bg), luminance(fg));
    (l1.max(l2) + 0.05) / (l1.min(l2) + 0.05)
}

impl TextAudit {
    #[must_use]
    pub fn violations(
        scene: &str,
        calls: &[Self],
        disabled: &[&str],
        unbounded: &[&str],
    ) -> Vec<String> {
        assert!(!calls.is_empty(), "{scene}: no text drawn");
        let mut failures = Vec::new();
        for call in calls {
            let label = call.text.as_str();
            let rect = call.rect;
            let min = if disabled.contains(&label) { 3.5 } else { 7.0 };
            let detail = format!(
                "{scene} {label:?} at ({}, {}) {}×{} size={} fg=#{:08x}",
                rect.X, rect.Y, rect.Width, rect.Height, call.size, call.fg_color
            );
            if !(call.size >= 12.0 && rect.Height >= 1.15 * call.size) {
                failures.push(format!("{detail}: undersized font or line box"));
            }
            if !unbounded.contains(&label) && call.chars_fitted != call.utf16_len {
                failures.push(format!(
                    "{detail}: fitted {}/{} UTF-16 units",
                    call.chars_fitted, call.utf16_len
                ));
            }
            if call.ink_pixels == 0 {
                if call.fully_onscreen {
                    failures.push(format!("{detail}: no ink"));
                }
                continue;
            }
            if !(call.white >= min && call.black >= min) {
                failures.push(format!(
                    "{detail}: p10 white={:.5}, black={:.5}, required {min}:1",
                    call.white, call.black
                ));
            }
        }
        failures
    }
}

#[test]
fn contrast_composites_premultiplied_background_and_straight_foreground() {
    assert_eq!(contrast(0, 0xffffffff, 1.0), 1.0);
    assert_eq!(contrast(0, 0xffffffff, 0.0), 21.0);
    // Half-transparent white over black is the same gray in either layer.
    let gray = contrast(0x80808080, 0xff000000, 0.0);
    assert!((gray - 5.31721).abs() < 0.00001);
    assert_eq!(gray, contrast(0xff000000, 0x80ffffff, 1.0));
}
