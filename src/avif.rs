//! Reads AVIF pictures: the container here, the AV1 data with rav1d.
//!
//! Covers what cameras, phones, and the usual encoders write: single pictures
//! and grids, transparency, 8 to 12 bits, crop/turn/mirror properties, and
//! colour given as an ICC profile or by number. HDR is brought into the range
//! of an ordinary screen. Of an image sequence only the still is shown.

use std::{ops::Range, panic};

use image::{RgbaImage, metadata::Orientation};
use moxcms::{
    CicpColorPrimaries, CicpProfile, ColorProfile, MatrixCoefficients, TransferCharacteristics,
};
use re_rav1d::{
    Decoder, Error, Picture, PixelLayout, PlanarImageComponent, Settings,
    pixel::{self, YUVRange},
};

use crate::{
    model::{MAX_DECODED_BYTES, validate_dimensions},
    parallel,
};

/// More than any encoder writes; keeps a broken file from looping for long.
const MAX_ITEMS: usize = 4096;
const MAX_EXTENTS: usize = 65_536;

pub struct Avif {
    pub pixels: RgbaImage,
    pub icc: Option<Vec<u8>>,
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
}

pub fn is_avif(bytes: &[u8]) -> bool {
    let Some(header) = bytes.get(..12).filter(|header| &header[4..8] == b"ftyp") else {
        return false;
    };
    let size = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
    bytes.get(8..size).is_some_and(|brands| {
        brands
            .as_chunks::<4>()
            .0
            .iter()
            .any(|b| b == b"avif" || b == b"avis")
    })
}

pub fn decode(bytes: &[u8]) -> Result<Avif, String> {
    // The decoder is a port that still ends some broken streams with a panic.
    panic::catch_unwind(|| File::parse(bytes)?.decode())
        .unwrap_or_else(|_| Err("the AV1 decoder failed on this file".to_owned()))
}

/// Big-endian reader that ends with an error instead of a panic.
struct Reader<'a>(&'a [u8]);

const SHORT: &str = "the AVIF file is cut off or damaged";

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Result<&'a [u8], String> {
        let (taken, rest) = self.0.split_at_checked(count).ok_or(SHORT)?;
        self.0 = rest;
        Ok(taken)
    }

    fn uint(&mut self, bytes: usize) -> Result<u64, String> {
        Ok(self
            .take(bytes)?
            .iter()
            .fold(0, |value, byte| value << 8 | u64::from(*byte)))
    }

    fn u8(&mut self) -> Result<u8, String> {
        Ok(self.uint(1)? as u8)
    }

    fn u16(&mut self) -> Result<u16, String> {
        Ok(self.uint(2)? as u16)
    }

    fn u32(&mut self) -> Result<u32, String> {
        Ok(self.uint(4)? as u32)
    }

    fn kind(&mut self) -> Result<[u8; 4], String> {
        Ok(self.take(4)?.try_into().expect("four bytes were taken"))
    }

    /// The next box: its type and contents.
    fn next_box(&mut self) -> Result<Option<([u8; 4], Reader<'a>)>, String> {
        if self.0.is_empty() {
            return Ok(None);
        }
        let size = self.u32()? as usize;
        let kind = self.kind()?;
        let length = match size {
            0 => self.0.len(),
            1 => (self.uint(8)? as usize).checked_sub(16).ok_or(SHORT)?,
            _ => size.checked_sub(8).ok_or(SHORT)?,
        };
        Ok(Some((kind, Reader(self.take(length)?))))
    }

    /// Version and flags.
    fn full(&mut self) -> Result<(u8, u32), String> {
        let word = self.u32()?;
        Ok(((word >> 24) as u8, word & 0xFF_FFFF))
    }

    fn text(&mut self) -> &'a [u8] {
        let end = self.0.iter().position(|b| *b == 0).unwrap_or(self.0.len());
        let text = &self.0[..end];
        self.0 = self.0.get(end + 1..).unwrap_or_default();
        text
    }
}

#[derive(Clone, Copy)]
struct Colour {
    primaries: u16,
    transfer: u16,
    matrix: u16,
    full: bool,
}

enum Property<'a> {
    Size(u32, u32),
    Icc(&'a [u8]),
    Colour(Colour),
    /// Quarter turns counterclockwise.
    Turn(u8),
    /// Whether left and right change places, otherwise top and bottom.
    Mirror(bool),
    Crop([f64; 4]),
    Purpose(&'a [u8]),
    /// Known, but of no consequence here.
    Ignored,
    Unknown,
}

#[derive(Default)]
struct Item<'a> {
    id: u32,
    kind: [u8; 4],
    /// The MIME type of a `mime` item.
    mime: &'a [u8],
    in_header: bool,
    extents: Vec<Range<u64>>,
    /// Indices of properties, in the order they apply.
    properties: Vec<usize>,
}

struct File<'a> {
    bytes: &'a [u8],
    header_data: &'a [u8],
    primary: u32,
    items: Vec<Item<'a>>,
    properties: Vec<Property<'a>>,
    /// Kind, from, to.
    references: Vec<([u8; 4], u32, Vec<u32>)>,
}

impl<'a> File<'a> {
    fn parse(bytes: &'a [u8]) -> Result<Self, String> {
        let mut top = Reader(bytes);
        while let Some((kind, body)) = top.next_box()? {
            if &kind == b"meta" {
                return Self::parse_meta(bytes, body);
            }
        }
        Err("the AVIF file has no picture".to_owned())
    }

    fn parse_meta(bytes: &'a [u8], mut meta: Reader<'a>) -> Result<Self, String> {
        let mut file = Self {
            bytes,
            header_data: &[],
            primary: 0,
            items: Vec::new(),
            properties: Vec::new(),
            references: Vec::new(),
        };
        meta.full()?;
        while let Some((kind, mut body)) = meta.next_box()? {
            match &kind {
                b"pitm" => {
                    let (version, _) = body.full()?;
                    file.primary = body.uint(if version == 0 { 2 } else { 4 })? as u32;
                }
                b"idat" => file.header_data = body.0,
                b"iinf" => {
                    let (version, _) = body.full()?;
                    body.uint(if version == 0 { 2 } else { 4 })?;
                    while let Some((kind, entry)) = body.next_box()? {
                        if &kind == b"infe" {
                            file.read_info(entry)?;
                        }
                    }
                }
                b"iloc" => file.read_locations(body)?,
                b"iref" => {
                    let (version, _) = body.full()?;
                    let size = if version == 0 { 2 } else { 4 };
                    while let Some((kind, mut entry)) = body.next_box()? {
                        let from = entry.uint(size)? as u32;
                        let count = entry.u16()?;
                        let to = (0..count)
                            .map(|_| Ok(entry.uint(size)? as u32))
                            .collect::<Result<_, String>>()?;
                        file.references.push((kind, from, to));
                    }
                }
                b"iprp" => {
                    while let Some((kind, body)) = body.next_box()? {
                        match &kind {
                            b"ipco" => file.read_properties(body)?,
                            b"ipma" => file.read_associations(body)?,
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        Ok(file)
    }

    fn item_mut(&mut self, id: u32) -> Result<&mut Item<'a>, String> {
        let index = match self.items.iter().position(|item| item.id == id) {
            Some(index) => index,
            None if self.items.len() < MAX_ITEMS => {
                self.items.push(Item {
                    id,
                    ..Item::default()
                });
                self.items.len() - 1
            }
            None => return Err("the AVIF file has too many parts".to_owned()),
        };
        Ok(&mut self.items[index])
    }

    fn read_info(&mut self, mut entry: Reader<'a>) -> Result<(), String> {
        let (version, _) = entry.full()?;
        if version < 2 {
            return Ok(());
        }
        let id = entry.uint(if version == 2 { 2 } else { 4 })? as u32;
        entry.u16()?;
        let kind = entry.kind()?;
        entry.text();
        let mime = if &kind == b"mime" { entry.text() } else { b"" };
        let item = self.item_mut(id)?;
        item.kind = kind;
        item.mime = mime;
        Ok(())
    }

    fn read_locations(&mut self, mut body: Reader<'a>) -> Result<(), String> {
        let (version, _) = body.full()?;
        let sizes = body.u16()?;
        let nibble = |shift: u32| usize::from(sizes >> shift & 15).min(8);
        let (offset, length, base) = (nibble(12), nibble(8), nibble(4));
        let index = if version == 0 { 0 } else { nibble(0) };
        let count = body.uint(if version < 2 { 2 } else { 4 })?;
        let mut total = 0;
        for _ in 0..count {
            let id = body.uint(if version < 2 { 2 } else { 4 })? as u32;
            let method = if version == 0 { 0 } else { body.u16()? & 15 };
            body.u16()?;
            let start = body.uint(base)?;
            let extents = body.u16()?;
            // Fields may be zero bytes wide, so the file's size is no limit.
            total += usize::from(extents);
            if total > MAX_EXTENTS {
                return Err("the AVIF file has too many parts".to_owned());
            }
            let extents = (0..extents)
                .map(|_| {
                    body.uint(index)?;
                    let from = start.checked_add(body.uint(offset)?).ok_or(SHORT)?;
                    let size = body.uint(length)?;
                    let to = if size == 0 {
                        u64::MAX
                    } else {
                        from.checked_add(size).ok_or(SHORT)?
                    };
                    Ok(from..to)
                })
                .collect::<Result<_, String>>()?;
            let item = self.item_mut(id)?;
            item.in_header = method == 1;
            item.extents = if method < 2 { extents } else { Vec::new() };
        }
        Ok(())
    }

    fn read_properties(&mut self, mut body: Reader<'a>) -> Result<(), String> {
        while let Some((kind, mut body)) = body.next_box()? {
            self.properties.push(match &kind {
                b"ispe" => {
                    body.full()?;
                    Property::Size(body.u32()?, body.u32()?)
                }
                b"colr" => match &body.kind()? {
                    b"nclx" => Property::Colour(Colour {
                        primaries: body.u16()?,
                        transfer: body.u16()?,
                        matrix: body.u16()?,
                        full: body.u8()? & 0x80 != 0,
                    }),
                    b"rICC" | b"prof" => Property::Icc(body.0),
                    _ => Property::Ignored,
                },
                b"irot" => Property::Turn(body.u8()? & 3),
                b"imir" => Property::Mirror(body.u8()? & 1 == 1),
                b"clap" => {
                    let mut parts = [0.; 4];
                    for (index, part) in parts.iter_mut().enumerate() {
                        let (over, under) = (body.u32()?, body.u32()?);
                        // Offsets are signed, sizes are not.
                        let over = if index < 2 {
                            f64::from(over)
                        } else {
                            f64::from(over as i32)
                        };
                        if under == 0 {
                            return Err(SHORT.to_owned());
                        }
                        *part = over / f64::from(under);
                    }
                    Property::Crop(parts)
                }
                b"auxC" => {
                    body.full()?;
                    Property::Purpose(body.text())
                }
                b"av1C" | b"pixi" | b"pasp" | b"clli" | b"mdcv" | b"cclv" | b"amve" | b"a1op"
                | b"a1lx" | b"lsel" => Property::Ignored,
                _ => Property::Unknown,
            });
        }
        Ok(())
    }

    fn read_associations(&mut self, mut body: Reader<'a>) -> Result<(), String> {
        let (version, flags) = body.full()?;
        for _ in 0..body.u32()? {
            let id = body.uint(if version == 0 { 2 } else { 4 })? as u32;
            for _ in 0..body.u8()? {
                let (essential, index) = if flags & 1 == 1 {
                    let word = body.u16()?;
                    (word >> 15 == 1, usize::from(word & 0x7FFF))
                } else {
                    let byte = body.u8()?;
                    (byte >> 7 == 1, usize::from(byte & 0x7F))
                };
                // Counted from one; zero means no property.
                let Some(index) = index.checked_sub(1) else {
                    continue;
                };
                match self.properties.get(index) {
                    None => return Err(SHORT.to_owned()),
                    Some(Property::Unknown) if essential && id == self.primary => {
                        return Err("the AVIF file needs a feature that is not supported".into());
                    }
                    Some(_) => self.item_mut(id)?.properties.push(index),
                }
            }
        }
        Ok(())
    }

    fn item(&self, id: u32) -> Result<&Item<'a>, String> {
        self.items
            .iter()
            .find(|item| item.id == id)
            .ok_or_else(|| "the AVIF file refers to a missing part".to_owned())
    }

    fn properties(&self, item: &Item) -> impl Iterator<Item = &Property<'a>> {
        item.properties.iter().map(|index| &self.properties[*index])
    }

    fn data(&self, item: &Item) -> Result<Vec<u8>, String> {
        let whole = if item.in_header {
            self.header_data
        } else {
            self.bytes
        };
        let mut data = Vec::new();
        for extent in &item.extents {
            let end = extent.end.min(whole.len() as u64);
            if extent.end != u64::MAX && extent.end > end {
                return Err(SHORT.to_owned());
            }
            let part = whole
                .get(extent.start as usize..end as usize)
                .ok_or(SHORT)?;
            if data.len() + part.len() > whole.len() {
                return Err(SHORT.to_owned());
            }
            data.extend_from_slice(part);
        }
        if data.is_empty() {
            return Err(SHORT.to_owned());
        }
        Ok(data)
    }

    /// Items that refer to `target` with `kind`.
    fn referring(&self, kind: &[u8; 4], target: u32) -> impl Iterator<Item = &Item<'a>> {
        self.references
            .iter()
            .filter(move |(name, _, to)| name == kind && to.contains(&target))
            .filter_map(|(_, from, _)| self.item(*from).ok())
    }

    fn size(&self, item: &Item) -> Result<(u32, u32), String> {
        self.properties(item)
            .find_map(|property| match property {
                Property::Size(w, h) => Some((*w, *h)),
                _ => None,
            })
            .ok_or_else(|| SHORT.to_owned())
    }

    fn decode(&self) -> Result<Avif, String> {
        let primary = self.item(self.primary)?;
        let (width, height) = self.size(primary)?;
        validate_dimensions(width, height)?;
        if u64::from(width) * u64::from(height) * 4 > MAX_DECODED_BYTES {
            return Err("the picture is too large".to_owned());
        }
        let mut pixels = RgbaImage::from_pixel(width, height, image::Rgba([0, 0, 0, 255]));
        let given = self
            .properties(primary)
            .find_map(|property| match property {
                Property::Colour(colour) => Some(*colour),
                _ => None,
            });
        let colour = self.paint(primary, &mut pixels, given, false)?;

        let alpha = self.referring(b"auxl", self.primary).find(|item| {
            self.properties(item).any(|property| {
                matches!(property, Property::Purpose(name)
                    if name.ends_with(b":alpha") || name.ends_with(b"auxid:1"))
            })
        });
        if let Some(alpha) = alpha {
            self.paint(alpha, &mut pixels, None, true)?;
            let multiplied = self.references.iter().any(|(kind, from, to)| {
                kind == b"prem" && *from == self.primary && to.contains(&alpha.id)
            });
            if multiplied {
                divide_by_alpha(&mut pixels);
            }
        }

        let icc = self
            .properties(primary)
            .find_map(|property| match property {
                Property::Icc(profile) => Some(profile.to_vec()),
                _ => None,
            });
        for property in self.properties(primary) {
            match property {
                Property::Crop(parts) => pixels = crop(pixels, *parts)?,
                Property::Turn(turns) => {
                    pixels = oriented(
                        pixels,
                        [
                            Orientation::NoTransforms,
                            Orientation::Rotate270,
                            Orientation::Rotate180,
                            Orientation::Rotate90,
                        ][usize::from(*turns)],
                    )
                }
                Property::Mirror(sideways) => {
                    pixels = oriented(
                        pixels,
                        if *sideways {
                            Orientation::FlipHorizontal
                        } else {
                            Orientation::FlipVertical
                        },
                    )
                }
                _ => {}
            }
        }

        let mut exif = None;
        let mut xmp = None;
        for item in self.referring(b"cdsc", self.primary) {
            if &item.kind == b"Exif" {
                // Starts with the distance to the TIFF header.
                exif = self.data(item).ok().and_then(|data| {
                    let skip = u32::from_be_bytes(data.get(..4)?.try_into().ok()?) as usize;
                    data.get(skip.checked_add(4)?..).map(<[u8]>::to_vec)
                });
            } else if item.mime == b"application/rdf+xml" {
                xmp = self.data(item).ok();
            }
        }
        Ok(Avif {
            pixels,
            icc: icc.or_else(|| profile_for(colour)),
            exif,
            xmp,
        })
    }

    /// Draws a picture or a grid of them, and says in which colours.
    fn paint(
        &self,
        item: &Item,
        out: &mut RgbaImage,
        colour: Option<Colour>,
        alpha: bool,
    ) -> Result<Colour, String> {
        let data = self.data(item)?;
        match &item.kind {
            b"av01" => {
                let picture = decode_av1(data)?;
                let colour = colour.unwrap_or_else(|| colour_of(&picture));
                Planes::new(&picture, colour)?.draw(out, (0, 0), alpha);
                Ok(colour)
            }
            b"grid" => {
                let mut grid = Reader(&data);
                let (_, flags) = (grid.u8()?, grid.u8()?);
                let (rows, columns) = (u32::from(grid.u8()?) + 1, u32::from(grid.u8()?) + 1);
                let tiles = self
                    .references
                    .iter()
                    .find(|(kind, from, _)| kind == b"dimg" && *from == item.id)
                    .map(|(_, _, to)| to.as_slice())
                    .unwrap_or_default();
                let size = if flags & 1 == 1 { 4 } else { 2 };
                let canvas = (grid.uint(size)? as u32, grid.uint(size)? as u32);
                if tiles.len() != (rows * columns) as usize || canvas != out.dimensions() {
                    return Err(SHORT.to_owned());
                }
                let mut used = colour;
                let mut tile_size = None;
                for (index, tile) in tiles.iter().enumerate() {
                    let tile = self.item(*tile)?;
                    if &tile.kind != b"av01" {
                        return Err(SHORT.to_owned());
                    }
                    let picture = decode_av1(self.data(tile)?)?;
                    let size = (picture.width(), picture.height());
                    if *tile_size.get_or_insert(size) != size {
                        return Err(SHORT.to_owned());
                    }
                    let colour = *used.get_or_insert_with(|| colour_of(&picture));
                    let (column, row) = (index as u32 % columns, index as u32 / columns);
                    let at = (
                        column.checked_mul(size.0).ok_or(SHORT)?,
                        row.checked_mul(size.1).ok_or(SHORT)?,
                    );
                    Planes::new(&picture, colour)?.draw(out, at, alpha);
                }
                used.ok_or_else(|| SHORT.to_owned())
            }
            _ => Err("this kind of AVIF picture is not supported".to_owned()),
        }
    }
}

fn oriented(pixels: RgbaImage, orientation: Orientation) -> RgbaImage {
    let mut image = image::DynamicImage::ImageRgba8(pixels);
    image.apply_orientation(orientation);
    image.into_rgba8()
}

/// Width, height, and the offset of the centre.
fn crop(pixels: RgbaImage, [w, h, x, y]: [f64; 4]) -> Result<RgbaImage, String> {
    let (width, height) = (f64::from(pixels.width()), f64::from(pixels.height()));
    let left = ((width - w) / 2. + x).round();
    let top = ((height - h) / 2. + y).round();
    let (w, h) = (w.round(), h.round());
    if w < 1. || h < 1. || left < 0. || top < 0. || left + w > width || top + h > height {
        return Err(SHORT.to_owned());
    }
    let view = image::imageops::crop_imm(&pixels, left as u32, top as u32, w as u32, h as u32);
    Ok(view.to_image())
}

fn divide_by_alpha(pixels: &mut RgbaImage) {
    for pixel in pixels.as_chunks_mut::<4>().0 {
        let alpha = u32::from(pixel[3]);
        for value in &mut pixel[..3] {
            let divided = (u32::from(*value) * 255 + alpha / 2).checked_div(alpha);
            *value = divided.unwrap_or(0).min(255) as u8;
        }
    }
}

fn decode_av1(data: Vec<u8>) -> Result<Picture, String> {
    let failed = |error: Error| format!("cannot decode the AV1 data: {error}");
    let mut settings = Settings::new();
    settings.set_n_threads(
        std::thread::available_parallelism().map_or(1, |count| count.get().min(8)) as u32,
    );
    settings.set_max_frame_delay(1);
    settings.set_all_layers(false);
    settings.set_frame_size_limit((MAX_DECODED_BYTES / 4) as u32);
    let mut decoder = Decoder::with_settings(&settings).map_err(failed)?;
    let mut sent = decoder.send_data(data, None, None, None);
    let mut picture = None;
    // One still needs a few rounds at most, one for each layer.
    for _ in 0..64 {
        match decoder.get_picture() {
            // The last layer is the one with all the detail.
            Ok(next) => picture = Some(next),
            Err(Error::Again) if sent == Err(Error::Again) => {
                sent = decoder.send_pending_data();
                continue;
            }
            Err(Error::Again) => break,
            Err(error) => return Err(failed(error)),
        }
        if sent == Err(Error::Again) {
            sent = decoder.send_pending_data();
        }
    }
    match (sent, picture) {
        (Ok(()), Some(picture)) => Ok(picture),
        (Err(error), _) => Err(failed(error)),
        (Ok(()), None) => Err(SHORT.to_owned()),
    }
}

/// What the AV1 data itself says, in the numbers of ITU-T H.273.
fn colour_of(picture: &Picture) -> Colour {
    Colour {
        primaries: match picture.color_primaries() {
            pixel::ColorPrimaries::BT2020 => 9,
            pixel::ColorPrimaries::P3Display => 12,
            _ => 1,
        },
        transfer: match picture.transfer_characteristic() {
            pixel::TransferCharacteristic::PerceptualQuantizer => 16,
            pixel::TransferCharacteristic::HybridLogGamma => 18,
            _ => 13,
        },
        matrix: match picture.matrix_coefficients() {
            pixel::MatrixCoefficients::Identity => 0,
            pixel::MatrixCoefficients::BT709 => 1,
            pixel::MatrixCoefficients::BT470M => 4,
            pixel::MatrixCoefficients::ST240M => 7,
            pixel::MatrixCoefficients::YCgCo => 8,
            pixel::MatrixCoefficients::BT2020NonConstantLuminance => 9,
            _ => 6,
        },
        full: picture.color_range() == YUVRange::Full,
    }
}

/// The profile for the drawn pixels, which always use the sRGB curve.
fn profile_for(colour: Colour) -> Option<Vec<u8>> {
    let color_primaries = match colour.primaries {
        9 => CicpColorPrimaries::Bt2020,
        12 => CicpColorPrimaries::Smpte432,
        _ => return None,
    };
    ColorProfile::new_from_cicp(CicpProfile {
        color_primaries,
        transfer_characteristics: TransferCharacteristics::Srgb,
        matrix_coefficients: MatrixCoefficients::Identity,
        full_range: true,
    })
    .encode()
    .ok()
}

/// How bright 1.0 may get before highlights are pressed together.
const KNEE: f32 = 0.8;

/// Turns HDR code values into sRGB ones, with paper white where it belongs.
fn tone_curve(transfer: u16) -> Option<Vec<u8>> {
    let light: fn(f32) -> f32 = match transfer {
        16 => |value| {
            let power = value.powf(1. / 78.84375);
            let ratio = (power - 0.8359375).max(0.) / (18.851562 - 18.6875 * power);
            ratio.powf(1. / 0.15930176) * 10_000. / 203.
        },
        18 => |value| {
            let scene = if value <= 0.5 {
                value * value / 3.
            } else {
                (((value - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.
            };
            (scene / 0.265).powf(1.2)
        },
        _ => return None,
    };
    Some(
        (0..4096)
            .map(|step| {
                let light = light(step as f32 / 4095.);
                let light = if light > KNEE {
                    1. - (1. - KNEE) * (-(light - KNEE) / (1. - KNEE)).exp()
                } else {
                    light
                };
                let value = if light <= 0.003_130_8 {
                    light * 12.92
                } else {
                    1.055 * light.powf(1. / 2.4) - 0.055
                };
                (value * 255.).round() as u8
            })
            .collect(),
    )
}

#[derive(Clone, Copy)]
enum Mix {
    Grey,
    Identity,
    YCgCo,
    /// The weights of red and blue in the brightness.
    Weights(f32, f32),
}

struct Planes {
    size: (u32, u32),
    planes: [Option<re_rav1d::Plane>; 3],
    strides: [usize; 3],
    /// Chroma is halved along x and y.
    halved: (bool, bool),
    wide: bool,
    /// Offset and scale for brightness, then for colour.
    levels: [(f32, f32); 2],
    mix: Mix,
    curve: Option<Vec<u8>>,
}

impl Planes {
    fn new(picture: &Picture, colour: Colour) -> Result<Self, String> {
        use PlanarImageComponent::{U, V, Y};
        let layout = picture.pixel_layout();
        let grey = layout == PixelLayout::I400;
        let depth = picture.bit_depth() as u32;
        let top = ((1u32 << depth) - 1) as f32;
        let step = (1u32 << (depth - 8)) as f32;
        let mix = match colour.matrix {
            _ if grey => Mix::Grey,
            0 if layout == PixelLayout::I444 => Mix::Identity,
            1 => Mix::Weights(0.2126, 0.0722),
            2 | 5 | 6 => Mix::Weights(0.299, 0.114),
            4 => Mix::Weights(0.3, 0.11),
            7 => Mix::Weights(0.212, 0.087),
            8 => Mix::YCgCo,
            9 | 10 => Mix::Weights(0.2627, 0.0593),
            other => return Err(format!("unsupported AVIF colour matrix {other}")),
        };
        let luma = if colour.full {
            (0., 1. / top)
        } else {
            (16. * step, 1. / (219. * step))
        };
        let chroma = match (mix, colour.full) {
            (Mix::Identity, _) => luma,
            (_, true) => (128. * step, 1. / top),
            (_, false) => (128. * step, 1. / (224. * step)),
        };
        let plane = |part| (part == Y || !grey).then(|| picture.plane(part));
        Ok(Self {
            size: (picture.width(), picture.height()),
            planes: [plane(Y), plane(U), plane(V)],
            strides: [Y, U, V].map(|part| {
                if part == Y || !grey {
                    picture.stride(part) as usize
                } else {
                    0
                }
            }),
            halved: (
                matches!(layout, PixelLayout::I420 | PixelLayout::I422),
                layout == PixelLayout::I420,
            ),
            wide: depth > 8,
            levels: [luma, chroma],
            mix,
            curve: tone_curve(colour.transfer),
        })
    }

    /// Reads part of a row as numbers around zero (colour) or from 0 to 1.
    fn read(&self, plane: usize, y: usize, out: &mut [f32]) {
        let Some(data) = &self.planes[plane] else {
            return;
        };
        let row = &data[y * self.strides[plane]..];
        let (offset, scale) = self.levels[plane.min(1)];
        if self.wide {
            for (out, bytes) in out.iter_mut().zip(row.as_chunks::<2>().0) {
                *out = (f32::from(u16::from_ne_bytes(*bytes)) - offset) * scale;
            }
        } else {
            for (out, byte) in out.iter_mut().zip(row) {
                *out = (f32::from(*byte) - offset) * scale;
            }
        }
    }

    /// Reads a row of colour at full resolution, blending between samples.
    fn read_chroma(&self, plane: usize, y: usize, out: &mut [f32], rows: &mut [Vec<f32>; 2]) {
        let (halved_x, halved_y) = self.halved;
        if !halved_x {
            return self.read(plane, y, out);
        }
        let height = self.size.1.div_ceil(1 + u32::from(halved_y)) as usize;
        let (near, far) = if halved_y {
            let near = y / 2;
            let far = if y.is_multiple_of(2) {
                near.saturating_sub(1)
            } else {
                near + 1
            };
            (near, far.min(height - 1))
        } else {
            (y, y)
        };
        let [first, second] = rows;
        self.read(plane, near, first);
        if far != near {
            self.read(plane, far, second);
            for (near, far) in first.iter_mut().zip(second.iter()) {
                *near = *near * 0.75 + far * 0.25;
            }
        }
        let last = first.len() - 1;
        for (x, out) in out.iter_mut().enumerate() {
            let near = x / 2;
            let far = if x.is_multiple_of(2) {
                near.saturating_sub(1)
            } else {
                near + 1
            };
            *out = first[near] * 0.75 + first[far.min(last)] * 0.25;
        }
    }

    fn draw(&self, out: &mut RgbaImage, (left, top): (u32, u32), alpha: bool) {
        let (width, height) = out.dimensions();
        if left >= width || top >= height {
            return;
        }
        let columns = self.size.0.min(width - left) as usize;
        let bottom = (top + self.size.1.min(height - top)) as usize;
        let stride = width as usize * 4;
        const BAND: usize = 16;
        parallel::chunks(out, stride * BAND, |band, pixels| {
            let chroma = self.size.0.div_ceil(2) as usize;
            let mut rows = [vec![0.; chroma], vec![0.; chroma]];
            let mut parts = [vec![0.; columns], vec![0.; columns], vec![0.; columns]];
            for (row, line) in pixels.chunks_exact_mut(stride).enumerate() {
                let y = band * BAND + row;
                if y < top as usize || y >= bottom {
                    continue;
                }
                let y = y - top as usize;
                let line = &mut line.as_chunks_mut::<4>().0[left as usize..][..columns];
                self.read(0, y, &mut parts[0]);
                if alpha {
                    for (pixel, value) in line.iter_mut().zip(&parts[0]) {
                        pixel[3] = (value * 255. + 0.5) as u8;
                    }
                    continue;
                }
                if !matches!(self.mix, Mix::Grey) {
                    let [_, u, v] = &mut parts;
                    self.read_chroma(1, y, u, &mut rows);
                    self.read_chroma(2, y, v, &mut rows);
                }
                self.mix_row(line, &parts);
            }
        });
    }

    fn mix_row(&self, line: &mut [[u8; 4]], [y, u, v]: &[Vec<f32>; 3]) {
        let store = |value: f32| match &self.curve {
            Some(curve) => curve[(value.clamp(0., 1.) * 4095. + 0.5) as usize],
            None => (value * 255. + 0.5) as u8,
        };
        for (x, pixel) in line.iter_mut().enumerate() {
            let (y, u, v) = (y[x], u[x], v[x]);
            let [r, g, b] = match self.mix {
                Mix::Grey => [y; 3],
                Mix::Identity => [v, y, u],
                Mix::YCgCo => [y - u + v, y + u, y - u - v],
                Mix::Weights(red, blue) => {
                    let r = y + 2. * (1. - red) * v;
                    let b = y + 2. * (1. - blue) * u;
                    [r, (y - red * r - blue * b) / (1. - red - blue), b]
                }
            };
            *pixel = [store(r), store(g), store(b), pixel[3]];
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TURNED: &[u8] = include_bytes!("../tests/fixtures/avif/turned-alpha.avif");
    const HDR: &[u8] = include_bytes!("../tests/fixtures/avif/hdr-exif.avif");
    const GRID: &[u8] = include_bytes!("../tests/fixtures/avif/grid.avif");

    fn close(pixel: &image::Rgba<u8>, expected: [u8; 4]) {
        assert!(
            pixel.0.iter().zip(expected).all(|(a, b)| a.abs_diff(b) < 6),
            "{pixel:?} is not {expected:?}"
        );
    }

    #[test]
    fn turns_the_picture_and_reads_its_transparency() {
        // Stored 40 x 24, red on the left, half-clear blue on the right.
        let picture = decode(TURNED).unwrap();
        assert_eq!(picture.pixels.dimensions(), (24, 40));
        close(picture.pixels.get_pixel(12, 35), [200, 40, 30, 255]);
        close(picture.pixels.get_pixel(12, 5), [20, 60, 210, 128]);
        assert!(picture.icc.is_none());
    }

    #[test]
    fn joins_the_tiles_of_a_grid() {
        let picture = decode(GRID).unwrap();
        assert_eq!(picture.pixels.dimensions(), (128, 64));
        close(picture.pixels.get_pixel(20, 32), [200, 40, 30, 255]);
        close(picture.pixels.get_pixel(110, 32), [20, 60, 210, 255]);
    }

    #[test]
    fn hdr_pictures_get_a_profile_and_keep_their_details() {
        let picture = decode(HDR).unwrap();
        assert_eq!(picture.pixels.dimensions(), (40, 24));
        let profile = ColorProfile::new_from_slice(&picture.icc.unwrap());
        assert!(profile.is_ok());
        assert!(
            picture
                .exif
                .unwrap()
                .windows(5)
                .any(|part| part == b"Maker")
        );
    }

    #[test]
    fn hdr_brightness_is_compressed_but_never_reversed() {
        for transfer in [16, 18] {
            let curve = tone_curve(transfer).unwrap();
            assert_eq!(curve[0], 0);
            assert!(curve.is_sorted());
            assert_eq!(curve[4095], 255);
        }
        // Paper white (203 nits) is signal 0.58 in PQ: bright, but not clipped.
        let white = tone_curve(16).unwrap()[(0.58 * 4095.) as usize];
        assert!((225..250).contains(&white), "{white}");
        assert!(tone_curve(13).is_none());
    }

    #[test]
    fn damaged_files_end_with_an_error_or_a_picture() {
        assert!(!is_avif(b"\0\0\0\x0cftypheic"));
        assert!(!is_avif(b""));
        for file in [TURNED, HDR, GRID] {
            assert!(is_avif(file));
            for cut in (0..file.len()).step_by(7) {
                let _ = decode(&file[..cut]);
            }
            for at in (0..file.len()).step_by(3) {
                let mut broken = file.to_vec();
                broken[at] ^= 0x41;
                let _ = decode(&broken);
            }
        }
    }

    #[test]
    fn locations_without_any_bytes_cannot_ask_for_all_memory() {
        // Version 0, all fields zero bytes wide, two items of 65,535 parts.
        let mut body = vec![0, 0, 0, 0, 0, 0, 0, 2];
        for id in 1..=2 {
            body.extend([0, id, 0, 0, 0xFF, 0xFF]);
        }
        let mut single = body.clone();
        single[7] = 1;
        let mut file = File {
            bytes: &[],
            header_data: &[],
            primary: 0,
            items: Vec::new(),
            properties: Vec::new(),
            references: Vec::new(),
        };
        assert!(file.read_locations(Reader(&body)).is_err());
        assert!(file.read_locations(Reader(&single)).is_ok());
    }
}
