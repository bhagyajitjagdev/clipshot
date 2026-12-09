//! The capture overlay (OV-01 to OV-27): one fullscreen window per monitor
//! showing that monitor's slice of the frozen frame, with the selection and
//! its chrome drawn on top.

pub mod canvas;
pub mod chrome;
pub mod fixture;
mod paint;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use adw::prelude::*;
use clipshot_core::geometry::{GeometryError, ImageMap, Monitor, PixelRect, Point, Rect};
use clipshot_core::pixels::Image;
use clipshot_core::selection::{self, Button, Key, Modifiers, Outcome, Selection};
use clipshot_core::settings::{DefaultAction, MagnifierMode};
use gtk::{gdk, gio, glib, graphene};

use canvas::Canvas;
use chrome::{Chrome, ChromeAction};
use paint::Scene;

/// What to do with the selection.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    /// Enter: the "Default Action" preference.
    Default,
    Copy,
    Save,
    SaveAndCopy,
    SaveAndCopyPath,
    SaveAs,
    Annotate,
    /// A user's preset, by its place in the list (W-05).
    Preset(usize),
    /// Copy the text recognised in the selection (W-09).
    CopyText,
}

impl From<selection::Action> for Action {
    fn from(a: selection::Action) -> Self {
        match a {
            selection::Action::Default => Action::Default,
            selection::Action::Copy => Action::Copy,
            selection::Action::Save => Action::Save,
            selection::Action::SaveAs => Action::SaveAs,
            selection::Action::Annotate => Action::Annotate,
        }
    }
}

/// What the overlay reports to its owner.
#[derive(Clone, Debug)]
pub enum Event {
    /// Closed without capturing.
    Cancelled,
    /// Closed to open Preferences.
    Preferences,
    /// Run an action on a selection (global logical coordinates).
    Run {
        action: Action,
        selection: Rect,
        /// The monitor the selection is on.
        connector: String,
        /// The selected pixels.
        image: Option<gdk::Texture>,
        /// Image pixels per logical pixel of the capture (the editor's
        /// default sizes grow with it, ED-30).
        scale: f64,
        /// The overlay window, still open and focused while this event is
        /// handled, so the clipboard can be set from it (0.8).
        window: gtk::Window,
    },
}

#[derive(Clone)]
pub struct Options {
    /// The activation token of the shortcut press, so the overlay gets focus.
    pub activation_token: Option<String>,
    /// Start with the whole monitor selected (OV-17).
    pub full_screen: bool,
    /// The application the windows belong to.
    pub app: Option<gtk::Application>,
    pub magnifier: MagnifierMode,
    pub guides: bool,
    pub default_action: DefaultAction,
    /// Show the hint bar (first captures, or the Show Hints preference).
    pub hints: bool,
    /// Run the default action as soon as a drawn selection is released;
    /// Alt on release keeps the toolbar (PC-03). Not Ctrl, which draws from
    /// the centre, nor Super, GNOME's window-drag modifier.
    pub capture_on_release: bool,
    /// The previous selection (connector, global logical rectangle), shown
    /// as an outline that Enter reuses (OV-27).
    pub ghost: Option<(String, Rect)>,
    /// Windows from the Clipshot Shell extension, bottom to top, in global
    /// logical coordinates; empty without the extension (CF-18, X-04).
    pub windows: Vec<clipshot_core::windows::WindowInfo>,
    /// Names of the user's presets, for the More menu (W-05).
    pub presets: Vec<String>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            activation_token: None,
            full_screen: false,
            app: None,
            magnifier: MagnifierMode::Always,
            guides: true,
            default_action: DefaultAction::Copy,
            hints: true,
            capture_on_release: false,
            ghost: None,
            windows: Vec::new(),
            presets: Vec::new(),
        }
    }
}

/// What one monitor's window shows.
struct View {
    window: gtk::Window,
    canvas: Canvas,
    /// Pending screen-reader announcement, so a drag or key repeat is
    /// announced once at its end (OV-23).
    announce: RefCell<Option<glib::SourceId>>,
    /// The toolbar was visible at the last update, for the reveal.
    toolbar_shown: Cell<bool>,
    chrome: Chrome,
    scene: Rc<Scene>,
    state: Rc<RefCell<ViewState>>,
}

pub struct ViewState {
    pub selection: Selection,
    pub pointer: Option<Point>,
    /// 0 shows the Ready shade, 1 the shade outside a selection; animated
    /// between the two (OV-03).
    pub shade: f64,
    /// The pointer is over a toolbar, menu or hint bar.
    pub over_chrome: bool,
    pub magnifier_mode: MagnifierMode,
    /// Z toggles the magnifier for this capture (OV-25).
    pub magnifier_on: bool,
    pub shift_held: bool,
    /// G toggles the guides for this capture (OV-25).
    pub guides_on: bool,
    /// The More menu is open.
    pub menu_open: bool,
    /// Strength of the confirmation flash over the selection, 1 to 0 (OV-26).
    pub flash: f64,
    pub hints: bool,
    /// The cheat sheet card is open (OV-21).
    pub sheet_open: bool,
    /// The system asks for high contrast: thicker border and rings (F-04).
    pub high_contrast: bool,
    /// Windows on this monitor's coordinates, bottom to top (CF-18).
    pub windows: Vec<clipshot_core::windows::WindowInfo>,
    /// App names for the window label, by application ID.
    pub names: std::collections::HashMap<String, String>,
    /// This monitor, in its own coordinates.
    pub bounds: Rect,
    /// The colour just copied from the magnifier, shown in its caption
    /// until the pointer moves (CF-09).
    pub copied_colour: Option<String>,
}

impl ViewState {
    /// Guides show while aiming: Ready and Drawing only (OV-18).
    pub fn guides_visible(&self) -> bool {
        self.guides_on
            && !self.over_chrome
            && matches!(
                self.selection.state(),
                selection::State::Ready | selection::State::Drawing
            )
    }

    /// The magnifier shows while aiming and while a handle is dragged,
    /// following the preference and the Z toggle (OV-19).
    pub fn loupe_visible(&self) -> bool {
        let wanted =
            self.magnifier_on || (self.magnifier_mode == MagnifierMode::Shift && self.shift_held);
        let phase = match self.selection.state() {
            selection::State::Ready | selection::State::Drawing => true,
            selection::State::Adjusting => self.selection.is_resizing(),
            selection::State::Selected => false,
        };
        wanted && phase && !self.over_chrome
    }

    /// The window under the pointer while aiming, with its rectangle
    /// clamped to this monitor (CF-18).
    pub fn hovered(&self) -> Option<(Rect, &clipshot_core::windows::WindowInfo)> {
        if self.selection.state() != selection::State::Ready
            || self.over_chrome
            || self.sheet_open
            || self.menu_open
        {
            return None;
        }
        let p = self.pointer?;
        clipshot_core::windows::window_at(&self.windows, p, self.bounds, crate::config::APP_ID)
            .map(|(w, r)| (r, w))
    }

    /// The label on a hovered window: its app's name.
    pub fn window_name(&self, w: &clipshot_core::windows::WindowInfo) -> String {
        self.names
            .get(&w.app_id)
            .cloned()
            .unwrap_or_else(|| w.app_id.clone())
    }

    /// Where the shade animation is heading.
    fn shade_target(&self) -> f64 {
        if self.selection.state() == selection::State::Ready {
            0.0
        } else {
            1.0
        }
    }

    /// Jumps the animations to their end, for UI dumps.
    pub fn settle(&mut self) {
        self.shade = self.shade_target();
    }
}

struct Inner {
    frame: gdk::Texture,
    map: ImageMap,
    /// The frame's pixels, for the magnifier's colour; filled in off the
    /// main loop after opening.
    pixels: RefCell<Option<Image>>,
    views: RefCell<Vec<View>>,
    on_event: Box<dyn Fn(Event)>,
    closed: Cell<bool>,
    /// An action is flashing; input is ignored until the overlay closes.
    finishing: Cell<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        log::debug!("overlay freed");
    }
}

/// An open overlay. Dropping it does not close it; call [`Overlay::close`]
/// or let the user finish.
#[derive(Clone)]
pub struct Overlay {
    inner: Rc<Inner>,
}

impl Overlay {
    /// Builds one window per monitor. `monitors` pairs each GDK monitor with
    /// its geometry; the frame is the full capture.
    pub fn new(
        frame: gdk::Texture,
        monitors: Vec<(gdk::Monitor, Monitor)>,
        options: Options,
        on_event: impl Fn(Event) + 'static,
    ) -> Result<Overlay, GeometryError> {
        let geometry: Vec<Monitor> = monitors.iter().map(|(_, m)| m.clone()).collect();
        let map = ImageMap::new(&geometry, frame.width() as u32, frame.height() as u32)?;
        let inner = Rc::new(Inner {
            frame,
            map,
            pixels: RefCell::new(None),
            views: RefCell::new(Vec::new()),
            on_event: Box::new(on_event),
            closed: Cell::new(false),
            finishing: Cell::new(false),
        });
        for (index, (gdk_monitor, monitor)) in monitors.into_iter().enumerate() {
            let view = build_view(&inner, index, gdk_monitor, monitor, &options);
            inner.views.borrow_mut().push(view);
        }
        if let Some(seconds) = std::env::var("CLIPSHOT_OVERLAY_TIMEOUT")
            .ok()
            .and_then(|s| s.parse::<u64>().ok())
        {
            // Test safety valve: never leave a frozen screen behind.
            let weak = Rc::downgrade(&inner);
            glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
                if let Some(inner) = weak.upgrade() {
                    log::info!("overlay closed by CLIPSHOT_OVERLAY_TIMEOUT");
                    finish(&inner, Event::Cancelled);
                }
            });
        }
        // Fetch the pixels for the colour readout without blocking the UI.
        {
            let weak = Rc::downgrade(&inner);
            let texture = inner.frame.clone();
            glib::spawn_future_local(async move {
                let Ok(Ok(image)) =
                    gio::spawn_blocking(move || crate::save::download(&texture)).await
                else {
                    return;
                };
                if let Some(inner) = weak.upgrade() {
                    inner.pixels.replace(Some(image));
                    refresh_all(&inner);
                }
            });
        }
        if let Ok(script) = std::env::var("CLIPSHOT_OVERLAY_SCRIPT") {
            schedule_script(&inner, &script);
        }
        if let Some(token) = &options.activation_token
            && let Some(first) = inner.views.borrow().first()
        {
            first.window.set_startup_id(token);
        }
        Ok(Overlay { inner })
    }

    /// Shows every window. The Shell's zoom-in plays; the owner accepted it (0.9).
    pub fn present(&self) {
        for view in self.inner.views.borrow().iter() {
            view.window.present();
        }
    }

    pub fn close(&self) {
        close_windows(&self.inner);
    }

    /// The first monitor's window, for UI dumps.
    pub fn first_window(&self) -> Option<gtk::Window> {
        self.inner.views.borrow().first().map(|v| v.window.clone())
    }

    /// Changes the first monitor's state, for UI dumps.
    pub fn with_first_state(&self, f: impl FnOnce(&mut ViewState)) {
        if let Some(view) = self.inner.views.borrow().first() {
            f(&mut view.state.borrow_mut());
        }
        refresh_all(&self.inner);
    }

    /// Where the first monitor's toolbar and menu are, for checks.
    pub fn first_report(&self) -> Option<chrome::Report> {
        self.inner.views.borrow().first().map(|v| v.chrome.report())
    }

    /// Waits until the frame's pixels are ready (for UI dumps).
    pub fn wait_for_pixels(&self) {
        let ctx = glib::MainContext::default();
        while self.inner.pixels.borrow().is_none() {
            ctx.iteration(true);
        }
        refresh_all(&self.inner);
    }
}

/// Test hook: `CLIPSHOT_OVERLAY_SCRIPT="x,y,w,h:action"` draws that
/// selection on the first monitor half a second after opening and runs the
/// action (copy, save, save-and-copy, save-and-copy-path, default), so the
/// steps after a selection can be checked without a person.
fn schedule_script(inner: &Rc<Inner>, script: &str) {
    let Some((rect, action)) = script.split_once(':') else {
        log::warn!("CLIPSHOT_OVERLAY_SCRIPT should be x,y,w,h:action");
        return;
    };
    let n: Vec<f64> = rect
        .split(',')
        .filter_map(|v| v.trim().parse().ok())
        .collect();
    let action = match action {
        "copy" => Action::Copy,
        "annotate" => Action::Annotate,
        "copy-text" => Action::CopyText,
        "save" => Action::Save,
        "save-and-copy" => Action::SaveAndCopy,
        "save-and-copy-path" => Action::SaveAndCopyPath,
        "default" => Action::Default,
        other => {
            log::warn!("CLIPSHOT_OVERLAY_SCRIPT: unknown action {other}");
            return;
        }
    };
    let [x, y, w, h] = n[..] else {
        log::warn!("CLIPSHOT_OVERLAY_SCRIPT: bad rectangle {rect}");
        return;
    };
    let weak = Rc::downgrade(inner);
    glib::timeout_add_local_once(Duration::from_millis(500), move || {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        if let Some(view) = inner.views.borrow().first() {
            let mut st = view.state.borrow_mut();
            let sel = &mut st.selection;
            sel.press(Point::new(x, y), Button::Primary, Modifiers::NONE, None);
            sel.motion(Point::new(x + w, y + h), Modifiers::NONE);
            sel.release(Point::new(x + w, y + h), Modifiers::NONE);
            st.settle();
        }
        refresh(&inner, 0);
        run(&inner, 0, action);
    });
}

/// Redraws every view and moves its chrome.
fn refresh_all(inner: &Rc<Inner>) {
    let count = inner.views.try_borrow().map(|v| v.len()).unwrap_or(0);
    for index in 0..count {
        refresh(inner, index);
    }
}

fn refresh(inner: &Rc<Inner>, index: usize) {
    if inner.closed.get() {
        return;
    }
    let (Ok(pixels), Ok(views)) = (inner.pixels.try_borrow(), inner.views.try_borrow()) else {
        return;
    };
    if let Some(view) = views.get(index)
        && let Ok(state) = view.state.try_borrow()
    {
        view.chrome.update(&view.scene, &state, pixels.as_ref());
        view.canvas.queue_draw();
    }
}

fn build_view(
    inner: &Rc<Inner>,
    index: usize,
    gdk_monitor: gdk::Monitor,
    monitor: Monitor,
    options: &Options,
) -> View {
    let bounds = Rect::new(0.0, 0.0, monitor.logical.w, monitor.logical.h);
    let mut selection = if options.full_screen {
        Selection::new_full(bounds)
    } else {
        Selection::new(bounds)
    };
    if let Some((connector, r)) = &options.ghost
        && *connector == monitor.connector
    {
        selection.set_ghost(Some(r.translate(-monitor.logical.x, -monitor.logical.y)));
    }
    let mut view_state = ViewState {
        selection,
        pointer: None,
        shade: 0.0,
        over_chrome: false,
        magnifier_mode: options.magnifier,
        magnifier_on: options.magnifier == MagnifierMode::Always,
        shift_held: false,
        guides_on: options.guides,
        menu_open: false,
        flash: 0.0,
        hints: options.hints,
        sheet_open: false,
        high_contrast: adw::StyleManager::default().is_high_contrast(),
        windows: options
            .windows
            .iter()
            .map(|w| clipshot_core::windows::WindowInfo {
                rect: w.rect.translate(-monitor.logical.x, -monitor.logical.y),
                ..w.clone()
            })
            .collect(),
        names: options
            .windows
            .iter()
            .map(|w| {
                (
                    w.app_id.clone(),
                    crate::platform::windows::app_name(&w.app_id),
                )
            })
            .collect(),
        bounds,
        copied_colour: None,
    };
    view_state.settle();
    let state = Rc::new(RefCell::new(view_state));

    let layout = inner.map.layout();
    let scene = Rc::new(Scene {
        frame: inner.frame.clone(),
        frame_bounds: graphene::Rect::new(
            (layout.x - monitor.logical.x) as f32,
            (layout.y - monitor.logical.y) as f32,
            layout.w as f32,
            layout.h as f32,
        ),
        monitor,
        map: inner.map.clone(),
    });
    let painter = {
        let scene = Rc::clone(&scene);
        let state = Rc::clone(&state);
        Box::new(move |s: &gtk::Snapshot, w: f32, h: f32| {
            if let Ok(state) = state.try_borrow() {
                paint::paint(s, &scene, &state, w, h);
            }
        })
    };
    let canvas = Canvas::new(painter);
    canvas.set_cursor_from_name(Some("crosshair"));
    canvas.update_property(&[gtk::accessible::Property::Label("Screenshot selection")]);

    let on_action: Rc<dyn Fn(ChromeAction)> = {
        let weak = Rc::downgrade(inner);
        let state = Rc::clone(&state);
        Rc::new(move |action| {
            if let Some(inner) = weak.upgrade() {
                chrome_action(&inner, index, &state, action);
            }
        })
    };
    let chrome = Chrome::new(
        options.default_action,
        !options.windows.is_empty(),
        &options.presets,
        on_action,
    );
    let root = gtk::Overlay::new();
    root.set_child(Some(&canvas));
    root.add_overlay(&chrome.layer);
    let window = gtk::Window::builder()
        .decorated(false)
        .title("Clipshot")
        .child(&root)
        .build();
    if let Some(app) = &options.app {
        window.set_application(Some(app));
    }
    install_input(
        inner,
        index,
        &window,
        &root,
        &canvas,
        &state,
        options.capture_on_release,
    );
    window.add_weak_ref_notify_local(|| log::debug!("window finalized"));
    root.add_weak_ref_notify_local(|| log::debug!("root finalized"));
    canvas.add_weak_ref_notify_local(|| log::debug!("canvas finalized"));
    // Widgets measure correctly only once styled, so place the chrome again
    // when the window is shown.
    {
        let weak = Rc::downgrade(inner);
        window.connect_map(move |w| {
            if let Some(inner) = weak.upgrade() {
                refresh(&inner, index);
                if let Some(view) = inner.views.try_borrow().ok().and_then(|v| {
                    v.get(index).map(|v| (v.scene.monitor.clone(), inner.map.scale()))
                }) {
                    let (m, image_scale) = view;
                                        let surface_scale = w.surface().map(|s| s.scale()).unwrap_or(0.0);
                    if let Some(surface) = w.surface() {
                        surface.connect_notify_local(Some("scale"), |s, _| {
                            log::debug!("overlay now drawn at scale {}", s.scale());
                        });
                    }
                    log::debug!(
                        "overlay on {} ({}x{} at scale {}): drawn at scale {surface_scale}, frame at {image_scale:.3}",
                        m.connector,
                        m.logical.w,
                        m.logical.h,
                        m.scale
                    );
                }
            }
        });
    }
    // PLATFORM-LIMIT(L05): no layer-shell in GNOME, so the overlay is one fullscreen window per
    // monitor with every toolbar drawn inside it. Replace with caps.has_global("ext_zone_manager_v1")
    // or a layer-shell global. See docs/platform-limits.md#l05
    window.fullscreen_on_monitor(&gdk_monitor);
    View {
        window,
        canvas,
        announce: RefCell::new(None),
        toolbar_shown: Cell::new(false),
        chrome,
        scene,
        state,
    }
}

fn install_input(
    inner: &Rc<Inner>,
    index: usize,
    window: &gtk::Window,
    root: &gtk::Overlay,
    canvas: &Canvas,
    state: &Rc<RefCell<ViewState>>,
    capture_on_release: bool,
) {
    let weak: Weak<Inner> = Rc::downgrade(inner);
    let handle = {
        let weak = weak.clone();
        let canvas = canvas.downgrade();
        let state = Rc::clone(state);
        move |outcome: Outcome| {
            let (Some(inner), Some(canvas)) = (weak.upgrade(), canvas.upgrade()) else {
                return;
            };
            // While an action flashes, the overlay is about to close.
            if inner.finishing.get() {
                return;
            }
            match outcome {
                Outcome::Ignored => {}
                Outcome::Changed => {
                    animate_shade(&canvas, &state);
                    refresh(&inner, index);
                    reveal_toolbar(&inner, index);
                    schedule_announcement(&inner, index);
                }
                Outcome::Cancelled => finish(&inner, Event::Cancelled),
                Outcome::Run(action) => run(&inner, index, action.into()),
            }
        }
    };
    let handle = Rc::new(handle);
    let redraw = {
        let weak = weak.clone();
        move || {
            if let Some(inner) = weak.upgrade() {
                refresh(&inner, index);
            }
        }
    };
    let redraw = Rc::new(redraw);

    // Primary button: press, drag, release.
    let drag = gtk::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    {
        let state = Rc::clone(state);
        let handle = Rc::clone(&handle);
        let weak_drag = weak.clone();
        drag.connect_drag_begin(move |g, x, y| {
            // Presses on the toolbar or menu belong to their buttons.
            if over_chrome(&weak_drag, index, g, Point::new(x, y)) {
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            let mods = modifiers(g.current_event_state());
            let mut st = state.borrow_mut();
            // A press anywhere outside the menu closes it.
            st.menu_open = false;
            // A click without a drag on an outlined window selects it.
            st.pointer = Some(Point::new(x, y));
            let hover = st.hovered().map(|(r, _)| r);
            let out = st
                .selection
                .press(Point::new(x, y), Button::Primary, mods, hover);
            drop(st);
            handle(out);
        });
    }
    {
        let state = Rc::clone(state);
        let handle = Rc::clone(&handle);
        drag.connect_drag_update(move |g, dx, dy| {
            let Some((x, y)) = g.start_point() else {
                return;
            };
            let p = Point::new(x + dx, y + dy);
            let mods = modifiers(g.current_event_state());
            let mut st = state.borrow_mut();
            st.pointer = Some(p);
            st.shift_held = mods.shift;
            let out = st.selection.motion(p, mods);
            drop(st);
            handle(out);
        });
    }
    {
        let state = Rc::clone(state);
        let handle = Rc::clone(&handle);
        let weak_release = weak.clone();
        drag.connect_drag_end(move |g, dx, dy| {
            let Some((x, y)) = g.start_point() else {
                return;
            };
            let event_state = g.current_event_state();
            let mods = modifiers(event_state);
            let keep_toolbar = event_state.contains(gdk::ModifierType::ALT_MASK);
            let mut st = state.borrow_mut();
            let was_drawing = st.selection.state() == selection::State::Drawing;
            let out = st.selection.release(Point::new(x + dx, y + dy), mods);
            let selected = st.selection.state() == selection::State::Selected;
            drop(st);
            handle(out);
            // Capture on release: a freshly drawn selection runs the default
            // action at once, unless Alt is held (PC-03).
            if capture_on_release
                && was_drawing
                && selected
                && !keep_toolbar
                && let Some(inner) = weak_release.upgrade()
            {
                run(&inner, index, Action::Default);
            }
        });
    }
    root.add_controller(drag);

    // Secondary button: cancel a drag, clear, then cancel the capture.
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_SECONDARY);
    {
        let state = Rc::clone(state);
        let handle = Rc::clone(&handle);
        let weak_click = weak.clone();
        click.connect_pressed(move |g, _, x, y| {
            if over_chrome(&weak_click, index, g, Point::new(x, y)) {
                g.set_state(gtk::EventSequenceState::Denied);
                return;
            }
            let out = state.borrow_mut().selection.press(
                Point::new(x, y),
                Button::Secondary,
                Modifiers::NONE,
                None,
            );
            handle(out);
        });
    }
    root.add_controller(click);

    // Hover: pointer position, cursor, guides, magnifier.
    let motion = gtk::EventControllerMotion::new();
    {
        let state = Rc::clone(state);
        // Weak: a handler on the root must not keep the root's own
        // children alive, or every closed overlay leaks its frame.
        let canvas = canvas.downgrade();
        let redraw = Rc::clone(&redraw);
        let weak = weak.clone();
        motion.connect_motion(move |c, x, y| {
            let p = Point::new(x, y);
            let root = c.widget().and_downcast::<gtk::Overlay>();
            let over = weak
                .upgrade()
                .zip(root)
                .and_then(|(inner, root)| {
                    inner
                        .views
                        .try_borrow()
                        .ok()?
                        .get(index)
                        .map(|v| v.chrome.contains(&root, p))
                })
                .unwrap_or(false);
            let Ok(mut st) = state.try_borrow_mut() else {
                return;
            };
            if st.pointer != Some(p) {
                st.copied_colour = None;
            }
            st.pointer = Some(p);
            st.over_chrome = over;
            st.shift_held = c
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);
            let zone = st.selection.zone_at(p);
            drop(st);
            if let Some(canvas) = canvas.upgrade() {
                canvas.set_cursor_from_name(Some(zone.cursor_name()));
            }
            redraw();
        });
    }
    {
        let state = Rc::clone(state);
        let redraw = Rc::clone(&redraw);
        motion.connect_leave(move |_| {
            if let Ok(mut st) = state.try_borrow_mut() {
                st.pointer = None;
            }
            redraw();
        });
    }
    root.add_controller(motion);

    // Keys go to the focused window.
    let keys = gtk::EventControllerKey::new();
    {
        let state = Rc::clone(state);
        let handle = Rc::clone(&handle);
        let redraw = Rc::clone(&redraw);
        let weak_keys = weak.clone();
        keys.connect_key_pressed(move |_, keyval, _, mods| {
            if matches!(keyval, gdk::Key::Shift_L | gdk::Key::Shift_R) {
                state.borrow_mut().shift_held = true;
                redraw();
                return glib::Propagation::Proceed;
            }
            // ? and F1 open and close the cheat sheet; Esc closes it first.
            let sheet_open = state.borrow().sheet_open;
            if matches!(keyval, gdk::Key::question | gdk::Key::F1)
                || (sheet_open && keyval == gdk::Key::Escape)
            {
                let mut st = state.borrow_mut();
                st.sheet_open = !st.sheet_open && keyval != gdk::Key::Escape;
                drop(st);
                redraw();
                return glib::Propagation::Stop;
            }
            // Tab moves focus into the toolbar; GTK then moves between its
            // buttons and Space or Enter presses the focused one (OV-13).
            if matches!(
                keyval,
                gdk::Key::Tab | gdk::Key::ISO_Left_Tab | gdk::Key::KP_Tab
            ) && state.borrow().selection.state() == selection::State::Selected
            {
                if let Some(inner) = weak_keys.upgrade()
                    && let Some(view) = inner.views.borrow().get(index)
                    && let Some(button) = view.chrome.first_button()
                    && !GtkWindowExt::focus(&view.window)
                        .is_some_and(|f| f.is_ancestor(&view.chrome.layer))
                {
                    button.grab_focus();
                    return glib::Propagation::Stop;
                }
                return glib::Propagation::Proceed;
            }
            let Some(key) = key(keyval) else {
                return glib::Propagation::Proceed;
            };
            let m = modifiers(mods);
            // Session toggles that are not part of the selection (OV-25).
            if !m.ctrl && key == Key::Char('z') {
                let mut st = state.borrow_mut();
                st.magnifier_on = !st.magnifier_on;
                drop(st);
                redraw();
                return glib::Propagation::Stop;
            }
            if !m.ctrl && key == Key::Char('g') {
                let mut st = state.borrow_mut();
                st.guides_on = !st.guides_on;
                drop(st);
                redraw();
                return glib::Propagation::Stop;
            }
            // C copies the colour under the magnifier, Shift+C as rgb()
            // (CF-09).
            if !m.ctrl && key == Key::Char('c') {
                let target = {
                    let st = state.borrow();
                    st.pointer.filter(|_| st.loupe_visible())
                };
                if let (Some(p), Some(inner)) = (target, weak_keys.upgrade())
                    && let Some(text) = colour_text(&inner, index, p, m.shift)
                {
                    if let Some(view) = inner.views.borrow().get(index) {
                        let set = crate::platform::clipboard::writer(Some(&view.window))
                            .set_text(text.clone());
                        glib::spawn_future_local(async move {
                            if let Err(e) = set.await {
                                log::warn!("colour not copied: {}", e.detail());
                            }
                        });
                    }
                    log::info!("copied the colour {text}");
                    state.borrow_mut().copied_colour = Some(text);
                    redraw();
                    return glib::Propagation::Stop;
                }
            }
            let out = state.borrow_mut().selection.key_press(key, m);
            let used = out != Outcome::Ignored;
            handle(out);
            if used {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    {
        let state = Rc::clone(state);
        let redraw = Rc::clone(&redraw);
        keys.connect_key_released(move |_, keyval, _, _| {
            if matches!(keyval, gdk::Key::Shift_L | gdk::Key::Shift_R) {
                state.borrow_mut().shift_held = false;
                redraw();
            } else if let Some(key) = key(keyval) {
                state.borrow_mut().selection.key_release(key);
            }
        });
    }
    window.add_controller(keys);
}

/// Whether `p` is over the view's toolbar, menu or other interactive chrome.
fn over_chrome(
    weak: &Weak<Inner>,
    index: usize,
    gesture: &impl IsA<gtk::EventController>,
    p: Point,
) -> bool {
    let Some(root) = gesture.widget().and_downcast::<gtk::Overlay>() else {
        return false;
    };
    weak.upgrade()
        .and_then(|inner| {
            inner
                .views
                .try_borrow()
                .ok()?
                .get(index)
                .map(|v| v.chrome.contains(&root, p))
        })
        .unwrap_or(false)
}

/// Handles a click in the toolbar or the More menu.
fn chrome_action(
    inner: &Rc<Inner>,
    index: usize,
    state: &Rc<RefCell<ViewState>>,
    action: ChromeAction,
) {
    match action {
        ChromeAction::Copy => run(inner, index, Action::Copy),
        ChromeAction::Save => run(inner, index, Action::Save),
        ChromeAction::Annotate => run(inner, index, Action::Annotate),
        ChromeAction::SaveAndCopy => run(inner, index, Action::SaveAndCopy),
        ChromeAction::SaveAndCopyPath => run(inner, index, Action::SaveAndCopyPath),
        ChromeAction::SaveAs => run(inner, index, Action::SaveAs),
        ChromeAction::Preset(i) => run(inner, index, Action::Preset(i)),
        ChromeAction::CopyText => run(inner, index, Action::CopyText),
        ChromeAction::Cancel => finish(inner, Event::Cancelled),
        ChromeAction::Preferences => finish(inner, Event::Preferences),
        ChromeAction::ToggleMenu => {
            let mut st = state.borrow_mut();
            st.menu_open = !st.menu_open;
            drop(st);
            refresh(inner, index);
        }
        ChromeAction::FullScreen => {
            let mut st = state.borrow_mut();
            st.menu_open = false;
            st.selection.key_press(Key::Char('f'), Modifiers::NONE);
            st.settle();
            drop(st);
            refresh(inner, index);
        }
    }
}

/// Announces the selection's size and place 400 ms after the last change,
/// so screen readers hear it once per drag or key repeat (OV-23).
fn schedule_announcement(inner: &Rc<Inner>, index: usize) {
    let Ok(views) = inner.views.try_borrow() else {
        return;
    };
    let Some(view) = views.get(index) else {
        return;
    };
    if let Some(old) = view.announce.take() {
        old.remove();
    }
    let weak = Rc::downgrade(inner);
    let id = glib::timeout_add_local_once(Duration::from_millis(400), move || {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let Ok(views) = inner.views.try_borrow() else {
            return;
        };
        let Some(view) = views.get(index) else {
            return;
        };
        view.announce.take();
        let Ok(state) = view.state.try_borrow() else {
            return;
        };
        let message = match (state.selection.state(), state.selection.rect()) {
            (selection::State::Selected, Some(r)) => {
                let m = &view.scene.monitor.logical;
                match inner.map.crop(r.translate(m.x, m.y)) {
                    Some(c) => format!("Selection {} by {} at {}, {}", c.w, c.h, c.x, c.y),
                    None => return,
                }
            }
            (selection::State::Ready, _) => "No selection".to_owned(),
            _ => return,
        };
        view.canvas
            .announce(&message, gtk::AccessibleAnnouncementPriority::Medium);
    });
    view.announce.replace(Some(id));
}

/// Fades the toolbar in when a selection is made: opacity and a 6 px rise
/// over 200 ms, opacity only over 100 ms with reduced motion (OV-24).
fn reveal_toolbar(inner: &Rc<Inner>, index: usize) {
    let views = inner.views.borrow();
    let Some(view) = views.get(index) else {
        return;
    };
    let toolbar = view.chrome.toolbar().clone();
    let shown = view.state.borrow().selection.state() == selection::State::Selected;
    let was = view.toolbar_shown.replace(shown);
    if !shown || was {
        return;
    }
    let reduced = crate::ui::motion::reduced(&toolbar);
    let duration = crate::ui::motion::duration(&toolbar, 200, 100);
    if duration == 0 {
        toolbar.set_opacity(1.0);
        return;
    }
    toolbar.set_opacity(0.0);
    let target = {
        let toolbar = toolbar.clone();
        adw::CallbackAnimationTarget::new(move |t| {
            toolbar.set_opacity(t);
            if !reduced {
                toolbar.set_margin_top(((1.0 - t) * 6.0).round() as i32);
            }
        })
    };
    let animation = adw::TimedAnimation::new(&toolbar, 0.0, 1.0, duration, target);
    animation.set_easing(adw::Easing::EaseOutCubic);
    animation.play();
}

/// Flashes the selection, then reports the action with the selected
/// pixels and closes the overlay (OV-26).
fn run(inner: &Rc<Inner>, index: usize, action: Action) {
    if inner.finishing.replace(true) {
        return;
    }
    let (global, crop, window, canvas, state, connector) = {
        let views = inner.views.borrow();
        let Some(view) = views.get(index) else {
            return;
        };
        let Some(r) = view.state.borrow().selection.rect() else {
            inner.finishing.set(false);
            return;
        };
        let m = &view.scene.monitor.logical;
        let global = r.translate(m.x, m.y);
        (
            global,
            inner.map.crop(global),
            view.window.clone(),
            view.canvas.clone(),
            Rc::clone(&view.state),
            view.scene.monitor.connector.clone(),
        )
    };
    let image = crop.and_then(|c| selected_pixels(inner, c));
    let event = Event::Run {
        action,
        selection: global,
        connector,
        image,
        scale: inner.map.scale(),
        window,
    };
    let duration = crate::ui::motion::duration(&canvas, 120, 0);
    if duration == 0 {
        finish(inner, event);
        return;
    }
    state.borrow_mut().flash = 1.0;
    let target = {
        let state = Rc::clone(&state);
        let canvas = canvas.downgrade();
        adw::CallbackAnimationTarget::new(move |v| {
            if let Ok(mut st) = state.try_borrow_mut() {
                st.flash = v;
            }
            if let Some(canvas) = canvas.upgrade() {
                canvas.queue_draw();
            }
        })
    };
    let animation = adw::TimedAnimation::new(&canvas, 1.0, 0.0, duration, target);
    let weak = Rc::downgrade(inner);
    let event = RefCell::new(Some(event));
    animation.connect_done(move |_| {
        if let (Some(inner), Some(event)) = (weak.upgrade(), event.take()) {
            finish(&inner, event);
        }
    });
    animation.play();
}

/// The pixels of `crop` as a texture of their own.
/// The frame's colour at `p` on monitor `index`, as `#RRGGBB` or, with
/// `rgb`, as `rgb(r, g, b)`.
fn colour_text(inner: &Rc<Inner>, index: usize, p: Point, rgb: bool) -> Option<String> {
    let origin = inner.views.borrow().get(index)?.scene.monitor.logical;
    let (x, y) = inner.map.pixel_at(p.offset(origin.x, origin.y))?;
    if inner.pixels.borrow().is_none() {
        let image = crate::save::download(&inner.frame).ok()?;
        inner.pixels.replace(Some(image));
    }
    let c = inner.pixels.borrow().as_ref()?.pixel(x, y);
    Some(if rgb {
        format!("rgb({}, {}, {})", c.r, c.g, c.b)
    } else {
        format!("#{:02X}{:02X}{:02X}", c.r, c.g, c.b)
    })
}

fn selected_pixels(inner: &Rc<Inner>, crop: PixelRect) -> Option<gdk::Texture> {
    if inner.pixels.borrow().is_none() {
        // The background download has not finished; do it now.
        let image = crate::save::download(&inner.frame).ok()?;
        inner.pixels.replace(Some(image));
    }
    let pixels = inner.pixels.borrow();
    let part = pixels.as_ref()?.crop(crop)?;
    let (w, h, stride) = (part.width() as i32, part.height() as i32, part.stride());
    let bytes = glib::Bytes::from_owned(part.into_data());
    Some(gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &bytes, stride).upcast())
}

/// Cross-fades the shade towards its target over 150 ms (instant with
/// animations off or reduced motion).
fn animate_shade(canvas: &Canvas, state: &Rc<RefCell<ViewState>>) {
    let (from, to) = {
        let st = state.borrow();
        (st.shade, st.shade_target())
    };
    if (from - to).abs() < f64::EPSILON {
        return;
    }
    let duration = crate::ui::motion::duration(canvas, 150, 0);
    if duration == 0 {
        state.borrow_mut().shade = to;
        return;
    }
    let target = {
        let state = Rc::clone(state);
        let canvas = canvas.downgrade();
        adw::CallbackAnimationTarget::new(move |value| {
            if let Ok(mut st) = state.try_borrow_mut() {
                st.shade = value;
            }
            if let Some(canvas) = canvas.upgrade() {
                canvas.queue_draw();
            }
        })
    };
    let animation = adw::TimedAnimation::new(canvas, from, to, duration, target);
    animation.set_easing(adw::Easing::EaseOutCubic);
    animation.play();
}

fn modifiers(state: gdk::ModifierType) -> Modifiers {
    Modifiers {
        shift: state.contains(gdk::ModifierType::SHIFT_MASK),
        ctrl: state.contains(gdk::ModifierType::CONTROL_MASK),
    }
}

fn key(keyval: gdk::Key) -> Option<Key> {
    Some(match keyval {
        gdk::Key::Escape => Key::Escape,
        gdk::Key::Return | gdk::Key::KP_Enter | gdk::Key::ISO_Enter => Key::Enter,
        gdk::Key::Delete | gdk::Key::KP_Delete => Key::Delete,
        gdk::Key::BackSpace => Key::Backspace,
        gdk::Key::space => Key::Space,
        gdk::Key::Left | gdk::Key::KP_Left => Key::Left,
        gdk::Key::Right | gdk::Key::KP_Right => Key::Right,
        gdk::Key::Up | gdk::Key::KP_Up => Key::Up,
        gdk::Key::Down | gdk::Key::KP_Down => Key::Down,
        other => Key::Char(other.to_lower().to_unicode()?),
    })
}

/// Reports the event while the windows are still open, then closes them.
fn finish(inner: &Rc<Inner>, event: Event) {
    if inner.closed.get() {
        return;
    }
    (inner.on_event)(event);
    close_windows(inner);
}

fn close_windows(inner: &Rc<Inner>) {
    inner.closed.set(true);
    // Take the views out first: destroying a window emits pointer and focus
    // signals whose handlers look the views up again.
    let views = std::mem::take(&mut *inner.views.borrow_mut());
    for view in views {
        view.window.destroy();
    }
}
