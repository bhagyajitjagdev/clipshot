//! The settings model: every GSettings key with its type and default, the
//! schema generated from that list, and a forgiving reader for the Python
//! app's `~/.config/clipshot/config.toml` (R9, K1, K2, K3).
//!
//! `data/clipshot.gschema.xml.in` is generated from [`KEYS`] by
//! `make schema`; a test fails when the two disagree.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// The type of a key, as GSettings sees it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Bool,
    Int {
        min: i32,
        max: i32,
    },
    Str,
    /// A string limited to these values.
    Choice(&'static [&'static str]),
    StrList,
    /// Any other GVariant type, given as its type string.
    Raw(&'static str),
}

impl Kind {
    pub fn variant_type(self) -> &'static str {
        match self {
            Kind::Bool => "b",
            Kind::Int { .. } => "i",
            Kind::Str | Kind::Choice(_) => "s",
            Kind::StrList => "as",
            Kind::Raw(t) => t,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeySpec {
    pub name: &'static str,
    pub kind: Kind,
    /// The default in GVariant text format, as it appears in the schema.
    pub default: &'static str,
    pub summary: &'static str,
}

const fn key(
    name: &'static str,
    kind: Kind,
    default: &'static str,
    summary: &'static str,
) -> KeySpec {
    KeySpec {
        name,
        kind,
        default,
        summary,
    }
}

pub const DEFAULT_ACTIONS: &[&str] = &["copy", "save", "save-and-copy", "edit"];
pub const ALSO_COPY: &[&str] = &["nothing", "image", "path"];
pub const IMAGE_FORMATS: &[&str] = &["png", "jpeg", "webp"];
pub const IF_EXISTS: &[&str] = &["add-number", "overwrite", "ask"];
pub const MAGNIFIER_MODES: &[&str] = &["always", "shift", "never"];
pub const EDITOR_TOOLS: &[&str] = &[
    "select",
    "rectangle",
    "ellipse",
    "arrow",
    "line",
    "pen",
    "highlighter",
    "text",
    "step",
    "redact",
];
pub const STROKE_SIZES: &[&str] = &["small", "medium", "large"];

const COUNTER: Kind = Kind::Int {
    min: 0,
    max: i32::MAX,
};

/// Every key, in the order of the Preferences pages (PR-01 to PR-13), then
/// internal state.
pub const KEYS: &[KeySpec] = &[
    // General › After Capture
    key(
        "default-action",
        Kind::Choice(DEFAULT_ACTIONS),
        "'copy'",
        "What Enter does in the capture overlay",
    ),
    key(
        "capture-on-release",
        Kind::Bool,
        "false",
        "Run the default action as soon as the selection is made",
    ),
    key(
        "also-copy-after-save",
        Kind::Choice(ALSO_COPY),
        "'nothing'",
        "What to copy after saving",
    ),
    key(
        "show-notifications",
        Kind::Bool,
        "true",
        "Show a notification after each capture",
    ),
    // General › Saving
    key(
        "save-folder",
        Kind::Str,
        "''",
        "Folder for saved captures; empty means Pictures/Screenshots",
    ),
    key(
        "file-name-pattern",
        Kind::Str,
        DEFAULT_PATTERN_VARIANT,
        "File name pattern for saved captures",
    ),
    key(
        "image-format",
        Kind::Choice(IMAGE_FORMATS),
        "'png'",
        "Format of saved captures",
    ),
    key(
        "image-quality",
        Kind::Int { min: 1, max: 100 },
        "90",
        "Quality of JPEG and WebP files",
    ),
    key(
        "if-exists",
        Kind::Choice(IF_EXISTS),
        "'add-number'",
        "What to do when the file name is taken",
    ),
    // General › Background
    key(
        "presets",
        Kind::Raw("a(sss)"),
        "@a(sss) []",
        "Named actions in the overlay's More menu: name, action, save folder",
    ),
    key(
        "show-tray-icon",
        Kind::Bool,
        "true",
        "Show an icon in the top bar when a tray host is available",
    ),
    // Capture
    key(
        "magnifier",
        Kind::Choice(MAGNIFIER_MODES),
        "'always'",
        "When the magnifier is shown",
    ),
    key(
        "crosshair-guides",
        Kind::Bool,
        "true",
        "Show guide lines through the pointer",
    ),
    key(
        "show-hints",
        Kind::Bool,
        "true",
        "Show the hint bar in the capture overlay",
    ),
    key(
        "remember-last-selection",
        Kind::Bool,
        "false",
        "Show the previous area as an outline",
    ),
    key(
        "outline-windows",
        Kind::Bool,
        "true",
        "Outline windows on hover when the Shell extension is active",
    ),
    key(
        "delay-seconds",
        Kind::Int { min: 0, max: 60 },
        "0",
        "Seconds to wait before the screen is captured",
    ),
    // Editor
    key(
        "editor-default-tool",
        Kind::Choice(EDITOR_TOOLS),
        "'arrow'",
        "Tool selected when the editor opens",
    ),
    key(
        "editor-default-color",
        Kind::Str,
        "'#e01b24'",
        "Colour selected when the editor opens",
    ),
    key(
        "editor-text-font",
        Kind::Str,
        "'Adwaita Sans'",
        "Font for text annotations",
    ),
    key(
        "editor-stroke-size",
        Kind::Choice(STROKE_SIZES),
        "'medium'",
        "Stroke size selected when the editor opens",
    ),
    key(
        "editor-close-after-finish",
        Kind::Bool,
        "true",
        "Close the editor after Copy or Save",
    ),
    key(
        "editor-keep-tool",
        Kind::Bool,
        "true",
        "Keep the tool selected after drawing",
    ),
    key(
        "editor-remember-style",
        Kind::Bool,
        "true",
        "Remember the last style of each tool",
    ),
    // Internal state
    key(
        "captures-taken",
        COUNTER,
        "0",
        "Number of captures taken, for the first-run hints",
    ),
    key(
        "file-counter",
        COUNTER,
        "0",
        "Value of the %i token in file names",
    ),
    key(
        "last-selection",
        Kind::Raw("(sdddd)"),
        "('', 0.0, 0.0, 0.0, 0.0)",
        "Previous selection: monitor connector, x, y, width, height",
    ),
    key(
        "recent-colors",
        Kind::StrList,
        "@as []",
        "Recently used custom colours",
    ),
    key(
        "config-imported",
        Kind::Bool,
        "false",
        "Whether the old config.toml has been imported",
    ),
];

const DEFAULT_PATTERN_VARIANT: &str = "'Screenshot from %Y-%m-%d %H-%M-%S'";

pub fn find(name: &str) -> Option<&'static KeySpec> {
    KEYS.iter().find(|k| k.name == name)
}

/// The schema file, with `@APP_ID@` and `@SCHEMA_PATH@` left for the
/// install step to fill in.
pub fn schema_template() -> String {
    let mut out = String::new();
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str(
        "<!-- Generated from crates/clipshot-core/src/settings.rs by `make schema`. Do not edit. -->\n",
    );
    out.push_str("<schemalist>\n");
    out.push_str("  <schema id=\"@APP_ID@\" path=\"@SCHEMA_PATH@\">\n");
    for k in KEYS {
        let _ = writeln!(
            out,
            "    <key name=\"{}\" type=\"{}\">",
            k.name,
            k.kind.variant_type()
        );
        match k.kind {
            Kind::Choice(values) => {
                out.push_str("      <choices>\n");
                for v in values {
                    let _ = writeln!(out, "        <choice value=\"{}\"/>", escape(v));
                }
                out.push_str("      </choices>\n");
            }
            Kind::Int { min, max } => {
                let _ = writeln!(out, "      <range min=\"{min}\" max=\"{max}\"/>");
            }
            _ => {}
        }
        let _ = writeln!(out, "      <default>{}</default>", escape(k.default));
        let _ = writeln!(out, "      <summary>{}</summary>", escape(k.summary));
        out.push_str("    </key>\n");
    }
    out.push_str("  </schema>\n");
    out.push_str("</schemalist>\n");
    out
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// Values of the choice keys, with the strings the schema uses.
macro_rules! choice_enum {
    ($(#[$doc:meta])* $name:ident, $list:ident, { $($(#[$vattr:meta])* $variant:ident => $text:literal),+ $(,)? }) => {
        $(#[$doc])*
        #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
        pub enum $name { $($(#[$vattr])* $variant),+ }

        impl $name {
            pub fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text),+ }
            }

            /// Unknown text gives the schema default.
            pub fn parse(text: &str) -> Self {
                match text {
                    $($text => Self::$variant,)+
                    _ => Self::default(),
                }
            }

            pub const ALL: &'static [Self] = &[$(Self::$variant),+];

            /// The schema's choice list, for the consistency test.
            pub const CHOICES: &'static [&'static str] = $list;
        }
    };
}

choice_enum!(
    /// What Enter does in the overlay (W-01).
    DefaultAction, DEFAULT_ACTIONS, { #[default] Copy => "copy", Save => "save", SaveAndCopy => "save-and-copy", Edit => "edit" }
);
choice_enum!(
    /// What to copy after saving (W-02).
    AlsoCopy, ALSO_COPY, { #[default] Nothing => "nothing", Image => "image", Path => "path" }
);
choice_enum!(MagnifierMode, MAGNIFIER_MODES, { #[default] Always => "always", Shift => "shift", Never => "never" });
choice_enum!(FormatChoice, IMAGE_FORMATS, { #[default] Png => "png", Jpeg => "jpeg", Webp => "webp" });
choice_enum!(IfExistsChoice, IF_EXISTS, { #[default] AddNumber => "add-number", Overwrite => "overwrite", Ask => "ask" });

impl From<FormatChoice> for crate::naming::ImageFormat {
    fn from(c: FormatChoice) -> Self {
        match c {
            FormatChoice::Png => Self::Png,
            FormatChoice::Jpeg => Self::Jpeg,
            FormatChoice::Webp => Self::Webp,
        }
    }
}

impl From<IfExistsChoice> for crate::naming::IfExists {
    fn from(c: IfExistsChoice) -> Self {
        match c {
            IfExistsChoice::AddNumber => Self::AddNumber,
            IfExistsChoice::Overwrite => Self::Overwrite,
            IfExistsChoice::Ask => Self::Ask,
        }
    }
}

choice_enum!(
    /// What a preset does (W-05).
    PresetAction, PRESET_ACTIONS, {
        #[default] Copy => "copy",
        Save => "save",
        SaveAndCopy => "save-and-copy",
        SaveAndCopyPath => "save-and-copy-path",
        SaveAs => "save-as",
        Annotate => "annotate"
    }
);

pub const PRESET_ACTIONS: &[&str] = &[
    "copy",
    "save",
    "save-and-copy",
    "save-and-copy-path",
    "save-as",
    "annotate",
];

impl PresetAction {
    /// How the action reads in menus and Preferences.
    pub fn label(self) -> &'static str {
        match self {
            Self::Copy => "Copy",
            Self::Save => "Save",
            Self::SaveAndCopy => "Save and Copy",
            Self::SaveAndCopyPath => "Save and Copy File Path",
            Self::SaveAs => "Save As…",
            Self::Annotate => "Annotate",
        }
    }

    /// Whether the action writes a file, so a folder means something.
    pub fn saves(self) -> bool {
        matches!(self, Self::Save | Self::SaveAndCopy | Self::SaveAndCopyPath)
    }
}

/// A named action for the overlay's More menu, with an optional save
/// folder of its own (W-05).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Preset {
    pub name: String,
    pub action: PresetAction,
    /// Empty: the usual save folder.
    pub folder: String,
}

impl Preset {
    /// From the settings' `(name, action, folder)` tuples; unnamed ones are
    /// dropped.
    pub fn from_tuples(tuples: Vec<(String, String, String)>) -> Vec<Preset> {
        tuples
            .into_iter()
            .filter(|(name, _, _)| !name.trim().is_empty())
            .map(|(name, action, folder)| Preset {
                name: name.trim().to_owned(),
                action: PresetAction::parse(&action),
                folder,
            })
            .collect()
    }

    pub fn to_tuple(&self) -> (String, String, String) {
        (
            self.name.clone(),
            self.action.as_str().to_owned(),
            self.folder.clone(),
        )
    }
}

/// One setting to change during the import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ImportValue {
    Str(String),
}

/// The settings the old config changes: only the save folder, and only
/// when it differs from the default (the shortcuts belong to GNOME now).
pub fn import_plan(old: &OldConfig, default_folder: &Path) -> Vec<(&'static str, ImportValue)> {
    match &old.save_directory {
        Some(dir) if dir != default_folder => match dir.to_str() {
            Some(text) => vec![("save-folder", ImportValue::Str(text.to_owned()))],
            None => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// What survives from the Python app's config file.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct OldConfig {
    pub save_directory: Option<PathBuf>,
    /// Old global shortcuts as portal triggers ("LOGO+u"), usable as the
    /// preferred triggers when binding.
    pub shortcut_region: Option<String>,
    pub shortcut_fullscreen: Option<String>,
}

/// Reads the old config. Anything malformed or of the wrong type is
/// ignored, and an unreadable file gives the defaults: the import never
/// fails (K1, K2).
pub fn read_old_config(text: &str, home: &Path) -> OldConfig {
    let Ok(table) = text.parse::<toml::Table>() else {
        return OldConfig::default();
    };
    let string = |key: &str| {
        table
            .get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
    };
    let save_directory = string("save_directory").and_then(|s| {
        if let Some(rest) = s.strip_prefix("~/") {
            Some(home.join(rest))
        } else if s.starts_with('/') {
            Some(PathBuf::from(s))
        } else {
            None
        }
    });
    OldConfig {
        save_directory,
        shortcut_region: string("shortcut_region").and_then(accelerator_to_trigger),
        shortcut_fullscreen: string("shortcut_fullscreen").and_then(accelerator_to_trigger),
    }
}

/// Converts a GTK accelerator ("<Super>u", "<Primary><Shift>s") to the
/// portal's trigger format ("LOGO+u", "CTRL+SHIFT+s"). `None` for anything
/// without a key or with an unknown modifier.
pub fn accelerator_to_trigger(accel: &str) -> Option<String> {
    let mut rest = accel.trim();
    let mut parts: Vec<&str> = Vec::new();
    while let Some(after) = rest.strip_prefix('<') {
        let (modifier, tail) = after.split_once('>')?;
        parts.push(match modifier.to_ascii_lowercase().as_str() {
            "super" | "meta" => "LOGO",
            "shift" => "SHIFT",
            "control" | "ctrl" | "primary" => "CTRL",
            "alt" => "ALT",
            _ => return None,
        });
        rest = tail;
    }
    if rest.is_empty() || rest.contains(['<', '>', '+']) {
        return None;
    }
    parts.push(rest);
    Some(parts.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::naming::DEFAULT_PATTERN;

    const SCHEMA_FILE: &str = include_str!("../../../data/clipshot.gschema.xml.in");

    #[test]
    fn schema_file_matches_the_key_list() {
        assert!(
            SCHEMA_FILE == schema_template(),
            "data/clipshot.gschema.xml.in is out of date: run `make schema`"
        );
    }

    #[test]
    fn keys_are_well_formed() {
        let mut names = std::collections::HashSet::new();
        for k in KEYS {
            assert!(names.insert(k.name), "duplicate key {}", k.name);
            assert!(
                k.name
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{} is not a valid key name",
                k.name
            );
            assert!(k.name.len() <= 32, "{} is too long for GSettings", k.name);
            match k.kind {
                Kind::Bool => assert!(matches!(k.default, "true" | "false"), "{}", k.name),
                Kind::Int { min, max } => {
                    let v: i32 = k.default.parse().unwrap_or_else(|_| panic!("{}", k.name));
                    assert!((min..=max).contains(&v), "{} default out of range", k.name);
                }
                Kind::Choice(values) => {
                    let v = k.default.trim_matches('\'');
                    assert!(
                        values.contains(&v),
                        "{} default {v} is not a choice",
                        k.name
                    );
                }
                Kind::Str => assert!(
                    k.default.starts_with('\'') && k.default.ends_with('\''),
                    "{}",
                    k.name
                ),
                Kind::StrList | Kind::Raw(_) => {}
            }
        }
        assert_eq!(
            find("file-name-pattern").map(|k| k.default.trim_matches('\'')),
            Some(DEFAULT_PATTERN)
        );
    }

    #[test]
    fn old_config_from_the_python_app() {
        let home = Path::new("/home/u");
        let text = "save_directory = \"/home/u/Pictures/Screenshots\"\n\
                    shortcut_region = \"<Super>u\"\n\
                    shortcut_fullscreen = \"<Super>i\"\n";
        assert_eq!(
            read_old_config(text, home),
            OldConfig {
                save_directory: Some(PathBuf::from("/home/u/Pictures/Screenshots")),
                shortcut_region: Some("LOGO+u".into()),
                shortcut_fullscreen: Some("LOGO+i".into()),
            }
        );
        assert_eq!(
            read_old_config("save_directory = \"~/Shots\"", home).save_directory,
            Some(PathBuf::from("/home/u/Shots"))
        );
    }

    #[test]
    fn malformed_old_configs_import_as_defaults() {
        let home = Path::new("/home/u");
        // K1: an unescaped quote written by the old app.
        let broken = "save_directory = \"/home/u/My \"Shots\"\"\nshortcut_region = \"<Super>u\"\n";
        assert_eq!(read_old_config(broken, home), OldConfig::default());
        // K2: wrong types are ignored, the rest is kept.
        let typed = "save_directory = 42\nshortcut_region = [\"<Super>u\"]\nshortcut_fullscreen = \"<Super>i\"\n";
        assert_eq!(
            read_old_config(typed, home),
            OldConfig {
                save_directory: None,
                shortcut_region: None,
                shortcut_fullscreen: Some("LOGO+i".into()),
            }
        );
        assert_eq!(read_old_config("", home), OldConfig::default());
        assert_eq!(
            read_old_config("\u{0}\u{1}garbage = = =", home),
            OldConfig::default()
        );
        assert_eq!(
            read_old_config("save_directory = \"relative/path\"", home),
            OldConfig::default()
        );
    }

    #[test]
    fn choice_enums_match_the_schema() {
        fn check<T: Copy + PartialEq + std::fmt::Debug>(
            all: &[T],
            choices: &[&str],
            as_str: fn(T) -> &'static str,
            parse: fn(&str) -> T,
        ) {
            let texts: Vec<&str> = all.iter().map(|v| as_str(*v)).collect();
            assert_eq!(texts, choices);
            for v in all {
                assert_eq!(parse(as_str(*v)), *v);
            }
        }
        check(
            DefaultAction::ALL,
            DefaultAction::CHOICES,
            DefaultAction::as_str,
            DefaultAction::parse,
        );
        check(
            AlsoCopy::ALL,
            AlsoCopy::CHOICES,
            AlsoCopy::as_str,
            AlsoCopy::parse,
        );
        check(
            MagnifierMode::ALL,
            MagnifierMode::CHOICES,
            MagnifierMode::as_str,
            MagnifierMode::parse,
        );
        check(
            FormatChoice::ALL,
            FormatChoice::CHOICES,
            FormatChoice::as_str,
            FormatChoice::parse,
        );
        check(
            IfExistsChoice::ALL,
            IfExistsChoice::CHOICES,
            IfExistsChoice::as_str,
            IfExistsChoice::parse,
        );
        assert_eq!(DefaultAction::parse("nonsense"), DefaultAction::Copy);
        // The enum defaults are the schema defaults.
        assert_eq!(find("default-action").map(|k| k.default), Some("'copy'"));
        assert_eq!(
            find("also-copy-after-save").map(|k| k.default),
            Some("'nothing'")
        );
    }

    #[test]
    fn import_changes_only_a_non_default_folder() {
        let home = Path::new("/home/u");
        let default = home.join("Pictures/Screenshots");
        let same = read_old_config("save_directory = \"/home/u/Pictures/Screenshots\"", home);
        assert!(import_plan(&same, &default).is_empty());
        let other = read_old_config(
            "save_directory = \"~/Shots\"\nshortcut_region = \"<Super>u\"",
            home,
        );
        assert_eq!(
            import_plan(&other, &default),
            vec![("save-folder", ImportValue::Str("/home/u/Shots".into()))]
        );
        let broken = read_old_config("save_directory = \"/x\" \"", home);
        assert!(import_plan(&broken, &default).is_empty());
    }

    #[test]
    fn accelerators() {
        assert_eq!(
            accelerator_to_trigger("<Super>u").as_deref(),
            Some("LOGO+u")
        );
        assert_eq!(
            accelerator_to_trigger("<Primary><Shift>s").as_deref(),
            Some("CTRL+SHIFT+s")
        );
        assert_eq!(
            accelerator_to_trigger("<Alt>Print").as_deref(),
            Some("ALT+Print")
        );
        assert_eq!(accelerator_to_trigger("<Super>"), None);
        assert_eq!(accelerator_to_trigger("<Hyper>u"), None);
        assert_eq!(accelerator_to_trigger("<Super"), None);
    }

    #[test]
    fn presets_round_trip_and_skip_unnamed() {
        let presets = Preset::from_tuples(vec![
            ("Save to Desktop".into(), "save".into(), "~/Desktop".into()),
            ("  ".into(), "copy".into(), String::new()),
            ("Odd".into(), "nonsense".into(), String::new()),
        ]);
        assert_eq!(presets.len(), 2);
        assert_eq!(presets[0].action, PresetAction::Save);
        assert!(presets[0].action.saves());
        assert_eq!(presets[1].action, PresetAction::Copy);
        assert_eq!(
            presets[0].to_tuple(),
            ("Save to Desktop".into(), "save".into(), "~/Desktop".into())
        );
        assert_eq!(PresetAction::ALL.len(), PRESET_ACTIONS.len());
    }
}
