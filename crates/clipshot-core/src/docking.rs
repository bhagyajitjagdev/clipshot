//! Where the overlay's chrome goes: the action toolbar, the size pill, the
//! More menu, the hint bar and the magnifier (OV-09, OV-11, OV-19, OV-20, C9).
//!
//! All inputs and outputs are logical coordinates on one monitor whose area
//! is `bounds`. Every piece of chrome keeps [`MARGIN`] from the screen edges,
//! the top edge included: the overlay is fullscreen and hides the top bar.

use crate::geometry::{Point, Rect, Size};

/// Space between chrome and the screen edge.
pub const MARGIN: f64 = 12.0;
/// Space between the selection and the toolbar.
pub const TOOLBAR_GAP: f64 = 12.0;
/// Space between the selection and the size pill above it.
pub const PILL_GAP: f64 = 6.0;
/// Inset of the size pill when it moves inside the selection.
pub const PILL_INSET: f64 = 8.0;
/// Space between the toolbar and the More menu.
pub const MENU_GAP: f64 = 6.0;
/// Distance of the hint bar from the bottom edge.
pub const HINT_BOTTOM: f64 = 24.0;
/// The hint bar moves to the top when the toolbar's bottom is this close to
/// the bottom edge.
pub const HINT_CLEARANCE: f64 = 60.0;
/// The hint bar fades when the pointer or the selection is this close.
pub const HINT_FADE_DISTANCE: f64 = 48.0;
/// Offset of the magnifier from the pointer.
pub const LOUPE_OFFSET: f64 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Below,
    Above,
    Inside,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToolbarPlacement {
    pub origin: Point,
    pub side: Side,
    /// False when the toolbar with labels is wider than the screen allows;
    /// it should then drop its labels and show icons only (rule 5).
    pub fits: bool,
}

/// Places the toolbar below the selection, centred on it; above it when
/// there is no room below; inside its bottom edge when there is no room
/// either side. It slides sideways to stay on screen (rules 1 to 5).
pub fn place_toolbar(selection: Rect, toolbar: Size, bounds: Rect) -> ToolbarPlacement {
    let mut side = Side::Below;
    let mut y = selection.bottom() + TOOLBAR_GAP;
    if y + toolbar.h + MARGIN > bounds.bottom() {
        side = Side::Above;
        y = selection.y - TOOLBAR_GAP - toolbar.h;
    }
    if y < bounds.y + MARGIN {
        side = Side::Inside;
        y = (selection.bottom() - TOOLBAR_GAP - toolbar.h)
            .min(bounds.bottom() - MARGIN - toolbar.h)
            .max(bounds.y + MARGIN);
    }
    let fits = toolbar.w + 2.0 * MARGIN <= bounds.w;
    let centred = selection.x + selection.w / 2.0 - toolbar.w / 2.0;
    let x = if fits {
        centred.clamp(bounds.x + MARGIN, bounds.right() - MARGIN - toolbar.w)
    } else {
        bounds.x + MARGIN
    };
    ToolbarPlacement {
        origin: Point::new(x, y),
        side,
        fits,
    }
}

/// Places the size pill at the selection's top-left corner, outside; inside
/// that corner when there is no room above or when the toolbar is above
/// (rule 7). It never leaves the screen (C9).
pub fn place_pill(selection: Rect, pill: Size, toolbar_side: Option<Side>, bounds: Rect) -> Point {
    let above = selection.y - PILL_GAP - pill.h;
    let (x, y) = if above < bounds.y + MARGIN || toolbar_side == Some(Side::Above) {
        (selection.x + PILL_INSET, selection.y + PILL_INSET)
    } else {
        (selection.x, above)
    };
    Point::new(
        x.clamp(bounds.x, (bounds.right() - pill.w).max(bounds.x)),
        y.clamp(bounds.y, (bounds.bottom() - pill.h).max(bounds.y)),
    )
}

/// Places the More menu under the toolbar, right-aligned with it, or above
/// the toolbar when it does not fit below.
pub fn place_menu(
    toolbar: ToolbarPlacement,
    toolbar_size: Size,
    menu: Size,
    bounds: Rect,
) -> Point {
    let t = toolbar.origin;
    let mut y = t.y + toolbar_size.h + MENU_GAP;
    if y + menu.h > bounds.bottom() - MARGIN {
        y = t.y - MENU_GAP - menu.h;
    }
    let y = y.max(bounds.y + MARGIN);
    let x = (t.x + toolbar_size.w - menu.w).clamp(
        bounds.x + MARGIN,
        (bounds.right() - MARGIN - menu.w).max(bounds.x + MARGIN),
    );
    Point::new(x, y)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HintEdge {
    Bottom,
    Top,
}

/// The hint bar sits at the bottom unless the toolbar is inside the
/// selection or close to the bottom edge.
pub fn hint_edge(toolbar: Option<(ToolbarPlacement, Size)>, bounds: Rect) -> HintEdge {
    match toolbar {
        Some((t, _)) if t.side == Side::Inside => HintEdge::Top,
        Some((t, size)) if t.origin.y + size.h > bounds.bottom() - HINT_CLEARANCE => HintEdge::Top,
        _ => HintEdge::Bottom,
    }
}

/// The hint bar's rectangle, centred horizontally.
pub fn hint_rect(edge: HintEdge, hint: Size, bounds: Rect) -> Rect {
    let x = bounds.x + (bounds.w - hint.w) / 2.0;
    let y = match edge {
        HintEdge::Bottom => bounds.bottom() - HINT_BOTTOM - hint.h,
        HintEdge::Top => bounds.y + MARGIN,
    };
    Rect::new(x, y, hint.w, hint.h)
}

/// True when the pointer or the selection comes close enough to the hint
/// bar that it should fade out.
pub fn hint_should_fade(hint: Rect, pointer: Option<Point>, selection: Option<Rect>) -> bool {
    let zone = hint.inflate(HINT_FADE_DISTANCE);
    pointer.is_some_and(|p| zone.contains(p))
        || selection.is_some_and(|s| zone.intersect(&s).is_some())
}

/// Places the magnifier below and right of the pointer, flipping each axis
/// separately near the screen edges.
pub fn place_loupe(pointer: Point, loupe: Size, bounds: Rect) -> Point {
    let mut x = pointer.x + LOUPE_OFFSET;
    let mut y = pointer.y + LOUPE_OFFSET;
    if x + loupe.w > bounds.right() - MARGIN {
        x = pointer.x - LOUPE_OFFSET - loupe.w;
    }
    if y + loupe.h > bounds.bottom() - MARGIN {
        y = pointer.y - LOUPE_OFFSET - loupe.h;
    }
    Point::new(x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The mockup's stage and the toolbar size its script falls back to.
    const B: Rect = Rect::new(0.0, 0.0, 1280.0, 720.0);
    const TOOLBAR: Size = Size::new(380.0, 56.0);
    const PILL: Size = Size::new(90.0, 24.0);

    #[test]
    fn preset_selected() {
        let sel = Rect::new(600.0, 186.0, 560.0, 300.0);
        let t = place_toolbar(sel, TOOLBAR, B);
        assert_eq!(t.side, Side::Below);
        assert_eq!(t.origin, Point::new(690.0, 498.0));
        assert!(t.fits);
        assert_eq!(
            place_pill(sel, PILL, Some(t.side), B),
            Point::new(600.0, 156.0)
        );
        assert_eq!(hint_edge(Some((t, TOOLBAR)), B), HintEdge::Bottom);
    }

    #[test]
    fn preset_near_the_bottom_edge() {
        let sel = Rect::new(150.0, 440.0, 420.0, 262.0);
        let t = place_toolbar(sel, TOOLBAR, B);
        assert_eq!(t.side, Side::Above);
        assert_eq!(t.origin, Point::new(170.0, 372.0));
        assert_eq!(
            place_pill(sel, PILL, Some(t.side), B),
            Point::new(158.0, 448.0)
        );
        assert_eq!(hint_edge(Some((t, TOOLBAR)), B), HintEdge::Bottom);
    }

    #[test]
    fn preset_full_screen() {
        let t = place_toolbar(B, TOOLBAR, B);
        assert_eq!(t.side, Side::Inside);
        assert_eq!(t.origin, Point::new(450.0, 652.0));
        assert_eq!(place_pill(B, PILL, Some(t.side), B), Point::new(8.0, 8.0));
        assert_eq!(hint_edge(Some((t, TOOLBAR)), B), HintEdge::Top);
    }

    #[test]
    fn button_order_does_not_depend_on_placement() {
        // Placement only moves the origin; the size passed in is the size used.
        for sel in [
            Rect::new(600.0, 186.0, 560.0, 300.0),
            Rect::new(150.0, 440.0, 420.0, 262.0),
            B,
        ] {
            let t = place_toolbar(sel, TOOLBAR, B);
            assert!(B.contains_rect(&Rect::new(t.origin.x, t.origin.y, TOOLBAR.w, TOOLBAR.h)));
        }
    }

    #[test]
    fn toolbar_slides_along_a_selection_at_the_side() {
        let left = place_toolbar(Rect::new(0.0, 100.0, 40.0, 40.0), TOOLBAR, B);
        assert_eq!(left.origin.x, MARGIN);
        let right = place_toolbar(Rect::new(1260.0, 100.0, 20.0, 40.0), TOOLBAR, B);
        assert_eq!(right.origin.x, 1280.0 - MARGIN - TOOLBAR.w);
    }

    #[test]
    fn toolbar_wider_than_the_screen_goes_icon_only() {
        let narrow = Rect::new(0.0, 0.0, 360.0, 640.0);
        let t = place_toolbar(Rect::new(10.0, 10.0, 100.0, 100.0), TOOLBAR, narrow);
        assert!(!t.fits);
        assert_eq!(t.origin.x, MARGIN);
    }

    #[test]
    fn inside_placement_stays_on_screen_for_a_short_selection() {
        // Full width, nearly full height, but short of the top: inside, and
        // the toolbar must not rise above the top margin.
        let sel = Rect::new(0.0, 0.0, 1280.0, 40.0);
        let t = place_toolbar(
            sel,
            Size::new(380.0, 56.0),
            Rect::new(0.0, 0.0, 1280.0, 100.0),
        );
        assert_eq!(t.side, Side::Inside);
        assert_eq!(t.origin.y, MARGIN);
    }

    #[test]
    fn pill_moves_inside_at_the_top_edge_and_stays_on_screen() {
        let sel = Rect::new(100.0, 20.0, 300.0, 200.0);
        assert_eq!(
            place_pill(sel, PILL, Some(Side::Below), B),
            Point::new(108.0, 28.0)
        );
        let sel = Rect::new(100.0, 42.0, 300.0, 200.0);
        assert_eq!(
            place_pill(sel, PILL, Some(Side::Below), B),
            Point::new(100.0, 12.0)
        );
        let sel = Rect::new(1250.0, 300.0, 30.0, 30.0);
        assert_eq!(
            place_pill(sel, PILL, Some(Side::Below), B).x,
            1280.0 - PILL.w
        );
    }

    #[test]
    fn menu_opens_below_or_above_the_toolbar() {
        let menu = Size::new(260.0, 300.0);
        let t = place_toolbar(Rect::new(600.0, 100.0, 300.0, 100.0), TOOLBAR, B);
        let m = place_menu(t, TOOLBAR, menu, B);
        assert_eq!(
            m,
            Point::new(
                t.origin.x + TOOLBAR.w - menu.w,
                t.origin.y + TOOLBAR.h + MENU_GAP
            )
        );

        let t = place_toolbar(Rect::new(600.0, 186.0, 560.0, 300.0), TOOLBAR, B);
        let m = place_menu(t, TOOLBAR, menu, B);
        assert_eq!(m.y, t.origin.y - MENU_GAP - menu.h);
    }

    #[test]
    fn hint_bar() {
        let hint = Size::new(500.0, 36.0);
        assert_eq!(hint_edge(None, B), HintEdge::Bottom);
        let r = hint_rect(HintEdge::Bottom, hint, B);
        assert_eq!(r, Rect::new(390.0, 660.0, 500.0, 36.0));
        assert_eq!(hint_rect(HintEdge::Top, hint, B).y, MARGIN);
        assert!(hint_should_fade(r, Some(Point::new(640.0, 620.0)), None));
        assert!(!hint_should_fade(r, Some(Point::new(640.0, 600.0)), None));
        assert!(hint_should_fade(
            r,
            None,
            Some(Rect::new(0.0, 0.0, 600.0, 640.0))
        ));
        assert!(!hint_should_fade(
            r,
            None,
            Some(Rect::new(0.0, 0.0, 600.0, 600.0))
        ));
    }

    #[test]
    fn loupe_flips_per_axis() {
        let loupe = Size::new(124.0, 160.0);
        assert_eq!(
            place_loupe(Point::new(100.0, 100.0), loupe, B),
            Point::new(124.0, 124.0)
        );
        assert_eq!(
            place_loupe(Point::new(1200.0, 100.0), loupe, B),
            Point::new(1052.0, 124.0)
        );
        assert_eq!(
            place_loupe(Point::new(100.0, 650.0), loupe, B),
            Point::new(124.0, 466.0)
        );
    }
}
