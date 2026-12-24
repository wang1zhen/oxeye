//! Turns, mirrors, and crops JPEG files without losing quality.
//!
//! A JPEG stores blocks of 8 x 8 frequency values. Turning a block only moves
//! those values and changes signs, so whole blocks can be rearranged and packed
//! again without the rounding that decoding and encoding would add. That works
//! when every edge that ends up on the left or top lies on a block boundary.
//!
//! Handles baseline files with all components in one scan, which is what
//! cameras write. Anything else is reported as `None` and encoded normally.

use std::hash::{DefaultHasher, Hash, Hasher};

use image::metadata::Orientation;

use crate::{
    edit::{EditOp, Pose},
    metadata::{self, Carried},
};

/// Natural index of each value in the zigzag order of the file.
const ZIGZAG: [u8; 64] = [
    0, 1, 8, 16, 9, 2, 3, 10, 17, 24, 32, 25, 18, 11, 4, 5, 12, 19, 26, 33, 40, 48, 41, 34, 27, 20,
    13, 6, 7, 14, 21, 28, 35, 42, 49, 56, 57, 50, 43, 36, 29, 22, 15, 23, 30, 37, 44, 51, 58, 59,
    52, 45, 38, 31, 39, 46, 53, 60, 61, 54, 47, 55, 62, 63,
];

type Block = [i16; 64];

/// What the viewer needs to know about a JPEG to offer a lossless save.
#[derive(Clone, Debug)]
pub struct Source {
    size: (u32, u32),
    /// Pixels per minimum coded unit.
    unit: (u32, u32),
    orientation: Orientation,
    fingerprint: u64,
}

fn fingerprint(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    bytes.hash(&mut hasher);
    hasher.finish()
}

impl Source {
    pub fn inspect(bytes: &[u8], orientation: Orientation) -> Option<Self> {
        let header = Header::parse(bytes)?;
        Some(Self {
            size: header.size,
            unit: header.unit(),
            orientation,
            fingerprint: fingerprint(bytes),
        })
    }

    /// `pose` is relative to the upright picture; the file may store it turned.
    fn stored(&self, pose: Pose) -> Option<Pose> {
        use EditOp::{Crop, FlipHorizontal, FlipVertical, RotateCcw, RotateCw};
        let upright: &[EditOp] = match self.orientation {
            Orientation::NoTransforms => &[],
            Orientation::FlipHorizontal => &[FlipHorizontal],
            Orientation::FlipVertical => &[FlipVertical],
            Orientation::Rotate90 => &[RotateCw],
            Orientation::Rotate180 => &[RotateCw, RotateCw],
            Orientation::Rotate270 => &[RotateCcw],
            Orientation::Rotate90FlipH => &[RotateCw, FlipHorizontal],
            Orientation::Rotate270FlipH => &[RotateCcw, FlipHorizontal],
        };
        let mirror = pose.mirrored.then_some(FlipHorizontal);
        let turns = std::iter::repeat_n(RotateCw, usize::from(pose.turns));
        let mut stored = Pose::new(self.size, 0);
        for op in upright
            .iter()
            .copied()
            .chain([Crop(pose.rect)])
            .chain(mirror)
            .chain(turns)
        {
            stored = stored.then(op).ok()?;
        }
        Some(stored)
    }

    /// Whether `pose` can be saved without encoding the pixels again.
    pub fn allows(&self, pose: Pose) -> bool {
        self.stored(pose)
            .is_some_and(|pose| Plan::new(pose, self.unit).is_some())
    }

    /// The edited file, or `None` when it cannot be made this way after all,
    /// for example because the file on disk has changed.
    pub fn transform(
        &self,
        bytes: &[u8],
        pose: Pose,
        carried: &Carried,
        details: bool,
    ) -> Option<Vec<u8>> {
        if fingerprint(bytes) != self.fingerprint {
            return None;
        }
        let stored = self.stored(pose)?;
        let plan = Plan::new(stored, self.unit)?;
        let cropped = metadata::crops(stored.rect, self.size);
        let mut picture = Header::parse(bytes)?;
        let blocks = picture.decode(bytes)?;
        picture.write(bytes, &blocks, &plan, carried, details, cropped)
    }
}

/// A pose in terms of whole units.
struct Plan {
    pose: Pose,
    /// Whether the picture runs backwards along each axis of the source.
    reversed: (bool, bool),
    swapped: bool,
}

impl Plan {
    fn new(pose: Pose, unit: (u32, u32)) -> Option<Self> {
        let turns = pose.turns % 4;
        let reversed = (
            matches!(turns, 2 | 3) != pose.mirrored,
            matches!(turns, 1 | 2),
        );
        let rect = pose.rect;
        let aligned = rect.x.is_multiple_of(unit.0)
            && rect.y.is_multiple_of(unit.1)
            // A partial unit is only allowed at the right and bottom.
            && (!reversed.0 || rect.w.is_multiple_of(unit.0))
            && (!reversed.1 || rect.h.is_multiple_of(unit.1));
        aligned.then_some(Self {
            pose,
            reversed,
            swapped: turns % 2 == 1,
        })
    }
}

#[derive(Clone)]
struct Component {
    id: u8,
    /// Blocks per unit.
    sampling: (usize, usize),
    quantization: u8,
    dc: usize,
    ac: usize,
}

struct Header {
    /// 0xC0 or 0xC1.
    frame: u8,
    size: (u32, u32),
    components: Vec<Component>,
    /// In file order, still zigzag.
    quantization: [Option<[u16; 64]>; 4],
    huffman: [[Option<Decoder>; 4]; 2],
    restart: usize,
    /// Offsets of the application and comment segments, marker included.
    segments: Vec<(usize, usize)>,
    scan: usize,
}

fn be16(bytes: &[u8], at: usize) -> Option<usize> {
    Some(usize::from(u16::from_be_bytes(
        bytes.get(at..at + 2)?.try_into().ok()?,
    )))
}

impl Header {
    /// Reads everything up to the picture data; `None` for unsupported kinds.
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.get(..2) != Some(&[0xFF, 0xD8]) {
            return None;
        }
        let mut header = Self {
            frame: 0,
            size: (0, 0),
            components: Vec::new(),
            quantization: [None; 4],
            huffman: Default::default(),
            restart: 0,
            segments: Vec::new(),
            scan: 0,
        };
        let mut at = 2;
        loop {
            if *bytes.get(at)? != 0xFF {
                return None;
            }
            // Any number of fill bytes may come before a marker.
            while bytes.get(at + 1) == Some(&0xFF) {
                at += 1;
            }
            let marker = *bytes.get(at + 1)?;
            let length = be16(bytes, at + 2)?;
            let end = at + 2 + length;
            let body = bytes.get(at + 4..end)?;
            match marker {
                0xC0 | 0xC1 => {
                    if !header.components.is_empty() {
                        return None;
                    }
                    header.frame = marker;
                    header.read_frame(body)?;
                }
                0xDB => header.read_quantization(body)?,
                0xC4 => header.read_huffman(body)?,
                0xDD => header.restart = be16(body, 0)?,
                0xE0..=0xEF | 0xFE => header.segments.push((at, end)),
                0xDA => {
                    header.read_scan(body)?;
                    header.scan = end;
                    return Some(header);
                }
                _ => return None,
            }
            at = end;
        }
    }

    fn read_frame(&mut self, body: &[u8]) -> Option<()> {
        let (height, width) = (be16(body, 1)?, be16(body, 3)?);
        let count = usize::from(*body.get(5)?);
        if body[0] != 8 || width == 0 || height == 0 || !matches!(count, 1 | 3 | 4) {
            return None;
        }
        self.size = (width as u32, height as u32);
        for part in body.get(6..6 + count * 3)?.as_chunks::<3>().0 {
            let sampling = (usize::from(part[1] >> 4), usize::from(part[1] & 15));
            if !(1..=4).contains(&sampling.0) || !(1..=4).contains(&sampling.1) || part[2] > 3 {
                return None;
            }
            self.components.push(Component {
                id: part[0],
                // A lone component is stored block by block whatever it says.
                sampling: if count == 1 { (1, 1) } else { sampling },
                quantization: part[2],
                dc: 0,
                ac: 0,
            });
        }
        Some(())
    }

    fn read_quantization(&mut self, mut body: &[u8]) -> Option<()> {
        while let Some((&kind, rest)) = body.split_first() {
            let wide = kind >> 4 != 0;
            let size = if wide { 128 } else { 64 };
            let raw = rest.get(..size)?;
            *self.quantization.get_mut(usize::from(kind & 15))? = Some(std::array::from_fn(|i| {
                if wide {
                    u16::from_be_bytes([raw[i * 2], raw[i * 2 + 1]])
                } else {
                    u16::from(raw[i])
                }
            }));
            body = &rest[size..];
        }
        Some(())
    }

    fn read_huffman(&mut self, mut body: &[u8]) -> Option<()> {
        while let Some((&kind, rest)) = body.split_first() {
            let counts: [u8; 16] = rest.get(..16)?.try_into().ok()?;
            let total = counts
                .iter()
                .map(|count| usize::from(*count))
                .sum::<usize>();
            let symbols = rest.get(16..16 + total)?;
            *self
                .huffman
                .get_mut(usize::from(kind >> 4))?
                .get_mut(usize::from(kind & 15))? = Some(Decoder::new(&counts, symbols)?);
            body = &rest[16 + total..];
        }
        Some(())
    }

    fn read_scan(&mut self, body: &[u8]) -> Option<()> {
        let count = usize::from(*body.first()?);
        if count == 0 || count != self.components.len() || body.len() < 4 + count * 2 {
            return None;
        }
        for (part, component) in body[1..]
            .as_chunks::<2>()
            .0
            .iter()
            .zip(&mut self.components)
        {
            if part[0] != component.id {
                return None;
            }
            component.dc = usize::from(part[1] >> 4);
            component.ac = usize::from(part[1] & 15);
            self.huffman[0].get(component.dc)?.as_ref()?;
            self.huffman[1].get(component.ac)?.as_ref()?;
            self.quantization[usize::from(component.quantization)]?;
        }
        (body[1 + count * 2..4 + count * 2] == [0, 63, 0]).then_some(())
    }

    fn largest_sampling(&self) -> (usize, usize) {
        self.components.iter().fold((1, 1), |(h, v), component| {
            (h.max(component.sampling.0), v.max(component.sampling.1))
        })
    }

    fn unit(&self) -> (u32, u32) {
        let (h, v) = self.largest_sampling();
        (h as u32 * 8, v as u32 * 8)
    }

    /// How many units cover a picture of `size`.
    fn units(size: (u32, u32), unit: (u32, u32)) -> (usize, usize) {
        (
            size.0.div_ceil(unit.0) as usize,
            size.1.div_ceil(unit.1) as usize,
        )
    }

    /// The quantized values of each component, row by row.
    fn decode(&self, bytes: &[u8]) -> Option<Vec<Vec<Block>>> {
        let (across, down) = Self::units(self.size, self.unit());
        let mut planes: Vec<Vec<Block>> = self
            .components
            .iter()
            .map(|part| vec![[0; 64]; across * part.sampling.0 * down * part.sampling.1])
            .collect();
        let mut bits = Bits::new(bytes.get(self.scan..)?);
        let mut previous = [0i32; 4];
        for unit in 0..across * down {
            if self.restart > 0 && unit > 0 && unit.is_multiple_of(self.restart) {
                bits.restart((unit / self.restart - 1) as u8 % 8)?;
                previous = [0; 4];
            }
            for (index, part) in self.components.iter().enumerate() {
                let dc = self.huffman[0][part.dc].as_ref()?;
                let ac = self.huffman[1][part.ac].as_ref()?;
                let (h, v) = part.sampling;
                for y in 0..v {
                    for x in 0..h {
                        let row = unit / across * v + y;
                        let column = unit % across * h + x;
                        let block = &mut planes[index][row * across * h + column];
                        let size = dc.next(&mut bits)?;
                        previous[index] = previous[index].checked_add(bits.value(size)?)?;
                        block[0] = i16::try_from(previous[index]).ok()?;
                        let mut at = 1;
                        while at < 64 {
                            let symbol = ac.next(&mut bits)?;
                            let (run, size) = (usize::from(symbol >> 4), symbol & 15);
                            match (run, size) {
                                (15, 0) => at += 16,
                                (_, 0) => break,
                                _ => {
                                    at += run;
                                    *block.get_mut(usize::from(*ZIGZAG.get(at)?))? =
                                        i16::try_from(bits.value(size)?).ok()?;
                                    at += 1;
                                }
                            }
                        }
                    }
                }
            }
        }
        // Another scan would mean more data than was read here.
        bits.at_end().then_some(planes)
    }

    fn write(
        &mut self,
        bytes: &[u8],
        planes: &[Vec<Block>],
        plan: &Plan,
        carried: &Carried,
        details: bool,
        cropped: bool,
    ) -> Option<Vec<u8>> {
        let size = plan.pose.dimensions();
        let unit = self.unit();
        let source_units = Self::units(self.size, unit);
        let target_unit = if plan.swapped { (unit.1, unit.0) } else { unit };
        let (across, down) = Self::units(size, target_unit);
        let origin = (plan.pose.rect.x / unit.0, plan.pose.rect.y / unit.1);
        let span = (plan.pose.rect.w / unit.0, plan.pose.rect.h / unit.1);

        // Calls `f(component, block)` in file order.
        let visit = |f: &mut dyn FnMut(usize, &Block) -> Option<()>| -> Option<()> {
            let mut moved = [0i16; 64];
            for unit in 0..across * down {
                for (index, part) in self.components.iter().enumerate() {
                    let (h, v) = part.sampling;
                    let (target_h, target_v) = if plan.swapped { (v, h) } else { (h, v) };
                    for y in 0..target_v {
                        for x in 0..target_h {
                            let column = unit % across * target_h + x;
                            let row = unit / across * target_v + y;
                            let (mut sx, mut sy) = if plan.swapped {
                                (row, column)
                            } else {
                                (column, row)
                            };
                            if plan.reversed.0 {
                                sx = (span.0 as usize * h).checked_sub(sx + 1)?;
                            }
                            if plan.reversed.1 {
                                sy = (span.1 as usize * v).checked_sub(sy + 1)?;
                            }
                            let at = (origin.1 as usize * v + sy) * source_units.0 * h
                                + origin.0 as usize * h
                                + sx;
                            let block = planes[index].get(at)?;
                            for (i, value) in block.iter().enumerate() {
                                let (u, w) = (i % 8, i / 8);
                                let odd = (plan.reversed.0 && u % 2 == 1)
                                    != (plan.reversed.1 && w % 2 == 1);
                                let target = if plan.swapped { u * 8 + w } else { i };
                                moved[target] = if odd { value.checked_neg()? } else { *value };
                            }
                            f(index, &moved)?;
                        }
                    }
                }
            }
            Some(())
        };

        // Brightness and colour get a table each, fitted to this picture.
        let mut counts = [[[0u32; 257]; 2]; 2];
        let mut previous = [0i16; 4];
        visit(&mut |index, block| {
            let table = usize::from(index > 0);
            symbols(block, &mut previous[index], &mut |kind, symbol, _, _| {
                counts[kind][table][usize::from(symbol)] += 1;
            })
        })?;
        let tables = usize::from(self.components.len() > 1) + 1;
        let encoders: Vec<Vec<Encoder>> = counts
            .iter()
            .map(|kind| kind[..tables].iter().map(Encoder::fitted).collect())
            .collect();

        let mut out = vec![0xFF, 0xD8];
        self.write_segments(bytes, &mut out, plan.swapped, carried, details, cropped);
        for (index, table) in self.quantization.iter().enumerate() {
            let Some(table) = table else { continue };
            let table: [u16; 64] = if plan.swapped {
                let mut natural = [0; 64];
                for (i, value) in table.iter().enumerate() {
                    natural[usize::from(ZIGZAG[i])] = *value;
                }
                std::array::from_fn(|i| {
                    let at = usize::from(ZIGZAG[i]);
                    natural[at % 8 * 8 + at / 8]
                })
            } else {
                *table
            };
            let wide = table.iter().any(|value| *value > 255);
            segment(&mut out, 0xDB, |out| {
                out.push(u8::from(wide) << 4 | index as u8);
                for value in table {
                    if wide {
                        out.extend(value.to_be_bytes());
                    } else {
                        out.push(value as u8);
                    }
                }
            });
        }
        segment(&mut out, self.frame, |out| {
            out.push(8);
            out.extend((size.1 as u16).to_be_bytes());
            out.extend((size.0 as u16).to_be_bytes());
            out.push(self.components.len() as u8);
            for part in &self.components {
                let (h, v) = if plan.swapped {
                    (part.sampling.1, part.sampling.0)
                } else {
                    part.sampling
                };
                out.extend([part.id, (h << 4 | v) as u8, part.quantization]);
            }
        });
        for (kind, encoders) in encoders.iter().enumerate() {
            for (index, encoder) in encoders.iter().enumerate() {
                segment(&mut out, 0xC4, |out| {
                    out.push((kind << 4 | index) as u8);
                    out.extend(encoder.counts);
                    out.extend(&encoder.symbols);
                });
            }
        }
        segment(&mut out, 0xDA, |out| {
            out.push(self.components.len() as u8);
            for (index, part) in self.components.iter().enumerate() {
                let table = u8::from(index > 0);
                out.extend([part.id, table << 4 | table]);
            }
            out.extend([0, 63, 0]);
        });
        let mut writer = Writer {
            out,
            pending: 0,
            used: 0,
        };
        let mut previous = [0i16; 4];
        visit(&mut |index, block| {
            let table = usize::from(index > 0);
            symbols(
                block,
                &mut previous[index],
                &mut |kind, symbol, value, size| {
                    let (code, length) = encoders[kind][table].codes[usize::from(symbol)];
                    writer.put(u32::from(code), u32::from(length));
                    writer.put(value, u32::from(size));
                },
            )
        })?;
        Some(writer.finish())
    }

    /// Copies the segments that still hold true, with the new metadata first.
    fn write_segments(
        &self,
        bytes: &[u8],
        out: &mut Vec<u8>,
        swapped: bool,
        carried: &Carried,
        details: bool,
        cropped: bool,
    ) {
        let mut fresh = Some(carried.jpeg_segments());
        for (start, end) in &self.segments {
            let (marker, body) = (bytes[start + 1], &bytes[start + 4..*end]);
            if marker == 0xE0 && body.starts_with(b"JFIF\0") && body.len() >= 14 {
                // JFIF must stay first. Its own thumbnail would be outdated.
                segment(out, marker, |out| {
                    out.extend(&body[..8]);
                    let (x, y) = (&body[8..10], &body[10..12]);
                    let (x, y) = if swapped { (y, x) } else { (x, y) };
                    out.extend(x);
                    out.extend(y);
                    out.extend([0, 0]);
                });
                continue;
            }
            out.extend(fresh.take().unwrap_or_default());
            let keep = match marker {
                // Needed to read the colours.
                0xEE => true,
                0xE2 => body.starts_with(b"ICC_PROFILE\0"),
                // Replaced, outdated, or possibly showing what was cropped.
                0xE0 | 0xE1 => false,
                0xED => details && !cropped,
                _ => details,
            };
            if keep {
                out.extend(&bytes[*start..*end]);
            }
        }
        out.extend(fresh.unwrap_or_default());
    }
}

fn segment(out: &mut Vec<u8>, marker: u8, body: impl FnOnce(&mut Vec<u8>)) {
    out.extend([0xFF, marker, 0, 0]);
    let start = out.len();
    body(out);
    let length = (out.len() - start + 2) as u16;
    out[start - 2..start].copy_from_slice(&length.to_be_bytes());
}

/// Splits a block into Huffman symbols: `f(kind, symbol, extra bits, how many)`
/// with kind 0 for the first value and 1 for the others.
fn symbols(block: &Block, previous: &mut i16, f: &mut dyn FnMut(usize, u8, u32, u8)) -> Option<()> {
    let split = |value: i32| {
        let size = (32 - value.unsigned_abs().leading_zeros()) as u8;
        // Negative values are stored as their one's complement.
        let bits = if value < 0 { value - 1 } else { value } as u32;
        (bits & ((1u32 << size) - 1), size)
    };
    let (bits, size) = split(i32::from(block[0]) - i32::from(*previous));
    *previous = block[0];
    if size > 15 {
        return None;
    }
    f(0, size, bits, size);
    let mut run = 0u8;
    for at in &ZIGZAG[1..] {
        let value = block[usize::from(*at)];
        if value == 0 {
            run += 1;
            continue;
        }
        while run > 15 {
            f(1, 0xF0, 0, 0);
            run -= 16;
        }
        let (bits, size) = split(i32::from(value));
        if size > 15 {
            return None;
        }
        f(1, run << 4 | size, bits, size);
        run = 0;
    }
    if run > 0 {
        f(1, 0, 0, 0);
    }
    Some(())
}

struct Decoder {
    /// Symbol and length for every 9-bit start; length 0 means longer.
    short: Vec<(u8, u8)>,
    /// First code, code count, and first symbol index for each length.
    lengths: [(u32, u32, usize); 17],
    symbols: Vec<u8>,
}

impl Decoder {
    fn new(counts: &[u8; 16], symbols: &[u8]) -> Option<Self> {
        let mut short = vec![(0, 0); 512];
        let mut lengths = [(0, 0, 0); 17];
        let (mut code, mut index) = (0u32, 0usize);
        for (length, count) in (1..=16usize).zip(counts) {
            let count = u32::from(*count);
            if code + count > 1 << length {
                return None;
            }
            lengths[length] = (code, count, index);
            if length <= 9 {
                for i in 0..count {
                    let start = ((code + i) << (9 - length)) as usize;
                    short[start..start + (1 << (9 - length))]
                        .fill((symbols[index + i as usize], length as u8));
                }
            }
            index += count as usize;
            code = (code + count) << 1;
        }
        Some(Self {
            short,
            lengths,
            symbols: symbols.to_vec(),
        })
    }

    fn next(&self, bits: &mut Bits) -> Option<u8> {
        let ahead = bits.peek16();
        let (symbol, length) = self.short[(ahead >> 7) as usize];
        if length > 0 {
            bits.skip(u32::from(length))?;
            return Some(symbol);
        }
        for length in 10..=16u32 {
            let (first, count, index) = self.lengths[length as usize];
            let code = ahead >> (16 - length);
            if code >= first && code - first < count {
                bits.skip(length)?;
                return self.symbols.get(index + (code - first) as usize).copied();
            }
        }
        None
    }
}

/// Reads the entropy-coded data, undoing its byte stuffing.
struct Bits<'a> {
    bytes: &'a [u8],
    at: usize,
    buffer: u64,
    filled: u32,
}

impl<'a> Bits<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            at: 0,
            buffer: 0,
            filled: 0,
        }
    }

    fn fill(&mut self) {
        while self.filled <= 48 {
            let Some(&byte) = self.bytes.get(self.at) else {
                return;
            };
            if byte == 0xFF {
                if self.bytes.get(self.at + 1) != Some(&0) {
                    // A marker: no more data in this part.
                    return;
                }
                self.at += 1;
            }
            self.at += 1;
            self.buffer = self.buffer << 8 | u64::from(byte);
            self.filled += 8;
        }
    }

    /// The next 16 bits, with zeros past the end.
    fn peek16(&mut self) -> u32 {
        if self.filled < 16 {
            self.fill();
        }
        let bits = if self.filled >= 16 {
            self.buffer >> (self.filled - 16)
        } else {
            self.buffer << (16 - self.filled)
        };
        (bits & 0xFFFF) as u32
    }

    fn skip(&mut self, count: u32) -> Option<()> {
        self.filled = self.filled.checked_sub(count)?;
        Some(())
    }

    /// A signed number stored in `size` bits.
    fn value(&mut self, size: u8) -> Option<i32> {
        if size == 0 {
            return Some(0);
        }
        if size > 15 {
            return None;
        }
        let bits = (self.peek16() >> (16 - u32::from(size))) as i32;
        self.skip(u32::from(size))?;
        let half = 1 << (size - 1);
        Some(if bits < half {
            bits - 2 * half + 1
        } else {
            bits
        })
    }

    fn restart(&mut self, number: u8) -> Option<()> {
        self.align()?;
        while self.bytes.get(self.at + 1) == Some(&0xFF) {
            self.at += 1;
        }
        if self.bytes.get(self.at..self.at + 2)? != [0xFF, 0xD0 + number] {
            return None;
        }
        self.at += 2;
        Some(())
    }

    /// Drops the padding; more than that left over means the data is off.
    fn align(&mut self) -> Option<()> {
        self.fill();
        if self.filled >= 8 {
            return None;
        }
        (self.buffer, self.filled) = (0, 0);
        Some(())
    }

    fn at_end(mut self) -> bool {
        self.align().is_some()
            && self.bytes[self.at..]
                .iter()
                .position(|byte| *byte != 0xFF)
                .is_some_and(|skip| skip > 0 && self.bytes[self.at + skip] == 0xD9)
    }
}

struct Encoder {
    counts: [u8; 16],
    symbols: Vec<u8>,
    codes: [(u16, u8); 256],
}

impl Encoder {
    /// The shortest code for these symbol counts, at most 16 bits long, by the
    /// procedure in annex K.2 of the JPEG standard.
    fn fitted(counts: &[u32; 257]) -> Self {
        let mut weight = *counts;
        // Keeps the code of all ones unused, as the format demands.
        weight[256] = 1;
        let mut length = [0usize; 257];
        let mut other = [None::<usize>; 257];
        loop {
            let least = |skip: Option<usize>, weight: &[u32; 257]| {
                (0..257)
                    .rev()
                    .filter(|i| weight[*i] > 0 && Some(*i) != skip)
                    .min_by_key(|i| weight[*i])
            };
            let first = least(None, &weight).expect("the reserved symbol is there");
            let Some(second) = least(Some(first), &weight) else {
                break;
            };
            weight[first] += weight[second];
            weight[second] = 0;
            let mut at = first;
            loop {
                length[at] += 1;
                match other[at] {
                    Some(next) => at = next,
                    None => break,
                }
            }
            other[at] = Some(second);
            let mut at = second;
            loop {
                length[at] += 1;
                match other[at] {
                    Some(next) => at = next,
                    None => break,
                }
            }
        }
        let mut per_length = [0u32; 258];
        for length in length.iter().filter(|length| **length > 0) {
            per_length[*length] += 1;
        }
        for long in (17..258).rev() {
            while per_length[long] > 0 {
                let mut shorter = long - 2;
                while per_length[shorter] == 0 {
                    shorter -= 1;
                }
                per_length[long] -= 2;
                per_length[long - 1] += 1;
                per_length[shorter + 1] += 2;
                per_length[shorter] -= 1;
            }
        }
        let longest = (1..=16).rev().find(|i| per_length[*i] > 0).unwrap_or(1);
        per_length[longest] -= 1;

        let mut symbols: Vec<u8> = (0..=255u8)
            .filter(|symbol| length[usize::from(*symbol)] > 0)
            .collect();
        symbols.sort_by_key(|symbol| length[usize::from(*symbol)]);
        let mut codes = [(0, 0); 256];
        let (mut code, mut index) = (0u32, 0);
        for (bits, count) in per_length.iter().enumerate().take(17).skip(1) {
            for _ in 0..*count {
                codes[usize::from(symbols[index])] = (code as u16, bits as u8);
                code += 1;
                index += 1;
            }
            code <<= 1;
        }
        Self {
            counts: std::array::from_fn(|i| per_length[i + 1] as u8),
            symbols,
            codes,
        }
    }
}

struct Writer {
    out: Vec<u8>,
    pending: u64,
    used: u32,
}

impl Writer {
    fn put(&mut self, bits: u32, count: u32) {
        self.pending = self.pending << count | u64::from(bits);
        self.used += count;
        while self.used >= 8 {
            let byte = (self.pending >> (self.used - 8)) as u8;
            self.out.push(byte);
            if byte == 0xFF {
                self.out.push(0);
            }
            self.used -= 8;
        }
    }

    fn finish(mut self) -> Vec<u8> {
        if self.used > 0 {
            let padding = 8 - self.used;
            self.put((1 << padding) - 1, padding);
        }
        self.out.extend([0xFF, 0xD9]);
        self.out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use EditOp::{Crop, FlipHorizontal, FlipVertical, RotateCcw, RotateCw};

    // 40 x 24 pixels in units of 16 x 16, with restart markers.
    const SUBSAMPLED: &[u8] = include_bytes!("../tests/fixtures/jpeg/subsampled.jpg");
    const PROGRESSIVE: &[u8] = include_bytes!("../tests/fixtures/jpeg/progressive.jpg");

    fn pose(size: (u32, u32), ops: &[EditOp]) -> Pose {
        ops.iter().fold(Pose::new(size, 0), |pose, op| {
            pose.then(*op).expect("a valid edit")
        })
    }

    fn area(x: u32, y: u32, w: u32, h: u32) -> EditOp {
        Crop(crate::edit::PixelRect { x, y, w, h })
    }

    fn apply(bytes: &[u8], ops: &[EditOp]) -> Option<Vec<u8>> {
        let source = Source::inspect(bytes, Orientation::NoTransforms)?;
        let pose = pose(source.size, ops);
        let result = source.transform(bytes, pose, &Carried::default(), true);
        assert_eq!(result.is_some(), source.allows(pose));
        result
    }

    fn planes(bytes: &[u8]) -> Vec<Vec<Block>> {
        Header::parse(bytes).unwrap().decode(bytes).unwrap()
    }

    #[test]
    fn turning_back_restores_every_stored_value() {
        // Whole units only, so that every direction works.
        let whole = apply(SUBSAMPLED, &[area(0, 0, 32, 16)]).unwrap();
        let before = planes(&whole);
        for (there, back) in [
            (vec![RotateCw], vec![RotateCcw]),
            (vec![FlipHorizontal], vec![FlipHorizontal]),
            (vec![FlipVertical], vec![FlipVertical]),
            (vec![RotateCw, RotateCw], vec![RotateCw, RotateCw]),
            (
                vec![RotateCw, FlipHorizontal],
                vec![RotateCw, FlipHorizontal],
            ),
        ] {
            let turned = apply(&whole, &there).unwrap();
            assert_ne!(planes(&turned), before);
            assert_eq!(planes(&apply(&turned, &back).unwrap()), before);
        }
    }

    #[test]
    fn the_result_shows_the_edited_picture() {
        let original = image::load_from_memory(SUBSAMPLED).unwrap().to_rgba8();
        let original = std::sync::Arc::new(original);
        for ops in [
            vec![],
            vec![area(16, 0, 24, 24)],
            vec![area(0, 0, 40, 16), RotateCw],
            vec![area(16, 0, 16, 24), FlipHorizontal],
            vec![area(0, 0, 32, 24), RotateCcw],
        ] {
            let file = apply(SUBSAMPLED, &ops).unwrap();
            let shown = image::load_from_memory(&file).unwrap().to_rgba8();
            let expected = pose((40, 24), &ops).bake(&original);
            assert_eq!(shown.dimensions(), expected.dimensions());
            // Colour is smoothed across blocks, so a crop differs at its edges.
            let total: u64 = shown
                .iter()
                .zip(expected.iter())
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum();
            assert!(total / (shown.len() as u64) < 4, "{ops:?}");
        }
    }

    #[test]
    fn refuses_what_would_need_new_pixels() {
        // The partial units at the right and bottom may not move to the start.
        for ops in [
            vec![FlipHorizontal],
            vec![FlipVertical],
            vec![RotateCw],
            vec![RotateCcw],
            vec![area(8, 0, 32, 24)],
        ] {
            assert!(apply(SUBSAMPLED, &ops).is_none(), "{ops:?}");
        }
        assert!(Source::inspect(PROGRESSIVE, Orientation::NoTransforms).is_none());
        assert!(Source::inspect(b"no picture", Orientation::NoTransforms).is_none());
    }

    #[test]
    fn a_changed_or_damaged_file_is_refused() {
        let source = Source::inspect(SUBSAMPLED, Orientation::NoTransforms).unwrap();
        let same = pose((40, 24), &[]);
        let mut changed = SUBSAMPLED.to_vec();
        *changed.last_mut().unwrap() ^= 1;
        assert!(
            source
                .transform(&changed, same, &Carried::default(), true)
                .is_none()
        );
        // Any broken input ends in a refusal or a file, never in a panic.
        for cut in 0..SUBSAMPLED.len() {
            if let Some(header) = Header::parse(&SUBSAMPLED[..cut]) {
                assert!(header.decode(&SUBSAMPLED[..cut]).is_none());
            }
        }
        for at in 0..SUBSAMPLED.len() {
            for flip in [0x01, 0x80, 0xFF] {
                let mut broken = SUBSAMPLED.to_vec();
                broken[at] ^= flip;
                let Some(source) = Source::inspect(&broken, Orientation::NoTransforms) else {
                    continue;
                };
                // The viewer never gets this far with a picture it cannot hold.
                if source.size.0.max(source.size.1) < 2000 {
                    let same = pose(source.size, &[]);
                    let _ = source.transform(&broken, same, &Carried::default(), true);
                }
            }
        }
    }

    #[test]
    fn a_picture_stored_sideways_is_matched_to_what_was_shown() {
        // Shown upright this is 24 x 40; its left edge is the stored bottom.
        let source = Source::inspect(SUBSAMPLED, Orientation::Rotate90).unwrap();
        assert!(!source.allows(pose((24, 40), &[])));
        assert!(source.allows(pose((24, 40), &[RotateCcw])));
        assert_eq!(
            source.stored(pose((24, 40), &[RotateCcw])),
            Some(pose((40, 24), &[]))
        );
    }
}
