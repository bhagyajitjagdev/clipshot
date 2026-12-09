//! A clipboard provider that offers an image as `image/png` only and
//! encodes it when something reads it.
//!
//! `gdk_clipboard_set_texture` offers sixteen formats, JPEG, AVIF and WebP
//! among them, so a paste target may pick a lossy one and get a blurred
//! copy. Offering PNG alone keeps every paste pixel-exact, and GNOME's
//! clipboard keeper stores that one type after the app quits (0.8).

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;

use gtk::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct PngProvider {
        pub texture: RefCell<Option<gdk::Texture>>,
        /// Encoded on the first request and reused for later pastes.
        pub png: RefCell<Option<glib::Bytes>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for PngProvider {
        const NAME: &'static str = "ClipshotPngProvider";
        type Type = super::PngProvider;
        type ParentType = gdk::ContentProvider;
    }

    impl ObjectImpl for PngProvider {}

    impl ContentProviderImpl for PngProvider {
        fn formats(&self) -> gdk::ContentFormats {
            gdk::ContentFormats::new(&["image/png"])
        }

        fn write_mime_type_future(
            &self,
            mime_type: &str,
            stream: &gio::OutputStream,
            io_priority: glib::Priority,
        ) -> Pin<Box<dyn Future<Output = Result<(), glib::Error>> + 'static>> {
            let mime_ok = mime_type == "image/png";
            let cached = self.png.borrow().clone();
            let texture = self.texture.borrow().clone();
            let obj = self.obj().clone();
            let stream = stream.clone();
            Box::pin(async move {
                if !mime_ok {
                    return Err(glib::Error::new(
                        gio::IOErrorEnum::NotSupported,
                        "only image/png is offered",
                    ));
                }
                let png = match cached {
                    Some(png) => png,
                    None => {
                        let texture = texture.ok_or_else(|| {
                            glib::Error::new(gio::IOErrorEnum::Failed, "no image")
                        })?;
                        let png = gio::spawn_blocking(move || texture.save_to_png_bytes())
                            .await
                            .map_err(|_| {
                                glib::Error::new(gio::IOErrorEnum::Failed, "encoding crashed")
                            })?;
                        obj.imp().png.replace(Some(png.clone()));
                        png
                    }
                };
                stream
                    .write_all_future(png, io_priority)
                    .await
                    .map_err(|(_, e)| e)?;
                Ok(())
            })
        }
    }
}

glib::wrapper! {
    pub struct PngProvider(ObjectSubclass<imp::PngProvider>) @extends gdk::ContentProvider;
}

impl PngProvider {
    pub fn new(texture: gdk::Texture) -> Self {
        let provider: Self = glib::Object::new();
        provider.imp().texture.replace(Some(texture));
        provider
    }
}
