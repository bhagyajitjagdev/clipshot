//! Check commands that run in their own short-lived process.
//!
//! These never register the application on the session bus, so they work
//! next to a running instance. Everything else on the command line goes to
//! `GApplication`.

use std::ffi::OsString;
use std::path::PathBuf;

#[derive(Debug, PartialEq, Eq)]
pub enum Command {
    Version,
    /// Render one surface, or `all` of them, to PNG.
    DumpUi {
        surface: String,
        out: PathBuf,
    },
}

/// Help text for the commands above, shown by `--help` next to the
/// `GApplication` options.
pub const OPTIONS: &[(&str, &str, &str)] = &[
    ("version", "Print the version and exit", ""),
    (
        "dump-ui",
        "Render SURFACE to OUT.png (or all surfaces into a folder) and exit",
        "SURFACE OUT.png",
    ),
];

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
