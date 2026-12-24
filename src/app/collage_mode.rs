//! Collage mode: which pictures sit in which cells, and the workers behind it.
//!
//! Cells keep a small copy for the preview only. Saving decodes every source
//! again at full size, one after another, and never touches the sources.

use image::imageops::FilterType;

use super::{
    collage_file::{Arrangement, is_arrangement},
    *,
};
use crate::collage::{
    BACKGROUNDS, MAX_COLUMNS, MAX_GAP, MAX_ROWS, Placement, SHAPES, SIZES, Spec, canvas_size,
    render,
};

/// Longer side of the pictures the preview is drawn from, and of the preview.
const PREVIEW_SIDE: u32 = 1024;

#[derive(Default)]
pub(super) struct Cell {
    /// What the user chose; `image` follows once it is decoded.
    pub source: Option<SourceRef>,
    pub image: Option<Arc<RgbaImage>>,
    pub placement: Placement,
}

enum Done {
    /// The first picture of an archive chosen for a cell.
    Added(usize, Result<SourceRef, String>),
    Loaded(usize, SourceRef, Result<RgbaImage, String>),
    Preview(RgbaImage),
    Saved(PathBuf, Result<(), String>),
    /// Also why pages of archives are missing.
    Opened(Result<(Arrangement, Vec<String>), String>),
}

pub(super) struct Collage {
    pub open: bool,
    pub columns: Vec<u8>,
    /// Never shortened, so trying a smaller layout loses no picture.
    pub cells: Vec<Cell>,
    pub active: usize,
    pub gap: u32,
    pub background: usize,
    pub shape: usize,
    pub size: usize,
    pub preview: Option<Arc<TiledFrame>>,
    pub saving: bool,
    drag: Option<Pos2>,
    loading: bool,
    rendering: bool,
    /// The preview no longer matches the settings.
    stale: bool,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
}

impl Default for Collage {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        let columns = vec![1, 1];
        Self {
            open: false,
            cells: (0..2).map(|_| Cell::default()).collect(),
            columns,
            active: 0,
            gap: 24,
            background: 0,
            shape: 1,
            size: 2,
            preview: None,
            saving: false,
            drag: None,
            loading: false,
            rendering: false,
            stale: true,
            sender,
            receiver,
        }
    }
}

impl Collage {
    pub fn count(&self) -> usize {
        self.columns.iter().map(|rows| usize::from(*rows)).sum()
    }

    pub fn spec(&self) -> Spec {
        Spec {
            columns: self.columns.clone(),
            size: canvas_size(SHAPES[self.shape], SIZES[self.size]),
            gap: self.gap,
            background: BACKGROUNDS[self.background],
            placements: self
                .cells
                .iter()
                .take(self.count())
                .map(|cell| cell.placement)
                .collect(),
        }
    }

    /// Column of the active cell.
    pub fn active_column(&self) -> usize {
        let mut first = 0;
        for (index, rows) in self.columns.iter().enumerate() {
            first += usize::from(*rows);
            if self.active < first {
                return index;
            }
        }
        self.columns.len() - 1
    }

    pub(super) fn arrangement(&self) -> Arrangement {
        let cells = self.cells.iter().take(self.count());
        Arrangement {
            columns: self.columns.clone(),
            gap: self.gap,
            background: self.background,
            shape: self.shape,
            size: self.size,
            cells: cells
                .map(|cell| Some((cell.source.clone()?, cell.placement)))
                .collect(),
        }
    }

    fn set_columns(&mut self, columns: Vec<u8>) {
        self.columns = columns;
        let count = self.count();
        if self.cells.len() < count {
            self.cells.resize_with(count, Cell::default);
        }
        self.active = self.active.min(count - 1);
        self.stale = true;
    }
}

impl Oxeye {
    pub(super) fn toggle_collage(&mut self, ctx: &Ctx) {
        if self.collage.open {
            self.close_collage(ctx);
            return;
        }
        if !self.may_arrange() {
            return;
        }
        self.cancel_navigation();
        self.pause_animation();
        self.collage.open = true;
        // The first visit starts from what is on screen and what follows it.
        if self.collage.cells.iter().all(|cell| cell.source.is_none()) {
            let shown = self.displayed_paths();
            let start = shown
                .first()
                .or(self.selected.as_ref())
                .and_then(|first| self.siblings.iter().position(|item| item == first))
                .unwrap_or(0);
            let count = self.collage.count();
            let pictures: Vec<_> = self.siblings.iter().skip(start).take(count).collect();
            for (cell, source) in self.collage.cells.iter_mut().zip(pictures) {
                cell.source = Some(source.clone());
            }
            self.collage.active = 0;
        }
        self.collage.stale = true;
        self.update_collage(ctx);
        ctx.request_repaint();
    }

    /// Whether a collage or the frames may take over the window.
    pub(super) fn may_arrange(&self) -> bool {
        !self.editing()
            && self.edit_pending.is_none()
            && !self.modal_open()
            && !self.files.running()
            && !self.close_state.requested
    }

    /// Hides the mode; the arrangement is still there next time.
    fn close_collage(&mut self, ctx: &Ctx) {
        if self.collage.saving {
            return;
        }
        self.collage.open = false;
        self.collage.drag = None;
        self.sync_prefetch(ctx);
        ctx.request_repaint();
    }

    pub(super) fn set_collage_columns(&mut self, columns: &[u8], ctx: &Ctx) {
        self.collage.set_columns(columns.to_vec());
        self.update_collage(ctx);
    }

    pub(super) fn step_collage_columns(&mut self, add: bool, ctx: &Ctx) {
        let mut columns = self.collage.columns.clone();
        if add && columns.len() < MAX_COLUMNS {
            columns.push(1);
        } else if !add && columns.len() > 1 {
            columns.pop();
        }
        self.set_collage_columns(&columns, ctx);
    }

    /// Changes how many cells the active cell's column has.
    pub(super) fn step_collage_rows(&mut self, add: bool, ctx: &Ctx) {
        let mut columns = self.collage.columns.clone();
        let rows = &mut columns[self.collage.active_column()];
        *rows = if add {
            (*rows + 1).min(MAX_ROWS)
        } else {
            (*rows - 1).max(1)
        };
        self.set_collage_columns(&columns, ctx);
    }

    pub(super) fn step_collage_gap(&mut self, more: bool, ctx: &Ctx) {
        let gap = u64::from(self.collage.gap);
        self.collage.gap = step_value(gap, more, 8, u64::from(MAX_GAP)) as u32;
        self.refresh_collage(ctx);
    }

    /// Any change that only needs a new preview.
    pub(super) fn refresh_collage(&mut self, ctx: &Ctx) {
        self.collage.stale = true;
        self.update_collage(ctx);
    }

    /// Puts a picture into the active cell, then moves on to the next empty one.
    pub(super) fn fill_collage_cell(&mut self, index: usize, source: SourceRef, ctx: &Ctx) {
        let count = self.collage.count();
        if index >= count {
            return;
        }
        self.collage.cells[index] = Cell {
            source: Some(source),
            ..Default::default()
        };
        self.collage.active = (1..count)
            .map(|step| (index + step) % count)
            .find(|next| self.collage.cells[*next].source.is_none())
            .unwrap_or(index);
        self.refresh_collage(ctx);
    }

    /// Changes the active cell's placement; does nothing in an empty cell.
    pub(super) fn place_collage_cell(&mut self, change: impl FnOnce(&mut Placement), ctx: &Ctx) {
        let cell = &mut self.collage.cells[self.collage.active];
        if cell.source.is_some() {
            change(&mut cell.placement);
            self.refresh_collage(ctx);
        }
    }

    pub(super) fn clear_collage_cell(&mut self, ctx: &Ctx) {
        self.collage.cells[self.collage.active] = Cell::default();
        self.refresh_collage(ctx);
    }

    fn move_collage_cell(&mut self, forward: bool, ctx: &Ctx) {
        let count = self.collage.count();
        let step = if forward { 1 } else { count - 1 };
        self.collage.active = (self.collage.active + step) % count;
        ctx.request_repaint();
    }

    pub(super) fn collage_key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        repeat: bool,
        ctx: &Ctx,
    ) -> bool {
        if modifiers.command && !modifiers.alt {
            match key {
                Key::W | Key::Q => self.request_close(ctx),
                Key::S if !repeat => self.save_collage(false, ctx),
                Key::O if !repeat => self.pick_collage_cell(ctx),
                Key::R => self.place_collage_cell(|place| place.turn(true), ctx),
                Key::L => self.place_collage_cell(|place| place.turn(false), ctx),
                _ => return false,
            }
            return true;
        }
        if modifiers.command || modifiers.alt {
            return false;
        }
        match key {
            Key::Escape => self.close_collage(ctx),
            Key::G if !repeat => self.close_collage(ctx),
            Key::ArrowLeft | Key::ArrowUp => self.move_collage_cell(false, ctx),
            Key::ArrowRight | Key::ArrowDown => self.move_collage_cell(true, ctx),
            Key::Space if !repeat => {
                self.place_collage_cell(|place| place.fill = !place.fill, ctx);
            }
            Key::Delete | Key::Backspace => self.clear_collage_cell(ctx),
            Key::Plus | Key::Equals => {
                self.place_collage_cell(|place| place.zoom_by(1.25), ctx);
            }
            Key::Minus => self.place_collage_cell(|place| place.zoom_by(0.8), ctx),
            _ => return false,
        }
        true
    }

    pub(super) fn pick_collage_cell(&mut self, ctx: &Ctx) {
        ctx.command(Command::PickOpen(PickPurpose::CollageCell(
            self.collage.active,
        )));
    }

    /// A dropped or picked file: one picture, or an archive's first page.
    pub(super) fn add_collage_file(&mut self, index: usize, path: PathBuf, ctx: &Ctx) {
        if is_arrangement(&path) {
            self.open_arrangement(path, ctx);
            return;
        }
        if model::supported_path(&path) {
            self.fill_collage_cell(index, SourceRef::file(&path), ctx);
            return;
        }
        // Listing an archive can take a while.
        let nothing = self.text().no_images;
        let sender = self.collage.sender.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let first = catalog_for(&path).and_then(|catalog| {
                let first = catalog.items.into_iter().next();
                first.ok_or_else(|| nothing.to_owned())
            });
            let _ = sender.send(Done::Added(index, first));
            repaint.request_repaint();
        });
    }

    /// Reads a saved arrangement, which may have to list archives.
    pub(super) fn open_arrangement(&mut self, path: PathBuf, ctx: &Ctx) {
        let sender = self.collage.sender.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let _ = sender.send(Done::Opened(collage_file::load(&path)));
            repaint.request_repaint();
        });
    }

    fn show_arrangement(&mut self, arrangement: Arrangement, ctx: &Ctx) {
        if self.collage.saving || !(self.collage.open || self.may_arrange()) {
            return;
        }
        let collage = &mut self.collage;
        collage.cells = arrangement
            .cells
            .into_iter()
            .map(|cell| match cell {
                Some((source, placement)) => Cell {
                    source: Some(source),
                    image: None,
                    placement,
                },
                None => Cell::default(),
            })
            .collect();
        collage.set_columns(arrangement.columns);
        collage.active = 0;
        collage.gap = arrangement.gap;
        collage.background = arrangement.background;
        collage.shape = arrangement.shape;
        collage.size = arrangement.size;
        if !collage.open {
            self.toggle_collage(ctx);
        }
        self.refresh_collage(ctx);
    }

    /// Where the canvas is drawn, and window points per output pixel.
    pub(super) fn collage_view(&self) -> (Rect, f32) {
        let (width, height) = canvas_size(SHAPES[self.collage.shape], SIZES[self.collage.size]);
        let (width, height) = (width as f32, height as f32);
        let available = self.viewport.size();
        let scale = ((available.x - 48.) / width)
            .min((available.y - 48.) / height)
            .max(0.001);
        let size = vec2(width * scale, height * scale);
        (Rect::from_center_size(self.viewport.center(), size), scale)
    }

    pub(super) fn collage_cell_rects(&self) -> Vec<Rect> {
        let (view, scale) = self.collage_view();
        self.collage
            .spec()
            .cells()
            .into_iter()
            .map(|[x, y, w, h]| {
                Rect::from_min_size(
                    Pos2::new(view.min.x + x as f32 * scale, view.min.y + y as f32 * scale),
                    vec2(w as f32 * scale, h as f32 * scale),
                )
            })
            .collect()
    }

    fn collage_cell_at(&self, pos: Pos2) -> Option<usize> {
        self.collage_cell_rects()
            .iter()
            .position(|rect| rect.contains(pos))
    }

    pub(super) fn collage_press(&mut self, pos: Pos2, clicks: usize, ctx: &Ctx) {
        let Some(index) = self.collage_cell_at(pos) else {
            return;
        };
        self.collage.active = index;
        if self.collage.cells[index].source.is_none() {
            if clicks == 2 {
                self.pick_collage_cell(ctx);
            }
        } else if clicks == 2 {
            self.place_collage_cell(
                |place| {
                    place.zoom = 1.;
                    place.center = [0.5, 0.5];
                },
                ctx,
            );
        } else {
            self.collage.drag = Some(pos);
        }
        ctx.request_repaint();
    }

    pub(super) fn collage_moved(&mut self, pos: Pos2, pressed: bool, ctx: &Ctx) {
        let Some(last) = self.collage.drag else {
            return;
        };
        if !pressed {
            self.collage.drag = None;
            return;
        }
        let (_, scale) = self.collage_view();
        let delta = [(pos.x - last.x) / scale, (pos.y - last.y) / scale];
        self.collage.drag = Some(pos);
        let index = self.collage.active;
        let Some([_, _, width, height]) = self.collage.spec().cells().get(index).copied() else {
            return;
        };
        let cell = &mut self.collage.cells[index];
        if let Some(image) = cell.image.as_ref().filter(|_| cell.placement.fill) {
            cell.placement
                .drag(delta, image.dimensions(), (width, height));
            self.refresh_collage(ctx);
        }
    }

    pub(super) fn collage_released(&mut self) {
        self.collage.drag = None;
    }

    pub(super) fn collage_dragging(&self) -> bool {
        self.collage.drag.is_some()
    }

    pub(super) fn collage_wheel(&mut self, pos: Pos2, factor: f32, ctx: &Ctx) {
        if let Some(index) = self.collage_cell_at(pos) {
            self.collage.active = index;
            self.place_collage_cell(|place| place.zoom_by(factor), ctx);
        }
    }

    /// Asks where to write the collage, or only its arrangement. The chosen
    /// name's extension decides which it becomes.
    pub(super) fn save_collage(&mut self, arrangement: bool, ctx: &Ctx) {
        if self.collage.saving || self.close_state.requested {
            return;
        }
        let used = &self.collage.cells[..self.collage.count()];
        let Some(first) = used.iter().find_map(|cell| cell.source.as_ref()) else {
            let message = self.text().collage_empty.to_owned();
            self.set_feedback(FeedbackKind::Error, message, ctx);
            return;
        };
        let directory = first
            .path()
            .parent()
            .map_or_else(PathBuf::new, Path::to_path_buf);
        ctx.command(Command::PickSave {
            directory,
            name: if arrangement {
                format!("collage.{}", collage_file::EXTENSION)
            } else {
                "collage.png".to_owned()
            },
        });
    }

    pub(super) fn save_collage_to(&mut self, path: PathBuf, ctx: &Ctx) {
        if self.collage.saving || self.close_state.requested {
            return;
        }
        if is_arrangement(&path) {
            let arrangement = self.collage.arrangement();
            let sender = self.collage.sender.clone();
            let repaint = ctx.clone();
            self.collage.saving = true;
            std::thread::spawn(move || {
                let result = collage_file::save(&path, &arrangement);
                let _ = sender.send(Done::Saved(path, result));
                repaint.request_repaint();
            });
            return;
        }
        let format = match export::format_for_path(&path) {
            // A collage is a photo-like still; 255 colours would ruin it.
            Some(format) if format != export::ExportFormat::Gif => format,
            _ => {
                let message = self.text().unknown_save_format(&path.display().to_string());
                self.set_feedback(FeedbackKind::Error, message, ctx);
                return;
            }
        };
        let count = self.collage.count();
        let sources: Vec<_> = self
            .collage
            .cells
            .iter()
            .take(count)
            .map(|cell| cell.source.clone())
            .collect();
        if sources
            .iter()
            .flatten()
            .any(|source| same_save_target(&path, source.path()))
        {
            let message = self.text().collage_target_is_source.to_owned();
            self.set_feedback(FeedbackKind::Error, message, ctx);
            return;
        }
        let spec = self.collage.spec();
        let sender = self.collage.sender.clone();
        let repaint = ctx.clone();
        self.collage.saving = true;
        std::thread::spawn(move || {
            let never = AtomicBool::new(false);
            let result = render(&spec, FilterType::CatmullRom, &never, |index| {
                sources[index].as_ref().map(decode).transpose()
            })
            .and_then(|image| {
                let plain = metadata::Carried::default();
                export::atomic_write(&path, &image, format, export::JPEG_QUALITY_DEFAULT, &plain)
                    .map_err(|error| error.to_string())
            });
            let _ = sender.send(Done::Saved(path, result));
            repaint.request_repaint();
        });
        let message = self.text().saving_image.to_owned();
        self.set_feedback(FeedbackKind::Progress, message, ctx);
    }

    pub(super) fn poll_collage(&mut self, ctx: &Ctx) {
        while let Ok(done) = self.collage.receiver.try_recv() {
            match done {
                Done::Added(index, Ok(source)) => self.fill_collage_cell(index, source, ctx),
                Done::Added(_, Err(error)) => {
                    let message = self.text().could_not_add(&error);
                    self.set_feedback(FeedbackKind::Error, message, ctx);
                }
                Done::Opened(Ok((arrangement, missing))) => {
                    self.show_arrangement(arrangement, ctx);
                    if let Some(missing) = missing.first() {
                        let message = self.text().could_not_add(missing);
                        self.set_feedback(FeedbackKind::Error, message, ctx);
                    }
                }
                Done::Opened(Err(error)) => {
                    let message = self.text().collage_open_failed(&error);
                    self.set_feedback(FeedbackKind::Error, message, ctx);
                }
                Done::Loaded(index, source, result) => {
                    self.collage.loading = false;
                    // The cell may have changed or, with another arrangement,
                    // gone.
                    let Some(cell) = self
                        .collage
                        .cells
                        .get_mut(index)
                        .filter(|cell| cell.source.as_ref() == Some(&source))
                    else {
                        continue;
                    };
                    match result {
                        Ok(image) => {
                            cell.image = Some(Arc::new(image));
                            self.collage.stale = true;
                        }
                        Err(error) => {
                            *cell = Cell::default();
                            let message = self.text().could_not_add(&error);
                            self.set_feedback(FeedbackKind::Error, message, ctx);
                        }
                    }
                }
                Done::Preview(image) => {
                    self.collage.rendering = false;
                    let never = AtomicBool::new(false);
                    self.collage.preview = prepare_tiles(&image, self.tile_cap(), &never)
                        .ok()
                        .map(Arc::new);
                    ctx.request_repaint();
                }
                Done::Saved(path, result) => {
                    self.collage.saving = false;
                    let saved = result.is_ok();
                    let (kind, message) = match result {
                        Ok(()) => (
                            FeedbackKind::Success,
                            self.text().saved_as(&path.display().to_string()),
                        ),
                        Err(error) => (FeedbackKind::Error, self.text().export_failed(&error)),
                    };
                    self.set_feedback(kind, message, ctx);
                    if std::mem::take(&mut self.close_after_save) && saved {
                        self.request_close(ctx);
                    }
                }
            }
        }
        if self.collage.open {
            self.update_collage(ctx);
        }
    }

    /// Starts whatever is due: at most one decode and one preview at a time.
    /// Changes made meanwhile mark the preview stale and are drawn next.
    fn update_collage(&mut self, ctx: &Ctx) {
        let count = self.collage.count();
        if !self.collage.loading
            && let Some((index, source)) = self
                .collage
                .cells
                .iter()
                .take(count)
                .enumerate()
                .filter(|(_, cell)| cell.image.is_none())
                .find_map(|(index, cell)| Some((index, cell.source.clone()?)))
        {
            self.collage.loading = true;
            let sender = self.collage.sender.clone();
            let repaint = ctx.clone();
            std::thread::spawn(move || {
                let result = decode(&source).map(|image| {
                    let (width, height) = image.dimensions();
                    if width.max(height) <= PREVIEW_SIDE {
                        return Arc::unwrap_or_clone(image);
                    }
                    let (width, height) = canvas_size((width, height), PREVIEW_SIDE);
                    image::imageops::thumbnail(&*image, width, height)
                });
                let _ = sender.send(Done::Loaded(index, source, result));
                repaint.request_repaint();
            });
        }
        if self.collage.stale && !self.collage.rendering {
            self.collage.stale = false;
            self.collage.rendering = true;
            let spec = self.collage.spec().scaled_to(PREVIEW_SIDE);
            let images: Vec<_> = self
                .collage
                .cells
                .iter()
                .take(count)
                .map(|cell| cell.image.clone())
                .collect();
            let sender = self.collage.sender.clone();
            let repaint = ctx.clone();
            std::thread::spawn(move || {
                let never = AtomicBool::new(false);
                let image = render(&spec, FilterType::Triangle, &never, |index| {
                    Ok(images[index].clone())
                })
                .expect("nothing in a preview can fail");
                let _ = sender.send(Done::Preview(image));
                repaint.request_repaint();
            });
        }
    }

    pub(super) fn collage_status(&self) -> String {
        let (width, height) = canvas_size(SHAPES[self.collage.shape], SIZES[self.collage.size]);
        let text = self.text();
        let name = self.collage.cells[self.collage.active]
            .source
            .as_ref()
            .map_or_else(|| text.collage_cell_hint.to_owned(), source_label);
        format!(
            "{} · {} / {} · {name}",
            text.dimensions(width, height),
            self.collage.active + 1,
            self.collage.count(),
        )
    }
}

/// First frame of a picture at full size.
fn decode(source: &SourceRef) -> Result<Arc<RgbaImage>, String> {
    let never = AtomicBool::new(false);
    let mut media = model::load_media_for_source(source, &never, DecodePurpose::Still)?;
    let mut pixels = media.frames.swap_remove(0).pixels;
    media
        .metadata
        .convert(Arc::<RgbaImage>::make_mut(&mut pixels));
    Ok(pixels)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{png_of, test_app, wait_until};

    fn settle(app: &mut Oxeye, ctx: &Ctx) {
        wait_until(|| {
            app.poll_collage(ctx);
            let collage = &app.collage;
            !collage.loading && !collage.rendering && !collage.stale && !collage.saving
        });
    }

    fn folder(colors: &[u8]) -> (tempfile::TempDir, Vec<PathBuf>) {
        let directory = tempfile::tempdir().unwrap();
        let paths = colors
            .iter()
            .enumerate()
            .map(|(index, color)| {
                let path = directory.path().join(format!("{index}.png"));
                std::fs::write(&path, png_of(40, 30, *color)).unwrap();
                path
            })
            .collect();
        (directory, paths)
    }

    #[test]
    fn opens_with_the_current_pictures_saves_a_new_file_and_leaves_sources_alone() {
        let ctx = Ctx::default();
        let (directory, paths) = folder(&[10, 90, 200]);
        let before: Vec<_> = paths
            .iter()
            .map(|path| std::fs::read(path).unwrap())
            .collect();
        let mut app = test_app();
        app.viewport = Rect::from_min_size(Pos2::new(0., 0.), vec2(800., 600.));
        app.open_path(paths[1].clone(), &ctx);
        app.toggle_collage(&ctx);
        assert!(app.editing(), "viewer shortcuts are off");
        settle(&mut app, &ctx);
        let names: Vec<_> = app
            .collage
            .cells
            .iter()
            .map(|cell| cell.source.clone())
            .collect();
        assert_eq!(
            names,
            [
                Some(SourceRef::file(&paths[1])),
                Some(SourceRef::file(&paths[2]))
            ]
        );
        assert!(app.collage.preview.is_some());

        // Saving over a source is refused, whatever the dialog said.
        app.save_as_picked(paths[2].clone(), &ctx);
        assert!(!app.collage.saving);
        app.save_as_picked(directory.path().join("out.tiff"), &ctx);
        assert!(!app.collage.saving);

        let target = directory.path().join("out.png");
        app.save_as_picked(target.clone(), &ctx);
        assert!(app.collage.saving);
        app.request_close(&ctx);
        assert!(!app.close_state.requested, "closing waits for the file");
        settle(&mut app, &ctx);
        let commands = ctx.take_commands();
        assert!(
            commands
                .iter()
                .any(|command| matches!(command, Command::Close))
        );
        let saved = image::open(&target).unwrap().into_rgba8();
        assert_eq!(saved.dimensions(), canvas_size(SHAPES[1], SIZES[2]));
        assert_eq!(saved.get_pixel(0, 0).0, [255, 255, 255, 255], "gap");
        assert_eq!(saved.get_pixel(600, 900).0, [90, 20, 30, 255]);
        assert_eq!(saved.get_pixel(2000, 900).0, [200, 20, 30, 255]);
        for (path, bytes) in paths.iter().zip(before) {
            assert_eq!(std::fs::read(path).unwrap(), bytes);
        }
    }

    #[test]
    fn layouts_keep_pictures_and_new_ones_go_to_the_next_empty_cell() {
        let ctx = Ctx::default();
        let (_directory, paths) = folder(&[10, 90, 200]);
        let mut app = test_app();
        app.toggle_collage(&ctx);
        app.fill_collage_cell(0, SourceRef::file(&paths[0]), &ctx);
        assert_eq!(app.collage.active, 1);
        app.set_collage_columns(&[2, 2], &ctx);
        app.fill_collage_cell(1, SourceRef::file(&paths[1]), &ctx);
        app.fill_collage_cell(2, SourceRef::file(&paths[2]), &ctx);
        assert_eq!(app.collage.active, 3);
        app.step_collage_rows(false, &ctx);
        assert_eq!((app.collage.count(), app.collage.active), (3, 2));
        app.step_collage_columns(true, &ctx);
        assert_eq!(app.collage.columns, [2, 1, 1]);
        app.set_collage_columns(&[1, 1], &ctx);
        app.set_collage_columns(&[3], &ctx);
        assert_eq!(
            app.collage.cells[2].source,
            Some(SourceRef::file(&paths[2])),
            "a smaller layout forgets nothing"
        );
        settle(&mut app, &ctx);

        assert!(app.collage_key(Key::Escape, Modifiers::NONE, false, &ctx));
        assert!(!app.editing());
        app.toggle_collage(&ctx);
        assert_eq!(app.collage.columns, [3], "reopening resumes");
    }

    #[test]
    fn dragging_moves_only_the_pressed_cell_and_errors_empty_it() {
        let ctx = Ctx::default();
        let (directory, paths) = folder(&[10, 90]);
        let mut app = test_app();
        app.viewport = Rect::from_min_size(Pos2::new(0., 0.), vec2(800., 600.));
        app.toggle_collage(&ctx);
        app.fill_collage_cell(0, SourceRef::file(&paths[0]), &ctx);
        app.fill_collage_cell(1, SourceRef::file(&paths[1]), &ctx);
        settle(&mut app, &ctx);
        let center = app.collage_cell_rects()[1].center();
        app.canvas_press(center, 1, &ctx);
        app.pointer_moved(Pos2::new(center.x + 30., center.y), true, &ctx);
        app.pointer_released(None, &ctx);
        assert_eq!(app.collage.active, 1);
        assert!(app.collage.cells[1].placement.center[0] < 0.5);
        assert_eq!(app.collage.cells[0].placement, Placement::default());
        assert_eq!(app.pan, [0., 0.]);

        let broken = directory.path().join("broken.png");
        std::fs::write(&broken, b"not an image").unwrap();
        app.add_collage_file(0, broken, &ctx);
        settle(&mut app, &ctx);
        assert!(app.collage.cells[0].source.is_none());
        assert_eq!(
            app.feedback.notice.as_ref().unwrap().kind,
            FeedbackKind::Error
        );

        // An archive is listed in the background and gives its first picture.
        let book = directory.path().join("book.cbz");
        let mut writer = zip::ZipWriter::new(std::fs::File::create(&book).unwrap());
        writer
            .start_file("page.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        std::io::Write::write_all(&mut writer, &png_of(40, 30, 50)).unwrap();
        writer.finish().unwrap();
        app.add_collage_file(0, book, &ctx);
        wait_until(|| {
            app.poll_collage(&ctx);
            app.collage.cells[0].image.is_some()
        });
    }
}
