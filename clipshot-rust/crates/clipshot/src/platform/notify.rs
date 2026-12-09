//! Application notifications, owned by the resident process so their
//! buttons keep working (NT-01 to NT-07). Every capture notification uses
//! one ID, so a new one replaces the last instead of stacking (NT-03).

use adw::prelude::*;
use gtk::gio;

use crate::app::action;
use crate::platform::capture::CaptureError;

pub const CAPTURE_ID: &str = "capture";

/// "Screenshot Failed" with a one-sentence reason; clicking it opens the
/// history window.
pub fn capture_failed(app: &adw::Application, err: &CaptureError) {
    let n = gio::Notification::new("Screenshot Failed");
    n.set_body(Some(err.sentence()));
    n.set_default_action(&format!("app.{}", action::SHOW_HISTORY));
    app.send_notification(Some(CAPTURE_ID), &n);
}

/// A capture that was taken but could not be copied or saved.
pub fn action_failed(app: &adw::Application, title: &str, sentence: &str) {
    let n = gio::Notification::new(title);
    n.set_body(Some(sentence));
    n.set_default_action(&format!("app.{}", action::SHOW_HISTORY));
    app.send_notification(Some(CAPTURE_ID), &n);
}
