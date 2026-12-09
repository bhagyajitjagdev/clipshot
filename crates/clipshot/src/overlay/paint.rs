//! Drawing one monitor's view of the overlay through the snapshot API:
//! frame, shade, selection, guides and magnifier (OV-01, OV-03 to OV-06,
//! OV-18, OV-19).

use clipshot_core::docking;
use clipshot_core::geometry::{ImageMap, Monitor, Point, Rect, Size};
use clipshot_core::selection;
use gtk::prelude::*;
use gtk::{gdk, graphene, gsk};

use super::ViewState;

/// What a view draws besides its state: the frame and where it lies.
pub struct Scene {
    pub frame: gdk::Texture,
    /// The whole frame's place relative to this monitor, in logical pixels.
    pub frame_bounds: graphene::Rect,
    pub monitor: Monitor,
    pub map: ImageMap,
}

impl Drop for Scene {
    fn drop(&mut self) {
        log::debug!("scene freed");
    }
}

const WHITE: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
const BLACK: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 1.0);
/// Dark line outside the white border (OV-04).
const OUTLINE: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.5);
/// Ring around handles and grips.
const RING: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.35);
const HANDLE_SHADOW: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.5);
/// Dark half of the two-tone guides (OV-18).
const GUIDE_DARK: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.6);
const LOUPE_GRID: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 0.14);
const LOUPE_OUTLINE: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.55);
const LOUPE_SHADOW: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.45);
/// Visual size of a corner handle (its hit target is 24 px).
const HANDLE: f32 = 12.0;
/// Edge grips are drawn on edges at least this long (OV-06).
const GRIP_MIN_EDGE: f64 = 64.0;
/// Below this size handles move outside the corners so they do not cover
/// the content.
const SMALL: f64 = 48.0;

/// The magnifier: 124 px box with a 2 px border, so 120 px inside showing
/// 15 x 15 source pixels at 8x (OV-19).
pub const LOUPE_BOX: f32 = 124.0;
pub const LOUPE_ZOOM: f32 = 8.0;
const LOUPE_CELLS_BEFORE: f32 = 7.0;
/// Box plus the caption below it, for placement.
pub const LOUPE_SIZE: Size = Size::new(124.0, 160.0);

fn rect(r: Rect) -> graphene::Rect {
    graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
}

/// Where the magnifier box goes for a pointer at `p`.
pub fn loupe_origin(p: Point, bounds: Rect) -> Point {
    docking::place_loupe(p, LOUPE_SIZE, bounds)
}

pub fn paint(s: &gtk::Snapshot, scene: &Scene, state: &ViewState, w: f32, h: f32) {
    let all = graphene::Rect::new(0.0, 0.0, w, h);
    s.push_clip(&all);
    draw_frame(s, scene);

    let selection = state
        .selection
        .rect()
        .filter(|_| state.selection.state() != selection::State::Ready);
    // Shade: 20% everywhere when ready, 50% outside the selection, cross-faded.
    // A hovered window stays clear, with a dashed outline (CF-18).
    let t = state.shade.clamp(0.0, 1.0) as f32;
    let hovered = state.hovered().map(|(r, _)| r);
    if t < 1.0 {
        let ready = gdk::RGBA::new(0.0, 0.0, 0.0, 0.2 * (1.0 - t));
        match hovered {
            Some(r) => shade_around(s, r, &ready, w, h),
            None => s.append_color(&ready, &all),
        }
    }
    if let Some(r) = hovered {
        paint_window_outline(s, r);
    }
    if let Some(r) = selection.filter(|_| t > 0.0) {
        let shade = gdk::RGBA::new(0.0, 0.0, 0.0, 0.5 * t);
        let (x0, y0, x1, y1) = (r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32);
        for band in [
            graphene::Rect::new(0.0, 0.0, w, y0),
            graphene::Rect::new(0.0, y1, w, h - y1),
            graphene::Rect::new(0.0, y0, x0, y1 - y0),
            graphene::Rect::new(x1, y0, w - x1, y1 - y0),
        ] {
            if band.width() > 0.0 && band.height() > 0.0 {
                s.append_color(&shade, &band);
            }
        }
    }
    if let Some(r) = selection {
        let hc = state.high_contrast;
        if state.flash > 0.0 {
            let white = gdk::RGBA::new(1.0, 1.0, 1.0, 0.2 * state.flash as f32);
            s.append_color(&white, &rect(r));
        }
        paint_selection(s, r, hc);
    }
    // The previous selection, as a two-tone dashed outline (OV-27).
    if let Some(g) = state
        .selection
        .ghost()
        .filter(|_| state.selection.state() == selection::State::Ready)
    {
        paint_ghost(s, g);
    }
    if let Some(p) = state.pointer.filter(|_| state.guides_visible()) {
        paint_guides(s, p, w, h);
    }
    if let Some(p) = state.pointer.filter(|_| state.loupe_visible()) {
        paint_loupe(s, scene, p, Rect::new(0.0, 0.0, f64::from(w), f64::from(h)));
    }
    s.pop();
}

/// Shades everything but `r`.
fn shade_around(s: &gtk::Snapshot, r: Rect, color: &gdk::RGBA, w: f32, h: f32) {
    let (x0, y0, x1, y1) = (r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32);
    for band in [
        graphene::Rect::new(0.0, 0.0, w, y0),
        graphene::Rect::new(0.0, y1, w, h - y1),
        graphene::Rect::new(0.0, y0, x0, y1 - y0),
        graphene::Rect::new(x1, y0, w - x1, y1 - y0),
    ] {
        if band.width() > 0.0 && band.height() > 0.0 {
            s.append_color(color, &band);
        }
    }
}

/// A hovered window: a 2 px dashed white outline just inside its edge and
/// a 1 px dark line outside it, so it shows on light and dark windows
/// (mockup "Window outline").
fn paint_window_outline(s: &gtk::Snapshot, r: Rect) {
    let outer = gsk::PathBuilder::new();
    outer.add_rect(&rect(r.inflate(0.5)));
    s.append_stroke(&outer.to_path(), &gsk::Stroke::new(1.0), &OUTLINE);
    let inner = gsk::PathBuilder::new();
    inner.add_rect(&rect(r.inflate(-1.0)));
    let dashed = gsk::Stroke::new(2.0);
    dashed.set_dash(&[6.0, 4.0]);
    s.append_stroke(&inner.to_path(), &dashed, &WHITE);
}

/// Draws the frame so that one image pixel lands on one device pixel on a
/// monitor at the image scale (C1, C2, R4).
///
/// Given logical bounds smaller than the texture, GSK treats the texture as
/// minified and filters it down to logical resolution before the device
/// scale enlarges it again, which made the frozen frame soft at 200%. So the
/// texture is drawn at its own pixel size inside a transform that scales by
/// the inverse of the image scale: GSK then sees no minification, and the
/// window's device scale maps it 1:1. On a monitor below the image scale
/// (mixed scales, L10) the same drawing shrinks it with nearest-neighbour.
fn draw_frame(s: &gtk::Snapshot, scene: &Scene) {
    let k = scene.map.scale() as f32;
    let b = scene.frame_bounds;
    s.save();
    s.translate(&graphene::Point::new(b.x(), b.y()));
    s.scale(1.0 / k, 1.0 / k);
    let pixels = graphene::Rect::new(
        0.0,
        0.0,
        scene.frame.width() as f32,
        scene.frame.height() as f32,
    );
    s.append_scaled_texture(&scene.frame, gsk::ScalingFilter::Nearest, &pixels);
    s.restore();
}

/// Border: 2 px white inside the selection and a 1 px dark line outside it,
/// so one of the two shows on any content (OV-04). Then the handles and
/// grips (OV-05, OV-06).
fn paint_selection(s: &gtk::Snapshot, r: Rect, high_contrast: bool) {
    // High contrast: a 3 px border and 2 px dark rings (F-04).
    let (border, ring) = if high_contrast {
        (3.0, 2.0)
    } else {
        (2.0, 1.0)
    };
    let outer = gsk::RoundedRect::from_rect(rect(r.inflate(f64::from(ring))), 0.0);
    let outline = if high_contrast { BLACK } else { OUTLINE };
    s.append_border(&outer, &[ring; 4], &[outline; 4]);
    let inner = gsk::RoundedRect::from_rect(rect(r), 0.0);
    s.append_border(&inner, &[border; 4], &[WHITE; 4]);

    // Handle centres sit on the white border's midline, or outside the
    // corners for a small selection.
    let out = if r.w < SMALL || r.h < SMALL {
        -6.0
    } else {
        1.0
    };
    let corners = [
        (r.x + out, r.y + out),
        (r.right() - out, r.y + out),
        (r.x + out, r.bottom() - out),
        (r.right() - out, r.bottom() - out),
    ];
    for (cx, cy) in corners {
        let disc = graphene::Rect::new(
            cx as f32 - HANDLE / 2.0,
            cy as f32 - HANDLE / 2.0,
            HANDLE,
            HANDLE,
        );
        knob(s, disc, HANDLE / 2.0, true, ring);
    }
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    if r.w >= GRIP_MIN_EDGE {
        for y in [r.y + 1.0, r.bottom() - 1.0] {
            knob(
                s,
                graphene::Rect::new(cx as f32 - 8.0, y as f32 - 3.0, 16.0, 6.0),
                3.0,
                false,
                ring,
            );
        }
    }
    if r.h >= GRIP_MIN_EDGE {
        for x in [r.x + 1.0, r.right() - 1.0] {
            knob(
                s,
                graphene::Rect::new(x as f32 - 3.0, cy as f32 - 8.0, 6.0, 16.0),
                3.0,
                false,
                ring,
            );
        }
    }
}

/// A white handle or grip with a thin dark ring, and a soft shadow for
/// handles.
fn knob(s: &gtk::Snapshot, bounds: graphene::Rect, radius: f32, shadow: bool, ring_width: f32) {
    let shape = gsk::RoundedRect::from_rect(bounds, radius);
    if shadow {
        s.append_outset_shadow(&shape, &HANDLE_SHADOW, 0.0, 1.0, 0.0, 4.0);
    }
    let ring = gsk::RoundedRect::from_rect(
        graphene::Rect::new(
            bounds.x() - ring_width,
            bounds.y() - ring_width,
            bounds.width() + 2.0 * ring_width,
            bounds.height() + 2.0 * ring_width,
        ),
        radius + ring_width,
    );
    let colour = if ring_width > 1.0 { BLACK } else { RING };
    s.append_border(&ring, &[ring_width; 4], &[colour; 4]);
    s.push_rounded_clip(&shape);
    s.append_color(&WHITE, &bounds);
    s.pop();
}

/// Full-length lines through the pointer, alternating white and dark every
/// 4 px so they show on white, black and mid-grey alike (OV-18).
fn paint_guides(s: &gtk::Snapshot, p: Point, w: f32, h: f32) {
    let stops = [
        gsk::ColorStop::new(0.0, WHITE),
        gsk::ColorStop::new(0.5, WHITE),
        gsk::ColorStop::new(0.5, GUIDE_DARK),
        gsk::ColorStop::new(1.0, GUIDE_DARK),
    ];
    let (x, y) = (p.x.floor() as f32, p.y.floor() as f32);
    s.append_repeating_linear_gradient(
        &graphene::Rect::new(0.0, y, w, 1.0),
        &graphene::Point::new(0.0, y),
        &graphene::Point::new(8.0, y),
        &stops,
    );
    s.append_repeating_linear_gradient(
        &graphene::Rect::new(x, 0.0, 1.0, h),
        &graphene::Point::new(x, 0.0),
        &graphene::Point::new(x, 8.0),
        &stops,
    );
}

/// A dashed outline in the guides' white and dark, 1 px wide.
fn paint_ghost(s: &gtk::Snapshot, r: Rect) {
    let stops = [
        gsk::ColorStop::new(0.0, WHITE),
        gsk::ColorStop::new(0.5, WHITE),
        gsk::ColorStop::new(0.5, GUIDE_DARK),
        gsk::ColorStop::new(1.0, GUIDE_DARK),
    ];
    let (x0, y0, x1, y1) = (
        r.x as f32,
        r.y as f32,
        r.right() as f32 - 1.0,
        r.bottom() as f32 - 1.0,
    );
    let (w, h) = (r.w as f32, r.h as f32);
    for (bounds, start, end) in [
        (
            graphene::Rect::new(x0, y0, w, 1.0),
            (x0, y0),
            (x0 + 8.0, y0),
        ),
        (
            graphene::Rect::new(x0, y1, w, 1.0),
            (x0, y1),
            (x0 + 8.0, y1),
        ),
        (
            graphene::Rect::new(x0, y0, 1.0, h),
            (x0, y0),
            (x0, y0 + 8.0),
        ),
        (
            graphene::Rect::new(x1, y0, 1.0, h),
            (x1, y0),
            (x1, y0 + 8.0),
        ),
    ] {
        s.append_repeating_linear_gradient(
            &bounds,
            &graphene::Point::new(start.0, start.1),
            &graphene::Point::new(end.0, end.1),
            &stops,
        );
    }
}

/// 8x nearest-neighbour view of the frame around the pointer, with a pixel
/// grid and the centre pixel outlined (OV-19, CF-02).
fn paint_loupe(s: &gtk::Snapshot, scene: &Scene, p: Point, bounds: Rect) {
    let global = p.offset(scene.monitor.logical.x, scene.monitor.logical.y);
    let Some((ix, iy)) = scene.map.pixel_at(global) else {
        return;
    };
    let o = loupe_origin(p, bounds);
    let (ox, oy) = (o.x as f32, o.y as f32);
    let outer_rect = graphene::Rect::new(ox, oy, LOUPE_BOX, LOUPE_BOX);
    let outer = gsk::RoundedRect::from_rect(outer_rect, 15.0);
    s.append_outset_shadow(&outer, &LOUPE_SHADOW, 0.0, 4.0, 0.0, 14.0);

    let inner_rect = graphene::Rect::new(ox + 2.0, oy + 2.0, LOUPE_BOX - 4.0, LOUPE_BOX - 4.0);
    let inner = gsk::RoundedRect::from_rect(inner_rect, 13.0);
    s.push_rounded_clip(&inner);
    s.append_color(&BLACK, &inner_rect);
    // The pointer's image pixel fills the centre cell.
    let (iw, ih) = (scene.frame.width() as f32, scene.frame.height() as f32);
    let cell0 = LOUPE_CELLS_BEFORE * LOUPE_ZOOM;
    let tex = graphene::Rect::new(
        inner_rect.x() + cell0 - ix as f32 * LOUPE_ZOOM,
        inner_rect.y() + cell0 - iy as f32 * LOUPE_ZOOM,
        iw * LOUPE_ZOOM,
        ih * LOUPE_ZOOM,
    );
    s.append_scaled_texture(&scene.frame, gsk::ScalingFilter::Nearest, &tex);
    // Grid lines between source pixels.
    let n = (inner_rect.width() / LOUPE_ZOOM) as i32;
    for i in 1..n {
        let d = i as f32 * LOUPE_ZOOM;
        s.append_color(
            &LOUPE_GRID,
            &graphene::Rect::new(inner_rect.x() + d, inner_rect.y(), 1.0, inner_rect.height()),
        );
        s.append_color(
            &LOUPE_GRID,
            &graphene::Rect::new(inner_rect.x(), inner_rect.y() + d, inner_rect.width(), 1.0),
        );
    }
    // The centre pixel: 1 px white inside the cell, 1 px black around it.
    let centre = graphene::Rect::new(
        inner_rect.x() + cell0,
        inner_rect.y() + cell0,
        LOUPE_ZOOM,
        LOUPE_ZOOM,
    );
    let around = graphene::Rect::new(
        centre.x() - 1.0,
        centre.y() - 1.0,
        LOUPE_ZOOM + 2.0,
        LOUPE_ZOOM + 2.0,
    );
    s.append_border(
        &gsk::RoundedRect::from_rect(around, 0.0),
        &[1.0; 4],
        &[BLACK; 4],
    );
    s.append_border(
        &gsk::RoundedRect::from_rect(centre, 0.0),
        &[1.0; 4],
        &[WHITE; 4],
    );
    s.pop();

    s.append_border(&outer, &[2.0; 4], &[WHITE; 4]);
    let outline = gsk::RoundedRect::from_rect(
        graphene::Rect::new(ox - 1.0, oy - 1.0, LOUPE_BOX + 2.0, LOUPE_BOX + 2.0),
        16.0,
    );
    s.append_border(&outline, &[1.0; 4], &[LOUPE_OUTLINE; 4]);
}
