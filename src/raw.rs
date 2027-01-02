//! Loads photos: camera RAW files, and JPEGs with the help of `jpeg`.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

use rawler::{
    Orientation,
    decoders::RawDecodeParams,
    formats::tiff::{IFD, Rational, Value},
    imgop::{
        Point, Rect,
        develop::{Intermediate, ProcessingStep, RawDevelop},
        matrix::{multiply, multiply_row1, pseudo_inverse},
        sensor::{Demosaic, SensorType, xtrans::markesteijn::XTransMarkesteijnDemosaic},
    },
    pixarray::{Color2D, PixF32},
    rawimage::{RawImage, RawImageData, RawPhotometricInterpretation},
    rawsource::RawSource,
    tags::{DngTag, TiffCommonTag},
};
use rayon::prelude::*;

use crate::{
    colors::{self, Look, Matrix, NO_LOOK, Reference, Sensor, compress_gamut, gains},
    copies,
    demosaic::demosaic,
    highlights, jpeg,
    lens::{self, IDENTITY, Lens},
    merged, preview,
    profile::{ToneCurve, tone_curve},
};

/// A decoded photo in linear sRGB, not yet rotated.
pub struct Photo {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 3]>,
    pub orientation: Orientation,
    /// How the camera would show it.
    pub curve: ToneCurve,
    /// The camera has already applied the curve.
    pub has_curve: bool,
    /// Not made from JPEGs, so it has no look yet, and is not sharpened.
    pub is_raw: bool,
    /// The temperature of the light that the camera has assumed, if it is known.
    pub kelvin: Option<f32>,
    /// How to correct the lens, or why that is not possible.
    pub lens: Result<Lens, &'static str>,
    /// Rows of the matrix from linear sRGB to the colours of the sensor, as
    /// lenses shift those.
    pub to_camera: [[f32; 3]; 3],
    /// Or why `denoised` cannot work.
    pub can_denoise: Result<(), &'static str>,
}

/// One of several photos of the same scene, in linear light.
pub struct Exposed {
    pub photo: Photo,
    /// Which pixels are overexposed.
    pub lost: Vec<bool>,
    pub colors: SameColors,
}

/// Makes the colours of several photos the same.
#[derive(Clone, Copy)]
pub struct SameColors {
    look: Look,
    white_balance: [f32; 4],
}

/// What the sensor has measured, starting with a row of red and green pixels,
/// followed by one of green and blue. 0 is black and 1 is overexposed; noise can
/// make it negative.
pub struct Mosaic {
    /// Both are even.
    pub width: usize,
    pub height: usize,
    pub values: Vec<f32>,
    /// Those of the white balance. The values are without them.
    pub gains: [f32; 3],
    /// Place of its first pixel in the active area.
    offset: (usize, usize),
}

pub fn load(path: &Path) -> Result<Photo, String> {
    let path = &*copies::fetch(path);
    // Some unusual files make rawler panic; that must not end the app.
    let decode = if merged::is_merged(path) {
        merged::load
    } else if jpeg::is_jpeg(path) {
        jpeg::load
    } else {
        |path: &Path| Ok(decode(path, None, false)?.photo)
    };
    catch_unwind(|| decode(path))
        .unwrap_or_else(|_| Err("This file could not be decoded.".to_owned()))
}

/// Loads one of several photos that will be merged, with the colours of another one.
pub fn exposed(path: &Path, colors: Option<SameColors>) -> Result<Exposed, String> {
    if !jpeg::is_jpeg(path) {
        let path = &*copies::fetch(path);
        return catch_unwind(|| decode(path, colors, true))
            .unwrap_or_else(|_| Err("This file could not be decoded.".to_owned()));
    }
    let mut photo = load(path)?;
    let curve = photo.curve;
    let lost = (photo.pixels.par_iter())
        .map(|pixel| pixel.iter().any(|value| *value > 0.95))
        .collect();
    (photo.pixels.par_iter_mut()).for_each(|pixel| *pixel = pixel.map(|value| curve.invert(value)));
    photo.has_curve = false;
    Ok(Exposed {
        photo,
        lost,
        colors: SameColors {
            look: NO_LOOK,
            white_balance: [1.0; 4],
        },
    })
}

/// Width and height that `load` will return, without decoding the photo.
pub fn size(path: &Path) -> Option<(usize, usize)> {
    let path = &*copies::open(path);
    if merged::is_merged(path) {
        return merged::size(path);
    }
    catch_unwind(AssertUnwindSafe(|| {
        let source = RawSource::new(path).ok()?;
        let decoder = rawler::get_decoder(&source).ok()?;
        let params = RawDecodeParams::default();
        let raw = decoder.raw_image(&source, &params, true).ok()?;
        if raw.fuji_rotation_width.is_some() {
            return None;
        }
        let area = raw.crop_area.or(raw.active_area).map(|area| area.d);
        let size = area.unwrap_or(raw.dim());
        Some((size.w, size.h))
    }))
    .ok()
    .flatten()
}

impl Mosaic {
    #[cfg(test)]
    pub fn new(width: usize, height: usize, values: Vec<f32>) -> Self {
        Self {
            width,
            height,
            values,
            gains: [1.0; 3],
            offset: (0, 0),
        }
    }
}

/// Develops a RAW file like `load`, but with `denoise` instead of the usual
/// interpolation. It gets the mosaic, and returns the colours of the sensor for
/// each of its pixels.
pub fn denoised(
    path: &Path,
    denoise: impl FnOnce(&Mosaic) -> Result<Vec<[f32; 3]>, String>,
) -> Result<Vec<[f32; 3]>, String> {
    let path = &*copies::fetch(path);
    let source = RawSource::new(path).map_err(|e| e.to_string())?;
    let decoder = rawler::get_decoder(&source).map_err(|e| e.to_string())?;
    let mut raw = decoder
        .raw_image(&source, &RawDecodeParams::default(), false)
        .map_err(|e| e.to_string())?;
    can_denoise(&raw)?;
    add_black(&mut raw, black_of_lines(&source));
    let mosaic = mosaic(&raw)?;
    raw.apply_scaling().map_err(|e| e.to_string())?;
    let gains = gains(&raw);
    highlights::rebuild(&mut raw, gains);
    let active = raw.active_area.unwrap_or(whole(&raw));
    let mut image = demosaic(&raw, gains, active).ok_or(UNSUPPORTED)?;
    // The same as with the noise, or the colours would change.
    let area = raw
        .crop_area
        .or(raw.active_area)
        .map_or(image.rect(), |crop| {
            crop.adapt(&raw.active_area.unwrap_or(crop))
        });
    let reference = reference(path, &source);
    let look = find_look(&raw, (&image, area), reference.as_ref(), brighter(&source));

    let clean = denoise(&mosaic)?;
    let overexposed = overexposed(&mosaic);
    let (left, top) = mosaic.offset;
    let width = image.width;
    let rows = image.data.par_chunks_exact_mut(width).skip(top);
    rows.zip(clean.par_chunks_exact(mosaic.width))
        .enumerate()
        .for_each(|(y, (row, clean))| {
            for (x, (pixel, clean)) in row[left..].iter_mut().zip(clean).enumerate() {
                // There is hardly any noise, but the lost details would confuse
                // the model.
                let original = overexposed[y / 2 * (mosaic.width / 2) + x / 2];
                for color in 0..3 {
                    pixel[color] = clean[color] + (pixel[color] - clean[color]) * original;
                }
            }
        });

    without_mosaic(&mut raw, image);
    match develop(&raw, |_| look)?.0 {
        Intermediate::ThreeColor(image) => Ok(image.data),
        _ => Err(UNSUPPORTED.to_owned()),
    }
}

/// From here on, it is like a file that was never a mosaic.
fn without_mosaic(raw: &mut RawImage, image: Color2D<f32, 3>) {
    raw.photometric = RawPhotometricInterpretation::LinearRaw;
    raw.cpp = 3;
    (raw.width, raw.height) = (image.width, image.height);
    raw.data = RawImageData::Float(image.data.into_flattened());
}

const UNSUPPORTED: &str = "Not supported for this camera";

fn can_denoise(raw: &RawImage) -> Result<(), &'static str> {
    match &raw.photometric {
        RawPhotometricInterpretation::Cfa(config)
            if raw.cpp == 1
                && config.cfa.width == 2
                && config.cfa.is_rgb()
                && raw.fuji_rotation_width.is_none() =>
        {
            Ok(())
        }
        _ => Err(UNSUPPORTED),
    }
}

pub fn whole(raw: &RawImage) -> Rect {
    Rect::new_with_points(Default::default(), Point::new(raw.width, raw.height))
}

/// Unlike rawler, this keeps values below black. Without them, noise would make
/// dark areas brighter.
fn mosaic(raw: &RawImage) -> Result<Mosaic, String> {
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return Err(UNSUPPORTED.to_owned());
    };
    let area = raw.active_area.unwrap_or(whole(raw));
    let starts = [(0, 0), (1, 0), (0, 1), (1, 1)];
    let is_red = |&(x, y): &(usize, usize)| config.cfa.color_at(area.p.y + y, area.p.x + x) == 0;
    let offset = starts.into_iter().find(is_red).ok_or(UNSUPPORTED)?;
    let (left, top) = (area.p.x + offset.0, area.p.y + offset.1);
    let width = (area.d.w - offset.0) / 2 * 2;
    let height = (area.d.h - offset.1) / 2 * 2;
    if width == 0 || height == 0 {
        return Err(UNSUPPORTED.to_owned());
    }
    let (black, white) = (
        raw.blacklevel.as_bayer_array(),
        raw.whitelevel.as_bayer_array(),
    );
    let data = raw.data.as_f32();
    let mut values = vec![0.0; width * height];
    let rows = values.par_chunks_exact_mut(width).enumerate();
    rows.for_each(|(y, row)| {
        let y = top + y;
        let source = &data[y * raw.width + left..][..width];
        for (x, (value, source)) in row.iter_mut().zip(source).enumerate() {
            let i = y % 2 * 2 + (left + x) % 2;
            *value = (source - black[i]) / (white[i] - black[i]);
        }
    });
    Ok(Mosaic {
        width,
        height,
        values,
        gains: gains(raw),
        offset,
    })
}

/// For each group of 2 × 2 pixels, how much of the original to use: overexposed
/// ones, and bright ones near them. There is hardly any noise, but the lost
/// details confuse the model.
fn overexposed(mosaic: &Mosaic) -> Vec<f32> {
    /// How far away the model is still confused.
    const NEAR: usize = 16;
    let (width, height) = (mosaic.width / 2, mosaic.height / 2);
    let highest: Vec<f32> = mosaic
        .values
        .par_chunks_exact(mosaic.width * 2)
        .flat_map_iter(|rows| {
            let (first, second) = rows.split_at(mosaic.width);
            let groups = first.chunks_exact(2).zip(second.chunks_exact(2));
            groups.map(|(a, b)| a[0].max(a[1]).max(b[0]).max(b[1]))
        })
        .collect();
    let highest = spread(&highest, width, height, 1, f32::max);
    let smoothstep = |value: f32, from: f32, to: f32| {
        let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
        t * t * (3.0 - 2.0 * t)
    };
    let lost: Vec<f32> = highest
        .par_iter()
        .map(|highest| smoothstep(*highest, 0.85, 0.98))
        .collect();
    // Fades out over the same distance.
    let near = spread(&lost, width, height, NEAR, f32::max);
    let sums = spread(&near, width, height, NEAR / 2, |a, b| a + b);
    let count = (2 * (NEAR / 2) + 1).pow(2) as f32;
    let pixels = highest.par_iter().zip(lost).zip(sums);
    pixels
        .map(|((highest, lost), sum)| {
            let near = (sum / count).min(1.0);
            lost.max(near * smoothstep(*highest, 0.05, 0.25))
        })
        .collect()
}

/// Combines each value with all in a square around it.
fn spread(
    values: &[f32],
    width: usize,
    height: usize,
    radius: usize,
    combine: fn(f32, f32) -> f32,
) -> Vec<f32> {
    let around = |i: usize, size: usize| i.saturating_sub(radius)..(i + radius + 1).min(size);
    let mut wide = vec![0.0; values.len()];
    let rows = wide
        .par_chunks_exact_mut(width)
        .zip(values.par_chunks_exact(width));
    rows.for_each(|(wide, values)| {
        for (x, wide) in wide.iter_mut().enumerate() {
            *wide = values[around(x, width)].iter().copied().fold(0.0, combine);
        }
    });
    let mut result = vec![0.0; values.len()];
    let rows = result.par_chunks_exact_mut(width).enumerate();
    rows.for_each(|(y, result)| {
        for wide in around(y, height).map(|y| &wide[y * width..][..width]) {
            for (result, wide) in result.iter_mut().zip(wide) {
                *result = combine(*result, *wide);
            }
        }
    });
    result
}

/// Everything but the sRGB curve: the shader needs linear light. `find_look` gets the colours
/// of the sensor.
fn develop(
    raw: &RawImage,
    find_look: impl FnOnce(&Color2D<f32, 3>) -> Look,
) -> Result<(Intermediate, Look), String> {
    let mut develop = RawDevelop::default();
    let done = [ProcessingStep::Rescale, ProcessingStep::SRgb];
    develop.steps.retain(|step| !done.contains(step));
    // rawler would turn bright, colourful areas white, with a hard edge.
    let matrix = camera_to_srgb(raw);
    if matrix.is_some() {
        let own = [ProcessingStep::WhiteBalance, ProcessingStep::Calibrate];
        develop.steps.retain(|step| !own.contains(step));
    }
    // The one of rawler is simpler, but knows more sensors.
    let area = raw.crop_area.or(raw.active_area).unwrap_or(whole(raw));
    let own = matrix.and_then(|_| demosaic(raw, gains(raw), area));
    let mut image = match own {
        Some(image) => Intermediate::ThreeColor(image),
        None => develop
            .develop_intermediate(raw)
            .map_err(|e| e.to_string())?,
    };
    let mut look = NO_LOOK;
    if let (Some(matrix), Intermediate::ThreeColor(image)) = (matrix, &mut image) {
        look = find_look(image);
        let matrix = multiply(&look.matrix, &matrix);
        image.data.par_iter_mut().for_each(|pixel| {
            *pixel = compress_gamut(multiply_row1(&matrix, pixel));
        });
    }
    Ok((image, look))
}

/// White balance and colour matrix in one. `None` if the photo does not have three
/// colours, or the camera is unknown.
fn camera_to_srgb(raw: &RawImage) -> Option<Matrix> {
    let three_colors = match &raw.photometric {
        RawPhotometricInterpretation::Cfa(config) => config.cfa.is_rgb(),
        _ => raw.cpp == 3,
    };
    if !three_colors {
        return None;
    }
    let matrix = pseudo_inverse(colors::srgb_to_camera(raw)?);
    let gains = gains(raw);
    Some(matrix.map(|row| [0, 1, 2].map(|color| row[color] * gains[color])))
}

/// The JPEG made by the camera. `None` if another app has made it.
fn reference(path: &Path, source: &RawSource) -> Option<Reference> {
    let software = IFD::new_root(&mut source.reader(), 0)
        .ok()
        .and_then(
            |root| match &root.get_entry(TiffCommonTag::Software)?.value {
                Value::Ascii(text) => Some(text.strings().join(" ")),
                _ => None,
            },
        );
    if software.is_some_and(|name| name.contains("Adobe") || name.contains("Lightroom")) {
        return None;
    }
    // Then, it still looks fine without.
    catch_unwind(|| preview::reference(path)).ok().flatten()
}

/// DNG files can have a black level for each row and column, which rawler does not know. Those
/// that Adobe made from older Canon cameras have nothing else, and would look like haze. The
/// average is enough, as the lines hardly differ.
fn black_of_lines(source: &RawSource) -> f32 {
    let Ok(root) = IFD::new_root(&mut source.reader(), 0) else {
        return 0.0;
    };
    let average = |tag: DngTag| {
        let value = &root.find_first_ifd_with_tag(tag)?.get_entry(tag)?.value;
        let lines = (0..value.count()).filter_map(|i| value.get_f32(i).ok().flatten());
        Some(lines.sum::<f32>() / value.count().max(1) as f32)
    };
    let tags = [DngTag::BlackLevelDeltaH, DngTag::BlackLevelDeltaV];
    let black: f32 = tags.into_iter().filter_map(average).sum();
    if black.is_finite() { black } else { 0.0 }
}

fn add_black(raw: &mut RawImage, more: f32) {
    if more != 0.0 {
        for level in &mut raw.blacklevel.levels {
            *level = Rational::new_f32((level.as_f32() + more).max(0.0), 256);
        }
    }
}

/// How many stops brighter a DNG file wants to be shown.
fn brighter(source: &RawSource) -> f32 {
    let stops = |root: &IFD| {
        let tags = [DngTag::BaselineExposure, DngTag::BaselineExposureOffset];
        let values = tags.map(|tag| root.get_entry(tag)?.value.get_f32(0).ok().flatten());
        values.into_iter().flatten().sum::<f32>()
    };
    let stops = IFD::new_root(&mut source.reader(), 0).map_or(0.0, |root| stops(&root));
    if stops.is_finite() {
        stops.clamp(-4.0, 4.0)
    } else {
        0.0
    }
}

/// `area` is the part of the image that belongs to the photo, and `brighter` how many stops
/// it has to change by if there is nothing to compare it with.
fn find_look(
    raw: &RawImage,
    (image, area): (&Color2D<f32, 3>, Rect),
    reference: Option<&Reference>,
    brighter: f32,
) -> Look {
    let find = || {
        let sensor = Sensor {
            pixels: &image.data,
            width: image.width,
            area,
            to_srgb: camera_to_srgb(raw)?,
        };
        Look::find(&sensor, reference?)
    };
    find().unwrap_or(Look {
        curve: tone_curve(&raw.make, &raw.model),
        matrix: NO_LOOK
            .matrix
            .map(|row| row.map(|value| value * brighter.exp2())),
    })
}

/// rawler itself would only do this in a simple way.
fn demosaic_x_trans(raw: &mut RawImage) {
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return;
    };
    if config.sensor != SensorType::Xtrans {
        return;
    }
    let pixels = PixF32::new_with(raw.data.as_f32().into_owned(), raw.width, raw.height);
    let area = raw.active_area.unwrap_or(pixels.rect());
    let method = XTransMarkesteijnDemosaic::new_pass_1();
    let image = method.demosaic(&pixels, &config.cfa, &config.colors, area);
    without_mosaic(raw, image);
}

/// `colors` are those of another photo, if they have to be the same. `find_lost` is for photos
/// that will be merged.
fn decode(path: &Path, colors: Option<SameColors>, find_lost: bool) -> Result<Exposed, String> {
    let source = RawSource::new(path).map_err(|e| e.to_string())?;
    let decoder = rawler::get_decoder(&source).map_err(|e| e.to_string())?;
    let params = RawDecodeParams::default();
    let mut raw = decoder
        .raw_image(&source, &params, false)
        .map_err(|e| e.to_string())?;

    // `raw.orientation` is always Normal in rawler 0.8, so read the metadata.
    let metadata = decoder.raw_metadata(&source, &params).ok();
    let orientation = metadata
        .as_ref()
        .and_then(|metadata| metadata.exif.orientation)
        .map_or(Orientation::Normal, Orientation::from_u16);

    let is_mosaic = matches!(raw.photometric, RawPhotometricInterpretation::Cfa(_));
    let can_denoise = can_denoise(&raw);
    add_black(&mut raw, black_of_lines(&source));
    raw.apply_scaling().map_err(|e| e.to_string())?;
    if let Some(colors) = colors {
        raw.wb_coeffs = colors.white_balance;
    }
    let lost = match find_lost {
        true => {
            let area = raw.crop_area.or(raw.active_area).unwrap_or(whole(&raw));
            highlights::lost_pixels(&raw, area)
        }
        false => Vec::new(),
    };
    let gains = gains(&raw);
    highlights::rebuild(&mut raw, gains);
    demosaic_x_trans(&mut raw);

    let (image, look) = develop(&raw, |image| {
        if let Some(colors) = colors {
            return colors.look;
        }
        let reference = reference(path, &source);
        find_look(
            &raw,
            (image, image.rect()),
            reference.as_ref(),
            brighter(&source),
        )
    })?;

    let (width, height) = (image.dim().w, image.dim().h);
    let pixels = match image {
        Intermediate::ThreeColor(image) => image.data,
        Intermediate::Monochrome(image) => image.data.iter().map(|&v| [v; 3]).collect(),
        Intermediate::FourColor(_) => {
            return Err("There is no colour profile for this camera.".to_owned());
        }
    };
    let to_camera = colors::srgb_to_camera(&raw).map_or(IDENTITY, |to_camera| {
        multiply(&to_camera, &pseudo_inverse(look.matrix))
    });
    let lens = match &metadata {
        // Others may have been corrected already.
        Some(metadata) if is_mosaic => lens::find(&source, metadata, (width, height)),
        _ => Err("There is no lens data in this photo"),
    };
    if find_lost && lost.len() != pixels.len() {
        return Err("Photos of this camera cannot be merged.".to_owned());
    }
    let photo = Photo {
        width,
        height,
        pixels,
        orientation,
        curve: look.curve,
        has_curve: false,
        is_raw: true,
        kelvin: colors::kelvin(&raw),
        lens,
        to_camera,
        can_denoise,
    };
    Ok(Exposed {
        photo,
        lost,
        colors: SameColors {
            look,
            white_balance: raw.wb_coeffs,
        },
    })
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;

    /// A little-endian TIFF file with one tag: signed fractions, which are behind it.
    fn tagged(tag: u16, values: &[[i32; 2]]) -> RawSource {
        let mut bytes = b"II\x2a\0\x08\0\0\0\x01\0".to_vec();
        bytes.extend(tag.to_le_bytes());
        bytes.extend([10, 0, values.len() as u8, 0, 0, 0, 26, 0, 0, 0, 0, 0, 0, 0]);
        let values = values.as_flattened().iter();
        bytes.extend(values.flat_map(|value| value.to_le_bytes()));
        RawSource::new_from_slice(&bytes)
    }

    #[test]
    fn rows_of_dng_files_can_have_a_black_level() {
        assert_eq!(black_of_lines(&tagged(50716, &[[256, 2], [126, 1]])), 127.0);
        assert_eq!(black_of_lines(&tagged(50715, &[[1, 2], [-1, 2]])), 0.0);
        assert_eq!(black_of_lines(&tagged(50730, &[[3, 4]])), 0.0);
    }

    #[test]
    fn dng_files_tell_how_bright_they_should_be() {
        let file = |tag, value| tagged(tag, &[value]);
        assert_eq!(brighter(&file(50730, [3, 4])), 0.75);
        assert_eq!(brighter(&file(51109, [-1, 2])), -0.5);
        assert_eq!(brighter(&file(50730, [100, 1])), 4.0);
        assert_eq!(brighter(&file(50730, [1, 0])), 0.0);
        assert_eq!(brighter(&file(271, [3, 4])), 0.0);
    }

    /// Tells how far the colours are from those of the camera, without and with its look, and
    /// writes both next to the JPEG to target/looks if `PICTURES` is set.
    /// `RAW_FOLDER=photos cargo test --release looks_of_real_photos -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn looks_of_real_photos() {
        let Some(folder) = std::env::var_os("RAW_FOLDER") else {
            println!("RAW_FOLDER not set, skipped");
            return;
        };
        std::fs::create_dir_all("target/looks").unwrap();
        let files = std::fs::read_dir(folder).unwrap().flatten();
        let mut files: Vec<_> = files.map(|file| file.path()).collect();
        files.sort();
        for path in files {
            let extension = path.extension().unwrap_or_default().to_ascii_lowercase();
            if !["arw", "cr2", "cr3", "nef", "raf", "dng", "orf", "rw2"]
                .iter()
                .any(|known| extension == *known)
            {
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let start = Instant::now();
            let photo = load(&path).unwrap();
            let time = start.elapsed();
            let source = RawSource::new(&path).unwrap();
            let reference = reference(&path, &source);
            println!("{name}: {time:.1?} {:?}", photo.curve);
            let Some(reference) = reference else {
                println!("  nothing to compare");
                continue;
            };
            let decoder = rawler::get_decoder(&source).unwrap();
            let mut raw = decoder
                .raw_image(&source, &RawDecodeParams::default(), false)
                .unwrap();
            raw.apply_scaling().unwrap();
            demosaic_x_trans(&mut raw);
            let mut daylight = raw.clone();
            (daylight.color_matrix)
                .retain(|light, _| *light == rawler::imgop::xyz::Illuminant::D65);
            for (title, raw) in [("daylight matrix", &daylight), ("both matrices", &raw)] {
                let mut line = String::new();
                develop(raw, |image| {
                    let sensor = Sensor {
                        pixels: &image.data,
                        width: image.width,
                        area: image.rect(),
                        to_srgb: camera_to_srgb(raw).unwrap(),
                    };
                    line = colors::compare(&sensor, &reference);
                    NO_LOOK
                })
                .unwrap();
                println!("  {title}: {line}");
            }
            if std::env::var_os("PICTURES").is_none() {
                continue;
            }
            let step = photo.width.div_ceil(700);
            let (width, height) = (photo.width / step, photo.height / step);
            let jpeg = image::imageops::thumbnail(&reference.image, width as u32, height as u32);
            let mut picture = image::RgbImage::new(3 * width as u32, height as u32);
            for (x, y, target) in picture.enumerate_pixels_mut() {
                let (part, x, y) = (x as usize / width, x as usize % width, y as usize);
                let pixel = photo.pixels[y * step * photo.width + x * step];
                let shown = |gain: f32| {
                    pixel.map(|v| {
                        (photo.curve.apply(v * gain).min(1.0).powf(1.0 / 2.2) * 255.0) as u8
                    })
                };
                target.0 = match part {
                    0 => jpeg.get_pixel(x as u32, y as u32).0,
                    1 => shown(1.0),
                    _ => shown(0.3),
                };
            }
            picture.save(format!("target/looks/{name}.png")).unwrap();
        }
    }
}
