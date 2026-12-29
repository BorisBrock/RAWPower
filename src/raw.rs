//! Loads photos: camera RAW files, and JPEGs with the help of `jpeg`.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

use rawler::{
    Orientation,
    decoders::RawDecodeParams,
    imgop::{
        Rect,
        develop::{Intermediate, ProcessingStep, RawDevelop},
        matrix::{multiply, normalize, pseudo_inverse},
        xyz::{Illuminant, SRGB_TO_XYZ_D65},
    },
    rawimage::{RawImage, RawImageData, RawPhotometricInterpretation},
    rawsource::RawSource,
};
use rayon::prelude::*;

use crate::{
    jpeg,
    lens::{self, IDENTITY, Lens},
    profile::{DEFAULT_CURVE, ToneCurve, tone_curve},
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
    /// How to correct the lens, or why that is not possible.
    pub lens: Result<Lens, &'static str>,
    /// Or why `denoised` cannot work.
    pub can_denoise: Result<(), &'static str>,
}

/// What the sensor has measured, starting with a row of red and green pixels,
/// followed by one of green and blue. 0 is black and 1 is overexposed; noise can
/// make it negative.
pub struct Mosaic {
    /// Both are even.
    pub width: usize,
    pub height: usize,
    pub values: Vec<f32>,
    /// Place of its first pixel in the active area.
    offset: (usize, usize),
}

pub fn load(path: &Path) -> Result<Photo, String> {
    // Some unusual files make rawler panic; that must not end the app.
    let decode = if jpeg::is_jpeg(path) {
        jpeg::load
    } else {
        decode
    };
    catch_unwind(|| decode(path))
        .unwrap_or_else(|_| Err("This file could not be decoded.".to_owned()))
}

/// Width and height that `load` will return, without decoding the photo.
pub fn size(path: &Path) -> Option<(usize, usize)> {
    catch_unwind(AssertUnwindSafe(|| {
        let source = RawSource::new(path).ok()?;
        let decoder = rawler::get_decoder(&source).ok()?;
        let params = RawDecodeParams::default();
        let raw = decoder.raw_image(&source, &params, true).ok()?;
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
    let source = RawSource::new(path).map_err(|e| e.to_string())?;
    let decoder = rawler::get_decoder(&source).map_err(|e| e.to_string())?;
    let mut raw = decoder
        .raw_image(&source, &RawDecodeParams::default(), false)
        .map_err(|e| e.to_string())?;
    can_denoise(&raw)?;
    let mosaic = mosaic(&raw)?;
    raw.apply_scaling().map_err(|e| e.to_string())?;
    limit_highlights(&mut raw);
    let steps = vec![ProcessingStep::Demosaic, ProcessingStep::CropActiveArea];
    let Intermediate::ThreeColor(mut image) = (RawDevelop { steps })
        .develop_intermediate(&raw)
        .map_err(|e| e.to_string())?
    else {
        return Err(UNSUPPORTED.to_owned());
    };

    let clean = denoise(&mosaic)?;
    let overexposed = overexposed(&mosaic);
    let gains = [0, 1, 2].map(|color| raw.wb_coeffs[color]);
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
                    let clean = limit_highlight(clean[color], color, *clean, gains);
                    pixel[color] = clean + (pixel[color] - clean) * original;
                }
            }
        });

    // From here on, it is like a file that was never a mosaic.
    raw.photometric = RawPhotometricInterpretation::LinearRaw;
    raw.cpp = 3;
    (raw.width, raw.height) = (image.width, image.height);
    raw.data = RawImageData::Float(image.data.into_flattened());
    match develop(&raw)? {
        Intermediate::ThreeColor(image) => Ok(image.data),
        _ => Err(UNSUPPORTED.to_owned()),
    }
}

const UNSUPPORTED: &str = "Not supported for this camera";

fn can_denoise(raw: &RawImage) -> Result<(), &'static str> {
    match &raw.photometric {
        RawPhotometricInterpretation::Cfa(config)
            if raw.cpp == 1 && config.cfa.width == 2 && config.cfa.is_rgb() =>
        {
            Ok(())
        }
        _ => Err(UNSUPPORTED),
    }
}

/// Unlike rawler, this keeps values below black. Without them, noise would make
/// dark areas brighter.
fn mosaic(raw: &RawImage) -> Result<Mosaic, String> {
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return Err(UNSUPPORTED.to_owned());
    };
    let whole = Rect::new_with_points(
        Default::default(),
        rawler::imgop::Point::new(raw.width, raw.height),
    );
    let area = raw.active_area.unwrap_or(whole);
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

/// Everything but the sRGB curve: the shader needs linear light.
fn develop(raw: &RawImage) -> Result<Intermediate, String> {
    let mut develop = RawDevelop::default();
    let done = [ProcessingStep::Rescale, ProcessingStep::SRgb];
    develop.steps.retain(|step| !done.contains(step));
    // rawler would turn bright, colourful areas white, with a hard edge.
    let matrix = camera_to_srgb(raw);
    if matrix.is_some() {
        let own = [ProcessingStep::WhiteBalance, ProcessingStep::Calibrate];
        develop.steps.retain(|step| !own.contains(step));
    }
    let mut image = develop
        .develop_intermediate(raw)
        .map_err(|e| e.to_string())?;
    if let (Some(matrix), Intermediate::ThreeColor(image)) = (matrix, &mut image) {
        image.data.par_iter_mut().for_each(|pixel| {
            let [r, g, b] = *pixel;
            *pixel = compress_gamut(matrix.map(|row| row[0] * r + row[1] * g + row[2] * b));
        });
    }
    Ok(image)
}

/// White balance and colour matrix in one. `None` if the photo does not have three
/// colours, or the camera is unknown.
fn camera_to_srgb(raw: &RawImage) -> Option<[[f32; 3]; 3]> {
    let three_colors = match &raw.photometric {
        RawPhotometricInterpretation::Cfa(config) => config.cfa.is_rgb(),
        _ => raw.cpp == 3,
    };
    let matrices = &raw.color_matrix;
    let matrix = matrices
        .get(&Illuminant::D65)
        .or_else(|| matrices.values().next())?;
    let &[a, b, c, d, e, f, g, h, i] = matrix.as_slice() else {
        return None;
    };
    if !three_colors {
        return None;
    }
    let to_camera = multiply(&[[a, b, c], [d, e, f], [g, h, i]], &SRGB_TO_XYZ_D65);
    let gains = if raw.wb_coeffs[0].is_nan() {
        [1.0; 3]
    } else {
        [0, 1, 2].map(|color| raw.wb_coeffs[color])
    };
    let matrix = pseudo_inverse(normalize(to_camera));
    Some(matrix.map(|row| [0, 1, 2].map(|color| row[color] * gains[color])))
}

/// Brings colours that sRGB does not have, such as the light of violet LEDs, close
/// to its edge. They have negative parts; making those 0 would turn different
/// colours into the same one.
///
/// Works on how far each part is below the highest one: 0 for grey, 1 at the edge of
/// sRGB. The formula is the one of the ACES gamut compression.
fn compress_gamut(color: [f32; 3]) -> [f32; 3] {
    /// Less colourful ones stay as they are.
    const START: f32 = 0.8;
    /// This one ends up at the edge.
    const LIMIT: f32 = 1.4;
    const POWER: f32 = 1.2;
    let high = color.into_iter().fold(0.0, f32::max);
    if high <= 0.0 {
        return [0.0; 3];
    }
    let scale =
        (LIMIT - START) / (((1.0 - START) / (LIMIT - START)).powf(-POWER) - 1.0).powf(1.0 / POWER);
    color.map(|value| {
        let distance = (high - value) / high;
        if distance <= START {
            return value;
        }
        let above = (distance - START) / scale;
        let distance = START + scale * above / (1.0 + above.powf(POWER)).powf(1.0 / POWER);
        (high * (1.0 - distance)).max(0.0)
    })
}

fn decode(path: &Path) -> Result<Photo, String> {
    let source = RawSource::new(path).map_err(|e| e.to_string())?;
    let decoder = rawler::get_decoder(&source).map_err(|e| e.to_string())?;
    let params = RawDecodeParams::default();
    let mut raw = decoder
        .raw_image(&source, &params, false)
        .map_err(|e| e.to_string())?;

    if let RawPhotometricInterpretation::Cfa(config) = &raw.photometric
        && config.cfa.width != 2
    {
        return Err("This sensor type (such as Fuji X-Trans) is not supported yet.".to_owned());
    }

    // `raw.orientation` is always Normal in rawler 0.7, so read the metadata.
    let metadata = decoder.raw_metadata(&source, &params).ok();
    let curve = metadata.as_ref().map_or(DEFAULT_CURVE, |metadata| {
        tone_curve(&metadata.make, &metadata.model)
    });
    let orientation = metadata
        .as_ref()
        .and_then(|metadata| metadata.exif.orientation)
        .map_or(Orientation::Normal, Orientation::from_u16);

    raw.apply_scaling().map_err(|e| e.to_string())?;
    limit_highlights(&mut raw);

    let image = develop(&raw)?;

    let (width, height) = (image.dim().w, image.dim().h);
    let pixels = match image {
        Intermediate::ThreeColor(image) => image.data,
        Intermediate::Monochrome(image) => image.data.iter().map(|&v| [v; 3]).collect(),
        Intermediate::FourColor(_) => {
            return Err("There is no colour profile for this camera.".to_owned());
        }
    };
    let lens = match &metadata {
        // Others may have been corrected already.
        Some(metadata) if matches!(raw.photometric, RawPhotometricInterpretation::Cfa(_)) => {
            lens::find(&source, metadata, (width, height), srgb_to_camera(&raw))
        }
        _ => Err("There is no lens data in this photo"),
    };
    Ok(Photo {
        width,
        height,
        pixels,
        orientation,
        curve,
        has_curve: false,
        lens,
        can_denoise: can_denoise(&raw),
    })
}

/// The inverse of what rawler does after the white balance.
fn srgb_to_camera(raw: &RawImage) -> [[f32; 3]; 3] {
    match raw.color_matrix.get(&Illuminant::D65).map(Vec::as_slice) {
        Some(&[a, b, c, d, e, f, g, h, i]) => normalize(multiply(
            &[[a, b, c], [d, e, f], [g, h, i]],
            &SRGB_TO_XYZ_D65,
        )),
        _ => IDENTITY,
    }
}

/// Makes overexposed areas white.
///
/// There, all colours have the same value, so the white balance would turn them
/// pink. All other areas keep their colours, even if they are bright.
fn limit_highlights(raw: &mut RawImage) {
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return;
    };
    let gains = [0, 1, 2].map(|color| raw.wb_coeffs[color]);
    if !config.cfa.is_rgb() || !gains.iter().all(|gain| *gain > 0.0) {
        return;
    }
    let lowest = gains.into_iter().fold(f32::INFINITY, f32::min);
    let (width, height) = (raw.width, raw.height);
    if let RawImageData::Float(pixels) = &mut raw.data {
        let source = pixels.clone();
        let rows = pixels.par_chunks_exact_mut(width).enumerate();
        rows.for_each(|(y, row)| {
            // The pattern repeats after two pixels.
            let colors = [0, 1].map(|y| [0, 1].map(|x| config.cfa.color_at(y, x)));
            let near_rows = y.saturating_sub(1)..(y + 2).min(height);
            for (x, value) in row.iter_mut().enumerate() {
                // Most are too dark to be limited, which saves a lot of time.
                let color = colors[y % 2][x % 2];
                if *value * gains[color] <= lowest {
                    continue;
                }
                // The other colours were only measured next to it.
                let mut highest = [0.0_f32; 3];
                for y in near_rows.clone() {
                    for x in x.saturating_sub(1)..(x + 2).min(width) {
                        let color = colors[y % 2][x % 2];
                        highest[color] = highest[color].max(source[y * width + x]);
                    }
                }
                *value = limit_highlight(*value, color, highest, gains);
            }
        });
    }
}

/// Limits a value of the sensor to what is white after the white balance, as far as
/// another colour is overexposed. `near` has all colours at that place.
fn limit_highlight(value: f32, color: usize, near: [f32; 3], gains: [f32; 3]) -> f32 {
    (0..3).fold(value, |value, other| {
        let limit = gains[other] / gains[color];
        if limit >= 1.0 || value <= limit {
            return value;
        }
        let t = ((near[other] - 0.85) / (0.98 - 0.85)).clamp(0.0, 1.0);
        value + (limit - value) * t * t * (3.0 - 2.0 * t)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overexposed_areas_are_white_after_white_balance() {
        for gains in [[2.5, 1.0, 1.5], [0.9, 1.0, 2.0]] {
            let white = [0, 1, 2].map(|i| limit_highlight(1.0, i, [1.0; 3], gains) * gains[i]);
            assert!(white.iter().all(|v| (v - white[0]).abs() < 1e-6));
        }
    }

    #[test]
    fn bright_colors_are_not_limited() {
        // A wall in the light of violet LEDs.
        let (near, gains) = ([0.16, 0.26, 0.62], [1.66, 1.0, 2.35]);
        for color in 0..3 {
            assert_eq!(
                limit_highlight(near[color], color, near, gains),
                near[color]
            );
        }
        // Even if blue is overexposed, as it is not the first one to be.
        assert_eq!(limit_highlight(1.0, 2, [0.3, 0.5, 1.0], gains), 1.0);
    }

    #[test]
    fn colors_outside_of_srgb_stay_different() {
        for color in [[0.0; 3], [0.5; 3], [1.0, 0.5, 0.3], [2.0, 1.5, 1.8]] {
            assert_eq!(compress_gamut(color), color);
        }
        let violet = compress_gamut([0.02, -0.23, 1.94]);
        let blue = compress_gamut([-0.23, 0.02, 1.94]);
        assert!(violet[0] > violet[1] && violet[1] > 0.0, "{violet:?}");
        assert!(blue[1] > blue[0] && blue[0] > 0.0, "{blue:?}");
        // No jump where a colour gets brighter than white.
        let [below, above] = [0.999, 1.001].map(|v| compress_gamut([0.01 * v, -0.12 * v, v]));
        assert!(below.iter().zip(above).all(|(a, b)| (a - b).abs() < 0.01));
    }
}
