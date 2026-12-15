//! The annotation editor's model: objects drawn over the capture, their
//! styles, hit-testing, moving, resizing, stacking order and step numbers
//! (E-01, E-03 to E-06, E-11, E-12, E-14, A6, A7).
//!
//! Coordinates are image pixels. Objects stay editable until export; the
//! GTK layer renders them and the same description is used for export.

use std::sync::Arc;

use crate::geometry::{PixelRect, Point, Rect, Size};
use crate::pixels::Image;
use crate::selection::{Corner, Edge};
use crate::undo::History;

/// A picture pasted or dropped into the editor (E-17). Shared, and equal
/// only to itself, so comparing document states never compares pixels.
#[derive(Clone)]
pub struct SharedImage(pub Arc<Image>);

impl SharedImage {
    pub fn new(image: Image) -> Self {
        Self(Arc::new(image))
    }

    /// Identifies the pixels, for caches of uploaded textures.
    pub fn key(&self) -> usize {
        Arc::as_ptr(&self.0) as usize
    }
}

impl PartialEq for SharedImage {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl std::fmt::Debug for SharedImage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "SharedImage({}x{})", self.0.width(), self.0.height())
    }
}

/// No object can be smaller than this on its longest side, in image pixels
/// at scale 1 (A6).
pub const MIN_OBJECT: f64 = 4.0;
/// How far a duplicate is offset from the original.
pub const DUPLICATE_OFFSET: f64 = 16.0;

pub type ObjectId = u64;

/// The editor's tools, in rail order, with their letter keys (E-08, ED-14).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    Select,
    Rectangle,
    Ellipse,
    Arrow,
    Line,
    Pen,
    Highlighter,
    Text,
    Step,
    Redact,
    Crop,
}

impl Tool {
    pub const ALL: [Tool; 11] = [
        Tool::Select,
        Tool::Rectangle,
        Tool::Ellipse,
        Tool::Arrow,
        Tool::Line,
        Tool::Pen,
        Tool::Highlighter,
        Tool::Text,
        Tool::Step,
        Tool::Redact,
        Tool::Crop,
    ];

    pub fn key(self) -> char {
        match self {
            Tool::Select => 'v',
            Tool::Rectangle => 'r',
            Tool::Ellipse => 'e',
            Tool::Arrow => 'a',
            Tool::Line => 'l',
            Tool::Pen => 'p',
            Tool::Highlighter => 'h',
            Tool::Text => 't',
            Tool::Step => 'n',
            Tool::Redact => 'b',
            Tool::Crop => 'c',
        }
    }

    pub fn from_key(c: char) -> Option<Tool> {
        let c = c.to_ascii_lowercase();
        Tool::ALL.into_iter().find(|t| t.key() == c)
    }

    pub fn label(self) -> &'static str {
        match self {
            Tool::Select => "Select",
            Tool::Rectangle => "Rectangle",
            Tool::Ellipse => "Ellipse",
            Tool::Arrow => "Arrow",
            Tool::Line => "Line",
            Tool::Pen => "Pen",
            Tool::Highlighter => "Highlighter",
            Tool::Text => "Text",
            Tool::Step => "Step Number",
            Tool::Redact => "Redact",
            Tool::Crop => "Crop",
        }
    }
}

/// A colour with straight (not premultiplied) alpha.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl Rgba {
    pub const fn rgb(r: u8, g: u8, b: u8) -> Self {
        Self { r, g, b, a: 255 }
    }

    pub const fn with_alpha(self, a: u8) -> Self {
        Self { a, ..self }
    }

    /// Parses `#rrggbb` or `#rrggbbaa`.
    pub fn from_hex(s: &str) -> Option<Self> {
        let hex = s.strip_prefix('#')?;
        if !hex.is_ascii() || !(hex.len() == 6 || hex.len() == 8) {
            return None;
        }
        let byte = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).ok();
        let a = if hex.len() == 8 { byte(6)? } else { 255 };
        Some(Self {
            r: byte(0)?,
            g: byte(2)?,
            b: byte(4)?,
            a,
        })
    }

    /// `#RRGGBB`, or `#RRGGBBAA` when not opaque.
    pub fn to_hex(self) -> String {
        if self.a == 255 {
            format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
        } else {
            format!("#{:02X}{:02X}{:02X}{:02X}", self.r, self.g, self.b, self.a)
        }
    }
}

/// The editor's eight swatches, keys 1 to 8 (ED-05, ED-32).
pub const PALETTE: [Rgba; 8] = [
    Rgba::rgb(0xe0, 0x1b, 0x24),
    Rgba::rgb(0xff, 0x78, 0x00),
    Rgba::rgb(0xf6, 0xd3, 0x2d),
    Rgba::rgb(0x2e, 0xc2, 0x7e),
    Rgba::rgb(0x35, 0x84, 0xe4),
    Rgba::rgb(0x91, 0x41, 0xac),
    Rgba::rgb(0x00, 0x00, 0x00),
    Rgba::rgb(0xff, 0xff, 0xff),
];

/// The S, M, L toggle (ED-06).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StrokeSize {
    Small,
    #[default]
    Medium,
    Large,
}

impl StrokeSize {
    fn pick(self, s: f64, m: f64, l: f64) -> f64 {
        match self {
            StrokeSize::Small => s,
            StrokeSize::Medium => m,
            StrokeSize::Large => l,
        }
    }

    /// Outline width of shapes, lines and pen strokes.
    pub fn line_width(self, scale: f64) -> f64 {
        self.pick(3.0, 5.0, 8.0) * scale
    }

    pub fn highlighter_width(self, scale: f64) -> f64 {
        self.pick(6.0, 10.0, 14.0) * scale
    }

    pub fn step_radius(self, scale: f64) -> f64 {
        self.pick(11.0, 15.0, 20.0) * scale
    }

    /// `[` key.
    pub fn thinner(self) -> Self {
        match self {
            StrokeSize::Large => StrokeSize::Medium,
            _ => StrokeSize::Small,
        }
    }

    /// `]` key.
    pub fn thicker(self) -> Self {
        match self {
            StrokeSize::Small => StrokeSize::Medium,
            _ => StrokeSize::Large,
        }
    }
}

/// Shape fill (ED-20).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Fill {
    #[default]
    None,
    Solid,
    /// The colour at low opacity inside a full-strength outline.
    Tint,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum TextStyle {
    Plain,
    /// White letters in an outline of the colour, so they read on any
    /// background (the mockup's look; black letters on light colours).
    #[default]
    Outline,
    /// Letters on a filled rounded box.
    Label,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RedactMode {
    #[default]
    Blur,
    Pixelate,
    Solid,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum StepFormat {
    Numbers,
    Letters,
    Roman,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Style {
    pub color: Rgba,
    pub stroke: StrokeSize,
    pub fill: Fill,
    pub shadow: bool,
}

impl Default for Style {
    fn default() -> Self {
        Self {
            color: PALETTE[0],
            stroke: StrokeSize::Medium,
            fill: Fill::None,
            shadow: false,
        }
    }
}

/// The geometry of one object.
#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    Rectangle {
        rect: Rect,
        corner_radius: f64,
    },
    Ellipse {
        rect: Rect,
    },
    Line {
        from: Point,
        to: Point,
    },
    Arrow {
        from: Point,
        to: Point,
    },
    Pen {
        points: Vec<Point>,
    },
    Highlighter {
        points: Vec<Point>,
    },
    Text {
        /// Top-left corner of the text box.
        origin: Point,
        text: String,
        font: String,
        size: f64,
        bold: bool,
        style: TextStyle,
        /// Size of the laid-out text, measured by the renderer with the
        /// same layout it draws, so hit-testing matches drawing (A3).
        extent: Size,
    },
    Step {
        center: Point,
        size: StrokeSize,
    },
    Redact {
        rect: Rect,
        mode: RedactMode,
        strength: StrokeSize,
    },
    /// A pasted picture, scaled into `rect`.
    Image {
        rect: Rect,
        image: SharedImage,
    },
}

/// A handle on a selected object.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    Corner(Corner),
    Edge(Edge),
    /// First end of a line or arrow.
    Start,
    /// Second end of a line or arrow (the arrow head).
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DragMods {
    /// Square, circle, 45 degree steps, or kept aspect ratio.
    pub constrain: bool,
    /// Grow from the start point as the centre.
    pub from_center: bool,
}

impl Shape {
    /// Human name for the property bar's selection caption (ED-19).
    pub fn label(&self) -> &'static str {
        match self {
            Shape::Rectangle { .. } => "Rectangle",
            Shape::Ellipse { .. } => "Ellipse",
            Shape::Line { .. } => "Line",
            Shape::Arrow { .. } => "Arrow",
            Shape::Pen { .. } => "Pen",
            Shape::Highlighter { .. } => "Highlighter",
            Shape::Text { .. } => "Text",
            Shape::Step { .. } => "Step Number",
            Shape::Redact { .. } => "Redact",
            Shape::Image { .. } => "Image",
        }
    }

    /// The geometric bounding box, without stroke width.
    pub fn bounds(&self, scale: f64) -> Rect {
        match self {
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Redact { rect, .. }
            | Shape::Image { rect, .. } => *rect,
            Shape::Line { from, to } | Shape::Arrow { from, to } => Rect::from_points(*from, *to),
            Shape::Pen { points } | Shape::Highlighter { points } => points_bounds(points),
            Shape::Text {
                origin,
                extent,
                size,
                ..
            } => {
                // Before the first layout, assume one em square.
                let ext = if extent.w > 0.0 && extent.h > 0.0 {
                    *extent
                } else {
                    Size::new(*size, *size)
                };
                Rect::new(origin.x, origin.y, ext.w, ext.h)
            }
            Shape::Step { center, size } => {
                let r = size.step_radius(scale);
                Rect::new(center.x - r, center.y - r, 2.0 * r, 2.0 * r)
            }
        }
    }

    /// The area the object paints, including half the stroke.
    pub fn visual_bounds(&self, style: &Style, scale: f64) -> Rect {
        let half = match self {
            Shape::Highlighter { .. } => style.stroke.highlighter_width(scale) / 2.0,
            Shape::Text { .. }
            | Shape::Step { .. }
            | Shape::Redact { .. }
            | Shape::Image { .. } => 0.0,
            // Arrow heads reach past the line by about two widths.
            Shape::Arrow { .. } => style.stroke.line_width(scale) * 2.5,
            _ => style.stroke.line_width(scale) / 2.0,
        };
        self.bounds(scale).inflate(half)
    }

    /// Whether `p` touches the object. `tol` is the extra slack in image
    /// pixels (a few screen pixels divided by the zoom).
    pub fn hit(&self, style: &Style, p: Point, tol: f64, scale: f64) -> bool {
        let w = style.stroke.line_width(scale);
        match self {
            Shape::Rectangle { rect, .. } => {
                if style.fill != Fill::None {
                    rect.inflate(w / 2.0 + tol).contains(p)
                } else {
                    let outer = rect.inflate(w / 2.0 + tol);
                    let inner = rect.inflate(-(w / 2.0 + tol));
                    outer.contains(p) && (inner.is_empty() || !inner.contains(p))
                }
            }
            Shape::Ellipse { rect } => {
                let c = rect.center();
                let (rx, ry) = (rect.w / 2.0, rect.h / 2.0);
                let pad = w / 2.0 + tol;
                let inside = |rx: f64, ry: f64| {
                    rx > 0.0
                        && ry > 0.0
                        && ((p.x - c.x) / rx).powi(2) + ((p.y - c.y) / ry).powi(2) <= 1.0
                };
                let in_outer = inside(rx + pad, ry + pad);
                if style.fill != Fill::None {
                    in_outer
                } else {
                    in_outer && !inside(rx - pad, ry - pad)
                }
            }
            Shape::Line { from, to } | Shape::Arrow { from, to } => {
                segment_distance(p, *from, *to) <= w / 2.0 + tol
            }
            Shape::Pen { points } => polyline_distance(p, points) <= w / 2.0 + tol,
            Shape::Highlighter { points } => {
                polyline_distance(p, points) <= style.stroke.highlighter_width(scale) / 2.0 + tol
            }
            Shape::Text { .. } | Shape::Redact { .. } | Shape::Image { .. } => {
                self.bounds(scale).inflate(tol).contains(p)
            }
            Shape::Step { center, size } => center.distance(p) <= size.step_radius(scale) + tol,
        }
    }

    pub fn translate(&mut self, dx: f64, dy: f64) {
        match self {
            Shape::Rectangle { rect, .. }
            | Shape::Ellipse { rect }
            | Shape::Redact { rect, .. }
            | Shape::Image { rect, .. } => {
                *rect = rect.translate(dx, dy);
            }
            Shape::Line { from, to } | Shape::Arrow { from, to } => {
                *from = from.offset(dx, dy);
                *to = to.offset(dx, dy);
            }
            Shape::Pen { points } | Shape::Highlighter { points } => {
                for q in points.iter_mut() {
                    *q = q.offset(dx, dy);
                }
            }
            Shape::Text { origin, .. } => *origin = origin.offset(dx, dy),
            Shape::Step { center, .. } => *center = center.offset(dx, dy),
        }
    }

    /// The handles drawn when the object is selected, and where they are.
    pub fn handles(&self, scale: f64) -> Vec<(Handle, Point)> {
        match self {
            Shape::Line { from, to } | Shape::Arrow { from, to } => {
                vec![(Handle::Start, *from), (Handle::End, *to)]
            }
            Shape::Text { .. } | Shape::Step { .. } => Vec::new(),
            _ => box_handles(self.bounds(scale)),
        }
    }

    /// The handle under `p`, if any. `target` is the handle hit size in
    /// image pixels. Inside the middle third of the object no handle is
    /// returned, so a small object can still be moved by its middle (A7).
    pub fn handle_at(&self, p: Point, target: f64, scale: f64) -> Option<Handle> {
        let handles = self.handles(scale);
        if handles.is_empty() {
            return None;
        }
        let b = self.bounds(scale);
        let middle = Rect::new(b.x + b.w / 3.0, b.y + b.h / 3.0, b.w / 3.0, b.h / 3.0);
        let is_box = !matches!(self, Shape::Line { .. } | Shape::Arrow { .. });
        if is_box && middle.contains(p) {
            return None;
        }
        if !is_box {
            // For lines, the middle third of the segment moves it.
            if let Shape::Line { from, to } | Shape::Arrow { from, to } = self {
                let a = Point::new(
                    from.x + (to.x - from.x) / 3.0,
                    from.y + (to.y - from.y) / 3.0,
                );
                let c = Point::new(
                    from.x + 2.0 * (to.x - from.x) / 3.0,
                    from.y + 2.0 * (to.y - from.y) / 3.0,
                );
                if segment_distance(p, a, c) < p.distance(*from).min(p.distance(*to)) {
                    return None;
                }
            }
        }
        let half = target / 2.0;
        handles
            .into_iter()
            .filter(|(_, at)| (p.x - at.x).abs() <= half && (p.y - at.y).abs() <= half)
            .min_by(|a, b| p.distance(a.1).total_cmp(&p.distance(b.1)))
            .map(|(h, _)| h)
    }

    /// A copy of this shape (as it was when the drag started) with `handle`
    /// dragged to `to`. The result is never smaller than [`MIN_OBJECT`].
    pub fn resized(&self, handle: Handle, to: Point, mods: DragMods, scale: f64) -> Shape {
        let min = MIN_OBJECT * scale;
        match self {
            Shape::Line { from, to: end } | Shape::Arrow { from, to: end } => {
                let (mut a, mut b) = (*from, *end);
                match handle {
                    Handle::Start => a = constrain_line(b, to, mods.constrain),
                    Handle::End => b = constrain_line(a, to, mods.constrain),
                    _ => return self.clone(),
                }
                if a.distance(b) < min {
                    return self.clone();
                }
                match self {
                    Shape::Arrow { .. } => Shape::Arrow { from: a, to: b },
                    _ => Shape::Line { from: a, to: b },
                }
            }
            Shape::Text { .. } | Shape::Step { .. } => self.clone(),
            Shape::Rectangle {
                rect,
                corner_radius,
            } => Shape::Rectangle {
                rect: resize_box(*rect, handle, to, mods, min),
                corner_radius: *corner_radius,
            },
            Shape::Ellipse { rect } => Shape::Ellipse {
                rect: resize_box(*rect, handle, to, mods, min),
            },
            Shape::Redact {
                rect,
                mode,
                strength,
            } => Shape::Redact {
                rect: resize_box(*rect, handle, to, mods, min),
                mode: *mode,
                strength: *strength,
            },
            // A picture keeps its proportions from a corner unless Shift
            // is held, the reverse of shapes.
            Shape::Image { rect, image } => Shape::Image {
                rect: resize_box(
                    *rect,
                    handle,
                    to,
                    DragMods {
                        constrain: !mods.constrain,
                        ..mods
                    },
                    min,
                ),
                image: image.clone(),
            },
            Shape::Pen { points } | Shape::Highlighter { points } => {
                let before = points_bounds(points);
                let after = resize_box(before, handle, to, mods, min);
                let map = |q: &Point| {
                    let fx = if before.w >= 1.0 {
                        (q.x - before.x) / before.w
                    } else {
                        0.0
                    };
                    let fy = if before.h >= 1.0 {
                        (q.y - before.y) / before.h
                    } else {
                        0.0
                    };
                    let x = if before.w >= 1.0 {
                        after.x + fx * after.w
                    } else {
                        q.x + after.x - before.x
                    };
                    let y = if before.h >= 1.0 {
                        after.y + fy * after.h
                    } else {
                        q.y + after.y - before.y
                    };
                    Point::new(x, y)
                };
                let points = points.iter().map(map).collect();
                match self {
                    Shape::Highlighter { .. } => Shape::Highlighter { points },
                    _ => Shape::Pen { points },
                }
            }
        }
    }
}

/// The shape a drag from `start` to `end` draws with `tool`, or `None` when
/// the drag was too short to mean anything (a click). Pen, highlighter,
/// text and step are not drawn by dragging and give `None`.
pub fn shape_from_drag(
    tool: Tool,
    start: Point,
    end: Point,
    mods: DragMods,
    scale: f64,
) -> Option<Shape> {
    let min = MIN_OBJECT * scale;
    match tool {
        Tool::Rectangle | Tool::Ellipse | Tool::Redact => {
            let rect = drag_box(start, end, mods);
            if rect.w.max(rect.h) < min {
                return None;
            }
            let rect = Rect::new(rect.x, rect.y, rect.w.max(1.0), rect.h.max(1.0));
            Some(match tool {
                Tool::Rectangle => Shape::Rectangle {
                    rect,
                    corner_radius: 0.0,
                },
                Tool::Ellipse => Shape::Ellipse { rect },
                _ => Shape::Redact {
                    rect,
                    mode: RedactMode::default(),
                    strength: StrokeSize::Medium,
                },
            })
        }
        Tool::Line | Tool::Arrow => {
            let (from, to) = if mods.from_center {
                let to = constrain_line(start, end, mods.constrain);
                (Point::new(2.0 * start.x - to.x, 2.0 * start.y - to.y), to)
            } else {
                (start, constrain_line(start, end, mods.constrain))
            };
            if from.distance(to) < min {
                return None;
            }
            Some(if tool == Tool::Arrow {
                Shape::Arrow { from, to }
            } else {
                Shape::Line { from, to }
            })
        }
        _ => None,
    }
}

/// Drops points of a freehand stroke that add nothing (closer than
/// `epsilon` to the line through their neighbours), keeping the ends.
/// Ramer-Douglas-Peucker.
pub fn simplify_stroke(points: &[Point], epsilon: f64) -> Vec<Point> {
    if points.len() < 3 {
        return points.to_vec();
    }
    let mut keep = vec![false; points.len()];
    keep[0] = true;
    keep[points.len() - 1] = true;
    let mut stack = vec![(0usize, points.len() - 1)];
    while let Some((a, b)) = stack.pop() {
        let mut best = (0.0, a);
        for (i, q) in points.iter().enumerate().take(b).skip(a + 1) {
            let d = segment_distance(*q, points[a], points[b]);
            if d > best.0 {
                best = (d, i);
            }
        }
        if best.0 > epsilon {
            keep[best.1] = true;
            stack.push((a, best.1));
            stack.push((best.1, b));
        }
    }
    points
        .iter()
        .zip(keep)
        .filter_map(|(p, k)| k.then_some(*p))
        .collect()
}

/// The text shown in step number `n` (E-12).
pub fn step_label(n: u32, format: StepFormat) -> String {
    match format {
        StepFormat::Numbers => n.to_string(),
        StepFormat::Letters => {
            // 1 = A, 26 = Z, 27 = AA (bijective base 26).
            let mut n = n.max(1);
            let mut out = Vec::new();
            while n > 0 {
                n -= 1;
                out.push(b'A' + (n % 26) as u8);
                n /= 26;
            }
            out.reverse();
            String::from_utf8(out).unwrap_or_default()
        }
        StepFormat::Roman => {
            if n == 0 || n > 3999 {
                return n.to_string();
            }
            const TABLE: [(u32, &str); 13] = [
                (1000, "M"),
                (900, "CM"),
                (500, "D"),
                (400, "CD"),
                (100, "C"),
                (90, "XC"),
                (50, "L"),
                (40, "XL"),
                (10, "X"),
                (9, "IX"),
                (5, "V"),
                (4, "IV"),
                (1, "I"),
            ];
            let mut n = n;
            let mut out = String::new();
            for (value, numeral) in TABLE {
                while n >= value {
                    out.push_str(numeral);
                    n -= value;
                }
            }
            out
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Object {
    pub id: ObjectId,
    pub shape: Shape,
    pub style: Style,
}

/// Everything an undo step restores.
#[derive(Clone, Debug, PartialEq)]
pub struct DocState {
    /// Bottom to top.
    pub objects: Vec<Object>,
    /// Applied crop, in pixels of the original capture.
    pub crop: Option<PixelRect>,
    /// Number of the first step marker.
    pub step_start: u32,
    pub step_format: StepFormat,
}

/// An annotated capture.
#[derive(Clone, Debug)]
pub struct Document {
    width: u32,
    height: u32,
    scale: f64,
    state: DocState,
    next_id: ObjectId,
    history: History<DocState>,
    /// State when a drag began; the whole drag becomes one undo step.
    editing: Option<DocState>,
    /// State when last saved or copied, for "Discard Annotations?" (ED-27).
    saved: DocState,
}

impl Document {
    /// `scale` is the capture's device scale; default stroke and text sizes
    /// grow with it (ED-30).
    pub fn new(width: u32, height: u32, scale: f64) -> Self {
        let state = DocState {
            objects: Vec::new(),
            crop: None,
            step_start: 1,
            step_format: StepFormat::Numbers,
        };
        Self {
            width,
            height,
            scale: if scale.is_finite() && scale > 0.0 {
                scale
            } else {
                1.0
            },
            saved: state.clone(),
            state,
            next_id: 1,
            history: History::default(),
            editing: None,
        }
    }

    pub fn image_size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    pub fn scale(&self) -> f64 {
        self.scale
    }

    pub fn state(&self) -> &DocState {
        &self.state
    }

    /// Bottom to top.
    pub fn objects(&self) -> &[Object] {
        &self.state.objects
    }

    pub fn object(&self, id: ObjectId) -> Option<&Object> {
        self.state.objects.iter().find(|o| o.id == id)
    }

    fn index(&self, id: ObjectId) -> Option<usize> {
        self.state.objects.iter().position(|o| o.id == id)
    }

    /// Adds an object on top and returns its id.
    fn add_raw(&mut self, shape: Shape, style: Style) -> ObjectId {
        let id = self.next_id;
        self.next_id += 1;
        self.state.objects.push(Object { id, shape, style });
        id
    }

    fn remove_raw(&mut self, id: ObjectId) -> Option<Object> {
        let i = self.index(id)?;
        Some(self.state.objects.remove(i))
    }

    fn set_shape_raw(&mut self, id: ObjectId, shape: Shape) -> bool {
        match self.index(id) {
            Some(i) if self.state.objects[i].shape != shape => {
                self.state.objects[i].shape = shape;
                true
            }
            _ => false,
        }
    }

    fn set_style_raw(&mut self, id: ObjectId, style: Style) -> bool {
        match self.index(id) {
            Some(i) if self.state.objects[i].style != style => {
                self.state.objects[i].style = style;
                true
            }
            _ => false,
        }
    }

    fn duplicate_raw(&mut self, id: ObjectId) -> Option<ObjectId> {
        let i = self.index(id)?;
        let mut shape = self.state.objects[i].shape.clone();
        let style = self.state.objects[i].style;
        let d = DUPLICATE_OFFSET * self.scale;
        shape.translate(d, d);
        let new = self.next_id;
        self.next_id += 1;
        self.state.objects.insert(
            i + 1,
            Object {
                id: new,
                shape,
                style,
            },
        );
        Some(new)
    }

    /// Moves an object within the stacking order. Returns whether it moved.
    fn restack_raw(&mut self, id: ObjectId, order: Order) -> bool {
        let Some(i) = self.index(id) else {
            return false;
        };
        let last = self.state.objects.len() - 1;
        let target = match order {
            Order::Forward => (i + 1).min(last),
            Order::Backward => i.saturating_sub(1),
            Order::Front => last,
            Order::Back => 0,
        };
        if target == i {
            return false;
        }
        let o = self.state.objects.remove(i);
        self.state.objects.insert(target, o);
        true
    }

    /// Runs one change; records it as an undo step if it changed anything
    /// and no drag is in progress.
    fn change<R>(&mut self, f: impl FnOnce(&mut Self) -> R) -> R {
        let before = self.state.clone();
        let result = f(self);
        if self.editing.is_none() && self.state != before {
            self.history.record(before);
        }
        result
    }

    /// Adds an object on top and returns its id. One undo step.
    pub fn add(&mut self, shape: Shape, style: Style) -> ObjectId {
        self.change(|d| d.add_raw(shape, style))
    }

    /// Deletes an object. One undo step.
    pub fn remove(&mut self, id: ObjectId) -> Option<Object> {
        self.change(|d| d.remove_raw(id))
    }

    /// Deletes every object. One undo step.
    pub fn remove_all(&mut self) -> bool {
        self.change(|d| !std::mem::take(&mut d.state.objects).is_empty())
    }

    /// Replaces an object's geometry (move, resize, text edit). One undo
    /// step on its own; inside [`Document::begin_edit`] it joins the drag.
    pub fn set_shape(&mut self, id: ObjectId, shape: Shape) -> bool {
        self.change(|d| d.set_shape_raw(id, shape))
    }

    /// Restyles an object. One undo step.
    pub fn set_style(&mut self, id: ObjectId, style: Style) -> bool {
        self.change(|d| d.set_style_raw(id, style))
    }

    /// Copies an object just above the original, offset. One undo step.
    pub fn duplicate(&mut self, id: ObjectId) -> Option<ObjectId> {
        self.change(|d| d.duplicate_raw(id))
    }

    /// Moves an object in the stacking order. One undo step if it moved.
    pub fn restack(&mut self, id: ObjectId, order: Order) -> bool {
        self.change(|d| d.restack_raw(id, order))
    }

    /// Sets what the next step marker shows. One undo step.
    pub fn set_next_step(&mut self, next: u32) -> bool {
        self.change(|d| d.set_next_step_raw(next))
    }

    pub fn set_step_format(&mut self, format: StepFormat) -> bool {
        self.change(|d| d.set_step_format_raw(format))
    }

    /// Applies or removes a crop. One undo step.
    pub fn set_crop(&mut self, crop: Option<PixelRect>) -> bool {
        self.change(|d| d.set_crop_raw(crop))
    }

    /// Starts a drag: changes until [`Document::end_edit`] form one step.
    pub fn begin_edit(&mut self) {
        if self.editing.is_none() {
            self.editing = Some(self.state.clone());
        }
    }

    /// Ends a drag. Returns whether it changed anything (and was recorded).
    pub fn end_edit(&mut self) -> bool {
        match self.editing.take() {
            Some(before) if before != self.state => {
                self.history.record(before);
                true
            }
            _ => false,
        }
    }

    /// Abandons a drag and puts everything back (Esc during a drag).
    pub fn cancel_edit(&mut self) {
        if let Some(before) = self.editing.take() {
            self.state = before;
        }
    }

    pub fn can_undo(&self) -> bool {
        self.history.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.history.can_redo()
    }

    pub fn undo(&mut self) -> bool {
        self.end_edit();
        match self.history.undo(self.state.clone()) {
            Some(previous) => {
                self.state = previous;
                true
            }
            None => false,
        }
    }

    pub fn redo(&mut self) -> bool {
        self.end_edit();
        match self.history.redo(self.state.clone()) {
            Some(next) => {
                self.state = next;
                true
            }
            None => false,
        }
    }

    /// Call after a copy or save of the current state.
    pub fn mark_saved(&mut self) {
        self.saved = self.state.clone();
    }

    /// True when the marks differ from what was last saved or copied.
    pub fn has_unsaved_changes(&self) -> bool {
        self.state != self.saved
    }

    /// The topmost object under `p`. The selected object, if any, wins
    /// anywhere inside its bounds, so it can be dragged even when it lies
    /// under another (A7). Hit-testing never changes the stacking order (A1).
    pub fn hit_test(&self, p: Point, tol: f64, selected: Option<ObjectId>) -> Option<ObjectId> {
        let selected = selected.and_then(|id| self.object(id));
        if let Some(sel) = selected.filter(|o| {
            o.shape
                .visual_bounds(&o.style, self.scale)
                .inflate(tol)
                .contains(p)
        }) {
            return Some(sel.id);
        }
        self.state
            .objects
            .iter()
            .rev()
            .find(|o| o.shape.hit(&o.style, p, tol, self.scale))
            .map(|o| o.id)
    }

    /// The number a step marker shows: markers count up in the order they
    /// were made, so deleting one renumbers the rest (E-12).
    pub fn step_number(&self, id: ObjectId) -> Option<u32> {
        self.steps()
            .position(|o| o.id == id)
            .map(|rank| self.state.step_start + rank as u32)
    }

    pub fn step_text(&self, id: ObjectId) -> Option<String> {
        self.step_number(id)
            .map(|n| step_label(n, self.state.step_format))
    }

    /// What the next step marker will show (the bar's "Next" field).
    pub fn next_step_number(&self) -> u32 {
        self.state.step_start + self.steps().count() as u32
    }

    fn set_next_step_raw(&mut self, next: u32) -> bool {
        let count = self.steps().count() as u32;
        let start = next.saturating_sub(count).max(1);
        let changed = start != self.state.step_start;
        self.state.step_start = start;
        changed
    }

    fn set_step_format_raw(&mut self, format: StepFormat) -> bool {
        let changed = format != self.state.step_format;
        self.state.step_format = format;
        changed
    }

    fn set_crop_raw(&mut self, crop: Option<PixelRect>) -> bool {
        let crop = crop.and_then(|c| {
            let full = Rect::new(0.0, 0.0, f64::from(self.width), f64::from(self.height));
            c.to_rect()
                .intersect(&full)
                .and_then(|r| PixelRect::from_rect_clamped(r, self.width, self.height))
        });
        let changed = crop != self.state.crop;
        self.state.crop = crop;
        changed
    }

    /// The part of the capture that is exported.
    pub fn export_area(&self) -> PixelRect {
        self.state
            .crop
            .unwrap_or(PixelRect::new(0, 0, self.width, self.height))
    }

    fn steps(&self) -> impl Iterator<Item = &Object> {
        let mut steps: Vec<&Object> = self
            .state
            .objects
            .iter()
            .filter(|o| matches!(o.shape, Shape::Step { .. }))
            .collect();
        steps.sort_by_key(|o| o.id);
        steps.into_iter()
    }
}

/// Stacking order commands (E-14, ED-25).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Order {
    Forward,
    Backward,
    Front,
    Back,
}

fn points_bounds(points: &[Point]) -> Rect {
    let Some(first) = points.first() else {
        return Rect::default();
    };
    let (mut x0, mut y0, mut x1, mut y1) = (first.x, first.y, first.x, first.y);
    for p in points {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    Rect::new(x0, y0, x1 - x0, y1 - y0)
}

fn segment_distance(p: Point, a: Point, b: Point) -> f64 {
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len2 = dx * dx + dy * dy;
    if len2 == 0.0 {
        return p.distance(a);
    }
    let t = (((p.x - a.x) * dx + (p.y - a.y) * dy) / len2).clamp(0.0, 1.0);
    p.distance(Point::new(a.x + t * dx, a.y + t * dy))
}

fn polyline_distance(p: Point, points: &[Point]) -> f64 {
    match points {
        [] => f64::INFINITY,
        [only] => p.distance(*only),
        _ => points
            .windows(2)
            .map(|w| segment_distance(p, w[0], w[1]))
            .fold(f64::INFINITY, f64::min),
    }
}

/// The handle of box `b` under `p` within `target` (a square of that
/// side), nearest first. Used for the crop frame.
pub fn box_handle_at(b: Rect, p: Point, target: f64) -> Option<Handle> {
    let half = target / 2.0;
    box_handles(b)
        .into_iter()
        .filter(|(_, at)| (p.x - at.x).abs() <= half && (p.y - at.y).abs() <= half)
        .min_by(|a, c| p.distance(a.1).total_cmp(&p.distance(c.1)))
        .map(|(h, _)| h)
}

pub fn box_handles(b: Rect) -> Vec<(Handle, Point)> {
    let (cx, cy) = (b.x + b.w / 2.0, b.y + b.h / 2.0);
    vec![
        (Handle::Corner(Corner::TopLeft), Point::new(b.x, b.y)),
        (Handle::Edge(Edge::Top), Point::new(cx, b.y)),
        (Handle::Corner(Corner::TopRight), Point::new(b.right(), b.y)),
        (Handle::Edge(Edge::Left), Point::new(b.x, cy)),
        (Handle::Edge(Edge::Right), Point::new(b.right(), cy)),
        (
            Handle::Corner(Corner::BottomLeft),
            Point::new(b.x, b.bottom()),
        ),
        (Handle::Edge(Edge::Bottom), Point::new(cx, b.bottom())),
        (
            Handle::Corner(Corner::BottomRight),
            Point::new(b.right(), b.bottom()),
        ),
    ]
}

/// With `constrain`, snaps the direction from `a` to `b` to 45 degree steps.
fn constrain_line(a: Point, b: Point, constrain: bool) -> Point {
    if !constrain {
        return b;
    }
    let (dx, dy) = (b.x - a.x, b.y - a.y);
    let len = dx.hypot(dy);
    let step = std::f64::consts::FRAC_PI_4;
    let angle = (dy.atan2(dx) / step).round() * step;
    Point::new(a.x + len * angle.cos(), a.y + len * angle.sin())
}

/// The box a drag draws: square with `constrain`, centred on `start` with
/// `from_center`.
pub fn drag_box(start: Point, end: Point, mods: DragMods) -> Rect {
    let (mut dx, mut dy) = (end.x - start.x, end.y - start.y);
    if mods.constrain {
        let side = dx.abs().max(dy.abs());
        dx = side.copysign(dx);
        dy = side.copysign(dy);
    }
    if mods.from_center {
        Rect::new(
            start.x - dx.abs(),
            start.y - dy.abs(),
            2.0 * dx.abs(),
            2.0 * dy.abs(),
        )
    } else {
        Rect::from_points(start, Point::new(start.x + dx, start.y + dy))
    }
}

/// Resizes a box by one of its eight handles. `constrain` keeps the aspect
/// ratio (corners), `from_center` resizes about the centre. Each side stays
/// at least `min`.
pub fn resize_box(before: Rect, handle: Handle, to: Point, mods: DragMods, min: f64) -> Rect {
    let (left, right, top, bottom) = match handle {
        Handle::Corner(Corner::TopLeft) => (true, false, true, false),
        Handle::Corner(Corner::TopRight) => (false, true, true, false),
        Handle::Corner(Corner::BottomLeft) => (true, false, false, true),
        Handle::Corner(Corner::BottomRight) => (false, true, false, true),
        Handle::Edge(Edge::Top) => (false, false, true, false),
        Handle::Edge(Edge::Bottom) => (false, false, false, true),
        Handle::Edge(Edge::Left) => (true, false, false, false),
        Handle::Edge(Edge::Right) => (false, true, false, false),
        Handle::Start | Handle::End => return before,
    };
    let c = before.center();
    let (mut x0, mut y0, mut x1, mut y1) = (before.x, before.y, before.right(), before.bottom());
    if mods.from_center {
        if left || right {
            let half = (to.x - c.x).abs().max(min / 2.0);
            (x0, x1) = (c.x - half, c.x + half);
        }
        if top || bottom {
            let half = (to.y - c.y).abs().max(min / 2.0);
            (y0, y1) = (c.y - half, c.y + half);
        }
    } else {
        // Moving side follows the pointer but never crosses closer than
        // `min` to the fixed side.
        if left {
            x0 = to.x.min(x1 - min);
        }
        if right {
            x1 = to.x.max(x0 + min);
        }
        if top {
            y0 = to.y.min(y1 - min);
        }
        if bottom {
            y1 = to.y.max(y0 + min);
        }
    }
    let mut r = Rect::new(x0, y0, x1 - x0, y1 - y0);
    let corner = (left || right) && (top || bottom);
    if mods.constrain && corner && before.w > 0.0 && before.h > 0.0 {
        let aspect = before.w / before.h;
        let (mut w, mut h) = (r.w, r.h);
        if w / h > aspect {
            w = h * aspect;
        } else {
            h = w / aspect;
        }
        if w < min || h < min {
            let k = (min / w).max(min / h);
            w *= k;
            h *= k;
        }
        let x = if mods.from_center {
            c.x - w / 2.0
        } else if left {
            x1 - w
        } else {
            x0
        };
        let y = if mods.from_center {
            c.y - h / 2.0
        } else if top {
            y1 - h
        } else {
            y0
        };
        r = Rect::new(x, y, w, h);
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pt(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn rect_shape(x: f64, y: f64, w: f64, h: f64) -> Shape {
        Shape::Rectangle {
            rect: Rect::new(x, y, w, h),
            corner_radius: 0.0,
        }
    }

    const ALL_HANDLES: [Handle; 8] = [
        Handle::Corner(Corner::TopLeft),
        Handle::Corner(Corner::TopRight),
        Handle::Corner(Corner::BottomLeft),
        Handle::Corner(Corner::BottomRight),
        Handle::Edge(Edge::Top),
        Handle::Edge(Edge::Bottom),
        Handle::Edge(Edge::Left),
        Handle::Edge(Edge::Right),
    ];

    #[test]
    fn tools_and_keys() {
        for tool in Tool::ALL {
            assert_eq!(Tool::from_key(tool.key()), Some(tool));
        }
        assert_eq!(Tool::from_key('V'), Some(Tool::Select));
        assert_eq!(Tool::from_key('P'), Some(Tool::Pen));
        assert_eq!(Tool::from_key('f'), None);
        assert_eq!(Tool::Step.label(), "Step Number");
    }

    #[test]
    fn colours() {
        assert_eq!(Rgba::from_hex("#3584e4"), Some(Rgba::rgb(0x35, 0x84, 0xe4)));
        assert_eq!(Rgba::from_hex("#3584E480").map(|c| c.a), Some(0x80));
        assert_eq!(Rgba::from_hex("3584e4"), None);
        assert_eq!(Rgba::from_hex("#35z4e4"), None);
        assert_eq!(Rgba::from_hex("#é1234"), None);
        assert_eq!(PALETTE[4].to_hex(), "#3584E4");
        assert_eq!(PALETTE[0].with_alpha(64).to_hex(), "#E01B2440");
    }

    #[test]
    fn stroke_sizes() {
        assert_eq!(StrokeSize::Medium.line_width(1.0), 5.0);
        assert_eq!(StrokeSize::Medium.line_width(2.0), 10.0);
        assert_eq!(StrokeSize::Small.thinner(), StrokeSize::Small);
        assert_eq!(StrokeSize::Small.thicker(), StrokeSize::Medium);
        assert_eq!(StrokeSize::Large.thicker(), StrokeSize::Large);
    }

    #[test]
    fn hit_testing_by_kind() {
        let style = Style::default(); // 5 px outline, no fill
        let r = rect_shape(100.0, 100.0, 200.0, 100.0);
        assert!(r.hit(&style, pt(100.0, 150.0), 2.0, 1.0));
        assert!(
            !r.hit(&style, pt(200.0, 150.0), 2.0, 1.0),
            "unfilled middle"
        );
        let filled = Style {
            fill: Fill::Solid,
            ..style
        };
        assert!(r.hit(&filled, pt(200.0, 150.0), 2.0, 1.0));

        let e = Shape::Ellipse {
            rect: Rect::new(0.0, 0.0, 200.0, 100.0),
        };
        assert!(e.hit(&style, pt(100.0, 1.0), 2.0, 1.0));
        assert!(!e.hit(&style, pt(100.0, 50.0), 2.0, 1.0));
        assert!(
            !e.hit(&style, pt(2.0, 2.0), 2.0, 1.0),
            "outside the curve, inside the box"
        );

        let line = Shape::Arrow {
            from: pt(0.0, 0.0),
            to: pt(100.0, 0.0),
        };
        assert!(line.hit(&style, pt(50.0, 4.0), 2.0, 1.0));
        assert!(!line.hit(&style, pt(50.0, 6.0), 0.0, 1.0));

        let pen = Shape::Pen {
            points: vec![pt(0.0, 0.0), pt(50.0, 50.0), pt(100.0, 0.0)],
        };
        assert!(pen.hit(&style, pt(75.0, 25.0), 1.0, 1.0));
        assert!(!pen.hit(&style, pt(50.0, 0.0), 1.0, 1.0));

        let marker = Shape::Highlighter {
            points: vec![pt(0.0, 0.0), pt(100.0, 0.0)],
        };
        assert!(marker.hit(&style, pt(50.0, 5.0), 0.0, 1.0));

        let step = Shape::Step {
            center: pt(50.0, 50.0),
            size: StrokeSize::Medium,
        };
        assert!(step.hit(&style, pt(60.0, 60.0), 0.0, 1.0));
        assert!(!step.hit(&style, pt(62.0, 62.0), 0.0, 1.0));

        let text = Shape::Text {
            origin: pt(10.0, 10.0),
            text: "Rename this".into(),
            font: "Adwaita Sans".into(),
            size: 24.0,
            bold: true,
            style: TextStyle::Outline,
            extent: Size::new(140.0, 30.0),
        };
        assert!(text.hit(&style, pt(149.0, 39.0), 0.0, 1.0));
        assert!(!text.hit(&style, pt(151.0, 39.0), 0.0, 1.0));
    }

    #[test]
    fn creation_from_drags() {
        let none = DragMods::default();
        let square = DragMods {
            constrain: true,
            from_center: false,
        };
        let centre = DragMods {
            constrain: false,
            from_center: true,
        };
        assert_eq!(
            shape_from_drag(Tool::Rectangle, pt(10.0, 10.0), pt(110.0, 60.0), none, 1.0),
            Some(rect_shape(10.0, 10.0, 100.0, 50.0))
        );
        assert_eq!(
            shape_from_drag(Tool::Ellipse, pt(10.0, 10.0), pt(110.0, 60.0), square, 1.0),
            Some(Shape::Ellipse {
                rect: Rect::new(10.0, 10.0, 100.0, 100.0)
            })
        );
        assert_eq!(
            shape_from_drag(
                Tool::Rectangle,
                pt(100.0, 100.0),
                pt(150.0, 120.0),
                centre,
                1.0
            ),
            Some(rect_shape(50.0, 80.0, 100.0, 40.0))
        );
        // A click draws nothing.
        assert_eq!(
            shape_from_drag(Tool::Rectangle, pt(10.0, 10.0), pt(12.0, 11.0), none, 1.0),
            None
        );
        assert_eq!(
            shape_from_drag(Tool::Arrow, pt(10.0, 10.0), pt(11.0, 10.0), none, 1.0),
            None
        );
        // A thin but long drag is a valid shape with a non-zero height.
        let thin =
            shape_from_drag(Tool::Rectangle, pt(10.0, 10.0), pt(110.0, 10.0), none, 1.0).unwrap();
        assert!(thin.bounds(1.0).h > 0.0);

        // Shift snaps lines to 45 degrees.
        let Some(Shape::Line { to, .. }) =
            shape_from_drag(Tool::Line, pt(0.0, 0.0), pt(100.0, 10.0), square, 1.0)
        else {
            panic!("expected a line");
        };
        assert!(to.y.abs() < 1e-9 && (to.x - 100.5).abs() < 0.1);
        assert_eq!(
            shape_from_drag(Tool::Pen, pt(0.0, 0.0), pt(10.0, 10.0), none, 1.0),
            None
        );
    }

    #[test]
    fn an_object_can_never_reach_zero_size() {
        let original = rect_shape(100.0, 100.0, 50.0, 40.0);
        let targets = [
            pt(125.0, 120.0),
            pt(100.0, 100.0),
            pt(150.0, 140.0),
            pt(-500.0, 900.0),
            pt(124.9, 119.9),
        ];
        let mods_list = [
            DragMods::default(),
            DragMods {
                constrain: true,
                from_center: false,
            },
            DragMods {
                constrain: false,
                from_center: true,
            },
            DragMods {
                constrain: true,
                from_center: true,
            },
        ];
        for handle in ALL_HANDLES {
            for to in targets {
                for mods in mods_list {
                    let b = original.resized(handle, to, mods, 1.0).bounds(1.0);
                    assert!(
                        b.w >= MIN_OBJECT - 1e-9 && b.h >= MIN_OBJECT - 1e-9,
                        "{handle:?} to {to:?} with {mods:?} gave {b:?}"
                    );
                }
            }
        }
        // Lines refuse to collapse to a point.
        let line = Shape::Line {
            from: pt(0.0, 0.0),
            to: pt(50.0, 0.0),
        };
        let squashed = line.resized(Handle::End, pt(1.0, 0.0), DragMods::default(), 1.0);
        assert_eq!(squashed, line);
        // Pen strokes scale but keep a size.
        let pen = Shape::Pen {
            points: vec![pt(0.0, 0.0), pt(40.0, 0.0), pt(40.0, 40.0)],
        };
        let b = pen
            .resized(
                Handle::Corner(Corner::BottomRight),
                pt(0.0, 0.0),
                DragMods::default(),
                1.0,
            )
            .bounds(1.0);
        assert!(b.w >= MIN_OBJECT && b.h >= MIN_OBJECT);
    }

    #[test]
    fn resizing_boxes() {
        let r = rect_shape(100.0, 100.0, 200.0, 100.0);
        let none = DragMods::default();
        assert_eq!(
            r.resized(
                Handle::Corner(Corner::BottomRight),
                pt(350.0, 260.0),
                none,
                1.0
            ),
            rect_shape(100.0, 100.0, 250.0, 160.0)
        );
        assert_eq!(
            r.resized(Handle::Edge(Edge::Left), pt(50.0, 999.0), none, 1.0),
            rect_shape(50.0, 100.0, 250.0, 100.0)
        );
        let keep = DragMods {
            constrain: true,
            from_center: false,
        };
        assert_eq!(
            r.resized(
                Handle::Corner(Corner::BottomRight),
                pt(500.0, 210.0),
                keep,
                1.0
            ),
            rect_shape(100.0, 100.0, 220.0, 110.0)
        );
        let line = Shape::Arrow {
            from: pt(0.0, 0.0),
            to: pt(100.0, 0.0),
        };
        assert_eq!(
            line.resized(Handle::Start, pt(-50.0, 20.0), none, 1.0),
            Shape::Arrow {
                from: pt(-50.0, 20.0),
                to: pt(100.0, 0.0)
            }
        );
    }

    #[test]
    fn handles_and_the_middle_third() {
        let r = rect_shape(100.0, 100.0, 200.0, 100.0);
        assert_eq!(r.handles(1.0).len(), 8);
        assert_eq!(
            r.handle_at(pt(101.0, 99.0), 12.0, 1.0),
            Some(Handle::Corner(Corner::TopLeft))
        );
        assert_eq!(
            r.handle_at(pt(200.0, 201.0), 12.0, 1.0),
            Some(Handle::Edge(Edge::Bottom))
        );
        assert_eq!(r.handle_at(pt(200.0, 150.0), 12.0, 1.0), None);

        // A 6x6 object with 12 px handle targets: corners overlap the whole
        // object, yet its middle still moves it.
        let small = rect_shape(100.0, 100.0, 6.0, 6.0);
        assert_eq!(small.handle_at(pt(103.0, 103.0), 12.0, 1.0), None);
        assert!(small.handle_at(pt(100.0, 100.0), 12.0, 1.0).is_some());

        let line = Shape::Line {
            from: pt(0.0, 0.0),
            to: pt(9.0, 0.0),
        };
        assert_eq!(line.handle_at(pt(4.5, 0.0), 12.0, 1.0), None);
        assert_eq!(line.handle_at(pt(0.5, 0.0), 12.0, 1.0), Some(Handle::Start));
        assert_eq!(line.handle_at(pt(8.5, 1.0), 12.0, 1.0), Some(Handle::End));

        let step = Shape::Step {
            center: pt(0.0, 0.0),
            size: StrokeSize::Medium,
        };
        assert!(step.handles(1.0).is_empty());
    }

    #[test]
    fn a_small_selected_object_can_be_moved_by_its_middle() {
        let mut doc = Document::new(800, 600, 1.0);
        let big = doc.add(
            rect_shape(0.0, 0.0, 400.0, 400.0),
            Style {
                fill: Fill::Solid,
                ..Style::default()
            },
        );
        let small = doc.add(rect_shape(200.0, 200.0, 6.0, 6.0), Style::default());
        doc.restack(small, Order::Back);
        // Unselected, the filled big rectangle on top takes the click.
        assert_eq!(doc.hit_test(pt(203.0, 203.0), 2.0, None), Some(big));
        // Selected, the small one wins in its middle, and no handle is hit,
        // so the drag moves it.
        assert_eq!(
            doc.hit_test(pt(203.0, 203.0), 2.0, Some(small)),
            Some(small)
        );
        assert_eq!(
            doc.object(small)
                .unwrap()
                .shape
                .handle_at(pt(203.0, 203.0), 12.0, 1.0),
            None
        );
    }

    #[test]
    fn hit_testing_does_not_raise() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        let b = doc.add(rect_shape(300.0, 300.0, 100.0, 100.0), Style::default());
        assert_eq!(doc.hit_test(pt(0.0, 50.0), 2.0, None), Some(a));
        let order: Vec<_> = doc.objects().iter().map(|o| o.id).collect();
        assert_eq!(order, vec![a, b]);
    }

    #[test]
    fn stacking_order() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(0.0, 0.0, 10.0, 10.0), Style::default());
        let b = doc.add(rect_shape(0.0, 0.0, 10.0, 10.0), Style::default());
        let c = doc.add(rect_shape(0.0, 0.0, 10.0, 10.0), Style::default());
        let ids = |d: &Document| d.objects().iter().map(|o| o.id).collect::<Vec<_>>();
        assert!(doc.restack(a, Order::Forward));
        assert_eq!(ids(&doc), vec![b, a, c]);
        assert!(doc.restack(a, Order::Front));
        assert_eq!(ids(&doc), vec![b, c, a]);
        assert!(!doc.restack(a, Order::Front));
        assert!(doc.restack(a, Order::Back));
        assert_eq!(ids(&doc), vec![a, b, c]);
        assert!(!doc.restack(a, Order::Backward));
        assert!(doc.restack(c, Order::Backward));
        assert_eq!(ids(&doc), vec![a, c, b]);
    }

    #[test]
    fn duplicate_goes_just_above_the_original_and_offset() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(10.0, 10.0, 50.0, 50.0), Style::default());
        let b = doc.add(rect_shape(100.0, 100.0, 50.0, 50.0), Style::default());
        let copy = doc.duplicate(a).unwrap();
        let ids: Vec<_> = doc.objects().iter().map(|o| o.id).collect();
        assert_eq!(ids, vec![a, copy, b]);
        assert_eq!(
            doc.object(copy).unwrap().shape,
            rect_shape(26.0, 26.0, 50.0, 50.0)
        );
        assert_ne!(copy, a);
    }

    #[test]
    fn steps_renumber_when_one_is_deleted() {
        let mut doc = Document::new(800, 600, 1.0);
        let step = |x| Shape::Step {
            center: pt(x, 10.0),
            size: StrokeSize::Medium,
        };
        let s1 = doc.add(step(10.0), Style::default());
        let _r = doc.add(rect_shape(0.0, 0.0, 10.0, 10.0), Style::default());
        let s2 = doc.add(step(50.0), Style::default());
        let s3 = doc.add(step(90.0), Style::default());
        assert_eq!(doc.next_step_number(), 4);
        // Stacking order does not change numbers.
        doc.restack(s3, Order::Back);
        assert_eq!(
            [
                doc.step_number(s1),
                doc.step_number(s2),
                doc.step_number(s3)
            ],
            [Some(1), Some(2), Some(3)]
        );
        doc.remove(s1);
        assert_eq!(doc.step_number(s2), Some(1));
        assert_eq!(doc.step_number(s3), Some(2));
        assert_eq!(doc.next_step_number(), 3);
        // "Next" sets the starting value.
        doc.set_next_step(10);
        assert_eq!(doc.step_number(s2), Some(8));
        assert_eq!(doc.next_step_number(), 10);
        doc.set_next_step(1);
        assert_eq!(doc.step_number(s2), Some(1));
        doc.set_step_format(StepFormat::Letters);
        assert_eq!(doc.step_text(s3).as_deref(), Some("B"));
    }

    #[test]
    fn step_labels() {
        assert_eq!(step_label(4, StepFormat::Numbers), "4");
        assert_eq!(step_label(1, StepFormat::Letters), "A");
        assert_eq!(step_label(26, StepFormat::Letters), "Z");
        assert_eq!(step_label(27, StepFormat::Letters), "AA");
        assert_eq!(step_label(4, StepFormat::Roman), "IV");
        assert_eq!(step_label(1994, StepFormat::Roman), "MCMXCIV");
        assert_eq!(step_label(4000, StepFormat::Roman), "4000");
    }

    #[test]
    fn crop_is_clamped_to_the_image() {
        let mut doc = Document::new(800, 600, 1.0);
        assert_eq!(doc.export_area(), PixelRect::new(0, 0, 800, 600));
        assert!(doc.set_crop(Some(PixelRect::new(700, 500, 200, 200))));
        assert_eq!(doc.export_area(), PixelRect::new(700, 500, 100, 100));
        assert!(!doc.set_crop(Some(PixelRect::new(700, 500, 100, 100))));
        assert!(doc.set_crop(None));
    }

    #[test]
    fn stroke_simplification_keeps_the_shape() {
        let mut points: Vec<Point> = (0..=100).map(|i| pt(f64::from(i), 0.0)).collect();
        points.push(pt(100.0, 50.0));
        let simple = simplify_stroke(&points, 0.5);
        assert_eq!(simple, vec![pt(0.0, 0.0), pt(100.0, 0.0), pt(100.0, 50.0)]);
        assert_eq!(simplify_stroke(&points[..2], 0.5).len(), 2);
    }

    #[test]
    fn device_scale_grows_default_sizes() {
        let doc = Document::new(3840, 2160, 2.0);
        assert_eq!(doc.scale(), 2.0);
        let step = Shape::Step {
            center: pt(100.0, 100.0),
            size: StrokeSize::Medium,
        };
        assert_eq!(step.bounds(doc.scale()).w, 60.0);
        assert_eq!(Document::new(10, 10, f64::NAN).scale(), 1.0);
    }

    fn ids(doc: &Document) -> Vec<ObjectId> {
        doc.objects().iter().map(|o| o.id).collect()
    }

    /// Python app bug A1: clicking an object raised it, and undo removed
    /// the topmost object, so undo deleted whatever was clicked last.
    #[test]
    fn undo_after_clicking_the_oldest_object_undoes_the_last_change() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        let b = doc.add(rect_shape(200.0, 0.0, 100.0, 100.0), Style::default());
        let c = doc.add(rect_shape(400.0, 0.0, 100.0, 100.0), Style::default());
        // Click the oldest object.
        assert_eq!(doc.hit_test(pt(0.0, 50.0), 2.0, None), Some(a));
        assert!(doc.undo());
        assert_eq!(ids(&doc), vec![a, b]);
        assert!(doc.redo());
        assert_eq!(ids(&doc), vec![a, b, c]);
    }

    /// Python app bug A1: a delete could not be undone.
    #[test]
    fn a_delete_can_be_undone_in_place() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        let b = doc.add(rect_shape(200.0, 0.0, 100.0, 100.0), Style::default());
        let c = doc.add(rect_shape(400.0, 0.0, 100.0, 100.0), Style::default());
        let removed = doc.remove(b).unwrap();
        assert_eq!(ids(&doc), vec![a, c]);
        assert!(doc.undo());
        assert_eq!(ids(&doc), vec![a, b, c]);
        assert_eq!(doc.object(b), Some(&removed));
    }

    #[test]
    fn a_drag_is_one_step() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        doc.begin_edit();
        for x in 1..=20 {
            doc.set_shape(a, rect_shape(f64::from(x), 0.0, 100.0, 100.0));
        }
        assert!(doc.end_edit());
        assert!(doc.undo());
        assert_eq!(
            doc.object(a).unwrap().shape,
            rect_shape(0.0, 0.0, 100.0, 100.0)
        );
        assert!(doc.undo(), "the add is the step before the drag");
        assert!(doc.objects().is_empty());
    }

    #[test]
    fn a_drag_that_changes_nothing_records_nothing() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        doc.begin_edit();
        doc.set_shape(a, rect_shape(0.0, 0.0, 100.0, 100.0));
        assert!(!doc.end_edit());
        assert!(doc.undo());
        assert!(doc.objects().is_empty());
        assert!(!doc.can_undo());
    }

    #[test]
    fn cancelling_a_drag_puts_it_back() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        doc.begin_edit();
        doc.set_shape(a, rect_shape(50.0, 50.0, 100.0, 100.0));
        doc.cancel_edit();
        assert_eq!(
            doc.object(a).unwrap().shape,
            rect_shape(0.0, 0.0, 100.0, 100.0)
        );
        assert!(!doc.end_edit());
    }

    #[test]
    fn each_kind_of_change_is_one_step() {
        let mut doc = Document::new(800, 600, 1.0);
        let a = doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        let b = doc.add(rect_shape(10.0, 10.0, 100.0, 100.0), Style::default());
        let original = doc.state().clone();

        // Resize as a single call (e.g. from the keyboard).
        assert!(doc.set_shape(a, rect_shape(0.0, 0.0, 150.0, 100.0)));
        // Restyle.
        let red_fill = Style {
            fill: Fill::Solid,
            ..Style::default()
        };
        assert!(doc.set_style(a, red_fill));
        // Stacking order; a no-op is not a step.
        assert!(doc.restack(a, Order::Front));
        assert!(!doc.restack(a, Order::Front));
        // Crop.
        assert!(doc.set_crop(Some(PixelRect::new(0, 0, 400, 300))));
        // Duplicate and delete all.
        assert!(doc.duplicate(b).is_some());
        assert!(doc.remove_all());

        let mut steps = 0;
        while doc.undo() {
            steps += 1;
            if doc.state() == &original {
                break;
            }
        }
        assert_eq!(steps, 6);
    }

    #[test]
    fn a_new_change_clears_redo() {
        let mut doc = Document::new(800, 600, 1.0);
        doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        doc.undo();
        assert!(doc.can_redo());
        doc.add(rect_shape(0.0, 0.0, 50.0, 50.0), Style::default());
        assert!(!doc.can_redo());
        assert!(!doc.redo());
    }

    #[test]
    fn undo_is_capped_at_fifty_steps() {
        let mut doc = Document::new(800, 600, 1.0);
        for i in 0..60 {
            doc.add(rect_shape(f64::from(i), 0.0, 10.0, 10.0), Style::default());
        }
        let mut steps = 0;
        while doc.undo() {
            steps += 1;
        }
        assert_eq!(steps, crate::undo::UNDO_LIMIT);
        assert_eq!(doc.objects().len(), 10);
    }

    #[test]
    fn unsaved_changes() {
        let mut doc = Document::new(800, 600, 1.0);
        assert!(!doc.has_unsaved_changes());
        let a = doc.add(rect_shape(0.0, 0.0, 100.0, 100.0), Style::default());
        assert!(doc.has_unsaved_changes());
        doc.mark_saved();
        assert!(!doc.has_unsaved_changes());
        doc.remove(a);
        assert!(doc.has_unsaved_changes());
        doc.undo();
        assert!(!doc.has_unsaved_changes());
    }
}
