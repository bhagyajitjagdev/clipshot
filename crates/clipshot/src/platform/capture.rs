//! Screen capture (R5, C3, C4, C6).
//!
//! The portal writes a PNG of the whole desktop and returns its URI. The
//! file is read and deleted at once, then decoded off the main loop.

use std::cell::Cell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use ashpd::desktop::ResponseError;
use ashpd::desktop::screenshot::Screenshot;
use futures_util::FutureExt;
use futures_util::future::{self, Either, LocalBoxFuture};
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

use crate::config;
use crate::platform::portal;

/// How long the portal may take before the capture counts as failed.
pub const TIMEOUT: Duration = Duration::from_secs(15);

/// One captured frame of the whole desktop.
pub struct Frame {
    pub texture: gdk::Texture,
    /// From the request to decoded pixels.
    pub elapsed: Duration,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CaptureError {
    /// No portal, or it could not be reached.
    Unavailable(String),
    /// The screenshot permission is not granted. GNOME asks only while a
    /// Clipshot window has focus, so the user must open Clipshot first.
    NotAllowed,
    TimedOut,
    Failed(String),
}

impl CaptureError {
    /// The one sentence a notification shows (NT-07).
    pub fn sentence(&self) -> &'static str {
        match self {
            Self::Unavailable(_) => "The screen capture service is not available.",
            Self::NotAllowed => {
                "Clipshot is not allowed to capture the screen yet. Open Clipshot to allow it."
            }
            Self::TimedOut => "The screen capture service did not answer. Try again.",
            Self::Failed(_) => "The screen could not be captured. Try again.",
        }
    }

    /// Detail for the log.
    pub fn detail(&self) -> String {
        match self {
            Self::Unavailable(d) => format!("portal unavailable: {d}"),
            Self::NotAllowed => "screenshot permission not granted".into(),
            Self::TimedOut => format!("portal did not answer within {} s", TIMEOUT.as_secs()),
            Self::Failed(d) => format!("capture failed: {d}"),
        }
    }
}

/// Where frames come from. The portal is the only route on GNOME today;
/// a direct Wayland capture would be a second implementation (L01).
pub trait Capturer {
    fn capture(&self) -> LocalBoxFuture<'static, Result<Frame, CaptureError>>;
}

/// Picks the capturer. For testing, `CLIPSHOT_FORCE_CAPTURE_FAILURE`
/// (unavailable, not-allowed, timeout or failed) gives one that always
/// fails, and `CLIPSHOT_FIXTURE_CAPTURE=FILE.png` one that loads a file
/// instead of capturing, so the steps after a capture can be checked
/// without flashing the screen.
pub fn capturer() -> Rc<dyn Capturer> {
    if let Some(path) = std::env::var_os("CLIPSHOT_FIXTURE_CAPTURE") {
        return Rc::new(Fixture(path.into()));
    }
    match std::env::var("CLIPSHOT_FORCE_CAPTURE_FAILURE")
        .ok()
        .as_deref()
    {
        Some("unavailable") => Rc::new(Failing(CaptureError::Unavailable("forced".into()))),
        Some("not-allowed") => Rc::new(Failing(CaptureError::NotAllowed)),
        Some("timeout") => Rc::new(Failing(CaptureError::TimedOut)),
        Some("failed") => Rc::new(Failing(CaptureError::Failed("forced".into()))),
        _ => Rc::new(PortalCapturer::default()),
    }
}

// PLATFORM-LIMIT(L01): capture goes through the Screenshot portal, which writes a PNG, flashes and plays a sound.
// Replace with Screenshot `target` when caps.portals.screenshot >= 3, or with a direct capture when
// caps.has_global("ext_image_copy_capture_manager_v1"). See docs/platform-limits.md#l01
#[derive(Default)]
pub struct PortalCapturer {
    busy: Rc<Cell<bool>>,
}

impl Capturer for PortalCapturer {
    fn capture(&self) -> LocalBoxFuture<'static, Result<Frame, CaptureError>> {
        let busy = Rc::clone(&self.busy);
        async move {
            if busy.replace(true) {
                return Err(CaptureError::Failed("a capture is already running".into()));
            }
            let result = capture_once().await;
            busy.set(false);
            result
        }
        .boxed_local()
    }
}

async fn capture_once() -> Result<Frame, CaptureError> {
    let start = Instant::now();
    portal::ensure_registered().await;

    // ashpd subscribes to the Response signal before it calls the method.
    let request = Screenshot::request()
        .interactive(false)
        .modal(false)
        .send()
        .boxed_local();
    let timeout = glib::timeout_future(TIMEOUT);
    let request = match future::select(request, timeout).await {
        Either::Left((result, _)) => result.map_err(classify)?,
        Either::Right(_) => return Err(CaptureError::TimedOut),
    };
    let shot = match request.response() {
        Ok(shot) => shot,
        Err(ashpd::Error::Response(ResponseError::Cancelled)) => {
            return Err(CaptureError::NotAllowed);
        }
        Err(ashpd::Error::Response(ResponseError::Other)) => {
            // GNOME answers "other" when it could not show the permission
            // dialog because no Clipshot window had focus.
            return Err(match permission_granted().await {
                Some(false) => CaptureError::NotAllowed,
                _ => CaptureError::Failed("the portal reported a failure".into()),
            });
        }
        Err(err) => return Err(classify(err)),
    };

    let uri = shot.uri().as_str().to_owned();
    let path = portal_path(&uri)
        .ok_or_else(|| CaptureError::Failed(format!("not a local file: {uri}")))?;
    let bytes = gio::spawn_blocking(move || {
        let read = std::fs::read(&path);
        // Delete at once, read or not, so no capture is left behind (C6).
        let removed = std::fs::remove_file(&path);
        (read, removed)
    })
    .await
    .map_err(|_| CaptureError::Failed("reading the capture crashed".into()))?;
    if let Err(err) = &bytes.1 {
        log::warn!("could not delete the portal's capture file: {err}");
    }
    let bytes = bytes
        .0
        .map_err(|e| CaptureError::Failed(format!("cannot read the capture: {e}")))?;
    let texture =
        gio::spawn_blocking(move || gdk::Texture::from_bytes(&glib::Bytes::from_owned(bytes)))
            .await
            .map_err(|_| CaptureError::Failed("decoding the capture crashed".into()))?
            .map_err(|e| CaptureError::Failed(format!("cannot decode the capture: {e}")))?;
    Ok(Frame {
        texture,
        elapsed: start.elapsed(),
    })
}

/// The local path of the portal's `file://` URI, percent-escapes decoded,
/// so a Pictures folder with a space or an accent works (C3).
fn portal_path(uri: &str) -> Option<std::path::PathBuf> {
    gio::File::for_uri(uri).path()
}

fn classify(err: ashpd::Error) -> CaptureError {
    match err {
        ashpd::Error::Zbus(_)
        | ashpd::Error::PortalNotFound(_)
        | ashpd::Error::Portal(_)
        | ashpd::Error::NoResponse => CaptureError::Unavailable(err.to_string()),
        other => CaptureError::Failed(other.to_string()),
    }
}

/// Whether the permission store holds "yes" for this app's screenshots.
/// `None` when the store cannot be read.
pub async fn permission_granted() -> Option<bool> {
    let bus = gio::bus_get_future(gio::BusType::Session).await.ok()?;
    let reply = bus
        .call_future(
            Some("org.freedesktop.impl.portal.PermissionStore"),
            "/org/freedesktop/impl/portal/PermissionStore",
            "org.freedesktop.impl.portal.PermissionStore",
            "Lookup",
            Some(&("screenshot", "screenshot").to_variant()),
            None,
            gio::DBusCallFlags::NONE,
            2000,
        )
        .await
        .ok()?;
    let table = reply.try_child_value(0)?;
    let apps = table.get::<std::collections::HashMap<String, Vec<String>>>()?;
    Some(
        apps.get(config::APP_ID)
            .is_some_and(|v| v.iter().any(|p| p == "yes")),
    )
}

struct Failing(CaptureError);

impl Capturer for Failing {
    fn capture(&self) -> LocalBoxFuture<'static, Result<Frame, CaptureError>> {
        future::ready(Err(self.0.clone())).boxed_local()
    }
}

struct Fixture(std::path::PathBuf);

impl Capturer for Fixture {
    fn capture(&self) -> LocalBoxFuture<'static, Result<Frame, CaptureError>> {
        let path = self.0.clone();
        async move {
            let start = Instant::now();
            let texture = gio::spawn_blocking(move || gdk::Texture::from_filename(&path))
                .await
                .map_err(|_| CaptureError::Failed("loading the fixture crashed".into()))?
                .map_err(|e| CaptureError::Failed(format!("cannot load the fixture: {e}")))?;
            Ok(Frame {
                texture,
                elapsed: start.elapsed(),
            })
        }
        .boxed_local()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn portal_uris_are_decoded() {
        // C3: the Python app used the URI as a path.
        assert_eq!(
            portal_path("file:///home/me/My%20Pictures/Capture%20%C3%A9t%C3%A9.png"),
            Some(std::path::PathBuf::from(
                "/home/me/My Pictures/Capture été.png"
            ))
        );
        assert_eq!(portal_path("https://example.com/a.png"), None);
    }
}
