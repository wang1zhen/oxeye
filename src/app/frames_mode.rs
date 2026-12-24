//! Frames mode: take a GIF apart, or put one together from pictures.
//!
//! Every frame is held in memory ready to draw, so arranging and saving never
//! read a source again. The result is always a new file.

use std::ops::Range;

use image::{RgbaImage, imageops};

use super::*;
use crate::{
    collage::canvas_size,
    gif_export,
    model::LoopMode,
    thumb_ui::{cell_at, clamp_offset, reveal_offset},
};

/// Longer output side; the last choice keeps the first frame's size.
const SIDES: [u32; 4] = [480, 800, 1280, u32::MAX];
/// Still pictures are shrunk to this. A larger GIF helps nobody.
const STILL_SIDE: u32 = 1280;
const STILL_DELAY: Duration = Duration::from_millis(500);
const THUMB_SIDE: u32 = 160;
const MAX_FRAMES: usize = 2_048;
const MAX_BYTES: u64 = 512 * 1024 * 1024;
const MAX_UNDO: usize = 50;
/// Browsers slow down anything faster.
const MIN_DELAY: u64 = 20;
const MAX_DELAY: u64 = 60_000;

#[derive(Clone)]
pub(super) struct Shot {
    pub source: SourceRef,
    pub pixels: Arc<RgbaImage>,
    pub thumb: Arc<RgbaImage>,
    pub delay: Duration,
}

type Loaded = Result<(Vec<Shot>, Option<LoopMode>), String>;

enum Done {
    /// One source of the run started with this flag.
    Loaded(Arc<AtomicBool>, Loaded),
    Finished(Arc<AtomicBool>),
    Saved(PathBuf, Result<(), String>),
}

pub(super) struct Frames {
    pub open: bool,
    pub shots: Vec<Shot>,
    /// The picture all this began with, even once its frames are deleted.
    origin: Option<SourceRef>,
    /// Where the running load puts the next picture.
    insert_at: usize,
    /// Selected frames run from here to `active`, either way round.
    anchor: usize,
    pub active: usize,
    pub side: usize,
    pub loop_mode: LoopMode,
    pub saving: bool,
    /// Scroll position and width of the row of frames.
    pub offset: f32,
    width: f32,
    /// The frame on screen while playing, and when the next one is due.
    playing: Option<(usize, Instant)>,
    undo: Vec<(Vec<Shot>, usize, usize)>,
    /// Set to stop the running load; `None` when nothing loads.
    loading: Option<Arc<AtomicBool>>,
    tiles: Option<(Arc<RgbaImage>, Arc<TiledFrame>)>,
    sender: Sender<Done>,
    receiver: Receiver<Done>,
}

impl Default for Frames {
    fn default() -> Self {
        let (sender, receiver) = mpsc::channel();
        Self {
            open: false,
            shots: Vec::new(),
            origin: None,
            insert_at: 0,
            anchor: 0,
            active: 0,
            side: 1,
            loop_mode: LoopMode::Infinite,
            saving: false,
            offset: 0.,
            width: 0.,
            playing: None,
            undo: Vec::new(),
            loading: None,
            tiles: None,
            sender,
            receiver,
        }
    }
}

impl Frames {
    pub fn selection(&self) -> Range<usize> {
        if self.shots.is_empty() {
            return 0..0;
        }
        self.anchor.min(self.active)..self.anchor.max(self.active) + 1
    }

    pub fn shown(&self) -> usize {
        self.playing.map_or(self.active, |(frame, _)| frame)
    }

    pub fn is_playing(&self) -> bool {
        self.playing.is_some()
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    /// Output size: the first frame's shape within the chosen side.
    pub fn canvas(&self) -> (u32, u32) {
        self.shots.first().map_or((0, 0), |shot| {
            limited(shot.pixels.dimensions(), SIDES[self.side])
        })
    }

    /// Memory for all pictures, including those that only undo steps need.
    fn held_bytes(&self, added: &[Shot]) -> u64 {
        let undone = self.undo.iter().flat_map(|(shots, ..)| shots);
        let mut seen = std::collections::HashSet::new();
        self.shots
            .iter()
            .chain(added)
            .chain(undone)
            .filter(|shot| seen.insert(Arc::as_ptr(&shot.pixels)))
            .map(|shot| shot.pixels.as_raw().len() as u64)
            .sum()
    }

    fn remember(&mut self) {
        if self.undo.len() == MAX_UNDO {
            self.undo.remove(0);
        }
        let state = (self.shots.clone(), self.anchor, self.active);
        self.undo.push(state);
    }

    fn select(&mut self, index: usize, extend: bool) {
        self.playing = None;
        self.active = index.min(self.shots.len().saturating_sub(1));
        if !extend {
            self.anchor = self.active;
        }
        self.reveal(self.active);
    }

    fn reveal(&mut self, index: usize) {
        self.offset = reveal_offset(index, index, self.shots.len(), self.width, self.offset);
    }

    fn stop_loading(&mut self) {
        if let Some(cancelled) = self.loading.take() {
            cancelled.store(true, Ordering::Relaxed);
        }
    }
}

fn limited(size: (u32, u32), side: u32) -> (u32, u32) {
    if size.0.max(size.1) <= side {
        size
    } else {
        canvas_size(size, side)
    }
}

impl Oxeye {
    /// Collage or frames mode: something else than the browsed picture shows.
    pub(super) fn arranging(&self) -> bool {
        self.collage.open || self.frames.open
    }

    pub(super) fn toggle_frames(&mut self, ctx: &Ctx) {
        if self.frames.open {
            self.close_frames(ctx);
            return;
        }
        if !self.may_arrange() {
            return;
        }
        self.cancel_navigation();
        self.pause_animation();
        self.frames.open = true;
        let current = self.displayed_paths().into_iter().next();
        let current = current.or_else(|| self.selected.clone());
        // Coming back to the same picture resumes; another one starts afresh.
        if let Some(source) = current
            && self.frames.origin.as_ref() != Some(&source)
            && !self.frames.shots.iter().any(|shot| shot.source == source)
        {
            self.frames.origin = Some(source.clone());
            self.frames.shots.clear();
            self.frames.undo.clear();
            self.frames.offset = 0.;
            self.frames.select(0, false);
            self.load_frames(vec![source], ctx);
        }
        ctx.request_repaint();
    }

    pub(super) fn close_frames(&mut self, ctx: &Ctx) {
        if self.frames.saving {
            return;
        }
        self.frames.stop_loading();
        self.frames.playing = None;
        self.frames.open = false;
        self.frames.tiles = None;
        self.sync_prefetch(ctx);
        ctx.request_repaint();
    }

    /// Adds pictures after the selection, in order. An animation brings all
    /// its frames.
    pub(super) fn load_frames(&mut self, sources: Vec<SourceRef>, ctx: &Ctx) {
        if self.frames.saving || self.frames.is_loading() || sources.is_empty() {
            return;
        }
        let cancelled = Arc::new(AtomicBool::new(false));
        self.frames.loading = Some(Arc::clone(&cancelled));
        self.frames.playing = None;
        if !self.frames.shots.is_empty() {
            self.frames.remember();
            let end = self.frames.selection().end - 1;
            self.frames.select(end, false);
        }
        self.frames.insert_at = self.frames.selection().end;
        let sender = self.frames.sender.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            for source in sources {
                let loaded = load(&source, &cancelled);
                if cancelled.load(Ordering::Relaxed) {
                    break;
                }
                let _ = sender.send(Done::Loaded(Arc::clone(&cancelled), loaded));
                repaint.request_repaint();
            }
            let _ = sender.send(Done::Finished(cancelled));
            repaint.request_repaint();
        });
    }

    /// Everything in the folder that follows the selected frame's picture.
    pub(super) fn add_following_frames(&mut self, ctx: &Ctx) {
        let last = self.frames.selection().end;
        let after = last
            .checked_sub(1)
            .and_then(|index| {
                let source = &self.frames.shots[index].source;
                self.siblings.iter().position(|item| item == source)
            })
            .map_or(0, |index| index + 1);
        self.load_frames(self.siblings[after..].to_vec(), ctx);
    }

    pub(super) fn pick_frame(&mut self, ctx: &Ctx) {
        ctx.command(Command::PickOpen(PickPurpose::Frame));
    }

    /// Dropped or picked files. Archives are browsed, not dropped in.
    pub(super) fn add_frame_files(&mut self, paths: &[PathBuf], ctx: &Ctx) {
        if let Some(other) = paths.iter().find(|path| !model::supported_path(path)) {
            let message = self.text().could_not_add(&other.display().to_string());
            self.set_feedback(FeedbackKind::Error, message, ctx);
            return;
        }
        let sources = paths.iter().map(|path| SourceRef::file(path)).collect();
        self.load_frames(sources, ctx);
    }

    fn frames_ready(&self) -> bool {
        !self.frames.shots.is_empty() && !self.frames.saving && !self.frames.is_loading()
    }

    pub(super) fn select_frame(&mut self, index: usize, extend: bool, ctx: &Ctx) {
        if !self.frames.shots.is_empty() {
            self.frames.select(index, extend);
            ctx.request_repaint();
        }
    }

    pub(super) fn select_all_frames(&mut self, ctx: &Ctx) {
        self.frames.anchor = 0;
        self.select_frame(usize::MAX, true, ctx);
    }

    fn step_frame(&mut self, forward: bool, extend: bool, ctx: &Ctx) {
        let index = if forward {
            self.frames.active + 1
        } else {
            self.frames.active.saturating_sub(1)
        };
        self.select_frame(index, extend, ctx);
    }

    pub(super) fn delete_frames(&mut self, ctx: &Ctx) {
        if !self.frames_ready() {
            return;
        }
        self.frames.remember();
        let selection = self.frames.selection();
        self.frames.shots.drain(selection.clone());
        self.frames.select(selection.start, false);
        ctx.request_repaint();
    }

    /// Moves the selected frames one place.
    pub(super) fn move_frames(&mut self, later: bool, ctx: &Ctx) {
        let selection = self.frames.selection();
        let blocked = if later {
            selection.end == self.frames.shots.len()
        } else {
            selection.start == 0
        };
        if !self.frames_ready() || blocked {
            return;
        }
        self.frames.remember();
        let frames = &mut self.frames;
        if later {
            frames.shots[selection.start..=selection.end].rotate_right(1);
            frames.anchor += 1;
            frames.active += 1;
        } else {
            frames.shots[selection.start - 1..selection.end].rotate_left(1);
            frames.anchor -= 1;
            frames.active -= 1;
        }
        frames.playing = None;
        frames.reveal(frames.active);
        ctx.request_repaint();
    }

    /// Gives all selected frames the active one's delay, one step longer or
    /// shorter.
    pub(super) fn step_frame_delay(&mut self, longer: bool, ctx: &Ctx) {
        if !self.frames_ready() {
            return;
        }
        let now = self.frames.shots[self.frames.active].delay.as_millis() as u64;
        let step = match now - u64::from(!longer && now > 0) {
            0..200 => 10,
            200..1000 => 50,
            1000..5000 => 500,
            _ => 1000,
        };
        let delay = if longer {
            (now / step + 1) * step
        } else {
            now.div_ceil(step).saturating_sub(1) * step
        };
        let delay = Duration::from_millis(delay.clamp(MIN_DELAY, MAX_DELAY));
        self.frames.remember();
        let selection = self.frames.selection();
        for shot in &mut self.frames.shots[selection] {
            shot.delay = delay;
        }
        ctx.request_repaint();
    }

    pub(super) fn step_frame_size(&mut self, ctx: &Ctx) {
        // Skip choices that would not change anything.
        let before = self.frames.canvas();
        for _ in SIDES {
            self.frames.side = (self.frames.side + 1) % SIDES.len();
            if self.frames.canvas() != before {
                break;
            }
        }
        ctx.request_repaint();
    }

    pub(super) fn toggle_frame_loop(&mut self, ctx: &Ctx) {
        self.frames.loop_mode = match self.frames.loop_mode {
            LoopMode::Infinite => LoopMode::Once,
            _ => LoopMode::Infinite,
        };
        ctx.request_repaint();
    }

    pub(super) fn undo_frames(&mut self, ctx: &Ctx) {
        if self.frames.saving || self.frames.is_loading() {
            return;
        }
        if let Some((shots, anchor, active)) = self.frames.undo.pop() {
            self.frames.shots = shots;
            self.frames.playing = None;
            (self.frames.anchor, self.frames.active) = (anchor, active);
            self.frames.reveal(active);
            ctx.request_repaint();
        }
    }

    /// Plays the selection, or everything when only one frame is selected.
    pub(super) fn toggle_frame_playback(&mut self, ctx: &Ctx) {
        if self.frames.playing.take().is_none() && self.frames.shots.len() > 1 {
            let range = self.played_frames();
            let start = if range.contains(&self.frames.active) && range.end - 1 > self.frames.active
            {
                self.frames.active
            } else {
                range.start
            };
            let delay = self.frames.shots[start].delay;
            self.frames.playing = Some((start, Instant::now() + delay));
        }
        ctx.request_repaint();
    }

    fn played_frames(&self) -> Range<usize> {
        let selection = self.frames.selection();
        if selection.len() > 1 {
            selection
        } else {
            0..self.frames.shots.len()
        }
    }

    pub(super) fn frames_key(
        &mut self,
        key: Key,
        modifiers: Modifiers,
        repeat: bool,
        ctx: &Ctx,
    ) -> bool {
        if modifiers.command && !modifiers.alt {
            match key {
                Key::W | Key::Q => self.request_close(ctx),
                Key::A => self.select_all_frames(ctx),
                Key::S if !repeat => self.save_frames(ctx),
                Key::O if !repeat => self.pick_frame(ctx),
                Key::Z => self.undo_frames(ctx),
                Key::ArrowLeft => self.move_frames(false, ctx),
                Key::ArrowRight => self.move_frames(true, ctx),
                Key::Backspace => self.delete_frames(ctx),
                _ => return false,
            }
            return true;
        }
        if modifiers.command || modifiers.alt {
            return false;
        }
        let extend = modifiers.shift;
        match key {
            Key::Escape if self.frames.is_playing() => self.toggle_frame_playback(ctx),
            Key::Escape => self.close_frames(ctx),
            Key::A if !repeat => self.close_frames(ctx),
            Key::ArrowLeft | Key::ArrowUp => self.step_frame(false, extend, ctx),
            Key::ArrowRight | Key::ArrowDown => self.step_frame(true, extend, ctx),
            Key::Home => self.select_frame(0, extend, ctx),
            Key::End => self.select_frame(usize::MAX, extend, ctx),
            Key::Delete | Key::Backspace => self.delete_frames(ctx),
            Key::Space | Key::P if !repeat => self.toggle_frame_playback(ctx),
            Key::Plus | Key::Equals => self.step_frame_delay(true, ctx),
            Key::Minus => self.step_frame_delay(false, ctx),
            _ => return false,
        }
        true
    }

    pub(super) fn set_frame_row_width(&mut self, width: f32) {
        if (self.frames.width - width).abs() > 0.5 {
            self.frames.width = width;
            self.frames.reveal(self.frames.active);
        }
    }

    pub(super) fn scroll_frames(&mut self, by: f32, ctx: &Ctx) {
        let frames = &mut self.frames;
        frames.offset = clamp_offset(frames.offset + by, frames.shots.len(), frames.width);
        ctx.request_repaint();
    }

    pub(super) fn press_frame(&mut self, x: f32, extend: bool, ctx: &Ctx) {
        if let Some(index) = cell_at(self.frames.offset, x, self.frames.shots.len()) {
            self.select_frame(index, extend, ctx);
        }
    }

    /// Where the output is drawn, and window points per output pixel.
    pub(super) fn frames_view(&self) -> Option<(Rect, f32)> {
        let (width, height) = self.frames.canvas();
        if width == 0 {
            return None;
        }
        let (width, height) = (width as f32, height as f32);
        let available = self.viewport.size();
        let scale = ((available.x - 32.) / width)
            .min((available.y - 32.) / height)
            .clamp(0.001, 1.);
        let size = vec2(width * scale, height * scale);
        let view = Rect::from_center_size(self.viewport.center(), size);
        Some((view, scale))
    }

    /// The shown frame, cut into tiles.
    pub(super) fn frame_tiles(&mut self) -> Option<Arc<TiledFrame>> {
        let pixels = &self.frames.shots.get(self.frames.shown())?.pixels;
        if let Some((cut, tiles)) = &self.frames.tiles
            && Arc::ptr_eq(cut, pixels)
        {
            return Some(Arc::clone(tiles));
        }
        // On the window's own thread: at these sizes it takes a few
        // milliseconds, less than handing it over would delay the frame.
        let never = AtomicBool::new(false);
        let tiles = Arc::new(prepare_tiles(pixels, self.tile_cap(), &never).ok()?);
        self.frames.tiles = Some((Arc::clone(pixels), Arc::clone(&tiles)));
        Some(tiles)
    }

    pub(super) fn save_frames(&mut self, ctx: &Ctx) {
        if !self.frames_ready() || self.close_state.requested {
            return;
        }
        let source = &self.frames.shots[0].source;
        let name = source.display_name();
        let stem = Path::new(&name).file_stem().unwrap_or_default();
        ctx.command(Command::PickSave {
            directory: source
                .path()
                .parent()
                .map_or_else(PathBuf::new, Path::to_path_buf),
            name: format!("{}-frames.gif", stem.to_string_lossy()),
        });
    }

    pub(super) fn save_frames_to(&mut self, path: PathBuf, ctx: &Ctx) {
        if !self.frames_ready() || self.close_state.requested {
            return;
        }
        let refused = if export::format_for_path(&path) != Some(export::ExportFormat::Gif) {
            Some(self.text().frames_only_gif)
        } else if self
            .frames
            .shots
            .iter()
            .any(|shot| same_save_target(&path, shot.source.path()))
        {
            Some(self.text().frames_target_is_source)
        } else {
            None
        };
        if let Some(message) = refused {
            self.set_feedback(FeedbackKind::Error, message.to_owned(), ctx);
            return;
        }
        self.frames.saving = true;
        self.frames.playing = None;
        let shots = self.frames.shots.clone();
        let canvas = self.frames.canvas();
        let loop_mode = self.frames.loop_mode;
        let sender = self.frames.sender.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let result =
                export::atomic_write_with(&path, |file| write_gif(file, &shots, canvas, loop_mode));
            let _ = sender.send(Done::Saved(path, result.map_err(|error| error.to_string())));
            repaint.request_repaint();
        });
        let message = self.text().saving_image.to_owned();
        self.set_feedback(FeedbackKind::Progress, message, ctx);
    }

    pub(super) fn poll_frames(&mut self, ctx: &Ctx) {
        while let Ok(done) = self.frames.receiver.try_recv() {
            // Whatever a stopped load still delivers is dropped.
            let current = |run: &Arc<AtomicBool>, app: &Self| {
                let loading = app.frames.loading.as_ref();
                loading.is_some_and(|loading| Arc::ptr_eq(loading, run))
            };
            match done {
                Done::Loaded(run, loaded) if current(&run, self) => self.add_shots(loaded, ctx),
                Done::Finished(run) if current(&run, self) => {
                    self.frames.loading = None;
                    ctx.request_repaint();
                }
                Done::Loaded(..) | Done::Finished(_) => {}
                Done::Saved(path, result) => {
                    self.frames.saving = false;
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
        self.advance_playback(Instant::now(), ctx);
    }

    fn add_shots(&mut self, loaded: Loaded, ctx: &Ctx) {
        let (added, loop_mode) = match loaded {
            Ok(loaded) => loaded,
            Err(error) => {
                let message = self.text().could_not_add(&error);
                self.set_feedback(FeedbackKind::Error, message, ctx);
                return;
            }
        };
        while self.frames.held_bytes(&added) > MAX_BYTES && !self.frames.undo.is_empty() {
            self.frames.undo.remove(0);
        }
        if self.frames.held_bytes(&added) > MAX_BYTES
            || self.frames.shots.len() + added.len() > MAX_FRAMES
        {
            self.frames.stop_loading();
            let message = self.text().frames_too_many.to_owned();
            self.set_feedback(FeedbackKind::Error, message, ctx);
            return;
        }
        let frames = &mut self.frames;
        if frames.shots.is_empty() {
            // An animation keeps its size and looping, pictures get a sensible
            // size for a GIF.
            frames.side = if loop_mode.is_some() { 3 } else { 1 };
            frames.loop_mode = loop_mode.unwrap_or(LoopMode::Infinite);
            frames.shots = added;
            frames.insert_at = frames.shots.len();
            frames.select(0, false);
        } else {
            let (at, count) = (frames.insert_at, added.len());
            let following = frames.selection() == (at - 1..at);
            frames.shots.splice(at..at, added);
            frames.insert_at = at + count;
            if following {
                frames.select(at + count - 1, false);
            } else {
                // Someone selected other frames meanwhile; those stay selected.
                for index in [&mut frames.anchor, &mut frames.active] {
                    if *index >= at {
                        *index += count;
                    }
                }
            }
        }
        ctx.request_repaint();
    }

    fn advance_playback(&mut self, now: Instant, ctx: &Ctx) {
        let range = self.played_frames();
        let Some((frame, due)) = &mut self.frames.playing else {
            return;
        };
        if now >= *due {
            *frame = if range.contains(&(*frame + 1)) {
                *frame + 1
            } else {
                range.start
            };
            let delay = self.frames.shots[*frame].delay;
            // Never hurry to catch up after a stall.
            *due = (*due + delay).max(now);
            let frame = *frame;
            self.frames.reveal(frame);
        }
        if let Some((_, due)) = self.frames.playing {
            ctx.request_repaint_after(due.saturating_duration_since(now));
        }
    }

    pub(super) fn frames_status(&self) -> String {
        let text = self.text();
        let frames = &self.frames;
        let Some(shot) = frames.shots.get(frames.shown()) else {
            return if frames.is_loading() {
                text.reading_file.to_owned()
            } else {
                text.frames_empty.to_owned()
            };
        };
        let (width, height) = frames.canvas();
        let total: Duration = frames.shots.iter().map(|shot| shot.delay).sum();
        format!(
            "{} · {} / {} · {:.2} s / {:.2} s · {}",
            text.dimensions(width, height),
            frames.shown() + 1,
            frames.shots.len(),
            shot.delay.as_secs_f32(),
            total.as_secs_f32(),
            source_label(&shot.source),
        )
    }
}

fn load(source: &SourceRef, cancelled: &AtomicBool) -> Loaded {
    let media = model::load_media_for_source(source, cancelled, DecodePurpose::Animated)?;
    let animated = media.frames.len() > 1;
    let shots = media.frames.into_iter().map(|frame| {
        let mut pixels = frame.pixels;
        let (width, height) = pixels.dimensions();
        if !animated {
            if width.max(height) > STILL_SIDE {
                let (width, height) = canvas_size((width, height), STILL_SIDE);
                pixels = Arc::new(imageops::thumbnail(&*pixels, width, height));
            }
            media
                .metadata
                .convert(Arc::<RgbaImage>::make_mut(&mut pixels));
        }
        let (width, height) = limited(pixels.dimensions(), THUMB_SIDE);
        Shot {
            source: source.clone(),
            thumb: Arc::new(imageops::thumbnail(&*pixels, width, height)),
            pixels,
            delay: if animated { frame.delay } else { STILL_DELAY },
        }
    });
    Ok((shots.collect(), animated.then_some(media.loop_mode)))
}

/// Frames of another shape are shown whole, with transparent edges.
fn write_gif(
    file: impl Write,
    shots: &[Shot],
    canvas: (u32, u32),
    loop_mode: LoopMode,
) -> Result<(), export::ExportError> {
    let whole: Vec<_> = shots.iter().map(|shot| shot.pixels.as_ref()).collect();
    let untouched = whole.iter().all(|pixels| pixels.dimensions() == canvas);
    let palette = untouched.then_some(whole.as_slice());
    gif_export::encode(file, shots.len(), loop_mode, palette, |index| {
        let shot = &shots[index];
        Ok((on_canvas(&shot.pixels, canvas), shot.delay))
    })
}

fn on_canvas(pixels: &RgbaImage, canvas: (u32, u32)) -> RgbaImage {
    let (width, height) = pixels.dimensions();
    if (width, height) == canvas {
        return pixels.clone();
    }
    let scale =
        (f64::from(canvas.0) / f64::from(width)).min(f64::from(canvas.1) / f64::from(height));
    let fitted =
        |length: u32, limit: u32| ((f64::from(length) * scale).round() as u32).clamp(1, limit);
    let (width, height) = (fitted(width, canvas.0), fitted(height, canvas.1));
    let small = imageops::resize(pixels, width, height, imageops::FilterType::CatmullRom);
    let mut out = RgbaImage::new(canvas.0, canvas.1);
    let (left, top) = ((canvas.0 - width) / 2, (canvas.1 - height) / 2);
    imageops::replace(&mut out, &small, i64::from(left), i64::from(top));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{png_of, test_app, wait_until, write_test_gif};

    fn settle(app: &mut Oxeye, ctx: &Ctx) {
        wait_until(|| {
            app.poll_frames(ctx);
            !app.frames.is_loading() && !app.frames.saving
        });
    }

    /// Three pictures, the last one upright; frames are told apart by red.
    fn folder() -> (tempfile::TempDir, Vec<PathBuf>) {
        let directory = tempfile::tempdir().unwrap();
        let paths = [(10, 40, 20), (90, 40, 20), (200, 20, 40)]
            .into_iter()
            .map(|(color, width, height)| {
                let path = directory.path().join(format!("{color:03}.png"));
                std::fs::write(&path, png_of(width, height, color)).unwrap();
                path
            })
            .collect();
        (directory, paths)
    }

    fn reds(app: &Oxeye) -> Vec<u8> {
        let pixel = |shot: &Shot| shot.pixels.get_pixel(0, 0).0[0];
        app.frames.shots.iter().map(pixel).collect()
    }

    fn press(app: &mut Oxeye, key: Key, command: bool, shift: bool, ctx: &Ctx) {
        let modifiers = Modifiers {
            command,
            shift,
            alt: false,
        };
        app.key_pressed(key, modifiers, false, ctx);
    }

    #[test]
    fn pictures_become_a_gif_and_the_sources_are_refused_as_targets() {
        let ctx = Ctx::default();
        let (directory, paths) = folder();
        let mut app = test_app();
        app.open_path(paths[0].clone(), &ctx);
        press(&mut app, Key::A, false, false, &ctx);
        assert!(app.editing(), "viewer shortcuts are off");
        settle(&mut app, &ctx);
        app.add_following_frames(&ctx);
        settle(&mut app, &ctx);
        assert_eq!(reds(&app), [10, 90, 200]);

        app.save_as_picked(directory.path().join("out.png"), &ctx);
        assert!(!app.frames.saving, "only GIF");
        let target = directory.path().join("out.gif");
        app.save_as_picked(target.clone(), &ctx);
        assert!(app.frames.saving);
        app.request_close(&ctx);
        assert!(!app.close_state.requested, "closing waits for the file");
        settle(&mut app, &ctx);
        let commands = ctx.take_commands();
        let closes = |command: &Command| matches!(command, Command::Close);
        assert!(commands.iter().any(closes));

        let never = AtomicBool::new(false);
        let saved = model::load_media_for_source(
            &SourceRef::file(&target),
            &never,
            DecodePurpose::Animated,
        )
        .unwrap();
        assert_eq!(saved.loop_mode, LoopMode::Infinite);
        assert!(saved.frames.iter().all(|frame| frame.delay == STILL_DELAY));
        let pixel = |frame: usize, x| saved.frames[frame].pixels.get_pixel(x, 10).0;
        assert_eq!((pixel(0, 0)[0], pixel(1, 39)[0]), (10, 90));
        // The upright picture is shown whole between transparent edges.
        assert_eq!((pixel(2, 0)[3], pixel(2, 20)[0]), (0, 200));
    }

    #[test]
    fn frames_are_selected_moved_retimed_deleted_and_undone() {
        let ctx = Ctx::default();
        let (_directory, paths) = folder();
        let mut app = test_app();
        app.open_path(paths[0].clone(), &ctx);
        app.toggle_frames(&ctx);
        settle(&mut app, &ctx);
        app.add_following_frames(&ctx);
        settle(&mut app, &ctx);

        press(&mut app, Key::ArrowLeft, false, true, &ctx);
        assert_eq!(app.frames.selection(), 1..3);
        press(&mut app, Key::ArrowLeft, true, false, &ctx);
        assert_eq!(reds(&app), [90, 200, 10]);
        assert_eq!(app.frames.selection(), 0..2, "the selection moves along");
        press(&mut app, Key::ArrowLeft, true, false, &ctx);
        assert_eq!(reds(&app), [90, 200, 10], "already first");

        press(&mut app, Key::Minus, false, false, &ctx);
        let delays = |app: &Oxeye| -> Vec<_> {
            let shots = app.frames.shots.iter();
            shots.map(|shot| shot.delay.as_millis()).collect()
        };
        assert_eq!(delays(&app), [450, 450, 500]);
        press(&mut app, Key::Delete, false, false, &ctx);
        assert_eq!(reds(&app), [10]);
        for _ in 0..3 {
            press(&mut app, Key::Z, true, false, &ctx);
        }
        assert_eq!(
            (reds(&app), delays(&app)),
            (vec![10, 90, 200], vec![500; 3])
        );

        press(&mut app, Key::A, true, false, &ctx);
        press(&mut app, Key::Delete, false, false, &ctx);
        assert_eq!(
            (app.frames.canvas(), app.frames.selection()),
            ((0, 0), 0..0)
        );
        press(&mut app, Key::Delete, false, false, &ctx);
        press(&mut app, Key::Space, false, false, &ctx);
        assert!(app.frame_tiles().is_none() && !app.frames.is_playing());
        press(&mut app, Key::Escape, false, false, &ctx);
        assert!(!app.editing());
    }

    #[test]
    fn pictures_arrive_in_order_and_deleting_the_first_keeps_the_session() {
        let ctx = Ctx::default();
        let (_directory, paths) = folder();
        let mut app = test_app();
        app.open_path(paths[0].clone(), &ctx);
        app.toggle_frames(&ctx);
        settle(&mut app, &ctx);
        // By hand, to select something between two arrivals.
        app.frames.loading = Some(Arc::new(AtomicBool::new(false)));
        app.frames.insert_at = 1;
        let never = AtomicBool::new(false);
        app.add_shots(load(&SourceRef::file(&paths[1]), &never), &ctx);
        app.select_frame(0, false, &ctx);
        app.add_shots(load(&SourceRef::file(&paths[2]), &never), &ctx);
        app.frames.loading = None;
        assert_eq!((reds(&app), app.frames.active), (vec![10, 90, 200], 0));

        app.delete_frames(&ctx);
        let held = app.frames.held_bytes(&[]);
        assert_eq!(held, 3 * 40 * 20 * 4, "undo still holds the deleted one");
        app.toggle_frames(&ctx);
        app.toggle_frames(&ctx);
        assert_eq!(reds(&app), [90, 200]);
        assert!(app.frames.can_undo());
    }

    #[test]
    fn a_gif_opens_as_frames_and_playback_stays_in_the_selection() {
        let ctx = Ctx::default();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("a.gif");
        write_test_gif(&path);
        let mut app = test_app();
        app.open_path(path.clone(), &ctx);
        app.toggle_frames(&ctx);
        settle(&mut app, &ctx);
        let count = app.frames.shots.len();
        assert!(count > 1);
        app.save_as_picked(path, &ctx);
        assert!(!app.frames.saving, "never over the source");

        app.toggle_frame_playback(&ctx);
        let later = Instant::now() + Duration::from_secs(5);
        app.advance_playback(later, &ctx);
        assert_eq!(app.frames.shown(), 1);
        for _ in 1..count {
            app.advance_playback(later + Duration::from_secs(5), &ctx);
        }
        assert_eq!(app.frames.active, 0, "playing does not select");
        app.delete_frames(&ctx);
        assert_eq!(app.frames.shots.len(), count - 1);
        assert!(!app.frames.is_playing());

        app.toggle_frames(&ctx);
        app.toggle_frames(&ctx);
        assert_eq!(app.frames.shots.len(), count - 1, "reopening resumes");
    }
}
