//! Pixel operations on RGBA images: crop, blur, pixelate, highlight and
//! solid fill (E-06, E-11). Redaction is computed from the base image, so a
//! redaction object can be moved and recomputed at any time.

use std::fmt;

use crate::annotation::{RedactMode, Rgba, StrokeSize};
use crate::geometry::PixelRect;

/// An 8-bit RGBA image with straight alpha, rows top to bottom, no padding.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    width: u32,
    height: u32,
    data: Vec<u8>,
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Image({}x{})", self.width, self.height)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PixelError {
    /// The buffer length is not width x height x 4.
    WrongLength { expected: usize, got: usize },
}

impl fmt::Display for PixelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::WrongLength { expected, got } => {
                write!(f, "image buffer has {got} bytes, expected {expected}")
            }
        }
    }
}

impl std::error::Error for PixelError {}

impl Image {
    /// A transparent image.
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0; width as usize * height as usize * 4],
        }
    }

    /// An image filled with one colour.
    pub fn filled(width: u32, height: u32, color: Rgba) -> Self {
        let mut img = Self::new(width, height);
        for px in img.data.as_chunks_mut::<4>().0 {
            *px = [color.r, color.g, color.b, color.a];
        }
        img
    }

    pub fn from_rgba(width: u32, height: u32, data: Vec<u8>) -> Result<Self, PixelError> {
        let expected = width as usize * height as usize * 4;
        if data.len() != expected {
            return Err(PixelError::WrongLength {
                expected,
                got: data.len(),
            });
        }
        Ok(Self {
            width,
            height,
            data,
        })
    }

    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    pub fn data(&self) -> &[u8] {
        &self.data
    }

    pub fn into_data(self) -> Vec<u8> {
        self.data
    }

    pub fn stride(&self) -> usize {
        self.width as usize * 4
    }

    fn offset(&self, x: u32, y: u32) -> usize {
        y as usize * self.stride() + x as usize * 4
    }

    /// The pixel at `(x, y)`; transparent outside the image.
    pub fn pixel(&self, x: u32, y: u32) -> Rgba {
        if x >= self.width || y >= self.height {
            return Rgba::rgb(0, 0, 0).with_alpha(0);
        }
        let i = self.offset(x, y);
        let d = &self.data[i..i + 4];
        Rgba {
            r: d[0],
            g: d[1],
            b: d[2],
            a: d[3],
        }
    }

    pub fn set_pixel(&mut self, x: u32, y: u32, c: Rgba) {
        if x < self.width && y < self.height {
            let i = self.offset(x, y);
            self.data[i..i + 4].copy_from_slice(&[c.r, c.g, c.b, c.a]);
        }
    }

    /// `r` limited to the image, or `None` when nothing is left.
    pub fn clamp_rect(&self, r: PixelRect) -> Option<PixelRect> {
        let x1 = r.right().min(self.width);
        let y1 = r.bottom().min(self.height);
        (x1 > r.x && y1 > r.y).then(|| PixelRect::new(r.x, r.y, x1 - r.x, y1 - r.y))
    }

    /// A copy of the area `r` (clamped to the image).
    pub fn crop(&self, r: PixelRect) -> Option<Image> {
        let r = self.clamp_rect(r)?;
        let mut out = Vec::with_capacity(r.w as usize * r.h as usize * 4);
        for y in r.y..r.bottom() {
            let start = self.offset(r.x, y);
            out.extend_from_slice(&self.data[start..start + r.w as usize * 4]);
        }
        Some(Image {
            width: r.w,
            height: r.h,
            data: out,
        })
    }

    /// Copies `src` into this image with its top-left corner at `(x, y)`.
    pub fn paste(&mut self, src: &Image, x: u32, y: u32) {
        let Some(r) = self.clamp_rect(PixelRect::new(x, y, src.width, src.height)) else {
            return;
        };
        for row in 0..r.h {
            let from = src.offset(0, row);
            let to = self.offset(r.x, r.y + row);
            let n = r.w as usize * 4;
            self.data[to..to + n].copy_from_slice(&src.data[from..from + n]);
        }
    }

    /// A smaller copy that fits in `max` x `max`, each pixel the average of
    /// the area it covers. Images already small enough are copied as is.
    pub fn scaled_to_fit(&self, max: u32) -> Image {
        let max = max.max(1);
        if self.width <= max && self.height <= max {
            return self.clone();
        }
        let k = f64::from(max) / f64::from(self.width.max(self.height));
        let w = ((f64::from(self.width) * k).round() as u32).max(1);
        let h = ((f64::from(self.height) * k).round() as u32).max(1);
        let mut out = Image::new(w, h);
        for ty in 0..h {
            let y0 = (u64::from(ty) * u64::from(self.height) / u64::from(h)) as u32;
            let y1 = ((u64::from(ty + 1) * u64::from(self.height)).div_ceil(u64::from(h)) as u32)
                .min(self.height);
            for tx in 0..w {
                let x0 = (u64::from(tx) * u64::from(self.width) / u64::from(w)) as u32;
                let x1 = ((u64::from(tx + 1) * u64::from(self.width)).div_ceil(u64::from(w))
                    as u32)
                    .min(self.width);
                let mut sum = [0u64; 4];
                for y in y0..y1 {
                    let row = self.offset(x0, y);
                    for px in self.data[row..row + (x1 - x0) as usize * 4]
                        .as_chunks::<4>()
                        .0
                    {
                        for (s, v) in sum.iter_mut().zip(px) {
                            *s += u64::from(*v);
                        }
                    }
                }
                let n = u64::from((x1 - x0) * (y1 - y0)).max(1);
                let [r, g, b, a] = sum.map(|s| ((s + n / 2) / n) as u8);
                out.set_pixel(tx, ty, Rgba { r, g, b, a });
            }
        }
        out
    }

    /// Fills `r` with one colour (solid redaction).
    pub fn fill(&mut self, r: PixelRect, color: Rgba) {
        let Some(r) = self.clamp_rect(r) else {
            return;
        };
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                self.set_pixel(x, y, color);
            }
        }
    }

    /// Blurs the area `r` in place with three box blurs (close to a
    /// Gaussian). Only pixels inside `r` are read, so nothing outside the
    /// area bleeds in.
    pub fn blur(&mut self, r: PixelRect, radius: u32) {
        let Some(r) = self.clamp_rect(r) else {
            return;
        };
        if radius == 0 {
            return;
        }
        let Some(mut patch) = self.crop(r) else {
            return;
        };
        for _ in 0..3 {
            patch.box_blur_rows(radius);
            patch.transpose();
            patch.box_blur_rows(radius);
            patch.transpose();
        }
        self.paste(&patch, r.x, r.y);
    }

    /// One horizontal box blur of every row, edges clamped.
    fn box_blur_rows(&mut self, radius: u32) {
        let w = self.width as usize;
        let r = radius as usize;
        let window = (2 * r + 1) as u32;
        let mut row = vec![0u8; w * 4];
        for y in 0..self.height as usize {
            let line = &self.data[y * w * 4..(y + 1) * w * 4];
            for c in 0..4 {
                let at = |i: isize| u32::from(line[(i.clamp(0, w as isize - 1) as usize) * 4 + c]);
                let mut sum: u32 = (-(r as isize)..=r as isize).map(at).sum();
                for x in 0..w {
                    row[x * 4 + c] = ((sum + window / 2) / window) as u8;
                    sum += at(x as isize + r as isize + 1);
                    sum -= at(x as isize - r as isize);
                }
            }
            self.data[y * w * 4..(y + 1) * w * 4].copy_from_slice(&row);
        }
    }

    fn transpose(&mut self) {
        let (w, h) = (self.width as usize, self.height as usize);
        let mut out = vec![0u8; self.data.len()];
        for y in 0..h {
            for x in 0..w {
                let from = (y * w + x) * 4;
                let to = (x * h + y) * 4;
                out[to..to + 4].copy_from_slice(&self.data[from..from + 4]);
            }
        }
        self.data = out;
        std::mem::swap(&mut self.width, &mut self.height);
    }

    /// Pixelates `r` in place with blocks of `block` pixels, building every
    /// block from the pixels around the area, never from inside it, so the
    /// hidden content cannot be recovered (E-06; the idea follows
    /// Flameshot's pixelate tool).
    ///
    /// Each side is sampled from the row or column just outside the area.
    /// Where the area touches the image border there is nothing outside, and
    /// that side is sampled from the area's own outermost row or column.
    pub fn pixelate(&mut self, r: PixelRect, block: u32) {
        let Some(r) = self.clamp_rect(r) else {
            return;
        };
        let block = block.max(1);
        let nx = r.w.div_ceil(block);
        let ny = r.h.div_ceil(block);

        let top_y = if r.y > 0 { r.y - 1 } else { r.y };
        let bottom_y = if r.bottom() < self.height {
            r.bottom()
        } else {
            r.bottom() - 1
        };
        let left_x = if r.x > 0 { r.x - 1 } else { r.x };
        let right_x = if r.right() < self.width {
            r.right()
        } else {
            r.right() - 1
        };

        let span_avg = |img: &Image, fixed: u32, from: u32, to: u32, horizontal: bool| {
            let mut sum = [0u32; 4];
            let mut n = 0u32;
            for v in from..to {
                let p = if horizontal {
                    img.pixel(v, fixed)
                } else {
                    img.pixel(fixed, v)
                };
                sum[0] += u32::from(p.r);
                sum[1] += u32::from(p.g);
                sum[2] += u32::from(p.b);
                sum[3] += u32::from(p.a);
                n += 1;
            }
            let n = n.max(1);
            sum.map(|s| s as f64 / f64::from(n))
        };
        let columns: Vec<(u32, u32)> = (0..nx)
            .map(|i| (r.x + i * block, (r.x + (i + 1) * block).min(r.right())))
            .collect();
        let rows: Vec<(u32, u32)> = (0..ny)
            .map(|j| (r.y + j * block, (r.y + (j + 1) * block).min(r.bottom())))
            .collect();
        let top: Vec<[f64; 4]> = columns
            .iter()
            .map(|&(a, b)| span_avg(self, top_y, a, b, true))
            .collect();
        let bottom: Vec<[f64; 4]> = columns
            .iter()
            .map(|&(a, b)| span_avg(self, bottom_y, a, b, true))
            .collect();
        let left: Vec<[f64; 4]> = rows
            .iter()
            .map(|&(a, b)| span_avg(self, left_x, a, b, false))
            .collect();
        let right: Vec<[f64; 4]> = rows
            .iter()
            .map(|&(a, b)| span_avg(self, right_x, a, b, false))
            .collect();

        for (j, &(y0, y1)) in rows.iter().enumerate() {
            let v = (j as f64 + 0.5) / f64::from(ny);
            for (i, &(x0, x1)) in columns.iter().enumerate() {
                let u = (i as f64 + 0.5) / f64::from(nx);
                let mut c = [0u8; 4];
                for (k, out) in c.iter_mut().enumerate() {
                    let across = left[j][k] * (1.0 - u) + right[j][k] * u;
                    let down = top[i][k] * (1.0 - v) + bottom[i][k] * v;
                    *out = ((across + down) / 2.0).round().clamp(0.0, 255.0) as u8;
                }
                let color = Rgba {
                    r: c[0],
                    g: c[1],
                    b: c[2],
                    a: c[3],
                };
                for y in y0..y1 {
                    for x in x0..x1 {
                        self.set_pixel(x, y, color);
                    }
                }
            }
        }
    }

    /// Highlights `r`: each channel becomes the smaller of the pixel and the
    /// colour (a darken blend), so dark text under it stays dark (E-11). The
    /// colour's alpha sets the strength.
    pub fn darken(&mut self, r: PixelRect, color: Rgba) {
        let Some(r) = self.clamp_rect(r) else {
            return;
        };
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                let p = self.pixel(x, y);
                self.set_pixel(x, y, darken_pixel(p, color, 255));
            }
        }
    }

    /// Like [`Image::darken`], through a coverage mask of `mask_w` x
    /// `mask_h` bytes placed at `(x, y)`; 255 is full coverage.
    pub fn darken_mask(
        &mut self,
        x: u32,
        y: u32,
        mask_w: u32,
        mask_h: u32,
        mask: &[u8],
        color: Rgba,
    ) {
        if mask.len() != mask_w as usize * mask_h as usize {
            return;
        }
        for my in 0..mask_h {
            for mx in 0..mask_w {
                let coverage = mask[(my * mask_w + mx) as usize];
                if coverage == 0 {
                    continue;
                }
                let (px, py) = (x + mx, y + my);
                if px < self.width && py < self.height {
                    let p = self.pixel(px, py);
                    self.set_pixel(px, py, darken_pixel(p, color, coverage));
                }
            }
        }
    }
}

fn darken_pixel(p: Rgba, color: Rgba, coverage: u8) -> Rgba {
    let k = u32::from(color.a) * u32::from(coverage);
    let mix = |src: u8, c: u8| {
        let target = src.min(c);
        let delta = u32::from(src - target) * k;
        src - ((delta + 255 * 255 / 2) / (255 * 255)) as u8
    };
    Rgba {
        r: mix(p.r, color.r),
        g: mix(p.g, color.g),
        b: mix(p.b, color.b),
        a: p.a,
    }
}

/// Blur radius for a redaction strength, in image pixels.
pub fn blur_radius(strength: StrokeSize, scale: f64) -> u32 {
    let base = match strength {
        StrokeSize::Small => 4.0,
        StrokeSize::Medium => 8.0,
        StrokeSize::Large => 16.0,
    };
    (base * scale).round().max(1.0) as u32
}

/// Pixelate block size for a redaction strength, in image pixels.
pub fn pixel_block(strength: StrokeSize, scale: f64) -> u32 {
    let base = match strength {
        StrokeSize::Small => 8.0,
        StrokeSize::Medium => 14.0,
        StrokeSize::Large => 22.0,
    };
    (base * scale).round().max(2.0) as u32
}

/// The redacted pixels for area `r` of `base`, as an image the size of the
/// area (clamped to `base`), ready to draw over it.
pub fn redact_patch(
    base: &Image,
    r: PixelRect,
    mode: RedactMode,
    strength: StrokeSize,
    color: Rgba,
    scale: f64,
) -> Option<Image> {
    let r = base.clamp_rect(r)?;
    match mode {
        RedactMode::Solid => Some(Image::filled(r.w, r.h, color.with_alpha(255))),
        RedactMode::Blur => {
            let mut patch = base.crop(r)?;
            let whole = PixelRect::new(0, 0, r.w, r.h);
            patch.blur(whole, blur_radius(strength, scale));
            Some(patch)
        }
        RedactMode::Pixelate => {
            // Pixelate samples the one-pixel ring around the area, so work
            // on the area plus that ring (where the image has one) and cut
            // the area out afterwards.
            let x0 = r.x.saturating_sub(1);
            let y0 = r.y.saturating_sub(1);
            let x1 = (r.right() + 1).min(base.width());
            let y1 = (r.bottom() + 1).min(base.height());
            let mut work = base.crop(PixelRect::new(x0, y0, x1 - x0, y1 - y0))?;
            let inner = PixelRect::new(r.x - x0, r.y - y0, r.w, r.h);
            work.pixelate(inner, pixel_block(strength, scale));
            work.crop(inner)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WHITE: Rgba = Rgba::rgb(255, 255, 255);
    const BLACK: Rgba = Rgba::rgb(0, 0, 0);
    const YELLOW: Rgba = Rgba::rgb(0xf6, 0xd3, 0x2d);

    /// A deterministic, busy test image.
    fn noise(w: u32, h: u32, seed: u32) -> Image {
        let mut img = Image::new(w, h);
        let mut s = seed.wrapping_mul(2_654_435_761).max(1);
        for y in 0..h {
            for x in 0..w {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                img.set_pixel(x, y, Rgba::rgb(s as u8, (s >> 8) as u8, (s >> 16) as u8));
            }
        }
        img
    }

    #[test]
    fn buffer_length_is_checked() {
        assert!(Image::from_rgba(2, 2, vec![0; 16]).is_ok());
        assert_eq!(
            Image::from_rgba(2, 2, vec![0; 15]),
            Err(PixelError::WrongLength {
                expected: 16,
                got: 15
            })
        );
    }

    #[test]
    fn crop_copies_the_area_and_clamps() {
        let img = noise(10, 8, 1);
        let c = img.crop(PixelRect::new(2, 3, 4, 2)).unwrap();
        assert_eq!((c.width(), c.height()), (4, 2));
        assert_eq!(c.pixel(0, 0), img.pixel(2, 3));
        assert_eq!(c.pixel(3, 1), img.pixel(5, 4));
        let edge = img.crop(PixelRect::new(8, 6, 10, 10)).unwrap();
        assert_eq!((edge.width(), edge.height()), (2, 2));
        assert!(img.crop(PixelRect::new(10, 0, 5, 5)).is_none());
    }

    #[test]
    fn pixelate_output_ignores_the_interior() {
        let r = PixelRect::new(20, 15, 40, 30);
        let mut a = noise(80, 60, 7);
        let mut b = a.clone();
        // Change everything inside the area in one copy only.
        for y in r.y..r.bottom() {
            for x in r.x..r.right() {
                b.set_pixel(x, y, Rgba::rgb(x as u8, 255 - y as u8, 42));
            }
        }
        a.pixelate(r, 8);
        b.pixelate(r, 8);
        assert_eq!(a, b);
    }

    #[test]
    fn pixelate_at_the_image_border_ignores_all_but_the_edge_rows() {
        // The area touches the top-left corner: those sides fall back to the
        // area's own outermost row and column; everything else is ignored.
        let r = PixelRect::new(0, 0, 40, 30);
        let mut a = noise(80, 60, 3);
        let mut b = a.clone();
        for y in 1..r.bottom() {
            for x in 1..r.right() {
                b.set_pixel(x, y, WHITE);
            }
        }
        a.pixelate(r, 8);
        b.pixelate(r, 8);
        assert_eq!(a, b);
    }

    #[test]
    fn pixelate_fills_blocks_and_leaves_the_outside_alone() {
        let r = PixelRect::new(16, 16, 32, 32);
        let before = noise(64, 64, 11);
        let mut img = before.clone();
        img.pixelate(r, 8);
        for by in 0..4 {
            for bx in 0..4 {
                let c = img.pixel(16 + bx * 8, 16 + by * 8);
                for y in 0..8 {
                    for x in 0..8 {
                        assert_eq!(img.pixel(16 + bx * 8 + x, 16 + by * 8 + y), c);
                    }
                }
            }
        }
        assert_eq!(img.pixel(15, 15), before.pixel(15, 15));
        assert_eq!(img.pixel(48, 20), before.pixel(48, 20));
    }

    #[test]
    fn highlight_over_black_text_keeps_the_text_black() {
        let mut img = Image::filled(20, 10, WHITE);
        for x in 5..15 {
            img.set_pixel(x, 5, BLACK);
        }
        img.darken(PixelRect::new(0, 0, 20, 10), YELLOW);
        assert_eq!(img.pixel(7, 5), BLACK);
        assert_eq!(img.pixel(0, 0), YELLOW);
        // Half strength moves white halfway to the colour.
        let mut half = Image::filled(1, 1, WHITE);
        half.darken(PixelRect::new(0, 0, 1, 1), YELLOW.with_alpha(128));
        let p = half.pixel(0, 0);
        assert_eq!((p.r, p.g, p.b), (250, 233, 150));
        // Through a mask: only covered pixels change.
        let mut masked = Image::filled(2, 1, WHITE);
        masked.darken_mask(0, 0, 2, 1, &[255, 0], YELLOW);
        assert_eq!((masked.pixel(0, 0), masked.pixel(1, 0)), (YELLOW, WHITE));
    }

    #[test]
    fn blur_smooths_inside_only() {
        let mut img = Image::new(40, 20);
        for y in 0..20 {
            for x in 0..40 {
                img.set_pixel(x, y, if x < 20 { BLACK } else { WHITE });
            }
        }
        let before = img.clone();
        img.blur(PixelRect::new(10, 5, 20, 10), 3);
        let mid = img.pixel(20, 10);
        assert!(mid.r > 0 && mid.r < 255, "edge is softened: {mid:?}");
        // A uniform part of the area stays uniform.
        assert_eq!(img.pixel(10, 10), BLACK);
        // Outside the area nothing changes.
        assert_eq!(img.pixel(9, 10), before.pixel(9, 10));
        assert_eq!(img.pixel(20, 4), before.pixel(20, 4));
    }

    #[test]
    fn scaling_down_keeps_aspect_and_averages() {
        let img = Image::filled(1000, 500, YELLOW);
        let small = img.scaled_to_fit(96);
        assert_eq!((small.width(), small.height()), (96, 48));
        assert_eq!(small.pixel(50, 20), YELLOW);
        // Black and white columns average to grey.
        let mut stripes = Image::new(4, 2);
        for x in 0..4 {
            for y in 0..2 {
                stripes.set_pixel(x, y, if x % 2 == 0 { BLACK } else { WHITE });
            }
        }
        let p = stripes.scaled_to_fit(2).pixel(0, 0);
        assert_eq!((p.r, p.a), (128, 255));
        // Small images are not enlarged.
        assert_eq!(Image::new(20, 10).scaled_to_fit(96).width(), 20);
        let tall = Image::new(30, 3000).scaled_to_fit(96);
        assert_eq!((tall.width(), tall.height()), (1, 96));
    }

    #[test]
    fn redaction_patches() {
        let base = noise(100, 80, 5);
        let r = PixelRect::new(10, 10, 50, 30);
        let solid =
            redact_patch(&base, r, RedactMode::Solid, StrokeSize::Medium, BLACK, 1.0).unwrap();
        assert_eq!(
            (solid.width(), solid.height(), solid.pixel(3, 3)),
            (50, 30, BLACK)
        );
        let blur =
            redact_patch(&base, r, RedactMode::Blur, StrokeSize::Medium, BLACK, 1.0).unwrap();
        assert_eq!((blur.width(), blur.height()), (50, 30));
        assert_ne!(blur, base.crop(r).unwrap());
        let pix = redact_patch(
            &base,
            r,
            RedactMode::Pixelate,
            StrokeSize::Small,
            BLACK,
            1.0,
        )
        .unwrap();
        assert_eq!(pix.pixel(0, 0), pix.pixel(7, 7));
        // The base image itself is untouched.
        assert_eq!(base, noise(100, 80, 5));
        assert!(
            redact_patch(
                &base,
                PixelRect::new(200, 0, 5, 5),
                RedactMode::Blur,
                StrokeSize::Small,
                BLACK,
                1.0
            )
            .is_none()
        );
        assert_eq!(blur_radius(StrokeSize::Large, 2.0), 32);
        assert_eq!(pixel_block(StrokeSize::Small, 1.0), 8);
    }

    #[test]
    fn pixelate_patch_matches_pixelating_the_whole_image() {
        let mut base = Image::new(64, 48);
        for y in 0..48 {
            for x in 0..64 {
                base.set_pixel(
                    x,
                    y,
                    Rgba::rgb((x * 4) as u8, (y * 5) as u8, ((x ^ y) * 3) as u8),
                );
            }
        }
        for r in [
            PixelRect::new(10, 7, 30, 20),
            PixelRect::new(0, 0, 20, 15),
            PixelRect::new(40, 30, 24, 18),
        ] {
            let patch = redact_patch(
                &base,
                r,
                RedactMode::Pixelate,
                StrokeSize::Small,
                Rgba::rgb(0, 0, 0),
                1.0,
            )
            .expect("patch");
            let mut whole = base.clone();
            whole.pixelate(r, pixel_block(StrokeSize::Small, 1.0));
            assert_eq!(patch.data(), whole.crop(r).expect("crop").data(), "{r:?}");
        }
    }
}
