//! Makes thumbnails from the JPEG previews inside RAW files.
//!
//! Only the preview itself is read, typically a few hundred kilobytes of a
//! 50 MB file, which makes this very fast.

use std::{
    fs::File,
    io::{self, Cursor, Read, Seek, SeekFrom},
    path::Path,
};

use image::{
    DynamicImage, ImageDecoder, RgbImage, codecs::jpeg::JpegDecoder, metadata::Orientation,
};
use rawler::{decoders::RawDecodeParams, rawsource::RawSource};

use crate::raw;

/// Longest side of a thumbnail in pixels.
pub const THUMBNAIL_SIZE: u32 = 320;
/// Limits the work on broken files.
const MAX_DIRECTORIES: usize = 32;
const MAX_JPEG_BYTES: u64 = 64 << 20;

pub fn thumbnail(path: &Path) -> Option<RgbImage> {
    std::panic::catch_unwind(|| {
        embedded(path)
            .or_else(|| from_rawler(path))
            .or_else(|| developed(path))
    })
    .ok()
    .flatten()
}

fn shrink(image: DynamicImage, orientation: Orientation) -> RgbImage {
    let mut small = image.thumbnail(THUMBNAIL_SIZE, THUMBNAIL_SIZE);
    small.apply_orientation(orientation);
    small.into_rgb8()
}

/// Fast path: finds the smallest sufficient preview and reads only that.
fn embedded(path: &Path) -> Option<RgbImage> {
    let mut file = File::open(path).ok()?;
    let mut found = find_previews(&mut file).ok()?;
    found.jpegs.retain(|&(_, length)| length <= MAX_JPEG_BYTES);
    found.jpegs.sort_by_key(|&(_, length)| length);

    for (offset, length) in found.jpegs {
        let mut bytes = Vec::with_capacity(length as usize);
        file.seek(SeekFrom::Start(offset)).ok()?;
        file.by_ref().take(length).read_to_end(&mut bytes).ok()?;
        // RAW data can be stored as a kind of JPEG too; decoding that fails.
        let Ok(mut decoder) = JpegDecoder::new(Cursor::new(&bytes)) else {
            continue;
        };
        let (width, height) = decoder.dimensions();
        if width.max(height) < THUMBNAIL_SIZE {
            continue;
        }
        let orientation = found
            .orientation
            .or_else(|| decoder.orientation().ok())
            .unwrap_or(Orientation::NoTransforms);
        if let Ok(image) = DynamicImage::from_decoder(decoder) {
            return Some(shrink(image, orientation));
        }
    }
    None
}

#[derive(Default)]
struct Previews {
    orientation: Option<Orientation>,
    /// Offset and length of each candidate.
    jpegs: Vec<(u64, u64)>,
}

fn read_at<const N: usize>(file: &mut File, offset: u64) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Lists the JPEGs in a RAW file. Most formats are a kind of TIFF.
fn find_previews(file: &mut File) -> io::Result<Previews> {
    let mut found = Previews::default();
    let header: [u8; 16] = read_at(file, 0)?;
    if header.starts_with(b"FUJIFILMCCD-RAW") {
        let [a, b, c, d, e, f, g, h] = read_at(file, 84)?;
        let offset = u32::from_be_bytes([a, b, c, d]);
        let length = u32::from_be_bytes([e, f, g, h]);
        found.jpegs.push((offset.into(), length.into()));
        return Ok(found);
    }
    let little = match &header[..2] {
        b"II" => true,
        b"MM" => false,
        _ => return Err(io::ErrorKind::InvalidData.into()),
    };
    let u16_at = |b: &[u8]| {
        let b = [b[0], b[1]];
        if little {
            u16::from_le_bytes(b)
        } else {
            u16::from_be_bytes(b)
        }
    };
    let u32_at = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        if little {
            u32::from_le_bytes(b)
        } else {
            u32::from_be_bytes(b)
        }
    };

    let mut directories = vec![u64::from(u32_at(&header[4..]))];
    let mut index = 0;
    while index < directories.len() && index < MAX_DIRECTORIES {
        let offset = directories[index];
        let count = u16_at(&read_at::<2>(file, offset)?);
        let mut data = vec![0; usize::from(count) * 12 + 4];
        file.read_exact(&mut data)?;
        let (entries, next) = data.split_at(data.len() - 4);

        let (mut jpeg_offset, mut jpeg_length) = (None, None);
        let (mut strip_offset, mut strip_length) = (None, None);
        let mut compression = 0;
        for entry in entries.chunks_exact(12) {
            let kind = u16_at(&entry[2..]);
            let count = u32_at(&entry[4..]);
            let raw_value = u32_at(&entry[8..]);
            let value = if kind == 3 {
                u32::from(u16_at(&entry[8..]))
            } else {
                raw_value
            };
            let single = (count == 1).then_some(u64::from(value));
            match u16_at(entry) {
                0x0103 => compression = value,
                0x0111 => strip_offset = single,
                0x0117 => strip_length = single,
                0x0112 if index == 0 => {
                    found.orientation = Orientation::from_exif(value as u8);
                }
                0x0201 => jpeg_offset = single,
                0x0202 => jpeg_length = single,
                // Sub-directories.
                0x014a if count == 1 => directories.push(raw_value.into()),
                0x014a => {
                    for i in 0..u64::from(count.min(8)) {
                        let at = u64::from(raw_value) + i * 4;
                        directories.push(u32_at(&read_at::<4>(file, at)?).into());
                    }
                }
                // Panasonic stores the whole JPEG in one entry.
                0x002e => found.jpegs.push((raw_value.into(), count.into())),
                _ => {}
            }
        }
        found.jpegs.extend(jpeg_offset.zip(jpeg_length));
        if matches!(compression, 6 | 7) {
            found.jpegs.extend(strip_offset.zip(strip_length));
        }
        let next = u64::from(u32_at(next));
        if next != 0 && !directories.contains(&next) {
            directories.push(next);
        }
        index += 1;
    }
    Ok(found)
}

/// Slower, but knows more formats, such as Canon CR3.
fn from_rawler(path: &Path) -> Option<RgbImage> {
    let source = RawSource::new(path).ok()?;
    let decoder = rawler::get_decoder(&source).ok()?;
    let params = RawDecodeParams::default();
    let image = [
        decoder.preview_image(&source, &params),
        decoder.full_image(&source, &params),
        decoder.thumbnail_image(&source, &params),
    ]
    .into_iter()
    .find_map(|image| image.ok().flatten())?;
    let orientation = decoder
        .raw_metadata(&source, &params)
        .ok()
        .and_then(|metadata| metadata.exif.orientation)
        .and_then(|value| Orientation::from_exif(value as u8))
        .unwrap_or(Orientation::NoTransforms);
    Some(shrink(image, orientation))
}

/// Last resort for files without any preview.
fn developed(path: &Path) -> Option<RgbImage> {
    let photo = raw::load(path).ok()?;
    let step = (photo.width.max(photo.height) / THUMBNAIL_SIZE as usize).max(1);
    let image = RgbImage::from_fn(
        (photo.width / step) as u32,
        (photo.height / step) as u32,
        |x, y| {
            let pixel = photo.pixels[y as usize * step * photo.width + x as usize * step];
            image::Rgb(pixel.map(|v| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8))
        },
    );
    let orientation = Orientation::from_exif(photo.orientation.to_u16() as u8)
        .unwrap_or(Orientation::NoTransforms);
    Some(shrink(image.into(), orientation))
}
