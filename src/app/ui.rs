//! The GPUI shell: window, input routing, painting and native dialogs.
//!
//! Every decision lives in the parent module. This one runs
//! [`Oxeye::logic`] before each output frame, turns events into core calls,
//! and executes the queued [`Command`]s.

use std::{ops::Range, rc::Rc, time::Instant};

use gpui::{
    AnyElement, App, AppContext as _, Bounds, BoxShadow, ClickEvent, ClipboardItem, ContentMask,
    Context, CursorStyle, Div, ElementId, ElementInputHandler, Entity, EntityInputHandler,
    ExternalPaths, FocusHandle, Hsla, KeyDownEvent, Menu, MenuItem, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ObjectFit, PathPromptOptions, Pixels, Render, RenderImage, Role,
    ScrollEvent, ShapedLine, SharedString, Stateful, TextRun, TitlebarOptions, UTF16Selection,
    UnderlineStyle, Window, WindowAppearance, WindowBounds, WindowOptions, actions, canvas, div,
    fill, img, outline, point, prelude::*, px, rgb, size,
};

use super::*;
use crate::{
    collage::{BACKGROUNDS, SHAPES, SIZES, TEMPLATES},
    model::LoopMode,
    text_field::Move,
    thumb_ui::STRIP_HEIGHT,
};

actions!(oxeye, [Quit]);

/// Wheel lines arrive three per notch; this keeps one notch near 1.13x zoom.
const WHEEL_LINE: f32 = 8.;

pub fn run(initial: Option<PathBuf>) {
    // macOS hands over files as events, not arguments, and may do so before
    // the window exists.
    let ctx = Ctx::default();
    let (sender, opened) = mpsc::channel();
    let wake = ctx.clone();
    let application = platform_application();
    application.on_open_urls(move |urls| {
        let _ = sender.send(urls.iter().filter_map(|url| file_of(url)).collect());
        wake.request_repaint();
    });
    application.run(move |cx| {
        let bounds = Bounds::centered(None, size(px(1060.), px(760.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(560.), px(360.))),
            titlebar: Some(TitlebarOptions {
                title: Some("Oxeye".into()),
                ..Default::default()
            }),
            app_id: Some("oxeye".to_owned()),
            icon: window_icon(),
            ..Default::default()
        };
        let opened = cx.open_window(options, |window, cx| {
            let loaded = settings::load_settings();
            let app = Oxeye::from_settings(initial, loaded.settings, loaded.warning);
            cx.new(|cx| Shell::new(app, ctx, opened, window, cx))
        });
        if let Err(error) = opened {
            eprintln!("oxeye: cannot open a window: {error:#}");
            std::process::exit(1);
        }
        cx.activate(true);
    });
}

/// The path in a `file:` URL.
fn file_of(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file://")?;
    let encoded = &rest.as_bytes()[rest.find('/')?..];
    let mut path = Vec::with_capacity(encoded.len());
    let mut at = 0;
    while at < encoded.len() {
        let digits = encoded.get(at + 1..at + 3);
        let byte = digits
            .filter(|_| encoded[at] == b'%')
            .and_then(|digits| std::str::from_utf8(digits).ok())
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        path.push(byte.unwrap_or(encoded[at]));
        at += if byte.is_some() { 3 } else { 1 };
    }
    String::from_utf8(path).ok().map(PathBuf::from)
}

fn platform_application() -> gpui::Application {
    #[cfg(target_os = "linux")]
    let platform: Rc<dyn gpui::Platform> = gpui_linux::current_platform(false);
    #[cfg(target_os = "macos")]
    let platform: Rc<dyn gpui::Platform> = Rc::new(gpui_macos::MacPlatform::new(false));
    #[cfg(target_os = "windows")]
    let platform: Rc<dyn gpui::Platform> = Rc::new(
        gpui_windows::WindowsPlatform::new(false).expect("failed to initialize Windows platform"),
    );
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    compile_error!("Oxeye supports Linux, macOS and Windows");
    gpui::Application::with_platform(platform).with_quit_mode(gpui::QuitMode::LastWindowClosed)
}

fn window_icon() -> Option<Arc<RgbaImage>> {
    // Only X11 takes an icon from the running program.
    if !cfg!(target_os = "linux") {
        return None;
    }
    let bytes = include_bytes!("../../assets/icons/oxeye-256.png");
    image::load_from_memory(bytes)
        .ok()
        .map(|icon| Arc::new(icon.into_rgba8()))
}

#[derive(Clone, Copy)]
struct Palette {
    canvas: Hsla,
    surface: Hsla,
    text: Hsla,
    muted: Hsla,
    border: Hsla,
    accent: Hsla,
    accent_bg: Hsla,
    warning: Hsla,
    warning_bg: Hsla,
    error: Hsla,
    error_bg: Hsla,
}

impl Palette {
    fn current(window: &Window) -> Self {
        let dark = matches!(
            window.appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        );
        let [
            canvas,
            surface,
            text,
            muted,
            border,
            accent,
            accent_bg,
            warning,
            warning_bg,
            error,
            error_bg,
        ] = if dark {
            [
                0x14191c, 0x1e2529, 0xe3e9ed, 0xa1afb8, 0x323d44, 0xb8d3ff, 0x2b4364, 0xefcf9a,
                0x3b3223, 0xffc9bf, 0x462f2e,
            ]
        } else {
            [
                0xf1f3f5, 0xffffff, 0x202b33, 0x61717e, 0xdde3e8, 0x244f87, 0xe4edfc, 0x7a5200,
                0xfff4dc, 0x8b3029, 0xffeae6,
            ]
        }
        .map(|color| Hsla::from(rgb(color)));
        Self {
            canvas,
            surface,
            text,
            muted,
            border,
            accent,
            accent_bg,
            warning,
            warning_bg,
            error,
            error_bg,
        }
    }
}

/// GPU copies of the tiles on screen. Keys are addresses, and each entry keeps
/// its frame alive, so an address cannot be reused while it is a key.
#[derive(Default)]
struct TileTextures {
    map: HashMap<(usize, usize), (Arc<TiledFrame>, Arc<RenderImage>)>,
    painted: Vec<(usize, usize)>,
}

impl TileTextures {
    fn get(&mut self, frame: &Arc<TiledFrame>, index: usize) -> Arc<RenderImage> {
        let key = (Arc::as_ptr(frame) as usize, index);
        self.painted.push(key);
        let (_, image) = self.map.entry(key).or_insert_with(|| {
            let tile = &frame.tiles[index];
            let sample = tile.geometry.sample;
            (
                Arc::clone(frame),
                bgra_image(sample.width, sample.height, tile.bgra.clone()),
            )
        });
        Arc::clone(image)
    }

    /// Drops everything the last frame did not paint and returns its textures.
    fn retire(&mut self) -> Vec<Arc<RenderImage>> {
        let painted = std::mem::take(&mut self.painted);
        self.map
            .extract_if(|key, _| !painted.contains(key))
            .map(|(_, (_, image))| image)
            .collect()
    }
}

/// GPUI wants BGRA.
fn render_image(width: u32, height: u32, rgba: &[u8]) -> Arc<RenderImage> {
    let mut bytes = rgba.to_vec();
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    bgra_image(width, height, bytes)
}

fn bgra_image(width: u32, height: u32, bytes: Vec<u8>) -> Arc<RenderImage> {
    let pixels = RgbaImage::from_raw(width, height, bytes).expect("four bytes per pixel");
    Arc::new(RenderImage::new(vec![image::Frame::new(pixels)]))
}

/// One picture of a strip, `left` points from its start.
fn strip_cell(
    palette: Palette,
    left: f32,
    active: bool,
    picture: Option<Arc<RenderImage>>,
    caption: String,
) -> Div {
    div()
        .absolute()
        .left(px(left + 1.))
        .top(px(4.))
        .w(px(CELL_WIDTH - 2.))
        .h(px(STRIP_HEIGHT - 9.))
        .p(px(4.))
        .rounded(px(6.))
        .border(px(if active { 2. } else { 1. }))
        .border_color(if active {
            palette.accent
        } else {
            palette.border
        })
        .bg(if active {
            palette.accent_bg
        } else {
            palette.canvas
        })
        .flex()
        .flex_col()
        .child(
            div()
                .flex_1()
                .min_h_0()
                .w_full()
                .flex()
                .items_center()
                .justify_center()
                .map(|cell| match picture {
                    Some(image) => {
                        cell.child(img(image).size_full().object_fit(ObjectFit::Contain))
                    }
                    None => cell.child(label("…", 16., palette.muted)),
                }),
        )
        .child(
            label(
                caption,
                10.,
                if active {
                    palette.accent
                } else {
                    palette.muted
                },
            )
            .w_full()
            .text_center()
            .truncate(),
        )
}

struct Shell {
    app: Oxeye,
    ctx: Ctx,
    /// Files the system asked to open.
    opened: Receiver<Vec<PathBuf>>,
    focus: FocusHandle,
    tiles: TileTextures,
    thumbs: HashMap<SourceRef, (Arc<RgbaImage>, Arc<RenderImage>)>,
    /// The same for the row of frames, by the address of the kept pixels.
    shots: HashMap<usize, (Arc<RgbaImage>, Arc<RenderImage>)>,
    /// Where that row was laid out last.
    frame_row: Rect,
    /// Kept open: X11 and Wayland serve a copy from the process that made it.
    clipboard: Option<arboard::Clipboard>,
    dialog_open: bool,
    name_line: Option<NameLine>,
    /// Where the strip was laid out last.
    strip: Rect,
    /// The window is too low for the collage tools and the strip together.
    short: bool,
    started: Instant,
}

type Click = fn(&mut Oxeye, &Ctx);

#[derive(Clone, Copy, PartialEq)]
enum Tone {
    Normal,
    Danger,
}

struct Button {
    id: ElementId,
    label: SharedString,
    hint: SharedString,
    enabled: bool,
    active: bool,
    tone: Tone,
    /// Dialog buttons follow the core's own Tab order instead.
    tab: bool,
}

fn button(
    id: &'static str,
    label: impl Into<SharedString>,
    hint: impl Into<SharedString>,
) -> Button {
    Button {
        id: id.into(),
        label: label.into(),
        hint: hint.into(),
        enabled: true,
        active: false,
        tone: Tone::Normal,
        tab: true,
    }
}

impl Button {
    fn nth(mut self, index: usize) -> Self {
        if let ElementId::Name(name) = &self.id {
            self.id = ElementId::NamedInteger(name.clone(), index as u64);
        }
        self
    }

    fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    fn danger(mut self) -> Self {
        self.tone = Tone::Danger;
        self
    }

    fn modal(mut self) -> Self {
        self.tab = false;
        self
    }

    fn on(
        self,
        palette: Palette,
        cx: &Context<Shell>,
        action: impl Fn(&mut Oxeye, &Ctx) + 'static,
    ) -> Stateful<Div> {
        // A disabled button keeps full-strength text and only loses its fill.
        let (text, background, border) = match self.tone {
            _ if !self.enabled => (palette.muted, palette.canvas, palette.border),
            Tone::Danger if self.active => (palette.error_bg, palette.error, palette.error),
            Tone::Danger => (palette.error, palette.error_bg, palette.error),
            Tone::Normal if self.active => (palette.accent, palette.accent_bg, palette.accent),
            Tone::Normal => (palette.text, palette.surface, palette.border),
        };
        let hover = match self.tone {
            Tone::Danger => palette.error,
            Tone::Normal => palette.accent,
        };
        let hint = self.hint.clone();
        div()
            .id(self.id)
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .min_w(px(34.))
            .h(px(28.))
            .px(px(10.))
            .rounded(px(6.))
            .border_1()
            .border_color(border)
            .bg(background)
            .text_color(text)
            .text_size(px(12.5))
            .whitespace_nowrap()
            .role(Role::Button)
            .aria_label(self.label.clone())
            .aria_description(self.hint)
            .child(self.label)
            .tooltip(move |_, cx| {
                let text = hint.clone();
                cx.new(|_| Tip { text, palette }).into()
            })
            .when(self.enabled, |this| {
                this.cursor_pointer()
                    .hover(move |style| style.border_color(hover))
                    .when(self.tab, |this| {
                        this.tab_index(0)
                            .focus_visible(move |style| style.border_color(hover).border_2())
                    })
                    .on_click(cx.listener(move |shell, _: &ClickEvent, _, _| {
                        action(&mut shell.app, &shell.ctx);
                        shell.ctx.request_repaint();
                    }))
            })
    }
}

struct Tip {
    text: SharedString,
    palette: Palette,
}

impl Render for Tip {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .max_w(px(360.))
            .px(px(8.))
            .py(px(5.))
            .rounded(px(5.))
            .border_1()
            .border_color(self.palette.border)
            .bg(self.palette.surface)
            .text_color(self.palette.text)
            .text_size(px(11.5))
            .child(self.text.clone())
    }
}

fn label(text: impl Into<SharedString>, points: f32, color: Hsla) -> Div {
    div()
        .text_size(px(points))
        .text_color(color)
        .child(text.into())
}

fn separator(palette: Palette) -> Div {
    div().w(px(1.)).h(px(20.)).flex_none().bg(palette.border)
}

fn dot(color: Hsla) -> Div {
    div().size(px(6.)).flex_none().rounded_full().bg(color)
}

fn to_pixels(rect: Rect) -> Bounds<Pixels> {
    Bounds::new(
        point(px(rect.min.x), px(rect.min.y)),
        size(px(rect.width()), px(rect.height())),
    )
}

fn to_rect(bounds: Bounds<Pixels>) -> Rect {
    Rect::from_min_size(
        Pos2::new(bounds.origin.x.into(), bounds.origin.y.into()),
        vec2(bounds.size.width.into(), bounds.size.height.into()),
    )
}

fn to_pos(position: gpui::Point<Pixels>) -> Pos2 {
    Pos2::new(position.x.into(), position.y.into())
}

fn modifiers(modifiers: &gpui::Modifiers) -> Modifiers {
    Modifiers {
        alt: modifiers.alt,
        shift: modifiers.shift,
        command: modifiers.control || (cfg!(target_os = "macos") && modifiers.platform),
    }
}

fn cursor_style(cursor: Cursor) -> CursorStyle {
    match cursor {
        Cursor::Crosshair => CursorStyle::Crosshair,
        Cursor::Grab => CursorStyle::OpenHand,
        Cursor::Grabbing => CursorStyle::ClosedHand,
        Cursor::ResizeNwSe => CursorStyle::ResizeUpLeftDownRight,
        Cursor::ResizeNeSw => CursorStyle::ResizeUpRightDownLeft,
        Cursor::ResizeVertical => CursorStyle::ResizeUpDown,
        Cursor::ResizeHorizontal => CursorStyle::ResizeLeftRight,
    }
}

impl Shell {
    fn new(
        app: Oxeye,
        ctx: Ctx,
        opened: Receiver<Vec<PathBuf>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        cx.observe_window_appearance(window, |_, _, cx| cx.notify())
            .detach();

        let weak = cx.weak_entity();
        window.on_window_should_close(cx, move |_, cx| {
            // Always veto: the core queues the real close once nothing is
            // being written.
            weak.update(cx, |shell, _| shell.app.request_close(&shell.ctx))
                .is_err()
        });
        let handle = window.window_handle();
        let weak = cx.weak_entity();
        App::on_action(cx, move |_: &Quit, cx| {
            let _ = weak.update(cx, |shell, _| shell.app.request_close(&shell.ctx));
        });
        cx.set_menus(vec![
            Menu::new("Oxeye").items([MenuItem::action(app.text().quit, Quit)]),
        ]);
        cx.on_app_quit(|shell, _| {
            shell.app.quitting(&shell.ctx);
            async {}
        })
        .detach();

        let wait = ctx.clone();
        cx.spawn(async move |shell, cx| {
            loop {
                let executor = cx.background_executor().clone();
                wait.wait_until_due(|delay| executor.timer(delay)).await;
                // Background work also advances while the window is hidden and
                // nothing is painted, so a save can finish and close it.
                let alive = handle.update(cx, |_, window, cx| {
                    shell.update(cx, |shell, cx| {
                        while let Ok(paths) = shell.opened.try_recv() {
                            shell.app.drop_files(paths, &shell.ctx);
                        }
                        shell.app.logic(&shell.ctx);
                        shell.run_commands(window, cx);
                        cx.notify();
                    })
                });
                if !matches!(alive, Ok(Ok(()))) {
                    break;
                }
            }
        })
        .detach();
        ctx.request_repaint();
        Self {
            app,
            ctx,
            opened,
            focus,
            tiles: TileTextures::default(),
            thumbs: HashMap::new(),
            shots: HashMap::new(),
            frame_row: Rect::NOTHING,
            clipboard: None,
            dialog_open: false,
            name_line: None,
            strip: Rect::NOTHING,
            short: false,
            started: Instant::now(),
        }
    }

    fn run_commands(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        for command in self.ctx.take_commands() {
            match command {
                Command::Close => window.remove_window(),
                Command::Fullscreen(on) => {
                    if window.is_fullscreen() != on {
                        window.toggle_fullscreen();
                    }
                }
                Command::CopyImage(image) => self.copy(image),
                Command::PickOpen(purpose) => self.pick_open(purpose, window, cx),
                Command::PickSave { directory, name } => {
                    self.pick_save(&directory, &name, window, cx)
                }
            }
        }
    }

    /// GPUI's Linux clipboard only offers text, so images go through arboard.
    fn copy(&mut self, image: RgbaImage) {
        let result = match &mut self.clipboard {
            Some(clipboard) => Ok(clipboard),
            empty => arboard::Clipboard::new().map(|clipboard| empty.insert(clipboard)),
        }
        .and_then(|clipboard| {
            clipboard.set_image(arboard::ImageData {
                width: image.width() as usize,
                height: image.height() as usize,
                bytes: image.into_raw().into(),
            })
        });
        if let Err(error) = result {
            let prefix = self.app.text().copy_failed_prefix;
            self.fail(prefix, error);
        }
    }

    fn fail(&mut self, prefix: &str, error: impl std::fmt::Display) {
        self.app
            .set_feedback(FeedbackKind::Error, format!("{prefix}{error}"), &self.ctx);
    }

    fn pick_open(&mut self, purpose: PickPurpose, window: &Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.dialog_open, true) {
            return;
        }
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: purpose == PickPurpose::Frame,
            prompt: Some(self.app.text().open_picker_title.into()),
        });
        cx.spawn_in(window, async move |shell, cx| {
            let answer = answer.await;
            let _ = shell.update(cx, |shell, _| {
                shell.dialog_open = false;
                match answer {
                    Ok(Ok(Some(paths))) => {
                        shell.app.picked_open(purpose, paths, &shell.ctx);
                    }
                    Ok(Err(error)) => shell.fail(shell.app.text().dialog_failed_prefix, error),
                    _ => {}
                }
                shell.ctx.request_repaint();
            });
        })
        .detach();
    }

    fn pick_save(&mut self, directory: &Path, name: &str, window: &Window, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.dialog_open, true) {
            return;
        }
        let answer = cx.prompt_for_new_path(directory, Some(name));
        cx.spawn_in(window, async move |shell, cx| {
            let answer = answer.await;
            let _ = shell.update(cx, |shell, _| {
                shell.dialog_open = false;
                match answer {
                    Ok(Ok(Some(path))) => shell.app.save_as_picked(path, &shell.ctx),
                    Ok(Err(error)) => shell.fail(shell.app.text().dialog_failed_prefix, error),
                    _ => {}
                }
                shell.ctx.request_repaint();
            });
        })
        .detach();
    }

    /// Keys that edit the name. Typed characters are left alone: the system
    /// sends them, or what an input method makes of them, as text.
    fn name_field_key(&mut self, stroke: &gpui::Keystroke, cx: &mut Context<Self>) -> bool {
        let modifiers = modifiers(&stroke.modifiers);
        let Some(field) = self.app.name_field() else {
            return false;
        };
        let extend = modifiers.shift;
        match stroke.key.as_str() {
            "left" if !modifiers.command => field.step(Move::Left, extend),
            "right" if !modifiers.command => field.step(Move::Right, extend),
            "home" | "left" => field.step(Move::Start, extend),
            "end" | "right" => field.step(Move::End, extend),
            "backspace" => field.delete(true),
            "delete" => field.delete(false),
            "a" if modifiers.command => field.select_all(),
            "c" | "x" if modifiers.command => {
                if !field.selection().is_empty() {
                    cx.write_to_clipboard(ClipboardItem::new_string(
                        field.selected_text().to_owned(),
                    ));
                    if stroke.key == "x" {
                        field.replace(None, "");
                    }
                }
            }
            "v" if modifiers.command => {
                if let Some(text) = cx.read_from_clipboard().and_then(|item| item.text()) {
                    field.replace(None, &text);
                }
            }
            _ => return false,
        }
        self.app.name_changed(&self.ctx);
        true
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if self.app.name_field().is_some() {
            if self.name_field_key(stroke, cx) {
                cx.stop_propagation();
                return;
            }
            // Space is text here.
            if !matches!(stroke.key.as_str(), "enter" | "escape" | "tab") {
                return;
            }
        }
        let Some(key) = Key::from_name(&stroke.key, stroke.key_char.as_deref()) else {
            return;
        };
        let modifiers = modifiers(&stroke.modifiers);
        if !self.app.modal_open() {
            if key == Key::Tab && !modifiers.command && !modifiers.alt {
                if modifiers.shift {
                    window.focus_prev(cx);
                } else {
                    window.focus_next(cx);
                }
                cx.notify();
                return;
            }
            if !self.focus.is_focused(window) {
                match key {
                    // The focused button turns these into a click.
                    Key::Enter | Key::Space if modifiers == Modifiers::default() => return,
                    Key::Escape => {
                        window.focus(&self.focus, cx);
                        cx.notify();
                        return;
                    }
                    _ => {}
                }
            }
        }
        self.app
            .key_pressed(key, modifiers, event.is_held, &self.ctx);
        cx.stop_propagation();
    }

    fn header(&self, palette: Palette, cx: &Context<Self>) -> impl IntoElement {
        let app = &self.app;
        let text = app.text();
        let previews = app.settings.thumbnails_visible;
        bar(palette)
            .border_b_1()
            .flex()
            .items_center()
            .gap(px(8.))
            .child(label("Oxeye", 17., palette.text).font_weight(gpui::FontWeight::BOLD))
            .child(
                label(app.display_name(), 12., palette.muted)
                    .flex_1()
                    .min_w_0()
                    .truncate(),
            )
            .child(
                button("collage-mode", text.collage, text.collage_tooltip)
                    .active(app.collage.open)
                    .enabled(app.edit_ui.is_none() && !app.frames.open)
                    .on(palette, cx, |app, ctx| app.toggle_collage(ctx)),
            )
            .child(
                button("frames-mode", "GIF", text.frames_tooltip)
                    .active(app.frames.open)
                    .enabled(app.edit_ui.is_none() && !app.collage.open)
                    .on(palette, cx, |app, ctx| app.toggle_frames(ctx)),
            )
            .child(
                button("open", text.open, text.open_tooltip)
                    .on(palette, cx, |app, ctx| app.open(ctx)),
            )
            .child(
                button(
                    "previews",
                    if previews {
                        text.previews_hide
                    } else {
                        text.previews_show
                    },
                    text.previews_tooltip,
                )
                .active(previews)
                .on(palette, cx, |app, ctx| app.toggle_previews(ctx)),
            )
            .child(
                button("settings", text.settings, text.settings_tooltip)
                    .active(app.settings_draft.is_some())
                    .on(palette, cx, |app, ctx| app.open_settings(ctx)),
            )
            .child(
                button("fullscreen", text.fullscreen, text.fullscreen_tooltip)
                    .active(app.fullscreen)
                    .on(palette, cx, |app, ctx| app.toggle_fullscreen(ctx)),
            )
    }

    fn notice_banner(
        &self,
        palette: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let notice = self.app.feedback.notice.as_ref()?;
        let text = self.app.text();
        let (tone, background) = match notice.kind {
            FeedbackKind::Error => (palette.error, palette.error_bg),
            FeedbackKind::Success | FeedbackKind::Progress => (palette.accent, palette.accent_bg),
        };
        let mut banner = div()
            .flex_none()
            .flex()
            .flex_col()
            .gap(px(5.))
            .px(px(14.))
            .py(px(7.))
            .bg(background)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .child(dot(tone))
                    .child(label(notice.text.clone(), 12., tone).flex_1().min_w_0())
                    .when(notice.kind == FeedbackKind::Error, |row| {
                        row.child(
                            button("dismiss-notice", text.dismiss, text.dismiss_tooltip).on(
                                palette,
                                cx,
                                |app, ctx| app.dismiss_feedback(ctx),
                            ),
                        )
                    }),
            );
        if notice.kind == FeedbackKind::Progress {
            // A running save cannot be cancelled: the bar only reports that
            // work is still going and offers no button.
            let width = f32::from(window.viewport_size().width) - 28.;
            let phase = (self.started.elapsed().as_secs_f32() * 0.8).fract();
            let (start, end) = indeterminate_span(phase, width.max(80.));
            banner = banner.child(
                div()
                    .h(px(3.))
                    .rounded(px(1.5))
                    .bg(tone.opacity(0.25))
                    .child(
                        div()
                            .ml(px(start))
                            .w(px(end - start))
                            .h_full()
                            .rounded(px(1.5))
                            .bg(tone),
                    ),
            );
            self.ctx.request_repaint_after(Duration::from_millis(33));
        }
        Some(banner.into_any_element())
    }

    fn error_banner(&self, palette: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let detail = self.app.error.clone()?;
        let text = self.app.text();
        Some(
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap(px(8.))
                .px(px(14.))
                .py(px(7.))
                .bg(palette.error_bg)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(
                            label(text.error_title, 12., palette.error)
                                .font_weight(gpui::FontWeight::BOLD),
                        )
                        .child(label(detail, 11., palette.error)),
                )
                .child(
                    button("dismiss-error", text.dismiss, text.dismiss_tooltip).on(
                        palette,
                        cx,
                        |app, _| app.error = None,
                    ),
                )
                .into_any_element(),
        )
    }

    fn footer(&self, palette: Palette, cx: &Context<Self>) -> impl IntoElement {
        let app = &self.app;
        let text = app.text();
        let editing = app.editing();
        let busy = !app.navigation.is_idle();
        let previous = footer_navigation_enabled(editing, busy || app.neighbor(false).is_some());
        let next = footer_navigation_enabled(editing, busy || app.neighbor(true).is_some());
        let has_image = app.tiled.is_some() && !app.arranging();
        let can_rotate = has_image && !app.loading_file;
        let playing = app.playing();
        let stats = app.cache_stats;
        let wide = app.position().map(|position| {
            app.page_overrides
                .get(&position)
                .copied()
                .unwrap_or_default()
        });
        let perform = |action: Action| {
            move |app: &mut Oxeye, ctx: &Ctx| {
                let viewport = app.viewport;
                app.perform(action, viewport, ctx);
            }
        };
        bar(palette)
            .border_t_1()
            // None of these act on a collage or on frames.
            .children((!app.arranging()).then(|| {
                row()
                    .child(
                        button("previous", text.prev, text.prev_tooltip)
                            .enabled(previous)
                            .on(palette, cx, |app, ctx| {
                                app.enqueue_navigation(Navigation::Previous, ctx)
                            }),
                    )
                    .child(
                        button("next", text.next, text.next_tooltip)
                            .enabled(next)
                            .on(palette, cx, |app, ctx| {
                                app.enqueue_navigation(Navigation::Next, ctx)
                            }),
                    )
                    .child(label(app.position_label(), 11., palette.muted))
                    .children(wide.map(|mode| {
                        button("wide", text.wide_label(mode), text.wide_tooltip)
                            .enabled(footer_navigation_enabled(editing, true))
                            .active(mode != PageOverride::Auto)
                            .on(palette, cx, |app, ctx| app.toggle_wide_page(ctx))
                    }))
                    .child(separator(palette))
                    .child(
                        button("zoom-out", "-", text.zoom_out_tooltip)
                            .enabled(has_image)
                            .on(palette, cx, perform(Action::ZoomOut)),
                    )
                    .child(label(app.zoom_label(&self.ctx), 12., palette.text))
                    .child(
                        button("zoom-in", "+", text.zoom_in_tooltip)
                            .enabled(has_image)
                            .on(palette, cx, perform(Action::ZoomIn)),
                    )
                    .child(
                        button("fit", text.fit, text.fit_tooltip)
                            .enabled(has_image)
                            .active(matches!(app.zoom, Zoom::Fit))
                            .on(palette, cx, perform(Action::Fit)),
                    )
                    .child(
                        button("actual", text.actual, text.actual_tooltip)
                            .enabled(has_image)
                            .active(matches!(app.zoom, Zoom::Actual))
                            .on(palette, cx, perform(Action::Actual)),
                    )
                    .when(app.has_animation(), |row| {
                        let name = if playing {
                            text.pause
                        } else if app.all_finished() && app.display_mode == ReadingMode::Book {
                            text.replay
                        } else {
                            text.play
                        };
                        row.child(
                            button("playback", name, text.playback_tooltip)
                                .enabled(!app.loading_file)
                                .active(playing)
                                .on(palette, cx, |app, ctx| app.toggle_playback(ctx)),
                        )
                    })
                    .child(
                        button("rotate-right", text.rotate_right, text.rotate_right_tooltip)
                            .enabled(can_rotate)
                            .on(palette, cx, perform(Action::RotateRight)),
                    )
                    .child(
                        button("rotate-left", text.rotate_left, text.rotate_left_tooltip)
                            .enabled(can_rotate)
                            .on(palette, cx, perform(Action::RotateLeft)),
                    )
                    // The keys still work where there is no room for these.
                    .when(!editing && !self.short, |row| {
                        let ready = app.file_target().is_some_and(|source| !source.is_archive());
                        row.child(separator(palette))
                            .child(
                                button("rename", text.rename, text.rename_tooltip)
                                    .enabled(ready)
                                    .on(palette, cx, perform(Action::Rename)),
                            )
                            .child(
                                button("trash", text.trash, text.trash_tooltip)
                                    .enabled(ready)
                                    .on(palette, cx, perform(Action::Trash)),
                            )
                    })
            }))
            .child(
                div()
                    .mt(px(6.))
                    .flex()
                    .gap(px(12.))
                    .child(
                        label(app.status_text(), 11., palette.muted)
                            .flex_1()
                            .min_w_0()
                            .truncate(),
                    )
                    .child(
                        label(
                            text.prefetch_stats(
                                stats.entries,
                                stats.bytes as f64 / 1_048_576.,
                                stats.loading,
                                app.navigation.pending_len(),
                            ),
                            11.,
                            palette.muted,
                        )
                        .flex_none(),
                    ),
            )
    }

    fn edit_toolbar(&self, palette: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let app = &self.app;
        let edit = app.edit_ui.as_ref()?;
        let text = app.text();
        let dirty = edit.session.dirty();
        let ready = edit.saving.is_none() && edit.confirm.is_none();
        let (state, color) = if dirty {
            (text.editing_unsaved, palette.warning)
        } else {
            (text.editing, palette.accent)
        };
        let perform = |button: Button, action: Action| {
            button.on(palette, cx, move |app: &mut Oxeye, ctx: &Ctx| {
                let viewport = app.viewport;
                app.perform(action, viewport, ctx);
            })
        };
        // The mode stays visible in a clean crop too: the canvas badge is
        // hidden while cropping, so this is the anchor.
        let mut tools = row()
            .child(dot(color))
            .child(label(state, 11., color))
            .child(separator(palette));
        let mut hints = None;
        if let Some(crop) = &edit.crop {
            let aspects = [
                (CropAspect::Free, text.aspect_free),
                (CropAspect::Square, text.aspect_square),
                (CropAspect::FourThree, text.aspect_four_three),
                (CropAspect::ThreeTwo, text.aspect_three_two),
                (CropAspect::SixteenNine, text.aspect_sixteen_nine),
                (CropAspect::Original, text.aspect_original),
            ];
            tools = tools
                .children(
                    aspects
                        .into_iter()
                        .enumerate()
                        .map(|(index, (value, name))| {
                            button("aspect", name, text.crop_aspect_tooltip)
                                .nth(index)
                                .enabled(ready)
                                .active(value == crop.aspect)
                                .on(palette, cx, move |app, _| app.set_crop_aspect(value))
                        }),
                )
                .child(perform(
                    button("crop-apply", text.crop_apply, text.crop_apply_tooltip)
                        .enabled(ready)
                        .active(true),
                    Action::CropApply,
                ))
                .child(perform(
                    button("crop-cancel", text.crop_cancel, text.crop_cancel_tooltip)
                        .enabled(ready),
                    Action::CropCancel,
                ));
            let dpi = self.ctx.pixels_per_point();
            let scale = app.scale_for(app.zoom, app.dimensions, app.viewport.size(), dpi);
            hints = Some(
                row()
                    .mt(px(6.))
                    .child(label(text.crop_hint, 11., palette.muted))
                    .child(label(
                        text.dimensions(crop.rect.w, crop.rect.h),
                        11.,
                        palette.text,
                    ))
                    .when(
                        app.viewport.width() > 0. && crop_needs_zoom(scale, dpi),
                        |row| row.child(label(text.crop_zoom_hint, 11., palette.warning)),
                    ),
            );
        } else {
            // A member of an archive has no file to replace; saying so here
            // beats failing after the confirmation.
            let archive = edit.source.is_archive();
            let copy_only = archive || editable_format(&edit.source).is_none();
            let save_hint = if archive {
                text.archive_cannot_overwrite
            } else if copy_only {
                text.format_cannot_overwrite
            } else {
                text.save_tooltip
            };
            tools = tools
                .child(perform(
                    button("crop", text.crop, text.crop_tooltip).enabled(ready),
                    Action::Edit,
                ))
                .child(perform(
                    button("edit-left", text.rotate_left, text.edit_rotate_tooltip).enabled(ready),
                    Action::RotateLeft,
                ))
                .child(perform(
                    button("edit-right", text.rotate_right, text.edit_rotate_tooltip)
                        .enabled(ready),
                    Action::RotateRight,
                ))
                .child(perform(
                    button("flip-h", text.flip_h, text.flip_h_tooltip).enabled(ready),
                    Action::FlipHorizontal,
                ))
                .child(perform(
                    button("flip-v", text.flip_v, text.flip_v_tooltip).enabled(ready),
                    Action::FlipVertical,
                ))
                .when(app.edit_frames() > 1, |tools| {
                    tools
                        .child(separator(palette))
                        .child(
                            button("frame-back", "◀", text.edit_frame_tooltip)
                                .enabled(ready)
                                .on(palette, cx, |app, ctx| app.step_edit_frame(false, ctx)),
                        )
                        .child(label(
                            text.edit_frame(edit.frame + 1, app.edit_frames()),
                            11.,
                            palette.muted,
                        ))
                        .child(
                            button("frame-forward", "▶", text.edit_frame_tooltip)
                                .enabled(ready)
                                .on(palette, cx, |app, ctx| app.step_edit_frame(true, ctx)),
                        )
                })
                .child(separator(palette))
                .child(perform(
                    button("undo", text.undo, text.undo_tooltip).enabled(ready && dirty),
                    Action::UndoEdit,
                ))
                .child(separator(palette))
                .child(perform(
                    button("save-as", text.save_as, text.save_as_tooltip).enabled(ready),
                    Action::SaveAs,
                ))
                .child(perform(
                    button("save", text.save, save_hint)
                        .danger()
                        .enabled(ready && !copy_only),
                    Action::SaveOverwrite,
                ))
                .child(perform(
                    button("edit-exit", text.edit_exit, text.edit_exit_tooltip).enabled(ready),
                    Action::EditExit,
                ));
        }
        Some(
            bar(palette)
                .border_b_1()
                .child(tools)
                .children(hints)
                .into_any_element(),
        )
    }

    fn collage_toolbar(&self, palette: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let app = &self.app;
        let collage = &app.collage;
        if !collage.open {
            return None;
        }
        let text = app.text();
        let ready = !collage.saving;
        let filled = ready && collage.cells[collage.active].source.is_some();
        let stepper = |id: [&'static str; 2],
                       name: &'static str,
                       value: String,
                       hint: &'static str,
                       step: fn(&mut Oxeye, bool, &Ctx)| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(label(name, 11., palette.muted))
                .child(
                    button(id[0], "-", hint)
                        .enabled(ready)
                        .on(palette, cx, move |app, ctx| step(app, false, ctx)),
                )
                .child(label(value, 12., palette.text))
                .child(
                    button(id[1], "+", hint)
                        .enabled(ready)
                        .on(palette, cx, move |app, ctx| step(app, true, ctx)),
                )
        };
        let layouts = TEMPLATES.into_iter().enumerate().map(|(index, columns)| {
            let active = collage.columns == columns;
            let color = if active {
                palette.accent
            } else {
                palette.muted
            };
            // The label stays for screen readers; the picture is a tiny layout.
            let glyph =
                div()
                    .w(px(24.))
                    .h(px(18.))
                    .flex()
                    .gap(px(2.))
                    .children(columns.iter().map(|rows| {
                        div()
                            .flex_1()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .children((0..*rows).map(|_| div().flex_1().bg(color)))
                    }));
            button("layout", "", text.collage_layout_tooltip)
                .nth(index)
                .enabled(ready)
                .active(active)
                .on(palette, cx, move |app, ctx| {
                    app.set_collage_columns(columns, ctx)
                })
                .px(px(5.))
                .child(glyph)
        });
        let swatches = BACKGROUNDS
            .into_iter()
            .enumerate()
            .map(|(index, [r, g, b])| {
                let color = rgb(u32::from_be_bytes([0, r, g, b]));
                button("background", "", text.collage_background_tooltip)
                    .nth(index)
                    .enabled(ready)
                    .active(index == collage.background)
                    .on(palette, cx, move |app, ctx| {
                        app.collage.background = index;
                        app.refresh_collage(ctx);
                    })
                    .min_w(px(22.))
                    .w(px(22.))
                    .h(px(22.))
                    .px(px(0.))
                    .child(div().size(px(14.)).rounded(px(3.)).bg(color))
            });
        let (across, down) = SHAPES[collage.shape];
        let first = row()
            .children(layouts)
            .child(separator(palette))
            .child(stepper(
                ["columns-less", "columns-more"],
                text.collage_columns,
                collage.columns.len().to_string(),
                text.collage_columns,
                Oxeye::step_collage_columns,
            ))
            .child(stepper(
                ["rows-less", "rows-more"],
                text.collage_rows,
                collage.columns[collage.active_column()].to_string(),
                text.collage_rows_tooltip,
                Oxeye::step_collage_rows,
            ))
            .child(separator(palette))
            .child(stepper(
                ["gap-less", "gap-more"],
                text.collage_gap,
                collage.gap.to_string(),
                text.collage_gap,
                Oxeye::step_collage_gap,
            ))
            .child(div().flex().gap(px(4.)).children(swatches));
        let second = row()
            .child(
                button(
                    "collage-fit",
                    if collage.cells[collage.active].placement.fill {
                        text.collage_fill
                    } else {
                        text.collage_fit
                    },
                    text.collage_fit_tooltip,
                )
                .enabled(filled)
                .on(palette, cx, |app, ctx| {
                    app.place_collage_cell(|place| place.fill = !place.fill, ctx)
                }),
            )
            .child(
                button(
                    "collage-left",
                    text.rotate_left,
                    text.collage_rotate_tooltip,
                )
                .enabled(filled)
                .on(palette, cx, |app, ctx| {
                    app.place_collage_cell(|place| place.turn(false), ctx)
                }),
            )
            .child(
                button(
                    "collage-right",
                    text.rotate_right,
                    text.collage_rotate_tooltip,
                )
                .enabled(filled)
                .on(palette, cx, |app, ctx| {
                    app.place_collage_cell(|place| place.turn(true), ctx)
                }),
            )
            .child(
                button(
                    "collage-choose",
                    text.collage_choose,
                    text.collage_choose_tooltip,
                )
                .enabled(ready)
                .on(palette, cx, |app, ctx| app.pick_collage_cell(ctx)),
            )
            .child(
                button(
                    "collage-clear",
                    text.collage_clear,
                    text.collage_clear_tooltip,
                )
                .enabled(filled)
                .on(palette, cx, |app, ctx| app.clear_collage_cell(ctx)),
            )
            .child(separator(palette))
            .child(
                button(
                    "collage-shape",
                    format!("{across}:{down}"),
                    text.collage_shape_tooltip,
                )
                .enabled(ready)
                .on(palette, cx, |app, ctx| {
                    app.collage.shape = (app.collage.shape + 1) % SHAPES.len();
                    app.refresh_collage(ctx);
                }),
            )
            .child(
                button(
                    "collage-size",
                    format!("{} px", SIZES[collage.size]),
                    text.collage_size_tooltip,
                )
                .enabled(ready)
                .on(palette, cx, |app, ctx| {
                    app.collage.size = (app.collage.size + 1) % SIZES.len();
                    app.refresh_collage(ctx);
                }),
            )
            .child(separator(palette))
            .child(
                button("collage-save", text.save_as, text.collage_save_tooltip)
                    .enabled(ready)
                    .on(palette, cx, |app, ctx| app.save_collage(false, ctx)),
            )
            .child(
                button("collage-keep", text.collage_keep, text.collage_keep_tooltip)
                    .enabled(ready)
                    .on(palette, cx, |app, ctx| app.save_collage(true, ctx)),
            )
            .child(
                button("collage-exit", text.edit_exit, text.collage_exit_tooltip)
                    .enabled(ready)
                    .on(palette, cx, |app, ctx| app.toggle_collage(ctx)),
            );
        Some(
            bar(palette)
                .border_b_1()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(first)
                .child(second)
                .when(!self.short, |bar| {
                    bar.child(label(text.collage_hint, 11., palette.muted))
                })
                .into_any_element(),
        )
    }

    fn frames_toolbar(&self, palette: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let app = &self.app;
        let frames = &app.frames;
        if !frames.open {
            return None;
        }
        let text = app.text();
        let idle = !frames.saving && !frames.is_loading();
        let ready = idle && !frames.shots.is_empty();
        let selection = frames.selection();
        let delay = frames
            .shots
            .get(frames.active)
            .map_or(0., |shot| shot.delay.as_secs_f32());
        let (width, height) = frames.canvas();
        let play = if frames.is_playing() {
            text.pause
        } else {
            text.play
        };
        let looping = match frames.loop_mode {
            LoopMode::Infinite => text.frames_forever.to_owned(),
            LoopMode::Once => text.frames_once.to_owned(),
            LoopMode::Finite(times) => format!("{}×", u32::from(times) + 1),
        };
        let act = |id, name: SharedString, hint, enabled, run: fn(&mut Oxeye, &Ctx)| {
            button(id, name, hint).enabled(enabled).on(palette, cx, run)
        };
        let first = row()
            .child(
                button("frames-play", play, text.frames_play_tooltip)
                    .enabled(ready && frames.shots.len() > 1)
                    .active(frames.is_playing())
                    .on(palette, cx, |app, ctx| app.toggle_frame_playback(ctx)),
            )
            .child(separator(palette))
            .child(act(
                "frames-delete",
                text.frames_delete.into(),
                text.frames_delete_tooltip,
                ready,
                Oxeye::delete_frames,
            ))
            .child(act(
                "frames-earlier",
                text.frames_earlier.into(),
                text.frames_move_tooltip,
                ready && selection.start > 0,
                |app, ctx| app.move_frames(false, ctx),
            ))
            .child(act(
                "frames-later",
                text.frames_later.into(),
                text.frames_move_tooltip,
                ready && selection.end < frames.shots.len(),
                |app, ctx| app.move_frames(true, ctx),
            ))
            .child(act(
                "frames-all",
                text.frames_all.into(),
                text.frames_all_tooltip,
                ready,
                Oxeye::select_all_frames,
            ))
            .child(separator(palette))
            .child(label(text.frames_delay, 11., palette.muted))
            .child(act(
                "delay-less",
                "-".into(),
                text.frames_delay_tooltip,
                ready,
                |app, ctx| app.step_frame_delay(false, ctx),
            ))
            .child(label(format!("{delay:.2} s"), 12., palette.text))
            .child(act(
                "delay-more",
                "+".into(),
                text.frames_delay_tooltip,
                ready,
                |app, ctx| app.step_frame_delay(true, ctx),
            ));
        let second = row()
            .child(act(
                "frames-add",
                text.frames_add.into(),
                text.frames_add_tooltip,
                idle,
                Oxeye::pick_frame,
            ))
            .child(act(
                "frames-rest",
                text.frames_rest.into(),
                text.frames_rest_tooltip,
                idle && !app.siblings.is_empty(),
                Oxeye::add_following_frames,
            ))
            .child(separator(palette))
            .child(act(
                "frames-size",
                format!("{width} × {height}").into(),
                text.frames_size_tooltip,
                ready,
                Oxeye::step_frame_size,
            ))
            .child(act(
                "frames-loop",
                looping.into(),
                text.frames_loop_tooltip,
                ready,
                Oxeye::toggle_frame_loop,
            ))
            .child(separator(palette))
            .child(act(
                "frames-undo",
                text.undo.into(),
                text.undo_tooltip,
                idle && frames.can_undo(),
                Oxeye::undo_frames,
            ))
            .child(act(
                "frames-save",
                text.save_as.into(),
                text.frames_save_tooltip,
                ready,
                Oxeye::save_frames,
            ))
            .child(act(
                "frames-exit",
                text.edit_exit.into(),
                text.frames_exit_tooltip,
                !frames.saving,
                Oxeye::close_frames,
            ));
        Some(
            bar(palette)
                .border_b_1()
                .flex()
                .flex_col()
                .gap(px(6.))
                .child(first)
                .child(second)
                .when(!self.short, |bar| {
                    bar.child(label(text.frames_hint, 11., palette.muted))
                })
                .into_any_element(),
        )
    }

    /// The frames of the GIF being arranged, side by side.
    fn frame_row(&mut self, palette: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        let frames = &self.app.frames;
        if !frames.open || frames.shots.is_empty() {
            return None;
        }
        let entity = cx.entity();
        let selection = frames.selection();
        let width = self.frame_row.width().max(0.);
        let mut strip = div()
            .id("frame-row")
            .relative()
            .flex_none()
            .h(px(STRIP_HEIGHT))
            .w_full()
            .overflow_hidden()
            .bg(palette.surface)
            .border_t_1()
            .border_color(palette.border)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, event: &MouseDownEvent, _, _| {
                    let x = f32::from(event.position.x) - shell.frame_row.min.x;
                    shell.app.press_frame(x, event.modifiers.shift, &shell.ctx);
                }),
            )
            .on_scroll(cx.listener(|shell, event: &ScrollEvent, _, _| {
                let delta = event.delta.pixel_delta(px(WHEEL_LINE));
                shell
                    .app
                    .scroll_frames(f32::from(delta.x + delta.y), &shell.ctx);
            }))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |shell, _| {
                            let row = to_rect(bounds);
                            if shell.frame_row != row {
                                shell.frame_row = row;
                                shell.app.set_frame_row_width(row.width());
                                shell.ctx.request_repaint();
                            }
                        })
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        for index in visible_range(frames.shots.len(), frames.offset, width) {
            let shot = &frames.shots[index];
            let key = Arc::as_ptr(&shot.thumb) as usize;
            let (_, image) = self.shots.entry(key).or_insert_with(|| {
                let thumb = &shot.thumb;
                let image = render_image(thumb.width(), thumb.height(), thumb);
                (Arc::clone(thumb), image)
            });
            let active = if frames.is_playing() {
                index == frames.shown()
            } else {
                selection.contains(&index)
            };
            let left = index as f32 * CELL_WIDTH - frames.offset;
            let caption = format!("{} · {:.2} s", index + 1, shot.delay.as_secs_f32());
            strip = strip.child(strip_cell(
                palette,
                left,
                active,
                Some(Arc::clone(image)),
                caption,
            ));
        }
        Some(strip.into_any_element())
    }

    fn strip_shown(&self) -> bool {
        self.app.settings.thumbnails_visible
            && self.app.edit_ui.is_none()
            && !(self.short && self.app.arranging())
    }

    /// Brings thumbnail requests and their textures in line with the strip.
    fn sync_strip(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.strip_shown() {
            self.app
                .set_strip_width(window.viewport_size().width.into());
        }
        self.app.sync_thumbnails(&self.ctx);
        let thumbs = &self.app.thumb_textures;
        let shots = &self.app.frames.shots;
        let gone = self.shots.extract_if(|_, (pixels, _)| {
            // The row holds one reference itself; undo steps may hold more.
            !self.app.frames.open || !shots.iter().any(|shot| Arc::ptr_eq(&shot.thumb, pixels))
        });
        let gone: Vec<_> = gone.map(|(_, (_, image))| image).collect();
        let stale: Vec<_> = self
            .thumbs
            .extract_if(|path, (pixels, _)| {
                !thumbs
                    .get(path)
                    .is_some_and(|current| Arc::ptr_eq(current, pixels))
            })
            .map(|(_, (_, image))| image)
            .collect();
        for image in stale.into_iter().chain(gone) {
            cx.drop_image(image, Some(window));
        }
    }

    fn preview_strip(&mut self, palette: Palette, cx: &Context<Self>) -> Option<AnyElement> {
        if !self.strip_shown() {
            return None;
        }
        let app = &self.app;
        let mut selected = if app.collage.open {
            let cells = app.collage.cells.iter().take(app.collage.count());
            cells.filter_map(|cell| cell.source.clone()).collect()
        } else if app.frames.open {
            let shown = app.frames.shots.get(app.frames.shown());
            shown.map(|shot| shot.source.clone()).into_iter().collect()
        } else {
            app.displayed_paths()
        };
        if selected.is_empty() && !app.arranging() {
            selected.extend(app.selected.clone());
        }
        let height = STRIP_HEIGHT;
        let entity = cx.entity();
        let mut strip = div()
            .id("strip")
            .relative()
            .flex_none()
            .h(px(height))
            .w_full()
            .overflow_hidden()
            .bg(palette.surface)
            .border_t_1()
            .border_color(palette.border)
            .cursor_pointer()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, event: &MouseDownEvent, _, _| {
                    let x = f32::from(event.position.x) - shell.strip.min.x;
                    shell.app.strip_pressed(x);
                }),
            )
            .on_scroll(cx.listener(|shell, event: &ScrollEvent, _, _| {
                let delta = event.delta.pixel_delta(px(WHEEL_LINE));
                let offset = shell.app.thumb_offset + f32::from(delta.x + delta.y);
                shell.app.set_thumb_offset(offset, &shell.ctx);
                shell.ctx.request_repaint();
            }))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        entity.update(cx, |shell, _| shell.strip = to_rect(bounds))
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            );
        if app.siblings.is_empty() {
            return Some(
                strip
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(label(app.text().no_previews, 12., palette.muted))
                    .into_any_element(),
            );
        }
        for index in visible_range(app.siblings.len(), app.thumb_offset, app.thumb_width) {
            let path = &app.siblings[index];
            let active = selected.contains(path);
            let picture = app.thumb_textures.get(path).map(|pixels| {
                let (_, image) = self.thumbs.entry(path.clone()).or_insert_with(|| {
                    let image = render_image(pixels.width(), pixels.height(), pixels);
                    (Arc::clone(pixels), image)
                });
                Arc::clone(image)
            });
            let left = index as f32 * CELL_WIDTH - app.thumb_offset;
            strip = strip.child(strip_cell(
                palette,
                left,
                active,
                picture,
                path.display_name(),
            ));
        }
        Some(strip.into_any_element())
    }

    fn canvas(&mut self, palette: Palette, cx: &mut Context<Self>) -> impl IntoElement {
        let app = &self.app;
        let cursor = app.canvas_cursor(&self.ctx);
        let entity = cx.entity();
        let measure = entity.clone();
        div()
            .id("canvas")
            .relative()
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_hidden()
            .bg(palette.canvas)
            .when_some(cursor, |this, cursor| this.cursor(cursor_style(cursor)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, event: &MouseDownEvent, _, _| {
                    shell
                        .app
                        .canvas_press(to_pos(event.position), event.click_count, &shell.ctx);
                }),
            )
            .on_scroll(cx.listener(|shell, event: &ScrollEvent, _, _| {
                let delta = event.delta.pixel_delta(px(WHEEL_LINE));
                shell
                    .app
                    .canvas_wheel(to_pos(event.position), delta.y.into(), &shell.ctx);
            }))
            .child(
                canvas(
                    move |bounds, _, cx| {
                        measure.update(cx, |shell, _| {
                            let viewport = to_rect(bounds);
                            if shell.app.viewport != viewport {
                                // The zoom label and crop hint were built from
                                // the previous size.
                                shell.app.viewport = viewport;
                                shell.ctx.request_repaint();
                            }
                        })
                    },
                    move |bounds, _, window, cx| {
                        entity.update(cx, |shell, _| shell.paint_canvas(bounds, palette, window));
                        listen_for_pointer(&entity, window);
                    },
                )
                .absolute()
                .size_full(),
            )
            .children(self.canvas_overlay(palette))
    }

    fn canvas_overlay(&self, palette: Palette) -> Option<AnyElement> {
        let app = &self.app;
        let text = app.text();
        if app.arranging() {
            return None;
        }
        if app.tiled.is_none() && app.candidate.is_none() {
            let loading = app.loading_file || app.opening.is_some();
            let (title, subtitle) = if loading {
                (text.opening_image, text.reading_file)
            } else {
                (text.open_image, text.drop_hint)
            };
            return Some(
                div()
                    .absolute()
                    .size_full()
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(10.))
                    .child(label(title, 25., palette.text))
                    .child(label(subtitle, 13., palette.muted))
                    .when(!loading, |this| {
                        this.child(label(text.formats, 11., palette.muted))
                    })
                    .into_any_element(),
            );
        }
        let (message, color) = app.badge()?;
        let color = match color {
            BadgeTone::Quiet => palette.muted,
            BadgeTone::Accent => palette.accent,
            BadgeTone::Warning => palette.warning,
        };
        Some(
            div()
                .absolute()
                .top(px(12.))
                .left(px(12.))
                .max_w(px(480.))
                .flex()
                .items_center()
                .gap(px(6.))
                .px(px(9.))
                .py(px(5.))
                .rounded(px(5.))
                .border_1()
                .border_color(palette.border.opacity(0.8))
                .bg(palette.surface.opacity(0.9))
                .child(dot(color))
                .child(label(message, 11.5, palette.text).min_w_0().truncate())
                .into_any_element(),
        )
    }

    fn paint_canvas(&mut self, bounds: Bounds<Pixels>, palette: Palette, window: &mut Window) {
        let viewport = to_rect(bounds);
        if viewport.width() < 1. || viewport.height() < 1. {
            return;
        }
        let dpi = self.ctx.pixels_per_point();
        if self.app.collage.open {
            self.paint_collage(viewport, palette, dpi, window);
            return;
        }
        if self.app.frames.open {
            self.paint_frame(viewport, palette, dpi, window);
            return;
        }
        let app = &self.app;
        let (pages, dimensions, zoom, pan) = match &app.candidate {
            Some(candidate) => {
                let image = &candidate.image;
                let pages = std::iter::once(image.tiled.clone())
                    .chain(image.others.iter().map(|page| page.tiled.clone()))
                    .collect();
                let (zoom, pan) = if image.loaded {
                    (Zoom::Fit, [0., 0.])
                } else {
                    (app.zoom, app.pan)
                };
                (pages, image.dimensions, zoom, pan)
            }
            None => (app.displayed_tiles(), app.dimensions, app.zoom, app.pan),
        };
        let scale = app.scale_for(zoom, dimensions, viewport.size(), dpi);
        let sizes: Vec<_> = pages.iter().map(|page| page.dimensions).collect();
        let centers = if pages.len() > 1 {
            spread_layout(&sizes).1
        } else {
            vec![[0., 0.]]
        };
        for (page, center) in pages.iter().zip(centers) {
            let pan = [pan[0] + center[0] * scale, pan[1] + center[1] * scale];
            self.paint_tiles(page, viewport, scale, pan, dpi, window);
        }
        if !pages.is_empty() && self.app.frame_painted(&self.ctx) {
            self.ctx.request_repaint();
        }
        if self.app.crop_active() {
            window.with_content_mask(Some(gpui::ContentMask { bounds }), |window| {
                self.paint_crop(viewport, palette, window)
            });
        }
    }

    fn paint_tiles(
        &mut self,
        frame: &Arc<TiledFrame>,
        viewport: Rect,
        scale: f32,
        pan: [f32; 2],
        dpi: f32,
        window: &mut Window,
    ) {
        let center = viewport.center();
        let origin = [
            center.x as f64 - frame.dimensions.0 as f64 * scale as f64 / 2. + pan[0] as f64,
            center.y as f64 - frame.dimensions.1 as f64 * scale as f64 / 2. + pan[1] as f64,
        ];
        let visible = [
            viewport.min.x,
            viewport.min.y,
            viewport.max.x,
            viewport.max.y,
        ]
        .map(f64::from);
        for (index, tile) in frame.tiles.iter().enumerate() {
            let projected = tile.geometry.project(origin, scale as f64, dpi as f64);
            if !viewer::intersects(projected.core, visible) {
                continue;
            }
            let [left, top, right, bottom] = projected.core.map(|edge| edge as f32);
            let core = Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, bottom))
                .intersect(viewport);
            if core.width() <= 0. || core.height() <= 0. {
                continue;
            }
            let sample = tile.geometry.sample;
            let destination = to_pixels(Rect::from_min_size(
                Pos2::new(projected.sample[0] as f32, projected.sample[1] as f32),
                vec2(sample.width as f32 * scale, sample.height as f32 * scale),
            ));
            let image = self.tiles.get(frame, index);
            // Clip with a mask: `paint_image` cuts partial images at whole
            // texels, which would make a zoomed-in picture jump while panning.
            let mask = gpui::ContentMask {
                bounds: to_pixels(core),
            };
            window.with_content_mask(Some(mask), |window| {
                let _ = window.paint_image(
                    destination,
                    destination,
                    Default::default(),
                    image,
                    0,
                    false,
                );
            });
        }
    }

    fn paint_frame(&mut self, viewport: Rect, palette: Palette, dpi: f32, window: &mut Window) {
        let Some((view, _)) = self.app.frames_view() else {
            return;
        };
        if let Some(tiles) = self.app.frame_tiles() {
            let (width, height) = (tiles.dimensions.0 as f32, tiles.dimensions.1 as f32);
            let scale = (view.width() / width).min(view.height() / height);
            self.paint_tiles(&tiles, viewport, scale, [0., 0.], dpi, window);
        }
        // Shows what the GIF will cover when a picture does not fill it.
        let edge = outline(to_pixels(view), palette.border, gpui::BorderStyle::Solid);
        window.paint_quad(edge);
    }

    fn paint_collage(&mut self, viewport: Rect, palette: Palette, dpi: f32, window: &mut Window) {
        let (view, _) = self.app.collage_view();
        if let Some(preview) = self.app.collage.preview.clone() {
            let scale = view.width() / preview.dimensions.0 as f32;
            self.paint_tiles(&preview, viewport, scale, [0., 0.], dpi, window);
        }
        for (index, cell) in self.app.collage_cell_rects().into_iter().enumerate() {
            let active = index == self.app.collage.active;
            let empty = self.app.collage.cells[index].source.is_none();
            if empty {
                window.paint_quad(fill(to_pixels(cell), palette.surface.opacity(0.75)));
            }
            if active || empty {
                let color = if active {
                    palette.accent
                } else {
                    palette.border
                };
                let mut quad = outline(to_pixels(cell), color, gpui::BorderStyle::Solid);
                quad.border_widths = px(if active { 2. } else { 1. }).into();
                window.paint_quad(quad);
            }
        }
    }

    fn paint_crop(&self, viewport: Rect, palette: Palette, window: &mut Window) {
        let Some(screen) = self.app.crop_screen(&self.ctx) else {
            return;
        };
        let drag = self
            .app
            .edit_ui
            .as_ref()
            .and_then(|edit| edit.crop.as_ref()?.drag);
        let drawn = screen_rect(screen);
        // Dim what is discarded; the selection itself is never filled over.
        let shade = gpui::black().opacity(if drag.is_some() { 0.41 } else { 0.47 });
        let inner = drawn.intersect(viewport);
        let bands = [
            [viewport.min.x, viewport.min.y, viewport.max.x, inner.min.y],
            [viewport.min.x, inner.max.y, viewport.max.x, viewport.max.y],
            [viewport.min.x, inner.min.y, inner.min.x, inner.max.y],
            [inner.max.x, inner.min.y, viewport.max.x, inner.max.y],
        ];
        if inner.width() > 0. && inner.height() > 0. {
            for [left, top, right, bottom] in bands {
                if right > left && bottom > top {
                    let band = Rect::from_min_max(Pos2::new(left, top), Pos2::new(right, bottom));
                    window.paint_quad(fill(to_pixels(band), shade));
                }
            }
        } else {
            window.paint_quad(fill(to_pixels(viewport), shade));
        }
        let ring = |rect: Rect, width: f32, color: Hsla| {
            let mut quad = outline(to_pixels(rect), color, gpui::BorderStyle::Solid);
            quad.border_widths = px(width).into();
            quad
        };
        // Dark halo plus an accent hairline: one of the two always separates
        // the frame from a white or a black image.
        let halo = Rect::from_min_max(
            Pos2::new(drawn.min.x - 3., drawn.min.y - 3.),
            Pos2::new(drawn.max.x + 3., drawn.max.y + 3.),
        );
        window.paint_quad(ring(halo, 3., gpui::black().opacity(0.59)));
        window.paint_quad(ring(drawn, 1.5, palette.accent));
        if drawn.width() > 48. && drawn.height() > 48. {
            // Thirds help composition at rest and get out of the way while the
            // pointer is already dragging.
            let color = palette
                .accent
                .opacity(if drag.is_some() { 0.25 } else { 0.5 });
            for third in 1..3 {
                let x = drawn.min.x + drawn.width() * third as f32 / 3.;
                let y = drawn.min.y + drawn.height() * third as f32 / 3.;
                let vertical =
                    Rect::from_min_size(Pos2::new(x, drawn.min.y), vec2(1., drawn.height()));
                let horizontal =
                    Rect::from_min_size(Pos2::new(drawn.min.x, y), vec2(drawn.width(), 1.));
                window.paint_quad(fill(to_pixels(vertical), color));
                window.paint_quad(fill(to_pixels(horizontal), color));
            }
        }
        let handle_size = crop_handle_size(self.ctx.pixels_per_point());
        for (handle, center) in crop_handle_points(screen, handle_size) {
            let focused =
                matches!(drag, Some(CropDrag::Resize { handle: active, .. }) if active == handle);
            let side = handle_size + if focused { 2. } else { 0. };
            let square = Rect::from_center_size(center, vec2(side, side));
            let mut quad = ring(square, 1., gpui::black().opacity(0.51));
            quad.background = if focused {
                palette.text
            } else {
                palette.accent
            }
            .into();
            quad.corner_radii = px(2.).into();
            window.paint_quad(quad);
        }
    }

    fn settings_modal(
        &self,
        palette: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let app = &self.app;
        let draft = app.settings_draft.as_ref()?;
        let text = app.text();
        let control = app.settings_control;
        let mut rows = Vec::new();
        for (index, name, value) in [
            (SETTING_BEFORE, text.before, draft.prefetch.before as u64),
            (SETTING_AFTER, text.after, draft.prefetch.after as u64),
            (SETTING_MEMORY, text.memory, draft.prefetch.memory_mib),
        ] {
            let step = if index == SETTING_MEMORY { 64 } else { 1 };
            rows.push(
                setting_row(control == index, palette)
                    .child(label(name, 13., palette.text).flex_1())
                    .child(
                        button("setting-less", "-", text.change_step(step, false))
                            .nth(index)
                            .modal()
                            .on(palette, cx, move |app, _| app.step_setting(index, false)),
                    )
                    .child(
                        label(value.to_string(), 13., palette.text)
                            .w(px(48.))
                            .text_center(),
                    )
                    .child(
                        button("setting-more", "+", text.change_step(step, true))
                            .nth(index)
                            .modal()
                            .on(palette, cx, move |app, _| app.step_setting(index, true)),
                    ),
            );
        }
        let book = draft.reading_mode == ReadingMode::Book;
        for (index, name, value, active, hint) in [
            (
                SETTING_PREVIEWS,
                text.preview_strip,
                if draft.thumbnails_visible {
                    text.shown
                } else {
                    text.hidden
                },
                draft.thumbnails_visible,
                text.preview_tooltip,
            ),
            (
                SETTING_READING,
                text.reading_mode,
                if book {
                    text.book_rtl
                } else {
                    text.single_image
                },
                book,
                text.reading_tooltip,
            ),
            (
                SETTING_AUTO_WIDE,
                text.wide_pages,
                if draft.auto_wide {
                    text.auto_wide_auto
                } else {
                    text.auto_wide_off
                },
                draft.auto_wide,
                text.auto_wide_tooltip,
            ),
            (
                SETTING_ARROW,
                text.book_next_spread,
                if draft.comic_arrow_direction == ComicArrowDirection::RightNext {
                    text.right_arrow
                } else {
                    text.left_arrow
                },
                false,
                text.arrow_tooltip,
            ),
            (
                SETTING_DETAILS,
                text.photo_details,
                if draft.keep_details {
                    text.details_kept
                } else {
                    text.details_removed
                },
                draft.keep_details,
                text.details_tooltip,
            ),
            (
                SETTING_ORDER,
                text.folder_order,
                text.order_name(draft.folder_order),
                false,
                text.folder_order_tooltip,
            ),
            (
                SETTING_LANGUAGE,
                text.language,
                text.language_name(draft.language),
                false,
                text.language,
            ),
        ] {
            rows.push(
                setting_row(control == index, palette)
                    .child(label(name, 13., palette.text).flex_1())
                    .child(
                        button("setting-toggle", value, hint)
                            .nth(index)
                            .active(active)
                            .modal()
                            .on(palette, cx, move |app, _| app.step_setting(index, true)),
                    ),
            );
        }
        let act = |index: usize| {
            move |app: &mut Oxeye, ctx: &Ctx| {
                app.settings_control = index;
                app.activate_setting(ctx);
            }
        };
        let panel = dialog(430., palette, window)
            .child(
                label(text.settings_title, 19., palette.text).font_weight(gpui::FontWeight::BOLD),
            )
            .child(label(text.settings_desc, 12., palette.muted))
            .children(rows)
            .children(
                draft
                    .validate()
                    .err()
                    .map(|error| label(error, 11., palette.error)),
            )
            .child(label(text.settings_help, 11., palette.muted))
            .child(
                row()
                    .child(
                        button("restore", text.restore_defaults, text.restore_tooltip)
                            .active(control == SETTING_RESTORE)
                            .modal()
                            .on(palette, cx, act(SETTING_RESTORE)),
                    )
                    .child(div().flex_1())
                    .child(
                        button("settings-cancel", text.cancel, text.cancel_tooltip)
                            .active(control == SETTING_CANCEL)
                            .modal()
                            .on(palette, cx, act(SETTING_CANCEL)),
                    )
                    .child(
                        button("settings-apply", text.apply, text.apply_tooltip)
                            .active(control == SETTING_APPLY)
                            .modal()
                            .on(palette, cx, act(SETTING_APPLY)),
                    ),
            );
        Some(modal(panel, cx, |app, ctx| app.close_settings(ctx)))
    }

    fn save_confirm_modal(
        &self,
        palette: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let app = &self.app;
        let edit = app.edit_ui.as_ref()?;
        let confirm = edit.confirm.as_ref()?;
        let text = app.text();
        let control = app.confirm_control;
        let warnings = &confirm.rows;
        let path = &confirm.path;
        let name = path.file_name().map_or_else(
            || path.display().to_string(),
            |name| name.to_string_lossy().into_owned(),
        );
        let folder = path
            .parent()
            .map(|parent| parent.display().to_string())
            .unwrap_or_default();
        let (action, hint) = if confirm.overwrite {
            (text.save_confirm_replace, text.save_confirm_replace_tooltip)
        } else {
            (text.save, text.save_as_tooltip)
        };
        let panel = dialog(460., palette, window)
            .child(
                label(
                    text.save_confirm_heading(&name, confirm.overwrite),
                    17.,
                    palette.text,
                )
                .font_weight(gpui::FontWeight::BOLD),
            )
            .child(label(folder, 11., palette.muted))
            // One line: truncation beats splitting the extension from the stem.
            .child(label(name, 11., palette.text).truncate())
            .child(label(
                text.save_confirm_format(format_label(confirm.format)),
                11.,
                palette.muted,
            ))
            .when(!warnings.is_empty(), |panel| {
                panel.child(
                    div()
                        .px(px(10.))
                        .py(px(7.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(palette.warning)
                        .bg(palette.warning_bg)
                        .children(
                            warnings
                                .iter()
                                .map(|row| label(format!("•  {row}"), 11.5, palette.warning)),
                        ),
                )
            })
            .when(confirm.quality, |panel| {
                panel.child(
                    setting_row(control == CONFIRM_QUALITY, palette)
                        .child(label(text.save_confirm_quality, 13., palette.text).flex_1())
                        .child(
                            button("quality-less", "-", text.change_step(5, false))
                                .modal()
                                .on(palette, cx, |app, _| app.step_quality(false)),
                        )
                        .child(
                            label(edit.quality.to_string(), 13., palette.text)
                                .w(px(48.))
                                .text_center(),
                        )
                        .child(
                            button("quality-more", "+", text.change_step(5, true))
                                .modal()
                                .on(palette, cx, |app, _| app.step_quality(true)),
                        ),
                )
            })
            .child(label(text.save_confirm_atomic, 11., palette.muted))
            .child(
                row()
                    .justify_end()
                    .child(
                        button("confirm-cancel", text.cancel, text.cancel_tooltip)
                            .active(control == CONFIRM_CANCEL)
                            .modal()
                            .on(palette, cx, |app, ctx| app.cancel_save(ctx)),
                    )
                    .child(
                        button("confirm-save", action, hint)
                            .danger()
                            .active(control == CONFIRM_REPLACE)
                            .enabled(!app.close_state.requested)
                            .modal()
                            .on(palette, cx, |app, ctx| app.confirm_save(ctx)),
                    ),
            );
        Some(modal(panel, cx, |app, ctx| app.cancel_save(ctx)))
    }
}

/// The line of text as it was last laid out, for the pointer and input methods.
struct NameLine {
    line: ShapedLine,
    /// Where the line starts; left of the field when a long name is scrolled.
    origin: gpui::Point<Pixels>,
}

impl Shell {
    fn file_modal(
        &self,
        palette: Palette,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let app = &self.app;
        let text = app.text();
        let (source, action) = app.files.dialog.as_ref()?;
        let name = source.display_name();
        let folder = source
            .path()
            .parent()
            .map(|parent| parent.display().to_string())
            .unwrap_or_default();
        let renaming = matches!(action, file_actions::Dialog::Rename(_));
        let (title, act, hint) = if renaming {
            (text.rename_title(&name), text.rename, text.rename_tooltip)
        } else {
            (text.trash_title(&name), text.trash, text.trash_tooltip)
        };
        let act = button("file-act", act, hint)
            .active(app.files.act_focused)
            .modal();
        let panel = dialog(460., palette, window)
            .child(label(title, 17., palette.text).font_weight(gpui::FontWeight::BOLD))
            .child(label(folder, 11., palette.muted))
            .when(renaming, |panel| panel.child(self.name_input(palette, cx)))
            .when(!renaming, |panel| {
                panel.child(label(text.trash_note, 12., palette.text))
            })
            .children(
                app.files
                    .problem
                    .clone()
                    .map(|problem| label(problem, 11.5, palette.error)),
            )
            .child(
                row()
                    .justify_end()
                    .child(
                        button("file-cancel", text.cancel, text.cancel_tooltip)
                            .active(!app.files.act_focused)
                            .modal()
                            .on(palette, cx, |app, ctx| app.cancel_file_action(ctx)),
                    )
                    .child(if renaming { act } else { act.danger() }.on(
                        palette,
                        cx,
                        |app, ctx| app.confirm_file_action(ctx),
                    )),
            );
        Some(modal(panel, cx, |app, ctx| app.cancel_file_action(ctx)))
    }

    fn name_input(&self, palette: Palette, cx: &Context<Self>) -> impl IntoElement {
        let shell = cx.entity();
        div()
            .id("name")
            .role(Role::TextInput)
            .aria_label(self.app.text().rename)
            .h(px(32.))
            .px(px(8.))
            .py(px(5.))
            .rounded(px(6.))
            .border_1()
            .border_color(palette.accent)
            .bg(palette.canvas)
            .text_size(px(14.))
            .line_height(px(20.))
            .overflow_hidden()
            .cursor(CursorStyle::IBeam)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|shell, event: &MouseDownEvent, _, cx| {
                    let at = shell.name_offset(event.position);
                    if let Some(field) = shell.app.name_field() {
                        field.place(at, event.modifiers.shift);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }),
            )
            .child(
                gpui::canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        shell.update(cx, |shell, cx| {
                            shell.paint_name(bounds, palette, window, cx);
                        });
                        let focus = shell.read(cx).focus.clone();
                        window.handle_input(
                            &focus,
                            ElementInputHandler::new(bounds, shell.clone()),
                            cx,
                        );
                    },
                )
                .size_full(),
            )
    }

    fn name_offset(&self, position: gpui::Point<Pixels>) -> usize {
        self.name_line.as_ref().map_or(0, |name| {
            name.line.closest_index_for_x(position.x - name.origin.x)
        })
    }

    fn paint_name(
        &mut self,
        bounds: Bounds<Pixels>,
        palette: Palette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(field) = self.app.name_field() else {
            return;
        };
        let style = window.text_style();
        let marked = field.marked().unwrap_or(0..0);
        let length = field.text().len();
        let run = |len, underline: bool| TextRun {
            len,
            font: style.font(),
            color: palette.text,
            background_color: None,
            underline: underline.then_some(UnderlineStyle {
                color: Some(palette.text),
                thickness: px(1.),
                wavy: false,
            }),
            strikethrough: None,
        };
        let runs: Vec<_> = [
            run(marked.start, false),
            run(marked.len(), true),
            run(length - marked.end, false),
        ]
        .into_iter()
        .filter(|run| run.len > 0)
        .collect();
        let line = window.text_system().shape_line(
            field.text().to_owned().into(),
            style.font_size.to_pixels(window.rem_size()),
            &runs,
            None,
        );
        let caret = line.x_for_index(field.caret());
        // Keeps the caret in view when the name is longer than the field.
        let hidden = (caret + px(2.) - bounds.size.width).max(px(0.));
        let origin = point(bounds.left() - hidden, bounds.top());
        let selection = field.selection();
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            if selection.is_empty() {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + caret, origin.y),
                        size(px(1.5), bounds.size.height),
                    ),
                    palette.text,
                ));
            } else {
                window.paint_quad(fill(
                    Bounds::from_corners(
                        point(origin.x + line.x_for_index(selection.start), bounds.top()),
                        point(origin.x + line.x_for_index(selection.end), bounds.bottom()),
                    ),
                    palette.accent.opacity(0.3),
                ));
            }
            if let Err(error) = line.paint(
                origin,
                bounds.size.height,
                gpui::TextAlign::Left,
                None,
                window,
                cx,
            ) {
                log::warn!("cannot draw the name: {error}");
            }
        });
        self.name_line = Some(NameLine { line, origin });
    }

    fn name_changed(&mut self, cx: &mut Context<Self>) {
        self.app.name_changed(&self.ctx);
        cx.notify();
    }
}

/// How the system writes into the name, input methods included.
impl EntityInputHandler for Shell {
    fn text_for_range(
        &mut self,
        range: Range<usize>,
        adjusted: &mut Option<Range<usize>>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.app.name_field()?;
        let bytes = field.at_utf16(range.start)..field.at_utf16(range.end);
        *adjusted = Some(field.to_utf16(bytes.start)..field.to_utf16(bytes.end));
        Some(field.text()[bytes].to_owned())
    }

    fn selected_text_range(
        &mut self,
        _: bool,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<UTF16Selection> {
        let field = self.app.name_field()?;
        let selection = field.selection();
        Some(UTF16Selection {
            range: field.to_utf16(selection.start)..field.to_utf16(selection.end),
            reversed: field.is_reversed(),
        })
    }

    fn marked_text_range(&self, _: &mut Window, _: &mut Context<Self>) -> Option<Range<usize>> {
        let field = self.app.shown_name_field()?;
        let marked = field.marked()?;
        Some(field.to_utf16(marked.start)..field.to_utf16(marked.end))
    }

    fn unmark_text(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.app.name_field() {
            field.unmark();
            self.name_changed(cx);
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.app.name_field() {
            let range = range.map(|range| field.at_utf16(range.start)..field.at_utf16(range.end));
            field.replace(range, text);
            self.name_changed(cx);
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<Range<usize>>,
        text: &str,
        selected: Option<Range<usize>>,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.app.name_field() {
            let range = range.map(|range| field.at_utf16(range.start)..field.at_utf16(range.end));
            field.compose(range, text, selected);
            self.name_changed(cx);
        }
    }

    fn bounds_for_range(
        &mut self,
        range: Range<usize>,
        bounds: Bounds<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<Bounds<Pixels>> {
        let field = self.app.name_field()?;
        let bytes = field.at_utf16(range.start)..field.at_utf16(range.end);
        let name = self.name_line.as_ref()?;
        Some(Bounds::from_corners(
            point(
                name.origin.x + name.line.x_for_index(bytes.start),
                bounds.top(),
            ),
            point(
                name.origin.x + name.line.x_for_index(bytes.end),
                bounds.bottom(),
            ),
        ))
    }

    fn character_index_for_point(
        &mut self,
        point: gpui::Point<Pixels>,
        _: &mut Window,
        _: &mut Context<Self>,
    ) -> Option<usize> {
        let at = self.name_offset(point);
        let field = self.app.name_field()?;
        Some(field.to_utf16(at.min(field.text().len())))
    }
}

/// Moves and releases are watched on the window, so a drag keeps working when
/// the pointer leaves the canvas or the strip.
fn listen_for_pointer(entity: &Entity<Shell>, window: &mut Window) {
    let shell = entity.clone();
    window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
        if phase.bubble() {
            shell.update(cx, |shell, _| {
                let pressed = event.pressed_button == Some(MouseButton::Left);
                shell
                    .app
                    .pointer_moved(to_pos(event.position), pressed, &shell.ctx);
            });
        }
    });
    let shell = entity.clone();
    window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
        // The capture phase also sees releases a button consumes.
        if phase.bubble() || event.button != MouseButton::Left {
            return;
        }
        shell.update(cx, |shell, cx| {
            let position = to_pos(event.position);
            let inside = shell.strip_shown() && shell.strip.contains(position);
            let strip = inside.then_some(position.x - shell.strip.min.x);
            shell.app.pointer_released(strip, &shell.ctx);
            // Space and Enter go back to the viewer after a mouse click.
            let focus = shell.focus.clone();
            window.focus(&focus, cx);
        });
    });
}

fn bar(palette: Palette) -> Div {
    div()
        .flex_none()
        .w_full()
        .px(px(14.))
        .py(px(9.))
        .bg(palette.surface)
        .border_color(palette.border)
}

fn row() -> Div {
    div().flex().flex_wrap().items_center().gap(px(8.))
}

fn setting_row(active: bool, palette: Palette) -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .px(px(9.))
        .py(px(5.))
        .rounded(px(6.))
        .border_1()
        .border_color(if active {
            palette.accent
        } else {
            palette.border
        })
        .bg(if active {
            palette.accent_bg
        } else {
            palette.canvas
        })
}

fn dialog(width: f32, palette: Palette, window: &Window) -> Stateful<Div> {
    div()
        .id("dialog")
        .role(Role::Dialog)
        .w(px(width))
        .max_h(window.viewport_size().height - px(48.))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(6.))
        .px(px(18.))
        .py(px(16.))
        .rounded(px(10.))
        .border_1()
        .border_color(palette.border)
        .bg(palette.surface)
        .shadow(vec![BoxShadow {
            color: gpui::black().opacity(0.35),
            offset: point(px(0.), px(6.)),
            blur_radius: px(24.),
            spread_radius: px(0.),
            inset: false,
        }])
}

/// Covers the window: nothing behind it sees the pointer, and a press outside
/// the panel cancels.
fn modal(panel: Stateful<Div>, cx: &Context<Shell>, cancel: Click) -> AnyElement {
    div()
        .id("modal")
        .absolute()
        .size_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(gpui::black().opacity(0.45))
        .occlude()
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |shell, _: &MouseDownEvent, _, _| {
                cancel(&mut shell.app, &shell.ctx);
                shell.ctx.request_repaint();
            }),
        )
        .child(
            panel
                .occlude()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
        )
        .into_any_element()
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        for image in self.tiles.retire() {
            cx.drop_image(image, Some(window));
        }
        self.ctx.begin_frame();
        self.ctx.set_pixels_per_point(window.scale_factor());
        self.app.fullscreen = window.is_fullscreen();
        self.short = window.viewport_size().height < px(560.);
        self.app.logic(&self.ctx);
        if self.app.modal_open() && !self.focus.is_focused(window) {
            window.focus(&self.focus, cx);
        }
        self.sync_strip(window, cx);
        let palette = Palette::current(window);
        div()
            .id("oxeye")
            .track_focus(&self.focus)
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .bg(palette.canvas)
            .text_color(palette.text)
            .on_key_down(cx.listener(Self::key_down))
            .on_drop(cx.listener(|shell, paths: &ExternalPaths, _, _| {
                shell.app.drop_files(paths.paths().to_vec(), &shell.ctx);
            }))
            .child(self.header(palette, cx))
            .children(self.notice_banner(palette, window, cx))
            .children(self.error_banner(palette, cx))
            .children(self.edit_toolbar(palette, cx))
            .children(self.collage_toolbar(palette, cx))
            .children(self.frames_toolbar(palette, cx))
            .child(self.canvas(palette, cx))
            .children(self.frame_row(palette, cx))
            .children(self.preview_strip(palette, cx))
            .child(self.footer(palette, cx))
            .children(self.settings_modal(palette, window, cx))
            .children(self.save_confirm_modal(palette, window, cx))
            .children(self.file_modal(palette, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_textures_follow_what_was_painted_and_swap_to_bgra() {
        let frame = |tag| {
            let pixels = RgbaImage::from_pixel(2, 2, image::Rgba([tag, 20, 30, 40]));
            Arc::new(prepare_tiles(&pixels, viewer::MAX_TILE, &AtomicBool::new(false)).unwrap())
        };
        let (first, second, next) = (frame(1), frame(2), frame(3));
        let mut textures = TileTextures::default();
        let image = textures.get(&first, 0);
        assert_eq!(image.as_bytes(0).unwrap()[..4], [30, 20, 1, 40]);
        textures.get(&second, 0);
        assert!(textures.retire().is_empty(), "both pages were just painted");

        // The first page of the spread changes, the second stays.
        textures.get(&next, 0);
        let kept = textures.get(&second, 0);
        let retired = textures.retire();
        assert_eq!(retired.len(), 1);
        assert_eq!(retired[0].id, image.id);
        assert!(
            Arc::ptr_eq(&textures.get(&second, 0), &kept),
            "no new upload"
        );
        assert_eq!(textures.retire().len(), 1);
        assert_eq!(textures.retire().len(), 1);
        assert!(textures.map.is_empty());
    }

    #[test]
    fn file_urls_become_paths() {
        let path = |url| file_of(url).map(|path| path.to_string_lossy().into_owned());
        assert_eq!(path("file:///a/b.png").unwrap(), "/a/b.png");
        assert_eq!(
            path("file://localhost/a%20b/%E5%9B%BE.png").unwrap(),
            "/a b/图.png"
        );
        assert_eq!(path("file:///100%.png").unwrap(), "/100%.png");
        assert_eq!(path("https://example.com/a.png"), None);
        assert_eq!(path("file://"), None);
    }
}
