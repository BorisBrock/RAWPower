//! Loads JPEG files, which the camera has already developed.

use std::{fs, io::Cursor, path::Path};

use image::{DynamicImage, ImageDecoder, RgbImage, codecs::jpeg::JpegDecoder, metadata};
use rawler::Orientation;
use rayon::prelude::*;

use crate::{
    copies,
    lens::IDENTITY,
    preview::find_previews,
    profile::{ColorSpace, SRGB, ToneCurve, tone_curve},
    raw::Photo,
    variants::original,
};

pub fn is_jpeg(path: &Path) -> bool {
    let path = original(path);
    let extension = path.extension().and_then(|ext| ext.to_str());
    extension.is_some_and(|ext| ["jpg", "jpeg"].iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// Not yet rotated, and in its own colour space.
pub struct Jpeg {
    pub image: RgbImage,
    pub orientation: metadata::Orientation,
    pub space: &'static ColorSpace,
    pub curve: ToneCurve,
}

pub fn read(path: &Path) -> Result<Jpeg, String> {
    let bytes = fs::read(&*copies::fetch(path)).map_err(|e| e.to_string())?;
    let mut decoder = JpegDecoder::new(Cursor::new(&bytes)).map_err(|e| e.to_string())?;
    let exif = decoder.exif_metadata().ok().flatten().unwrap_or_default();
    // EXIF data has the same structure as RAW files.
    let tags = find_previews(&mut Cursor::new(exif)).unwrap_or_default();
    let orientation = decoder.orientation();
    Ok(Jpeg {
        orientation: orientation.unwrap_or(metadata::Orientation::NoTransforms),
        space: color_space(&mut decoder).or(tags.space).unwrap_or(&SRGB),
        curve: tone_curve(&tags.make, &tags.model),
        image: DynamicImage::from_decoder(decoder)
            .map_err(|e| e.to_string())?
            .into_rgb8(),
    })
}

/// The one of the ICC profile, if there is any.
pub fn color_space(decoder: &mut impl ImageDecoder) -> Option<&'static ColorSpace> {
    let profile = decoder.icc_profile().ok().flatten()?;
    Some(ColorSpace::from_icc(&profile).unwrap_or(&SRGB))
}

/// EXIF data and size, without decoding the photo.
pub fn header(path: &Path) -> Option<(Vec<u8>, (u32, u32))> {
    let bytes = fs::read(&*copies::fetch(path)).ok()?;
    let mut decoder = JpegDecoder::new(Cursor::new(&bytes)).ok()?;
    let exif = decoder.exif_metadata().ok().flatten().unwrap_or_default();
    Some((exif, decoder.dimensions()))
}

pub fn load(path: &Path) -> Result<Photo, String> {
    let jpeg = read(path)?;
    let to_linear = jpeg.space.to_linear();
    let pixels = jpeg.image.par_chunks_exact(3);
    Ok(Photo {
        width: jpeg.image.width() as usize,
        height: jpeg.image.height() as usize,
        pixels: pixels.map(|p| to_linear([p[0], p[1], p[2]])).collect(),
        orientation: Orientation::from_u16(jpeg.orientation.to_exif().into()),
        curve: jpeg.curve,
        has_curve: true,
        is_raw: false,
        kelvin: None,
        lens: Err("Cameras have corrected their JPEGs already"),
        to_camera: IDENTITY,
        can_denoise: Err("Only works with RAW photos"),
    })
}
