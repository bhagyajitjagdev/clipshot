//! Application notifications, owned by the resident process so their
//! buttons keep working (NT-01 to NT-08, W-04).
//!
//! Every capture notification uses one ID, so a new one replaces the last
//! instead of stacking (NT-03). The capture is attached as the image, which
//! GNOME shows as a 48 px icon (NT-05, L09).

use std::path::Path;

use adw::prelude::*;
use clipshot_core::pixels::Image;
use gtk::{gdk, gio, glib};

use crate::app::action;
use crate::save;

pub const CAPTURE_ID: &str = "capture";
/// Thumbnails are made at twice GNOME's 48 px icon size for HiDPI.
const THUMBNAIL_SIZE: u32 = 96;

/// A small PNG of the capture for the notification image, made off the
/// main loop.
pub async fn thumbnail(texture: gdk::Texture) -> Option<glib::Bytes> {
    gio::spawn_blocking(move || {
        let image = save::download(&texture).ok()?;
        Some(png(&image.scaled_to_fit(THUMBNAIL_SIZE)))
    })
    .await
    .ok()
    .flatten()
}

fn png(image: &Image) -> glib::Bytes {
    let bytes = glib::Bytes::from(image.data());
    gdk::MemoryTexture::new(
        image.width() as i32,
        image.height() as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        image.stride(),
    )
    .save_to_png_bytes()
}

fn target(name: &str) -> String {
    format!("app.{name}")
}

fn send(app: &adw::Application, n: &gio::Notification) {
    app.send_notification(Some(CAPTURE_ID), n);
}

/// "Screenshot Saved" (or "Saved and Copied"): click opens the file;
/// buttons Show in Files and Annotate.
pub fn saved(app: &adw::Application, path: &Path, also_copied: bool, thumb: Option<&glib::Bytes>) {
    let title = if also_copied {
        "Screenshot Saved and Copied"
    } else {
        "Screenshot Saved"
    };
    let n = gio::Notification::new(title);
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    n.set_body(Some(&name));
    let uri = gio::File::for_path(path).uri().to_string();
    n.set_default_action_and_target_value(&target(action::OPEN_FILE), Some(&uri.to_variant()));
    n.add_button_with_target_value(
        "Show in Files",
        &target(action::SHOW_IN_FILES),
        Some(&uri.to_variant()),
    );
    n.add_button_with_target_value(
        "Annotate",
        &target(action::ANNOTATE_FILE),
        Some(&uri.to_variant()),
    );
    if let Some(t) = thumb {
        // PLATFORM-LIMIT(L09): GNOME shows a notification image only as a 48 px icon. Use a large
        // preview when caps.portals.notification >= 2. See docs/platform-limits.md#l09
        n.set_icon(&gio::BytesIcon::new(t));
    }
    send(app, &n);
}

/// "Text Copied", with the start of the text (W-09).
pub fn text_copied(app: &adw::Application, text: &str) {
    let n = gio::Notification::new("Text Copied");
    let first: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let body = if first.chars().count() > 100 {
        format!("{}…", first.chars().take(100).collect::<String>())
    } else {
        first
    };
    n.set_body(Some(&body));
    send(app, &n);
}

/// "Screenshot Copied": click opens the editor; buttons Save and Annotate.
pub fn copied(app: &adw::Application, thumb: Option<&glib::Bytes>) {
    let n = gio::Notification::new("Screenshot Copied");
    n.set_body(Some("Paste it anywhere"));
    n.set_default_action(&target(action::ANNOTATE_LAST));
    n.add_button("Save", &target(action::SAVE_LAST));
    n.add_button("Annotate", &target(action::ANNOTATE_LAST));
    if let Some(t) = thumb {
        n.set_icon(&gio::BytesIcon::new(t));
    }
    send(app, &n);
}

/// "Capturing in N Seconds" with Cancel (NT-08). The capture's result
/// notification replaces it.
pub fn countdown(app: &adw::Application, seconds: u32) {
    let title = if seconds == 1 {
        "Capturing in 1 Second".to_owned()
    } else {
        format!("Capturing in {seconds} Seconds")
    };
    let n = gio::Notification::new(&title);
    n.add_button("Cancel", &target(action::CANCEL_DELAY));
    n.set_icon(&gio::ThemedIcon::new("alarm-symbolic"));
    send(app, &n);
}

/// A capture that failed, or was taken but not copied or saved: one plain
/// sentence; click opens the history window (NT-07).
pub fn failed(app: &adw::Application, title: &str, sentence: &str) {
    let n = gio::Notification::new(title);
    n.set_body(Some(sentence));
    n.set_default_action(&target(action::SHOW_HISTORY));
    n.set_icon(&gio::ThemedIcon::new("dialog-warning-symbolic"));
    send(app, &n);
}

/// Sample notifications for `--self-test notify KIND`.
pub async fn sample(app: &adw::Application, kind: &str) -> bool {
    let fixture = Image::filled(1280, 720, clipshot_core::annotation::PALETTE[4]);
    let thumb = Some(png(&fixture.scaled_to_fit(THUMBNAIL_SIZE)));
    let path = save::default_folder().join("Screenshot from 2026-11-21 14-02-11.png");
    match kind {
        "saved" => saved(app, &path, false, thumb.as_ref()),
        "saved-copied" => saved(app, &path, true, thumb.as_ref()),
        "copied" => copied(app, thumb.as_ref()),
        "countdown" => countdown(app, 3),
        "failed" => failed(
            app,
            "Screenshot Failed",
            "The screen capture service did not answer. Try again.",
        ),
        _ => return false,
    }
    true
}
