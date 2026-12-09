//! What happens after a capture: the default action, and what to copy after
//! saving (W-01, W-02, PC-02, A10). Success notifications follow the Show
//! Notifications setting (NT-06); failures are always reported.

use std::rc::Rc;

use clipshot_core::geometry::PixelRect;
use clipshot_core::settings::{AlsoCopy, DefaultAction, FormatChoice};

use crate::app::Shared;
use crate::platform::capture::Frame;
use crate::platform::{clipboard, notify};
use crate::save;

/// Runs the default action on a frame. `crop` is the selection in image
/// pixels (`None` for the whole frame); `window` is the focused window that
/// just handled the user's input, if any.
pub async fn run_default(
    shared: &Rc<Shared>,
    frame: Rc<Frame>,
    crop: Option<PixelRect>,
    window: Option<gtk::Window>,
) {
    let settings = shared.settings();
    settings.count_capture();
    let action = match settings.default_action() {
        DefaultAction::Edit => {
            eprintln!("clipshot: the editor arrives in Phase 4; copying instead");
            DefaultAction::Copy
        }
        a => a,
    };
    match action {
        DefaultAction::Copy | DefaultAction::Edit => {
            copy(shared, &frame, crop, window.as_ref()).await
        }
        DefaultAction::Save => {
            save(shared, &frame, crop, window.as_ref(), settings.also_copy()).await
        }
        DefaultAction::SaveAndCopy => {
            save(shared, &frame, crop, window.as_ref(), AlsoCopy::Image).await
        }
    }
}

/// Copies the frame as a PNG.
pub async fn copy(
    shared: &Rc<Shared>,
    frame: &Frame,
    crop: Option<PixelRect>,
    window: Option<&gtk::Window>,
) {
    let result = match save::encode(frame.texture.clone(), crop).await {
        Ok((png, _, _)) => clipboard::writer(window)
            .set_png(png)
            .await
            .map_err(|e| (e.sentence().to_owned(), e.detail())),
        Err(e) => Err((e.sentence(), e.to_string())),
    };
    let Some(app) = shared.app() else {
        return;
    };
    match result {
        Ok(()) => {
            eprintln!("clipshot: copied the capture");
            if shared.settings().show_notifications() {
                let thumb = notify::thumbnail(frame.texture.clone()).await;
                notify::copied(&app, thumb.as_ref());
            }
        }
        Err((sentence, detail)) => {
            eprintln!("clipshot: copy failed: {detail}");
            notify::failed(&app, "Screenshot Not Copied", &sentence);
        }
    }
}

/// Saves the frame with the settings' folder and name pattern, then copies
/// what `also` says, reusing the encoded PNG.
pub async fn save(
    shared: &Rc<Shared>,
    frame: &Frame,
    crop: Option<PixelRect>,
    window: Option<&gtk::Window>,
    also: AlsoCopy,
) {
    let settings = shared.settings();
    if settings.image_format() != FormatChoice::Png {
        eprintln!("clipshot: JPEG and WebP arrive in task 7.4; saving PNG");
    }
    let options = save::Options {
        dir: settings.save_folder(),
        pattern: settings.file_name_pattern(),
        if_exists: settings.if_exists(),
        counter: settings.next_file_counter(),
    };
    let result = save::save(frame.texture.clone(), crop, options).await;
    let Some(app) = shared.app() else {
        return;
    };
    let saved = match result {
        Ok(saved) => saved,
        Err(err) => {
            eprintln!("clipshot: save failed: {err}");
            notify::failed(&app, "Screenshot Not Saved", &err.sentence());
            return;
        }
    };
    eprintln!("clipshot: saved {}", saved.path.display());
    let copied = match also {
        AlsoCopy::Nothing => Ok(false),
        AlsoCopy::Image => clipboard::writer(window)
            .set_png(saved.png.clone())
            .await
            .map(|()| true),
        AlsoCopy::Path => clipboard::writer(window)
            .set_text(saved.path.to_string_lossy().into_owned())
            .await
            .map(|()| true),
    };
    match copied {
        Ok(also_copied) => {
            if shared.settings().show_notifications() {
                let thumb = notify::thumbnail(frame.texture.clone()).await;
                notify::saved(&app, &saved.path, also_copied, thumb.as_ref());
            }
        }
        Err(err) => {
            eprintln!("clipshot: saved, but copy failed: {}", err.detail());
            notify::failed(&app, "Screenshot Saved but Not Copied", err.sentence());
        }
    }
}
