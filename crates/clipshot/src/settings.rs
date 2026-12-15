//! Typed access to the GSettings keys listed in `clipshot_core::settings`
//! (R9), and the one-time import of the old config file (K1 to K3).
//!
//! When the schema is not installed, `gio::Settings::new` would abort the
//! process (T7), so the schema is looked up first and the built-in
//! defaults are used without it.

use std::path::{Path, PathBuf};

use clipshot_core::naming::{DEFAULT_PATTERN, IfExists};
use clipshot_core::settings::{
    self as model, AlsoCopy, DefaultAction, FormatChoice, IfExistsChoice, ImportValue,
    MagnifierMode,
};
use gtk::prelude::*;
use gtk::{gio, glib};

use crate::{config, save};

/// A folder as written in the settings: `~/...` is under the home folder,
/// empty is the default save folder.
pub fn expand_folder(text: &str) -> PathBuf {
    let text = text.trim();
    if text.is_empty() {
        save::default_folder()
    } else if text == "~" {
        glib::home_dir()
    } else if let Some(rest) = text.strip_prefix("~/") {
        glib::home_dir().join(rest)
    } else {
        PathBuf::from(text)
    }
}

#[derive(Clone)]
pub struct Settings {
    inner: Option<gio::Settings>,
}

impl Settings {
    /// The app's settings, or built-in defaults if the schema is missing.
    pub fn new() -> Self {
        let found =
            gio::SettingsSchemaSource::default().and_then(|src| src.lookup(config::APP_ID, true));
        if found.is_none() {
            log::warn!(
                "settings schema {} is not installed; using defaults",
                config::APP_ID
            );
        }
        Self {
            inner: found.map(|_| gio::Settings::new(config::APP_ID)),
        }
    }

    /// Settings kept in memory only, for self-tests.
    pub fn in_memory() -> Option<Self> {
        let schema = gio::SettingsSchemaSource::default()?.lookup(config::APP_ID, true)?;
        let backend = gio::memory_settings_backend_new();
        Some(Self {
            inner: Some(gio::Settings::new_full(&schema, Some(&backend), None)),
        })
    }

    fn default_text(key: &str) -> &'static str {
        model::find(key).map(|k| k.default).unwrap_or_default()
    }

    fn bool(&self, key: &str) -> bool {
        match &self.inner {
            Some(s) => s.boolean(key),
            None => Self::default_text(key) == "true",
        }
    }

    fn int(&self, key: &str) -> i32 {
        match &self.inner {
            Some(s) => s.int(key),
            None => Self::default_text(key).parse().unwrap_or(0),
        }
    }

    fn string(&self, key: &str) -> String {
        match &self.inner {
            Some(s) => s.string(key).to_string(),
            None => Self::default_text(key).trim_matches('\'').to_owned(),
        }
    }

    fn set_int(&self, key: &str, value: i32) {
        if let Some(s) = &self.inner
            && let Err(err) = s.set_int(key, value)
        {
            log::warn!("cannot set {key}: {err}");
        }
    }

    fn set_string(&self, key: &str, value: &str) {
        if let Some(s) = &self.inner
            && let Err(err) = s.set_string(key, value)
        {
            log::warn!("cannot set {key}: {err}");
        }
    }

    fn set_bool(&self, key: &str, value: bool) {
        if let Some(s) = &self.inner
            && let Err(err) = s.set_boolean(key, value)
        {
            log::warn!("cannot set {key}: {err}");
        }
    }

    pub fn default_action(&self) -> DefaultAction {
        DefaultAction::parse(&self.string("default-action"))
    }

    pub fn also_copy(&self) -> AlsoCopy {
        AlsoCopy::parse(&self.string("also-copy-after-save"))
    }

    pub fn show_notifications(&self) -> bool {
        self.bool("show-notifications")
    }

    /// The save folder; empty means `~/Pictures/Screenshots`.
    pub fn save_folder(&self) -> PathBuf {
        expand_folder(&self.string("save-folder"))
    }

    /// Stores the save folder, under the home folder as `~/...`.
    pub fn set_save_folder(&self, path: &Path) {
        let home = glib::home_dir();
        let text = match path.strip_prefix(&home) {
            Ok(rest) if rest.as_os_str().is_empty() => "~".to_owned(),
            Ok(rest) => format!("~/{}", rest.display()),
            Err(_) => path.display().to_string(),
        };
        self.set_string("save-folder", &text);
    }

    /// How captures are saved now; `folder` overrides the save folder (a
    /// preset's own).
    pub fn save_options(&self, folder: Option<PathBuf>) -> save::Options {
        save::Options {
            dir: folder.unwrap_or_else(|| self.save_folder()),
            pattern: self.file_name_pattern(),
            if_exists: self.if_exists(),
            counter: self.next_file_counter(),
            format: self.image_format().into(),
            quality: self.image_quality(),
        }
    }

    pub fn file_name_pattern(&self) -> String {
        let p = self.string("file-name-pattern");
        if p.trim().is_empty() {
            DEFAULT_PATTERN.to_owned()
        } else {
            p
        }
    }

    pub fn image_format(&self) -> FormatChoice {
        FormatChoice::parse(&self.string("image-format"))
    }

    pub fn if_exists(&self) -> IfExists {
        IfExistsChoice::parse(&self.string("if-exists")).into()
    }

    /// Counts a capture. Hints show for the first five captures: at the
    /// fifth, Show Hints switches itself off, once (FR-05, OV-20). Turned on
    /// again later, it stays on.
    pub fn count_capture(&self) {
        let count = self.int("captures-taken").saturating_add(1);
        self.set_int("captures-taken", count);
        if count == 5 {
            self.set_bool("show-hints", false);
        }
    }

    /// The previous capture's selection: monitor connector and rectangle in
    /// global logical coordinates (CF-08, OV-27).
    pub fn last_selection(&self) -> Option<(String, clipshot_core::geometry::Rect)> {
        let v = self.inner.as_ref()?.value("last-selection");
        let (connector, x, y, w, h) = v.get::<(String, f64, f64, f64, f64)>()?;
        (w > 0.0 && h > 0.0).then(|| (connector, clipshot_core::geometry::Rect::new(x, y, w, h)))
    }

    pub fn set_last_selection(&self, connector: &str, r: clipshot_core::geometry::Rect) {
        if let Some(s) = &self.inner
            && let Err(err) = s.set_value(
                "last-selection",
                &(connector, r.x, r.y, r.w, r.h).to_variant(),
            )
        {
            log::warn!("cannot set last-selection: {err}");
        }
    }

    /// The value for the `%i` token: increments and returns.
    pub fn next_file_counter(&self) -> u64 {
        let next = self.int("file-counter").saturating_add(1);
        self.set_int("file-counter", next);
        next.max(0) as u64
    }

    /// Imports `~/.config/clipshot/config.toml` once (R9). Never fails:
    /// an unreadable or malformed file just leaves the defaults.
    pub fn import_old_config_once(&self) {
        if self.inner.is_none() || self.bool("config-imported") {
            return;
        }
        let path = glib::user_config_dir().join("clipshot").join("config.toml");
        self.import_old_config(&path);
        self.set_bool("config-imported", true);
    }

    pub fn import_old_config(&self, path: &Path) {
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        let old = model::read_old_config(&text, &glib::home_dir());
        for (key, value) in model::import_plan(&old, &save::default_folder()) {
            match value {
                ImportValue::Str(v) => self.set_string(key, &v),
            }
            log::info!("imported {key} from {}", path.display());
        }
    }

    /// Every key and its current value, for `--print-settings`.
    pub fn dump(&self) -> String {
        model::KEYS
            .iter()
            .map(|k| {
                let value = match &self.inner {
                    Some(s) => s.value(k.name).print(true).to_string(),
                    None => format!("{} (default; schema missing)", k.default),
                };
                format!("{} {value}\n", k.name)
            })
            .collect()
    }
}

/// Keys the overlay, preferences, tray and editor read (Phases 3 to 7).
#[allow(
    dead_code,
    reason = "read by the overlay, preferences and tray from Phase 3 on"
)]
impl Settings {
    pub fn gio(&self) -> Option<&gio::Settings> {
        self.inner.as_ref()
    }

    pub fn capture_on_release(&self) -> bool {
        self.bool("capture-on-release")
    }

    pub fn image_quality(&self) -> u8 {
        self.int("image-quality").clamp(1, 100) as u8
    }

    pub fn show_tray_icon(&self) -> bool {
        self.bool("show-tray-icon")
    }

    pub fn magnifier(&self) -> MagnifierMode {
        MagnifierMode::parse(&self.string("magnifier"))
    }

    pub fn crosshair_guides(&self) -> bool {
        self.bool("crosshair-guides")
    }

    pub fn show_hints(&self) -> bool {
        self.bool("show-hints")
    }

    pub fn remember_last_selection(&self) -> bool {
        self.bool("remember-last-selection")
    }

    pub fn outline_windows(&self) -> bool {
        self.bool("outline-windows")
    }

    /// The tool the editor opens with.
    pub fn editor_tool(&self) -> clipshot_core::annotation::Tool {
        let name = self.string("editor-default-tool");
        model::EDITOR_TOOLS
            .iter()
            .position(|n| *n == name)
            .and_then(|i| clipshot_core::annotation::Tool::ALL.get(i).copied())
            .unwrap_or(clipshot_core::annotation::Tool::Arrow)
    }

    pub fn editor_color(&self) -> clipshot_core::annotation::Rgba {
        clipshot_core::annotation::Rgba::from_hex(&self.string("editor-default-color"))
            .unwrap_or(clipshot_core::annotation::PALETTE[0])
    }

    pub fn editor_font(&self) -> String {
        let f = self.string("editor-text-font");
        if f.trim().is_empty() {
            "Adwaita Sans".to_owned()
        } else {
            f
        }
    }

    pub fn editor_stroke(&self) -> clipshot_core::annotation::StrokeSize {
        use clipshot_core::annotation::StrokeSize;
        match self.string("editor-stroke-size").as_str() {
            "small" => StrokeSize::Small,
            "large" => StrokeSize::Large,
            _ => StrokeSize::Medium,
        }
    }

    pub fn editor_close_after_finish(&self) -> bool {
        self.bool("editor-close-after-finish")
    }

    pub fn editor_keep_tool(&self) -> bool {
        self.bool("editor-keep-tool")
    }

    pub fn editor_remember_style(&self) -> bool {
        self.bool("editor-remember-style")
    }

    /// Custom colours picked lately, newest first (E-07).
    pub fn recent_colors(&self) -> Vec<clipshot_core::annotation::Rgba> {
        match &self.inner {
            Some(s) => s
                .strv("recent-colors")
                .iter()
                .filter_map(|c| clipshot_core::annotation::Rgba::from_hex(c))
                .collect(),
            None => Vec::new(),
        }
    }

    /// Puts `c` first in the recent colours, keeping six.
    pub fn add_recent_color(&self, c: clipshot_core::annotation::Rgba) {
        let mut list = self.recent_colors();
        list.retain(|x| *x != c);
        list.insert(0, c);
        list.truncate(6);
        let hex: Vec<String> = list.iter().map(|c| c.to_hex()).collect();
        let refs: Vec<&str> = hex.iter().map(String::as_str).collect();
        if let Some(s) = &self.inner
            && let Err(err) = s.set_strv("recent-colors", refs.as_slice())
        {
            log::warn!("cannot set recent-colors: {err}");
        }
    }

    /// The overlay's named actions (W-05).
    pub fn presets(&self) -> Vec<model::Preset> {
        let Some(s) = &self.inner else {
            return Vec::new();
        };
        s.value("presets")
            .get::<Vec<(String, String, String)>>()
            .map(model::Preset::from_tuples)
            .unwrap_or_default()
    }

    pub fn set_presets(&self, presets: &[model::Preset]) {
        let tuples: Vec<(String, String, String)> = presets.iter().map(|p| p.to_tuple()).collect();
        if let Some(s) = &self.inner
            && let Err(err) = s.set_value("presets", &tuples.to_variant())
        {
            log::warn!("cannot set presets: {err}");
        }
    }

    pub fn delay_seconds(&self) -> u32 {
        self.int("delay-seconds").clamp(0, 60) as u32
    }

    pub fn captures_taken(&self) -> u32 {
        self.int("captures-taken").max(0) as u32
    }
}
