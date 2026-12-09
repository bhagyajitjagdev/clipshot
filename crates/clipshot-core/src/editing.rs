//! The annotation editor's interaction logic, without GTK: what a press,
//! drag and release do with each tool, the selected object, the style each
//! tool draws with, typing text in place, the crop frame and the Esc ladder
//! (ED-11 to ED-13, ED-17 to ED-25, ED-29, E-01 to E-15, A1, A2, A6, A7).
//!
//! Coordinates are image pixels. The GTK layer turns pointer positions into
//! image pixels, calls these methods, then redraws and refreshes its bars.

use crate::annotation::{
    self, Document, DragMods, Fill, Handle, Object, ObjectId, Order, PALETTE, RedactMode, Rgba,
    Shape, SharedImage, StepFormat, StrokeSize, Style, TextStyle, Tool,
};
use crate::geometry::{PixelRect, Point, Rect, Size};

/// Text size of a new text object at scale 1, in image pixels.
pub const DEFAULT_TEXT_SIZE: f64 = 24.0;
/// Text sizes the bar's spin button allows.
pub const TEXT_SIZE_RANGE: (f64, f64) = (6.0, 400.0);
/// Smallest crop, in image pixels.
pub const MIN_CROP: f64 = 8.0;

/// Measures text objects with the same layout the renderer draws (A3).
pub trait TextMetrics {
    /// The box the text object paints, from its origin.
    fn extent(&self, text: &Shape) -> Size;
    /// The byte index in the text nearest to `p` (relative to the origin).
    fn index_at(&self, text: &Shape, p: Point) -> usize;
    /// The index one line up (`lines` < 0) or down from `index`, keeping
    /// the horizontal position.
    fn line_move(&self, text: &Shape, index: usize, lines: i32) -> usize;
}

/// The text properties a text tool draws with.
#[derive(Clone, Debug, PartialEq)]
pub struct TextProps {
    pub font: String,
    /// At scale 1; multiplied by the capture's scale (ED-30).
    pub size: f64,
    pub bold: bool,
    pub style: TextStyle,
}

/// What each tool draws with (E-07: remembered per tool).
#[derive(Clone, Debug, PartialEq)]
pub struct ToolStyles {
    styles: Vec<(Tool, Style)>,
    pub text: TextProps,
    pub redact_mode: RedactMode,
    pub redact_strength: StrokeSize,
    pub step_size: StrokeSize,
}

impl ToolStyles {
    /// The styles a fresh editor starts with: `color` and `stroke` for
    /// every tool, except the highlighter (yellow, large) and redact
    /// (black, for the solid mode).
    pub fn new(color: Rgba, stroke: StrokeSize, font: &str) -> Self {
        let styles = Tool::ALL
            .into_iter()
            .map(|t| {
                let style = match t {
                    Tool::Highlighter => Style {
                        color: PALETTE[2],
                        stroke: StrokeSize::Large,
                        ..Style::default()
                    },
                    Tool::Redact => Style {
                        color: PALETTE[6],
                        ..Style::default()
                    },
                    _ => Style {
                        color,
                        stroke,
                        ..Style::default()
                    },
                };
                (t, style)
            })
            .collect();
        Self {
            styles,
            text: TextProps {
                font: font.to_owned(),
                size: DEFAULT_TEXT_SIZE,
                bold: true,
                style: TextStyle::Outline,
            },
            redact_mode: RedactMode::Blur,
            redact_strength: StrokeSize::Medium,
            step_size: StrokeSize::Medium,
        }
    }

    pub fn style(&self, tool: Tool) -> Style {
        self.styles
            .iter()
            .find(|(t, _)| *t == tool)
            .map(|(_, s)| *s)
            .unwrap_or_default()
    }

    pub fn set_style(&mut self, tool: Tool, style: Style) {
        if let Some(entry) = self.styles.iter_mut().find(|(t, _)| *t == tool) {
            entry.1 = style;
        }
    }
}

/// The tool whose controls edit a shape.
pub fn tool_for(shape: &Shape) -> Tool {
    match shape {
        Shape::Rectangle { .. } => Tool::Rectangle,
        Shape::Ellipse { .. } => Tool::Ellipse,
        Shape::Line { .. } => Tool::Line,
        Shape::Arrow { .. } => Tool::Arrow,
        Shape::Pen { .. } => Tool::Pen,
        Shape::Highlighter { .. } => Tool::Highlighter,
        Shape::Text { .. } => Tool::Text,
        Shape::Step { .. } => Tool::Step,
        Shape::Redact { .. } => Tool::Redact,
        Shape::Image { .. } => Tool::Select,
    }
}

/// Typing in a text object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextEdit {
    pub id: ObjectId,
    /// Byte index of the caret.
    pub cursor: usize,
    /// Other end of the selected text; equal to `cursor` when none is.
    pub anchor: usize,
    /// Made by this edit: emptied, it disappears without an undo step.
    pub is_new: bool,
}

impl TextEdit {
    /// The selected byte range, in order.
    pub fn range(&self) -> (usize, usize) {
        (self.cursor.min(self.anchor), self.cursor.max(self.anchor))
    }
}

/// Caret movements while typing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Caret {
    Left,
    Right,
    WordLeft,
    WordRight,
    LineStart,
    LineEnd,
    Up,
    Down,
    Start,
    End,
}

/// What the pointer would do here, for the cursor shape.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pointer {
    Default,
    Crosshair,
    Move,
    Text,
    Resize(Handle),
}

/// Result of Esc (ED-18).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Escape {
    /// Something was cancelled, finished, deselected or the tool changed.
    Handled,
    /// Nothing left to undo: close the window.
    Close,
}

#[derive(Clone, Debug)]
enum Drag {
    /// Drawing a new shape; created once the drag is long enough.
    Draw {
        tool: Tool,
        start: Point,
        created: Option<ObjectId>,
        before: Option<ObjectId>,
    },
    Stroke {
        id: ObjectId,
        start: Point,
        points: Vec<Point>,
    },
    Move {
        id: ObjectId,
        start: Point,
        original: Shape,
    },
    Resize {
        id: ObjectId,
        handle: Handle,
        original: Shape,
    },
    TextSelect,
    Crop(CropDrag),
}

#[derive(Clone, Copy, Debug)]
enum CropDrag {
    New(Point),
    Move { start: Point, original: Rect },
    Resize { handle: Handle, original: Rect },
}

/// The crop frame while the crop tool is active (ED-24).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CropDraft {
    pub rect: Rect,
    /// Width divided by height, or free.
    pub aspect: Option<f64>,
}

pub struct Session {
    doc: Document,
    tool: Tool,
    pub styles: ToolStyles,
    /// Keep the tool after drawing; otherwise return to Select.
    pub keep_tool: bool,
    selected: Option<ObjectId>,
    drag: Option<Drag>,
    text: Option<TextEdit>,
    crop: Option<CropDraft>,
    metrics: Box<dyn TextMetrics>,
}

impl Session {
    pub fn new(
        doc: Document,
        styles: ToolStyles,
        tool: Tool,
        metrics: Box<dyn TextMetrics>,
    ) -> Self {
        let mut s = Self {
            doc,
            tool: Tool::Select,
            styles,
            keep_tool: true,
            selected: None,
            drag: None,
            text: None,
            crop: None,
            metrics,
        };
        s.set_tool(tool);
        s
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn tool(&self) -> Tool {
        self.tool
    }

    pub fn selected(&self) -> Option<ObjectId> {
        self.selected
    }

    pub fn selected_object(&self) -> Option<&Object> {
        self.selected.and_then(|id| self.doc.object(id))
    }

    pub fn text_edit(&self) -> Option<&TextEdit> {
        self.text.as_ref()
    }

    pub fn crop_draft(&self) -> Option<CropDraft> {
        self.crop
    }

    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }

    /// A new shape or stroke is being drawn (the canvas hides selection
    /// handles meanwhile).
    pub fn is_drawing(&self) -> bool {
        matches!(self.drag, Some(Drag::Draw { .. } | Drag::Stroke { .. }))
    }

    fn scale(&self) -> f64 {
        self.doc.scale()
    }

    fn image_rect(&self) -> Rect {
        let (w, h) = self.doc.image_size();
        Rect::new(0.0, 0.0, f64::from(w), f64::from(h))
    }

    /// The part of the image the canvas shows: everything while cropping,
    /// otherwise the applied crop.
    pub fn visible_area(&self) -> Rect {
        if self.crop.is_some() {
            self.image_rect()
        } else {
            self.doc.export_area().to_rect()
        }
    }

    // ----- tools and selection -----

    pub fn set_tool(&mut self, tool: Tool) {
        self.cancel_drag();
        self.finish_text();
        if tool == Tool::Crop && self.crop.is_none() {
            self.selected = None;
            self.crop = Some(CropDraft {
                rect: self.doc.export_area().to_rect(),
                aspect: None,
            });
        } else if tool != Tool::Crop {
            self.crop = None;
        }
        self.tool = tool;
    }

    pub fn select(&mut self, id: Option<ObjectId>) {
        if self.text.as_ref().map(|t| Some(t.id)) != Some(id) {
            self.finish_text();
        }
        self.selected = id.filter(|id| self.doc.object(*id).is_some());
    }

    /// Drops the selection when its object is gone (after undo or redo).
    fn fix_selection(&mut self) {
        if self
            .selected
            .is_some_and(|id| self.doc.object(id).is_none())
        {
            self.selected = None;
        }
    }

    // ----- pointer -----

    /// A press of the primary button at `p`. `tol` is the hit slack and
    /// `target` the handle size, both in image pixels.
    pub fn press(&mut self, p: Point, tol: f64, target: f64) {
        self.cancel_drag();
        if let Some(edit) = self.text.clone() {
            let inside = self
                .doc
                .object(edit.id)
                .is_some_and(|o| o.shape.bounds(self.scale()).inflate(tol).contains(p));
            if inside {
                self.text_place(p, false);
                self.drag = Some(Drag::TextSelect);
                return;
            }
            // A press outside only finishes the text.
            self.finish_text();
            return;
        }
        if self.tool == Tool::Crop {
            self.crop_press(p, target);
            return;
        }
        // Freehand tools always draw, and leave the stroke unselected, so
        // writing is never interrupted by handles or by grabbing the last
        // stroke (owner, 2026-12-09). Select strokes with the Select tool.
        if matches!(self.tool, Tool::Pen | Tool::Highlighter) {
            self.selected = None;
            self.doc.begin_edit();
            let points = vec![p, p.offset(0.01, 0.0)];
            let shape = stroke_shape(self.tool, points);
            let id = self.doc.add(shape, self.styles.style(self.tool));
            self.drag = Some(Drag::Stroke {
                id,
                start: p,
                points: vec![p],
            });
            return;
        }
        // The selected object's handles and body come first with any tool.
        if let Some(obj) = self.selected_object().cloned() {
            if let Some(handle) = obj.shape.handle_at(p, target, self.scale()) {
                self.doc.begin_edit();
                self.drag = Some(Drag::Resize {
                    id: obj.id,
                    handle,
                    original: obj.shape,
                });
                return;
            }
            let on_body = match self.tool {
                Tool::Select => obj
                    .shape
                    .visual_bounds(&obj.style, self.scale())
                    .inflate(tol)
                    .contains(p),
                _ => obj.shape.hit(&obj.style, p, tol, self.scale()),
            };
            if on_body && !(self.tool == Tool::Text && matches!(obj.shape, Shape::Text { .. })) {
                self.start_move(obj.id, p, obj.shape);
                return;
            }
        }
        match self.tool {
            Tool::Select => match self.doc.hit_test(p, tol, None) {
                Some(id) => {
                    self.selected = Some(id);
                    if let Some(shape) = self.doc.object(id).map(|o| o.shape.clone()) {
                        self.start_move(id, p, shape);
                    }
                }
                None => self.selected = None,
            },
            Tool::Text => {
                let hit = self.doc.hit_test(p, tol, None).filter(|id| {
                    self.doc
                        .object(*id)
                        .is_some_and(|o| matches!(o.shape, Shape::Text { .. }))
                });
                match hit {
                    Some(id) => {
                        self.start_text(id, false);
                        self.text_place(p, false);
                    }
                    None => self.new_text(p),
                }
            }
            Tool::Step => {
                self.doc.begin_edit();
                let shape = Shape::Step {
                    center: p,
                    size: self.styles.step_size,
                };
                let id = self.doc.add(shape.clone(), self.styles.style(Tool::Step));
                self.selected = Some(id);
                self.drag = Some(Drag::Move {
                    id,
                    start: p,
                    original: shape,
                });
            }
            tool => {
                self.doc.begin_edit();
                self.drag = Some(Drag::Draw {
                    tool,
                    start: p,
                    created: None,
                    before: self.selected,
                });
            }
        }
    }

    fn start_move(&mut self, id: ObjectId, p: Point, original: Shape) {
        self.doc.begin_edit();
        self.drag = Some(Drag::Move {
            id,
            start: p,
            original,
        });
    }

    pub fn motion(&mut self, p: Point, mods: DragMods) {
        let Some(drag) = self.drag.clone() else {
            return;
        };
        let scale = self.scale();
        match drag {
            Drag::Draw {
                tool,
                start,
                created,
                before,
            } => {
                let Some(mut shape) = annotation::shape_from_drag(tool, start, p, mods, scale)
                else {
                    return;
                };
                if let Shape::Redact { mode, strength, .. } = &mut shape {
                    *mode = self.styles.redact_mode;
                    *strength = self.styles.redact_strength;
                }
                let id = match created {
                    Some(id) => {
                        self.doc.set_shape(id, shape);
                        id
                    }
                    None => self.doc.add(shape, self.styles.style(tool)),
                };
                self.selected = Some(id);
                self.drag = Some(Drag::Draw {
                    tool,
                    start,
                    created: Some(id),
                    before,
                });
            }
            Drag::Stroke {
                id,
                start,
                mut points,
            } => {
                if mods.constrain {
                    // Shift draws a straight stroke from the start.
                    points = vec![start, p];
                } else if points.last().is_none_or(|q| q.distance(p) >= 0.5 * scale) {
                    points.push(p);
                }
                let shape = stroke_shape(self.tool_of(id), points.clone());
                self.doc.set_shape(id, shape);
                self.drag = Some(Drag::Stroke { id, start, points });
            }
            Drag::Move {
                id,
                start,
                original,
            } => {
                let mut shape = original;
                shape.translate(p.x - start.x, p.y - start.y);
                self.doc.set_shape(id, shape);
            }
            Drag::Resize {
                id,
                handle,
                original,
            } => {
                let shape = original.resized(handle, p, mods, scale);
                self.doc.set_shape(id, shape);
            }
            Drag::TextSelect => self.text_place(p, true),
            Drag::Crop(c) => self.crop_motion(c, p, mods),
        }
    }

    pub fn release(&mut self, p: Point, mods: DragMods) {
        self.motion(p, mods);
        let Some(drag) = self.drag.take() else {
            return;
        };
        match drag {
            Drag::Draw { created, .. } => {
                if created.is_some() {
                    self.doc.end_edit();
                    self.after_drawing();
                } else {
                    // A click without a drag: deselect, draw nothing.
                    self.doc.cancel_edit();
                    self.selected = None;
                }
            }
            Drag::Stroke { id, points, .. } => {
                if points.len() > 2 {
                    let simple = annotation::simplify_stroke(&points, 0.35 * self.scale());
                    self.doc
                        .set_shape(id, stroke_shape(self.tool_of(id), simple));
                }
                self.doc.end_edit();
                self.after_drawing();
            }
            Drag::Move { .. } | Drag::Resize { .. } => {
                self.doc.end_edit();
            }
            Drag::TextSelect | Drag::Crop(_) => {}
        }
    }

    fn after_drawing(&mut self) {
        if !self.keep_tool {
            self.tool = Tool::Select;
        }
    }

    fn tool_of(&self, id: ObjectId) -> Tool {
        self.doc
            .object(id)
            .map(|o| tool_for(&o.shape))
            .unwrap_or(self.tool)
    }

    /// Esc or a right-click during a drag puts everything back (E-15).
    pub fn cancel_drag(&mut self) -> bool {
        let Some(drag) = self.drag.take() else {
            return false;
        };
        match drag {
            Drag::Draw { before, .. } => {
                self.doc.cancel_edit();
                self.selected = before;
            }
            Drag::Stroke { .. } => {
                self.doc.cancel_edit();
                self.selected = None;
            }
            Drag::Move { .. } | Drag::Resize { .. } => self.doc.cancel_edit(),
            Drag::TextSelect | Drag::Crop(_) => {}
        }
        self.fix_selection();
        true
    }

    /// The pointer feedback at `p`.
    pub fn pointer(&self, p: Point, tol: f64, target: f64) -> Pointer {
        if let Some(Drag::Move { .. }) = self.drag {
            return Pointer::Move;
        }
        if let Some(Drag::Resize { handle, .. }) = self.drag {
            return Pointer::Resize(handle);
        }
        if let Some(edit) = &self.text {
            let inside = self
                .doc
                .object(edit.id)
                .is_some_and(|o| o.shape.bounds(self.scale()).inflate(tol).contains(p));
            return if inside {
                Pointer::Text
            } else {
                Pointer::Default
            };
        }
        if let Some(draft) = self.crop {
            if let Some(h) = annotation::box_handle_at(draft.rect, p, target) {
                return Pointer::Resize(h);
            }
            return if draft.rect.contains(p) {
                Pointer::Move
            } else {
                Pointer::Crosshair
            };
        }
        if let Some(obj) = self.selected_object() {
            if let Some(h) = obj.shape.handle_at(p, target, self.scale()) {
                return Pointer::Resize(h);
            }
            let on_body = match self.tool {
                Tool::Select => obj
                    .shape
                    .visual_bounds(&obj.style, self.scale())
                    .inflate(tol)
                    .contains(p),
                _ => obj.shape.hit(&obj.style, p, tol, self.scale()),
            };
            if on_body {
                return Pointer::Move;
            }
        }
        match self.tool {
            Tool::Select => {
                if self.doc.hit_test(p, tol, None).is_some() {
                    Pointer::Move
                } else {
                    Pointer::Default
                }
            }
            Tool::Text => Pointer::Text,
            _ => Pointer::Crosshair,
        }
    }

    // ----- Esc, undo, redo -----

    /// Esc: cancel a drag, then finish typing, then deselect, then return
    /// to the Select tool, then close (ED-18).
    pub fn escape(&mut self) -> Escape {
        if self.cancel_drag() {
            return Escape::Handled;
        }
        if self.text.is_some() {
            self.finish_text();
            return Escape::Handled;
        }
        if self.selected.take().is_some() {
            return Escape::Handled;
        }
        if self.tool != Tool::Select {
            self.set_tool(Tool::Select);
            return Escape::Handled;
        }
        Escape::Close
    }

    pub fn undo(&mut self) -> bool {
        self.cancel_drag();
        self.finish_text();
        let done = self.doc.undo();
        self.fix_selection();
        self.sync_crop_draft();
        done
    }

    pub fn redo(&mut self) -> bool {
        self.cancel_drag();
        self.finish_text();
        let done = self.doc.redo();
        self.fix_selection();
        self.sync_crop_draft();
        done
    }

    fn sync_crop_draft(&mut self) {
        if let Some(draft) = &mut self.crop {
            draft.rect = self.doc.export_area().to_rect();
        }
    }

    pub fn mark_saved(&mut self) {
        self.finish_text();
        self.doc.mark_saved();
    }

    // ----- object commands -----

    pub fn delete_selected(&mut self) -> bool {
        if self.text.is_some() {
            return false;
        }
        match self.selected.take() {
            Some(id) => self.doc.remove(id).is_some(),
            None => false,
        }
    }

    pub fn delete_all(&mut self) -> bool {
        self.cancel_drag();
        self.finish_text();
        self.selected = None;
        self.doc.remove_all()
    }

    pub fn duplicate_selected(&mut self) -> bool {
        self.finish_text();
        let Some(id) = self.selected else {
            return false;
        };
        match self.doc.duplicate(id) {
            Some(new) => {
                self.selected = Some(new);
                true
            }
            None => false,
        }
    }

    pub fn restack_selected(&mut self, order: Order) -> bool {
        match self.selected {
            Some(id) => self.doc.restack(id, order),
            None => false,
        }
    }

    /// Arrow keys move the selected object (ED-29).
    pub fn nudge(&mut self, dx: f64, dy: f64) -> bool {
        if self.text.is_some() || self.drag.is_some() {
            return false;
        }
        let Some(obj) = self.selected_object() else {
            return false;
        };
        let (id, mut shape) = (obj.id, obj.shape.clone());
        shape.translate(dx, dy);
        self.doc.set_shape(id, shape)
    }

    /// Adds a picture centred on `center`, shrunk to fit inside the
    /// visible area (E-17).
    pub fn paste_image(&mut self, image: SharedImage, center: Point) -> ObjectId {
        self.cancel_drag();
        self.finish_text();
        let area = self.visible_area();
        let (w, h) = (f64::from(image.0.width()), f64::from(image.0.height()));
        let k = (area.w / w).min(area.h / h).min(1.0);
        let (w, h) = ((w * k).max(1.0), (h * k).max(1.0));
        let rect = Rect::new(center.x - w / 2.0, center.y - h / 2.0, w, h).move_inside(&area);
        let id = self.doc.add(Shape::Image { rect, image }, Style::default());
        self.set_tool(Tool::Select);
        self.selected = Some(id);
        id
    }

    // ----- styles (ED-05, ED-06, ED-19, ED-20, ED-23, E-07) -----

    /// The tool whose controls the bar shows: the selected object's, or
    /// the current tool's.
    pub fn bar_tool(&self) -> Tool {
        match self.selected_object() {
            Some(o) => tool_for(&o.shape),
            None => self.tool,
        }
    }

    /// The style the bar shows.
    pub fn bar_style(&self) -> Style {
        match self.selected_object() {
            Some(o) => o.style,
            None => self.styles.style(self.tool),
        }
    }

    /// Changes the selected object's style, or the current tool's when
    /// nothing is selected. The tool remembers it either way.
    fn restyle(&mut self, f: impl Fn(&mut Style)) -> bool {
        match self
            .selected_object()
            .map(|o| (o.id, o.style, tool_for(&o.shape)))
        {
            Some((id, mut style, tool)) => {
                f(&mut style);
                let mut remembered = self.styles.style(tool);
                f(&mut remembered);
                self.styles.set_style(tool, remembered);
                self.doc.set_style(id, style)
            }
            None => {
                let mut style = self.styles.style(self.tool);
                f(&mut style);
                self.styles.set_style(self.tool, style);
                false
            }
        }
    }

    pub fn set_color(&mut self, color: Rgba) -> bool {
        self.restyle(|s| s.color = color)
    }

    pub fn set_stroke(&mut self, stroke: StrokeSize) -> bool {
        // Step markers and redaction use the size control for their size
        // and strength.
        match self.bar_tool() {
            Tool::Step => self.set_step_size(stroke),
            Tool::Redact => self.set_redact_strength(stroke),
            _ => self.restyle(|s| s.stroke = stroke),
        }
    }

    /// The size the S, M, L control shows.
    pub fn bar_stroke(&self) -> StrokeSize {
        match (self.bar_tool(), self.selected_object().map(|o| &o.shape)) {
            (Tool::Step, Some(Shape::Step { size, .. })) => *size,
            (Tool::Step, _) => self.styles.step_size,
            (Tool::Redact, Some(Shape::Redact { strength, .. })) => *strength,
            (Tool::Redact, _) => self.styles.redact_strength,
            _ => self.bar_style().stroke,
        }
    }

    pub fn thinner(&mut self) -> bool {
        let s = self.bar_stroke().thinner();
        self.set_stroke(s)
    }

    pub fn thicker(&mut self) -> bool {
        let s = self.bar_stroke().thicker();
        self.set_stroke(s)
    }

    pub fn set_fill(&mut self, fill: Fill) -> bool {
        self.restyle(|s| s.fill = fill)
    }

    pub fn set_shadow(&mut self, shadow: bool) -> bool {
        self.restyle(|s| s.shadow = shadow)
    }

    /// Changes the selected object's shape with `f`, inside the current
    /// text edit if there is one. Text objects are measured again.
    fn reshape(&mut self, f: impl Fn(&mut Shape)) -> bool {
        let Some(obj) = self.selected_object() else {
            return false;
        };
        let (id, mut shape) = (obj.id, obj.shape.clone());
        f(&mut shape);
        self.measure(&mut shape);
        // Text growing while typed or restyled stays inside the visible
        // area, so none of it is cut off on export (A2).
        if let Shape::Text { origin, extent, .. } = &mut shape {
            let r =
                Rect::new(origin.x, origin.y, extent.w, extent.h).move_inside(&self.visible_area());
            *origin = Point::new(r.x, r.y);
        }
        self.doc.set_shape(id, shape)
    }

    fn measure(&self, shape: &mut Shape) {
        let extent = self.metrics.extent(shape);
        if let Shape::Text { extent: e, .. } = shape {
            *e = extent;
        }
    }

    /// The text properties the bar shows.
    pub fn bar_text(&self) -> TextProps {
        match self.selected_object().map(|o| &o.shape) {
            Some(Shape::Text {
                font,
                size,
                bold,
                style,
                ..
            }) => TextProps {
                font: font.clone(),
                size: size / self.scale(),
                bold: *bold,
                style: *style,
            },
            _ => self.styles.text.clone(),
        }
    }

    pub fn set_font(&mut self, family: &str) -> bool {
        self.styles.text.font = family.to_owned();
        let family = family.to_owned();
        self.reshape(|s| {
            if let Shape::Text { font, .. } = s {
                font.clone_from(&family);
            }
        })
    }

    /// `size` is at scale 1, as the bar shows it.
    pub fn set_text_size(&mut self, size: f64) -> bool {
        let size = size.clamp(TEXT_SIZE_RANGE.0, TEXT_SIZE_RANGE.1);
        self.styles.text.size = size;
        let px = size * self.scale();
        self.reshape(|s| {
            if let Shape::Text { size, .. } = s {
                *size = px;
            }
        })
    }

    pub fn set_bold(&mut self, bold: bool) -> bool {
        self.styles.text.bold = bold;
        self.reshape(|s| {
            if let Shape::Text { bold: b, .. } = s {
                *b = bold;
            }
        })
    }

    pub fn set_text_style(&mut self, style: TextStyle) -> bool {
        self.styles.text.style = style;
        self.reshape(|s| {
            if let Shape::Text { style: st, .. } = s {
                *st = style;
            }
        })
    }

    pub fn bar_redact_mode(&self) -> RedactMode {
        match self.selected_object().map(|o| &o.shape) {
            Some(Shape::Redact { mode, .. }) => *mode,
            _ => self.styles.redact_mode,
        }
    }

    pub fn set_redact_mode(&mut self, mode: RedactMode) -> bool {
        self.styles.redact_mode = mode;
        self.reshape(|s| {
            if let Shape::Redact { mode: m, .. } = s {
                *m = mode;
            }
        })
    }

    fn set_redact_strength(&mut self, strength: StrokeSize) -> bool {
        self.styles.redact_strength = strength;
        self.reshape(|s| {
            if let Shape::Redact { strength: st, .. } = s {
                *st = strength;
            }
        })
    }

    fn set_step_size(&mut self, size: StrokeSize) -> bool {
        self.styles.step_size = size;
        self.reshape(|s| {
            if let Shape::Step { size: sz, .. } = s {
                *sz = size;
            }
        })
    }

    pub fn set_next_step(&mut self, next: u32) -> bool {
        self.doc.set_next_step(next)
    }

    pub fn set_step_format(&mut self, format: StepFormat) -> bool {
        self.doc.set_step_format(format)
    }

    // ----- text (ED-12, ED-17, E-05, A2, A3) -----

    /// Starts a text object at `p` (where it was clicked, A2), kept inside
    /// the visible area.
    fn new_text(&mut self, p: Point) {
        let props = self.styles.text.clone();
        let size = props.size * self.scale();
        let mut shape = Shape::Text {
            origin: p.offset(0.0, -size * 0.6),
            text: String::new(),
            font: props.font,
            size,
            bold: props.bold,
            style: props.style,
            extent: Size::default(),
        };
        self.measure(&mut shape);
        let area = self.visible_area();
        if let Shape::Text { origin, extent, .. } = &mut shape {
            let r = Rect::new(origin.x, origin.y, extent.w, extent.h).move_inside(&area);
            *origin = Point::new(r.x, r.y);
        }
        self.doc.begin_edit();
        let id = self.doc.add(shape, self.styles.style(Tool::Text));
        self.selected = Some(id);
        self.text = Some(TextEdit {
            id,
            cursor: 0,
            anchor: 0,
            is_new: true,
        });
    }

    fn start_text(&mut self, id: ObjectId, is_new: bool) {
        let len = match self.doc.object(id).map(|o| &o.shape) {
            Some(Shape::Text { text, .. }) => text.len(),
            _ => return,
        };
        self.finish_text();
        self.doc.begin_edit();
        self.selected = Some(id);
        self.text = Some(TextEdit {
            id,
            cursor: len,
            anchor: 0,
            is_new,
        });
    }

    /// Double-click or Enter on a text object: edit it, all selected.
    pub fn edit_text(&mut self, id: ObjectId) -> bool {
        let is_text = self
            .doc
            .object(id)
            .is_some_and(|o| matches!(o.shape, Shape::Text { .. }));
        if is_text {
            self.cancel_drag();
            self.start_text(id, false);
        }
        is_text
    }

    /// Ends typing. An emptied text disappears; a new one leaves no step.
    pub fn finish_text(&mut self) {
        let Some(edit) = self.text.take() else {
            return;
        };
        let empty = matches!(
            self.doc.object(edit.id).map(|o| &o.shape),
            Some(Shape::Text { text, .. }) if text.trim().is_empty()
        );
        if empty {
            if edit.is_new {
                self.doc.cancel_edit();
            } else {
                self.doc.remove(edit.id);
                self.doc.end_edit();
            }
            self.selected = None;
        } else {
            self.doc.end_edit();
        }
    }

    fn edit_string(&self) -> Option<(TextEdit, String)> {
        let edit = self.text.clone()?;
        match self.doc.object(edit.id).map(|o| &o.shape) {
            Some(Shape::Text { text, .. }) => Some((edit, text.clone())),
            _ => None,
        }
    }

    fn set_text(&mut self, edit: TextEdit, text: String) {
        let id = edit.id;
        self.text = Some(edit);
        self.reshape(|s| {
            if let Shape::Text { text: t, .. } = s {
                t.clone_from(&text);
            }
        });
        // reshape works on the selection; typing always edits that object.
        debug_assert_eq!(self.selected, Some(id));
    }

    /// Types `s` at the caret, replacing any selected text.
    pub fn text_insert(&mut self, s: &str) -> bool {
        let Some((mut edit, mut text)) = self.edit_string() else {
            return false;
        };
        let (a, b) = edit.range();
        text.replace_range(a..b, s);
        edit.cursor = a + s.len();
        edit.anchor = edit.cursor;
        self.set_text(edit, text);
        true
    }

    /// Backspace: deletes the selection or the character before the caret.
    pub fn text_backspace(&mut self) -> bool {
        let Some((mut edit, mut text)) = self.edit_string() else {
            return false;
        };
        let (mut a, b) = edit.range();
        if a == b {
            if a == 0 {
                return false;
            }
            a = prev_boundary(&text, a);
        }
        text.replace_range(a..b, "");
        edit.cursor = a;
        edit.anchor = a;
        self.set_text(edit, text);
        true
    }

    /// Delete: deletes the selection or the character after the caret.
    pub fn text_delete(&mut self) -> bool {
        let Some((mut edit, mut text)) = self.edit_string() else {
            return false;
        };
        let (a, mut b) = edit.range();
        if a == b {
            if b >= text.len() {
                return false;
            }
            b = next_boundary(&text, b);
        }
        text.replace_range(a..b, "");
        edit.cursor = a;
        edit.anchor = a;
        self.set_text(edit, text);
        true
    }

    /// Moves the caret; with `extend` (Shift) the selection grows.
    pub fn text_move(&mut self, caret: Caret, extend: bool) -> bool {
        let Some((mut edit, text)) = self.edit_string() else {
            return false;
        };
        let (a, b) = edit.range();
        let c = edit.cursor;
        let to = match caret {
            Caret::Left if !extend && a != b => a,
            Caret::Right if !extend && a != b => b,
            Caret::Left => prev_boundary(&text, c),
            Caret::Right => next_boundary(&text, c),
            Caret::WordLeft => word_left(&text, c),
            Caret::WordRight => word_right(&text, c),
            Caret::LineStart => text[..c].rfind('\n').map_or(0, |i| i + 1),
            Caret::LineEnd => text[c..].find('\n').map_or(text.len(), |i| c + i),
            Caret::Start => 0,
            Caret::End => text.len(),
            Caret::Up | Caret::Down => {
                let shape = match self.doc.object(edit.id) {
                    Some(o) => o.shape.clone(),
                    None => return false,
                };
                let lines = if caret == Caret::Up { -1 } else { 1 };
                self.metrics.line_move(&shape, c, lines).min(text.len())
            }
        };
        edit.cursor = to;
        if !extend {
            edit.anchor = to;
        }
        self.text = Some(edit);
        true
    }

    pub fn text_select_all(&mut self) -> bool {
        let Some((mut edit, text)) = self.edit_string() else {
            return false;
        };
        edit.anchor = 0;
        edit.cursor = text.len();
        self.text = Some(edit);
        true
    }

    /// The selected text, for copying while typing.
    pub fn text_selection(&self) -> Option<String> {
        let (edit, text) = self.edit_string()?;
        let (a, b) = edit.range();
        (a != b).then(|| text[a..b].to_owned())
    }

    /// Puts the caret under `p`; with `extend` the selection grows to it.
    fn text_place(&mut self, p: Point, extend: bool) {
        let Some(mut edit) = self.text.clone() else {
            return;
        };
        let Some(obj) = self.doc.object(edit.id) else {
            return;
        };
        let Shape::Text { origin, text, .. } = &obj.shape else {
            return;
        };
        let local = Point::new(p.x - origin.x, p.y - origin.y);
        let i = self.metrics.index_at(&obj.shape, local).min(text.len());
        edit.cursor = i;
        if !extend {
            edit.anchor = i;
        }
        self.text = Some(edit);
    }

    // ----- crop (ED-24, E-13) -----

    fn crop_press(&mut self, p: Point, target: f64) {
        let Some(draft) = self.crop else {
            return;
        };
        let drag = if let Some(handle) = annotation::box_handle_at(draft.rect, p, target) {
            CropDrag::Resize {
                handle,
                original: draft.rect,
            }
        } else if draft.rect.contains(p) {
            CropDrag::Move {
                start: p,
                original: draft.rect,
            }
        } else {
            CropDrag::New(p.clamp_to(self.image_rect()))
        };
        self.drag = Some(Drag::Crop(drag));
    }

    fn crop_motion(&mut self, drag: CropDrag, p: Point, mods: DragMods) {
        let Some(mut draft) = self.crop else {
            return;
        };
        let bounds = self.image_rect();
        let min = MIN_CROP * self.scale();
        let p = p.clamp_to(bounds);
        let rect = match drag {
            CropDrag::New(start) => {
                let r = annotation::drag_box(start, p, mods);
                if r.w.max(r.h) < min {
                    return;
                }
                fit_aspect(r, draft.aspect, start)
            }
            CropDrag::Move { start, original } => original
                .translate(p.x - start.x, p.y - start.y)
                .move_inside(&bounds),
            CropDrag::Resize { handle, original } => {
                let mods = DragMods {
                    constrain: draft.aspect.is_some(),
                    ..mods
                };
                annotation::resize_box(original, handle, p, mods, min)
            }
        };
        let rect = match rect.intersect(&bounds) {
            Some(r) if r.w >= min.min(bounds.w) && r.h >= min.min(bounds.h) => r,
            _ => return,
        };
        draft.rect = rect;
        self.crop = Some(draft);
    }

    /// Chooses the crop frame's proportions (width / height), or free.
    pub fn crop_set_aspect(&mut self, aspect: Option<f64>) {
        let Some(mut draft) = self.crop else {
            return;
        };
        draft.aspect = aspect.filter(|a| a.is_finite() && *a > 0.0);
        if let Some(a) = draft.aspect {
            let r = draft.rect;
            let c = r.center();
            let (mut w, mut h) = (r.w, r.w / a);
            if h > r.h {
                h = r.h;
                w = h * a;
            }
            draft.rect =
                Rect::new(c.x - w / 2.0, c.y - h / 2.0, w, h).move_inside(&self.image_rect());
        }
        self.crop = Some(draft);
    }

    /// The crop frame back to the whole image (the bar's Reset).
    pub fn crop_reset(&mut self) {
        let full = self.image_rect();
        if let Some(draft) = &mut self.crop {
            draft.rect = full;
            draft.aspect = None;
        }
    }

    /// Applies the crop frame (one undo step) and returns to Select.
    pub fn crop_apply(&mut self) -> bool {
        let Some(draft) = self.crop else {
            return false;
        };
        let (w, h) = self.doc.image_size();
        let crop = PixelRect::from_rect_clamped(draft.rect, w, h)
            .filter(|c| (c.w, c.h) != (w, h) || c.x != 0 || c.y != 0);
        let changed = self.doc.set_crop(crop);
        self.crop = None;
        self.tool = Tool::Select;
        changed
    }
}

fn stroke_shape(tool: Tool, points: Vec<Point>) -> Shape {
    match tool {
        Tool::Highlighter => Shape::Highlighter { points },
        _ => Shape::Pen { points },
    }
}

/// Shrinks `r` to the aspect ratio, keeping the corner at `anchor`.
fn fit_aspect(r: Rect, aspect: Option<f64>, anchor: Point) -> Rect {
    let Some(a) = aspect else {
        return r;
    };
    let (mut w, mut h) = (r.w, r.h);
    if w / h > a {
        w = h * a;
    } else {
        h = w / a;
    }
    let x = if (r.x - anchor.x).abs() < 1e-9 {
        r.x
    } else {
        r.right() - w
    };
    let y = if (r.y - anchor.y).abs() < 1e-9 {
        r.y
    } else {
        r.bottom() - h
    };
    Rect::new(x, y, w, h)
}

fn prev_boundary(s: &str, i: usize) -> usize {
    s[..i].char_indices().next_back().map_or(0, |(j, _)| j)
}

fn next_boundary(s: &str, i: usize) -> usize {
    s[i..].chars().next().map_or(s.len(), |c| i + c.len_utf8())
}

fn word_left(s: &str, i: usize) -> usize {
    let before = &s[..i];
    let trimmed = before.trim_end_matches(|c: char| !c.is_alphanumeric());
    trimmed
        .char_indices()
        .rev()
        .find(|(_, c)| !c.is_alphanumeric())
        .map_or(0, |(j, c)| j + c.len_utf8())
}

fn word_right(s: &str, i: usize) -> usize {
    let after = &s[i..];
    let skip = after
        .char_indices()
        .find(|(_, c)| c.is_alphanumeric())
        .map_or(after.len(), |(j, _)| j);
    let rest = &after[skip..];
    let word = rest
        .char_indices()
        .find(|(_, c)| !c.is_alphanumeric())
        .map_or(rest.len(), |(j, _)| j);
    i + skip + word
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Monospace stand-in for Pango: each character is 0.6 em wide, each
    /// line 1.2 em tall.
    struct Mono;

    impl TextMetrics for Mono {
        fn extent(&self, shape: &Shape) -> Size {
            let Shape::Text { text, size, .. } = shape else {
                return Size::default();
            };
            let lines: Vec<&str> = text.split('\n').collect();
            let longest = lines
                .iter()
                .map(|l| l.chars().count())
                .max()
                .unwrap_or(0)
                .max(1);
            Size::new(longest as f64 * size * 0.6, lines.len() as f64 * size * 1.2)
        }

        fn index_at(&self, shape: &Shape, p: Point) -> usize {
            let Shape::Text { text, size, .. } = shape else {
                return 0;
            };
            let line = (p.y / (size * 1.2)).floor().max(0.0) as usize;
            let col = (p.x / (size * 0.6)).round().max(0.0) as usize;
            let mut start = 0;
            for (n, l) in text.split('\n').enumerate() {
                if n == line {
                    return start + l.char_indices().nth(col).map_or(l.len(), |(j, _)| j);
                }
                start += l.len() + 1;
            }
            text.len()
        }

        fn line_move(&self, shape: &Shape, index: usize, lines: i32) -> usize {
            let Shape::Text { text, .. } = shape else {
                return index;
            };
            let line_start = text[..index].rfind('\n').map_or(0, |i| i + 1);
            let col = index - line_start;
            if lines < 0 {
                if line_start == 0 {
                    return 0;
                }
                let prev_start = text[..line_start - 1].rfind('\n').map_or(0, |i| i + 1);
                (prev_start + col).min(line_start - 1)
            } else {
                match text[index..].find('\n') {
                    Some(nl) => {
                        let next_start = index + nl + 1;
                        let next_end = text[next_start..]
                            .find('\n')
                            .map_or(text.len(), |i| next_start + i);
                        (next_start + col).min(next_end)
                    }
                    None => text.len(),
                }
            }
        }
    }

    const NONE: DragMods = DragMods {
        constrain: false,
        from_center: false,
    };

    fn session() -> Session {
        Session::new(
            Document::new(800, 600, 1.0),
            ToolStyles::new(PALETTE[0], StrokeSize::Medium, "Adwaita Sans"),
            Tool::Rectangle,
            Box::new(Mono),
        )
    }

    fn drag(s: &mut Session, a: (f64, f64), b: (f64, f64)) {
        s.press(Point::new(a.0, a.1), 3.0, 12.0);
        s.motion(Point::new((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), NONE);
        s.release(Point::new(b.0, b.1), NONE);
    }

    fn click(s: &mut Session, p: (f64, f64)) {
        s.press(Point::new(p.0, p.1), 3.0, 12.0);
        s.release(Point::new(p.0, p.1), NONE);
    }

    #[test]
    fn a_drawn_shape_is_one_undo_step_and_selected() {
        let mut s = session();
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        assert_eq!(s.doc().objects().len(), 1);
        assert_eq!(s.selected(), Some(s.doc().objects()[0].id));
        assert!(s.undo());
        assert!(s.doc().objects().is_empty());
        assert_eq!(s.selected(), None);
        assert!(!s.doc().can_undo());
    }

    #[test]
    fn a_click_with_a_drawing_tool_draws_nothing_and_deselects() {
        let mut s = session();
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        click(&mut s, (500.0, 500.0));
        assert_eq!(s.doc().objects().len(), 1);
        assert_eq!(s.selected(), None);
        assert!(s.undo());
        assert!(s.doc().objects().is_empty());
    }

    #[test]
    fn clicking_an_object_selects_it_without_an_undo_step_or_raising_it() {
        // Owner check step 3 and A1.
        let mut s = session();
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        drag(&mut s, (400.0, 300.0), (500.0, 400.0));
        let first = s.doc().objects()[0].id;
        s.set_tool(Tool::Select);
        click(&mut s, (100.0, 150.0));
        assert_eq!(s.selected(), Some(first));
        assert_eq!(s.doc().objects()[0].id, first, "not raised");
        assert!(s.undo());
        assert_eq!(s.doc().objects().len(), 1);
        assert_eq!(s.doc().objects()[0].id, first, "the last drawn went");
    }

    #[test]
    fn moving_and_resizing_are_undo_steps() {
        let mut s = session();
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        let id = s.doc().objects()[0].id;
        // Drag the body (on the outline, away from handles) to move.
        s.set_tool(Tool::Select);
        drag(&mut s, (150.0, 100.0), (200.0, 120.0));
        assert_eq!(
            s.doc().object(id).map(|o| o.shape.bounds(1.0)),
            Some(Rect::new(150.0, 120.0, 200.0, 100.0))
        );
        // Drag the bottom-right handle to resize.
        drag(&mut s, (350.0, 220.0), (400.0, 260.0));
        assert_eq!(
            s.doc().object(id).map(|o| o.shape.bounds(1.0)),
            Some(Rect::new(150.0, 120.0, 250.0, 140.0))
        );
        assert!(s.undo());
        assert!(s.undo());
        assert_eq!(
            s.doc().object(id).map(|o| o.shape.bounds(1.0)),
            Some(Rect::new(100.0, 100.0, 200.0, 100.0))
        );
    }

    #[test]
    fn delete_can_be_undone() {
        let mut s = session();
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        assert!(s.delete_selected());
        assert!(s.doc().objects().is_empty());
        assert!(s.undo());
        assert_eq!(s.doc().objects().len(), 1);
    }

    #[test]
    fn restyling_the_selection_is_remembered_by_its_tool() {
        let mut s = session();
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        assert!(s.set_color(PALETTE[4]));
        assert_eq!(s.selected_object().map(|o| o.style.color), Some(PALETTE[4]));
        assert_eq!(s.styles.style(Tool::Rectangle).color, PALETTE[4]);
        assert!(s.undo());
        assert_eq!(s.selected_object().map(|o| o.style.color), Some(PALETTE[0]));
        // With nothing selected only the tool changes.
        s.select(None);
        assert!(!s.set_stroke(StrokeSize::Large));
        assert_eq!(s.styles.style(Tool::Rectangle).stroke, StrokeSize::Large);
    }

    #[test]
    fn right_click_cancels_a_shape_in_progress() {
        let mut s = session();
        s.press(Point::new(10.0, 10.0), 3.0, 12.0);
        s.motion(Point::new(200.0, 200.0), NONE);
        assert_eq!(s.doc().objects().len(), 1);
        assert!(s.cancel_drag());
        assert!(s.doc().objects().is_empty());
        assert!(!s.doc().can_undo());
    }

    #[test]
    fn the_esc_ladder() {
        let mut s = session();
        s.press(Point::new(10.0, 10.0), 3.0, 12.0);
        s.motion(Point::new(200.0, 200.0), NONE);
        assert_eq!(s.escape(), Escape::Handled);
        assert!(s.doc().objects().is_empty(), "drag cancelled");
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        assert_eq!(s.escape(), Escape::Handled);
        assert_eq!(s.selected(), None, "deselected");
        assert_eq!(s.tool(), Tool::Rectangle);
        assert_eq!(s.escape(), Escape::Handled);
        assert_eq!(s.tool(), Tool::Select);
        assert_eq!(s.escape(), Escape::Close);
    }

    #[test]
    fn typing_text_is_one_step_and_an_empty_text_vanishes() {
        let mut s = session();
        s.set_tool(Tool::Text);
        click(&mut s, (200.0, 200.0));
        assert!(s.text_edit().is_some());
        assert!(s.text_insert("Hello"));
        assert!(s.text_insert(" world"));
        assert!(s.text_backspace());
        assert_eq!(s.escape(), Escape::Handled);
        let Some(Shape::Text { text, extent, .. }) = s.selected_object().map(|o| o.shape.clone())
        else {
            panic!("no text");
        };
        assert_eq!(text, "Hello worl");
        assert_eq!(extent, Size::new(10.0 * 24.0 * 0.6, 24.0 * 1.2));
        assert!(s.undo());
        assert!(s.doc().objects().is_empty());

        // Clicking and leaving without typing leaves nothing behind.
        click(&mut s, (300.0, 300.0));
        click(&mut s, (600.0, 500.0));
        assert!(s.doc().objects().is_empty());
        assert!(!s.doc().can_undo());
    }

    #[test]
    fn caret_moves_and_selections() {
        let mut s = session();
        s.set_tool(Tool::Text);
        click(&mut s, (100.0, 100.0));
        s.text_insert("one two\nthree");
        s.text_move(Caret::Up, false);
        assert_eq!(s.text_edit().map(|t| t.cursor), Some(5));
        s.text_move(Caret::LineStart, false);
        assert_eq!(s.text_edit().map(|t| t.cursor), Some(0));
        s.text_move(Caret::WordRight, true);
        assert_eq!(s.text_selection().as_deref(), Some("one"));
        s.text_insert("1");
        s.text_move(Caret::End, false);
        s.text_move(Caret::WordLeft, false);
        assert_eq!(s.text_edit().map(|t| t.cursor), Some(6));
        assert!(s.text_select_all());
        assert_eq!(s.text_selection().as_deref(), Some("1 two\nthree"));
        s.text_delete();
        s.text_insert("é");
        assert!(s.text_backspace());
        assert!(!s.text_backspace());
    }

    #[test]
    fn editing_an_old_text_and_emptying_it_deletes_it_undoably() {
        let mut s = session();
        s.set_tool(Tool::Text);
        click(&mut s, (100.0, 100.0));
        s.text_insert("hi");
        s.finish_text();
        let id = s.selected().expect("selected");
        assert!(s.edit_text(id));
        s.text_select_all();
        s.text_backspace();
        s.finish_text();
        assert!(s.doc().objects().is_empty());
        assert!(s.undo());
        assert_eq!(s.doc().objects().len(), 1);
    }

    #[test]
    fn text_restyles_are_measured_again() {
        let mut s = session();
        s.set_tool(Tool::Text);
        click(&mut s, (100.0, 100.0));
        s.text_insert("abc");
        s.finish_text();
        assert!(s.set_text_size(48.0));
        let Some(Shape::Text { extent, size, .. }) = s.selected_object().map(|o| o.shape.clone())
        else {
            panic!("no text");
        };
        assert_eq!(size, 48.0);
        assert_eq!(extent, Size::new(3.0 * 48.0 * 0.6, 48.0 * 1.2));
    }

    #[test]
    fn steps_number_themselves() {
        let mut s = session();
        s.set_tool(Tool::Step);
        click(&mut s, (10.0, 10.0));
        click(&mut s, (60.0, 10.0));
        click(&mut s, (110.0, 10.0));
        let ids: Vec<ObjectId> = s.doc().objects().iter().map(|o| o.id).collect();
        assert_eq!(s.doc().step_text(ids[2]).as_deref(), Some("3"));
        assert_eq!(s.doc().next_step_number(), 4);
        // Each marker is one undo step.
        assert!(s.undo());
        assert_eq!(s.doc().objects().len(), 2);
    }

    #[test]
    fn pen_strokes_are_simplified_and_shift_draws_straight() {
        let mut s = session();
        s.set_tool(Tool::Pen);
        s.press(Point::new(0.0, 0.0), 3.0, 12.0);
        for i in 1..=50 {
            s.motion(Point::new(f64::from(i) * 4.0, 0.0), NONE);
        }
        s.release(Point::new(200.0, 0.0), NONE);
        assert_eq!(s.selected(), None, "strokes are left unselected");
        let Some(Shape::Pen { points }) = s.doc().objects().last().map(|o| o.shape.clone()) else {
            panic!("no pen");
        };
        assert_eq!(points.len(), 2, "a straight stroke keeps its ends only");

        s.set_tool(Tool::Highlighter);
        let shift = DragMods {
            constrain: true,
            from_center: false,
        };
        s.press(Point::new(0.0, 100.0), 3.0, 12.0);
        s.motion(Point::new(50.0, 140.0), shift);
        s.release(Point::new(300.0, 103.0), shift);
        let Some(Shape::Highlighter { points }) = s.doc().objects().last().map(|o| o.shape.clone())
        else {
            panic!("no highlighter");
        };
        assert_eq!(
            points,
            vec![Point::new(0.0, 100.0), Point::new(300.0, 103.0)]
        );
    }

    #[test]
    fn redact_uses_the_tools_mode() {
        let mut s = session();
        s.set_tool(Tool::Redact);
        s.set_redact_mode(RedactMode::Pixelate);
        drag(&mut s, (10.0, 10.0), (100.0, 60.0));
        assert!(matches!(
            s.selected_object().map(|o| &o.shape),
            Some(Shape::Redact {
                mode: RedactMode::Pixelate,
                ..
            })
        ));
        assert_eq!(s.bar_tool(), Tool::Redact);
        s.set_stroke(StrokeSize::Large);
        assert!(matches!(
            s.selected_object().map(|o| &o.shape),
            Some(Shape::Redact {
                strength: StrokeSize::Large,
                ..
            })
        ));
    }

    #[test]
    fn crop_draws_applies_and_undoes() {
        let mut s = session();
        s.set_tool(Tool::Crop);
        assert_eq!(s.visible_area(), Rect::new(0.0, 0.0, 800.0, 600.0));
        // Drag the top-left handle inwards.
        drag(&mut s, (0.0, 0.0), (100.0, 50.0));
        assert_eq!(
            s.crop_draft().map(|d| d.rect),
            Some(Rect::new(100.0, 50.0, 700.0, 550.0))
        );
        assert!(s.crop_apply());
        assert_eq!(s.tool(), Tool::Select);
        assert_eq!(s.doc().export_area(), PixelRect::new(100, 50, 700, 550));
        assert_eq!(s.visible_area(), Rect::new(100.0, 50.0, 700.0, 550.0));
        assert!(s.undo());
        assert_eq!(s.doc().export_area(), PixelRect::new(0, 0, 800, 600));
    }

    #[test]
    fn crop_aspect_and_reset() {
        let mut s = session();
        s.set_tool(Tool::Crop);
        s.crop_set_aspect(Some(1.0));
        assert_eq!(
            s.crop_draft().map(|d| d.rect),
            Some(Rect::new(100.0, 0.0, 600.0, 600.0))
        );
        s.crop_reset();
        assert_eq!(
            s.crop_draft().map(|d| d.rect),
            Some(Rect::new(0.0, 0.0, 800.0, 600.0))
        );
        // Applying the whole image is no crop at all.
        assert!(!s.crop_apply());
        assert_eq!(s.doc().state().crop, None);
    }

    #[test]
    fn nudge_duplicate_and_restack() {
        let mut s = session();
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        drag(&mut s, (400.0, 300.0), (500.0, 400.0));
        let top = s.selected().expect("selected");
        assert!(s.nudge(1.0, 0.0));
        assert_eq!(
            s.selected_object().map(|o| o.shape.bounds(1.0).x),
            Some(401.0)
        );
        assert!(s.restack_selected(Order::Back));
        assert_eq!(s.doc().objects()[0].id, top);
        assert!(s.duplicate_selected());
        assert_eq!(s.doc().objects().len(), 3);
        assert_ne!(s.selected(), Some(top));
    }

    #[test]
    fn a_stroke_starting_on_the_last_one_draws_instead_of_grabbing_it() {
        let mut s = session();
        s.set_tool(Tool::Pen);
        drag(&mut s, (100.0, 100.0), (300.0, 100.0));
        // Starts right on the first stroke and on its bounding box corner.
        drag(&mut s, (100.0, 100.0), (100.0, 300.0));
        assert_eq!(s.doc().objects().len(), 2);
        let first = &s.doc().objects()[0].shape;
        assert_eq!(first.bounds(1.0).y, 100.0, "the first stroke did not move");
        assert!(s.undo());
        assert_eq!(s.doc().objects().len(), 1);
    }

    #[test]
    fn new_text_stays_inside_a_narrow_crop() {
        // A2: the Python app put new text at the window's centre, outside
        // crops narrower than about 380 px.
        let mut s = session();
        s.set_tool(Tool::Crop);
        drag(&mut s, (0.0, 0.0), (500.0, 200.0));
        s.crop_apply();
        let area = s.visible_area();
        assert_eq!(area.w, 300.0);
        s.set_tool(Tool::Text);
        click(&mut s, (790.0, 590.0));
        s.text_insert("Hello");
        s.finish_text();
        let r = s
            .selected_object()
            .map(|o| o.shape.bounds(1.0))
            .expect("text");
        assert!(area.contains_rect(&r), "{r:?} not inside {area:?}");
    }

    #[test]
    fn keep_tool_off_returns_to_select() {
        let mut s = session();
        s.keep_tool = false;
        drag(&mut s, (100.0, 100.0), (300.0, 200.0));
        assert_eq!(s.tool(), Tool::Select);
        assert!(s.selected().is_some());
    }

    #[test]
    fn a_pasted_image_fits_the_visible_area() {
        let mut s = session();
        let img = SharedImage::new(crate::pixels::Image::new(1600, 300));
        let id = s.paste_image(img, Point::new(400.0, 300.0));
        let r = s.doc().object(id).map(|o| o.shape.bounds(1.0));
        assert_eq!(r, Some(Rect::new(0.0, 225.0, 800.0, 150.0)));
        assert_eq!(s.tool(), Tool::Select);
        assert!(s.undo());
        assert!(s.doc().objects().is_empty());
    }
}
