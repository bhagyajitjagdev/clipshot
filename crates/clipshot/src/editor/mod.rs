//! The annotation editor (Phase 4): a header with undo, redo, Copy and
//! Save; a tool rail; the capture centred on a neutral well; and the
//! property bar (ED-01 to ED-04). What a click or key does lives in
//! `clipshot_core::editing`; this module turns events into those calls and
//! draws the result.

pub mod bar;
mod finish;
pub mod fixture;
pub mod render;
pub mod text;

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::{Rc, Weak};

use adw::prelude::*;
use clipshot_core::actions::{ACTIONS, Scope, Shortcut};
use clipshot_core::annotation::{
    Document, DragMods, Order, PALETTE, Rgba, Shape, SharedImage, Tool,
};
use clipshot_core::editing::{Caret, Escape, Pointer, Session, ToolStyles};
use clipshot_core::geometry::{Point, Rect, Size};
use clipshot_core::pixels::Image;
use clipshot_core::selection::{Corner, Edge};
use clipshot_core::viewport::{self, Viewport};
use gtk::{gdk, gio, glib, graphene, gsk};

use crate::overlay::canvas::Canvas;
use bar::{Bar, BarState, Cmd};

/// What the editor opens.
pub struct Input {
    pub texture: gdk::Texture,
    /// The pixels, when already downloaded.
    pub pixels: Option<Image>,
    /// The capture's device scale; default sizes grow with it (ED-30).
    pub scale: f64,
    /// Window title; "Annotate" for a capture.
    pub title: String,
}

/// How the editor behaves, from the settings.
#[derive(Clone)]
pub struct Options {
    pub tool: Tool,
    pub styles: ToolStyles,
    pub keep_tool: bool,
    pub close_after_finish: bool,
}

impl Options {
    pub fn from_settings(
        settings: &crate::settings::Settings,
        remembered: Option<ToolStyles>,
    ) -> Self {
        let styles = remembered
            .filter(|_| settings.editor_remember_style())
            .unwrap_or_else(|| {
                ToolStyles::new(
                    settings.editor_color(),
                    settings.editor_stroke(),
                    &settings.editor_font(),
                )
            });
        Self {
            tool: settings.editor_tool(),
            styles,
            keep_tool: settings.editor_keep_tool(),
            close_after_finish: settings.editor_close_after_finish(),
        }
    }
}

/// Handle sizes on screen, in logical pixels.
const HANDLE_RADIUS: f32 = 5.0;
const HANDLE_TARGET: f64 = 16.0;
const HIT_SLACK: f64 = 4.0;

/// An open editor window.
#[derive(Clone)]
pub struct Editor(Rc<Inner>);

pub(crate) struct Inner {
    window: adw::ApplicationWindow,
    shared: Option<Weak<crate::app::Shared>>,
    session: RefCell<Session>,
    base: gdk::Texture,
    pixels: Image,
    cache: RefCell<render::Cache>,
    view: Cell<Option<Viewport>>,
    shown_area: Cell<Rect>,
    canvas_size: Cell<Size>,
    canvas: Canvas,
    bar: Rc<Bar>,
    title: adw::WindowTitle,
    toasts: adw::ToastOverlay,
    menu: gtk::MenuButton,
    actions: gio::SimpleActionGroup,
    rail: Vec<(Tool, gtk::ToggleButton)>,
    im: gtk::IMMulticontext,
    keys: gtk::EventControllerKey,
    im_on: Cell<bool>,
    preedit: RefCell<String>,
    syncing: Cell<bool>,
    options: Options,
    crop_aspect: Cell<&'static str>,
    recent: RefCell<Vec<Rgba>>,
    last_saved: RefCell<Option<PathBuf>>,
    pan_last: Cell<Option<(f64, f64)>>,
    pointer: Cell<Option<Point>>,
    space: Cell<bool>,
    closing: Cell<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        log::debug!("editor freed");
    }
}

impl Editor {
    /// Opens an editor for `input` in the running application.
    pub fn open(shared: &Rc<crate::app::Shared>, input: Input) -> Option<Editor> {
        let app = shared.app()?;
        let options = Options::from_settings(shared.settings(), shared.editor_styles());
        let recent = shared.settings().recent_colors();
        let editor = Self::build(
            input,
            options,
            Some(&app),
            Some(Rc::downgrade(shared)),
            recent,
        );
        editor.0.window.present();
        Some(editor)
    }

    /// Builds an editor window without showing it.
    pub fn build(
        input: Input,
        options: Options,
        app: Option<&adw::Application>,
        shared: Option<Weak<crate::app::Shared>>,
        recent: Vec<Rgba>,
    ) -> Editor {
        let inner = build(input, options, app, shared, recent);
        install_actions(&inner);
        install_input(&inner);
        inner.refresh();
        schedule_script(&inner);
        Editor(inner)
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.0.window
    }

    /// Changes the session and refreshes the window (dumps and tests).
    pub fn with_session<R>(&self, f: impl FnOnce(&mut Session) -> R) -> R {
        let r = f(&mut self.0.session.borrow_mut());
        self.0.refresh();
        r
    }

    /// The property bar's page, for the dump checks.
    pub fn bar_page(&self) -> Option<String> {
        self.0.bar.page().map(|p| p.to_string())
    }

    /// The exported image (copy and save use the same).
    pub fn export(&self) -> Option<gdk::Texture> {
        self.0.export()
    }

    /// Whether this is the editor at `inner`.
    pub fn is(&self, inner: *const Inner) -> bool {
        std::ptr::eq(Rc::as_ptr(&self.0), inner)
    }
}

fn build(
    input: Input,
    options: Options,
    app: Option<&adw::Application>,
    shared: Option<Weak<crate::app::Shared>>,
    recent: Vec<Rgba>,
) -> Rc<Inner> {
    let pixels = input
        .pixels
        .or_else(|| crate::save::download(&input.texture).ok())
        .unwrap_or_else(|| Image::new(1, 1));
    let doc = Document::new(
        input.texture.width() as u32,
        input.texture.height() as u32,
        input.scale,
    );
    let mut session = Session::new(
        doc,
        options.styles.clone(),
        options.tool,
        Box::new(text::Metrics),
    );
    session.keep_tool = options.keep_tool;

    let window = adw::ApplicationWindow::builder()
        .title(&input.title)
        .build();
    if let Some(app) = app {
        window.set_application(Some(app));
    }
    window.add_css_class("editor");
    window.set_size_request(360, 360);

    Rc::new_cyclic(|weak: &Weak<Inner>| {
        let painter = {
            let weak = weak.clone();
            Box::new(move |s: &gtk::Snapshot, w: f32, h: f32| {
                if let Some(inner) = weak.upgrade() {
                    inner.paint(s, w, h);
                }
            })
        };
        let canvas = Canvas::new(painter);
        canvas.set_focusable(true);
        canvas.set_can_focus(true);
        canvas.add_css_class("editor-canvas");
        canvas.update_property(&[gtk::accessible::Property::Label("Capture")]);

        let emit = {
            let weak = weak.clone();
            Rc::new(move |cmd: Cmd| {
                if let Some(inner) = weak.upgrade() {
                    inner.command(cmd);
                }
            })
        };
        let bar = Bar::new(emit);
        let (w, h) = default_size(&input.texture, input.scale, bar.needed_width() + 48);
        window.set_default_size(w, h);

        // Header (ED-02).
        let header = adw::HeaderBar::new();
        header.pack_start(&bar::action_button("undo"));
        header.pack_start(&bar::action_button("redo"));
        let title = adw::WindowTitle::new(&input.title, "");
        header.set_title_widget(Some(&title));
        let main_menu = gio::Menu::new();
        let first = gio::Menu::new();
        first.append(Some("Delete All Annotations"), Some("editor.delete-all"));
        main_menu.append_section(None, &first);
        let second = gio::Menu::new();
        second.append(Some("Preferences"), Some("app.preferences"));
        second.append(Some("Keyboard Shortcuts"), Some("editor.shortcuts"));
        second.append(Some("Close"), Some("editor.close"));
        main_menu.append_section(None, &second);
        let menu = gtk::MenuButton::builder()
            .icon_name("clipshot-menu-symbolic")
            .menu_model(&main_menu)
            .tooltip_text("Main Menu (F10)")
            .build();
        menu.update_property(&[gtk::accessible::Property::Label("Main Menu")]);
        header.pack_end(&menu);
        header.pack_end(&bar::action_button("save"));
        let copy_menu = gio::Menu::new();
        copy_menu.append(Some("Save"), Some("editor.save"));
        copy_menu.append(Some("Save As…"), Some("editor.save-as"));
        copy_menu.append(Some("Save and Copy"), Some("editor.save-and-copy"));
        copy_menu.append(Some("Copy File Path"), Some("editor.copy-path"));
        let copy = adw::SplitButton::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name("clipshot-copy-symbolic")
                    .label("Copy")
                    .build(),
            )
            .action_name("editor.copy")
            .menu_model(&copy_menu)
            .tooltip_text("Copy (Ctrl+C)")
            .dropdown_tooltip("Save, Save As…, Save and Copy, Copy File Path")
            .build();
        header.pack_end(&copy);

        // Tool rail (ED-03), grouped as in the mockup.
        let rail_box = gtk::Box::new(gtk::Orientation::Vertical, 4);
        rail_box.add_css_class("editor-rail");
        let groups: [&[Tool]; 4] = [
            &[Tool::Select],
            &[
                Tool::Rectangle,
                Tool::Ellipse,
                Tool::Arrow,
                Tool::Line,
                Tool::Pen,
                Tool::Highlighter,
            ],
            &[Tool::Text, Tool::Step],
            &[Tool::Redact, Tool::Crop],
        ];
        let mut rail = Vec::new();
        let mut first_button: Option<gtk::ToggleButton> = None;
        for (gi, group) in groups.iter().enumerate() {
            if gi > 0 {
                let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
                sep.add_css_class("editor-rail-sep");
                rail_box.append(&sep);
            }
            for tool in group.iter().copied() {
                let b = tool_button(tool);
                match &first_button {
                    Some(f) => b.set_group(Some(f)),
                    None => first_button = Some(b.clone()),
                }
                let weak = weak.clone();
                b.connect_toggled(move |b| {
                    if let Some(inner) = weak.upgrade()
                        && b.is_active()
                        && !inner.syncing.get()
                    {
                        inner.set_tool(tool);
                    }
                });
                rail_box.append(&b);
                rail.push((tool, b));
            }
        }

        let body = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        body.append(&rail_box);
        let well = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        well.add_css_class("editor-well");
        well.set_hexpand(true);
        well.set_vexpand(true);
        well.append(&canvas);
        body.append(&well);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.set_content(Some(&body));
        view.add_bottom_bar(&bar.root);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&view));
        window.set_content(Some(&toasts));
        // Narrow windows: the bar's controls go into a Style menu (ED-28).
        if let Ok(condition) = adw::BreakpointCondition::parse("max-width: 480sp") {
            let breakpoint = adw::Breakpoint::new(condition);
            let collapse = Rc::clone(&bar);
            breakpoint.connect_apply(move |_| collapse.collapse(true));
            let expand = Rc::clone(&bar);
            breakpoint.connect_unapply(move |_| expand.collapse(false));
            window.add_breakpoint(breakpoint);
        }

        let actions = gio::SimpleActionGroup::new();
        window.insert_action_group("editor", Some(&actions));

        let im = gtk::IMMulticontext::new();
        let keys = gtk::EventControllerKey::new();

        Inner {
            window,
            shared,
            session: RefCell::new(session),
            base: input.texture,
            pixels,
            cache: RefCell::default(),
            view: Cell::new(None),
            shown_area: Cell::new(Rect::default()),
            canvas_size: Cell::new(Size::default()),
            canvas,
            bar,
            title,
            toasts,
            menu,
            actions,
            rail,
            im,
            keys,
            im_on: Cell::new(false),
            preedit: RefCell::default(),
            syncing: Cell::new(false),
            options,
            crop_aspect: Cell::new("Free"),
            recent: RefCell::new(recent),
            last_saved: RefCell::new(None),
            pan_last: Cell::new(None),
            pointer: Cell::new(None),
            space: Cell::new(false),
            closing: Cell::new(false),
        }
    })
}

/// The window's first size: the capture at 100% plus the chrome, at least
/// `min_width` (room for every tool's options on one row), within most of
/// the monitor.
fn default_size(texture: &gdk::Texture, scale: f64, min_width: i32) -> (i32, i32) {
    let monitor = gdk::Display::default()
        .and_then(|d| d.monitors().item(0))
        .and_then(|m| m.downcast::<gdk::Monitor>().ok());
    let (max_w, max_h, ds) = match &monitor {
        Some(m) => {
            let g = m.geometry();
            (
                f64::from(g.width()) * 0.85,
                f64::from(g.height()) * 0.85,
                m.scale(),
            )
        }
        None => (1200.0, 800.0, scale.max(1.0)),
    };
    let chrome_w = 56.0 + 2.0 * viewport::FIT_MARGIN;
    let chrome_h = 47.0 + 56.0 + 2.0 * viewport::FIT_MARGIN;
    let w = (f64::from(texture.width()) / ds + chrome_w)
        .max(f64::from(min_width))
        .clamp(760.0, max_w.max(760.0));
    // The tool rail with the header and a two-row bar needs about 640 px.
    let h = (f64::from(texture.height()) / ds + chrome_h).clamp(660.0, max_h.max(660.0));
    (w.round() as i32, h.round() as i32)
}

fn tool_button(tool: Tool) -> gtk::ToggleButton {
    let name = format!("tool-{}", tool_name(tool));
    let spec = clipshot_core::actions::find(Scope::Editor, &name);
    let b = gtk::ToggleButton::builder()
        .focus_on_click(false)
        .css_classes(["flat", "editor-tool"])
        .build();
    if let Some(spec) = spec {
        if let Some(icon) = spec.icon {
            b.set_icon_name(icon);
        }
        b.set_tooltip_text(Some(spec.tooltip));
        b.update_property(&[gtk::accessible::Property::Label(spec.label)]);
    }
    b
}

fn tool_name(tool: Tool) -> &'static str {
    match tool {
        Tool::Select => "select",
        Tool::Rectangle => "rectangle",
        Tool::Ellipse => "ellipse",
        Tool::Arrow => "arrow",
        Tool::Line => "line",
        Tool::Pen => "pen",
        Tool::Highlighter => "highlighter",
        Tool::Text => "text",
        Tool::Step => "step",
        Tool::Redact => "redact",
        Tool::Crop => "crop",
    }
}

fn accent() -> gdk::RGBA {
    adw::StyleManager::default().accent_color_rgba()
}

fn mods(state: gdk::ModifierType) -> DragMods {
    DragMods {
        constrain: state.contains(gdk::ModifierType::SHIFT_MASK),
        from_center: state.contains(gdk::ModifierType::CONTROL_MASK),
    }
}

impl Inner {
    fn device_scale(&self) -> f64 {
        self.canvas
            .native()
            .and_then(|n| n.surface())
            .map(|s| s.scale())
            .unwrap_or_else(|| f64::from(self.canvas.scale_factor()))
    }

    /// The viewport for the canvas at `size`, fitted again while it is
    /// still fitted and the size or the shown area changed (ED-08).
    fn view_for(&self, size: Size) -> Viewport {
        let area = self.session.borrow().visible_area();
        let last_size = self.canvas_size.replace(size);
        let last_area = self.shown_area.replace(area);
        let ds = self.device_scale();
        let v = match self.view.get() {
            Some(mut v) if !(v.is_fitted() && last_size != size) && last_area == area => {
                v.clamp(area, size);
                v
            }
            _ => Viewport::fit(area, size, ds),
        };
        self.view.set(Some(v));
        v
    }

    fn view(&self) -> Viewport {
        let size = Size::new(
            f64::from(self.canvas.width()),
            f64::from(self.canvas.height()),
        );
        self.view_for(size)
    }

    /// Image position, hit slack and handle size for a canvas position.
    fn to_image(&self, x: f64, y: f64) -> (Point, f64, f64) {
        let v = self.view();
        (
            v.to_image(Point::new(x, y)),
            HIT_SLACK / v.scale(),
            HANDLE_TARGET / v.scale(),
        )
    }

    fn set_tool(&self, tool: Tool) {
        self.session.borrow_mut().set_tool(tool);
        self.refresh();
    }

    /// Brings the rail, bar, header and actions in line with the session
    /// and redraws.
    fn refresh(&self) {
        {
            let s = self.session.borrow();
            self.syncing.set(true);
            for (tool, b) in &self.rail {
                b.set_active(*tool == s.tool());
            }
            self.syncing.set(false);
            let ds = self.device_scale();
            let zoom = self.view.get().map_or(100, |v| v.percent(ds));
            let doc = s.doc();
            let state = BarState {
                tool: s.bar_tool(),
                caption: s.selected_object().map(|o| o.shape.label()),
                style: s.bar_style(),
                stroke: s.bar_stroke(),
                text: s.bar_text(),
                redact_mode: s.bar_redact_mode(),
                next_step: doc.next_step_number(),
                step_format: doc.state().step_format,
                crop_aspect: self.crop_aspect.get(),
                zoom_percent: zoom,
                custom_color: self.recent.borrow().first().copied(),
            };
            self.bar.sync(&state);
            let area = doc.export_area();
            self.title.set_subtitle(&format!("{} × {}", area.w, area.h));
            let selected = s.selected().is_some() && s.text_edit().is_none();
            let enable = |name: &str, on: bool| {
                if let Some(a) = self
                    .actions
                    .lookup_action(name)
                    .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
                {
                    a.set_enabled(on);
                }
            };
            enable("undo", doc.can_undo());
            enable("redo", doc.can_redo());
            for name in [
                "bring-forward",
                "send-backward",
                "bring-to-front",
                "send-to-back",
                "duplicate",
                "delete",
                "nudge-left",
                "nudge-right",
                "nudge-up",
                "nudge-down",
                "nudge-left-far",
                "nudge-right-far",
                "nudge-up-far",
                "nudge-down-far",
            ] {
                enable(name, selected);
            }
            enable("delete-all", !doc.objects().is_empty());
            if let Some(a) = self
                .actions
                .lookup_action("shadow")
                .and_then(|a| a.downcast::<gio::SimpleAction>().ok())
            {
                let obj = s.selected_object();
                let can = obj.is_some_and(|o| {
                    !matches!(o.shape, Shape::Highlighter { .. } | Shape::Redact { .. })
                });
                a.set_enabled(can);
                a.set_state(&obj.is_some_and(|o| o.style.shadow).to_variant());
            }
            let cropping = s.crop_draft().is_some();
            enable("crop-apply", cropping);
            enable("crop-reset", cropping);
            enable("crop-aspect", cropping);
        }
        self.update_im();
        self.canvas.queue_draw();
    }

    /// Typing goes through the input method only while a text is edited,
    /// so single-letter tool keys work otherwise (ED-17).
    fn update_im(&self) {
        let editing = self.session.borrow().text_edit().is_some();
        if editing && !self.im_on.get() {
            self.keys.set_im_context(Some(&self.im));
            self.im.set_client_widget(Some(&self.canvas));
            self.im.focus_in();
            self.im_on.set(true);
            self.canvas.grab_focus();
        } else if !editing && self.im_on.get() {
            self.im.focus_out();
            self.im.reset();
            self.im.set_client_widget(None::<&gtk::Widget>);
            self.keys.set_im_context(None::<&gtk::IMContext>);
            self.im_on.set(false);
            self.preedit.borrow_mut().clear();
        }
        if editing {
            self.place_im_cursor();
        }
    }

    fn place_im_cursor(&self) {
        let s = self.session.borrow();
        let Some(edit) = s.text_edit() else {
            return;
        };
        let Some(obj) = s.doc().object(edit.id) else {
            return;
        };
        let Shape::Text { origin, .. } = &obj.shape else {
            return;
        };
        if let Some(c) = text::caret(&obj.shape, edit.cursor) {
            let v = self.view.get().unwrap_or_else(|| self.view());
            let top = v.to_screen(Point::new(origin.x + c.x, origin.y + c.y));
            let h = (c.h * v.scale()).max(1.0);
            self.im.set_cursor_location(&gdk::Rectangle::new(
                top.x as i32,
                top.y as i32,
                1,
                h as i32,
            ));
        }
    }

    fn command(self: &Rc<Self>, cmd: Cmd) {
        {
            let mut s = self.session.borrow_mut();
            match cmd {
                Cmd::Color(c) => {
                    s.set_color(c);
                }
                Cmd::ChooseColor => {
                    drop(s);
                    self.choose_color();
                    return;
                }
                Cmd::Stroke(size) => {
                    s.set_stroke(size);
                }
                Cmd::Fill(f) => {
                    s.set_fill(f);
                }

                Cmd::Font(family) => {
                    s.set_font(&family);
                }
                Cmd::TextSize(size) => {
                    s.set_text_size(size);
                }
                Cmd::Bold(b) => {
                    s.set_bold(b);
                }
                Cmd::TextStyle(style) => {
                    s.set_text_style(style);
                }
                Cmd::RedactMode(m) => {
                    s.set_redact_mode(m);
                }
                Cmd::NextStep(n) => {
                    s.set_next_step(n);
                }
                Cmd::StepFormat(f) => {
                    s.set_step_format(f);
                }
            }
        }
        self.refresh();
        // Keep typing in a text being restyled.
        if self.session.borrow().text_edit().is_some() {
            self.canvas.grab_focus();
        }
    }

    /// The custom colour: a dialog with alpha, remembered as recent (E-07).
    fn choose_color(self: &Rc<Self>) {
        let initial = self.session.borrow().bar_style().color;
        let dialog = gtk::ColorDialog::builder()
            .title("Custom Colour")
            .with_alpha(true)
            .modal(true)
            .build();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            let window = inner.window.clone();
            drop(inner);
            let chosen = dialog
                .choose_rgba_future(Some(&window), Some(&render::rgba(initial)))
                .await;
            let (Ok(c), Some(inner)) = (chosen, weak.upgrade()) else {
                return;
            };
            let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let color = Rgba {
                r: to8(c.red()),
                g: to8(c.green()),
                b: to8(c.blue()),
                a: to8(c.alpha()),
            };
            inner.use_custom_color(color);
        });
    }

    fn use_custom_color(&self, color: Rgba) {
        {
            let mut recent = self.recent.borrow_mut();
            recent.retain(|c| *c != color);
            recent.insert(0, color);
            recent.truncate(6);
        }
        if let Some(shared) = self.shared.as_ref().and_then(Weak::upgrade) {
            shared.settings().add_recent_color(color);
        }
        self.session.borrow_mut().set_color(color);
        self.refresh();
    }

    fn export(&self) -> Option<gdk::Texture> {
        self.session.borrow_mut().finish_text();
        let renderer = self.window.renderer()?;
        let s = self.session.borrow();
        let src = render::Sources {
            doc: s.doc(),
            base: &self.base,
            pixels: &self.pixels,
        };
        render::export(&src, &mut self.cache.borrow_mut(), &renderer)
    }

    fn toast(&self, title: &str) {
        self.toasts.add_toast(adw::Toast::new(title));
    }

    fn close_now(&self) {
        self.closing.set(true);
        self.window.close();
    }

    // ----- view -----

    fn zoom_to(&self, zoom: f64, anchor: Option<Point>) {
        let mut v = self.view();
        let size = self.canvas_size.get();
        let anchor = anchor
            .or(self.pointer.get())
            .unwrap_or(Point::new(size.w / 2.0, size.h / 2.0));
        v.zoom_at(zoom, anchor, self.device_scale());
        v.clamp(self.session.borrow().visible_area(), size);
        self.view.set(Some(v));
        self.refresh();
    }

    fn zoom_fit(&self) {
        self.view.set(None);
        self.view();
        self.refresh();
    }

    fn pan_by(&self, dx: f64, dy: f64) {
        let mut v = self.view();
        v.pan(dx, dy);
        v.clamp(self.session.borrow().visible_area(), self.canvas_size.get());
        self.view.set(Some(v));
        self.canvas.queue_draw();
    }

    // ----- drawing -----

    fn paint(&self, s: &gtk::Snapshot, w: f32, h: f32) {
        let size = Size::new(f64::from(w), f64::from(h));
        let view = self.view_for(size);
        let session = self.session.borrow();
        let area = session.visible_area();
        let shown = render::grect(view.rect_to_screen(area));
        let frame = gsk::RoundedRect::from_rect(shown, 0.0);
        s.append_outset_shadow(
            &frame,
            &gdk::RGBA::new(0.0, 0.0, 0.0, 0.3),
            0.0,
            1.0,
            0.0,
            12.0,
        );
        s.push_clip(&shown);
        s.save();
        let o = view.origin();
        s.translate(&graphene::Point::new(o.x as f32, o.y as f32));
        s.scale(view.scale() as f32, view.scale() as f32);
        let filter = if view.zoom(self.device_scale()) >= 0.999 {
            gsk::ScalingFilter::Nearest
        } else {
            gsk::ScalingFilter::Trilinear
        };
        let src = render::Sources {
            doc: session.doc(),
            base: &self.base,
            pixels: &self.pixels,
        };
        if let Some(node) = render::scene(&src, &mut self.cache.borrow_mut(), filter) {
            s.append_node(&node);
        }
        s.restore();
        s.pop();
        let line = gdk::RGBA::new(0.0, 0.0, 0.0, 0.15);
        s.append_border(&frame, &[1.0; 4], &[line; 4]);
        self.paint_crop(s, &session, &view, shown);
        self.paint_selection(s, &session, &view);
        self.paint_text_edit(s, &session, &view);
    }

    fn paint_crop(
        &self,
        s: &gtk::Snapshot,
        session: &Session,
        view: &Viewport,
        shown: graphene::Rect,
    ) {
        let Some(draft) = session.crop_draft() else {
            return;
        };
        let r = view.rect_to_screen(draft.rect);
        let shade = gdk::RGBA::new(0.0, 0.0, 0.0, 0.55);
        let (sx, sy, sr, sb) = (
            f64::from(shown.x()),
            f64::from(shown.y()),
            f64::from(shown.x() + shown.width()),
            f64::from(shown.y() + shown.height()),
        );
        for band in [
            Rect::new(sx, sy, sr - sx, r.y - sy),
            Rect::new(sx, r.bottom(), sr - sx, sb - r.bottom()),
            Rect::new(sx, r.y, r.x - sx, r.h),
            Rect::new(r.right(), r.y, sr - r.right(), r.h),
        ] {
            if band.w > 0.0 && band.h > 0.0 {
                s.append_color(&shade, &render::grect(band));
            }
        }
        let thirds = gdk::RGBA::new(1.0, 1.0, 1.0, 0.45);
        for k in [1.0, 2.0] {
            let x = r.x + r.w * k / 3.0;
            let y = r.y + r.h * k / 3.0;
            s.append_color(&thirds, &render::grect(Rect::new(x - 0.5, r.y, 1.0, r.h)));
            s.append_color(&thirds, &render::grect(Rect::new(r.x, y - 0.5, r.w, 1.0)));
        }
        let rr = gsk::RoundedRect::from_rect(render::grect(r), 0.0);
        s.append_border(&rr, &[1.5; 4], &[gdk::RGBA::WHITE; 4]);
        for (_, p) in clipshot_core::annotation::box_handles(draft.rect) {
            handle(s, view.to_screen(p));
        }
    }

    /// The selected object: a thin accent outline on its own edge with the
    /// handles on it, or a ring around a step number; nothing while a new
    /// shape is being drawn (owner, 2026-12-09).
    fn paint_selection(&self, s: &gtk::Snapshot, session: &Session, view: &Viewport) {
        if session.is_drawing() {
            return;
        }
        let Some(obj) = session.selected_object() else {
            return;
        };
        let scale = session.doc().scale();
        let editing = session.text_edit().is_some();
        let a = accent();
        let stroke = gsk::Stroke::new(1.5);
        if editing {
            stroke.set_dash(&[4.0, 3.0]);
        }
        match &obj.shape {
            Shape::Line { .. } | Shape::Arrow { .. } => {}
            Shape::Step { center, size } => {
                let c = view.to_screen(*center);
                let r = size.step_radius(scale) * view.scale() + 3.0;
                let path = gsk::PathBuilder::new();
                path.add_circle(&graphene::Point::new(c.x as f32, c.y as f32), r as f32);
                s.append_stroke(&path.to_path(), &stroke, &a);
            }
            shape => {
                let b = view.rect_to_screen(shape.bounds(scale));
                let path = gsk::PathBuilder::new();
                path.add_rect(&render::grect(b));
                s.append_stroke(&path.to_path(), &stroke, &a);
            }
        }
        if !editing {
            for (_, p) in obj.shape.handles(scale) {
                handle(s, view.to_screen(p));
            }
        }
    }

    fn paint_text_edit(&self, s: &gtk::Snapshot, session: &Session, view: &Viewport) {
        let Some(edit) = session.text_edit() else {
            return;
        };
        let Some(obj) = session.doc().object(edit.id) else {
            return;
        };
        let Shape::Text { origin, .. } = &obj.shape else {
            return;
        };
        let mut sel = accent();
        sel.set_alpha(0.3);
        let (a, b) = edit.range();
        for r in text::selection(&obj.shape, a, b) {
            let r = view.rect_to_screen(r.translate(origin.x, origin.y));
            s.append_color(&sel, &render::grect(r));
        }
        let Some(c) = text::caret(&obj.shape, edit.cursor) else {
            return;
        };
        let top = view.to_screen(Point::new(origin.x + c.x, origin.y + c.y));
        let h = c.h * view.scale();
        s.append_color(
            &accent(),
            &render::grect(Rect::new(top.x - 0.75, top.y, 1.5, h)),
        );
        let preedit = self.preedit.borrow();
        if !preedit.is_empty() {
            let layout = self.canvas.create_pango_layout(Some(&preedit));
            let attrs = gtk::pango::AttrList::new();
            attrs.insert(gtk::pango::AttrInt::new_underline(
                gtk::pango::Underline::Single,
            ));
            layout.set_attributes(Some(&attrs));
            let (_, logical) = layout.pixel_extents();
            let bg = Rect::new(
                top.x,
                top.y + h,
                f64::from(logical.width()) + 8.0,
                f64::from(logical.height()) + 4.0,
            );
            let rr = gsk::RoundedRect::from_rect(render::grect(bg), 4.0);
            s.push_rounded_clip(&rr);
            s.append_color(&gdk::RGBA::WHITE, &render::grect(bg));
            s.pop();
            s.save();
            s.translate(&graphene::Point::new(
                (bg.x + 4.0) as f32,
                (bg.y + 2.0) as f32,
            ));
            s.append_layout(&layout, &gdk::RGBA::BLACK);
            s.restore();
        }
    }
}

/// A selection handle: white with an accent ring (mockup).
fn handle(s: &gtk::Snapshot, p: Point) {
    let b = gsk::PathBuilder::new();
    b.add_circle(&graphene::Point::new(p.x as f32, p.y as f32), HANDLE_RADIUS);
    let path = b.to_path();
    s.append_fill(&path, gsk::FillRule::Winding, &gdk::RGBA::WHITE);
    s.append_stroke(&path, &gsk::Stroke::new(1.5), &accent());
}

fn cursor_name(p: Pointer) -> &'static str {
    use clipshot_core::annotation::Handle;
    match p {
        Pointer::Default => "default",
        Pointer::Crosshair => "crosshair",
        Pointer::Move => "move",
        Pointer::Text => "text",
        Pointer::Resize(h) => match h {
            Handle::Corner(Corner::TopLeft | Corner::BottomRight) => "nwse-resize",
            Handle::Corner(Corner::TopRight | Corner::BottomLeft) => "nesw-resize",
            Handle::Edge(Edge::Top | Edge::Bottom) => "ns-resize",
            Handle::Edge(Edge::Left | Edge::Right) => "ew-resize",
            Handle::Start | Handle::End => "crosshair",
        },
    }
}

// ----- input -----

fn weak_handler<A>(inner: &Rc<Inner>, f: impl Fn(&Rc<Inner>, A) + 'static) -> impl Fn(A) + 'static {
    let weak = Rc::downgrade(inner);
    move |a| {
        if let Some(inner) = weak.upgrade() {
            f(&inner, a);
        }
    }
}

fn install_input(inner: &Rc<Inner>) {
    let canvas = &inner.canvas;

    // Primary button: tools, or panning with Space held.
    let drag = gtk::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    let begin = weak_handler(inner, |inner, (x, y): (f64, f64)| {
        inner.canvas.grab_focus();
        if inner.space.get() {
            inner.pan_last.set(Some((0.0, 0.0)));
            return;
        }
        let (p, tol, target) = inner.to_image(x, y);
        inner.session.borrow_mut().press(p, tol, target);
        inner.refresh();
    });
    drag.connect_drag_begin(move |_, x, y| begin((x, y)));
    let update = weak_handler(inner, |inner, (g, dx, dy): (gtk::GestureDrag, f64, f64)| {
        if let Some((lx, ly)) = inner.pan_last.get() {
            inner.pan_by(dx - lx, dy - ly);
            inner.pan_last.set(Some((dx, dy)));
            return;
        }
        let Some((sx, sy)) = g.start_point() else {
            return;
        };
        let p = inner.view().to_image(Point::new(sx + dx, sy + dy));
        inner
            .session
            .borrow_mut()
            .motion(p, mods(g.current_event_state()));
        inner.canvas.queue_draw();
    });
    drag.connect_drag_update(move |g, dx, dy| update((g.clone(), dx, dy)));
    let end = weak_handler(inner, |inner, (g, dx, dy): (gtk::GestureDrag, f64, f64)| {
        if inner.pan_last.take().is_some() {
            return;
        }
        let Some((sx, sy)) = g.start_point() else {
            return;
        };
        let p = inner.view().to_image(Point::new(sx + dx, sy + dy));
        inner
            .session
            .borrow_mut()
            .release(p, mods(g.current_event_state()));
        inner.refresh();
    });
    drag.connect_drag_end(move |g, dx, dy| end((g.clone(), dx, dy)));
    canvas.add_controller(drag);

    // Middle button pans (ED-34).
    let middle = gtk::GestureDrag::new();
    middle.set_button(gdk::BUTTON_MIDDLE);
    let mid_begin = weak_handler(inner, |inner, ()| inner.pan_last.set(Some((0.0, 0.0))));
    middle.connect_drag_begin(move |_, _, _| mid_begin(()));
    let mid_update = weak_handler(inner, |inner, (dx, dy): (f64, f64)| {
        if let Some((lx, ly)) = inner.pan_last.get() {
            inner.pan_by(dx - lx, dy - ly);
            inner.pan_last.set(Some((dx, dy)));
        }
    });
    middle.connect_drag_update(move |_, dx, dy| mid_update((dx, dy)));
    let mid_end = weak_handler(inner, |inner, ()| {
        inner.pan_last.set(None);
    });
    middle.connect_drag_end(move |_, _, _| mid_end(()));
    canvas.add_controller(middle);

    // Double-click a text to edit it.
    let double = gtk::GestureClick::new();
    double.set_button(gdk::BUTTON_PRIMARY);
    let on_double = weak_handler(inner, |inner, (n, x, y): (i32, f64, f64)| {
        if n != 2 {
            return;
        }
        let (p, tol, _) = inner.to_image(x, y);
        let mut s = inner.session.borrow_mut();
        let hit = s.doc().hit_test(p, tol, s.selected());
        if let Some(id) = hit
            && s.edit_text(id)
        {
            drop(s);
            inner.refresh();
        }
    });
    double.connect_released(move |_, n, x, y| on_double((n, x, y)));
    canvas.add_controller(double);

    // Secondary button: cancel a drag (E-15), or the object menu (ED-26).
    let secondary = gtk::GestureClick::new();
    secondary.set_button(gdk::BUTTON_SECONDARY);
    let on_secondary = weak_handler(inner, |inner, (x, y): (f64, f64)| {
        if inner.session.borrow_mut().cancel_drag() {
            inner.refresh();
            return;
        }
        let (p, tol, _) = inner.to_image(x, y);
        let hit = {
            let s = inner.session.borrow();
            s.doc().hit_test(p, tol, s.selected())
        };
        let Some(id) = hit else {
            return;
        };
        inner.session.borrow_mut().select(Some(id));
        inner.refresh();
        object_menu(inner, x, y);
    });
    secondary.connect_pressed(move |_, _, x, y| on_secondary((x, y)));
    canvas.add_controller(secondary);

    // Pointer shape.
    let motion = gtk::EventControllerMotion::new();
    let on_motion = weak_handler(inner, |inner, (x, y): (f64, f64)| {
        inner.pointer.set(Some(Point::new(x, y)));
        if inner.space.get() || inner.pan_last.get().is_some() {
            inner.canvas.set_cursor_from_name(Some("grabbing"));
            return;
        }
        let (p, tol, target) = inner.to_image(x, y);
        let pointer = inner.session.borrow().pointer(p, tol, target);
        inner
            .canvas
            .set_cursor_from_name(Some(cursor_name(pointer)));
    });
    motion.connect_motion(move |_, x, y| on_motion((x, y)));
    let on_leave = weak_handler(inner, |inner, ()| inner.pointer.set(None));
    motion.connect_leave(move |_| on_leave(()));
    canvas.add_controller(motion);

    // Scroll pans; Ctrl+scroll zooms at the pointer (ED-10).
    let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
    let on_scroll = weak_handler(
        inner,
        |inner, (c, dx, dy): (gtk::EventControllerScroll, f64, f64)| {
            let state = c.current_event_state();
            let wheel = c.unit() == gdk::ScrollUnit::Wheel;
            if state.contains(gdk::ModifierType::CONTROL_MASK) {
                let factor = if wheel {
                    1.2f64.powf(-dy)
                } else {
                    (1.0 - dy * 0.01).max(0.1)
                };
                let zoom = inner.view().zoom(inner.device_scale()) * factor;
                inner.zoom_to(zoom, inner.pointer.get());
                return;
            }
            let step = if wheel { 60.0 } else { 1.0 };
            let (dx, dy) = if state.contains(gdk::ModifierType::SHIFT_MASK) && dx == 0.0 {
                (dy, 0.0)
            } else {
                (dx, dy)
            };
            inner.pan_by(-dx * step, -dy * step);
        },
    );
    scroll.connect_scroll(move |c, dx, dy| {
        on_scroll((c.clone(), dx, dy));
        glib::Propagation::Stop
    });
    canvas.add_controller(scroll);

    // Pinch zoom (ED-10).
    let pinch = gtk::GestureZoom::new();
    let start_zoom = Rc::new(Cell::new(1.0));
    let pinch_begin = {
        let start_zoom = Rc::clone(&start_zoom);
        weak_handler(inner, move |inner, ()| {
            start_zoom.set(inner.view().zoom(inner.device_scale()));
        })
    };
    pinch.connect_begin(move |_, _| pinch_begin(()));
    let pinch_change = weak_handler(inner, move |inner, (g, scale): (gtk::GestureZoom, f64)| {
        let anchor = g.bounding_box_center().map(|(x, y)| Point::new(x, y));
        inner.zoom_to(start_zoom.get() * scale, anchor);
    });
    pinch.connect_scale_changed(move |g, scale| pinch_change((g.clone(), scale)));
    canvas.add_controller(pinch);

    // Keys while typing, and Space for panning.
    let keys = inner.keys.clone();
    let on_key = {
        let weak = Rc::downgrade(inner);
        move |key: gdk::Key, state: gdk::ModifierType| -> bool {
            weak.upgrade()
                .is_some_and(|inner| key_pressed(&inner, key, state))
        }
    };
    keys.connect_key_pressed(move |_, key, _, state| {
        if on_key(key, state) {
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    let on_release = weak_handler(inner, |inner, key: gdk::Key| {
        if key == gdk::Key::space && inner.space.replace(false) {
            inner.canvas.set_cursor_from_name(Some("default"));
        }
    });
    keys.connect_key_released(move |_, key, _, _| on_release(key));
    canvas.add_controller(keys);

    let commit = weak_handler(inner, |inner, text: String| {
        inner.session.borrow_mut().text_insert(&text);
        inner.refresh();
    });
    inner
        .im
        .connect_commit(move |_, text| commit(text.to_owned()));
    let preedit = weak_handler(inner, |inner, im: gtk::IMMulticontext| {
        let (text, _, _) = im.preedit_string();
        inner.preedit.replace(text.to_string());
        inner.canvas.queue_draw();
    });
    inner
        .im
        .connect_preedit_changed(move |im| preedit(im.clone()));

    // Drop an image or an image file (E-17).
    let drop = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
    drop.set_types(&[gdk::Texture::static_type(), gdk::FileList::static_type()]);
    let on_drop = weak_handler(inner, |inner, (value, x, y): (glib::Value, f64, f64)| {
        let texture = if let Ok(t) = value.get::<gdk::Texture>() {
            Some(t)
        } else if let Ok(files) = value.get::<gdk::FileList>() {
            files
                .files()
                .first()
                .and_then(|f| gdk::Texture::from_file(f).ok())
        } else {
            None
        };
        match texture {
            Some(t) => inner.paste_texture(&t, Some(Point::new(x, y))),
            None => inner.toast("Only images can be dropped here"),
        }
    });
    drop.connect_drop(move |_, value, x, y| {
        on_drop((value.clone(), x, y));
        true
    });
    canvas.add_controller(drop);

    // Close: ask before throwing marks away (ED-27, E-10).
    let weak = Rc::downgrade(inner);
    inner.window.connect_close_request(move |_| {
        let Some(inner) = weak.upgrade() else {
            return glib::Propagation::Proceed;
        };
        if inner.closing.get() {
            inner.closed();
            return glib::Propagation::Proceed;
        }
        inner.session.borrow_mut().finish_text();
        if inner.session.borrow().doc().has_unsaved_changes() {
            ask_discard(&inner);
            return glib::Propagation::Stop;
        }
        inner.closed();
        glib::Propagation::Proceed
    });
    inner.canvas.grab_focus();
}

impl Inner {
    /// The window is closing: remember the styles (E-07).
    fn closed(&self) {
        if let Some(shared) = self.shared.as_ref().and_then(Weak::upgrade) {
            shared.set_editor_styles(self.session.borrow().styles.clone());
            shared.forget_editor(self);
        }
    }

    fn paste_texture(&self, texture: &gdk::Texture, at: Option<Point>) {
        let Ok(image) = crate::save::download(texture) else {
            self.toast("The image could not be read");
            return;
        };
        let center = match at {
            Some(p) => self.view().to_image(p),
            None => self.session.borrow().visible_area().center(),
        };
        self.session
            .borrow_mut()
            .paste_image(SharedImage::new(image), center);
        self.refresh();
    }
}

/// Keys while a text is edited; Space starts panning otherwise.
fn key_pressed(inner: &Rc<Inner>, key: gdk::Key, state: gdk::ModifierType) -> bool {
    let editing = inner.session.borrow().text_edit().is_some();
    if !editing {
        if key == gdk::Key::space && state.is_empty() {
            inner.space.set(true);
            inner.canvas.set_cursor_from_name(Some("grab"));
            return true;
        }
        return false;
    }
    let ctrl = state.contains(gdk::ModifierType::CONTROL_MASK);
    let shift = state.contains(gdk::ModifierType::SHIFT_MASK);
    let handled = {
        let mut s = inner.session.borrow_mut();
        match key {
            gdk::Key::Escape => {
                s.finish_text();
                true
            }
            gdk::Key::Return | gdk::Key::KP_Enter => {
                if ctrl {
                    s.finish_text();
                } else {
                    s.text_insert("\n");
                }
                true
            }
            gdk::Key::BackSpace => {
                if ctrl {
                    s.text_move(Caret::WordLeft, true);
                }
                s.text_backspace();
                true
            }
            gdk::Key::Delete | gdk::Key::KP_Delete => {
                if ctrl {
                    s.text_move(Caret::WordRight, true);
                }
                s.text_delete();
                true
            }
            gdk::Key::Left | gdk::Key::KP_Left => {
                s.text_move(if ctrl { Caret::WordLeft } else { Caret::Left }, shift);
                true
            }
            gdk::Key::Right | gdk::Key::KP_Right => {
                s.text_move(if ctrl { Caret::WordRight } else { Caret::Right }, shift);
                true
            }
            gdk::Key::Up | gdk::Key::KP_Up => {
                s.text_move(Caret::Up, shift);
                true
            }
            gdk::Key::Down | gdk::Key::KP_Down => {
                s.text_move(Caret::Down, shift);
                true
            }
            gdk::Key::Home | gdk::Key::KP_Home => {
                s.text_move(if ctrl { Caret::Start } else { Caret::LineStart }, shift);
                true
            }
            gdk::Key::End | gdk::Key::KP_End => {
                s.text_move(if ctrl { Caret::End } else { Caret::LineEnd }, shift);
                true
            }
            gdk::Key::Tab => true,
            gdk::Key::a | gdk::Key::A if ctrl => {
                s.text_select_all();
                true
            }
            gdk::Key::c | gdk::Key::C | gdk::Key::x | gdk::Key::X if ctrl => {
                match s.text_selection() {
                    Some(text) => {
                        inner.canvas.clipboard().set_text(&text);
                        if matches!(key, gdk::Key::x | gdk::Key::X) {
                            s.text_backspace();
                        }
                        true
                    }
                    None => false,
                }
            }
            gdk::Key::v | gdk::Key::V if ctrl => {
                let clipboard = inner.canvas.clipboard();
                let weak = Rc::downgrade(inner);
                glib::spawn_future_local(async move {
                    if let Ok(Some(text)) = clipboard.read_text_future().await
                        && let Some(inner) = weak.upgrade()
                    {
                        inner.session.borrow_mut().text_insert(&text);
                        inner.refresh();
                    }
                });
                true
            }
            _ => false,
        }
    };
    if handled {
        inner.refresh();
    }
    handled
}

fn object_menu(inner: &Rc<Inner>, x: f64, y: f64) {
    let menu = gio::Menu::new();
    menu.append(Some("Duplicate"), Some("editor.duplicate"));
    menu.append(Some("Bring to Front"), Some("editor.bring-to-front"));
    menu.append(Some("Send to Back"), Some("editor.send-to-back"));
    // E-16, kept off the bar to match the mockup.
    menu.append(Some("Drop Shadow"), Some("editor.shadow"));
    let last = gio::Menu::new();
    last.append(Some("Delete"), Some("editor.delete"));
    menu.append_section(None, &last);
    let popover = gtk::PopoverMenu::from_model(Some(&menu));
    popover.set_parent(&inner.canvas);
    popover.set_has_arrow(false);
    popover.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
    popover.connect_closed(|p| {
        let p = p.clone();
        glib::idle_add_local_once(move || p.unparent());
    });
    popover.popup();
}

fn ask_discard(inner: &Rc<Inner>) {
    let dialog = adw::AlertDialog::new(
        Some("Discard Annotations?"),
        Some("The marks on this capture have not been copied or saved, and will be lost."),
    );
    dialog.add_responses(&[("cancel", "_Cancel"), ("discard", "_Discard")]);
    dialog.set_response_appearance("discard", adw::ResponseAppearance::Destructive);
    dialog.set_default_response(Some("cancel"));
    dialog.set_close_response("cancel");
    let weak = Rc::downgrade(inner);
    dialog.connect_response(None, move |_, response| {
        if response == "discard"
            && let Some(inner) = weak.upgrade()
        {
            inner.close_now();
        }
    });
    dialog.present(Some(&inner.window));
}

/// The stock shortcuts window, filled from the action table (ED-16).
fn show_shortcuts(inner: &Rc<Inner>) {
    let dialog = adw::ShortcutsDialog::new();
    let sections: [(&str, &[&str]); 5] = [
        (
            "Tools",
            &[
                "tool-select",
                "tool-rectangle",
                "tool-ellipse",
                "tool-arrow",
                "tool-line",
                "tool-pen",
                "tool-highlighter",
                "tool-text",
                "tool-step",
                "tool-redact",
                "tool-crop",
            ],
        ),
        (
            "Colour and Stroke",
            &[
                "color-1",
                "color-2",
                "color-3",
                "color-4",
                "color-5",
                "color-6",
                "color-7",
                "color-8",
                "custom-color",
                "thinner",
                "thicker",
            ],
        ),
        (
            "Marks",
            &[
                "escape",
                "confirm",
                "delete",
                "duplicate",
                "bring-forward",
                "send-backward",
                "bring-to-front",
                "send-to-back",
                "nudge-left",
                "nudge-left-far",
                "paste",
            ],
        ),
        (
            "View",
            &["zoom-in", "zoom-out", "zoom-fit", "zoom-original"],
        ),
        (
            "Window",
            &[
                "undo",
                "redo",
                "copy",
                "save",
                "save-as",
                "menu",
                "shortcuts",
                "close",
            ],
        ),
    ];
    for (title, names) in sections {
        let section = adw::ShortcutsSection::new(Some(title));
        for name in names {
            let Some(spec) = clipshot_core::actions::find(Scope::Editor, name) else {
                continue;
            };
            if let Shortcut::Keys(keys) = spec.shortcut {
                section.add(adw::ShortcutsItem::new(spec.label, &keys.join(" ")));
            }
        }
        dialog.add(section);
    }
    // Typing a text has its own keys.
    let typing = adw::ShortcutsSection::new(Some("While Typing"));
    for (label, accel) in [
        ("Finish typing", "Escape <Control>Return"),
        ("New line", "Return"),
        ("Select all text", "<Control>a"),
    ] {
        typing.add(adw::ShortcutsItem::new(label, accel));
    }
    dialog.add(typing);
    dialog.present(Some(&inner.window));
}

fn install_actions(inner: &Rc<Inner>) {
    let group = &inner.actions;
    let add = |name: &str, f: fn(&Rc<Inner>)| {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(inner);
        action.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                f(&inner);
            }
        });
        group.add_action(&action);
    };
    add("undo", |i| {
        i.session.borrow_mut().undo();
        i.refresh();
    });
    add("redo", |i| {
        i.session.borrow_mut().redo();
        i.refresh();
    });
    add("copy", finish::copy);
    add("save", finish::save);
    add("save-as", finish::save_as);
    add("save-and-copy", finish::save_and_copy);
    add("copy-path", finish::copy_path);
    add("menu", |i| i.menu.popup());
    add("close", |i| {
        i.window.close();
    });
    add("shortcuts", show_shortcuts);
    for tool in Tool::ALL {
        let action = gio::SimpleAction::new(&format!("tool-{}", tool_name(tool)), None);
        let weak = Rc::downgrade(inner);
        action.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                inner.set_tool(tool);
            }
        });
        group.add_action(&action);
    }
    let restack = |name: &str, order: Order| {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(inner);
        action.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                inner.session.borrow_mut().restack_selected(order);
                inner.refresh();
            }
        });
        group.add_action(&action);
    };
    restack("bring-forward", Order::Forward);
    restack("send-backward", Order::Backward);
    restack("bring-to-front", Order::Front);
    restack("send-to-back", Order::Back);
    add("duplicate", |i| {
        i.session.borrow_mut().duplicate_selected();
        i.refresh();
    });
    add("delete", |i| {
        i.session.borrow_mut().delete_selected();
        i.refresh();
    });
    add("delete-all", |i| {
        i.session.borrow_mut().delete_all();
        i.refresh();
    });
    add("thinner", |i| {
        i.session.borrow_mut().thinner();
        i.refresh();
    });
    add("thicker", |i| {
        i.session.borrow_mut().thicker();
        i.refresh();
    });
    add("zoom-in", |i| {
        let z = viewport::step_in(i.view().zoom(i.device_scale()));
        i.zoom_to(z, None);
    });
    add("zoom-out", |i| {
        let z = viewport::step_out(i.view().zoom(i.device_scale()));
        i.zoom_to(z, None);
    });
    add("zoom-fit", Inner::zoom_fit_rc);
    add("zoom-original", |i| i.zoom_to(1.0, None));
    for (n, color) in PALETTE.into_iter().enumerate() {
        let action = gio::SimpleAction::new(&format!("color-{}", n + 1), None);
        let weak = Rc::downgrade(inner);
        action.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                inner.session.borrow_mut().set_color(color);
                inner.refresh();
            }
        });
        group.add_action(&action);
    }
    add("custom-color", |i| {
        let recent = i.recent.borrow().first().copied();
        match recent {
            Some(c) => {
                i.session.borrow_mut().set_color(c);
                i.refresh();
            }
            None => i.choose_color(),
        }
    });
    add("escape", |i| {
        let outcome = i.session.borrow_mut().escape();
        match outcome {
            Escape::Handled => i.refresh(),
            Escape::Close => {
                i.window.close();
            }
        }
    });
    add("confirm", |i| {
        let mut s = i.session.borrow_mut();
        if s.crop_draft().is_some() {
            s.crop_apply();
        } else if let Some(id) = s.selected() {
            s.edit_text(id);
        }
        drop(s);
        i.refresh();
    });
    add("paste", |i| {
        let clipboard = i.canvas.clipboard();
        let weak = Rc::downgrade(i);
        glib::spawn_future_local(async move {
            let result = clipboard.read_texture_future().await;
            let Some(inner) = weak.upgrade() else {
                return;
            };
            match result {
                Ok(Some(texture)) => inner.paste_texture(&texture, None),
                _ => inner.toast("The clipboard holds no image"),
            }
        });
    });
    let nudge = |name: &str, dx: f64, dy: f64| {
        let action = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(inner);
        action.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                inner.session.borrow_mut().nudge(dx, dy);
                inner.refresh();
            }
        });
        group.add_action(&action);
    };
    for (dir, dx, dy) in [
        ("left", -1.0, 0.0),
        ("right", 1.0, 0.0),
        ("up", 0.0, -1.0),
        ("down", 0.0, 1.0),
    ] {
        nudge(&format!("nudge-{dir}"), dx, dy);
        nudge(&format!("nudge-{dir}-far"), dx * 10.0, dy * 10.0);
    }

    // Drop shadow on the selected object (E-16), from its menu.
    let shadow = gio::SimpleAction::new_stateful("shadow", None, &false.to_variant());
    let weak = Rc::downgrade(inner);
    shadow.connect_activate(move |a, _| {
        if let Some(inner) = weak.upgrade() {
            let on = !a.state().and_then(|v| v.get::<bool>()).unwrap_or(false);
            inner.session.borrow_mut().set_shadow(on);
            inner.refresh();
        }
    });
    group.add_action(&shadow);

    // Bar-only actions.
    let zoom_to = gio::SimpleAction::new("zoom-to", Some(glib::VariantTy::STRING));
    let weak = Rc::downgrade(inner);
    zoom_to.connect_activate(move |_, param| {
        if let (Some(inner), Some(z)) = (
            weak.upgrade(),
            param
                .and_then(|p| p.get::<String>())
                .and_then(|s| s.parse::<f64>().ok()),
        ) {
            inner.zoom_to(z, None);
        }
    });
    group.add_action(&zoom_to);
    let aspect = gio::SimpleAction::new("crop-aspect", Some(glib::VariantTy::STRING));
    let weak = Rc::downgrade(inner);
    aspect.connect_activate(move |_, param| {
        let (Some(inner), Some(choice)) = (weak.upgrade(), param.and_then(|p| p.get::<String>()))
        else {
            return;
        };
        let (w, h) = inner.session.borrow().doc().image_size();
        let (label, ratio): (&'static str, Option<f64>) = match choice.as_str() {
            "original" => ("Original", Some(f64::from(w) / f64::from(h.max(1)))),
            "1:1" => ("Square", Some(1.0)),
            "4:3" => ("4:3", Some(4.0 / 3.0)),
            "3:2" => ("3:2", Some(1.5)),
            "16:9" => ("16:9", Some(16.0 / 9.0)),
            _ => ("Free", None),
        };
        inner.crop_aspect.set(label);
        inner.session.borrow_mut().crop_set_aspect(ratio);
        inner.refresh();
    });
    group.add_action(&aspect);
    add("crop-reset", |i| {
        i.session.borrow_mut().crop_reset();
        i.crop_aspect.set("Free");
        i.refresh();
    });
    add("crop-apply", |i| {
        i.session.borrow_mut().crop_apply();
        i.refresh();
    });

    // Keyboard shortcuts from the action table, after the focused widget
    // has had its turn, so typing in the bar's fields is never stolen.
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.set_propagation_phase(gtk::PropagationPhase::Bubble);
    for spec in ACTIONS.iter().filter(|a| a.scope == Scope::Editor) {
        if let Shortcut::Keys(keys) = spec.shortcut {
            for k in keys {
                if let Some(trigger) = gtk::ShortcutTrigger::parse_string(k) {
                    shortcuts.add_shortcut(gtk::Shortcut::new(
                        Some(trigger),
                        Some(gtk::NamedAction::new(&format!("editor.{}", spec.name))),
                    ));
                }
            }
        }
    }
    inner.window.add_controller(shortcuts);
}

impl Inner {
    fn zoom_fit_rc(self: &Rc<Self>) {
        self.zoom_fit();
    }
}

/// Test hook: `CLIPSHOT_EDITOR_SCRIPT` runs steps separated by `;` once
/// the window shows, 150 ms apart: `tool:NAME`, `drag:X1,Y1,X2,Y2` (image
/// pixels), `click:X,Y`, `type:TEXT`, `action:NAME` (an `editor.` action).
fn schedule_script(inner: &Rc<Inner>) {
    let Ok(script) = std::env::var("CLIPSHOT_EDITOR_SCRIPT") else {
        return;
    };
    let steps: Vec<String> = script.split(';').map(str::to_owned).collect();
    let weak = Rc::downgrade(inner);
    inner.window.connect_map(move |_| {
        for (n, step) in steps.iter().enumerate() {
            let weak = weak.clone();
            let step = step.clone();
            let delay = std::time::Duration::from_millis(300 + 150 * n as u64);
            glib::timeout_add_local_once(delay, move || {
                if let Some(inner) = weak.upgrade() {
                    log::info!("editor script: {step}");
                    run_step(&inner, &step);
                }
            });
        }
    });
}

fn run_step(inner: &Rc<Inner>, step: &str) {
    let (verb, arg) = step.split_once(':').unwrap_or((step, ""));
    let nums: Vec<f64> = arg
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    let none = DragMods::default();
    match verb {
        "tool" => {
            if let Some(tool) = Tool::ALL.into_iter().find(|t| tool_name(*t) == arg) {
                inner.set_tool(tool);
            }
        }
        "drag" if nums.len() == 4 => {
            let (tol, target) = (3.0, 12.0);
            let mut s = inner.session.borrow_mut();
            s.press(Point::new(nums[0], nums[1]), tol, target);
            s.motion(
                Point::new((nums[0] + nums[2]) / 2.0, (nums[1] + nums[3]) / 2.0),
                none,
            );
            s.release(Point::new(nums[2], nums[3]), none);
            drop(s);
            inner.refresh();
        }
        "click" if nums.len() == 2 => {
            let mut s = inner.session.borrow_mut();
            s.press(Point::new(nums[0], nums[1]), 3.0, 12.0);
            s.release(Point::new(nums[0], nums[1]), none);
            drop(s);
            inner.refresh();
        }
        "type" => {
            inner.session.borrow_mut().text_insert(arg);
            inner.refresh();
        }
        "action" => inner.actions.activate_action(arg, None),
        _ => log::warn!("editor script: cannot run {step:?}"),
    }
}
