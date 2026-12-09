//! Every in-app action, defined once: name, label, tooltip, keyboard
//! shortcut and icon (F-06). Menus, tooltips, accelerators and the
//! shortcuts window are all built from this table.
//!
//! Shortcuts use GTK's accelerator syntax. Global shortcuts belong to GNOME
//! (D4), so the capture actions have [`Shortcut::Global`] instead of keys.

/// Where an action lives; it becomes the action group prefix.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Scope {
    App,
    Overlay,
    Editor,
    History,
}

impl Scope {
    pub fn prefix(self) -> &'static str {
        match self {
            Scope::App => "app",
            Scope::Overlay => "overlay",
            Scope::Editor => "editor",
            Scope::History => "history",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shortcut {
    /// Deliberately no key.
    None,
    /// GTK accelerators; the first is the one shown.
    Keys(&'static [&'static str]),
    /// Chosen by the user in GNOME's dialog (global shortcuts).
    Global,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActionSpec {
    pub scope: Scope,
    pub name: &'static str,
    pub label: &'static str,
    pub tooltip: &'static str,
    pub shortcut: Shortcut,
    /// A bundled icon (`data/icons/scalable/actions/<icon>.svg`).
    pub icon: Option<&'static str>,
}

const fn a(
    scope: Scope,
    name: &'static str,
    label: &'static str,
    tooltip: &'static str,
    shortcut: Shortcut,
    icon: Option<&'static str>,
) -> ActionSpec {
    ActionSpec {
        scope,
        name,
        label,
        tooltip,
        shortcut,
        icon,
    }
}

use Scope::{App, Editor, History, Overlay};
use Shortcut::{Global, Keys, None as NoKey};

const fn i(name: &'static str) -> Option<&'static str> {
    Some(name)
}

pub const ACTIONS: &[ActionSpec] = &[
    // Application: tray menu, launcher actions, notification targets.
    a(
        App,
        "capture-region",
        "Capture Region",
        "Capture Region",
        Global,
        i("clipshot-camera-symbolic"),
    ),
    a(
        App,
        "capture-screen",
        "Capture Full Screen",
        "Capture Full Screen",
        Global,
        None,
    ),
    a(
        App,
        "capture-delay",
        "Capture in 3 Seconds",
        "Capture in 3 Seconds",
        Global,
        i("clipshot-timer-symbolic"),
    ),
    a(
        App,
        "show-history",
        "Show Screenshots",
        "Show Screenshots",
        NoKey,
        None,
    ),
    a(
        App,
        "open-folder",
        "Open Screenshots Folder",
        "Open Screenshots Folder",
        NoKey,
        i("clipshot-folder-symbolic"),
    ),
    a(
        App,
        "preferences",
        "Preferences",
        "Preferences (Ctrl+,)",
        Keys(&["<Control>comma"]),
        None,
    ),
    a(
        App,
        "shortcuts",
        "Keyboard Shortcuts",
        "Keyboard Shortcuts (Ctrl+?)",
        Keys(&["<Control>question"]),
        None,
    ),
    a(
        App,
        "about",
        "About Clipshot",
        "About Clipshot",
        NoKey,
        None,
    ),
    a(
        App,
        "quit",
        "Quit",
        "Quit (Ctrl+Q)",
        Keys(&["<Control>q"]),
        None,
    ),
    // Capture overlay: toolbar, More menu, keys (OV-10 to OV-13, OV-25).
    a(
        Overlay,
        "copy",
        "Copy",
        "Copy (Ctrl+C)",
        Keys(&["<Control>c"]),
        i("clipshot-copy-symbolic"),
    ),
    a(
        Overlay,
        "save",
        "Save",
        "Save (Ctrl+S)",
        Keys(&["<Control>s"]),
        i("clipshot-save-symbolic"),
    ),
    a(
        Overlay,
        "annotate",
        "Annotate",
        "Annotate (E)",
        Keys(&["e"]),
        i("clipshot-edit-symbolic"),
    ),
    a(
        Overlay,
        "more",
        "More",
        "More",
        NoKey,
        i("clipshot-more-symbolic"),
    ),
    a(
        Overlay,
        "cancel",
        "Cancel",
        "Cancel (Esc)",
        Keys(&["Escape"]),
        i("clipshot-close-symbolic"),
    ),
    a(
        Overlay,
        "save-and-copy",
        "Save and Copy",
        "Save and Copy",
        NoKey,
        None,
    ),
    a(
        Overlay,
        "save-and-copy-path",
        "Save and Copy Path",
        "Save and Copy Path",
        NoKey,
        None,
    ),
    a(
        Overlay,
        "save-as",
        "Save As…",
        "Save As… (Ctrl+Shift+S)",
        Keys(&["<Control><Shift>s"]),
        None,
    ),
    a(
        Overlay,
        "copy-text",
        "Copy Text from Image",
        "Copy Text from Image",
        NoKey,
        None,
    ),
    a(
        Overlay,
        "full-screen",
        "Capture Full Screen Instead",
        "Capture Full Screen Instead (F)",
        Keys(&["f", "<Control>a"]),
        None,
    ),
    a(
        Overlay,
        "preferences",
        "Preferences",
        "Preferences",
        NoKey,
        None,
    ),
    a(
        Overlay,
        "clear",
        "Clear Selection",
        "Clear Selection (Delete)",
        Keys(&["Delete", "BackSpace"]),
        None,
    ),
    a(
        Overlay,
        "toggle-magnifier",
        "Show Magnifier",
        "Show Magnifier (Z)",
        Keys(&["z"]),
        None,
    ),
    a(
        Overlay,
        "toggle-guides",
        "Show Guides",
        "Show Guides (G)",
        Keys(&["g"]),
        None,
    ),
    a(
        Overlay,
        "cheat-sheet",
        "Keyboard Shortcuts",
        "Keyboard Shortcuts (?)",
        Keys(&["question", "F1"]),
        None,
    ),
    // Editor header and menu (ED-02, ED-09, ED-16).
    a(
        Editor,
        "undo",
        "Undo",
        "Undo (Ctrl+Z)",
        Keys(&["<Control>z"]),
        i("clipshot-undo-symbolic"),
    ),
    a(
        Editor,
        "redo",
        "Redo",
        "Redo (Ctrl+Shift+Z)",
        Keys(&["<Control><Shift>z", "<Control>y"]),
        i("clipshot-redo-symbolic"),
    ),
    a(
        Editor,
        "copy",
        "Copy",
        "Copy (Ctrl+C)",
        Keys(&["<Control>c"]),
        i("clipshot-copy-symbolic"),
    ),
    a(
        Editor,
        "save",
        "Save",
        "Save (Ctrl+S)",
        Keys(&["<Control>s"]),
        i("clipshot-save-symbolic"),
    ),
    a(
        Editor,
        "save-as",
        "Save As…",
        "Save As… (Ctrl+Shift+S)",
        Keys(&["<Control><Shift>s"]),
        None,
    ),
    a(
        Editor,
        "save-and-copy",
        "Save and Copy",
        "Save and Copy",
        NoKey,
        None,
    ),
    a(
        Editor,
        "copy-path",
        "Copy File Path",
        "Copy File Path",
        NoKey,
        None,
    ),
    a(
        Editor,
        "menu",
        "Main Menu",
        "Main Menu (F10)",
        Keys(&["F10"]),
        i("clipshot-menu-symbolic"),
    ),
    a(
        Editor,
        "close",
        "Close",
        "Close (Ctrl+W)",
        Keys(&["<Control>w"]),
        i("clipshot-close-symbolic"),
    ),
    a(
        Editor,
        "shortcuts",
        "Keyboard Shortcuts",
        "Keyboard Shortcuts (Ctrl+?)",
        Keys(&["<Control>question"]),
        None,
    ),
    // Editor tools (ED-03, ED-14, E-08).
    a(
        Editor,
        "tool-select",
        "Select",
        "Select (V)",
        Keys(&["v"]),
        i("clipshot-select-symbolic"),
    ),
    a(
        Editor,
        "tool-rectangle",
        "Rectangle",
        "Rectangle (R)",
        Keys(&["r"]),
        i("clipshot-rect-symbolic"),
    ),
    a(
        Editor,
        "tool-ellipse",
        "Ellipse",
        "Ellipse (E)",
        Keys(&["e"]),
        i("clipshot-ellipse-symbolic"),
    ),
    a(
        Editor,
        "tool-arrow",
        "Arrow",
        "Arrow (A)",
        Keys(&["a"]),
        i("clipshot-arrow-symbolic"),
    ),
    a(
        Editor,
        "tool-line",
        "Line",
        "Line (L)",
        Keys(&["l"]),
        i("clipshot-line-symbolic"),
    ),
    a(
        Editor,
        "tool-pen",
        "Pen",
        "Pen (P)",
        Keys(&["p"]),
        i("clipshot-pen-symbolic"),
    ),
    a(
        Editor,
        "tool-highlighter",
        "Highlighter",
        "Highlighter (H)",
        Keys(&["h"]),
        i("clipshot-marker-symbolic"),
    ),
    a(
        Editor,
        "tool-text",
        "Text",
        "Text (T)",
        Keys(&["t"]),
        i("clipshot-text-symbolic"),
    ),
    a(
        Editor,
        "tool-step",
        "Step Number",
        "Step Number (N)",
        Keys(&["n"]),
        i("clipshot-step-symbolic"),
    ),
    a(
        Editor,
        "tool-redact",
        "Redact",
        "Redact (B)",
        Keys(&["b"]),
        i("clipshot-redact-symbolic"),
    ),
    a(
        Editor,
        "tool-crop",
        "Crop",
        "Crop (C)",
        Keys(&["c"]),
        i("clipshot-crop-symbolic"),
    ),
    // Editor objects and canvas (ED-06, ED-09, ED-25, ED-26, ED-32).
    a(
        Editor,
        "bring-forward",
        "Bring Forward",
        "Bring Forward (Page Up)",
        Keys(&["Page_Up"]),
        i("clipshot-up-symbolic"),
    ),
    a(
        Editor,
        "send-backward",
        "Send Backward",
        "Send Backward (Page Down)",
        Keys(&["Page_Down"]),
        i("clipshot-chev-symbolic"),
    ),
    a(
        Editor,
        "bring-to-front",
        "Bring to Front",
        "Bring to Front (Home)",
        Keys(&["Home"]),
        None,
    ),
    a(
        Editor,
        "send-to-back",
        "Send to Back",
        "Send to Back (End)",
        Keys(&["End"]),
        None,
    ),
    a(
        Editor,
        "duplicate",
        "Duplicate",
        "Duplicate (Ctrl+D)",
        Keys(&["<Control>d"]),
        i("clipshot-copy-symbolic"),
    ),
    a(
        Editor,
        "delete",
        "Delete",
        "Delete (Delete)",
        Keys(&["Delete"]),
        i("clipshot-trash-symbolic"),
    ),
    a(
        Editor,
        "thinner",
        "Thinner Stroke",
        "Thinner Stroke ([)",
        Keys(&["bracketleft"]),
        None,
    ),
    a(
        Editor,
        "thicker",
        "Thicker Stroke",
        "Thicker Stroke (])",
        Keys(&["bracketright"]),
        None,
    ),
    a(
        Editor,
        "zoom-out",
        "Zoom Out",
        "Zoom Out (Ctrl+−)",
        Keys(&["<Control>minus"]),
        i("clipshot-minus-symbolic"),
    ),
    a(
        Editor,
        "zoom-in",
        "Zoom In",
        "Zoom In (Ctrl++)",
        Keys(&["<Control>plus", "<Control>equal"]),
        i("clipshot-plus-symbolic"),
    ),
    a(
        Editor,
        "zoom-fit",
        "Best Fit",
        "Best Fit (Ctrl+0)",
        Keys(&["<Control>0"]),
        i("clipshot-fit-symbolic"),
    ),
    a(
        Editor,
        "zoom-original",
        "Original Size",
        "Original Size (Ctrl+1)",
        Keys(&["<Control>1"]),
        None,
    ),
    a(
        Editor,
        "color-1",
        "Colour 1",
        "Colour 1 (1)",
        Keys(&["1"]),
        None,
    ),
    a(
        Editor,
        "color-2",
        "Colour 2",
        "Colour 2 (2)",
        Keys(&["2"]),
        None,
    ),
    a(
        Editor,
        "color-3",
        "Colour 3",
        "Colour 3 (3)",
        Keys(&["3"]),
        None,
    ),
    a(
        Editor,
        "color-4",
        "Colour 4",
        "Colour 4 (4)",
        Keys(&["4"]),
        None,
    ),
    a(
        Editor,
        "color-5",
        "Colour 5",
        "Colour 5 (5)",
        Keys(&["5"]),
        None,
    ),
    a(
        Editor,
        "color-6",
        "Colour 6",
        "Colour 6 (6)",
        Keys(&["6"]),
        None,
    ),
    a(
        Editor,
        "color-7",
        "Colour 7",
        "Colour 7 (7)",
        Keys(&["7"]),
        None,
    ),
    a(
        Editor,
        "color-8",
        "Colour 8",
        "Colour 8 (8)",
        Keys(&["8"]),
        None,
    ),
    a(
        Editor,
        "custom-color",
        "Custom Colour",
        "Custom Colour (0)",
        Keys(&["0"]),
        None,
    ),
    a(
        Editor,
        "escape",
        "Cancel or Close",
        "Cancel or Close (Esc)",
        Keys(&["Escape"]),
        None,
    ),
    a(
        Editor,
        "confirm",
        "Edit Text or Apply Crop",
        "Edit Text or Apply Crop (Enter)",
        Keys(&["Return", "KP_Enter"]),
        None,
    ),
    a(
        Editor,
        "paste",
        "Paste Image",
        "Paste Image (Ctrl+V)",
        Keys(&["<Control>v"]),
        None,
    ),
    a(
        Editor,
        "delete-all",
        "Delete All Annotations",
        "Delete All Annotations",
        NoKey,
        i("clipshot-trash-symbolic"),
    ),
    a(
        Editor,
        "nudge-left",
        "Nudge Left",
        "Nudge Left (Left)",
        Keys(&["Left"]),
        None,
    ),
    a(
        Editor,
        "nudge-left-far",
        "Nudge Left 10 Pixels",
        "Nudge Left 10 Pixels (Shift+Left)",
        Keys(&["<Shift>Left"]),
        None,
    ),
    a(
        Editor,
        "nudge-right",
        "Nudge Right",
        "Nudge Right (Right)",
        Keys(&["Right"]),
        None,
    ),
    a(
        Editor,
        "nudge-right-far",
        "Nudge Right 10 Pixels",
        "Nudge Right 10 Pixels (Shift+Right)",
        Keys(&["<Shift>Right"]),
        None,
    ),
    a(
        Editor,
        "nudge-up",
        "Nudge Up",
        "Nudge Up (Up)",
        Keys(&["Up"]),
        None,
    ),
    a(
        Editor,
        "nudge-up-far",
        "Nudge Up 10 Pixels",
        "Nudge Up 10 Pixels (Shift+Up)",
        Keys(&["<Shift>Up"]),
        None,
    ),
    a(
        Editor,
        "nudge-down",
        "Nudge Down",
        "Nudge Down (Down)",
        Keys(&["Down"]),
        None,
    ),
    a(
        Editor,
        "nudge-down-far",
        "Nudge Down 10 Pixels",
        "Nudge Down 10 Pixels (Shift+Down)",
        Keys(&["<Shift>Down"]),
        None,
    ),
    // History window (HI-01, HI-04, HI-05).
    a(
        History,
        "new",
        "Capture Region",
        "Capture Region (Ctrl+N)",
        Keys(&["<Control>n"]),
        i("clipshot-camera-symbolic"),
    ),
    a(
        History,
        "search",
        "Search",
        "Search (Ctrl+F)",
        Keys(&["<Control>f"]),
        i("clipshot-search-symbolic"),
    ),
    a(
        History,
        "select",
        "Select Items",
        "Select Items",
        NoKey,
        i("clipshot-check-symbolic"),
    ),
    a(
        History,
        "menu",
        "Main Menu",
        "Main Menu (F10)",
        Keys(&["F10"]),
        i("clipshot-menu-symbolic"),
    ),
    a(
        History,
        "copy",
        "Copy",
        "Copy (Ctrl+C)",
        Keys(&["<Control>c"]),
        i("clipshot-copy-symbolic"),
    ),
    a(
        History,
        "annotate",
        "Annotate",
        "Annotate",
        NoKey,
        i("clipshot-edit-symbolic"),
    ),
    a(
        History,
        "show-in-files",
        "Show in Files",
        "Show in Files",
        NoKey,
        i("clipshot-folder-symbolic"),
    ),
    a(
        History,
        "copy-path",
        "Copy File Path",
        "Copy File Path",
        NoKey,
        None,
    ),
    a(
        History,
        "delete",
        "Delete",
        "Delete (Delete)",
        Keys(&["Delete"]),
        i("clipshot-trash-symbolic"),
    ),
];

pub fn find(scope: Scope, name: &str) -> Option<&'static ActionSpec> {
    ACTIONS.iter().find(|a| a.scope == scope && a.name == name)
}

/// How an accelerator is written for people: `<Control><Shift>s` is
/// "Ctrl+Shift+S". `None` for text that is not an accelerator.
pub fn key_label(accel: &str) -> Option<String> {
    let mut rest = accel;
    let mut parts: Vec<String> = Vec::new();
    while let Some(after) = rest.strip_prefix('<') {
        let (modifier, tail) = after.split_once('>')?;
        parts.push(
            match modifier {
                "Control" | "Primary" | "Ctrl" => "Ctrl",
                "Shift" => "Shift",
                "Alt" => "Alt",
                "Super" => "Super",
                _ => return None,
            }
            .to_owned(),
        );
        rest = tail;
    }
    if rest.is_empty() {
        return None;
    }
    let key = match rest {
        "Escape" => "Esc".to_owned(),
        "Page_Up" => "Page Up".to_owned(),
        "Page_Down" => "Page Down".to_owned(),
        "BackSpace" => "Backspace".to_owned(),
        "Return" | "KP_Enter" => "Enter".to_owned(),
        "comma" => ",".to_owned(),
        "question" => "?".to_owned(),
        "minus" => "−".to_owned(),
        "plus" => "+".to_owned(),
        "equal" => "=".to_owned(),
        "bracketleft" => "[".to_owned(),
        "bracketright" => "]".to_owned(),
        k if k.chars().count() == 1 => k.to_uppercase(),
        k => k.to_owned(),
    };
    parts.push(key);
    Some(parts.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::path::Path;

    #[test]
    fn every_action_has_a_label_tooltip_and_shortcut_entry() {
        let mut seen = HashSet::new();
        for action in ACTIONS {
            let id = format!("{}.{}", action.scope.prefix(), action.name);
            assert!(seen.insert(id.clone()), "{id} is listed twice");
            assert!(
                !action.name.is_empty()
                    && action
                        .name
                        .chars()
                        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-'),
                "{id}: bad name"
            );
            assert!(!action.label.trim().is_empty(), "{id} has no label");
            assert!(!action.tooltip.trim().is_empty(), "{id} has no tooltip");
            assert!(
                action.tooltip.starts_with(action.label),
                "{id}: tooltip should start with the label"
            );
            match action.shortcut {
                Shortcut::Keys(keys) => {
                    assert!(
                        !keys.is_empty(),
                        "{id}: an empty key list should be Shortcut::None"
                    );
                    for k in keys {
                        assert!(key_label(k).is_some(), "{id}: {k} is not an accelerator");
                    }
                    let shown = key_label(keys[0]).unwrap_or_default();
                    assert!(
                        action.tooltip.ends_with(&format!("({shown})")),
                        "{id}: tooltip {:?} should end with ({shown})",
                        action.tooltip
                    );
                }
                Shortcut::None | Shortcut::Global => {
                    assert!(
                        !action.tooltip.contains('('),
                        "{id}: tooltip names a key it does not have"
                    );
                }
            }
        }
    }

    #[test]
    fn global_shortcuts_are_only_the_capture_actions() {
        let global: Vec<&str> = ACTIONS
            .iter()
            .filter(|a| a.shortcut == Shortcut::Global)
            .map(|a| a.name)
            .collect();
        assert_eq!(
            global,
            vec!["capture-region", "capture-screen", "capture-delay"]
        );
    }

    #[test]
    fn every_icon_used_is_bundled() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/icons/scalable/actions");
        for action in ACTIONS {
            if let Some(icon) = action.icon {
                assert!(
                    icon.ends_with("-symbolic"),
                    "{icon} should be a symbolic icon"
                );
                let file = dir.join(format!("{icon}.svg"));
                assert!(
                    file.exists(),
                    "{}.{} uses {icon}, which is not bundled",
                    action.scope.prefix(),
                    action.name
                );
            }
        }
    }

    #[test]
    fn key_labels() {
        assert_eq!(
            key_label("<Control><Shift>s").as_deref(),
            Some("Ctrl+Shift+S")
        );
        assert_eq!(key_label("<Primary>comma").as_deref(), Some("Ctrl+,"));
        assert_eq!(key_label("Escape").as_deref(), Some("Esc"));
        assert_eq!(key_label("Page_Down").as_deref(), Some("Page Down"));
        assert_eq!(key_label("F10").as_deref(), Some("F10"));
        assert_eq!(key_label("<Control>minus").as_deref(), Some("Ctrl+−"));
        assert_eq!(key_label("<Hyper>x"), None);
        assert_eq!(key_label("<Control>"), None);
        assert!(find(Scope::Overlay, "copy").is_some());
        assert!(find(Scope::Overlay, "nope").is_none());
    }
}
