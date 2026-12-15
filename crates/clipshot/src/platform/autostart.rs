//! Start at Login: the autostart file is written or removed only by the
//! switch in Preferences or on the first-run page, never silently (FR-02,
//! PR-04, T1).

use std::path::PathBuf;

use gtk::glib;

use crate::config;

/// `~/.config/autostart/<app id>.desktop`.
pub fn path() -> PathBuf {
    glib::user_config_dir()
        .join("autostart")
        .join(format!("{}.desktop", config::APP_ID))
}

/// Whether the app starts at login: the file exists and is not disabled.
pub fn enabled() -> bool {
    match std::fs::read_to_string(path()) {
        Ok(text) => !text.lines().any(|l| {
            let l = l.trim();
            l == "Hidden=true" || l == "X-GNOME-Autostart-enabled=false"
        }),
        Err(_) => false,
    }
}

/// Writes or removes the autostart file. The app starts in the background
/// at login, so its global shortcuts work at once.
pub fn set(on: bool) -> Result<(), String> {
    let path = path();
    if !on {
        return match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(format!("cannot remove {}: {e}", path.display())),
        };
    }
    let exe = std::env::current_exe().map_err(|e| format!("cannot find the program: {e}"))?;
    let name = if config::is_devel() {
        "Clipshot (Development)"
    } else {
        "Clipshot"
    };
    let text = format!(
        "[Desktop Entry]\n\
         Type=Application\n\
         Name={name}\n\
         Comment=Capture and annotate screenshots\n\
         Exec=\"{}\" --gapplication-service\n\
         Icon={}\n\
         Terminal=false\n\
         NoDisplay=true\n\
         X-GNOME-Autostart-enabled=true\n",
        exe.display(),
        config::APP_ID
    );
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    }
    std::fs::write(&path, text).map_err(|e| format!("cannot write {}: {e}", path.display()))
}
