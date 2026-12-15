//! The capability probe (R12): what the portals, the compositor, the Shell
//! and the toolkit offer, found once at start-up. Code elsewhere asks this
//! module instead of checking a GNOME version.

use std::time::Duration;

use gtk::prelude::*;
use gtk::{gio, glib};
use serde::Serialize;

/// UUID of the Clipshot Shell extension (X-01).
pub const EXTENSION_UUID: &str = "clipshot-windows@bhagyajitjagdev.github.io";
/// The extension's own bus name.
pub const EXTENSION_BUS_NAME: &str = "io.github.bhagyajitjagdev.Clipshot.Windows";

/// Wayland globals that would replace a workaround (docs/platform-limits.md).
pub const WATCHED_GLOBALS: &[&str] = &[
    "ext_image_copy_capture_manager_v1",
    "ext_data_control_manager_v1",
    "ext_foreign_toplevel_list_v1",
    "xdg_wm_pip_v1",
    "ext_zone_manager_v1",
    "ext_background_effect_manager_v1",
];

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const CALL_TIMEOUT: Duration = Duration::from_secs(2);

#[derive(Clone, Debug, Default, Serialize)]
pub struct PortalVersions {
    pub screenshot: Option<u32>,
    pub global_shortcuts: Option<u32>,
    pub screencast: Option<u32>,
    pub notification: Option<u32>,
    pub remote_desktop: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum ExtensionState {
    /// The Shell does not know the extension, and its files are nowhere.
    NotInstalled,
    /// Its files are installed, but the Shell has not loaded them: GNOME
    /// reads extensions at login, so this needs a log out and in.
    NeedsLogin,
    /// Loaded by the Shell but turned off; turning it on works at once.
    Inactive,
    Active,
    OutOfDate,
    Error,
    /// No GNOME Shell on the bus.
    NoShell,
    Unknown,
}

#[derive(Clone, Debug, Serialize)]
pub struct Extension {
    pub state: ExtensionState,
    /// Its bus name is owned, so `GetWindows` can be called.
    pub on_bus: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Caps {
    pub portals: PortalVersions,
    /// Screenshot `AvailableTargets`; only exists from portal version 3.
    pub screenshot_targets: Option<u32>,
    /// Watched Wayland globals the compositor offers. `None` when not on
    /// Wayland.
    pub wayland_globals: Option<Vec<String>>,
    pub tray_host: bool,
    pub extension: Extension,
    /// Only for choosing extension behaviour, never for features.
    pub shell_version: Option<String>,
    pub gtk: String,
    pub adwaita: Option<String>,
    /// A monitor reports an HDR colour mode (L14). `None` when unknown.
    pub hdr: Option<bool>,
}

impl Caps {
    /// Probes everything. Needs GTK initialised for the Wayland globals and
    /// the libadwaita version; without it those come back empty.
    pub async fn probe() -> Caps {
        let bus = gio::bus_get_future(gio::BusType::Session).await.ok();
        let (portals, targets, tray_host, extension, shell_version, hdr) = match &bus {
            Some(bus) => {
                let portals = async {
                    PortalVersions {
                        screenshot: portal_version(bus, "Screenshot").await,
                        global_shortcuts: portal_version(bus, "GlobalShortcuts").await,
                        screencast: portal_version(bus, "ScreenCast").await,
                        notification: portal_version(bus, "Notification").await,
                        remote_desktop: portal_version(bus, "RemoteDesktop").await,
                    }
                };
                let (portals, tray, ext, shell, hdr) = futures_join5(
                    portals,
                    tray_host(bus),
                    extension(bus),
                    shell_version(bus),
                    hdr(bus),
                )
                .await;
                let targets = match portals.screenshot {
                    Some(v) if v >= 3 => get_property(
                        bus,
                        PORTAL,
                        PORTAL_PATH,
                        "org.freedesktop.portal.Screenshot",
                        "AvailableTargets",
                    )
                    .await
                    .and_then(|v| v.get::<u32>()),
                    _ => None,
                };
                (portals, targets, tray, ext, shell, hdr)
            }
            None => (
                PortalVersions::default(),
                None,
                false,
                Extension {
                    state: ExtensionState::NoShell,
                    on_bus: false,
                },
                None,
                None,
            ),
        };
        let initialised = gtk::is_initialized();
        Caps {
            portals,
            screenshot_targets: targets,
            wayland_globals: initialised.then(wayland_globals).flatten(),
            tray_host,
            extension,
            shell_version,
            gtk: format!(
                "{}.{}.{}",
                gtk::major_version(),
                gtk::minor_version(),
                gtk::micro_version()
            ),
            adwaita: initialised.then(|| {
                format!(
                    "{}.{}.{}",
                    adw::major_version(),
                    adw::minor_version(),
                    adw::micro_version()
                )
            }),
            hdr,
        }
    }

    pub fn to_json(&self) -> String {
        serde_json::to_string_pretty(self).unwrap_or_else(|e| format!("{{\"error\": \"{e}\"}}"))
    }
}

/// Polls five futures together on the main loop.
async fn futures_join5<A, B, C, D, E>(
    a: impl std::future::Future<Output = A>,
    b: impl std::future::Future<Output = B>,
    c: impl std::future::Future<Output = C>,
    d: impl std::future::Future<Output = D>,
    e: impl std::future::Future<Output = E>,
) -> (A, B, C, D, E) {
    futures_util::join!(a, b, c, d, e)
}

async fn call(
    bus: &gio::DBusConnection,
    dest: &str,
    path: &str,
    iface: &str,
    method: &str,
    args: Option<&glib::Variant>,
    auto_start: bool,
) -> Option<glib::Variant> {
    let flags = if auto_start {
        gio::DBusCallFlags::NONE
    } else {
        gio::DBusCallFlags::NO_AUTO_START
    };
    bus.call_future(
        Some(dest),
        path,
        iface,
        method,
        args,
        None,
        flags,
        CALL_TIMEOUT.as_millis() as i32,
    )
    .await
    .ok()
}

async fn get_property(
    bus: &gio::DBusConnection,
    dest: &str,
    path: &str,
    iface: &str,
    prop: &str,
) -> Option<glib::Variant> {
    let args = (iface, prop).to_variant();
    let reply = call(
        bus,
        dest,
        path,
        "org.freedesktop.DBus.Properties",
        "Get",
        Some(&args),
        dest == PORTAL,
    )
    .await?;
    reply.try_child_value(0)?.as_variant()
}

async fn name_has_owner(bus: &gio::DBusConnection, name: &str) -> bool {
    let reply = call(
        bus,
        "org.freedesktop.DBus",
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(name,).to_variant()),
        false,
    )
    .await;
    reply
        .and_then(|r| r.try_child_value(0))
        .and_then(|v| v.get::<bool>())
        == Some(true)
}

async fn portal_version(bus: &gio::DBusConnection, iface: &str) -> Option<u32> {
    get_property(
        bus,
        PORTAL,
        PORTAL_PATH,
        &format!("org.freedesktop.portal.{iface}"),
        "version",
    )
    .await?
    .get::<u32>()
}

/// Whether a tray host is running now (for starting the tray icon).
pub async fn tray_host_present() -> bool {
    match gio::bus_get_future(gio::BusType::Session).await {
        Ok(bus) => tray_host(&bus).await,
        Err(_) => false,
    }
}

async fn tray_host(bus: &gio::DBusConnection) -> bool {
    // PLATFORM-LIMIT(L08): a tray needs a StatusNotifierItem host, which stock GNOME lacks.
    // Replace nothing: the check itself is the route (watcher present and a host registered).
    // See docs/platform-limits.md#l08
    const WATCHER: &str = "org.kde.StatusNotifierWatcher";
    if !name_has_owner(bus, WATCHER).await {
        return false;
    }
    get_property(
        bus,
        WATCHER,
        "/StatusNotifierWatcher",
        WATCHER,
        "IsStatusNotifierHostRegistered",
    )
    .await
    .and_then(|v| v.get::<bool>())
    .unwrap_or(false)
}

async fn extension(bus: &gio::DBusConnection) -> Extension {
    let on_bus = name_has_owner(bus, EXTENSION_BUS_NAME).await;
    if !name_has_owner(bus, "org.gnome.Shell").await {
        return Extension {
            state: ExtensionState::NoShell,
            on_bus,
        };
    }
    let reply = call(
        bus,
        // The Shell serves this interface itself; the separate name
        // org.gnome.Shell.Extensions belongs to the Extensions app.
        "org.gnome.Shell",
        "/org/gnome/Shell",
        "org.gnome.Shell.Extensions",
        "GetExtensionInfo",
        Some(&(EXTENSION_UUID,).to_variant()),
        false,
    )
    .await;
    let info = reply.and_then(|r| r.try_child_value(0));
    let state = match info {
        None => ExtensionState::Unknown,
        Some(dict) if dict.n_children() == 0 => {
            if extension_files_installed() {
                ExtensionState::NeedsLogin
            } else {
                ExtensionState::NotInstalled
            }
        }
        Some(dict) => {
            let dict = glib::VariantDict::new(Some(&dict));
            match dict.lookup::<f64>("state").ok().flatten().map(|s| s as i64) {
                Some(1) => ExtensionState::Active,
                Some(2) | Some(6) => ExtensionState::Inactive,
                Some(3) => ExtensionState::Error,
                Some(4) => ExtensionState::OutOfDate,
                _ => ExtensionState::Unknown,
            }
        }
    };
    Extension { state, on_bus }
}

/// Whether the extension's files are in a folder the Shell reads at login:
/// the user's own, or a system one such as the package's
/// `/usr/share/gnome-shell/extensions`.
fn extension_files_installed() -> bool {
    std::iter::once(glib::user_data_dir())
        .chain(glib::system_data_dirs())
        .any(|dir| {
            dir.join("gnome-shell/extensions")
                .join(EXTENSION_UUID)
                .join("metadata.json")
                .is_file()
        })
}

/// Enables the Clipshot Shell extension, as `gnome-extensions enable`
/// does (X-03). GNOME loads a newly installed extension only after a log
/// out and in, so this succeeds once the Shell knows it.
pub async fn enable_extension() -> bool {
    let Ok(bus) = gio::bus_get_future(gio::BusType::Session).await else {
        return false;
    };
    call(
        &bus,
        "org.gnome.Shell",
        "/org/gnome/Shell",
        "org.gnome.Shell.Extensions",
        "EnableExtension",
        Some(&(EXTENSION_UUID,).to_variant()),
        false,
    )
    .await
    .and_then(|r| r.try_child_value(0))
    .and_then(|v| v.get::<bool>())
    .unwrap_or(false)
}

async fn shell_version(bus: &gio::DBusConnection) -> Option<String> {
    get_property(
        bus,
        "org.gnome.Shell",
        "/org/gnome/Shell",
        "org.gnome.Shell",
        "ShellVersion",
    )
    .await?
    .get::<String>()
}

/// Whether any monitor reports an HDR colour mode, from Mutter's
/// `GetCurrentState` (monitor property `color-mode`: 1 is BT.2100).
// PLATFORM-LIMIT(L14): the Shell reduces HDR captures to 8-bit sRGB; Clipshot treats them as such and
// reports HDR here. Replace when the Shell writes HDR-aware PNGs. See docs/platform-limits.md#l14
async fn hdr(bus: &gio::DBusConnection) -> Option<bool> {
    let reply = call(
        bus,
        "org.gnome.Mutter.DisplayConfig",
        "/org/gnome/Mutter/DisplayConfig",
        "org.gnome.Mutter.DisplayConfig",
        "GetCurrentState",
        None,
        false,
    )
    .await?;
    // (serial, monitors a((ssss)a(siiddada{sv})a{sv}), logical monitors, properties)
    let monitors = reply.try_child_value(1)?;
    let mut any = false;
    for i in 0..monitors.n_children() {
        let props = glib::VariantDict::new(monitors.child_value(i).try_child_value(2).as_ref());
        if props.lookup::<u32>("color-mode").ok().flatten() == Some(1) {
            any = true;
        }
    }
    Some(any)
}

/// The watched globals the compositor offers, or `None` when not on Wayland.
fn wayland_globals() -> Option<Vec<String>> {
    let display = gtk::gdk::Display::default()?;
    let wayland = display.downcast_ref::<gdk_wayland::WaylandDisplay>()?;
    Some(
        WATCHED_GLOBALS
            .iter()
            .filter(|g| wayland.query_registry(g))
            .map(|g| (*g).to_owned())
            .collect(),
    )
}
