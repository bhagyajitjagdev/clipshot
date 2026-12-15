<img src="data/icons/clipshot.svg" width="96" alt="">

# Clipshot

Capture and annotate screenshots on GNOME. Press a shortcut, the screen freezes, drag over what you want (or click a window), then copy, save or mark it up. Built with Rust, GTK 4 and libadwaita for GNOME on Wayland.

![Hover a window to capture just that window](data/screenshots/overlay-window.png)

## Features

- **Region capture** (`Super+U`): drag over a frozen screen with a magnifier, guides and the size in pixels; move or resize the selection with the mouse or the arrow keys. `Enter` runs your default action.
- **Full-screen capture** (`Super+I`), and a three-second delay from the menu.
- **Window capture**: hover a window to outline it, click to select it (needs the optional Clipshot Shell extension).
- **Copy, save, or both**: file names from a pattern (`Screenshot from %Y-%m-%d %H-%M-%S`), PNG, JPEG or WebP, and presets of your own in the More menu, such as "Save to Desktop".
- **Annotation editor**: rectangles, ellipses, arrows, lines, pen, highlighter, text, numbered steps, blur or pixelate, crop; undo and redo; everything stays editable until you copy or save.
- **Screenshots window**: your saved screenshots grouped by day, to copy, annotate, drag out or delete.
- **Copy text from an image** with [Tesseract](https://github.com/tesseract-ocr/tesseract), and copy a colour under the magnifier with `C`.
- An optional tray icon, notifications with Save and Annotate buttons, and a setup page that says what works on your desktop.

| Select a region | Annotate | Earlier screenshots |
|---|---|---|
| ![](data/screenshots/overlay-selected.png) | ![](data/screenshots/editor-select.png) | ![](data/screenshots/history.png) |

## Where it runs

Clipshot is made for **GNOME 49 or newer on Wayland**, the target of the native packages. GNOME's screenshot and global-shortcut portals do the capturing and the key bindings, so Clipshot needs no special access to your session. Other desktops are best-effort: capture works wherever the screenshot portal does, while window outlines are GNOME-only. GNOME does not let apps outline windows by themselves, so that part comes from a small read-only Shell extension, packaged separately.

## Install

### Fedora (Copr)

For Fedora 43 and newer:

```sh
sudo dnf copr enable bhagyajitjagdev/clipshot
sudo dnf install clipshot
```

This also installs the window-outline extension. Updates then arrive with the rest of your system, and Clipshot shows up in GNOME Software. Open **Clipshot** from the app grid: its setup page asks for screen capture permission and your keyboard shortcuts. For window outlines, log out and back in once, then click **Turn On** next to Window Outlines.

### From source

You need Rust 1.92 or newer, and the GTK 4.20 and libadwaita 1.8 development files.

```sh
# Fedora
sudo dnf install gcc gtk4-devel libadwaita-devel glib2-devel desktop-file-utils appstream

git clone https://github.com/bhagyajitjagdev/clipshot.git
cd clipshot
make install PREFIX=$HOME/.local
```

Open **Clipshot** from the app grid. The first time, GNOME asks you to add the keyboard shortcuts (`Super+U`, `Super+I`) and, from the setup page, to allow screen capture. Turn on **Start at Login** there or in Preferences, so the shortcuts work right after you log in.

For window outlines, install the extension and enable it after your next login:

```sh
make ext-install
# log out and in, then turn on "Clipshot Window Outlines" in the Extensions app
```

Optional programs: `wl-clipboard` (copying from a notification when no Clipshot window is open) and `tesseract` (copying text from screenshots).

## Uninstall

Before removing it, turn off **Start at Login** (in Clipshot's Preferences or setup page), and if you like, remove its keyboard shortcuts and screenshot permission in **Settings › Apps › Clipshot**.

Installed from Copr:

```sh
sudo dnf remove clipshot gnome-shell-extension-clipshot
sudo dnf copr remove bhagyajitjagdev/clipshot   # removes the repository too
```

Installed from source, in the cloned folder:

```sh
make uninstall PREFIX=$HOME/.local   # every installed file and the Start at Login entry
make ext-uninstall                   # the window-outline extension
```

To also forget Clipshot's preferences, run `dconf reset -f /io/github/bhagyajitjagdev/Clipshot/`. Your screenshots stay where they were saved. If you uninstalled with Start at Login still on, delete `~/.config/autostart/io.github.bhagyajitjagdev.Clipshot.desktop`.

## Keys

In the capture overlay: drag to select, `Enter` default action, `Ctrl+C` copy, `Ctrl+S` save, `E` annotate, `F` whole screen, arrows nudge, `Z` magnifier, `G` guides, `C` copy colour, `?` all keys, `Esc` cancel. In the editor: `V R E A L P H T N B C` choose tools, `1`–`8` colours, `[` `]` stroke, `Ctrl+Z` undo, `Ctrl+?` all keys.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

[MIT](LICENSE)
