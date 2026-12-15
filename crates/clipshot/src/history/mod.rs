//! The history window (Phase 5): the save folder's screenshots as cards,
//! newest first and grouped by day, with the first-run page when there are
//! none (HI-01 to HI-14, W-08, W-11, FR-01 to FR-04). The launcher icon
//! opens it (TR-02).

pub mod setup;
pub mod thumbs;

use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};

use adw::prelude::*;
use clipshot_core::actions::{ACTIONS, Scope, Shortcut};
use clipshot_core::gallery::{self, Day, Entry};
use gtk::{gdk, gio, glib};

use crate::app::{Shared, action};
use crate::platform::{autostart, caps, clipboard};
use crate::settings::Settings;

/// One screenshot in the list.
#[derive(Clone, Debug)]
struct Item {
    path: PathBuf,
    name: String,
    modified: i64,
    day: Day,
    time: String,
}

#[derive(Clone)]
pub struct History(Rc<Inner>);

pub(crate) struct Inner {
    window: adw::ApplicationWindow,
    shared: Option<Weak<Shared>>,
    settings: Settings,
    toasts: adw::ToastOverlay,
    stack: gtk::Stack,
    sections: gtk::Box,
    scrolled: gtk::ScrolledWindow,
    search_bar: gtk::SearchBar,
    search: gtk::SearchEntry,
    banner: adw::Banner,
    title: adw::WindowTitle,
    back: gtk::Button,
    select: gtk::ToggleButton,
    action_bar: gtk::ActionBar,
    delete_chosen: gtk::Button,
    menu: gtk::MenuButton,
    setup: Rc<setup::Setup>,
    actions: gio::SimpleActionGroup,
    items: RefCell<Vec<Item>>,
    /// Folder could be listed (a missing folder counts as empty).
    readable: Cell<bool>,
    boxes: RefCell<Vec<gtk::FlowBox>>,
    cards: RefCell<Vec<(gtk::FlowBoxChild, Item)>>,
    chosen: RefCell<HashSet<PathBuf>>,
    selecting: Cell<bool>,
    /// Deleted but kept until the Undo toast goes (HI-06).
    pending: RefCell<Vec<PathBuf>>,
    delete_toast: RefCell<Option<adw::Toast>>,
    monitor: RefCell<Option<gio::FileMonitor>>,
    rescan_id: RefCell<Option<glib::SourceId>>,
    /// Setup Check from the menu shows the setup page over the list.
    force_setup: Cell<bool>,
    granted: Cell<Option<bool>>,
    /// Dumps show fixed states; the live checks are not applied.
    frozen: Cell<bool>,
}

impl Drop for Inner {
    fn drop(&mut self) {
        log::debug!("history window freed");
    }
}

impl History {
    /// Shows the history window, opening it when it is not open.
    pub fn present(shared: &Rc<Shared>) {
        if let Some(h) = shared.history_window() {
            h.0.window.present();
            h.0.refresh_setup();
            return;
        }
        let Some(app) = shared.app() else {
            return;
        };
        let history = Self::build(
            Some(&app),
            Some(Rc::downgrade(shared)),
            shared.settings().clone(),
        );
        history.0.window.present();
        shared.set_history_window(Some(history));
    }

    pub fn build(
        app: Option<&adw::Application>,
        shared: Option<Weak<Shared>>,
        settings: Settings,
    ) -> History {
        let inner = build(app, shared, settings);
        install_actions(&inner);
        inner.watch_folder();
        inner.scan();
        inner.refresh_setup();
        History(inner)
    }

    pub fn window(&self) -> &adw::ApplicationWindow {
        &self.0.window
    }

    /// Lists the folder at once with fixed states, for the dumps.
    pub fn scan_now(&self) {
        self.0.frozen.set(true);
        self.0.granted.set(Some(true));
        let folder = self.0.settings.save_folder();
        let listed = list(&folder);
        self.0.show_listing(listed);
    }

    /// Shows the setup page with the mockup's states, for the dumps.
    pub fn show_setup_for_dump(&self) {
        self.0.frozen.set(true);
        self.0.force_setup.set(true);
        self.0.granted.set(Some(true));
        self.0.setup.set_capture(Some(true));
        self.0.setup.set_clipboard(true);
        self.0.setup.set_shortcut(Some("<Shift><Super>u"));
        self.0
            .setup
            .set_desktop(&caps::ExtensionState::Inactive, false);
        self.0
            .setup
            .set_text_recognition(Some(&["English".to_owned()]));
        self.0.setup.set_login(true);
        self.0.rebuild();
    }

    pub fn visible_page(&self) -> Option<String> {
        self.0.stack.visible_child_name().map(|s| s.to_string())
    }

    pub fn card_count(&self) -> usize {
        self.0.cards.borrow().len()
    }
}

fn build(
    app: Option<&adw::Application>,
    shared: Option<Weak<Shared>>,
    settings: Settings,
) -> Rc<Inner> {
    let window = adw::ApplicationWindow::builder()
        .title("Screenshots")
        .default_width(980)
        .default_height(640)
        .width_request(360)
        .height_request(400)
        .build();
    if let Some(app) = app {
        window.set_application(Some(app));
    }
    window.add_css_class("history");

    Rc::new_cyclic(|weak: &Weak<Inner>| {
        // Header (HI-01).
        let header = adw::HeaderBar::new();
        let back = gtk::Button::builder()
            .icon_name("go-previous-symbolic")
            .tooltip_text("Back to Screenshots")
            .action_name("history.back")
            .visible(false)
            .build();
        header.pack_start(&back);
        let new_menu = gio::Menu::new();
        for (label, target) in [
            ("Capture Region", action::CAPTURE_REGION),
            ("Capture Full Screen", action::CAPTURE_SCREEN),
            ("Capture in 3 Seconds", action::CAPTURE_DELAY),
        ] {
            new_menu.append(
                Some(label),
                Some(&gio::Action::print_detailed_name(
                    "history.capture",
                    Some(&target.to_variant()),
                )),
            );
        }
        let new = adw::SplitButton::builder()
            .child(
                &adw::ButtonContent::builder()
                    .icon_name("clipshot-camera-symbolic")
                    .label("New")
                    .build(),
            )
            .action_name("history.new")
            .menu_model(&new_menu)
            .tooltip_text("Capture Region (Ctrl+N)")
            .dropdown_tooltip("Capture Region, Capture Full Screen, Capture in 3 Seconds")
            .build();
        header.pack_start(&new);
        let search_button = gtk::ToggleButton::builder()
            .icon_name("clipshot-search-symbolic")
            .tooltip_text("Search (Ctrl+F)")
            .build();
        header.pack_start(&search_button);
        let title = adw::WindowTitle::new("Screenshots", "");
        header.set_title_widget(Some(&title));

        let main_menu = gio::Menu::new();
        let first = gio::Menu::new();
        first.append(Some("Open Screenshots Folder"), Some("app.open-folder"));
        first.append(Some("Setup Check"), Some("history.setup"));
        main_menu.append_section(None, &first);
        let second = gio::Menu::new();
        second.append(Some("Preferences"), Some("app.preferences"));
        second.append(Some("Keyboard Shortcuts"), Some("app.shortcuts"));
        second.append(Some("About Clipshot"), Some("app.about"));
        main_menu.append_section(None, &second);
        let third = gio::Menu::new();
        third.append(Some("Quit"), Some("app.quit"));
        main_menu.append_section(None, &third);
        let menu = gtk::MenuButton::builder()
            .icon_name("clipshot-menu-symbolic")
            .menu_model(&main_menu)
            .tooltip_text("Main Menu (F10)")
            .primary(true)
            .build();
        header.pack_end(&menu);
        let select = gtk::ToggleButton::builder()
            .icon_name("clipshot-check-symbolic")
            .tooltip_text("Select Items")
            .build();
        header.pack_end(&select);

        // Search (HI-14).
        let search = gtk::SearchEntry::builder()
            .placeholder_text("Search screenshots")
            .build();
        let search_bar = gtk::SearchBar::builder()
            .child(
                &adw::Clamp::builder()
                    .maximum_size(400)
                    .child(&search)
                    .build(),
            )
            .build();
        search_bar.connect_entry(&search);
        search_bar.set_key_capture_widget(Some(&window));
        search_button
            .bind_property("active", &search_bar, "search-mode-enabled")
            .bidirectional()
            .sync_create()
            .build();

        // An unreadable save folder (HI-11).
        let banner = adw::Banner::builder()
            .title("The save folder cannot be opened")
            .button_label("Choose Folder")
            .build();

        // The list (HI-02, HI-13).
        let sections = gtk::Box::new(gtk::Orientation::Vertical, 0);
        sections.add_css_class("history-sections");
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vexpand(true)
            .child(&sections)
            .build();

        let emit = {
            let weak = weak.clone();
            Rc::new(move |cmd: setup::Cmd| {
                if let Some(inner) = weak.upgrade() {
                    inner.setup_command(cmd);
                }
            })
        };
        let setup = setup::Setup::new(emit);

        let empty_search = adw::StatusPage::builder()
            .icon_name("clipshot-search-symbolic")
            .title("No Results")
            .description("No screenshot name contains those words.")
            .build();

        let stack = gtk::Stack::new();
        stack.add_named(&scrolled, Some("grid"));
        stack.add_named(&setup.root, Some("setup"));
        stack.add_named(&empty_search, Some("no-results"));

        let delete_chosen = gtk::Button::builder()
            .label("Delete")
            .css_classes(["destructive-action"])
            .action_name("history.delete")
            .build();
        let action_bar = gtk::ActionBar::new();
        action_bar.pack_end(&delete_chosen);
        action_bar.set_revealed(false);

        let view = adw::ToolbarView::new();
        view.add_top_bar(&header);
        view.add_top_bar(&search_bar);
        view.add_top_bar(&banner);
        view.set_content(Some(&stack));
        view.add_bottom_bar(&action_bar);
        let toasts = adw::ToastOverlay::new();
        toasts.set_child(Some(&view));
        window.set_content(Some(&toasts));

        let actions = gio::SimpleActionGroup::new();
        window.insert_action_group("history", Some(&actions));

        {
            let weak = weak.clone();
            search.connect_search_changed(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.rebuild();
                }
            });
        }
        {
            let weak = weak.clone();
            select.connect_toggled(move |b| {
                if let Some(inner) = weak.upgrade() {
                    inner.set_selecting(b.is_active());
                }
            });
        }
        {
            let weak = weak.clone();
            banner.connect_button_clicked(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.choose_folder();
                }
            });
        }
        {
            // Back from Settings, the shortcut or permission may differ.
            let weak = weak.clone();
            window.connect_is_active_notify(move |w| {
                if w.is_active()
                    && let Some(inner) = weak.upgrade()
                {
                    inner.refresh_setup();
                }
            });
        }
        {
            let weak = weak.clone();
            window.connect_close_request(move |_| {
                if let Some(inner) = weak.upgrade() {
                    inner.commit_deletes();
                    if let Some(shared) = inner.shared.as_ref().and_then(Weak::upgrade) {
                        shared.forget_history();
                    }
                }
                glib::Propagation::Proceed
            });
        }

        Inner {
            window,
            shared,
            settings,
            toasts,
            stack,
            sections,
            scrolled,
            search_bar,
            search,
            banner,
            title,
            back,
            select,
            action_bar,
            delete_chosen,
            menu,
            setup,
            actions,
            items: RefCell::new(Vec::new()),
            readable: Cell::new(true),
            boxes: RefCell::new(Vec::new()),
            cards: RefCell::new(Vec::new()),
            chosen: RefCell::new(HashSet::new()),
            selecting: Cell::new(false),
            pending: RefCell::new(Vec::new()),
            delete_toast: RefCell::new(None),
            monitor: RefCell::new(None),
            rescan_id: RefCell::new(None),
            force_setup: Cell::new(false),
            granted: Cell::new(None),
            frozen: Cell::new(false),
        }
    })
}

/// What listing the folder gives: files, or an error other than "missing".
type Listing = Result<Vec<(PathBuf, String, i64)>, String>;

fn list(folder: &Path) -> Listing {
    let read = match std::fs::read_dir(folder) {
        Ok(r) => r,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e.to_string()),
    };
    let mut out = Vec::new();
    for entry in read.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !gallery::is_image_name(&name) {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let modified = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map_or(0, |d| d.as_secs() as i64);
        out.push((entry.path(), name, modified));
    }
    Ok(out)
}

fn today() -> Day {
    match glib::DateTime::now_local() {
        Ok(t) => Day::new(t.year(), t.month() as u32, t.day_of_month() as u32),
        Err(_) => Day::new(1970, 1, 1),
    }
}

impl Inner {
    fn shared(&self) -> Option<Rc<Shared>> {
        self.shared.as_ref().and_then(Weak::upgrade)
    }

    // ----- listing -----

    /// Watches the save folder; follows the setting when it changes.
    fn watch_folder(self: &Rc<Self>) {
        let folder = self.settings.save_folder();
        let monitor = gio::File::for_path(&folder)
            .monitor_directory(gio::FileMonitorFlags::WATCH_MOVES, gio::Cancellable::NONE)
            .ok();
        if let Some(m) = &monitor {
            let weak = Rc::downgrade(self);
            m.connect_changed(move |_, _, _, _| {
                if let Some(inner) = weak.upgrade() {
                    inner.schedule_scan();
                }
            });
        }
        self.monitor.replace(monitor);
        if let Some(gs) = self.settings.gio() {
            let weak = Rc::downgrade(self);
            gs.connect_changed(Some("save-folder"), move |_, _| {
                if let Some(inner) = weak.upgrade() {
                    inner.watch_folder();
                    inner.scan();
                }
            });
        }
    }

    /// Lists the folder again shortly, once a burst of changes settles
    /// (HI-12).
    fn schedule_scan(self: &Rc<Self>) {
        if let Some(id) = self.rescan_id.take() {
            id.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(std::time::Duration::from_millis(300), move || {
            if let Some(inner) = weak.upgrade() {
                inner.rescan_id.take();
                inner.scan();
            }
        });
        self.rescan_id.replace(Some(id));
    }

    fn scan(self: &Rc<Self>) {
        let folder = self.settings.save_folder();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let listed = gio::spawn_blocking(move || list(&folder))
                .await
                .unwrap_or_else(|_| Err("listing crashed".into()));
            if let Some(inner) = weak.upgrade() {
                inner.show_listing(listed);
            }
        });
    }

    fn show_listing(self: &Rc<Self>, listed: Listing) {
        let (files, readable) = match listed {
            Ok(f) => (f, true),
            Err(e) => {
                log::warn!("cannot list the save folder: {e}");
                (Vec::new(), false)
            }
        };
        self.readable.set(readable);
        self.banner.set_revealed(!readable);
        let items = files
            .into_iter()
            .map(|(path, name, modified)| {
                let (day, time) = match glib::DateTime::from_unix_local(modified) {
                    Ok(t) => (
                        Day::new(t.year(), t.month() as u32, t.day_of_month() as u32),
                        t.format("%H:%M").map(|s| s.to_string()).unwrap_or_default(),
                    ),
                    Err(_) => (Day::new(1970, 1, 1), String::new()),
                };
                Item {
                    path,
                    name,
                    modified,
                    day,
                    time,
                }
            })
            .collect();
        self.items.replace(items);
        self.rebuild();
    }

    /// Lays the cards out again from the last listing.
    fn rebuild(self: &Rc<Self>) {
        let scroll = self.scrolled.vadjustment().value();
        while let Some(child) = self.sections.first_child() {
            self.sections.remove(&child);
        }
        self.boxes.borrow_mut().clear();
        self.cards.borrow_mut().clear();
        let query = self.search.text().to_string();
        let pending = self.pending.borrow().clone();
        let all: Vec<Item> = self
            .items
            .borrow()
            .iter()
            .filter(|i| !pending.contains(&i.path))
            .cloned()
            .collect();
        let shown: Vec<Entry<Item>> = all
            .iter()
            .filter(|i| gallery::matches(&i.name, &query))
            .map(|i| Entry {
                item: i.clone(),
                modified: i.modified,
                day: i.day,
            })
            .collect();
        let none_at_all = all.is_empty() && self.readable.get();
        let setup = self.force_setup.get() || none_at_all || self.granted.get() == Some(false);
        let page = if setup {
            "setup"
        } else if shown.is_empty() && !query.trim().is_empty() {
            "no-results"
        } else {
            "grid"
        };
        self.stack.set_visible_child_name(page);
        self.back.set_visible(setup && !none_at_all);
        self.title.set_subtitle(&match all.len() {
            0 => String::new(),
            1 => "1 screenshot".to_owned(),
            n => format!("{n} screenshots"),
        });
        for (label, items) in gallery::group_by_day(shown, today()) {
            let heading = gtk::Label::builder()
                .label(&label)
                .xalign(0.0)
                .css_classes(["heading", "history-day"])
                .build();
            self.sections.append(&heading);
            let flow = gtk::FlowBox::builder()
                .homogeneous(true)
                .column_spacing(12)
                .row_spacing(12)
                .min_children_per_line(2)
                .max_children_per_line(12)
                .valign(gtk::Align::Start)
                .css_classes(["history-grid"])
                .build();
            self.configure_box(&flow);
            for item in items {
                let child = self.card(&item);
                flow.append(&child);
                self.cards.borrow_mut().push((child, item));
            }
            self.sections.append(&flow);
            self.boxes.borrow_mut().push(flow);
        }
        self.update_selection_ui();
        let adj = self.scrolled.vadjustment();
        glib::idle_add_local_once(move || adj.set_value(scroll));
    }

    fn configure_box(&self, flow: &gtk::FlowBox) {
        self.configure_mode(flow);
        flow.connect_child_activated(|_, child| {
            let _ = child.activate_action("card.open", None);
        });
        // One selection across all day groups.
        let window = self.window.downgrade();
        flow.connect_selected_children_changed(move |me| {
            if me.selected_children().is_empty() {
                return;
            }
            if let Some(w) = window.upgrade() {
                for other in flow_boxes(&w) {
                    if &other != me {
                        other.unselect_all();
                    }
                }
            }
        });
    }

    /// One card: thumbnail, hover and focus buttons, time and size
    /// (HI-02, HI-07, HI-08).
    fn card(self: &Rc<Self>, item: &Item) -> gtk::FlowBoxChild {
        // Drawn fitted into the card; unlike a GtkPicture it does not ask
        // for the image's own size, so cards keep their size in the grid.
        let texture: Rc<RefCell<Option<gdk::Texture>>> = Rc::default();
        let picture = {
            let texture = Rc::clone(&texture);
            crate::overlay::canvas::Canvas::new(Box::new(move |s, w, h| {
                if let Some(t) = texture.borrow().as_ref() {
                    let (tw, th) = (t.width() as f32, t.height() as f32);
                    let k = (w / tw).min(h / th);
                    let (dw, dh) = (tw * k, th * k);
                    let r = gtk::graphene::Rect::new((w - dw) / 2.0, (h - dh) / 2.0, dw, dh);
                    s.append_scaled_texture(t, gtk::gsk::ScalingFilter::Trilinear, &r);
                }
            }))
        };
        // The canvas expands by default, which would spread the day
        // groups apart.
        picture.set_hexpand(false);
        picture.set_vexpand(false);
        let spinner = adw::Spinner::builder()
            .width_request(24)
            .height_request(24)
            .halign(gtk::Align::Center)
            .valign(gtk::Align::Center)
            .build();
        let frame = gtk::Overlay::builder()
            .child(&picture)
            .css_classes(["history-thumb", "card"])
            .height_request(150)
            .width_request(200)
            .overflow(gtk::Overflow::Hidden)
            .build();
        frame.add_overlay(&spinner);

        let menu = item_menu();
        let copy = gtk::Button::builder()
            .icon_name("clipshot-copy-symbolic")
            .tooltip_text("Copy")
            .action_name("card.copy")
            .css_classes(["osd", "circular"])
            .build();
        let more = gtk::MenuButton::builder()
            .icon_name("clipshot-more-symbolic")
            .tooltip_text("More")
            .menu_model(&menu)
            .css_classes(["osd", "circular"])
            .build();
        let buttons = gtk::Box::builder()
            .spacing(6)
            .halign(gtk::Align::End)
            .valign(gtk::Align::Start)
            .margin_top(6)
            .margin_end(6)
            .css_classes(["history-actions"])
            .build();
        buttons.append(&copy);
        buttons.append(&more);
        frame.add_overlay(&buttons);
        let check = gtk::Image::builder()
            .icon_name("clipshot-check-symbolic")
            .halign(gtk::Align::Start)
            .valign(gtk::Align::Start)
            .margin_top(8)
            .margin_start(8)
            .css_classes(["history-check"])
            .build();
        frame.add_overlay(&check);

        let time = gtk::Label::builder()
            .label(&item.time)
            .xalign(0.0)
            .css_classes(["history-time", "numeric"])
            .build();
        let size = gtk::Label::builder()
            .xalign(0.0)
            .css_classes(["dim-label", "caption", "numeric"])
            .build();
        let card = gtk::Box::new(gtk::Orientation::Vertical, 4);
        card.add_css_class("history-card");
        card.append(&frame);
        card.append(&time);
        card.append(&size);

        let child = gtk::FlowBoxChild::builder()
            .child(&card)
            .tooltip_text(&item.name)
            .build();
        child.update_property(&[gtk::accessible::Property::Label(&item.name)]);
        child.insert_action_group("card", Some(&self.card_actions(item)));

        // Thumbnail, off the main loop (HI-09).
        let show = {
            let picture = picture.downgrade();
            let spinner = spinner.downgrade();
            let size = size.downgrade();
            let texture = Rc::clone(&texture);
            move |thumb: Option<thumbs::Thumb>| {
                if let Some(s) = spinner.upgrade() {
                    s.set_visible(false);
                }
                if let (Some(t), Some(p), Some(l)) = (thumb, picture.upgrade(), size.upgrade()) {
                    texture.replace(Some(t.texture));
                    p.queue_draw();
                    l.set_label(&format!("{} × {}", t.width, t.height));
                }
            }
        };
        match thumbs::cached(&item.path, item.modified) {
            Some(t) => show(Some(t)),
            None => {
                let (path, modified) = (item.path.clone(), item.modified);
                glib::spawn_future_local(async move { show(thumbs::load(path, modified).await) });
            }
        }

        // Right-click and the Menu key open the item menu (HI-04, HI-05).
        let popover = gtk::PopoverMenu::from_model(Some(&menu));
        popover.set_parent(&card);
        popover.set_has_arrow(false);
        let right = gtk::GestureClick::new();
        right.set_button(gdk::BUTTON_SECONDARY);
        {
            let popover = popover.downgrade();
            right.connect_pressed(move |_, _, x, y| {
                if let Some(p) = popover.upgrade() {
                    p.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
                    p.popup();
                }
            });
        }
        card.add_controller(right);
        let keys = gtk::EventControllerKey::new();
        {
            let popover = popover.downgrade();
            keys.connect_key_pressed(move |_, key, _, state| {
                let menu_key = key == gdk::Key::Menu
                    || (key == gdk::Key::F10 && state.contains(gdk::ModifierType::SHIFT_MASK));
                if menu_key && let Some(p) = popover.upgrade() {
                    p.set_pointing_to(None);
                    p.popup();
                    return glib::Propagation::Stop;
                }
                glib::Propagation::Proceed
            });
        }
        child.add_controller(keys);

        // Drag out as a file (HI-08, W-11).
        let drag = gtk::DragSource::new();
        drag.set_actions(gdk::DragAction::COPY);
        {
            let path = item.path.clone();
            drag.connect_prepare(move |_, _, _| {
                let files = gdk::FileList::from_array(&[gio::File::for_path(&path)]);
                Some(gdk::ContentProvider::for_value(&files.to_value()))
            });
        }
        {
            let picture = picture.downgrade();
            drag.connect_drag_begin(move |source, _| {
                if let Some(p) = picture.upgrade() {
                    let icon = gtk::WidgetPaintable::new(Some(&p));
                    source.set_icon(Some(&icon), p.width() / 2, p.height() / 2);
                }
            });
        }
        frame.add_controller(drag);
        child
    }

    /// The actions of one card, for its buttons and menu.
    fn card_actions(self: &Rc<Self>, item: &Item) -> gio::SimpleActionGroup {
        let group = gio::SimpleActionGroup::new();
        let add = |name: &str, run: fn(&Rc<Inner>, &Item)| {
            let a = gio::SimpleAction::new(name, None);
            let item = item.clone();
            let weak = Rc::downgrade(self);
            a.connect_activate(move |_, _| {
                if let Some(inner) = weak.upgrade() {
                    run(&inner, &item);
                }
            });
            group.add_action(&a);
        };
        add("open", |i, item| {
            if i.selecting.get() {
                i.toggle_chosen(item);
            } else {
                i.annotate(item);
            }
        });
        add("copy", Inner::copy);
        add("annotate", Inner::annotate);
        add("show-in-files", |_, item| {
            show_in_files(&item.path);
        });
        add("copy-path", Inner::copy_path);
        add("delete", |i, item| i.delete(vec![item.path.clone()]));
        group
    }

    // ----- item actions (HI-04 to HI-06) -----

    /// The item the keyboard actions apply to: the selected card.
    fn current(&self) -> Option<Item> {
        for flow in self.boxes.borrow().iter() {
            if let Some(child) = flow.selected_children().first() {
                return self
                    .cards
                    .borrow()
                    .iter()
                    .find(|(c, _)| c == child)
                    .map(|(_, i)| i.clone());
            }
        }
        None
    }

    fn annotate(self: &Rc<Self>, item: &Item) {
        if let Some(app) = self.shared().and_then(|s| s.app()) {
            let uri = gio::File::for_path(&item.path).uri();
            app.activate_action(action::ANNOTATE_FILE, Some(&uri.to_variant()));
        }
    }

    fn copy(self: &Rc<Self>, item: &Item) {
        let writer = clipboard::writer(Some(self.window.upcast_ref()));
        let is_png = item.name.to_ascii_lowercase().ends_with(".png");
        let set = if is_png {
            match std::fs::read(&item.path) {
                Ok(bytes) => writer.set_png(glib::Bytes::from_owned(bytes)),
                Err(e) => {
                    self.toast(&format!("Not copied: {e}"));
                    return;
                }
            }
        } else {
            match gdk::Texture::from_filename(&item.path) {
                Ok(t) => writer.set_texture(t),
                Err(e) => {
                    self.toast(&format!("Not copied: {e}"));
                    return;
                }
            }
        };
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = set.await;
            if let Some(inner) = weak.upgrade() {
                match result {
                    Ok(()) => inner.toast("Copied to Clipboard"),
                    Err(e) => inner.toast(&format!("Not copied. {}", e.sentence())),
                }
            }
        });
    }

    fn copy_path(self: &Rc<Self>, item: &Item) {
        let set = clipboard::writer(Some(self.window.upcast_ref()))
            .set_text(item.path.to_string_lossy().into_owned());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = set.await;
            if let Some(inner) = weak.upgrade() {
                match result {
                    Ok(()) => inner.toast("File Path Copied"),
                    Err(e) => inner.toast(&format!("Not copied. {}", e.sentence())),
                }
            }
        });
    }

    /// Hides the files at once and trashes them when the toast goes,
    /// unless Undo was pressed; repeated deletes share one toast (HI-06).
    fn delete(self: &Rc<Self>, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        self.pending.borrow_mut().extend(paths);
        let n = self.pending.borrow().len();
        let title = if n == 1 {
            "Screenshot Deleted".to_owned()
        } else {
            format!("{n} Screenshots Deleted")
        };
        let existing = self.delete_toast.borrow().clone();
        match existing {
            Some(toast) => {
                toast.set_title(&title);
                self.toasts.add_toast(toast);
            }
            None => {
                let toast = adw::Toast::builder()
                    .title(title)
                    .button_label("Undo")
                    .timeout(5)
                    .build();
                let weak = Rc::downgrade(self);
                toast.connect_button_clicked(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        inner.pending.borrow_mut().clear();
                        inner.delete_toast.take();
                        inner.rebuild();
                    }
                });
                let weak = Rc::downgrade(self);
                toast.connect_dismissed(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        inner.delete_toast.take();
                        inner.commit_deletes();
                    }
                });
                self.toasts.add_toast(toast.clone());
                self.delete_toast.replace(Some(toast));
            }
        }
        self.rebuild();
    }

    /// Moves the files waiting behind the Undo toast to the trash.
    fn commit_deletes(&self) {
        let paths: Vec<PathBuf> = self.pending.borrow_mut().drain(..).collect();
        for path in paths {
            let file = gio::File::for_path(&path);
            glib::spawn_future_local(async move {
                if let Err(e) = file.trash_future(glib::Priority::DEFAULT).await {
                    log::warn!("cannot move {} to the trash: {e}", path.display());
                } else {
                    log::info!("moved {} to the trash", path.display());
                }
            });
        }
    }

    fn toast(&self, title: &str) {
        self.toasts.add_toast(adw::Toast::new(title));
    }

    // ----- selection mode (HI-10) -----

    fn set_selecting(&self, on: bool) {
        if self.selecting.replace(on) == on {
            return;
        }
        self.chosen.borrow_mut().clear();
        for flow in self.boxes.borrow().iter() {
            flow.unselect_all();
            self.configure_mode(flow);
        }
        if on {
            self.sections.add_css_class("selection-mode");
        } else {
            self.sections.remove_css_class("selection-mode");
        }
        for (child, _) in self.cards.borrow().iter() {
            child.remove_css_class("chosen");
        }
        self.update_selection_ui();
    }

    fn configure_mode(&self, flow: &gtk::FlowBox) {
        if self.selecting.get() {
            flow.set_selection_mode(gtk::SelectionMode::None);
            flow.set_activate_on_single_click(true);
        } else {
            flow.set_selection_mode(gtk::SelectionMode::Single);
            flow.set_activate_on_single_click(false);
        }
    }

    fn toggle_chosen(self: &Rc<Self>, item: &Item) {
        let now = {
            let mut chosen = self.chosen.borrow_mut();
            if !chosen.remove(&item.path) {
                chosen.insert(item.path.clone());
                true
            } else {
                false
            }
        };
        if let Some((child, _)) = self
            .cards
            .borrow()
            .iter()
            .find(|(_, i)| i.path == item.path)
        {
            if now {
                child.add_css_class("chosen");
            } else {
                child.remove_css_class("chosen");
            }
        }
        self.update_selection_ui();
    }

    fn update_selection_ui(&self) {
        let selecting = self.selecting.get();
        self.action_bar.set_revealed(selecting);
        if selecting {
            let n = self.chosen.borrow().len();
            self.title.set_title(&match n {
                0 => "Select Items".to_owned(),
                1 => "1 Selected".to_owned(),
                n => format!("{n} Selected"),
            });
            self.delete_chosen.set_sensitive(n > 0);
            // Chosen state survives a rebuild.
            for (child, item) in self.cards.borrow().iter() {
                if self.chosen.borrow().contains(&item.path) {
                    child.add_css_class("chosen");
                }
            }
        } else {
            self.title.set_title("Screenshots");
        }
    }

    // ----- setup page (FR-01 to FR-04) -----

    /// Reads the permission, shortcut, extensions and autostart again.
    fn refresh_setup(self: &Rc<Self>) {
        if self.frozen.get() {
            return;
        }
        let accel = self
            .shared()
            .and_then(|s| s.shortcut_accel(action::CAPTURE_REGION));
        self.setup.set_shortcut(accel.as_deref());
        self.setup
            .set_clipboard(glib::find_program_in_path("wl-copy").is_some());
        self.setup.set_login(autostart::enabled());
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let granted = crate::platform::capture::permission_granted().await;
            let caps = caps::Caps::probe().await;
            let languages = crate::platform::ocr::languages().await;
            if let Some(inner) = weak.upgrade()
                && !inner.frozen.get()
            {
                let before = inner.granted.replace(granted);
                inner.setup.set_capture(granted);
                inner.setup.set_caps(&caps);
                inner.setup.set_text_recognition(languages.as_deref());
                if before != granted {
                    inner.rebuild();
                }
            }
        });
    }

    fn setup_command(self: &Rc<Self>, cmd: setup::Cmd) {
        match cmd {
            setup::Cmd::AllowCapture => self.test_capture(),
            setup::Cmd::ChangeShortcut => change_shortcuts(),
            setup::Cmd::TurnOnOutlines => {
                if let Some(gs) = self.settings.gio() {
                    let _ = gs.set_boolean("outline-windows", true);
                }
                let weak = Rc::downgrade(self);
                glib::spawn_future_local(async move {
                    let ok = caps::enable_extension().await;
                    log::info!("turning on the Clipshot Shell extension: {ok}");
                    if let Some(inner) = weak.upgrade() {
                        if !ok {
                            inner.toast("The Clipshot Shell extension could not be turned on");
                        }
                        inner.refresh_setup();
                    }
                });
            }
            setup::Cmd::Details(topic) => {
                let (title, body) = setup::details(topic);
                let dialog = adw::AlertDialog::new(Some(title), Some(body));
                dialog.add_response("close", "_Close");
                dialog.present(Some(&self.window));
            }
            setup::Cmd::StartAtLogin(on) => {
                if let Err(e) = autostart::set(on) {
                    log::warn!("{e}");
                    self.toast("Start at Login could not be changed");
                }
                self.setup.set_login(autostart::enabled());
            }
            setup::Cmd::TakeScreenshot => self.capture(action::CAPTURE_REGION),
        }
    }

    /// A capture while this window has focus, so GNOME may ask for the
    /// screenshot permission (0.6); the picture itself is thrown away.
    fn test_capture(self: &Rc<Self>) {
        let Some(shared) = self.shared() else {
            return;
        };
        let capturer = shared.capturer();
        let weak = Rc::downgrade(self);
        glib::spawn_future_local(async move {
            let result = capturer.capture().await;
            if let Some(inner) = weak.upgrade() {
                match result {
                    Ok(_) => inner.toast("Screen Capture Allowed"),
                    Err(e) => inner.toast(e.sentence()),
                }
                inner.refresh_setup();
            }
        });
    }

    fn capture(&self, action: &'static str) {
        if let Some(shared) = self.shared() {
            shared.capture_hiding(self.window.upcast_ref(), action);
        }
    }

    fn choose_folder(self: &Rc<Self>) {
        let dialog = gtk::FileDialog::builder()
            .title("Choose the Save Folder")
            .modal(true)
            .build();
        let weak = Rc::downgrade(self);
        let window = self.window.clone();
        glib::spawn_future_local(async move {
            if let Ok(folder) = dialog.select_folder_future(Some(&window)).await
                && let (Some(path), Some(inner)) = (folder.path(), weak.upgrade())
            {
                inner.settings.set_save_folder(&path);
                inner.scan();
            }
        });
    }
}

/// The item menu (HI-04).
fn item_menu() -> gio::Menu {
    let menu = gio::Menu::new();
    menu.append(Some("Copy"), Some("card.copy"));
    menu.append(Some("Annotate"), Some("card.annotate"));
    menu.append(Some("Show in Files"), Some("card.show-in-files"));
    menu.append(Some("Copy File Path"), Some("card.copy-path"));
    let last = gio::Menu::new();
    last.append(Some("Delete"), Some("card.delete"));
    menu.append_section(None, &last);
    menu
}

fn show_in_files(path: &Path) {
    let uri = gio::File::for_path(path).uri().to_string();
    if let Some(app) = gio::Application::default() {
        app.activate_action(action::SHOW_IN_FILES, Some(&uri.to_variant()));
    }
}

/// Opens where the global shortcuts can be changed: the app's page in
/// GNOME Settings (L07: on GNOME 50 the portal cannot open its dialog).
pub fn change_shortcuts() {
    // PLATFORM-LIMIT(L07): GlobalShortcuts v1 has no ConfigureShortcuts, so Change opens the app's page in
    // Settings. Use ConfigureShortcuts when caps.portals.global_shortcuts >= 2.
    // See docs/platform-limits.md#l07
    let id = crate::config::APP_ID;
    if let Err(e) = gio::Subprocess::newv(
        &[
            std::ffi::OsStr::new("gnome-control-center"),
            std::ffi::OsStr::new("applications"),
            std::ffi::OsStr::new(id),
        ],
        gio::SubprocessFlags::NONE,
    ) {
        log::warn!("cannot open Settings: {e}");
    }
}

/// Every flow box in a window.
fn flow_boxes(root: &impl IsA<gtk::Widget>) -> Vec<gtk::FlowBox> {
    let mut out = Vec::new();
    let mut stack = vec![root.as_ref().clone()];
    while let Some(w) = stack.pop() {
        if let Ok(f) = w.clone().downcast::<gtk::FlowBox>() {
            out.push(f);
        }
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            stack.push(child);
        }
    }
    out
}

fn install_actions(inner: &Rc<Inner>) {
    let group = &inner.actions;
    let add = |name: &str, run: fn(&Rc<Inner>)| {
        let a = gio::SimpleAction::new(name, None);
        let weak = Rc::downgrade(inner);
        a.connect_activate(move |_, _| {
            if let Some(inner) = weak.upgrade() {
                run(&inner);
            }
        });
        group.add_action(&a);
    };
    add("new", |i| i.capture(action::CAPTURE_REGION));
    add("search", |i| {
        let on = !i.search_bar.is_search_mode();
        i.search_bar.set_search_mode(on);
    });
    add("select", |i| i.select.set_active(!i.select.is_active()));
    add("menu", |i| i.menu.popup());
    add("copy", |i| {
        if let Some(item) = i.current() {
            i.copy(&item);
        }
    });
    add("annotate", |i| {
        if let Some(item) = i.current() {
            i.annotate(&item);
        }
    });
    add("show-in-files", |i| {
        if let Some(item) = i.current() {
            show_in_files(&item.path);
        }
    });
    add("copy-path", |i| {
        if let Some(item) = i.current() {
            i.copy_path(&item);
        }
    });
    add("delete", |i| {
        let paths: Vec<PathBuf> = if i.selecting.get() {
            i.chosen.borrow().iter().cloned().collect()
        } else {
            i.current().map(|item| vec![item.path]).unwrap_or_default()
        };
        if i.selecting.get() {
            i.select.set_active(false);
        }
        i.delete(paths);
    });
    add("setup", |i| {
        i.force_setup.set(true);
        i.refresh_setup();
        i.rebuild();
    });
    add("back", |i| {
        i.force_setup.set(false);
        i.rebuild();
    });
    add("escape", |i| {
        if i.selecting.get() {
            i.select.set_active(false);
        } else if i.search_bar.is_search_mode() {
            i.search_bar.set_search_mode(false);
        } else if i.force_setup.get() {
            i.force_setup.set(false);
            i.rebuild();
        }
    });
    let capture = gio::SimpleAction::new("capture", Some(glib::VariantTy::STRING));
    let weak = Rc::downgrade(inner);
    capture.connect_activate(move |_, param| {
        let Some(inner) = weak.upgrade() else {
            return;
        };
        let target = param.and_then(|p| p.get::<String>()).unwrap_or_default();
        let action = match target.as_str() {
            action::CAPTURE_SCREEN => action::CAPTURE_SCREEN,
            action::CAPTURE_DELAY => action::CAPTURE_DELAY,
            _ => action::CAPTURE_REGION,
        };
        inner.capture(action);
    });
    group.add_action(&capture);

    // Keys from the action table, after the focused widget (search field,
    // cards) has had its turn.
    let shortcuts = gtk::ShortcutController::new();
    shortcuts.set_propagation_phase(gtk::PropagationPhase::Bubble);
    for spec in ACTIONS
        .iter()
        .filter(|a| matches!(a.scope, Scope::History | Scope::App))
    {
        if let Shortcut::Keys(keys) = spec.shortcut {
            for k in keys {
                if let Some(trigger) = gtk::ShortcutTrigger::parse_string(k) {
                    let prefix = if spec.scope == Scope::App {
                        "app"
                    } else {
                        "history"
                    };
                    shortcuts.add_shortcut(gtk::Shortcut::new(
                        Some(trigger),
                        Some(gtk::NamedAction::new(&format!("{prefix}.{}", spec.name))),
                    ));
                }
            }
        }
    }
    if let Some(trigger) = gtk::ShortcutTrigger::parse_string("Escape") {
        shortcuts.add_shortcut(gtk::Shortcut::new(
            Some(trigger),
            Some(gtk::NamedAction::new("history.escape")),
        ));
    }
    inner.window.add_controller(shortcuts);
}
