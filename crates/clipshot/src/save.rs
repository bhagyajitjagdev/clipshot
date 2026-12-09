//! Saving captures: crop, encode once, name and write (W-03, W-06, A10, C8).
//!
//! Everything slow runs off the main loop. An encoded PNG is returned with
//! the path so the clipboard can reuse it instead of encoding again.

use std::fmt;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use clipshot_core::geometry::PixelRect;
use clipshot_core::naming::{
    self, Destination, IfExists, ImageFormat, NameInputs, PatternError, Timestamp,
};
use clipshot_core::pixels::Image;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};

/// How a capture is named and where it goes.
#[derive(Clone, Debug)]
pub struct Options {
    pub dir: PathBuf,
    pub pattern: String,
    pub if_exists: IfExists,
    pub counter: u64,
    /// The file format, and the quality of JPEG and WebP files (W-07).
    pub format: ImageFormat,
    pub quality: u8,
}

/// A written capture.
#[derive(Clone, Debug)]
pub struct Saved {
    pub path: PathBuf,
    /// The file's bytes when it is a PNG, for the clipboard to reuse.
    pub png: Option<glib::Bytes>,
    pub width: u32,
    pub height: u32,
}

/// Encodes in `format`; JPEG and WebP through GdkPixbuf at `quality`
/// (W-07). JPEG has no transparency, so the image is laid on white.
fn encode(
    texture: &gdk::Texture,
    format: ImageFormat,
    quality: u8,
) -> Result<glib::Bytes, SaveError> {
    use gtk::gdk_pixbuf::{Colorspace, Pixbuf};
    if format == ImageFormat::Png {
        return Ok(texture.save_to_png_bytes());
    }
    let image = download(texture)?;
    let (w, h) = (image.width() as i32, image.height() as i32);
    let (data, alpha, stride) = if format == ImageFormat::Jpeg {
        let rgb: Vec<u8> = image
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .flat_map(|p| {
                let a = u32::from(p[3]);
                let over = |c: u8| ((u32::from(c) * a + 255 * (255 - a) + 127) / 255) as u8;
                [over(p[0]), over(p[1]), over(p[2])]
            })
            .collect();
        (rgb, false, w * 3)
    } else {
        (image.into_data(), true, w * 4)
    };
    let pixbuf = Pixbuf::from_bytes(
        &glib::Bytes::from_owned(data),
        Colorspace::Rgb,
        alpha,
        8,
        w,
        h,
        stride,
    );
    let kind = if format == ImageFormat::Jpeg {
        "jpeg"
    } else {
        "webp"
    };
    let q = quality.clamp(1, 100).to_string();
    pixbuf
        .save_to_bufferv(kind, &[("quality", q.as_str())])
        .map(glib::Bytes::from_owned)
        .map_err(|e| SaveError::Encode(format!("cannot write {kind}: {e}")))
}

#[derive(Debug)]
pub enum SaveError {
    BadPattern(PatternError),
    Encode(String),
    Folder(PathBuf, std::io::Error),
    Write(PathBuf, std::io::Error),
}

impl SaveError {
    /// One plain sentence for a notification.
    pub fn sentence(&self) -> String {
        match self {
            Self::BadPattern(e) => format!("The file name pattern is not valid: {e}."),
            Self::Encode(_) => "The screenshot could not be encoded.".into(),
            Self::Folder(dir, e) => format!(
                "The folder {} cannot be used: {}.",
                dir.display(),
                io_reason(e)
            ),
            Self::Write(path, e) => format!(
                "{} could not be written: {}.",
                file_name(path),
                io_reason(e)
            ),
        }
    }
}

impl fmt::Display for SaveError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadPattern(e) => write!(f, "bad file name pattern: {e}"),
            Self::Encode(e) => write!(f, "encoding failed: {e}"),
            Self::Folder(dir, e) => write!(f, "folder {}: {e}", dir.display()),
            Self::Write(path, e) => write!(f, "writing {}: {e}", path.display()),
        }
    }
}

fn io_reason(e: &std::io::Error) -> &'static str {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => "permission denied",
        std::io::ErrorKind::StorageFull => "the disk is full",
        std::io::ErrorKind::ReadOnlyFilesystem => "it is read-only",
        std::io::ErrorKind::NotFound => "it does not exist",
        _ => "an input or output error",
    }
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// `~/Pictures/Screenshots`, or `~/Screenshots` without a Pictures folder.
pub fn default_folder() -> PathBuf {
    glib::user_special_dir(glib::UserDirectory::Pictures)
        .unwrap_or_else(glib::home_dir)
        .join("Screenshots")
}

/// The local time, for file names.
pub fn now() -> Timestamp {
    match glib::DateTime::now_local() {
        Ok(t) => Timestamp {
            year: t.year(),
            month: t.month() as u32,
            day: t.day_of_month() as u32,
            hour: t.hour() as u32,
            minute: t.minute() as u32,
            second: t.second() as u32,
        },
        Err(_) => Timestamp {
            year: 1970,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        },
    }
}

/// Works out the file a capture of `width` x `height` will be saved as,
/// at once, so its path can be copied before the file is written.
pub fn plan(options: &Options, width: u32, height: u32) -> Result<PathBuf, SaveError> {
    let inputs = NameInputs {
        time: now(),
        counter: options.counter,
        random: glib::random_int(),
        width,
        height,
    };
    let name = naming::expand(&options.pattern, &inputs).map_err(SaveError::BadPattern)?;
    let policy = match options.if_exists {
        IfExists::Ask => IfExists::AddNumber,
        p => p,
    };
    Ok(
        match naming::destination(&options.dir, &name, options.format, policy, |p| p.exists()) {
            Destination::Write(p) | Destination::Ask(p) => p,
        },
    )
}

/// Encodes `texture` in the format its file name asks for (Save As with a
/// typed `.jpg` gives a JPEG) and writes it to `path`, off the main loop.
pub async fn save_to(
    texture: gdk::Texture,
    path: PathBuf,
    quality: u8,
) -> Result<Saved, SaveError> {
    gio::spawn_blocking(move || {
        let (w, h) = (texture.width() as u32, texture.height() as u32);
        let format = ImageFormat::from_path(&path);
        let bytes = encode(&texture, format, quality)?;
        let dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(default_folder);
        std::fs::create_dir_all(&dir).map_err(|e| SaveError::Folder(dir.clone(), e))?;
        write_file(&path, &bytes)?;
        Ok(Saved {
            path,
            png: (format == ImageFormat::Png).then_some(bytes),
            width: w,
            height: h,
        })
    })
    .await
    .map_err(|_| SaveError::Encode("saving crashed".into()))?
}

/// Crops, encodes, names and writes a capture, off the main loop.
pub async fn save(
    texture: gdk::Texture,
    crop: Option<PixelRect>,
    options: Options,
) -> Result<Saved, SaveError> {
    let time = now();
    let random = glib::random_int();
    gio::spawn_blocking(move || {
        let (bytes, width, height) =
            encode_blocking(&texture, crop, options.format, options.quality)?;
        let inputs = NameInputs {
            time,
            counter: options.counter,
            random,
            width,
            height,
        };
        let name = naming::expand(&options.pattern, &inputs).map_err(SaveError::BadPattern)?;
        let path = write_blocking(
            &options.dir,
            &name,
            &bytes,
            options.if_exists,
            options.format,
        )?;
        Ok(Saved {
            path,
            png: (options.format == ImageFormat::Png).then_some(bytes),
            width,
            height,
        })
    })
    .await
    .map_err(|_| SaveError::Encode("saving crashed".into()))?
}

fn encode_blocking(
    texture: &gdk::Texture,
    crop: Option<PixelRect>,
    format: ImageFormat,
    quality: u8,
) -> Result<(glib::Bytes, u32, u32), SaveError> {
    let Some(crop) = crop else {
        let (w, h) = (texture.width() as u32, texture.height() as u32);
        return Ok((encode(texture, format, quality)?, w, h));
    };
    let image = download(texture)?;
    let part = image
        .crop(crop)
        .ok_or_else(|| SaveError::Encode("the selection is outside the capture".into()))?;
    let (w, h) = (part.width(), part.height());
    let stride = part.stride();
    let bytes = glib::Bytes::from_owned(part.into_data());
    let cropped = gdk::MemoryTexture::new(
        w as i32,
        h as i32,
        gdk::MemoryFormat::R8g8b8a8,
        &bytes,
        stride,
    );
    Ok((encode(cropped.upcast_ref(), format, quality)?, w, h))
}

/// The texture's pixels as straight-alpha RGBA.
pub fn download(texture: &gdk::Texture) -> Result<Image, SaveError> {
    let mut downloader = gdk::TextureDownloader::new(texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = downloader.download_bytes();
    let (w, h) = (texture.width() as u32, texture.height() as u32);
    let row = w as usize * 4;
    let data = if stride == row {
        bytes.to_vec()
    } else {
        bytes
            .chunks(stride)
            .take(h as usize)
            .flat_map(|line| &line[..row.min(line.len())])
            .copied()
            .collect()
    };
    Image::from_rgba(w, h, data).map_err(|e| SaveError::Encode(e.to_string()))
}

/// Writes through a temporary file in the same folder, so a failed write
/// never leaves a half-written capture under the real name.
fn write_blocking(
    dir: &Path,
    name: &str,
    bytes: &[u8],
    if_exists: IfExists,
    format: ImageFormat,
) -> Result<PathBuf, SaveError> {
    std::fs::create_dir_all(dir).map_err(|e| SaveError::Folder(dir.to_path_buf(), e))?;
    // Asking needs a window; until there is one, "ask" adds a number.
    let policy = match if_exists {
        IfExists::Ask => IfExists::AddNumber,
        p => p,
    };
    let path = match naming::destination(dir, name, format, policy, |p| p.exists()) {
        Destination::Write(p) | Destination::Ask(p) => p,
    };
    write_file(&path, bytes)?;
    Ok(path)
}

/// Writes through a temporary file in the same folder and renames it.
fn write_file(path: &Path, png: &[u8]) -> Result<(), SaveError> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let temp = dir.join(format!(".{}.part", file_name(path)));
    let result = (|| {
        let mut file = std::fs::File::create(&temp)?;
        file.write_all(png)?;
        file.sync_all()?;
        std::fs::rename(&temp, path)
    })();
    if let Err(e) = result {
        let _ = std::fs::remove_file(&temp);
        return Err(SaveError::Write(path.to_path_buf(), e));
    }
    Ok(())
}
