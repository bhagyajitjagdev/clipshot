// Clipshot Window Outlines
//
// Reports where windows are, so Clipshot can outline the window under the
// pointer while the user picks what to capture. One read-only D-Bus method,
// GetWindows, on its own bus name. It returns no titles or contents, and
// offers no way to move, resize or close anything.
//
// PLATFORM-LIMIT(L16): GNOME loads an extension only for the Shell versions in
// metadata.json; add each new GNOME version there at every release (X-05).
// See docs/platform-limits.md#l16
//
// SPDX-License-Identifier: MIT

import Gio from 'gi://Gio';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';

const BUS_NAME = 'io.github.bhagyajitjagdev.Clipshot.Windows';
const OBJECT_PATH = '/io/github/bhagyajitjagdev/Clipshot/Windows';

// Bumped when the reply changes shape; Clipshot checks it.
const REPLY_VERSION = 1;

const INTERFACE = `
<node>
  <interface name="io.github.bhagyajitjagdev.Clipshot.Windows">
    <method name="GetWindows">
      <arg type="s" direction="out" name="windows"/>
    </method>
  </interface>
</node>`;

// Window types a user would think of as a window to capture.
const CAPTURABLE = [
    Meta.WindowType.NORMAL,
    Meta.WindowType.DIALOG,
    Meta.WindowType.MODAL_DIALOG,
    Meta.WindowType.UTILITY,
];

function appId(window) {
    const app = Shell.WindowTracker.get_default().get_window_app(window);
    let id = app?.get_id() ?? '';
    // Apps without a desktop file get a made-up "window:N" ID.
    if (!id || id.startsWith('window:'))
        id = window.get_gtk_application_id() ?? window.get_wm_class() ?? '';
    return id.endsWith('.desktop') ? id.slice(0, -'.desktop'.length) : id;
}

class WindowList {
    // Every capturable window, bottom to top, as JSON.
    GetWindows() {
        const workspace = global.workspace_manager.get_active_workspace();
        const windows = global.get_window_actors()
            .map(actor => actor.get_meta_window())
            .filter(w => w && CAPTURABLE.includes(w.get_window_type()))
            .map(w => {
                const r = w.get_frame_rect();
                return {
                    id: w.get_id(),
                    app_id: appId(w),
                    x: r.x,
                    y: r.y,
                    width: r.width,
                    height: r.height,
                    on_current_workspace: w.is_on_all_workspaces() || w.located_on_workspace(workspace),
                    minimized: w.minimized,
                    monitor: w.get_monitor(),
                };
            });
        return JSON.stringify({version: REPLY_VERSION, windows});
    }
}

export default class ClipshotWindowsExtension extends Extension {
    enable() {
        this._object = Gio.DBusExportedObject.wrapJSObject(INTERFACE, new WindowList());
        this._object.export(Gio.DBus.session, OBJECT_PATH);
        this._nameId = Gio.bus_own_name_on_connection(
            Gio.DBus.session, BUS_NAME, Gio.BusNameOwnerFlags.NONE, null, null);
    }

    disable() {
        if (this._nameId) {
            Gio.bus_unown_name(this._nameId);
            this._nameId = 0;
        }
        this._object?.unexport();
        this._object = null;
    }
}
