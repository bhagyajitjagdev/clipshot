//! The editor canvas's zoom and pan (ED-08 to ED-10, E-09, A8).
//!
//! Positions on screen are logical pixels in the canvas widget; positions
//! in the image are image pixels. A zoom of 100% shows one image pixel on
//! one device pixel, so on a 200% monitor it is 0.5 logical pixels per
//! image pixel.

use crate::geometry::{Point, Rect, Size};

/// Smallest and largest zoom, as a fraction of actual size.
pub const MIN_ZOOM: f64 = 0.05;
pub const MAX_ZOOM: f64 = 16.0;

/// The zoom steps of Zoom In and Zoom Out, as fractions of actual size.
pub const STEPS: [f64; 15] = [
    0.05, 0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 1.0, 1.5, 2.0, 3.0, 4.0, 6.0, 8.0, 16.0,
];

/// Free space kept around the image when it is fitted, in logical pixels.
pub const FIT_MARGIN: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Viewport {
    /// Logical pixels per image pixel.
    scale: f64,
    /// Where image pixel (0, 0) lands on screen.
    origin: Point,
    /// Still fitted to the window: a resize fits again (ED-08).
    fitted: bool,
}

impl Viewport {
    /// The best fit for `area` (the part of the image shown, in image
    /// pixels) in a canvas of `canvas` logical pixels at `device_scale`:
    /// as large as fits inside the margin, never above 100%, centred.
    pub fn fit(area: Rect, canvas: Size, device_scale: f64) -> Self {
        let ds = sane_scale(device_scale);
        let room_w = (canvas.w - 2.0 * FIT_MARGIN).max(1.0);
        let room_h = (canvas.h - 2.0 * FIT_MARGIN).max(1.0);
        let mut zoom: f64 = 1.0;
        if area.w > 0.0 && area.h > 0.0 {
            zoom = zoom.min(room_w * ds / area.w).min(room_h * ds / area.h);
        }
        let zoom = zoom.clamp(MIN_ZOOM, MAX_ZOOM);
        let mut v = Self {
            scale: zoom / ds,
            origin: Point::new(0.0, 0.0),
            fitted: true,
        };
        v.center_on(area, canvas);
        v
    }

    /// Logical pixels per image pixel.
    pub fn scale(&self) -> f64 {
        self.scale
    }

    pub fn origin(&self) -> Point {
        self.origin
    }

    pub fn is_fitted(&self) -> bool {
        self.fitted
    }

    /// The zoom as a fraction of actual size (1.0 is 100%).
    pub fn zoom(&self, device_scale: f64) -> f64 {
        self.scale * sane_scale(device_scale)
    }

    /// The zoom as the percentage shown in the zoom cluster.
    pub fn percent(&self, device_scale: f64) -> u32 {
        (self.zoom(device_scale) * 100.0).round() as u32
    }

    pub fn to_image(&self, p: Point) -> Point {
        Point::new(
            (p.x - self.origin.x) / self.scale,
            (p.y - self.origin.y) / self.scale,
        )
    }

    pub fn to_screen(&self, p: Point) -> Point {
        Point::new(
            self.origin.x + p.x * self.scale,
            self.origin.y + p.y * self.scale,
        )
    }

    /// Where `area` of the image lands on screen.
    pub fn rect_to_screen(&self, area: Rect) -> Rect {
        let a = self.to_screen(Point::new(area.x, area.y));
        Rect::new(a.x, a.y, area.w * self.scale, area.h * self.scale)
    }

    /// Sets the zoom (fraction of actual size), keeping the image point
    /// under `anchor` where it is (zoom at the pointer, ED-10).
    pub fn zoom_at(&mut self, zoom: f64, anchor: Point, device_scale: f64) {
        let ds = sane_scale(device_scale);
        let fixed = self.to_image(anchor);
        self.scale = zoom.clamp(MIN_ZOOM, MAX_ZOOM) / ds;
        self.origin = Point::new(
            anchor.x - fixed.x * self.scale,
            anchor.y - fixed.y * self.scale,
        );
        self.fitted = false;
    }

    /// Moves the image by a scroll or drag, in logical pixels.
    pub fn pan(&mut self, dx: f64, dy: f64) {
        self.origin = self.origin.offset(dx, dy);
        self.fitted = false;
    }

    /// Keeps `area` reachable: an image smaller than the canvas is centred
    /// on that axis; a larger one cannot be scrolled past its edges by more
    /// than the fit margin.
    pub fn clamp(&mut self, area: Rect, canvas: Size) {
        let shown = self.rect_to_screen(area);
        let axis = |pos: f64, len: f64, room: f64| -> f64 {
            if len + 2.0 * FIT_MARGIN <= room {
                (room - len) / 2.0
            } else {
                pos.clamp(room - len - FIT_MARGIN, FIT_MARGIN)
            }
        };
        let x = axis(shown.x, shown.w, canvas.w);
        let y = axis(shown.y, shown.h, canvas.h);
        self.origin = self.origin.offset(x - shown.x, y - shown.y);
    }

    fn center_on(&mut self, area: Rect, canvas: Size) {
        let (w, h) = (area.w * self.scale, area.h * self.scale);
        self.origin = Point::new(
            (canvas.w - w) / 2.0 - area.x * self.scale,
            (canvas.h - h) / 2.0 - area.y * self.scale,
        );
    }
}

/// The next zoom step above `zoom`.
pub fn step_in(zoom: f64) -> f64 {
    STEPS
        .iter()
        .copied()
        .find(|s| *s > zoom * 1.001)
        .unwrap_or(MAX_ZOOM)
}

/// The next zoom step below `zoom`.
pub fn step_out(zoom: f64) -> f64 {
    STEPS
        .iter()
        .rev()
        .copied()
        .find(|s| *s < zoom * 0.999)
        .unwrap_or(MIN_ZOOM)
}

fn sane_scale(s: f64) -> f64 {
    if s.is_finite() && s > 0.0 { s } else { 1.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-6
    }

    #[test]
    fn a_4k_capture_opens_fully_visible() {
        let area = Rect::new(0.0, 0.0, 3840.0, 2160.0);
        let canvas = Size::new(1100.0, 700.0);
        let v = Viewport::fit(area, canvas, 1.0);
        let shown = v.rect_to_screen(area);
        assert!(shown.x >= FIT_MARGIN - 1e-6 && shown.y >= FIT_MARGIN - 1e-6);
        assert!(shown.right() <= canvas.w - FIT_MARGIN + 1e-6);
        assert!(shown.bottom() <= canvas.h - FIT_MARGIN + 1e-6);
        assert!(v.is_fitted());
        assert!(v.percent(1.0) < 100);
    }

    #[test]
    fn a_small_capture_opens_at_100_percent_centred() {
        let area = Rect::new(0.0, 0.0, 300.0, 200.0);
        let canvas = Size::new(1000.0, 600.0);
        let v = Viewport::fit(area, canvas, 1.0);
        assert_eq!(v.percent(1.0), 100);
        let shown = v.rect_to_screen(area);
        assert_eq!(shown, Rect::new(350.0, 200.0, 300.0, 200.0));
    }

    #[test]
    fn hundred_percent_is_one_device_pixel_on_a_scaled_monitor() {
        let area = Rect::new(0.0, 0.0, 600.0, 400.0);
        let v = Viewport::fit(area, Size::new(1000.0, 800.0), 2.0);
        assert_eq!(v.percent(2.0), 100);
        assert!(close(v.scale(), 0.5));
    }

    #[test]
    fn a_crop_is_fitted_and_centred_by_itself() {
        let crop = Rect::new(1000.0, 500.0, 200.0, 100.0);
        let v = Viewport::fit(crop, Size::new(800.0, 600.0), 1.0);
        assert_eq!(
            v.rect_to_screen(crop),
            Rect::new(300.0, 250.0, 200.0, 100.0)
        );
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let area = Rect::new(0.0, 0.0, 2000.0, 1000.0);
        let mut v = Viewport::fit(area, Size::new(1000.0, 600.0), 1.0);
        let anchor = Point::new(400.0, 300.0);
        let before = v.to_image(anchor);
        v.zoom_at(2.0, anchor, 1.0);
        let after = v.to_image(anchor);
        assert!(close(before.x, after.x) && close(before.y, after.y));
        assert!(!v.is_fitted());
        assert_eq!(v.percent(1.0), 200);
    }

    #[test]
    fn screen_and_image_round_trip() {
        let mut v = Viewport::fit(
            Rect::new(0.0, 0.0, 500.0, 500.0),
            Size::new(900.0, 700.0),
            1.25,
        );
        v.pan(13.0, -7.0);
        let p = Point::new(123.4, 56.7);
        let back = v.to_image(v.to_screen(p));
        assert!(close(p.x, back.x) && close(p.y, back.y));
    }

    #[test]
    fn steps_go_up_and_down() {
        assert_eq!(step_in(1.0), 1.5);
        assert_eq!(step_out(1.0), 0.75);
        assert_eq!(step_in(0.8), 1.0);
        assert_eq!(step_out(0.8), 0.75);
        assert_eq!(step_in(MAX_ZOOM), MAX_ZOOM);
        assert_eq!(step_out(MIN_ZOOM), MIN_ZOOM);
    }

    #[test]
    fn clamp_centres_a_small_image_and_bounds_a_large_one() {
        let small = Rect::new(0.0, 0.0, 100.0, 100.0);
        let canvas = Size::new(800.0, 600.0);
        let mut v = Viewport::fit(small, canvas, 1.0);
        v.pan(500.0, 500.0);
        v.clamp(small, canvas);
        assert_eq!(
            v.rect_to_screen(small),
            Rect::new(350.0, 250.0, 100.0, 100.0)
        );

        let large = Rect::new(0.0, 0.0, 4000.0, 3000.0);
        let mut v = Viewport::fit(large, canvas, 1.0);
        v.zoom_at(1.0, Point::new(400.0, 300.0), 1.0);
        v.pan(10_000.0, 10_000.0);
        v.clamp(large, canvas);
        let shown = v.rect_to_screen(large);
        assert!(close(shown.x, FIT_MARGIN) && close(shown.y, FIT_MARGIN));
        v.pan(-100_000.0, -100_000.0);
        v.clamp(large, canvas);
        let shown = v.rect_to_screen(large);
        assert!(close(shown.right(), canvas.w - FIT_MARGIN));
        assert!(close(shown.bottom(), canvas.h - FIT_MARGIN));
    }
}
