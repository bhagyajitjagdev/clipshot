//! The optional tray icon (TR-01, TR-03, TR-05, TR-06, R6, L08, T8): a
//! StatusNotifierItem through `ksni`, shown only while a tray host runs and
//! Show Tray Icon is on. Its menu is short and has no settings in it.
//!
//! ksni calls the menu on its own thread; each item hands just the action's
//! name to GTK's main loop, which runs it there.

use std::rc::Rc;
use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib};
use ksni::TrayMethods;
use ksni::menu::{MenuItem, StandardItem};

use crate::app::{Shared, action};
use crate::config;

// PLATFORM-LIMIT(L08): stock GNOME has no tray; the icon is a StatusNotifierItem shown only while a
// host such as the AppIndicator extension runs. See docs/platform-limits.md#l08

/// What the tray shows; sent to ksni's thread.
pub struct Tray {
    title: String,
    /// Keys next to the capture items, in the menu protocol's form.
    region_keys: Vec<Vec<String>>,
    screen_keys: Vec<Vec<String>>,
}

impl ksni::Tray for Tray {
    // A click opens the menu, as GNOME's tray extension does for others.
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        config::APP_ID.to_owned()
    }

    fn title(&self) -> String {
        self.title.clone()
    }

    fn icon_name(&self) -> String {
        format!("{}-symbolic", config::APP_ID)
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    /// The mockup's tray menu (TR-01).
    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            item(
                "Capture Region",
                self.region_keys.clone(),
                action::CAPTURE_REGION,
                true,
            ),
            item(
                "Capture Full Screen",
                self.screen_keys.clone(),
                action::CAPTURE_SCREEN,
                true,
            ),
            item(
                "Capture in 3 Seconds",
                Vec::new(),
                action::CAPTURE_DELAY,
                true,
            ),
            MenuItem::Separator,
            item("Show Screenshots", Vec::new(), action::SHOW_HISTORY, false),
            item(
                "Open Screenshots Folder",
                Vec::new(),
                action::OPEN_FOLDER,
                false,
            ),
            MenuItem::Separator,
            item("Preferences", Vec::new(), action::PREFERENCES, false),
            item("Keyboard Shortcuts", Vec::new(), action::SHORTCUTS, false),
            item("About", Vec::new(), action::ABOUT, false),
            MenuItem::Separator,
            item("Quit", Vec::new(), action::QUIT, false),
        ]
    }
}

fn item(
    label: &str,
    shortcut: Vec<Vec<String>>,
    name: &'static str,
    capture: bool,
) -> MenuItem<Tray> {
    StandardItem {
        label: label.to_owned(),
        shortcut,
        activate: Box::new(move |_: &mut Tray| run(name, capture)),
        ..Default::default()
    }
    .into()
}

/// Runs an app action on GTK's main loop. A capture waits for the menu to
/// close, so the menu is not in the picture (T8).
fn run(name: &'static str, capture: bool) {
    glib::MainContext::default().invoke(move || {
        let go = move || {
            if let Some(app) = gio::Application::default() {
                app.activate_action(name, None);
            }
        };
        if capture {
            glib::timeout_add_local_once(Duration::from_millis(350), go);
        } else {
            go();
        }
    });
}

/// An accelerator (`<Super>u`) as the menu protocol writes it
/// (`[["Super", "u"]]`).
fn menu_keys(accel: Option<String>) -> Vec<Vec<String>> {
    let Some(accel) = accel else {
        return Vec::new();
    };
    let mut rest = accel.as_str();
    let mut parts = Vec::new();
    while let Some(after) = rest.strip_prefix('<') {
        let Some((modifier, tail)) = after.split_once('>') else {
            return Vec::new();
        };
        let name = match modifier {
            "Control" | "Primary" | "Ctrl" => "Control",
            "Shift" => "Shift",
            "Alt" => "Alt",
            "Super" => "Super",
            _ => return Vec::new(),
        };
        parts.push(name.to_owned());
        rest = tail;
    }
    if rest.is_empty() {
        return Vec::new();
    }
    parts.push(rest.to_owned());
    vec![parts]
}

fn tray_for(shared: &Shared) -> Tray {
    Tray {
        title: if config::is_devel() {
            "Clipshot (Development)".to_owned()
        } else {
            "Clipshot".to_owned()
        },
        region_keys: menu_keys(shared.shortcut_accel(action::CAPTURE_REGION)),
        screen_keys: menu_keys(shared.shortcut_accel(action::CAPTURE_SCREEN)),
    }
}

/// Shows or hides the tray icon to match the preference and the tray host
/// (L08); called at start, when the preference changes and when the
/// shortcut keys arrive.
pub fn sync(shared: &Rc<Shared>) {
    // One start at a time: a call while the tray is starting is remembered
    // and run once it has started, so there is never a second icon.
    if STARTING.get() {
        AGAIN.set(true);
        return;
    }
    STARTING.set(true);
    let shared = Rc::clone(shared);
    glib::spawn_future_local(async move {
        apply(&shared).await;
        STARTING.set(false);
        if AGAIN.replace(false) {
            sync(&shared);
        }
    });
}

thread_local! {
    static STARTING: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static AGAIN: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

async fn apply(shared: &Rc<Shared>) {
    {
        let wanted = shared.settings().show_tray_icon();
        let host = wanted && super::caps::tray_host_present().await;
        let handle = shared.tray_handle();
        match (wanted && host, handle) {
            (true, Some(handle)) => {
                // Refresh the shortcut keys in the menu.
                let fresh = tray_for(shared);
                handle
                    .update(move |t| {
                        t.region_keys = fresh.region_keys;
                        t.screen_keys = fresh.screen_keys;
                    })
                    .await;
            }
            (true, None) => match tray_for(shared).spawn().await {
                Ok(handle) => {
                    log::info!("tray icon shown");
                    shared.set_tray_handle(Some(handle));
                }
                Err(e) => log::warn!("cannot show the tray icon: {e}"),
            },
            (false, Some(handle)) => {
                handle.shutdown().await;
                shared.set_tray_handle(None);
                log::info!("tray icon hidden");
            }
            (false, None) => {
                if wanted && !host {
                    log::info!("no tray host; the tray icon needs the AppIndicator extension");
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_in_menu_form() {
        assert_eq!(
            menu_keys(Some("<Super>u".to_owned())),
            vec![vec!["Super".to_owned(), "u".to_owned()]]
        );
        assert_eq!(
            menu_keys(Some("<Shift><Super>i".to_owned())),
            vec![vec!["Shift".to_owned(), "Super".to_owned(), "i".to_owned()]]
        );
        assert!(menu_keys(None).is_empty());
    }
}
