//! Chooses the application ID at build time.
//!
//! `CLIPSHOT_PROFILE=devel` gives the development ID, `release` the release ID.
//! Without it, `cargo build` gives devel and `cargo build --release` gives release.

use std::env;

fn main() {
    println!("cargo::rerun-if-env-changed=CLIPSHOT_PROFILE");
    let profile = env::var("CLIPSHOT_PROFILE").unwrap_or_else(|_| {
        match env::var("PROFILE").as_deref() {
            Ok("release") => "release",
            _ => "devel",
        }
        .to_owned()
    });
    let app_id = match profile.as_str() {
        "release" => "io.github.bhagyajitjagdev.Clipshot",
        "devel" => "io.github.bhagyajitjagdev.Clipshot.Devel",
        other => panic!("CLIPSHOT_PROFILE must be \"devel\" or \"release\", not {other:?}"),
    };
    println!("cargo::rustc-env=CLIPSHOT_APP_ID={app_id}");
    println!("cargo::rustc-env=CLIPSHOT_PROFILE={profile}");
}
