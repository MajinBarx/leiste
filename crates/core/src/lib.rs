//! Everything the shell decides without asking Windows. All of it is unit-tested.
pub mod bubble;
pub mod calc;
pub mod codes;
pub mod config;
pub mod date;
pub mod discord;
pub mod edit;
pub mod ext;
pub mod feeds;
pub mod files;
pub mod heat;
pub mod i18n;
pub mod ics;
pub mod layout;
pub mod looks;
pub mod play;
pub mod quickadd;
pub mod release;
pub mod removal;
pub mod search;
pub mod stash;
pub mod store;
pub mod tasks;
pub mod toast;
pub mod tray_menu;
pub mod web;

pub use smooth_shapes::{color, geom, rect, Rect};

/// The one place the product name lives.
pub const APP: &str = "Lasur";
/// What it was called up to version 0.7.8. Copies from then are still out there, with their files and entries.
pub const BEFORE: &str = "Leiste";
