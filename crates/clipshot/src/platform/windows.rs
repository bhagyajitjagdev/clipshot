//! Window positions for the overlay's outlines (CF-18, X-01 to X-04): one
//! call to the Clipshot Shell extension's `GetWindows`. With the extension
//! missing, disabled or out of date there is no list, and the overlay is
//! plain region capture (X-04).

// PLATFORM-LIMIT(L03): Wayland gives apps no window positions; our own Shell extension reports
// them over D-Bus. Nothing upstream would replace it. See docs/platform-limits.md#l03

use clipshot_core::geometry::Rect;
use clipshot_core::windows::WindowInfo;
use gtk::{gio, glib};
use serde::Deserialize;

use super::caps::EXTENSION_BUS_NAME;

const OBJECT_PATH: &str = "/io/github/bhagyajitjagdev/Clipshot/Windows";
const INTERFACE: &str = "io.github.bhagyajitjagdev.Clipshot.Windows";
/// The reply shape this build understands.
const REPLY_VERSION: u32 = 1;

#[derive(Deserialize)]
struct Reply {
    version: u32,
    windows: Vec<Window>,
}

#[derive(Deserialize)]
struct Window {
    id: u64,
    app_id: String,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    on_current_workspace: bool,
    minimized: bool,
    monitor: i32,
}

/// The windows, bottom to top, or `None` when the extension does not
/// answer (quickly: the capture is already running).
pub async fn list() -> Option<Vec<WindowInfo>> {
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let reply = bus
        .call_future(
            Some(EXTENSION_BUS_NAME),
            OBJECT_PATH,
            INTERFACE,
            "GetWindows",
            None,
            Some(glib::VariantTy::new("(s)").ok()?),
            gio::DBusCallFlags::NO_AUTO_START,
            500,
        )
        .await
        .ok()?;
    let json = reply.try_child_value(0)?.get::<String>()?;
    let windows = parse(&json);
    if windows.is_none() {
        log::info!("the Clipshot Shell extension answered in a form this build does not read");
    }
    windows
}

/// Reads the extension's JSON; only the reply version this build knows.
pub fn parse(json: &str) -> Option<Vec<WindowInfo>> {
    let reply: Reply = serde_json::from_str(json).ok()?;
    if reply.version != REPLY_VERSION {
        return None;
    }
    Some(
        reply
            .windows
            .into_iter()
            .map(|w| WindowInfo {
                id: w.id,
                app_id: w.app_id,
                rect: Rect::new(w.x, w.y, w.width, w.height),
                on_current_workspace: w.on_current_workspace,
                minimized: w.minimized,
                monitor: w.monitor,
            })
            .collect(),
    )
}

thread_local! {
    /// Desktop file ID to app name, read once.
    static NAMES: std::collections::HashMap<String, String> = {
        use gio::prelude::AppInfoExt;
        gio::AppInfo::all()
            .into_iter()
            .filter_map(|a| Some((a.id()?.to_string(), a.name().to_string())))
            .collect()
    };
}

/// The name people know an app by, from its desktop file, or the last
/// part of its ID.
pub fn app_name(app_id: &str) -> String {
    NAMES
        .with(|names| names.get(&format!("{app_id}.desktop")).cloned())
        .unwrap_or_else(|| app_id.rsplit('.').next().unwrap_or(app_id).to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_extensions_reply() {
        // As the extension answered in a headless GNOME Shell (6.1).
        let json = r#"{"version":1,"windows":[
            {"id":2123004101,"app_id":"org.example.ProbeB","x":490,"y":276,"width":300,"height":200,
             "on_current_workspace":true,"minimized":false,"monitor":0},
            {"id":2123004100,"app_id":"org.example.Probe","x":340,"y":176,"width":600,"height":400,
             "on_current_workspace":true,"minimized":false,"monitor":0}]}"#;
        let windows = parse(json).expect("parsed");
        assert_eq!(windows.len(), 2);
        assert_eq!(windows[1].app_id, "org.example.Probe");
        assert_eq!(windows[1].rect, Rect::new(340.0, 176.0, 600.0, 400.0));
        assert!(windows[0].on_current_workspace && !windows[0].minimized);
    }

    #[test]
    fn other_reply_versions_and_garbage_give_nothing() {
        assert!(parse(r#"{"version":2,"windows":[]}"#).is_none());
        assert!(parse("not json").is_none());
        assert_eq!(parse(r#"{"version":1,"windows":[]}"#), Some(Vec::new()));
    }
}
