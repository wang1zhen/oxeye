//! Oxeye: a small image viewer and editor built on GPUI.

// A viewer opened from Explorer has no console to write to.
#![cfg_attr(
    all(target_os = "windows", not(debug_assertions)),
    windows_subsystem = "windows"
)]

mod app;
mod avif;
mod collage;
mod comic;
mod edit;
mod export;
mod gif_export;
mod host;
mod jpeg;
mod metadata;
mod model;
mod navigation;
mod parallel;
mod preload;
mod progress;
mod settings;
mod spread_playback;
mod text_field;
mod thumb_ui;
mod thumbnails;
mod trash;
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

/// On X11, GPUI draws nothing through the software Vulkan driver of older Mesa
/// versions, such as the one in Ubuntu 22.04. Without a GPU, hide Vulkan so that
/// it takes OpenGL ES, which works everywhere. A choice the user made stays.
#[cfg(target_os = "linux")]
fn avoid_software_vulkan() {
    let set = |name| std::env::var_os(name).is_some_and(|value| !value.is_empty());
    let gpu = std::path::Path::new("/dev/nvidiactl").exists()
        || std::fs::read_dir("/dev/dri").is_ok_and(|entries| {
            entries
                .flatten()
                .any(|entry| entry.file_name().to_string_lossy().starts_with("renderD"))
        });
    if gpu || set("WAYLAND_DISPLAY") || set("VK_DRIVER_FILES") || set("VK_ICD_FILENAMES") {
        return;
    }
    // Loaders before 1.3.207 only know the second name.
    for name in ["VK_DRIVER_FILES", "VK_ICD_FILENAMES"] {
        // SAFETY: nothing has started a thread yet.
        unsafe { std::env::set_var(name, "/nonexistent") };
    }
}

fn main() {
    if std::env::args_os()
        .nth(1)
        .is_some_and(|first| first == "--version")
    {
        use std::io::Write;
        let _ = writeln!(std::io::stdout(), "oxeye {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    #[cfg(target_os = "linux")]
    avoid_software_vulkan();
    let level = std::env::var("OXEYE_LOG").ok();
    let level = level.and_then(|level| level.parse().ok());
    log::set_max_level(level.unwrap_or(log::LevelFilter::Warn));
    let _ = log::set_logger(&Stderr);
    app::run(std::env::args_os().nth(1).map(std::path::PathBuf::from));
}
