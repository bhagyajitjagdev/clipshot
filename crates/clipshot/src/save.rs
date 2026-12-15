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

/// Encodes in `format` (W-07). JPEG and WebP use pure-Rust encoders, not
/// gdk-pixbuf (L15). JPEG has no transparency, so the image is laid on
/// white; WebP is written without loss, so quality applies to JPEG only.
fn encode(
    texture: &gdk::Texture,
    format: ImageFormat,
    quality: u8,
) -> Result<glib::Bytes, SaveError> {
    if format == ImageFormat::Png {
        return Ok(texture.save_to_png_bytes());
    }
    let image = download(texture)?;
    let (w, h) = (image.width(), image.height());
    let mut out = Vec::new();
    match format {
        ImageFormat::Jpeg => {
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
            let (w, h) = (
                u16::try_from(w).map_err(|_| SaveError::Encode("too wide for JPEG".into()))?,
                u16::try_from(h).map_err(|_| SaveError::Encode("too tall for JPEG".into()))?,
            );
            jpeg_encoder::Encoder::new(&mut out, quality.clamp(1, 100))
                .encode(&rgb, w, h, jpeg_encoder::ColorType::Rgb)
                .map_err(|e| SaveError::Encode(format!("cannot write JPEG: {e}")))?;
        }
        _ => {
            image_webp::WebPEncoder::new(&mut out)
                .encode(image.data(), w, h, image_webp::ColorType::Rgba8)
                .map_err(|e| SaveError::Encode(format!("cannot write WebP: {e}")))?;
        }
    }
    Ok(glib::Bytes::from_owned(out))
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn failures_read_as_one_plain_sentence() {
        // 8.2: disk full, read-only and missing folders.
        let full = SaveError::Write(
            PathBuf::from("/x/a.png"),
            std::io::Error::from_raw_os_error(28),
        );
        assert_eq!(
            full.sentence(),
            "a.png could not be written: the disk is full."
        );
        let ro = SaveError::Folder(PathBuf::from("/x"), std::io::Error::from_raw_os_error(30));
        assert_eq!(
            ro.sentence(),
            "The folder /x cannot be used: it is read-only."
        );
        let gone = SaveError::Folder(PathBuf::from("/x"), std::io::Error::from_raw_os_error(2));
        assert_eq!(
            gone.sentence(),
            "The folder /x cannot be used: it does not exist."
        );
    }

    #[test]
    fn a_failed_write_leaves_nothing_behind() {
        let dir = std::env::temp_dir().join(format!("clipshot-ro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).expect("chmod");
        let target = dir.join("shot.png");
        let result = write_file(&target, b"png bytes");
        let left: Vec<_> = std::fs::read_dir(&dir).expect("list").collect();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let _ = std::fs::remove_dir_all(&dir);
        // Running as root would allow the write; then there is nothing to check.
        if let Err(e) = result {
            assert!(
                e.sentence().contains("permission denied"),
                "{}",
                e.sentence()
            );
            assert!(left.is_empty(), "a half-written file was left behind");
        }
    }
}
