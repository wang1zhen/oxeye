//! Oxeye's application core: everything the viewer decides, with no window.
//!
//! The GPUI shell in `main.rs` calls [`Oxeye::logic`] once per output frame,
//! forwards input, and paints from this state. Work that needs a window is
//! queued on [`Ctx`], so the whole state machine runs in plain unit tests.

use std::{
    collections::{BTreeMap, HashMap},
    io::Write,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    time::{Duration, Instant},
};

use image::RgbaImage;

use crate::{
    comic::{ComicLayout, comic_layout},
    edit, export, gif_export,
    host::{Command, Ctx, Cursor, Key, Modifiers, PickPurpose, Pos2, Rect, Vec2, vec2},
    metadata,
    model::{
        self, DecodePurpose,
        source::{SourceRef, archive_is_current, catalog_for},
    },
    navigation::{FixedLayout, Navigation, PageLayout},
    preload::{CacheStats, ForegroundToken, Prefetcher},
    progress::{PageOverride, ProgressStore},
    settings::{
        self, AppSettings, ComicArrowDirection, FolderOrder, Language, ReadingMode,
        resolve_language,
    },
    spread_playback::{PageTiming, SpreadPlayback},
    thumb_ui::{CELL_WIDTH, cell_at, clamp_offset, request_range, reveal_offset, visible_range},
    thumbnails::Thumbnails,
    ui_state::{
        Feedback, FeedbackKind, NavigationFlow, NavigationTicket, horizontal_navigation,
        restore_defaults,
    },
    ui_text,
    viewer::{self, Playback, TiledFrame, prepare_tiles, spread_layout},
};

/// Every GPU this runs on allocates 2048-pixel textures, and tiles this size
/// keep the number of quads for a large image low.
const TILE_SIDE: u32 = 2048;
/// Pointer travel below this is still a click.
const DRAG_SLOP: f32 = 2.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Previous,
    Next,
    JumpFiles(isize),
    Pan { vertical: bool, forward: bool },
    ZoomIn,
    ZoomOut,
    Fit,
    Actual,
    RotateLeft,
    RotateRight,
    Playback,
    Fullscreen,
    Escape,
    Open,
    Copy,
    First,
    Last,
    Close,
    Settings,
    ToggleMode,
    WideToggle,
    Edit,
    Collage,
    Frames,
    Rename,
    Trash,
    UndoEdit,
    FlipHorizontal,
    FlipVertical,
    SaveOverwrite,
    SaveAs,
    CropApply,
    CropCancel,
    EditExit,
}

/// Maps one key press to one viewer action. Keeping this pure makes key order
/// testable without a window.
fn key_action(key: Key, modifiers: Modifiers) -> Option<Action> {
    if modifiers.command && !modifiers.alt {
        return match key {
            Key::S if modifiers.shift => Some(Action::SaveAs),
            Key::S => Some(Action::SaveOverwrite),
            Key::Z => Some(Action::UndoEdit),
            Key::O => Some(Action::Open),
            Key::C => Some(Action::Copy),
            Key::W | Key::Q => Some(Action::Close),
            Key::R => Some(Action::RotateRight),
            Key::L => Some(Action::RotateLeft),
            Key::Comma => Some(Action::Settings),
            // What the Finder uses.
            Key::Backspace => Some(Action::Trash),
            Key::Plus | Key::Equals => Some(Action::ZoomIn),
            Key::Minus => Some(Action::ZoomOut),
            _ => None,
        };
    }
    if modifiers.command || modifiers.alt {
        return (modifiers.alt && key == Key::Enter).then_some(Action::Fullscreen);
    }
    match key {
        Key::PageDown => Some(Action::Next),
        Key::PageUp => Some(Action::Previous),
        Key::ArrowLeft => Some(Action::Pan {
            vertical: false,
            forward: false,
        }),
        Key::ArrowRight => Some(Action::Pan {
            vertical: false,
            forward: true,
        }),
        Key::ArrowUp => Some(Action::JumpFiles(-10)),
        Key::ArrowDown => Some(Action::JumpFiles(10)),
        Key::Space => Some(Action::Pan {
            vertical: true,
            forward: true,
        }),
        Key::Home => Some(Action::First),
        Key::End => Some(Action::Last),
        Key::Escape => Some(Action::Escape),
        Key::F2 => Some(Action::Rename),
        Key::Delete => Some(Action::Trash),
        Key::F11 => Some(Action::Fullscreen),
        Key::Plus | Key::Equals => Some(Action::ZoomIn),
        Key::Minus => Some(Action::ZoomOut),
        Key::Num1 | Key::Num9 => Some(Action::Fit),
        Key::Num0 => Some(Action::Actual),
        Key::P => Some(Action::Playback),
        Key::M if !modifiers.shift => Some(Action::ToggleMode),
        Key::W if !modifiers.shift => Some(Action::WideToggle),
        Key::C if !modifiers.shift => Some(Action::Edit),
        Key::G if !modifiers.shift => Some(Action::Collage),
        Key::A if !modifiers.shift => Some(Action::Frames),
        Key::X if !modifiers.shift => Some(Action::FlipHorizontal),
        Key::Y if !modifiers.shift => Some(Action::FlipVertical),
        Key::Enter => Some(Action::CropApply),
        _ => None,
    }
}

fn action_allows_repeat(action: Action) -> bool {
    !matches!(
        action,
        Action::ToggleMode
            | Action::WideToggle
            | Action::Edit
            | Action::Collage
            | Action::Frames
            | Action::Rename
            | Action::Trash
            | Action::UndoEdit
            | Action::FlipHorizontal
            | Action::FlipVertical
            | Action::SaveOverwrite
            | Action::SaveAs
            | Action::CropApply
            | Action::CropCancel
            | Action::EditExit
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SettingsKey {
    Next,
    Previous,
    Decrease,
    Increase,
    Activate,
    Cancel,
    CloseWindow,
}

fn settings_key_action(key: Key, modifiers: Modifiers) -> Option<SettingsKey> {
    if modifiers.command && matches!(key, Key::W | Key::Q) {
        return Some(SettingsKey::CloseWindow);
    }
    if modifiers.command || modifiers.alt {
        return None;
    }
    match key {
        Key::Tab if modifiers.shift => Some(SettingsKey::Previous),
        Key::Tab => Some(SettingsKey::Next),
        Key::ArrowLeft | Key::ArrowDown | Key::Minus => Some(SettingsKey::Decrease),
        Key::ArrowRight | Key::ArrowUp | Key::Plus | Key::Equals => Some(SettingsKey::Increase),
        Key::Enter | Key::Space => Some(SettingsKey::Activate),
        Key::Escape => Some(SettingsKey::Cancel),
        _ => None,
    }
}

const CONFIRM_QUALITY: usize = 0;
const CONFIRM_CANCEL: usize = 1;
const CONFIRM_REPLACE: usize = 2;
const CONFIRM_COUNT: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfirmKey {
    /// Tab order; true moves backwards.
    Move(bool),
    Step(bool),
    Activate,
    Cancel,
}

/// Keys of the save confirmation. Enter is absent on purpose, with or without
/// modifiers: a destructive write needs the button, or Space on it after Tab.
fn confirm_key_action(key: Key, modifiers: Modifiers) -> Option<ConfirmKey> {
    if modifiers.command || modifiers.alt {
        return None;
    }
    match key {
        Key::Tab => Some(ConfirmKey::Move(modifiers.shift)),
        Key::ArrowLeft | Key::ArrowDown => Some(ConfirmKey::Step(false)),
        Key::ArrowRight | Key::ArrowUp => Some(ConfirmKey::Step(true)),
        Key::Space => Some(ConfirmKey::Activate),
        Key::Escape => Some(ConfirmKey::Cancel),
        _ => None,
    }
}

const SETTING_BEFORE: usize = 0;
const SETTING_AFTER: usize = 1;
const SETTING_MEMORY: usize = 2;
const SETTING_PREVIEWS: usize = 3;
const SETTING_READING: usize = 4;
const SETTING_AUTO_WIDE: usize = 5;
const SETTING_ARROW: usize = 6;
const SETTING_DETAILS: usize = 7;
const SETTING_ORDER: usize = 8;
const SETTING_LANGUAGE: usize = 9;
const SETTING_RESTORE: usize = 10;
const SETTING_CANCEL: usize = 11;
const SETTING_APPLY: usize = 12;
const SETTING_COUNT: usize = 13;

/// Reading progress is small; one write after the page settles is enough.
const PROGRESS_SAVE_DELAY: Duration = Duration::from_millis(500);

fn next_settings_control(current: usize, backwards: bool) -> usize {
    (current + if backwards { SETTING_COUNT - 1 } else { 1 }) % SETTING_COUNT
}

fn step_value(value: u64, increase: bool, step: u64, maximum: u64) -> u64 {
    if increase {
        value.saturating_add(step).min(maximum)
    } else {
        value.saturating_sub(step)
    }
}

fn pause_controllers(
    playback: &mut Option<Playback>,
    spread: &mut Option<SpreadPlayback>,
    mode: ReadingMode,
    now: Duration,
) {
    if mode == ReadingMode::Book {
        if let Some(spread) = spread {
            spread.pause(now);
        }
    } else if let Some(playback) = playback {
        playback.pause(now);
    }
}

fn animation_available(
    mode: ReadingMode,
    spread_present: bool,
    frame_counts: impl IntoIterator<Item = usize>,
) -> bool {
    let mut frame_counts = frame_counts.into_iter();
    match mode {
        ReadingMode::Book => spread_present && frame_counts.any(|count| count > 1),
        ReadingMode::Single => frame_counts.next().is_some_and(|count| count > 1),
    }
}

fn animation_changes(targets: &[usize], committed: &[usize]) -> Vec<(usize, usize)> {
    targets
        .iter()
        .enumerate()
        .filter(|(page, target)| committed.get(*page).copied() != Some(**target))
        .map(|(page, target)| (page, *target))
        .collect()
}

fn animation_frame_is_current(prepared: usize, target: usize, committed: usize) -> bool {
    prepared == target && target != committed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum GroupPlaybackAction {
    Pause,
    Resume,
    Restart,
}

fn group_playback_action(any_playing: bool, all_finished: bool) -> GroupPlaybackAction {
    if any_playing {
        GroupPlaybackAction::Pause
    } else if all_finished {
        GroupPlaybackAction::Restart
    } else {
        GroupPlaybackAction::Resume
    }
}

fn spread_any_playing(spread: &Option<SpreadPlayback>, now: Duration) -> bool {
    spread
        .as_ref()
        .is_some_and(|spread| spread.any_playing(now))
}

fn page_timing(media: &model::LoadedMedia) -> Option<PageTiming> {
    (media.frames.len() > 1).then(|| PageTiming {
        frame_count: media.frames.len(),
        delays: media.frames.iter().map(|frame| frame.delay).collect(),
        loop_mode: media.loop_mode,
    })
}

fn thumbnail_poll_delay(stable_polls: u8, missing_visible: bool) -> Option<Duration> {
    if stable_polls < 2 {
        Some(Duration::from_millis(250))
    } else if missing_visible {
        Some(Duration::from_secs(1))
    } else {
        None
    }
}

fn toggled_reading_mode(mode: ReadingMode) -> ReadingMode {
    if mode == ReadingMode::Single {
        ReadingMode::Book
    } else {
        ReadingMode::Single
    }
}

fn cycled_language(language: Language) -> Language {
    match language {
        Language::Automatic => Language::English,
        Language::English => Language::SimplifiedChinese,
        Language::SimplifiedChinese => Language::Japanese,
        Language::Japanese => Language::Automatic,
    }
}

fn cycled_order(order: FolderOrder) -> FolderOrder {
    match order {
        FolderOrder::Name => FolderOrder::Newest,
        FolderOrder::Newest => FolderOrder::Oldest,
        FolderOrder::Oldest => FolderOrder::Largest,
        FolderOrder::Largest => FolderOrder::Smallest,
        FolderOrder::Smallest => FolderOrder::Name,
    }
}

fn toggled_arrow_direction(direction: ComicArrowDirection) -> ComicArrowDirection {
    if direction == ComicArrowDirection::RightNext {
        ComicArrowDirection::LeftNext
    } else {
        ComicArrowDirection::RightNext
    }
}

fn step_draft_setting(control: usize, increase: bool, draft: &mut AppSettings) {
    match control {
        SETTING_BEFORE => {
            draft.prefetch.before =
                step_value(draft.prefetch.before as u64, increase, 1, 50) as usize
        }
        SETTING_AFTER => {
            draft.prefetch.after = step_value(draft.prefetch.after as u64, increase, 1, 50) as usize
        }
        SETTING_MEMORY => {
            draft.prefetch.memory_mib = step_value(draft.prefetch.memory_mib, increase, 64, 2048)
        }
        SETTING_PREVIEWS => draft.thumbnails_visible = !draft.thumbnails_visible,
        SETTING_READING => draft.reading_mode = toggled_reading_mode(draft.reading_mode),
        SETTING_AUTO_WIDE => draft.auto_wide = !draft.auto_wide,
        SETTING_ARROW => {
            draft.comic_arrow_direction = toggled_arrow_direction(draft.comic_arrow_direction)
        }
        SETTING_DETAILS => draft.keep_details = !draft.keep_details,
        SETTING_ORDER => draft.folder_order = cycled_order(draft.folder_order),
        SETTING_LANGUAGE => draft.language = cycled_language(draft.language),
        _ => {}
    }
}

fn reading_mode_changed(active: &AppSettings, draft: &AppSettings) -> bool {
    active.reading_mode != draft.reading_mode
}

/// Keep the file the user last chose when switching layouts, not just the
/// spread anchor that Book navigation stores as `selected`.
fn mode_target(
    current_file: &Option<SourceRef>,
    selected: &Option<SourceRef>,
    displayed: &Option<SourceRef>,
) -> Option<SourceRef> {
    current_file
        .clone()
        .or_else(|| selected.clone())
        .or_else(|| displayed.clone())
}

fn source_index(selected: Option<&SourceRef>, siblings: &[SourceRef]) -> Option<usize> {
    let selected = selected?;
    siblings.iter().position(|source| source == selected)
}

/// Progress stores archive member indices; layouts use sorted catalogue
/// positions. Saving an override must translate back the same way.
fn translate_overrides(
    overrides: BTreeMap<usize, PageOverride>,
    siblings: &[SourceRef],
) -> BTreeMap<usize, PageOverride> {
    overrides
        .into_iter()
        .filter_map(|(member, mode)| {
            let position = siblings.iter().position(
                |source| matches!(source, SourceRef::Archive { index, .. } if *index == member),
            )?;
            Some((position, mode))
        })
        .collect()
}

fn source_label(source: &SourceRef) -> String {
    if let Some(archive) = source.archive_root() {
        format!(
            "{} / {}",
            archive
                .file_name()
                .unwrap_or(archive.as_os_str())
                .to_string_lossy(),
            source.display_name()
        )
    } else {
        source.display_name()
    }
}

/// A commit or navigation step must cross a later completed output frame.
fn frame_advanced(painted_frame: u64, current_frame: u64) -> bool {
    current_frame > painted_frame
}

fn fit_scale(image: (u32, u32), viewport: Vec2, dpi: f32) -> f32 {
    ((viewport.x - 48.).max(1.) / image.0.max(1) as f32)
        .min((viewport.y - 48.).max(1.) / image.1.max(1) as f32)
        .min(actual_scale(dpi))
}

fn actual_scale(dpi: f32) -> f32 {
    1. / dpi
}

fn zoom_scale(current: f32, factor: f32, dpi: f32) -> f32 {
    (current * factor).clamp(0.005 / dpi, 32. / dpi)
}

fn anchored_pan(pan: [f32; 2], anchor: [f32; 2], ratio: f32) -> [f32; 2] {
    [
        anchor[0] - (anchor[0] - pan[0]) * ratio,
        anchor[1] - (anchor[1] - pan[1]) * ratio,
    ]
}

fn arrow_pan(pan: f32, image_extent: f32, viewport_extent: f32, forward: bool) -> Option<f32> {
    let overflow = (image_extent - viewport_extent) / 2.;
    (overflow > 0.5).then(|| (pan + if forward { -80. } else { 80. }).clamp(-overflow, overflow))
}

fn adjacent_index(current: usize, length: usize, next: bool) -> Option<usize> {
    let index = if next {
        current.checked_add(1)?
    } else {
        current.checked_sub(1)?
    };
    (index < length).then_some(index)
}

/// Explicit opens and drops discard the FIFO rather than reusing old targets.
fn reset_navigation(flow: &mut NavigationFlow, paths: &mut Vec<SourceRef>) {
    flow.clear();
    paths.clear();
}

#[derive(Clone, Copy)]
enum Zoom {
    Fit,
    Actual,
    Manual(f32),
}

enum Work {
    Load(
        SourceRef,
        Prefetcher,
        ForegroundToken,
        u32,
        ReadingMode,
        FolderOrder,
        Vec<usize>,
        Language,
        u8,
    ),
    Spread {
        media: Vec<Arc<model::LoadedMedia>>,
        frames: Vec<usize>,
        turns: u8,
        cap: u32,
    },
    AnimateSpread {
        generation: u64,
        pages: Vec<AnimatePage>,
        turns: u8,
        cap: u32,
    },
    Frame {
        media: Arc<model::LoadedMedia>,
        frame: usize,
        turns: u8,
        cap: u32,
    },
}

struct Completion {
    revision: u64,
    result: WorkResult,
}

struct WorkResult {
    selection: Option<(SourceRef, Result<Vec<SourceRef>, String>)>,
    image: Result<Prepared, String>,
    animation: Option<Result<SpreadUpdate, String>>,
}

struct AnimatePage {
    page: usize,
    media: Arc<model::LoadedMedia>,
    frame: usize,
}

struct SpreadUpdate {
    generation: u64,
    turns: u8,
    pages: Vec<SpreadPageUpdate>,
}

struct SpreadPageUpdate {
    page: usize,
    frame: usize,
    tiled: Arc<TiledFrame>,
}

#[derive(Clone, Copy, Default)]
struct Rotation {
    requested: u8,
    displayed: u8,
}

impl Rotation {
    fn request(&mut self, clockwise: bool) -> u8 {
        self.requested = (self.requested + if clockwise { 1 } else { 3 }) % 4;
        self.requested
    }

    fn cancel(&mut self) {
        self.requested = self.displayed;
    }

    fn commit(&mut self, turns: u8) {
        self.displayed = turns;
        self.requested = turns;
    }
}

/// Confirmation before a destructive write; Enter never confirms, only the button does.
struct SaveConfirm {
    path: PathBuf,
    format: export::ExportFormat,
    /// True = replace the frozen edit source; false = Save As copy.
    overwrite: bool,
    /// What the user should know first; worked out once, not per frame.
    rows: Vec<&'static str>,
    /// Whether the JPEG quality matters.
    quality: bool,
}

/// One running `atomic_write`; the worker owns the pixels, not the UI.
struct SaveJob {
    /// Whether the pixels were saved without encoding them again.
    receiver: Receiver<Result<bool, String>>,
    overwrite: bool,
    path: PathBuf,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CropAspect {
    Free,
    Square,
    FourThree,
    ThreeTwo,
    SixteenNine,
    Original,
}

impl CropAspect {
    fn ratio(self, dimensions: (u32, u32)) -> Option<(u32, u32)> {
        match self {
            Self::Free => None,
            Self::Square => Some((1, 1)),
            Self::FourThree => Some((4, 3)),
            Self::ThreeTwo => Some((3, 2)),
            Self::SixteenNine => Some((16, 9)),
            Self::Original => Some(dimensions),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum CropHandle {
    NorthWest,
    North,
    NorthEast,
    East,
    SouthEast,
    South,
    SouthWest,
    West,
}

#[derive(Clone, Copy)]
enum CropDrag {
    New {
        anchor: [f32; 2],
    },
    /// Origin rect + press point: every frame recomputes from the total delta,
    /// so sub-pixel drags cannot round away.
    Move {
        origin: edit::PixelRect,
        anchor: [f32; 2],
    },
    Resize {
        handle: CropHandle,
        /// Press-time rect: the outward-drawn handle never becomes a boundary.
        origin: edit::PixelRect,
        anchor: [f32; 2],
    },
}

struct CropState {
    rect: edit::PixelRect,
    aspect: CropAspect,
    drag: Option<CropDrag>,
}

/// Editing is a temporary mode; the on-disk frame stays in `original_media`.
struct EditUi {
    session: edit::EditSession,
    /// Frozen at entry: never follow `selected`, which may point at a failed load.
    source: SourceRef,
    original_media: Arc<model::LoadedMedia>,
    original_tiled: Option<Arc<TiledFrame>>,
    original_rotation: Rotation,
    original_playback: Option<Playback>,
    /// Which frame of an animation is shown; edits apply to all of them.
    frame: usize,
    original_frame: usize,
    restore_mode: Option<ReadingMode>,
    crop: Option<CropState>,
    confirm: Option<SaveConfirm>,
    saving: Option<SaveJob>,
    quality: u8,
}

/// Book -> Single transition waiting for its load to commit.
struct PendingEdit {
    source: SourceRef,
    rotation: Rotation,
    restore: ReadingMode,
    selected: Option<SourceRef>,
    displayed: Option<SourceRef>,
    current_file: Option<SourceRef>,
    crop: bool,
}

fn editable_format(source: &SourceRef) -> Option<export::ExportFormat> {
    match source {
        SourceRef::File(path) => export::format_for_path(path),
        SourceRef::Archive { name, .. } => export::format_for_path(Path::new(name)),
    }
}

/// AVIF can be edited too, but only saved in another format.
fn can_edit(source: &SourceRef) -> bool {
    let name = source.display_name();
    let avif = Path::new(&name)
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("avif"));
    avif || editable_format(source).is_some()
}

fn format_label(format: export::ExportFormat) -> &'static str {
    match format {
        export::ExportFormat::Png => "PNG",
        export::ExportFormat::Jpeg => "JPEG",
        export::ExportFormat::Webp => "WebP",
        export::ExportFormat::Bmp => "BMP",
        export::ExportFormat::Gif => "GIF",
    }
}

fn edit_error_text(text: &ui_text::Catalog, error: edit::EditError) -> String {
    match error {
        edit::EditError::EmptyImage => text.edit_empty.to_owned(),
        edit::EditError::ZeroArea => text.crop_empty.to_owned(),
        edit::EditError::Oversize { width, height } => text.edit_oversize(width, height),
        edit::EditError::TooManyOps => text.edit_too_many_ops.to_owned(),
    }
}

/// Absolute identity for a path, resolving the deepest existing ancestor.
///
/// Nonexistent targets are compared by their future parent (symlinks resolved
/// where they exist) plus the remaining components, normalized for `.`/`..`.
fn identity_path(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let mut existing = absolute;
    let mut remainder = Vec::new();
    while !existing.exists() {
        let Some(name) = existing.file_name() else {
            break;
        };
        remainder.push(name.to_os_string());
        match existing.parent() {
            Some(parent) if parent != existing => existing = parent.to_path_buf(),
            _ => break,
        }
    }
    let mut resolved = existing.canonicalize().unwrap_or(existing);
    for part in remainder.into_iter().rev() {
        resolved.push(part);
    }
    let mut normalized = PathBuf::new();
    for component in resolved.components() {
        match component {
            std::path::Component::CurDir => {}
            std::path::Component::ParentDir => {
                normalized.pop();
            }
            other => normalized.push(other.as_os_str()),
        }
    }
    normalized
}

/// Treats Save As onto the frozen source as the overwrite transaction.
fn same_save_target(a: &Path, b: &Path) -> bool {
    let a = identity_path(a);
    let b = identity_path(b);
    if a == b {
        return true;
    }
    // Only the platform's default case-insensitive filesystems fold names;
    // a false positive can only add one extra overwrite confirmation.
    //
    // Known limit: macOS can report the same file with different Unicode
    // normalization (NFC vs NFD); that is outside this comparison.
    if cfg!(any(target_os = "windows", target_os = "macos")) {
        return a.to_string_lossy().to_lowercase() == b.to_string_lossy().to_lowercase();
    }
    false
}

/// What decides which warnings a save needs.
struct SaveFacts {
    format: export::ExportFormat,
    /// Whether any pixel has alpha.
    transparent: bool,
    animated: bool,
    /// A JPEG that is only rearranged.
    lossless: bool,
    /// Whether the EXIF and XMP of the file are to be kept, if it has any.
    details: Option<bool>,
}

/// Losses that need a yes even when a new file is written.
fn save_risks(text: &ui_text::Catalog, facts: &SaveFacts) -> Vec<&'static str> {
    let mut risks = Vec::new();
    match facts.format {
        export::ExportFormat::Webp => risks.push(text.save_confirm_webp),
        export::ExportFormat::Jpeg if facts.transparent => {
            risks.push(text.save_confirm_transparency)
        }
        export::ExportFormat::Gif => risks.push(text.save_confirm_gif),
        _ => {}
    }
    if facts.animated && facts.format != export::ExportFormat::Gif {
        risks.push(text.save_confirm_one_frame);
    }
    if facts.details == Some(true) && !metadata::holds_metadata(facts.format) {
        risks.push(text.save_confirm_details_lost);
    }
    risks
}

/// Writes the edited picture; true when a JPEG was only rearranged.
fn write_edited(
    path: &Path,
    media: &model::LoadedMedia,
    pose: edit::Pose,
    pixels: &RgbaImage,
    format: export::ExportFormat,
    quality: u8,
    details: bool,
) -> Result<bool, export::ExportError> {
    if format == export::ExportFormat::Gif && media.frames.len() > 1 {
        return save_animation(path, media, pose).map(|()| false);
    }
    let metadata = &media.metadata;
    let carried = metadata.carried(format, details, pixels.dimensions());
    if format == export::ExportFormat::Jpeg
        && let Some(jpeg) = metadata.jpeg.as_ref().filter(|jpeg| jpeg.allows(pose))
        && let Ok(bytes) = model::source::read_source_bytes(&media.source, model::MAX_ENCODED_BYTES)
        && let Some(file) = jpeg.transform(&bytes, pose, &carried, details)
    {
        export::atomic_write_with(path, |out| Ok(out.write_all(&file)?))?;
        return Ok(true);
    }
    // A format without a profile gets the colours everyone assumes.
    let pixels = if metadata::holds_metadata(format) {
        std::borrow::Cow::Borrowed(pixels)
    } else {
        metadata.srgb(pixels)
    };
    export::atomic_write(path, &pixels, format, quality, &carried).map(|()| false)
}

/// Repeats the edits on every frame, one at a time.
fn save_animation(
    path: &Path,
    media: &model::LoadedMedia,
    pose: edit::Pose,
) -> Result<(), export::ExportError> {
    let sources: Vec<_> = media
        .frames
        .iter()
        .map(|frame| frame.pixels.as_ref())
        .collect();
    export::atomic_write_with(path, |file| {
        gif_export::encode(
            file,
            sources.len(),
            media.loop_mode,
            Some(&sources),
            |index| {
                let frame = &media.frames[index];
                Ok((Arc::unwrap_or_clone(pose.bake(&frame.pixels)), frame.delay))
            },
        )
    })
}

fn screen_rect([x, y, w, h]: [f32; 4]) -> Rect {
    Rect::from_min_size(Pos2::new(x, y), vec2(w, h))
}

/// Handles are tested in screen points so they stay grabbable at any zoom. The
/// hit box grows with the drawn handle and shares its centres, so what the user
/// sees is what they grab. Overlapping hit boxes (a rect smaller than one handle)
/// resolve to the nearest centre, never to the first one in the array.
fn crop_handle_at(screen: [f32; 4], pos: Pos2, handle_size: f32) -> Option<CropHandle> {
    let radius = handle_size * 0.8 + 2.;
    crop_handle_points(screen, handle_size)
        .into_iter()
        .filter(|(_, center)| {
            (pos.x - center.x).abs() <= radius && (pos.y - center.y).abs() <= radius
        })
        .min_by(|(_, a), (_, b)| a.distance_sq(pos).total_cmp(&b.distance_sq(pos)))
        .map(|(handle, _)| handle)
}

/// Handles grow a little with the display scale: one point is a fraction of a
/// millimetre on a 4K panel, so a fixed 7pt square becomes hard to grab.
fn crop_handle_size(dpi: f32) -> f32 {
    (8. + (dpi - 1.).max(0.) * 1.5).clamp(8., 12.)
}

/// Handle centres shared by drawing and hit-testing.
///
/// A rect too small for three handle widths (a 1×1 crop, or a tiny image at
/// Fit) pushes its handles outward per axis, so the eight squares never pile up
/// into one unclickable blob.
fn crop_handle_points(screen: [f32; 4], size: f32) -> [(CropHandle, Pos2); 8] {
    let [x, y, w, h] = screen;
    let dx = if w < size * 3. { size } else { 0. };
    let dy = if h < size * 3. { size } else { 0. };
    let (right, bottom) = (x + w, y + h);
    [
        (CropHandle::NorthWest, Pos2::new(x - dx, y - dy)),
        (CropHandle::North, Pos2::new(x + w / 2., y - dy)),
        (CropHandle::NorthEast, Pos2::new(right + dx, y - dy)),
        (CropHandle::East, Pos2::new(right + dx, y + h / 2.)),
        (CropHandle::SouthEast, Pos2::new(right + dx, bottom + dy)),
        (CropHandle::South, Pos2::new(x + w / 2., bottom + dy)),
        (CropHandle::SouthWest, Pos2::new(x - dx, bottom + dy)),
        (CropHandle::West, Pos2::new(x - dx, y + h / 2.)),
    ]
}

fn crop_cursor(handle: CropHandle) -> Cursor {
    match handle {
        CropHandle::NorthWest | CropHandle::SouthEast => Cursor::ResizeNwSe,
        CropHandle::NorthEast | CropHandle::SouthWest => Cursor::ResizeNeSw,
        CropHandle::North | CropHandle::South => Cursor::ResizeVertical,
        CropHandle::East | CropHandle::West => Cursor::ResizeHorizontal,
    }
}

/// Ergonomics hint, not a hard limit: below half a physical pixel per source
/// pixel a boundary is too coarse to place deliberately. This uses the same
/// unit as the footer percentage (`scale * dpi`), so the hint cannot contradict
/// the visible zoom label.
fn crop_needs_zoom(scale: f32, dpi: f32) -> bool {
    scale * dpi < 0.5
}

/// Moving window for the indeterminate progress bar, in points from the track's
/// left edge. Never wider than the thumb and never outside the track.
/// Footer navigation mirrors the `perform` interception list: while editing the
/// buttons are disabled instead of looking clickable but silently doing nothing.
fn footer_navigation_enabled(editing: bool, base: bool) -> bool {
    base && !editing
}

fn indeterminate_span(phase: f32, width: f32) -> (f32, f32) {
    let thumb = (width * 0.3).min(120.);
    let start = phase.clamp(0., 1.) * (width - thumb).max(0.);
    (start, start + thumb)
}

/// Everything the save confirmation says, in reading order.
fn save_warning_rows(
    text: &ui_text::Catalog,
    facts: &SaveFacts,
    overwrite: bool,
) -> Vec<&'static str> {
    let mut rows = Vec::new();
    if overwrite {
        if facts.format == export::ExportFormat::Gif {
            rows.push(text.save_confirm_warning_gif);
        } else if metadata::holds_metadata(facts.format) {
            rows.extend(facts.details.map(|keep| match keep {
                true => text.save_confirm_details_kept,
                false => text.save_confirm_details_removed,
            }));
        }
        rows.push(text.save_confirm_irreversible);
    }
    if facts.lossless {
        rows.push(text.save_confirm_lossless);
    }
    rows.extend(save_risks(text, facts));
    rows
}

/// A dragged rectangle always covers at least one pixel inside the image.
fn crop_rect_from_points(a: [f32; 2], b: [f32; 2], dimensions: (u32, u32)) -> edit::PixelRect {
    let max_x = dimensions.0.saturating_sub(1) as f32;
    let max_y = dimensions.1.saturating_sub(1) as f32;
    let x0 = a[0].min(b[0]).clamp(0., max_x);
    let y0 = a[1].min(b[1]).clamp(0., max_y);
    let x1 = a[0].max(b[0]).clamp(x0 + 1., dimensions.0 as f32);
    let y1 = a[1].max(b[1]).clamp(y0 + 1., dimensions.1 as f32);
    edit::PixelRect {
        x: x0.round() as u32,
        y: y0.round() as u32,
        w: (x1 - x0).round().max(1.) as u32,
        h: (y1 - y0).round().max(1.) as u32,
    }
}

fn translate_crop(
    rect: edit::PixelRect,
    delta: [f32; 2],
    dimensions: (u32, u32),
) -> edit::PixelRect {
    let x = (rect.x as f32 + delta[0])
        .round()
        .clamp(0., dimensions.0.saturating_sub(rect.w) as f32) as u32;
    let y = (rect.y as f32 + delta[1])
        .round()
        .clamp(0., dimensions.1.saturating_sub(rect.h) as f32) as u32;
    edit::PixelRect { x, y, ..rect }
}

/// Move from the press-time rect and point: total delta, not per-frame deltas.
fn moved_crop(
    origin: edit::PixelRect,
    anchor: [f32; 2],
    point: [f32; 2],
    dimensions: (u32, u32),
) -> edit::PixelRect {
    translate_crop(
        origin,
        [point[0] - anchor[0], point[1] - anchor[1]],
        dimensions,
    )
}

/// Resize from the press-time rect by the pointer's total image-space delta.
///
/// Handles may be drawn outside a small rect, so the pointer position itself is
/// never taken as the new boundary: only its displacement moves the edges. That
/// keeps the first drag frame from jumping by the outward offset.
fn resize_crop(
    rect: edit::PixelRect,
    handle: CropHandle,
    delta: [f32; 2],
    dimensions: (u32, u32),
) -> edit::PixelRect {
    let mut left = rect.x as f32;
    let mut top = rect.y as f32;
    let mut right = (rect.x + rect.w) as f32;
    let mut bottom = (rect.y + rect.h) as f32;
    let dx = delta[0];
    let dy = delta[1];
    let clamp_x = |value: f32| value.clamp(0., dimensions.0 as f32);
    let clamp_y = |value: f32| value.clamp(0., dimensions.1 as f32);
    match handle {
        CropHandle::NorthWest => {
            left = clamp_x(left + dx);
            top = clamp_y(top + dy);
        }
        CropHandle::North => top = clamp_y(top + dy),
        CropHandle::NorthEast => {
            right = clamp_x(right + dx);
            top = clamp_y(top + dy);
        }
        CropHandle::East => right = clamp_x(right + dx),
        CropHandle::SouthEast => {
            right = clamp_x(right + dx);
            bottom = clamp_y(bottom + dy);
        }
        CropHandle::South => bottom = clamp_y(bottom + dy),
        CropHandle::SouthWest => {
            left = clamp_x(left + dx);
            bottom = clamp_y(bottom + dy);
        }
        CropHandle::West => left = clamp_x(left + dx),
    }
    if right - left < 1. {
        if matches!(
            handle,
            CropHandle::West | CropHandle::NorthWest | CropHandle::SouthWest
        ) {
            right = (left + 1.).min(dimensions.0 as f32);
            left = right - 1.;
        } else {
            left = (right - 1.).max(0.);
            right = left + 1.;
        }
    }
    if bottom - top < 1. {
        if matches!(
            handle,
            CropHandle::North | CropHandle::NorthWest | CropHandle::NorthEast
        ) {
            bottom = (top + 1.).min(dimensions.1 as f32);
            top = bottom - 1.;
        } else {
            top = (bottom - 1.).max(0.);
            bottom = top + 1.;
        }
    }
    let resized = edit::PixelRect {
        x: left.round() as u32,
        y: top.round() as u32,
        w: (right - left).round().max(1.) as u32,
        h: (bottom - top).round().max(1.) as u32,
    };
    edit::clamp_crop(resized, dimensions.0, dimensions.1).unwrap_or(rect)
}

// One worker and one replaceable pending request bound decoding and rotation memory.
#[derive(Default)]
struct Loader {
    revision: u64,
    running: bool,
    pending: Option<(u64, Work)>,
    cancellation: Option<Arc<AtomicBool>>,
}

impl Loader {
    /// Drops queued work and invalidates an in-flight result without starting
    /// anything else. The running thread finishes and is ignored.
    fn cancel(&mut self) {
        if let Some(cancelled) = &self.cancellation {
            cancelled.store(true, Ordering::Relaxed);
        }
        self.revision += 1;
        self.pending = None;
    }

    fn request(&mut self, work: Work) {
        if let Some(cancelled) = &self.cancellation {
            cancelled.store(true, Ordering::Relaxed);
        }
        self.revision += 1;
        self.pending = Some((self.revision, work));
    }

    fn take(&mut self) -> Option<(u64, Work, Arc<AtomicBool>)> {
        if self.running {
            return None;
        }
        let request = self.pending.take()?;
        self.running = true;
        let cancellation = Arc::new(AtomicBool::new(false));
        self.cancellation = Some(cancellation.clone());
        Some((request.0, request.1, cancellation))
    }

    fn finish(&mut self, revision: u64) -> bool {
        self.running = false;
        self.cancellation = None;
        revision == self.revision
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        if let Some(cancelled) = &self.cancellation {
            cancelled.store(true, Ordering::Relaxed);
        }
    }
}

struct Prepared {
    media: Arc<model::LoadedMedia>,
    tiled: Arc<TiledFrame>,
    others: Vec<PreparedPage>,
    dimensions: (u32, u32),
    loaded: bool,
    frame: usize,
    turns: u8,
    mode: ReadingMode,
}

struct PreparedPage {
    media: Arc<model::LoadedMedia>,
    tiled: Arc<TiledFrame>,
    frame: usize,
}

struct Candidate {
    revision: u64,
    image: Prepared,
    painted_frame: Option<u64>,
}

#[derive(Clone, Copy)]
struct NavigationPaint {
    ticket: NavigationTicket,
    shown_frame: Option<u64>,
}

fn prepare_frame(
    media: Arc<model::LoadedMedia>,
    frame: usize,
    turns: u8,
    loaded: bool,
    cap: u32,
    cancelled: &AtomicBool,
) -> Result<Prepared, String> {
    if cancelled.load(Ordering::Relaxed) {
        return Err("Image preparation cancelled.".into());
    }
    let source = &media
        .frames
        .get(frame)
        .ok_or("The image has no displayable frame.")?
        .pixels;
    let rotated;
    let pixels = match turns % 4 {
        0 => source.as_ref(),
        1 => {
            rotated = model::rotate_image(source, true);
            &rotated
        }
        2 => {
            let intermediate = model::rotate_image(source, true);
            if cancelled.load(Ordering::Relaxed) {
                return Err("Image preparation cancelled.".into());
            }
            rotated = model::rotate_image(&intermediate, true);
            &rotated
        }
        _ => {
            rotated = model::rotate_image(source, false);
            &rotated
        }
    };
    let tiled = Arc::new(viewer::prepare_tiles_in(
        pixels,
        &media.metadata,
        cap,
        cancelled,
    )?);
    Ok(Prepared {
        dimensions: tiled.dimensions,
        media,
        tiled,
        loaded,
        frame,
        turns,
        others: Vec::new(),
        mode: ReadingMode::Single,
    })
}

fn prepare_spread(
    media: Vec<Arc<model::LoadedMedia>>,
    frames: &[usize],
    turns: u8,
    loaded: bool,
    cap: u32,
    cancelled: &AtomicBool,
) -> Result<Prepared, String> {
    let mut media = media.into_iter();
    let first = media.next().ok_or("The spread has no displayable pages.")?;
    let first_frame = frames.first().copied().unwrap_or(0);
    let mut prepared = prepare_frame(first, first_frame, turns, loaded, cap, cancelled)?;
    prepared.mode = ReadingMode::Book;
    for (index, media) in media.enumerate() {
        let frame = frames.get(index + 1).copied().unwrap_or(0);
        let page = prepare_frame(media, frame, turns, loaded, cap, cancelled)?;
        prepared.others.push(PreparedPage {
            media: page.media,
            tiled: page.tiled,
            frame: page.frame,
        });
    }
    let dimensions: Vec<_> = std::iter::once(prepared.tiled.dimensions)
        .chain(prepared.others.iter().map(|page| page.tiled.dimensions))
        .collect();
    prepared.dimensions = spread_layout(&dimensions).0;
    Ok(prepared)
}

fn prepare(work: Work, cancelled: &AtomicBool) -> WorkResult {
    if cancelled.load(Ordering::Relaxed) {
        return WorkResult {
            selection: None,
            image: Err("Image preparation cancelled.".into()),
            animation: None,
        };
    }
    match work {
        Work::Load(path, prefetch, foreground, cap, mode, order, spread, language, turns) => {
            // Scan even when decoding fails, so a corrupt first file does not trap navigation.
            let siblings = match &path {
                SourceRef::File(file) => model::sibling_images(file)
                    .map(|paths| paths.into_iter().map(SourceRef::File).collect())
                    .map(|files| model::in_order(files, order)),
                SourceRef::Archive { .. } => catalog_for(path.path()).map(|catalog| catalog.items),
            }
            .map_err(|error| ui_text::catalog(language).open_failed(&path.to_string(), &error));
            // The anchor must still be the catalogue item at its recorded index;
            // otherwise the archive changed and the read below rejects it.
            let targets = siblings
                .as_ref()
                .ok()
                .and_then(|siblings| {
                    let anchor = spread.first().and_then(|index| siblings.get(*index))?;
                    (anchor == &path)
                        .then(|| {
                            spread
                                .iter()
                                .map(|index| siblings.get(*index).cloned())
                                .collect::<Option<Vec<_>>>()
                        })
                        .flatten()
                })
                .unwrap_or_else(|| vec![path.clone()]);
            let selected = targets.first().cloned().unwrap_or_else(|| path.clone());
            let image = (|| {
                if path.is_archive()
                    && let Err(error) = &siblings
                {
                    return Err(error.clone());
                }
                let clicked = prefetch.load_source(&path, cancelled)?;
                let mut media = Vec::new();
                for target in &targets {
                    if target == &path {
                        media.push(clicked.clone());
                    } else {
                        if !prefetch.promote_source_if_current(target, foreground) {
                            return Err("Image preparation cancelled.".into());
                        }
                        media.push(prefetch.load_source(target, cancelled)?);
                    }
                }
                if mode == ReadingMode::Book {
                    prepare_spread(media, &[0], turns, true, cap, cancelled)
                } else {
                    prepare_frame(clicked, 0, turns, true, cap, cancelled)
                }
            })();
            WorkResult {
                selection: Some((selected, siblings)),
                image,
                animation: None,
            }
        }
        Work::Spread {
            media,
            frames,
            turns,
            cap,
        } => WorkResult {
            selection: None,
            image: prepare_spread(media, &frames, turns, false, cap, cancelled),
            animation: None,
        },
        Work::AnimateSpread {
            generation,
            pages,
            turns,
            cap,
        } => {
            let update = (|| {
                let mut updates = Vec::new();
                for page in pages {
                    let prepared =
                        prepare_frame(page.media, page.frame, turns, false, cap, cancelled)?;
                    updates.push(SpreadPageUpdate {
                        page: page.page,
                        frame: prepared.frame,
                        tiled: prepared.tiled,
                    });
                }
                Ok(SpreadUpdate {
                    generation,
                    turns,
                    pages: updates,
                })
            })();
            WorkResult {
                selection: None,
                image: Err("Animation job has no whole image.".into()),
                animation: Some(update),
            }
        }
        Work::Frame {
            media,
            frame,
            turns,
            cap,
        } => WorkResult {
            selection: None,
            image: prepare_frame(media, frame, turns, false, cap, cancelled),
            animation: None,
        },
    }
}

#[derive(Default)]
struct SaveQueue {
    running: bool,
    pending: Option<(u64, AppSettings)>,
}

impl SaveQueue {
    fn request(&mut self, revision: u64, settings: AppSettings) -> bool {
        self.pending = Some((revision, settings));
        let start = !self.running;
        self.running = true;
        start
    }

    fn next(&mut self) -> Option<(u64, AppSettings)> {
        let next = self.pending.take();
        if next.is_none() {
            self.running = false;
        }
        next
    }
}

struct SaveDone {
    revision: u64,
    result: Result<(), String>,
}

fn drain_saves(
    saves: &Mutex<SaveQueue>,
    mut write: impl FnMut(&AppSettings) -> Result<(), String>,
) -> Option<(u64, Result<(), String>)> {
    let mut result = None;
    loop {
        let next = saves.lock().unwrap().next();
        let Some((revision, settings)) = next else {
            return result;
        };
        result = Some((revision, write(&settings)));
    }
}

fn save_settings_in_background(ctx: Ctx, saves: Arc<Mutex<SaveQueue>>, sender: Sender<SaveDone>) {
    std::thread::spawn(move || {
        if let Some((revision, result)) = drain_saves(&saves, settings::save_settings) {
            let _ = sender.send(SaveDone { revision, result });
            ctx.request_repaint();
        }
    });
}

#[derive(Default)]
struct CloseState {
    completed_save: u64,
    requested: bool,
    failed: Option<u64>,
}

impl CloseState {
    /// A request after a failed latest save is the explicit acknowledgement
    /// that allows exiting without saving.
    fn request(&mut self, latest_save: u64) -> bool {
        if self.failed == Some(latest_save) {
            self.failed = None;
            self.completed_save = latest_save;
            self.requested = false;
            return true;
        }
        self.requested = self.completed_save != latest_save;
        !self.requested
    }

    fn saved(&mut self, revision: u64, latest_save: u64, success: bool) -> bool {
        if revision != latest_save {
            return false;
        }
        let close = self.requested && success;
        self.requested = false;
        if success {
            self.completed_save = revision;
            self.failed = None;
        } else {
            self.failed = Some(revision);
        }
        close
    }
}

/// Thumbnails the strip may draw right now. The service validates each entry
/// for the current epoch; a missing one removes the old picture, so stale
/// pixels are never shown.
#[derive(Default)]
struct ThumbImages {
    map: HashMap<SourceRef, Arc<RgbaImage>>,
}

impl ThumbImages {
    fn retain(&mut self, keep: &[SourceRef]) {
        self.map.retain(|path, _| keep.contains(path));
    }

    fn update(&mut self, path: &SourceRef, source: Option<Arc<RgbaImage>>) {
        match source {
            Some(source) => {
                self.map.insert(path.clone(), source);
            }
            None => {
                self.map.remove(path);
            }
        }
    }

    fn get(&self, path: &SourceRef) -> Option<&Arc<RgbaImage>> {
        self.map.get(path)
    }

    fn clear(&mut self) {
        self.map.clear();
    }
}

/// A folder or archive scan running off the UI thread.
struct Opening {
    path: PathBuf,
    receiver: Receiver<Result<Vec<SourceRef>, String>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BadgeTone {
    Quiet,
    Accent,
    Warning,
}

/// One primary-button gesture on the canvas.
#[derive(Clone, Copy)]
struct CanvasPress {
    start: Pos2,
    last: Pos2,
    moved: bool,
}

/// One primary-button gesture on the preview strip.
#[derive(Clone, Copy)]
struct StripPress {
    start: f32,
    offset: f32,
    /// The item under the pointer at press time, by identity: a folder that
    /// changes mid-gesture cannot turn the release into another image.
    moved: bool,
}

struct Oxeye {
    initial: Option<PathBuf>,
    settings: AppSettings,
    progress: ProgressStore,
    progress_dirty: bool,
    progress_due: Option<Instant>,
    page_dimensions: HashMap<usize, (u32, u32)>,
    page_overrides: BTreeMap<usize, PageOverride>,
    layout_retry: Option<(SourceRef, Vec<usize>)>,
    prefetch: Prefetcher,
    loader: Loader,
    worker_tx: Sender<Completion>,
    worker_rx: Receiver<Completion>,
    navigation: NavigationFlow,
    navigation_paths: Vec<SourceRef>,
    nav: Option<NavigationPaint>,
    selected: Option<SourceRef>,
    displayed: Option<SourceRef>,
    current_file: Option<SourceRef>,
    siblings: Vec<SourceRef>,
    media: Option<Arc<model::LoadedMedia>>,
    tiled: Option<Arc<TiledFrame>>,
    other_pages: Vec<PreparedPage>,
    display_mode: ReadingMode,
    candidate: Option<Candidate>,
    dimensions: (u32, u32),
    frame: usize,
    playback: Option<Playback>,
    spread_playback: Option<SpreadPlayback>,
    spread_generation: u64,
    book_rotation_resume: bool,
    animation_job: bool,
    epoch: Instant,
    rotation: Rotation,
    edit_ui: Option<EditUi>,
    edit_pending: Option<PendingEdit>,
    close_after_save: bool,
    loading_file: bool,
    error: Option<String>,
    zoom: Zoom,
    pan: [f32; 2],
    close_state: CloseState,
    save_revision: u64,
    saves: Arc<Mutex<SaveQueue>>,
    save_tx: Sender<SaveDone>,
    save_rx: Receiver<SaveDone>,
    close_pending_notice: bool,
    feedback: Feedback,
    feedback_deadline: Option<(u64, Instant)>,
    settings_draft: Option<AppSettings>,
    settings_control: usize,
    language: Language,
    thumbnails: Thumbnails,
    thumb_generation: u64,
    thumb_requests: Vec<SourceRef>,
    thumb_visible: Vec<SourceRef>,
    thumb_textures: ThumbImages,
    thumb_offset: f32,
    thumb_width: f32,
    thumb_revision: u64,
    thumb_stable: u8,
    thumb_poll_due: Option<Instant>,
    thumb_allowed: bool,
    fullscreen: bool,
    viewport: Rect,
    cache_stats: CacheStats,
    canvas_press: Option<CanvasPress>,
    strip_press: Option<(StripPress, Option<SourceRef>)>,
    /// Last pointer position over the canvas, for the crop cursor.
    pointer: Option<Pos2>,
    opening: Option<Opening>,
    confirm_control: usize,
    collage: collage_mode::Collage,
    files: file_actions::FileActions,
    frames: frames_mode::Frames,
}

impl Oxeye {
    fn from_settings(
        initial: Option<PathBuf>,
        settings: AppSettings,
        warning: Option<String>,
    ) -> Self {
        Self::from_parts(initial, settings, warning, ProgressStore::load())
    }

    fn from_parts(
        initial: Option<PathBuf>,
        settings: AppSettings,
        warning: Option<String>,
        progress: ProgressStore,
    ) -> Self {
        let display_mode = settings.reading_mode;
        let language = resolve_language(settings.language);
        let prefetch = Prefetcher::new(settings.prefetch.clone());
        prefetch.set_purpose(DecodePurpose::Animated);
        let thumbnails = Thumbnails::new(prefetch.clone());
        let mut feedback = Feedback::default();
        let text = ui_text::catalog(language);
        let mut warnings = Vec::new();
        if let Some(warning) = warning {
            warnings.push(text.settings_warning(&warning));
        }
        if let Some(warning) = progress.warning.as_deref() {
            warnings.push(text.progress_warning(warning));
        }
        if !warnings.is_empty() {
            feedback.replace(FeedbackKind::Error, warnings.join("\n"));
        }
        let (worker_tx, worker_rx) = mpsc::channel();
        let (save_tx, save_rx) = mpsc::channel();
        Self {
            initial,
            settings,
            progress,
            progress_dirty: false,
            progress_due: None,
            page_dimensions: HashMap::new(),
            page_overrides: BTreeMap::new(),
            layout_retry: None,
            prefetch,
            loader: Loader::default(),
            worker_tx,
            worker_rx,
            navigation: NavigationFlow::default(),
            navigation_paths: Vec::new(),
            nav: None,
            selected: None,
            displayed: None,
            current_file: None,
            siblings: Vec::new(),
            media: None,
            tiled: None,
            other_pages: Vec::new(),
            display_mode,
            candidate: None,
            dimensions: (0, 0),
            frame: 0,
            playback: None,
            spread_playback: None,
            spread_generation: 0,
            book_rotation_resume: false,
            animation_job: false,
            epoch: Instant::now(),
            rotation: Rotation::default(),
            edit_ui: None,
            edit_pending: None,
            close_after_save: false,
            loading_file: false,
            error: None,
            zoom: Zoom::Fit,
            pan: [0., 0.],
            canvas_press: None,
            strip_press: None,
            pointer: None,
            opening: None,
            confirm_control: CONFIRM_CANCEL,
            collage: collage_mode::Collage::default(),
            files: file_actions::FileActions::default(),
            frames: frames_mode::Frames::default(),
            close_state: CloseState::default(),
            save_revision: 0,
            saves: Arc::new(Mutex::new(SaveQueue::default())),
            save_tx,
            save_rx,
            close_pending_notice: false,
            feedback,
            feedback_deadline: None,
            settings_draft: None,
            settings_control: 0,
            language,
            thumbnails,
            thumb_generation: 0,
            thumb_requests: Vec::new(),
            thumb_visible: Vec::new(),
            thumb_textures: ThumbImages::default(),
            thumb_offset: 0.,
            thumb_width: 0.,
            thumb_revision: 0,
            thumb_stable: 0,
            thumb_poll_due: None,
            thumb_allowed: false,
            fullscreen: false,
            viewport: Rect::NOTHING,
            cache_stats: CacheStats::default(),
        }
    }

    fn text(&self) -> &'static ui_text::Catalog {
        ui_text::catalog(self.language)
    }

    fn tile_cap(&self) -> u32 {
        viewer::tile_cap(TILE_SIDE)
    }

    fn busy(&self) -> bool {
        self.loader.running
            || self.loader.pending.is_some()
            || self.candidate.is_some()
            || self.opening.is_some()
    }

    fn set_feedback(&mut self, kind: FeedbackKind, text: String, ctx: &Ctx) {
        self.feedback_deadline = None;
        let generation = self.feedback.replace(kind, text);
        if kind == FeedbackKind::Success {
            let deadline = Instant::now() + Duration::from_secs(2);
            self.feedback_deadline = Some((generation, deadline));
            ctx.request_repaint_after(Duration::from_secs(2));
        }
        ctx.request_repaint();
    }

    fn dismiss_feedback(&mut self, ctx: &Ctx) {
        self.feedback.dismiss();
        self.feedback_deadline = None;
        ctx.request_repaint();
    }

    fn expire_feedback(&mut self, ctx: &Ctx) {
        let Some((generation, deadline)) = self.feedback_deadline else {
            return;
        };
        let now = Instant::now();
        if now >= deadline {
            self.feedback.expire(generation);
            self.feedback_deadline = None;
            ctx.request_repaint();
        } else {
            ctx.request_repaint_after(deadline - now);
        }
    }

    /// Committed page positions are debounced; closing forces the write.
    /// A failed save stays dirty for the next commit or close attempt.
    fn flush_progress(&mut self, ctx: &Ctx, force: bool) -> Result<(), String> {
        if !self.progress_dirty {
            return Ok(());
        }
        if !force {
            let Some(due) = self.progress_due else {
                return Ok(());
            };
            let now = Instant::now();
            if now < due {
                ctx.request_repaint_after(due - now);
                return Ok(());
            }
        }
        self.progress_due = None;
        self.progress.save()?;
        self.progress_dirty = false;
        Ok(())
    }

    fn record_progress(&mut self, ctx: &Ctx) {
        // An unusable store was already reported at startup; keep retrying
        // would replace that warning with one error per page.
        if self.progress.warning.is_some() {
            return;
        }
        let Some(source) = self.selected.clone() else {
            return;
        };
        if self.progress.record(&source).is_err() {
            return;
        }
        self.schedule_progress_save(ctx);
    }

    fn schedule_progress_save(&mut self, ctx: &Ctx) {
        self.progress_dirty = true;
        self.progress_due = Some(Instant::now() + PROGRESS_SAVE_DELAY);
        ctx.request_repaint_after(PROGRESS_SAVE_DELAY);
    }

    /// A close-time progress failure is reported but never blocks the exit.
    fn flush_progress_for_close(&mut self, ctx: &Ctx) -> bool {
        match self.flush_progress(ctx, true) {
            Ok(()) => false,
            Err(error) => {
                self.set_feedback(
                    FeedbackKind::Error,
                    self.text().progress_save_failed(&error),
                    ctx,
                );
                true
            }
        }
    }

    fn persist_settings(&mut self, ctx: &Ctx, message: &str) {
        self.save_revision += 1;
        let start = self
            .saves
            .lock()
            .unwrap()
            .request(self.save_revision, self.settings.clone());
        if start {
            save_settings_in_background(ctx.clone(), self.saves.clone(), self.save_tx.clone());
        }
        self.set_feedback(FeedbackKind::Progress, message.to_owned(), ctx);
    }

    fn poll_saves(&mut self, ctx: &Ctx) {
        while let Ok(done) = self.save_rx.try_recv() {
            if done.revision != self.save_revision {
                continue;
            }
            let closing = self.close_state.requested;
            let close =
                self.close_state
                    .saved(done.revision, self.save_revision, done.result.is_ok());
            self.close_pending_notice = false;
            let text = self.text();
            let (kind, message) = match done.result {
                Ok(()) => (FeedbackKind::Success, text.settings_saved.to_owned()),
                Err(error) => (FeedbackKind::Error, text.save_failed(&error, closing)),
            };
            self.set_feedback(kind, message, ctx);
            self.sync_prefetch(ctx);
            if close {
                // A page may have committed while the settings save ran.
                self.flush_progress_for_close(ctx);
                ctx.command(Command::Close);
            }
        }
    }

    fn open_settings(&mut self, ctx: &Ctx) {
        if self.settings_draft.is_some()
            || self.close_state.requested
            || self.editing()
            || self.edit_pending.is_some()
        {
            return;
        }
        self.cancel_navigation();
        self.settings_draft = Some(self.settings.clone());
        self.settings_control = SETTING_BEFORE;
        ctx.request_repaint();
    }

    fn close_settings(&mut self, ctx: &Ctx) {
        self.settings_draft = None;
        ctx.request_repaint();
    }

    fn restore_settings(&mut self) {
        if let Some(draft) = &mut self.settings_draft {
            restore_defaults(draft);
            self.settings_control = SETTING_RESTORE;
        }
    }

    fn step_setting(&mut self, control: usize, increase: bool) {
        let Some(draft) = &mut self.settings_draft else {
            return;
        };
        self.settings_control = control;
        step_draft_setting(control, increase, draft);
    }

    fn activate_setting(&mut self, ctx: &Ctx) {
        match self.settings_control {
            SETTING_PREVIEWS | SETTING_READING | SETTING_AUTO_WIDE | SETTING_ARROW
            | SETTING_DETAILS | SETTING_ORDER | SETTING_LANGUAGE => {
                self.step_setting(self.settings_control, true)
            }
            SETTING_RESTORE => self.restore_settings(),
            SETTING_CANCEL => self.close_settings(ctx),
            SETTING_APPLY => self.apply_settings(ctx),
            _ => {}
        }
    }

    fn transition_to_mode(&mut self, mode: ReadingMode, ctx: &Ctx) -> bool {
        if self.close_state.requested {
            return false;
        }
        let path = mode_target(&self.current_file, &self.selected, &self.displayed);
        self.settings.reading_mode = mode;
        self.layout_retry = None;
        self.cancel_navigation();
        // Controllers stay paused until a successful commit replaces them.
        self.pause_animation();
        self.spread_generation = self.spread_generation.wrapping_add(1);
        self.book_rotation_resume = false;
        self.animation_job = false;
        self.candidate = None;
        self.nav = None;
        self.rotation.cancel();
        self.prefetch.set_allowed(false);
        self.prefetch.set_purpose(DecodePurpose::Animated);
        self.loader.cancel();
        if let Some(path) = path {
            self.load(ctx, path, false);
        }
        self.sync_prefetch(ctx);
        ctx.request_repaint();
        true
    }

    fn toggle_reading_mode(&mut self, ctx: &Ctx) {
        if self.edit_pending.is_some() {
            self.cancel_pending_edit(ctx);
        }
        if self.settings_draft.is_some() || self.close_state.requested || self.editing() {
            return;
        }
        let mode = toggled_reading_mode(self.settings.reading_mode);
        if mode == self.settings.reading_mode {
            return;
        }
        let target = mode_target(&self.current_file, &self.selected, &self.displayed);
        if let Some(path) = &target
            && !self.siblings.is_empty()
            && source_index(Some(path), &self.siblings).is_none()
        {
            return;
        }
        if self.transition_to_mode(mode, ctx) {
            self.persist_settings(ctx, self.text().reading_mode_saving);
        }
    }

    fn apply_settings(&mut self, ctx: &Ctx) {
        let Some(draft) = self.settings_draft.take() else {
            return;
        };
        if let Err(error) = draft.validate() {
            self.settings_draft = Some(draft);
            self.set_feedback(FeedbackKind::Error, error, ctx);
            return;
        }
        let mode_changed = reading_mode_changed(&self.settings, &draft);
        let auto_wide_changed = self.settings.auto_wide != draft.auto_wide;
        let order_changed = self.settings.folder_order != draft.folder_order;
        let was_visible = self.settings.thumbnails_visible;
        let language = resolve_language(draft.language);
        self.settings = draft;
        self.language = language;
        self.prefetch.configure(self.settings.prefetch.clone());
        if self.settings.thumbnails_visible && !was_visible {
            self.reveal_thumbnails();
            self.wake_thumbnails(ctx);
        }
        if mode_changed
            || order_changed
            || (auto_wide_changed && self.settings.reading_mode == ReadingMode::Book)
        {
            let _ = self.transition_to_mode(self.settings.reading_mode, ctx);
        } else {
            self.sync_prefetch(ctx);
        }
        self.persist_settings(ctx, self.text().applying_saving);
    }

    fn toggle_wide_page(&mut self, ctx: &Ctx) {
        if self.edit_pending.is_some() {
            self.cancel_pending_edit(ctx);
        }
        if self.settings_draft.is_some() || self.close_state.requested || self.editing() {
            return;
        }
        let Some(position) = self.position() else {
            return;
        };
        let source = self.siblings[position].clone();
        if self.reject_changed_archive(&source, ctx) {
            return;
        }
        let mode = match self
            .page_overrides
            .get(&position)
            .copied()
            .unwrap_or_default()
        {
            PageOverride::Auto => PageOverride::Single,
            PageOverride::Single => PageOverride::Spread,
            PageOverride::Spread => PageOverride::Auto,
        };
        if mode == PageOverride::Auto {
            self.page_overrides.remove(&position);
        } else {
            self.page_overrides.insert(position, mode);
        }
        let member = match &source {
            SourceRef::Archive { index, .. } => *index,
            SourceRef::File(_) => 0,
        };
        if self.progress.warning.is_none()
            && self.progress.set_override(&source, member, mode).is_ok()
        {
            self.schedule_progress_save(ctx);
        }
        self.layout_retry = None;
        self.cancel_navigation();
        if self.settings.reading_mode == ReadingMode::Book {
            let _ = self.transition_to_mode(ReadingMode::Book, ctx);
        } else {
            self.sync_prefetch(ctx);
            ctx.request_repaint();
        }
    }

    fn toggle_previews(&mut self, ctx: &Ctx) {
        if self.editing() || self.edit_pending.is_some() {
            return;
        }
        self.settings.thumbnails_visible = !self.settings.thumbnails_visible;
        if self.settings.thumbnails_visible {
            self.reveal_thumbnails();
            self.wake_thumbnails(ctx);
        }
        self.sync_prefetch(ctx);
        self.persist_settings(
            ctx,
            if self.settings.thumbnails_visible {
                self.text().previews_showing
            } else {
                self.text().previews_hiding
            },
        );
    }

    fn wake_thumbnails(&mut self, ctx: &Ctx) {
        if !self.settings.thumbnails_visible || !self.background_allowed() {
            return;
        }
        self.thumb_stable = 0;
        self.thumb_poll_due = Some(Instant::now());
        ctx.request_repaint();
    }

    fn reveal_thumbnails(&mut self) {
        if !self.settings.thumbnails_visible || self.thumb_width <= 0. {
            return;
        }
        let mut indices: Vec<_> = self
            .displayed_paths()
            .iter()
            .filter_map(|path| self.siblings.iter().position(|item| item == path))
            .collect();
        if indices.is_empty()
            && let Some(index) = self
                .selected
                .as_ref()
                .and_then(|path| self.siblings.iter().position(|item| item == path))
        {
            indices.push(index);
        }
        let (Some(first), Some(last)) = (indices.iter().min(), indices.iter().max()) else {
            return;
        };
        self.thumb_offset = reveal_offset(
            *first,
            *last,
            self.siblings.len(),
            self.thumb_width,
            self.thumb_offset,
        );
    }

    fn set_thumb_offset(&mut self, offset: f32, ctx: &Ctx) {
        let clamped = clamp_offset(offset, self.siblings.len(), self.thumb_width);
        if (clamped - self.thumb_offset).abs() > 0.01 {
            self.thumb_offset = clamped;
            self.wake_thumbnails(ctx);
        }
    }

    fn sync_thumbnails(&mut self, ctx: &Ctx) {
        if !self.settings.thumbnails_visible {
            self.thumb_allowed = false;
            self.thumbnails.set_allowed(false);
            self.thumb_poll_due = None;
            self.thumb_visible.clear();
            self.thumb_textures.clear();
            if !self.thumb_requests.is_empty() {
                self.thumb_generation += 1;
                self.thumb_requests.clear();
                self.thumbnails
                    .set_visible_sources(Vec::new(), self.thumb_generation);
            }
            return;
        }
        let max_offset = (self.siblings.len() as f32 * CELL_WIDTH - self.thumb_width).max(0.);
        self.thumb_offset = self.thumb_offset.clamp(0., max_offset);
        let range = visible_range(self.siblings.len(), self.thumb_offset, self.thumb_width);
        let requests = request_range(range.clone(), self.siblings.len());
        let paths = self.siblings[requests].to_vec();
        if paths != self.thumb_requests {
            self.thumb_generation += 1;
            self.thumb_requests = paths;
            self.thumb_revision = self.thumbnails.revision();
            self.thumb_stable = 0;
            self.thumbnails
                .set_visible_sources(self.thumb_requests.clone(), self.thumb_generation);
            self.wake_thumbnails(ctx);
        }
        let allowed = self.background_allowed();
        self.thumbnails.set_allowed(allowed);
        if allowed != self.thumb_allowed {
            self.thumb_allowed = allowed;
            if allowed {
                self.wake_thumbnails(ctx);
            } else {
                self.thumb_poll_due = None;
            }
        }
        self.thumb_visible = self.siblings[range].to_vec();
        self.thumb_textures.retain(&self.thumb_requests);
        for path in self.thumb_requests.clone() {
            let source = self.thumbnails.get_source(&path);
            self.thumb_textures.update(&path, source);
        }
    }

    fn poll_thumbnails(&mut self, ctx: &Ctx) {
        if !self.settings.thumbnails_visible || !self.background_allowed() {
            self.thumb_poll_due = None;
            return;
        }
        let now = Instant::now();
        if let Some(due) = self.thumb_poll_due {
            if now < due {
                ctx.request_repaint_after(due - now);
                return;
            }
        } else {
            return;
        }
        let revision = self.thumbnails.revision();
        if revision != self.thumb_revision {
            self.thumb_revision = revision;
            self.thumb_stable = 0;
            self.sync_thumbnails(ctx);
        } else {
            self.thumb_stable = self.thumb_stable.saturating_add(1);
        }
        let missing = self
            .thumb_visible
            .iter()
            .any(|path| self.thumb_textures.get(path).is_none());
        if let Some(delay) = thumbnail_poll_delay(self.thumb_stable, missing) {
            self.thumb_poll_due = Some(now + delay);
            ctx.request_repaint_after(delay);
        } else {
            self.thumb_poll_due = None;
        }
    }

    fn cancel_navigation(&mut self) {
        reset_navigation(&mut self.navigation, &mut self.navigation_paths);
        self.nav = None;
    }

    fn enqueue_navigation(&mut self, action: Navigation, ctx: &Ctx) {
        // The order is about to be replaced; stepping through the old one
        // would only be thrown away.
        if self.opening.is_some() {
            return;
        }
        if self.edit_pending.is_some() {
            self.cancel_pending_edit(ctx);
        }
        if self.close_state.requested || self.settings_draft.is_some() || self.editing() {
            return;
        }
        if self.navigation.is_idle() {
            self.navigation_paths = self.siblings.clone();
        }
        let Some(base) = source_index(self.selected.as_ref(), &self.navigation_paths) else {
            return;
        };
        let length = self.navigation_paths.len();
        let accepted = if self.settings.reading_mode == ReadingMode::Single {
            self.navigation
                .enqueue(action, base, length, ReadingMode::Single)
        } else {
            let layout = self.layout_for(length);
            self.navigation.enqueue_with(action, base, layout.as_ref())
        };
        if accepted {
            self.pause_animation();
            self.start_navigation(ctx);
            self.sync_prefetch(ctx);
            ctx.request_repaint();
        }
    }

    fn start_navigation(&mut self, ctx: &Ctx) {
        if (self.busy() && !self.animation_job)
            || self.close_state.requested
            || self.settings_draft.is_some()
        {
            return;
        }
        while let Some(ticket) = self.navigation.start_next(self.loader.revision + 1) {
            let path = {
                let layout = self.layout_for(self.navigation_paths.len());
                layout.anchor(ticket.index)
            }
            .and_then(|index| self.navigation_paths.get(index))
            .cloned();
            let Some(path) = path else {
                self.navigation.failed(self.loader.revision + 1);
                continue;
            };
            let revision = self.loader.revision + 1;
            self.load(ctx, path, true);
            if self.loader.revision == revision {
                return;
            }
            self.navigation.failed(revision);
        }
    }

    fn navigation_painted(&mut self, revision: u64, ctx: &Ctx) {
        if let Some(ticket) = self.navigation.painted(revision) {
            self.nav = Some(NavigationPaint {
                ticket,
                shown_frame: None,
            });
        } else {
            self.start_navigation(ctx);
        }
    }

    fn update_prefetch_context(&self) {
        self.prefetch.update_context_many_sources(
            self.siblings.clone(),
            self.selected.clone(),
            self.displayed_media(),
        );
    }

    fn displayed_media(&self) -> Vec<Arc<model::LoadedMedia>> {
        self.media
            .iter()
            .cloned()
            .chain(self.other_pages.iter().map(|page| page.media.clone()))
            .collect()
    }

    fn displayed_paths(&self) -> Vec<SourceRef> {
        self.displayed_media()
            .iter()
            .map(|media| media.source.clone())
            .collect()
    }

    fn layout_for(&self, page_count: usize) -> Box<dyn PageLayout> {
        if self.settings.reading_mode == ReadingMode::Book {
            Box::new(comic_layout(
                page_count,
                &self.page_dimensions,
                &self.page_overrides,
                self.settings.auto_wide,
            ))
        } else {
            Box::new(FixedLayout {
                length: page_count,
                mode: ReadingMode::Single,
            })
        }
    }

    fn layout(&self) -> Box<dyn PageLayout> {
        self.layout_for(self.siblings.len())
    }

    /// Dimensions of the pages that were just committed, in display order.
    fn record_page_dimensions(&mut self) {
        // Preview pixels are not the disk truth; a page write would poison Book layout.
        if self.edit_ui.is_some() {
            return;
        }
        for media in self.displayed_media() {
            let Some(frame) = media.frames.first() else {
                continue;
            };
            if let Some(index) = source_index(Some(&media.source), &self.siblings) {
                self.page_dimensions
                    .insert(index, frame.pixels.dimensions());
            }
        }
    }

    /// Cache-only hints around the current page; never probes or decodes.
    fn fill_cached_dimensions(&mut self) {
        let Some(current) = self.position() else {
            return;
        };
        let start = current.saturating_sub(2);
        let end = (current + 3).min(self.siblings.len());
        for index in start..end {
            if self.page_dimensions.contains_key(&index) {
                continue;
            }
            if let Some(dimensions) = self.prefetch.cached_dimensions(&self.siblings[index]) {
                self.page_dimensions.insert(index, dimensions);
            }
        }
    }

    /// The requested page's spread under the freshly learned dimensions, when
    /// it differs from the spread that was just committed.
    fn requested_layout_change(&self, layout: &ComicLayout) -> Option<(SourceRef, Vec<usize>)> {
        let requested = self.current_file.clone()?;
        let index = source_index(Some(&requested), &self.siblings)?;
        debug_assert!(
            layout.spread_count() >= 1,
            "an existing catalogue item has at least one spread"
        );
        let pages = layout.pages(index);
        let desired: Vec<_> = pages
            .iter()
            .filter_map(|index| self.siblings.get(*index).cloned())
            .collect();
        (!desired.is_empty() && desired != self.displayed_paths()).then_some((requested, pages))
    }

    fn displayed_tiles(&self) -> Vec<Arc<TiledFrame>> {
        self.tiled
            .iter()
            .cloned()
            .chain(self.other_pages.iter().map(|page| page.tiled.clone()))
            .collect()
    }

    fn book_frames(&self) -> Vec<usize> {
        std::iter::once(self.frame)
            .chain(self.other_pages.iter().map(|page| page.frame))
            .collect()
    }

    fn has_animation(&self) -> bool {
        let media = self.displayed_media();
        animation_available(
            self.display_mode,
            self.spread_playback.is_some(),
            media.iter().map(|media| media.frames.len()),
        )
    }

    fn all_finished(&self) -> bool {
        if self.display_mode == ReadingMode::Book {
            self.spread_playback
                .as_ref()
                .is_some_and(|spread| spread.all_finished(self.epoch.elapsed()))
        } else {
            self.playback
                .as_ref()
                .is_some_and(|clock| clock.position(self.epoch.elapsed()).finished)
        }
    }

    fn playing(&self) -> bool {
        let now = self.epoch.elapsed();
        if self.display_mode == ReadingMode::Book {
            spread_any_playing(&self.spread_playback, now)
        } else {
            self.playback
                .as_ref()
                .is_some_and(|clock| clock.playing(now))
        }
    }

    fn background_allowed(&self) -> bool {
        !self.close_state.requested
            && self.navigation.is_idle()
            && !self.busy()
            && !self.loading_file
            && !self.playing()
    }

    fn sync_prefetch(&mut self, ctx: &Ctx) {
        let allowed = self.background_allowed();
        self.prefetch.set_allowed(allowed);
        self.update_prefetch_context();
        self.sync_thumbnails(ctx);
        let stats = self.prefetch.stats();
        let changed = stats != self.cache_stats;
        self.cache_stats = stats;
        let prefetch = &self.settings.prefetch;
        let active = allowed
            && self.selected.is_some()
            && prefetch.memory_mib > 0
            && (prefetch.before > 0 || prefetch.after > 0);
        if active && (stats.loading || changed) {
            ctx.request_repaint_after(Duration::from_millis(400));
        }
    }

    /// Opens without touching the disk on the UI thread. The scan result is
    /// picked up by [`Self::poll_opening`]; a later open replaces it.
    pub fn request_open(&mut self, path: PathBuf, ctx: &Ctx) {
        if collage_file::is_arrangement(&path) {
            if self.may_arrange() {
                self.open_arrangement(path, ctx);
            }
            return;
        }
        if !self.begin_open(ctx) {
            return;
        }
        let (sender, receiver) = mpsc::channel();
        let repaint = ctx.clone();
        let target = path.clone();
        let order = self.settings.folder_order;
        std::thread::spawn(move || {
            let listed = catalog_for(&target);
            let _ = sender.send(listed.map(|catalog| model::in_order(catalog.items, order)));
            repaint.request_repaint();
        });
        self.opening = Some(Opening { path, receiver });
        self.error = None;
        ctx.request_repaint();
    }

    fn poll_opening(&mut self, ctx: &Ctx) {
        let Some(opening) = &self.opening else {
            return;
        };
        let result = match opening.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("scan worker stopped".to_owned()),
        };
        let path = self.opening.take().expect("checked above").path;
        if self.close_state.requested {
            return;
        }
        // The old picture stayed usable during the scan; drop whatever it started.
        self.begin_open(ctx);
        self.finish_open(path, result, ctx);
    }

    #[cfg(test)]
    fn open_path(&mut self, path: PathBuf, ctx: &Ctx) {
        if self.begin_open(ctx) {
            let order = self.settings.folder_order;
            let result = catalog_for(&path).map(|catalog| model::in_order(catalog.items, order));
            self.finish_open(path, result, ctx);
        }
    }

    fn begin_open(&mut self, ctx: &Ctx) -> bool {
        if self.close_state.requested || self.editing() || self.files.dialog.is_some() {
            return false;
        }
        self.opening = None;
        if self.edit_pending.is_some() {
            self.cancel_pending_edit(ctx);
        }
        self.cancel_navigation();
        self.loader.cancel();
        self.candidate = None;
        self.loading_file = false;
        self.pause_animation();
        self.prefetch.set_allowed(false);
        true
    }

    fn finish_open(&mut self, path: PathBuf, catalog: Result<Vec<SourceRef>, String>, ctx: &Ctx) {
        self.thumb_offset = 0.;
        self.page_dimensions.clear();
        self.page_overrides.clear();
        self.layout_retry = None;
        let result = catalog
            .and_then(|items| {
                let file = SourceRef::file(&path);
                // Only archives carry a fingerprint; a folder keeps following
                // the file that was actually opened.
                let restored = items
                    .first()
                    .filter(|source| source.is_archive())
                    .and_then(|source| self.progress.restore(source))
                    .and_then(|progress| {
                        items
                            .iter()
                            .find(|source| match source {
                                SourceRef::Archive { index, name, .. } => {
                                    *index == progress.entry_index && *name == progress.entry_name
                                }
                                SourceRef::File(_) => false,
                            })
                            .cloned()
                    });
                let selected = restored
                    .or_else(|| items.iter().find(|source| **source == file).cloned())
                    .or_else(|| items.first().cloned())
                    .ok_or_else(|| self.text().no_images.to_owned())?;
                Ok((selected, items))
            })
            .or_else(|error| {
                if model::supported_path(&path) {
                    let selected = SourceRef::file(&path);
                    Ok((selected.clone(), vec![selected]))
                } else {
                    Err(error)
                }
            });
        match result {
            Ok((selected, siblings)) => {
                self.siblings = siblings;
                if selected.is_archive() {
                    let overrides = self.progress.overrides_for(&selected);
                    self.page_overrides = translate_overrides(overrides, &self.siblings);
                } else {
                    // The record of a file is about that file alone. Versions
                    // before 1.0 kept it under its place in the folder then.
                    let own = self.progress.overrides_for(&selected);
                    let place = source_index(Some(&selected), &self.siblings);
                    let own = own.into_values().next();
                    self.page_overrides = place.zip(own).into_iter().collect();
                }
                self.load(ctx, selected, false);
            }
            Err(error) => {
                self.siblings.clear();
                self.selected = None;
                self.current_file = None;
                self.error = Some(self.text().open_failed(&path.display().to_string(), &error));
                self.sync_prefetch(ctx);
                ctx.request_repaint();
            }
        }
    }

    fn reject_changed_archive(&mut self, source: &SourceRef, ctx: &Ctx) -> bool {
        if archive_is_current(source) {
            return false;
        }
        self.cancel_navigation();
        self.loader.cancel();
        self.candidate = None;
        self.loading_file = false;
        self.page_dimensions.clear();
        self.page_overrides.clear();
        self.layout_retry = None;
        self.pause_animation();
        self.error = Some(
            self.text()
                .open_failed(&source_label(source), self.text().archive_changed),
        );
        self.sync_prefetch(ctx);
        ctx.request_repaint();
        true
    }

    fn load(&mut self, ctx: &Ctx, path: SourceRef, queued: bool) {
        self.load_with_turns(ctx, path, queued, 0);
    }

    /// `turns` restores an edit-exit rotation without changing normal browsing.
    fn load_with_turns(&mut self, ctx: &Ctx, path: SourceRef, queued: bool, turns: u8) {
        if self.close_state.requested || self.reject_changed_archive(&path, ctx) {
            return;
        }
        if !queued {
            self.cancel_navigation();
        }
        let (anchor_source, spread) = match source_index(Some(&path), &self.siblings) {
            Some(index) => {
                let layout = self.layout();
                let anchor = layout.anchor(index).unwrap_or(index);
                let mut spread = layout.pages(anchor);
                if spread.is_empty() {
                    spread.push(0);
                }
                let anchor_source = self
                    .siblings
                    .get(anchor)
                    .cloned()
                    .unwrap_or_else(|| path.clone());
                (anchor_source, spread)
            }
            None => (path.clone(), vec![0]),
        };
        let foreground = self.prefetch.foreground_requested_source(&anchor_source);
        self.prefetch.set_allowed(false);
        self.rotation.cancel();
        // Keep the old clocks paused, not dropped: a failed load must remain recoverable.
        self.pause_animation();
        self.spread_generation = self.spread_generation.wrapping_add(1);
        self.book_rotation_resume = false;
        self.animation_job = false;
        self.candidate = None;
        self.nav = None;
        self.selected = Some(anchor_source.clone());
        // Keep the explicitly requested page for mode switches; only the
        // selection and foreground token normalize to the spread anchor.
        self.current_file = Some(path);
        self.update_prefetch_context();
        self.loading_file = true;
        if !queued {
            self.error = None;
        }
        self.loader.request(Work::Load(
            anchor_source,
            self.prefetch.clone(),
            foreground,
            self.tile_cap(),
            self.settings.reading_mode,
            self.settings.folder_order,
            spread,
            self.language,
            turns,
        ));
        self.start_work(ctx);
        self.sync_prefetch(ctx);
        ctx.request_repaint();
    }

    fn start_work(&mut self, ctx: &Ctx) {
        let Some((revision, work, cancelled)) = self.loader.take() else {
            return;
        };
        let sender = self.worker_tx.clone();
        let repaint = ctx.clone();
        std::thread::spawn(move || {
            let result = prepare(work, &cancelled);
            let _ = sender.send(Completion { revision, result });
            repaint.request_repaint();
        });
    }

    fn poll_workers(&mut self, ctx: &Ctx) {
        while let Ok(done) = self.worker_rx.try_recv() {
            if self.loader.finish(done.revision) {
                if let Some(update) = done.result.animation {
                    self.animation_job = false;
                    match update {
                        Ok(update) => self.apply_animation_update(update, ctx),
                        Err(error) => {
                            self.error = Some(error);
                            if self.display_mode == ReadingMode::Book {
                                if let Some(spread) = &mut self.spread_playback {
                                    spread.pause(self.epoch.elapsed());
                                }
                                self.book_rotation_resume = false;
                            }
                        }
                    }
                    self.start_work(ctx);
                    self.start_navigation(ctx);
                    self.sync_prefetch(ctx);
                    ctx.request_repaint();
                    continue;
                }
                if let Some((path, siblings)) = done.result.selection {
                    self.selected = Some(path.clone());
                    match siblings {
                        Ok(paths) => {
                            if paths != self.siblings {
                                self.page_dimensions.clear();
                                self.page_overrides.clear();
                                self.layout_retry = None;
                            }
                            self.siblings = paths;
                        }
                        Err(error) => {
                            self.page_dimensions.clear();
                            self.page_overrides.clear();
                            self.layout_retry = None;
                            self.siblings = vec![path];
                            self.error = Some(error);
                        }
                    }
                    self.update_prefetch_context();
                }
                match done.result.image {
                    Ok(prepared) => {
                        self.candidate = Some(Candidate {
                            revision: done.revision,
                            image: prepared,
                            painted_frame: None,
                        });
                    }
                    Err(error) => {
                        self.loading_file = false;
                        self.current_file = self.displayed.clone();
                        self.rotation.cancel();
                        self.pause_animation();
                        if self.display_mode == ReadingMode::Book
                            && self.book_rotation_resume
                            && let Some(spread) = &mut self.spread_playback
                        {
                            spread.resume(self.epoch.elapsed());
                        }
                        self.book_rotation_resume = false;
                        self.error = Some(error);
                        self.navigation.failed(done.revision);
                        self.nav = None;
                        if let Some(selected) = self.selected.clone() {
                            self.reject_changed_archive(&selected, ctx);
                        }
                    }
                }
                self.start_work(ctx);
                self.start_navigation(ctx);
                self.sync_prefetch(ctx);
                ctx.request_repaint();
            } else {
                self.start_work(ctx);
            }
        }
    }

    fn apply_animation_update(&mut self, update: SpreadUpdate, ctx: &Ctx) {
        if self.display_mode != ReadingMode::Book
            || update.generation != self.spread_generation
            || update.turns != self.rotation.displayed
        {
            return;
        }
        let Some(spread) = &self.spread_playback else {
            return;
        };
        let now = self.epoch.elapsed();
        let mut changed = false;
        for page in update.pages {
            let target = spread.frame(page.page, now);
            let committed = if page.page == 0 {
                Some(self.frame)
            } else {
                self.other_pages.get(page.page - 1).map(|page| page.frame)
            };
            if !animation_frame_is_current(page.frame, target, committed.unwrap_or(usize::MAX)) {
                continue;
            }
            if page.page == 0 {
                self.frame = page.frame;
                self.tiled = Some(page.tiled);
            } else if let Some(existing) = self.other_pages.get_mut(page.page - 1) {
                existing.frame = page.frame;
                existing.tiled = page.tiled;
            } else {
                continue;
            }
            changed = true;
        }
        if changed {
            ctx.request_repaint();
        }
    }

    fn commit_candidate(&mut self, ctx: &Ctx) {
        let Some(candidate) = self.candidate.take() else {
            return;
        };
        let prepared = candidate.image;
        let loaded = prepared.loaded;
        let timings: Vec<_> = std::iter::once(&prepared.media)
            .chain(prepared.others.iter().map(|page| &page.media))
            .map(|media| page_timing(media))
            .collect();
        self.loading_file = false;
        if prepared.loaded {
            let path = prepared.media.source.clone();
            self.selected = Some(path.clone());
            self.displayed = Some(path);
            self.error = None;
            self.zoom = Zoom::Fit;
            self.pan = [0., 0.];
            self.playback = (prepared.mode == ReadingMode::Single
                && prepared.media.frames.len() > 1)
                .then(|| {
                    Playback::new(
                        prepared.media.frames.iter().map(|frame| frame.delay),
                        prepared.media.loop_mode,
                        self.epoch.elapsed(),
                    )
                });
            self.spread_playback = if prepared.mode == ReadingMode::Book {
                Some(SpreadPlayback::new(timings, self.epoch.elapsed()))
            } else {
                None
            };
            self.book_rotation_resume = false;
        } else if prepared.mode == ReadingMode::Book && self.book_rotation_resume {
            if let Some(spread) = &mut self.spread_playback {
                spread.resume(self.epoch.elapsed());
            }
            self.book_rotation_resume = false;
        }
        self.rotation.commit(prepared.turns);
        self.frame = prepared.frame;
        self.dimensions = prepared.dimensions;
        self.display_mode = prepared.mode;
        self.other_pages = prepared.others;
        self.media = Some(prepared.media);
        self.tiled = Some(prepared.tiled);
        let previous_retry = self.layout_retry.take();
        self.record_page_dimensions();
        self.fill_cached_dimensions();
        // Record the committed page before navigation_painted starts a queued
        // load, which replaces `selected` with the next, not-yet-shown page.
        if loaded {
            self.record_progress(ctx);
        }
        let correction = if loaded
            && self.display_mode == ReadingMode::Book
            && self.settings.reading_mode == ReadingMode::Book
            && !self.close_state.requested
        {
            let layout = comic_layout(
                self.siblings.len(),
                &self.page_dimensions,
                &self.page_overrides,
                self.settings.auto_wide,
            );
            self.requested_layout_change(&layout)
                .filter(|retry| Some(retry) != previous_retry.as_ref())
                .map(|(source, pages)| (source, pages, layout))
        } else {
            None
        };
        match correction {
            Some((source, pages, layout)) => {
                // The wrong spread did paint; settle its navigation barrier so
                // a queued step can resume after the corrected reload.
                if let Some(ticket) = self.navigation.painted(candidate.revision) {
                    self.navigation.crossed_frame(ticket);
                }
                self.navigation.retarget(pages[0], &layout);
                let revision = self.loader.revision;
                self.load_with_turns(ctx, source.clone(), true, prepared.turns);
                if self.loader.revision != revision {
                    self.layout_retry = Some((source, pages));
                } else {
                    self.navigation_painted(candidate.revision, ctx);
                }
            }
            None => self.navigation_painted(candidate.revision, ctx),
        }
        if loaded {
            self.reveal_thumbnails();
        }
        self.tick(ctx);
        self.sync_prefetch(ctx);
        ctx.request_repaint();
    }

    fn advance_frames(&mut self, ctx: &Ctx) {
        let current = ctx.frame();
        if self
            .candidate
            .as_ref()
            .and_then(|candidate| candidate.painted_frame)
            .is_some_and(|painted| frame_advanced(painted, current))
        {
            self.commit_candidate(ctx);
        }
        let crossed = self.nav.filter(|nav| {
            nav.shown_frame
                .is_some_and(|shown| frame_advanced(shown, current))
        });
        if let Some(nav) = crossed {
            self.nav = None;
            if self.navigation.crossed_frame(nav.ticket) {
                self.start_navigation(ctx);
                self.sync_prefetch(ctx);
                ctx.request_repaint();
            }
        }
    }

    fn pause_animation(&mut self) {
        pause_controllers(
            &mut self.playback,
            &mut self.spread_playback,
            self.display_mode,
            self.epoch.elapsed(),
        );
    }

    fn request_frame(&mut self, ctx: &Ctx, frame: usize) {
        let Some(media) = self.media.clone() else {
            return;
        };
        self.prefetch.set_allowed(false);
        self.candidate = None;
        self.animation_job = false;
        let work = if self.display_mode == ReadingMode::Book {
            self.spread_generation = self.spread_generation.wrapping_add(1);
            let now = self.epoch.elapsed();
            let frames = self
                .spread_playback
                .as_ref()
                .map(|spread| spread.targets(now))
                .unwrap_or_else(|| self.book_frames());
            Work::Spread {
                media: self.displayed_media(),
                frames,
                turns: self.rotation.requested,
                cap: self.tile_cap(),
            }
        } else {
            Work::Frame {
                media,
                frame,
                turns: self.rotation.requested,
                cap: self.tile_cap(),
            }
        };
        self.loader.request(work);
        self.start_work(ctx);
        self.sync_prefetch(ctx);
        ctx.request_repaint();
    }

    fn tick(&mut self, ctx: &Ctx) {
        if self.loading_file || self.busy() || !self.navigation.is_idle() {
            return;
        }
        let now = self.epoch.elapsed();
        if self.display_mode == ReadingMode::Book {
            self.tick_book(ctx, now);
            return;
        }
        let Some(position) = self.playback.as_ref().map(|clock| clock.position(now)) else {
            return;
        };
        if position.frame != self.frame {
            self.request_frame(ctx, position.frame);
            return;
        }
        if let Some(next) = position.next {
            ctx.request_repaint_after(next.saturating_sub(now));
        }
    }

    fn tick_book(&mut self, ctx: &Ctx, now: Duration) {
        let Some(spread) = &self.spread_playback else {
            return;
        };
        let playing = spread.any_playing(now);
        let targets = spread.targets(now);
        let deadline = spread.next_deadline(now);
        let committed = self.book_frames();
        let changed = animation_changes(&targets, &committed);
        if changed.is_empty() {
            if playing && let Some(deadline) = deadline {
                ctx.request_repaint_after(deadline.saturating_sub(now));
            }
            return;
        }
        let media = self.displayed_media();
        let pages: Vec<_> = changed
            .into_iter()
            .filter_map(|(page, frame)| {
                media.get(page).map(|media| AnimatePage {
                    page,
                    media: media.clone(),
                    frame,
                })
            })
            .collect();
        if pages.is_empty() {
            return;
        }
        self.prefetch.set_allowed(false);
        self.animation_job = true;
        self.loader.request(Work::AnimateSpread {
            generation: self.spread_generation,
            pages,
            turns: self.rotation.displayed,
            cap: self.tile_cap(),
        });
        self.start_work(ctx);
        self.sync_prefetch(ctx);
        ctx.request_repaint();
    }

    fn toggle_fullscreen(&mut self, ctx: &Ctx) {
        self.fullscreen = !self.fullscreen;
        ctx.command(Command::Fullscreen(self.fullscreen));
        ctx.request_repaint();
    }

    fn toggle_playback(&mut self, ctx: &Ctx) {
        if self.loading_file || !self.has_animation() || self.editing() {
            return;
        }
        let now = self.epoch.elapsed();
        if self.display_mode == ReadingMode::Book {
            let Some(spread) = &mut self.spread_playback else {
                return;
            };
            match group_playback_action(spread.any_playing(now), spread.all_finished(now)) {
                GroupPlaybackAction::Pause => spread.pause(now),
                GroupPlaybackAction::Resume => spread.resume(now),
                GroupPlaybackAction::Restart => spread.restart_all(now),
            }
            self.tick(ctx);
            ctx.request_repaint();
            return;
        }
        if self.playing() {
            self.pause_animation();
            if self.busy() && self.navigation.is_idle() {
                let frame = self
                    .playback
                    .as_ref()
                    .map(|clock| clock.position(now).frame)
                    .unwrap_or_default();
                self.request_frame(ctx, frame);
            }
        } else {
            if let Some(clock) = &mut self.playback {
                clock.play(now);
            }
            self.tick(ctx);
        }
        ctx.request_repaint();
    }

    fn open(&mut self, ctx: &Ctx) {
        if self.editing() || self.edit_pending.is_some() {
            return;
        }
        self.cancel_navigation();
        ctx.command(Command::PickOpen(PickPurpose::Open));
    }

    fn edge(&mut self, last: bool, ctx: &Ctx) {
        if self.opening.is_some() {
            return;
        }
        let index = if self.settings.reading_mode == ReadingMode::Book {
            let layout = comic_layout(
                self.siblings.len(),
                &self.page_dimensions,
                &self.page_overrides,
                self.settings.auto_wide,
            );
            if last { layout.last() } else { layout.first() }
        } else {
            let layout = self.layout();
            let count = layout.length();
            (count > 0).then(|| if last { count - 1 } else { 0 })
        };
        if let Some(path) = index.and_then(|index| self.siblings.get(index)).cloned() {
            self.load(ctx, path, false);
        }
    }

    fn scale_for(&self, zoom: Zoom, dimensions: (u32, u32), viewport: Vec2, dpi: f32) -> f32 {
        match zoom {
            Zoom::Fit => fit_scale(dimensions, viewport, dpi),
            Zoom::Actual => actual_scale(dpi),
            Zoom::Manual(scale) => scale,
        }
    }

    fn zoom_by(&mut self, factor: f32, anchor: Option<[f32; 2]>, viewport: Rect, ctx: &Ctx) {
        if self.tiled.is_none() {
            return;
        }
        let dpi = ctx.pixels_per_point();
        let old = self
            .scale_for(self.zoom, self.dimensions, viewport.size(), dpi)
            .max(f32::EPSILON);
        let scale = zoom_scale(old, factor, dpi);
        self.pan = anchored_pan(self.pan, anchor.unwrap_or([0., 0.]), scale / old);
        self.zoom = Zoom::Manual(scale);
        ctx.request_repaint();
    }

    fn arrow(&mut self, vertical: bool, forward: bool, viewport: Rect, ctx: &Ctx) {
        if !vertical && self.settings.reading_mode == ReadingMode::Book {
            self.enqueue_navigation(
                horizontal_navigation(forward, self.settings.comic_arrow_direction),
                ctx,
            );
            return;
        }
        let axis = usize::from(vertical);
        let extent = if vertical {
            self.dimensions.1
        } else {
            self.dimensions.0
        } as f32
            * self.scale_for(
                self.zoom,
                self.dimensions,
                viewport.size(),
                ctx.pixels_per_point(),
            );
        let available = if vertical {
            viewport.height()
        } else {
            viewport.width()
        };
        if self.tiled.is_some()
            && let Some(pan) = arrow_pan(self.pan[axis], extent, available, forward)
        {
            self.pan[axis] = pan;
            ctx.request_repaint();
        } else {
            self.enqueue_navigation(
                if forward {
                    Navigation::Next
                } else {
                    Navigation::Previous
                },
                ctx,
            );
        }
    }

    fn copy_current_view(&mut self, ctx: &Ctx) {
        let Some(frame) = self
            .media
            .as_ref()
            .and_then(|media| media.frames.get(self.frame))
        else {
            return;
        };
        let shown = self.media.as_ref().expect("its frame was just found");
        let mut pages = vec![shown.metadata.srgb(&frame.pixels)];
        if self.display_mode == ReadingMode::Book {
            pages.extend(self.other_pages.iter().filter_map(|page| {
                page.media
                    .frames
                    .get(page.frame)
                    .map(|frame| page.media.metadata.srgb(&frame.pixels))
            }));
        }
        let pages: Vec<&RgbaImage> = pages.iter().map(AsRef::as_ref).collect();
        let Some((pixels, fallback)) =
            viewer::copy_pixels(&pages, self.rotation.displayed, viewer::COPY_SPREAD_LIMIT)
        else {
            return;
        };
        ctx.command(Command::CopyImage(pixels));
        let message = if fallback {
            self.text().copied_selected_page
        } else {
            self.text().copied_image
        };
        self.set_feedback(FeedbackKind::Success, message.to_owned(), ctx);
    }

    /// Editing or arranging: browsing is off either way.
    fn editing(&self) -> bool {
        self.edit_ui.is_some() || self.arranging()
    }

    fn request_edit(&mut self, crop: bool, ctx: &Ctx) {
        if self.editing()
            || self.edit_pending.is_some()
            || self.settings_draft.is_some()
            || self.close_state.requested
            || self.busy()
            || self.loading_file
            || self.files.running()
            || self.tiled.is_none()
        {
            return;
        }
        let (Some(selected), Some(displayed), Some(media)) = (
            self.selected.clone(),
            self.displayed.clone(),
            self.media.clone(),
        ) else {
            return;
        };
        // A failed load moves `selected` but keeps the old `media`; never mix them.
        if selected != displayed || selected != media.source {
            self.set_feedback(
                FeedbackKind::Error,
                self.text().edit_source_mismatch.to_owned(),
                ctx,
            );
            return;
        }
        let book_transition = self.display_mode == ReadingMode::Book
            || self.settings.reading_mode == ReadingMode::Book;
        // In Book the transition lands on the explicitly requested page, which
        // can be the other half of the current spread; edit that page, not the anchor.
        let source = if book_transition {
            mode_target(&self.current_file, &self.selected, &self.displayed)
                .unwrap_or_else(|| media.source.clone())
        } else {
            media.source.clone()
        };
        if !can_edit(&source) {
            self.set_feedback(
                FeedbackKind::Error,
                self.text().edit_unsupported_format.to_owned(),
                ctx,
            );
            return;
        }
        let target_media = if source == media.source {
            Some(media.clone())
        } else {
            self.other_pages
                .iter()
                .find(|page| page.media.source == source)
                .map(|page| page.media.clone())
        };
        if target_media.is_none() {
            self.set_feedback(
                FeedbackKind::Error,
                self.text().edit_source_mismatch.to_owned(),
                ctx,
            );
            return;
        }
        if book_transition {
            let pending = PendingEdit {
                source,
                rotation: self.rotation,
                restore: ReadingMode::Book,
                selected: self.selected.clone(),
                displayed: self.displayed.clone(),
                current_file: self.current_file.clone(),
                crop,
            };
            if self.transition_to_mode(ReadingMode::Single, ctx) {
                self.edit_pending = Some(pending);
            }
            return;
        }
        self.begin_edit(ctx, self.rotation, None, source, crop);
    }

    /// Snapshots the single displayed frame, bakes the shown rotation, and
    /// replaces the view with the preview through the normal commit path.
    fn begin_edit(
        &mut self,
        ctx: &Ctx,
        rotation: Rotation,
        restore: Option<ReadingMode>,
        source: SourceRef,
        crop: bool,
    ) {
        let Some(media) = self.media.clone() else {
            return;
        };
        if media.source != source {
            return;
        }
        let index = self.frame.min(media.frames.len().saturating_sub(1));
        let Some(frame) = media
            .frames
            .get(index)
            .map(|frame| Arc::clone(&frame.pixels))
        else {
            return;
        };
        let session = match edit::EditSession::start(frame, rotation.displayed) {
            Ok(session) => session,
            Err(error) => {
                let message = edit_error_text(self.text(), error);
                self.set_feedback(FeedbackKind::Error, message, ctx);
                return;
            }
        };
        self.cancel_navigation();
        self.pause_animation();
        self.candidate = None;
        self.rotation.commit(0);
        self.edit_ui = Some(EditUi {
            session,
            source,
            original_media: media,
            original_tiled: self.tiled.clone(),
            original_rotation: rotation,
            // The preview has a single frame; the clock would keep asking for
            // the others.
            original_playback: self.playback.take(),
            frame: index,
            original_frame: index,
            restore_mode: restore,
            crop: None,
            confirm: None,
            saving: None,
            quality: export::JPEG_QUALITY_DEFAULT,
        });
        self.commit_edit_preview(ctx);
        if crop {
            self.enter_crop();
        }
    }

    /// Abandons a Book -> Single transition and restores the pre-request view.
    fn cancel_pending_edit(&mut self, ctx: &Ctx) {
        let Some(pending) = self.edit_pending.take() else {
            return;
        };
        let committed = self
            .media
            .as_ref()
            .is_some_and(|media| media.source == pending.source)
            && self.display_mode == ReadingMode::Single;
        self.candidate = None;
        self.loader.cancel();
        self.loading_file = false;
        self.nav = None;
        self.settings.reading_mode = pending.restore;
        if committed {
            // The Single frame already committed; rebuild the Book view from
            // the same page instead of only relabeling a single-page state.
            self.display_mode = pending.restore;
            self.rotation = pending.rotation;
            self.selected = Some(pending.source.clone());
            self.displayed = Some(pending.source.clone());
            self.current_file = Some(pending.source.clone());
            self.sync_prefetch(ctx);
            let turns = pending.rotation.displayed;
            self.load_with_turns(ctx, pending.source, false, turns);
        } else {
            self.display_mode = pending.restore;
            self.selected = pending.selected;
            self.displayed = pending.displayed;
            self.current_file = pending.current_file;
            self.rotation.cancel();
            self.sync_prefetch(ctx);
        }
        ctx.request_repaint();
    }

    /// Puts the edited pixels on screen without claiming they are the file on disk.
    fn commit_edit_preview(&mut self, ctx: &Ctx) {
        let Some(edit) = self.edit_ui.as_ref() else {
            return;
        };
        let source = edit.source.clone();
        let metadata = Arc::clone(&edit.original_media.metadata);
        let pixels = Arc::clone(edit.session.preview());
        let media = Arc::new(model::LoadedMedia {
            source,
            frames: vec![model::MediaFrame {
                pixels,
                delay: Duration::ZERO,
            }],
            loop_mode: model::LoopMode::Once,
            metadata,
        });
        let cancelled = AtomicBool::new(false);
        let prepared = prepare_frame(media, 0, 0, false, self.tile_cap(), &cancelled);
        match prepared {
            Ok(prepared) => {
                self.candidate = Some(Candidate {
                    revision: self.loader.revision,
                    image: prepared,
                    painted_frame: None,
                });
                self.commit_candidate(ctx);
            }
            Err(error) => {
                let message = self.text().edit_failed(&error);
                self.set_feedback(FeedbackKind::Error, message, ctx);
            }
        }
        self.sync_prefetch(ctx);
        ctx.request_repaint();
    }

    fn apply_edit_op(&mut self, op: edit::EditOp, ctx: &Ctx) {
        let result = self.edit_ui.as_mut().and_then(|edit| {
            if edit.confirm.is_some() || edit.saving.is_some() {
                None
            } else {
                Some(edit.session.apply(op))
            }
        });
        match result {
            Some(Ok(())) => {
                // A successful op can change dimensions; a stale crop box would lie.
                if let Some(edit) = self.edit_ui.as_mut() {
                    edit.crop = None;
                }
                self.commit_edit_preview(ctx);
            }
            Some(Err(error)) => {
                let message = edit_error_text(self.text(), error);
                self.set_feedback(FeedbackKind::Error, message, ctx);
            }
            None => {}
        }
    }

    /// How many frames the edited file has.
    fn edit_frames(&self) -> usize {
        self.edit_ui
            .as_ref()
            .map_or(0, |edit| edit.original_media.frames.len())
    }

    /// Shows the neighbouring frame under the current edits, wrapping around.
    fn step_edit_frame(&mut self, forward: bool, ctx: &Ctx) {
        let count = self.edit_frames();
        let Some(edit) = self
            .edit_ui
            .as_mut()
            .filter(|edit| edit.confirm.is_none() && edit.saving.is_none())
        else {
            return;
        };
        if count < 2 {
            return;
        }
        edit.frame = (edit.frame + if forward { 1 } else { count - 1 }) % count;
        let frame = Arc::clone(&edit.original_media.frames[edit.frame].pixels);
        edit.session.show_frame(frame);
        self.commit_edit_preview(ctx);
    }

    fn undo_edit(&mut self, ctx: &Ctx) {
        let undone = self.edit_ui.as_mut().is_some_and(|edit| {
            edit.confirm.is_none() && edit.saving.is_none() && edit.session.undo()
        });
        if undone {
            if let Some(edit) = self.edit_ui.as_mut() {
                edit.crop = None;
            }
            self.commit_edit_preview(ctx);
        }
    }

    fn crop_active(&self) -> bool {
        self.edit_ui
            .as_ref()
            .is_some_and(|edit| edit.crop.is_some())
    }

    /// Restores the pre-edit frame and layout; edited pixels are never written here.
    fn exit_edit(&mut self, ctx: &Ctx) {
        if self
            .edit_ui
            .as_ref()
            .is_some_and(|edit| edit.saving.is_some())
        {
            return;
        }
        let Some(edit) = self.edit_ui.take() else {
            return;
        };
        let dirty = edit.session.dirty();
        let source = edit.source.clone();
        let turns = edit.original_rotation.displayed;
        self.candidate = None;
        self.cancel_navigation();
        self.rotation = edit.original_rotation;
        self.media = Some(edit.original_media);
        self.tiled = edit.original_tiled;
        self.other_pages.clear();
        self.frame = edit.original_frame;
        self.playback = edit.original_playback;
        self.selected = Some(source.clone());
        self.displayed = Some(source.clone());
        self.current_file = Some(source.clone());
        self.dimensions = self
            .tiled
            .as_ref()
            .map(|tiled| tiled.dimensions)
            .unwrap_or((0, 0));
        self.display_mode = self.settings.reading_mode;
        if let Some(mode) = edit.restore_mode {
            self.settings.reading_mode = mode;
            self.sync_prefetch(ctx);
            self.load_with_turns(ctx, source, false, turns);
        } else {
            self.sync_prefetch(ctx);
        }
        if dirty {
            self.set_feedback(
                FeedbackKind::Success,
                self.text().edit_discarded.to_owned(),
                ctx,
            );
        }
        ctx.request_repaint();
    }

    fn enter_crop(&mut self) {
        let dimensions = self.dimensions;
        let Some(edit) = self.edit_ui.as_mut() else {
            return;
        };
        if edit.session.preview().width() == 0 || edit.session.preview().height() == 0 {
            return;
        }
        let rect = edit::PixelRect {
            x: 0,
            y: 0,
            w: dimensions.0,
            h: dimensions.1,
        };
        edit.crop = Some(CropState {
            rect,
            aspect: CropAspect::Free,
            drag: None,
        });
    }

    fn set_crop_aspect(&mut self, aspect: CropAspect) {
        let dimensions = self.dimensions;
        let Some(crop) = self.edit_ui.as_mut().and_then(|edit| edit.crop.as_mut()) else {
            return;
        };
        crop.aspect = aspect;
        crop.rect = edit::aspect_fit(crop.rect, aspect.ratio(dimensions), dimensions);
    }

    fn apply_crop(&mut self, ctx: &Ctx) {
        if self
            .edit_ui
            .as_ref()
            .is_some_and(|edit| edit.confirm.is_some() || edit.saving.is_some())
        {
            return;
        }
        let rect = self
            .edit_ui
            .as_mut()
            .and_then(|edit| edit.crop.take())
            .map(|crop| crop.rect);
        // Selecting everything is not an edit.
        if let Some(rect) = rect.filter(|rect| (rect.w, rect.h) != self.dimensions) {
            self.apply_edit_op(edit::EditOp::Crop(rect), ctx);
        }
    }

    fn request_save_overwrite(&mut self, ctx: &Ctx) {
        let Some(edit) = self.edit_ui.as_ref() else {
            return;
        };
        if edit.confirm.is_some() {
            return;
        }
        if edit.saving.is_some() {
            self.set_feedback(
                FeedbackKind::Progress,
                self.text().saving_image.to_owned(),
                ctx,
            );
            return;
        }
        let Some(source) = self.edit_ui.as_ref().map(|edit| edit.source.clone()) else {
            return;
        };
        if source.is_archive() {
            self.set_feedback(
                FeedbackKind::Error,
                self.text().archive_cannot_overwrite.to_owned(),
                ctx,
            );
            return;
        }
        let path = source.path().to_path_buf();
        let Some(format) = export::format_for_path(&path) else {
            let message = self.text().format_cannot_overwrite.to_owned();
            self.set_feedback(FeedbackKind::Error, message, ctx);
            return;
        };
        self.ask_before_save(path, format, true);
    }

    fn save_facts(&self, edit: &EditUi, format: export::ExportFormat) -> SaveFacts {
        let metadata = &edit.original_media.metadata;
        SaveFacts {
            format,
            transparent: format == export::ExportFormat::Jpeg
                && export::has_transparency(edit.session.preview()),
            animated: edit.original_media.frames.len() > 1,
            lossless: format == export::ExportFormat::Jpeg
                && metadata
                    .jpeg
                    .as_ref()
                    .is_some_and(|jpeg| jpeg.allows(edit.session.pose())),
            details: metadata.has_details().then_some(self.settings.keep_details),
        }
    }

    fn ask_before_save(&mut self, path: PathBuf, format: export::ExportFormat, overwrite: bool) {
        let Some(edit) = self.edit_ui.as_ref() else {
            return;
        };
        let facts = self.save_facts(edit, format);
        let confirm = SaveConfirm {
            rows: save_warning_rows(self.text(), &facts, overwrite),
            quality: format == export::ExportFormat::Jpeg && !facts.lossless,
            path,
            format,
            overwrite,
        };
        self.confirm_control = CONFIRM_CANCEL;
        if let Some(edit) = self.edit_ui.as_mut() {
            edit.confirm = Some(confirm);
        }
    }

    fn save_as(&mut self, ctx: &Ctx) {
        let Some(edit) = self.edit_ui.as_ref() else {
            return;
        };
        if edit.confirm.is_some() {
            return;
        }
        if edit.saving.is_some() {
            self.set_feedback(
                FeedbackKind::Progress,
                self.text().saving_image.to_owned(),
                ctx,
            );
            return;
        }
        let source = edit.source.clone();
        let name = export::default_file_name(&source.display_name());
        // Archives suggest their own folder; the user can still go elsewhere.
        let directory = source
            .path()
            .parent()
            .map_or_else(PathBuf::new, Path::to_path_buf);
        ctx.command(Command::PickSave { directory, name });
    }

    /// The answer to [`Command::PickSave`]. The dialog does not block the
    /// window, so the session may have changed since it opened.
    pub fn save_as_picked(&mut self, path: PathBuf, ctx: &Ctx) {
        if self.collage.open {
            self.save_collage_to(path, ctx);
            return;
        }
        if self.frames.open {
            self.save_frames_to(path, ctx);
            return;
        }
        let Some(edit) = self
            .edit_ui
            .as_ref()
            .filter(|edit| edit.confirm.is_none() && edit.saving.is_none())
        else {
            return;
        };
        let source = edit.source.clone();
        let Some(format) = export::format_for_path(&path) else {
            let message = self.text().unknown_save_format(&path.display().to_string());
            self.set_feedback(FeedbackKind::Error, message, ctx);
            return;
        };
        // Save As onto the frozen source is the overwrite transaction, never a
        // plain copy that skips cache invalidation.
        if same_save_target(&path, source.path()) {
            if source.is_archive() {
                self.set_feedback(
                    FeedbackKind::Error,
                    self.text().archive_cannot_overwrite.to_owned(),
                    ctx,
                );
                return;
            }
            self.ask_before_save(path, format, true);
            return;
        }
        let facts = self.save_facts(edit, format);
        if !save_risks(self.text(), &facts).is_empty() {
            self.ask_before_save(path, format, false);
            return;
        }
        self.start_save(path, format, false, ctx);
    }

    fn start_save(
        &mut self,
        path: PathBuf,
        format: export::ExportFormat,
        overwrite: bool,
        ctx: &Ctx,
    ) {
        if self.close_state.requested {
            self.set_feedback(
                FeedbackKind::Error,
                self.text().save_blocked_closing.to_owned(),
                ctx,
            );
            return;
        }
        let Some(edit) = self.edit_ui.as_mut() else {
            return;
        };
        if edit.saving.is_some() {
            return;
        }
        let pixels = Arc::clone(edit.session.preview());
        let quality = edit.quality;
        let pose = edit.session.pose();
        let media = Arc::clone(&edit.original_media);
        let details = self.settings.keep_details;
        let (sender, receiver) = mpsc::channel();
        let repaint = ctx.clone();
        let target = path.clone();
        std::thread::spawn(move || {
            let result = write_edited(&target, &media, pose, &pixels, format, quality, details);
            let _ = sender.send(result.map_err(|error| error.to_string()));
            repaint.request_repaint();
        });
        edit.saving = Some(SaveJob {
            receiver,
            overwrite,
            path,
        });
        self.set_feedback(
            FeedbackKind::Progress,
            self.text().saving_image.to_owned(),
            ctx,
        );
    }

    fn poll_save(&mut self, ctx: &Ctx) {
        let Some(edit) = self.edit_ui.as_mut() else {
            return;
        };
        let Some(job) = edit.saving.as_ref() else {
            return;
        };
        let outcome = match job.receiver.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return,
            Err(mpsc::TryRecvError::Disconnected) => Err("save worker stopped".to_owned()),
        };
        let overwrite = job.overwrite;
        let path = job.path.clone();
        let source = edit.source.clone();
        edit.saving = None;
        let success = outcome.is_ok();
        match outcome {
            Ok(lossless) if overwrite => self.finish_overwrite(lossless, ctx),
            Ok(lossless) => {
                let mut message = self.text().saved_as(&path.display().to_string());
                if lossless {
                    message.push_str(self.text().saved_lossless);
                }
                let same_directory =
                    !source.is_archive() && source.path().parent() == path.parent();
                if same_directory {
                    message.push_str(self.text().reopen_folder);
                }
                self.set_feedback(FeedbackKind::Success, message, ctx);
            }
            Err(error) => {
                let message = self.text().export_failed(&error);
                self.set_feedback(FeedbackKind::Error, message, ctx);
            }
        }
        // A close requested during the write waits for the result; failure keeps
        // the window open so the user can retry.
        if self.close_after_save {
            self.close_after_save = false;
            if success {
                self.request_close(ctx);
            }
        }
    }

    /// After a successful overwrite the disk is the only truth: drop caches and re-decode.
    /// Reads the thumbnails again after files have changed.
    fn reset_thumbnails(&mut self) {
        self.thumb_generation = self.thumb_generation.wrapping_add(1);
        self.thumb_textures.clear();
        self.thumb_requests.clear();
        self.thumb_visible.clear();
        self.thumb_stable = 0;
    }

    fn finish_overwrite(&mut self, lossless: bool, ctx: &Ctx) {
        let Some(edit) = self.edit_ui.take() else {
            return;
        };
        let source = edit.source.clone();
        self.prefetch.forget_paths(std::slice::from_ref(&source));
        if let Some(index) = source_index(Some(&source), &self.siblings) {
            self.page_dimensions.remove(&index);
        }
        self.reset_thumbnails();
        self.settings.reading_mode = edit.restore_mode.unwrap_or(self.settings.reading_mode);
        self.display_mode = self.settings.reading_mode;
        // The edited page already contains its baked rotation on disk; reload
        // it at turns=0. A Book spread is rebuilt as a whole, so applying the
        // old turns there would rotate every page a second time.
        self.load(ctx, source, false);
        self.reveal_thumbnails();
        let mut message = self.text().saved.to_owned();
        if lossless {
            message.push_str(self.text().saved_lossless);
        }
        self.set_feedback(FeedbackKind::Success, message, ctx);
    }

    fn perform(&mut self, action: Action, viewport: Rect, ctx: &Ctx) {
        // The hidden picture must not change behind a collage or frames.
        let own = match action {
            Action::Collage => self.collage.open,
            Action::Frames => self.frames.open,
            Action::Fullscreen | Action::Close => true,
            _ => false,
        };
        if self.arranging() && !own {
            return;
        }
        if self.editing()
            && matches!(
                action,
                Action::Previous
                    | Action::Next
                    | Action::JumpFiles(_)
                    | Action::Pan { .. }
                    | Action::Playback
                    | Action::ToggleMode
                    | Action::WideToggle
                    | Action::First
                    | Action::Last
                    | Action::Open
                    | Action::Settings
            )
        {
            return;
        }
        match action {
            Action::Previous => self.enqueue_navigation(Navigation::Previous, ctx),
            Action::Next => self.enqueue_navigation(Navigation::Next, ctx),
            Action::JumpFiles(delta) => self.enqueue_navigation(Navigation::JumpFiles(delta), ctx),
            Action::Pan { vertical, forward } => self.arrow(vertical, forward, viewport, ctx),
            Action::ZoomIn => self.zoom_by(1.25, None, viewport, ctx),
            Action::ZoomOut => self.zoom_by(0.8, None, viewport, ctx),
            Action::Fit => {
                self.zoom = Zoom::Fit;
                self.pan = [0., 0.];
                ctx.request_repaint();
            }
            Action::Actual => {
                self.zoom = Zoom::Actual;
                self.pan = [0., 0.];
                ctx.request_repaint();
            }
            Action::RotateLeft | Action::RotateRight => {
                let clockwise = matches!(action, Action::RotateRight);
                if self.editing() {
                    let op = if clockwise {
                        edit::EditOp::RotateCw
                    } else {
                        edit::EditOp::RotateCcw
                    };
                    self.apply_edit_op(op, ctx);
                } else if !self.loading_file && self.media.is_some() {
                    self.rotation.request(clockwise);
                    self.error = None;
                    let now = self.epoch.elapsed();
                    if self.display_mode == ReadingMode::Book {
                        self.book_rotation_resume = self.book_rotation_resume
                            || self
                                .spread_playback
                                .as_ref()
                                .is_some_and(|spread| spread.any_playing(now));
                        if let Some(spread) = &mut self.spread_playback {
                            spread.pause(now);
                        }
                    } else {
                        self.book_rotation_resume = false;
                    }
                    let frame = self
                        .playback
                        .as_ref()
                        .map(|clock| clock.position(now).frame)
                        .unwrap_or(self.frame);
                    self.request_frame(ctx, frame);
                }
            }
            Action::Playback => self.toggle_playback(ctx),
            Action::Fullscreen => self.toggle_fullscreen(ctx),
            Action::Escape => {
                if self.edit_pending.is_some() {
                    self.cancel_pending_edit(ctx);
                    return;
                }
                if let Some(edit) = self.edit_ui.as_mut() {
                    if edit.confirm.is_some() {
                        edit.confirm = None;
                        ctx.request_repaint();
                        return;
                    }
                    if edit.crop.is_some() {
                        edit.crop = None;
                        ctx.request_repaint();
                        return;
                    }
                }
                if self.editing() {
                    self.exit_edit(ctx);
                    return;
                }
                if !self.navigation.is_idle() {
                    self.cancel_navigation();
                    self.sync_prefetch(ctx);
                    ctx.request_repaint();
                } else if self.fullscreen {
                    self.toggle_fullscreen(ctx);
                }
            }
            Action::Open => self.open(ctx),
            Action::Copy => self.copy_current_view(ctx),
            Action::First => self.edge(false, ctx),
            Action::Last => self.edge(true, ctx),
            Action::Close => self.request_close(ctx),
            Action::Settings => self.open_settings(ctx),
            Action::ToggleMode => self.toggle_reading_mode(ctx),
            Action::WideToggle => self.toggle_wide_page(ctx),
            Action::Edit => {
                if self.editing() {
                    let blocked = self
                        .edit_ui
                        .as_ref()
                        .is_some_and(|edit| edit.confirm.is_some() || edit.saving.is_some());
                    if !blocked {
                        self.enter_crop();
                    }
                } else {
                    self.request_edit(true, ctx);
                }
            }
            Action::Collage => self.toggle_collage(ctx),
            Action::Frames => self.toggle_frames(ctx),
            Action::UndoEdit => self.undo_edit(ctx),
            Action::FlipHorizontal => {
                self.apply_edit_op(edit::EditOp::FlipHorizontal, ctx);
            }
            Action::FlipVertical => {
                self.apply_edit_op(edit::EditOp::FlipVertical, ctx);
            }
            Action::Rename => self.ask_for_file_action(true, ctx),
            Action::Trash => self.ask_for_file_action(false, ctx),
            Action::SaveOverwrite => self.request_save_overwrite(ctx),
            Action::SaveAs => self.save_as(ctx),
            Action::CropApply => self.apply_crop(ctx),
            Action::CropCancel => {
                if let Some(edit) = self.edit_ui.as_mut() {
                    edit.crop = None;
                }
            }
            Action::EditExit => self.exit_edit(ctx),
        }
    }

    /// One key press. Whatever owns the keyboard (settings, the save
    /// confirmation) sees it alone; viewer shortcuts never leak through.
    pub fn key_pressed(&mut self, key: Key, modifiers: Modifiers, repeat: bool, ctx: &Ctx) {
        if self.settings_draft.is_some() {
            if let Some(action) = settings_key_action(key, modifiers) {
                self.perform_settings_key(action, ctx);
                ctx.request_repaint();
            }
            return;
        }
        if self.files.dialog.is_some() {
            if !repeat {
                self.file_dialog_key(key, ctx);
            }
            return;
        }
        if self.save_confirm().is_some() {
            if let Some(action) = confirm_key_action(key, modifiers) {
                self.perform_confirm_key(action, ctx);
                ctx.request_repaint();
            }
            return;
        }
        if self.collage.open && self.collage_key(key, modifiers, repeat, ctx) {
            ctx.request_repaint();
            return;
        }
        if self.frames.open && self.frames_key(key, modifiers, repeat, ctx) {
            ctx.request_repaint();
            return;
        }
        if let Some(action) = key_action(key, modifiers)
            && (action_allows_repeat(action) || !repeat)
        {
            self.perform(action, self.viewport, ctx);
            ctx.request_repaint();
        }
    }

    fn perform_settings_key(&mut self, action: SettingsKey, ctx: &Ctx) {
        match action {
            SettingsKey::Next => {
                self.settings_control = next_settings_control(self.settings_control, false)
            }
            SettingsKey::Previous => {
                self.settings_control = next_settings_control(self.settings_control, true)
            }
            SettingsKey::Decrease => self.step_setting(self.settings_control, false),
            SettingsKey::Increase => self.step_setting(self.settings_control, true),
            SettingsKey::Activate => self.activate_setting(ctx),
            SettingsKey::Cancel => self.close_settings(ctx),
            SettingsKey::CloseWindow => self.request_close(ctx),
        }
    }

    fn save_confirm(&self) -> Option<&SaveConfirm> {
        self.edit_ui.as_ref()?.confirm.as_ref()
    }

    fn perform_confirm_key(&mut self, action: ConfirmKey, ctx: &Ctx) {
        let jpeg = self.save_confirm().is_some_and(|confirm| confirm.quality);
        match action {
            ConfirmKey::Move(backwards) => {
                let step = if backwards { CONFIRM_COUNT - 1 } else { 1 };
                self.confirm_control = (self.confirm_control + step) % CONFIRM_COUNT;
                if self.confirm_control == CONFIRM_QUALITY && !jpeg {
                    self.confirm_control = (self.confirm_control + step) % CONFIRM_COUNT;
                }
            }
            ConfirmKey::Step(increase) => {
                if jpeg && self.confirm_control == CONFIRM_QUALITY {
                    self.step_quality(increase);
                }
            }
            ConfirmKey::Activate => match self.confirm_control {
                CONFIRM_CANCEL => self.cancel_save(ctx),
                CONFIRM_REPLACE => self.confirm_save(ctx),
                _ => {}
            },
            ConfirmKey::Cancel => self.cancel_save(ctx),
        }
    }

    fn step_quality(&mut self, increase: bool) {
        if let Some(edit) = self.edit_ui.as_mut() {
            let quality = step_value(
                u64::from(edit.quality),
                increase,
                5,
                u64::from(export::JPEG_QUALITY_MAX),
            ) as u8;
            edit.quality = quality.max(export::JPEG_QUALITY_MIN);
        }
    }

    fn cancel_save(&mut self, ctx: &Ctx) {
        if let Some(edit) = self.edit_ui.as_mut() {
            edit.confirm = None;
        }
        ctx.request_repaint();
    }

    /// The only path from a confirmation to a write.
    fn confirm_save(&mut self, ctx: &Ctx) {
        if self.close_state.requested {
            return;
        }
        if let Some(confirm) = self.edit_ui.as_mut().and_then(|edit| edit.confirm.take()) {
            self.start_save(confirm.path, confirm.format, confirm.overwrite, ctx);
        }
    }

    pub fn canvas_wheel(&mut self, pos: Pos2, points: f32, ctx: &Ctx) {
        if self.collage.open {
            self.collage_wheel(pos, (points * 0.005).clamp(-1., 1.).exp(), ctx);
            return;
        }
        if self.tiled.is_none() || points == 0. || self.frames.open {
            return;
        }
        let center = self.viewport.center();
        let factor = (points * 0.005).clamp(-1., 1.).exp();
        self.zoom_by(
            factor,
            Some([pos.x - center.x, pos.y - center.y]),
            self.viewport,
            ctx,
        );
    }

    pub fn canvas_press(&mut self, pos: Pos2, clicks: usize, ctx: &Ctx) {
        if self.collage.open {
            self.collage_press(pos, clicks, ctx);
            return;
        }
        if self.tiled.is_none() || self.frames.open {
            return;
        }
        if clicks == 2 && self.reset_crop() {
            self.canvas_press = None;
        } else {
            self.canvas_press = Some(CanvasPress {
                start: pos,
                last: pos,
                moved: false,
            });
        }
        ctx.request_repaint();
    }

    /// Pointer motion over the window; a gesture keeps going outside the canvas.
    pub fn pointer_moved(&mut self, pos: Pos2, pressed: bool, ctx: &Ctx) {
        if self.crop_active() {
            ctx.request_repaint();
        }
        self.pointer = Some(pos);
        if !pressed {
            // The release happened outside the window.
            self.pointer_released(None, ctx);
            return;
        }
        if let Some((press, _)) = &mut self.strip_press {
            press.moved |= (pos.x - press.start).abs() > DRAG_SLOP;
            if press.moved {
                let offset = press.offset - (pos.x - press.start);
                self.set_thumb_offset(offset, ctx);
                ctx.request_repaint();
            }
            return;
        }
        self.collage_moved(pos, pressed, ctx);
        let Some(mut press) = self.canvas_press else {
            return;
        };
        let was_moved = press.moved;
        press.moved |= press.start.distance_sq(pos) > DRAG_SLOP * DRAG_SLOP;
        if press.moved {
            if self.crop_active() {
                if !was_moved {
                    self.start_crop_drag(press.start, ctx);
                }
                self.drag_crop(pos, ctx);
            } else {
                self.pan[0] += pos.x - press.last.x;
                self.pan[1] += pos.y - press.last.y;
            }
            press.last = pos;
            ctx.request_repaint();
        }
        self.canvas_press = Some(press);
    }

    /// `strip` is the release position inside the strip, if it is there.
    pub fn pointer_released(&mut self, strip: Option<f32>, ctx: &Ctx) {
        self.collage_released();
        if self.canvas_press.take().is_some() {
            if let Some(crop) = self.edit_ui.as_mut().and_then(|edit| edit.crop.as_mut()) {
                crop.drag = None;
            }
            ctx.request_repaint();
        }
        if let Some((press, target)) = self.strip_press.take()
            && !press.moved
            && let (Some(x), Some(target)) = (strip, target)
            && let Some(index) = cell_at(self.thumb_offset, x, self.siblings.len())
            && self.siblings[index] == target
        {
            self.strip_clicked(target, ctx);
        }
    }

    pub fn strip_pressed(&mut self, x: f32) {
        if self.opening.is_some() || self.edit_pending.is_some() {
            return;
        }
        let target = cell_at(self.thumb_offset, x, self.siblings.len())
            .map(|index| self.siblings[index].clone());
        let press = StripPress {
            start: x,
            offset: self.thumb_offset,
            moved: false,
        };
        self.strip_press = Some((press, target));
    }

    fn strip_clicked(&mut self, source: SourceRef, ctx: &Ctx) {
        if self.collage.open {
            self.fill_collage_cell(self.collage.active, source, ctx);
            return;
        }
        if self.frames.open {
            self.load_frames(vec![source], ctx);
            return;
        }
        self.load(ctx, source, false);
    }

    fn canvas_transform(&self, ctx: &Ctx) -> viewer::CanvasTransform {
        let dpi = ctx.pixels_per_point();
        let center = self.viewport.center();
        let scale = self.scale_for(self.zoom, self.dimensions, self.viewport.size(), dpi);
        viewer::CanvasTransform::new([center.x, center.y], self.dimensions, scale, self.pan, dpi)
    }

    /// The crop selection in window points: `[x, y, width, height]`.
    fn crop_screen(&self, ctx: &Ctx) -> Option<[f32; 4]> {
        let rect = self.edit_ui.as_ref()?.crop.as_ref()?.rect;
        Some(viewer::image_rect_to_screen(
            self.canvas_transform(ctx),
            [rect.x as f32, rect.y as f32, rect.w as f32, rect.h as f32],
        ))
    }

    fn reset_crop(&mut self) -> bool {
        let dimensions = self.dimensions;
        let Some(crop) = self.edit_ui.as_mut().and_then(|edit| edit.crop.as_mut()) else {
            return false;
        };
        crop.rect = edit::aspect_fit(
            edit::PixelRect {
                x: 0,
                y: 0,
                w: dimensions.0,
                h: dimensions.1,
            },
            crop.aspect.ratio(dimensions),
            dimensions,
        );
        crop.drag = None;
        true
    }

    fn start_crop_drag(&mut self, pos: Pos2, ctx: &Ctx) {
        let Some(screen) = self.crop_screen(ctx) else {
            return;
        };
        let transform = self.canvas_transform(ctx);
        let anchor = viewer::screen_to_image(transform, [pos.x, pos.y]);
        let handle = crop_handle_at(screen, pos, crop_handle_size(ctx.pixels_per_point()));
        let dimensions = self.dimensions;
        let Some(crop) = self.edit_ui.as_mut().and_then(|edit| edit.crop.as_mut()) else {
            return;
        };
        let origin = crop.rect;
        // Cropping starts with everything selected; there is nothing to move
        // then, so a drag draws the first selection.
        let whole = (origin.w, origin.h) == dimensions;
        crop.drag = Some(if let Some(handle) = handle {
            CropDrag::Resize {
                handle,
                origin,
                anchor,
            }
        } else if !whole && screen_rect(screen).contains(pos) {
            CropDrag::Move { origin, anchor }
        } else {
            CropDrag::New { anchor }
        });
    }

    fn drag_crop(&mut self, pos: Pos2, ctx: &Ctx) {
        let point = viewer::screen_to_image(self.canvas_transform(ctx), [pos.x, pos.y]);
        let dimensions = self.dimensions;
        let Some(crop) = self.edit_ui.as_mut().and_then(|edit| edit.crop.as_mut()) else {
            return;
        };
        let Some(drag) = crop.drag else {
            return;
        };
        let hold = crop.aspect.ratio(dimensions);
        crop.rect = match drag {
            CropDrag::New { anchor } => edit::aspect_fit(
                crop_rect_from_points(anchor, point, dimensions),
                hold,
                dimensions,
            ),
            CropDrag::Move { origin, anchor } => moved_crop(origin, anchor, point, dimensions),
            CropDrag::Resize {
                handle,
                origin,
                anchor,
            } => edit::aspect_fit(
                resize_crop(
                    origin,
                    handle,
                    [point[0] - anchor[0], point[1] - anchor[1]],
                    dimensions,
                ),
                hold,
                dimensions,
            ),
        };
    }

    fn canvas_cursor(&self, ctx: &Ctx) -> Option<Cursor> {
        if self.collage.open {
            return self.collage_dragging().then_some(Cursor::Grabbing);
        }
        if self.frames.open {
            return None;
        }
        self.tiled.as_ref()?;
        let dragging = self.canvas_press.is_some_and(|press| press.moved);
        if dragging {
            return Some(Cursor::Grabbing);
        }
        let Some(screen) = self.crop_screen(ctx) else {
            return Some(Cursor::Grab);
        };
        let Some(pos) = self.pointer else {
            return Some(Cursor::Crosshair);
        };
        let whole = self.edit_ui.as_ref().is_some_and(|edit| {
            edit.crop
                .as_ref()
                .is_some_and(|crop| (crop.rect.w, crop.rect.h) == self.dimensions)
        });
        Some(
            if let Some(handle) =
                crop_handle_at(screen, pos, crop_handle_size(ctx.pixels_per_point()))
            {
                crop_cursor(handle)
            } else if !whole && screen_rect(screen).contains(pos) {
                Cursor::Grab
            } else {
                Cursor::Crosshair
            },
        )
    }

    /// Everything that happens once per output frame, before painting.
    pub fn logic(&mut self, ctx: &Ctx) {
        if let Err(error) = self.flush_progress(ctx, false) {
            self.set_feedback(
                FeedbackKind::Error,
                self.text().progress_save_failed(&error),
                ctx,
            );
        }
        self.expire_feedback(ctx);
        self.poll_saves(ctx);
        if let Some(path) = self.initial.take() {
            self.request_open(path, ctx);
        }
        self.poll_opening(ctx);
        self.poll_workers(ctx);
        self.advance_frames(ctx);
        self.resolve_pending_edit(ctx);
        self.poll_save(ctx);
        self.poll_collage(ctx);
        self.poll_frames(ctx);
        self.poll_file_action(ctx);
        self.fill_cached_dimensions();
        self.tick(ctx);
        self.sync_prefetch(ctx);
        self.poll_thumbnails(ctx);
    }

    pub fn modal_open(&self) -> bool {
        self.settings_draft.is_some()
            || self.save_confirm().is_some()
            || self.files.dialog.is_some()
    }

    pub fn picked_open(&mut self, purpose: PickPurpose, paths: Vec<PathBuf>, ctx: &Ctx) {
        if purpose == PickPurpose::Frame {
            if self.frames.open {
                self.add_frame_files(&paths, ctx);
            }
            return;
        }
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        match purpose {
            PickPurpose::Frame => {}
            PickPurpose::Open => self.drop_files(vec![path], ctx),
            PickPurpose::CollageCell(index) => {
                if self.collage.open {
                    self.add_collage_file(index, path, ctx);
                }
            }
        }
    }

    /// The pill over the picture: loading, editing or rotating.
    fn badge(&self) -> Option<(String, BadgeTone)> {
        // While cropping it would sit on the corner handles, and the crop frame
        // already says the app is in edit mode.
        if self.tiled.is_none() || self.crop_active() || self.arranging() {
            return None;
        }
        let text = self.text();
        if let Some(opening) = &self.opening {
            let name = source_label(&SourceRef::file(&opening.path));
            Some((text.opening_file(&name), BadgeTone::Quiet))
        } else if self.loading_file {
            let message = self.selected.as_ref().map_or_else(
                || text.opening_image.to_owned(),
                |source| text.opening_file(&source_label(source)),
            );
            Some((message, BadgeTone::Quiet))
        } else if let Some(edit) = &self.edit_ui {
            Some(if edit.session.dirty() {
                (text.editing_unsaved.to_owned(), BadgeTone::Warning)
            } else {
                (text.editing.to_owned(), BadgeTone::Accent)
            })
        } else if self.rotation.requested != self.rotation.displayed {
            Some((text.rotating.to_owned(), BadgeTone::Quiet))
        } else {
            None
        }
    }

    /// The strip's measured width; a resize brings the shown item back in view.
    pub fn set_strip_width(&mut self, width: f32) {
        if (self.thumb_width - width).abs() > 0.5 {
            self.thumb_width = width;
            self.reveal_thumbnails();
            self.thumb_stable = 0;
        }
    }

    /// The frames mode takes all of them, everything else the first.
    pub fn drop_files(&mut self, paths: Vec<PathBuf>, ctx: &Ctx) {
        if self.frames.open {
            self.add_frame_files(&paths, ctx);
            return;
        }
        let Some(path) = paths.into_iter().next() else {
            return;
        };
        if self.collage.open {
            self.add_collage_file(self.collage.active, path, ctx);
            return;
        }
        if self.settings_draft.is_none() && !self.editing() {
            self.request_open(path, ctx);
        }
    }

    /// Records which pages this frame put on screen, so the commit and the next
    /// queued step wait for a later one. True while such a wait is pending.
    pub fn frame_painted(&mut self, ctx: &Ctx) -> bool {
        if let Some(candidate) = &mut self.candidate {
            candidate.painted_frame = Some(ctx.frame());
            true
        } else if let Some(nav) = &mut self.nav {
            nav.shown_frame.get_or_insert(ctx.frame());
            true
        } else {
            false
        }
    }

    /// Final chance to keep the reading position when the app quits without
    /// closing its window first.
    pub fn quitting(&mut self, ctx: &Ctx) {
        let _ = self.flush_progress(ctx, true);
    }

    /// Defers closing until the running image save reports a result.
    fn save_delays_close(&mut self, ctx: &Ctx) -> bool {
        if !self
            .edit_ui
            .as_ref()
            .is_some_and(|edit| edit.saving.is_some())
            && !self.collage.saving
            && !self.frames.saving
            && !self.files.running()
        {
            return false;
        }
        self.close_after_save = true;
        ctx.request_repaint();
        true
    }

    /// Closes, or waits for a running save and reports why. Both the shortcut
    /// and the window's own close button end here; the button is always vetoed
    /// first, because closing is a queued [`Command`].
    pub fn request_close(&mut self, ctx: &Ctx) {
        if self.save_delays_close(ctx) {
            return;
        }
        self.cancel_navigation();
        let close = self.close_state.request(self.save_revision);
        let progress_error = self.flush_progress_for_close(ctx);
        if close {
            self.close_pending_notice = false;
            ctx.command(Command::Close);
        } else {
            if self.settings_draft.is_some() {
                self.close_settings(ctx);
            }
            if !self.close_pending_notice {
                self.close_pending_notice = true;
                if !progress_error {
                    self.set_feedback(
                        FeedbackKind::Progress,
                        self.text().saving_before_close.to_owned(),
                        ctx,
                    );
                }
            }
        }
        ctx.request_repaint();
    }

    fn position(&self) -> Option<usize> {
        source_index(self.selected.as_ref(), &self.siblings)
    }

    fn neighbor(&self, next: bool) -> Option<SourceRef> {
        let index = self.position()?;
        let index = if self.settings.reading_mode == ReadingMode::Single {
            adjacent_index(index, self.siblings.len(), next)?
        } else {
            let action = if next {
                Navigation::Next
            } else {
                Navigation::Previous
            };
            self.layout().destination(index, action)?
        };
        self.siblings.get(index).cloned()
    }

    fn display_name(&self) -> String {
        let names: Vec<_> = self.displayed_paths().iter().map(source_label).collect();
        let text = self.text();
        if names.is_empty() {
            self.selected
                .as_ref()
                .map(source_label)
                .unwrap_or_else(|| text.image_viewer.into())
        } else {
            text.image_names(&names)
        }
    }

    fn position_label(&self) -> String {
        self.position()
            .map(|index| {
                let pages = self.layout().pages(index);
                if let Some(last) = pages.last().filter(|last| **last != index) {
                    format!("{}–{} / {}", index + 1, last + 1, self.siblings.len())
                } else {
                    format!("{} / {}", index + 1, self.siblings.len())
                }
            })
            .unwrap_or_else(|| "—".into())
    }

    fn zoom_label(&self, ctx: &Ctx) -> String {
        if self.tiled.is_none() {
            return "—".into();
        }
        let dpi = ctx.pixels_per_point();
        format!(
            "{:.0}%",
            self.scale_for(self.zoom, self.dimensions, self.viewport.size(), dpi) * dpi * 100.
        )
    }

    fn status_text(&self) -> String {
        if self.collage.open {
            return self.collage_status();
        }
        if self.frames.open {
            return self.frames_status();
        }
        let name = self.selected.as_ref().map(source_label).unwrap_or_default();
        let text = self.text();
        if self.selected.is_some() && self.selected != self.displayed && !self.busy() {
            return text.could_not_open(&name, self.tiled.is_some());
        }
        if self.tiled.is_none() {
            return text.idle_read_only.into();
        }
        let mut status = text.dimensions(self.dimensions.0, self.dimensions.1);
        if self.display_mode == ReadingMode::Book {
            let pages = self
                .spread_playback
                .as_ref()
                .map_or(self.other_pages.len() + 1, |spread| spread.page_count());
            status.push_str(&text.book_pages(pages));
            let frames = self.book_frames();
            let counters: Vec<_> = self
                .displayed_media()
                .iter()
                .enumerate()
                .filter(|(_, media)| media.frames.len() > 1)
                .map(|(page, media)| {
                    format!(
                        "{}/{}",
                        frames.get(page).copied().unwrap_or(0) + 1,
                        media.frames.len()
                    )
                })
                .collect();
            if !counters.is_empty() {
                let state = if self.playing() {
                    text.playing
                } else if self.all_finished() {
                    text.finished
                } else {
                    text.paused
                };
                status.push_str(&text.book_gif(&counters.join(text.name_separator), state));
            }
        } else if let Some(media) = self.media.as_ref().filter(|media| media.frames.len() > 1) {
            let state = if self.playing() {
                text.playing
            } else if self
                .playback
                .as_ref()
                .is_some_and(|clock| clock.position(self.epoch.elapsed()).finished)
            {
                text.finished
            } else {
                text.paused
            };
            status.push_str(&text.single_gif(self.frame + 1, media.frames.len(), state));
        }
        status
    }

    fn resolve_pending_edit(&mut self, ctx: &Ctx) {
        let Some(pending) = self.edit_pending.as_ref() else {
            return;
        };
        if self.loading_file || self.busy() {
            return;
        }
        let media_matches = self
            .media
            .as_ref()
            .is_some_and(|media| media.source == pending.source);
        let source_ready = media_matches
            && self.selected.as_ref() == Some(&pending.source)
            && self.displayed.as_ref() == Some(&pending.source)
            && self.display_mode == ReadingMode::Single
            && self.other_pages.is_empty()
            && can_edit(&pending.source);
        if !source_ready {
            self.cancel_pending_edit(ctx);
            return;
        }
        let pending = self.edit_pending.take().expect("checked above");
        self.begin_edit(
            ctx,
            pending.rotation,
            Some(pending.restore),
            pending.source,
            pending.crop,
        );
    }
}

impl Drop for Oxeye {
    fn drop(&mut self) {
        self.cancel_navigation();
        self.thumbnails.shutdown();
        self.prefetch.shutdown();
    }
}

mod collage_file;
mod collage_mode;
mod file_actions;
mod frames_mode;
#[cfg(test)]
mod tests;
mod ui;

pub use ui::run;
