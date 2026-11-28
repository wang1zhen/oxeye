//! Minimal GPUI feasibility probe for oxeye.
//!
//! Draws one synthetic 640x360 composition from two 320x360 BGRA tiles. Each
//! tile is its own `RenderImage`, so the whole canvas never enters the atlas
//! as one entry. Both are handed to a Render phase and later to
//! `App::drop_image`; the probe does not assert atlas reclamation.
//!
//! `--smoke` opens a real non-headless window, waits for a later frame
//! request, drops both tiles, confirms another Render call happened, prints
//! `GPUI_SMOKE_OK backend=<name> tiles=2 released=2`, and exits.
//!
//! External screenshot contract (interactive mode):
//! - before Space, the 640x360 canvas corners are PALETTES colors, including
//!   #FF6B4A at the top-left and #D45BA8 at the top-right; every quadrant is
//!   a 160x180 solid block.
//! - focus the window and send Space (X11 driver); the focused root view
//!   drops both tiles and redraws.
//! - after Space, both named colors are gone and the canvas area is the
//!   stable placeholder #151A22, except the 1px border and the short label.

use std::io::Write as _;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, FocusHandle, FontWeight, Image, ImageFormat, KeyDownEvent, Pixels,
    Render, RenderImage, TitlebarOptions, Window, WindowBounds, WindowOptions, div, img,
    prelude::*, px, rgb, size,
};
use gpui_platform::application;

const TILE_W: u32 = 320;
const TILE_H: u32 = 360;

// BGRA quadrants: top-left, top-right, bottom-left, bottom-right.
const PALETTES: [[[u8; 3]; 4]; 2] = [
    // tile 0
    [
        [0x4A, 0x6B, 0xFF], // coral   #FF6B4A
        [0x41, 0xB4, 0xF2], // amber   #F2B441
        [0xA0, 0xC4, 0x35], // teal    #35C4A0
        [0xEC, 0x7B, 0x4B], // blue    #4B7BEC
    ],
    // tile 1
    [
        [0xF8, 0x5A, 0x7A], // violet  #7A5AF8
        [0xA8, 0x5B, 0xD4], // magenta #D45BA8
        [0x4A, 0xD2, 0xA8], // lime    #A8D24A
        [0x30, 0x22, 0x1B], // ink     #1B2230
    ],
];

// Stable color for the released-tile placeholder, large enough to sample.
const PLACEHOLDER_BG: u32 = 0x151A22;

fn main() {
    std::panic::set_hook(Box::new(|info| eprintln!("GPUI_SPIKE_PANIC {info}")));
    let smoke = std::env::args().any(|arg| arg == "--smoke");

    if smoke {
        // Never let a missing display or a stuck frame loop hang CI.
        std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_secs(60));
            eprintln!("GPUI_SMOKE_FAIL reason=timeout");
            std::process::exit(2);
        });
    }

    application().run(move |cx| {
        let backend = backend_name(cx);
        if smoke && cfg!(target_os = "linux") && cx.graphical_environment().is_none() {
            eprintln!("GPUI_SMOKE_FAIL reason=headless backend={backend}");
            std::process::exit(1);
        }

        let bounds = Bounds::centered(None, size(px(900.0), px(620.0)), cx);
        if let Err(error) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("Oxeye GPUI spike".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            |window, cx| {
                let tiles = build_tiles(cx);
                cx.new(|cx| {
                    let focus_handle = cx.focus_handle();
                    window.focus(&focus_handle, cx);
                    Probe {
                        tiles,
                        rendered: 0,
                        released: false,
                        tiles_at_release: 0,
                        released_count: 0,
                        smoke,
                        hooks_installed: false,
                        render_count_before_release_draw: 0,
                        backend,
                        focus_handle,
                    }
                })
            },
        ) {
            eprintln!("GPUI_SMOKE_FAIL reason=open_window error={error:#}");
            std::process::exit(1);
        }

        cx.activate(true);
    });
}

fn backend_name(cx: &App) -> String {
    let compositor = cx.compositor_name();
    if compositor.is_empty() {
        if cfg!(target_os = "macos") {
            "macos".into()
        } else if cfg!(target_os = "windows") {
            "windows".into()
        } else {
            std::env::consts::OS.into()
        }
    } else {
        compositor.to_ascii_lowercase()
    }
}

struct Probe {
    tiles: Vec<Arc<RenderImage>>,
    rendered: u32,
    released: bool,
    tiles_at_release: usize,
    released_count: usize,
    smoke: bool,
    hooks_installed: bool,
    render_count_before_release_draw: u32,
    backend: String,
    focus_handle: FocusHandle,
}

impl Probe {
    fn install_smoke_hooks(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.hooks_installed = true;
        let entity = cx.entity();

        // `on_next_frame` runs at the start of the next frame request, before
        // that frame's draw. This is frame-loop evidence only: it does not
        // prove on-screen presentation. Chaining stages ensures the drop and
        // the following Render call happen in separate frame requests.
        window.on_next_frame(move |window, cx| {
            let (backend, rendered) = {
                let probe = entity.read(cx);
                (probe.backend.clone(), probe.rendered)
            };
            let headless = backend == "headless"
                || cfg!(target_os = "linux") && cx.graphical_environment().is_none();
            let bounds = window.bounds();

            if headless || bounds.size.width <= Pixels::ZERO || bounds.size.height <= Pixels::ZERO {
                eprintln!(
                    "GPUI_SMOKE_FAIL reason={} backend={backend} bounds={bounds:?}",
                    if headless { "headless" } else { "zero_bounds" }
                );
                std::process::exit(1);
            }
            eprintln!(
                "GPUI_SMOKE_STAGE stage=window backend={backend} bounds={bounds:?} rendered={rendered}"
            );

            let entity_id = entity.entity_id();
            let next = entity.clone();
            window.on_next_frame(move |window, cx| {
                let tiles_drawn = entity.update(cx, |probe, cx| {
                    probe.render_count_before_release_draw = probe.rendered;
                    probe.release_tiles(window, cx)
                });
                eprintln!("GPUI_SMOKE_STAGE stage=tiles_released tiles={tiles_drawn}");

                window.on_next_frame(move |_window, cx| {
                    let (rendered, tiles_at_release, released, before_release, backend) = {
                        let probe = next.read(cx);
                        (
                            probe.rendered,
                            probe.tiles_at_release,
                            probe.released_count,
                            probe.render_count_before_release_draw,
                            probe.backend.clone(),
                        )
                    };
                    let after_release_render = rendered > before_release;
                    eprintln!(
                        "GPUI_SMOKE_STAGE stage=after_release_render rendered={rendered} tiles={tiles_at_release} released={released}"
                    );
                    // Marker scope: a non-headless window opened, two
                    // RenderImage tiles were handed to a Render phase, both
                    // were passed to drop_image, and a later Render call
                    // happened. This does not prove on-screen presentation
                    // or that the atlas actually reclaimed memory.
                    if tiles_at_release == 2 && released == 2 && after_release_render {
                        println!(
                            "GPUI_SMOKE_OK backend={backend} tiles={tiles_at_release} released={released}"
                        );
                        let _ = std::io::stdout().flush();
                        cx.quit();
                    } else {
                        eprintln!(
                            "GPUI_SMOKE_FAIL reason=release_path rendered={rendered} tiles={tiles_at_release} released={released}"
                        );
                        std::process::exit(1);
                    }
                });
            });
            cx.notify(entity_id);
        });
    }

    /// Drop every RenderImage tile and redraw. Shared by the smoke path and
    /// the interactive Space handler. Returns the actual number dropped.
    fn release_tiles(&mut self, window: &mut Window, cx: &mut Context<Self>) -> usize {
        if self.tiles.is_empty() {
            return 0;
        }
        let tiles = std::mem::take(&mut self.tiles);
        let released = tiles.len();
        for tile in tiles {
            cx.drop_image(tile, Some(window));
        }
        self.tiles_at_release = released;
        self.released_count = released;
        self.released = true;
        cx.notify();
        released
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        let is_space = matches!(event.keystroke.key.as_str(), "space" | " ")
            || event.keystroke.key_char.as_deref() == Some(" ");
        if !is_space {
            return;
        }
        if self.release_tiles(window, cx) > 0 {
            eprintln!(
                "GPUI_SPACE_RELEASE tiles={} released={}",
                self.tiles_at_release, self.released_count
            );
        }
    }

    fn canvas(&self) -> impl IntoElement {
        let mut row = div()
            .flex()
            .flex_row()
            .overflow_hidden()
            .border_1()
            .border_color(rgb(0x2A3140))
            .shadow_2xl();

        if self.released {
            row = row.child(
                div()
                    .w(px((TILE_W * 2) as f32))
                    .h(px(TILE_H as f32))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(rgb(PLACEHOLDER_BG))
                    .text_color(rgb(0x6F7785))
                    .child("tiles released"),
            );
        } else {
            for tile in &self.tiles {
                row = row.child(img(tile.clone()).w(px(TILE_W as f32)).h(px(TILE_H as f32)));
            }
        }

        row
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.rendered += 1;
        if self.smoke && !self.hooks_installed {
            self.install_smoke_hooks(window, cx);
        }

        div()
            .id("root")
            .size_full()
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_6()
            .bg(rgb(0x0D1015))
            .text_color(rgb(0xE8E4DA))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap_1()
                    .child(
                        div()
                            .text_sm()
                            .text_color(rgb(0xF2B441))
                            .child("GPUI · ZED v1.30.2 · 610ea4b8"),
                    )
                    .child(
                        div()
                            .text_size(px(52.0))
                            .font_weight(FontWeight(700.0))
                            .child("Oxeye"),
                    )
                    .child(
                        div().text_sm().text_color(rgb(0x8B93A1)).child(
                            "synthetic tile probe · 640 × 360 logical canvas · 2 BGRA tiles",
                        ),
                    ),
            )
            .child(self.canvas())
            .child(
                div()
                    .text_size(px(30.0))
                    .font_weight(FontWeight(500.0))
                    .whitespace_nowrap()
                    .child("Oxeye · 中文 · 日本語"),
            )
            .child(div().text_sm().text_color(rgb(0x6F7785)).child(format!(
                "{} · {} tiles · {} releases · rendered {} · space releases",
                self.backend,
                self.tiles.len(),
                self.released_count,
                self.rendered
            )))
    }
}

fn build_tiles(cx: &mut App) -> Vec<Arc<RenderImage>> {
    let renderer = cx.svg_renderer();
    (0..2)
        .map(|tile| {
            // shortcut: encode a 32-bit BMP and let GPUI decode it, so this
            // crate needs no direct image dependency; use image::Frame if the
            // spike ever gets one.
            let image = Image::from_bytes(ImageFormat::Bmp, tile_bmp(tile));
            image
                .to_image_data(renderer.clone())
                .expect("synthetic BMP tile should decode")
        })
        .collect()
}

/// 32-bit BI_RGB BMP, bottom-up rows, pixels written as BGRA.
fn tile_bmp(tile: usize) -> Vec<u8> {
    let row_len = TILE_W as usize * 4;
    let pixel_len = row_len * TILE_H as usize;
    let mut bmp = Vec::with_capacity(54 + pixel_len);

    bmp.extend_from_slice(b"BM");
    bmp.extend_from_slice(&(54 + pixel_len as u32).to_le_bytes());
    bmp.extend_from_slice(&[0; 4]);
    bmp.extend_from_slice(&54u32.to_le_bytes());

    bmp.extend_from_slice(&40u32.to_le_bytes());
    bmp.extend_from_slice(&(TILE_W as i32).to_le_bytes());
    bmp.extend_from_slice(&(TILE_H as i32).to_le_bytes());
    bmp.extend_from_slice(&1u16.to_le_bytes());
    bmp.extend_from_slice(&32u16.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&(pixel_len as u32).to_le_bytes());
    bmp.extend_from_slice(&2835i32.to_le_bytes());
    bmp.extend_from_slice(&2835i32.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());
    bmp.extend_from_slice(&0u32.to_le_bytes());

    for y in (0..TILE_H).rev() {
        for x in 0..TILE_W {
            let [b, g, r] = tile_pixel(tile, x, y);
            bmp.extend_from_slice(&[b, g, r, 255]);
        }
    }
    bmp
}

fn tile_pixel(tile: usize, x: u32, y: u32) -> [u8; 3] {
    let quadrant = usize::from(x >= TILE_W / 2) + 2 * usize::from(y >= TILE_H / 2);
    PALETTES[tile][quadrant]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_tiles_cover_the_canvas_and_differ() {
        assert_eq!(TILE_W * 2, 640);
        assert_eq!(TILE_H, 360);
        assert_ne!(PALETTES[0], PALETTES[1]);
    }

    #[test]
    fn bmp_is_bgra_and_rows_are_bottom_up() {
        for tile in 0..2 {
            let bmp = tile_bmp(tile);
            assert_eq!(&bmp[0..2], b"BM");
            assert_eq!(u32::from_le_bytes(bmp[10..14].try_into().unwrap()), 54);
            assert_eq!(u32::from_le_bytes(bmp[18..22].try_into().unwrap()), TILE_W);
            assert_eq!(u32::from_le_bytes(bmp[22..26].try_into().unwrap()), TILE_H);
            assert_eq!(u16::from_le_bytes(bmp[28..30].try_into().unwrap()), 32);
            assert_eq!(bmp.len(), 54 + (TILE_W * TILE_H * 4) as usize);

            let row_len = (TILE_W * 4) as usize;
            for (y, x) in [
                (0, 0),
                (0, TILE_W - 1),
                (TILE_H - 1, 0),
                (TILE_H - 1, TILE_W - 1),
            ] {
                let file_row = (TILE_H - 1 - y) as usize;
                let offset = 54 + file_row * row_len + x as usize * 4;
                let [b, g, r] = tile_pixel(tile, x, y);
                assert_eq!(&bmp[offset..offset + 4], &[b, g, r, 255]);
            }
        }
    }
}
