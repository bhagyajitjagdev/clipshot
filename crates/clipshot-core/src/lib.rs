//! Display-free logic for Clipshot.
//!
//! Nothing in this crate links GTK, opens a window or talks to D-Bus, so all
//! of it is covered by plain unit tests.

pub mod actions;
pub mod annotation;
pub mod docking;
pub mod geometry;
pub mod naming;
pub mod pixels;
pub mod selection;
pub mod settings;
pub mod undo;
pub mod windows;
