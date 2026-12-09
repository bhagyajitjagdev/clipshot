//! The monitors GDK reports, in the Phase 1 geometry types (R4).

use clipshot_core::geometry::{self, Monitor, Rect};
use gtk::gdk;
use gtk::prelude::*;
use serde::Serialize;

/// Every monitor of the default display, in global logical coordinates.
pub fn current() -> Vec<Monitor> {
    current_with_gdk().into_iter().map(|(_, m)| m).collect()
}

/// Each GDK monitor with its geometry, for opening one window per monitor.
pub fn current_with_gdk() -> Vec<(gdk::Monitor, Monitor)> {
    let Some(display) = gdk::Display::default() else {
        return Vec::new();
    };
    let list = display.monitors();
    (0..list.n_items())
        .filter_map(|i| list.item(i).and_downcast::<gdk::Monitor>())
        .map(|m| {
            let g = m.geometry();
            let geometry = Monitor {
                connector: m.connector().map(|c| c.to_string()).unwrap_or_default(),
                logical: Rect::new(
                    f64::from(g.x()),
                    f64::from(g.y()),
                    f64::from(g.width()),
                    f64::from(g.height()),
                ),
                scale: m.scale(),
            };
            (m, geometry)
        })
        .collect()
}

#[derive(Serialize)]
struct MonitorJson<'a> {
    connector: &'a str,
    x: f64,
    y: f64,
    width: f64,
    height: f64,
    scale: f64,
}

#[derive(Serialize)]
struct Report<'a> {
    monitors: Vec<MonitorJson<'a>>,
    layout: Option<[f64; 4]>,
    /// The scale a full capture is rendered at (the highest monitor scale).
    image_scale: Option<f64>,
    /// The size of a full capture.
    image_size: Option<[u32; 2]>,
}

/// `--print-monitors`.
pub fn report_json(monitors: &[Monitor]) -> String {
    let expected = geometry::expected_capture(monitors);
    let report = Report {
        monitors: monitors
            .iter()
            .map(|m| MonitorJson {
                connector: &m.connector,
                x: m.logical.x,
                y: m.logical.y,
                width: m.logical.w,
                height: m.logical.h,
                scale: m.scale,
            })
            .collect(),
        layout: geometry::layout_bounds(monitors).map(|r| [r.x, r.y, r.w, r.h]),
        image_scale: expected.map(|e| e.0),
        image_size: expected.map(|e| [e.1, e.2]),
    };
    serde_json::to_string_pretty(&report).unwrap_or_else(|e| format!("{{\"error\": \"{e}\"}}"))
}
