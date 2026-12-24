//! What a file says about its picture: colour profile, EXIF, and XMP.
//!
//! Pixels stay in the colours of the file. They become sRGB only where they
//! leave it: on screen, on the clipboard, in a collage, and in formats that
//! cannot hold a profile. Saved files get the metadata back, corrected for the
//! edit: the orientation is already applied, and embedded previews go, because
//! they would still show what was cropped away.

use std::{fmt, sync::Arc};

use image::{ImageDecoder, RgbaImage, metadata::Orientation};
use moxcms::{ColorProfile, DataColorSpace, Layout, Transform8BitExecutor, TransformOptions};

use crate::{edit::PixelRect, export::ExportFormat, jpeg, parallel};

const EXIF_PREFIX: &[u8] = b"Exif\0\0";
const JPEG_XMP: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const PNG_XMP: &[u8] = b"XML:com.adobe.xmp\0\0\0\0\0";
/// The payload limit of one JPEG segment.
const JPEG_SEGMENT: usize = 65_533;

#[derive(Default)]
pub struct Metadata {
    /// Only RGB profiles: saved pixels are always RGB.
    icc: Option<Vec<u8>>,
    exif: Option<Vec<u8>>,
    xmp: Option<Vec<u8>>,
    /// Absent when the pixels already are sRGB.
    to_srgb: Option<Arc<Transform8BitExecutor>>,
    /// Set when the file could be turned without decoding its pixels.
    pub jpeg: Option<jpeg::Source>,
}

impl fmt::Debug for Metadata {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Metadata")
            .field("icc", &self.icc.as_ref().map(Vec::len))
            .field("exif", &self.exif.as_ref().map(Vec::len))
            .field("xmp", &self.xmp.as_ref().map(Vec::len))
            .field("converts", &self.to_srgb.is_some())
            .field("jpeg", &self.jpeg)
            .finish()
    }
}

/// What to write into a saved file.
#[derive(Default)]
pub struct Carried {
    pub icc: Option<Vec<u8>>,
    /// Without the `Exif\0\0` that JPEG puts in front.
    pub exif: Option<Vec<u8>>,
    pub xmp: Option<Vec<u8>>,
}

impl Metadata {
    /// Reads everything a decoder offers. Broken metadata never keeps a picture
    /// from opening.
    pub fn read(decoder: &mut impl ImageDecoder, encoded: &[u8], orientation: Orientation) -> Self {
        Self {
            jpeg: jpeg::Source::inspect(encoded, orientation),
            ..Self::new(
                decoder.icc_profile().ok().flatten(),
                decoder.exif_metadata().ok().flatten(),
                decoder.xmp_metadata().ok().flatten(),
            )
        }
    }

    pub fn new(icc: Option<Vec<u8>>, exif: Option<Vec<u8>>, xmp: Option<Vec<u8>>) -> Self {
        let profile = icc
            .as_deref()
            .and_then(|bytes| ColorProfile::new_from_slice(bytes).ok())
            .filter(|profile| profile.color_space == DataColorSpace::Rgb);
        Self {
            to_srgb: profile.as_ref().and_then(srgb_transform),
            icc: icc.filter(|_| profile.is_some()),
            exif,
            xmp,
            jpeg: None,
        }
    }

    /// Converts tightly packed RGBA pixels in place.
    pub fn convert(&self, rgba: &mut [u8]) {
        let Some(transform) = &self.to_srgb else {
            return;
        };
        parallel::chunks(rgba, 256 * 1024, |_, chunk| {
            let source = chunk.to_vec();
            transform
                .transform(&source, chunk)
                .expect("both sides hold the same whole pixels");
        });
    }

    /// The picture in sRGB, borrowed as it is when that changes nothing.
    pub fn srgb<'a>(&self, image: &'a RgbaImage) -> std::borrow::Cow<'a, RgbaImage> {
        if self.to_srgb.is_none() {
            return std::borrow::Cow::Borrowed(image);
        }
        let mut image = image.clone();
        self.convert(&mut image);
        std::borrow::Cow::Owned(image)
    }

    /// Whether there is anything beyond the colour profile to keep or remove.
    pub fn has_details(&self) -> bool {
        self.exif.is_some() || self.xmp.is_some()
    }

    /// The metadata for a file of `size` pixels. `details` keeps EXIF and XMP;
    /// the profile always stays, because the colours are wrong without it.
    pub fn carried(&self, format: ExportFormat, details: bool, size: (u32, u32)) -> Carried {
        if !holds_metadata(format) {
            return Carried::default();
        }
        Carried {
            icc: self.icc.clone(),
            exif: self
                .exif
                .as_deref()
                .filter(|_| details)
                .and_then(|exif| clean_exif(exif, size)),
            xmp: self.xmp.as_deref().filter(|_| details).map(clean_xmp),
        }
    }
}

/// Formats that can carry a profile and the rest.
pub fn holds_metadata(format: ExportFormat) -> bool {
    matches!(
        format,
        ExportFormat::Png | ExportFormat::Jpeg | ExportFormat::Webp
    )
}

fn srgb_transform(profile: &ColorProfile) -> Option<Arc<Transform8BitExecutor>> {
    let transform = profile
        .create_transform_8bit(
            Layout::Rgba,
            &ColorProfile::new_srgb(),
            Layout::Rgba,
            TransformOptions::default(),
        )
        .ok()?;
    // Most files name some variant of sRGB: skip those that change nothing
    // anyone could see.
    let levels = [0u8, 32, 64, 96, 128, 160, 192, 224, 255];
    let mut probe = Vec::with_capacity(levels.len().pow(3) * 4);
    for r in levels {
        for g in levels {
            for b in levels {
                probe.extend([r, g, b, 255]);
            }
        }
    }
    let mut converted = vec![0; probe.len()];
    transform.transform(&probe, &mut converted).ok()?;
    probe
        .iter()
        .zip(&converted)
        .any(|(before, after)| before.abs_diff(*after) > 2)
        .then_some(transform)
}

/// Integer access to a TIFF structure in either byte order.
struct Tiff<'a> {
    bytes: &'a mut [u8],
    big: bool,
}

impl Tiff<'_> {
    fn u16(&self, at: usize) -> Option<u16> {
        let raw = self.bytes.get(at..at.checked_add(2)?)?.try_into().ok()?;
        Some(if self.big {
            u16::from_be_bytes(raw)
        } else {
            u16::from_le_bytes(raw)
        })
    }

    fn u32(&self, at: usize) -> Option<u32> {
        let raw = self.bytes.get(at..at.checked_add(4)?)?.try_into().ok()?;
        Some(if self.big {
            u32::from_be_bytes(raw)
        } else {
            u32::from_le_bytes(raw)
        })
    }

    /// Stores `value` in the entry at `entry` if it holds one SHORT or LONG.
    fn set(&mut self, entry: usize, value: u32) {
        let (kind, count) = (self.u16(entry + 2), self.u32(entry + 4));
        let at = entry + 8;
        match (kind, count) {
            (Some(3), Some(1)) => {
                let value = value.min(u32::from(u16::MAX)) as u16;
                let raw = if self.big {
                    value.to_be_bytes()
                } else {
                    value.to_le_bytes()
                };
                self.bytes[at..at + 2].copy_from_slice(&raw);
            }
            (Some(4), Some(1)) => {
                let raw = if self.big {
                    value.to_be_bytes()
                } else {
                    value.to_le_bytes()
                };
                self.bytes[at..at + 4].copy_from_slice(&raw);
            }
            _ => {}
        }
    }

    /// The offsets of the 12-byte entries of a directory and of the pointer to
    /// the next one.
    fn directory(&self, at: usize) -> Option<(Vec<usize>, usize)> {
        let count = usize::from(self.u16(at)?);
        let end = at.checked_add(2 + count * 12)?;
        (end <= self.bytes.len()).then(|| ((0..count).map(|i| at + 2 + i * 12).collect(), end))
    }
}

/// EXIF for the edited picture: upright, with its real size, and without the
/// embedded thumbnail. `None` when it is not EXIF at all.
fn clean_exif(exif: &[u8], (width, height): (u32, u32)) -> Option<Vec<u8>> {
    let mut bytes = exif.strip_prefix(EXIF_PREFIX).unwrap_or(exif).to_vec();
    let big = match bytes.get(..4)? {
        [b'I', b'I', 42, 0] => false,
        [b'M', b'M', 0, 42] => true,
        _ => return None,
    };
    let mut keep = bytes.len();
    let mut tiff = Tiff {
        bytes: &mut bytes,
        big,
    };
    let (entries, next) = tiff.directory(tiff.u32(4)? as usize)?;
    let mut details = None;
    for entry in entries {
        match tiff.u16(entry)? {
            0x0100 => tiff.set(entry, width),
            0x0101 => tiff.set(entry, height),
            0x0112 => tiff.set(entry, 1),
            0x8769 => details = tiff.u32(entry + 8),
            _ => {}
        }
    }
    if let Some((entries, _)) = details.and_then(|at| tiff.directory(at as usize)) {
        for entry in entries {
            match tiff.u16(entry)? {
                0xA002 => tiff.set(entry, width),
                0xA003 => tiff.set(entry, height),
                _ => {}
            }
        }
    }
    // The second directory describes the thumbnail.
    if let Some(at) = tiff.u32(next).filter(|at| *at != 0) {
        if let Some((entries, _)) = tiff.directory(at as usize) {
            let value = |tag| {
                let entry = entries
                    .iter()
                    .find(|entry| tiff.u16(**entry) == Some(tag))?;
                tiff.u32(entry + 8)
            };
            let (start, length) = match (value(0x0201), value(0x0202)) {
                (Some(start), Some(length)) => (start, length),
                _ => (value(0x0111).unwrap_or(0), value(0x0117).unwrap_or(0)),
            };
            let start = (start as usize).min(tiff.bytes.len());
            let end = (start + length as usize).min(tiff.bytes.len());
            tiff.bytes[start..end].fill(0);
            if end == keep {
                keep = start;
            }
        }
        tiff.bytes[next..next + 4].fill(0);
    }
    bytes.truncate(keep);
    Some(bytes)
}

/// XMP can repeat the orientation and carry previews of its own.
fn clean_xmp(xmp: &[u8]) -> Vec<u8> {
    let mut text = String::from_utf8_lossy(xmp).into_owned();
    for (before, after) in [
        ("tiff:Orientation=\"", "\""),
        ("tiff:Orientation='", "'"),
        ("<tiff:Orientation>", "<"),
    ] {
        if let Some(start) = text.find(before).map(|at| at + before.len())
            && let Some(length) = text[start..].find(after)
        {
            text.replace_range(start..start + length, "1");
        }
    }
    let (open, close) = ("<xmp:Thumbnails>", "</xmp:Thumbnails>");
    if let (Some(start), Some(end)) = (text.find(open), text.find(close))
        && start < end
    {
        text.replace_range(start..end + close.len(), "");
    }
    text.into_bytes()
}

impl Carried {
    /// The EXIF and XMP segments of a JPEG, ready to be inserted after its
    /// start. A block too large for one segment is left out.
    pub fn jpeg_segments(&self) -> Vec<u8> {
        let mut out = Vec::new();
        for (prefix, body) in [(EXIF_PREFIX, &self.exif), (JPEG_XMP, &self.xmp)] {
            let Some(body) = body else { continue };
            let length = prefix.len() + body.len();
            if length <= JPEG_SEGMENT {
                out.extend([0xFF, 0xE1]);
                out.extend((length as u16 + 2).to_be_bytes());
                out.extend_from_slice(prefix);
                out.extend_from_slice(body);
            }
        }
        out
    }

    /// Adds the XMP, which the encoders cannot write, to a finished file.
    pub fn add_xmp(&self, file: Vec<u8>, format: ExportFormat, size: (u32, u32)) -> Vec<u8> {
        let Some(xmp) = &self.xmp else { return file };
        match format {
            ExportFormat::Jpeg => {
                let only_xmp = Carried {
                    xmp: Some(xmp.clone()),
                    ..Self::default()
                };
                insert(file, 2, &only_xmp.jpeg_segments())
            }
            ExportFormat::Png => {
                let mut chunk = (PNG_XMP.len() as u32 + xmp.len() as u32)
                    .to_be_bytes()
                    .to_vec();
                chunk.extend_from_slice(b"iTXt");
                chunk.extend_from_slice(PNG_XMP);
                chunk.extend_from_slice(xmp);
                let checksum = crc32(&chunk[4..]);
                chunk.extend(checksum.to_be_bytes());
                // Right after the 8-byte signature and the 25-byte header.
                insert(file, 33, &chunk)
            }
            ExportFormat::Webp => webp_with_xmp(file, xmp, size),
            ExportFormat::Bmp | ExportFormat::Gif => file,
        }
    }
}

fn insert(mut file: Vec<u8>, at: usize, bytes: &[u8]) -> Vec<u8> {
    file.splice(at..at, bytes.iter().copied());
    file
}

fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0u32, |mut crc, byte| {
        crc ^= u32::from(*byte);
        for _ in 0..8 {
            crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg());
        }
        crc
    })
}

fn webp_with_xmp(mut file: Vec<u8>, xmp: &[u8], (width, height): (u32, u32)) -> Vec<u8> {
    const XMP_FLAG: u8 = 0x04;
    if file.get(12..16) == Some(b"VP8X") {
        file[20] |= XMP_FLAG;
    } else {
        // The simple layout has no room for metadata: add the extended header.
        const ALPHA_FLAG: u8 = 0x10;
        let mut header = b"VP8X\x0A\0\0\0".to_vec();
        header.extend([XMP_FLAG | ALPHA_FLAG, 0, 0, 0]);
        header.extend(&(width - 1).to_le_bytes()[..3]);
        header.extend(&(height - 1).to_le_bytes()[..3]);
        file = insert(file, 12, &header);
    }
    file.extend_from_slice(b"XMP ");
    file.extend((xmp.len() as u32).to_le_bytes());
    file.extend_from_slice(xmp);
    if !xmp.len().is_multiple_of(2) {
        file.push(0);
    }
    let size = file.len() as u32 - 8;
    file[4..8].copy_from_slice(&size.to_le_bytes());
    file
}

/// Whether `rect` leaves out part of a picture of `size`.
pub fn crops(rect: PixelRect, size: (u32, u32)) -> bool {
    (rect.w, rect.h) != size
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::encode_to;
    use image::{ImageDecoder, ImageReader};
    use std::io::Cursor;

    /// Orientation 6, a pixel size, and a thumbnail that must not survive.
    fn exif() -> Vec<u8> {
        let mut out = b"II*\0\x08\0\0\0".to_vec();
        let entry = |out: &mut Vec<u8>, tag: u16, kind: u16, value: u32| {
            out.extend(tag.to_le_bytes());
            out.extend(kind.to_le_bytes());
            out.extend(1u32.to_le_bytes());
            out.extend(value.to_le_bytes());
        };
        out.extend(2u16.to_le_bytes());
        entry(&mut out, 0x0112, 3, 6);
        entry(&mut out, 0x8769, 4, 38);
        out.extend(68u32.to_le_bytes());
        assert_eq!(out.len(), 38);
        out.extend(2u16.to_le_bytes());
        entry(&mut out, 0xA002, 4, 9999);
        entry(&mut out, 0xA003, 4, 8888);
        out.extend(0u32.to_le_bytes());
        assert_eq!(out.len(), 68);
        out.extend(2u16.to_le_bytes());
        entry(&mut out, 0x0201, 4, 98);
        entry(&mut out, 0x0202, 4, 9);
        out.extend(0u32.to_le_bytes());
        out.extend_from_slice(b"THUMBNAIL");
        out
    }

    const XMP: &[u8] = br#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><a tiff:Orientation="6" dc:title="Cat"><xmp:Thumbnails>THUMBNAIL</xmp:Thumbnails></a></x:xmpmeta>"#;

    fn full(profile: &ColorProfile) -> Metadata {
        Metadata {
            icc: Some(profile.encode().unwrap()),
            to_srgb: srgb_transform(profile),
            exif: Some(exif()),
            xmp: Some(XMP.to_vec()),
            jpeg: None,
        }
    }

    fn picture() -> RgbaImage {
        RgbaImage::from_fn(5, 3, |x, y| {
            image::Rgba([
                x as u8 * 50,
                y as u8 * 100,
                30,
                if x == 0 { 90 } else { 255 },
            ])
        })
    }

    #[test]
    fn edited_exif_is_upright_and_has_no_thumbnail() {
        let clean = clean_exif(&exif(), (30, 20)).unwrap();
        assert_eq!(
            Orientation::from_exif_chunk(&clean),
            Some(Orientation::NoTransforms)
        );
        assert_eq!(clean[48..52], 30u32.to_le_bytes());
        assert_eq!(clean[60..64], 20u32.to_le_bytes());
        assert!(!clean.windows(9).any(|part| part == b"THUMBNAIL"));
        let mut prefixed = EXIF_PREFIX.to_vec();
        prefixed.extend(exif());
        assert_eq!(clean_exif(&prefixed, (30, 20)), Some(clean));
        assert_eq!(clean_exif(b"nonsense", (1, 1)), None);
    }

    #[test]
    fn damaged_exif_never_panics() {
        let whole = exif();
        for cut in 0..whole.len() {
            let _ = clean_exif(&whole[..cut], (1, 1));
        }
        for at in 0..whole.len() {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut broken = whole.clone();
                broken[at] = value;
                let _ = clean_exif(&broken, (1, 1));
            }
        }
    }

    #[test]
    fn png_jpeg_and_webp_keep_everything() {
        let profile = ColorProfile::new_display_p3();
        let metadata = full(&profile);
        let image = picture();
        for format in [ExportFormat::Png, ExportFormat::Jpeg, ExportFormat::Webp] {
            let mut file = Vec::new();
            let carried = metadata.carried(format, true, image.dimensions());
            encode_to(&mut file, &image, format, 90, &carried).unwrap();
            let mut decoder = ImageReader::new(Cursor::new(file.as_slice()))
                .with_guessed_format()
                .unwrap()
                .into_decoder()
                .unwrap();
            assert_eq!(decoder.icc_profile().unwrap(), metadata.icc, "{format:?}");
            let exif = decoder.exif_metadata().unwrap().expect("EXIF is kept");
            assert_eq!(
                Orientation::from_exif_chunk(&exif),
                Some(Orientation::NoTransforms)
            );
            let xmp = decoder.xmp_metadata().unwrap().expect("XMP is kept");
            let xmp = String::from_utf8(xmp).unwrap();
            assert!(xmp.contains("Orientation=\"1\"") && xmp.contains("Cat"));
            assert!(!xmp.contains("THUMBNAIL"));
            let shown = image::load_from_memory(&file).unwrap().into_rgba8();
            assert_eq!(shown.dimensions(), image.dimensions());
            if format != ExportFormat::Jpeg {
                assert_eq!(shown, image);
            }

            let bare = metadata.carried(format, false, image.dimensions());
            assert!(bare.icc.is_some() && bare.exif.is_none() && bare.xmp.is_none());
        }
        assert!(
            metadata
                .carried(ExportFormat::Bmp, true, (5, 3))
                .icc
                .is_none()
        );
    }

    #[test]
    fn colours_are_converted_only_when_they_differ() {
        let image = RgbaImage::from_pixel(700, 700, image::Rgba([200, 100, 50, 77]));
        let wide = full(&ColorProfile::new_display_p3());
        let shown = wide.srgb(&image);
        let pixel = shown.get_pixel(699, 699).0;
        // More saturated in sRGB numbers, and the transparency is untouched.
        assert!(pixel[0] > 200 && pixel[2] < 50, "{pixel:?}");
        assert_eq!(pixel[3], 77);
        assert!(shown.pixels().all(|other| other.0 == pixel));

        let plain = full(&ColorProfile::new_srgb());
        assert!(matches!(plain.srgb(&image), std::borrow::Cow::Borrowed(_)));
    }
}
