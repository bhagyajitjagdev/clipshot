//! Global shortcuts through the GlobalShortcuts portal (D4, L07, R3, T2, T3).
//!
//! GNOME shows its own dialog the first time an ID is bound and binds known
//! IDs silently afterwards; the keys then belong to GNOME (Settings › Apps).
//! Presses arrive as `Activated` signals carrying an activation token, which
//! the window opened in response must use to get focus.

use std::rc::Rc;

use ashpd::desktop::global_shortcuts::{GlobalShortcuts, NewShortcut};
use futures_util::StreamExt;
use gtk::glib;

use crate::app::{Shared, action};
use crate::config;
use crate::platform::portal;

/// One shortcut: its ID is the app action it runs.
struct Spec {
    action: &'static str,
    description: &'static str,
    trigger: Option<String>,
}

/// The shortcuts to bind. The development build suggests Super+Shift+U and
/// Super+Shift+I so it never takes the daily build's keys; the daily build
/// suggests the keys from the old config, or Super+U and Super+I.
fn specs() -> Vec<Spec> {
    let (region, screen) = if config::is_devel() {
        ("LOGO+SHIFT+u".to_owned(), "LOGO+SHIFT+i".to_owned())
    } else {
        let path = glib::user_config_dir().join("clipshot").join("config.toml");
        let old = std::fs::read_to_string(path)
            .map(|t| clipshot_core::settings::read_old_config(&t, &glib::home_dir()))
            .unwrap_or_default();
        (
            old.shortcut_region.unwrap_or_else(|| "LOGO+u".to_owned()),
            old.shortcut_fullscreen
                .unwrap_or_else(|| "LOGO+i".to_owned()),
        )
    };
    vec![
        Spec {
            action: action::CAPTURE_REGION,
            description: "Capture Region",
            trigger: Some(region),
        },
        Spec {
            action: action::CAPTURE_SCREEN,
            description: "Capture Full Screen",
            trigger: Some(screen),
        },
        Spec {
            action: action::CAPTURE_DELAY,
            description: "Capture in 3 Seconds",
            trigger: None,
        },
    ]
}

// PLATFORM-LIMIT(L07): global shortcuts need the GlobalShortcuts portal; GNOME custom keybindings are
// the fallback where it is missing. Use ConfigureShortcuts for the Change button when
// caps.portals.global_shortcuts >= 2. See docs/platform-limits.md#l07
/// Each shortcut's keys as an accelerator (`<Super>u`), from GNOME's
/// description ("Press <Super>u"); `None` when it has no keys.
fn keys(shortcuts: &[ashpd::desktop::global_shortcuts::Shortcut]) -> Vec<(String, Option<String>)> {
    shortcuts
        .iter()
        .map(|s| (s.id().to_owned(), accelerator(s.trigger_description())))
        .collect()
}

fn accelerator(description: &str) -> Option<String> {
    let text = description
        .strip_prefix("Press ")
        .unwrap_or(description)
        .trim();
    let accel = text.split_whitespace().next()?;
    gtk::accelerator_parse(accel).map(|_| accel.to_owned())
}

/// Binds the shortcuts and runs their actions for the life of the process.
pub fn start(shared: &Rc<Shared>) {
    let shared = Rc::clone(shared);
    glib::spawn_future_local(async move {
        if let Err(err) = listen(&shared).await {
            log::warn!("global shortcuts are not available: {err}");
        }
    });
}

async fn listen(shared: &Rc<Shared>) -> Result<(), ashpd::Error> {
    portal::ensure_registered().await;
    let portal = GlobalShortcuts::new().await?;
    let session = portal.create_session(Default::default()).await?;
    let specs = specs();
    let shortcuts: Vec<NewShortcut> = specs
        .iter()
        .map(|s| NewShortcut::new(s.action, s.description).preferred_trigger(s.trigger.as_deref()))
        .collect();
    // GNOME's dialog appears here for any ID it has not seen before.
    let bound = portal
        .bind_shortcuts(&session, &shortcuts, None, Default::default())
        .await?
        .response()?;
    for s in bound.shortcuts() {
        log::info!("shortcut {} = {}", s.id(), s.trigger_description());
    }
    shared.set_shortcut_keys(keys(bound.shortcuts()));
    // Keys changed in Settings › Apps arrive here.
    let changes = Rc::clone(shared);
    glib::spawn_future_local(async move {
        let Ok(portal) = GlobalShortcuts::new().await else {
            return;
        };
        let Ok(mut stream) = portal.receive_shortcuts_changed().await else {
            return;
        };
        while let Some(changed) = stream.next().await {
            changes.set_shortcut_keys(keys(changed.shortcuts()));
        }
    });
    let mut presses = portal.receive_activated().await?;
    while let Some(press) = presses.next().await {
        let Some(spec) = specs.iter().find(|s| s.action == press.shortcut_id()) else {
            continue;
        };
        let token = press
            .options()
            .get("activation_token")
            .and_then(|v| <&str>::try_from(&**v).ok())
            .map(str::to_owned);
        shared.set_activation_token(token);
        if let Some(app) = shared.app() {
            gtk::prelude::ActionGroupExt::activate_action(&app, spec.action, None);
        }
    }
    // Keep the session open as long as the stream runs.
    drop(session);
    Ok(())
}
