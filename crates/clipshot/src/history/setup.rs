//! The first-run page, also shown by Setup Check: the shortcut as key caps,
//! one button to capture, and rows that report what works, each with words
//! as well as an icon (FR-01 to FR-04, HI-03, T1).

use std::rc::Rc;

use adw::prelude::*;

use crate::platform::caps::{Caps, ExtensionState};

/// What the page asks for.
#[derive(Clone, Copy, Debug)]
pub enum Cmd {
    /// Runs a test capture, so GNOME can ask for the permission.
    AllowCapture,
    ChangeShortcut,
    /// Turns on the installed but disabled Shell extension.
    TurnOnOutlines,
    Details(Topic),
    StartAtLogin(bool),
    TakeScreenshot,
}

#[derive(Clone, Copy, Debug)]
pub enum Topic {
    Outlines,
    Tray,
    TextRecognition,
    Clipboard,
}

struct Status {
    row: adw::ActionRow,
    icon: gtk::Image,
    label: gtk::Label,
}

impl Status {
    fn new(title: &str) -> Self {
        let row = adw::ActionRow::builder().title(title).build();
        let icon = gtk::Image::from_icon_name("clipshot-check-symbolic");
        row.add_prefix(&icon);
        let label = gtk::Label::new(None);
        label.add_css_class("dim-label");
        row.add_suffix(&label);
        Self { row, icon, label }
    }

    /// `ok` decides the icon and its colour; the words say the same.
    fn set(&self, ok: bool, status: &str, subtitle: &str) {
        self.icon.set_icon_name(Some(if ok {
            "clipshot-check-symbolic"
        } else {
            "clipshot-warn-symbolic"
        }));
        self.icon
            .set_css_classes(if ok { &["success"] } else { &["warning"] });
        self.label.set_label(status);
        self.label.set_visible(!status.is_empty());
        self.row.set_subtitle(subtitle);
    }
}

pub struct Setup {
    pub root: gtk::ScrolledWindow,
    keys: adw::ShortcutLabel,
    press: gtk::Box,
    no_keys: gtk::Label,
    capture: Status,
    allow: gtk::Button,
    clipboard: Status,
    clipboard_details: gtk::Button,
    shortcut: Status,
    outlines: Status,
    outlines_details: gtk::Button,
    outlines_on: gtk::Button,
    tray: Status,
    tray_details: gtk::Button,
    ocr: Status,
    ocr_details: gtk::Button,
    login: adw::SwitchRow,
    quiet: std::cell::Cell<bool>,
}

impl Setup {
    pub fn new(on: Rc<dyn Fn(Cmd)>) -> Rc<Self> {
        let page = gtk::Box::new(gtk::Orientation::Vertical, 12);
        page.set_margin_top(24);
        page.set_margin_bottom(24);
        page.set_margin_start(12);
        page.set_margin_end(12);

        // The app icon, bundled in the resource, so it shows uninstalled too.
        let icon = gtk::Image::from_icon_name(crate::config::APP_ID);
        icon.set_pixel_size(96);
        icon.add_css_class("icon-dropshadow");
        icon.set_halign(gtk::Align::Center);
        page.append(&icon);

        let title = gtk::Label::new(Some("Capture Anything, Fast"));
        title.add_css_class("title-1");
        title.set_margin_top(6);
        page.append(&title);

        // "Press [Super] [U] to select part of the screen."
        let press = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        press.set_halign(gtk::Align::Center);
        let before = gtk::Label::new(Some("Press"));
        before.add_css_class("dim-label");
        let keys = adw::ShortcutLabel::new("");
        let after = gtk::Label::new(Some("to select part of the screen."));
        after.add_css_class("dim-label");
        press.append(&before);
        press.append(&keys);
        press.append(&after);
        page.append(&press);
        let no_keys = gtk::Label::new(Some("Set a shortcut below to capture from anywhere."));
        no_keys.add_css_class("dim-label");
        page.append(&no_keys);

        let list = gtk::ListBox::new();
        list.add_css_class("boxed-list");
        list.set_selection_mode(gtk::SelectionMode::None);
        list.set_margin_top(12);

        let capture = Status::new("Screen Capture");
        let allow = gtk::Button::builder()
            .label("Allow…")
            .valign(gtk::Align::Center)
            .build();
        capture.row.add_suffix(&allow);
        list.append(&capture.row);

        let clipboard = Status::new("Clipboard");
        let clipboard_details = details_button();
        clipboard.row.add_suffix(&clipboard_details);
        list.append(&clipboard.row);

        // The keys show as text under the title: key caps beside it made
        // the title wrap on narrow windows and at small text scaling
        // (owner, 2026-12-10); the line above shows them as key caps.
        let shortcut = Status::new("Capture Region Shortcut");
        let change = gtk::Button::builder()
            .label("Change…")
            .valign(gtk::Align::Center)
            .build();
        shortcut.row.add_suffix(&change);
        list.append(&shortcut.row);

        let outlines = Status::new("Window Outlines");
        let outlines_details = details_button();
        outlines.row.add_suffix(&outlines_details);
        let outlines_on = gtk::Button::builder()
            .label("Turn On")
            .valign(gtk::Align::Center)
            .visible(false)
            .build();
        outlines_on.add_css_class("suggested-action");
        outlines.row.add_suffix(&outlines_on);
        list.append(&outlines.row);

        let tray = Status::new("Tray Icon");
        let tray_details = details_button();
        tray.row.add_suffix(&tray_details);
        list.append(&tray.row);

        // Optional, like outlines and the tray (owner, 2026-12-15).
        let ocr = Status::new("Text Recognition");
        let ocr_details = details_button();
        ocr.row.add_suffix(&ocr_details);
        list.append(&ocr.row);

        let login = adw::SwitchRow::builder()
            .title("Start at Login")
            .subtitle("Starts in the background, so the shortcuts work at once")
            .build();
        list.append(&login);

        let clamp = adw::Clamp::builder().maximum_size(520).child(&list).build();
        page.append(&clamp);

        let take = gtk::Button::builder()
            .label("Take First Screenshot")
            .halign(gtk::Align::Center)
            .css_classes(["suggested-action", "pill"])
            .margin_top(12)
            .build();
        page.append(&take);

        let root = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .child(&page)
            .vexpand(true)
            .build();

        let setup = Rc::new(Self {
            root,
            keys,
            press,
            no_keys,
            capture,
            allow: allow.clone(),
            clipboard,
            clipboard_details: clipboard_details.clone(),
            shortcut,
            outlines,
            outlines_details: outlines_details.clone(),
            outlines_on: outlines_on.clone(),
            tray,
            tray_details: tray_details.clone(),
            ocr,
            ocr_details: ocr_details.clone(),
            login: login.clone(),
            quiet: std::cell::Cell::new(false),
        });
        let send = |cmd: Cmd| {
            let on = Rc::clone(&on);
            move |_: &gtk::Button| on(cmd)
        };
        allow.connect_clicked(send(Cmd::AllowCapture));
        change.connect_clicked(send(Cmd::ChangeShortcut));
        clipboard_details.connect_clicked(send(Cmd::Details(Topic::Clipboard)));
        outlines_details.connect_clicked(send(Cmd::Details(Topic::Outlines)));
        outlines_on.connect_clicked(send(Cmd::TurnOnOutlines));
        tray_details.connect_clicked(send(Cmd::Details(Topic::Tray)));
        ocr_details.connect_clicked(send(Cmd::Details(Topic::TextRecognition)));
        take.connect_clicked(send(Cmd::TakeScreenshot));
        let weak = Rc::downgrade(&setup);
        login.connect_active_notify(move |row| {
            if let Some(setup) = weak.upgrade()
                && !setup.quiet.get()
            {
                on(Cmd::StartAtLogin(row.is_active()));
            }
        });
        setup
    }

    /// The screenshot permission: granted, refused or not asked yet.
    pub fn set_capture(&self, granted: Option<bool>) {
        match granted {
            Some(true) => {
                self.capture.set(true, "Ready", "");
                self.allow.set_visible(false);
            }
            _ => {
                self.capture.set(
                    false,
                    "",
                    "GNOME asks once, while a Clipshot window is open",
                );
                self.allow.set_visible(true);
            }
        }
    }

    pub fn set_shortcut(&self, accel: Option<&str>) {
        match accel {
            Some(a) => {
                self.keys.set_accelerator(a);
                self.press.set_visible(true);
                self.no_keys.set_visible(false);
                let text = clipshot_core::actions::key_label(a).unwrap_or_default();
                self.shortcut.set(true, "", &text);
            }
            None => {
                self.press.set_visible(false);
                self.no_keys.set_visible(true);
                self.shortcut.set(false, "Not Set", "");
            }
        }
    }

    /// `helper`: the copy helper for windowless copies is installed.
    pub fn set_clipboard(&self, helper: bool) {
        if helper {
            self.clipboard.set(true, "Ready", "");
        } else {
            self.clipboard
                .set(false, "", "Copying from a notification needs wl-copy");
        }
        self.clipboard_details.set_visible(!helper);
    }

    pub fn set_caps(&self, caps: &Caps) {
        self.set_desktop(&caps.extension.state, caps.tray_host);
    }

    /// The extension's state and whether a tray host runs.
    pub fn set_desktop(&self, extension: &ExtensionState, tray_host: bool) {
        let (ok, subtitle) = match extension {
            ExtensionState::Active => (true, ""),
            ExtensionState::Inactive => (false, "The Clipshot Shell extension is turned off"),
            ExtensionState::NeedsLogin => (false, "Log out and back in to finish installing it"),
            ExtensionState::OutOfDate => (false, "The Clipshot Shell extension needs an update"),
            ExtensionState::Error => (false, "The Clipshot Shell extension failed to start"),
            _ => (false, "Extension not installed. Clipshot works without it"),
        };
        let off = *extension == ExtensionState::Inactive;
        self.outlines
            .set(ok, if ok { "Ready" } else { "" }, subtitle);
        self.outlines_details.set_visible(!ok && !off);
        self.outlines_on.set_visible(off);
        if tray_host {
            self.tray.set(true, "Ready", "");
        } else {
            self.tray
                .set(false, "", "Extension not found. Clipshot works without it");
        }
        self.tray_details.set_visible(!tray_host);
    }

    /// The languages Tesseract reads, or `None` when it is not installed
    /// (W-09).
    pub fn set_text_recognition(&self, languages: Option<&[String]>) {
        match languages {
            Some(langs) => {
                let subtitle = if langs.is_empty() {
                    "No language data installed".to_owned()
                } else {
                    langs.join(", ")
                };
                self.ocr.set(
                    !langs.is_empty(),
                    if langs.is_empty() { "" } else { "Ready" },
                    &subtitle,
                );
                self.ocr_details.set_visible(langs.is_empty());
            }
            None => {
                self.ocr
                    .set(false, "", "Install Tesseract to copy text from screenshots");
                self.ocr_details.set_visible(true);
            }
        }
    }

    pub fn set_login(&self, on: bool) {
        self.quiet.set(true);
        self.login.set_active(on);
        self.quiet.set(false);
    }
}

fn details_button() -> gtk::Button {
    gtk::Button::builder()
        .label("Details")
        .valign(gtk::Align::Center)
        .build()
}

/// The words behind each Details button.
pub fn details(topic: Topic) -> (&'static str, &'static str) {
    match topic {
        Topic::Outlines => (
            "Window Outlines",
            "Outlining the window under the pointer, so one click captures it, needs the \
             Clipshot GNOME Shell extension. Everything else works without it.",
        ),
        Topic::TextRecognition => (
            "Text Recognition",
            "Copy Text from Image, in the capture overlay's More menu, reads text with the \
             Tesseract program, which is not installed by default. Install it with: \
             sudo dnf install tesseract. English comes with it; other languages are in \
             the tesseract-langpack packages.",
        ),
        Topic::Tray => (
            "Tray Icon",
            "A tray icon needs the AppIndicator and KStatusNotifierItem Support extension. \
             Clipshot works without it: capture with the shortcuts, and open this window \
             from the app grid.",
        ),
        Topic::Clipboard => (
            "Clipboard",
            "Copies made in a Clipshot window always work. Copying from a notification \
             button, when no Clipshot window is open, needs the wl-copy program \
             (the wl-clipboard package).",
        ),
    }
}
