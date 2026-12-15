//! Draws the capture and its marks as GTK render nodes. The canvas shows
//! these nodes under its zoom, and export renders the very same nodes at
//! 1:1, so what is copied is what was on screen (ED-31, A10).
//!
//! Marks are vector paths, sharp at any zoom. Redaction is computed from
//! the original pixels, never from what is drawn over them (E-06), and the
//! highlighter darkens whatever lies under it (E-11).

use std::collections::HashMap;

use clipshot_core::annotation::{
    Document, Fill, Object, ObjectId, RedactMode, Rgba, Shape, SharedImage, StrokeSize, TextStyle,
};
use clipshot_core::geometry::{PixelRect, Point, Rect};
use clipshot_core::pixels::{self, Image};
use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use super::text;

pub fn rgba(c: Rgba) -> gdk::RGBA {
    gdk::RGBA::new(
        f32::from(c.r) / 255.0,
        f32::from(c.g) / 255.0,
        f32::from(c.b) / 255.0,
        f32::from(c.a) / 255.0,
    )
}

pub fn grect(r: Rect) -> graphene::Rect {
    graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)
}

/// Textures made from pixels: redaction patches and pasted pictures.
#[derive(Default)]
pub struct Cache {
    redact: HashMap<ObjectId, (RedactKey, gdk::Texture)>,
    images: HashMap<usize, (SharedImage, gdk::Texture)>,
    /// Whether the capture under each highlighter is mostly dark.
    dark: HashMap<ObjectId, (PixelRect, bool)>,
}

#[derive(Clone, Copy, PartialEq)]
struct RedactKey {
    area: PixelRect,
    mode: RedactMode,
    strength: StrokeSize,
    color: Rgba,
}

impl Cache {
    /// Drops textures of objects that are gone.
    fn prune(&mut self, doc: &Document) {
        let objects = doc.objects();
        self.redact
            .retain(|id, _| objects.iter().any(|o| o.id == *id));
        self.dark
            .retain(|id, _| objects.iter().any(|o| o.id == *id));
        self.images.retain(|_, (img, _)| {
            objects
                .iter()
                .any(|o| matches!(&o.shape, Shape::Image { image, .. } if image == img))
        });
    }

    fn redaction(
        &mut self,
        base: &Image,
        obj: &Object,
        scale: f64,
    ) -> Option<(gdk::Texture, PixelRect)> {
        let Shape::Redact {
            rect,
            mode,
            strength,
        } = &obj.shape
        else {
            return None;
        };
        let area = PixelRect::from_rect_clamped(*rect, base.width(), base.height())?;
        let key = RedactKey {
            area,
            mode: *mode,
            strength: *strength,
            color: obj.style.color,
        };
        if let Some((k, t)) = self.redact.get(&obj.id)
            && *k == key
        {
            return Some((t.clone(), area));
        }
        let patch = pixels::redact_patch(base, area, *mode, *strength, obj.style.color, scale)?;
        let texture = texture_from(patch);
        self.redact.insert(obj.id, (key, texture.clone()));
        Some((texture, area))
    }

    /// Whether the capture under a highlighter is mostly dark, sampled on
    /// a grid of every third pixel.
    fn is_dark(&mut self, base: &Image, obj: &Object, scale: f64) -> bool {
        let r = obj.shape.visual_bounds(&obj.style, scale);
        let Some(area) = PixelRect::from_rect_clamped(r, base.width(), base.height()) else {
            return false;
        };
        if let Some((a, dark)) = self.dark.get(&obj.id)
            && *a == area
        {
            return *dark;
        }
        let (mut sum, mut n) = (0.0, 0u32);
        for y in (area.y..area.bottom()).step_by(3) {
            for x in (area.x..area.right()).step_by(3) {
                let p = base.pixel(x, y);
                sum += 0.2126 * f64::from(p.r) + 0.7152 * f64::from(p.g) + 0.0722 * f64::from(p.b);
                n += 1;
            }
        }
        let dark = n > 0 && sum / f64::from(n) < 128.0;
        self.dark.insert(obj.id, (area, dark));
        dark
    }

    fn image(&mut self, img: &SharedImage) -> gdk::Texture {
        if let Some((_, t)) = self.images.get(&img.key()) {
            return t.clone();
        }
        let texture = texture_from((*img.0).clone());
        self.images
            .insert(img.key(), (img.clone(), texture.clone()));
        texture
    }
}

pub fn texture_from(image: Image) -> gdk::Texture {
    let (w, h, stride) = (image.width() as i32, image.height() as i32, image.stride());
    let bytes = glib::Bytes::from_owned(image.into_data());
    gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &bytes, stride).upcast()
}

/// What a scene is drawn from.
pub struct Sources<'a> {
    pub doc: &'a Document,
    /// The capture as shown.
    pub base: &'a gdk::Texture,
    /// The capture's pixels, for redaction.
    pub pixels: &'a Image,
}

/// The capture and every mark, in image pixels, as one node. `filter`
/// scales the capture (nearest when zoomed in, so pixels stay crisp).
pub fn scene(
    src: &Sources,
    cache: &mut Cache,
    filter: gsk::ScalingFilter,
) -> Option<gsk::RenderNode> {
    cache.prune(src.doc);
    let scale = src.doc.scale();
    let base = {
        let s = gtk::Snapshot::new();
        let bounds =
            graphene::Rect::new(0.0, 0.0, src.base.width() as f32, src.base.height() as f32);
        s.append_scaled_texture(src.base, filter, &bounds);
        s.to_node()?
    };
    let mut below = base;
    let mut layer: Vec<gsk::RenderNode> = Vec::new();
    for obj in src.doc.objects() {
        let s = gtk::Snapshot::new();
        // A highlighter darkens light areas, so dark text stays crisp
        // (E-11); over dark areas darkening shows nothing, so there it is
        // a translucent tint instead.
        let highlighter = matches!(obj.shape, Shape::Highlighter { .. });
        let tint = highlighter && cache.is_dark(src.pixels, obj, scale);
        let darken = highlighter && !tint;
        draw_object(&s, src, cache, obj, scale, tint);
        let Some(node) = s.to_node() else {
            continue;
        };
        if darken {
            // Blend against everything below, so dark text stays dark.
            if !layer.is_empty() {
                layer.insert(0, below);
                below = gsk::ContainerNode::new(&layer).upcast();
                layer = Vec::new();
            }
            below = gsk::BlendNode::new(&below, &node, gsk::BlendMode::Darken).upcast();
        } else {
            layer.push(node);
        }
    }
    if layer.is_empty() {
        return Some(below);
    }
    layer.insert(0, below);
    Some(gsk::ContainerNode::new(&layer).upcast())
}

fn draw_object(
    s: &gtk::Snapshot,
    src: &Sources,
    cache: &mut Cache,
    obj: &Object,
    scale: f64,
    tint: bool,
) {
    let shadow =
        obj.style.shadow && !matches!(obj.shape, Shape::Highlighter { .. } | Shape::Redact { .. });
    if shadow {
        s.push_shadow(&[gsk::Shadow::new(
            gdk::RGBA::new(0.0, 0.0, 0.0, 0.45),
            0.0,
            (2.0 * scale) as f32,
            (6.0 * scale) as f32,
        )]);
    }
    let color = rgba(obj.style.color);
    let w = obj.style.stroke.line_width(scale);
    match &obj.shape {
        Shape::Rectangle {
            rect,
            corner_radius,
        } => {
            let path = rect_path(*rect, *corner_radius);
            fill_and_stroke(s, &path, obj.style.fill, color, w);
        }
        Shape::Ellipse { rect } => {
            let path = ellipse_path(*rect);
            fill_and_stroke(s, &path, obj.style.fill, color, w);
        }
        Shape::Line { from, to } => {
            let b = gsk::PathBuilder::new();
            b.move_to(from.x as f32, from.y as f32);
            b.line_to(to.x as f32, to.y as f32);
            s.append_stroke(&b.to_path(), &round_stroke(w), &color);
        }
        Shape::Arrow { from, to } => draw_arrow(s, *from, *to, w, color),
        Shape::Pen { points } => {
            s.append_stroke(&smooth_path(points), &round_stroke(w), &color);
        }
        Shape::Highlighter { points } => {
            let hw = obj.style.stroke.highlighter_width(scale);
            let mut c = color;
            if tint {
                c.set_alpha(color.alpha() * 0.5);
            }
            s.append_stroke(&smooth_path(points), &round_stroke(hw), &c);
        }
        Shape::Text { origin, .. } => draw_text(s, &obj.shape, *origin, obj.style.color),
        Shape::Step { center, size } => {
            let r = size.step_radius(scale);
            let label = src.doc.step_text(obj.id).unwrap_or_default();
            draw_step(s, *center, r, &label, obj.style.color, scale);
        }
        Shape::Redact { .. } => {
            if let Some((texture, area)) = cache.redaction(src.pixels, obj, scale) {
                s.append_texture(&texture, &grect(area.to_rect()));
            }
        }
        Shape::Image { rect, image } => {
            let texture = cache.image(image);
            s.append_scaled_texture(&texture, gsk::ScalingFilter::Trilinear, &grect(*rect));
        }
    }
    if shadow {
        s.pop();
    }
}

fn round_stroke(width: f64) -> gsk::Stroke {
    let st = gsk::Stroke::new(width as f32);
    st.set_line_cap(gsk::LineCap::Round);
    st.set_line_join(gsk::LineJoin::Round);
    st
}

fn rect_path(r: Rect, radius: f64) -> gsk::Path {
    let b = gsk::PathBuilder::new();
    if radius > 0.0 {
        b.add_rounded_rect(&gsk::RoundedRect::from_rect(grect(r), radius as f32));
    } else {
        b.add_rect(&grect(r));
    }
    b.to_path()
}

fn ellipse_path(r: Rect) -> gsk::Path {
    let (cx, cy) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let (rx, ry) = (r.w / 2.0, r.h / 2.0);
    let k = std::f32::consts::FRAC_1_SQRT_2;
    let b = gsk::PathBuilder::new();
    let f = |v: f64| v as f32;
    b.move_to(f(cx + rx), f(cy));
    b.conic_to(f(cx + rx), f(cy + ry), f(cx), f(cy + ry), k);
    b.conic_to(f(cx - rx), f(cy + ry), f(cx - rx), f(cy), k);
    b.conic_to(f(cx - rx), f(cy - ry), f(cx), f(cy - ry), k);
    b.conic_to(f(cx + rx), f(cy - ry), f(cx + rx), f(cy), k);
    b.close();
    b.to_path()
}

/// Solid fills with the colour; Tint fills with it at a quarter strength;
/// both keep the outline.
fn fill_and_stroke(s: &gtk::Snapshot, path: &gsk::Path, fill: Fill, color: gdk::RGBA, w: f64) {
    match fill {
        Fill::None => {}
        Fill::Solid => s.append_fill(path, gsk::FillRule::Winding, &color),
        Fill::Tint => {
            let mut tint = color;
            tint.set_alpha(color.alpha() * 0.25);
            s.append_fill(path, gsk::FillRule::Winding, &tint);
        }
    }
    let st = gsk::Stroke::new(w as f32);
    st.set_line_join(gsk::LineJoin::Round);
    s.append_stroke(path, &st, &color);
}

/// A freehand stroke through the midpoints of its samples, so the pen's
/// corners come out smooth (E-11).
fn smooth_path(points: &[Point]) -> gsk::Path {
    let b = gsk::PathBuilder::new();
    let f = |v: f64| v as f32;
    match points {
        [] => {}
        [only] => {
            b.move_to(f(only.x), f(only.y));
            b.line_to(f(only.x + 0.01), f(only.y));
        }
        [first, rest @ ..] => {
            b.move_to(f(first.x), f(first.y));
            if rest.len() == 1 {
                b.line_to(f(rest[0].x), f(rest[0].y));
            } else {
                for pair in points[1..].windows(2) {
                    let (c, n) = (pair[0], pair[1]);
                    let mid = Point::new((c.x + n.x) / 2.0, (c.y + n.y) / 2.0);
                    b.quad_to(f(c.x), f(c.y), f(mid.x), f(mid.y));
                }
                if let Some(last) = points.last() {
                    b.line_to(f(last.x), f(last.y));
                }
            }
        }
    }
    b.to_path()
}

/// Arrow head length for a line width; the head stays readable on thin
/// lines.
fn head_length(w: f64) -> f64 {
    (w * 4.5).max(w + 9.0)
}

fn draw_arrow(s: &gtk::Snapshot, from: Point, to: Point, w: f64, color: gdk::RGBA) {
    let (dx, dy) = (to.x - from.x, to.y - from.y);
    let len = dx.hypot(dy);
    if len < 0.5 {
        return;
    }
    let (ux, uy) = (dx / len, dy / len);
    let head = head_length(w).min(len);
    let half = head * 0.45;
    let base = Point::new(to.x - ux * head, to.y - uy * head);
    let f = |v: f64| v as f32;
    // The shaft stops inside the head, so its round cap never shows.
    let shaft_end = Point::new(to.x - ux * head * 0.6, to.y - uy * head * 0.6);
    let b = gsk::PathBuilder::new();
    b.move_to(f(from.x), f(from.y));
    b.line_to(f(shaft_end.x), f(shaft_end.y));
    s.append_stroke(&b.to_path(), &round_stroke(w), &color);
    let h = gsk::PathBuilder::new();
    h.move_to(f(to.x), f(to.y));
    h.line_to(f(base.x - uy * half), f(base.y + ux * half));
    h.line_to(f(base.x + uy * half), f(base.y - ux * half));
    h.close();
    let path = h.to_path();
    s.append_fill(&path, gsk::FillRule::Winding, &color);
    s.append_stroke(&path, &round_stroke((w * 0.8).max(1.0)), &color);
}

/// Text in its style: Outline is white letters in a coloured outline (as
/// in the mockup), Label is letters on a coloured box, Plain is coloured
/// letters.
fn draw_text(s: &gtk::Snapshot, shape: &Shape, origin: Point, color: Rgba) {
    let Some(g) = text::geometry(shape) else {
        return;
    };
    let Shape::Text { style, .. } = shape else {
        return;
    };
    let b = gsk::PathBuilder::new();
    b.add_layout(&g.layout);
    let letters = b.to_path();
    s.save();
    s.translate(&graphene::Point::new(origin.x as f32, origin.y as f32));
    match style {
        TextStyle::Plain => {
            s.translate(&graphene::Point::new(g.inset.x as f32, g.inset.y as f32));
            s.append_fill(&letters, gsk::FillRule::Winding, &rgba(color));
        }
        TextStyle::Outline => {
            s.translate(&graphene::Point::new(g.inset.x as f32, g.inset.y as f32));
            s.append_stroke(&letters, &round_stroke(g.outline), &rgba(color));
            s.append_fill(
                &letters,
                gsk::FillRule::Winding,
                &rgba(text::contrast_on(color)),
            );
        }
        TextStyle::Label => {
            let bg = Rect::new(0.0, 0.0, g.extent.w, g.extent.h);
            let rr = gsk::RoundedRect::from_rect(grect(bg), g.radius as f32);
            let p = gsk::PathBuilder::new();
            p.add_rounded_rect(&rr);
            s.append_fill(&p.to_path(), gsk::FillRule::Winding, &rgba(color));
            s.translate(&graphene::Point::new(g.inset.x as f32, g.inset.y as f32));
            s.append_fill(
                &letters,
                gsk::FillRule::Winding,
                &rgba(text::contrast_on(color)),
            );
        }
    }
    s.restore();
}

/// A filled circle with a white ring and its number (mockup, E-12).
fn draw_step(s: &gtk::Snapshot, center: Point, r: f64, label: &str, color: Rgba, scale: f64) {
    let c = graphene::Point::new(center.x as f32, center.y as f32);
    let b = gsk::PathBuilder::new();
    b.add_circle(&c, r as f32);
    let circle = b.to_path();
    s.append_fill(&circle, gsk::FillRule::Winding, &rgba(color));
    let ring = gsk::Stroke::new((2.0 * scale) as f32);
    s.append_stroke(&circle, &ring, &gdk::RGBA::WHITE);
    let (layout, offset) = text::step_layout(label, r);
    let p = gsk::PathBuilder::new();
    p.add_layout(&layout);
    s.save();
    s.translate(&graphene::Point::new(
        (center.x + offset.x) as f32,
        (center.y + offset.y) as f32,
    ));
    s.append_fill(
        &p.to_path(),
        gsk::FillRule::Winding,
        &rgba(text::contrast_on(color)),
    );
    s.restore();
}

/// Renders the exported area at 1:1 with `renderer` (ED-31).
pub fn export(src: &Sources, cache: &mut Cache, renderer: &gsk::Renderer) -> Option<gdk::Texture> {
    let node = scene(src, cache, gsk::ScalingFilter::Nearest)?;
    let area = src.doc.export_area();
    let viewport = grect(area.to_rect());
    Some(renderer.render_texture(&node, Some(&viewport)))
}
