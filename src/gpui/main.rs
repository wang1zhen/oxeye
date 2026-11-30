//! Oxeye's GPUI viewer: open picker, folder-order browsing and the bottom
//! preview strip.
//!
//! The command line, a file drop or the platform open dialog starts an
//! explicit open: one background job scans the folder and decodes the image,
//! and both land on the same latest completion. Page Up/Down and strip clicks
//! move through the committed folder order without rescanning it; no step
//! wraps. Only visible tiles and visible strip cells become `RenderImage`s.
//! The strip hides and shows as local viewer state and is never written to
//! settings. There is no animation, editing or disk writing here.

#[allow(dead_code)]
#[path = "../model.rs"]
mod model;
#[allow(dead_code)]
#[path = "../preload.rs"]
mod preload;
mod preview_strip;
#[allow(dead_code)]
#[path = "../settings.rs"]
mod settings;
mod state;
#[allow(dead_code)]
#[path = "../thumb_ui.rs"]
mod thumb_ui;
#[allow(dead_code)]
#[path = "../thumbnails.rs"]
mod thumbnails;
mod thumbs;
#[allow(dead_code)]
#[path = "../viewer.rs"]
mod viewer;

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

use gpui::{
    AnyElement, App, Bounds, Context, ExternalPaths, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, PathPromptOptions, Render,
    RenderImage, ScrollEvent, TitlebarOptions, Window, WindowBounds, WindowOptions, div, img,
    prelude::*, px, rgb, size,
};
use image::RgbaImage;
use preview_strip::PreviewStrip;
use state::{FolderCursor, LoadGeneration, RequestId};
use thumb_ui::STRIP_HEIGHT;
use viewer::{TileGeometry, intersects};

const TOOLBAR_H: f32 = 44.;
/// Pointer travel below this still counts as a click, not a strip drag.
const DRAG_SLOP: f32 = 2.;
/// Strip refresh interval while it is visible; the worker wakes it by revision.
const THUMB_POLL: Duration = Duration::from_millis(150);
/// User zoom floor. A fit view may legitimately be smaller than this.
const MIN_SCALE: f32 = 0.02;
const MAX_SCALE: f32 = 32.;

const BG: u32 = 0x0D1015;
const PANEL: u32 = 0x151A22;
const BORDER: u32 = 0x2A3140;
const BUTTON: u32 = 0x1E2530;
const BUTTON_HOVER: u32 = 0x2A3342;
const TEXT: u32 = 0xE8E4DA;
const MUTED: u32 = 0x8B93A1;
const ACCENT: u32 = 0xF2B441;
const ERROR: u32 = 0xFF6B6B;

fn main() {
    std::panic::set_hook(Box::new(|info| eprintln!("GPUI_VIEWER_PANIC {info}")));
    let initial = std::env::args_os()
        .skip(1)
        .map(PathBuf::from)
        .find(|arg| !arg.to_string_lossy().starts_with('-'));

    application().run(move |cx| {
        let backend = backend_name(cx);
        eprintln!("GPUI_VIEWER_BACKEND backend={backend}");

        let bounds = Bounds::centered(None, size(px(1100.0), px(760.0)), cx);
        let opened = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Oxeye GPUI".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let viewer = cx.new(Viewer::new);
                let focus = viewer.read(cx).focus_handle.clone();
                window.focus(&focus, cx);
                if let Some(path) = initial {
                    viewer.update(cx, |viewer, cx| {
                        viewer.request_load(path, RequestKind::Explicit, cx)
                    });
                }
                viewer
            },
        );
        if let Err(error) = opened {
            eprintln!("GPUI_VIEWER_FAIL reason=open_window error={error:#}");
            std::process::exit(1);
        }
        cx.activate(true);
    });
}

fn application() -> gpui::Application {
    #[cfg(target_os = "linux")]
    let platform: std::rc::Rc<dyn gpui::Platform> = gpui_linux::current_platform(false);
    #[cfg(target_os = "macos")]
    let platform: std::rc::Rc<dyn gpui::Platform> =
        std::rc::Rc::new(gpui_macos::MacPlatform::new(false));
    #[cfg(target_os = "windows")]
    let platform: std::rc::Rc<dyn gpui::Platform> = std::rc::Rc::new(
        gpui_windows::WindowsPlatform::new(false).expect("failed to initialize Windows platform"),
    );
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    compile_error!("oxeye-gpui supports Linux, macOS and Windows");
    gpui::Application::with_platform(platform).with_quit_mode(gpui::QuitMode::LastWindowClosed)
}

fn backend_name(cx: &App) -> String {
    let compositor = cx.compositor_name();
    if compositor.is_empty() {
        std::env::consts::OS.into()
    } else {
        compositor.to_ascii_lowercase()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Zoom {
    Fit,
    Actual,
    Free(f32),
}

#[derive(Clone, Copy, Debug)]
struct ViewGeometry {
    /// Canvas rectangle in window points, below the toolbar.
    viewport: [f32; 4],
    /// Image top-left in window points.
    origin: [f32; 2],
    /// Window points per image pixel.
    scale: f32,
    dpi: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum RequestKind {
    /// CLI, drop or picker: rescan the folder and decode in one background job.
    Explicit,
    /// Page Up/Down: reuse the committed folder, decode only.
    Navigation,
}

/// How a new request meets the one active request and the one pending path.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Accept {
    Start,
    Queue,
    Ignore,
}

fn accept_request(
    active: Option<RequestKind>,
    pending: Option<RequestKind>,
    kind: RequestKind,
) -> Accept {
    // A later explicit open wins; navigation must not steal the folder scan
    // that the user is waiting for.
    if kind == RequestKind::Navigation
        && (active == Some(RequestKind::Explicit) || pending == Some(RequestKind::Explicit))
    {
        return Accept::Ignore;
    }
    if active.is_some() {
        Accept::Queue
    } else {
        Accept::Start
    }
}

struct Request {
    id: RequestId,
    cancel: Arc<AtomicBool>,
    kind: RequestKind,
}

struct Pending {
    path: PathBuf,
    kind: RequestKind,
}

/// One active load plus the latest queued path. Queueing cancels the active
/// request immediately, so its success or error can never reach the UI.
#[derive(Default)]
struct Requests {
    active: Option<Request>,
    pending: Option<Pending>,
}

impl Requests {
    fn is_active(&self) -> bool {
        self.active.is_some()
    }

    fn active_kind(&self) -> Option<RequestKind> {
        self.active.as_ref().map(|request| request.kind)
    }

    fn pending_kind(&self) -> Option<RequestKind> {
        self.pending.as_ref().map(|pending| pending.kind)
    }

    fn explicit_in_flight(&self) -> bool {
        self.active_kind() == Some(RequestKind::Explicit)
            || self.pending_kind() == Some(RequestKind::Explicit)
    }

    fn start(&mut self, request: Request) {
        debug_assert!(self.active.is_none(), "at most one active request");
        self.active = Some(request);
        self.pending = None;
    }

    fn queue(&mut self, pending: Pending) {
        if let Some(active) = &self.active {
            active.cancel.store(true, Ordering::Relaxed);
            self.pending = Some(pending);
        }
    }

    fn take_finished(&mut self, id: RequestId) -> Option<Request> {
        if self.active.as_ref().is_some_and(|active| active.id == id) {
            self.active.take()
        } else {
            None
        }
    }
}

/// A picker response, reduced before it crosses into the UI thread.
enum PickerOutcome {
    Selected(PathBuf),
    Cancelled,
    Error(String),
}

#[derive(Debug, PartialEq, Eq)]
enum PickerAction {
    Open(PathBuf),
    Cancelled,
    Feedback(String),
    Stale,
}

/// A picker response is only used if no later open happened meanwhile.
fn picker_action(outcome: PickerOutcome, generation: u64, current: u64) -> PickerAction {
    if generation != current {
        return PickerAction::Stale;
    }
    match outcome {
        PickerOutcome::Selected(path) => PickerAction::Open(path),
        PickerOutcome::Cancelled => PickerAction::Cancelled,
        PickerOutcome::Error(error) => PickerAction::Feedback(error),
    }
}

struct Picker {
    generation: u64,
}

struct CachedTile {
    image: Arc<RenderImage>,
}

/// Folder installs with the same accepted result as the pixels.
///
/// Navigation mutates the committed cursor's position when it starts (fixer's
/// contract); only explicit opens replace the folder at this boundary.
fn commit_snapshot(
    load: &mut LoadGeneration,
    request: &Request,
    scanned: Option<FolderCursor>,
    result: Result<state::StaticImage, String>,
) -> (bool, Option<FolderCursor>) {
    if !load.commit(request.id, &request.cancel, result) {
        return (false, None);
    }
    match request.kind {
        RequestKind::Explicit => (true, scanned),
        RequestKind::Navigation => (true, None),
    }
}

/// Layout the strip had when it was pressed; a release only clicks when this
/// and the folder generation are still current.
#[derive(Clone, Copy, Debug)]
struct StripLayout {
    width: f32,
    offset: f32,
    top: f32,
    generation: u64,
    length: usize,
}

#[derive(Clone, Copy, Debug)]
struct StripPress {
    x: f32,
    y: f32,
    layout: StripLayout,
    /// Cell under the pointer when the press started.
    target: Option<usize>,
    /// Set once the pointer leaves the click slop, even if it comes back.
    moved: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum StripClick {
    Click(usize),
    Cancel(&'static str),
}

/// A release only clicks the cell captured at press time, in the same layout
/// and folder generation, when the gesture never became a drag.
fn strip_click(press: &StripPress, x: f32, y: f32, layout: StripLayout) -> StripClick {
    if press.moved || (x - press.x).abs() > DRAG_SLOP || (y - press.y).abs() > DRAG_SLOP {
        return StripClick::Cancel("moved");
    }
    if y < layout.top {
        return StripClick::Cancel("outside");
    }
    if (layout.width - press.layout.width).abs() > 0.01
        || (layout.offset - press.layout.offset).abs() > 0.01
        || (layout.top - press.layout.top).abs() > 0.01
    {
        return StripClick::Cancel("layout");
    }
    if layout.generation != press.layout.generation {
        return StripClick::Cancel("folder");
    }
    match press.target {
        Some(index) if index < layout.length => StripClick::Click(index),
        _ => StripClick::Cancel("target"),
    }
}

/// An explicit open owns the folder and its request generation, so a strip
/// press started during it has no stable target to bind.
fn strip_press(
    explicit_in_flight: bool,
    x: f32,
    y: f32,
    layout: StripLayout,
    target: Option<usize>,
) -> Option<StripPress> {
    if explicit_in_flight {
        return None;
    }
    Some(StripPress {
        x,
        y,
        layout,
        target,
        moved: false,
    })
}

/// An accepted explicit folder commit invalidates a gesture bound to the old
/// folder; a stale or cancelled completion must not.
fn cancel_strip_press(press: &mut Option<StripPress>, kind: RequestKind, accepted: bool) {
    if accepted && kind == RequestKind::Explicit {
        *press = None;
    }
}

/// A failed navigation can leave a previously validated thumbnail for the same
/// path; re-send the current window under a new generation so the worker
/// revalidates it. Stale, cancelled and successful results change nothing.
fn navigation_failure_invalidates(accepted: bool, kind: RequestKind, succeeded: bool) -> bool {
    accepted && kind == RequestKind::Navigation && !succeeded
}

/// The release side of a press: no live gesture means no navigation.
fn strip_release(
    press: Option<StripPress>,
    x: f32,
    y: f32,
    layout: StripLayout,
) -> Result<usize, &'static str> {
    let Some(press) = press else {
        return Err("cancelled");
    };
    match strip_click(&press, x, y, layout) {
        StripClick::Click(index) => Ok(index),
        StripClick::Cancel(reason) => Err(reason),
    }
}

fn strip_top(window: &Window) -> f32 {
    f32::from(window.viewport_size().height) - STRIP_HEIGHT
}

struct Viewer {
    load: LoadGeneration,
    requests: Requests,
    /// Committed folder order; explicit opens replace it at completion, while
    /// navigation moves its position when the request starts.
    folder: Option<FolderCursor>,
    attempt: Option<String>,
    picker: Option<Picker>,
    /// Keeps the picker future owned by the viewer; dropping it cancels the
    /// pending prompt, and a completed one is replaced on the next open.
    picker_task: Option<gpui::Task<()>>,
    picker_error: Option<String>,
    /// Bumped by every accepted open; a picker response from an older one is stale.
    generation: u64,
    cache: HashMap<usize, CachedTile>,
    zoom: Zoom,
    pan: [f32; 2],
    drag: Option<[f32; 2]>,
    strip: PreviewStrip,
    thumbs: thumbs::PreviewWorker,
    thumb_poll: Option<gpui::Task<()>>,
    /// Gesture bound to the layout, folder generation and cell at press time.
    strip_press: Option<StripPress>,
    focus_handle: FocusHandle,
}

impl Viewer {
    fn new(cx: &mut Context<Self>) -> Self {
        let mut viewer = Self {
            load: LoadGeneration::default(),
            requests: Requests::default(),
            folder: None,
            attempt: None,
            picker: None,
            picker_task: None,
            picker_error: None,
            generation: 0,
            cache: HashMap::new(),
            zoom: Zoom::Fit,
            pan: [0., 0.],
            drag: None,
            strip: PreviewStrip::new(),
            thumbs: thumbs::PreviewWorker::new(),
            thumb_poll: None,
            strip_press: None,
            focus_handle: cx.focus_handle(),
        };
        viewer.start_thumb_poll(cx);
        viewer
    }

    /// One timer for the viewer's life. It polls the worker revision only while
    /// the strip is visible and nothing foreground is loading, and notifies just
    /// once per change. Dropping the viewer drops the weak task with it.
    fn start_thumb_poll(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(THUMB_POLL).await;
                let alive = this.update(cx, |viewer, cx| {
                    if !viewer.strip.visible || !viewer.thumbs_allowed() {
                        return;
                    }
                    let revision = viewer.thumbs.revision();
                    if revision != viewer.strip.revision {
                        viewer.strip.revision = revision;
                        cx.notify();
                    }
                });
                if alive.is_err() {
                    break;
                }
            }
        });
        self.thumb_poll = Some(task);
    }

    fn thumbs_allowed(&self) -> bool {
        self.strip.visible && !self.requests.is_active() && self.folder.is_some()
    }

    fn reveal_strip(&mut self) {
        if let Some(folder) = self.folder.as_ref() {
            let (index, total) = folder.position();
            self.strip.reveal(index.saturating_sub(1), total);
        }
    }

    /// Hands the strip's visible window to the worker and refreshes textures.
    ///
    /// Called from render: pure cache reads plus, only on a new window, one
    /// `set_visible` call. Hidden or empty states release every texture and
    /// clear the worker's cache once.
    fn sync_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let resized = self
            .strip
            .set_width(f32::from(window.viewport_size().width));
        // A committed directory released its worker window already; its old
        // textures go now, while this window is checked out for rendering.
        if self.strip.take_reset() {
            self.strip.release(window, cx, "reset");
        }
        let Some(folder) = self.folder.as_ref() else {
            if let Some(generation) = self.strip.clear(window, cx) {
                self.thumbs.set_visible(&[], 0..0, generation);
                eprintln!("GPUI_VIEWER_STRIP_CLEAR reason=empty generation={generation}");
            }
            self.thumbs.set_allowed(false);
            return;
        };
        let items = folder.items();
        if !self.strip.visible || items.is_empty() {
            if let Some(generation) = self.strip.clear(window, cx) {
                self.thumbs.set_visible(&[], 0..0, generation);
                eprintln!("GPUI_VIEWER_STRIP_CLEAR reason=empty generation={generation}");
            }
            self.thumbs.set_allowed(false);
            return;
        }
        if resized {
            let (index, total) = folder.position();
            self.strip.reveal(index.saturating_sub(1), total);
        }
        let length = items.len();
        self.strip.clamp(length);
        if let Some((visible, generation)) = self.strip.next_request(length) {
            self.thumbs.set_visible(items, visible.clone(), generation);
            let pending = visible
                .clone()
                .filter(|index| self.thumbs.get(&items[*index]).is_none())
                .count();
            eprintln!(
                "GPUI_VIEWER_STRIP_WINDOW range={}..{} cells={} pending={pending}",
                visible.start,
                visible.end,
                visible.len()
            );
        }
        self.thumbs.set_allowed(!self.requests.is_active());
        let visible = self.strip.range(length);
        self.strip.retain(items, visible.clone(), window, cx);
        for index in visible {
            let path = &items[index];
            // `None` means "not validated for this epoch", which includes a
            // newly requested window and a failed file. Draw the placeholder
            // and drop the texture instead of showing unvalidated pixels.
            match self.thumbs.get(path) {
                Some(source) => self.strip.admit(path, source, window, cx),
                None => self.strip.discard(path, window, cx),
            }
        }
    }

    fn toggle_previews(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.strip.visible = !self.strip.visible;
        if self.strip.visible {
            self.reveal_strip();
        } else {
            self.strip_press = None;
            // The worker's window goes first, so no queued thumbnail work
            // survives a hidden strip.
            if let Some(generation) = self.strip.clear_request() {
                self.thumbs.set_visible(&[], 0..0, generation);
                eprintln!("GPUI_VIEWER_STRIP_CLEAR reason=hide generation={generation}");
            }
            self.strip.release(window, cx, "hide");
            self.thumbs.set_allowed(false);
        }
        eprintln!("GPUI_VIEWER_PREVIEWS visible={}", self.strip.visible);
        self.thumbs
            .set_allowed(self.strip.visible && !self.requests.is_active());
        cx.notify();
    }

    fn previews_button(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_previews(window, cx);
    }

    fn strip_scroll(&mut self, event: &ScrollEvent, _: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(20.));
        let points = f32::from(delta.x) + f32::from(delta.y);
        if points == 0. {
            return;
        }
        let Some(folder) = self.folder.as_ref() else {
            return;
        };
        if self.strip.scroll_by(points, folder.items().len()) {
            cx.notify();
        }
    }

    fn strip_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left {
            return;
        }
        window.focus(&self.focus_handle, cx);
        let x = f32::from(event.position.x);
        let length = self
            .folder
            .as_ref()
            .map_or(0, |folder| folder.items().len());
        self.strip_press = strip_press(
            self.requests.explicit_in_flight(),
            x,
            f32::from(event.position.y),
            self.strip_layout(window),
            self.strip.hit(x, length),
        );
    }

    fn strip_layout(&self, window: &Window) -> StripLayout {
        StripLayout {
            width: self.strip.width(),
            offset: self.strip.offset(),
            top: strip_top(window),
            generation: self.generation,
            length: self
                .folder
                .as_ref()
                .map_or(0, |folder| folder.items().len()),
        }
    }

    fn strip_mouse_up(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let x = f32::from(event.position.x);
        let y = f32::from(event.position.y);
        match strip_release(self.strip_press.take(), x, y, self.strip_layout(window)) {
            Ok(index) => self.open_strip_index(index, window, cx),
            Err(reason) => {
                eprintln!("GPUI_VIEWER_STRIP_CLICK reason={reason}");
            }
        }
    }

    /// A strip click is navigation: the committed folder is reused, no rescan,
    /// and an explicit open in flight keeps the click from stealing its turn.
    fn open_strip_index(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if self.requests.explicit_in_flight() {
            return;
        }
        let Some(folder) = self.folder.as_mut() else {
            return;
        };
        // Clicking the shown item reloads it: that is the retry affordance for a
        // file that changed on disk, and a failed decode keeps the old pixels.
        let retry = folder.position().0 == index + 1;
        let Some(path) = folder.items().get(index).cloned() else {
            return;
        };
        if !folder.select(&path) {
            return;
        }
        if retry {
            self.strip.invalidate();
        }
        let (position, total) = folder.position();
        eprintln!(
            "GPUI_VIEWER_NAV source=strip index={position} total={total} retry={retry} name={}",
            display_name(&path)
        );
        self.request_load(path, RequestKind::Navigation, cx);
    }

    fn dimensions(&self) -> Option<(u32, u32)> {
        self.load.image().map(|image| image.pixels.dimensions())
    }

    fn geometry(&self, window: &Window) -> Option<ViewGeometry> {
        let dimensions = self.dimensions()?;
        let size = window.viewport_size();
        let dpi = window.scale_factor().max(0.1);
        let viewport = canvas_viewport(
            f32::from(size.width),
            f32::from(size.height),
            self.strip.visible,
        );
        let scale = effective_scale(self.zoom, viewport, dimensions, dpi);
        Some(ViewGeometry {
            viewport,
            origin: origin_for(viewport, dimensions, scale, self.pan),
            scale,
            dpi,
        })
    }

    fn position_label(&self) -> Option<String> {
        if self.requests.explicit_in_flight() {
            return None;
        }
        self.folder.as_ref().map(|cursor| {
            let (index, total) = cursor.position();
            format!("{index} / {total}")
        })
    }

    fn navigation_enabled(&self, step: isize) -> bool {
        !self.requests.explicit_in_flight()
            && self
                .folder
                .as_ref()
                .is_some_and(|cursor| cursor.target(step).is_some())
    }

    fn navigate(&mut self, step: isize, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if step == 0 || self.requests.explicit_in_flight() {
            return;
        }
        let Some(folder) = self.folder.as_mut() else {
            return;
        };
        let Some(path) = folder.target(step) else {
            let (index, total) = folder.position();
            eprintln!("GPUI_VIEWER_NAV_EDGE step={step} position={index}/{total}");
            return;
        };
        // Move the attempt now so repeated Page Up/Down steps from here even
        // before this decode finishes; a failure keeps the corrupt item selected.
        if !folder.select(&path) {
            return;
        }
        let (index, total) = folder.position();
        eprintln!(
            "GPUI_VIEWER_NAV step={step} index={index} total={total} name={}",
            display_name(&path)
        );
        self.request_load(path, RequestKind::Navigation, cx);
    }

    fn request_load(&mut self, path: PathBuf, kind: RequestKind, cx: &mut Context<Self>) {
        let accept = accept_request(
            self.requests.active_kind(),
            self.requests.pending_kind(),
            kind,
        );
        if accept == Accept::Ignore {
            return;
        }
        self.generation = self.generation.wrapping_add(1);
        self.picker_error = None;
        self.attempt = Some(display_name(&path));
        let pending = Pending { path, kind };
        match accept {
            Accept::Start => self.start_load(pending, cx),
            Accept::Queue => {
                self.requests.queue(pending);
                cx.notify();
            }
            Accept::Ignore => unreachable!("ignored above"),
        }
    }

    fn start_load(&mut self, pending: Pending, cx: &mut Context<Self>) {
        // Foreground decode owns the CPU; the strip waits for it.
        self.thumbs.set_allowed(false);
        let id = self.load.begin();
        let cancel = Arc::new(AtomicBool::new(false));
        let scan = pending.kind == RequestKind::Explicit;
        self.requests.start(Request {
            id,
            cancel: cancel.clone(),
            kind: pending.kind,
        });

        let task = cx.background_spawn({
            let path = pending.path.clone();
            let cancel = cancel.clone();
            async move {
                // Folder scan and decode share one background job and one
                // completion; neither is repeated for a navigation step.
                let folder = if scan {
                    FolderCursor::open(&path)
                } else {
                    None
                };
                (folder, state::load_static(&path, &cancel))
            }
        });
        cx.spawn(async move |this, cx| {
            let (scanned, result) = task.await;
            this.update(cx, |viewer, cx| {
                viewer.finish_load(id, pending.path, scanned, result, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    fn finish_load(
        &mut self,
        id: RequestId,
        path: PathBuf,
        scanned: Option<FolderCursor>,
        result: Result<state::StaticImage, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.requests.take_finished(id) else {
            return;
        };

        let succeeded = result.is_ok();
        let (accepted, cursor) = commit_snapshot(&mut self.load, &request, scanned, result);
        // Accepted explicit commits replace the folder; a gesture bound to it
        // must not click an index in the new order. Stale results change nothing.
        cancel_strip_press(&mut self.strip_press, request.kind, accepted);
        if accepted {
            if request.kind == RequestKind::Explicit {
                // Unreadable sources clear browsing rather than mix folders;
                // a corrupt but supported item still commits its folder.
                self.folder = cursor;
                // Clear the old directory's worker window before any new one is
                // requested; its GPU textures are released on the next render.
                let generation = self.strip.begin_reset();
                self.thumbs.set_visible(&[], 0..0, generation);
                eprintln!("GPUI_VIEWER_STRIP_CLEAR reason=reset generation={generation}");
            }
            if succeeded {
                self.zoom = Zoom::Fit;
                self.pan = [0., 0.];
                self.drop_cache(cx);
                if let Some(image) = self.load.image() {
                    let (index, total) = self
                        .folder
                        .as_ref()
                        .map(FolderCursor::position)
                        .unwrap_or((0, 0));
                    eprintln!(
                        "GPUI_VIEWER_LOAD name={} width={} height={} tiles={} index={index}/{total}",
                        display_name(&path),
                        image.pixels.width(),
                        image.pixels.height(),
                        image.tiles.len()
                    );
                }
            } else {
                let error = self.load.error().unwrap_or("unknown error").to_owned();
                eprintln!(
                    "GPUI_VIEWER_ERROR name={} error={error}",
                    display_name(&path)
                );
            }
            if navigation_failure_invalidates(accepted, request.kind, succeeded) {
                // The old main image stays; the failed path's cached thumbnail
                // must be revalidated before it can be drawn again.
                self.strip.invalidate();
            }
            self.reveal_strip();
        }
        cx.notify();

        if let Some(next) = self.requests.pending.take() {
            self.start_load(next, cx);
        }
        self.thumbs
            .set_allowed(self.strip.visible && !self.requests.is_active());
    }

    fn open_picker(&mut self, cx: &mut Context<Self>) {
        if self.picker.is_some() {
            return;
        }
        self.picker_error = None;
        let generation = self.generation;
        self.picker = Some(Picker { generation });
        eprintln!("GPUI_VIEWER_PICKER state=open");
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("打开图片".into()),
        });
        let task = cx.spawn(async move |this, cx| {
            let outcome = match receiver.await {
                Ok(Ok(Some(paths))) => paths
                    .into_iter()
                    .next()
                    .map(PickerOutcome::Selected)
                    .unwrap_or(PickerOutcome::Cancelled),
                Ok(Ok(None)) => PickerOutcome::Cancelled,
                Ok(Err(error)) => PickerOutcome::Error(error.to_string()),
                Err(_) => PickerOutcome::Error("文件选择器没有返回结果".into()),
            };
            this.update(cx, |viewer, cx| {
                viewer.finish_picker(generation, outcome, cx)
            })
            .ok();
        });
        // Owned, not detached: dropping the viewer cancels a waiting prompt.
        // finish_picker runs inside this poll, so the task is not dropped there.
        self.picker_task = Some(task);
        cx.notify();
    }

    fn finish_picker(&mut self, generation: u64, outcome: PickerOutcome, cx: &mut Context<Self>) {
        if !self
            .picker
            .as_ref()
            .is_some_and(|picker| picker.generation == generation)
        {
            return;
        }
        self.picker = None;
        match picker_action(outcome, generation, self.generation) {
            PickerAction::Open(path) => {
                eprintln!("GPUI_VIEWER_PICKER state=selected");
                self.request_load(path, RequestKind::Explicit, cx);
            }
            PickerAction::Cancelled => {
                eprintln!("GPUI_VIEWER_PICKER state=cancelled");
                cx.notify();
            }
            PickerAction::Feedback(error) => {
                eprintln!("GPUI_VIEWER_PICKER state=error error={error}");
                self.picker_error = Some(error);
                cx.notify();
            }
            PickerAction::Stale => {
                eprintln!("GPUI_VIEWER_PICKER state=stale");
                cx.notify();
            }
        }
    }

    fn open_button(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.open_picker(cx);
    }

    fn previous_button(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(-1, window, cx);
    }

    fn next_button(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.navigate(1, window, cx);
    }

    fn drop_cache(&mut self, cx: &mut App) {
        for (_, tile) in self.cache.drain() {
            cx.drop_image(tile.image, None);
        }
    }

    /// Drops every tile the current viewport does not need.
    ///
    /// Visible tiles stay cached; a fit view can therefore retain close to the
    /// whole full-resolution RGBA as per-tile BGRA.
    // shortcut: add downsampled tile levels when fit views of much larger images matter.
    fn evict(&mut self, visible: &[usize], window: &mut Window, cx: &mut Context<Self>) {
        let stale: Vec<usize> = self
            .cache
            .keys()
            .copied()
            .filter(|index| !visible.contains(index))
            .collect();
        for index in stale {
            if let Some(tile) = self.cache.remove(&index) {
                cx.drop_image(tile.image, Some(window));
            }
        }
    }

    fn tile_image(
        &mut self,
        index: usize,
        geometry: TileGeometry,
        pixels: &Arc<RgbaImage>,
    ) -> Option<Arc<RenderImage>> {
        if let Some(tile) = self.cache.get(&index) {
            return Some(tile.image.clone());
        }

        let sample = geometry.sample;
        if sample.width == 0 || sample.height == 0 {
            return None;
        }
        let crop = image::imageops::crop_imm(
            pixels.as_ref(),
            sample.x,
            sample.y,
            sample.width,
            sample.height,
        )
        .to_image();
        let image = Arc::new(RenderImage::new(vec![bgra_frame(crop)]));
        let bytes = sample.width as usize * sample.height as usize * 4;
        self.cache.insert(
            index,
            CachedTile {
                image: image.clone(),
            },
        );
        eprintln!(
            "GPUI_VIEWER_TILE index={index} sample={}x{}+{}+{} bytes={bytes}",
            sample.width, sample.height, sample.x, sample.y
        );
        Some(image)
    }

    fn apply_fit(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.fit_now(window, cx);
    }

    fn fit_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.zoom = Zoom::Fit;
        self.pan = [0., 0.];
        cx.notify();
    }

    fn apply_actual(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        self.actual_now(window, cx);
    }

    fn actual_now(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        self.zoom = Zoom::Actual;
        self.pan = [0., 0.];
        if let Some(geometry) = self.geometry(window) {
            eprintln!(
                "GPUI_VIEWER_ZOOM mode=actual scale={:.4} dpi={:.2}",
                geometry.scale, geometry.dpi
            );
        }
        cx.notify();
    }

    fn zoom_by(
        &mut self,
        factor: f32,
        cursor: [f32; 2],
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (Some(geometry), Some(dimensions)) = (self.geometry(window), self.dimensions()) else {
            return;
        };
        let scale = zoomed_scale(geometry.scale, factor);
        if (scale - geometry.scale).abs() < f32::EPSILON {
            return;
        }
        self.pan = pan_for_anchor(
            cursor,
            dimensions,
            geometry.viewport,
            geometry.scale,
            self.pan,
            scale,
        );
        self.zoom = Zoom::Free(scale);
        eprintln!(
            "GPUI_VIEWER_ZOOM mode=free scale={scale:.4} physical={:.1}%",
            scale * geometry.dpi * 100.
        );
        cx.notify();
    }

    fn zoom_in(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if let Some(geometry) = self.geometry(window) {
            let center = [
                (geometry.viewport[0] + geometry.viewport[2]) / 2.,
                (geometry.viewport[1] + geometry.viewport[3]) / 2.,
            ];
            self.zoom_by(1.25, center, window, cx);
        }
    }

    fn zoom_out(&mut self, _: &MouseDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if let Some(geometry) = self.geometry(window) {
            let center = [
                (geometry.viewport[0] + geometry.viewport[2]) / 2.,
                (geometry.viewport[1] + geometry.viewport[3]) / 2.,
            ];
            self.zoom_by(1. / 1.25, center, window, cx);
        }
    }

    fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.button != MouseButton::Left || self.dimensions().is_none() {
            return;
        }
        window.focus(&self.focus_handle, cx);
        self.drag = Some([f32::from(event.position.x), f32::from(event.position.y)]);
        cx.notify();
    }

    fn on_mouse_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(press) = self.strip_press.as_mut() {
            if !event.dragging() {
                self.strip_press = None;
                return;
            }
            let x = f32::from(event.position.x);
            let y = f32::from(event.position.y);
            if (x - press.x).abs() > DRAG_SLOP || (y - press.y).abs() > DRAG_SLOP {
                press.moved = true;
            }
            // A directory, width or strip-height change cancels the gesture
            // instead of scrolling or clicking under a stale target.
            if press.layout.generation != self.generation
                || (self.strip.width() - press.layout.width).abs() > 0.01
                || (strip_top(window) - press.layout.top).abs() > 0.01
            {
                self.strip_press = None;
                return;
            }
            if press.moved && (x - press.x).abs() > DRAG_SLOP {
                let Some(folder) = self.folder.as_ref() else {
                    return;
                };
                if self
                    .strip
                    .drag_to(press.layout.offset, x - press.x, folder.items().len())
                {
                    cx.notify();
                }
            }
            return;
        }
        if !event.dragging() {
            self.drag = None;
            return;
        }
        let Some(last) = self.drag else {
            return;
        };
        let position = [f32::from(event.position.x), f32::from(event.position.y)];
        let delta = [position[0] - last[0], position[1] - last[1]];
        if delta[0] == 0. && delta[1] == 0. {
            return;
        }
        if let (Zoom::Fit, Some(geometry)) = (self.zoom, self.geometry(window)) {
            self.zoom = Zoom::Free(geometry.scale);
        }
        self.pan[0] += delta[0];
        self.pan[1] += delta[1];
        self.drag = Some(position);
        eprintln!("GPUI_VIEWER_PAN x={:.2} y={:.2}", self.pan[0], self.pan[1]);
        cx.notify();
    }

    fn on_mouse_up(&mut self, _: &MouseUpEvent, _: &mut Window, _: &mut Context<Self>) {
        self.drag = None;
        self.strip_press = None;
    }

    fn on_scroll(&mut self, event: &ScrollEvent, window: &mut Window, cx: &mut Context<Self>) {
        let delta = event.delta.pixel_delta(px(20.));
        let y = f32::from(delta.y);
        if y == 0. {
            return;
        }
        let cursor = [f32::from(event.position.x), f32::from(event.position.y)];
        self.zoom_by(2f32.powf(y / 240.), cursor, window, cx);
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = event.keystroke.key.as_str();
        let ch = event.keystroke.key_char.as_deref();
        let modifiers = &event.keystroke.modifiers;
        if (modifiers.platform || modifiers.control)
            && !modifiers.alt
            && !modifiers.shift
            && key == "o"
        {
            window.focus(&self.focus_handle, cx);
            self.open_picker(cx);
            return;
        }
        match key {
            "pageup" => self.navigate(-1, window, cx),
            "pagedown" => self.navigate(1, window, cx),
            "t" if !modifiers.platform && !modifiers.control && !modifiers.alt => {
                self.toggle_previews(window, cx)
            }
            "0" => self.fit_now(window, cx),
            "1" => self.actual_now(window, cx),
            "=" | "+" | "add" => self.zoom_in_key(window, cx),
            "-" | "subtract" => self.zoom_out_key(window, cx),
            _ if ch == Some("+") => self.zoom_in_key(window, cx),
            _ if ch == Some("-") => self.zoom_out_key(window, cx),
            _ => {}
        }
    }

    fn zoom_in_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if let Some(geometry) = self.geometry(window) {
            let center = [
                (geometry.viewport[0] + geometry.viewport[2]) / 2.,
                (geometry.viewport[1] + geometry.viewport[3]) / 2.,
            ];
            self.zoom_by(1.25, center, window, cx);
        }
    }

    fn zoom_out_key(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.focus_handle, cx);
        if let Some(geometry) = self.geometry(window) {
            let center = [
                (geometry.viewport[0] + geometry.viewport[2]) / 2.,
                (geometry.viewport[1] + geometry.viewport[3]) / 2.,
            ];
            self.zoom_by(1. / 1.25, center, window, cx);
        }
    }

    fn on_drop(&mut self, paths: &ExternalPaths, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(path) = paths.paths().first() {
            self.request_load(path.clone(), RequestKind::Explicit, cx);
        }
    }

    fn toolbar_button(
        id: &'static str,
        label: &'static str,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .cursor_pointer()
            .h(px(26.))
            .px(px(9.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(rgb(BUTTON))
            .text_color(rgb(TEXT))
            .text_xs()
            .hover(|style| style.bg(rgb(BUTTON_HOVER)))
            .child(label)
            .on_mouse_down(MouseButton::Left, listener)
    }

    /// Toolbar toggle that shows its state instead of a second control.
    fn toggle_button(
        id: &'static str,
        label: &'static str,
        active: bool,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> impl IntoElement {
        div()
            .id(id)
            .cursor_pointer()
            .h(px(26.))
            .px(px(9.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(rgb(if active { BUTTON_HOVER } else { BUTTON }))
            .text_color(rgb(if active { ACCENT } else { TEXT }))
            .text_xs()
            .hover(|style| style.bg(rgb(BUTTON_HOVER)))
            .child(label)
            .on_mouse_down(MouseButton::Left, listener)
    }

    fn nav_button(
        id: &'static str,
        label: &'static str,
        enabled: bool,
        listener: impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static,
    ) -> AnyElement {
        let button = div()
            .id(id)
            .h(px(26.))
            .px(px(8.))
            .flex()
            .items_center()
            .rounded(px(6.))
            .bg(rgb(if enabled { BUTTON } else { PANEL }))
            .text_color(rgb(if enabled { TEXT } else { MUTED }))
            .text_xs()
            .child(label);
        if enabled {
            button
                .cursor_pointer()
                .hover(|style| style.bg(rgb(BUTTON_HOVER)))
                .on_mouse_down(MouseButton::Left, listener)
                .into_any_element()
        } else {
            button.opacity(0.5).into_any_element()
        }
    }
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_strip(window, cx);
        let geometry = self.geometry(window);
        let mut children: Vec<AnyElement> = Vec::new();

        if let Some(geometry) = geometry {
            let visible = self
                .load
                .image()
                .map(|image| {
                    visible_indices(
                        &image.tiles,
                        geometry.origin,
                        geometry.scale,
                        geometry.dpi,
                        geometry.viewport,
                    )
                })
                .unwrap_or_default();
            self.evict(&visible, window, cx);

            for index in visible {
                let (pixels, tile) = {
                    let image = self.load.image().expect("geometry requires an image");
                    (image.pixels.clone(), image.tiles[index])
                };
                let Some(image) = self.tile_image(index, tile, &pixels) else {
                    continue;
                };
                let projected = tile.project(
                    [f64::from(geometry.origin[0]), f64::from(geometry.origin[1])],
                    f64::from(geometry.scale),
                    f64::from(geometry.dpi),
                );
                let [left, top, right, bottom] = projected.core;
                if right <= left || bottom <= top {
                    continue;
                }
                let [sample_left, sample_top, sample_right, sample_bottom] = projected.sample;
                let canvas_top = f64::from(geometry.viewport[1]);
                // Clip the sample crop to the core so neighbouring gutters never
                // blend twice, while linear filtering can still reach across.
                children.push(
                    div()
                        .absolute()
                        .left(px(left as f32))
                        .top(px((top - canvas_top) as f32))
                        .w(px((right - left) as f32))
                        .h(px((bottom - top) as f32))
                        .overflow_hidden()
                        .child(
                            img(image)
                                .absolute()
                                .object_fit(ObjectFit::Fill)
                                .left(px((sample_left - left) as f32))
                                .top(px((sample_top - top) as f32))
                                .w(px((sample_right - sample_left) as f32))
                                .h(px((sample_bottom - sample_top) as f32)),
                        )
                        .into_any_element(),
                );
            }
        }

        let name = self.attempt.clone().unwrap_or_else(|| "未打开图片".into());
        let position = self.position_label();
        let previous = self.navigation_enabled(-1);
        let next = self.navigation_enabled(1);
        let status = if self.picker.is_some() {
            ("选择图片…".to_string(), ACCENT)
        } else if self.requests.is_active() {
            (
                format!("正在打开 {}…", self.attempt.as_deref().unwrap_or("图片")),
                ACCENT,
            )
        } else if let Some(error) = &self.picker_error {
            (format!("无法打开选择器：{error}"), ERROR)
        } else if let Some(error) = self.load.error() {
            (format!("无法打开：{}", brief_error(error)), ERROR)
        } else if let Some(geometry) = geometry {
            (
                format!("{:.0}%", geometry.scale * geometry.dpi * 100.),
                MUTED,
            )
        } else {
            ("等待打开图片".into(), MUTED)
        };
        let failed = self.load.error().is_some() || self.picker_error.is_some();
        let hint_color = if failed && !self.requests.is_active() {
            ERROR
        } else {
            TEXT
        };

        let mut canvas = div()
            .relative()
            .flex_1()
            .overflow_hidden()
            .bg(rgb(0x0A0C10))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_scroll(cx.listener(Self::on_scroll));
        for child in children {
            canvas = canvas.child(child);
        }
        if self.geometry(window).is_none() {
            let hint = if self.picker.is_some() {
                "正在等待文件选择器…".to_string()
            } else if self.requests.is_active() {
                "正在加载图片…".to_string()
            } else if self.load.error().is_some() {
                "无法打开图片，请检查文件或命令行参数。".to_string()
            } else {
                "点“打开”或按 Ctrl/Cmd+O 选择图片，也可以把图片拖到窗口里。".to_string()
            };
            canvas = canvas.child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .px(px(32.))
                    .text_color(rgb(hint_color))
                    .text_sm()
                    .child(hint),
            );
        }

        let previews = if self.strip.visible {
            let items = self.folder.as_ref().map(FolderCursor::items).unwrap_or(&[]);
            let selected = self
                .folder
                .as_ref()
                .map(|cursor| cursor.position().0.saturating_sub(1));
            let mut strip = div()
                .id("previews")
                .relative()
                .h(px(STRIP_HEIGHT))
                .flex_shrink_0()
                .overflow_hidden()
                .bg(rgb(preview_strip::STRIP_BG))
                .border_t_1()
                .border_color(rgb(BORDER))
                .on_scroll(cx.listener(Self::strip_scroll))
                .on_mouse_down(MouseButton::Left, cx.listener(Self::strip_mouse_down))
                .on_mouse_up(MouseButton::Left, cx.listener(Self::strip_mouse_up))
                .on_mouse_up_out(MouseButton::Left, cx.listener(Self::strip_mouse_up));
            if items.is_empty() {
                strip = strip.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_xs()
                        .text_color(rgb(MUTED))
                        .child("没有预览图"),
                );
            } else {
                for cell in self.strip.cells(items, selected) {
                    strip = strip.child(cell);
                }
            }
            Some(strip.into_any_element())
        } else {
            None
        };

        div()
            .id("root")
            .size_full()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::on_key_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_mouse_up_out(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_drop(cx.listener(Self::on_drop))
            .flex()
            .flex_col()
            .bg(rgb(BG))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .h(px(TOOLBAR_H))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .px(px(14.))
                    .bg(rgb(PANEL))
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_sm()
                            .text_color(rgb(TEXT))
                            .child(name),
                    )
                    .children(position.map(|position| {
                        div()
                            .flex_shrink_0()
                            .text_xs()
                            .text_color(rgb(MUTED))
                            .child(position)
                            .into_any_element()
                    }))
                    .child(
                        div()
                            .max_w(px(360.))
                            .truncate()
                            .text_xs()
                            .text_color(rgb(status.1))
                            .child(status.0),
                    )
                    .child(Self::nav_button(
                        "previous",
                        "上一张",
                        previous,
                        cx.listener(Self::previous_button),
                    ))
                    .child(Self::nav_button(
                        "next",
                        "下一张",
                        next,
                        cx.listener(Self::next_button),
                    ))
                    .child(Self::toolbar_button(
                        "open",
                        "打开",
                        cx.listener(Self::open_button),
                    ))
                    .child(Self::toggle_button(
                        "previews",
                        "预览",
                        self.strip.visible,
                        cx.listener(Self::previews_button),
                    ))
                    .child(Self::toolbar_button(
                        "zoom-out",
                        "−",
                        cx.listener(Self::zoom_out),
                    ))
                    .child(Self::toolbar_button(
                        "fit",
                        "适应",
                        cx.listener(Self::apply_fit),
                    ))
                    .child(Self::toolbar_button(
                        "actual",
                        "1:1",
                        cx.listener(Self::apply_actual),
                    ))
                    .child(Self::toolbar_button(
                        "zoom-in",
                        "＋",
                        cx.listener(Self::zoom_in),
                    )),
            )
            .child(canvas)
            .children(previews)
    }
}

pub(crate) fn display_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// Keeps the last `: ` clause so the toolbar shows the reason, not the path;
/// the full error still reaches the log.
fn brief_error(error: &str) -> &str {
    error.rsplit(": ").next().unwrap_or(error)
}

/// Canvas rectangle below the toolbar; the visible strip takes its height from
/// the bottom so fit, 1:1 and pointer coordinates share one layout.
fn canvas_viewport(width: f32, height: f32, strip: bool) -> [f32; 4] {
    let bottom = if strip {
        (height - STRIP_HEIGHT).max(TOOLBAR_H + 1.)
    } else {
        height
    };
    [0., TOOLBAR_H, width, bottom]
}

/// Window points per image pixel when the whole image must fit the canvas.
/// Small images stop at 1:1 physical pixels instead of being enlarged.
fn fit_scale(viewport: [f32; 4], dimensions: (u32, u32), dpi: f32) -> f32 {
    let width = (viewport[2] - viewport[0]).max(1.);
    let height = (viewport[3] - viewport[1]).max(1.);
    if dimensions.0 == 0 || dimensions.1 == 0 {
        return actual_scale(dpi);
    }
    (width / dimensions.0 as f32)
        .min(height / dimensions.1 as f32)
        .min(actual_scale(dpi))
        .clamp(f32::MIN_POSITIVE, MAX_SCALE)
}

fn effective_scale(zoom: Zoom, viewport: [f32; 4], dimensions: (u32, u32), dpi: f32) -> f32 {
    match zoom {
        Zoom::Fit => fit_scale(viewport, dimensions, dpi),
        Zoom::Actual => actual_scale(dpi),
        // Free is whatever drag/zoom produced; it may be below the user floor
        // when it came from a smaller fit.
        Zoom::Free(scale) => scale.clamp(f32::MIN_POSITIVE, MAX_SCALE),
    }
}

/// Applies one user zoom step without jumping above a fit smaller than the
/// 2% floor; zooming out at that fit simply holds it.
fn zoomed_scale(current: f32, factor: f32) -> f32 {
    let floor = MIN_SCALE.min(current);
    (current * factor).clamp(floor, MAX_SCALE)
}

/// One image pixel per physical pixel.
fn actual_scale(dpi: f32) -> f32 {
    1. / dpi.max(0.1)
}

fn origin_for(viewport: [f32; 4], dimensions: (u32, u32), scale: f32, pan: [f32; 2]) -> [f32; 2] {
    let center = [
        (viewport[0] + viewport[2]) / 2.,
        (viewport[1] + viewport[3]) / 2.,
    ];
    [
        center[0] - dimensions.0 as f32 * scale / 2. + pan[0],
        center[1] - dimensions.1 as f32 * scale / 2. + pan[1],
    ]
}

/// Pan that keeps the image point under `cursor` fixed while the scale changes.
fn pan_for_anchor(
    cursor: [f32; 2],
    dimensions: (u32, u32),
    viewport: [f32; 4],
    old_scale: f32,
    old_pan: [f32; 2],
    new_scale: f32,
) -> [f32; 2] {
    let old_origin = origin_for(viewport, dimensions, old_scale, old_pan);
    let image = [
        (cursor[0] - old_origin[0]) / old_scale,
        (cursor[1] - old_origin[1]) / old_scale,
    ];
    let new_origin = [
        cursor[0] - image[0] * new_scale,
        cursor[1] - image[1] * new_scale,
    ];
    let center = [
        (viewport[0] + viewport[2]) / 2.,
        (viewport[1] + viewport[3]) / 2.,
    ];
    [
        new_origin[0] - center[0] + dimensions.0 as f32 * new_scale / 2.,
        new_origin[1] - center[1] + dimensions.1 as f32 * new_scale / 2.,
    ]
}

fn visible_indices(
    tiles: &[TileGeometry],
    origin: [f32; 2],
    scale: f32,
    dpi: f32,
    viewport: [f32; 4],
) -> Vec<usize> {
    let viewport = viewport.map(f64::from);
    tiles
        .iter()
        .enumerate()
        .filter_map(|(index, tile)| {
            let projected = tile.project(
                [f64::from(origin[0]), f64::from(origin[1])],
                f64::from(scale),
                f64::from(dpi),
            );
            intersects(projected.core, viewport).then_some(index)
        })
        .collect()
}

/// GPUI's atlas stores BGRA; crop stays RGBA until this one visible-tile copy.
pub(crate) fn bgra_frame(crop: RgbaImage) -> image::Frame {
    let (width, height) = crop.dimensions();
    let mut raw = crop.into_raw();
    for pixel in raw.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    image::Frame::new(RgbaImage::from_raw(width, height, raw).expect("crop has RGBA bytes"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba;
    use viewer::{Rect, tile_layout_capped};

    fn static_image(tag: u8) -> state::StaticImage {
        state::StaticImage {
            pixels: Arc::new(RgbaImage::from_pixel(1, 1, Rgba([tag, 0, 0, 255]))),
            tiles: Vec::new(),
        }
    }

    #[test]
    fn queued_request_cancels_active_and_only_latest_commits() {
        let no_cancel = AtomicBool::new(false);
        let mut load = LoadGeneration::default();
        let x = load.begin();
        assert!(load.commit(x, &no_cancel, Ok(static_image(1))));

        let mut requests = Requests::default();
        let a = load.begin();
        let a_cancel = Arc::new(AtomicBool::new(false));
        requests.start(Request {
            id: a,
            cancel: a_cancel.clone(),
            kind: RequestKind::Explicit,
        });
        requests.queue(Pending {
            path: PathBuf::from("b.png"),
            kind: RequestKind::Explicit,
        });
        requests.queue(Pending {
            path: PathBuf::from("c.png"),
            kind: RequestKind::Explicit,
        });

        assert!(a_cancel.load(Ordering::Relaxed));
        assert!(requests.is_active());
        assert_eq!(
            requests.pending.as_ref().map(|pending| &pending.path),
            Some(&PathBuf::from("c.png"))
        );

        // A finishes successfully after being superseded: the shown image must
        // stay X, and B must never be started.
        let finished = requests.take_finished(a).unwrap();
        let (accepted, _) = commit_snapshot(&mut load, &finished, None, Ok(static_image(2)));
        assert!(!accepted);
        assert_eq!(
            load.image().unwrap().pixels.get_pixel(0, 0),
            &Rgba([1, 0, 0, 255])
        );
        assert!(load.error().is_none());
        assert!(!requests.is_active());
        assert_eq!(
            requests.pending.as_ref().map(|pending| &pending.path),
            Some(&PathBuf::from("c.png"))
        );

        // Only the latest queued path starts; its failure also keeps X.
        let next = requests.pending.take().unwrap();
        assert_eq!(next.path, PathBuf::from("c.png"));
        let c = load.begin();
        requests.start(Request {
            id: c,
            cancel: Arc::new(AtomicBool::new(false)),
            kind: RequestKind::Explicit,
        });
        let finished = requests.take_finished(c).unwrap();
        let (accepted, _) = commit_snapshot(&mut load, &finished, None, Err("c failed".into()));
        assert!(accepted);
        assert_eq!(
            load.image().unwrap().pixels.get_pixel(0, 0),
            &Rgba([1, 0, 0, 255])
        );
        assert_eq!(load.error(), Some("c failed"));
    }

    #[test]
    fn navigation_never_displaces_an_explicit_open() {
        use Accept::*;
        use RequestKind::*;
        assert_eq!(accept_request(None, None, Navigation), Start);
        assert_eq!(accept_request(Some(Navigation), None, Navigation), Queue);
        assert_eq!(accept_request(Some(Navigation), None, Explicit), Queue);
        assert_eq!(accept_request(Some(Explicit), None, Navigation), Ignore);
        assert_eq!(
            accept_request(Some(Navigation), Some(Explicit), Navigation),
            Ignore
        );
        assert_eq!(
            accept_request(Some(Explicit), Some(Navigation), Navigation),
            Ignore
        );
    }

    #[test]
    fn picker_cancel_is_silent_and_stale_selection_is_ignored() {
        let current = 7;
        assert_eq!(
            picker_action(PickerOutcome::Cancelled, current, current),
            PickerAction::Cancelled
        );
        assert_eq!(
            picker_action(
                PickerOutcome::Selected(PathBuf::from("picked.png")),
                current,
                current
            ),
            PickerAction::Open(PathBuf::from("picked.png"))
        );
        assert_eq!(
            picker_action(
                PickerOutcome::Error("portal missing".into()),
                current,
                current
            ),
            PickerAction::Feedback("portal missing".into())
        );
        // A drop or explicit open happened while the dialog was open.
        for outcome in [
            PickerOutcome::Selected(PathBuf::from("picked.png")),
            PickerOutcome::Cancelled,
            PickerOutcome::Error("portal missing".into()),
        ] {
            assert_eq!(
                picker_action(outcome, current, current + 1),
                PickerAction::Stale
            );
        }
    }

    #[test]
    fn corrupt_midpoint_commits_its_folder_but_keeps_the_old_image() {
        let dir = tempfile::TempDir::new().unwrap();
        let first = dir.path().join("01.png");
        RgbaImage::from_pixel(2, 2, Rgba([1, 0, 0, 255]))
            .save(&first)
            .unwrap();
        let corrupt = dir.path().join("02.png");
        std::fs::write(&corrupt, b"not an image").unwrap();
        let last = dir.path().join("03.png");
        RgbaImage::from_pixel(2, 2, Rgba([3, 0, 0, 255]))
            .save(&last)
            .unwrap();

        let mut load = LoadGeneration::default();
        let shown = load.begin();
        assert!(load.commit(shown, &AtomicBool::new(false), Ok(static_image(9)),));

        // Explicit open of the corrupt middle item: folder scan succeeds, the
        // decode fails, so the old pixels stay while the folder is installed.
        let id = load.begin();
        let scanned = FolderCursor::open(&corrupt);
        let request = Request {
            id,
            cancel: Arc::new(AtomicBool::new(false)),
            kind: RequestKind::Explicit,
        };
        let (accepted, cursor) =
            commit_snapshot(&mut load, &request, scanned, Err("not an image".into()));
        assert!(accepted);
        let cursor = cursor.expect("corrupt middle item keeps its folder");
        assert_eq!(cursor.position(), (2, 3));
        assert_eq!(
            load.image().unwrap().pixels.get_pixel(0, 0),
            &Rgba([9, 0, 0, 255])
        );
        assert!(load.error().is_some());

        // Cancelled and stale results never install their scanned folder.
        let cancelled = load.begin();
        let request = Request {
            id: cancelled,
            cancel: Arc::new(AtomicBool::new(true)),
            kind: RequestKind::Explicit,
        };
        let (accepted, cursor) = commit_snapshot(
            &mut load,
            &request,
            FolderCursor::open(&last),
            Ok(static_image(3)),
        );
        assert!(!accepted);
        assert!(cursor.is_none());
        let stale = load.begin();
        let fresh = load.begin();
        let request = Request {
            id: stale,
            cancel: Arc::new(AtomicBool::new(false)),
            kind: RequestKind::Explicit,
        };
        let (accepted, cursor) = commit_snapshot(
            &mut load,
            &request,
            FolderCursor::open(&last),
            Ok(static_image(3)),
        );
        assert!(!accepted);
        assert!(cursor.is_none());
        assert!(load.commit(fresh, &AtomicBool::new(false), Ok(static_image(4)),));
        assert_eq!(
            load.image().unwrap().pixels.get_pixel(0, 0),
            &Rgba([4, 0, 0, 255])
        );
    }

    #[test]
    fn actual_scale_is_one_image_pixel_per_physical_pixel() {
        for dpi in [1., 1.25, 1.5, 2.] {
            assert!((actual_scale(dpi) * dpi - 1.).abs() < 1e-6, "dpi={dpi}");
        }
    }

    #[test]
    fn fit_scale_contains_the_image_and_never_upscales() {
        let viewport = [0., 0., 1000., 800.];
        let scale = fit_scale(viewport, (4000, 4000), 1.);
        assert!(4000. * scale <= 800. + 0.001);
        assert!((scale - 0.2).abs() < 1e-6);

        let small = fit_scale(viewport, (10, 10), 1.);
        assert!((small - 1.).abs() < 1e-6);
        let retina = fit_scale(viewport, (10, 10), 2.);
        assert!((retina - 0.5).abs() < 1e-6);
    }

    #[test]
    fn preview_strip_inset_moves_the_canvas_and_fit_with_it() {
        let full = canvas_viewport(1100., 760., false);
        assert_eq!(full, [0., TOOLBAR_H, 1100., 760.]);
        let shown = canvas_viewport(1100., 760., true);
        assert_eq!(shown, [0., TOOLBAR_H, 1100., 760. - STRIP_HEIGHT]);
        assert_eq!(shown[3] - shown[1], 760. - TOOLBAR_H - STRIP_HEIGHT);

        let dimensions = (4000, 4000);
        let hidden_scale = fit_scale(full, dimensions, 1.);
        let shown_scale = fit_scale(shown, dimensions, 1.);
        assert!(shown_scale < hidden_scale);
        assert!((4000. * shown_scale - (shown[3] - shown[1])).abs() < 0.01);

        // Hiding is local state: the original rectangle comes back unchanged.
        assert_eq!(canvas_viewport(1100., 760., false), full);
    }

    #[test]
    fn tiny_fit_is_not_clipped_and_does_not_jump_on_zoom_or_drag() {
        let viewport = [0., TOOLBAR_H, 1100., TOOLBAR_H + 716.];
        let dimensions = (60_000, 100);
        let fit = effective_scale(Zoom::Fit, viewport, dimensions, 1.);

        assert!(fit < MIN_SCALE, "fit={fit}");
        assert!(dimensions.0 as f32 * fit <= 1100. + 0.001);
        assert!(dimensions.1 as f32 * fit <= 716. + 0.001);

        // Dragging converts Fit into Free at the same scale, not the 2% floor.
        assert_eq!(
            effective_scale(Zoom::Free(fit), viewport, dimensions, 1.),
            fit
        );
        // Zooming out at that fit holds it; zooming in moves normally.
        assert_eq!(zoomed_scale(fit, 0.5), fit);
        assert!(zoomed_scale(fit, 1.25) > fit);
        assert!((zoomed_scale(0.1, 0.001) - MIN_SCALE).abs() < 1e-6);
    }

    #[test]
    fn zoom_anchor_holds_the_image_point_at_a_fit_below_the_floor() {
        let viewport = [0., TOOLBAR_H, 1100., TOOLBAR_H + 716.];
        let dimensions = (60_000, 100);
        let old_scale = effective_scale(Zoom::Fit, viewport, dimensions, 1.);
        let new_scale = zoomed_scale(old_scale, 1.25);
        let cursor = [300., 402.];

        let old_origin = origin_for(viewport, dimensions, old_scale, [0., 0.]);
        let before = [
            (cursor[0] - old_origin[0]) / old_scale,
            (cursor[1] - old_origin[1]) / old_scale,
        ];
        let pan = pan_for_anchor(cursor, dimensions, viewport, old_scale, [0., 0.], new_scale);
        let new_origin = origin_for(viewport, dimensions, new_scale, pan);
        let after = [
            (cursor[0] - new_origin[0]) / new_scale,
            (cursor[1] - new_origin[1]) / new_scale,
        ];

        assert!((before[0] - after[0]).abs() < 1e-2);
        assert!((before[1] - after[1]).abs() < 1e-2);
    }

    #[test]
    fn zoom_anchor_keeps_the_image_point_under_the_cursor() {
        let viewport = [0., TOOLBAR_H, 1200., 800.];
        let dimensions = (4000, 3000);
        let old_scale = 0.4;
        let old_pan = [17., -9.];
        let cursor = [333., 421.];
        let new_scale = 0.9;

        let old_origin = origin_for(viewport, dimensions, old_scale, old_pan);
        let image_before = [
            (cursor[0] - old_origin[0]) / old_scale,
            (cursor[1] - old_origin[1]) / old_scale,
        ];
        let pan = pan_for_anchor(cursor, dimensions, viewport, old_scale, old_pan, new_scale);
        let new_origin = origin_for(viewport, dimensions, new_scale, pan);
        let image_after = [
            (cursor[0] - new_origin[0]) / new_scale,
            (cursor[1] - new_origin[1]) / new_scale,
        ];

        assert!((image_before[0] - image_after[0]).abs() < 1e-3);
        assert!((image_before[1] - image_after[1]).abs() < 1e-3);
    }

    fn strip_layout_fixture() -> StripLayout {
        StripLayout {
            width: 1100.,
            offset: 0.,
            top: 652.,
            generation: 7,
            length: 12,
        }
    }

    fn strip_press_fixture() -> StripPress {
        StripPress {
            x: 100.,
            y: 700.,
            layout: strip_layout_fixture(),
            target: Some(3),
            moved: false,
        }
    }

    #[test]
    fn strip_click_requires_the_pressed_target_and_unchanged_layout() {
        let press = strip_press_fixture();
        assert_eq!(
            strip_click(&press, 100.5, 700.5, strip_layout_fixture()),
            StripClick::Click(3),
            "a click inside the slop keeps the pressed cell"
        );

        // A real drag cancels even when the pointer returns to the press point.
        let mut dragged = press;
        dragged.moved = true;
        assert_eq!(
            strip_click(&dragged, press.x, press.y, strip_layout_fixture()),
            StripClick::Cancel("moved")
        );
        assert_eq!(
            strip_click(&press, 103., 700., strip_layout_fixture()),
            StripClick::Cancel("moved")
        );

        // Folder change, layout change, and a stale target all cancel.
        assert_eq!(
            strip_click(
                &press,
                100.,
                700.,
                StripLayout {
                    generation: 8,
                    ..strip_layout_fixture()
                }
            ),
            StripClick::Cancel("folder")
        );
        for layout in [
            StripLayout {
                width: 1101.,
                ..strip_layout_fixture()
            },
            StripLayout {
                offset: 20.,
                ..strip_layout_fixture()
            },
            StripLayout {
                top: 653.,
                ..strip_layout_fixture()
            },
        ] {
            assert_eq!(
                strip_click(&press, 100., 700., layout),
                StripClick::Cancel("layout")
            );
        }
        assert_eq!(
            strip_click(
                &press,
                100.,
                700.,
                StripLayout {
                    length: 3,
                    ..strip_layout_fixture()
                }
            ),
            StripClick::Cancel("target")
        );
        let empty = StripPress {
            target: None,
            ..press
        };
        assert_eq!(
            strip_click(&empty, 100., 700., strip_layout_fixture()),
            StripClick::Cancel("target")
        );

        // Release above the strip is never a click.
        let edge = StripPress { y: 653., ..press };
        assert_eq!(
            strip_click(&edge, 100., 651., strip_layout_fixture()),
            StripClick::Cancel("outside")
        );
    }

    #[test]
    fn explicit_open_in_flight_refuses_press_and_commit_clears_the_old_gesture() {
        let layout = strip_layout_fixture();
        let press = strip_press(false, 100., 700., layout, Some(3)).expect("press while idle");

        // B's explicit open is in flight: pressing the strip starts no gesture.
        assert!(
            strip_press(true, 100., 700., layout, Some(3)).is_none(),
            "no press while an explicit open runs"
        );
        assert_eq!(
            strip_release(None, press.x, press.y, layout),
            Err("cancelled")
        );

        // A gesture held from before B started carries B's request generation
        // and the same layout, so it would otherwise hit the old index in B.
        assert_eq!(
            strip_click(&press, press.x, press.y, layout),
            StripClick::Click(3)
        );
        let mut held = Some(press);
        cancel_strip_press(&mut held, RequestKind::Explicit, true);
        assert_eq!(
            strip_release(held, press.x, press.y, layout),
            Err("cancelled")
        );

        // A stale or cancelled completion is not an accepted folder commit.
        let mut stale = Some(press);
        cancel_strip_press(&mut stale, RequestKind::Explicit, false);
        assert!(stale.is_some());
        // Navigation commits keep the gesture; its own generation rules apply.
        let mut nav = Some(press);
        cancel_strip_press(&mut nav, RequestKind::Navigation, true);
        assert!(nav.is_some());
    }

    #[test]
    fn only_an_accepted_failed_navigation_revalidates_the_strip_window() {
        use RequestKind::*;
        assert!(navigation_failure_invalidates(true, Navigation, false));
        assert!(!navigation_failure_invalidates(false, Navigation, false));
        assert!(!navigation_failure_invalidates(true, Navigation, true));
        assert!(!navigation_failure_invalidates(true, Explicit, false));
    }

    #[test]
    fn visible_indices_clip_tiles_to_the_canvas() {
        let tiles = tile_layout_capped(5000, 100, 1024);
        let visible = visible_indices(
            &tiles,
            [0., TOOLBAR_H],
            1.,
            1.,
            [0., TOOLBAR_H, 1000., TOOLBAR_H + 200.],
        );
        assert_eq!(visible, vec![0]);

        let panned = visible_indices(
            &tiles,
            [-4000., TOOLBAR_H],
            1.,
            1.,
            [0., TOOLBAR_H, 1000., TOOLBAR_H + 200.],
        );
        assert_eq!(panned, vec![3, 4]);
    }

    #[test]
    fn bgra_tile_swaps_red_and_blue_without_touching_alpha() {
        let source = RgbaImage::from_pixel(2, 1, Rgba([10, 20, 30, 40]));
        let frame = bgra_frame(source);
        assert_eq!(frame.buffer().get_pixel(0, 0), &Rgba([30, 20, 10, 40]));
        assert_eq!(frame.buffer().dimensions(), (2, 1));
    }

    #[test]
    fn geometry_helpers_agree_on_centered_origin() {
        let viewport = [0., TOOLBAR_H, 1000., TOOLBAR_H + 600.];
        let origin = origin_for(viewport, (2000, 1000), 0.25, [0., 0.]);
        assert_eq!(origin, [250., TOOLBAR_H + 175.]);
        let rect = Rect {
            x: 0,
            y: 0,
            width: 2000,
            height: 1000,
        };
        let geometry = TileGeometry {
            core: rect,
            sample: rect,
        };
        let projected = geometry.project([f64::from(origin[0]), f64::from(origin[1])], 0.25, 1.);
        assert_eq!(projected.sample[0] as f32, origin[0]);
        assert_eq!(projected.sample[1] as f32, origin[1]);
    }
}
