//! Copy, Save, Save As, Save and Copy, Copy File Path from the editor
//! (ED-15, E-10). The image is rendered once per action, from the same
//! nodes the canvas draws (ED-31, A10). The window closes afterwards when
//! the Close after Copy or Save preference is on; otherwise a toast
//! confirms.

use std::path::PathBuf;
use std::rc::Rc;

use adw::prelude::*;
use clipshot_core::naming::{DEFAULT_PATTERN, IfExists};
use gtk::{gdk, gio, glib};

use super::Inner;
use crate::platform::{clipboard, notify};
use crate::save;

enum Done {
    Copied(gdk::Texture),
    Saved {
        path: PathBuf,
        also_copied: bool,
        texture: gdk::Texture,
    },
    PathCopied,
}

fn options(inner: &Inner) -> save::Options {
    match inner.shared.as_ref().and_then(std::rc::Weak::upgrade) {
        Some(shared) => shared.settings().save_options(None),
        None => save::Options {
            dir: save::default_folder(),
            pattern: DEFAULT_PATTERN.to_owned(),
            if_exists: IfExists::AddNumber,
            counter: 0,
            format: clipshot_core::naming::ImageFormat::Png,
            quality: 90,
        },
    }
}

fn rendered(inner: &Inner) -> Option<gdk::Texture> {
    let texture = inner.export();
    if texture.is_none() {
        inner.toast("The image could not be drawn");
    }
    texture
}

pub fn copy(inner: &Rc<Inner>) {
    let Some(texture) = rendered(inner) else {
        return;
    };
    // Set at once, inside the key press or click (0.8).
    let set = clipboard::writer(Some(inner.window.upcast_ref())).set_texture(texture.clone());
    let weak = Rc::downgrade(inner);
    glib::spawn_future_local(async move {
        let result = set.await;
        let Some(inner) = weak.upgrade() else {
            return;
        };
        match result {
            Ok(()) => {
                log::info!("copied the annotated image");
                inner.session.borrow_mut().mark_saved();
                finished(&inner, Done::Copied(texture)).await;
            }
            Err(e) => {
                log::warn!("copy failed: {}", e.detail());
                inner.toast(&format!("Not copied. {}", e.sentence()));
            }
        }
    });
}

pub fn save(inner: &Rc<Inner>) {
    save_with(inner, false);
}

pub fn save_and_copy(inner: &Rc<Inner>) {
    save_with(inner, true);
}

fn save_with(inner: &Rc<Inner>, also_copy: bool) {
    let Some(texture) = rendered(inner) else {
        return;
    };
    let path = match save::plan(
        &options(inner),
        texture.width() as u32,
        texture.height() as u32,
    ) {
        Ok(p) => p,
        Err(err) => {
            inner.toast(&format!("Not saved. {}", err.sentence()));
            return;
        }
    };
    let copied = also_copy
        .then(|| clipboard::writer(Some(inner.window.upcast_ref())).set_texture(texture.clone()));
    let weak = Rc::downgrade(inner);
    glib::spawn_future_local(async move {
        let copy_result = match copied {
            Some(f) => f.await.map(|()| true),
            None => Ok(false),
        };
        write(weak, texture, path, copy_result).await;
    });
}

async fn write(
    weak: std::rc::Weak<Inner>,
    texture: gdk::Texture,
    path: PathBuf,
    copied: Result<bool, clipboard::ClipboardError>,
) {
    let quality = weak
        .upgrade()
        .and_then(|inner| inner.shared.as_ref().and_then(std::rc::Weak::upgrade))
        .map_or(90, |s| s.settings().image_quality());
    let result = save::save_to(texture.clone(), path, quality).await;
    let Some(inner) = weak.upgrade() else {
        return;
    };
    match (result, copied) {
        (Ok(saved), Ok(also_copied)) => {
            log::info!("saved {}", saved.path.display());
            inner.last_saved.replace(Some(saved.path.clone()));
            inner.session.borrow_mut().mark_saved();
            finished(
                &inner,
                Done::Saved {
                    path: saved.path,
                    also_copied,
                    texture,
                },
            )
            .await;
        }
        (Ok(saved), Err(e)) => {
            inner.last_saved.replace(Some(saved.path));
            inner.session.borrow_mut().mark_saved();
            inner.toast(&format!("Saved, but not copied. {}", e.sentence()));
        }
        (Err(err), _) => {
            log::warn!("save failed: {err}");
            inner.toast(&format!("Not saved. {}", err.sentence()));
        }
    }
}

pub fn save_as(inner: &Rc<Inner>) {
    let Some(texture) = rendered(inner) else {
        return;
    };
    let suggested = save::plan(
        &options(inner),
        texture.width() as u32,
        texture.height() as u32,
    )
    .ok();
    let dialog = gtk::FileDialog::builder()
        .title("Save Screenshot")
        .modal(true)
        .build();
    if let Some(p) = &suggested {
        dialog.set_initial_file(Some(&gio::File::for_path(p)));
    }
    let window = inner.window.clone();
    let weak = Rc::downgrade(inner);
    glib::spawn_future_local(async move {
        let chosen = match dialog.save_future(Some(&window)).await {
            Ok(file) => file.path(),
            Err(err) => {
                log::info!("save as: {err}");
                return;
            }
        };
        if let Some(path) = chosen {
            write(weak, texture, path, Ok(false)).await;
        }
    });
}

/// Copies the saved file's path, saving first when the marks changed.
pub fn copy_path(inner: &Rc<Inner>) {
    let unchanged = !inner.session.borrow().doc().has_unsaved_changes();
    let existing = inner.last_saved.borrow().clone().filter(|_| unchanged);
    if let Some(path) = existing {
        let set = clipboard::writer(Some(inner.window.upcast_ref()))
            .set_text(path.to_string_lossy().into_owned());
        let weak = Rc::downgrade(inner);
        glib::spawn_future_local(async move {
            let result = set.await;
            if let Some(inner) = weak.upgrade() {
                match result {
                    Ok(()) => finished(&inner, Done::PathCopied).await,
                    Err(e) => inner.toast(&format!("Not copied. {}", e.sentence())),
                }
            }
        });
        return;
    }
    let Some(texture) = rendered(inner) else {
        return;
    };
    let path = match save::plan(
        &options(inner),
        texture.width() as u32,
        texture.height() as u32,
    ) {
        Ok(p) => p,
        Err(err) => {
            inner.toast(&format!("Not saved. {}", err.sentence()));
            return;
        }
    };
    let set = clipboard::writer(Some(inner.window.upcast_ref()))
        .set_text(path.to_string_lossy().into_owned());
    let weak = Rc::downgrade(inner);
    glib::spawn_future_local(async move {
        let copied = set.await.map(|()| true);
        write(weak, texture, path, copied).await;
    });
}

/// After a copy or save: close with a notification, or confirm in a toast.
async fn finished(inner: &Rc<Inner>, done: Done) {
    let shared = inner.shared.as_ref().and_then(std::rc::Weak::upgrade);
    let texture = match &done {
        Done::Copied(t) | Done::Saved { texture: t, .. } => Some(t.clone()),
        Done::PathCopied => None,
    };
    // The notification's Save and Annotate buttons act on what was copied.
    if let (Some(shared), Some(t)) = (&shared, &texture) {
        shared.set_last_image(t.clone(), inner.session.borrow().doc().scale());
    }
    if inner.options.close_after_finish {
        if let Some(shared) = &shared
            && shared.settings().show_notifications()
            && let Some(app) = shared.app()
        {
            let thumb = match &texture {
                Some(t) => notify::thumbnail(t.clone()).await,
                None => None,
            };
            match &done {
                Done::Copied(_) => notify::copied(&app, thumb.as_ref()),
                Done::Saved {
                    path, also_copied, ..
                } => notify::saved(&app, path, *also_copied, thumb.as_ref()),
                Done::PathCopied => {}
            }
        }
        inner.close_now();
        return;
    }
    match done {
        Done::Copied(_) => inner.toast("Copied to Clipboard"),
        Done::PathCopied => inner.toast("File Path Copied"),
        Done::Saved {
            path, also_copied, ..
        } => {
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let title = if also_copied {
                format!("Saved and Copied as {name}")
            } else {
                format!("Saved as {name}")
            };
            let uri = gio::File::for_path(&path).uri().to_string();
            let toast = adw::Toast::builder()
                .title(title)
                .button_label("Show in Files")
                .action_name(format!("app.{}", crate::app::action::SHOW_IN_FILES))
                .action_target(&uri.to_variant())
                .build();
            inner.toasts.add_toast(toast);
        }
    }
}
