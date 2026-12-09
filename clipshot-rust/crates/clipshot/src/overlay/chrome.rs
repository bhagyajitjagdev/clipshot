//! The overlay's widgets above the canvas: size pill and magnifier caption
//! (OV-09, OV-19). The toolbar, menu and hint bar join them in later tasks.

use clipshot_core::annotation::Rgba;
use clipshot_core::docking;
use clipshot_core::geometry::{Point, Rect, Size};
use clipshot_core::pixels::Image;
use clipshot_core::selection::State;
use gtk::prelude::*;

use super::ViewState;
use super::paint::{self, Scene};

/// The toolbar size used for placing the pill until the real toolbar is
/// measured (the mockup's fallback size).
const TOOLBAR_ESTIMATE: Size = Size::new(380.0, 56.0);

pub struct Chrome {
    pub layer: gtk::Fixed,
    pill: gtk::Label,
    caption: gtk::Label,
}

impl Chrome {
    pub fn new() -> Self {
        let layer = gtk::Fixed::new();
        let pill = osd_label();
        pill.add_css_class("clipshot-pill");
        let caption = osd_label();
        caption.add_css_class("clipshot-pill");
        layer.put(&pill, 0.0, 0.0);
        layer.put(&caption, 0.0, 0.0);
        Self {
            layer,
            pill,
            caption,
        }
    }

    /// Moves and fills the widgets for the current state.
    pub fn update(&self, scene: &Scene, state: &ViewState, pixels: Option<&Image>) {
        let bounds = Rect::new(0.0, 0.0, scene.monitor.logical.w, scene.monitor.logical.h);

        // Size pill: image pixels, with the origin while adjusting (OV-09).
        let selection = state
            .selection
            .rect()
            .filter(|_| state.selection.state() != State::Ready);
        match selection {
            Some(r) => {
                let global = r.translate(scene.monitor.logical.x, scene.monitor.logical.y);
                let text = match scene.map.crop(global) {
                    Some(c) if state.selection.state() == State::Adjusting => {
                        format!("{}\u{2009}×\u{2009}{}   at {}, {}", c.w, c.h, c.x, c.y)
                    }
                    Some(c) => format!("{}\u{2009}×\u{2009}{}", c.w, c.h),
                    None => String::new(),
                };
                self.pill.set_text(&text);
                let size = measure(&self.pill);
                let side = docking::place_toolbar(r, TOOLBAR_ESTIMATE, bounds).side;
                let at = docking::place_pill(r, size, Some(side), bounds);
                self.layer.move_(&self.pill, at.x, at.y);
                self.pill.set_visible(!text.is_empty());
            }
            None => self.pill.set_visible(false),
        }

        // Magnifier caption: pointer position in image pixels and colour.
        match state.pointer.filter(|_| state.loupe_visible()) {
            Some(p) => {
                let global = p.offset(scene.monitor.logical.x, scene.monitor.logical.y);
                let Some((ix, iy)) = scene.map.pixel_at(global) else {
                    self.caption.set_visible(false);
                    return;
                };
                let colour = pixels
                    .map(|img| colour_hex(img.pixel(ix, iy)))
                    .unwrap_or_default();
                let text = if colour.is_empty() {
                    format!("{ix}, {iy}")
                } else {
                    format!("{ix}, {iy}   {colour}")
                };
                self.caption.set_text(&text);
                let size = measure(&self.caption);
                let o = paint::loupe_origin(p, bounds);
                let x = o.x + (f64::from(paint::LOUPE_BOX) - size.w) / 2.0;
                let y = o.y + f64::from(paint::LOUPE_BOX) + 6.0;
                self.layer.move_(&self.caption, x, y);
                self.caption.set_visible(true);
            }
            None => self.caption.set_visible(false),
        }
    }

    /// True when `p` is over a widget of the chrome that takes input.
    pub fn contains(&self, root: &gtk::Overlay, p: Point) -> bool {
        match root.pick(p.x, p.y, gtk::PickFlags::DEFAULT) {
            Some(w) => w != self.layer && w.is_ancestor(&self.layer),
            None => false,
        }
    }
}

fn osd_label() -> gtk::Label {
    let label = gtk::Label::new(None);
    label.add_css_class("clipshot-osd");
    label.set_can_target(false);
    label.set_visible(false);
    label
}

fn measure(widget: &impl IsA<gtk::Widget>) -> Size {
    let (_, natural, _, _) = widget.measure(gtk::Orientation::Horizontal, -1);
    let (_, height, _, _) = widget.measure(gtk::Orientation::Vertical, natural);
    Size::new(f64::from(natural), f64::from(height))
}

fn colour_hex(c: Rgba) -> String {
    Rgba { a: 255, ..c }.to_hex()
}
