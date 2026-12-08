//! Phase 0 proofs (tasks 0.6 to 0.9). Throwaway code: deleted in task 0.10.
//!
//!   spike capture                         0.6  one non-interactive capture
//!   spike shortcut window                 0.7  bind Super+Shift+U, show a test window per press
//!   spike shortcut direct|transparent     0.9  per press: capture, show the frozen frame
//!   spike shortcut clipboard              0.8  per press: put a test PNG on the clipboard

use std::cell::Cell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use ashpd::desktop::screenshot::Screenshot;
use futures_util::StreamExt;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

const APP_ID: &str = "io.github.bhagyajitjagdev.Clipshot.Devel";

fn log(msg: impl AsRef<str>) {
    println!("[spike {:>8.3}] {}", elapsed(), msg.as_ref());
}

fn elapsed() -> f64 {
    thread_local!(static START: Instant = Instant::now());
    START.with(|s| s.elapsed().as_secs_f64())
}

async fn register() -> Result<(), String> {
    let id = ashpd::AppID::try_from(APP_ID).map_err(|e| format!("bad app id: {e}"))?;
    ashpd::register_host_app(id)
        .await
        .map_err(|e| format!("Registry.Register failed: {e}"))
}

/// One non-interactive portal capture: returns the frame, the call time and
/// the path of the file the portal wrote (already deleted).
async fn capture() -> Result<(gdk::Texture, Duration, PathBuf), String> {
    let t0 = Instant::now();
    let request = Screenshot::request()
        .interactive(false)
        .modal(false)
        .send()
        .await
        .map_err(|e| format!("Screenshot call failed: {e}"))?;
    let response = request
        .response()
        .map_err(|e| format!("Screenshot answered with an error: {e}"))?;
    let t_uri = t0.elapsed();
    // gio::File decodes the percent-escapes in the URI (bug C3).
    let path = gio::File::for_uri(response.uri().as_str())
        .path()
        .ok_or_else(|| format!("not a local file: {}", response.uri().as_str()))?;
    let texture = gdk::Texture::from_filename(&path)
        .map_err(|e| format!("cannot load {}: {e}", path.display()))?;
    let t_pixels = t0.elapsed();
    std::fs::remove_file(&path).map_err(|e| format!("cannot delete {}: {e}", path.display()))?;
    log(format!(
        "portal answered after {:.0} ms, pixels loaded after {:.0} ms",
        t_uri.as_secs_f64() * 1000.0,
        t_pixels.as_secs_f64() * 1000.0
    ));
    Ok((texture, t_pixels, path))
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("capture") => run_capture(),
        Some("capture-now") => {
            let result = glib::MainContext::default().block_on(async {
                register().await?;
                capture().await
            });
            match result {
                Ok((t, _, path)) => {
                    log(format!("frame {}x{}; file deleted: {}", t.width(), t.height(), !path.exists()));
                    glib::ExitCode::SUCCESS
                }
                Err(e) => {
                    log(format!("FAILED: {e}"));
                    glib::ExitCode::FAILURE
                }
            }
        }
        Some("shortcut") => {
            let mode = args.get(2).cloned().unwrap_or_else(|| "window".into());
            if !["window", "direct", "transparent", "clipboard"].contains(&mode.as_str()) {
                eprintln!("unknown mode {mode}");
                return glib::ExitCode::FAILURE;
            }
            run_shortcut(mode)
        }
        _ => {
            eprintln!(
                "usage: spike capture | spike shortcut [window|direct|transparent|clipboard]"
            );
            glib::ExitCode::FAILURE
        }
    }
}

// ───── 0.6 ─────

fn run_capture() -> glib::ExitCode {
    // GNOME shows the screenshot access dialog only for the focused app, so
    // the capture runs from a window of our own when its button is clicked.
    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(|app| {
        let window = gtk::ApplicationWindow::new(app);
        window.set_title(Some("Capture test"));
        window.set_default_size(420, 200);
        let button = gtk::Button::with_label("Capture");
        button.set_margin_top(60);
        button.set_margin_bottom(60);
        button.set_margin_start(60);
        button.set_margin_end(60);
        window.set_child(Some(&button));
        window
            .connect_is_active_notify(|w| log(format!("capture window active: {}", w.is_active())));
        glib::spawn_future_local({
            let button = button.clone();
            async move {
                button.set_sensitive(false);
                match register().await {
                    Ok(()) => log("registered as the Devel ID; click Capture"),
                    Err(e) => log(format!("FAILED: {e}")),
                }
                button.set_sensitive(true);
            }
        });
        button.connect_clicked(|button| {
            let button = button.clone();
            glib::spawn_future_local(async move {
                button.set_sensitive(false);
                log("calling Screenshot (interactive: false)");
                match capture().await {
                    Ok((texture, took, path)) => log(format!(
                        "frame {}x{} in {:.0} ms; portal file {} deleted: {}",
                        texture.width(),
                        texture.height(),
                        took.as_secs_f64() * 1000.0,
                        path.display(),
                        !path.exists()
                    )),
                    Err(e) => log(format!("FAILED: {e}")),
                }
                button.set_sensitive(true);
            });
        });
        window.present();
    });
    app.run_with_args::<&str>(&[])
}

// ───── 0.7, 0.8, 0.9 ─────

fn run_shortcut(mode: String) -> glib::ExitCode {
    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::NON_UNIQUE)
        .build();
    app.connect_activate(move |app| {
        let guard = app.hold();
        let app = app.clone();
        let mode = mode.clone();
        glib::spawn_future_local(async move {
            let _guard = guard;
            if let Err(e) = listen(&app, &mode).await {
                log(format!("FAILED: {e}"));
                app.quit();
            }
        });
    });
    app.run_with_args::<&str>(&[])
}

async fn listen(app: &gtk::Application, mode: &str) -> Result<(), String> {
    register().await?;
    let portal = GlobalShortcuts::new()
        .await
        .map_err(|e| format!("GlobalShortcuts unavailable: {e}"))?;
    log(format!(
        "GlobalShortcuts portal version {}",
        portal.version()
    ));
    let session = portal
        .create_session(Default::default())
        .await
        .map_err(|e| format!("CreateSession failed: {e}"))?;

    let shortcut =
        NewShortcut::new("capture-region", "Capture Region").preferred_trigger("LOGO+SHIFT+u");
    log("BindShortcuts sent (GNOME's dialog appears now if this ID was never bound)");
    let t0 = Instant::now();
    let bound = portal
        .bind_shortcuts(&session, &[shortcut], None, Default::default())
        .await
        .map_err(|e| format!("BindShortcuts failed: {e}"))?
        .response()
        .map_err(|e| format!("BindShortcuts refused: {e}"))?;
    log(format!(
        "BindShortcuts answered after {:.0} ms",
        t0.elapsed().as_secs_f64() * 1000.0
    ));
    for s in bound.shortcuts() {
        log(format!(
            "  bound {:?} ({}) -> {:?}",
            s.id(),
            s.description(),
            s.trigger_description()
        ));
    }

    let mut activated = portal
        .receive_activated()
        .await
        .map_err(|e| format!("cannot subscribe to Activated: {e}"))?;
    log(format!("mode {mode}: press the shortcut now"));
    while let Some(event) = activated.next().await {
        let keys: Vec<&String> = event.options().keys().collect();
        let token = event
            .options()
            .get("activation_token")
            .and_then(|v| <&str>::try_from(&**v).ok())
            .map(str::to_owned);
        log(format!(
            "Activated {:?} at {:?}; option keys {keys:?}; token present: {}",
            event.shortcut_id(),
            event.timestamp(),
            token.is_some()
        ));
        match mode {
            "window" => show_window(app, token, None),
            "direct" | "transparent" => {
                let (texture, _, _) = capture().await?;
                show_window(app, token, Some((texture, mode == "transparent")));
            }
            "clipboard" => clipboard_window(app, token),
            _ => {}
        }
    }
    Ok(())
}

/// Fullscreen window presented with the activation token. Reports whether it
/// became active and whether key presses arrive without a click.
fn show_window(app: &gtk::Application, token: Option<String>, frame: Option<(gdk::Texture, bool)>) {
    let window = gtk::ApplicationWindow::new(app);
    window.set_decorated(false);
    let shown_at = Instant::now();

    let label = gtk::Label::new(Some(
        "Shortcut arrived.\nPress any key without clicking.\nEsc closes this window.",
    ));
    label.add_css_class("title-1");

    match frame {
        None => window.set_child(Some(&label)),
        Some((texture, transparent_first)) => {
            let picture = gtk::Picture::for_paintable(&texture);
            picture.set_content_fit(gtk::ContentFit::Fill);
            picture.set_can_shrink(true);
            if transparent_first {
                // Map with nothing drawn, so a zoom animation has nothing to
                // show, then paint the frame once the window is up.
                let provider = gtk::CssProvider::new();
                provider.load_from_string("window.spike-clear { background: transparent; }");
                gtk::style_context_add_provider_for_display(
                    &WidgetExt::display(&window),
                    &provider,
                    gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
                );
                window.add_css_class("spike-clear");
                window.connect_map(move |w| {
                    log("mapped transparent; frame follows in 300 ms");
                    let w = w.clone();
                    let picture = picture.clone();
                    glib::timeout_add_local_once(Duration::from_millis(300), move || {
                        w.set_child(Some(&picture));
                        w.remove_css_class("spike-clear");
                        log("frame painted");
                    });
                });
            } else {
                window.set_child(Some(&picture));
            }
        }
    }

    window.connect_is_active_notify(move |w| {
        log(format!(
            "window active: {} ({:.0} ms after present)",
            w.is_active(),
            shown_at.elapsed().as_secs_f64() * 1000.0
        ));
    });
    window.connect_map(move |_| {
        log(format!(
            "window mapped {:.0} ms after present",
            shown_at.elapsed().as_secs_f64() * 1000.0
        ));
    });

    let keys = gtk::EventControllerKey::new();
    let clicked = Rc::new(Cell::new(false));
    let click = gtk::GestureClick::new();
    click.connect_pressed({
        let clicked = clicked.clone();
        move |_, _, _, _| clicked.set(true)
    });
    window.add_controller(click);
    keys.connect_key_pressed({
        let window = window.clone();
        move |_, key, _, _| {
            log(format!(
                "key {:?} arrived; clicked before: {}",
                key.name().map(|n| n.to_string()).unwrap_or_default(),
                clicked.get()
            ));
            if key == gdk::Key::Escape {
                window.close();
            }
            glib::Propagation::Stop
        }
    });
    window.add_controller(keys);

    if let Some(token) = token {
        window.set_startup_id(&token);
    } else {
        log("no activation token: presenting without one");
    }
    window.fullscreen();
    window.present();
}

/// Small window that copies a test PNG when it becomes active (or when
/// clicked), then closes; the process keeps running until SIGTERM.
fn clipboard_window(app: &gtk::Application, token: Option<String>) {
    let window = gtk::ApplicationWindow::new(app);
    window.set_default_size(420, 200);
    window.set_title(Some("Clipboard test"));
    let button = gtk::Button::with_label("Press Enter to Copy");
    button.set_margin_top(60);
    button.set_margin_bottom(60);
    button.set_margin_start(60);
    button.set_margin_end(60);
    window.set_child(Some(&button));

    let done = Rc::new(Cell::new(false));
    let copy = {
        let window = window.clone();
        let done = done.clone();
        move || {
            if done.replace(true) {
                return;
            }
            match test_png() {
                Ok(bytes) => {
                    let provider = gdk::ContentProvider::for_bytes(
                        "image/png",
                        &glib::Bytes::from_owned(bytes),
                    );
                    let clipboard = WidgetExt::display(&window).clipboard();
                    match clipboard.set_content(Some(&provider)) {
                        Ok(()) => {
                            log("clipboard set (image/png only); closing the window, process stays")
                        }
                        Err(e) => log(format!("set_content failed: {e}")),
                    }
                }
                Err(e) => log(format!("cannot draw the test image: {e}")),
            }
            let window = window.clone();
            glib::timeout_add_local_once(Duration::from_millis(500), move || window.close());
        }
    };
    // Copy only after an input event, as the overlay will: Mutter ignores a
    // selection whose serial is older than the current one.
    window.connect_is_active_notify(|w| log(format!("clipboard window active: {}", w.is_active())));
    let keys = gtk::EventControllerKey::new();
    keys.connect_key_pressed({
        let copy = copy.clone();
        move |_, key, _, _| {
            log(format!("key {:?}", key.name().map(|n| n.to_string()).unwrap_or_default()));
            if key == gdk::Key::Return || key == gdk::Key::KP_Enter {
                copy();
                return glib::Propagation::Stop;
            }
            glib::Propagation::Proceed
        }
    });
    window.add_controller(keys);
    button.connect_clicked(move |_| copy());
    if let Some(token) = token {
        window.set_startup_id(&token);
    }
    window.present();
}

/// A 400x240 test card: blue gradient, white frame, black and white squares.
fn test_png() -> Result<Vec<u8>, String> {
    use gtk::cairo;
    let surface =
        cairo::ImageSurface::create(cairo::Format::ARgb32, 400, 240).map_err(|e| e.to_string())?;
    {
        let cr = cairo::Context::new(&surface).map_err(|e| e.to_string())?;
        let gradient = cairo::LinearGradient::new(0.0, 0.0, 0.0, 240.0);
        gradient.add_color_stop_rgb(0.0, 0.384, 0.627, 0.918);
        gradient.add_color_stop_rgb(1.0, 0.102, 0.373, 0.706);
        cr.set_source(&gradient).map_err(|e| e.to_string())?;
        cr.paint().map_err(|e| e.to_string())?;
        cr.set_source_rgb(1.0, 1.0, 1.0);
        cr.set_line_width(6.0);
        cr.rectangle(40.0, 40.0, 320.0, 160.0);
        cr.stroke().map_err(|e| e.to_string())?;
        for i in 0..8 {
            let shade = if i % 2 == 0 { 0.0 } else { 1.0 };
            cr.set_source_rgb(shade, shade, shade);
            cr.rectangle(72.0 + f64::from(i) * 32.0, 104.0, 32.0, 32.0);
            cr.fill().map_err(|e| e.to_string())?;
        }
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.take_data().map_err(|e| e.to_string())?;
    let bytes = glib::Bytes::from(&*data);
    let texture = gdk::MemoryTexture::new(
        400,
        240,
        gdk::MemoryFormat::B8g8r8a8Premultiplied,
        &bytes,
        stride,
    );
    Ok(texture.save_to_png_bytes().to_vec())
}
