//! A drawn stand-in for a desktop, used as the frozen frame in UI dumps:
//! the mockup's wallpaper, top bar and three windows at the mockup's places.

use gtk::{cairo, gdk, glib};

/// Size of the mockup's stage and of the headless monitor.
pub const WIDTH: i32 = 1280;
pub const HEIGHT: i32 = 720;

/// The windows drawn on the fixture, as in the mockup: (x, y, w, h, dark).
pub const WINDOWS: [(f64, f64, f64, f64, bool); 3] = [
    (60.0, 72.0, 560.0, 392.0, false),
    (96.0, 420.0, 440.0, 250.0, true),
    (560.0, 150.0, 640.0, 470.0, false),
];

pub fn frame() -> Option<gdk::Texture> {
    frame_at(1)
}

/// The fixture drawn at `scale` times its logical size, as a HiDPI capture.
pub fn frame_at(scale: i32) -> Option<gdk::Texture> {
    let (pw, ph) = (WIDTH * scale, HEIGHT * scale);
    let mut surface = cairo::ImageSurface::create(cairo::Format::ARgb32, pw, ph).ok()?;
    {
        let cr = cairo::Context::new(&surface).ok()?;
        cr.scale(f64::from(scale), f64::from(scale));
        // Wallpaper: dark violet with blue and purple glows.
        cr.set_source_rgb(0.141, 0.122, 0.192);
        cr.paint().ok()?;
        for (x, y, r, (cr_, cg, cb)) in [
            (154.0, 58.0, 700.0, (0.239, 0.353, 0.596)),
            (1178.0, 691.0, 640.0, (0.506, 0.239, 0.612)),
            (896.0, 130.0, 450.0, (0.110, 0.443, 0.847)),
        ] {
            let g = cairo::RadialGradient::new(x, y, 0.0, x, y, r);
            g.add_color_stop_rgba(0.0, cr_, cg, cb, 1.0);
            g.add_color_stop_rgba(1.0, cr_, cg, cb, 0.0);
            cr.set_source(&g).ok()?;
            cr.paint().ok()?;
        }
        // Top bar.
        cr.set_source_rgb(0.0, 0.0, 0.0);
        cr.rectangle(0.0, 0.0, f64::from(WIDTH), 32.0);
        cr.fill().ok()?;
        cr.set_source_rgb(1.0, 1.0, 1.0);
        rounded(&cr, 12.0, 12.0, 34.0, 8.0, 4.0);
        cr.fill().ok()?;
        // Windows with header bars and grey lines for content.
        for (x, y, w, h, dark) in WINDOWS {
            let (bg, header, line) = if dark {
                (
                    (0.118, 0.118, 0.133),
                    (0.180, 0.180, 0.196),
                    (0.604, 0.604, 0.647),
                )
            } else {
                (
                    (0.980, 0.980, 0.984),
                    (0.922, 0.922, 0.929),
                    (0.784, 0.784, 0.812),
                )
            };
            cr.set_source_rgba(0.0, 0.0, 0.0, 0.35);
            rounded(&cr, x - 1.0, y - 1.0, w + 2.0, h + 2.0, 13.0);
            cr.fill().ok()?;
            cr.set_source_rgb(bg.0, bg.1, bg.2);
            rounded(&cr, x, y, w, h, 12.0);
            cr.fill().ok()?;
            cr.set_source_rgb(header.0, header.1, header.2);
            cr.rectangle(x, y + 12.0, w, 26.0);
            rounded(&cr, x, y, w, 30.0, 12.0);
            cr.fill().ok()?;
            cr.set_source_rgb(line.0, line.1, line.2);
            let mut ly = y + 60.0;
            let mut i = 0;
            while ly < y + h - 20.0 {
                let lw = (w - 60.0) * (0.45 + 0.5 * f64::from((i * 37) % 10) / 10.0);
                rounded(&cr, x + 30.0, ly, lw, 8.0, 4.0);
                cr.fill().ok()?;
                ly += 22.0;
                i += 1;
            }
        }
        // A blue swatch, for checking the magnifier's colour readout.
        cr.set_source_rgb(
            f64::from(0x35) / 255.0,
            f64::from(0x84) / 255.0,
            f64::from(0xe4) / 255.0,
        );
        cr.rectangle(1100.0, 560.0, 60.0, 30.0);
        cr.fill().ok()?;
    }
    surface.flush();
    let stride = surface.stride() as usize;
    let data = surface.data().ok()?.to_vec();
    let bytes = glib::Bytes::from_owned(data);
    Some(
        gdk::MemoryTexture::new(
            pw,
            ph,
            gdk::MemoryFormat::B8g8r8a8Premultiplied,
            &bytes,
            stride,
        )
        .into(),
    )
}

fn rounded(cr: &cairo::Context, x: f64, y: f64, w: f64, h: f64, r: f64) {
    use std::f64::consts::{FRAC_PI_2, PI};
    let r = r.min(w / 2.0).min(h / 2.0);
    cr.new_sub_path();
    cr.arc(x + w - r, y + r, r, -FRAC_PI_2, 0.0);
    cr.arc(x + w - r, y + h - r, r, 0.0, FRAC_PI_2);
    cr.arc(x + r, y + h - r, r, FRAC_PI_2, PI);
    cr.arc(x + r, y + r, r, PI, PI + FRAC_PI_2);
    cr.close_path();
}
