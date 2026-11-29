//! Oxeye's GPUI viewer, pass 2: one real still image.
//!
//! The command line (or a file drop) opens a single image. Decoding happens on
//! a background worker; the UI keeps one request in flight and one latest
//! pending path, and only visible tiles become `RenderImage`s. There is no
//! picker, browsing, animation, editing or disk writing here.

#[allow(dead_code)]
#[path = "../model.rs"]
mod model;
mod state;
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
};

use gpui::{
    AnyElement, App, Bounds, Context, ExternalPaths, FocusHandle, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ObjectFit, Render, RenderImage, ScrollEvent,
    TitlebarOptions, Window, WindowBounds, WindowOptions, div, img, prelude::*, px, rgb, size,
};
use image::RgbaImage;
use state::{LoadGeneration, RequestId};
use viewer::{TileGeometry, intersects};

const TOOLBAR_H: f32 = 44.;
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
                    viewer.update(cx, |viewer, cx| viewer.request_load(path, cx));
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
    gpui::Application::with_platform(platform)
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

struct Request {
    id: RequestId,
    cancel: Arc<AtomicBool>,
}

/// One active load plus the latest queued path. Queueing cancels the active
/// request immediately, so its success or error can never reach the UI.
#[derive(Default)]
struct Requests {
    active: Option<Request>,
    pending: Option<PathBuf>,
}

impl Requests {
    fn is_active(&self) -> bool {
        self.active.is_some()
    }

    fn start(&mut self, request: Request) {
        debug_assert!(self.active.is_none(), "at most one active request");
        self.active = Some(request);
        self.pending = None;
    }

    fn queue(&mut self, path: PathBuf) {
        if let Some(active) = &self.active {
            active.cancel.store(true, Ordering::Relaxed);
            self.pending = Some(path);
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

struct CachedTile {
    image: Arc<RenderImage>,
}

fn commit_completed(
    load: &mut LoadGeneration,
    request: &Request,
    result: Result<state::StaticImage, String>,
) -> bool {
    if request.cancel.load(Ordering::Relaxed) {
        return false;
    }
    load.commit(request.id, &request.cancel, result)
}

struct Viewer {
    load: LoadGeneration,
    requests: Requests,
    attempt: Option<String>,
    name: Option<String>,
    cache: HashMap<usize, CachedTile>,
    zoom: Zoom,
    pan: [f32; 2],
    drag: Option<[f32; 2]>,
    focus_handle: FocusHandle,
}

impl Viewer {
    fn new(cx: &mut Context<Self>) -> Self {
        Self {
            load: LoadGeneration::default(),
            requests: Requests::default(),
            attempt: None,
            name: None,
            cache: HashMap::new(),
            zoom: Zoom::Fit,
            pan: [0., 0.],
            drag: None,
            focus_handle: cx.focus_handle(),
        }
    }

    fn dimensions(&self) -> Option<(u32, u32)> {
        self.load.image().map(|image| image.pixels.dimensions())
    }

    fn geometry(&self, window: &Window) -> Option<ViewGeometry> {
        let dimensions = self.dimensions()?;
        let size = window.viewport_size();
        let dpi = window.scale_factor().max(0.1);
        let viewport = [0., TOOLBAR_H, f32::from(size.width), f32::from(size.height)];
        let scale = effective_scale(self.zoom, viewport, dimensions, dpi);
        Some(ViewGeometry {
            viewport,
            origin: origin_for(viewport, dimensions, scale, self.pan),
            scale,
            dpi,
        })
    }

    fn request_load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.attempt = Some(display_name(&path));
        if self.requests.is_active() {
            self.requests.queue(path);
            cx.notify();
            return;
        }
        self.start_load(path, cx);
    }

    fn start_load(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        let id = self.load.begin();
        let cancel = Arc::new(AtomicBool::new(false));
        self.requests.start(Request {
            id,
            cancel: cancel.clone(),
        });

        let task = cx.background_spawn({
            let path = path.clone();
            let cancel = cancel.clone();
            async move { state::load_static(&path, &cancel) }
        });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            this.update(cx, |viewer, cx| viewer.finish_load(id, path, result, cx))
                .ok();
        })
        .detach();
        cx.notify();
    }

    fn finish_load(
        &mut self,
        id: RequestId,
        path: PathBuf,
        result: Result<state::StaticImage, String>,
        cx: &mut Context<Self>,
    ) {
        let Some(request) = self.requests.take_finished(id) else {
            return;
        };

        if !request.cancel.load(Ordering::Relaxed) {
            let succeeded = result.is_ok();
            let committed = commit_completed(&mut self.load, &request, result);
            if committed && succeeded {
                self.name = Some(display_name(&path));
                self.zoom = Zoom::Fit;
                self.pan = [0., 0.];
                self.drop_cache(cx);
                if let Some(image) = self.load.image() {
                    eprintln!(
                        "GPUI_VIEWER_LOAD name={} width={} height={} tiles={}",
                        self.name.as_deref().unwrap_or("?"),
                        image.pixels.width(),
                        image.pixels.height(),
                        image.tiles.len()
                    );
                }
            } else if committed {
                let error = self.load.error().unwrap_or("unknown error").to_owned();
                eprintln!("GPUI_VIEWER_ERROR error={error}");
            }
        }
        cx.notify();

        if let Some(next) = self.requests.pending.take() {
            self.start_load(next, cx);
        }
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
        match key {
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
            self.request_load(path.clone(), cx);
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
}

impl Render for Viewer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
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

        let name = self
            .name
            .clone()
            .or_else(|| self.attempt.clone())
            .unwrap_or_else(|| "未打开图片".into());
        let status = if self.requests.is_active() {
            (
                format!("正在打开 {}…", self.attempt.as_deref().unwrap_or("图片")),
                ACCENT,
            )
        } else if let Some(error) = self.load.error() {
            (format!("无法打开：{error}"), ERROR)
        } else if let Some(geometry) = geometry {
            (
                format!("{:.0}%", geometry.scale * geometry.dpi * 100.),
                MUTED,
            )
        } else {
            ("等待打开图片".into(), MUTED)
        };
        let hint_color = if self.load.error().is_some() && !self.requests.is_active() {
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
            let hint = if self.requests.is_active() {
                "正在加载图片…".to_string()
            } else if self.load.error().is_some() {
                "无法打开图片，请检查文件或命令行参数。".to_string()
            } else {
                "用命令行打开一张图片：oxeye-gpui <路径>\n也可以把图片拖到窗口里。".to_string()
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
                    .child(
                        div()
                            .max_w(px(420.))
                            .truncate()
                            .text_xs()
                            .text_color(rgb(status.1))
                            .child(status.0),
                    )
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
    }
}

fn display_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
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
fn bgra_frame(crop: RgbaImage) -> image::Frame {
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
        });
        requests.queue(PathBuf::from("b.png"));
        requests.queue(PathBuf::from("c.png"));

        assert!(a_cancel.load(Ordering::Relaxed));
        assert!(requests.is_active());
        assert_eq!(requests.pending.as_deref(), Some(Path::new("c.png")));

        // A finishes successfully after being superseded: the shown image must
        // stay X, and B must never be started.
        let finished = requests.take_finished(a).unwrap();
        assert!(!commit_completed(&mut load, &finished, Ok(static_image(2))));
        assert!(!commit_completed(
            &mut load,
            &finished,
            Err("a failed".into())
        ));
        assert_eq!(
            load.image().unwrap().pixels.get_pixel(0, 0),
            &Rgba([1, 0, 0, 255])
        );
        assert!(load.error().is_none());
        assert!(!requests.is_active());
        assert_eq!(requests.pending.as_deref(), Some(Path::new("c.png")));

        // Only the latest queued path starts; its failure also keeps X.
        let next = requests.pending.take().unwrap();
        assert_eq!(next, PathBuf::from("c.png"));
        let c = load.begin();
        requests.start(Request {
            id: c,
            cancel: Arc::new(AtomicBool::new(false)),
        });
        let finished = requests.take_finished(c).unwrap();
        assert!(commit_completed(
            &mut load,
            &finished,
            Err("c failed".into())
        ));
        assert_eq!(
            load.image().unwrap().pixels.get_pixel(0, 0),
            &Rgba([1, 0, 0, 255])
        );
        assert_eq!(load.error(), Some("c failed"));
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
