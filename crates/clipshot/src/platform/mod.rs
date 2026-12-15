//! Everything that depends on what the desktop offers. Workarounds live
//! behind small interfaces here and carry `PLATFORM-LIMIT(Lxx)` comments
//! (see docs/platform-limits.md).

pub mod autostart;
pub mod caps;
pub mod capture;
pub mod clipboard;
pub mod monitors;
pub mod notify;
pub mod ocr;
pub mod png_provider;
pub mod portal;
pub mod shortcuts;
pub mod tray;
pub mod windows;
