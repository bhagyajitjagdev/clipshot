//! Preferences (PR-01 to PR-06, PR-08, PR-10 to PR-13, PR-15, PR-16): one
//! dialog with four pages whose rows apply at once, the keyboard shortcuts
//! window, and About.

use std::rc::Rc;

use adw::prelude::*;
use clipshot_core::actions::{ACTIONS, Scope, Shortcut};
use clipshot_core::annotation::{PALETTE, Rgba};
use clipshot_core::naming::{self, NameInputs};
use clipshot_core::settings as model;
use gtk::{gio, glib};

use crate::app::{Shared, action};
use crate::platform::{autostart, caps};
use crate::settings::Settings;

/// Opens Preferences over the active window, or on its own when no window
/// is open (PR-08).
pub fn present(shared: &Rc<Shared>) {
    let dialog = build(shared.settings(), Some(shared));
    let parent = shared.app().and_then(|a| a.active_window());
    dialog.present(parent.as_ref());
}

/// The dialog, its rows bound to `settings`.
pub fn build(settings: &Settings, shared: Option<&Rc<Shared>>) -> adw::PreferencesDialog {
    let dialog = adw::PreferencesDialog::builder()
        .title("Preferences")
        .search_enabled(true)
        .content_width(640)
        .content_height(700)
        .build();
    let gs = settings.gio().cloned();
    dialog.add(&general(settings, gs.as_ref()));
    dialog.add(&capture(gs.as_ref()));
    dialog.add(&shortcuts(shared));
    dialog.add(&editor(gs.as_ref()));

    // What the desktop offers fills in some subtitles.
    let weak = dialog.downgrade();
    glib::spawn_future_local(async move {
        let caps = caps::Caps::probe().await;
        if let Some(dialog) = weak.upgrade() {
            apply_caps(&dialog, &caps);
        }
    });
    dialog
}

// ----- rows -----

/// A switch bound to a boolean key; the key is also its widget name, so
/// the self-test can find it.
fn switch(gs: Option<&gio::Settings>, key: &str, title: &str, subtitle: &str) -> adw::SwitchRow {
    let row = adw::SwitchRow::builder()
        .title(title)
        .subtitle(subtitle)
        .name(key)
        .build();
    if let Some(gs) = gs {
        gs.bind(key, &row, "active").build();
    }
    row
}

/// A choice between labelled values of a string key.
fn combo(
    gs: Option<&gio::Settings>,
    key: &'static str,
    title: &str,
    choices: &'static [(&'static str, &'static str)],
) -> adw::ComboRow {
    let labels: Vec<&str> = choices.iter().map(|(_, l)| *l).collect();
    let row = adw::ComboRow::builder()
        .title(title)
        .model(&gtk::StringList::new(&labels))
        .name(key)
        .build();
    let Some(gs) = gs.cloned() else {
        return row;
    };
    let index = move |gs: &gio::Settings| {
        let value = gs.string(key);
        choices
            .iter()
            .position(|(v, _)| *v == value.as_str())
            .unwrap_or(0) as u32
    };
    row.set_selected(index(&gs));
    {
        let gs = gs.clone();
        row.connect_selected_notify(move |row| {
            if let Some((value, _)) = choices.get(row.selected() as usize)
                && gs.string(key).as_str() != *value
                && let Err(e) = gs.set_string(key, value)
            {
                log::warn!("cannot set {key}: {e}");
            }
        });
    }
    let weak = row.downgrade();
    gs.connect_changed(Some(key), move |gs, _| {
        if let Some(row) = weak.upgrade() {
            let i = index(gs);
            if row.selected() != i {
                row.set_selected(i);
            }
        }
    });
    row
}

fn group(title: &str, description: &str) -> adw::PreferencesGroup {
    adw::PreferencesGroup::builder()
        .title(title)
        .description(description)
        .build()
}

// ----- pages -----

const DEFAULT_ACTIONS: &[(&str, &str)] = &[
    ("copy", "Copy to Clipboard"),
    ("save", "Save"),
    ("save-and-copy", "Save and Copy"),
    ("edit", "Annotate"),
];
const ALSO_COPY: &[(&str, &str)] = &[
    ("nothing", "Nothing"),
    ("image", "The Image"),
    ("path", "The File Path"),
];
const FORMATS: &[(&str, &str)] = &[("png", "PNG"), ("jpeg", "JPEG"), ("webp", "WebP")];
// "Ask" needs a window to ask from; until then it is not offered.
const IF_EXISTS: &[(&str, &str)] = &[("add-number", "Add a Number"), ("overwrite", "Replace")];
const MAGNIFIER: &[(&str, &str)] = &[
    ("always", "Always"),
    ("shift", "While Shift Is Held"),
    ("never", "Never"),
];
const STROKES: &[(&str, &str)] = &[("small", "Small"), ("medium", "Medium"), ("large", "Large")];
const TOOLS: &[(&str, &str)] = &[
    ("select", "Select"),
    ("rectangle", "Rectangle"),
    ("ellipse", "Ellipse"),
    ("arrow", "Arrow"),
    ("line", "Line"),
    ("pen", "Pen"),
    ("highlighter", "Highlighter"),
    ("text", "Text"),
    ("step", "Step Number"),
    ("redact", "Redact"),
];

fn general(settings: &Settings, gs: Option<&gio::Settings>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title("General")
        .name("general")
        .icon_name("clipshot-camera-symbolic")
        .build();

    let after = group("After Capture", "");
    after.add(&combo(
        gs,
        "default-action",
        "Default Action",
        DEFAULT_ACTIONS,
    ));
    after.add(&switch(
        gs,
        "capture-on-release",
        "Capture on Release",
        "Run the default action as soon as the selection is made. Hold Alt while letting go to keep the toolbar",
    ));
    after.add(&combo(
        gs,
        "also-copy-after-save",
        "After Saving, Also Copy",
        ALSO_COPY,
    ));
    after.add(&switch(gs, "show-notifications", "Show Notifications", ""));
    page.add(&after);

    let saving = group("Saving", "");
    let folder = adw::ActionRow::builder()
        .title("Save Folder")
        .subtitle(display_folder(&settings.save_folder()))
        .build();
    let choose = gtk::Button::builder()
        .icon_name("clipshot-folder-symbolic")
        .tooltip_text("Choose Folder")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    folder.add_suffix(&choose);
    folder.set_activatable_widget(Some(&choose));
    {
        let settings = settings.clone();
        choose.connect_clicked(move |b| {
            let dialog = gtk::FileDialog::builder()
                .title("Choose the Save Folder")
                .initial_folder(&gio::File::for_path(settings.save_folder()))
                .modal(true)
                .build();
            let parent = b.root().and_downcast::<gtk::Window>();
            let settings = settings.clone();
            glib::spawn_future_local(async move {
                if let Ok(f) = dialog.select_folder_future(parent.as_ref()).await
                    && let Some(path) = f.path()
                {
                    settings.set_save_folder(&path);
                }
            });
        });
    }
    if let Some(gs) = gs {
        let weak = folder.downgrade();
        let settings = settings.clone();
        gs.connect_changed(Some("save-folder"), move |_, _| {
            if let Some(row) = weak.upgrade() {
                row.set_subtitle(&display_folder(&settings.save_folder()));
            }
        });
    }
    saving.add(&folder);
    saving.add(&name_row(settings, gs));
    let format = combo(gs, "image-format", "Format", FORMATS);
    saving.add(&format);
    // The WebP encoder writes lossless files, so the quality applies to
    // JPEG only (W-07).
    let quality = adw::SpinRow::builder()
        .title("JPEG Quality")
        .subtitle("WebP files are saved without loss")
        .adjustment(&gtk::Adjustment::new(90.0, 1.0, 100.0, 1.0, 10.0, 0.0))
        .name("image-quality")
        .build();
    if let Some(gs) = gs.cloned() {
        quality.set_value(f64::from(gs.int("image-quality")));
        {
            let gs = gs.clone();
            quality.connect_value_notify(move |row| {
                let v = row.value().round() as i32;
                if gs.int("image-quality") != v
                    && let Err(e) = gs.set_int("image-quality", v)
                {
                    log::warn!("cannot set image-quality: {e}");
                }
            });
        }
        let jpeg = |gs: &gio::Settings| gs.string("image-format").as_str() == "jpeg";
        quality.set_sensitive(jpeg(&gs));
        let weak = quality.downgrade();
        gs.connect_changed(Some("image-format"), move |gs, _| {
            if let Some(row) = weak.upgrade() {
                row.set_sensitive(jpeg(gs));
            }
        });
    }
    saving.add(&quality);
    saving.add(&combo(gs, "if-exists", "If the File Exists", IF_EXISTS));
    page.add(&saving);
    page.add(&presets_group(settings));

    let background = group("Background", "");
    let login = adw::SwitchRow::builder()
        .title("Start at Login")
        .subtitle("Starts in the background, so the shortcuts work at once")
        .name("start-at-login")
        .active(autostart::enabled())
        .build();
    login.connect_active_notify(|row| {
        if row.is_active() != autostart::enabled()
            && let Err(e) = autostart::set(row.is_active())
        {
            log::warn!("{e}");
            row.set_active(autostart::enabled());
        }
    });
    background.add(&login);
    background.add(&switch(gs, "show-tray-icon", "Show Tray Icon", ""));
    page.add(&background);
    page
}

/// The user's presets for the overlay's More menu (W-05): a row each,
/// click to edit, trash to delete, and a row to add one.
fn presets_group(settings: &Settings) -> adw::PreferencesGroup {
    let group = group(
        "Presets",
        "Extra choices in the capture overlay's More menu, each with an action and, \
         for saving, a folder of its own.",
    );
    let rows: Rc<std::cell::RefCell<Vec<gtk::Widget>>> = Rc::default();
    let fill = {
        let group = group.downgrade();
        let settings = settings.clone();
        let rows = Rc::clone(&rows);
        Rc::new(move || {
            let Some(group) = group.upgrade() else {
                return;
            };
            for row in rows.borrow_mut().drain(..) {
                group.remove(&row);
            }
            let presets = settings.presets();
            for (i, preset) in presets.iter().enumerate() {
                let mut subtitle = preset.action.label().to_owned();
                if preset.action.saves() && !preset.folder.trim().is_empty() {
                    subtitle.push_str(" to ");
                    subtitle.push_str(&preset.folder);
                }
                let row = adw::ActionRow::builder()
                    .title(&preset.name)
                    .subtitle(&subtitle)
                    .activatable(true)
                    .build();
                let delete = gtk::Button::builder()
                    .icon_name("clipshot-trash-symbolic")
                    .tooltip_text("Delete Preset")
                    .valign(gtk::Align::Center)
                    .css_classes(["flat"])
                    .build();
                {
                    let settings = settings.clone();
                    delete.connect_clicked(move |_| {
                        let mut list = settings.presets();
                        if i < list.len() {
                            list.remove(i);
                            settings.set_presets(&list);
                        }
                    });
                }
                row.add_suffix(&delete);
                {
                    let settings = settings.clone();
                    row.connect_activated(move |row| edit_preset(row, &settings, Some(i)));
                }
                group.add(&row);
                rows.borrow_mut().push(row.upcast());
            }
            let add = adw::ButtonRow::builder()
                .title("Add Preset…")
                .start_icon_name("clipshot-plus-symbolic")
                .build();
            {
                let settings = settings.clone();
                add.connect_activated(move |row| edit_preset(row, &settings, None));
            }
            group.add(&add);
            rows.borrow_mut().push(add.upcast());
        })
    };
    fill();
    if let Some(gs) = settings.gio() {
        let fill = Rc::clone(&fill);
        gs.connect_changed(Some("presets"), move |_, _| fill());
    }
    group
}

/// The dialog that adds a preset, or edits preset `index`.
fn edit_preset(anchor: &impl IsA<gtk::Widget>, settings: &Settings, index: Option<usize>) {
    use clipshot_core::settings::{Preset, PresetAction};
    let current = index.and_then(|i| settings.presets().into_iter().nth(i));
    let dialog = adw::AlertDialog::new(
        Some(if current.is_some() {
            "Edit Preset"
        } else {
            "New Preset"
        }),
        None,
    );
    let list = gtk::ListBox::new();
    list.add_css_class("boxed-list");
    list.set_selection_mode(gtk::SelectionMode::None);
    let name = adw::EntryRow::builder()
        .title("Name")
        .text(current.as_ref().map_or("", |p| p.name.as_str()))
        .build();
    list.append(&name);
    let labels: Vec<&str> = PresetAction::ALL.iter().map(|a| a.label()).collect();
    let action = adw::ComboRow::builder()
        .title("Action")
        .model(&gtk::StringList::new(&labels))
        .build();
    let start = current.as_ref().map_or(PresetAction::Save, |p| p.action);
    action.set_selected(
        PresetAction::ALL
            .iter()
            .position(|a| *a == start)
            .unwrap_or(0) as u32,
    );
    list.append(&action);
    let folder_text = Rc::new(std::cell::RefCell::new(
        current
            .as_ref()
            .map(|p| p.folder.clone())
            .unwrap_or_default(),
    ));
    let folder = adw::ActionRow::builder().title("Folder").build();
    let show_folder = {
        let folder = folder.downgrade();
        let folder_text = Rc::clone(&folder_text);
        move || {
            if let Some(row) = folder.upgrade() {
                let text = folder_text.borrow();
                row.set_subtitle(if text.trim().is_empty() {
                    "The usual save folder"
                } else {
                    text.as_str()
                });
            }
        }
    };
    show_folder();
    let choose = gtk::Button::builder()
        .icon_name("clipshot-folder-symbolic")
        .tooltip_text("Choose Folder")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    {
        let folder_text = Rc::clone(&folder_text);
        let show_folder = show_folder.clone();
        choose.connect_clicked(move |b| {
            let picker = gtk::FileDialog::builder()
                .title("Choose the Folder")
                .modal(true)
                .build();
            let parent = b.root().and_downcast::<gtk::Window>();
            let folder_text = Rc::clone(&folder_text);
            let show_folder = show_folder.clone();
            glib::spawn_future_local(async move {
                if let Ok(f) = picker.select_folder_future(parent.as_ref()).await
                    && let Some(path) = f.path()
                {
                    folder_text.replace(display_folder(&path));
                    show_folder();
                }
            });
        });
    }
    let reset = gtk::Button::builder()
        .icon_name("clipshot-close-symbolic")
        .tooltip_text("Use the Usual Save Folder")
        .valign(gtk::Align::Center)
        .css_classes(["flat"])
        .build();
    {
        let folder_text = Rc::clone(&folder_text);
        let show_folder = show_folder.clone();
        reset.connect_clicked(move |_| {
            folder_text.replace(String::new());
            show_folder();
        });
    }
    folder.add_suffix(&choose);
    folder.add_suffix(&reset);
    let saves = |row: &adw::ComboRow| {
        PresetAction::ALL
            .get(row.selected() as usize)
            .is_some_and(|a| a.saves())
    };
    folder.set_sensitive(saves(&action));
    {
        let folder = folder.downgrade();
        action.connect_selected_notify(move |row| {
            if let Some(f) = folder.upgrade() {
                f.set_sensitive(saves(row));
            }
        });
    }
    list.append(&folder);
    dialog.set_extra_child(Some(&list));
    dialog.add_responses(&[("cancel", "_Cancel"), ("save", "_Save")]);
    dialog.set_response_appearance("save", adw::ResponseAppearance::Suggested);
    dialog.set_default_response(Some("save"));
    dialog.set_close_response("cancel");
    // A preset needs a name.
    dialog.set_response_enabled("save", !name.text().trim().is_empty());
    {
        let dialog = dialog.downgrade();
        name.connect_changed(move |e| {
            if let Some(d) = dialog.upgrade() {
                d.set_response_enabled("save", !e.text().trim().is_empty());
            }
        });
    }
    let settings = settings.clone();
    dialog.connect_response(Some("save"), move |_, _| {
        let chosen = PresetAction::ALL
            .get(action.selected() as usize)
            .copied()
            .unwrap_or_default();
        let preset = Preset {
            name: name.text().trim().to_owned(),
            action: chosen,
            folder: if chosen.saves() {
                folder_text.borrow().clone()
            } else {
                String::new()
            },
        };
        let mut list = settings.presets();
        match index.filter(|i| *i < list.len()) {
            Some(i) => list[i] = preset,
            None => list.push(preset),
        }
        settings.set_presets(&list);
    });
    dialog.present(Some(anchor));
}

fn display_folder(path: &std::path::Path) -> String {
    let home = glib::home_dir();
    match path.strip_prefix(&home) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => path.display().to_string(),
    }
}

/// The file-name pattern with a live example and validation (PR-10).
fn name_row(settings: &Settings, gs: Option<&gio::Settings>) -> gtk::Widget {
    let entry = adw::EntryRow::builder()
        .title("File Name")
        .text(settings.file_name_pattern())
        .show_apply_button(true)
        .build();
    let example = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .css_classes(["dim-label", "caption"])
        .margin_start(12)
        .margin_top(6)
        .margin_bottom(6)
        .build();
    let update = {
        let example = example.downgrade();
        move |text: &str, entry: &adw::EntryRow| -> bool {
            let Some(example) = example.upgrade() else {
                return false;
            };
            match naming::expand(text, &NameInputs::example()) {
                Ok(name) => {
                    example.set_label(&format!("Example: {name}.png"));
                    entry.remove_css_class("error");
                    example.remove_css_class("error");
                    true
                }
                Err(e) => {
                    example.set_label(&e.to_string());
                    entry.add_css_class("error");
                    example.add_css_class("error");
                    false
                }
            }
        }
    };
    update(&entry.text(), &entry);
    {
        let update = update.clone();
        entry.connect_changed(move |e| {
            update(&e.text(), e);
        });
    }
    if let Some(gs) = gs.cloned() {
        entry.connect_apply(move |e| {
            let text = e.text();
            if update(&text, e)
                && let Err(err) = gs.set_string("file-name-pattern", &text)
            {
                log::warn!("cannot set file-name-pattern: {err}");
            }
        });
    }
    let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
    column.append(&entry);
    column.append(&example);
    let row = gtk::ListBoxRow::builder()
        .child(&column)
        .activatable(false)
        .selectable(false)
        .build();
    row.upcast()
}

fn capture(gs: Option<&gio::Settings>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title("Capture")
        .name("capture")
        .icon_name("clipshot-select-symbolic")
        .build();
    let selection = group("Selection", "");
    selection.add(&combo(gs, "magnifier", "Magnifier", MAGNIFIER));
    selection.add(&switch(gs, "crosshair-guides", "Crosshair Guides", ""));
    selection.add(&switch(gs, "show-hints", "Show Hints", ""));
    selection.add(&switch(
        gs,
        "remember-last-selection",
        "Remember Last Selection",
        "Show the previous area as an outline",
    ));
    page.add(&selection);

    let windows = group("Windows", "");
    let outlines = switch(gs, "outline-windows", "Outline Windows on Hover", "");
    // Turning it on also enables the extension when it is installed but
    // off, then reports what the extension says (X-03).
    outlines.connect_active_notify(|row| {
        if !row.is_active() {
            return;
        }
        let row = row.downgrade();
        glib::spawn_future_local(async move {
            let before = caps::Caps::probe().await;
            if before.extension.state == caps::ExtensionState::Inactive {
                let ok = caps::enable_extension().await;
                log::info!("enabling the Clipshot Shell extension: {ok}");
            }
            let after = caps::Caps::probe().await;
            if let Some(row) = row.upgrade() {
                row.set_subtitle(outline_subtitle(&after));
            }
        });
    });
    windows.add(&outlines);
    page.add(&windows);

    let timer = group("Timer", "");
    let delay = adw::SpinRow::builder()
        .title("Delay")
        .subtitle("Seconds to wait before the screen is captured")
        .adjustment(&gtk::Adjustment::new(0.0, 0.0, 60.0, 1.0, 5.0, 0.0))
        .name("delay-seconds")
        .build();
    if let Some(gs) = gs.cloned() {
        delay.set_value(f64::from(gs.int("delay-seconds")));
        delay.connect_value_notify(move |row| {
            let v = row.value().round() as i32;
            if gs.int("delay-seconds") != v
                && let Err(e) = gs.set_int("delay-seconds", v)
            {
                log::warn!("cannot set delay-seconds: {e}");
            }
        });
    }
    timer.add(&delay);
    page.add(&timer);
    page
}

/// The global shortcuts as GNOME holds them (PR-05, PR-06, L07).
fn shortcuts(shared: Option<&Rc<Shared>>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title("Shortcuts")
        .name("shortcuts")
        .icon_name("clipshot-timer-symbolic")
        .build();
    let global = group(
        "Global Shortcuts",
        "GNOME keeps these keys, so they work even when no Clipshot window is open.",
    );
    let mut rows = Vec::new();
    for (id, title) in [
        (action::CAPTURE_REGION, "Capture Region"),
        (action::CAPTURE_SCREEN, "Capture Full Screen"),
        (action::CAPTURE_DELAY, "Capture in 3 Seconds"),
    ] {
        let row = adw::ActionRow::builder().title(title).build();
        let keys = adw::ShortcutLabel::new("");
        keys.set_valign(gtk::Align::Center);
        let none = gtk::Label::new(Some("Disabled"));
        none.add_css_class("dim-label");
        row.add_suffix(&keys);
        row.add_suffix(&none);
        global.add(&row);
        rows.push((id, keys, none));
    }
    let change = adw::ButtonRow::builder()
        .title("Change Global Shortcuts…")
        .build();
    change.connect_activated(|_| crate::history::change_shortcuts());
    global.add(&change);
    page.add(&global);

    let fill = {
        let shared = shared.map(Rc::downgrade);
        move || {
            let shared = shared.as_ref().and_then(std::rc::Weak::upgrade);
            for (id, keys, none) in &rows {
                let accel = shared.as_ref().and_then(|s| s.shortcut_accel(id));
                match accel {
                    Some(a) => {
                        keys.set_accelerator(&a);
                        keys.set_visible(true);
                        none.set_visible(false);
                    }
                    None => {
                        keys.set_visible(false);
                        none.set_visible(true);
                    }
                }
            }
        }
    };
    fill();
    // Back from Settings, the keys may have changed.
    let fill = Rc::new(fill);
    page.connect_map(move |page| {
        fill();
        if let Some(window) = page.root().and_downcast::<gtk::Window>() {
            let fill = Rc::clone(&fill);
            window.connect_is_active_notify(move |w| {
                if w.is_active() {
                    fill();
                }
            });
        }
    });

    let in_app = group("In the App", "");
    let all = adw::ButtonRow::builder()
        .title("View All Shortcuts")
        .build();
    {
        let shared = shared.map(Rc::downgrade);
        all.connect_activated(move |_| {
            if let Some(shared) = shared.as_ref().and_then(std::rc::Weak::upgrade) {
                show_all_shortcuts(&shared);
            }
        });
    }
    in_app.add(&all);
    page.add(&in_app);
    page
}

fn editor(gs: Option<&gio::Settings>) -> adw::PreferencesPage {
    let page = adw::PreferencesPage::builder()
        .title("Editor")
        .name("editor")
        .icon_name("clipshot-edit-symbolic")
        .build();
    let defaults = group("Defaults", "");
    defaults.add(&combo(gs, "editor-default-tool", "Default Tool", TOOLS));

    let color = adw::ActionRow::builder().title("Default Colour").build();
    let button = gtk::ColorDialogButton::new(Some(
        gtk::ColorDialog::builder()
            .with_alpha(false)
            .modal(true)
            .build(),
    ));
    button.set_valign(gtk::Align::Center);
    let current = gs
        .map(|g| g.string("editor-default-color").to_string())
        .and_then(|h| Rgba::from_hex(&h))
        .unwrap_or(PALETTE[0]);
    button.set_rgba(&crate::editor::render::rgba(current));
    if let Some(gs) = gs.cloned() {
        button.connect_rgba_notify(move |b| {
            let c = b.rgba();
            let to8 = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            let hex = Rgba::rgb(to8(c.red()), to8(c.green()), to8(c.blue())).to_hex();
            if gs.string("editor-default-color").as_str() != hex
                && let Err(e) = gs.set_string("editor-default-color", &hex)
            {
                log::warn!("cannot set editor-default-color: {e}");
            }
        });
    }
    color.add_suffix(&button);
    color.set_activatable_widget(Some(&button));
    defaults.add(&color);

    let font = adw::ActionRow::builder().title("Text Font").build();
    let font_button =
        gtk::FontDialogButton::new(Some(gtk::FontDialog::builder().modal(true).build()));
    font_button.set_level(gtk::FontLevel::Family);
    font_button.set_valign(gtk::Align::Center);
    let family = gs
        .map(|g| g.string("editor-text-font").to_string())
        .filter(|f| !f.trim().is_empty())
        .unwrap_or_else(|| "Adwaita Sans".to_owned());
    let mut desc = gtk::pango::FontDescription::new();
    desc.set_family(&family);
    font_button.set_font_desc(&desc);
    if let Some(gs) = gs.cloned() {
        font_button.connect_font_desc_notify(move |b| {
            if let Some(f) = b.font_desc().and_then(|d| d.family())
                && gs.string("editor-text-font").as_str() != f.as_str()
                && let Err(e) = gs.set_string("editor-text-font", &f)
            {
                log::warn!("cannot set editor-text-font: {e}");
            }
        });
    }
    font.add_suffix(&font_button);
    font.set_activatable_widget(Some(&font_button));
    defaults.add(&font);
    defaults.add(&combo(gs, "editor-stroke-size", "Stroke Size", STROKES));
    page.add(&defaults);

    let behaviour = group("Behaviour", "");
    behaviour.add(&switch(
        gs,
        "editor-close-after-finish",
        "Close After Copy or Save",
        "",
    ));
    behaviour.add(&switch(
        gs,
        "editor-keep-tool",
        "Keep Tool Selected After Drawing",
        "",
    ));
    behaviour.add(&switch(
        gs,
        "editor-remember-style",
        "Remember Last Style",
        "",
    ));
    page.add(&behaviour);
    page
}

/// Subtitles that depend on the desktop: the tray host and the extension.
fn apply_caps(dialog: &adw::PreferencesDialog, caps: &caps::Caps) {
    for row in descendants::<adw::SwitchRow>(dialog) {
        match row.widget_name().as_str() {
            "show-tray-icon" => row.set_subtitle(if caps.tray_host {
                "The tray icon itself arrives in a later version"
            } else {
                "Needs the AppIndicator extension"
            }),
            "outline-windows" => row.set_subtitle(outline_subtitle(caps)),
            _ => {}
        }
    }
}

/// What the Clipshot Shell extension's state means for outlines (X-03).
fn outline_subtitle(caps: &caps::Caps) -> &'static str {
    match caps.extension.state {
        caps::ExtensionState::Active => "Clipshot Shell extension is active",
        caps::ExtensionState::Inactive => {
            "The Clipshot Shell extension is turned off: switch this off and on to turn it on"
        }
        caps::ExtensionState::NeedsLogin => {
            "Log out and back in to finish installing the Clipshot Shell extension"
        }
        caps::ExtensionState::OutOfDate => {
            "The Clipshot Shell extension does not support this GNOME version"
        }
        caps::ExtensionState::Error => "The Clipshot Shell extension failed to start",
        _ => "Needs the Clipshot Shell extension, which is not installed",
    }
}

fn descendants<T: IsA<gtk::Widget>>(root: &impl IsA<gtk::Widget>) -> Vec<T> {
    let mut out = Vec::new();
    let mut stack = vec![root.as_ref().clone()];
    while let Some(w) = stack.pop() {
        if let Ok(t) = w.clone().downcast::<T>() {
            out.push(t);
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            stack.push(child);
        }
    }
    out
}

/// Every keyboard shortcut, from the action table (PR-05, ED-16).
pub fn show_all_shortcuts(shared: &Rc<Shared>) {
    let dialog = adw::ShortcutsDialog::new();
    let global = adw::ShortcutsSection::new(Some("Anywhere"));
    for (id, title) in [
        (action::CAPTURE_REGION, "Capture Region"),
        (action::CAPTURE_SCREEN, "Capture Full Screen"),
        (action::CAPTURE_DELAY, "Capture in 3 Seconds"),
    ] {
        if let Some(accel) = shared.shortcut_accel(id) {
            global.add(adw::ShortcutsItem::new(title, &accel));
        }
    }
    dialog.add(global);
    for (scope, title) in [
        (Scope::Overlay, "Capture Overlay"),
        (Scope::Editor, "Annotation Editor"),
        (Scope::History, "Screenshots Window"),
        (Scope::App, "Everywhere in the App"),
    ] {
        let section = adw::ShortcutsSection::new(Some(title));
        for spec in ACTIONS.iter().filter(|a| a.scope == scope) {
            if let Shortcut::Keys(keys) = spec.shortcut {
                section.add(adw::ShortcutsItem::new(spec.label, &keys.join(" ")));
            }
        }
        dialog.add(section);
    }
    let parent = shared.app().and_then(|a| a.active_window());
    dialog.present(parent.as_ref());
}

/// About Clipshot (PR-15).
pub fn about(shared: &Rc<Shared>) {
    let dialog = adw::AboutDialog::builder()
        .application_name("Clipshot")
        .application_icon(crate::config::APP_ID)
        .version(crate::config::VERSION)
        .developer_name("Bhagyajit Jagdev")
        .website("https://github.com/bhagyajitjagdev/clipshot")
        .issue_url("https://github.com/bhagyajitjagdev/clipshot/issues")
        .license_type(gtk::License::MitX11)
        .copyright("© 2026 Bhagyajit Jagdev")
        .comments("Capture and annotate screenshots on GNOME")
        .build();
    let parent = shared.app().and_then(|a| a.active_window());
    dialog.present(parent.as_ref());
}

/// For `--self-test prefs`: flips every switch bound to a setting and
/// checks the setting followed (task 5.4).
pub fn self_test(settings: &Settings) -> Result<String, String> {
    let gs = settings.gio().ok_or("no settings schema")?.clone();
    let dialog = build(settings, None);
    // The pages join the widget tree once the dialog is presented.
    let host = adw::ApplicationWindow::builder()
        .default_width(720)
        .default_height(760)
        .build();
    host.present();
    dialog.present(Some(&host));
    let context = glib::MainContext::default();
    for _ in 0..50 {
        while context.iteration(false) {}
        if !descendants::<adw::SwitchRow>(&dialog).is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let mut checked = Vec::new();
    for row in descendants::<adw::SwitchRow>(&dialog) {
        let key = row.widget_name().to_string();
        if model::find(&key).is_none() {
            continue;
        }
        let before = gs.boolean(&key);
        row.set_active(!row.is_active());
        if gs.boolean(&key) == before {
            return Err(format!("flipping {key} did not change the setting"));
        }
        row.set_active(!row.is_active());
        if gs.boolean(&key) != before {
            return Err(format!("flipping {key} back did not restore it"));
        }
        checked.push(key);
    }
    for row in descendants::<adw::ComboRow>(&dialog) {
        let key = row.widget_name().to_string();
        if model::find(&key).is_none() {
            continue;
        }
        let n = row.model().map_or(0, |m| m.n_items());
        let before = gs.string(&key).to_string();
        row.set_selected((row.selected() + 1) % n.max(1));
        if n > 1 && gs.string(&key).as_str() == before {
            return Err(format!("changing {key} did not change the setting"));
        }
        checked.push(key);
    }
    Ok(format!(
        "{} settings follow their rows: {}",
        checked.len(),
        checked.join(", ")
    ))
}
