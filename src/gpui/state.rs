//! Framework-agnostic still-image state for the GPUI viewer.
//!
//! No GPUI types live here. The GPUI bin compiles this file beside the shared
//! `model`/`viewer` modules, so decoding and tiling stay identical to egui.

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use image::RgbaImage;

use crate::model::DecodePurpose;
use crate::model::source::SourceRef;
use crate::viewer::{self, TileGeometry};

/// Fixed tile side. 2048 fits every GPU texture limit and keeps tile count low.
pub(crate) const TILE_CAP: u32 = 2048;

/// A decoded still plus the geometry of its tiles.
///
/// Pixels stay in one `Arc` allocation; tiles are geometry only, so a large
/// image is never copied into per-tile buffers up front.
#[derive(Debug)]
pub(crate) struct StaticImage {
    pub pixels: Arc<RgbaImage>,
    pub tiles: Vec<TileGeometry>,
}

/// Decodes one still image through the bounded core loader.
///
/// GIFs yield their first composited frame. Format detection, size limits and
/// path validation all stay in `model`; nothing is read or written here.
pub(crate) fn load_static(path: &Path, cancel: &AtomicBool) -> Result<StaticImage, String> {
    let media =
        crate::model::load_media_for_source(&SourceRef::file(path), cancel, DecodePurpose::Still)?;
    let frame = media
        .frames
        .into_iter()
        .next()
        .ok_or_else(|| format!("{}: no frame", path.display()))?;
    // Decoding can finish just after a cancel arrives; refuse the result here
    // rather than publishing pixels the caller no longer wants.
    if cancel.load(Ordering::Relaxed) {
        return Err(format!("{}: cancelled", path.display()));
    }
    let tiles = viewer::tile_layout_capped(frame.pixels.width(), frame.pixels.height(), TILE_CAP);
    Ok(StaticImage {
        pixels: frame.pixels,
        tiles,
    })
}

/// Identifies one load request; results tagged with an older id are stale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct RequestId(u64);

/// Latest request plus the last committed still and error.
///
/// `commit` is the only way results reach the UI, so a late worker cannot
/// overwrite a newer request, a failure keeps the old image on screen, and a
/// cancelled result changes nothing.
#[derive(Default)]
pub(crate) struct LoadGeneration {
    latest: u64,
    image: Option<StaticImage>,
    error: Option<String>,
}

impl LoadGeneration {
    pub(crate) fn begin(&mut self) -> RequestId {
        self.latest = self.latest.wrapping_add(1);
        RequestId(self.latest)
    }

    pub(crate) fn image(&self) -> Option<&StaticImage> {
        self.image.as_ref()
    }

    pub(crate) fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Returns `false` when the result was stale or cancelled and was ignored.
    pub(crate) fn commit(
        &mut self,
        id: RequestId,
        cancel: &AtomicBool,
        result: Result<StaticImage, String>,
    ) -> bool {
        if cancel.load(Ordering::Relaxed) || id.0 != self.latest {
            return false;
        }
        match result {
            Ok(image) => {
                self.image = Some(image);
                self.error = None;
            }
            // A failed newer load leaves the previous image displayed.
            Err(error) => self.error = Some(error),
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{Rgba, RgbaImage};
    use std::path::{Path, PathBuf};
    use tempfile::TempDir;

    fn write_png(dir: &Path, name: &str, width: u32, height: u32) -> PathBuf {
        let path = dir.join(name);
        RgbaImage::from_pixel(width, height, Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();
        path
    }

    fn load(path: &Path) -> StaticImage {
        load_static(path, &AtomicBool::new(false)).unwrap()
    }

    #[test]
    fn loads_small_fixture_into_one_tile() {
        let dir = TempDir::new().unwrap();
        let path = write_png(dir.path(), "small.png", 3, 2);

        let image = load(&path);

        assert_eq!(image.pixels.dimensions(), (3, 2));
        assert_eq!(image.pixels.get_pixel(1, 1), &Rgba([10, 20, 30, 255]));
        assert_eq!(image.tiles.len(), 1);
        let tile = image.tiles[0];
        assert_eq!((tile.core.x, tile.core.y), (0, 0));
        assert_eq!((tile.core.width, tile.core.height), (3, 2));
    }

    #[test]
    fn rejects_broken_and_missing_files() {
        let dir = TempDir::new().unwrap();
        let broken = dir.path().join("broken.png");
        std::fs::write(&broken, b"not an image").unwrap();

        assert!(load_static(&broken, &AtomicBool::new(false)).is_err());
        assert!(load_static(&dir.path().join("missing.png"), &AtomicBool::new(false)).is_err());
    }

    #[test]
    fn pre_cancelled_load_is_refused() {
        let dir = TempDir::new().unwrap();
        let path = write_png(dir.path(), "small.png", 2, 2);

        let err = load_static(&path, &AtomicBool::new(true)).unwrap_err();

        assert!(err.contains("cancelled"), "{err}");
    }

    #[test]
    fn wide_image_tiles_cover_edges_without_gaps() {
        let dir = TempDir::new().unwrap();
        let path = write_png(dir.path(), "wide.png", 8193, 1);

        let image = load(&path);

        assert_eq!(TILE_CAP, 2048);
        assert_eq!(image.pixels.dimensions(), (8193, 1));
        let tiles = &image.tiles;
        assert_eq!(tiles.len(), 5, "{tiles:?}");
        assert_eq!(tiles[0].core.x, 0);
        assert_eq!(tiles[0].core.width, 2046);
        let last = tiles.last().unwrap();
        assert_eq!(last.core.x, 8184);
        assert_eq!(last.core.width, 9);
        let mut next_x = 0;
        for tile in tiles {
            assert_eq!(tile.core.x, next_x);
            next_x += tile.core.width;
            assert!(tile.sample.x + tile.sample.width <= 8193);
            assert!(tile.sample.x <= tile.core.x);
            assert!(tile.sample.x + tile.sample.width >= tile.core.x + tile.core.width);
        }
        assert_eq!(next_x, 8193);
    }

    #[test]
    fn stale_cancelled_and_failed_results_never_lose_the_latest_image() {
        let dir = TempDir::new().unwrap();
        let old = load(&write_png(dir.path(), "old.png", 3, 1));
        let latest = load(&write_png(dir.path(), "latest.png", 2, 2));
        let cancelled = load(&write_png(dir.path(), "cancelled.png", 4, 4));

        let mut state = LoadGeneration::default();
        let no_cancel = AtomicBool::new(false);

        let old_id = state.begin();
        let latest_id = state.begin();
        assert!(!state.commit(old_id, &no_cancel, Ok(old)));
        assert!(state.image().is_none());
        assert!(state.commit(latest_id, &no_cancel, Ok(latest)));
        assert_eq!(state.image().unwrap().pixels.dimensions(), (2, 2));

        let cancelled_id = state.begin();
        assert!(!state.commit(cancelled_id, &AtomicBool::new(true), Ok(cancelled)));
        assert_eq!(state.image().unwrap().pixels.dimensions(), (2, 2));
        assert!(state.error().is_none());

        let failed_id = state.begin();
        assert!(state.commit(failed_id, &no_cancel, Err("boom".into())));
        assert_eq!(state.image().unwrap().pixels.dimensions(), (2, 2));
        assert_eq!(state.error(), Some("boom"));

        let recovered_id = state.begin();
        let recovered = load(&write_png(dir.path(), "recovered.png", 1, 1));
        assert!(state.commit(recovered_id, &no_cancel, Ok(recovered)));
        assert_eq!(state.image().unwrap().pixels.dimensions(), (1, 1));
        assert!(state.error().is_none());
    }
}
