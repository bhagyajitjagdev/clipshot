//! Motion that respects the system's settings (F-08, OV-24).
//!
//! Custom animations ask here first: no animation when animations are
//! switched off, and shorter, simpler ones when reduced motion is asked for.

use gtk::glib;
use gtk::prelude::*;

/// Animations are switched off entirely.
pub fn disabled(widget: &impl IsA<gtk::Widget>) -> bool {
    !widget.settings().is_gtk_enable_animations()
}

/// The user asked for reduced motion. The setting exists from GTK 4.22;
/// on older GTK this is false.
// PLATFORM-LIMIT(L15): the build targets GTK 4.20, so a GTK 4.22 setting is looked up at run time.
// Read it directly once the minimum is GTK 4.22. See docs/platform-limits.md#l15
pub fn reduced(widget: &impl IsA<gtk::Widget>) -> bool {
    const PROPERTY: &str = "gtk-interface-reduced-motion";
    let settings = widget.settings();
    if settings.find_property(PROPERTY).is_none() {
        return false;
    }
    let value = settings.property_value(PROPERTY);
    // GTK_REDUCED_MOTION_REDUCE is 1.
    glib::EnumValue::from_value(&value).is_some_and(|(_, v)| v.value() == 1)
}

/// The duration to use: `normal` ms, `reduced_ms` with reduced motion, and
/// zero when animations are off.
#[allow(dead_code, reason = "the overlay's fades use it from Phase 3")]
pub fn duration(widget: &impl IsA<gtk::Widget>, normal: u32, reduced_ms: u32) -> u32 {
    if disabled(widget) {
        0
    } else if reduced(widget) {
        reduced_ms
    } else {
        normal
    }
}
