//! Values fixed at build time.

/// Application ID, chosen by `build.rs` from `CLIPSHOT_PROFILE`.
pub const APP_ID: &str = env!("CLIPSHOT_APP_ID");

/// `"devel"` or `"release"`.
pub const PROFILE: &str = env!("CLIPSHOT_PROFILE");

pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub fn is_devel() -> bool {
    PROFILE == "devel"
}
