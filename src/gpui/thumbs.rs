//! Visible-window thumbnail requests for the GPUI preview strip.
//!
//! Framework-free: this owns the shared bounded thumbnail worker and turns the
//! strip's visible cell range into the small path list that worker should
//! decode. The speculative prefetcher is constructed disabled so the strip
//! never schedules decodes of its own. Pixels stay in the shared LRU cache and
//! are only ever borrowed, never copied into a second cache.

use std::ops::Range;
#[cfg(test)]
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

    /// Requests only cells around `visible` (two either side) from `sources`.
    ///
    /// An empty visible range clears the cache. Repeating a request is a no-op
    /// inside the service, so a UI refresh cannot restart the worker.
    pub(crate) fn set_visible(
        &self,
        sources: &[SourceRef],
        visible: Range<usize>,
        generation: u64,
    ) {
        let request = thumb_ui::request_range(visible, sources.len());
        let sources = sources.get(request).unwrap_or_default().to_vec();
        self.thumbs.set_visible_sources(sources, generation);
    }

    /// A validated thumbnail, or `None` while the UI draws a placeholder.
    pub(crate) fn get(&self, source: &SourceRef) -> Option<Arc<RgbaImage>> {
        self.thumbs.get_source(source)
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
        png_rgb(dir, name, [10, 20, 30])
    }

    fn png_rgb(dir: &Path, name: &str, rgb: [u8; 3]) -> PathBuf {
        let path = dir.join(name);
        RgbaImage::from_pixel(2, 2, Rgba([rgb[0], rgb[1], rgb[2], 255]))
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

    fn sources(paths: impl IntoIterator<Item = PathBuf>) -> Vec<SourceRef> {
        paths.into_iter().map(SourceRef::File).collect()
    }

    #[test]
    fn visible_window_requests_its_margin_only() {
        let dir = TempDir::new().unwrap();
        let sources = sources((0..8).map(|index| png(dir.path(), &format!("{index}.png"))));
        let worker = PreviewWorker::new();

        worker.set_visible(&sources, 3..4, 1);

        wait_until(|| (1..6).all(|index| worker.get(&sources[index]).is_some()));
        assert!(worker.get(&sources[0]).is_none(), "requested before margin");
        assert!(worker.get(&sources[6]).is_none(), "requested past margin");
    }

    #[test]
    fn directory_swap_hides_old_pixels_and_an_empty_window_clears() {
        let first = TempDir::new().unwrap();
        let old = sources(
            ["a.png", "b.png"]
                .iter()
                .map(|name| png(first.path(), name)),
        );
        let second = TempDir::new().unwrap();
        let new = sources([png(second.path(), "c.png")]);
        let worker = PreviewWorker::new();

        worker.set_visible(&old, 0..1, 1);
        wait_until(|| old.iter().all(|source| worker.get(source).is_some()));

        // A generation change invalidates retained pixels before revalidation.
        worker.set_visible(&new, 0..1, 2);
        assert!(
            old.iter().all(|source| worker.get(source).is_none()),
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

    #[test]
    fn archive_members_with_the_same_basename_have_independent_thumbs() {
        let dir = TempDir::new().unwrap();
        let red = std::fs::read(png_rgb(dir.path(), "red.png", [200, 10, 10])).unwrap();
        let blue = std::fs::read(png_rgb(dir.path(), "blue.png", [10, 10, 200])).unwrap();
        let path = dir.path().join("comic.cbz");
        crate::model::source::test_support::write_zip(
            &path,
            &[
                ("a/page.png", red.as_slice()),
                ("b/page.png", blue.as_slice()),
            ],
        );
        let members = crate::model::source::catalog_for(&path).unwrap().items;
        assert_eq!(members.len(), 2);
        assert_eq!(members[0].display_name(), members[1].display_name());
        let worker = PreviewWorker::new();

        worker.set_visible(&members, 0..2, 1);
        wait_until(|| members.iter().all(|member| worker.get(member).is_some()));

        // Same basename, different member identities: each key keeps its pixels.
        let first = worker.get(&members[0]).unwrap();
        let second = worker.get(&members[1]).unwrap();
        assert_eq!(first.get_pixel(0, 0), &Rgba([200, 10, 10, 255]));
        assert_eq!(second.get_pixel(0, 0), &Rgba([10, 10, 200, 255]));
    }
}
