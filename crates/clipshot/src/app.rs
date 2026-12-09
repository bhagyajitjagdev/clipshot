//! The resident application: one process per application ID, started by
//! D-Bus activation and kept running until Quit (R1, R2, T4, F-01, F-07).
//!
//! libadwaita is initialised once, in startup, and every window and dialog
//! belongs to this process.

use std::cell::RefCell;
use std::rc::Rc;

use adw::prelude::*;
use gtk::{gio, glib};

use crate::platform::capture::{self, Capturer, Frame};
use crate::platform::notify;
use crate::settings::Settings;
use crate::{cli, config, flow, platform};

/// Application actions, reachable as `app.<name>` and through
/// `gapplication action <id> <name>`.
pub mod action {
    pub const CAPTURE_REGION: &str = "capture-region";
    pub const CAPTURE_SCREEN: &str = "capture-screen";
    pub const CAPTURE_DELAY: &str = "capture-delay";
    pub const SHOW_HISTORY: &str = "show-history";
    pub const PREFERENCES: &str = "preferences";
    pub const SHORTCUTS: &str = "shortcuts";
    pub const ABOUT: &str = "about";
    pub const OPEN_FOLDER: &str = "open-folder";
    pub const QUIT: &str = "quit";
    // Targets of notification buttons.
    pub const OPEN_FILE: &str = "open-file";
    pub const SHOW_IN_FILES: &str = "show-in-files";
    pub const ANNOTATE_FILE: &str = "annotate-file";
    pub const ANNOTATE_LAST: &str = "annotate-last";
    pub const SAVE_LAST: &str = "save-last";
    pub const CANCEL_DELAY: &str = "cancel-delay";
    /// Sends a sample notification; for `--self-test notify`.
    pub const SAMPLE_NOTIFICATION: &str = "sample-notification";
}

/// Oldest toolkit versions the app supports (F-02). The Cargo features
/// `v4_20` and `v1_8` keep newer API out of the build; this check gives a
/// readable message instead of a crash when the installed libraries are older.
const MIN_GTK: (u32, u32) = (4, 20);
const MIN_ADW: (u32, u32) = (1, 8);

/// State shared by the action handlers for the life of the process.
pub struct Shared {
    app: glib::WeakRef<adw::Application>,
    hold: RefCell<Option<gio::ApplicationHoldGuard>>,
    capturer: Rc<dyn Capturer>,
    settings: Settings,
    /// The latest capture, kept for the notification's buttons.
    last_frame: RefCell<Option<Rc<Frame>>>,
    /// A capture is in progress; further requests are ignored until it ends.
    capturing: std::cell::Cell<bool>,
    /// The open overlay, kept alive until it reports back.
    overlay: RefCell<Option<crate::overlay::Overlay>>,
    /// A delayed capture waiting to start (CF-06).
    pending_delay: RefCell<Option<glib::SourceId>>,
    /// Activation token from the last shortcut press; the window opened in
    /// response presents with it to get focus (taken by the overlay).
    activation_token: RefCell<Option<String>>,
    /// Scale of the latest capture (image pixels per logical pixel).
    last_scale: std::cell::Cell<f64>,
    /// Open editors, kept alive until their windows close.
    editors: RefCell<Vec<crate::editor::Editor>>,
    /// The tool styles of the last editor closed (E-07).
    editor_styles: RefCell<Option<clipshot_core::editing::ToolStyles>>,
    /// Global shortcut keys as GNOME bound them: action, accelerator.
    shortcut_keys: RefCell<Vec<(String, Option<String>)>>,
    /// The history window, while open.
    history: RefCell<Option<crate::history::History>>,
    /// A window hidden for a capture, shown again when the capture ends.
    reshow: RefCell<Option<glib::WeakRef<gtk::Window>>>,
    /// The tray icon, while shown (TR-01).
    tray: RefCell<Option<ksni::Handle<platform::tray::Tray>>>,
}

impl Shared {
    pub fn app(&self) -> Option<adw::Application> {
        self.app.upgrade()
    }

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn set_activation_token(&self, token: Option<String>) {
        self.activation_token.replace(token);
    }

    /// The token for the window about to open, used once.
    pub fn take_activation_token(&self) -> Option<String> {
        self.activation_token.take()
    }

    pub fn editor_styles(&self) -> Option<clipshot_core::editing::ToolStyles> {
        self.editor_styles.borrow().clone()
    }

    pub fn set_editor_styles(&self, styles: clipshot_core::editing::ToolStyles) {
        self.editor_styles.replace(Some(styles));
    }

    /// Lets go of an editor whose window is closing.
    pub fn forget_editor(&self, inner: &crate::editor::Inner) {
        let ptr: *const crate::editor::Inner = inner;
        let gone: Vec<crate::editor::Editor> = {
            let mut editors = self.editors.borrow_mut();
            let (gone, keep) = std::mem::take(&mut *editors)
                .into_iter()
                .partition(|e| e.is(ptr));
            *editors = keep;
            gone
        };
        // Dropped after the close handler has returned.
        glib::idle_add_local_once(move || drop(gone));
    }

    pub fn set_shortcut_keys(self: &Rc<Self>, keys: Vec<(String, Option<String>)>) {
        self.shortcut_keys.replace(keys);
        // The tray menu shows the keys.
        platform::tray::sync(self);
    }

    pub fn tray_handle(&self) -> Option<ksni::Handle<platform::tray::Tray>> {
        self.tray.borrow().clone()
    }

    pub fn set_tray_handle(&self, handle: Option<ksni::Handle<platform::tray::Tray>>) {
        self.tray.replace(handle);
    }

    /// The keys of a global shortcut, as an accelerator.
    pub fn shortcut_accel(&self, action: &str) -> Option<String> {
        self.shortcut_keys
            .borrow()
            .iter()
            .find(|(id, _)| id == action)
            .and_then(|(_, k)| k.clone())
    }

    /// The capturer, for the first-run page's test capture.
    pub fn capturer(&self) -> Rc<dyn Capturer> {
        Rc::clone(&self.capturer)
    }

    /// Hides `window` and starts a capture; the window comes back when the
    /// capture ends, however it ends.
    pub fn capture_hiding(&self, window: &gtk::Window, action: &'static str) {
        window.set_visible(false);
        self.reshow.replace(Some(window.downgrade()));
        let app = self.app.clone();
        // Give the compositor a moment to take the window off screen.
        glib::timeout_add_local_once(std::time::Duration::from_millis(250), move || {
            if let Some(app) = app.upgrade() {
                app.activate_action(action, None);
            }
        });
    }

    fn show_hidden_window(&self) {
        if let Some(window) = self.reshow.take().and_then(|w| w.upgrade()) {
            window.present();
        }
    }

    pub fn history_window(&self) -> Option<crate::history::History> {
        self.history.borrow().clone()
    }

    pub fn set_history_window(&self, history: Option<crate::history::History>) {
        self.history.replace(history);
    }

    pub fn forget_history(&self) {
        let gone = self.history.take();
        glib::idle_add_local_once(move || drop(gone));
    }

    /// Makes `texture` the latest capture, for the notification buttons.
    pub fn set_last_image(&self, texture: gtk::gdk::Texture, scale: f64) {
        self.last_frame.replace(Some(Rc::new(Frame {
            texture,
            elapsed: std::time::Duration::ZERO,
        })));
        self.last_scale.set(scale);
    }

    /// Opens the editor on an image.
    pub fn open_editor(self: &Rc<Self>, input: crate::editor::Input) {
        if let Some(editor) = crate::editor::Editor::open(self, input) {
            self.editors.borrow_mut().push(editor);
        }
    }
}

pub fn run(args: &[std::ffi::OsString]) -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(config::APP_ID)
        .build();
    cli::add_help_entries(&app);
    app.connect_startup(startup);
    // The launcher icon opens the history window (TR-02).
    app.connect_activate(|app| {
        app.activate_action(action::SHOW_HISTORY, None);
    });
    let args: Vec<String> = args
        .iter()
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    app.run_with_args(&args)
}

fn startup(app: &adw::Application) {
    // libadwaita can only report its version once GTK is initialised, which
    // has happened by the time this handler runs.
    if let Some(message) = toolkit_too_old() {
        log::info!("{message}");
        std::process::exit(1);
    }
    if let Some(display) = gtk::gdk::Display::default() {
        crate::ui::init(&display);
        let missing = crate::ui::missing_icons(&display);
        if !missing.is_empty() {
            log::warn!("icons not found: {}", missing.join(", "));
        }
    }
    let shared = Rc::new(Shared {
        app: app.downgrade(),
        // One resident process (R1): stay running with no window open.
        hold: RefCell::new(Some(app.hold())),
        capturer: capture::capturer(),
        settings: Settings::new(),
        last_frame: RefCell::new(None),
        activation_token: RefCell::new(None),
        capturing: std::cell::Cell::new(false),
        overlay: RefCell::new(None),
        pending_delay: RefCell::new(None),
        last_scale: std::cell::Cell::new(1.0),
        editors: RefCell::new(Vec::new()),
        editor_styles: RefCell::new(None),
        shortcut_keys: RefCell::new(Vec::new()),
        history: RefCell::new(None),
        reshow: RefCell::new(None),
        tray: RefCell::new(None),
    });
    shared.settings.import_old_config_once();
    platform::shortcuts::start(&shared);
    install_actions(app, &shared);
    platform::tray::sync(&shared);
    if let Some(gs) = shared.settings.gio() {
        let weak = Rc::downgrade(&shared);
        gs.connect_changed(Some("show-tray-icon"), move |_, _| {
            if let Some(shared) = weak.upgrade() {
                platform::tray::sync(&shared);
            }
        });
    }
}

fn install_actions(app: &adw::Application, shared: &Rc<Shared>) {
    let entry = |name: &'static str, run: fn(&Rc<Shared>)| {
        let shared = Rc::clone(shared);
        gio::ActionEntry::builder(name)
            .activate(move |_: &adw::Application, _, _| run(&shared))
            .build()
    };
    app.add_action_entries([
        entry(action::CAPTURE_REGION, capture_region),
        entry(action::CAPTURE_SCREEN, capture_screen),
        entry(action::CAPTURE_DELAY, |shared| {
            start_delayed(shared, false, 3)
        }),
        entry(action::SHOW_HISTORY, crate::history::History::present),
        entry(action::PREFERENCES, crate::prefs::present),
        entry(action::SHORTCUTS, |shared| {
            crate::prefs::show_all_shortcuts(shared)
        }),
        entry(action::ABOUT, crate::prefs::about),
        entry(action::OPEN_FOLDER, |shared| {
            let folder = shared.settings.save_folder();
            if let Err(e) = std::fs::create_dir_all(&folder) {
                log::warn!("cannot create {}: {e}", folder.display());
            }
            open_uri(gio::File::for_path(&folder).uri().to_string());
        }),
        entry(action::QUIT, quit),
        entry(action::ANNOTATE_LAST, annotate_last),
        entry(action::SAVE_LAST, save_last),
        entry(action::CANCEL_DELAY, cancel_delay),
    ]);
    let with_string = |name: &'static str, run: fn(&Rc<Shared>, String)| {
        let shared = Rc::clone(shared);
        gio::ActionEntry::builder(name)
            .parameter_type(Some(glib::VariantTy::STRING))
            .activate(move |_: &adw::Application, _, param| {
                if let Some(value) = param.and_then(|p| p.get::<String>()) {
                    run(&shared, value);
                }
            })
            .build()
    };
    app.add_action_entries([
        with_string(action::OPEN_FILE, |_, uri| open_uri(uri)),
        with_string(action::SHOW_IN_FILES, |_, uri| show_in_files(uri)),
        with_string(action::ANNOTATE_FILE, annotate_file),
        with_string(action::SAMPLE_NOTIFICATION, |shared, kind| {
            let shared = Rc::clone(shared);
            glib::spawn_future_local(async move {
                if let Some(app) = shared.app()
                    && !notify::sample(&app, &kind).await
                {
                    log::warn!("unknown sample notification {kind:?}");
                }
            });
        }),
    ]);
}

/// Opens a file in its default app (a notification's default action).
fn open_uri(uri: String) {
    glib::spawn_future_local(async move {
        let context = gtk::gdk::Display::default().map(|d| d.app_launch_context());
        if let Err(err) = gio::AppInfo::launch_default_for_uri_future(&uri, context.as_ref()).await
        {
            log::warn!("cannot open {uri}: {err}");
        }
    });
}

/// Shows a file selected in the file manager, or opens its folder when no
/// file manager answers.
fn show_in_files(uri: String) {
    glib::spawn_future_local(async move {
        let shown = match gio::bus_get_future(gio::BusType::Session).await {
            Ok(bus) => bus
                .call_future(
                    Some("org.freedesktop.FileManager1"),
                    "/org/freedesktop/FileManager1",
                    "org.freedesktop.FileManager1",
                    "ShowItems",
                    Some(&(vec![uri.clone()], "").to_variant()),
                    None,
                    gio::DBusCallFlags::NONE,
                    5000,
                )
                .await
                .is_ok(),
            Err(_) => false,
        };
        if !shown && let Some(folder) = gio::File::for_uri(&uri).parent() {
            open_uri(folder.uri().to_string());
        }
    });
}

fn open_overlay(
    shared: &Rc<Shared>,
    frame: Rc<Frame>,
    full_screen: bool,
    windows: Vec<clipshot_core::windows::WindowInfo>,
) {
    let Some(app) = shared.app() else {
        return;
    };
    let monitors = platform::monitors::current_with_gdk();
    let options = crate::overlay::Options {
        activation_token: shared.take_activation_token(),
        full_screen,
        app: Some(app.clone().upcast()),
        magnifier: shared.settings.magnifier(),
        guides: shared.settings.crosshair_guides(),
        default_action: shared.settings.default_action(),
        hints: shared.settings.show_hints(),
        capture_on_release: shared.settings.capture_on_release(),
        ghost: shared
            .settings
            .remember_last_selection()
            .then(|| shared.settings.last_selection())
            .flatten(),
        windows,
        presets: shared
            .settings
            .presets()
            .into_iter()
            .map(|p| p.name)
            .collect(),
    };
    let on_event = {
        let shared = Rc::downgrade(shared);
        let frame = Rc::clone(&frame);
        move |event| {
            if let Some(shared) = shared.upgrade() {
                overlay_finished(&shared, Rc::clone(&frame), event);
            }
        }
    };
    match crate::overlay::Overlay::new(frame.texture.clone(), monitors, options, on_event) {
        Ok(overlay) => {
            overlay.present();
            shared.overlay.replace(Some(overlay));
        }
        Err(err) => {
            log::warn!("cannot open the overlay: {err}");
            shared.show_hidden_window();
            notify::failed(
                &app,
                "Screenshot Failed",
                "The screen layout could not be read.",
            );
        }
    }
}

fn overlay_finished(shared: &Rc<Shared>, frame: Rc<Frame>, event: crate::overlay::Event) {
    // Let go of the overlay once its handler has returned, and bring back
    // a window hidden for the capture.
    let shared_later = Rc::clone(shared);
    glib::idle_add_local_once(move || {
        shared_later.overlay.take();
        shared_later.show_hidden_window();
    });
    match event {
        crate::overlay::Event::Cancelled => log::info!("capture cancelled"),
        crate::overlay::Event::Preferences => {
            if let Some(app) = shared.app() {
                app.activate_action(action::PREFERENCES, None);
            }
        }
        crate::overlay::Event::Run {
            action,
            selection,
            connector,
            image,
            scale,
            window,
        } => {
            shared.last_frame.replace(Some(Rc::clone(&frame)));
            shared.last_scale.set(scale);
            shared.settings.set_last_selection(&connector, selection);
            match image {
                Some(image) => flow::run_overlay(shared, action, image, scale, &window),
                None => {
                    log::warn!("the selection is outside the capture");
                    if let Some(app) = shared.app() {
                        notify::failed(
                            &app,
                            "Screenshot Failed",
                            "The selection is outside the screen.",
                        );
                    }
                }
            }
        }
    }
}

/// Captures and opens the overlay with the whole monitor already selected
/// and the toolbar inside its bottom edge; no timer, no menu (OV-17, C7).
fn capture_screen(shared: &Rc<Shared>) {
    match shared.settings.delay_seconds() {
        0 => start_capture(shared, true),
        n => start_delayed(shared, true, n),
    }
}

/// Captures and opens the overlay to select a region.
fn capture_region(shared: &Rc<Shared>) {
    match shared.settings.delay_seconds() {
        0 => start_capture(shared, false),
        n => start_delayed(shared, false, n),
    }
}

/// Waits `seconds`, showing "Capturing in N Seconds" with Cancel, then
/// captures. The notification is withdrawn shortly before, so its banner
/// is gone from the screen when the capture is taken (CF-06, NT-08).
fn start_delayed(shared: &Rc<Shared>, full_screen: bool, seconds: u32) {
    if shared.pending_delay.borrow().is_some() || shared.overlay.borrow().is_some() {
        log::info!("a capture is already pending; ignoring the request");
        return;
    }
    if let Some(app) = shared.app() {
        notify::countdown(&app, seconds);
    }
    let total = std::time::Duration::from_secs(u64::from(seconds));
    let clear = total.saturating_sub(std::time::Duration::from_millis(600));
    let weak = Rc::downgrade(shared);
    glib::timeout_add_local_once(clear, move || {
        if let Some(shared) = weak.upgrade()
            && shared.pending_delay.borrow().is_some()
            && let Some(app) = shared.app()
        {
            app.withdraw_notification(notify::CAPTURE_ID);
        }
    });
    let weak = Rc::downgrade(shared);
    let id = glib::timeout_add_local_once(total, move || {
        if let Some(shared) = weak.upgrade() {
            shared.pending_delay.take();
            start_capture(&shared, full_screen);
        }
    });
    shared.pending_delay.replace(Some(id));
}

/// The countdown notification's Cancel button.
fn cancel_delay(shared: &Rc<Shared>) {
    if let Some(id) = shared.pending_delay.take() {
        id.remove();
        log::info!("delayed capture cancelled");
    }
    shared.show_hidden_window();
    if let Some(app) = shared.app() {
        app.withdraw_notification(notify::CAPTURE_ID);
    }
}

fn start_capture(shared: &Rc<Shared>, full_screen: bool) {
    if shared.overlay.borrow().is_some() {
        log::info!("the overlay is already open; ignoring the request");
        return;
    }
    if shared.capturing.replace(true) {
        log::info!("a capture is already running; ignoring the request");
        return;
    }
    let shared = Rc::clone(shared);
    glib::spawn_future_local(async move {
        // Window positions are read at the same moment as the capture, so
        // the outlines match the picture (CF-18).
        let outlines = shared.settings.outline_windows();
        let windows = async move {
            if outlines {
                platform::windows::list().await
            } else {
                None
            }
        };
        let (result, windows) = futures_util::join!(shared.capturer.capture(), windows);
        shared.capturing.set(false);
        match result {
            Ok(frame) => {
                log::info!(
                    "captured {}x{} in {} ms",
                    frame.texture.width(),
                    frame.texture.height(),
                    frame.elapsed.as_millis()
                );
                let windows = windows.unwrap_or_default();
                if outlines {
                    log::info!("{} windows to outline", windows.len());
                }
                open_overlay(&shared, Rc::new(frame), full_screen, windows);
            }
            Err(err) => {
                log::info!("{}", err.detail());
                shared.show_hidden_window();
                if let Some(app) = shared.app() {
                    notify::failed(&app, "Screenshot Failed", err.sentence());
                }
            }
        }
    });
}

/// Opens the latest capture in the editor (the Copied notification).
fn annotate_last(shared: &Rc<Shared>) {
    let Some(frame) = shared.last_frame.borrow().clone() else {
        log::info!("nothing captured yet to annotate");
        return;
    };
    shared.open_editor(crate::editor::Input {
        texture: frame.texture.clone(),
        pixels: None,
        scale: shared.last_scale.get(),
        title: "Annotate".to_owned(),
    });
}

/// Opens an image file in the editor (W-10, `--edit FILE`).
fn annotate_file(shared: &Rc<Shared>, uri: String) {
    let file = gio::File::for_uri(&uri);
    match gtk::gdk::Texture::from_file(&file) {
        Ok(texture) => {
            let title = file
                .basename()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "Annotate".to_owned());
            shared.open_editor(crate::editor::Input {
                texture,
                pixels: None,
                scale: 1.0,
                title,
            });
        }
        Err(err) => {
            log::warn!("cannot open {uri}: {err}");
            if let Some(app) = shared.app() {
                notify::failed(
                    &app,
                    "Image Not Opened",
                    "The file is not an image Clipshot can read.",
                );
            }
        }
    }
}

/// Saves the latest capture (the Copied notification's Save button).
fn save_last(shared: &Rc<Shared>) {
    let Some(frame) = shared.last_frame.borrow().clone() else {
        return;
    };
    let shared = Rc::clone(shared);
    glib::spawn_future_local(async move {
        flow::save(
            &shared,
            &frame,
            None,
            None,
            clipshot_core::settings::AlsoCopy::Nothing,
        )
        .await;
    });
}

fn quit(shared: &Rc<Shared>) {
    if let Some(tray) = shared.tray.take() {
        // The call starts the shutdown; its future only waits for it.
        drop(tray.shutdown());
    }
    if let Some(overlay) = shared.overlay.take() {
        overlay.close();
    }
    for editor in shared.editors.take() {
        editor.window().destroy();
    }
    shared.hold.borrow_mut().take();
    if let Some(app) = shared.app() {
        app.quit();
    }
}

fn toolkit_too_old() -> Option<String> {
    let gtk_now = (gtk::major_version(), gtk::minor_version());
    let adw_now = (adw::major_version(), adw::minor_version());
    if gtk_now < MIN_GTK {
        return Some(format!(
            "Clipshot needs GTK {}.{} or newer, but {}.{} is installed.",
            MIN_GTK.0, MIN_GTK.1, gtk_now.0, gtk_now.1
        ));
    }
    if adw_now < MIN_ADW {
        return Some(format!(
            "Clipshot needs libadwaita {}.{} or newer, but {}.{} is installed.",
            MIN_ADW.0, MIN_ADW.1, adw_now.0, adw_now.1
        ));
    }
    None
}
