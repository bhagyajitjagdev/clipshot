mod config;

use adw::prelude::*;
use gtk::{gio, glib};

/// Oldest toolkit versions the app supports (F-02). The Cargo features
/// `v4_20` and `v1_8` keep newer API out of the build; this check gives a
/// readable message instead of a crash when the installed libraries are older.
const MIN_GTK: (u32, u32) = (4, 20);
const MIN_ADW: (u32, u32) = (1, 8);

fn toolkit_too_old() -> Option<String> {
    let gtk_now = (gtk::major_version(), gtk::minor_version());
    let adw_now = (adw::major_version(), adw::minor_version());
    if gtk_now < MIN_GTK {
        return Some(format!(
            "Clipshot needs GTK {}.{} or newer, but {}.{} is installed.",
            MIN_GTK.0, MIN_GTK.1, gtk_now.0, gtk_now.1
        ));
    }
    if adw_now < MIN_ADW {
        return Some(format!(
            "Clipshot needs libadwaita {}.{} or newer, but {}.{} is installed.",
            MIN_ADW.0, MIN_ADW.1, adw_now.0, adw_now.1
        ));
    }
    None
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

fn main() -> glib::ExitCode {
    let app = adw::Application::builder()
        .application_id(config::APP_ID)
        .build();

    app.add_main_option(
        "version",
        glib::Char::from(b'v'),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Print the version and exit",
        None,
    );

    app.connect_handle_local_options(|_, options| {
        if options.contains("version") {
            println!("{}", version_line());
            return std::ops::ControlFlow::Break(glib::ExitCode::SUCCESS);
        }
        std::ops::ControlFlow::Continue(())
    });

    // libadwaita can only report its version once GTK is initialised, which
    // happens in the startup handler, so the check runs here.
    app.connect_startup(|app| {
        if let Some(message) = toolkit_too_old() {
            eprintln!("{message}");
            std::process::exit(1);
        }
        // One resident process (R1): stay running after the last window
        // closes, until the quit action runs.
        let hold = app.hold();
        let quit = gio::ActionEntry::builder("quit")
            .activate(move |app: &adw::Application, _, _| {
                let _keep = &hold;
                app.quit();
            })
            .build();
        app.add_action_entries([quit]);
    });

    app.connect_activate(|_| {});

    app.run()
}
