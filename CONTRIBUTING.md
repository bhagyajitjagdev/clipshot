# Contributing to Clipshot

Thanks for helping. Bug reports with steps to reproduce, your GNOME version and the output of `clipshot --print-caps` are the most useful start.

## Layout

| Path | What is there |
|---|---|
| `crates/clipshot-core` | No GTK: geometry, the selection state machine, docking of the toolbar, window picking, the annotation model and editor logic, undo, pixel effects (blur, pixelate), file names, settings keys, the action table. Everything here has unit tests. |
| `crates/clipshot` | The GTK app: `app.rs` (resident application and actions), `flow.rs` (what happens after a capture), `overlay/` (capture overlay), `editor/` (annotation editor), `history/` (Screenshots window and setup page), `prefs.rs` (Preferences), `platform/` (portals, clipboard, notifications, shortcuts, tray, window list, capability probe), `dump.rs` (UI renders), `cli.rs` (check commands). |
| `extension/` | The read-only GNOME Shell extension that reports window positions. Keep it small and readable. |
| `data/` | Desktop file, D-Bus service, schema and metainfo templates, style sheet, icons, screenshots. The schema is generated: `make schema`. |
| `packaging/` | RPM spec and Arch PKGBUILD; `.copr/Makefile` builds the source RPM for Copr. |
| `tools/headless.sh` | Runs a command against a private headless compositor, so test windows never appear on your desktop. |

## Building and checking

```sh
make gate          # cargo fmt --check, clippy with warnings as errors, all tests
make dev-install   # development build (app ID ...Clipshot.Devel, Super+Shift+U / Super+Shift+I)
make ui-dump       # renders every window to target/ui-dump/ and checks their pixels
```

The development build has its own app ID, settings and shortcuts, so it runs next to an installed Clipshot.

Check commands: `clipshot --version`, `--print-caps`, `--print-monitors`, `--print-settings`, `--dump-ui SURFACE OUT.png`, `--self-test capture OUT.png | save DIR [png|jpeg|webp] | notify KIND | import FILE | prefs`, `--edit FILE`.

Test hooks (environment variables): `CLIPSHOT_FIXTURE_CAPTURE=FILE.png` uses a picture instead of the portal; `CLIPSHOT_FORCE_CAPTURE_FAILURE=unavailable|not-allowed|timeout|failed`; `CLIPSHOT_OVERLAY_SCRIPT="x,y,w,h:action"` and `CLIPSHOT_EDITOR_SCRIPT="tool:rectangle;drag:…;action:save"` drive the windows; `CLIPSHOT_OVERLAY_TIMEOUT=N`; `--debug` or `CLIPSHOT_DEBUG=1` for detailed logs. `HEADLESS_SHELL_EXTENSION=extension tools/headless.sh COMMAND` runs a private GNOME Shell with the extension enabled.

Real captures flash the screen and play GNOME's shutter sound; prefer the fixture capturer and `tools/headless.sh`.

## Rules the code follows

- Logic that needs no display goes in `clipshot-core`, with tests.
- No `unwrap()` or `expect()` on files, D-Bus replies or user input: a failure becomes one plain sentence in a notification or toast.
- Slow work (encoding, decoding, thumbnails, text recognition) runs off the main loop.
- Workarounds for what GNOME or Wayland cannot do carry a `PLATFORM-LIMIT(Lxx)` comment saying what would replace them. Ask `platform::caps` what the desktop offers instead of checking a GNOME version.
- Supported versions: GTK 4.20, libadwaita 1.8 and Rust 1.92 or newer; the build features keep newer API out.
- Every new GNOME release must be added to `extension/metadata.json`, or the Shell will not load the extension.

## Commits

Short commit messages that say what changed for the user. One change per commit, with `make gate` passing.

## Branches and releases

Work happens on `development` (or a branch made from it), and pull requests go into `development`. `main` only receives releases: every merge into `main` is a new version.

To release:

1. On `development`, run `make bump VERSION=X.Y.Z`: a patch for fixes, a minor version for new features. It sets the version in `Cargo.toml`, `Cargo.lock`, the RPM spec, the AppStream metadata and the PKGBUILD.
2. Write the release notes where it says "Describe the changes here." (the spec's changelog and the metainfo's `<release>`), commit, and open a pull request from `development` into `main`. CI refuses one whose version is already released or whose notes are missing.
3. Merge it. The Release workflow tags the merge `vX.Y.Z` and makes a GitHub release from the notes, and Copr builds the package from `main`, so `dnf upgrade` offers it.
