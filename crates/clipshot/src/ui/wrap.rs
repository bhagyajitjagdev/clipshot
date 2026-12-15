//! A container that lays its children out left to right and starts a new
//! row when the next one does not fit (the editor's property bar, ED-28).
//! GTK's FlowBox aligns children in columns, which spreads uneven groups
//! apart; this packs each row tightly. Optionally the last child sits at
//! the right end of its row (the zoom cluster).

use std::cell::Cell;

use gtk::glib;
use gtk::prelude::*;
use gtk::subclass::prelude::*;

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct WrapBox {
        pub column_spacing: Cell<i32>,
        pub row_spacing: Cell<i32>,
        pub last_at_end: Cell<bool>,
        /// Caps the natural width, so a popover holding it wraps.
        pub max_natural: Cell<i32>,
        /// A child that takes all the room the others leave in its row and
        /// wraps inside it, instead of pushing them onto new rows.
        pub flexible: glib::WeakRef<gtk::Widget>,
        /// Children sit at the top of their row instead of its middle, so
        /// short ones line up with the first line of a wrapped neighbour.
        pub align_top: Cell<bool>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for WrapBox {
        const NAME: &'static str = "ClipshotWrapBox";
        type Type = super::WrapBox;
        type ParentType = gtk::Widget;

        fn class_init(klass: &mut Self::Class) {
            klass.set_accessible_role(gtk::AccessibleRole::Group);
        }
    }

    impl ObjectImpl for WrapBox {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for WrapBox {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let children = self.children();
            if children.is_empty() {
                return (0, 0, -1, -1);
            }
            let gap = self.column_spacing.get();
            if orientation == gtk::Orientation::Horizontal {
                let min = children
                    .iter()
                    .map(|c| c.measure(orientation, -1).0)
                    .max()
                    .unwrap_or(0);
                let nat: i32 = children
                    .iter()
                    .map(|c| c.measure(orientation, -1).1)
                    .sum::<i32>()
                    + gap * (children.len() as i32 - 1);
                let cap = self.max_natural.get();
                let nat = if cap > 0 { nat.min(cap) } else { nat };
                return (min, nat.max(min), -1, -1);
            }
            let natural = self.measure(gtk::Orientation::Horizontal, -1).1;
            let width = if for_size < 0 { natural } else { for_size };
            let height = |rows: Vec<Row>| {
                rows.iter().map(|r| r.height).sum::<i32>()
                    + self.row_spacing.get() * (rows.len() as i32 - 1).max(0)
            };
            let h = height(self.rows(&children, width));
            // The minimum is one row: GTK measures a window's minimum
            // height at its minimum width, where everything would wrap.
            let one_row = height(self.rows(&children, natural.max(width)));
            (one_row.min(h), h, -1, -1)
        }

        fn size_allocate(&self, width: i32, _height: i32, _baseline: i32) {
            let children = self.children();
            let rows = self.rows(&children, width);
            let gap = self.column_spacing.get();
            let last = children.len().saturating_sub(1);
            let mut y = 0;
            for row in &rows {
                let mut x = 0;
                for &(i, w) in &row.items {
                    let child = &children[i];
                    let (_, nat_h, _, _) = child.measure(gtk::Orientation::Vertical, w);
                    let h = nat_h.min(row.height);
                    let cx = if self.last_at_end.get() && i == last && last > 0 {
                        width - w
                    } else {
                        x
                    };
                    let cy = if self.align_top.get() {
                        y
                    } else {
                        y + (row.height - h) / 2
                    };
                    child.size_allocate(&gtk::Allocation::new(cx, cy, w, h), -1);
                    x += w + gap;
                }
                y += row.height + self.row_spacing.get();
            }
        }
    }

    pub struct Row {
        pub items: Vec<(usize, i32)>,
        pub height: i32,
    }

    impl WrapBox {
        pub fn children(&self) -> Vec<gtk::Widget> {
            let mut out = Vec::new();
            let mut c = self.obj().first_child();
            while let Some(w) = c {
                c = w.next_sibling();
                if w.should_layout() {
                    out.push(w);
                }
            }
            out
        }

        pub fn rows(&self, children: &[gtk::Widget], width: i32) -> Vec<Row> {
            let gap = self.column_spacing.get();
            let flexible = self.flexible.upgrade();
            let sizes: Vec<(i32, i32)> = children
                .iter()
                .map(|c| {
                    let (min, nat, _, _) = c.measure(gtk::Orientation::Horizontal, -1);
                    (min, nat)
                })
                .collect();
            // Room for the flexible child when everything else shares its row.
            let others: i32 = children
                .iter()
                .zip(&sizes)
                .filter(|(c, _)| Some(*c) != flexible.as_ref())
                .map(|(_, (_, nat))| *nat)
                .sum::<i32>()
                + gap * (children.len() as i32 - 1).max(0);
            let mut rows: Vec<Row> = Vec::new();
            let mut x = 0;
            for (i, child) in children.iter().enumerate() {
                let (min_w, nat_w) = sizes[i];
                let room = width - others;
                let w = if Some(child) == flexible.as_ref() && room >= min_w {
                    room
                } else {
                    nat_w.min(width).max(min_w)
                };
                let start_row = match rows.last() {
                    None => true,
                    Some(r) => !r.items.is_empty() && x + gap + w > width,
                };
                if start_row {
                    rows.push(Row {
                        items: Vec::new(),
                        height: 0,
                    });
                    x = 0;
                } else {
                    x += gap;
                }
                let (_, nat_h, _, _) = child.measure(gtk::Orientation::Vertical, w);
                if let Some(row) = rows.last_mut() {
                    row.items.push((i, w));
                    row.height = row.height.max(nat_h);
                }
                x += w;
            }
            rows
        }
    }
}

glib::wrapper! {
    pub struct WrapBox(ObjectSubclass<imp::WrapBox>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl WrapBox {
    pub fn new(column_spacing: i32, row_spacing: i32) -> Self {
        let b: Self = glib::Object::new();
        b.imp().column_spacing.set(column_spacing);
        b.imp().row_spacing.set(row_spacing);
        b
    }

    /// Makes `child` take the room the other children leave in its row.
    pub fn set_flexible(&self, child: &impl IsA<gtk::Widget>) {
        self.imp().flexible.set(Some(child.upcast_ref()));
        self.queue_resize();
    }

    /// Puts children at the top of their row.
    pub fn set_align_top(&self, on: bool) {
        self.imp().align_top.set(on);
        self.queue_resize();
    }

    /// Caps the natural width (0 for none).
    pub fn set_max_natural_width(&self, width: i32) {
        self.imp().max_natural.set(width);
        self.queue_resize();
    }

    /// Keeps the last child at the right end of its row.
    pub fn set_last_at_end(&self, on: bool) {
        self.imp().last_at_end.set(on);
        self.queue_resize();
    }

    pub fn append(&self, child: &impl IsA<gtk::Widget>) {
        child.set_parent(self);
    }

    /// Puts `child` right after `sibling` (first when `None`).
    pub fn insert_after(
        &self,
        child: &impl IsA<gtk::Widget>,
        sibling: Option<&impl IsA<gtk::Widget>>,
    ) {
        child.insert_after(self, sibling);
    }

    pub fn remove(&self, child: &impl IsA<gtk::Widget>) {
        if child.parent().as_ref() == Some(self.upcast_ref()) {
            child.unparent();
        }
    }
}
