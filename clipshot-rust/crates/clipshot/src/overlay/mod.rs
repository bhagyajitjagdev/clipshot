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
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Closed without capturing.
    Cancelled,
    /// Closed to open Preferences.
    Preferences,
    /// Run an action on a selection: in global logical coordinates, and as
    /// the pixels of the frame to crop.
    Run {
        action: Action,
        selection: Rect,
        crop: Option<PixelRect>,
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
        }
    }
}

/// What one monitor's window shows.
struct View {
    window: gtk::Window,
    canvas: Canvas,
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

/// Redraws every view and moves its chrome.
fn refresh_all(inner: &Rc<Inner>) {
    let pixels = inner.pixels.borrow();
    for view in inner.views.borrow().iter() {
        view.chrome
            .update(&view.scene, &view.state.borrow(), pixels.as_ref());
        view.canvas.queue_draw();
    }
}

fn refresh(inner: &Rc<Inner>, index: usize) {
    let pixels = inner.pixels.borrow();
    if let Some(view) = inner.views.borrow().get(index) {
        view.chrome
            .update(&view.scene, &view.state.borrow(), pixels.as_ref());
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
    let selection = if options.full_screen {
        Selection::new_full(bounds)
    } else {
        Selection::new(bounds)
    };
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
            paint::paint(s, &scene, &state.borrow(), w, h);
        })
    };
    let canvas = Canvas::new(painter);
    canvas.set_cursor_from_name(Some("crosshair"));

    let on_action: Rc<dyn Fn(ChromeAction)> = {
        let weak = Rc::downgrade(inner);
        let state = Rc::clone(&state);
        Rc::new(move |action| {
            if let Some(inner) = weak.upgrade() {
                chrome_action(&inner, index, &state, action);
            }
        })
    };
    let chrome = Chrome::new(options.default_action, on_action);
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
    install_input(inner, index, &window, &root, &canvas, &state);
    // Widgets measure correctly only once styled, so place the chrome again
    // when the window is shown.
    {
        let weak = Rc::downgrade(inner);
        window.connect_map(move |_| {
            if let Some(inner) = weak.upgrade() {
                refresh(&inner, index);
            }
        });
    }
    window.fullscreen_on_monitor(&gdk_monitor);
    View {
        window,
        canvas,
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
) {
    let weak: Weak<Inner> = Rc::downgrade(inner);
    let handle = {
        let weak = weak.clone();
        let canvas = canvas.clone();
        let state = Rc::clone(state);
        move |outcome: Outcome| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            match outcome {
                Outcome::Ignored => {}
                Outcome::Changed => {
                    animate_shade(&canvas, &state);
                    refresh(&inner, index);
                    reveal_toolbar(&inner, index);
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
        drag.connect_drag_begin(move |g, x, y| {
            let mods = modifiers(g.current_event_state());
            let mut st = state.borrow_mut();
            // A press anywhere outside the menu closes it.
            st.menu_open = false;
            let out = st
                .selection
                .press(Point::new(x, y), Button::Primary, mods, None);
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
        drag.connect_drag_end(move |g, dx, dy| {
            let Some((x, y)) = g.start_point() else {
                return;
            };
            let mods = modifiers(g.current_event_state());
            let out = state
                .borrow_mut()
                .selection
                .release(Point::new(x + dx, y + dy), mods);
            handle(out);
        });
    }
    root.add_controller(drag);

    // Secondary button: cancel a drag, clear, then cancel the capture.
    let click = gtk::GestureClick::new();
    click.set_button(gdk::BUTTON_SECONDARY);
    {
        let state = Rc::clone(state);
        let handle = Rc::clone(&handle);
        click.connect_pressed(move |_, _, x, y| {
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
        let canvas = canvas.clone();
        let redraw = Rc::clone(&redraw);
        let weak = weak.clone();
        let root = root.clone();
        motion.connect_motion(move |c, x, y| {
            let p = Point::new(x, y);
            let over = weak
                .upgrade()
                .and_then(|inner| {
                    inner
                        .views
                        .borrow()
                        .get(index)
                        .map(|v| v.chrome.contains(&root, p))
                })
                .unwrap_or(false);
            let mut st = state.borrow_mut();
            st.pointer = Some(p);
            st.over_chrome = over;
            st.shift_held = c
                .current_event_state()
                .contains(gdk::ModifierType::SHIFT_MASK);
            let zone = st.selection.zone_at(p);
            drop(st);
            canvas.set_cursor_from_name(Some(zone.cursor_name()));
            redraw();
        });
    }
    {
        let state = Rc::clone(state);
        let redraw = Rc::clone(&redraw);
        motion.connect_leave(move |_| {
            state.borrow_mut().pointer = None;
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

/// Reports an action on the view's selection and closes the overlay.
fn run(inner: &Rc<Inner>, index: usize, action: Action) {
    let (global, crop) = {
        let views = inner.views.borrow();
        let Some(view) = views.get(index) else {
            return;
        };
        let Some(r) = view.state.borrow().selection.rect() else {
            return;
        };
        let m = &view.scene.monitor.logical;
        let global = r.translate(m.x, m.y);
        (global, inner.map.crop(global))
    };
    finish(
        inner,
        Event::Run {
            action,
            selection: global,
            crop,
        },
    );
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
        let canvas = canvas.clone();
        adw::CallbackAnimationTarget::new(move |value| {
            state.borrow_mut().shade = value;
            canvas.queue_draw();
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

fn finish(inner: &Rc<Inner>, event: Event) {
    if inner.closed.replace(true) {
        return;
    }
    close_windows(inner);
    (inner.on_event)(event);
}

fn close_windows(inner: &Rc<Inner>) {
    inner.closed.set(true);
    for view in inner.views.borrow_mut().drain(..) {
        view.window.destroy();
    }
}
