//! Check commands that run in their own short-lived process.
//!
//! These never register the application on the session bus, so they work
//! next to a running instance. Everything else on the command line goes to
//! `GApplication`.

use std::ffi::OsString;
use std::path::PathBuf;

use adw::prelude::*;
use gtk::glib;

use crate::{config, dump, platform};

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Version,
    /// Print the capability probe as JSON.
    PrintCaps,
    /// Print the monitors and the expected capture scale as JSON.
    PrintMonitors,
    /// Run one real step of the app and report the result.
    SelfTest(SelfTest),
    /// Render one surface, or `all` of them, to PNG.
    DumpUi {
        surface: String,
        out: PathBuf,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub enum SelfTest {
    /// One real capture, written to a PNG (flashes the screen).
    Capture { out: PathBuf },
}

/// Help text for the commands above, shown by `--help` next to the
/// `GApplication` options.
pub const OPTIONS: &[(&str, &str, &str)] = &[
    ("version", "Print the version and exit", ""),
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
        Command::SelfTest(test) => self_test(test),
        Command::DumpUi { surface, out } => dump::run(&surface, &out),
    }
}

fn self_test(test: SelfTest) -> glib::ExitCode {
    match test {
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
        "--self-test" => match rest {
            [test, out] if test == "capture" => Ok(Some(Command::SelfTest(SelfTest::Capture {
                out: PathBuf::from(out),
            }))),
            _ => Err("usage: clipshot --self-test capture OUT.png".to_owned()),
        },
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
