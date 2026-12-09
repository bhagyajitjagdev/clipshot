//! What happens after a capture: the default action, and what to copy after
//! saving (W-01, W-02, PC-02, A10). Success notifications follow the Show
//! Notifications setting (NT-06); failures are always reported.

use std::rc::Rc;

use clipshot_core::geometry::PixelRect;
use clipshot_core::settings::{AlsoCopy, DefaultAction, FormatChoice, PresetAction};

use crate::app::Shared;
use crate::platform::capture::Frame;
use crate::platform::{clipboard, notify};
use crate::save;
use gtk::glib;
use gtk::prelude::*;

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
    scale: f64,
    window: &gtk::Window,
) {
    use crate::overlay::Action;
    let settings = shared.settings();
    settings.count_capture();
    // A preset is one of the actions below, maybe with its own folder.
    let (action, folder) = match action {
        Action::Preset(i) => {
            let Some(preset) = settings.presets().into_iter().nth(i) else {
                log::warn!("preset {i} is gone");
                return;
            };
            log::info!("preset {:?}", preset.name);
            let folder = (!preset.folder.trim().is_empty())
                .then(|| crate::settings::expand_folder(&preset.folder));
            let action = match preset.action {
                PresetAction::Copy => Action::Copy,
                PresetAction::Save => Action::Save,
                PresetAction::SaveAndCopy => Action::SaveAndCopy,
                PresetAction::SaveAndCopyPath => Action::SaveAndCopyPath,
                PresetAction::SaveAs => Action::SaveAs,
                PresetAction::Annotate => Action::Annotate,
            };
            (action, folder)
        }
        a => (a, None),
    };
    let action = match action {
        Action::Default => match settings.default_action() {
            DefaultAction::Copy => Action::Copy,
            DefaultAction::Save => Action::Save,
            DefaultAction::SaveAndCopy => Action::SaveAndCopy,
            DefaultAction::Edit => Action::Annotate,
        },
        a => a,
    };
    if action == Action::Annotate {
        // Opened once the overlay has closed, so it takes the focus.
        let shared = Rc::clone(shared);
        glib::idle_add_local_once(move || {
            shared.open_editor(crate::editor::Input {
                texture: image,
                pixels: None,
                scale,
                title: "Annotate".to_owned(),
            });
        });
        return;
    }
    if action == Action::CopyText {
        copy_text(shared, image);
        return;
    }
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
            glib::spawn_future_local(async move { save_as(&shared, image, folder).await });
        }
        _ => {
            let options = save::Options {
                dir: folder.unwrap_or_else(|| settings.save_folder()),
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
async fn save_as(
    shared: &Rc<Shared>,
    image: gtk::gdk::Texture,
    folder: Option<std::path::PathBuf>,
) {
    let settings = shared.settings();
    let options = save::Options {
        dir: folder.unwrap_or_else(|| settings.save_folder()),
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

/// Recognises the selection's text and copies it (W-09). It takes a
/// moment and the overlay closes meanwhile, so the copy is made without a
/// window (L06).
fn copy_text(shared: &Rc<Shared>, image: gtk::gdk::Texture) {
    let shared = Rc::clone(shared);
    glib::spawn_future_local(async move {
        let result = crate::platform::ocr::recognise(image).await;
        let Some(app) = shared.app() else {
            return;
        };
        match result {
            Ok(text) if text.is_empty() => notify::failed(
                &app,
                "No Text Found",
                "Tesseract found no text in the selection.",
            ),
            Ok(text) => match clipboard::writer(None).set_text(text.clone()).await {
                Ok(()) => {
                    log::info!(
                        "copied {} characters of recognised text",
                        text.chars().count()
                    );
                    if shared.settings().show_notifications() {
                        notify::text_copied(&app, &text);
                    }
                }
                Err(e) => notify::failed(&app, "Text Not Copied", e.sentence()),
            },
            Err(sentence) => {
                log::info!("text recognition: {sentence}");
                notify::failed(&app, "Text Not Copied", &sentence);
            }
        }
    });
}

fn report_copy_failure(shared: &Rc<Shared>, e: &clipboard::ClipboardError) {
    log::warn!("copy failed: {}", e.detail());
    if let Some(app) = shared.app() {
        notify::failed(&app, "Screenshot Not Copied", e.sentence());
    }
}
