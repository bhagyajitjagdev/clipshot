//! Geometry: points, rectangles, the monitor layout and the mapping from
//! logical coordinates to pixels of the captured image (R4, C1, C2, L10).
//!
//! GNOME renders the whole logical layout into one image at the highest
//! monitor scale. The scale is therefore taken from the image itself:
//! `image width / logical layout width`. Each monitor shows its slice of the
//! image at logical size, and a selection in logical coordinates is cropped
//! from the image at that scale.

use std::fmt;

/// A point in logical (or image) coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

impl Point {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }

    pub fn offset(self, dx: f64, dy: f64) -> Self {
        Self::new(self.x + dx, self.y + dy)
    }

    pub fn distance(self, other: Point) -> f64 {
        (self.x - other.x).hypot(self.y - other.y)
    }

    /// The point moved into `bounds` (edges included).
    pub fn clamp_to(self, bounds: Rect) -> Self {
        Self::new(
            self.x.clamp(bounds.x, bounds.right()),
            self.y.clamp(bounds.y, bounds.bottom()),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Size {
    pub w: f64,
    pub h: f64,
}

impl Size {
    pub const fn new(w: f64, h: f64) -> Self {
        Self { w, h }
    }
}

/// An axis-aligned rectangle with a non-negative size.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f64,
    pub y: f64,
    pub w: f64,
    pub h: f64,
}

impl Rect {
    pub const fn new(x: f64, y: f64, w: f64, h: f64) -> Self {
        Self { x, y, w, h }
    }

    /// The rectangle spanned by two corners, in any order.
    pub fn from_points(a: Point, b: Point) -> Self {
        Self::new(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        )
    }

    pub fn from_size(size: Size) -> Self {
        Self::new(0.0, 0.0, size.w, size.h)
    }

    pub fn right(&self) -> f64 {
        self.x + self.w
    }

    pub fn bottom(&self) -> f64 {
        self.y + self.h
    }

    pub fn origin(&self) -> Point {
        Point::new(self.x, self.y)
    }

    pub fn size(&self) -> Size {
        Size::new(self.w, self.h)
    }

    pub fn center(&self) -> Point {
        Point::new(self.x + self.w / 2.0, self.y + self.h / 2.0)
    }

    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }

    /// Edges included, so a point on the right or bottom edge is inside.
    pub fn contains(&self, p: Point) -> bool {
        p.x >= self.x && p.x <= self.right() && p.y >= self.y && p.y <= self.bottom()
    }

    pub fn contains_rect(&self, other: &Rect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn translate(&self, dx: f64, dy: f64) -> Self {
        Self::new(self.x + dx, self.y + dy, self.w, self.h)
    }

    /// Grows the rectangle by `d` on every side (shrinks when negative).
    pub fn inflate(&self, d: f64) -> Self {
        Self::new(
            self.x - d,
            self.y - d,
            (self.w + 2.0 * d).max(0.0),
            (self.h + 2.0 * d).max(0.0),
        )
    }

    /// The overlap of two rectangles, or `None` when they do not overlap.
    pub fn intersect(&self, other: &Rect) -> Option<Rect> {
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }

    /// The smallest rectangle holding both.
    pub fn union(&self, other: &Rect) -> Rect {
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = self.right().max(other.right());
        let y1 = self.bottom().max(other.bottom());
        Rect::new(x0, y0, x1 - x0, y1 - y0)
    }

    /// Moves the rectangle inside `bounds` without resizing it, unless it is
    /// larger than `bounds`, in which case it is shrunk to fit.
    pub fn move_inside(&self, bounds: &Rect) -> Rect {
        let w = self.w.min(bounds.w);
        let h = self.h.min(bounds.h);
        let x = self.x.clamp(bounds.x, bounds.right() - w);
        let y = self.y.clamp(bounds.y, bounds.bottom() - h);
        Rect::new(x, y, w, h)
    }
}

/// A rectangle in whole pixels of the captured image.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct PixelRect {
    pub x: u32,
    pub y: u32,
    pub w: u32,
    pub h: u32,
}

impl PixelRect {
    pub const fn new(x: u32, y: u32, w: u32, h: u32) -> Self {
        Self { x, y, w, h }
    }

    pub fn right(&self) -> u32 {
        self.x + self.w
    }

    pub fn bottom(&self) -> u32 {
        self.y + self.h
    }

    pub fn is_empty(&self) -> bool {
        self.w == 0 || self.h == 0
    }

    pub fn to_rect(self) -> Rect {
        Rect::new(
            f64::from(self.x),
            f64::from(self.y),
            f64::from(self.w),
            f64::from(self.h),
        )
    }

    /// Rounds each edge of `r` to the nearest pixel and clamps it to an
    /// image of `width` x `height`. `None` when nothing is left.
    pub fn from_rect_clamped(r: Rect, width: u32, height: u32) -> Option<PixelRect> {
        let edge = |v: f64, max: u32| v.round().clamp(0.0, f64::from(max)) as u32;
        let x0 = edge(r.x, width);
        let x1 = edge(r.right(), width);
        let y0 = edge(r.y, height);
        let y1 = edge(r.bottom(), height);
        (x1 > x0 && y1 > y0).then(|| PixelRect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// One monitor as GDK reports it: its logical rectangle in the global
/// layout, its scale, and its connector name.
#[derive(Clone, Debug, PartialEq)]
pub struct Monitor {
    pub connector: String,
    pub logical: Rect,
    pub scale: f64,
}

/// The union of all monitors' logical rectangles, or `None` with no monitors.
pub fn layout_bounds(monitors: &[Monitor]) -> Option<Rect> {
    let first = monitors.first()?;
    Some(
        monitors
            .iter()
            .skip(1)
            .fold(first.logical, |acc, m| acc.union(&m.logical)),
    )
}

/// The scale and size GNOME will render a full capture at: the layout at
/// the highest monitor scale, rounded the way Mutter rounds it.
pub fn expected_capture(monitors: &[Monitor]) -> Option<(f64, u32, u32)> {
    let layout = layout_bounds(monitors)?;
    let scale = monitors.iter().map(|m| m.scale).fold(f64::MIN, f64::max);
    if !scale.is_finite() || scale <= 0.0 || layout.is_empty() {
        return None;
    }
    Some((
        scale,
        (layout.w * scale).round() as u32,
        (layout.h * scale).round() as u32,
    ))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GeometryError {
    NoMonitors,
    EmptyLayout,
    EmptyImage,
}

impl fmt::Display for GeometryError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoMonitors => "no monitors were reported",
            Self::EmptyLayout => "the monitor layout has no area",
            Self::EmptyImage => "the captured image is empty",
        })
    }
}

impl std::error::Error for GeometryError {}

/// Maps global logical coordinates onto pixels of one captured image.
#[derive(Clone, Debug, PartialEq)]
pub struct ImageMap {
    layout: Rect,
    image_w: u32,
    image_h: u32,
    scale: f64,
}

impl ImageMap {
    /// `monitors` in global logical coordinates; `image_w` x `image_h` is
    /// the size of the frame the portal returned.
    pub fn new(monitors: &[Monitor], image_w: u32, image_h: u32) -> Result<Self, GeometryError> {
        let layout = layout_bounds(monitors).ok_or(GeometryError::NoMonitors)?;
        if layout.is_empty() {
            return Err(GeometryError::EmptyLayout);
        }
        if image_w == 0 || image_h == 0 {
            return Err(GeometryError::EmptyImage);
        }
        Ok(Self {
            layout,
            image_w,
            image_h,
            scale: f64::from(image_w) / layout.w,
        })
    }

    /// Image pixels per logical pixel.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    /// The union of all monitors, in global logical coordinates.
    pub fn layout(&self) -> Rect {
        self.layout
    }

    pub fn image_size(&self) -> (u32, u32) {
        (self.image_w, self.image_h)
    }

    /// A global logical point in image coordinates (not rounded).
    pub fn to_image(&self, p: Point) -> Point {
        Point::new(
            (p.x - self.layout.x) * self.scale,
            (p.y - self.layout.y) * self.scale,
        )
    }

    /// The image pixel under a global logical point, if it is in the image.
    pub fn pixel_at(&self, p: Point) -> Option<(u32, u32)> {
        let q = self.to_image(p);
        let (x, y) = (q.x.floor(), q.y.floor());
        (x >= 0.0 && y >= 0.0 && x < f64::from(self.image_w) && y < f64::from(self.image_h))
            .then_some((x as u32, y as u32))
    }

    /// The image pixels for a rectangle in global logical coordinates,
    /// clamped to the image. `None` when it lies outside the image.
    pub fn crop(&self, r: Rect) -> Option<PixelRect> {
        let o = self.to_image(r.origin());
        let scaled = Rect::new(o.x, o.y, r.w * self.scale, r.h * self.scale);
        PixelRect::from_rect_clamped(scaled, self.image_w, self.image_h)
    }

    /// The part of the image one monitor shows.
    pub fn monitor_slice(&self, monitor: &Monitor) -> Option<PixelRect> {
        self.crop(monitor.logical)
    }

    /// For a crop that lies entirely on a monitor whose scale is below the
    /// image scale, the factor that brings it back to that monitor's own
    /// pixels (L10). `None` when no downscale applies.
    pub fn native_downscale(&self, monitors: &[Monitor], r: Rect) -> Option<f64> {
        // PLATFORM-LIMIT(L10): mixed-scale layouts are rendered at the highest scale.
        // No direct route is planned; a ScreenCast monitor stream would give exact pixels.
        // See docs/platform-limits.md#l10
        let monitor = monitors.iter().find(|m| m.logical.contains_rect(&r))?;
        let factor = monitor.scale / self.scale;
        (factor < 0.999).then_some(factor)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn monitor(connector: &str, x: f64, y: f64, w: f64, h: f64, scale: f64) -> Monitor {
        Monitor {
            connector: connector.into(),
            logical: Rect::new(x, y, w, h),
            scale,
        }
    }

    #[test]
    fn scale_1() {
        let m = [monitor("DP-1", 0.0, 0.0, 2560.0, 1080.0, 1.0)];
        let map = ImageMap::new(&m, 2560, 1080).unwrap();
        assert_eq!(map.scale(), 1.0);
        assert_eq!(
            map.crop(Rect::new(10.0, 20.0, 100.0, 50.0)),
            Some(PixelRect::new(10, 20, 100, 50))
        );
        assert_eq!(
            map.monitor_slice(&m[0]),
            Some(PixelRect::new(0, 0, 2560, 1080))
        );
    }

    #[test]
    fn scale_2() {
        // 3840x2160 panel at 200%: logical 1920x1080, image in physical pixels.
        let m = [monitor("eDP-1", 0.0, 0.0, 1920.0, 1080.0, 2.0)];
        let map = ImageMap::new(&m, 3840, 2160).unwrap();
        assert_eq!(map.scale(), 2.0);
        assert_eq!(
            map.crop(Rect::new(100.0, 100.0, 640.0, 360.0)),
            Some(PixelRect::new(200, 200, 1280, 720))
        );
        assert_eq!(map.pixel_at(Point::new(10.75, 3.2)), Some((21, 6)));
    }

    #[test]
    fn scale_1_25() {
        let m = [monitor("eDP-1", 0.0, 0.0, 3072.0, 1728.0, 1.25)];
        let map = ImageMap::new(&m, 3840, 2160).unwrap();
        assert_eq!(map.scale(), 1.25);
        assert_eq!(
            map.crop(Rect::new(100.0, 100.0, 640.0, 360.0)),
            Some(PixelRect::new(125, 125, 800, 450))
        );
    }

    #[test]
    fn scale_1_5() {
        let m = [monitor("eDP-1", 0.0, 0.0, 2560.0, 1440.0, 1.5)];
        let map = ImageMap::new(&m, 3840, 2160).unwrap();
        assert_eq!(map.scale(), 1.5);
        assert_eq!(
            map.crop(Rect::new(100.0, 100.0, 640.0, 360.0)),
            Some(PixelRect::new(150, 150, 960, 540))
        );
    }

    #[test]
    fn scale_taken_from_the_image_absorbs_rounding() {
        // Mutter rounds the capture size: roundf(1707 * 1.5) = 2561.
        let m = [monitor("eDP-1", 0.0, 0.0, 1707.0, 960.0, 1.5)];
        let map = ImageMap::new(&m, 2561, 1440).unwrap();
        assert_eq!(
            map.monitor_slice(&m[0]),
            Some(PixelRect::new(0, 0, 2561, 1440))
        );
    }

    #[test]
    fn two_monitors_side_by_side() {
        let m = [
            monitor("DP-1", 0.0, 0.0, 1920.0, 1080.0, 1.0),
            monitor("DP-2", 1920.0, 0.0, 2560.0, 1440.0, 1.0),
        ];
        let map = ImageMap::new(&m, 4480, 1440).unwrap();
        assert_eq!(map.layout(), Rect::new(0.0, 0.0, 4480.0, 1440.0));
        assert_eq!(
            map.monitor_slice(&m[0]),
            Some(PixelRect::new(0, 0, 1920, 1080))
        );
        assert_eq!(
            map.monitor_slice(&m[1]),
            Some(PixelRect::new(1920, 0, 2560, 1440))
        );
        // A selection across the seam crops both parts.
        assert_eq!(
            map.crop(Rect::new(1800.0, 100.0, 300.0, 200.0)),
            Some(PixelRect::new(1800, 100, 300, 200))
        );
    }

    #[test]
    fn monitor_left_of_the_origin() {
        let m = [
            monitor("DP-1", -1920.0, 0.0, 1920.0, 1080.0, 1.0),
            monitor("DP-2", 0.0, 0.0, 2560.0, 1080.0, 1.0),
        ];
        let map = ImageMap::new(&m, 4480, 1080).unwrap();
        assert_eq!(
            map.monitor_slice(&m[0]),
            Some(PixelRect::new(0, 0, 1920, 1080))
        );
        assert_eq!(
            map.monitor_slice(&m[1]),
            Some(PixelRect::new(1920, 0, 2560, 1080))
        );
        assert_eq!(map.pixel_at(Point::new(-1.0, 0.0)), Some((1919, 0)));
    }

    #[test]
    fn two_monitors_at_different_scales() {
        // The image is rendered at the highest scale (2), so the 100%
        // monitor's slice is upsampled and twice its logical size.
        let m = [
            monitor("eDP-1", 0.0, 0.0, 1920.0, 1080.0, 2.0),
            monitor("DP-1", 1920.0, 0.0, 1920.0, 1080.0, 1.0),
        ];
        let map = ImageMap::new(&m, 7680, 2160).unwrap();
        assert_eq!(map.scale(), 2.0);
        assert_eq!(
            map.monitor_slice(&m[1]),
            Some(PixelRect::new(3840, 0, 3840, 2160))
        );

        let on_low = Rect::new(2000.0, 100.0, 400.0, 300.0);
        assert_eq!(map.crop(on_low), Some(PixelRect::new(4000, 200, 800, 600)));
        assert_eq!(map.native_downscale(&m, on_low), Some(0.5));

        let on_high = Rect::new(100.0, 100.0, 400.0, 300.0);
        assert_eq!(map.native_downscale(&m, on_high), None);

        let across = Rect::new(1800.0, 100.0, 400.0, 300.0);
        assert_eq!(map.native_downscale(&m, across), None);
    }

    #[test]
    fn rectangle_past_the_screen_edge_is_clamped() {
        let m = [monitor("DP-1", 0.0, 0.0, 2560.0, 1080.0, 1.0)];
        let map = ImageMap::new(&m, 2560, 1080).unwrap();
        assert_eq!(
            map.crop(Rect::new(2550.0, 1070.0, 11.0, 11.0)),
            Some(PixelRect::new(2550, 1070, 10, 10))
        );
        assert_eq!(
            map.crop(Rect::new(-1.0, -1.0, 11.0, 11.0)),
            Some(PixelRect::new(0, 0, 10, 10))
        );
        assert_eq!(map.crop(Rect::new(2600.0, 0.0, 10.0, 10.0)), None);
        assert_eq!(map.pixel_at(Point::new(2560.0, 0.0)), None);
    }

    #[test]
    fn expected_capture_size() {
        let one = [monitor("DP-1", 0.0, 0.0, 2560.0, 1080.0, 1.0)];
        assert_eq!(expected_capture(&one), Some((1.0, 2560, 1080)));
        let mixed = [
            monitor("eDP-1", 0.0, 0.0, 1920.0, 1080.0, 2.0),
            monitor("DP-1", 1920.0, 0.0, 1920.0, 1080.0, 1.0),
        ];
        assert_eq!(expected_capture(&mixed), Some((2.0, 7680, 2160)));
        let fractional = [monitor("eDP-1", 0.0, 0.0, 1707.0, 960.0, 1.5)];
        assert_eq!(expected_capture(&fractional), Some((1.5, 2561, 1440)));
        assert_eq!(expected_capture(&[]), None);
    }

    #[test]
    fn errors() {
        assert_eq!(ImageMap::new(&[], 10, 10), Err(GeometryError::NoMonitors));
        let m = [monitor("DP-1", 0.0, 0.0, 0.0, 1080.0, 1.0)];
        assert_eq!(ImageMap::new(&m, 10, 10), Err(GeometryError::EmptyLayout));
        let m = [monitor("DP-1", 0.0, 0.0, 100.0, 100.0, 1.0)];
        assert_eq!(ImageMap::new(&m, 0, 10), Err(GeometryError::EmptyImage));
    }

    #[test]
    fn rect_helpers() {
        let r = Rect::from_points(Point::new(30.0, 40.0), Point::new(10.0, 20.0));
        assert_eq!(r, Rect::new(10.0, 20.0, 20.0, 20.0));
        assert!(r.contains(Point::new(30.0, 40.0)));
        assert!(!r.contains(Point::new(30.1, 40.0)));
        assert_eq!(
            r.intersect(&Rect::new(25.0, 35.0, 100.0, 100.0)),
            Some(Rect::new(25.0, 35.0, 5.0, 5.0))
        );
        assert_eq!(r.intersect(&Rect::new(50.0, 50.0, 1.0, 1.0)), None);
        let bounds = Rect::new(0.0, 0.0, 100.0, 100.0);
        assert_eq!(
            Rect::new(95.0, -5.0, 20.0, 20.0).move_inside(&bounds),
            Rect::new(80.0, 0.0, 20.0, 20.0)
        );
        assert_eq!(
            Rect::new(-10.0, 0.0, 300.0, 20.0).move_inside(&bounds),
            Rect::new(0.0, 0.0, 100.0, 20.0)
        );
    }
}
