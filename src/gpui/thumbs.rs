//! Visible-window thumbnail requests for the GPUI preview strip.
//!
//! Framework-free: this owns the shared bounded thumbnail worker and turns the
//! strip's visible cell range into the small path list that worker should
//! decode. The speculative prefetcher is constructed disabled so the strip
//! never schedules decodes of its own. Pixels stay in the shared LRU cache and
//! are only ever borrowed, never copied into a second cache.

use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use image::RgbaImage;

use crate::model::source::SourceRef;
use crate::preload::Prefetcher;
use crate::settings::PrefetchSettings;
use crate::thumb_ui;
use crate::thumbnails::Thumbnails;

/// Thumbnail worker for the bottom strip.
pub(crate) struct PreviewWorker {
    thumbs: Thumbnails,
}

impl PreviewWorker {
    /// Starts the one bounded worker; the prefetcher never speculates here.
    pub(crate) fn new() -> Self {
        let prefetch = Prefetcher::new(PrefetchSettings {
            before: 0,
            after: 0,
            memory_mib: 0,
        });
        prefetch.set_allowed(false);
        Self {
            thumbs: Thumbnails::new(prefetch),
        }
    }

    /// Requests only cells around `visible` (two either side) from `paths`.
    ///
    /// An empty visible range clears the cache. Repeating a request is a no-op
    /// inside the service, so a UI refresh cannot restart the worker.
    pub(crate) fn set_visible(&self, paths: &[PathBuf], visible: Range<usize>, generation: u64) {
        let request = thumb_ui::request_range(visible, paths.len());
        let sources = paths
            .get(request)
            .unwrap_or_default()
            .iter()
            .map(|path| SourceRef::file(path))
            .collect();
        self.thumbs.set_visible_sources(sources, generation);
    }

    /// A validated thumbnail, or `None` while the UI draws a placeholder.
    pub(crate) fn get(&self, path: &Path) -> Option<Arc<RgbaImage>> {
        self.thumbs.get_source(&SourceRef::file(path))
    }

    /// Increases whenever a new thumbnail is ready to draw.
    pub(crate) fn revision(&self) -> u64 {
        self.thumbs.revision()
    }

    /// Suppresses new decodes while a foreground load owns the CPU.
    pub(crate) fn set_allowed(&self, allowed: bool) {
        self.thumbs.set_allowed(allowed);
    }
}

impl Drop for PreviewWorker {
    fn drop(&mut self) {
        self.thumbs.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use std::time::{Duration, Instant};
    use tempfile::TempDir;

    fn png(dir: &Path, name: &str) -> PathBuf {
        let path = dir.join(name);
        RgbaImage::from_pixel(2, 2, Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();
        path
    }

    fn wait_until(mut condition: impl FnMut() -> bool) {
        let start = Instant::now();
        while !condition() {
            assert!(start.elapsed() < Duration::from_secs(5), "timed out");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    #[test]
    fn visible_window_requests_its_margin_only() {
        let dir = TempDir::new().unwrap();
        let paths: Vec<PathBuf> = (0..8)
            .map(|index| png(dir.path(), &format!("{index}.png")))
            .collect();
        let worker = PreviewWorker::new();

        worker.set_visible(&paths, 3..4, 1);

        wait_until(|| (1..6).all(|index| worker.get(&paths[index]).is_some()));
        assert!(worker.get(&paths[0]).is_none(), "requested before margin");
        assert!(worker.get(&paths[6]).is_none(), "requested past margin");
    }

    #[test]
    fn directory_swap_hides_old_pixels_and_an_empty_window_clears() {
        let first = TempDir::new().unwrap();
        let old: Vec<PathBuf> = ["a.png", "b.png"]
            .iter()
            .map(|name| png(first.path(), name))
            .collect();
        let second = TempDir::new().unwrap();
        let new = vec![png(second.path(), "c.png")];
        let worker = PreviewWorker::new();

        worker.set_visible(&old, 0..1, 1);
        wait_until(|| old.iter().all(|path| worker.get(path).is_some()));

        // A generation change invalidates retained pixels before revalidation.
        worker.set_visible(&new, 0..1, 2);
        assert!(
            old.iter().all(|path| worker.get(path).is_none()),
            "old directory was served in the new generation"
        );
        wait_until(|| worker.get(&new[0]).is_some());

        let revision = worker.revision();
        worker.set_visible(&new, 0..0, 3);
        assert!(worker.get(&new[0]).is_none());
        assert!(
            worker.revision() > revision,
            "clearing did not request a redraw"
        );
    }
}
