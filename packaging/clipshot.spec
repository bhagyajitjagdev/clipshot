# Clipshot: RPM for Fedora (Copr), with the Shell extension as an optional
# subpackage (PK-02, PK-03, PK-09, X-02). Crates are vendored into Source1,
# so the build runs offline; `.copr/Makefile` makes both sources.

%global app_id   io.github.bhagyajitjagdev.Clipshot
%global ext_uuid clipshot-windows@bhagyajitjagdev.github.io
# The release profile carries no debug info.
%global debug_package %{nil}

Name:           clipshot
Version:        1.0.0
Release:        2%{?dist}
Summary:        Capture and annotate screenshots on GNOME

# Clipshot is MIT; the rest are the Rust crates compiled into it.
License:        MIT AND (MIT OR Apache-2.0) AND Unicode-3.0 AND IJG AND Unlicense AND (Unlicense OR MIT) AND (Apache-2.0 OR BSL-1.0) AND (Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT)
URL:            https://github.com/bhagyajitjagdev/clipshot
Source0:        %{name}-%{version}.tar.gz
Source1:        %{name}-%{version}-vendor.tar.xz

BuildRequires:  cargo >= 1.92
BuildRequires:  rust >= 1.92
BuildRequires:  gcc
BuildRequires:  make
BuildRequires:  pkgconfig(gtk4) >= 4.20
BuildRequires:  pkgconfig(gtk4-wayland) >= 4.20
BuildRequires:  pkgconfig(libadwaita-1) >= 1.8
BuildRequires:  pkgconfig(glib-2.0)
BuildRequires:  /usr/bin/glib-compile-resources
BuildRequires:  desktop-file-utils
BuildRequires:  /usr/bin/appstreamcli

# Built against these minor versions: automatic dependencies do not carry
# them, and the app does not start on older ones (PK-09).
Requires:       gtk4%{?_isa} >= 4.20
Requires:       libadwaita%{?_isa} >= 1.8
Requires:       xdg-desktop-portal
Recommends:     xdg-desktop-portal-gnome
# Window outlines.
Recommends:     gnome-shell-extension-clipshot
# Copying from a notification, when no Clipshot window is open.
Recommends:     wl-clipboard
# Copy Text from Image.
Suggests:       tesseract

%description
Clipshot captures part of the screen, a single window or the whole screen on
GNOME, then copies, saves or annotates it in a few keystrokes: a frozen
screen with a magnifier and guides, an annotation editor, a list of earlier
screenshots, and text recognition with Tesseract.

%package -n gnome-shell-extension-clipshot
Summary:        GNOME Shell extension that lets Clipshot outline windows
License:        MIT
BuildArch:      noarch
Requires:       gnome-shell >= 49

%description -n gnome-shell-extension-clipshot
Reports where windows are, so Clipshot can outline the window under the
pointer while you pick what to capture. One read-only D-Bus method: no
window titles or contents, and no way to move or close anything.

%prep
%autosetup -a 1
mkdir -p .cargo
cat > .cargo/config.toml <<'CONFIG'
[source.crates-io]
replace-with = "vendored-sources"

[source.vendored-sources]
directory = "vendor"
CONFIG

%build
export CLIPSHOT_PROFILE=release
cargo build --release --offline --locked -p clipshot

%install
make install-data DESTDIR=%{buildroot} PREFIX=%{_prefix}
install -d %{buildroot}%{_datadir}/gnome-shell/extensions/%{ext_uuid}
install -m 644 extension/metadata.json extension/extension.js \
    %{buildroot}%{_datadir}/gnome-shell/extensions/%{ext_uuid}/

%check
desktop-file-validate %{buildroot}%{_datadir}/applications/%{app_id}.desktop
appstreamcli validate --no-net %{buildroot}%{_metainfodir}/%{app_id}.metainfo.xml
cargo test --offline --locked --workspace

%files
%license LICENSE
%doc README.md
%{_bindir}/clipshot
%{_datadir}/applications/%{app_id}.desktop
%{_datadir}/dbus-1/services/%{app_id}.service
%{_datadir}/glib-2.0/schemas/%{app_id}.gschema.xml
%{_datadir}/icons/hicolor/scalable/apps/%{app_id}.svg
%{_datadir}/icons/hicolor/symbolic/apps/%{app_id}-symbolic.svg
%{_metainfodir}/%{app_id}.metainfo.xml

%files -n gnome-shell-extension-clipshot
%license LICENSE
%{_datadir}/gnome-shell/extensions/%{ext_uuid}/

%changelog
* Tue Dec 15 2026 Bhagyajit Jagdev - 1.0.0-2
- Setup page: offer to turn on a disabled window-outline extension, and say
  when a newly installed one needs a log out.

* Tue Dec 15 2026 Bhagyajit Jagdev - 1.0.0-1
- Version 1.0: region, window and full-screen capture; annotation editor;
  Screenshots window; presets; JPEG and WebP; text recognition; tray icon.

* Tue Dec 15 2026 Bhagyajit Jagdev - 0.9.0-1
- The rewrite in Rust with GTK 4 and libadwaita.
