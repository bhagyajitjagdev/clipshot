//! Text recognition with the `tesseract` program (W-09). It is in Fedora's
//! repositories but not installed by default, so the feature says what to
//! install when it is missing.

use gtk::prelude::*;
use gtk::{gdk, gio, glib};

/// Whether `tesseract` is installed.
pub fn available() -> bool {
    glib::find_program_in_path("tesseract").is_some()
}

/// The text in `image`, recognised off the main loop; `Err` says why not
/// in one sentence.
pub async fn recognise(image: gdk::Texture) -> Result<String, String> {
    if !available() {
        return Err(
            "Text recognition needs Tesseract. Install it with: sudo dnf install tesseract".into(),
        );
    }
    let png = gio::spawn_blocking(move || image.save_to_png_bytes())
        .await
        .map_err(|_| "The image could not be prepared.".to_owned())?;
    // `stdin` and `stdout` are tesseract's names for the pipes.
    let process = gio::Subprocess::newv(
        &[
            std::ffi::OsStr::new("tesseract"),
            std::ffi::OsStr::new("stdin"),
            std::ffi::OsStr::new("stdout"),
        ],
        gio::SubprocessFlags::STDIN_PIPE
            | gio::SubprocessFlags::STDOUT_PIPE
            | gio::SubprocessFlags::STDERR_PIPE,
    )
    .map_err(|e| format!("Tesseract could not be started: {e}"))?;
    let (out, err) = process
        .communicate_future(Some(&png))
        .await
        .map_err(|e| format!("Tesseract failed: {e}"))?;
    if !process.is_successful() {
        let detail = err
            .map(|b| String::from_utf8_lossy(&b).trim().to_owned())
            .unwrap_or_default();
        log::warn!("tesseract: {detail}");
        return Err("Tesseract could not read the image.".into());
    }
    let text = out
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default();
    Ok(tidy(&text))
}

/// Trims the page-break character and blank lines tesseract adds.
fn tidy(text: &str) -> String {
    let text = text.replace('\u{c}', "");
    let lines: Vec<&str> = text.lines().map(str::trim_end).collect();
    lines.join("\n").trim().to_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tidies_tesseract_output() {
        assert_eq!(
            tidy("Hello world  \n\nSecond line\n\u{c}"),
            "Hello world\n\nSecond line"
        );
        assert_eq!(tidy("\n\u{c}"), "");
    }
}
