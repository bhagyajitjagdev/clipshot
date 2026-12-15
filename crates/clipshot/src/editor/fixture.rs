//! The mockup's editor scene for `--dump-ui`: a 720x420 part of the
//! fixture desktop with a rectangle, an arrow, outlined text, three step
//! numbers, a highlight and a blur, drawn by driving the session as the
//! pointer would.

use clipshot_core::annotation::{DragMods, ObjectId, Tool};
use clipshot_core::editing::Session;
use clipshot_core::geometry::{PixelRect, Point};
use gtk::gdk;

/// The mockup's crop of the fixture desktop.
pub fn image() -> Option<gdk::Texture> {
    let frame = crate::overlay::fixture::frame()?;
    let pixels = crate::save::download(&frame).ok()?;
    let part = pixels.crop(PixelRect::new(520, 120, 720, 420))?;
    Some(super::render::texture_from(part))
}

const NONE: DragMods = DragMods {
    constrain: false,
    from_center: false,
};

fn drag(s: &mut Session, a: (f64, f64), b: (f64, f64), mods: DragMods) {
    s.press(Point::new(a.0, a.1), 3.0, 12.0);
    s.motion(Point::new((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0), mods);
    s.release(Point::new(b.0, b.1), mods);
}

/// Draws the mockup's marks; returns the rectangle.
pub fn marks(s: &mut Session) -> Option<ObjectId> {
    s.set_tool(Tool::Highlighter);
    let shift = DragMods {
        constrain: true,
        from_center: false,
    };
    drag(s, (74.0, 157.0), (404.0, 157.0), shift);
    s.set_tool(Tool::Redact);
    drag(s, (70.0, 262.0), (490.0, 308.0), NONE);
    s.set_tool(Tool::Rectangle);
    drag(s, (66.0, 48.0), (396.0, 92.0), NONE);
    let rect = s.selected();
    s.set_tool(Tool::Arrow);
    drag(s, (566.0, 196.0), (420.0, 96.0), NONE);
    s.set_tool(Tool::Text);
    s.press(Point::new(509.0, 219.0), 3.0, 12.0);
    s.release(Point::new(509.0, 219.0), NONE);
    s.text_insert("Rename this");
    s.finish_text();
    s.set_tool(Tool::Step);
    for y in [121.0, 194.0, 338.0] {
        s.press(Point::new(46.0, y), 3.0, 12.0);
        s.release(Point::new(46.0, y), NONE);
    }
    s.set_tool(Tool::Select);
    s.select(rect);
    rect
}
