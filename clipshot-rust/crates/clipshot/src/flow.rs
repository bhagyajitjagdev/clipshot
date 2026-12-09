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
use gtk::glib;
use gtk::prelude::*;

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
            log::info!("the editor arrives in Phase 4; copying instead");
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
            log::info!("copied the capture");
            if shared.settings().show_notifications() {
                let thumb = notify::thumbnail(frame.texture.clone()).await;
                notify::copied(&app, thumb.as_ref());
            }
        }
        Err((sentence, detail)) => {
            log::warn!("copy failed: {detail}");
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
        log::info!("JPEG and WebP arrive in task 7.4; saving PNG");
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
            log::warn!("save failed: {err}");
            notify::failed(&app, "Screenshot Not Saved", &err.sentence());
            return;
        }
    };
    log::info!("saved {}", saved.path.display());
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
            log::warn!("saved, but copy failed: {}", err.detail());
            notify::failed(&app, "Screenshot Saved but Not Copied", err.sentence());
        }
    }
}

/// Runs an action chosen in the overlay. Called while the overlay window is
/// still open and focused, so anything copied is set at once from that
/// window (0.8); saving happens afterwards, off the main loop.
pub fn run_overlay(
    shared: &Rc<Shared>,
    action: crate::overlay::Action,
    image: gtk::gdk::Texture,
    window: &gtk::Window,
) {
    use crate::overlay::Action;
    let settings = shared.settings();
    settings.count_capture();
    let action = match action {
        Action::Default => match settings.default_action() {
            DefaultAction::Copy => Action::Copy,
            DefaultAction::Save => Action::Save,
            DefaultAction::SaveAndCopy => Action::SaveAndCopy,
            DefaultAction::Edit => Action::Annotate,
        },
        a => a,
    };
    let action = if action == Action::Annotate {
        log::info!("the editor arrives in Phase 4; copying instead");
        Action::Copy
    } else {
        action
    };
    let also = match action {
        Action::Save => settings.also_copy(),
        Action::SaveAndCopy => AlsoCopy::Image,
        Action::SaveAndCopyPath => AlsoCopy::Path,
        _ => AlsoCopy::Nothing,
    };
    let writer = clipboard::writer(Some(window));
    match action {
        Action::Copy => {
            let set = writer.set_texture(image.clone());
            let shared = Rc::clone(shared);
            glib::spawn_future_local(async move {
                match set.await {
                    Ok(()) => {
                        log::info!("copied the selection");
                        if shared.settings().show_notifications()
                            && let Some(app) = shared.app()
                        {
                            let thumb = notify::thumbnail(image).await;
                            notify::copied(&app, thumb.as_ref());
                        }
                    }
                    Err(e) => report_copy_failure(&shared, &e),
                }
            });
        }
        Action::SaveAs => {
            let shared = Rc::clone(shared);
            glib::spawn_future_local(async move { save_as(&shared, image).await });
        }
        _ => {
            let options = save::Options {
                dir: settings.save_folder(),
                pattern: settings.file_name_pattern(),
                if_exists: settings.if_exists(),
                counter: settings.next_file_counter(),
            };
            let path = match save::plan(&options, image.width() as u32, image.height() as u32) {
                Ok(p) => p,
                Err(err) => {
                    log::warn!("save failed: {err}");
                    if let Some(app) = shared.app() {
                        notify::failed(&app, "Screenshot Not Saved", &err.sentence());
                    }
                    return;
                }
            };
            // Copy now, while the window has focus; write the file after.
            let copied = match also {
                AlsoCopy::Nothing => None,
                AlsoCopy::Image => Some(writer.set_texture(image.clone())),
                AlsoCopy::Path => Some(writer.set_text(path.to_string_lossy().into_owned())),
            };
            let shared = Rc::clone(shared);
            glib::spawn_future_local(async move {
                let copy_result = match copied {
                    Some(f) => f.await.map(|()| true),
                    None => Ok(false),
                };
                finish_save(&shared, image, path, copy_result).await;
            });
        }
    }
}

async fn finish_save(
    shared: &Rc<Shared>,
    image: gtk::gdk::Texture,
    path: std::path::PathBuf,
    copied: Result<bool, clipboard::ClipboardError>,
) {
    let Some(app) = shared.app() else {
        return;
    };
    let saved = match save::save_to(image.clone(), path).await {
        Ok(saved) => saved,
        Err(err) => {
            log::warn!("save failed: {err}");
            notify::failed(&app, "Screenshot Not Saved", &err.sentence());
            return;
        }
    };
    log::info!("saved {}", saved.path.display());
    match copied {
        Ok(also_copied) => {
            if shared.settings().show_notifications() {
                let thumb = notify::thumbnail(image).await;
                notify::saved(&app, &saved.path, also_copied, thumb.as_ref());
            }
        }
        Err(e) => {
            log::warn!("saved, but copy failed: {}", e.detail());
            notify::failed(&app, "Screenshot Saved but Not Copied", e.sentence());
        }
    }
}

/// Save As: GTK's file dialog, starting in the save folder with the
/// pattern's name (PC-05).
async fn save_as(shared: &Rc<Shared>, image: gtk::gdk::Texture) {
    let settings = shared.settings();
    let options = save::Options {
        dir: settings.save_folder(),
        pattern: settings.file_name_pattern(),
        if_exists: settings.if_exists(),
        counter: settings.next_file_counter(),
    };
    let suggested = save::plan(&options, image.width() as u32, image.height() as u32).ok();
    let dialog = gtk::FileDialog::builder()
        .title("Save Screenshot")
        .modal(true)
        .build();
    if let Some(p) = &suggested {
        dialog.set_initial_file(Some(&gtk::gio::File::for_path(p)));
    }
    let chosen = match dialog.save_future(None::<&gtk::Window>).await {
        Ok(file) => file.path(),
        Err(err) => {
            log::info!("save as: {err}");
            return;
        }
    };
    if let Some(path) = chosen {
        finish_save(shared, image, path, Ok(false)).await;
    }
}

fn report_copy_failure(shared: &Rc<Shared>, e: &clipboard::ClipboardError) {
    log::warn!("copy failed: {}", e.detail());
    if let Some(app) = shared.app() {
        notify::failed(&app, "Screenshot Not Copied", e.sentence());
    }
}
