//! `--dump-ui`: render a surface with fixture data to a PNG.
//!
//! Meant to run inside `tools/headless.sh`, which provides a private
//! headless compositor, so nothing appears on the desktop. It also works on
//! a real display, where the window shows briefly.

use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use adw::prelude::*;
use clipshot_core::docking::Side;
use gtk::{gdk, glib, graphene};

type DumpResult = Result<(i32, i32), String>;
/// Checks a rendered overlay surface; returns a note on success.
type OverlayCheck = Box<dyn Fn(&crate::overlay::Overlay, &gdk::Texture) -> Result<String, String>>;
type Check = Box<dyn Fn(&gdk::Texture) -> Result<String, String>>;

/// A surface to render, an optional check of the rendered pixels, and
/// anything that must stay alive while it renders.
struct Built {
    window: gtk::Window,
    /// Device scale to render at (2 emulates a 200% monitor).
    scale: f32,
    check: Option<Check>,
    _keep: Option<Box<dyn std::any::Any>>,
}

impl From<gtk::Window> for Built {
    fn from(window: gtk::Window) -> Self {
        Self {
            window,
            scale: 1.0,
            check: None,
            _keep: None,
        }
    }
}

/// Every surface that can be dumped, in the order `all` writes them.
const SURFACES: &[&str] = &[
    "test",
    "icons",
    "osd",
    "overlay-ready",
    "overlay-selected",
    "overlay-magnifier",
    "overlay-low",
    "overlay-full",
    "overlay-more",
    "overlay-sheet",
    "overlay-ghost",
    "overlay-contrast",
    "overlay-2x",
];

/// The mockup's "Near the bottom edge" preset, and the whole screen.
const PRESET_LOW: clipshot_core::geometry::Rect =
    clipshot_core::geometry::Rect::new(150.0, 440.0, 420.0, 262.0);
const FULL: clipshot_core::geometry::Rect =
    clipshot_core::geometry::Rect::new(0.0, 0.0, 1280.0, 720.0);

/// The pointer for the magnifier dump: on the fixture's blue swatch.
const MAGNIFIER_POINTER: clipshot_core::geometry::Point =
    clipshot_core::geometry::Point::new(1120.0, 575.0);

/// The mockup's "Selected" preset.
const PRESET_SELECTED: clipshot_core::geometry::Rect =
    clipshot_core::geometry::Rect::new(600.0, 186.0, 560.0, 300.0);

pub fn run(surface: &str, out: &Path) -> glib::ExitCode {
    if let Err(err) = gtk::init() {
        eprintln!("clipshot: cannot open a display: {err}");
        return glib::ExitCode::FAILURE;
    }
    if let Err(err) = adw::init() {
        eprintln!("clipshot: cannot initialise libadwaita: {err}");
        return glib::ExitCode::FAILURE;
    }
    if let Some(display) = gtk::gdk::Display::default() {
        crate::ui::init(&display);
        let missing = crate::ui::missing_icons(&display);
        if !missing.is_empty() {
            eprintln!("clipshot: icons not found: {}", missing.join(", "));
            return glib::ExitCode::FAILURE;
        }
    }

    let jobs: Vec<(&str, PathBuf)> = if surface == "all" {
        if let Err(err) = std::fs::create_dir_all(out) {
            eprintln!("clipshot: cannot create {}: {err}", out.display());
            return glib::ExitCode::FAILURE;
        }
        SURFACES
            .iter()
            .map(|s| (*s, out.join(format!("{s}.png"))))
            .collect()
    } else if SURFACES.contains(&surface) {
        vec![(surface, out.to_path_buf())]
    } else {
        eprintln!(
            "clipshot: unknown surface {surface:?}; known: all, {}",
            SURFACES.join(", ")
        );
        return glib::ExitCode::FAILURE;
    };

    let mut failed = false;
    for (name, path) in jobs {
        match dump_one(name, &path) {
            Ok((w, h)) => println!("{name}: {w}x{h} -> {}", path.display()),
            Err(err) => {
                eprintln!("clipshot: {name}: {err}");
                failed = true;
            }
        }
    }
    if failed {
        glib::ExitCode::FAILURE
    } else {
        glib::ExitCode::SUCCESS
    }
}

fn build(surface: &str) -> Option<Built> {
    match surface {
        "test" => Some(test_window().into()),
        "icons" => Some(icons_window().into()),
        "osd" => Some(osd_window().into()),
        "overlay-ready" => overlay_surface(
            |_| {},
            Some(Box::new(|o, t| {
                let hint = o.first_report().and_then(|r| r.hint);
                check_ready(t, hint)
            })),
        ),
        "overlay-sheet" => overlay_surface(|st| st.sheet_open = true, None),
        "overlay-ghost" => {
            overlay_surface(|st| st.selection.set_ghost(Some(PRESET_SELECTED)), None)
        }
        "overlay-2x" => overlay_2x(),
        "overlay-contrast" => {
            if let Some(settings) = gtk::Settings::default() {
                settings.set_gtk_interface_contrast(gtk::InterfaceContrast::More);
            }
            overlay_surface(
                |st| {
                    st.high_contrast = true;
                    select(st, PRESET_SELECTED);
                },
                None,
            )
        }
        "overlay-selected" => overlay_surface(
            |st| select(st, PRESET_SELECTED),
            Some(Box::new(|o, t| {
                let pixels = check_selected(t)?;
                let toolbar = check_toolbar(o, PRESET_SELECTED, Side::Below, false)?;
                Ok(format!("{pixels}; {toolbar}"))
            })),
        ),
        "overlay-low" => overlay_surface(
            |st| select(st, PRESET_LOW),
            Some(Box::new(|o, _| {
                check_toolbar(o, PRESET_LOW, Side::Above, false)
            })),
        ),
        "overlay-full" => overlay_surface(
            |st| {
                st.selection.key_press(
                    clipshot_core::selection::Key::Char('f'),
                    clipshot_core::selection::Modifiers::NONE,
                );
                st.settle();
            },
            Some(Box::new(|o, _| check_toolbar(o, FULL, Side::Inside, false))),
        ),
        "overlay-more" => overlay_surface(
            |st| {
                select(st, PRESET_SELECTED);
                st.menu_open = true;
            },
            Some(Box::new(|o, _| {
                check_toolbar(o, PRESET_SELECTED, Side::Below, true)
            })),
        ),
        "overlay-magnifier" => overlay_surface(
            |st| {
                st.pointer = Some(MAGNIFIER_POINTER);
                st.settle();
            },
            Some(Box::new(|_, t| check_magnifier(t))),
        ),
        _ => None,
    }
}

/// A plain libadwaita window, used to prove the dump method.
fn test_window() -> gtk::Window {
    let page = adw::StatusPage::builder()
        .icon_name("camera-photo-symbolic")
        .title("UI Dump Test")
        .description("Rendered without appearing on the desktop")
        .build();
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&page));
    adw::Window::builder()
        .title("Clipshot")
        .default_width(640)
        .default_height(400)
        .content(&view)
        .build()
        .upcast()
}

/// The capture overlay on the headless monitor, with the fixture desktop as
/// the frozen frame and `setup` applied to its state.
fn overlay_surface(
    setup: impl FnOnce(&mut crate::overlay::ViewState),
    check: Option<OverlayCheck>,
) -> Option<Built> {
    let frame = crate::overlay::fixture::frame()?;
    let monitors = crate::platform::monitors::current_with_gdk();
    let overlay =
        crate::overlay::Overlay::new(frame, monitors, crate::overlay::Options::default(), |_| {})
            .ok()?;
    overlay.wait_for_pixels();
    overlay.with_first_state(setup);
    let window = overlay.first_window()?;
    let check = check.map(|c| {
        let overlay = overlay.clone();
        Box::new(move |t: &gdk::Texture| c(&overlay, t)) as Check
    });
    Some(Built {
        window,
        scale: 1.0,
        check,
        _keep: Some(Box::new(overlay)),
    })
}

/// Puts a selection on the overlay by driving the state machine, as a drag
/// from one corner to the other would.
fn select(state: &mut crate::overlay::ViewState, r: clipshot_core::geometry::Rect) {
    use clipshot_core::geometry::Point;
    use clipshot_core::selection::{Button, Modifiers};
    let sel = &mut state.selection;
    sel.press(r.origin(), Button::Primary, Modifiers::NONE, None);
    sel.motion(Point::new(r.right(), r.bottom()), Modifiers::NONE);
    sel.release(Point::new(r.right(), r.bottom()), Modifiers::NONE);
    state.settle();
}

/// The overlay as GTK draws it on a 200% monitor: a 2560x1440 frame on a
/// 1280x720 logical monitor, rendered at scale 2, checked pixel by pixel.
fn overlay_2x() -> Option<Built> {
    use clipshot_core::geometry::{Monitor, Rect};
    let frame = crate::overlay::fixture::frame_at(2)?;
    let (gdk_monitor, _) = crate::platform::monitors::current_with_gdk()
        .into_iter()
        .next()?;
    let monitor = Monitor {
        connector: "Meta-0".into(),
        logical: Rect::new(0.0, 0.0, 1280.0, 720.0),
        scale: 2.0,
    };
    let options = crate::overlay::Options {
        hints: false,
        ..crate::overlay::Options::default()
    };
    let overlay =
        crate::overlay::Overlay::new(frame, vec![(gdk_monitor, monitor)], options, |_| {}).ok()?;
    let window = overlay.first_window()?;
    Some(Built {
        window,
        scale: 2.0,
        check: Some(Box::new(|t: &gdk::Texture| {
            let fixture = crate::overlay::fixture::frame_at(2).ok_or("no fixture")?;
            compare_shaded(t, &fixture, None)
        })),
        _keep: Some(Box::new(overlay)),
    })
}

/// Every pixel of `rendered` is `fixture` under a 20% shade (outside `skip`).
fn compare_shaded(
    rendered: &gdk::Texture,
    fixture: &gdk::Texture,
    skip: Option<clipshot_core::geometry::Rect>,
) -> Result<String, String> {
    let (got, gs) = pixels(rendered);
    let (want, ws) = pixels(fixture);
    let (w, h) = (fixture.width() as usize, fixture.height() as usize);
    if (rendered.width() as usize, rendered.height() as usize) != (w, h) {
        return Err(format!(
            "rendered {}x{}, expected {w}x{h}",
            rendered.width(),
            rendered.height()
        ));
    }
    let (mut wrong, mut worst, mut compared) = (0usize, 0u8, 0usize);
    let mut worst_at = (0usize, 0usize);
    for y in 0..h {
        for x in 0..w {
            if skip.is_some_and(|r| {
                r.contains(clipshot_core::geometry::Point::new(x as f64, y as f64))
            }) {
                continue;
            }
            compared += 1;
            for c in 0..3 {
                let expected = (f32::from(want[y * ws + x * 4 + c]) * 0.8).round() as u8;
                let diff = got[y * gs + x * 4 + c].abs_diff(expected);
                if diff > worst {
                    worst = diff;
                    worst_at = (x, y);
                }
                if diff > 1 {
                    wrong += 1;
                }
            }
        }
    }
    if wrong > 0 {
        // Show rendered and expected red values around the worst pixel.
        let (wx, wy) = worst_at;
        for y in wy.saturating_sub(2)..(wy + 3).min(h) {
            let row = |buf: &[u8], st: usize, f: f32| {
                (wx.saturating_sub(4)..(wx + 5).min(w))
                    .map(|x| format!("{:3}", (f32::from(buf[y * st + x * 4]) * f).round() as u8))
                    .collect::<Vec<_>>()
                    .join(" ")
            };
            eprintln!(
                "  y={y}  got {}  |  want {}",
                row(&got, gs, 1.0),
                row(&want, ws, 0.8)
            );
        }
    }
    if wrong == 0 {
        Ok(format!(
            "all {compared} pixels match at {w}x{h} (largest difference {worst})"
        ))
    } else {
        Err(format!(
            "{wrong} channel values differ by more than 1 (largest {worst}) at {w}x{h}"
        ))
    }
}

/// RGBA bytes of a texture.
fn pixels(texture: &gdk::Texture) -> (Vec<u8>, usize) {
    let mut d = gdk::TextureDownloader::new(texture);
    d.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, stride) = d.download_bytes();
    (bytes.to_vec(), stride)
}

/// 3.1: outside the chrome (the hint bar and its shadow), every pixel is the
/// fixture under a 20% shade.
fn check_ready(
    rendered: &gdk::Texture,
    hint: Option<clipshot_core::geometry::Rect>,
) -> Result<String, String> {
    let chrome = hint.map(|r| r.inflate(12.0));
    let fixture = crate::overlay::fixture::frame().ok_or("no fixture")?;
    let (got, gs) = pixels(rendered);
    let (want, ws) = pixels(&fixture);
    let (w, h) = (fixture.width() as usize, fixture.height() as usize);
    if (rendered.width() as usize, rendered.height() as usize) != (w, h) {
        return Err(format!(
            "rendered {}x{}, expected {w}x{h}",
            rendered.width(),
            rendered.height()
        ));
    }
    let mut wrong = 0usize;
    let mut worst = 0u8;
    let mut compared = 0usize;
    for y in 0..h {
        for x in 0..w {
            if chrome.is_some_and(|r| {
                r.contains(clipshot_core::geometry::Point::new(x as f64, y as f64))
            }) {
                continue;
            }
            compared += 1;
            for c in 0..3 {
                let src = want[y * ws + x * 4 + c];
                let expected = (f32::from(src) * 0.8).round() as u8;
                let diff = got[y * gs + x * 4 + c].abs_diff(expected);
                worst = worst.max(diff);
                if diff > 1 {
                    wrong += 1;
                }
            }
        }
    }
    if wrong == 0 {
        Ok(format!(
            "all {compared} pixels outside the hint bar are the fixture under a 20% shade (largest difference {worst})"
        ))
    } else {
        Err(format!(
            "{wrong} channel values differ by more than 1 (largest {worst})"
        ))
    }
}

/// 3.2: border, handles and grips at the mockup's sizes, the selection
/// itself unshaded and 50% shade outside.
fn check_selected(rendered: &gdk::Texture) -> Result<String, String> {
    let fixture = crate::overlay::fixture::frame().ok_or("no fixture")?;
    let (got, gs) = pixels(rendered);
    let (want, ws) = pixels(&fixture);
    let px = |buf: &[u8], stride: usize, x: i32, y: i32| {
        let i = y as usize * stride + x as usize * 4;
        [buf[i], buf[i + 1], buf[i + 2]]
    };
    let r = PRESET_SELECTED;
    let (x0, y0, x1, y1) = (r.x as i32, r.y as i32, r.right() as i32, r.bottom() as i32);
    let (cx, cy) = ((x0 + x1) / 2, (y0 + y1) / 2);
    let mut problems = Vec::new();
    let mut expect = |name: &str, x: i32, y: i32, test: &dyn Fn([u8; 3]) -> bool| {
        let p = px(&got, gs, x, y);
        if !test(p) {
            problems.push(format!("{name} at ({x}, {y}) is {p:?}"));
        }
    };
    let white = |p: [u8; 3]| p.iter().all(|&c| c >= 250);
    let shaded = |want: [u8; 3]| {
        move |p: [u8; 3]| {
            p.iter()
                .zip(want)
                .all(|(&g, w)| g.abs_diff((f32::from(w) * 0.5).round() as u8) <= 1)
        }
    };
    // White border, 2 px inside the edge, away from handles and grips.
    expect("border top", x0 + 100, y0, &white);
    expect("border top inner", x0 + 100, y0 + 1, &white);
    expect("border left", x0, y0 + 100, &white);
    expect("border right", x1 - 1, y0 + 100, &white);
    // Inside the border the frame is untouched.
    let inside = px(&want, ws, x0 + 100, y0 + 3);
    expect("inside", x0 + 100, y0 + 3, &move |p: [u8; 3]| p == inside);
    // The dark line outside: half of the 50% shaded frame.
    let o = px(&want, ws, x0 + 100, y0 - 1);
    expect("outline", x0 + 100, y0 - 1, &move |p: [u8; 3]| {
        p.iter()
            .zip(o)
            .all(|(&g, w)| g.abs_diff((f32::from(w) * 0.25).round() as u8) <= 2)
    });
    // Shade outside, beyond the outline and any handle shadow.
    let far = px(&want, ws, 100, 600);
    expect("shade", 100, 600, &shaded(far));
    // Corner handles: 12 px discs centred on the border midline.
    for (name, hx, hy) in [
        ("handle nw", x0 + 1, y0 + 1),
        ("handle ne", x1 - 1, y0 + 1),
        ("handle sw", x0 + 1, y1 - 1),
        ("handle se", x1 - 1, y1 - 1),
    ] {
        expect(name, hx, hy, &white);
        expect(name, hx + 4, hy, &white);
        expect(name, hx - 4, hy, &white);
    }
    // Edge grips: 16x6 bars centred on each edge.
    for (name, gx, gy) in [("grip n", cx, y0 + 1), ("grip s", cx, y1 - 1)] {
        expect(name, gx - 7, gy, &white);
        expect(name, gx + 7, gy, &white);
        expect(name, gx, gy + 2, &white);
    }
    for (name, gx, gy) in [("grip w", x0 + 1, cy), ("grip e", x1 - 1, cy)] {
        expect(name, gx, gy - 7, &white);
        expect(name, gx, gy + 7, &white);
        expect(name, gx + 2, gy, &white);
    }
    if problems.is_empty() {
        Ok("border 2+1 px, four 12 px handles, four 16x6 grips, 50% shade outside".into())
    } else {
        Err(problems.join("; "))
    }
}

/// 3.4: the toolbar sits where the docking rules put it for its real size,
/// on the mockup preset's side, with the buttons in the fixed order; with
/// `menu`, the More menu is open where the rules put it.
fn check_toolbar(
    overlay: &crate::overlay::Overlay,
    selection: clipshot_core::geometry::Rect,
    side: Side,
    menu: bool,
) -> Result<String, String> {
    use clipshot_core::docking;
    use clipshot_core::geometry::{Rect, Size};
    let report = overlay.first_report().ok_or("no overlay view")?;
    let bounds = Rect::new(0.0, 0.0, 1280.0, 720.0);
    let (bar, got_side) = report.toolbar.ok_or("toolbar not shown")?;
    if got_side != side {
        return Err(format!(
            "toolbar is {got_side:?}, the mockup preset has it {side:?}"
        ));
    }
    let size = Size::new(bar.w, bar.h);
    let want = docking::place_toolbar(selection, size, bounds);
    if (want.origin.x - bar.x).abs() > 0.5 || (want.origin.y - bar.y).abs() > 0.5 {
        return Err(format!(
            "toolbar at ({}, {}), rules say ({}, {})",
            bar.x, bar.y, want.origin.x, want.origin.y
        ));
    }
    if !bounds.contains_rect(&bar) {
        return Err(format!("toolbar {bar:?} leaves the screen"));
    }
    const ORDER: [&str; 5] = ["Copy", "Save", "Annotate", "More", "Cancel"];
    if report.buttons != ORDER {
        return Err(format!("buttons are {:?}", report.buttons));
    }
    let mut note = format!(
        "toolbar {side:?} at ({}, {}) size {}x{}, buttons {}",
        bar.x,
        bar.y,
        bar.w,
        bar.h,
        ORDER.join(", ")
    );
    match (menu, report.menu) {
        (true, Some(m)) => {
            let want = docking::place_menu(want, size, Size::new(m.w, m.h), bounds);
            if (want.x - m.x).abs() > 0.5 || (want.y - m.y).abs() > 0.5 || !bounds.contains_rect(&m)
            {
                return Err(format!(
                    "menu at ({}, {}), rules say ({}, {})",
                    m.x, m.y, want.x, want.y
                ));
            }
            note.push_str(&format!("; menu at ({}, {})", m.x, m.y));
        }
        (true, None) => return Err("menu not shown".into()),
        (false, Some(_)) => return Err("menu shown but not opened".into()),
        (false, None) => {}
    }
    Ok(note)
}

/// 3.3: the magnifier's centre pixel shows the fixture pixel under the
/// pointer, magnified 8x.
fn check_magnifier(rendered: &gdk::Texture) -> Result<String, String> {
    use clipshot_core::geometry::{Rect, Size};
    let fixture = crate::overlay::fixture::frame().ok_or("no fixture")?;
    let (got, gs) = pixels(rendered);
    let (want, ws) = pixels(&fixture);
    let p = MAGNIFIER_POINTER;
    let bounds = Rect::new(0.0, 0.0, 1280.0, 720.0);
    let o = clipshot_core::docking::place_loupe(p, Size::new(124.0, 160.0), bounds);
    // 2 px border, seven 8 px cells, then the middle of the centre cell.
    let (cx, cy) = (o.x as usize + 2 + 56 + 4, o.y as usize + 2 + 56 + 4);
    let at = |buf: &[u8], stride: usize, x: usize, y: usize| {
        let i = y * stride + x * 4;
        [buf[i], buf[i + 1], buf[i + 2]]
    };
    let expected = at(&want, ws, p.x as usize, p.y as usize);
    let shown = at(&got, gs, cx, cy);
    // The cell is 8 px wide: its inner 6 x 6 pixels are all the same colour.
    let uniform =
        (cx - 2..cx + 3).all(|x| (cy - 2..cy + 3).all(|y| at(&got, gs, x, y) == expected));
    if shown == expected && uniform {
        Ok(format!(
            "centre cell at ({cx}, {cy}) is #{:02X}{:02X}{:02X}, the fixture pixel under the pointer",
            expected[0], expected[1], expected[2]
        ))
    } else {
        Err(format!(
            "centre cell shows {shown:?}, expected {expected:?} (uniform: {uniform})"
        ))
    }
}

/// Every bundled icon at 16 and 32 px, to check they load and recolour.
fn icons_window() -> gtk::Window {
    let grid = gtk::FlowBox::builder()
        .max_children_per_line(8)
        .selection_mode(gtk::SelectionMode::None)
        .row_spacing(12)
        .column_spacing(12)
        .margin_top(18)
        .margin_bottom(18)
        .margin_start(18)
        .margin_end(18)
        .build();
    let mut names: Vec<&str> = clipshot_core::actions::ACTIONS
        .iter()
        .filter_map(|a| a.icon)
        .collect();
    names.sort_unstable();
    names.dedup();
    for name in names {
        let cell = gtk::Box::new(gtk::Orientation::Vertical, 4);
        let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        row.set_halign(gtk::Align::Center);
        row.append(&gtk::Image::builder().icon_name(name).pixel_size(16).build());
        row.append(&gtk::Image::builder().icon_name(name).pixel_size(32).build());
        cell.append(&row);
        let label = gtk::Label::new(Some(
            name.trim_start_matches("clipshot-")
                .trim_end_matches("-symbolic"),
        ));
        label.add_css_class("caption");
        cell.append(&label);
        grid.insert(&cell, -1);
    }
    let view = adw::ToolbarView::new();
    view.add_top_bar(&adw::HeaderBar::new());
    view.set_content(Some(&grid));
    adw::Window::builder()
        .title("Bundled Icons")
        .default_width(720)
        .content(&view)
        .build()
        .upcast()
}

/// The overlay's dark chrome over a busy background, drawn with the style
/// sheet's tokens: toolbar with Copy as the default, size pill, hint bar.
fn osd_window() -> gtk::Window {
    use clipshot_core::actions::{Scope, find};
    let toolbar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    toolbar.add_css_class("clipshot-osd");
    toolbar.add_css_class("clipshot-toolbar");
    for name in ["copy", "save", "annotate"] {
        let Some(spec) = find(Scope::Overlay, name) else {
            continue;
        };
        let content = adw::ButtonContent::builder()
            .icon_name(spec.icon.unwrap_or_default())
            .label(spec.label)
            .build();
        let button = gtk::Button::builder()
            .child(&content)
            .tooltip_text(spec.tooltip)
            .build();
        if name == "copy" {
            button.add_css_class("default");
        }
        toolbar.append(&button);
    }
    toolbar.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    for name in ["more", "cancel"] {
        let Some(spec) = find(Scope::Overlay, name) else {
            continue;
        };
        let button = gtk::Button::from_icon_name(spec.icon.unwrap_or_default());
        button.set_tooltip_text(Some(spec.tooltip));
        toolbar.append(&button);
    }
    let pill = gtk::Label::new(Some("560 × 300"));
    pill.add_css_class("clipshot-osd");
    pill.add_css_class("clipshot-pill");
    pill.set_halign(gtk::Align::Start);

    let hint = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    hint.add_css_class("clipshot-osd");
    hint.add_css_class("clipshot-hint");
    for (key, text) in [
        ("Enter", "Copy"),
        ("Ctrl S", "Save"),
        ("E", "Annotate"),
        ("Esc", "Cancel"),
    ] {
        let item = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        item.set_valign(gtk::Align::Center);
        for k in key.split(' ') {
            let cap = gtk::Label::new(Some(k));
            cap.add_css_class("clipshot-keycap");
            item.append(&cap);
        }
        item.append(&gtk::Label::new(Some(text)));
        hint.append(&item);
    }

    let column = gtk::Box::new(gtk::Orientation::Vertical, 18);
    column.set_halign(gtk::Align::Center);
    column.set_valign(gtk::Align::Center);
    column.append(&pill);
    column.append(&toolbar);
    column.append(&hint);
    let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
    backdrop.add_css_class("clipshot-dump-backdrop");
    backdrop.append(&column);
    column.set_vexpand(true);

    let css = gtk::CssProvider::new();
    css.load_from_string(
        ".clipshot-dump-backdrop { background: linear-gradient(135deg, #3d5a98, #241f31 40%, #ffffff 60%, #813d9c); }",
    );
    if let Some(display) = gtk::gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &css,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    }
    gtk::Window::builder()
        .title("Overlay Chrome")
        .default_width(720)
        .default_height(300)
        .decorated(false)
        .child(&backdrop)
        .build()
}

/// Shows the window, waits for its first frame, renders it, saves a PNG and
/// runs the surface's check.
fn dump_one(surface: &str, path: &Path) -> DumpResult {
    let built = build(surface).ok_or("no builder for this surface")?;
    let window = built.window.clone();
    let scale = built.scale;
    let check = Rc::new(built.check);
    let main_loop = glib::MainLoop::new(None, false);
    let result: Rc<RefCell<Option<DumpResult>>> = Rc::default();

    window.connect_map({
        let main_loop = main_loop.clone();
        let result = result.clone();
        let path = path.to_path_buf();
        move |window| {
            let Some(clock) = window.frame_clock() else {
                result.replace(Some(Err("window has no frame clock".into())));
                main_loop.quit();
                return;
            };
            // Render after the second painted frame, once chrome placed on
            // map has been laid out.
            let frames = Rc::new(std::cell::Cell::new(0u32));
            let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
            let id = clock.connect_after_paint({
                let window = window.clone();
                let main_loop = main_loop.clone();
                let result = result.clone();
                let path = path.clone();
                let handler = handler.clone();
                let check = check.clone();
                let frames = frames.clone();
                move |clock| {
                    frames.set(frames.get() + 1);
                    if frames.get() < 2 {
                        clock.request_phase(gtk::gdk::FrameClockPhase::PAINT);
                        return;
                    }
                    if let Some(id) = handler.take() {
                        clock.disconnect(id);
                    }
                    let window = window.clone();
                    let main_loop = main_loop.clone();
                    let result = result.clone();
                    let path = path.clone();
                    let check = check.clone();
                    glib::idle_add_local_once(move || {
                        let outcome = render(&window, &path, scale).and_then(|(w, h, texture)| {
                            match check.as_ref() {
                                Some(check) => check(&texture).map(|note| {
                                    println!("  check passed: {note}");
                                    (w, h)
                                }),
                                None => Ok((w, h)),
                            }
                        });
                        result.replace(Some(outcome));
                        main_loop.quit();
                    });
                }
            });
            handler.replace(Some(id));
        }
    });

    window.present();
    // The timeout clears its own id when it fires, so only a pending one is removed.
    let timeout: Rc<RefCell<Option<glib::SourceId>>> = Rc::default();
    let id = glib::timeout_add_local_once(std::time::Duration::from_secs(10), {
        let main_loop = main_loop.clone();
        let result = result.clone();
        let timeout = timeout.clone();
        move || {
            timeout.take();
            result.replace(Some(Err("timed out waiting for the first frame".into())));
            main_loop.quit();
        }
    });
    timeout.replace(Some(id));
    main_loop.run();
    if let Some(id) = timeout.take() {
        id.remove();
    }
    window.destroy();
    result.take().unwrap_or_else(|| Err("no result".into()))
}

fn render(
    window: &gtk::Window,
    path: &Path,
    scale: f32,
) -> Result<(i32, i32, gdk::Texture), String> {
    let (w, h) = (window.width(), window.height());
    if w <= 0 || h <= 0 {
        return Err(format!("window has no size ({w}x{h})"));
    }
    let paintable = gtk::WidgetPaintable::new(Some(window));
    let snapshot = gtk::Snapshot::new();
    snapshot.scale(scale, scale);
    paintable.snapshot(&snapshot, f64::from(w), f64::from(h));
    let node = snapshot.to_node().ok_or("nothing was drawn")?;
    let renderer = window.renderer().ok_or("window has no renderer")?;
    let viewport = graphene::Rect::new(0.0, 0.0, w as f32 * scale, h as f32 * scale);
    let texture = renderer.render_texture(&node, Some(&viewport));
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    texture
        .save_to_png(path)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok((w, h, texture))
}
