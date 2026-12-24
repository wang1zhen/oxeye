//! Writes animated GIFs from fully composited frames.
//!
//! The decoder already coalesces frames, so editing works on whole pictures and
//! this module does the inverse: each frame keeps only the rectangle that
//! changed, unchanged pixels inside it become transparent, and colours stay
//! exact while a frame has at most 255 of them. Only frames with more colours
//! are quantized, each with its own palette.

use std::{borrow::Cow, collections::HashMap, io::Write, time::Duration};

use color_quant::NeuQuant;
use gif::{DisposalMethod, Encoder, Repeat};
use image::RgbaImage;

use crate::{export::ExportError, model::LoopMode};

/// One palette slot stays reserved for "unchanged or transparent".
const MAX_COLORS: usize = 255;

type Color = Option<[u8; 3]>;

/// GIF has no partial alpha: a pixel is either a colour or a hole.
fn color(pixel: &image::Rgba<u8>) -> Color {
    let [r, g, b, a] = pixel.0;
    (a >= 128).then_some([r, g, b])
}

struct Palette {
    rgb: Vec<u8>,
    index: HashMap<[u8; 3], u8>,
    quantizer: Option<NeuQuant>,
}

impl Palette {
    /// Exact colours, or `None` when there are too many.
    fn exact(colors: impl Iterator<Item = [u8; 3]>) -> Option<Self> {
        let mut palette = Self {
            rgb: Vec::new(),
            index: HashMap::new(),
            quantizer: None,
        };
        let mut last = None;
        for color in colors {
            if last == Some(color) || palette.index.contains_key(&color) {
                last = Some(color);
                continue;
            }
            if palette.index.len() == MAX_COLORS {
                return None;
            }
            palette.index.insert(color, palette.index.len() as u8);
            palette.rgb.extend(color);
            last = Some(color);
        }
        if palette.rgb.is_empty() {
            palette.rgb.extend([0; 3]);
        }
        Some(palette)
    }

    fn quantized(colors: impl Iterator<Item = [u8; 3]>) -> Self {
        let pixels: Vec<u8> = colors.flat_map(|[r, g, b]| [r, g, b, 255]).collect();
        // Sampling every pixel is only affordable for small frames.
        let sample = if pixels.len() < 4 * 200_000 { 1 } else { 10 };
        let quantizer = NeuQuant::new(sample, MAX_COLORS, &pixels);
        Self {
            rgb: quantizer.color_map_rgb(),
            index: HashMap::new(),
            quantizer: Some(quantizer),
        }
    }

    fn index_of(&mut self, color: [u8; 3]) -> u8 {
        if let Some(index) = self.index.get(&color) {
            return *index;
        }
        let quantizer = self.quantizer.as_ref().expect("exact palettes are total");
        let [r, g, b] = color;
        let index = quantizer.index_of(&[r, g, b, 255]) as u8;
        self.index.insert(color, index);
        index
    }

    /// First slot no colour uses.
    fn transparent(&self) -> u8 {
        (self.rgb.len() / 3) as u8
    }
}

/// Smallest rectangle holding every pixel that differs from the canvas.
fn changed(previous: Option<&RgbaImage>, current: &RgbaImage) -> Option<[u32; 4]> {
    let mut bounds: Option<[u32; 4]> = None;
    for (x, y, pixel) in current.enumerate_pixels() {
        let before = previous.and_then(|image| color(image.get_pixel(x, y)));
        if color(pixel) != before {
            let [left, top, right, bottom] = bounds.get_or_insert([x, y, x, y]);
            *left = x.min(*left);
            *top = y.min(*top);
            *right = x.max(*right);
            *bottom = y.max(*bottom);
        }
    }
    bounds
}

/// Encodes `count` frames. `frame(i)` yields the finished picture and how long
/// it stays; every picture must have the size of the first. `palette_source`
/// lists pixels covering every colour, used to share one palette when they fit;
/// without it each frame brings its own.
pub fn encode(
    writer: impl Write,
    count: usize,
    loop_mode: LoopMode,
    palette_source: Option<&[&RgbaImage]>,
    mut frame: impl FnMut(usize) -> Result<(RgbaImage, Duration), ExportError>,
) -> Result<(), ExportError> {
    if count == 0 {
        return Err(ExportError::InvalidDimensions {
            width: 0,
            height: 0,
        });
    }
    let mut next = Some(frame(0)?);
    let (width, height) = next.as_ref().expect("just set").0.dimensions();
    let invalid = ExportError::InvalidDimensions { width, height };
    let (Ok(screen_width), Ok(screen_height)) = (u16::try_from(width), u16::try_from(height))
    else {
        return Err(invalid);
    };
    if width == 0 || height == 0 {
        return Err(invalid);
    }

    let mut shared = palette_source.and_then(|images| {
        Palette::exact(
            images
                .iter()
                .flat_map(|image| image.pixels().filter_map(color)),
        )
    });
    let mut global = Vec::new();
    if let Some(palette) = &shared {
        // The slot after the last colour is the transparent one.
        global.extend_from_slice(&palette.rgb);
        global.extend([0; 3]);
    }
    let mut encoder =
        Encoder::new(writer, screen_width, screen_height, &global).map_err(encoding)?;
    match loop_mode {
        LoopMode::Once => {}
        LoopMode::Finite(times) => encoder
            .set_repeat(Repeat::Finite(times))
            .map_err(encoding)?,
        LoopMode::Infinite => encoder.set_repeat(Repeat::Infinite).map_err(encoding)?,
    }

    let mut canvas: Option<RgbaImage> = None;
    for position in 0..count {
        let (current, delay) = next.take().expect("loaded one ahead");
        if position + 1 < count {
            let following = frame(position + 1)?;
            if following.0.dimensions() != (width, height) {
                let (width, height) = following.0.dimensions();
                return Err(ExportError::InvalidDimensions { width, height });
            }
            next = Some(following);
        }
        // A frame can only add pixels, so turning one off again needs the whole
        // canvas cleared after the frame before it.
        let clear = next.as_ref().is_some_and(|(following, _)| {
            current
                .pixels()
                .zip(following.pixels())
                .any(|(now, then)| color(now).is_some() && color(then).is_none())
        });
        let [left, top, right, bottom] = if clear {
            [0, 0, width - 1, height - 1]
        } else {
            // Nothing changed: one transparent pixel still carries the delay.
            changed(canvas.as_ref(), &current).unwrap_or([0, 0, 0, 0])
        };
        let visible = |x: u32, y: u32| {
            let before = canvas
                .as_ref()
                .and_then(|image| color(image.get_pixel(x, y)));
            color(current.get_pixel(x, y)).filter(|now| Some(*now) != before)
        };
        let cells = || (top..=bottom).flat_map(move |y| (left..=right).map(move |x| (x, y)));

        let mut local = None;
        if shared.is_none() {
            let colors = || cells().filter_map(|(x, y)| visible(x, y));
            local = Some(Palette::exact(colors()).unwrap_or_else(|| Palette::quantized(colors())));
        }
        let is_local = local.is_some();
        let palette = local
            .as_mut()
            .or(shared.as_mut())
            .expect("one of them is set");
        let hole = palette.transparent();
        let mut transparent = None;
        let buffer: Vec<u8> = cells()
            .map(|(x, y)| match visible(x, y) {
                Some(color) => palette.index_of(color),
                None => {
                    transparent = Some(hole);
                    hole
                }
            })
            .collect();
        let rgb = is_local.then(|| {
            let mut rgb = palette.rgb.clone();
            if transparent.is_some() {
                rgb.extend([0; 3]);
            }
            rgb
        });
        encoder
            .write_frame(&gif::Frame {
                delay: centiseconds(delay),
                dispose: if clear {
                    DisposalMethod::Background
                } else {
                    DisposalMethod::Keep
                },
                transparent,
                left: left as u16,
                top: top as u16,
                width: (right - left + 1) as u16,
                height: (bottom - top + 1) as u16,
                palette: rgb,
                buffer: Cow::Owned(buffer),
                ..Default::default()
            })
            .map_err(encoding)?;
        canvas = (!clear).then_some(current);
    }
    // Writes the trailer.
    encoder.into_inner().map_err(encoding)?.flush()?;
    Ok(())
}

fn centiseconds(delay: Duration) -> u16 {
    let rounded = (delay.as_millis() + 5) / 10;
    rounded.clamp(1, u128::from(u16::MAX)) as u16
}

fn encoding(error: gif::EncodingError) -> ExportError {
    match error {
        gif::EncodingError::Io(error) => ExportError::Io(error),
        error => ExportError::Io(std::io::Error::other(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::load_media;
    use image::Rgba;
    use std::sync::atomic::AtomicBool;

    fn round_trip(
        frames: &[RgbaImage],
        loop_mode: LoopMode,
    ) -> (Vec<u8>, crate::model::LoadedMedia) {
        let mut bytes = Vec::new();
        let sources: Vec<_> = frames.iter().collect();
        encode(
            &mut bytes,
            frames.len(),
            loop_mode,
            Some(&sources),
            |index| {
                let delay = Duration::from_millis(50 + 10 * index as u64);
                Ok((frames[index].clone(), delay))
            },
        )
        .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("out.gif");
        std::fs::write(&path, &bytes).unwrap();
        let media = load_media(&path, &AtomicBool::new(false)).unwrap();
        (bytes, media)
    }

    fn frame_boxes(bytes: &[u8]) -> Vec<(u16, u16, u16, u16, DisposalMethod)> {
        let mut decoder = gif::DecodeOptions::new().read_info(bytes).unwrap();
        let mut boxes = Vec::new();
        while let Some(frame) = decoder.read_next_frame().unwrap() {
            boxes.push((
                frame.left,
                frame.top,
                frame.width,
                frame.height,
                frame.dispose,
            ));
        }
        boxes
    }

    #[test]
    fn few_colors_survive_exactly_and_only_the_changed_box_is_stored() {
        let base = RgbaImage::from_fn(20, 10, |x, _| Rgba([x as u8, 5, 5, 255]));
        let mut moved = base.clone();
        moved.put_pixel(4, 3, Rgba([200, 0, 0, 255]));
        moved.put_pixel(6, 5, Rgba([0, 200, 0, 255]));
        let frames = [base.clone(), moved.clone(), moved, base];
        let (bytes, media) = round_trip(&frames, LoopMode::Finite(3));
        assert_eq!(media.loop_mode, LoopMode::Finite(3));
        for (index, (decoded, expected)) in media.frames.iter().zip(&frames).enumerate() {
            assert_eq!(*decoded.pixels, *expected, "frame {index}");
            assert_eq!(decoded.delay, Duration::from_millis(50 + 10 * index as u64));
        }
        let boxes = frame_boxes(&bytes);
        assert_eq!(boxes[0], (0, 0, 20, 10, DisposalMethod::Keep));
        assert_eq!(boxes[1], (4, 3, 3, 3, DisposalMethod::Keep));
        assert_eq!(boxes[2], (0, 0, 1, 1, DisposalMethod::Keep), "a pure pause");
        assert_eq!(boxes[3], (4, 3, 3, 3, DisposalMethod::Keep));
    }

    #[test]
    fn pixels_that_disappear_clear_the_canvas_first() {
        let hole = Rgba([0, 0, 0, 0]);
        let dot = |at: u32| {
            RgbaImage::from_fn(6, 4, |x, y| {
                if x == at && y == 1 {
                    Rgba([250, 10, 10, 255])
                } else {
                    hole
                }
            })
        };
        let frames = [dot(0), dot(3), RgbaImage::from_pixel(6, 4, hole), dot(5)];
        let (bytes, media) = round_trip(&frames, LoopMode::Infinite);
        assert_eq!(media.loop_mode, LoopMode::Infinite);
        for (index, (decoded, expected)) in media.frames.iter().zip(&frames).enumerate() {
            for (a, b) in decoded.pixels.pixels().zip(expected.pixels()) {
                assert_eq!(color(a), color(b), "frame {index}");
            }
        }
        assert_eq!(frame_boxes(&bytes)[0].4, DisposalMethod::Background);
    }

    #[test]
    fn many_colors_are_quantized_per_frame_and_stay_close() {
        let photo = |shift: u32| {
            RgbaImage::from_fn(64, 64, |x, y| {
                Rgba([
                    (x * 4) as u8,
                    (y * 4) as u8,
                    ((x + y + shift) * 2) as u8,
                    255,
                ])
            })
        };
        let frames = [photo(0), photo(9)];
        let (_, media) = round_trip(&frames, LoopMode::Once);
        assert_eq!(media.loop_mode, LoopMode::Once);
        for (decoded, expected) in media.frames.iter().zip(&frames) {
            let error: u64 = decoded
                .pixels
                .pixels()
                .zip(expected.pixels())
                .flat_map(|(a, b)| (0..3).map(move |i| u64::from(a.0[i].abs_diff(b.0[i]))))
                .sum();
            assert!(error / (64 * 64 * 3) < 12, "mean error {error}");
        }
    }

    #[test]
    fn a_frame_failure_or_size_change_is_an_error() {
        let ok = RgbaImage::from_pixel(2, 2, Rgba([1, 2, 3, 255]));
        let result = encode(Vec::new(), 2, LoopMode::Once, Some(&[&ok]), |index| {
            Ok((RgbaImage::new(2 + index as u32, 2), Duration::ZERO))
        });
        assert!(matches!(result, Err(ExportError::InvalidDimensions { .. })));
        assert!(encode(Vec::new(), 0, LoopMode::Once, None, |_| unreachable!()).is_err());
    }
}
