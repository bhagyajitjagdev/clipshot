//! Chooses the application ID at build time.
//!
//! `CLIPSHOT_PROFILE=devel` gives the development ID, `release` the release ID.
//! Without it, `cargo build` gives devel and `cargo build --release` gives release.

use std::env;
use std::fmt::Write as _;
use std::path::Path;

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
    let icon = if profile == "release" {
        "clipshot.svg"
    } else {
        "clipshot-devel.svg"
    };
    resources(app_id, icon);
}

/// Bundles the style sheet, every icon in data/icons/scalable/actions and
/// this build's app icon (under its app ID) into one GResource. The file
/// list is generated from the folders, so no icon can be missed.
fn resources(app_id: &str, app_icon: &str) {
    // Read at run time: a path compiled into the build script goes stale
    // when the project folder moves.
    let manifest =
        env::var("CARGO_MANIFEST_DIR").unwrap_or_else(|_| panic!("CARGO_MANIFEST_DIR is not set"));
    let data = Path::new(&manifest).join("../../data");
    let icons = data.join("icons/scalable/actions");
    println!(
        "cargo::rerun-if-changed={}",
        data.join("style.css").display()
    );
    println!("cargo::rerun-if-changed={}", icons.display());
    println!(
        "cargo::rerun-if-changed={}",
        data.join("icons").join(app_icon).display()
    );
    let mut names: Vec<String> = std::fs::read_dir(&icons)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", icons.display()))
        .filter_map(|e| e.ok())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".svg"))
        .collect();
    names.sort();
    let mut xml = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<gresources>\n  <gresource prefix=\"/io/github/bhagyajitjagdev/Clipshot\">\n    <file>style.css</file>\n",
    );
    for n in &names {
        let _ = writeln!(
            xml,
            "    <file preprocess=\"xml-stripblanks\">icons/scalable/actions/{n}</file>"
        );
    }
    let _ = writeln!(
        xml,
        "    <file alias=\"icons/scalable/apps/{app_id}.svg\" preprocess=\"xml-stripblanks\">icons/{app_icon}</file>"
    );
    xml.push_str("  </gresource>\n</gresources>\n");
    let out = env::var("OUT_DIR").unwrap_or_else(|_| panic!("OUT_DIR is not set"));
    let xml_path = Path::new(&out).join("clipshot.gresource.xml");
    std::fs::write(&xml_path, xml)
        .unwrap_or_else(|e| panic!("cannot write {}: {e}", xml_path.display()));
    glib_build_tools::compile_resources(
        &[data],
        xml_path
            .to_str()
            .unwrap_or_else(|| panic!("OUT_DIR is not UTF-8")),
        "clipshot.gresource",
    );
}
