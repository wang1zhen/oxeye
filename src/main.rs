//! Oxeye: a small image viewer and editor built on GPUI.

// A viewer opened from Explorer has no console to write to.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod collage;
mod comic;
mod edit;
mod export;
mod gif_export;
mod host;
mod model;
mod navigation;
mod preload;
mod progress;
mod settings;
mod spread_playback;
mod thumb_ui;
mod thumbnails;
mod ui_state;
mod ui_text;
mod viewer;

fn main() {
    app::run(std::env::args_os().nth(1).map(std::path::PathBuf::from));
}
