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

/// Puts what GPUI and the graphics stack report on stderr. Without it a
/// rendering failure is just an empty window. `OXEYE_LOG=info` shows more.
struct Stderr;

impl log::Log for Stderr {
    fn enabled(&self, _: &log::Metadata) -> bool {
        true
    }

    fn log(&self, record: &log::Record) {
        use std::io::Write;
        // Not `eprintln!`: a closed stderr must not take the viewer down.
        let _ = writeln!(
            std::io::stderr(),
            "oxeye: {} {}: {}",
            record.level(),
            record.target(),
            record.args()
        );
    }

    fn flush(&self) {}
}

fn main() {
    let level = std::env::var("OXEYE_LOG").ok();
    let level = level.and_then(|level| level.parse().ok());
    log::set_max_level(level.unwrap_or(log::LevelFilter::Warn));
    let _ = log::set_logger(&Stderr);
    app::run(std::env::args_os().nth(1).map(std::path::PathBuf::from));
}
