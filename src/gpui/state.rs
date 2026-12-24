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
pub(crate) fn load_static(source: &SourceRef, cancel: &AtomicBool) -> Result<StaticImage, String> {
    let media = crate::model::load_media_for_source(source, cancel, DecodePurpose::Still)?;
    let frame = media
        .frames
        .into_iter()
        .next()
        .ok_or_else(|| format!("{}: no frame", source.display()))?;
    // Decoding can finish just after a cancel arrives; refuse the result here
    // rather than publishing pixels the caller no longer wants.
    if cancel.load(Ordering::Relaxed) {
        return Err(format!("{}: cancelled", source.display()));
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

/// Ordered still sources beside one opened file or inside one archive.
///
/// Built by the caller's background worker. Ordinary images keep the
/// `model::sibling_images` directory order; archives use the shared catalog so
/// members keep their entry identity, archive fingerprint and natural order.
///
/// Callers may select a navigation target when they start its load: a later
/// decode failure keeps the old pixels without rolling this cursor back.
#[derive(Debug)]
pub(crate) struct FolderCursor {
    items: Vec<SourceRef>,
    current: usize,
}

impl FolderCursor {
    /// Unsupported inputs are `Ok(None)`; a bad archive is an error.
    ///
    /// A directory that cannot be listed, or that no longer holds the opened
    /// image, degrades to that file alone. A corrupt candidate in a readable
    /// directory stays listed, so the viewer can navigate past it. An archive
    /// never degrades to its container path: an empty or unreadable catalogue
    /// is an error the caller must show.
    pub(crate) fn open(path: &Path) -> Result<Option<Self>, String> {
        if crate::model::source::archive_kind(path).is_some() {
            let catalog = crate::model::source::catalog_for(path)?;
            if catalog.items.is_empty() {
                return Err(format!("{}: archive has no images", path.display()));
            }
            return Ok(Some(Self {
                items: catalog.items,
                current: 0,
            }));
        }
        if !crate::model::supported_path(path) {
            return Ok(None);
        }
        let anchor = SourceRef::file(path);
        let items: Vec<SourceRef> = match crate::model::sibling_images(anchor.path()) {
            Ok(items) => items.into_iter().map(SourceRef::File).collect(),
            Err(_) => return Ok(Some(Self::alone(anchor))),
        };
        let Some(current) = items.iter().position(|item| item == &anchor) else {
            return Ok(Some(Self::alone(anchor)));
        };
        Ok(Some(Self { items, current }))
    }

    fn alone(anchor: SourceRef) -> Self {
        Self {
            items: vec![anchor],
            current: 0,
        }
    }

    /// The committed order, for the preview strip's source window.
    pub(crate) fn items(&self) -> &[SourceRef] {
        &self.items
    }

    /// One-based position and total, ready for the viewer's status label.
    pub(crate) fn position(&self) -> (usize, usize) {
        (self.current + 1, self.items.len())
    }

    /// The source `step` places away, or `None` past either end; never wraps.
    pub(crate) fn target(&self, step: isize) -> Option<SourceRef> {
        let index = self.current.checked_add_signed(step)?;
        self.items.get(index).cloned()
    }

    /// Selects a listed source by full identity; anything else changes nothing.
    pub(crate) fn select(&mut self, source: &SourceRef) -> bool {
        let Some(index) = self.items.iter().position(|item| item == source) else {
            return false;
        };
        self.current = index;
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

    fn still(path: &Path) -> SourceRef {
        SourceRef::file(path)
    }

    fn load(path: &Path) -> StaticImage {
        load_static(&still(path), &AtomicBool::new(false)).unwrap()
    }

    fn png_bytes(dir: &Path, width: u32, height: u32) -> Vec<u8> {
        std::fs::read(write_png(
            dir,
            &format!("member-{width}x{height}.png"),
            width,
            height,
        ))
        .unwrap()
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

        assert!(load_static(&still(&broken), &AtomicBool::new(false)).is_err());
        assert!(
            load_static(
                &still(&dir.path().join("missing.png")),
                &AtomicBool::new(false)
            )
            .is_err()
        );
    }

    #[test]
    fn pre_cancelled_load_is_refused() {
        let dir = TempDir::new().unwrap();
        let path = write_png(dir.path(), "small.png", 2, 2);

        let err = load_static(&still(&path), &AtomicBool::new(true)).unwrap_err();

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

    fn folder(path: &Path) -> FolderCursor {
        FolderCursor::open(path)
            .expect("supported input opens a folder cursor")
            .expect("supported input is not unsupported")
    }

    fn names(cursor: &FolderCursor) -> Vec<String> {
        cursor.items.iter().map(SourceRef::display_name).collect()
    }

    #[test]
    fn positions_and_names_follow_the_sibling_baseline() {
        let dir = TempDir::new().unwrap();
        write_png(dir.path(), "10.png", 1, 1);
        let anchor = write_png(dir.path(), "2.png", 1, 1);
        write_png(dir.path(), "a.png", 1, 1);
        std::fs::write(dir.path().join("notes.txt"), b"x").unwrap();
        std::fs::write(dir.path().join("book.zip"), b"").unwrap();
        std::fs::create_dir(dir.path().join("dir.png")).unwrap();

        let baseline: Vec<SourceRef> = crate::model::sibling_images(&anchor)
            .unwrap()
            .into_iter()
            .map(SourceRef::File)
            .collect();
        let cursor = folder(&anchor);

        assert_eq!(
            cursor.items, baseline,
            "same names and paths as the baseline"
        );
        assert_eq!(names(&cursor), ["10.png", "2.png", "a.png"]);
        let index = baseline
            .iter()
            .position(|item| item == &still(&anchor))
            .unwrap();
        assert_eq!(cursor.position(), (index + 1, 3));
        assert_eq!(cursor.target(-1), Some(baseline[index - 1].clone()));
        assert_eq!(cursor.target(1), Some(baseline[index + 1].clone()));
    }

    #[test]
    fn targets_stop_at_boundaries_without_wrapping_or_overflow() {
        let dir = TempDir::new().unwrap();
        let first = write_png(dir.path(), "1.png", 1, 1);
        write_png(dir.path(), "2.png", 1, 1);
        let last = write_png(dir.path(), "3.png", 1, 1);
        let mut cursor = folder(&first);

        assert_eq!(cursor.position(), (1, 3));
        assert_eq!(cursor.target(0), Some(still(&first)));
        assert_eq!(cursor.target(-1), None);
        assert_eq!(cursor.target(isize::MIN), None);

        assert!(cursor.select(&still(&last)));
        assert_eq!(cursor.position(), (3, 3));
        assert_eq!(cursor.target(1), None);
        assert_eq!(cursor.target(isize::MAX), None);
    }

    #[test]
    fn corrupt_supported_image_keeps_folder_navigation() {
        let dir = TempDir::new().unwrap();
        let first = write_png(dir.path(), "1.png", 1, 1);
        let corrupt = dir.path().join("2.png");
        std::fs::write(&corrupt, b"not an image").unwrap();
        let last = write_png(dir.path(), "3.png", 1, 1);
        let mut cursor = folder(&corrupt);

        assert_eq!(cursor.position(), (2, 3));
        assert_eq!(cursor.target(-1), Some(still(&first)));
        assert_eq!(cursor.target(1), Some(still(&last)));

        assert!(cursor.select(&still(&first)));
        assert_eq!(cursor.position(), (1, 3));
        assert!(!cursor.select(&still(&dir.path().join("missing.png"))));
        assert!(!cursor.select(&still(&dir.path().join("notes.txt"))));
        assert_eq!(cursor.position(), (1, 3));
    }

    #[test]
    fn single_file_directory_has_no_neighbours() {
        let dir = TempDir::new().unwrap();
        let only = write_png(dir.path(), "only.png", 1, 1);
        let mut cursor = folder(&only);

        assert_eq!(cursor.position(), (1, 1));
        assert_eq!(cursor.target(-1), None);
        assert_eq!(cursor.target(1), None);
        assert!(cursor.select(&still(&only)));
        assert!(!cursor.select(&still(&dir.path().join("other.png"))));
    }

    #[test]
    fn unsupported_or_vanished_inputs_define_their_cursor() {
        let dir = TempDir::new().unwrap();
        let text = dir.path().join("notes.txt");
        std::fs::write(&text, b"x").unwrap();
        let archive = dir.path().join("book.cbz");
        std::fs::write(&archive, b"").unwrap();

        assert!(matches!(FolderCursor::open(&text), Ok(None)));
        // A bad archive is an error, never an ordinary container-path image.
        assert!(FolderCursor::open(&archive).is_err());
        let vanished = FolderCursor::open(&dir.path().join("missing.png"))
            .unwrap()
            .expect("supported extension still yields a cursor");
        assert_eq!(vanished.position(), (1, 1));
        assert_eq!(vanished.target(1), None);
    }

    #[cfg(unix)]
    #[test]
    fn unlistable_directory_degrades_to_the_opened_file() {
        use std::os::unix::fs::PermissionsExt;

        let dir = TempDir::new().unwrap();
        let path = write_png(dir.path(), "image.png", 1, 1);
        let permissions = std::fs::metadata(dir.path()).unwrap().permissions();
        std::fs::set_permissions(dir.path(), std::fs::Permissions::from_mode(0o111)).unwrap();
        if crate::model::sibling_images(&path).is_ok() {
            std::fs::set_permissions(dir.path(), permissions).unwrap();
            eprintln!("skipping unlistable-directory test: process bypasses permissions");
            return;
        }

        let cursor = folder(&path);
        std::fs::set_permissions(dir.path(), permissions).unwrap();

        assert_eq!(cursor.items, vec![still(&path)]);
        assert_eq!(cursor.position(), (1, 1));
        assert_eq!(cursor.target(1), None);
    }

    #[cfg(unix)]
    #[test]
    fn symlinked_anchor_is_not_canonicalized_out_of_its_directory() {
        use std::os::unix::fs::symlink;

        let source_dir = TempDir::new().unwrap();
        let link_dir = TempDir::new().unwrap();
        write_png(source_dir.path(), "a.png", 1, 1);
        let source = write_png(source_dir.path(), "b.png", 1, 1);
        let link = link_dir.path().join("link.png");
        symlink(&source, &link).unwrap();

        let cursor = folder(&link);

        assert_eq!(cursor.items, vec![still(&link)]);
        assert_eq!(cursor.position(), (1, 1));
        assert_eq!(cursor.target(-1), None);
        assert_eq!(cursor.target(1), None);
    }

    fn write_cbz(dir: &Path, entries: &[(&str, &[u8])]) -> PathBuf {
        let path = dir.join("comic.cbz");
        crate::model::source::test_support::write_zip(&path, entries);
        path
    }

    #[test]
    fn archive_catalog_navigates_natural_member_order_and_loads_the_first_frame() {
        let dir = TempDir::new().unwrap();
        let page1 = png_bytes(dir.path(), 1, 1);
        let page2 = png_bytes(dir.path(), 2, 2);
        let page5 = b"not an image".as_slice();
        let page10 = png_bytes(dir.path(), 3, 3);
        let path = write_cbz(
            dir.path(),
            &[
                ("page10.png", page10.as_slice()),
                ("page5.png", page5),
                ("page2.png", page2.as_slice()),
                ("page1.png", page1.as_slice()),
            ],
        );

        let mut cursor = folder(&path);

        assert_eq!(
            names(&cursor),
            ["page1.png", "page2.png", "page5.png", "page10.png"]
        );
        assert!(cursor.items().iter().all(SourceRef::is_archive));
        assert_eq!(cursor.position(), (1, 4));
        assert_eq!(cursor.target(-1), None);
        // The container path itself is not a member identity.
        assert!(!cursor.select(&still(&path)));

        let image = load_static(&cursor.items()[0], &AtomicBool::new(false)).unwrap();
        assert_eq!(image.pixels.dimensions(), (1, 1));

        let second = cursor.target(1).unwrap();
        assert_eq!(second.display_name(), "page2.png");
        assert!(cursor.select(&second));
        assert_eq!(cursor.position(), (2, 4));
        // A corrupt member stays navigable; only its decode fails.
        let broken = cursor.target(1).unwrap();
        assert_eq!(broken.display_name(), "page5.png");
        assert!(cursor.select(&broken));
        assert!(load_static(&broken, &AtomicBool::new(false)).is_err());
        assert_eq!(cursor.target(1).unwrap().display_name(), "page10.png");
    }

    #[test]
    fn archive_members_with_the_same_basename_stay_distinct() {
        let dir = TempDir::new().unwrap();
        let first = png_bytes(dir.path(), 2, 2);
        let second = png_bytes(dir.path(), 3, 3);
        let path = write_cbz(
            dir.path(),
            &[
                ("a/page.png", first.as_slice()),
                ("b/page.png", second.as_slice()),
            ],
        );
        let mut cursor = folder(&path);

        assert_eq!(names(&cursor), ["page.png", "page.png"]);
        let first = cursor.items()[0].clone();
        let second = cursor.items()[1].clone();
        assert_ne!(first, second, "full member identity differs");

        assert!(cursor.select(&second));
        assert_eq!(cursor.position(), (2, 2));
        assert!(cursor.select(&first));
        assert_eq!(cursor.position(), (1, 2));
    }

    #[test]
    fn empty_and_bad_archives_are_errors_not_plain_files() {
        let dir = TempDir::new().unwrap();
        let empty = write_cbz(dir.path(), &[("notes.txt", b"x")]);
        assert!(FolderCursor::open(&empty).is_err());

        let bad = dir.path().join("bad.cbz");
        std::fs::write(&bad, b"not a zip").unwrap();
        assert!(FolderCursor::open(&bad).is_err());
    }

    #[test]
    fn replaced_archive_container_is_rejected_before_use() {
        let dir = TempDir::new().unwrap();
        let page = png_bytes(dir.path(), 2, 2);
        let path = write_cbz(dir.path(), &[("page.png", page.as_slice())]);
        let cursor = folder(&path);
        let member = cursor.items()[0].clone();
        assert!(crate::model::source::archive_is_current(&member));

        // A longer rewrite changes the container fingerprint captured at open.
        let mut longer = page.clone();
        longer.extend([0; 64]);
        write_cbz(dir.path(), &[("page.png", longer.as_slice())]);
        assert!(!crate::model::source::archive_is_current(&member));
        assert!(load_static(&member, &AtomicBool::new(false)).is_err());

        let refreshed = folder(&path);
        assert!(crate::model::source::archive_is_current(
            &refreshed.items()[0]
        ));
    }
}
