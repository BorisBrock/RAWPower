//! Loads camera RAW files.

use std::{
    panic::{AssertUnwindSafe, catch_unwind},
    path::Path,
};

use rawler::{
    Orientation,
    decoders::RawDecodeParams,
    imgop::develop::{Intermediate, ProcessingStep, RawDevelop},
    rawimage::RawPhotometricInterpretation,
    rawsource::RawSource,
};

/// A demosaiced photo in linear sRGB, not yet rotated.
pub struct Photo {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 3]>,
    pub orientation: Orientation,
}

pub fn load(path: &Path) -> Result<Photo, String> {
    // Some unusual files make rawler panic; that must not end the app.
    catch_unwind(AssertUnwindSafe(|| decode(path)))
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
    let raw = decoder
        .raw_image(&source, &params, false)
        .map_err(|e| e.to_string())?;

    if let RawPhotometricInterpretation::Cfa(config) = &raw.photometric
        && config.cfa.width != 2
    {
        return Err("This sensor type (such as Fuji X-Trans) is not supported yet.".to_owned());
    }

    // `raw.orientation` is always Normal in rawler 0.7, so read the metadata.
    let orientation = decoder
        .raw_metadata(&source, &params)
        .ok()
        .and_then(|metadata| metadata.exif.orientation)
        .map_or(Orientation::Normal, Orientation::from_u16);

    // Everything but the sRGB curve: the shader needs linear light.
    let mut develop = RawDevelop::default();
    develop.steps.retain(|step| *step != ProcessingStep::SRgb);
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
    Ok(Photo {
        width,
        height,
        pixels,
        orientation,
    })
}
