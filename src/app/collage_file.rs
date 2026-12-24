//! A collage arrangement on disk: JSON that names the pictures but does not
//! contain them. Pictures beside or below the file are named relative to it, so
//! a folder can move as a whole.

use std::path::Component;

use serde::{Deserialize, Serialize};

use super::*;
use crate::collage::{
    BACKGROUNDS, MAX_COLUMNS, MAX_GAP, MAX_ROWS, MAX_ZOOM, Placement, SHAPES, SIZES,
};

pub(super) const EXTENSION: &str = "oxeye-collage";
const VERSION: u32 = 1;
const MAX_FILE_BYTES: u64 = 1024 * 1024;

pub(super) fn is_arrangement(path: &Path) -> bool {
    path.extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case(EXTENSION))
}

#[derive(Clone, Debug, PartialEq)]
pub(super) struct Arrangement {
    pub columns: Vec<u8>,
    pub gap: u32,
    pub background: usize,
    pub shape: usize,
    pub size: usize,
    pub cells: Vec<Option<(SourceRef, Placement)>>,
}

/// Values rather than positions in our lists, so the lists can grow.
#[derive(Serialize, Deserialize)]
struct Document {
    version: u32,
    columns: Vec<u8>,
    gap: u32,
    background: [u8; 3],
    shape: (u32, u32),
    long_side: u32,
    cells: Vec<Option<Picture>>,
}

#[derive(Serialize, Deserialize)]
struct Picture {
    /// Relative paths use `/` on every system.
    path: String,
    /// Name inside an archive.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    page: Option<String>,
    fill: bool,
    turns: u8,
    zoom: f32,
    center: [f32; 2],
}

pub(super) fn save(path: &Path, arrangement: &Arrangement) -> Result<(), String> {
    let folder = path.parent().unwrap_or(Path::new(""));
    let cells = arrangement.cells.iter().map(|cell| {
        let Some((source, placement)) = cell else {
            return Ok(None);
        };
        let page = source.is_archive().then(|| source.display_name());
        Ok(Some(Picture {
            path: written_path(source.path(), folder)?,
            page,
            fill: placement.fill,
            turns: placement.turns,
            zoom: placement.zoom,
            center: placement.center,
        }))
    });
    let document = Document {
        version: VERSION,
        columns: arrangement.columns.clone(),
        gap: arrangement.gap,
        background: BACKGROUNDS[arrangement.background],
        shape: SHAPES[arrangement.shape],
        long_side: SIZES[arrangement.size],
        cells: cells.collect::<Result<_, String>>()?,
    };
    let text = serde_json::to_string_pretty(&document).map_err(|error| error.to_string())?;
    export::atomic_write_with(path, |file| Ok(file.write_all(text.as_bytes())?))
        .map_err(|error| error.to_string())
}

/// Also says which pages could not be found; their cells stay empty.
pub(super) fn load(path: &Path) -> Result<(Arrangement, Vec<String>), String> {
    let bad = |what: &str| format!("{}: {what}", path.display());
    let bytes = model::source::read_source_bytes(&SourceRef::file(path), MAX_FILE_BYTES)?;
    // The version first: a newer file may not have today's fields.
    let value: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|error| bad(&error.to_string()))?;
    if value.get("version").and_then(serde_json::Value::as_u64) != Some(u64::from(VERSION)) {
        return Err(bad("unknown version"));
    }
    let document: Document =
        serde_json::from_value(value).map_err(|error| bad(&error.to_string()))?;
    let columns_fit = (1..=MAX_COLUMNS).contains(&document.columns.len())
        && document
            .columns
            .iter()
            .all(|rows| (1..=MAX_ROWS).contains(rows));
    if !columns_fit {
        return Err(bad("unusable columns"));
    }
    let folder = path.parent().unwrap_or(Path::new(""));
    let count = document.columns.iter().copied().map(usize::from).sum();
    let mut missing = Vec::new();
    let mut cells = Vec::with_capacity(count);
    for picture in document.cells.into_iter().take(count) {
        cells.push(picture.and_then(|picture| {
            let source = find(&picture, folder).map_err(|error| missing.push(error));
            Some((source.ok()?, placement(&picture)))
        }));
    }
    cells.resize_with(count, || None);
    let known = |position: Option<usize>, what| position.ok_or_else(|| bad(what));
    let arrangement = Arrangement {
        gap: document.gap.min(MAX_GAP),
        background: known(
            BACKGROUNDS
                .iter()
                .position(|known| *known == document.background),
            "unknown background",
        )?,
        shape: known(
            SHAPES.iter().position(|known| *known == document.shape),
            "unknown shape",
        )?,
        size: known(
            SIZES.iter().position(|known| *known == document.long_side),
            "unknown size",
        )?,
        columns: document.columns,
        cells,
    };
    Ok((arrangement, missing))
}

fn written_path(picture: &Path, folder: &Path) -> Result<String, String> {
    let unreadable = || format!("{}: the name is not valid text", picture.display());
    if !folder.as_os_str().is_empty()
        && let Ok(relative) = picture.strip_prefix(folder)
    {
        let parts: Option<Vec<_>> = relative
            .components()
            .map(|part| match part {
                Component::Normal(name) => name.to_str(),
                _ => None,
            })
            .collect();
        return parts.map(|parts| parts.join("/")).ok_or_else(unreadable);
    }
    let absolute = std::path::absolute(picture).map_err(|error| error.to_string())?;
    absolute.to_str().map(str::to_owned).ok_or_else(unreadable)
}

fn find(picture: &Picture, folder: &Path) -> Result<SourceRef, String> {
    // Joining an absolute path gives that path.
    let path = folder.join(&picture.path);
    let Some(page) = &picture.page else {
        return Ok(SourceRef::file(&path));
    };
    let pages = catalog_for(&path)?.items;
    pages
        .into_iter()
        .find(|item| item.is_archive() && item.display_name() == *page)
        .ok_or_else(|| format!("{}: {page} is missing", path.display()))
}

fn placement(picture: &Picture) -> Placement {
    let within = |value: f32, low: f32, high: f32| {
        if value.is_finite() {
            value.clamp(low, high)
        } else {
            low
        }
    };
    Placement {
        fill: picture.fill,
        turns: picture.turns % 4,
        zoom: within(picture.zoom, 1., MAX_ZOOM),
        center: picture.center.map(|value| within(value, 0., 1.)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{png_of, test_app, wait_until};

    #[test]
    fn an_arrangement_survives_saving_and_moving_the_folder() {
        let ctx = Ctx::default();
        let top = tempfile::tempdir().unwrap();
        let elsewhere = tempfile::tempdir().unwrap();
        let folder = top.path().join("before");
        std::fs::create_dir_all(folder.join("sub")).unwrap();
        std::fs::write(folder.join("sub/a.png"), png_of(40, 30, 10)).unwrap();
        std::fs::write(elsewhere.path().join("b.png"), png_of(40, 30, 90)).unwrap();
        let mut writer =
            zip::ZipWriter::new(std::fs::File::create(folder.join("book.cbz")).unwrap());
        for name in ["1.png", "2.png"] {
            writer
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(&png_of(40, 30, 50)).unwrap();
        }
        writer.finish().unwrap();

        let mut app = test_app();
        app.toggle_collage(&ctx);
        app.set_collage_columns(&[2, 2], &ctx);
        let page = catalog_for(&folder.join("book.cbz")).unwrap().items[1].clone();
        app.fill_collage_cell(0, SourceRef::file(&folder.join("sub/a.png")), &ctx);
        app.fill_collage_cell(1, SourceRef::file(&elsewhere.path().join("b.png")), &ctx);
        app.fill_collage_cell(3, page, &ctx);
        app.collage.active = 1;
        app.place_collage_cell(
            |place| {
                place.turn(true);
                place.zoom_by(2.);
            },
            &ctx,
        );
        (app.collage.gap, app.collage.background) = (40, 3);
        let saved = app.collage.arrangement();
        app.save_as_picked(folder.join("mine.oxeye-collage"), &ctx);
        wait_until(|| {
            app.poll_collage(&ctx);
            !app.collage.saving
        });
        let text = std::fs::read_to_string(folder.join("mine.oxeye-collage")).unwrap();
        assert!(text.contains("\"sub/a.png\""), "{text}");

        let moved = top.path().join("after");
        std::fs::rename(&folder, &moved).unwrap();
        // A fresh window opens the file like any other.
        let mut app = test_app();
        app.request_open(moved.join("mine.oxeye-collage"), &ctx);
        wait_until(|| {
            app.poll_collage(&ctx);
            app.collage
                .cells
                .iter()
                .filter(|cell| cell.image.is_some())
                .count()
                == 3
        });
        assert!(app.collage.open);
        let opened = app.collage.arrangement();
        assert_eq!((opened.gap, opened.background), (40, 3));
        assert_eq!(opened.columns, saved.columns);
        let (source, _) = opened.cells[0].as_ref().unwrap();
        assert_eq!(*source, SourceRef::file(&moved.join("sub/a.png")));
        assert_eq!(opened.cells[1], saved.cells[1]);
        assert_eq!(opened.cells[2], None);
        let (source, _) = opened.cells[3].as_ref().unwrap();
        assert_eq!(source.display_name(), "2.png");
    }

    /// This file stays as it is for all of 1.x.
    #[test]
    fn an_arrangement_written_by_1_0_is_read() {
        let folder = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/compat");
        let (read, missing) = load(&folder.join("arrangement.oxeye-collage")).unwrap();
        assert!(missing.is_empty());
        assert_eq!(read.columns, [1, 2]);
        assert_eq!(
            (read.gap, read.background, read.shape, read.size),
            (16, 3, 2, 1)
        );
        let (source, place) = read.cells[0].as_ref().unwrap();
        assert_eq!(*source, SourceRef::file(&folder.join("sub/a.png")));
        assert_eq!(
            (place.turns, place.zoom, place.center),
            (1, 2., [0.25, 0.75])
        );
        assert_eq!(read.cells[1], None);
        assert!(!read.cells[2].as_ref().unwrap().1.fill);
    }

    #[test]
    fn unusable_files_are_refused_and_wild_numbers_tamed() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("x.oxeye-collage");
        let load_with = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut value = serde_json::json!({
                "version": 1, "columns": [1], "gap": 9999, "background": [255, 255, 255],
                "shape": [1, 1], "long_side": 1080,
                "cells": [{"path": "a.png", "fill": true, "turns": 9, "zoom": 1e30, "center": [-5, 7]}]
            });
            change(&mut value);
            std::fs::write(&path, value.to_string()).unwrap();
            load(&path)
        };
        let (tamed, _) = load_with(&|_| {}).unwrap();
        assert_eq!(tamed.gap, MAX_GAP);
        let (_, place) = tamed.cells[0].as_ref().unwrap();
        assert_eq!(
            (place.turns, place.zoom, place.center),
            (1, MAX_ZOOM, [0., 1.])
        );
        assert!(load_with(&|value| value["version"] = 2.into()).is_err());
        assert!(load_with(&|value| value["columns"] = serde_json::json!([])).is_err());
        assert!(load_with(&|value| value["columns"] = serde_json::json!([200])).is_err());
        assert!(load_with(&|value| value["long_side"] = 5.into()).is_err());
        let page = |value: &mut serde_json::Value| value["cells"][0]["page"] = "p".into();
        let (rest, missing) = load_with(&page).unwrap();
        assert_eq!((rest.cells, missing.len()), (vec![None], 1));
        std::fs::write(&path, "{").unwrap();
        assert!(load(&path).is_err());
    }
}
