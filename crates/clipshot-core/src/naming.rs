//! File names for saved captures: pattern tokens and the rule for names
//! that already exist (W-03, W-06, W-07, C8).
//!
//! Tokens:
//!
//! | Token | Meaning |
//! |---|---|
//! | `%Y` `%y` | year, four or two digits |
//! | `%m` `%d` | month, day (two digits) |
//! | `%H` `%M` `%S` | hour, minute, second (two digits) |
//! | `%i` | capture counter |
//! | `%r` | six random hex digits |
//! | `%w` `%h` | width and height in pixels |
//! | `%%` | a percent sign |

use std::fmt;
use std::path::{Path, PathBuf};

/// The default pattern: "Screenshot from 2026-11-21 14-02-11".
pub const DEFAULT_PATTERN: &str = "Screenshot from %Y-%m-%d %H-%M-%S";

/// A local date and time, supplied by the caller.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Timestamp {
    pub year: i32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

/// Everything a pattern can refer to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NameInputs {
    pub time: Timestamp,
    pub counter: u64,
    pub random: u32,
    pub width: u32,
    pub height: u32,
}

impl NameInputs {
    /// Fixed values for the live example and for validation.
    pub fn example() -> Self {
        Self {
            time: Timestamp {
                year: 2026,
                month: 11,
                day: 21,
                hour: 14,
                minute: 2,
                second: 11,
            },
            counter: 1,
            random: 0x00a3_f29c,
            width: 720,
            height: 420,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternError {
    /// The name comes out empty.
    Empty,
    UnknownToken(char),
    /// The pattern ends with a lone `%`.
    TrailingPercent,
    /// File names cannot contain `/`.
    Slash,
    /// The name would start with a dot and be hidden.
    Hidden,
}

impl fmt::Display for PatternError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("The name is empty"),
            Self::UnknownToken(c) => write!(f, "%{c} is not a known token"),
            Self::TrailingPercent => f.write_str("A % sign must be followed by a token"),
            Self::Slash => f.write_str("Names cannot contain /"),
            Self::Hidden => f.write_str("Names cannot start with a dot"),
        }
    }
}

impl std::error::Error for PatternError {}

/// Fills in a pattern. The result is trimmed and checked to be usable as
/// a file name (without extension).
pub fn expand(pattern: &str, inputs: &NameInputs) -> Result<String, PatternError> {
    let t = &inputs.time;
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut chars = pattern.chars();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let token = chars.next().ok_or(PatternError::TrailingPercent)?;
        match token {
            'Y' => out.push_str(&format!("{:04}", t.year)),
            'y' => out.push_str(&format!("{:02}", t.year.rem_euclid(100))),
            'm' => out.push_str(&format!("{:02}", t.month)),
            'd' => out.push_str(&format!("{:02}", t.day)),
            'H' => out.push_str(&format!("{:02}", t.hour)),
            'M' => out.push_str(&format!("{:02}", t.minute)),
            'S' => out.push_str(&format!("{:02}", t.second)),
            'i' => out.push_str(&inputs.counter.to_string()),
            'r' => out.push_str(&format!("{:06x}", inputs.random & 0x00ff_ffff)),
            'w' => out.push_str(&inputs.width.to_string()),
            'h' => out.push_str(&inputs.height.to_string()),
            '%' => out.push('%'),
            other => return Err(PatternError::UnknownToken(other)),
        }
    }
    let name = out.trim();
    if name.is_empty() {
        return Err(PatternError::Empty);
    }
    if name.contains('/') || name.contains('\0') {
        return Err(PatternError::Slash);
    }
    if name.starts_with('.') {
        return Err(PatternError::Hidden);
    }
    Ok(name.to_owned())
}

/// Checks a pattern and gives the live example ("Example: …").
pub fn example(pattern: &str, format: ImageFormat) -> Result<String, PatternError> {
    Ok(format!(
        "{}.{}",
        expand(pattern, &NameInputs::example())?,
        format.extension()
    ))
}

/// Output formats (W-07).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ImageFormat {
    #[default]
    Png,
    Jpeg,
    Webp,
}

impl ImageFormat {
    /// The format a file name asks for by its extension; PNG otherwise.
    pub fn from_path(path: &std::path::Path) -> Self {
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "jpg" | "jpeg" => ImageFormat::Jpeg,
            "webp" => ImageFormat::Webp,
            _ => ImageFormat::Png,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            ImageFormat::Png => "png",
            ImageFormat::Jpeg => "jpg",
            ImageFormat::Webp => "webp",
        }
    }

    pub fn mime_type(self) -> &'static str {
        match self {
            ImageFormat::Png => "image/png",
            ImageFormat::Jpeg => "image/jpeg",
            ImageFormat::Webp => "image/webp",
        }
    }
}

/// What to do when the file name is taken (W-06).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum IfExists {
    #[default]
    AddNumber,
    Overwrite,
    Ask,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Destination {
    /// Write here.
    Write(PathBuf),
    /// The name is taken and the user is to be asked; this is the path
    /// that was wanted.
    Ask(PathBuf),
}

/// The path to save to in `dir`, given the wanted name and the policy for
/// names that exist. With [`IfExists::AddNumber`] the second capture of the
/// same second becomes "name (2).png", then "(3)" and so on (C8).
pub fn destination(
    dir: &Path,
    name: &str,
    format: ImageFormat,
    policy: IfExists,
    exists: impl Fn(&Path) -> bool,
) -> Destination {
    let ext = format.extension();
    let wanted = dir.join(format!("{name}.{ext}"));
    if !exists(&wanted) {
        return Destination::Write(wanted);
    }
    match policy {
        IfExists::Overwrite => Destination::Write(wanted),
        IfExists::Ask => Destination::Ask(wanted),
        IfExists::AddNumber => {
            let mut n: u64 = 2;
            loop {
                let candidate = dir.join(format!("{name} ({n}).{ext}"));
                if !exists(&candidate) {
                    return Destination::Write(candidate);
                }
                n += 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::collections::HashSet;

    fn at(second: u32) -> NameInputs {
        NameInputs {
            time: Timestamp {
                year: 2026,
                month: 1,
                day: 5,
                hour: 9,
                minute: 7,
                second,
            },
            counter: 12,
            random: 0xdead_beef,
            width: 1280,
            height: 720,
        }
    }

    #[test]
    fn default_pattern_matches_the_mockup() {
        assert_eq!(
            example(DEFAULT_PATTERN, ImageFormat::Png).unwrap(),
            "Screenshot from 2026-11-21 14-02-11.png"
        );
    }

    #[test]
    fn every_token() {
        assert_eq!(
            expand("%Y %y %m %d %H %M %S #%i %r %wx%h 100%%", &at(3)).unwrap(),
            "2026 26 01 05 09 07 03 #12 adbeef 1280x720 100%"
        );
    }

    #[test]
    fn bad_patterns_are_reported() {
        let i = at(0);
        assert_eq!(expand("shot %q", &i), Err(PatternError::UnknownToken('q')));
        assert_eq!(expand("shot %", &i), Err(PatternError::TrailingPercent));
        assert_eq!(expand("   ", &i), Err(PatternError::Empty));
        assert_eq!(expand("a/b", &i), Err(PatternError::Slash));
        assert_eq!(expand(".%Y", &i), Err(PatternError::Hidden));
        assert_eq!(expand("  shot  ", &i).unwrap(), "shot");
        assert_eq!(
            PatternError::UnknownToken('q').to_string(),
            "%q is not a known token"
        );
    }

    #[test]
    fn two_captures_in_the_same_second_get_different_names() {
        let dir = Path::new("/home/u/Pictures/Screenshots");
        let taken: RefCell<HashSet<PathBuf>> = RefCell::default();
        let save = || {
            let name = expand(DEFAULT_PATTERN, &at(11)).unwrap();
            let Destination::Write(path) =
                destination(dir, &name, ImageFormat::Png, IfExists::AddNumber, |p| {
                    taken.borrow().contains(p)
                })
            else {
                panic!("AddNumber never asks");
            };
            taken.borrow_mut().insert(path.clone());
            path
        };
        let first = save();
        let second = save();
        let third = save();
        assert_eq!(first, dir.join("Screenshot from 2026-01-05 09-07-11.png"));
        assert_eq!(
            second,
            dir.join("Screenshot from 2026-01-05 09-07-11 (2).png")
        );
        assert_eq!(
            third,
            dir.join("Screenshot from 2026-01-05 09-07-11 (3).png")
        );
    }

    #[test]
    fn other_policies() {
        let dir = Path::new("/tmp/x");
        let all = |_: &Path| true;
        assert_eq!(
            destination(dir, "a", ImageFormat::Jpeg, IfExists::Overwrite, all),
            Destination::Write(dir.join("a.jpg"))
        );
        assert_eq!(
            destination(dir, "a", ImageFormat::Webp, IfExists::Ask, all),
            Destination::Ask(dir.join("a.webp"))
        );
        assert_eq!(
            destination(dir, "a", ImageFormat::Png, IfExists::Ask, |_| false),
            Destination::Write(dir.join("a.png"))
        );
        assert_eq!(ImageFormat::Jpeg.mime_type(), "image/jpeg");
    }

    #[test]
    fn format_from_the_file_name() {
        use std::path::Path;
        assert_eq!(
            ImageFormat::from_path(Path::new("a/b.JPG")),
            ImageFormat::Jpeg
        );
        assert_eq!(
            ImageFormat::from_path(Path::new("b.jpeg")),
            ImageFormat::Jpeg
        );
        assert_eq!(
            ImageFormat::from_path(Path::new("b.webp")),
            ImageFormat::Webp
        );
        assert_eq!(ImageFormat::from_path(Path::new("b.png")), ImageFormat::Png);
        assert_eq!(ImageFormat::from_path(Path::new("noext")), ImageFormat::Png);
    }
}
