//! Makes thumbnails and larger previews from JPEGs, and those inside RAW files.
//!
//! Of RAW files, only the preview itself is read, typically a few hundred kilobytes of a
//! 50 MB file, which makes this very fast.

use std::{
    fs::File,
    io::{self, Cursor, Read, Seek, SeekFrom},
    path::Path,
};

use image::{
    DynamicImage, ImageDecoder, RgbImage, RgbaImage, buffer::ConvertBuffer,
    codecs::jpeg::JpegDecoder, metadata::Orientation,
};
use rawler::{decoders::RawDecodeParams, rawsource::RawSource};

use crate::{
    colors::Reference,
    copies, jpeg,
    profile::{ADOBE_RGB, ColorSpace, DEFAULT_CURVE, SRGB, ToneCurve, tone_curve},
    raw,
    variants::original,
};

/// Longest side of a thumbnail in pixels.
pub const THUMBNAIL_SIZE: u32 = 320;
/// Longest side of a large preview. Smaller ones would look blurred, and larger
/// ones only cost time and memory, as the photo itself is loaded soon.
const LARGE_MIN: u32 = 1600;
const LARGE_MAX: u32 = 2560;
/// Smaller ones often have black bars.
const REFERENCE_MIN: u32 = 500;
/// Limits the work on broken files.
const MAX_DIRECTORIES: usize = 32;
const MAX_JPEG_BYTES: u64 = 64 << 20;

pub fn thumbnail(path: &Path) -> Option<RgbImage> {
    std::panic::catch_unwind(|| {
        embedded(path, THUMBNAIL_SIZE)
            .or_else(|| from_rawler(path, 0))
            .map(|found| found.shrink(THUMBNAIL_SIZE))
            .or_else(|| developed(path))
    })
    .ok()
    .flatten()
}

/// An upright preview for the main view.
pub struct Large {
    pub image: RgbaImage,
    /// Size of the photo itself.
    pub size: [u32; 2],
    pub curve: ToneCurve,
    /// Whether it is the preview of a RAW photo.
    pub is_raw: bool,
}

pub fn large(path: &Path) -> Option<Large> {
    std::panic::catch_unwind(|| {
        let found = embedded(path, LARGE_MIN).or_else(|| from_rawler(path, LARGE_MIN))?;
        // Asking the decoder is slow, as it reads the whole file.
        let slow = || raw::size(path).map(|(width, height)| [width as u32, height as u32]);
        let mut size = found.photo_size.or_else(slow)?;
        let curve = found.curve;
        let image: RgbaImage = found.shrink(LARGE_MAX).convert();
        if (size[0] > size[1]) != (image.width() > image.height()) {
            size.reverse();
        }
        // Some previews have black bars, or show only a part of the photo.
        let aspect = |width: u32, height: u32| width as f32 / height as f32;
        let ratio = aspect(image.width(), image.height()) / aspect(size[0], size[1]);
        ((ratio - 1.0).abs() < 0.01).then_some(Large {
            image,
            size,
            curve,
            is_raw: !jpeg::is_jpeg(path),
        })
    })
    .ok()
    .flatten()
}

/// The JPEG in a RAW file, to compare its colours. Not yet rotated.
pub fn reference(path: &Path) -> Option<Reference> {
    let found = embedded(path, REFERENCE_MIN).or_else(|| from_rawler(path, REFERENCE_MIN))?;
    Some(Reference {
        image: found.image.into_rgb8(),
        space: found.space,
    })
}

/// An upright preview with about this long edge, or a bit less. Unlike `large`, never reads the
/// whole file just to learn the size of the photo.
pub fn medium(path: &Path, long_edge: u32) -> Option<RgbImage> {
    std::panic::catch_unwind(|| {
        let min = long_edge.clamp(REFERENCE_MIN, LARGE_MIN);
        let found = embedded(path, min).or_else(|| from_rawler(path, min))?;
        Some(found.shrink(long_edge))
    })
    .ok()
    .flatten()
}

/// The curve that the camera has applied to the previews. Reads only the start of the file, so
/// it is the default for formats where that does not tell the camera, such as JPEG.
pub fn curve(path: &Path) -> ToneCurve {
    let found = File::open(&*copies::open(path)).and_then(|mut file| find_previews(&mut file));
    found.map_or(DEFAULT_CURVE, |found| tone_curve(&found.make, &found.model))
}

struct Embedded {
    image: DynamicImage,
    orientation: Orientation,
    /// Size of the photo itself before rotation, if the file tells.
    photo_size: Option<[u32; 2]>,
    space: &'static ColorSpace,
    curve: ToneCurve,
}

impl Embedded {
    /// Makes it upright and converts it to sRGB, too.
    fn shrink(self, longest: u32) -> RgbImage {
        let mut small = shrink(self.image, self.orientation, longest);
        self.space.convert_to_srgb(&mut small);
        small
    }
}

fn shrink(image: DynamicImage, orientation: Orientation, longest: u32) -> RgbImage {
    let mut small = if image.width().max(image.height()) > longest {
        image.thumbnail(longest, longest)
    } else {
        image
    };
    small.apply_orientation(orientation);
    small.into_rgb8()
}

/// Fast path: finds the smallest sufficient preview and reads only that.
fn embedded(path: &Path, min_size: u32) -> Option<Embedded> {
    let path = &*original(path);
    if jpeg::is_jpeg(path) {
        let jpeg = jpeg::read(path).ok()?;
        return Some(Embedded {
            photo_size: Some(jpeg.image.dimensions().into()),
            image: jpeg.image.into(),
            orientation: jpeg.orientation,
            space: jpeg.space,
            curve: jpeg.curve,
        });
    }
    let mut file = File::open(&*copies::open(path)).ok()?;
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
        if width.max(height) < min_size {
            continue;
        }
        let orientation = found
            .orientation
            .or_else(|| decoder.orientation().ok())
            .unwrap_or(Orientation::NoTransforms);
        let space = jpeg::color_space(&mut decoder).or(found.space);
        if let Ok(image) = DynamicImage::from_decoder(decoder) {
            // Anything smaller than its own preview makes no sense.
            let photo_size = found
                .photo_size
                .filter(|size| size[0] >= width && size[1] >= height);
            return Some(Embedded {
                image,
                orientation,
                photo_size,
                space: space.unwrap_or(&SRGB),
                curve: tone_curve(&found.make, &found.model),
            });
        }
    }
    None
}

#[derive(Default)]
pub struct Previews {
    /// Empty if unknown.
    pub make: String,
    pub model: String,
    /// The colour space of the JPEGs.
    pub space: Option<&'static ColorSpace>,
    orientation: Option<Orientation>,
    photo_size: Option<[u32; 2]>,
    /// Offset and length of each candidate.
    jpegs: Vec<(u64, u64)>,
}

fn read_at<const N: usize>(file: &mut (impl Read + Seek), offset: u64) -> io::Result<[u8; N]> {
    let mut bytes = [0; N];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut bytes)?;
    Ok(bytes)
}

/// Text in an entry; empty if it cannot be read.
fn read_text(file: &mut (impl Read + Seek), offset: u64, length: u32) -> String {
    let mut bytes = Vec::new();
    let start = file.seek(SeekFrom::Start(offset));
    let _ = start.and_then(|_| file.take(length.min(64).into()).read_to_end(&mut bytes));
    let text = String::from_utf8_lossy(&bytes);
    text.trim_matches(['\0', ' ']).to_owned()
}

/// Lists the JPEGs in a RAW file. Most formats are a kind of TIFF.
pub fn find_previews(file: &mut (impl Read + Seek)) -> io::Result<Previews> {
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
        let (mut photo_width, mut photo_height) = (None, None);
        for (i, entry) in entries.chunks_exact(12).enumerate() {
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
                tag @ (0x010f | 0x0110) if index == 0 => {
                    // Short texts are in the entry itself.
                    let inside = offset + 2 + i as u64 * 12 + 8;
                    let at = if count > 4 { raw_value.into() } else { inside };
                    let text = read_text(file, at, count);
                    if tag == 0x010f {
                        found.make = text;
                    } else {
                        found.model = text;
                    }
                }
                0x0103 => compression = value,
                0x0111 => strip_offset = single,
                0x0117 => strip_length = single,
                0x0112 if index == 0 => {
                    found.orientation = Orientation::from_exif(value as u8);
                }
                0x0201 => jpeg_offset = single,
                0x0202 => jpeg_length = single,
                // Not in the standard, but some cameras write it.
                0xa001 if value == 2 => found.space = Some(&ADOBE_RGB),
                // The standard way: another directory, which starts with a name.
                0xa005 => {
                    let start = read_at::<14>(file, raw_value.into());
                    if start.is_ok_and(|start| start.ends_with(b"R03\0")) {
                        found.space = Some(&ADOBE_RGB);
                    }
                }
                0xa002 => photo_width = Some(value),
                0xa003 => photo_height = Some(value),
                // Sub-directories; the first one is the EXIF data.
                0x8769 => directories.push(raw_value.into()),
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
        if let Some((width, height)) = photo_width.zip(photo_height) {
            found.photo_size = Some([width, height]);
        }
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
fn from_rawler(path: &Path, min_size: u32) -> Option<Embedded> {
    let source = RawSource::new(&copies::open(path)).ok()?;
    let decoder = rawler::get_decoder(&source).ok()?;
    let params = RawDecodeParams::default();
    let image = [
        decoder.preview_image(&source, &params),
        decoder.full_image(&source, &params),
        decoder.thumbnail_image(&source, &params),
    ]
    .into_iter()
    .filter_map(|image| image.ok().flatten())
    .find(|image| image.width().max(image.height()) >= min_size)?;
    let metadata = decoder.raw_metadata(&source, &params).ok();
    let curve = metadata.as_ref().map_or(DEFAULT_CURVE, |metadata| {
        tone_curve(&metadata.make, &metadata.model)
    });
    let orientation = metadata
        .and_then(|metadata| metadata.exif.orientation)
        .and_then(|value| Orientation::from_exif(value as u8))
        .unwrap_or(Orientation::NoTransforms);
    Some(Embedded {
        image,
        orientation,
        photo_size: None,
        space: &SRGB,
        curve,
    })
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
            image::Rgb(pixel.map(|v| (photo.curve.apply(v).min(1.0).powf(1.0 / 2.2) * 255.0) as u8))
        },
    );
    let orientation = Orientation::from_exif(photo.orientation.to_u16() as u8)
        .unwrap_or(Orientation::NoTransforms);
    Some(shrink(image.into(), orientation, THUMBNAIL_SIZE))
}
