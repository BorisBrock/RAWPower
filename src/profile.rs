//! What is known about cameras and colour spaces.
//!
//! To support another one, add it to `CAMERAS` or `COLOR_SPACES`.

use image::RgbImage;
use rayon::prelude::*;

/// Brightens the midtones and softens the highlights, like cameras do for their
/// JPEGs. Black and white stay as they are. The shader has the same formula.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ToneCurve {
    pub power: f32,
    pub middle: f32,
}

impl ToneCurve {
    /// The brightness on the screen for one in the photo, both linear.
    pub fn apply(self, value: f32) -> f32 {
        let value = value.max(0.0).powf(self.power);
        (1.0 + self.middle) * value / (value + self.middle)
    }

    /// The opposite.
    pub fn invert(self, value: f32) -> f32 {
        let value = value.clamp(0.0, 1.0);
        (self.middle * value / (1.0 + self.middle - value)).powf(1.0 / self.power)
    }

    /// `NATURAL` for a photo that the camera shows with this curve. The same for most photos, so
    /// that those of a series fit together. Some cameras expose less to protect the highlights,
    /// and brighten the photo later, which this has to do as well.
    pub fn natural(self) -> Self {
        let stops = (NATURAL.invert(0.18) / self.invert(0.18)).log2();
        let missing = stops - stops.clamp(0.0, USUALLY_BRIGHTER);
        Self {
            middle: NATURAL.middle * (-missing * NATURAL.power).exp2(),
            ..NATURAL
        }
    }
}

/// The look that RAW photos start with: more contrast and deeper shadows than most cameras give
/// their JPEGs. Fitted to what Capture One makes of unedited photos.
const NATURAL: ToneCurve = ToneCurve {
    power: 1.5,
    middle: 0.125,
};
/// Cameras show their photos up to that many stops brighter than `NATURAL`, also because they
/// brighten shadows in some of them.
const USUALLY_BRIGHTER: f32 = 0.6;

struct Camera {
    /// Start of the manufacturer's name; upper and lower case are the same.
    make: &'static str,
    /// End of the model's name, as some files put the manufacturer before it.
    /// Empty for all other models of the manufacturer.
    model: &'static str,
    curve: ToneCurve,
}

const CAMERAS: &[Camera] = &[
    // The average of many JPEGs with the creative style "Standard".
    Camera {
        make: "Sony",
        model: "ILCE-7M3",
        curve: ToneCurve {
            power: 1.6,
            middle: 0.07,
        },
    },
];

/// For cameras that are not in the list.
pub const DEFAULT_CURVE: ToneCurve = ToneCurve {
    power: 1.55,
    middle: 0.1,
};

pub fn tone_curve(make: &str, model: &str) -> ToneCurve {
    find_camera(CAMERAS, make, model).map_or(DEFAULT_CURVE, |camera| camera.curve)
}

fn find_camera<'a>(cameras: &'a [Camera], make: &str, model: &str) -> Option<&'a Camera> {
    let (make, model) = (make.trim().to_lowercase(), model.trim().to_lowercase());
    cameras
        .iter()
        .filter(|camera| make.starts_with(&camera.make.to_lowercase()))
        .filter(|camera| model.ends_with(&camera.model.to_lowercase()))
        // The most specific one.
        .max_by_key(|camera| camera.model.len())
}

#[derive(Debug, PartialEq)]
enum Transfer {
    Srgb,
    Gamma(f32),
}

/// How the numbers in a JPEG are meant.
#[derive(Debug, PartialEq)]
pub struct ColorSpace {
    /// Part of the name in ICC profiles.
    name: &'static str,
    transfer: Transfer,
    /// Rows of the matrix from linear light to linear sRGB.
    to_srgb: [[f32; 3]; 3],
}

pub static SRGB: ColorSpace = ColorSpace {
    name: "sRGB",
    transfer: Transfer::Srgb,
    to_srgb: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
};

pub static ADOBE_RGB: ColorSpace = ColorSpace {
    name: "Adobe RGB",
    transfer: Transfer::Gamma(563.0 / 256.0),
    to_srgb: [
        [1.39836, -0.39836, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, -0.04293, 1.04293],
    ],
};

/// Used by many phones.
static DISPLAY_P3: ColorSpace = ColorSpace {
    name: "Display P3",
    transfer: Transfer::Srgb,
    to_srgb: [
        [1.22494, -0.22494, 0.0],
        [-0.04206, 1.04206, 0.0],
        [-0.01964, -0.07864, 1.09828],
    ],
};

static COLOR_SPACES: [&ColorSpace; 3] = [&SRGB, &ADOBE_RGB, &DISPLAY_P3];

impl ColorSpace {
    /// Recognises an ICC profile by its name.
    pub fn from_icc(profile: &[u8]) -> Option<&'static Self> {
        // Newer profiles store names as UTF-16, with a zero before each letter.
        let text: Vec<u8> = profile.iter().copied().filter(|b| *b != 0).collect();
        let contains = |name: &str| text.windows(name.len()).any(|part| part == name.as_bytes());
        COLOR_SPACES.into_iter().find(|space| contains(space.name))
    }

    /// Returns a function that converts pixels to linear sRGB. Colours outside
    /// of sRGB get values below 0 or above 1.
    pub fn to_linear(&self) -> impl Fn([u8; 3]) -> [f32; 3] + Sync {
        let table: [f32; 256] = std::array::from_fn(|i| {
            let value = i as f32 / 255.0;
            match self.transfer {
                Transfer::Gamma(gamma) => value.powf(gamma),
                Transfer::Srgb if value <= 0.04045 => value / 12.92,
                Transfer::Srgb => ((value + 0.055) / 1.055).powf(2.4),
            }
        });
        let matrix = self.to_srgb;
        move |pixel| {
            let [r, g, b] = pixel.map(|v| table[usize::from(v)]);
            matrix.map(|row| row[0] * r + row[1] * g + row[2] * b)
        }
    }

    pub fn convert_to_srgb(&self, image: &mut RgbImage) {
        if *self == SRGB {
            return;
        }
        let to_linear = self.to_linear();
        image.par_chunks_exact_mut(3).for_each(|pixel| {
            let linear = to_linear([pixel[0], pixel[1], pixel[2]]);
            pixel.copy_from_slice(&linear.map(|v| {
                let v = v.clamp(0.0, 1.0);
                let v = if v <= 0.0031308 {
                    v * 12.92
                } else {
                    1.055 * v.powf(1.0 / 2.4) - 0.055
                };
                (v * 255.0).round() as u8
            }));
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_most_specific_camera_is_used() {
        let camera = |make, model, power| Camera {
            make,
            model,
            curve: ToneCurve { power, middle: 0.1 },
        };
        let cameras = [
            camera("Nikon", "Z 6", 1.0),
            camera("Nikon", "", 2.0),
            camera("Canon", "EOS R5", 3.0),
        ];
        let power = |make, model| find_camera(&cameras, make, model).map(|c| c.curve.power);
        assert_eq!(power("NIKON CORPORATION", "NIKON Z 6"), Some(1.0));
        assert_eq!(power("Nikon", "Z 6"), Some(1.0));
        assert_eq!(power("NIKON CORPORATION", "NIKON Z 6_2"), Some(2.0));
        assert_eq!(power("Canon", "Canon EOS R5"), Some(3.0));
        assert_eq!(power("Canon", "Canon EOS R6"), None);
        assert_eq!(tone_curve("", ""), DEFAULT_CURVE);
        assert!(find_camera(CAMERAS, "SONY", "ILCE-7M3").is_some());
    }

    #[test]
    fn the_natural_look_only_follows_unusual_cameras() {
        for (power, middle) in [(1.55, 0.1), (1.6, 0.07), (1.46, 0.092), (1.61, 0.049)] {
            assert_eq!(ToneCurve { power, middle }.natural(), NATURAL);
        }
        // Two stops darker in the RAW file.
        let darker = ToneCurve {
            power: 1.6,
            middle: 0.07 / 2_f32.powf(2.0 * 1.6),
        };
        let gain = NATURAL.invert(0.18) / darker.natural().invert(0.18);
        assert!((1.3..2.0).contains(&gain.log2()), "{gain}");
        assert!((darker.natural().apply(1.0) - 1.0).abs() < 1e-6);
    }

    #[test]
    fn color_spaces_keep_grey_and_are_found_by_name() {
        for space in COLOR_SPACES {
            for row in space.to_srgb {
                assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-4, "{space:?}");
            }
        }
        let utf16: Vec<u8> = "Display P3".bytes().flat_map(|b| [0, b]).collect();
        assert_eq!(ColorSpace::from_icc(&utf16), Some(&DISPLAY_P3));
        let name = b"..Adobe RGB (1998)..";
        assert_eq!(ColorSpace::from_icc(name), Some(&ADOBE_RGB));
        assert_eq!(ColorSpace::from_icc(b"unknown"), None);

        // Calculated by hand.
        let mut image = RgbImage::from_pixel(1, 1, image::Rgb([144, 200, 78]));
        ADOBE_RGB.convert_to_srgb(&mut image);
        assert_eq!(image.get_pixel(0, 0).0, [113, 201, 64]);
    }
}
