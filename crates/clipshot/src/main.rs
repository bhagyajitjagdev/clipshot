mod app;
mod cli;
mod config;
mod dump;
mod editor;
mod flow;
mod history;
mod logging;
mod overlay;
mod platform;
mod prefs;
mod save;
mod settings;
mod ui;

use gtk::glib;

fn main() -> glib::ExitCode {
    let mut args: Vec<_> = std::env::args_os().collect();
    // `--debug` (or CLIPSHOT_DEBUG=1) adds detail to the log; GApplication
    // does not know the option, so it is taken out here.
    let before = args.len();
    args.retain(|a| a != "--debug");
    let debug =
        args.len() != before || std::env::var_os("CLIPSHOT_DEBUG").is_some_and(|v| v == "1");
    logging::init(debug);

    match cli::parse(&args) {
        Ok(Some(command)) => cli::run(command),
        Ok(None) => app::run(&args),
        Err(message) => {
            eprintln!("clipshot: {message}");
            glib::ExitCode::from(2)
        }
    }
}
