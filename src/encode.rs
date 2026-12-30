//! Writes finished photos in the formats for the export.
//!
//! To add a format: add it to `Format`, and write it in `encode`.

use std::{io::Write, sync::OnceLock};

use flate2::{Compression, write::ZlibEncoder};
use image::{ExtendedColorType, ImageEncoder, codecs::jpeg::JpegEncoder};
use ravif::{Img, RGB8};
use rawler::{
    decoders::RawMetadata,
    formats::tiff::{Value, writer::TiffWriter},
    tags::{ExifTag, TiffCommonTag},
};
use rayon::prelude::*;

use crate::resize::Picture;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Format {
    #[default]
    Jpeg,
    JpegXl,
    Avif,
    Tiff,
    Png,
}

impl Format {
    pub const ALL: [Self; 5] = [Self::Jpeg, Self::JpegXl, Self::Avif, Self::Tiff, Self::Png];

    pub fn name(self) -> &'static str {
        match self {
            Self::Jpeg => "JPEG",
            Self::JpegXl => "JPEG XL",
            Self::Avif => "AVIF",
            Self::Tiff => "TIFF",
            Self::Png => "PNG",
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg => "jpg",
            Self::JpegXl => "jxl",
            Self::Avif => "avif",
            Self::Tiff => "tif",
            Self::Png => "png",
        }
    }

    /// What it is good for.
    pub fn note(self) -> &'static str {
        match self {
            Self::Jpeg => "Works everywhere",
            Self::JpegXl => "Best quality for its size, but many apps cannot open it yet",
            Self::Avif => "Small files for websites; exporting takes longer",
            Self::Tiff => "Without any loss, for editing in other apps and for printing",
            Self::Png => "Without any loss, and works everywhere; large files",
        }
    }

    /// Whether the file gets smaller by leaving out details.
    pub fn has_quality(self) -> bool {
        matches!(self, Self::Jpeg | Self::JpegXl | Self::Avif)
    }
}

/// Smaller is faster, up to 10. This is a compromise: 6 takes twice as long.
const AVIF_SPEED: u8 = 9;
const ROWS_PER_STRIP: usize = 64;
const SOFTWARE: &str = "Raw Power";

/// `quality` is from 1 to 100, and `deep` means 16 instead of 8 bits. Formats
/// that do not support them ignore them.
pub fn encode(
    picture: &Picture,
    format: Format,
    quality: u8,
    deep: bool,
    metadata: Option<&RawMetadata>,
) -> Result<Vec<u8>, String> {
    let (width, height) = (picture.width as u32, picture.height as u32);
    let exif = metadata.map_or(Ok(Vec::new()), |metadata| tiff(Some(metadata), None))?;
    let mut file = Vec::new();
    match format {
        Format::Jpeg => {
            let mut encoder = JpegEncoder::new_with_quality(&mut file, quality);
            encoder
                .set_icc_profile(srgb_profile().to_vec())
                .and_then(|()| {
                    if exif.is_empty() {
                        return Ok(());
                    }
                    encoder.set_exif_metadata(exif)
                })
                .map_err(|e| e.to_string())?;
            let pixels = to_bytes(picture);
            encoder
                .write_image(
                    pixels.as_flattened(),
                    width,
                    height,
                    ExtendedColorType::Rgb8,
                )
                .map_err(|e| e.to_string())?;
        }
        Format::JpegXl => {
            let pixels = to_words(picture);
            file = raw_power_jxl::encode(&pixels, width, height, quality.into(), &exif)?;
        }
        Format::Avif => {
            let pixels: Vec<RGB8> = to_bytes(picture).into_iter().map(RGB8::from).collect();
            let mut encoder = ravif::Encoder::new()
                .with_quality(quality.into())
                .with_speed(AVIF_SPEED);
            if !exif.is_empty() {
                encoder = encoder.with_exif(exif);
            }
            let image = Img::new(pixels.as_slice(), picture.width, picture.height);
            file = encoder
                .encode_rgb(image)
                .map_err(|e| e.to_string())?
                .avif_file;
        }
        Format::Tiff => file = tiff(metadata, Some((picture, deep)))?,
        Format::Png => {
            let mut info = png::Info::with_size(width, height);
            info.color_type = png::ColorType::Rgb;
            info.icc_profile = Some(srgb_profile().into());
            info.exif_metadata = (!exif.is_empty()).then(|| exif.into());
            let bytes = if deep {
                info.bit_depth = png::BitDepth::Sixteen;
                let words = to_words(picture);
                let words = words.as_flattened().par_iter();
                words.flat_map_iter(|word| word.to_be_bytes()).collect()
            } else {
                info.bit_depth = png::BitDepth::Eight;
                to_bytes(picture).into_flattened()
            };
            let mut encoder =
                png::Encoder::with_info(&mut file, info).map_err(|e| e.to_string())?;
            encoder.set_compression(png::Compression::Fast);
            encoder
                .write_header()
                .and_then(|mut writer| {
                    writer.write_image_data(&bytes)?;
                    writer.finish()
                })
                .map_err(|e| e.to_string())?;
        }
    }
    Ok(file)
}

/// Fine noise hides the steps between the values, which would be bands in a clear sky. It is
/// less than half a step, so that exact values stay as they are.
fn to_bytes(picture: &Picture) -> Vec<[u8; 3]> {
    let pixels = picture.pixels.par_iter().enumerate();
    pixels
        .map(|(i, pixel)| {
            let noise = 0.998 * (noise(i % picture.width, i / picture.width) - 0.5);
            pixel.map(|value| (value * 255.0 + noise).round() as u8)
        })
        .collect()
}

/// From 0 to 1, different for each pixel. The same as in `develop.wgsl`.
pub fn noise(x: usize, y: usize) -> f32 {
    let x = (x as u32).wrapping_mul(1_597_334_677);
    let n = x.wrapping_add((y as u32).wrapping_mul(3_812_015_801));
    let n = (n ^ (n >> 15)).wrapping_mul(2_246_822_519);
    let n = (n ^ (n >> 13)).wrapping_mul(3_266_489_917);
    ((n ^ (n >> 16)) >> 8) as f32 / 16_777_216.0
}

fn to_words(picture: &Picture) -> Vec<[u16; 3]> {
    let pixels = picture.pixels.par_iter();
    pixels
        .map(|pixel| pixel.map(|value| (value * 65535.0).round() as u16))
        .collect()
}

/// An ICC profile, which tells other apps what the colors mean.
fn srgb_profile() -> &'static [u8] {
    static PROFILE: OnceLock<Vec<u8>> = OnceLock::new();
    PROFILE.get_or_init(|| {
        let numbers = |kind: &[u8; 4], values: &[f64]| {
            let values = values.iter().map(|v| (v * 65536.0).round() as i32);
            let mut tag = [&kind[..], &[0; 4]].concat();
            tag.extend(values.flat_map(i32::to_be_bytes));
            tag
        };
        let text = |text: &str| {
            let mut tag = b"mluc\0\0\0\0\0\0\0\x01\0\0\0\x0cenUS".to_vec();
            tag.extend((2 * text.len() as u32).to_be_bytes());
            tag.extend(28_u32.to_be_bytes());
            tag.extend(text.encode_utf16().flat_map(u16::to_be_bytes));
            tag
        };
        // All colors are relative to the white of paper (D50), as the standard
        // wants it. `chad` is how they were converted from the white of sRGB.
        let white = [0.9642, 1.0, 0.8249];
        let mut curve = numbers(
            b"para",
            &[2.4, 1.0 / 1.055, 0.055 / 1.055, 1.0 / 12.92, 0.04045],
        );
        curve.splice(8..8, [0, 3, 0, 0]);
        let adaptation = [
            1.047882, 0.022919, -0.050201, 0.029587, 0.990479, -0.017059, -0.009232, 0.015076,
            0.751678,
        ];
        let tags = [
            (b"desc", text("sRGB")),
            (b"cprt", text("Public domain")),
            (b"wtpt", numbers(b"XYZ ", &white)),
            (b"chad", numbers(b"sf32", &adaptation)),
            (b"rXYZ", numbers(b"XYZ ", &[0.436066, 0.222488, 0.013916])),
            (b"gXYZ", numbers(b"XYZ ", &[0.385147, 0.716873, 0.097076])),
            (b"bXYZ", numbers(b"XYZ ", &[0.143066, 0.060608, 0.714096])),
            (b"rTRC", curve.clone()),
            (b"gTRC", curve.clone()),
            (b"bTRC", curve),
        ];

        let mut header = vec![0; 128];
        header[8..12].copy_from_slice(&[4, 0x30, 0, 0]);
        header[12..24].copy_from_slice(b"mntrRGB XYZ ");
        // Some day, as it must have one: 2026-01-01.
        header[24..30].copy_from_slice(&[7, 234, 0, 1, 0, 1]);
        header[36..40].copy_from_slice(b"acsp");
        header[68..80].copy_from_slice(&numbers(b"XYZ ", &white)[8..]);
        let mut table = (tags.len() as u32).to_be_bytes().to_vec();
        let mut data = Vec::new();
        let start = header.len() + 4 + 12 * tags.len();
        for (name, tag) in tags {
            table.extend(name);
            table.extend(((start + data.len()) as u32).to_be_bytes());
            table.extend((tag.len() as u32).to_be_bytes());
            data.extend(tag);
            data.resize(data.len().next_multiple_of(4), 0);
        }
        let mut profile = [header, table, data].concat();
        let length = profile.len() as u32;
        profile[..4].copy_from_slice(&length.to_be_bytes());
        profile
    })
}

/// A TIFF file. Without a picture, this is the form of EXIF data in other files.
fn tiff(
    metadata: Option<&RawMetadata>,
    picture: Option<(&Picture, bool)>,
) -> Result<Vec<u8>, String> {
    write_tiff(metadata, picture).map_err(|error| error.to_string())
}

fn write_tiff(
    metadata: Option<&RawMetadata>,
    picture: Option<(&Picture, bool)>,
) -> rawler::formats::tiff::Result<Vec<u8>> {
    let mut file = std::io::Cursor::new(Vec::new());
    let mut writer = TiffWriter::new(&mut file)?;
    let mut root = writer.new_directory();
    if let Some((picture, deep)) = picture {
        let size = [picture.width as u32, picture.height as u32];
        root.add_tag(TiffCommonTag::NewSubFileType, 0_u32);
        root.add_tag(TiffCommonTag::ImageWidth, size[0]);
        root.add_tag(TiffCommonTag::ImageLength, size[1]);
        root.add_tag(
            TiffCommonTag::BitsPerSample,
            [if deep { 16_u16 } else { 8 }; 3],
        );
        // RGB, compressed like PNGs, as differences to the pixel on the left.
        root.add_tag(TiffCommonTag::Compression, 8_u16);
        root.add_tag(TiffCommonTag::PhotometricInt, 2_u16);
        root.add_tag(TiffCommonTag::Predictor, 2_u16);
        root.add_tag(TiffCommonTag::SamplesPerPixel, 3_u16);
        let strips: Vec<Vec<u8>> = if deep {
            strips(&to_words(picture), picture.width, |a, b| {
                a.wrapping_sub(b).to_ne_bytes()
            })
        } else {
            strips(
                &to_bytes(picture),
                picture.width,
                |a, b| [a.wrapping_sub(b)],
            )
        }?;
        let mut offsets = Vec::new();
        for strip in &strips {
            offsets.push(writer.write_data(strip)?);
        }
        let lengths: Vec<u32> = strips.iter().map(|strip| strip.len() as u32).collect();
        root.add_tag(TiffCommonTag::RowsPerStrip, ROWS_PER_STRIP as u32);
        root.add_tag(TiffCommonTag::StripOffsets, &offsets);
        root.add_tag(TiffCommonTag::StripByteCounts, &lengths);
        root.add_untyped_tag(34675, Value::Undefined(srgb_profile().to_vec()));
    }
    // The pixels are upright already.
    root.add_tag(TiffCommonTag::Orientation, 1_u16);
    root.add_tag(TiffCommonTag::Software, SOFTWARE);
    if let Some(metadata) = metadata {
        let mut metadata = metadata.clone();
        metadata.exif.orientation = Some(1);
        metadata.exif.color_space = Some(1);
        // The writer cannot handle empty lists.
        let zone = &mut metadata.exif.timezone_offset;
        *zone = zone.take().filter(|zone| !zone.is_empty());
        for (tag, text) in [
            (TiffCommonTag::Make, &metadata.make),
            (TiffCommonTag::Model, &metadata.model),
        ] {
            if !text.is_empty() {
                root.add_tag(tag, text);
            }
        }
        let mut exif = writer.new_directory();
        // The version of the standard: 2.3.
        exif.add_untyped_tag(0x9000, Value::Undefined(b"0230".to_vec()));
        metadata.write_exif_tags(&mut writer, &mut root, &mut exif)?;
        let exif = exif.build(&mut writer)?;
        root.add_tag(ExifTag::ExifOffset, exif);
    }
    writer.build(root)?;
    Ok(file.into_inner())
}

/// Compresses groups of rows. `difference` gets a value and the one before it.
fn strips<T: Copy + Default + Sync, const N: usize>(
    pixels: &[[T; 3]],
    width: usize,
    difference: impl Fn(T, T) -> [u8; N] + Sync,
) -> std::io::Result<Vec<Vec<u8>>> {
    pixels
        .par_chunks(width * ROWS_PER_STRIP)
        .map(|rows| {
            let mut bytes = Vec::with_capacity(rows.len() * 3 * N);
            for row in rows.chunks_exact(width) {
                let mut last = [T::default(); 3];
                for pixel in row {
                    for (value, last) in pixel.iter().zip(last) {
                        bytes.extend(difference(*value, last));
                    }
                    last = *pixel;
                }
            }
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::new(4));
            encoder.write_all(&bytes)?;
            encoder.finish()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use image::{DynamicImage, ImageDecoder, ImageReader};
    use rawler::{
        exif::{Exif, ExifGPS},
        formats::tiff::Rational,
    };

    use super::*;
    use crate::info;

    /// Wide enough for several strips, with a smooth change in each channel.
    fn picture() -> Picture {
        let (width, height) = (90, 150);
        let at = |i: usize| {
            let (x, y) = ((i % width) as f32 / 89.0, (i / width) as f32 / 149.0);
            [x, y, 0.25 + 0.5 * x * y]
        };
        Picture {
            width,
            height,
            pixels: (0..width * height).map(at).collect(),
        }
    }

    fn metadata() -> RawMetadata {
        RawMetadata {
            exif: Exif {
                orientation: Some(6),
                iso_speed_ratings: Some(400),
                lens_model: Some("FE 35mm F1.8".to_owned()),
                timezone_offset: Some(Vec::new()),
                gps: Some(ExifGPS {
                    gps_latitude_ref: Some("N".to_owned()),
                    gps_latitude: Some([48, 30, 0].map(|n| Rational { n, d: 1 })),
                    ..Default::default()
                }),
                ..Default::default()
            },
            make: "Sony".to_owned(),
            model: "ILCE-7M3".to_owned(),
            lens: None,
            unique_image_id: None,
            rating: None,
        }
    }

    fn largest_difference(picture: &Picture, image: &DynamicImage) -> f32 {
        let image = image.to_rgb32f();
        assert_eq!(image.dimensions(), (90, 150));
        let pairs = picture.pixels.iter().zip(image.pixels());
        pairs
            .flat_map(|(a, b)| [0, 1, 2].map(|i| (a[i] - b.0[i]).abs()))
            .fold(0.0, f32::max)
    }

    #[test]
    fn files_can_be_read_again_with_the_same_colors() {
        let picture = picture();
        for (format, deep, limit) in [
            (Format::Jpeg, false, 0.03),
            (Format::Png, false, 1.0 / 255.0),
            (Format::Png, true, 0.5 / 65535.0),
            (Format::Tiff, false, 1.0 / 255.0),
            (Format::Tiff, true, 0.5 / 65535.0),
        ] {
            let file = encode(&picture, format, 95, deep, Some(&metadata())).unwrap();
            let reader = ImageReader::new(Cursor::new(&file));
            let reader = reader.with_guessed_format().unwrap();
            let mut decoder = reader.into_decoder().unwrap();
            assert_eq!(
                decoder.icc_profile().unwrap().as_deref(),
                Some(srgb_profile())
            );
            let image = DynamicImage::from_decoder(decoder).unwrap();
            let is_deep = matches!(image, DynamicImage::ImageRgb16(_));
            assert_eq!(is_deep, deep, "{format:?}");
            let difference = largest_difference(&picture, &image);
            assert!(difference <= limit + 1e-6, "{format:?}: {difference}");
        }
    }

    #[test]
    fn noise_hides_steps_but_keeps_exact_values() {
        let plain = |value: f32| Picture {
            width: 200,
            height: 200,
            pixels: vec![[value; 3]; 200 * 200],
        };
        for value in [0, 1, 77, 255] {
            let bytes = to_bytes(&plain(value as f32 / 255.0));
            assert!(bytes.iter().all(|pixel| *pixel == [value; 3]), "{value}");
        }
        let bytes = to_bytes(&plain(77.3 / 255.0));
        assert!(bytes.iter().all(|[r, g, b]| r == g && g == b));
        let average = bytes.iter().map(|pixel| f64::from(pixel[0])).sum::<f64>() / 40_000.0;
        assert!((average - 77.3).abs() < 0.02, "{average}");
    }

    #[test]
    fn the_profile_is_recognized() {
        let space = crate::profile::ColorSpace::from_icc(srgb_profile());
        assert_eq!(space, Some(&crate::profile::SRGB));
        assert_eq!(srgb_profile().len() % 4, 0);
    }

    #[test]
    fn modern_formats_are_written_with_metadata() {
        let camera = b"ILCE-7M3";
        for (format, start) in [
            (Format::JpegXl, &b"\0\0\0\x0cJXL "[..]),
            (Format::Avif, b"\0\0\0\x20ftypavif"),
        ] {
            let with = encode(&picture(), format, 90, false, Some(&metadata())).unwrap();
            let without = encode(&picture(), format, 90, false, None).unwrap();
            assert_eq!(with[4..start.len()], start[4..], "{format:?}");
            let has_camera = |file: &[u8]| file.windows(8).any(|part| part == camera);
            assert!(has_camera(&with) && !has_camera(&without), "{format:?}");
            let small = encode(&picture(), format, 30, false, None).unwrap();
            assert!(small.len() < without.len(), "{format:?}");
        }
    }

    #[test]
    fn metadata_is_kept_but_the_photo_is_upright() {
        let file = std::env::temp_dir().join(format!("raw-power-exif-{}.jpg", std::process::id()));
        let bytes = encode(&picture(), Format::Jpeg, 90, false, Some(&metadata())).unwrap();
        std::fs::write(&file, bytes).unwrap();
        let read = info::metadata(&file).unwrap();
        std::fs::remove_file(&file).unwrap();
        let expected = metadata();
        assert_eq!((read.make, read.model), (expected.make, expected.model));
        assert_eq!(read.exif.orientation, Some(1));
        assert_eq!(read.exif.lens_model, expected.exif.lens_model);
        assert_eq!(read.exif.iso_speed_ratings, Some(400));
        assert_eq!(read.exif.gps, expected.exif.gps);
    }
}
