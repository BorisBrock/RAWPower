//! Finds out how to correct the distortion, dark corners and colour fringes of
//! a lens, from data of the camera and the lensfun database.
//!
//! The conversion of Sony's table is based on LightCraft and craft-libs,
//! see licenses/LightCraft-MIT.txt.

use rawler::{
    decoders::RawMetadata,
    formats::tiff::{IFD, Value},
    rawsource::RawSource,
    tags::{ExifTag, TiffCommonTag},
};

use crate::lensfun::{self, Shot};

/// Distances from the middle for which there is a correction. The first is the
/// middle, the last one the corner. This way, it has all 16 of Sony's.
pub const KNOTS: usize = 61;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Source {
    Camera,
    Database,
}

/// How to correct a photo. Distances are 1 in the corners.
#[derive(Clone, Debug)]
pub struct Lens {
    /// The name in the database, if it was found there.
    pub name: Option<String>,
    /// For each distance in the corrected photo, the one in the original,
    /// divided by it.
    pub distortion: Option<[f32; KNOTS]>,
    pub distortion_source: Source,
    /// For each distance in the original, those of red and blue, divided by it.
    pub fringes: Option<[[f32; 2]; KNOTS]>,
    /// For each distance in the original, how much brighter it has to be.
    pub corners: Option<[f32; KNOTS]>,
    /// The camera has already made the corners brighter in the RAW data.
    pub has_bright_corners: bool,
}

/// What the user adds to that, or uses instead of it. From -1 to 1, and 0 changes nothing.
#[derive(Clone, Copy, Debug, Default)]
pub struct Manual {
    /// Positive if lines are bent outwards, like a barrel.
    pub distortion: f64,
    pub red: f64,
    pub blue: f64,
}

/// How much closer to the middle the corners are at most, before the photo fills the frame again.
const MAX_BEND: f64 = 0.15;
/// How much larger or smaller red and blue are at most: 11 pixels in the corners of a photo
/// with 24 megapixels.
const MAX_FRINGE: f64 = 0.003;

impl Manual {
    /// The distortion together with that of the lens, if it is corrected.
    pub fn bend(&self, own: Option<[f32; KNOTS]>, size: (f64, f64)) -> Option<[f32; KNOTS]> {
        if self.distortion == 0.0 {
            return own;
        }
        let strength = -MAX_BEND * self.distortion;
        let both = |distance: f64| {
            let bent = 1.0 + strength * distance * distance;
            bent * own.map_or(1.0, |own| at_distance(&own, distance * bent))
        };
        fill(both, size).or(own)
    }

    /// The same for the places of red and blue.
    pub fn fringes(&self, own: [f32; 2]) -> [f32; 2] {
        let [red, blue] = [self.red, self.blue].map(|v| (1.0 + MAX_FRINGE * v) as f32);
        [own[0] * red, own[1] * blue]
    }
}

/// Goes on evenly behind the corners, as filling the frame may need what is there.
fn at_distance(table: &[f32; KNOTS], distance: f64) -> f64 {
    let at = distance.max(0.0) * (KNOTS - 1) as f64;
    let i = (at as usize).min(KNOTS - 2);
    let (a, b) = (f64::from(table[i]), f64::from(table[i + 1]));
    a + (b - a) * (at - i as f64)
}

pub const IDENTITY: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

pub fn knots<T>(at: impl Fn(f64) -> T) -> [T; KNOTS] {
    std::array::from_fn(|i| at(i as f64 / (KNOTS - 1) as f64))
}

/// `size` is that of the photo in pixels, before rotation. Fails with an
/// explanation for the user.
pub fn find(
    source: &RawSource,
    metadata: &RawMetadata,
    size: (usize, usize),
) -> Result<Lens, &'static str> {
    let exif = &metadata.exif;
    let number = |value: &Option<rawler::formats::tiff::Rational>| {
        let value = value.as_ref().filter(|value| value.d != 0)?;
        let value = f64::from(value.n) / f64::from(value.d);
        (value > 0.0).then_some(value)
    };
    let focal = number(&exif.focal_length);
    let tags = Tags::read(source);
    // Larger if the camera uses only a part of its sensor.
    let crop_factor = (tags.focal_length_35mm).and_then(|full| Some(f64::from(full) / focal?));

    let mut lens = Lens {
        name: None,
        distortion: None,
        distortion_source: Source::Database,
        fringes: None,
        corners: None,
        has_bright_corners: false,
    };
    let mut problem = "This photo does not tell its lens";
    if let Some(focal) = focal {
        let shot = Shot {
            focal,
            aperture: number(&exif.fnumber),
            distance: number(&exif.subject_distance),
            crop_factor,
            size: (size.0 as f64, size.1 as f64),
        };
        let own = metadata.lens.as_ref();
        let names = [
            exif.lens_model.as_deref(),
            own.map(|lens| lens.lens_name.as_str()),
        ];
        let make = exif.lens_make.as_deref();
        let camera = (metadata.make.as_str(), metadata.model.as_str());
        match lensfun::databases().find_map(|database| database.find(camera, make, &names)) {
            Some((camera, found)) => {
                found.correct(camera, &shot, &mut lens);
                problem = "The lens database has no data for this photo";
            }
            None if names.iter().flatten().any(|name| !name.trim().is_empty()) => {
                problem = "This lens is not in the lens database";
            }
            None => {}
        }
    }
    if tags.sony_corners {
        lens.corners = None;
        lens.has_bright_corners = true;
    }
    // The table of the camera also considers the focus.
    let whole_sensor = crop_factor.is_none_or(|factor| factor < 1.2);
    if let Some(table) = &tags.sony_distortion
        && whole_sensor
        && let Some(distortion) = sony_distortion(&metadata.model, table, size)
    {
        lens.distortion = Some(distortion);
        lens.distortion_source = Source::Camera;
    }
    let useful = lens.distortion.is_some() || lens.fringes.is_some() || lens.corners.is_some();
    if useful { Ok(lens) } else { Err(problem) }
}

/// The focal length that shows the same on 35 mm film, if the photo tells enough.
pub fn film_focal(source: &RawSource, metadata: &RawMetadata) -> Option<f64> {
    if let Some(focal) = Tags::read(source).focal_length_35mm {
        return Some(f64::from(focal));
    }
    let focal = metadata.exif.focal_length.as_ref()?;
    let factor = lensfun::databases()
        .find_map(|database| database.crop_factor(&metadata.make, &metadata.model))?;
    (focal.n > 0 && focal.d != 0).then(|| f64::from(focal.n) / f64::from(focal.d) * factor)
}

/// The same, if it is in the EXIF data. `root` is the directory above that.
pub fn saved_film_focal(root: &IFD) -> Option<u16> {
    let exif = root.get_sub_ifd_all(ExifTag::ExifOffset).into_iter();
    let mut entries = exif
        .flatten()
        .filter_map(|ifd| ifd.get_entry(ExifTag::FocalLengthIn35mmFormat));
    entries.find_map(|entry| match &entry.value {
        Value::Short(values) => values.first().copied().filter(|value| *value > 0),
        _ => None,
    })
}

/// What rawler does not read.
#[derive(Default)]
struct Tags {
    focal_length_35mm: Option<u16>,
    sony_distortion: Option<Vec<i16>>,
    /// Whether "Shading Comp." was on. Then the RAW data has been multiplied:
    /// towards the corners, more and more values never occur.
    sony_corners: bool,
}

impl Tags {
    /// Empty for files that are not based on TIFF.
    fn read(source: &RawSource) -> Self {
        let Ok(root) = IFD::new_root(&mut source.reader(), 0) else {
            return Self::default();
        };
        let directories = |tag: u16| root.get_sub_ifd_all(tag).into_iter().flatten();
        let mut corners = directories(TiffCommonTag::SubIFDs.into())
            .filter_map(|ifd| ifd.entries().get(&SONY_CORNERS));
        let mut distortion = directories(TiffCommonTag::SubIFDs.into())
            .filter_map(|ifd| ifd.get_entry(ExifTag::DistortionCorrParams));
        Self {
            focal_length_35mm: saved_film_focal(&root),
            sony_distortion: distortion.find_map(|entry| match &entry.value {
                Value::SShort(values) => Some(values.clone()),
                _ => None,
            }),
            sony_corners: corners.any(|entry| match &entry.value {
                // Off, or not available.
                Value::Short(values) => !matches!(values[..], [] | [256] | [511]),
                _ => false,
            }),
        }
    }
}

/// Setting for the dark corners.
const SONY_CORNERS: u16 = 0x7031;

/// The table is the number of its values, and then how far the distance has to
/// change, from the middle to the corner.
fn sony_distortion(model: &str, table: &[i16], size: (usize, usize)) -> Option<[f32; KNOTS]> {
    /// Others may use a different scale. Their distortion comes from the
    /// database, until somebody has compared them with JPEGs of the camera.
    const TESTED: [&str; 2] = ["ILCE-7M3", "ILCE-7RM4A"];
    let (count, values) = table.split_first()?;
    let (long, short) = (size.0.max(size.1) as f64, size.0.min(size.1) as f64);
    let valid = TESTED.contains(&model)
        && *count == 16
        && values.len() == 16
        && values.iter().all(|value| value.abs() <= 4096)
        && (long / short - 1.5).abs() < 0.005;
    if !valid {
        return None;
    }
    let scale = |distance: f64| {
        let at = distance.clamp(0.0, 1.0) * 15.0;
        let i = (at as usize).min(14);
        let (a, b) = (f64::from(values[i]), f64::from(values[i + 1]));
        1.0 + (a + (b - a) * (at - i as f64)) / 16384.0
    };
    // Zoomed so that the photo just fills the frame, like the camera does it.
    let largest = border(size).map(scale).fold(f64::MIN, f64::max);
    let distortion = knots(|distance| scale(distance) / largest);
    is_smooth(&distortion).then(|| distortion.map(|value| value as f32))
}

/// Distances of points on the edges of a photo, from the closest to the corner.
fn border(size: (usize, usize)) -> impl Iterator<Item = f64> {
    let (width, height) = (size.0 as f64, size.1 as f64);
    let closest = width.min(height) / width.hypot(height);
    (0..=300).map(move |i| closest + (1.0 - closest) * f64::from(i) / 300.0)
}

/// Whether what is farther outside stays there.
fn is_smooth(distortion: &[f64; KNOTS]) -> bool {
    let place = |i: usize| i as f64 * distortion[i];
    (1..KNOTS).all(|i| distortion[i].is_finite() && place(i) > place(i - 1))
}

/// Zooms a distortion so that the photo just fills the frame. `scale` tells the
/// distance in the original for one in the corrected photo, divided by it.
pub fn fill(scale: impl Fn(f64) -> f64, size: (f64, f64)) -> Option<[f32; KNOTS]> {
    let zoomed = |distance: f64, zoom: f64| scale(distance / zoom) / zoom;
    let largest = |zoom: f64| {
        let border = border((size.0 as usize, size.1 as usize));
        border.map(|at| zoomed(at, zoom)).fold(f64::MIN, f64::max)
    };
    let (mut low, mut high) = (0.7, 1.4);
    if !(largest(low) > 1.0 && largest(high) < 1.0) {
        return None;
    }
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if largest(middle) > 1.0 {
            low = middle;
        } else {
            high = middle;
        }
    }
    let distortion = knots(|distance| zoomed(distance, high));
    is_smooth(&distortion).then(|| distortion.map(|value| value as f32))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// From a photo with the FE 55mm F1.8.
    const TABLE: [i16; 17] = [
        16, -4, 1, 10, 22, 39, 59, 83, 109, 137, 167, 198, 227, 253, 274, 288, 288,
    ];

    #[test]
    fn sony_tables_fill_the_frame() {
        let distortion = sony_distortion("ILCE-7M3", &TABLE, (6000, 4000)).unwrap();
        // The table has its largest value there.
        assert!((distortion[KNOTS - 1] - 1.0).abs() < 1e-6);
        let expected = (1.0 - 4.0 / 16384.0) / (1.0 + 288.0 / 16384.0);
        assert!((distortion[0] - expected as f32).abs() < 1e-6);
        // Portrait photos are stored in landscape format, but others may not be.
        let portrait = sony_distortion("ILCE-7M3", &TABLE, (4000, 6000));
        assert_eq!(portrait.unwrap(), distortion);
    }

    #[test]
    fn unknown_tables_are_not_used() {
        let size = (6000, 4000);
        assert!(sony_distortion("ILCE-7M4", &TABLE, size).is_none());
        assert!(sony_distortion("ILCE-7M3", &TABLE, (6000, 3376)).is_none());
        assert!(sony_distortion("ILCE-7M3", &TABLE[..12], size).is_none());
        assert!(sony_distortion("ILCE-7M3", &[], size).is_none());
        let mut old = TABLE;
        old[0] = 11;
        assert!(sony_distortion("ILCE-7M3", &old, size).is_none());
    }

    #[test]
    fn manual_distortion_is_added_to_that_of_the_lens() {
        let size = (6000.0, 4000.0);
        let manual = |distortion: f64| Manual {
            distortion,
            ..Manual::default()
        };
        let lenses = [-0.1, 0.0, 0.1].map(|k| fill(|r| 1.0 + k * r * r, size).unwrap());
        for own in [None].into_iter().chain(lenses.map(Some)) {
            assert_eq!(manual(0.0).bend(own, size), own);
            for step in (-100..=100).filter(|step| *step != 0) {
                let bent = manual(f64::from(step) / 100.0).bend(own, size).unwrap();
                // Otherwise, it was too strong, and nothing was added.
                assert_ne!(Some(bent), own, "{step}");
                let at = |distance: f64| at_distance(&bent, distance);
                let largest = border((6000, 4000)).map(at).fold(0.0, f64::max);
                assert!((largest - 1.0).abs() < 2e-3, "{step}: {largest}");
            }
            // The first step is a small one.
            let first = manual(0.01).bend(own, size).unwrap();
            let own = own.unwrap_or([1.0; KNOTS]);
            assert!((0..KNOTS).all(|i| (first[i] - own[i]).abs() < 0.003));
        }
        // Pulls the corners of a barrel outwards.
        let barrel = manual(1.0).bend(None, size).unwrap();
        assert!(barrel[KNOTS - 1] < barrel[0]);
    }

    #[test]
    fn both_kinds_of_distortion_fill_the_frame() {
        for strength in [-0.08, 0.08] {
            let size = (6000.0, 4000.0);
            let filled = fill(|r| 1.0 + strength * r * r, size).unwrap();
            let at = |distance: f64| f64::from(filled[(distance * 60.0).round() as usize]);
            let largest = border((6000, 4000)).map(at).fold(0.0, f64::max);
            assert!((largest - 1.0).abs() < 2e-3, "{largest}");
        }
        // Would fold the photo.
        assert!(fill(|r| 1.2 - r * r, (6000.0, 4000.0)).is_none());
    }
}
