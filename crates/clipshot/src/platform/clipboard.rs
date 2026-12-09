//! Putting captures and paths on the clipboard (R7, C5).
//!
//! GNOME keeps a copy of the clipboard after the owner exits (it takes one
//! MIME type, so images are offered as `image/png` only). It accepts a new
//! selection only from the focused window, and only once that window has
//! had an input event (tested in task 0.8).

use futures_util::FutureExt;
use futures_util::future::LocalBoxFuture;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ClipboardError {
    /// `wl-copy` is not installed.
    HelperMissing,
    Failed(String),
}

impl ClipboardError {
    /// One plain sentence for a notification.
    pub fn sentence(&self) -> &'static str {
        match self {
            Self::HelperMissing => {
                "Copying needs the wl-clipboard package, which is not installed."
            }
            Self::Failed(_) => "The screenshot could not be copied.",
        }
    }

    pub fn detail(&self) -> String {
        match self {
            Self::HelperMissing => "wl-copy not found".into(),
            Self::Failed(d) => d.clone(),
        }
    }
}

pub trait ClipboardWriter {
    /// An image, encoded to PNG only when something reads the clipboard.
    fn set_texture(
        &self,
        texture: gdk::Texture,
    ) -> LocalBoxFuture<'static, Result<(), ClipboardError>>;
    fn set_png(&self, png: glib::Bytes) -> LocalBoxFuture<'static, Result<(), ClipboardError>>;
    #[allow(
        dead_code,
        reason = "copying the saved file's path arrives with task 2.8"
    )]
    fn set_text(&self, text: String) -> LocalBoxFuture<'static, Result<(), ClipboardError>>;
}

/// The writer to use: the window's own clipboard when a window of ours has
/// focus and just handled the user's input, `wl-copy` otherwise.
pub fn writer(focused_window: Option<&gtk::Window>) -> Box<dyn ClipboardWriter> {
    match focused_window {
        Some(window) => Box::new(GdkWriter {
            clipboard: WidgetExt::display(window).clipboard(),
        }),
        None => Box::new(WlCopy),
    }
}

/// The toolkit's clipboard. Call only from the handler of a key press or
/// click in a focused window, or Mutter ignores it.
pub struct GdkWriter {
    clipboard: gdk::Clipboard,
}

impl ClipboardWriter for GdkWriter {
    fn set_texture(
        &self,
        texture: gdk::Texture,
    ) -> LocalBoxFuture<'static, Result<(), ClipboardError>> {
        // PNG only, encoded when read, so the copy is set at once inside the
        // input handler and every paste is pixel-exact (0.8).
        let provider = super::png_provider::PngProvider::new(texture);
        let result = self
            .clipboard
            .set_content(Some(&provider))
            .map_err(|e| ClipboardError::Failed(e.to_string()));
        futures_util::future::ready(result).boxed_local()
    }

    fn set_png(&self, png: glib::Bytes) -> LocalBoxFuture<'static, Result<(), ClipboardError>> {
        let provider = gdk::ContentProvider::for_bytes("image/png", &png);
        let result = self
            .clipboard
            .set_content(Some(&provider))
            .map_err(|e| ClipboardError::Failed(e.to_string()));
        futures_util::future::ready(result).boxed_local()
    }

    fn set_text(&self, text: String) -> LocalBoxFuture<'static, Result<(), ClipboardError>> {
        self.clipboard.set_text(&text);
        futures_util::future::ready(Ok(())).boxed_local()
    }
}

// PLATFORM-LIMIT(L06): without a focused window the clipboard can only be set by a helper that maps
// its own surface (wl-copy). Replace with a data-control client when
// caps.has_global("ext_data_control_manager_v1"). See docs/platform-limits.md#l06
/// The `wl-copy` helper. It forks into the background and keeps offering
/// the data until something else is copied.
pub struct WlCopy;

impl WlCopy {
    fn run(
        args: &'static [&'static str],
        data: glib::Bytes,
    ) -> LocalBoxFuture<'static, Result<(), ClipboardError>> {
        async move {
            let argv: Vec<&std::ffi::OsStr> = args.iter().map(std::ffi::OsStr::new).collect();
            let child =
                gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDIN_PIPE).map_err(|e| {
                    if e.matches(gio::IOErrorEnum::NotFound) || e.message().contains("No such file")
                    {
                        ClipboardError::HelperMissing
                    } else {
                        ClipboardError::Failed(format!("cannot start wl-copy: {e}"))
                    }
                })?;
            child
                .communicate_future(Some(&data))
                .await
                .map_err(|e| ClipboardError::Failed(format!("wl-copy: {e}")))?;
            if child.is_successful() {
                Ok(())
            } else {
                Err(ClipboardError::Failed(format!(
                    "wl-copy exited with {}",
                    child.exit_status()
                )))
            }
        }
        .boxed_local()
    }
}

impl ClipboardWriter for WlCopy {
    fn set_texture(
        &self,
        texture: gdk::Texture,
    ) -> LocalBoxFuture<'static, Result<(), ClipboardError>> {
        async move {
            let png = gio::spawn_blocking(move || texture.save_to_png_bytes())
                .await
                .map_err(|_| ClipboardError::Failed("encoding crashed".into()))?;
            Self::run(&["wl-copy", "--type", "image/png"], png).await
        }
        .boxed_local()
    }

    fn set_png(&self, png: glib::Bytes) -> LocalBoxFuture<'static, Result<(), ClipboardError>> {
        Self::run(&["wl-copy", "--type", "image/png"], png)
    }

    fn set_text(&self, text: String) -> LocalBoxFuture<'static, Result<(), ClipboardError>> {
        Self::run(
            &["wl-copy", "--type", "text/plain;charset=utf-8"],
            glib::Bytes::from_owned(text.into_bytes()),
        )
    }
}
