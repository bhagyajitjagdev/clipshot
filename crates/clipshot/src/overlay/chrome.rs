//! The overlay's widgets above the canvas: action toolbar, More menu, size
//! pill and magnifier caption (OV-09 to OV-12, OV-16, OV-19, PC-01).

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use clipshot_core::actions::{self, Scope};
use clipshot_core::annotation::Rgba;
use clipshot_core::docking::{self, Side, ToolbarPlacement};
use clipshot_core::geometry::{Point, Rect, Size};
use clipshot_core::pixels::Image;
use clipshot_core::selection::State;
use clipshot_core::settings::DefaultAction;

use super::ViewState;
use super::paint::{self, Scene};

/// What a click in the chrome asks for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChromeAction {
    Copy,
    Save,
    Annotate,
    Cancel,
    ToggleMenu,
    SaveAndCopy,
    SaveAndCopyPath,
    SaveAs,
    FullScreen,
    Preferences,
    /// A user's preset, by its place in the list (W-05).
    Preset(usize),
    /// Text recognition on the selection (W-09).
    CopyText,
}

/// Toolbar buttons in the order they always appear (rule 5); the bool says
/// whether the button has a label.
const TOOLBAR: [(&str, ChromeAction, bool); 5] = [
    ("copy", ChromeAction::Copy, true),
    ("save", ChromeAction::Save, true),
    ("annotate", ChromeAction::Annotate, true),
    ("more", ChromeAction::ToggleMenu, false),
    ("cancel", ChromeAction::Cancel, false),
];

/// More menu items; `None` is a separator. The user's presets go after
/// the first separator (W-05).
const MENU: [Option<(&str, ChromeAction)>; 7] = [
    Some(("save-and-copy", ChromeAction::SaveAndCopy)),
    Some(("save-and-copy-path", ChromeAction::SaveAndCopyPath)),
    Some(("save-as", ChromeAction::SaveAs)),
    Some(("copy-text", ChromeAction::CopyText)),
    None,
    Some(("full-screen", ChromeAction::FullScreen)),
    Some(("preferences", ChromeAction::Preferences)),
];

/// Where the toolbar, menu and hint bar ended up, for checks.
#[derive(Clone, Debug)]
pub struct Report {
    pub toolbar: Option<(Rect, Side)>,
    pub buttons: Vec<String>,
    pub menu: Option<Rect>,
    pub hint: Option<Rect>,
}

/// The cheat sheet: the overlay's whole key map (OV-21).
const SHEET: [(&str, &str); 21] = [
    ("Drag", "Draw a selection"),
    ("Drag inside, on a handle", "Move, resize"),
    ("Shift while drawing", "Square"),
    ("Ctrl while drawing", "From the centre"),
    ("Space while drawing", "Move the selection"),
    ("Alt on release", "Keep the toolbar (Capture on Release)"),
    ("Arrows, Shift+Arrows", "Nudge 1 px, 10 px"),
    ("Ctrl+Arrows", "Resize"),
    ("Enter", "Default action"),
    ("Ctrl+C", "Copy"),
    ("Ctrl+S", "Save"),
    ("E", "Annotate"),
    ("F, Ctrl+A", "Whole screen"),
    ("Delete", "Clear the selection"),
    ("Z", "Magnifier"),
    ("C, Shift+C", "Copy the colour under it"),
    ("G", "Guides"),
    ("Tab", "Toolbar buttons"),
    ("Right-click", "Clear, then cancel"),
    ("Esc", "Cancel"),
    ("?, F1", "This list"),
];

struct ToolButton {
    button: gtk::Button,
    content: Option<adw::ButtonContent>,
    label: &'static str,
}

pub struct Chrome {
    pub layer: gtk::Fixed,
    pill: gtk::Label,
    caption: gtk::Label,
    toolbar: gtk::Box,
    buttons: Vec<ToolButton>,
    menu: gtk::Box,
    placement: Cell<Option<(ToolbarPlacement, Size)>>,
    menu_at: Cell<Option<Rect>>,
    hint: gtk::Box,
    hint_ready: gtk::Box,
    hint_selected: gtk::Box,
    hint_at: Cell<Option<Rect>>,
    sheet: gtk::Box,
}

impl Chrome {
    /// `windows`: window outlines are available, so the hint mentions
    /// clicking a window.
    /// `presets`: names of the user's presets, listed in the More menu.
    pub fn new(
        default: DefaultAction,
        windows: bool,
        presets: &[String],
        on_action: Rc<dyn Fn(ChromeAction)>,
    ) -> Self {
        let layer = gtk::Fixed::new();
        let pill = osd_label();
        pill.add_css_class("clipshot-pill");
        let caption = osd_label();
        caption.add_css_class("clipshot-pill");

        let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        toolbar.add_css_class("clipshot-osd");
        toolbar.add_css_class("clipshot-toolbar");
        toolbar.set_cursor_from_name(Some("default"));
        toolbar.set_visible(false);
        let default_name = match default {
            DefaultAction::Copy => "copy",
            DefaultAction::Save | DefaultAction::SaveAndCopy => "save",
            DefaultAction::Edit => "annotate",
        };
        let mut buttons = Vec::new();
        for (name, action, labelled) in TOOLBAR {
            if name == "more" {
                toolbar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
            }
            let Some(spec) = actions::find(Scope::Overlay, name) else {
                continue;
            };
            let icon = spec.icon.unwrap_or_default();
            let (button, content) = if labelled {
                let content = adw::ButtonContent::builder()
                    .icon_name(icon)
                    .label(spec.label)
                    .build();
                (
                    gtk::Button::builder().child(&content).build(),
                    Some(content),
                )
            } else {
                let b = gtk::Button::from_icon_name(icon);
                b.add_css_class("image-button");
                (b, None)
            };
            // The default action is a filled chip and says so (PC-01).
            let tooltip = if name == default_name {
                button.add_css_class("default");
                format!("{}. Default action, runs on Enter", spec.tooltip)
            } else {
                spec.tooltip.to_owned()
            };
            button.set_tooltip_text(Some(&tooltip));
            button.update_property(&[gtk::accessible::Property::Label(spec.label)]);
            button.set_focus_on_click(false);
            let on_action = Rc::clone(&on_action);
            button.connect_clicked(move |_| on_action(action));
            toolbar.append(&button);
            buttons.push(ToolButton {
                button,
                content,
                label: spec.label,
            });
        }

        let menu = gtk::Box::new(gtk::Orientation::Vertical, 0);
        menu.add_css_class("clipshot-osd");
        menu.add_css_class("clipshot-menu");
        menu.set_cursor_from_name(Some("default"));
        menu.set_visible(false);
        let mut presets_added = false;
        for item in MENU {
            let Some((name, action)) = item else {
                menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                // The user's presets follow the built-in save actions (W-05).
                if !presets_added && !presets.is_empty() {
                    presets_added = true;
                    for (i, preset) in presets.iter().enumerate() {
                        let label = gtk::Label::new(Some(preset));
                        label.set_xalign(0.0);
                        let button = gtk::Button::builder().child(&label).build();
                        button.update_property(&[gtk::accessible::Property::Label(preset)]);
                        let on_action = Rc::clone(&on_action);
                        button.connect_clicked(move |_| on_action(ChromeAction::Preset(i)));
                        menu.append(&button);
                    }
                    menu.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                }
                continue;
            };
            let Some(spec) = actions::find(Scope::Overlay, name) else {
                continue;
            };
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 24);
            let label = gtk::Label::new(Some(spec.label));
            label.set_hexpand(true);
            label.set_xalign(0.0);
            row.append(&label);
            if let actions::Shortcut::Keys(keys) = spec.shortcut
                && let Some(text) = actions::key_label(keys[0])
            {
                let hint = gtk::Label::new(Some(&text));
                hint.add_css_class("clipshot-menu-hint");
                row.append(&hint);
            }
            // Text recognition says what it needs when it is missing (W-09).
            if action == ChromeAction::CopyText && !crate::platform::ocr::available() {
                let hint = gtk::Label::new(Some("Needs Tesseract"));
                hint.add_css_class("clipshot-menu-hint");
                row.append(&hint);
            }
            let button = gtk::Button::builder().child(&row).build();
            button.update_property(&[gtk::accessible::Property::Label(spec.label)]);
            let on_action = Rc::clone(&on_action);
            button.connect_clicked(move |_| on_action(action));
            menu.append(&button);
        }

        // Hint bar: one row of hints per phase (OV-20).
        let default_label = match default {
            DefaultAction::Copy => "Copy",
            DefaultAction::Save => "Save",
            DefaultAction::SaveAndCopy => "Save and Copy",
            DefaultAction::Edit => "Annotate",
        };
        let hint = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        hint.add_css_class("clipshot-osd");
        hint.add_css_class("clipshot-hint");
        hint.set_can_target(false);
        let hint_ready = if windows {
            hint_row(&[
                (&[], "Drag to select"),
                (&[], "Click a window to select it"),
                (&["F"], "Full screen"),
                (&["?"], "Shortcuts"),
                (&["Esc"], "Cancel"),
            ])
        } else {
            hint_row(&[
                (&[], "Drag to select"),
                (&["F"], "Full screen"),
                (&["?"], "Shortcuts"),
                (&["Esc"], "Cancel"),
            ])
        };
        let hint_selected = hint_row(&[
            (&["Enter"], default_label),
            (&["Ctrl", "S"], "Save"),
            (&["E"], "Annotate"),
            (&["←", "→"], "Nudge"),
            (&["Esc"], "Cancel"),
        ]);
        hint.append(&hint_ready);
        hint.append(&hint_selected);

        // Cheat sheet card, centred (OV-21).
        let sheet = gtk::Box::new(gtk::Orientation::Vertical, 12);
        sheet.add_css_class("clipshot-osd");
        sheet.add_css_class("clipshot-sheet");
        sheet.set_can_target(false);
        sheet.set_visible(false);
        let title = gtk::Label::new(Some("Keyboard Shortcuts"));
        title.add_css_class("heading");
        title.set_xalign(0.0);
        sheet.append(&title);
        let grid = gtk::Grid::builder()
            .row_spacing(6)
            .column_spacing(24)
            .build();
        for (row, (keys, text)) in SHEET.iter().enumerate() {
            let k = gtk::Label::new(Some(keys));
            k.add_css_class("clipshot-sheet-keys");
            k.set_xalign(0.0);
            let t = gtk::Label::new(Some(text));
            t.set_xalign(0.0);
            grid.attach(&k, 0, row as i32, 1, 1);
            grid.attach(&t, 1, row as i32, 1, 1);
        }
        sheet.append(&grid);
        sheet.update_property(&[gtk::accessible::Property::Label("Keyboard shortcuts")]);

        layer.put(&pill, 0.0, 0.0);
        layer.put(&caption, 0.0, 0.0);
        layer.put(&hint, 0.0, 0.0);
        layer.put(&toolbar, 0.0, 0.0);
        layer.put(&menu, 0.0, 0.0);
        layer.put(&sheet, 0.0, 0.0);
        Self {
            layer,
            pill,
            caption,
            toolbar,
            buttons,
            menu,
            placement: Cell::new(None),
            menu_at: Cell::new(None),
            hint,
            hint_ready,
            hint_selected,
            hint_at: Cell::new(None),
            sheet,
        }
    }

    /// The toolbar, for the reveal animation.
    pub fn toolbar(&self) -> &gtk::Box {
        &self.toolbar
    }

    /// The toolbar's and menu's current places, for checks.
    pub fn report(&self) -> Report {
        Report {
            toolbar: self
                .placement
                .get()
                .filter(|_| self.toolbar.is_visible())
                .map(|(p, size)| (Rect::new(p.origin.x, p.origin.y, size.w, size.h), p.side)),
            buttons: self.buttons.iter().map(|b| b.label.to_owned()).collect(),
            menu: self.menu_at.get().filter(|_| self.menu.is_visible()),
            hint: self.hint_at.get().filter(|_| self.hint.is_visible()),
        }
    }

    /// Moves and fills the widgets for the current state.
    pub fn update(&self, scene: &Scene, state: &ViewState, pixels: Option<&Image>) {
        let bounds = Rect::new(0.0, 0.0, scene.monitor.logical.w, scene.monitor.logical.h);
        let selection = state
            .selection
            .rect()
            .filter(|_| state.selection.state() != State::Ready);

        // Toolbar: shown only once a selection is made, never while drawing
        // or adjusting, so it does not chase the pointer (rule 6).
        let side = match selection.filter(|_| state.selection.state() == State::Selected) {
            Some(r) => {
                let (placement, size) = self.place_toolbar(r, bounds);
                self.toolbar.set_visible(true);
                if state.menu_open {
                    let menu_size = measure(&self.menu);
                    let at = docking::place_menu(placement, size, menu_size, bounds);
                    self.layer.move_(&self.menu, at.x, at.y);
                    self.menu_at
                        .set(Some(Rect::new(at.x, at.y, menu_size.w, menu_size.h)));
                    self.menu.set_visible(true);
                } else {
                    self.menu.set_visible(false);
                }
                Some(placement.side)
            }
            None => {
                self.toolbar.set_visible(false);
                self.menu.set_visible(false);
                None
            }
        };

        // Hint bar: bottom centre, at the top when the toolbar needs the
        // bottom, faded when the pointer or selection comes close (OV-20).
        let selected = state.selection.state() == State::Selected;
        self.hint_ready.set_visible(!selected);
        self.hint_selected.set_visible(selected);
        if state.hints && !state.sheet_open {
            let size = measure(&self.hint);
            let toolbar = self.placement.get().filter(|_| self.toolbar.is_visible());
            let edge = docking::hint_edge(toolbar, bounds);
            let r = docking::hint_rect(edge, size, bounds);
            self.layer.move_(&self.hint, r.x, r.y);
            self.hint_at.set(Some(r));
            let fade = docking::hint_should_fade(r, state.pointer, selection);
            if fade {
                self.hint.add_css_class("clipshot-faded");
            } else {
                self.hint.remove_css_class("clipshot-faded");
            }
            self.hint.set_visible(true);
        } else {
            self.hint.set_visible(false);
        }

        // Cheat sheet, centred.
        if state.sheet_open {
            let size = measure(&self.sheet);
            self.layer.move_(
                &self.sheet,
                ((bounds.w - size.w) / 2.0).max(0.0),
                ((bounds.h - size.h) / 2.0).max(0.0),
            );
            self.sheet.set_visible(true);
        } else {
            self.sheet.set_visible(false);
        }

        // Size pill: image pixels, with the origin while adjusting (OV-09).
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
                let at = docking::place_pill(r, size, side, bounds);
                self.layer.move_(&self.pill, at.x, at.y);
                self.pill.set_visible(!text.is_empty());
            }
            // A hovered window: its app and size in its top-left corner
            // (mockup "Window outline").
            None => match state.hovered() {
                Some((r, w)) => {
                    let global = r.translate(scene.monitor.logical.x, scene.monitor.logical.y);
                    let size = scene
                        .map
                        .crop(global)
                        .map(|c| format!("{}\u{2009}×\u{2009}{}", c.w, c.h))
                        .unwrap_or_default();
                    self.pill
                        .set_text(&format!("{}   {size}", state.window_name(w)));
                    let m = measure(&self.pill);
                    let x = (r.x + 8.0).min(bounds.right() - m.w - 8.0).max(bounds.x);
                    let y = (r.y + 8.0).min(bounds.bottom() - m.h - 8.0).max(bounds.y);
                    self.layer.move_(&self.pill, x, y);
                    self.pill.set_visible(true);
                }
                None => self.pill.set_visible(false),
            },
        }

        // Magnifier caption: pointer position in image pixels and colour.
        match state.pointer.filter(|_| state.loupe_visible()) {
            Some(p) => {
                let global = p.offset(scene.monitor.logical.x, scene.monitor.logical.y);
                let Some((ix, iy)) = scene.map.pixel_at(global) else {
                    self.caption.set_visible(false);
                    return;
                };
                let text = match (&state.copied_colour, pixels) {
                    (Some(c), _) => format!("Copied {c}"),
                    (None, Some(img)) => format!("{ix}, {iy}   {}", colour_hex(img.pixel(ix, iy))),
                    (None, None) => format!("{ix}, {iy}"),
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

    /// Places the toolbar for a selection and returns where it went.
    fn place_toolbar(&self, r: Rect, bounds: Rect) -> (ToolbarPlacement, Size) {
        // Measure with labels; drop them when the toolbar would not fit (rule 5).
        for b in &self.buttons {
            if let Some(c) = &b.content {
                c.set_label(b.label);
            }
        }
        let mut size = measure(&self.toolbar);
        let mut placement = docking::place_toolbar(r, size, bounds);
        if !placement.fits {
            for b in &self.buttons {
                if let Some(c) = &b.content {
                    c.set_label("");
                }
            }
            size = measure(&self.toolbar);
            placement = docking::place_toolbar(r, size, bounds);
        }
        self.layer
            .move_(&self.toolbar, placement.origin.x, placement.origin.y);
        self.placement.set(Some((placement, size)));
        (placement, size)
    }

    /// True when `p` is over a widget of the chrome that takes input.
    pub fn contains(&self, root: &gtk::Overlay, p: Point) -> bool {
        match root.pick(p.x, p.y, gtk::PickFlags::DEFAULT) {
            Some(w) => w != self.layer && w.is_ancestor(&self.layer),
            None => false,
        }
    }

    /// The first toolbar button, to focus with Tab.
    pub fn first_button(&self) -> Option<&gtk::Button> {
        self.buttons.first().map(|b| &b.button)
    }
}

/// One row of hints: key caps followed by what they do.
fn hint_row(items: &[(&[&str], &str)]) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 18);
    row.set_valign(gtk::Align::Center);
    for (keys, text) in items {
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        item.set_valign(gtk::Align::Center);
        for k in *keys {
            let cap = gtk::Label::new(Some(k));
            cap.add_css_class("clipshot-keycap");
            cap.set_valign(gtk::Align::Center);
            item.append(&cap);
        }
        item.append(&gtk::Label::new(Some(text)));
        row.append(&item);
    }
    row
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
