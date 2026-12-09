//! Shared UI foundations (F-03, F-05, F-06, F-08): the bundled style sheet
//! and icons, the action table's accelerators, and motion settings.

pub mod motion;
pub mod wrap;

use clipshot_core::actions::{ACTIONS, Shortcut};
use gtk::prelude::*;
use gtk::{gdk, gio};

pub const RESOURCE_BASE: &str = "/io/github/bhagyajitjagdev/Clipshot";

/// Registers the bundled resources and applies the style sheet and icons to
/// `display`. Call once GTK is initialised.
pub fn init(display: &gdk::Display) {
    if let Err(err) = gio::resources_register_include!("clipshot.gresource") {
        log::warn!("cannot load the bundled resources: {err}");
        return;
    }
    let provider = gtk::CssProvider::new();
    provider.connect_parsing_error(|_, section, error| {
        log::warn!("style sheet: {} at {}", error.message(), section.to_str());
    });
    provider.load_from_resource(&format!("{RESOURCE_BASE}/style.css"));
    gtk::style_context_add_provider_for_display(
        display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
    gtk::IconTheme::for_display(display).add_resource_path(&format!("{RESOURCE_BASE}/icons"));
}

/// Icons the action table names that the display cannot find.
pub fn missing_icons(display: &gdk::Display) -> Vec<&'static str> {
    let theme = gtk::IconTheme::for_display(display);
    let mut missing: Vec<&'static str> = ACTIONS
        .iter()
        .filter_map(|a| a.icon)
        .filter(|icon| !theme.has_icon(icon))
        .collect();
    missing.sort_unstable();
    missing.dedup();
    missing
}

/// Sets the keyboard shortcuts of one scope's actions from the table.
#[allow(
    dead_code,
    reason = "the overlay and editor install their accelerators from Phase 3"
)]
pub fn set_accels(app: &gtk::Application, scope: clipshot_core::actions::Scope) {
    for action in ACTIONS.iter().filter(|a| a.scope == scope) {
        if let Shortcut::Keys(keys) = action.shortcut {
            app.set_accels_for_action(&format!("{}.{}", scope.prefix(), action.name), keys);
        }
    }
}
