# Clipshot build helpers. Paths are worked out from this file's location,
# so the Makefile keeps working after the project folder moves.

ROOT := $(patsubst %/,%,$(dir $(abspath $(lastword $(MAKEFILE_LIST)))))
DATA_HOME ?= $(or $(XDG_DATA_HOME),$(HOME)/.local/share)

DEVEL_ID   := io.github.bhagyajitjagdev.Clipshot.Devel
DEVEL_NAME := Clipshot (Development)
DEVEL_PATH := /io/github/bhagyajitjagdev/Clipshot/Devel/
DEVEL_BIN  := $(ROOT)/target/debug/clipshot

DEVEL_DESKTOP := $(DATA_HOME)/applications/$(DEVEL_ID).desktop
DEVEL_SERVICE := $(DATA_HOME)/dbus-1/services/$(DEVEL_ID).service
DEVEL_SCHEMA  := $(DATA_HOME)/glib-2.0/schemas/$(DEVEL_ID).gschema.xml
DEVEL_ICON    := $(DATA_HOME)/icons/hicolor/scalable/apps/$(DEVEL_ID).svg
DEVEL_TRAY    := $(DATA_HOME)/icons/hicolor/symbolic/apps/$(DEVEL_ID)-symbolic.svg
SCHEMA_DIR    := $(DATA_HOME)/glib-2.0/schemas

# The session bus only notices new service files after a reload.
RELOAD_BUS = gdbus call --session --dest org.freedesktop.DBus --object-path /org/freedesktop/DBus \
	--method org.freedesktop.DBus.ReloadConfig >/dev/null

# The daily build: release application ID, installed under PREFIX.
PREFIX ?= $(HOME)/.local
RELEASE_ID   := io.github.bhagyajitjagdev.Clipshot
RELEASE_PATH := /io/github/bhagyajitjagdev/Clipshot/
BINDIR       := $(PREFIX)/bin
DATADIR      := $(PREFIX)/share
REL_BIN      := $(BINDIR)/clipshot
REL_DESKTOP  := $(DATADIR)/applications/$(RELEASE_ID).desktop
REL_SERVICE  := $(DATADIR)/dbus-1/services/$(RELEASE_ID).service
REL_SCHEMA_DIR := $(DATADIR)/glib-2.0/schemas
REL_SCHEMA   := $(REL_SCHEMA_DIR)/$(RELEASE_ID).gschema.xml
REL_ICON     := $(DATADIR)/icons/hicolor/scalable/apps/$(RELEASE_ID).svg
REL_TRAY     := $(DATADIR)/icons/hicolor/symbolic/apps/$(RELEASE_ID)-symbolic.svg
AUTOSTART    := $(or $(XDG_CONFIG_HOME),$(HOME)/.config)/autostart/$(RELEASE_ID).desktop

# Fill a template: $(call fill,template,app-id,name,binary,schema-path)
fill = sed -e 's|@APP_ID@|$(2)|g' -e 's|@NAME@|$(3)|g' -e 's|@BINARY@|$(4)|g' -e 's|@SCHEMA_PATH@|$(5)|g' $(1)

.PHONY: build gate schema dev-install dev-uninstall ui-dump install uninstall ext-install ext-uninstall

build:
	cd "$(ROOT)" && cargo build -p clipshot

gate:
	cd "$(ROOT)" && cargo fmt --check && cargo clippy --workspace --all-targets -- -D warnings && cargo test --workspace

# Regenerates the settings schema template from the key list in
# crates/clipshot-core/src/settings.rs.
schema:
	cd "$(ROOT)" && cargo run -q -p clipshot-core --example gen_schema > data/clipshot.gschema.xml.in

# Renders every surface with fixture data into target/ui-dump/, inside a
# private headless compositor (nothing appears on the desktop).
ui-dump: build
	"$(ROOT)/tools/headless.sh" "$(DEVEL_BIN)" --dump-ui core "$(ROOT)/target/ui-dump"
	HEADLESS_MONITOR=1920x1080 "$(ROOT)/tools/headless.sh" "$(DEVEL_BIN)" --dump-ui editor "$(ROOT)/target/ui-dump"

# Installs the development build's desktop file, D-Bus service, settings
# schema and icon under ~/.local/share, pointing at target/debug/clipshot.
dev-install: build
	install -d "$(dir $(DEVEL_DESKTOP))" "$(dir $(DEVEL_SERVICE))" "$(SCHEMA_DIR)" "$(dir $(DEVEL_ICON))"
	$(call fill,"$(ROOT)/data/clipshot.desktop.in",$(DEVEL_ID),$(DEVEL_NAME),$(DEVEL_BIN),) > "$(DEVEL_DESKTOP)"
	$(call fill,"$(ROOT)/data/clipshot.service.in",$(DEVEL_ID),$(DEVEL_NAME),$(DEVEL_BIN),) > "$(DEVEL_SERVICE)"
	$(call fill,"$(ROOT)/data/clipshot.gschema.xml.in",$(DEVEL_ID),,,$(DEVEL_PATH)) > "$(DEVEL_SCHEMA)"
	install -m 644 "$(ROOT)/data/icons/clipshot-devel.svg" "$(DEVEL_ICON)"
	install -Dm644 "$(ROOT)/data/icons/clipshot-tray-symbolic.svg" "$(DEVEL_TRAY)"
	desktop-file-validate "$(DEVEL_DESKTOP)"
	glib-compile-schemas --strict "$(SCHEMA_DIR)"
	@$(RELOAD_BUS)

# Removes exactly the files dev-install created. The compiled schema cache
# is rebuilt, or removed when no other schema is left in the folder.
dev-uninstall:
	rm -f "$(DEVEL_DESKTOP)" "$(DEVEL_SERVICE)" "$(DEVEL_SCHEMA)" "$(DEVEL_ICON)" "$(DEVEL_TRAY)"
	@if [ -d "$(SCHEMA_DIR)" ]; then \
	  if ls "$(SCHEMA_DIR)"/*.gschema.xml >/dev/null 2>&1; then \
	    glib-compile-schemas "$(SCHEMA_DIR)"; \
	  else \
	    rm -f "$(SCHEMA_DIR)/gschemas.compiled"; \
	    rmdir --ignore-fail-on-non-empty "$(SCHEMA_DIR)" "$(DATA_HOME)/glib-2.0"; \
	  fi; \
	fi
	-@rmdir --ignore-fail-on-non-empty "$(dir $(DEVEL_SERVICE))" "$(DATA_HOME)/dbus-1" 2>/dev/null
	@$(RELOAD_BUS)

# Installs the daily build (release ID, Super+U and Super+I) under PREFIX.
# A running copy keeps the old binary until it is restarted.
install:
	cd "$(ROOT)" && CLIPSHOT_PROFILE=release cargo build --release -p clipshot
	install -Dm755 "$(ROOT)/target/release/clipshot" "$(REL_BIN)"
	install -d "$(dir $(REL_DESKTOP))" "$(dir $(REL_SERVICE))" "$(REL_SCHEMA_DIR)" "$(dir $(REL_ICON))"
	$(call fill,"$(ROOT)/data/clipshot.desktop.in",$(RELEASE_ID),Clipshot,$(REL_BIN),) > "$(REL_DESKTOP)"
	$(call fill,"$(ROOT)/data/clipshot.service.in",$(RELEASE_ID),Clipshot,$(REL_BIN),) > "$(REL_SERVICE)"
	$(call fill,"$(ROOT)/data/clipshot.gschema.xml.in",$(RELEASE_ID),,,$(RELEASE_PATH)) > "$(REL_SCHEMA)"
	install -m 644 "$(ROOT)/data/icons/clipshot.svg" "$(REL_ICON)"
	install -Dm644 "$(ROOT)/data/icons/clipshot-tray-symbolic.svg" "$(REL_TRAY)"
	desktop-file-validate "$(REL_DESKTOP)"
	glib-compile-schemas --strict "$(REL_SCHEMA_DIR)"
	@$(RELOAD_BUS)

# Removes everything install created, and the autostart file the Start
# at Login switch writes.
uninstall:
	rm -f "$(REL_BIN)" "$(REL_DESKTOP)" "$(REL_SERVICE)" "$(REL_SCHEMA)" "$(REL_ICON)" "$(REL_TRAY)" "$(AUTOSTART)"
	@if [ -d "$(REL_SCHEMA_DIR)" ]; then \
	  if ls "$(REL_SCHEMA_DIR)"/*.gschema.xml >/dev/null 2>&1; then \
	    glib-compile-schemas "$(REL_SCHEMA_DIR)"; \
	  else \
	    rm -f "$(REL_SCHEMA_DIR)/gschemas.compiled"; \
	  fi; \
	fi
	@$(RELOAD_BUS)

# The Clipshot Shell extension, for window outlines (Phase 6). GNOME loads a
# newly installed extension after the next log out and in; then enable it in
# Preferences (Outline Windows on Hover) or with gnome-extensions enable.
EXT_UUID := clipshot-windows@bhagyajitjagdev.github.io
EXT_DIR  := $(or $(XDG_DATA_HOME),$(HOME)/.local/share)/gnome-shell/extensions/$(EXT_UUID)

ext-install:
	install -d "$(EXT_DIR)"
	install -m 644 "$(ROOT)/extension/metadata.json" "$(ROOT)/extension/extension.js" "$(EXT_DIR)/"
	@echo "Installed in $(EXT_DIR). Log out and back in, then enable it."

ext-uninstall:
	rm -rf "$(EXT_DIR)"
