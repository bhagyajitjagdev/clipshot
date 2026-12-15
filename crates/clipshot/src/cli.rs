//! Check commands that run in their own short-lived process.
//!
//! These never register the application on the session bus, so they work
//! next to a running instance. Everything else on the command line goes to
//! `GApplication`.

use std::ffi::OsString;
use std::path::PathBuf;

use adw::prelude::*;
use gtk::glib;

use crate::{config, dump, platform, save, settings};

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Version,
    /// Print the capability probe as JSON.
    PrintCaps,
    /// Print the monitors and the expected capture scale as JSON.
    PrintMonitors,
    /// Print every setting and its value.
    PrintSettings,
    /// Run one real step of the app and report the result.
    SelfTest(SelfTest),
    /// Render one surface, or `all` of them, to PNG.
    DumpUi {
        surface: String,
        out: PathBuf,
    },
    /// Open an image file in the annotation editor (W-10).
    Edit {
        file: PathBuf,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum SelfTest {
    /// One real capture, written to a PNG (flashes the screen).
    Capture { out: PathBuf },
    /// Crops a fixture image and saves it into DIR with the default name.
    /// FORMAT is png (the default), jpeg or webp.
    Save {
        dir: PathBuf,
        format: clipshot_core::naming::ImageFormat,
    },
    /// Asks the running app (starting it if needed) for a sample notification.
    Notify { kind: String },
    /// Imports an old config file into in-memory settings and prints them.
    Import { file: PathBuf },
    /// Flips every Preferences row bound to a setting and checks the
    /// setting followed (in-memory settings; needs a display).
    Prefs,
}

/// Help text for the commands above, shown by `--help` next to the
/// `GApplication` options.
pub const OPTIONS: &[(&str, &str, &str)] = &[
    ("version", "Print the version and exit", ""),
    ("debug", "Log details as well", ""),
    (
        "print-caps",
        "Print what the desktop offers, as JSON, and exit",
        "",
    ),
    (
        "dump-ui",
        "Render SURFACE to OUT.png (or all surfaces into a folder) and exit",
        "SURFACE OUT.png",
    ),
    ("edit", "Open FILE in the annotation editor", "FILE"),
];

/// Lists the check commands in `--help`. They are handled before
/// `GApplication` sees the command line, so these entries only document them.
pub fn add_help_entries(app: &adw::Application) {
    for (name, description, arg) in OPTIONS {
        let (kind, arg) = if arg.is_empty() {
            (glib::OptionArg::None, None)
        } else {
            (glib::OptionArg::String, Some(*arg))
        };
        app.add_main_option(
            name,
            glib::Char::from(0),
            glib::OptionFlags::NONE,
            kind,
            description,
            arg,
        );
    }
}

/// Runs a check command in this process and returns its exit code.
pub fn run(command: Command) -> glib::ExitCode {
    match command {
        Command::Version => {
            println!("{}", version_line());
            glib::ExitCode::SUCCESS
        }
        Command::PrintCaps => {
            // GTK is needed for the Wayland globals and the libadwaita
            // version; the rest of the probe works without a display.
            if gtk::init().is_ok() {
                let _ = adw::init();
            }
            let caps = glib::MainContext::default().block_on(platform::caps::Caps::probe());
            println!("{}", caps.to_json());
            glib::ExitCode::SUCCESS
        }
        Command::PrintMonitors => {
            if let Err(err) = gtk::init() {
                eprintln!("clipshot: cannot open a display: {err}");
                return glib::ExitCode::FAILURE;
            }
            println!(
                "{}",
                platform::monitors::report_json(&platform::monitors::current())
            );
            glib::ExitCode::SUCCESS
        }
        Command::PrintSettings => {
            print!("{}", settings::Settings::new().dump());
            glib::ExitCode::SUCCESS
        }
        Command::SelfTest(test) => self_test(test),
        Command::DumpUi { surface, out } => dump::run(&surface, &out),
        Command::Edit { file } => edit(&file),
    }
}

fn self_test(test: SelfTest) -> glib::ExitCode {
    match test {
        SelfTest::Prefs => {
            if gtk::init().is_err() || adw::init().is_err() {
                eprintln!("clipshot: cannot open a display");
                return glib::ExitCode::FAILURE;
            }
            // In memory only: the real settings are never touched.
            let Some(settings) = settings::Settings::in_memory() else {
                eprintln!("clipshot: the settings schema is not installed");
                return glib::ExitCode::FAILURE;
            };
            match crate::prefs::self_test(&settings) {
                Ok(note) => {
                    println!("{note}");
                    glib::ExitCode::SUCCESS
                }
                Err(e) => {
                    eprintln!("clipshot: {e}");
                    glib::ExitCode::FAILURE
                }
            }
        }
        SelfTest::Import { file } => {
            // In memory only: the real settings are never touched.
            let Some(settings) = settings::Settings::in_memory() else {
                eprintln!("clipshot: the settings schema is not installed");
                return glib::ExitCode::FAILURE;
            };
            settings.import_old_config(&file);
            println!("save-folder {}", settings.save_folder().display());
            glib::ExitCode::SUCCESS
        }
        SelfTest::Notify { kind } => {
            const KINDS: &[&str] = &["saved", "saved-copied", "copied", "countdown", "failed"];
            if !KINDS.contains(&kind.as_str()) {
                eprintln!(
                    "clipshot: unknown notification {kind:?}; known: {}",
                    KINDS.join(", ")
                );
                return glib::ExitCode::FAILURE;
            }
            match activate_remote(
                crate::app::action::SAMPLE_NOTIFICATION,
                Some(kind.to_variant()),
            ) {
                Ok(()) => glib::ExitCode::SUCCESS,
                Err(err) => {
                    eprintln!("clipshot: cannot reach the app: {err}");
                    glib::ExitCode::FAILURE
                }
            }
        }
        SelfTest::Save { dir, format } => {
            // A 640x400 gradient, cropped to an odd-sized area.
            let (w, h) = (640u32, 400u32);
            let mut data = Vec::with_capacity((w * h * 4) as usize);
            for y in 0..h {
                for x in 0..w {
                    data.extend_from_slice(&[(x % 256) as u8, (y % 256) as u8, 128, 255]);
                }
            }
            let bytes = glib::Bytes::from_owned(data);
            let texture = gtk::gdk::MemoryTexture::new(
                w as i32,
                h as i32,
                gtk::gdk::MemoryFormat::R8g8b8a8,
                &bytes,
                w as usize * 4,
            );
            let crop = clipshot_core::geometry::PixelRect::new(37, 23, 301, 157);
            let options = save::Options {
                dir,
                pattern: clipshot_core::naming::DEFAULT_PATTERN.to_owned(),
                if_exists: clipshot_core::naming::IfExists::AddNumber,
                counter: 1,
                format,
                quality: 90,
            };
            match glib::MainContext::default().block_on(save::save(
                texture.upcast(),
                Some(crop),
                options,
            )) {
                Ok(saved) => {
                    println!(
                        "saved {}x{} -> {}",
                        saved.width,
                        saved.height,
                        saved.path.display()
                    );
                    glib::ExitCode::SUCCESS
                }
                Err(err) => {
                    eprintln!("clipshot: {} ({err})", err.sentence());
                    glib::ExitCode::FAILURE
                }
            }
        }
        SelfTest::Capture { out } => {
            let capturer = platform::capture::capturer();
            match glib::MainContext::default().block_on(capturer.capture()) {
                Ok(frame) => match frame.texture.save_to_png(&out) {
                    Ok(()) => {
                        println!(
                            "captured {}x{} in {} ms -> {}",
                            frame.texture.width(),
                            frame.texture.height(),
                            frame.elapsed.as_millis(),
                            out.display()
                        );
                        glib::ExitCode::SUCCESS
                    }
                    Err(err) => {
                        eprintln!("clipshot: cannot write {}: {err}", out.display());
                        glib::ExitCode::FAILURE
                    }
                },
                Err(err) => {
                    eprintln!("clipshot: {} ({})", err.sentence(), err.detail());
                    glib::ExitCode::FAILURE
                }
            }
        }
    }
}

/// Asks the running app, starting it if needed, to open `file` in the
/// editor.
fn edit(file: &std::path::Path) -> glib::ExitCode {
    let path = match std::fs::canonicalize(file) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("clipshot: cannot open {}: {err}", file.display());
            return glib::ExitCode::FAILURE;
        }
    };
    let uri = gtk::gio::File::for_path(&path).uri().to_string();
    match activate_remote(crate::app::action::ANNOTATE_FILE, Some(uri.to_variant())) {
        Ok(()) => glib::ExitCode::SUCCESS,
        Err(err) => {
            eprintln!("clipshot: cannot reach the app: {err}");
            glib::ExitCode::FAILURE
        }
    }
}

/// Runs an action in the app over D-Bus, starting it if needed.
fn activate_remote(action: &str, param: Option<glib::Variant>) -> Result<(), glib::Error> {
    use gtk::gio;
    let bus = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE)?;
    let path = format!("/{}", config::APP_ID.replace('.', "/"));
    let params: Vec<glib::Variant> = param.into_iter().collect();
    let platform_data = glib::VariantDict::new(None).end();
    bus.call_sync(
        Some(config::APP_ID),
        &path,
        "org.freedesktop.Application",
        "ActivateAction",
        Some(&glib::Variant::tuple_from_iter([
            action.to_variant(),
            params.to_variant(),
            platform_data,
        ])),
        None,
        gio::DBusCallFlags::NONE,
        10_000,
        gio::Cancellable::NONE,
    )?;
    Ok(())
}

fn version_line() -> String {
    if config::is_devel() {
        format!(
            "clipshot {} (development build, {})",
            config::VERSION,
            config::APP_ID
        )
    } else {
        format!("clipshot {}", config::VERSION)
    }
}

/// Returns `Ok(None)` when the arguments are not a check command.
pub fn parse(args: &[OsString]) -> Result<Option<Command>, String> {
    let Some(first) = args.get(1).and_then(|a| a.to_str()) else {
        return Ok(None);
    };
    let rest = &args[2..];
    match first {
        "--version" | "-v" => {
            no_more(rest, first)?;
            Ok(Some(Command::Version))
        }
        "--print-caps" => {
            no_more(rest, first)?;
            Ok(Some(Command::PrintCaps))
        }
        "--print-monitors" => {
            no_more(rest, first)?;
            Ok(Some(Command::PrintMonitors))
        }
                "--edit" => match rest {
            [file] => Ok(Some(Command::Edit {
                file: PathBuf::from(file),
            })),
            _ => Err("usage: clipshot --edit FILE".into()),
        },
        "--self-test" => match rest {
            [test, out] if test == "capture" => Ok(Some(Command::SelfTest(SelfTest::Capture {
                out: PathBuf::from(out),
            }))),
                        [test, dir] if test == "save" => Ok(Some(Command::SelfTest(SelfTest::Save {
                dir: PathBuf::from(dir),
                format: clipshot_core::naming::ImageFormat::Png,
            }))),
            [test, dir, format] if test == "save" => {
                use clipshot_core::naming::ImageFormat;
                let format = match format.to_str() {
                    Some("png") => ImageFormat::Png,
                    Some("jpeg" | "jpg") => ImageFormat::Jpeg,
                    Some("webp") => ImageFormat::Webp,
                    _ => return Err("FORMAT is png, jpeg or webp".to_owned()),
                };
                Ok(Some(Command::SelfTest(SelfTest::Save {
                    dir: PathBuf::from(dir),
                    format,
                })))
            }
            [test, kind] if test == "notify" => Ok(Some(Command::SelfTest(SelfTest::Notify {
                kind: kind
                    .to_str()
                    .ok_or("the kind is not valid text")?
                    .to_owned(),
            }))),
                        [test] if test == "prefs" => Ok(Some(Command::SelfTest(SelfTest::Prefs))),
            [test, file] if test == "import" => Ok(Some(Command::SelfTest(SelfTest::Import {
                file: PathBuf::from(file),
            }))),
            _ => Err(
                "usage: clipshot --self-test capture OUT.png | save DIR [FORMAT] | notify KIND | import FILE | prefs"
                    .to_owned(),
            ),
        },
        "--print-settings" => {
            no_more(rest, first)?;
            Ok(Some(Command::PrintSettings))
        }
        "--dump-ui" => match rest {
            [surface, out] => Ok(Some(Command::DumpUi {
                surface: surface
                    .to_str()
                    .ok_or("the surface name is not valid text")?
                    .to_owned(),
                out: PathBuf::from(out),
            })),
            _ => Err("usage: clipshot --dump-ui SURFACE OUT.png".to_owned()),
        },
        _ => Ok(None),
    }
}

fn no_more(rest: &[OsString], flag: &str) -> Result<(), String> {
    if rest.is_empty() {
        Ok(())
    } else {
        Err(format!("{flag} takes no arguments"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(list: &[&str]) -> Vec<OsString> {
        std::iter::once("clipshot")
            .chain(list.iter().copied())
            .map(OsString::from)
            .collect()
    }

    #[test]
    fn plain_start_is_not_a_check_command() {
        assert_eq!(parse(&args(&[])), Ok(None));
        assert_eq!(parse(&args(&["--gapplication-service"])), Ok(None));
    }

    #[test]
    fn version() {
        assert_eq!(parse(&args(&["--version"])), Ok(Some(Command::Version)));
        assert_eq!(parse(&args(&["-v"])), Ok(Some(Command::Version)));
        assert!(parse(&args(&["--version", "x"])).is_err());
    }

    #[test]
    fn edit() {
        assert_eq!(
            parse(&args(&["--edit", "shot.png"])),
            Ok(Some(Command::Edit {
                file: PathBuf::from("shot.png")
            }))
        );
        assert!(parse(&args(&["--edit"])).is_err());
        assert!(parse(&args(&["--edit", "a.png", "b.png"])).is_err());
    }

    #[test]
    fn print_caps() {
        assert_eq!(
            parse(&args(&["--print-caps"])),
            Ok(Some(Command::PrintCaps))
        );
        assert!(parse(&args(&["--print-caps", "x"])).is_err());
        assert_eq!(
            parse(&args(&["--print-monitors"])),
            Ok(Some(Command::PrintMonitors))
        );
    }

    #[test]
    fn self_test_capture() {
        assert_eq!(
            parse(&args(&["--self-test", "capture", "x.png"])),
            Ok(Some(Command::SelfTest(SelfTest::Capture {
                out: "x.png".into()
            })))
        );
        assert!(parse(&args(&["--self-test", "capture"])).is_err());
        assert_eq!(
            parse(&args(&["--self-test", "import", "c.toml"])),
            Ok(Some(Command::SelfTest(SelfTest::Import {
                file: "c.toml".into()
            })))
        );
        assert_eq!(
            parse(&args(&["--print-settings"])),
            Ok(Some(Command::PrintSettings))
        );
        assert_eq!(
            parse(&args(&["--self-test", "save", "/tmp/d"])),
            Ok(Some(Command::SelfTest(SelfTest::Save {
                dir: "/tmp/d".into(),
                format: clipshot_core::naming::ImageFormat::Png,
            })))
        );
        assert!(parse(&args(&["--self-test", "nope", "x.png"])).is_err());
    }

    #[test]
    fn dump_ui_needs_two_arguments() {
        assert_eq!(
            parse(&args(&["--dump-ui", "test", "out.png"])),
            Ok(Some(Command::DumpUi {
                surface: "test".into(),
                out: "out.png".into()
            }))
        );
        assert!(parse(&args(&["--dump-ui", "test"])).is_err());
        assert!(parse(&args(&["--dump-ui"])).is_err());
    }
}
