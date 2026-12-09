//! Saving captures: crop, encode once, name and write (W-03, W-06, A10, C8).
//!
//! Everything slow runs off the main loop. The encoded PNG is returned with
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
}

/// A written capture.
#[derive(Clone, Debug)]
pub struct Saved {
    pub path: PathBuf,
    #[allow(dead_code, reason = "the clipboard reuses it from task 2.6")]
    pub png: glib::Bytes,
    pub width: u32,
    pub height: u32,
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
        match naming::destination(&options.dir, &name, ImageFormat::Png, policy, |p| {
            p.exists()
        }) {
            Destination::Write(p) | Destination::Ask(p) => p,
        },
    )
}

/// Encodes `texture` and writes it to `path`, off the main loop.
pub async fn save_to(texture: gdk::Texture, path: PathBuf) -> Result<Saved, SaveError> {
    gio::spawn_blocking(move || {
        let (w, h) = (texture.width() as u32, texture.height() as u32);
        let png = texture.save_to_png_bytes();
        let dir = path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(default_folder);
        std::fs::create_dir_all(&dir).map_err(|e| SaveError::Folder(dir.clone(), e))?;
        write_file(&path, &png)?;
        Ok(Saved {
            path,
            png,
            width: w,
            height: h,
        })
    })
    .await
    .map_err(|_| SaveError::Encode("saving crashed".into()))?
}

/// Crops (if asked) and encodes a PNG, off the main loop.
pub async fn encode(
    texture: gdk::Texture,
    crop: Option<PixelRect>,
) -> Result<(glib::Bytes, u32, u32), SaveError> {
    gio::spawn_blocking(move || encode_blocking(&texture, crop))
        .await
        .map_err(|_| SaveError::Encode("the encoder crashed".into()))?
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
        let (png, width, height) = encode_blocking(&texture, crop)?;
        let inputs = NameInputs {
            time,
            counter: options.counter,
            random,
            width,
            height,
        };
        let name = naming::expand(&options.pattern, &inputs).map_err(SaveError::BadPattern)?;
        let path = write_blocking(&options.dir, &name, &png, options.if_exists)?;
        Ok(Saved {
            path,
            png,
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
) -> Result<(glib::Bytes, u32, u32), SaveError> {
    let Some(crop) = crop else {
        let (w, h) = (texture.width() as u32, texture.height() as u32);
        return Ok((texture.save_to_png_bytes(), w, h));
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
    Ok((cropped.save_to_png_bytes(), w, h))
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
    png: &[u8],
    if_exists: IfExists,
) -> Result<PathBuf, SaveError> {
    std::fs::create_dir_all(dir).map_err(|e| SaveError::Folder(dir.to_path_buf(), e))?;
    // Asking needs a window; until there is one, "ask" adds a number.
    let policy = match if_exists {
        IfExists::Ask => IfExists::AddNumber,
        p => p,
    };
    let path = match naming::destination(dir, name, ImageFormat::Png, policy, |p| p.exists()) {
        Destination::Write(p) | Destination::Ask(p) => p,
    };
    write_file(&path, png)?;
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
