mod app;
mod cli;
mod config;
mod dump;
mod platform;
mod save;

use gtk::glib;

fn main() -> glib::ExitCode {
    let args: Vec<_> = std::env::args_os().collect();
    match cli::parse(&args) {
        Ok(Some(command)) => cli::run(command),
        Ok(None) => app::run(),
        Err(message) => {
            eprintln!("clipshot: {message}");
            glib::ExitCode::from(2)
        }
    }
}
