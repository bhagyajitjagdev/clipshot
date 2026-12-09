//! The capture overlay (OV-01 to OV-27): one fullscreen window per monitor
//! showing that monitor's slice of the frozen frame, with the selection and
//! its chrome drawn on top.

pub mod canvas;
pub mod fixture;

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};
use std::time::Duration;

use clipshot_core::geometry::{GeometryError, ImageMap, Monitor, PixelRect, Point, Rect};
use clipshot_core::selection::{self, Button, Key, Modifiers, Outcome, Selection};
use gtk::prelude::*;
use gtk::{gdk, glib, graphene, gsk};

use canvas::Canvas;

/// What the overlay reports to its owner.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// Closed without capturing.
    Cancelled,
    /// Run an action on a selection: in global logical coordinates, and as
    /// the pixels of the frame to crop.
    Run {
        action: selection::Action,
        selection: Rect,
        crop: Option<PixelRect>,
    },
}

#[derive(Clone, Default)]
pub struct Options {
    /// The activation token of the shortcut press, so the overlay gets focus.
    pub activation_token: Option<String>,
    /// Start with the whole monitor selected (OV-17).
    pub full_screen: bool,
    /// The application the windows belong to.
    pub app: Option<gtk::Application>,
}

/// What one monitor's window shows.
struct View {
    monitor: Monitor,
    window: gtk::Window,
    canvas: Canvas,
    state: Rc<RefCell<ViewState>>,
}

pub struct ViewState {
    pub selection: Selection,
    pub pointer: Option<Point>,
}

struct Inner {
    frame: gdk::Texture,
    map: ImageMap,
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

    /// Replaces the first monitor's selection state, for UI dumps.
    pub fn with_first_state(&self, f: impl FnOnce(&mut ViewState)) {
        if let Some(view) = self.inner.views.borrow().first() {
            f(&mut view.state.borrow_mut());
            view.canvas.queue_draw();
        }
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
    let mut selection = Selection::new(bounds);
    if options.full_screen {
        selection = Selection::new_full(bounds);
    }
    let state = Rc::new(RefCell::new(ViewState {
        selection,
        pointer: None,
    }));

    // Where the whole frame lies relative to this monitor, in logical pixels.
    let layout = inner.map.layout();
    let frame_bounds = graphene::Rect::new(
        (layout.x - monitor.logical.x) as f32,
        (layout.y - monitor.logical.y) as f32,
        layout.w as f32,
        layout.h as f32,
    );
    let painter = {
        let frame = inner.frame.clone();
        let state = Rc::clone(&state);
        Box::new(move |s: &gtk::Snapshot, w: f32, h: f32| {
            paint(s, &frame, frame_bounds, &state.borrow(), w, h);
        })
    };
    let canvas = Canvas::new(painter);
    canvas.set_cursor_from_name(Some("crosshair"));

    let root = gtk::Overlay::new();
    root.set_child(Some(&canvas));
    let window = gtk::Window::builder()
        .decorated(false)
        .title("Clipshot")
        .child(&root)
        .build();
    if let Some(app) = &options.app {
        window.set_application(Some(app));
    }
    install_input(inner, index, &window, &root, &canvas, &state);
    window.fullscreen_on_monitor(&gdk_monitor);
    View {
        monitor,
        window,
        canvas,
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
        move |outcome: Outcome| {
            let Some(inner) = weak.upgrade() else {
                return;
            };
            match outcome {
                Outcome::Ignored => {}
                Outcome::Changed => canvas.queue_draw(),
                Outcome::Cancelled => finish(&inner, Event::Cancelled),
                Outcome::Run(action) => {
                    let views = inner.views.borrow();
                    let Some(view) = views.get(index) else {
                        return;
                    };
                    let Some(r) = view.state.borrow().selection.rect() else {
                        return;
                    };
                    let global = r.translate(view.monitor.logical.x, view.monitor.logical.y);
                    drop(views);
                    let crop = inner.map.crop(global);
                    finish(
                        &inner,
                        Event::Run {
                            action,
                            selection: global,
                            crop,
                        },
                    );
                }
            }
        }
    };
    let handle = Rc::new(handle);

    // Primary button: press, drag, release.
    let drag = gtk::GestureDrag::new();
    drag.set_button(gdk::BUTTON_PRIMARY);
    {
        let state = Rc::clone(state);
        let handle = Rc::clone(&handle);
        drag.connect_drag_begin(move |g, x, y| {
            let mods = modifiers(g.current_event_state());
            let out =
                state
                    .borrow_mut()
                    .selection
                    .press(Point::new(x, y), Button::Primary, mods, None);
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

    // Hover: pointer position for guides and the magnifier.
    let motion = gtk::EventControllerMotion::new();
    {
        let state = Rc::clone(state);
        let canvas = canvas.clone();
        motion.connect_motion(move |_, x, y| {
            state.borrow_mut().pointer = Some(Point::new(x, y));
            canvas.queue_draw();
        });
    }
    {
        let state = Rc::clone(state);
        let canvas = canvas.clone();
        motion.connect_leave(move |_| {
            state.borrow_mut().pointer = None;
            canvas.queue_draw();
        });
    }
    root.add_controller(motion);

    // Keys go to the focused window.
    let keys = gtk::EventControllerKey::new();
    {
        let state = Rc::clone(state);
        let handle = Rc::clone(&handle);
        keys.connect_key_pressed(move |_, keyval, _, mods| {
            let Some(key) = key(keyval) else {
                return glib::Propagation::Proceed;
            };
            let out = state.borrow_mut().selection.key_press(key, modifiers(mods));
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
        keys.connect_key_released(move |_, keyval, _, _| {
            if let Some(key) = key(keyval) {
                state.borrow_mut().selection.key_release(key);
            }
        });
    }
    window.add_controller(keys);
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

const SHADE_READY: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.2);
const SHADE_OUTSIDE: gdk::RGBA = gdk::RGBA::new(0.0, 0.0, 0.0, 0.5);

/// Draws one monitor's view: its slice of the frame, then the shade.
fn paint(
    s: &gtk::Snapshot,
    frame: &gdk::Texture,
    frame_bounds: graphene::Rect,
    state: &ViewState,
    w: f32,
    h: f32,
) {
    let all = graphene::Rect::new(0.0, 0.0, w, h);
    s.push_clip(&all);
    // Nearest-neighbour, so on a monitor at the image scale each image pixel
    // lands on one device pixel (C1, C2).
    s.append_scaled_texture(frame, gsk::ScalingFilter::Nearest, &frame_bounds);
    match state
        .selection
        .rect()
        .filter(|_| state.selection.state() != selection::State::Ready)
    {
        None => s.append_color(&SHADE_READY, &all),
        Some(r) => {
            let (x0, y0, x1, y1) = (r.x as f32, r.y as f32, r.right() as f32, r.bottom() as f32);
            for band in [
                graphene::Rect::new(0.0, 0.0, w, y0),
                graphene::Rect::new(0.0, y1, w, h - y1),
                graphene::Rect::new(0.0, y0, x0, y1 - y0),
                graphene::Rect::new(x1, y0, w - x1, y1 - y0),
            ] {
                if band.width() > 0.0 && band.height() > 0.0 {
                    s.append_color(&SHADE_OUTSIDE, &band);
                }
            }
        }
    }
    s.pop();
}
