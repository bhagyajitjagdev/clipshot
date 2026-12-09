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
use crate::platform::{clipboard, notify};
use crate::save;
use crate::{cli, config};

/// Application actions, reachable as `app.<name>` and through
/// `gapplication action <id> <name>`.
pub mod action {
    pub const CAPTURE_REGION: &str = "capture-region";
    pub const CAPTURE_SCREEN: &str = "capture-screen";
    pub const CAPTURE_DELAY: &str = "capture-delay";
    pub const SHOW_HISTORY: &str = "show-history";
    pub const PREFERENCES: &str = "preferences";
    pub const QUIT: &str = "quit";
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
    /// The latest capture, kept for the notification's buttons.
    last_frame: RefCell<Option<Rc<Frame>>>,
}

impl Shared {
    pub fn app(&self) -> Option<adw::Application> {
        self.app.upgrade()
    }
}

pub fn run() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(config::APP_ID)
        .build();
    cli::add_help_entries(&app);
    app.connect_startup(startup);
    // The launcher icon opens the history window (TR-02).
    app.connect_activate(|app| {
        app.activate_action(action::SHOW_HISTORY, None);
    });
    app.run()
}

fn startup(app: &adw::Application) {
    // libadwaita can only report its version once GTK is initialised, which
    // has happened by the time this handler runs.
    if let Some(message) = toolkit_too_old() {
        eprintln!("{message}");
        std::process::exit(1);
    }
    let shared = Rc::new(Shared {
        app: app.downgrade(),
        // One resident process (R1): stay running with no window open.
        hold: RefCell::new(Some(app.hold())),
        capturer: capture::capturer(),
        last_frame: RefCell::new(None),
    });
    install_actions(app, &shared);
}

fn install_actions(app: &adw::Application, shared: &Rc<Shared>) {
    let entry = |name: &'static str, run: fn(&Rc<Shared>)| {
        let shared = Rc::clone(shared);
        gio::ActionEntry::builder(name)
            .activate(move |_: &adw::Application, _, _| run(&shared))
            .build()
    };
    app.add_action_entries([
        entry(action::CAPTURE_REGION, |_| {
            not_built_yet(action::CAPTURE_REGION, "Phase 3")
        }),
        entry(action::CAPTURE_SCREEN, capture_screen),
        entry(action::CAPTURE_DELAY, |_| {
            not_built_yet(action::CAPTURE_DELAY, "task 3.9")
        }),
        entry(action::SHOW_HISTORY, |_| {
            not_built_yet(action::SHOW_HISTORY, "Phase 5")
        }),
        entry(action::PREFERENCES, |_| {
            not_built_yet(action::PREFERENCES, "Phase 5")
        }),
        entry(action::QUIT, quit),
    ]);
}

/// Captures the whole desktop. Until the overlay exists (Phase 3) the frame
/// goes straight to the default action.
fn capture_screen(shared: &Rc<Shared>) {
    let shared = Rc::clone(shared);
    glib::spawn_future_local(async move {
        match shared.capturer.capture().await {
            Ok(frame) => {
                eprintln!(
                    "clipshot: captured {}x{} in {} ms",
                    frame.texture.width(),
                    frame.texture.height(),
                    frame.elapsed.as_millis()
                );
                let frame = Rc::new(frame);
                shared.last_frame.replace(Some(Rc::clone(&frame)));
                copy_frame(&shared, &frame).await;
            }
            Err(err) => {
                eprintln!("clipshot: {}", err.detail());
                if let Some(app) = shared.app() {
                    notify::capture_failed(&app, &err);
                }
            }
        }
    });
}

/// Copies a whole frame with no window open, so through `wl-copy`.
async fn copy_frame(shared: &Rc<Shared>, frame: &Frame) {
    let result = match save::encode(frame.texture.clone(), None).await {
        Ok((png, _, _)) => clipboard::writer(None)
            .set_png(png)
            .await
            .map_err(|e| (e.sentence().to_owned(), e.detail())),
        Err(e) => Err((e.sentence(), e.to_string())),
    };
    match result {
        Ok(()) => eprintln!("clipshot: copied the capture"),
        Err((sentence, detail)) => {
            eprintln!("clipshot: copy failed: {detail}");
            if let Some(app) = shared.app() {
                notify::action_failed(&app, "Screenshot Not Copied", &sentence);
            }
        }
    }
}

fn quit(shared: &Rc<Shared>) {
    shared.hold.borrow_mut().take();
    if let Some(app) = shared.app() {
        app.quit();
    }
}

fn not_built_yet(action: &str, when: &str) {
    eprintln!("clipshot: {action} is not built yet ({when})");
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
