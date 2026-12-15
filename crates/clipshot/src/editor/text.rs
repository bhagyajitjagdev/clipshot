//! Text in the image: one Pango layout per text object, used for drawing,
//! measuring and placing the caret, so the selection box always matches
//! the drawn text (A3, A11, ED-12, E-05).
//!
//! Sizes are absolute image pixels, so the desktop's text scaling never
//! changes the text in a capture.

use std::cell::OnceCell;

use clipshot_core::annotation::{Rgba, Shape, TextStyle};
use clipshot_core::editing::TextMetrics;
use clipshot_core::geometry::{Point, Rect, Size};
use gtk::pango;
use gtk::prelude::*;

thread_local! {
    static LABEL: OnceCell<gtk::Label> = const { OnceCell::new() };
}

/// A fresh context from the current font settings. Sizes are absolute, so
/// its resolution (which follows text scaling) never matters.
fn context() -> pango::Context {
    LABEL.with(|cell| {
        let ctx = cell
            .get_or_init(|| gtk::Label::new(None))
            .create_pango_context();
        // Unrounded positions: the layout is the same at every zoom.
        ctx.set_round_glyph_positions(false);
        ctx
    })
}

/// The font for a family, absolute pixel size and weight, built field by
/// field so family names ending in a style word are read correctly (A11).
pub fn font(family: &str, size: f64, bold: bool) -> pango::FontDescription {
    let mut desc = pango::FontDescription::new();
    desc.set_family(family);
    desc.set_absolute_size((size.max(1.0) * f64::from(pango::SCALE)).round());
    desc.set_weight(if bold {
        pango::Weight::Bold
    } else {
        pango::Weight::Normal
    });
    desc
}

/// How a text object is laid out and where its letters sit in its box.
pub struct TextGeometry {
    pub layout: pango::Layout,
    /// From the object's origin to the layout's top-left.
    pub inset: Point,
    /// The whole box the object paints.
    pub extent: Size,
    /// Width of the outline drawn around the letters (Outline style).
    pub outline: f64,
    /// Corner radius of the box behind the letters (Label style).
    pub radius: f64,
}

pub fn geometry(shape: &Shape) -> Option<TextGeometry> {
    let Shape::Text {
        text,
        font: family,
        size,
        bold,
        style,
        ..
    } = shape
    else {
        return None;
    };
    let layout = pango::Layout::new(&context());
    layout.set_font_description(Some(&font(family, *size, *bold)));
    layout.set_text(text);
    let (_, logical) = layout.extents();
    let unit = f64::from(pango::SCALE);
    // An empty text still has room for the caret.
    let w = (f64::from(logical.width()) / unit).max(size * 0.3);
    let h = f64::from(logical.height()) / unit;
    let (inset, outline, radius) = match style {
        TextStyle::Plain => (Point::new(0.0, 0.0), 0.0, 0.0),
        TextStyle::Outline => {
            let o = outline_width(*size);
            (Point::new(o, o), o, 0.0)
        }
        TextStyle::Label => (Point::new(size * 0.35, size * 0.15), 0.0, size * 0.25),
    };
    Some(TextGeometry {
        layout,
        extent: Size::new(w + 2.0 * inset.x, h + 2.0 * inset.y),
        inset,
        outline,
        radius,
    })
}

/// The outline's full width: the mockup's 5 px at 24 px text.
fn outline_width(size: f64) -> f64 {
    (size * 0.2).max(2.0)
}

/// The step marker's number, centred on (0, 0).
pub fn step_layout(label: &str, radius: f64) -> (pango::Layout, Point) {
    let layout = pango::Layout::new(&context());
    let size = if label.chars().count() > 2 {
        radius * 0.8
    } else {
        radius * 1.05
    };
    layout.set_font_description(Some(&font("Adwaita Sans", size, true)));
    layout.set_text(label);
    let (ink, _) = layout.extents();
    let unit = f64::from(pango::SCALE);
    let x = -(f64::from(ink.x()) + f64::from(ink.width()) / 2.0) / unit;
    let y = -(f64::from(ink.y()) + f64::from(ink.height()) / 2.0) / unit;
    (layout, Point::new(x, y))
}

/// White on dark colours, black on light ones.
pub fn contrast_on(c: Rgba) -> Rgba {
    let lum = 0.2126 * f64::from(c.r) + 0.7152 * f64::from(c.g) + 0.0722 * f64::from(c.b);
    if lum > 186.0 {
        Rgba::rgb(0, 0, 0)
    } else {
        Rgba::rgb(255, 255, 255)
    }
}

/// The caret at byte `index`, relative to the object's origin.
pub fn caret(shape: &Shape, index: usize) -> Option<Rect> {
    let g = geometry(shape)?;
    let (strong, _) = g.layout.cursor_pos(index as i32);
    let unit = f64::from(pango::SCALE);
    Some(Rect::new(
        g.inset.x + f64::from(strong.x()) / unit,
        g.inset.y + f64::from(strong.y()) / unit,
        0.0,
        f64::from(strong.height()) / unit,
    ))
}

/// Boxes covering the bytes `from..to`, relative to the object's origin.
pub fn selection(shape: &Shape, from: usize, to: usize) -> Vec<Rect> {
    let Some(g) = geometry(shape) else {
        return Vec::new();
    };
    if from >= to {
        return Vec::new();
    }
    let unit = f64::from(pango::SCALE);
    let mut out = Vec::new();
    let mut iter = g.layout.iter();
    loop {
        if let Some(line) = iter.line_readonly() {
            let (y0, y1) = iter.line_yrange();
            let ranges = line.x_ranges(from as i32, to as i32);
            for pair in ranges.chunks(2) {
                if let [a, b] = pair {
                    out.push(Rect::new(
                        g.inset.x + f64::from(*a) / unit,
                        g.inset.y + f64::from(y0) / unit,
                        f64::from(b - a) / unit,
                        f64::from(y1 - y0) / unit,
                    ));
                }
            }
        }
        if !iter.next_line() {
            break;
        }
    }
    out
}

/// [`TextMetrics`] from the same layouts the canvas draws.
pub struct Metrics;

impl TextMetrics for Metrics {
    fn extent(&self, shape: &Shape) -> Size {
        geometry(shape).map(|g| g.extent).unwrap_or_default()
    }

    fn index_at(&self, shape: &Shape, p: Point) -> usize {
        let Some(g) = geometry(shape) else {
            return 0;
        };
        let unit = f64::from(pango::SCALE);
        let x = ((p.x - g.inset.x) * unit) as i32;
        let y = ((p.y - g.inset.y) * unit) as i32;
        let (_, index, trailing) = g.layout.xy_to_index(x, y);
        advance(&g.layout, index, trailing)
    }

    fn line_move(&self, shape: &Shape, index: usize, lines: i32) -> usize {
        let Some(g) = geometry(shape) else {
            return index;
        };
        let (line, x) = g.layout.index_to_line_x(index as i32, false);
        let target = line + lines;
        if target < 0 {
            return 0;
        }
        let Some(row) = g.layout.line_readonly(target) else {
            return g.layout.text().len();
        };
        let hit = row.x_to_index(x);
        advance(&g.layout, hit.index(), hit.trailing())
    }
}

/// Pango gives an index plus a count of characters past it.
fn advance(layout: &pango::Layout, index: i32, trailing: i32) -> usize {
    let text = layout.text();
    let mut i = (index.max(0) as usize).min(text.len());
    for _ in 0..trailing.max(0) {
        match text[i..].chars().next() {
            Some(c) => i += c.len_utf8(),
            None => break,
        }
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_family_ending_in_a_style_word_is_kept_whole() {
        // A11: the Python app parsed "family size" strings, so
        // "Noto Sans Display Light 24" lost "Light".
        let f = font("Noto Sans Display Light", 24.0, false);
        assert_eq!(f.family().as_deref(), Some("Noto Sans Display Light"));
        assert_eq!(f.size(), 24 * pango::SCALE);
        assert!(f.is_size_absolute());
        assert_eq!(
            font("Adwaita Sans", 10.0, true).weight(),
            pango::Weight::Bold
        );
    }
}
