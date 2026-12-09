//! The capture overlay's selection, as a state machine driven by pointer and
//! key events (OV-02, OV-05 to OV-07, OV-13 to OV-15, OV-22, CF-04, CF-10).
//!
//! All coordinates are logical and local to one monitor, whose area is
//! `bounds`. A finished selection is always at least [`MIN_SIZE`] on each
//! side and always inside `bounds`.

use crate::geometry::{Point, Rect};

/// Smallest selection on either side, in logical pixels.
pub const MIN_SIZE: f64 = 8.0;
/// Hit target of a corner handle (square, centred on the corner).
pub const HANDLE_TARGET: f64 = 24.0;
/// Width of the band along each edge that resizes that edge.
pub const EDGE_BAND: f64 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum State {
    /// Waiting for the first drag ("ARMED" in the design).
    Ready,
    /// Drawing a new rectangle.
    Drawing,
    /// A selection exists and the toolbar is shown.
    Selected,
    /// Moving or resizing the selection.
    Adjusting,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub shift: bool,
    pub ctrl: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        shift: false,
        ctrl: false,
    };
    pub const SHIFT: Self = Self {
        shift: true,
        ctrl: false,
    };
    pub const CTRL: Self = Self {
        shift: false,
        ctrl: true,
    };
    pub const CTRL_SHIFT: Self = Self {
        shift: true,
        ctrl: true,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Button {
    Primary,
    Secondary,
    Middle,
}

/// Keys the selection reacts to. Letters are matched case-insensitively.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Delete,
    Backspace,
    Space,
    Left,
    Right,
    Up,
    Down,
    Char(char),
}

/// A request for the overlay to act on the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Enter: whatever the "Default Action" preference says.
    Default,
    Copy,
    Save,
    SaveAs,
    Annotate,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Nothing changed.
    Ignored,
    /// The state or the rectangle changed; redraw.
    Changed,
    /// Close the overlay without capturing.
    Cancelled,
    /// Run an action on the current selection.
    Run(Action),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edge {
    Top,
    Bottom,
    Left,
    Right,
}

/// What lies under the pointer, relative to a selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Zone {
    Outside,
    Inside,
    Corner(Corner),
    Edge(Edge),
}

impl Zone {
    /// The CSS cursor name GTK uses for this zone (OV-08).
    pub fn cursor_name(self) -> &'static str {
        match self {
            Zone::Outside => "crosshair",
            Zone::Inside => "move",
            Zone::Corner(Corner::TopLeft) => "nw-resize",
            Zone::Corner(Corner::TopRight) => "ne-resize",
            Zone::Corner(Corner::BottomLeft) => "sw-resize",
            Zone::Corner(Corner::BottomRight) => "se-resize",
            Zone::Edge(Edge::Top) => "n-resize",
            Zone::Edge(Edge::Bottom) => "s-resize",
            Zone::Edge(Edge::Left) => "w-resize",
            Zone::Edge(Edge::Right) => "e-resize",
        }
    }
}

/// Which part of `r` the point `p` is over.
///
/// Corner targets are 24 px and edge bands 8 px, centred on the outline,
/// but neither reaches more than a third of the way into the rectangle, so
/// the middle third always moves it, however small it is (A7).
pub fn hit_zone(r: Rect, p: Point) -> Zone {
    let half = HANDLE_TARGET / 2.0;
    let reach_x = (r.w / 3.0).min(half);
    let reach_y = (r.h / 3.0).min(half);
    // Distance into the rectangle from each side (negative outside).
    let from_left = p.x - r.x;
    let from_right = r.right() - p.x;
    let from_top = p.y - r.y;
    let from_bottom = r.bottom() - p.y;
    let near = |d: f64, reach: f64| (-half..=reach).contains(&d);

    let corners = [
        (Corner::TopLeft, from_left, from_top),
        (Corner::TopRight, from_right, from_top),
        (Corner::BottomLeft, from_left, from_bottom),
        (Corner::BottomRight, from_right, from_bottom),
    ];
    for (corner, dx, dy) in corners {
        if near(dx, reach_x) && near(dy, reach_y) {
            return Zone::Corner(corner);
        }
    }

    let band = EDGE_BAND / 2.0;
    let band_x = (r.w / 3.0).min(band);
    let band_y = (r.h / 3.0).min(band);
    let within_x = p.x >= r.x && p.x <= r.right();
    let within_y = p.y >= r.y && p.y <= r.bottom();
    let in_band = |d: f64, reach: f64| (-band..=reach).contains(&d);
    if within_x && in_band(from_top, band_y) {
        return Zone::Edge(Edge::Top);
    }
    if within_x && in_band(from_bottom, band_y) {
        return Zone::Edge(Edge::Bottom);
    }
    if within_y && in_band(from_left, band_x) {
        return Zone::Edge(Edge::Left);
    }
    if within_y && in_band(from_right, band_x) {
        return Zone::Edge(Edge::Right);
    }
    if r.contains(p) {
        Zone::Inside
    } else {
        Zone::Outside
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Drag {
    Draw {
        anchor: Point,
        corner: Point,
        hover: Option<Rect>,
        /// Pointer position while Space is held; the rectangle follows it.
        space: Option<Point>,
        mods: Modifiers,
        /// The selection to return to if this drag is cancelled.
        previous: Option<Rect>,
    },
    Move {
        grab: Point,
        before: Rect,
    },
    Resize {
        zone: Zone,
        before: Rect,
    },
}

/// The selection on one monitor.
#[derive(Clone, Debug)]
pub struct Selection {
    bounds: Rect,
    state: State,
    rect: Option<Rect>,
    drag: Option<Drag>,
    ghost: Option<Rect>,
}

impl Selection {
    /// Starts in [`State::Ready`] on a monitor whose area is `bounds`.
    pub fn new(bounds: Rect) -> Self {
        Self {
            bounds,
            state: State::Ready,
            rect: None,
            drag: None,
            ghost: None,
        }
    }

    /// Starts already selected, covering the whole monitor (OV-17).
    pub fn new_full(bounds: Rect) -> Self {
        let mut s = Self::new(bounds);
        s.select(bounds);
        s
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn bounds(&self) -> Rect {
        self.bounds
    }

    /// The selection, or the rectangle being drawn (which may be smaller
    /// than [`MIN_SIZE`]). `None` in [`State::Ready`].
    pub fn rect(&self) -> Option<Rect> {
        self.rect
    }

    /// True while a handle or edge is being dragged.
    pub fn is_resizing(&self) -> bool {
        matches!(self.drag, Some(Drag::Resize { .. }))
    }

    /// The previous capture's selection, shown as an outline in Ready
    /// (OV-27). Ignored when it does not fit on this monitor.
    pub fn set_ghost(&mut self, ghost: Option<Rect>) {
        self.ghost =
            ghost.filter(|g| self.bounds.contains_rect(g) && g.w >= MIN_SIZE && g.h >= MIN_SIZE);
    }

    pub fn ghost(&self) -> Option<Rect> {
        self.ghost
    }

    /// The zone under `p`, for the cursor. Outside unless something is
    /// selected.
    pub fn zone_at(&self, p: Point) -> Zone {
        match (self.state, self.rect) {
            (State::Selected | State::Adjusting, Some(r)) => hit_zone(r, p),
            _ => Zone::Outside,
        }
    }

    /// A pointer button went down. `hover` is the window under the pointer,
    /// if window outlines are available; a click without a drag selects it.
    pub fn press(
        &mut self,
        p: Point,
        button: Button,
        mods: Modifiers,
        hover: Option<Rect>,
    ) -> Outcome {
        let p = p.clamp_to(self.bounds);
        match button {
            Button::Middle => Outcome::Ignored,
            Button::Secondary => self.secondary(),
            Button::Primary => match self.state {
                State::Ready => {
                    self.start_draw(p, mods, hover, None);
                    Outcome::Changed
                }
                State::Selected => {
                    let Some(r) = self.rect else {
                        return Outcome::Ignored;
                    };
                    match hit_zone(r, p) {
                        Zone::Outside => self.start_draw(p, mods, hover, Some(r)),
                        Zone::Inside => {
                            self.drag = Some(Drag::Move {
                                grab: Point::new(p.x - r.x, p.y - r.y),
                                before: r,
                            });
                            self.state = State::Adjusting;
                        }
                        zone => {
                            self.drag = Some(Drag::Resize { zone, before: r });
                            self.state = State::Adjusting;
                        }
                    }
                    Outcome::Changed
                }
                State::Drawing | State::Adjusting => Outcome::Ignored,
            },
        }
    }

    /// The pointer moved, with or without a button held.
    pub fn motion(&mut self, p: Point, mods: Modifiers) -> Outcome {
        let p = p.clamp_to(self.bounds);
        let Some(drag) = self.drag else {
            return Outcome::Ignored;
        };
        match drag {
            Drag::Draw {
                anchor,
                corner,
                hover,
                space,
                previous,
                ..
            } => {
                let (anchor, corner, space) = match space {
                    Some(last) => {
                        let (a, c) =
                            self.translate_draw(anchor, corner, p.x - last.x, p.y - last.y);
                        (a, c, Some(p))
                    }
                    None => (anchor, p, None),
                };
                self.drag = Some(Drag::Draw {
                    anchor,
                    corner,
                    hover,
                    space,
                    mods,
                    previous,
                });
                self.rect = Some(self.draw_rect(anchor, corner, mods));
            }
            Drag::Move { grab, before } => {
                let moved = Rect::new(p.x - grab.x, p.y - grab.y, before.w, before.h);
                self.rect = Some(moved.move_inside(&self.bounds));
            }
            Drag::Resize { zone, before } => {
                self.rect = Some(self.resize(before, zone, p, mods));
            }
        }
        Outcome::Changed
    }

    /// The primary button was released.
    pub fn release(&mut self, p: Point, mods: Modifiers) -> Outcome {
        if self.drag.is_none() {
            return Outcome::Ignored;
        }
        self.motion(p, mods);
        let Some(drag) = self.drag.take() else {
            return Outcome::Ignored;
        };
        match drag {
            Drag::Draw { hover, .. } => {
                let drawn = self.rect.filter(|r| r.w >= MIN_SIZE && r.h >= MIN_SIZE);
                let window = hover.and_then(|h| h.intersect(&self.bounds));
                match drawn.or(window) {
                    Some(r) => self.select(r),
                    None => self.clear(),
                }
            }
            Drag::Move { .. } | Drag::Resize { .. } => self.state = State::Selected,
        }
        Outcome::Changed
    }

    pub fn key_press(&mut self, key: Key, mods: Modifiers) -> Outcome {
        let key = match key {
            Key::Char(c) => Key::Char(c.to_ascii_lowercase()),
            k => k,
        };
        match key {
            Key::Escape => return Outcome::Cancelled,
            Key::Char('f') if !mods.ctrl => {
                self.drag = None;
                self.select(self.bounds);
                return Outcome::Changed;
            }
            Key::Char('a') if mods.ctrl => {
                self.drag = None;
                self.select(self.bounds);
                return Outcome::Changed;
            }
            _ => {}
        }
        match self.state {
            State::Ready => match key {
                Key::Enter => {
                    let r = self.ghost.unwrap_or_else(|| self.default_rect());
                    self.select(r);
                    Outcome::Changed
                }
                Key::Left | Key::Right | Key::Up | Key::Down => {
                    self.select(self.default_rect());
                    Outcome::Changed
                }
                _ => Outcome::Ignored,
            },
            State::Drawing => match (key, self.drag) {
                (
                    Key::Space,
                    Some(Drag::Draw {
                        anchor,
                        corner,
                        hover,
                        mods: m,
                        previous,
                        ..
                    }),
                ) => {
                    self.drag = Some(Drag::Draw {
                        anchor,
                        corner,
                        hover,
                        space: Some(corner),
                        mods: m,
                        previous,
                    });
                    Outcome::Ignored
                }
                _ => Outcome::Ignored,
            },
            State::Adjusting => Outcome::Ignored,
            State::Selected => self.selected_key(key, mods),
        }
    }

    pub fn key_release(&mut self, key: Key) -> Outcome {
        if let (
            Key::Space,
            Some(Drag::Draw {
                anchor,
                corner,
                hover,
                mods,
                previous,
                ..
            }),
        ) = (key, self.drag)
        {
            self.drag = Some(Drag::Draw {
                anchor,
                corner,
                hover,
                space: None,
                mods,
                previous,
            });
        }
        Outcome::Ignored
    }

    fn selected_key(&mut self, key: Key, mods: Modifiers) -> Outcome {
        let Some(r) = self.rect else {
            return Outcome::Ignored;
        };
        let step = if mods.shift { 10.0 } else { 1.0 };
        let arrow = match key {
            Key::Left => Some((-step, 0.0)),
            Key::Right => Some((step, 0.0)),
            Key::Up => Some((0.0, -step)),
            Key::Down => Some((0.0, step)),
            _ => None,
        };
        if let Some((dx, dy)) = arrow {
            let next = if mods.ctrl {
                // Ctrl resizes from the right and bottom edges.
                let w = (r.w + dx).max(MIN_SIZE).min(self.bounds.right() - r.x);
                let h = (r.h + dy).max(MIN_SIZE).min(self.bounds.bottom() - r.y);
                Rect::new(r.x, r.y, w, h).move_inside(&self.bounds)
            } else {
                r.translate(dx, dy).move_inside(&self.bounds)
            };
            self.rect = Some(next);
            return Outcome::Changed;
        }
        match key {
            Key::Delete | Key::Backspace => {
                self.clear();
                Outcome::Changed
            }
            Key::Enter => Outcome::Run(Action::Default),
            Key::Char('c') if mods.ctrl => Outcome::Run(Action::Copy),
            Key::Char('s') if mods.ctrl && mods.shift => Outcome::Run(Action::SaveAs),
            Key::Char('s') if mods.ctrl => Outcome::Run(Action::Save),
            Key::Char('e') if !mods.ctrl => Outcome::Run(Action::Annotate),
            _ => Outcome::Ignored,
        }
    }

    /// Secondary click: cancels a drag first, then clears the selection,
    /// then cancels the capture (CF-04, OV-15).
    fn secondary(&mut self) -> Outcome {
        match (self.state, self.drag.take()) {
            (State::Ready, _) => Outcome::Cancelled,
            (State::Drawing, Some(Drag::Draw { previous, .. })) => {
                match previous {
                    Some(r) => self.select(r),
                    None => self.clear(),
                }
                Outcome::Changed
            }
            (State::Adjusting, Some(Drag::Move { before, .. } | Drag::Resize { before, .. })) => {
                self.select(before);
                Outcome::Changed
            }
            _ => {
                self.clear();
                Outcome::Changed
            }
        }
    }

    fn start_draw(
        &mut self,
        p: Point,
        mods: Modifiers,
        hover: Option<Rect>,
        previous: Option<Rect>,
    ) {
        self.drag = Some(Drag::Draw {
            anchor: p,
            corner: p,
            hover,
            space: None,
            mods,
            previous,
        });
        self.rect = Some(Rect::new(p.x, p.y, 0.0, 0.0));
        self.state = State::Drawing;
    }

    fn select(&mut self, r: Rect) {
        let r = Rect::new(r.x, r.y, r.w.max(MIN_SIZE), r.h.max(MIN_SIZE)).move_inside(&self.bounds);
        self.rect = Some(r);
        self.state = State::Selected;
    }

    fn clear(&mut self) {
        self.rect = None;
        self.drag = None;
        self.state = State::Ready;
    }

    /// Half the monitor in each direction, centred: the keyboard-only entry.
    fn default_rect(&self) -> Rect {
        let b = self.bounds;
        Rect::new(b.x + b.w / 4.0, b.y + b.h / 4.0, b.w / 2.0, b.h / 2.0)
    }

    /// Moves the drawing rectangle (Space held), keeping it on the monitor.
    fn translate_draw(&self, anchor: Point, corner: Point, dx: f64, dy: f64) -> (Point, Point) {
        let b = self.bounds;
        let dx = dx.clamp(
            b.x - anchor.x.min(corner.x),
            b.right() - anchor.x.max(corner.x),
        );
        let dy = dy.clamp(
            b.y - anchor.y.min(corner.y),
            b.bottom() - anchor.y.max(corner.y),
        );
        (anchor.offset(dx, dy), corner.offset(dx, dy))
    }

    /// The rectangle being drawn: Shift makes it square, Ctrl grows it from
    /// the starting point as its centre. Never leaves the monitor.
    fn draw_rect(&self, anchor: Point, corner: Point, mods: Modifiers) -> Rect {
        let b = self.bounds;
        let dx = corner.x - anchor.x;
        let dy = corner.y - anchor.y;
        if mods.ctrl {
            let room_x = (anchor.x - b.x).min(b.right() - anchor.x);
            let room_y = (anchor.y - b.y).min(b.bottom() - anchor.y);
            let (mut hx, mut hy) = (dx.abs().min(room_x), dy.abs().min(room_y));
            if mods.shift {
                let side = dx.abs().max(dy.abs()).min(room_x).min(room_y);
                (hx, hy) = (side, side);
            }
            return Rect::new(anchor.x - hx, anchor.y - hy, 2.0 * hx, 2.0 * hy);
        }
        if mods.shift {
            let room_x = if dx >= 0.0 {
                b.right() - anchor.x
            } else {
                anchor.x - b.x
            };
            let room_y = if dy >= 0.0 {
                b.bottom() - anchor.y
            } else {
                anchor.y - b.y
            };
            let side = dx.abs().max(dy.abs()).min(room_x).min(room_y);
            let end = Point::new(anchor.x + side.copysign(dx), anchor.y + side.copysign(dy));
            return Rect::from_points(anchor, end);
        }
        Rect::from_points(anchor, corner)
    }

    /// Resizes `before` by dragging `zone` to `p`. Shift keeps the aspect
    /// ratio (corners only), Ctrl resizes about the centre. The result is
    /// at least [`MIN_SIZE`] and inside the monitor.
    fn resize(&self, before: Rect, zone: Zone, p: Point, mods: Modifiers) -> Rect {
        let b = self.bounds;
        let c = before.center();
        let (mut x0, mut y0, mut x1, mut y1) =
            (before.x, before.y, before.right(), before.bottom());
        let (moves_left, moves_right, moves_top, moves_bottom) = match zone {
            Zone::Corner(Corner::TopLeft) => (true, false, true, false),
            Zone::Corner(Corner::TopRight) => (false, true, true, false),
            Zone::Corner(Corner::BottomLeft) => (true, false, false, true),
            Zone::Corner(Corner::BottomRight) => (false, true, false, true),
            Zone::Edge(Edge::Top) => (false, false, true, false),
            Zone::Edge(Edge::Bottom) => (false, false, false, true),
            Zone::Edge(Edge::Left) => (true, false, false, false),
            Zone::Edge(Edge::Right) => (false, true, false, false),
            Zone::Inside | Zone::Outside => return before,
        };
        let horizontal = moves_left || moves_right;
        let vertical = moves_top || moves_bottom;

        if mods.ctrl {
            if horizontal {
                let room = (c.x - b.x).min(b.right() - c.x);
                let half = (p.x - c.x)
                    .abs()
                    .clamp(MIN_SIZE / 2.0, room.max(MIN_SIZE / 2.0));
                (x0, x1) = (c.x - half, c.x + half);
            }
            if vertical {
                let room = (c.y - b.y).min(b.bottom() - c.y);
                let half = (p.y - c.y)
                    .abs()
                    .clamp(MIN_SIZE / 2.0, room.max(MIN_SIZE / 2.0));
                (y0, y1) = (c.y - half, c.y + half);
            }
        } else {
            if moves_left {
                x0 = p.x;
            }
            if moves_right {
                x1 = p.x;
            }
            if moves_top {
                y0 = p.y;
            }
            if moves_bottom {
                y1 = p.y;
            }
        }

        let mut r = Rect::from_points(Point::new(x0, y0), Point::new(x1, y1));
        if mods.shift && horizontal && vertical && before.h > 0.0 {
            r = keep_aspect(r, before.w / before.h, zone, before, mods.ctrl);
        }
        let r = r.intersect(&b).unwrap_or(r);
        // Grow back to the minimum away from the fixed side, inside the monitor.
        let w = r.w.max(MIN_SIZE);
        let h = r.h.max(MIN_SIZE);
        let x = if moves_left && !mods.ctrl {
            r.right() - w
        } else {
            r.x
        };
        let y = if moves_top && !mods.ctrl {
            r.bottom() - h
        } else {
            r.y
        };
        Rect::new(x, y, w, h).move_inside(&b)
    }
}

/// Shrinks `r` to the aspect ratio `aspect`, keeping the corner opposite the
/// dragged one (or the centre, with Ctrl) in place.
fn keep_aspect(r: Rect, aspect: f64, zone: Zone, before: Rect, from_center: bool) -> Rect {
    let (mut w, mut h) = (r.w, r.h);
    if w / h.max(f64::EPSILON) > aspect {
        w = h * aspect;
    } else {
        h = w / aspect;
    }
    if from_center {
        let c = before.center();
        return Rect::new(c.x - w / 2.0, c.y - h / 2.0, w, h);
    }
    // The fixed corner is the one opposite the handle, as it was before the
    // drag; the rectangle may have flipped past it.
    let fixed = match zone {
        Zone::Corner(Corner::TopLeft) => Point::new(before.right(), before.bottom()),
        Zone::Corner(Corner::TopRight) => Point::new(before.x, before.bottom()),
        Zone::Corner(Corner::BottomLeft) => Point::new(before.right(), before.y),
        _ => Point::new(before.x, before.y),
    };
    let x = if (r.x - fixed.x).abs() < 1e-9 {
        fixed.x
    } else {
        fixed.x - w
    };
    let y = if (r.y - fixed.y).abs() < 1e-9 {
        fixed.y
    } else {
        fixed.y - h
    };
    Rect::new(x, y, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const B: Rect = Rect::new(0.0, 0.0, 1280.0, 720.0);

    fn pt(x: f64, y: f64) -> Point {
        Point::new(x, y)
    }

    fn drag(s: &mut Selection, from: Point, to: Point, mods: Modifiers) {
        s.press(from, Button::Primary, mods, None);
        s.motion(
            Point::new((from.x + to.x) / 2.0, (from.y + to.y) / 2.0),
            mods,
        );
        s.motion(to, mods);
        s.release(to, mods);
    }

    fn selected(r: Rect) -> Selection {
        let mut s = Selection::new(B);
        drag(
            &mut s,
            r.origin(),
            pt(r.right(), r.bottom()),
            Modifiers::NONE,
        );
        assert_eq!(s.state(), State::Selected);
        assert_eq!(s.rect(), Some(r));
        s
    }

    #[test]
    fn drag_from_ready_selects() {
        let mut s = Selection::new(B);
        assert_eq!(
            s.press(pt(100.0, 100.0), Button::Primary, Modifiers::NONE, None),
            Outcome::Changed
        );
        assert_eq!(s.state(), State::Drawing);
        s.motion(pt(300.0, 250.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 100.0, 200.0, 150.0)));
        s.release(pt(300.0, 250.0), Modifiers::NONE);
        assert_eq!(s.state(), State::Selected);
    }

    #[test]
    fn dragging_up_and_left_normalises() {
        let mut s = Selection::new(B);
        drag(&mut s, pt(300.0, 250.0), pt(100.0, 100.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 100.0, 200.0, 150.0)));
    }

    #[test]
    fn click_without_drag_returns_to_ready() {
        let mut s = Selection::new(B);
        drag(&mut s, pt(100.0, 100.0), pt(104.0, 103.0), Modifiers::NONE);
        assert_eq!(s.state(), State::Ready);
        assert_eq!(s.rect(), None);
    }

    #[test]
    fn click_on_a_hovered_window_selects_it_clamped() {
        let mut s = Selection::new(B);
        let window = Rect::new(560.0, 150.0, 800.0, 470.0);
        s.press(
            pt(700.0, 300.0),
            Button::Primary,
            Modifiers::NONE,
            Some(window),
        );
        s.release(pt(701.0, 300.0), Modifiers::NONE);
        assert_eq!(s.state(), State::Selected);
        assert_eq!(s.rect(), Some(Rect::new(560.0, 150.0, 720.0, 470.0)));
    }

    #[test]
    fn a_real_drag_wins_over_the_hovered_window() {
        let mut s = Selection::new(B);
        let window = Rect::new(0.0, 0.0, 1280.0, 720.0);
        s.press(
            pt(100.0, 100.0),
            Button::Primary,
            Modifiers::NONE,
            Some(window),
        );
        s.release(pt(200.0, 200.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 100.0, 100.0, 100.0)));
    }

    #[test]
    fn drag_inside_moves_and_stays_on_screen() {
        let mut s = selected(Rect::new(600.0, 186.0, 560.0, 300.0));
        s.press(pt(800.0, 300.0), Button::Primary, Modifiers::NONE, None);
        assert_eq!(s.state(), State::Adjusting);
        s.motion(pt(700.0, 250.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(500.0, 136.0, 560.0, 300.0)));
        s.motion(pt(2000.0, 300.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(720.0, 186.0, 560.0, 300.0)));
        s.release(pt(2000.0, 300.0), Modifiers::NONE);
        assert_eq!(s.state(), State::Selected);
    }

    #[test]
    fn corner_resizes_from_the_opposite_corner() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.press(pt(301.0, 201.0), Button::Primary, Modifiers::NONE, None);
        assert!(s.is_resizing());
        s.motion(pt(400.0, 260.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 100.0, 300.0, 160.0)));
        // Past the fixed corner the rectangle flips.
        s.motion(pt(50.0, 60.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(50.0, 60.0, 50.0, 40.0)));
        s.release(pt(50.0, 60.0), Modifiers::NONE);
        assert_eq!(s.state(), State::Selected);
    }

    #[test]
    fn edge_resizes_one_side_only() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.press(pt(200.0, 99.0), Button::Primary, Modifiers::NONE, None);
        assert!(s.is_resizing());
        s.release(pt(250.0, 40.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 40.0, 200.0, 160.0)));
    }

    #[test]
    fn resize_never_goes_below_the_minimum() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.press(pt(300.0, 200.0), Button::Primary, Modifiers::NONE, None);
        s.release(pt(102.0, 103.0), Modifiers::NONE);
        let r = s.rect().unwrap();
        assert_eq!((r.x, r.y, r.w, r.h), (100.0, 100.0, MIN_SIZE, MIN_SIZE));
        // Dragging the left edge onto the right edge keeps the right edge.
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.press(pt(99.0, 150.0), Button::Primary, Modifiers::NONE, None);
        s.release(pt(300.0, 150.0), Modifiers::NONE);
        assert_eq!(
            s.rect(),
            Some(Rect::new(300.0 - MIN_SIZE, 100.0, MIN_SIZE, 100.0))
        );
    }

    #[test]
    fn shift_on_a_corner_keeps_the_aspect_ratio() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.press(pt(300.0, 200.0), Button::Primary, Modifiers::SHIFT, None);
        s.release(pt(500.0, 210.0), Modifiers::SHIFT);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 100.0, 220.0, 110.0)));
    }

    #[test]
    fn ctrl_on_a_corner_resizes_about_the_centre() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.press(pt(300.0, 200.0), Button::Primary, Modifiers::CTRL, None);
        s.release(pt(350.0, 220.0), Modifiers::CTRL);
        assert_eq!(s.rect(), Some(Rect::new(50.0, 80.0, 300.0, 140.0)));
    }

    #[test]
    fn drag_outside_starts_a_new_selection() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.press(pt(600.0, 400.0), Button::Primary, Modifiers::NONE, None);
        assert_eq!(s.state(), State::Drawing);
        s.release(pt(700.0, 500.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(600.0, 400.0, 100.0, 100.0)));
    }

    #[test]
    fn shift_draws_a_square_and_ctrl_draws_from_the_centre() {
        let mut s = Selection::new(B);
        drag(&mut s, pt(100.0, 100.0), pt(300.0, 150.0), Modifiers::SHIFT);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 100.0, 200.0, 200.0)));

        let mut s = Selection::new(B);
        drag(&mut s, pt(400.0, 300.0), pt(450.0, 320.0), Modifiers::CTRL);
        assert_eq!(s.rect(), Some(Rect::new(350.0, 280.0, 100.0, 40.0)));

        // A square that would leave the screen stops at the edge.
        let mut s = Selection::new(B);
        drag(
            &mut s,
            pt(1200.0, 100.0),
            pt(1250.0, 400.0),
            Modifiers::SHIFT,
        );
        assert_eq!(s.rect(), Some(Rect::new(1200.0, 100.0, 80.0, 80.0)));
    }

    #[test]
    fn space_moves_the_rectangle_being_drawn() {
        let mut s = Selection::new(B);
        s.press(pt(100.0, 100.0), Button::Primary, Modifiers::NONE, None);
        s.motion(pt(200.0, 150.0), Modifiers::NONE);
        s.key_press(Key::Space, Modifiers::NONE);
        s.motion(pt(250.0, 170.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(150.0, 120.0, 100.0, 50.0)));
        s.key_release(Key::Space);
        s.motion(pt(300.0, 200.0), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(150.0, 120.0, 150.0, 80.0)));
        s.release(pt(300.0, 200.0), Modifiers::NONE);
        assert_eq!(s.state(), State::Selected);
    }

    #[test]
    fn escape_cancels_from_every_state() {
        let mut ready = Selection::new(B);
        assert_eq!(
            ready.key_press(Key::Escape, Modifiers::NONE),
            Outcome::Cancelled
        );

        let mut drawing = Selection::new(B);
        drawing.press(pt(10.0, 10.0), Button::Primary, Modifiers::NONE, None);
        assert_eq!(
            drawing.key_press(Key::Escape, Modifiers::NONE),
            Outcome::Cancelled
        );

        let mut sel = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        assert_eq!(
            sel.key_press(Key::Escape, Modifiers::NONE),
            Outcome::Cancelled
        );

        sel.press(pt(200.0, 150.0), Button::Primary, Modifiers::NONE, None);
        assert_eq!(sel.state(), State::Adjusting);
        assert_eq!(
            sel.key_press(Key::Escape, Modifiers::NONE),
            Outcome::Cancelled
        );
    }

    #[test]
    fn secondary_click_ladder() {
        let mut s = Selection::new(B);
        assert_eq!(
            s.press(pt(5.0, 5.0), Button::Secondary, Modifiers::NONE, None),
            Outcome::Cancelled
        );

        // While drawing: cancels the drag.
        let mut s = Selection::new(B);
        s.press(pt(10.0, 10.0), Button::Primary, Modifiers::NONE, None);
        s.motion(pt(100.0, 100.0), Modifiers::NONE);
        s.press(pt(100.0, 100.0), Button::Secondary, Modifiers::NONE, None);
        assert_eq!(s.state(), State::Ready);

        // While redrawing over an existing selection: back to it.
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.press(pt(600.0, 400.0), Button::Primary, Modifiers::NONE, None);
        s.motion(pt(700.0, 500.0), Modifiers::NONE);
        s.press(pt(700.0, 500.0), Button::Secondary, Modifiers::NONE, None);
        assert_eq!(s.state(), State::Selected);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 100.0, 200.0, 100.0)));

        // While adjusting: back to the rectangle before the drag.
        s.press(pt(200.0, 150.0), Button::Primary, Modifiers::NONE, None);
        s.motion(pt(400.0, 350.0), Modifiers::NONE);
        s.press(pt(400.0, 350.0), Button::Secondary, Modifiers::NONE, None);
        assert_eq!(s.rect(), Some(Rect::new(100.0, 100.0, 200.0, 100.0)));

        // Selected: clears, then the next one cancels.
        assert_eq!(
            s.press(pt(5.0, 5.0), Button::Secondary, Modifiers::NONE, None),
            Outcome::Changed
        );
        assert_eq!(s.state(), State::Ready);
        assert_eq!(
            s.press(pt(5.0, 5.0), Button::Secondary, Modifiers::NONE, None),
            Outcome::Cancelled
        );
    }

    #[test]
    fn f_and_ctrl_a_select_the_whole_monitor() {
        let mut s = Selection::new(B);
        s.key_press(Key::Char('F'), Modifiers::NONE);
        assert_eq!((s.state(), s.rect()), (State::Selected, Some(B)));

        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.key_press(Key::Char('a'), Modifiers::CTRL);
        assert_eq!(s.rect(), Some(B));

        assert_eq!(Selection::new_full(B).rect(), Some(B));
    }

    #[test]
    fn keyboard_entry_in_ready() {
        let mut s = Selection::new(B);
        s.key_press(Key::Down, Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(320.0, 180.0, 640.0, 360.0)));

        let mut s = Selection::new(B);
        s.key_press(Key::Enter, Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(320.0, 180.0, 640.0, 360.0)));

        // Enter reuses the remembered selection (OV-27).
        let mut s = Selection::new(B);
        s.set_ghost(Some(Rect::new(10.0, 20.0, 30.0, 40.0)));
        s.key_press(Key::Enter, Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(10.0, 20.0, 30.0, 40.0)));

        // A ghost that does not fit this monitor is dropped.
        let mut s = Selection::new(B);
        s.set_ghost(Some(Rect::new(1270.0, 20.0, 30.0, 40.0)));
        assert_eq!(s.ghost(), None);
    }

    #[test]
    fn arrows_nudge_and_ctrl_arrows_resize() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.key_press(Key::Right, Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(101.0, 100.0, 200.0, 100.0)));
        s.key_press(Key::Up, Modifiers::SHIFT);
        assert_eq!(s.rect(), Some(Rect::new(101.0, 90.0, 200.0, 100.0)));
        s.key_press(Key::Left, Modifiers::CTRL);
        assert_eq!(s.rect(), Some(Rect::new(101.0, 90.0, 199.0, 100.0)));
        s.key_press(Key::Down, Modifiers::CTRL_SHIFT);
        assert_eq!(s.rect(), Some(Rect::new(101.0, 90.0, 199.0, 110.0)));
        for _ in 0..100 {
            s.key_press(Key::Left, Modifiers::CTRL_SHIFT);
        }
        assert_eq!(s.rect().unwrap().w, MIN_SIZE);
        for _ in 0..300 {
            s.key_press(Key::Left, Modifiers::SHIFT);
        }
        assert_eq!(s.rect().unwrap().x, 0.0);
    }

    #[test]
    fn delete_clears_the_selection() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.key_press(Key::Delete, Modifiers::NONE);
        assert_eq!((s.state(), s.rect()), (State::Ready, None));
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        s.key_press(Key::Backspace, Modifiers::NONE);
        assert_eq!(s.state(), State::Ready);
    }

    #[test]
    fn action_keys_only_when_selected() {
        let mut s = selected(Rect::new(100.0, 100.0, 200.0, 100.0));
        assert_eq!(
            s.key_press(Key::Enter, Modifiers::NONE),
            Outcome::Run(Action::Default)
        );
        assert_eq!(
            s.key_press(Key::Char('c'), Modifiers::CTRL),
            Outcome::Run(Action::Copy)
        );
        assert_eq!(
            s.key_press(Key::Char('s'), Modifiers::CTRL),
            Outcome::Run(Action::Save)
        );
        assert_eq!(
            s.key_press(Key::Char('S'), Modifiers::CTRL_SHIFT),
            Outcome::Run(Action::SaveAs)
        );
        assert_eq!(
            s.key_press(Key::Char('e'), Modifiers::NONE),
            Outcome::Run(Action::Annotate)
        );
        assert_eq!(
            s.key_press(Key::Char('c'), Modifiers::NONE),
            Outcome::Ignored
        );

        let mut ready = Selection::new(B);
        assert_eq!(
            ready.key_press(Key::Char('c'), Modifiers::CTRL),
            Outcome::Ignored
        );
        assert_eq!(
            ready.key_press(Key::Char('e'), Modifiers::NONE),
            Outcome::Ignored
        );
    }

    #[test]
    fn zones_and_cursors() {
        let r = Rect::new(100.0, 100.0, 200.0, 100.0);
        assert_eq!(hit_zone(r, pt(100.0, 100.0)), Zone::Corner(Corner::TopLeft));
        assert_eq!(hit_zone(r, pt(89.0, 89.0)), Zone::Corner(Corner::TopLeft));
        assert_eq!(hit_zone(r, pt(87.0, 100.0)), Zone::Outside);
        assert_eq!(
            hit_zone(r, pt(311.0, 211.0)),
            Zone::Corner(Corner::BottomRight)
        );
        assert_eq!(hit_zone(r, pt(200.0, 97.0)), Zone::Edge(Edge::Top));
        assert_eq!(hit_zone(r, pt(200.0, 103.0)), Zone::Edge(Edge::Top));
        assert_eq!(hit_zone(r, pt(200.0, 105.0)), Zone::Inside);
        assert_eq!(hit_zone(r, pt(302.0, 150.0)), Zone::Edge(Edge::Right));
        assert_eq!(hit_zone(r, pt(200.0, 150.0)), Zone::Inside);
        assert_eq!(hit_zone(r, pt(500.0, 150.0)), Zone::Outside);
        assert_eq!(Zone::Corner(Corner::TopRight).cursor_name(), "ne-resize");
        assert_eq!(Zone::Inside.cursor_name(), "move");

        let s = Selection::new(B);
        assert_eq!(s.zone_at(pt(100.0, 100.0)), Zone::Outside);
    }

    #[test]
    fn a_small_selection_can_still_be_moved_from_its_middle() {
        let r = Rect::new(100.0, 100.0, 12.0, 12.0);
        assert_eq!(hit_zone(r, pt(106.0, 106.0)), Zone::Inside);
        assert_eq!(hit_zone(r, pt(100.0, 100.0)), Zone::Corner(Corner::TopLeft));
        let mut s = selected(Rect::new(100.0, 100.0, 9.0, 9.0));
        s.press(pt(104.5, 104.5), Button::Primary, Modifiers::NONE, None);
        s.release(pt(204.5, 154.5), Modifiers::NONE);
        assert_eq!(s.rect(), Some(Rect::new(200.0, 150.0, 9.0, 9.0)));
    }

    /// Random input never leaves a finished selection below the minimum or
    /// off the monitor.
    #[test]
    fn invariants_hold_under_random_input() {
        let mut seed: u64 = 0x2545_F491_4F6C_DD1D;
        let mut next = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for _ in 0..200 {
            let mut s = Selection::new(B);
            for _ in 0..60 {
                let p = pt((next() % 1500) as f64 - 100.0, (next() % 900) as f64 - 90.0);
                let mods = match next() % 4 {
                    0 => Modifiers::NONE,
                    1 => Modifiers::SHIFT,
                    2 => Modifiers::CTRL,
                    _ => Modifiers::CTRL_SHIFT,
                };
                let out = match next() % 9 {
                    0 | 1 => s.press(p, Button::Primary, mods, None),
                    2..=4 => s.motion(p, mods),
                    5 | 6 => s.release(p, mods),
                    7 => s.key_press(
                        [
                            Key::Left,
                            Key::Right,
                            Key::Up,
                            Key::Down,
                            Key::Space,
                            Key::Delete,
                        ][(next() % 6) as usize],
                        mods,
                    ),
                    _ => s.key_release(Key::Space),
                };
                assert_ne!(out, Outcome::Cancelled);
                if matches!(s.state(), State::Selected | State::Adjusting) {
                    let r = s.rect().unwrap();
                    assert!(
                        r.w >= MIN_SIZE - 1e-9 && r.h >= MIN_SIZE - 1e-9,
                        "{r:?} too small"
                    );
                    assert!(B.contains_rect(&r), "{r:?} off screen");
                }
            }
        }
    }
}
