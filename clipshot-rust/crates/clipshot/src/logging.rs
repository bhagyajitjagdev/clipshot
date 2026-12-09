//! Logging to standard error and the systemd journal (task 2.10).
//!
//! Messages never contain screenshot or file contents. When systemd has
//! already connected standard error to the journal (a D-Bus-started app),
//! messages go to the journal only, so nothing is logged twice.

use std::io::Write as _;
use std::os::unix::fs::MetadataExt;
use std::os::unix::net::UnixDatagram;

use log::{Level, LevelFilter, Log, Metadata, Record};

const JOURNAL_SOCKET: &str = "/run/systemd/journal/socket";

struct Logger {
    journal: Option<UnixDatagram>,
    /// Standard error is the journal (systemd's `JOURNAL_STREAM`).
    stderr_is_journal: bool,
}

/// Installs the logger. `debug` adds detail messages.
pub fn init(debug: bool) {
    let journal = UnixDatagram::unbound()
        .ok()
        .filter(|s| s.connect(JOURNAL_SOCKET).is_ok());
    let logger = Logger {
        stderr_is_journal: journal.is_some() && stderr_is_journal(),
        journal,
    };
    if log::set_boxed_logger(Box::new(logger)).is_ok() {
        log::set_max_level(if debug {
            LevelFilter::Debug
        } else {
            LevelFilter::Info
        });
    }
}

/// Compares `JOURNAL_STREAM` (device:inode) with standard error.
fn stderr_is_journal() -> bool {
    let Some(stream) = std::env::var_os("JOURNAL_STREAM") else {
        return false;
    };
    let Some((dev, ino)) = stream.to_str().and_then(|s| s.split_once(':')) else {
        return false;
    };
    let Ok(meta) = std::fs::metadata("/proc/self/fd/2") else {
        return false;
    };
    dev.parse::<u64>().ok() == Some(meta.dev()) && ino.parse::<u64>().ok() == Some(meta.ino())
}

fn priority(level: Level) -> u8 {
    match level {
        Level::Error => 3,
        Level::Warn => 4,
        Level::Info => 6,
        Level::Debug | Level::Trace => 7,
    }
}

impl Log for Logger {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.level() <= log::max_level()
    }

    fn log(&self, record: &Record<'_>) {
        if !self.enabled(record.metadata()) {
            return;
        }
        // Only our own messages; dependencies stay quiet unless debugging.
        let ours = record.target().starts_with("clipshot");
        if !ours && record.level() > Level::Warn && log::max_level() < LevelFilter::Debug {
            return;
        }
        let message = record.args().to_string().replace('\n', " ");
        if let Some(journal) = &self.journal {
            let entry = format!(
                "MESSAGE={message}\nPRIORITY={}\nSYSLOG_IDENTIFIER=clipshot\nCLIPSHOT_APP_ID={}\n",
                priority(record.level()),
                crate::config::APP_ID
            );
            let _ = journal.send(entry.as_bytes());
        }
        if !self.stderr_is_journal {
            let _ = writeln!(std::io::stderr(), "clipshot: {message}");
        }
    }

    fn flush(&self) {}
}
