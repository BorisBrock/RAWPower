//! Loads photos: camera RAW files, and JPEGs with the help of `jpeg`.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

use rawler::{
    Orientation,
    decoders::RawDecodeParams,
    imgop::{
        develop::{Intermediate, ProcessingStep, RawDevelop},
        matrix::{multiply, normalize},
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

    // Everything but the sRGB curve: the shader needs linear light.
    let mut develop = RawDevelop::default();
    let done = [ProcessingStep::Rescale, ProcessingStep::SRgb];
    develop.steps.retain(|step| !done.contains(step));
    let image = develop
        .develop_intermediate(&raw)
        .map_err(|e| e.to_string())?;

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
/// pink. This limits each colour to what is white after the white balance.
fn limit_highlights(raw: &mut RawImage) {
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return;
    };
    let gains = [0, 1, 2].map(|color| raw.wb_coeffs[color]);
    if !config.cfa.is_rgb() || !gains.iter().all(|gain| *gain > 0.0) {
        return;
    }
    let limits = highlight_limits(gains);
    let width = raw.width;
    if let RawImageData::Float(pixels) = &mut raw.data {
        let rows = pixels.par_chunks_exact_mut(width).enumerate();
        rows.for_each(|(y, row)| {
            // The pattern repeats after two pixels.
            let limits = [0, 1].map(|x| limits[config.cfa.color_at(y, x)]);
            for (x, value) in row.iter_mut().enumerate() {
                *value = value.min(limits[x % 2]);
            }
        });
    }
}

fn highlight_limits(gains: [f32; 3]) -> [f32; 3] {
    let lowest = gains.into_iter().fold(f32::INFINITY, f32::min);
    gains.map(|gain| lowest / gain)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overexposed_areas_are_white_after_white_balance() {
        for gains in [[2.5, 1.0, 1.5], [0.9, 1.0, 2.0]] {
            let limits = highlight_limits(gains);
            let white = [0, 1, 2].map(|i| 1.07_f32.min(limits[i]) * gains[i]);
            assert!(white.iter().all(|v| (v - white[0]).abs() < 1e-6));
            assert!(limits.iter().all(|limit| *limit <= 1.0));
        }
    }
}
