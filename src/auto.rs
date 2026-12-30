//! Finds a good starting point for the tone and color sliders and the vignette.
//!
//! The rules were tuned on about 180 photos that had also been edited by hand, see
//! concepts/auto-adjust.md. How bright a normal photo should be cannot be told from its
//! pixels, so only a clearly wrong exposure is corrected.

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    time::Duration,
};

use eframe::egui::Context;

use crate::{
    gpu::{Corners, GpuPhoto, Readback, Renderer},
    profile::ToneCurve,
    tools::{
        BLACKS, BRIGHTNESS, CONTRAST, EXPOSURE, HIGHLIGHTS, SATURATION, SHADOWS, VIBRANCE,
        VIGNETTE, Values, WHITES,
    },
};

/// While the GPU is still busy, look again after this time.
const POLL: Duration = Duration::from_millis(8);

/// All sliders it sets, some of them always to 0.
pub const ADJUSTED: [usize; 10] = [
    EXPOSURE, BRIGHTNESS, CONTRAST, HIGHLIGHTS, SHADOWS, WHITES, BLACKS, VIBRANCE, SATURATION,
    VIGNETTE,
];

// Lightness is that of CIELAB, from 0 to 100.

/// The average lightness of photos whose exposure stays as it is.
const DARKEST: f32 = 44.0;
const BRIGHTEST: f32 = 50.0;
const MAX_STOPS: f32 = 2.5;
/// Dark photos that contain something bright are meant to be dark, such as a face next to a
/// candle. From the first to the second lightness, less and less is corrected.
const LIGHTS: [f32; 2] = [70.0, 100.0];
/// The exposure is not raised further once the brightest color gets this light. Otherwise,
/// vivid colors would be lost.
const LIGHTEST: f32 = 95.0;
/// If hardly anything is brighter, it is night.
const NIGHT: f32 = 15.0;
/// Highlights and shadows: from which lightness on, how much for each step beyond it, and
/// the limit.
const BRIGHT: [f32; 3] = [75.0, 2.5, 50.0];
const DARK: [f32; 3] = [18.0, 3.0, 20.0];
/// Whites and blacks go a part of the way to these.
const WHITE: f32 = 94.0;
const TO_WHITE: f32 = 0.4;
const BLACK: f32 = 2.0;
const TO_BLACK: f32 = 0.3;
const MAX_END: f32 = 50.0;
/// For pale photos. The most colorful ones, by their average chroma, get nothing.
const MORE_VIBRANCE: f32 = 20.0;
const MORE_SATURATION: f32 = 3.0;
const COLORFUL: [f32; 2] = [30.0, 45.0];
/// Below, the photo has no colors that could become stronger.
const GRAY: f32 = 0.5;
/// Leads the eye to the middle. The average gets this much lighter, as the corners get darker.
const DARKER_CORNERS: f32 = 15.0;
const LIGHTER: f32 = 2.0;

/// Brightness values the sliders are tried on.
const SAMPLES: usize = 600;
/// Halvings of the range in the search for a slider value; exact enough for its steps.
const TRIES: usize = 10;

/// What the light tools have to know about a photo.
#[derive(Clone, Copy)]
pub struct Tones {
    pub curve: ToneCurve,
    /// See `Surroundings`.
    pub white: f32,
}

impl Tones {
    fn of(photo: &GpuPhoto) -> Self {
        Self {
            curve: photo.curve(),
            white: photo.white(),
        }
    }
}

/// Measures photos on the GPU, without waiting for it.
pub struct Auto {
    renderer: Renderer,
    pending: Option<Pending>,
}

struct Pending {
    photo: PathBuf,
    tones: Tones,
    readback: Readback,
    ready: mpsc::Receiver<bool>,
}

impl Auto {
    pub fn new(renderer: Renderer) -> Self {
        Self {
            renderer,
            pending: None,
        }
    }

    /// `corners` are those of the cropped photo, as in `GpuPhoto::paint`, and `values` its
    /// edits.
    pub fn start(&mut self, path: &Path, photo: &GpuPhoto, corners: Corners, values: &Values) {
        // It always starts from the same point, so that using it twice changes nothing.
        let mut values = *values;
        clear(&mut values);
        let (readback, ready) = self.renderer.measure(photo, corners, &values.into());
        self.pending = Some(Pending {
            photo: path.to_owned(),
            tones: Tones::of(photo),
            readback,
            ready,
        });
    }

    /// The photo and what to do with it, once a few frames after `start`.
    pub fn result(&mut self, ctx: &Context) -> Option<(PathBuf, Adjustment)> {
        let pending = self.pending.as_ref()?;
        self.renderer.poll();
        match pending.ready.try_recv() {
            Ok(true) => {
                let pending = self.pending.take()?;
                let pixels = pixels(&pending.readback.pixels());
                Some((pending.photo, Adjustment::find(&pixels, pending.tones)))
            }
            Ok(false) | Err(mpsc::TryRecvError::Disconnected) => {
                self.pending = None;
                None
            }
            Err(mpsc::TryRecvError::Empty) => {
                ctx.request_repaint_after(POLL);
                None
            }
        }
    }
}

/// The same at once. Not for the thread of the user interface.
pub fn find(
    renderer: &Renderer,
    photo: &GpuPhoto,
    corners: Corners,
    values: &Values,
) -> Result<Adjustment, String> {
    let mut values = *values;
    clear(&mut values);
    let (readback, done) = renderer.measure(photo, corners, &values.into());
    if !renderer.wait(&done) {
        return Err("The graphics card could not measure the photo".to_owned());
    }
    Ok(Adjustment::find(
        &pixels(&readback.pixels()),
        Tones::of(photo),
    ))
}

fn clear(values: &mut Values) {
    for setting in ADJUSTED {
        values[setting] = 0.0;
    }
}

/// Without those outside of the photo, which a rotated crop can have.
fn pixels(bytes: &[u8]) -> Vec<[f32; 3]> {
    let (values, _) = bytes.as_chunks::<4>();
    let (pixels, _) = values.as_chunks::<4>();
    pixels
        .iter()
        .map(|pixel| pixel.map(f32::from_ne_bytes))
        .filter(|[.., inside]| *inside > 0.5)
        .map(|[r, g, b, _]| [r, g, b])
        .collect()
}

/// Slider values.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Adjustment {
    pub exposure: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub vibrance: f32,
    pub saturation: f32,
    pub vignette: f32,
}

impl Adjustment {
    /// For a small copy of the photo in linear light.
    pub fn find(pixels: &[[f32; 3]], tones: Tones) -> Self {
        let curve = tones.curve;
        let mut light: Vec<f32> = pixels.iter().map(|pixel| luminance(*pixel)).collect();
        let mut highest: Vec<f32> = pixels
            .iter()
            .map(|pixel| pixel.iter().copied().fold(0.0, f32::max))
            .collect();
        if light.is_empty() {
            return Self::default();
        }
        light.sort_by(f32::total_cmp);
        highest.sort_by(f32::total_cmp);
        // The tools never change the order, so all else stays sorted as well.
        let count = light.len().min(SAMPLES);
        let light: Vec<f32> = (0..count)
            .map(|i| light[(2 * i + 1) * light.len() / (2 * count)])
            .collect();
        let shown = |adjustment: &Self| -> Vec<f32> {
            let shown = light
                .iter()
                .map(|light| lightness(curve.apply(adjustment.light(*light, tones))));
            shown.collect()
        };

        let mut result = Self::default();
        let unedited = shown(&result);
        if part(&unedited, 0.99) < NIGHT {
            return result;
        }
        let average = mean(&unedited);
        // Saturated colors are bright as well, although their luminance is low. Lamps at night
        // are tiny.
        let lights = lightness(curve.apply(part(&highest, 0.995)));
        let highest = part(&highest, 0.99);
        let too_dark = (DARKEST - average).max(0.0) * (1.0 - smoothstep(LIGHTS, lights));
        let too_bright = (average - BRIGHTEST).max(0.0);
        let wanted = average + too_dark - too_bright + LIGHTER;
        let limit = search([0.0, MAX_STOPS], |stops| {
            lightness(curve.apply(highest * stops.exp2())) < LIGHTEST
        });
        let expose = |result: &Self| {
            let exposure = search([-MAX_STOPS, MAX_STOPS], |exposure| {
                mean(&shown(&Self {
                    exposure,
                    ..*result
                })) < wanted
            });
            exposure.min(limit)
        };
        result.exposure = expose(&result);

        let exposed = shown(&result);
        let [from, strength, limit] = BRIGHT;
        result.highlights = -(strength * (part(&exposed, 0.97) - from)).clamp(0.0, limit);
        let [from, strength, limit] = DARK;
        result.shadows = (strength * (from - part(&exposed, 0.1))).clamp(0.0, limit);

        let white = part(&shown(&result), 0.995);
        if white < WHITE {
            let wanted = white + TO_WHITE * (WHITE - white);
            result.whites = search([0.0, MAX_END], |whites| {
                part(&shown(&Self { whites, ..result }), 0.995) < wanted
            });
        }
        let black = part(&shown(&result), 0.005);
        if black > BLACK {
            let wanted = black + TO_BLACK * (BLACK - black);
            result.blacks = -search([0.0, MAX_END], |blacks| {
                let blacks = -blacks;
                part(&shown(&Self { blacks, ..result }), 0.005) > wanted
            });
        }
        // The others have changed the average.
        result.exposure = expose(&result);

        let chroma = |pixel: &[f32; 3]| {
            let before = luminance(*pixel);
            let gain = result.light(before, tones) / before;
            chroma(pixel.map(|value| curve.apply(value * gain).clamp(0.0, 1.0)))
        };
        let chroma = mean(&pixels.iter().map(chroma).collect::<Vec<f32>>());
        if chroma > GRAY {
            let pale = ((COLORFUL[1] - chroma) / (COLORFUL[1] - COLORFUL[0])).clamp(0.0, 1.0);
            result.vibrance = MORE_VIBRANCE * pale;
            result.saturation = MORE_SATURATION * pale;
        }
        result.vignette = -DARKER_CORNERS;
        result
    }

    /// Replaces the values of all sliders in `ADJUSTED`.
    pub fn apply(&self, values: &mut Values) {
        clear(values);
        values.forget_version();
        // Nobody sees less than that, and round numbers are easier to read.
        values[EXPOSURE] = f64::from((self.exposure * 20.0).round()) / 20.0;
        for (setting, value) in [
            (HIGHLIGHTS, self.highlights),
            (SHADOWS, self.shadows),
            (WHITES, self.whites),
            (BLACKS, self.blacks),
            (VIBRANCE, self.vibrance),
            (SATURATION, self.saturation),
            (VIGNETTE, self.vignette),
        ] {
            values[setting] = f64::from(value.round());
        }
        // Not -0, which would be shown as such.
        for setting in ADJUSTED {
            values[setting] += 0.0;
        }
    }

    /// What the light tools make of a luminance: the same as `change_light` in
    /// `develop.wgsl`, as far as it is needed here.
    pub fn light(&self, light: f32, Tones { curve, white }: Tones) -> f32 {
        let tone = |light: f32| curve.apply(light.max(1e-5)).powf(1.0 / 2.2);
        let light = light * self.exposure.exp2();
        let before = tone(light);
        let (own, white) = (light.max(1e-5).log2(), white + self.exposure);
        let full = 1.5 * self.highlights / 100.0;
        let mut highlights = full * smoothstep([0.5, 1.0], before);
        if full < 0.0 {
            let part = match white > 0.0 {
                true => (white / -full).min(1.0),
                false => smoothstep([1.0, 3.0], -white),
            };
            let bright = smoothstep([white - 2.0, white], own);
            highlights *= 1.0 + (part - 1.0) * bright;
        }
        let mut shadows = 1.5 * self.shadows / 100.0 * (1.0 - smoothstep([0.0, 0.6], before));
        if shadows > 0.0 {
            shadows *= smoothstep([-10.5, -6.0], own);
        }
        let light = light * (highlights + shadows).exp2();
        let after = tone(light);
        let whites = self.whites / 100.0 * smoothstep([0.6, 1.0], after);
        let blacks = self.blacks / 100.0 * (1.0 - smoothstep([0.0, 0.4], after));
        light * (whites + 1.5 * blacks).exp2()
    }
}

/// The highest value in the range for which `is_too_low` holds, which must hold for
/// all values below as well.
fn search([mut low, mut high]: [f32; 2], is_too_low: impl Fn(f32) -> bool) -> f32 {
    for _ in 0..TRIES {
        let middle = (low + high) / 2.0;
        if is_too_low(middle) {
            low = middle;
        } else {
            high = middle;
        }
    }
    (low + high) / 2.0
}

fn mean(values: &[f32]) -> f32 {
    values.iter().sum::<f32>() / values.len().max(1) as f32
}

/// The value that this part of the sorted ones is below.
fn part(sorted: &[f32], part: f32) -> f32 {
    sorted[(part * (sorted.len() - 1) as f32).round() as usize]
}

fn smoothstep([from, to]: [f32; 2], value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn luminance([r, g, b]: [f32; 3]) -> f32 {
    (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-5)
}

/// The curve of CIELAB.
fn lab_curve(value: f32) -> f32 {
    if value > 0.008856 {
        value.cbrt()
    } else {
        7.787 * value + 16.0 / 116.0
    }
}

pub fn lightness(luminance: f32) -> f32 {
    116.0 * lab_curve(luminance.min(1.0)) - 16.0
}

/// How colorful linear sRGB is in CIELAB.
fn chroma([r, g, b]: [f32; 3]) -> f32 {
    let x = lab_curve((0.4124 * r + 0.3576 * g + 0.1805 * b) / 0.9505);
    let y = lab_curve(0.2126 * r + 0.7152 * g + 0.0722 * b);
    let z = lab_curve((0.0193 * r + 0.1192 * g + 0.9505 * b) / 1.089);
    (500.0 * (x - y)).hypot(200.0 * (y - z))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{profile::DEFAULT_CURVE, tools::UNEDITED};

    /// Tones as in a normal photo, slightly blue in the shadows and yellow in the lights.
    fn photo(stops: f32) -> Vec<[f32; 3]> {
        let tone = |i: usize| (0.05 + 0.9 * i as f32 / 999.0).powf(2.6) * (stops - 1.25).exp2();
        (0..1000)
            .map(|i| {
                let blue = 1.3 - 0.6 * i as f32 / 999.0;
                [tone(i), tone(i), tone(i) * blue].map(|value| value.min(1.0))
            })
            .collect()
    }

    fn find(pixels: &[[f32; 3]]) -> Adjustment {
        Adjustment::find(pixels, tones(pixels))
    }

    fn tones(pixels: &[[f32; 3]]) -> Tones {
        Tones {
            curve: DEFAULT_CURVE,
            white: crate::local::white(pixels.iter().map(|pixel| luminance(*pixel)).collect()),
        }
    }

    fn average(pixels: &[[f32; 3]], adjustment: &Adjustment) -> f32 {
        let shown = pixels.iter().map(|pixel| {
            let light = adjustment.light(luminance(*pixel), tones(pixels));
            lightness(DEFAULT_CURVE.apply(light))
        });
        mean(&shown.collect::<Vec<f32>>())
    }

    #[test]
    fn only_a_wrong_exposure_is_corrected() {
        let normal = photo(0.3);
        let before = average(&normal, &Adjustment::default());
        assert!((DARKEST..BRIGHTEST).contains(&before), "{before}");
        // Only for the darker corners.
        let after = average(&normal, &find(&normal));
        assert!((after - before - LIGHTER).abs() < 0.5, "{before} {after}");

        for stops in [-3.0, -2.0, 2.0, 3.0] {
            let wrong = photo(stops);
            let before = average(&wrong, &Adjustment::default());
            let adjustment = find(&wrong);
            let after = average(&wrong, &adjustment);
            assert!(adjustment.exposure * stops < 0.0, "{adjustment:?}");
            let distance = |value: f32| (value - value.clamp(DARKEST, BRIGHTEST + LIGHTER)).abs();
            assert!(
                distance(after) < 0.35 * distance(before),
                "{stops}: {before} {after}"
            );
        }
    }

    #[test]
    fn dark_scenes_stay_dark() {
        // Night: nothing is bright.
        let night = vec![[0.001, 0.002, 0.01]; 500];
        assert_eq!(find(&night), Adjustment::default());
        // A lamp in a dark room, and a vivid flower, whose luminance is low.
        for light in [[0.9, 0.85, 0.7], [0.25, 0.0, 0.95]] {
            let mut room = vec![[0.02, 0.018, 0.015]; 900];
            room.extend([light; 100]);
            let adjustment = find(&room);
            assert!(adjustment.exposure.abs() < 0.5, "{adjustment:?}");
        }
    }

    #[test]
    fn vivid_colors_are_not_lost() {
        let mut flower = vec![[0.03, 0.0, 0.08]; 500];
        flower.extend([[0.1, 0.0, 0.3]; 500]);
        let adjustment = find(&flower);
        assert!(adjustment.exposure > 0.2, "{adjustment:?}");
        let blue = DEFAULT_CURVE.apply(0.3 * adjustment.exposure.exp2());
        assert!(lightness(blue) < LIGHTEST + 1.0, "{adjustment:?}");
    }

    #[test]
    fn unusual_photos_are_no_problem() {
        assert_eq!(find(&[]), Adjustment::default());
        for value in [0.0, 1e-4, 0.18, 1.0, 4.0] {
            for count in [1, 3000] {
                let adjustment = find(&vec![[value; 3]; count]);
                let mut values = UNEDITED;
                adjustment.apply(&mut values);
                for setting in ADJUSTED {
                    let value = values[setting];
                    assert_eq!(crate::tools::SETTINGS[setting].clamp(value), value);
                }
                // Gray stays gray.
                assert_eq!((values[VIBRANCE], values[SATURATION]), (0.0, 0.0));
            }
        }
    }

    #[test]
    fn colorful_photos_get_less_color() {
        let pale = find(&photo(0.0));
        let vivid: Vec<[f32; 3]> = photo(0.0).iter().map(|p| [p[0], p[0] / 9.0, 0.0]).collect();
        assert!(pale.vibrance > 15.0, "{pale:?}");
        assert!(find(&vivid).vibrance < 5.0);
    }

    #[test]
    fn other_values_stay() {
        let mut values = UNEDITED;
        values.settings = [1.0; _];
        find(&photo(-2.0)).apply(&mut values);
        for (setting, value) in values.settings.iter().enumerate() {
            assert!(ADJUSTED.contains(&setting) || *value == 1.0);
        }
        assert_eq!((values[BRIGHTNESS], values[CONTRAST]), (0.0, 0.0));
        assert!(values[EXPOSURE] > 1.0);
    }

    #[test]
    fn small_copies_lose_what_is_outside() {
        let bytes: Vec<u8> = [0.1_f32, 0.2, 0.3, 1.0, 0.4, 0.5, 0.6, 0.0]
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        assert_eq!(pixels(&bytes), [[0.1, 0.2, 0.3]]);
    }
}
