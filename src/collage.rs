//! Collage layout and rendering, without any UI.
//!
//! A layout is a row of columns, each split into equal cells. The same code
//! draws the on-screen preview and the exported file; only the canvas size and
//! the resampling filter differ.

use std::sync::atomic::{AtomicBool, Ordering};

use image::{Rgba, RgbaImage, imageops};

pub const MAX_COLUMNS: usize = 6;
pub const MAX_ROWS: u8 = 6;
pub const MAX_GAP: u32 = 200;
pub const MAX_ZOOM: f32 = 8.;

/// Layouts offered as one click: two, three and four cells. Each number is a
/// column's cell count.
pub const TEMPLATES: [&[u8]; 9] = [
    &[1, 1],
    &[2],
    &[1, 1, 1],
    &[3],
    &[1, 2],
    &[2, 1],
    &[2, 2],
    &[1, 3],
    &[1, 1, 1, 1],
];

pub const BACKGROUNDS: [[u8; 3]; 8] = [
    [255, 255, 255],
    [224, 224, 224],
    [128, 128, 128],
    [38, 42, 46],
    [0, 0, 0],
    [246, 238, 220],
    [32, 52, 84],
    [122, 34, 44],
];

/// Canvas width to height.
pub const SHAPES: [(u32, u32); 7] = [(1, 1), (4, 3), (3, 2), (16, 9), (3, 4), (2, 3), (9, 16)];

/// Longer canvas side in pixels.
pub const SIZES: [u32; 4] = [1080, 1920, 2560, 4096];

pub fn canvas_size((width, height): (u32, u32), long_side: u32) -> (u32, u32) {
    if width >= height {
        (long_side, (long_side * height).div_ceil(width))
    } else {
        ((long_side * width).div_ceil(height), long_side)
    }
}

/// `[x, y, width, height]` of every cell, column by column, top to bottom. The
/// gap also surrounds the whole picture.
pub fn cells(columns: &[u8], (width, height): (u32, u32), gap: u32) -> Vec<[u32; 4]> {
    // Edges are rounded from exact positions, so cells never drift apart.
    let split = |length: u32, parts: usize| {
        let gap = f64::from(gap);
        let part = ((f64::from(length) - gap * (parts + 1) as f64) / parts as f64).max(1.);
        (0..parts)
            .map(|index| {
                let start = gap + index as f64 * (part + gap);
                let left = (start.round() as u32).min(length - 1);
                let right = ((start + part).round() as u32).clamp(left + 1, length);
                (left, right - left)
            })
            .collect::<Vec<_>>()
    };
    split(width, columns.len().max(1))
        .into_iter()
        .zip(columns)
        .flat_map(|((x, w), rows)| {
            split(height, usize::from(*rows).max(1))
                .into_iter()
                .map(move |(y, h)| [x, y, w, h])
        })
        .collect()
}

/// How a picture sits in its cell.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Placement {
    /// Fill the cell and cut what sticks out; otherwise show everything.
    pub fill: bool,
    /// Clockwise quarter turns.
    pub turns: u8,
    /// Extra magnification while filling, `1..=MAX_ZOOM`.
    pub zoom: f32,
    /// Picture point at the cell's middle while filling, as fractions of the
    /// turned picture.
    pub center: [f32; 2],
}

impl Default for Placement {
    fn default() -> Self {
        Self {
            fill: true,
            turns: 0,
            zoom: 1.,
            center: [0.5, 0.5],
        }
    }
}

impl Placement {
    pub fn turn(&mut self, clockwise: bool) {
        let [x, y] = self.center;
        // Keep the same picture point in the middle.
        (self.turns, self.center) = if clockwise {
            ((self.turns + 1) % 4, [1. - y, x])
        } else {
            ((self.turns + 3) % 4, [y, 1. - x])
        };
    }

    pub fn zoom_by(&mut self, factor: f32) {
        self.zoom = (self.zoom * factor).clamp(1., MAX_ZOOM);
    }

    /// Cell pixels per picture pixel while filling, and the visible part of
    /// the turned picture as fractions.
    fn window(&self, picture: (u32, u32), cell: (u32, u32)) -> (f64, [f64; 2]) {
        let (width, height) = self.turned(picture);
        let scale = (f64::from(cell.0) / width).max(f64::from(cell.1) / height)
            * f64::from(self.zoom.clamp(1., MAX_ZOOM));
        let visible = [
            (f64::from(cell.0) / scale / width).min(1.),
            (f64::from(cell.1) / scale / height).min(1.),
        ];
        (scale, visible)
    }

    fn turned(&self, (width, height): (u32, u32)) -> (f64, f64) {
        let (width, height) = (f64::from(width.max(1)), f64::from(height.max(1)));
        if self.turns % 2 == 1 {
            (height, width)
        } else {
            (width, height)
        }
    }

    /// Moves the picture by `delta` cell pixels without uncovering the cell.
    pub fn drag(&mut self, delta: [f32; 2], picture: (u32, u32), cell: (u32, u32)) {
        let (scale, visible) = self.window(picture, cell);
        let (width, height) = self.turned(picture);
        for (axis, length) in [width, height].into_iter().enumerate() {
            let half = visible[axis] / 2.;
            let moved = clamp_center(f64::from(self.center[axis]), half)
                - f64::from(delta[axis]) / scale / length;
            self.center[axis] = clamp_center(moved, half) as f32;
        }
    }

    /// Part of the turned picture to show and where it lands inside the cell,
    /// both `[x, y, width, height]` in whole pixels.
    fn place(&self, picture: (u32, u32), cell: (u32, u32)) -> ([u32; 4], [u32; 4]) {
        let (width, height) = self.turned(picture);
        let whole = (width as u32, height as u32);
        if !self.fill {
            let scale = (f64::from(cell.0) / width).min(f64::from(cell.1) / height);
            let shown = (
                ((width * scale).round() as u32).clamp(1, cell.0),
                ((height * scale).round() as u32).clamp(1, cell.1),
            );
            return (
                [0, 0, whole.0, whole.1],
                [
                    (cell.0 - shown.0) / 2,
                    (cell.1 - shown.1) / 2,
                    shown.0,
                    shown.1,
                ],
            );
        }
        let (_, visible) = self.window(picture, cell);
        let part = |axis: usize, length: u32| {
            let exact = f64::from(length);
            let size = ((visible[axis] * exact).round() as u32).clamp(1, length);
            let center = clamp_center(f64::from(self.center[axis]), visible[axis] / 2.);
            let start = ((center - visible[axis] / 2.) * exact).round().max(0.) as u32;
            (start.min(length - size), size)
        };
        let ((x, w), (y, h)) = (part(0, whole.0), part(1, whole.1));
        ([x, y, w, h], [0, 0, cell.0, cell.1])
    }
}

fn clamp_center(center: f64, half: f64) -> f64 {
    let half = half.min(0.5);
    center.clamp(half, 1. - half)
}

/// Everything that decides the picture except the source pixels.
#[derive(Clone, Debug)]
pub struct Spec {
    pub columns: Vec<u8>,
    pub size: (u32, u32),
    pub gap: u32,
    pub background: [u8; 3],
    /// One per cell; missing entries use the default.
    pub placements: Vec<Placement>,
}

impl Spec {
    /// The same collage on a smaller canvas.
    pub fn scaled_to(&self, long_side: u32) -> Self {
        let longest = self.size.0.max(self.size.1).max(1);
        if long_side >= longest {
            return self.clone();
        }
        let scale = |value: u32| {
            (f64::from(value) * f64::from(long_side) / f64::from(longest)).round() as u32
        };
        Self {
            size: (scale(self.size.0).max(1), scale(self.size.1).max(1)),
            gap: scale(self.gap),
            ..self.clone()
        }
    }

    pub fn cells(&self) -> Vec<[u32; 4]> {
        cells(&self.columns, self.size, self.gap)
    }
}

/// Draws the collage. `fetch(i)` supplies cell `i`'s unturned pixels, or `None`
/// to leave it empty; pictures are requested one at a time and dropped before
/// the next, so large sources never pile up.
pub fn render<P: std::ops::Deref<Target = RgbaImage>>(
    spec: &Spec,
    filter: imageops::FilterType,
    cancelled: &AtomicBool,
    mut fetch: impl FnMut(usize) -> Result<Option<P>, String>,
) -> Result<RgbaImage, String> {
    let [r, g, b] = spec.background;
    let mut canvas = RgbaImage::from_pixel(spec.size.0, spec.size.1, Rgba([r, g, b, 255]));
    for (index, [x, y, width, height]) in spec.cells().into_iter().enumerate() {
        if cancelled.load(Ordering::Relaxed) {
            return Err("cancelled".to_owned());
        }
        let Some(picture) = fetch(index)? else {
            continue;
        };
        let placement = spec.placements.get(index).copied().unwrap_or_default();
        let (part, target) = placement.place(picture.dimensions(), (width, height));
        // Turn the small result, not the large source.
        let odd = placement.turns % 2 == 1;
        let [sx, sy, sw, sh] = unturn(part, picture.dimensions(), placement.turns);
        let (tw, th) = if odd {
            (target[3], target[2])
        } else {
            (target[2], target[3])
        };
        let view = imageops::crop_imm(&*picture, sx, sy, sw, sh);
        let small = if (sw, sh) == (tw, th) {
            view.to_image()
        } else {
            imageops::resize(&*view, tw, th, filter)
        };
        let small = match placement.turns % 4 {
            0 => small,
            1 => imageops::rotate90(&small),
            2 => imageops::rotate180(&small),
            _ => imageops::rotate270(&small),
        };
        imageops::overlay(
            &mut canvas,
            &small,
            i64::from(x + target[0]),
            i64::from(y + target[1]),
        );
    }
    Ok(canvas)
}

/// Maps a rectangle of the turned picture back onto the original.
pub fn unturn([x, y, w, h]: [u32; 4], (width, height): (u32, u32), turns: u8) -> [u32; 4] {
    match turns % 4 {
        0 => [x, y, w, h],
        1 => [y, height - x - w, h, w],
        2 => [width - x - w, height - y - h, w, h],
        _ => [width - y - h, x, h, w],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::imageops::FilterType::Nearest;

    fn spec(columns: &[u8], size: (u32, u32), gap: u32) -> Spec {
        Spec {
            columns: columns.to_vec(),
            size,
            gap,
            background: [9, 9, 9],
            placements: Vec::new(),
        }
    }

    fn draw(spec: &Spec, pictures: &[Option<&RgbaImage>]) -> RgbaImage {
        render(spec, Nearest, &AtomicBool::new(false), |index| {
            Ok(pictures.get(index).copied().flatten())
        })
        .unwrap()
    }

    #[test]
    fn templates_offer_two_three_and_four_cells_that_tile_the_canvas() {
        for columns in TEMPLATES {
            let count: usize = columns.iter().map(|rows| usize::from(*rows)).sum();
            assert!((2..=4).contains(&count));
            let cells = cells(columns, (1001, 777), 13);
            assert_eq!(cells.len(), count);
            for (index, [x, y, w, h]) in cells.iter().enumerate() {
                assert!(*x >= 13 && *y >= 13 && x + w + 13 <= 1002 && y + h + 13 <= 778);
                for [ox, oy, ow, oh] in &cells[index + 1..] {
                    let apart_x = x + w + 12 <= *ox || ox + ow + 12 <= *x;
                    let apart_y = y + h + 12 <= *oy || oy + oh + 12 <= *y;
                    assert!(apart_x || apart_y, "{columns:?}");
                }
            }
        }
        // Without a gap the cells meet exactly.
        assert_eq!(
            cells(&[1, 1, 1], (100, 10), 0),
            [[0, 0, 33, 10], [33, 0, 34, 10], [67, 0, 33, 10]]
        );
        // A gap larger than the canvas still leaves drawable cells.
        for [x, y, w, h] in cells(&[6, 6], (20, 20), 200) {
            assert!(w > 0 && h > 0 && x + w <= 20 && y + h <= 20);
        }
    }

    #[test]
    fn canvas_sizes_keep_the_shape() {
        assert_eq!(canvas_size((4, 3), 1920), (1920, 1440));
        assert_eq!(canvas_size((9, 16), 1920), (1080, 1920));
        assert_eq!(canvas_size((1, 1), 1080), (1080, 1080));
    }

    #[test]
    fn fit_shows_everything_and_fill_covers_the_cell() {
        // Left half red, right half blue, twice as wide as tall.
        let picture = RgbaImage::from_fn(8, 4, |x, _| {
            Rgba(if x < 4 {
                [255, 0, 0, 255]
            } else {
                [0, 0, 255, 255]
            })
        });
        let mut spec = spec(&[1], (4, 4), 0);
        spec.placements = vec![Placement {
            fill: false,
            ..Default::default()
        }];
        let fitted = draw(&spec, &[Some(&picture)]);
        assert_eq!(fitted.get_pixel(0, 0).0, [9, 9, 9, 255], "background shows");
        assert_eq!(fitted.get_pixel(0, 1).0, [255, 0, 0, 255]);
        assert_eq!(fitted.get_pixel(3, 2).0, [0, 0, 255, 255]);

        spec.placements[0].fill = true;
        let filled = draw(&spec, &[Some(&picture)]);
        assert!(filled.pixels().all(|pixel| pixel.0 != [9, 9, 9, 255]));
        // Dragging right reveals the left end, and stops there.
        spec.placements[0].drag([100., 0.], (8, 4), (4, 4));
        let left = draw(&spec, &[Some(&picture)]);
        assert!(left.pixels().all(|pixel| pixel.0 == [255, 0, 0, 255]));
        spec.placements[0].drag([-4., 0.], (8, 4), (4, 4));
        let right = draw(&spec, &[Some(&picture)]);
        assert!(right.pixels().all(|pixel| pixel.0 == [0, 0, 255, 255]));
    }

    #[test]
    fn turning_matches_turning_the_source() {
        let picture = RgbaImage::from_fn(6, 4, |x, y| Rgba([x as u8 * 40, y as u8 * 60, 7, 255]));
        let mut turned = picture.clone();
        for turns in 0..4 {
            let mut spec = spec(&[1], turned.dimensions(), 0);
            spec.placements = vec![Placement {
                turns,
                ..Default::default()
            }];
            assert_eq!(draw(&spec, &[Some(&picture)]), turned, "{turns} turns");
            // A zoomed part must come from the same place too.
            spec.placements[0].zoom = 2.;
            spec.placements[0].center = [0.25, 0.75];
            spec.size = (turned.width() / 2, turned.height() / 2);
            let expected = imageops::crop_imm(
                &turned,
                0,
                turned.height() - spec.size.1,
                spec.size.0,
                spec.size.1,
            )
            .to_image();
            assert_eq!(draw(&spec, &[Some(&picture)]), expected, "{turns} turns");
            turned = imageops::rotate90(&turned);
        }
        let mut placement = Placement {
            center: [0.2, 0.3],
            ..Default::default()
        };
        placement.turn(true);
        placement.turn(false);
        assert_eq!(placement.turns, 0);
        assert!(
            (placement.center[0] - 0.2).abs() < 1e-6 && (placement.center[1] - 0.3).abs() < 1e-6
        );
    }

    #[test]
    fn empty_cells_show_the_background_and_transparency_blends_over_it() {
        let clear = RgbaImage::from_pixel(2, 2, Rgba([255, 255, 255, 0]));
        let canvas = draw(&spec(&[1, 1], (8, 4), 1), &[None, Some(&clear)]);
        assert!(canvas.pixels().all(|pixel| pixel.0 == [9, 9, 9, 255]));
    }

    #[test]
    fn a_missing_picture_or_cancellation_fails_the_whole_render() {
        let spec = spec(&[1, 1], (8, 4), 1);
        let failed = render(&spec, Nearest, &AtomicBool::new(false), |_| {
            Err::<Option<&RgbaImage>, _>("gone".to_owned())
        });
        assert_eq!(failed.unwrap_err(), "gone");
        let cancelled = render(&spec, Nearest, &AtomicBool::new(true), |_| {
            Ok(None::<&RgbaImage>)
        });
        assert!(cancelled.is_err());
    }

    #[test]
    fn a_preview_scales_canvas_and_gap_together() {
        let small = spec(&[1, 2], (4000, 3000), 40).scaled_to(1000);
        assert_eq!((small.size, small.gap), ((1000, 750), 10));
        assert_eq!(small.scaled_to(5000).size, (1000, 750), "never enlarged");
    }
}
