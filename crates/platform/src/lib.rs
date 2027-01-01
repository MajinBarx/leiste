//! Everything the shell asks of Windows, one module per feature.
//!
//! Slow or blocking calls run on worker threads and report back through a `Post` closure.
//! Nothing here knows about the interface.
pub mod alone;
pub mod apps;
pub mod audio;
pub mod clipboard;
pub mod desk;
pub mod drag;
pub mod fileops;
pub mod files;
pub mod folder;
pub mod image;
pub mod jump;
pub mod keys;
pub mod media;
pub mod net;
pub mod notify;
pub mod ocr;
pub mod pages;
pub mod player;
pub mod power;
pub mod privacy;
pub mod record;
pub mod rename;
pub mod sqlite;
pub mod stats;
pub mod taskbar;
pub mod tray;
pub mod util;
pub mod wallpaper;
pub mod web;
pub mod wins;

use std::sync::Arc;

/// How a worker thread reports back.
pub type Post<T> = Arc<dyn Fn(T) + Send + Sync>;

pub use windows::core::{Error, Result};
