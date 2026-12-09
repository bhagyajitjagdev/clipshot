//! The bottom property bar: its controls change with the tool or the
//! selected object (ED-04 to ED-06, ED-19, ED-20, ED-23, ED-24, E-07,
//! E-12, E-16), and the zoom cluster at its end (ED-09).

use std::cell::Cell;
use std::rc::Rc;

use adw::prelude::*;
use clipshot_core::annotation::{
    Fill, PALETTE, RedactMode, Rgba, StepFormat, StrokeSize, Style, TextStyle, Tool,
};
use clipshot_core::editing::{TEXT_SIZE_RANGE, TextProps};
use gtk::{gio, glib, pango};

use crate::overlay::canvas::Canvas;
use crate::ui::wrap::WrapBox;

/// A change asked for through the bar.
#[derive(Clone, Debug)]
pub enum Cmd {
    Color(Rgba),
    /// The custom colour button: pick or reuse a colour.
    ChooseColor,
    Stroke(StrokeSize),
    Fill(Fill),
    Font(String),
    TextSize(f64),
    Bold(bool),
    TextStyle(TextStyle),
    RedactMode(RedactMode),
    NextStep(u32),
    StepFormat(StepFormat),
}

/// Everything the bar shows.
pub struct BarState {
    pub tool: Tool,
    /// The selected object's name, when something is selected.
    pub caption: Option<&'static str>,
    pub style: Style,
    pub stroke: StrokeSize,
    pub text: TextProps,
    pub redact_mode: RedactMode,
    pub next_step: u32,
    pub step_format: StepFormat,
    pub crop_aspect: &'static str,
    pub zoom_percent: u32,
    pub custom_color: Option<Rgba>,
}

const SIZES: [(StrokeSize, &str); 3] = [
    (StrokeSize::Small, "S"),
    (StrokeSize::Medium, "M"),
    (StrokeSize::Large, "L"),
];

struct ColorGroup {
    swatches: Vec<(gtk::ToggleButton, gtk::Image)>,
    custom: gtk::Button,
}

pub struct Bar {
    pub root: WrapBox,
    caption: gtk::Label,
    stack: gtk::Stack,
    pages: Vec<WrapBox>,
    order: gtk::Box,
    /// Below 480 px the controls move into this menu (ED-28).
    style_button: gtk::MenuButton,
    style_box: gtk::Box,
    collapsed: Cell<bool>,
    colors: Vec<ColorGroup>,
    redact_colors: gtk::Box,
    strokes: Vec<Vec<gtk::ToggleButton>>,
    fills: Vec<Vec<gtk::ToggleButton>>,
    font: gtk::FontDialogButton,
    size: gtk::SpinButton,
    bold: gtk::ToggleButton,
    text_styles: Vec<gtk::ToggleButton>,
    next: gtk::SpinButton,
    formats: Vec<gtk::ToggleButton>,
    modes: Vec<gtk::ToggleButton>,
    aspect: gtk::MenuButton,
    zoom: gtk::MenuButton,
    /// The custom colour shown on the custom buttons.
    custom_color: Rc<Cell<Option<Rgba>>>,
    /// Set while the bar is being filled in, so its handlers stay quiet.
    syncing: Rc<Cell<bool>>,
}

type Emit = Rc<dyn Fn(Cmd)>;

impl Bar {
    pub fn new(emit: Emit) -> Rc<Self> {
        let syncing = Rc::new(Cell::new(false));
        let custom_color = Rc::new(Cell::new(None));
        // Wraps onto a second row on narrower windows, the zoom cluster
        // staying at the right end (ED-28).
        let root = WrapBox::new(12, 6);
        root.set_last_at_end(true);
        // Caption, order buttons and zoom line up with the first line of
        // the options when they wrap.
        root.set_align_top(true);
        root.add_css_class("editor-bar");

        // Always shown and always as wide as the longest name, so the
        // options start at the same place for every tool (owner,
        // 2026-12-09): the tool's name while drawing, the selected
        // object's name while editing it.
        let caption = gtk::Label::builder()
            .width_chars(11)
            .xalign(0.0)
            .height_request(34)
            .build();
        root.append(&caption);

        // No stack transition: during one the stack keeps the old page's
        // size, squeezed to the new page's width, and the bar would jump.
        // The new page fades in instead (see `sync`).
        let stack = gtk::Stack::builder()
            .transition_type(gtk::StackTransitionType::None)
            // As wide and as tall as the busiest page, so switching tools
            // never changes the bar's layout or height (owner, 2026-12-09).
            .hhomogeneous(true)
            .vhomogeneous(true)
            .build();
        root.append(&stack);
        root.set_flexible(&stack);

        let quiet = |syncing: &Rc<Cell<bool>>, emit: &Emit| {
            let syncing = Rc::clone(syncing);
            let emit = Rc::clone(emit);
            move |cmd: Cmd| {
                if !syncing.get() {
                    emit(cmd);
                }
            }
        };
        let send = Rc::new(quiet(&syncing, &emit));

        let mut colors = Vec::new();
        let mut strokes = Vec::new();
        let mut fills = Vec::new();

        // Empty Select: a hint.
        let empty = page();
        let hint = gtk::Label::new(Some("Click a mark to change it"));
        hint.add_css_class("dim-label");
        empty.append(&hint);
        stack.add_named(&empty, Some("select"));
        let image = page();
        stack.add_named(&image, Some("image"));

        // Rectangle and ellipse.
        let shape = page();
        shape.append(&color_group(&send, &custom_color, &mut colors));
        shape.append(&size_group("Stroke", &send, &mut strokes));
        shape.append(&fill_group(&send, &mut fills));
        stack.add_named(&shape, Some("shape"));

        // Arrow, line, pen.
        let stroke = page();
        stroke.append(&color_group(&send, &custom_color, &mut colors));
        stroke.append(&size_group("Stroke", &send, &mut strokes));
        stack.add_named(&stroke, Some("stroke"));

        let marker = page();
        marker.append(&color_group(&send, &custom_color, &mut colors));
        marker.append(&size_group("Stroke", &send, &mut strokes));
        stack.add_named(&marker, Some("highlighter"));

        // Text.
        let text = page();
        text.append(&color_group(&send, &custom_color, &mut colors));
        let font_group = group(Some("Font"));
        let font = gtk::FontDialogButton::new(Some(gtk::FontDialog::builder().modal(true).build()));
        font.set_level(gtk::FontLevel::Family);
        font.set_use_font(true);
        font.set_focus_on_click(false);
        font.set_tooltip_text(Some("Font"));
        font.connect_font_desc_notify({
            let send = Rc::clone(&send);
            move |b| {
                if let Some(family) = b.font_desc().and_then(|d| d.family()) {
                    send(Cmd::Font(family.to_string()));
                }
            }
        });
        font_group.append(&font);
        let size = gtk::SpinButton::with_range(TEXT_SIZE_RANGE.0, TEXT_SIZE_RANGE.1, 1.0);
        size.set_tooltip_text(Some("Text Size"));
        size.set_width_chars(3);
        size.connect_value_changed({
            let send = Rc::clone(&send);
            move |s| send(Cmd::TextSize(s.value()))
        });
        font_group.append(&size);
        let bold = gtk::ToggleButton::builder()
            .label("B")
            .tooltip_text("Bold")
            .focus_on_click(false)
            .css_classes(["bold-toggle", "flat"])
            .build();
        bold.connect_toggled({
            let send = Rc::clone(&send);
            move |b| send(Cmd::Bold(b.is_active()))
        });
        font_group.append(&bold);
        text.append(&font_group);
        let (style_group, text_styles) = segment(
            "Style",
            &[
                ("Plain", TextStyle::Plain),
                ("Outline", TextStyle::Outline),
                ("Label", TextStyle::Label),
            ],
            &send,
            Cmd::TextStyle,
        );
        text.append(&style_group);
        stack.add_named(&text, Some("text"));

        // Step numbers.
        let step = page();
        step.append(&color_group(&send, &custom_color, &mut colors));
        step.append(&size_group("Size", &send, &mut strokes));
        let next_group = group(Some("Next"));
        let next = gtk::SpinButton::with_range(1.0, 9999.0, 1.0);
        next.set_tooltip_text(Some("Next Number"));
        next.set_width_chars(3);
        next.connect_value_changed({
            let send = Rc::clone(&send);
            move |s| send(Cmd::NextStep(s.value() as u32))
        });
        next_group.append(&next);
        step.append(&next_group);
        let (format_group, formats) = segment(
            "Format",
            &[
                ("1", StepFormat::Numbers),
                ("A", StepFormat::Letters),
                ("I", StepFormat::Roman),
            ],
            &send,
            Cmd::StepFormat,
        );
        step.append(&format_group);
        stack.add_named(&step, Some("step"));

        // Redact.
        let redact = page();
        let (mode_group, modes) = segment(
            "Mode",
            &[
                ("Blur", RedactMode::Blur),
                ("Pixelate", RedactMode::Pixelate),
                ("Solid", RedactMode::Solid),
            ],
            &send,
            Cmd::RedactMode,
        );
        redact.append(&mode_group);
        redact.append(&size_group("Strength", &send, &mut strokes));
        let redact_colors = color_group(&send, &custom_color, &mut colors);
        redact.append(&redact_colors);
        stack.add_named(&redact, Some("redact"));

        // Crop.
        let crop = page();
        let crop_group = group(Some("Aspect"));
        let aspects = gio::Menu::new();
        for (label, target) in [
            ("Free", "free"),
            ("Original", "original"),
            ("Square", "1:1"),
            ("4:3", "4:3"),
            ("3:2", "3:2"),
            ("16:9", "16:9"),
        ] {
            aspects.append(
                Some(label),
                Some(&gio::Action::print_detailed_name(
                    "editor.crop-aspect",
                    Some(&target.to_variant()),
                )),
            );
        }
        let aspect = gtk::MenuButton::builder()
            .label("Free")
            .menu_model(&aspects)
            .tooltip_text("Aspect Ratio")
            .focus_on_click(false)
            .build();
        crop_group.append(&aspect);
        let reset = gtk::Button::builder()
            .label("Reset")
            .action_name("editor.crop-reset")
            .css_classes(["flat"])
            .focus_on_click(false)
            .build();
        crop_group.append(&reset);
        let apply = gtk::Button::builder()
            .label("Apply")
            .action_name("editor.crop-apply")
            .css_classes(["suggested-action", "crop-apply"])
            .tooltip_text("Apply Crop (Enter)")
            .focus_on_click(false)
            .build();
        crop_group.append(&apply);
        crop.append(&crop_group);
        stack.add_named(&crop, Some("crop"));

        // Order and copies, for a selected object (ED-25, ED-26).
        let order = group(None);
        order.set_spacing(0);
        for name in ["bring-forward", "send-backward", "duplicate", "delete"] {
            order.append(&action_button(name));
        }
        // Always present, greyed out with nothing selected, so the layout
        // does not shift when something is selected.
        root.append(&order);

        let style_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
        style_box.set_margin_top(6);
        style_box.set_margin_bottom(6);
        style_box.set_margin_start(6);
        style_box.set_margin_end(6);
        let popover = gtk::Popover::builder().child(&style_box).build();
        let style_button = gtk::MenuButton::builder()
            .label("Style")
            .popover(&popover)
            .tooltip_text("Style")
            .focus_on_click(false)
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        root.append(&style_button);

        // Zoom cluster (ED-09).
        let zoom_group = group(None);
        zoom_group.set_spacing(0);
        zoom_group.add_css_class("editor-zoom");
        zoom_group.append(&action_button("zoom-out"));
        let menu = gio::Menu::new();
        menu.append(Some("Best Fit"), Some("editor.zoom-fit"));
        for (label, target) in [("50%", "0.5"), ("100%", "1"), ("200%", "2"), ("400%", "4")] {
            menu.append(
                Some(label),
                Some(&gio::Action::print_detailed_name(
                    "editor.zoom-to",
                    Some(&target.to_variant()),
                )),
            );
        }
        // A label child, so no dropdown arrow (mockup).
        let zoom_label = gtk::Label::new(Some("100%"));
        let zoom = gtk::MenuButton::builder()
            .child(&zoom_label)
            .menu_model(&menu)
            .tooltip_text("Zoom")
            .css_classes(["flat", "numeric"])
            .always_show_arrow(false)
            .focus_on_click(false)
            .build();
        zoom_group.append(&zoom);
        zoom_group.append(&action_button("zoom-in"));
        zoom_group.append(&action_button("zoom-fit"));
        root.append(&zoom_group);

        let pages = vec![
            empty, image, shape, stroke, marker, text, step, redact, crop,
        ];
        Rc::new(Self {
            root,
            caption,
            stack,
            pages,
            order,
            style_button,
            style_box,
            collapsed: Cell::new(false),
            colors,
            redact_colors,
            strokes,
            fills,
            font,
            size,
            bold,
            text_styles,
            next,
            formats,
            modes,
            aspect,
            zoom,
            custom_color,
            syncing,
        })
    }

    /// Shows `state`.
    pub fn sync(&self, state: &BarState) {
        self.syncing.set(true);
        let page = match state.tool {
            Tool::Select => {
                if state.caption.is_some() {
                    "image"
                } else {
                    "select"
                }
            }
            Tool::Rectangle | Tool::Ellipse => "shape",
            Tool::Arrow | Tool::Line | Tool::Pen => "stroke",
            Tool::Highlighter => "highlighter",
            Tool::Text => "text",
            Tool::Step => "step",
            Tool::Redact => "redact",
            Tool::Crop => "crop",
        };
        if self.stack.visible_child_name().as_deref() != Some(page) {
            self.stack.set_visible_child_name(page);
            if let Some(child) = self.stack.visible_child() {
                fade_in(&child);
            }
        }
        match state.caption {
            Some(name) => {
                self.caption.set_label(name);
                self.caption.remove_css_class("editor-tool-name");
                self.caption.add_css_class("editor-caption");
                self.root.add_css_class("selecting");
            }
            None => {
                self.caption.set_label(state.tool.label());
                self.caption.remove_css_class("editor-caption");
                self.caption.add_css_class("editor-tool-name");
                self.root.remove_css_class("selecting");
            }
        }
        self.custom_color.set(state.custom_color);
        let color = state.style.color;
        let custom = !PALETTE.contains(&color);
        for g in &self.colors {
            for ((button, check), c) in g.swatches.iter().zip(PALETTE) {
                let on = c == color;
                button.set_active(on);
                check.set_visible(on);
            }
            if custom {
                g.custom.add_css_class("checked");
            } else {
                g.custom.remove_css_class("checked");
            }
            if let Some(child) = g.custom.child() {
                child.queue_draw();
            }
        }
        for group in &self.strokes {
            for (b, (s, _)) in group.iter().zip(SIZES) {
                b.set_active(s == state.stroke);
            }
        }
        let fills = [Fill::None, Fill::Solid, Fill::Tint];
        for group in &self.fills {
            for (b, f) in group.iter().zip(fills) {
                b.set_active(f == state.style.fill);
            }
        }

        let current = self.font.font_desc().and_then(|d| d.family());
        if current.as_deref() != Some(state.text.font.as_str()) {
            let mut desc = pango::FontDescription::new();
            desc.set_family(&state.text.font);
            self.font.set_font_desc(&desc);
        }
        if (self.size.value() - state.text.size).abs() > 0.01 {
            self.size.set_value(state.text.size.round());
        }
        self.bold.set_active(state.text.bold);
        let styles = [TextStyle::Plain, TextStyle::Outline, TextStyle::Label];
        for (b, s) in self.text_styles.iter().zip(styles) {
            b.set_active(s == state.text.style);
        }
        if self.next.value() as u32 != state.next_step {
            self.next.set_value(f64::from(state.next_step));
        }
        let formats = [StepFormat::Numbers, StepFormat::Letters, StepFormat::Roman];
        for (b, f) in self.formats.iter().zip(formats) {
            b.set_active(f == state.step_format);
        }
        let modes = [RedactMode::Blur, RedactMode::Pixelate, RedactMode::Solid];
        for (b, m) in self.modes.iter().zip(modes) {
            b.set_active(m == state.redact_mode);
        }
        self.redact_colors
            .set_visible(state.redact_mode == RedactMode::Solid);
        self.aspect.set_label(state.crop_aspect);
        if let Some(label) = self.zoom.child().and_downcast::<gtk::Label>() {
            label.set_label(&format!("{}%", state.zoom_percent));
        }
        self.syncing.set(false);
    }

    /// The width the busiest tool needs to show all its options on one
    /// row, padding included; the window opens at least this wide.
    pub fn needed_width(&self) -> i32 {
        let nat = |w: &gtk::Widget| w.measure(gtk::Orientation::Horizontal, -1).1;
        let widest = self
            .pages
            .iter()
            .map(|p| nat(p.upcast_ref()))
            .max()
            .unwrap_or(0);
        let zoom = self.root.last_child().map(|w| nat(&w)).unwrap_or(0);
        nat(self.caption.upcast_ref()) + widest + nat(self.order.upcast_ref()) + zoom + 3 * 12 + 24
    }

    /// The page shown, for the dump checks.
    pub fn page(&self) -> Option<glib::GString> {
        self.stack.visible_child_name()
    }

    /// Moves the controls into the Style menu on a narrow window, one
    /// group per line, and back (ED-28).
    pub fn collapse(&self, on: bool) {
        if self.collapsed.replace(on) == on {
            return;
        }
        if on {
            self.root.remove(&self.stack);
            self.root.remove(&self.order);
            self.style_box.append(&self.stack);
            self.style_box.append(&self.order);
        } else {
            self.style_button.popdown();
            self.style_box.remove(&self.stack);
            self.style_box.remove(&self.order);
            self.root.insert_after(&self.stack, Some(&self.caption));
            self.root.insert_after(&self.order, Some(&self.stack));
        }
        for page in &self.pages {
            page.set_max_natural_width(if on { 320 } else { 0 });
        }
        self.style_button.set_visible(on);
    }
}

/// A page of groups that wraps onto more rows when the window is narrow
/// (ED-28).
/// Fades a newly shown page in over 150 ms (ED-04), or shows it at once
/// with animations off.
fn fade_in(page: &gtk::Widget) {
    let duration = crate::ui::motion::duration(page, 150, 0);
    if duration == 0 {
        page.set_opacity(1.0);
        return;
    }
    page.set_opacity(0.0);
    let weak = page.downgrade();
    let target = adw::CallbackAnimationTarget::new(move |v| {
        if let Some(p) = weak.upgrade() {
            p.set_opacity(v);
        }
    });
    let animation = adw::TimedAnimation::new(page, 0.0, 1.0, duration, target);
    animation.set_easing(adw::Easing::EaseOutCubic);
    animation.play();
}

fn page() -> WrapBox {
    WrapBox::new(14, 6)
}

/// A group of controls, with an optional caption before them.
fn group(caption: Option<&str>) -> gtk::Box {
    let g = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    g.set_valign(gtk::Align::Center);
    if let Some(text) = caption {
        let l = gtk::Label::new(Some(text));
        l.add_css_class("editor-cap");
        g.append(&l);
    }
    g
}

/// A flat icon button for an editor action from the action table.
pub fn action_button(name: &str) -> gtk::Button {
    let spec = clipshot_core::actions::find(clipshot_core::actions::Scope::Editor, name);
    let b = gtk::Button::builder()
        .action_name(format!("editor.{name}"))
        .css_classes(["flat"])
        .focus_on_click(false)
        .build();
    if let Some(spec) = spec {
        b.set_tooltip_text(Some(spec.tooltip));
        match spec.icon {
            Some(icon) => b.set_icon_name(icon),
            None => b.set_label(spec.label),
        }
        b.update_property(&[gtk::accessible::Property::Label(spec.label)]);
    }
    b
}

/// The eight swatches and the custom colour button (ED-05, E-07).
fn color_group(
    send: &Rc<impl Fn(Cmd) + 'static>,
    custom_color: &Rc<Cell<Option<Rgba>>>,
    out: &mut Vec<ColorGroup>,
) -> gtk::Box {
    let g = group(None);
    g.set_spacing(4);
    g.add_css_class("editor-swatches");
    let mut swatches = Vec::new();
    let mut first: Option<gtk::ToggleButton> = None;
    for (i, c) in PALETTE.into_iter().enumerate() {
        let check = gtk::Image::from_icon_name("clipshot-check-symbolic");
        check.set_visible(false);
        let b = gtk::ToggleButton::builder()
            .child(&check)
            .tooltip_text(format!("Colour {} ({})", i + 1, i + 1))
            .focus_on_click(false)
            .valign(gtk::Align::Center)
            .halign(gtk::Align::Center)
            .css_classes(["swatch", &format!("swatch-{}", i + 1)])
            .build();
        if super::text::contrast_on(c) == Rgba::rgb(0, 0, 0) {
            b.add_css_class("light");
        }
        b.update_property(&[gtk::accessible::Property::Label(&format!(
            "Colour {}",
            i + 1
        ))]);
        match &first {
            Some(f) => b.set_group(Some(f)),
            None => first = Some(b.clone()),
        }
        b.connect_toggled({
            let send = Rc::clone(send);
            move |b| {
                if b.is_active() {
                    send(Cmd::Color(c));
                }
            }
        });
        g.append(&b);
        swatches.push((b, check));
    }
    let painter = {
        let custom_color = Rc::clone(custom_color);
        Box::new(move |s: &gtk::Snapshot, w: f32, h: f32| {
            let r = gtk::graphene::Rect::new(0.0, 0.0, w, h);
            let rr = gtk::gsk::RoundedRect::from_rect(r, w.min(h) / 2.0);
            s.push_rounded_clip(&rr);
            match custom_color.get() {
                Some(c) => s.append_color(&super::render::rgba(c), &r),
                None => {
                    // No custom colour yet: a colour wheel.
                    let stops: Vec<gtk::gsk::ColorStop> = [
                        (0.0, (0.88, 0.11, 0.14)),
                        (0.17, (0.96, 0.83, 0.18)),
                        (0.33, (0.18, 0.76, 0.49)),
                        (0.5, (0.21, 0.52, 0.89)),
                        (0.67, (0.57, 0.25, 0.67)),
                        (1.0, (0.88, 0.11, 0.14)),
                    ]
                    .into_iter()
                    .map(|(o, (r, g, b))| {
                        gtk::gsk::ColorStop::new(o, gtk::gdk::RGBA::new(r, g, b, 1.0))
                    })
                    .collect();
                    s.append_conic_gradient(
                        &r,
                        &gtk::graphene::Point::new(w / 2.0, h / 2.0),
                        0.0,
                        &stops,
                    );
                }
            }
            s.pop();
        })
    };
    let wheel = Canvas::new(painter);
    wheel.set_hexpand(false);
    wheel.set_vexpand(false);
    wheel.set_size_request(18, 18);
    let custom = gtk::Button::builder()
        .child(&wheel)
        .tooltip_text("Custom Colour (0)")
        .focus_on_click(false)
        .valign(gtk::Align::Center)
        .halign(gtk::Align::Center)
        .css_classes(["swatch", "swatch-custom"])
        .build();
    custom.update_property(&[gtk::accessible::Property::Label("Custom Colour")]);
    custom.connect_clicked({
        let send = Rc::clone(send);
        move |_| send(Cmd::ChooseColor)
    });
    g.append(&custom);
    out.push(ColorGroup {
        swatches,
        custom: custom.clone(),
    });
    g
}

/// S, M, L (ED-06).
fn size_group(
    caption: &str,
    send: &Rc<impl Fn(Cmd) + 'static>,
    out: &mut Vec<Vec<gtk::ToggleButton>>,
) -> gtk::Box {
    let tips = match caption {
        "Strength" => ["Light", "Medium", "Strong"],
        "Size" => ["Small", "Medium", "Large"],
        _ => ["Thin (Small)", "Medium", "Thick (Large)"],
    };
    let items: Vec<(&str, StrokeSize)> = SIZES.iter().map(|(s, l)| (*l, *s)).collect();
    let (g, buttons) = segment(caption, &items, send, Cmd::Stroke);
    for (b, tip) in buttons.iter().zip(tips) {
        b.set_tooltip_text(Some(tip));
    }
    out.push(buttons);
    g
}

fn fill_group(
    send: &Rc<impl Fn(Cmd) + 'static>,
    out: &mut Vec<Vec<gtk::ToggleButton>>,
) -> gtk::Box {
    let (g, buttons) = segment(
        "Fill",
        &[
            ("None", Fill::None),
            ("Solid", Fill::Solid),
            ("Tint", Fill::Tint),
        ],
        send,
        Cmd::Fill,
    );
    out.push(buttons);
    g
}

/// A caption and linked toggle buttons, one of which is on.
fn segment<T: Copy + 'static>(
    caption: &str,
    items: &[(&str, T)],
    send: &Rc<impl Fn(Cmd) + 'static>,
    make: fn(T) -> Cmd,
) -> (gtk::Box, Vec<gtk::ToggleButton>) {
    let g = group(Some(caption));
    let linked = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    linked.add_css_class("linked");
    linked.add_css_class("editor-seg");
    let mut buttons = Vec::new();
    let mut first: Option<gtk::ToggleButton> = None;
    for (label, value) in items {
        let b = gtk::ToggleButton::builder()
            .label(*label)
            .focus_on_click(false)
            .build();
        b.update_property(&[gtk::accessible::Property::Label(&format!(
            "{caption} {label}"
        ))]);
        match &first {
            Some(f) => b.set_group(Some(f)),
            None => first = Some(b.clone()),
        }
        let value = *value;
        b.connect_toggled({
            let send = Rc::clone(send);
            move |b| {
                if b.is_active() {
                    send(make(value));
                }
            }
        });
        linked.append(&b);
        buttons.push(b);
    }
    g.append(&linked);
    (g, buttons)
}
