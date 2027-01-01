//! Finds good slider values for the tone and color of a photo, in five styles.
//!
//! A tiny neural network has learned them from photos that five experts have edited, see
//! concepts/auto-adjust-learned.md. It sees a small copy of the unedited photo.

use std::{
    path::{Path, PathBuf},
    sync::{LazyLock, mpsc},
    time::Duration,
};

use eframe::egui::Context;
use half::f16;

use crate::{
    gpu::{Corners, GpuPhoto, MEASURED, Readback, Renderer},
    profile::ToneCurve,
    tools::{
        BLACKS, BRIGHTNESS, CONTRAST, EXPOSURE, HIGHLIGHTS, SATURATION, SHADOWS, VIBRANCE, Values,
        WHITES,
    },
};

/// While the GPU is still busy, look again after this time.
const POLL: Duration = Duration::from_millis(8);

/// All sliders it sets, in the order of the network.
pub const ADJUSTED: [usize; 9] = [
    EXPOSURE, BRIGHTNESS, CONTRAST, HIGHLIGHTS, SHADOWS, WHITES, BLACKS, VIBRANCE, SATURATION,
];
/// The network also has the white balance, which it was not allowed to change.
const OUTPUTS: usize = ADJUSTED.len() + 2;
const MAX_STOPS: f32 = 4.0;

/// Each one comes from the taste of one expert.
pub struct Style {
    pub name: &'static str,
    pub hint: &'static str,
}

/// In the order of the network. The first one is closest to what all experts did.
pub const STYLES: [Style; 5] = [
    Style {
        name: "Natural",
        hint: "Balanced, close to the original",
    },
    Style {
        name: "Bright",
        hint: "Light and friendly",
    },
    Style {
        name: "Vivid",
        hint: "Strong colors, deep black",
    },
    Style {
        name: "Soft",
        hint: "Light, with calm colors",
    },
    Style {
        name: "Moody",
        hint: "Dark and dramatic",
    },
];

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

/// What the network has to know besides the pixels.
#[derive(Clone, Copy)]
struct Tones {
    curve: ToneCurve,
    /// See `Surroundings`.
    white: f32,
}

impl Tones {
    fn of(photo: &GpuPhoto) -> Self {
        Self {
            curve: photo.curve(),
            white: photo.white(),
        }
    }
}

impl Auto {
    pub fn new(renderer: Renderer) -> Self {
        Self {
            renderer,
            pending: None,
        }
    }

    pub fn is_busy(&self) -> bool {
        self.pending.is_some()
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

    /// The photo and what each style does with it, once a few frames after `start`.
    pub fn result(&mut self, ctx: &Context) -> Option<(PathBuf, [Adjustment; STYLES.len()])> {
        let pending = self.pending.as_ref()?;
        self.renderer.poll();
        match pending.ready.try_recv() {
            Ok(true) => {
                let pending = self.pending.take()?;
                let pixels = pixels(&pending.readback.pixels());
                Some((pending.photo, adjustments(&pixels, pending.tones)))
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
) -> Result<[Adjustment; STYLES.len()], String> {
    let mut values = *values;
    clear(&mut values);
    let (readback, done) = renderer.measure(photo, corners, &values.into());
    if !renderer.wait(&done) {
        return Err("The graphics card could not measure the photo".to_owned());
    }
    Ok(adjustments(&pixels(&readback.pixels()), Tones::of(photo)))
}

fn clear(values: &mut Values) {
    for setting in ADJUSTED {
        values[setting] = 0.0;
    }
}

/// What it has measured: linear light, or nothing outside of the photo, which a rotated crop
/// can have.
type Pixels = Vec<Option<[f32; 3]>>;

fn pixels(bytes: &[u8]) -> Pixels {
    let (values, _) = bytes.as_chunks::<4>();
    let (pixels, _) = values.as_chunks::<4>();
    pixels
        .iter()
        .map(|pixel| pixel.map(f32::from_ne_bytes))
        .map(|[r, g, b, inside]| (inside > 0.5).then_some([r, g, b]))
        .collect()
}

/// A value for each slider in `ADJUSTED`.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Adjustment([f64; ADJUSTED.len()]);

impl Adjustment {
    fn new(outputs: &[f32]) -> Self {
        Self(std::array::from_fn(|i| {
            let value = f64::from(outputs[i].tanh());
            // Nobody sees less than that, and round numbers are easier to read. Adding 0 avoids
            // -0, which would be shown as such.
            match ADJUSTED[i] {
                EXPOSURE => (value * f64::from(MAX_STOPS) * 20.0).round() / 20.0 + 0.0,
                _ => (value * 100.0).round() + 0.0,
            }
        }))
    }

    /// Replaces the values of all sliders in `ADJUSTED`.
    pub fn apply(&self, values: &mut Values) {
        clear(values);
        values.forget_version();
        for (setting, value) in ADJUSTED.into_iter().zip(self.0) {
            values[setting] = value;
        }
    }

    pub fn is_used(&self, values: &Values) -> bool {
        let mut settings = ADJUSTED.into_iter().zip(self.0);
        settings.all(|(setting, value)| values[setting] == value)
    }
}

const WIDTH: usize = MEASURED[0] as usize;
const HEIGHT: usize = MEASURED[1] as usize;
/// Red, green, blue and the brightness in stops.
const CHANNELS: usize = 4;
/// Of each layer that looks at the picture. Each one halves its width and height.
const LAYERS: [usize; 4] = [16, 24, 32, 48];
/// Parts of the sorted brightness values.
const PARTS: [f32; 15] = [
    0.005, 0.02, 0.05, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9, 0.95, 0.98, 0.995,
];
/// The average brightness is also known for each of these parts of the picture.
const GRID: [usize; 2] = [4, 3];
const STATISTICS: usize = PARTS.len() + GRID[0] * GRID[1] + 9;
const HIDDEN: usize = 96;
/// Less is gray.
const GRAY: f32 = 0.5;
/// Vivid flowers would become pale with less vibrance or saturation. Where the experts had
/// another white balance, the network has learned that weak colors are less wrong.
const LEAST_COLOR: f64 = -25.0;

/// Layer by layer: first the factors, then what is added.
static WEIGHTS: LazyLock<Vec<f32>> = LazyLock::new(|| {
    let (values, _) = include_bytes!("../assets/auto-styles.bin").as_chunks::<2>();
    let values = values.iter().map(|value| f16::from_le_bytes(*value));
    values.map(f16::to_f32).collect()
});

/// For a small copy of the photo in linear light.
fn adjustments(pixels: &Pixels, tones: Tones) -> [Adjustment; STYLES.len()] {
    let inside: Vec<[f32; 3]> = pixels.iter().flatten().copied().collect();
    if inside.is_empty() || pixels.len() != WIDTH * HEIGHT {
        return Default::default();
    }
    // As on the screen, so that the curve of the camera does not matter.
    let show = |pixel: [f32; 3]| pixel.map(|value| tones.curve.apply(value));
    let shown: Vec<[f32; 3]> = inside.iter().map(|pixel| show(*pixel)).collect();
    let middle: [f32; 3] = std::array::from_fn(|i| mean(shown.iter().map(|pixel| pixel[i])));
    let picture: Vec<[f32; 3]> = (pixels.iter())
        .map(|pixel| pixel.map_or(middle, show))
        .collect();

    let mut inputs = statistics(&shown, &picture, tones.white);
    let mut weights = Weights(&WEIGHTS);
    inputs.extend(look(&picture, &mut weights));
    let mut hidden = weights.layer(&inputs, HIDDEN);
    rectify(&mut hidden);
    let outputs = weights.layer(&hidden, STYLES.len() * OUTPUTS);

    let colors = shown
        .iter()
        .map(|pixel| chroma(pixel.map(|value| value.min(1.0))));
    let is_gray = mean(colors) < GRAY;
    std::array::from_fn(|style| {
        let mut adjustment = Adjustment::new(&outputs[style * OUTPUTS..][..OUTPUTS]);
        for (setting, value) in ADJUSTED.into_iter().zip(&mut adjustment.0) {
            if [VIBRANCE, SATURATION].contains(&setting) {
                // Without colors, none can become stronger.
                *value = if is_gray { 0.0 } else { value.max(LEAST_COLOR) };
            }
        }
        adjustment
    })
}

/// Brightness in stops, in the range the network expects.
fn stops(pixel: [f32; 3]) -> f32 {
    (luminance(pixel).log2() + 5.0) / 3.0
}

/// `shown` lacks what is outside of the photo, and `picture` has all pixels.
fn statistics(shown: &[[f32; 3]], picture: &[[f32; 3]], white: f32) -> Vec<f32> {
    let sorted = |value: &dyn Fn(&[f32; 3]) -> f32| {
        let mut values: Vec<f32> = shown.iter().map(value).collect();
        values.sort_by(f32::total_cmp);
        values
    };
    let highest = |pixel: &[f32; 3]| pixel.iter().copied().fold(0.0, f32::max);
    let lowest = |pixel: &[f32; 3]| pixel.iter().copied().fold(f32::MAX, f32::min);
    let part = |pixel: &[f32; 3], i: usize| pixel[i] / pixel.iter().sum::<f32>().max(1e-5);
    let saturation = |pixel: &[f32; 3]| (highest(pixel) - lowest(pixel)) / highest(pixel).max(1e-5);

    let light = sorted(&|pixel| stops(*pixel));
    let last = (light.len() - 1) as f32;
    let mut result: Vec<f32> = PARTS
        .iter()
        .map(|part| light[(part * last).round() as usize])
        .collect();
    let [columns, rows] = GRID;
    let (width, height) = (WIDTH / columns, HEIGHT / rows);
    for cell in 0..columns * rows {
        let (left, top) = (cell % columns * width, cell / columns * height);
        let rows = (top..top + height).map(|y| &picture[y * WIDTH + left..][..width]);
        result.push(mean(rows.flatten().map(|pixel| stops(*pixel))));
    }
    let red = || shown.iter().map(|pixel| part(pixel, 0));
    let blue = || shown.iter().map(|pixel| part(pixel, 2));
    let saturation = || shown.iter().map(saturation);
    result.extend([mean(red()), mean(blue())].map(|mean| mean * 6.0 - 2.0));
    result.extend([spread(red()), spread(blue())].map(|spread| spread * 8.0));
    result.push(mean(saturation()) * 2.0 - 0.5);
    result.push(spread(saturation()) * 3.0);
    let brightest = sorted(&|pixel| highest(pixel).clamp(1e-5, 1.0));
    for part in [0.97, 0.99] {
        result.push(brightest[(part * brightest.len() as f64) as usize] * 2.0 - 1.0);
    }
    result.push(white.clamp(-6.0, 4.0) / 2.0);
    debug_assert_eq!(result.len(), STATISTICS);
    result
}

/// The layers that look at the picture, and the average and the highest value of each channel
/// of the last one.
fn look(picture: &[[f32; 3]], weights: &mut Weights) -> Vec<f32> {
    let mut channels = vec![vec![0.0; WIDTH * HEIGHT]; CHANNELS];
    for (i, pixel) in picture.iter().enumerate() {
        for color in 0..3 {
            let value = pixel[color].clamp(1e-6, 1.0).powf(1.0 / 2.2);
            channels[color][i] = value * 2.0 - 1.0;
        }
        channels[3][i] = stops(*pixel).clamp(-4.0, 2.0);
    }
    let (mut width, mut height) = (WIDTH, HEIGHT);
    for count in LAYERS {
        channels = weights.halve(&channels, [width, height], count);
        (width, height) = (width / 2, height / 2);
    }
    let averages = channels.iter().map(|channel| mean(channel.iter().copied()));
    let highest = (channels.iter()).map(|channel| channel.iter().copied().fold(0.0, f32::max));
    averages.chain(highest).collect()
}

fn rectify(values: &mut [f32]) {
    for value in values {
        *value = value.max(0.0);
    }
}

/// Those that are still needed.
struct Weights<'a>(&'a [f32]);

impl<'a> Weights<'a> {
    fn take(&mut self, count: usize) -> &'a [f32] {
        let (taken, rest) = self.0.split_at(count);
        self.0 = rest;
        taken
    }

    /// Connects everything with everything.
    fn layer(&mut self, inputs: &[f32], outputs: usize) -> Vec<f32> {
        let factors = self.take(inputs.len() * outputs);
        let sums = factors.chunks_exact(inputs.len()).map(|factors| {
            let products = factors.iter().zip(inputs).map(|(a, b)| a * b);
            products.sum::<f32>()
        });
        sums.zip(self.take(outputs)).map(|(a, b)| a + b).collect()
    }

    /// Looks at 3 × 3 pixels around every second pixel, and removes negative results.
    fn halve(
        &mut self,
        channels: &[Vec<f32>],
        [width, height]: [usize; 2],
        outputs: usize,
    ) -> Vec<Vec<f32>> {
        let factors = self.take(outputs * channels.len() * 9);
        let offsets = self.take(outputs);
        let mut result = Vec::with_capacity(outputs);
        for (kernels, offset) in factors.chunks_exact(channels.len() * 9).zip(offsets) {
            let mut output = vec![*offset; width / 2 * (height / 2)];
            for (channel, kernel) in channels.iter().zip(kernels.chunks_exact(9)) {
                for (y, row) in output.chunks_exact_mut(width / 2).enumerate() {
                    for (i, factors) in kernel.chunks_exact(3).enumerate() {
                        // Nothing above the picture. Below, there is always another row.
                        let Some(y) = (2 * y + i).checked_sub(1) else {
                            continue;
                        };
                        let source = &channel[y * width..][..width];
                        row[0] += factors[1] * source[0] + factors[2] * source[1];
                        let around = source[1..].windows(3).step_by(2);
                        for (value, source) in row[1..].iter_mut().zip(around) {
                            let products = factors.iter().zip(source);
                            *value += products.map(|(a, b)| a * b).sum::<f32>();
                        }
                    }
                }
            }
            rectify(&mut output);
            result.push(output);
        }
        result
    }
}

fn mean(values: impl Iterator<Item = f32>) -> f32 {
    let (mut sum, mut count) = (0.0, 0_u32);
    for value in values {
        sum += value;
        count += 1;
    }
    sum / count.max(1) as f32
}

/// The standard deviation.
fn spread(values: impl Iterator<Item = f32> + Clone) -> f32 {
    let middle = mean(values.clone());
    let count = values.clone().count();
    let squares: f32 = values.map(|value| (value - middle).powi(2)).sum();
    (squares / count.saturating_sub(1).max(1) as f32).sqrt()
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

    /// Brighter towards the right, slightly blue in the shadows and yellow in the lights.
    fn photo(stops: f32) -> Pixels {
        (0..WIDTH * HEIGHT)
            .map(|i| {
                let x = (i % WIDTH) as f32 / (WIDTH - 1) as f32;
                let tone = (0.05 + 0.9 * x).powf(2.6) * (stops - 1.25).exp2();
                Some([tone, tone, tone * (1.3 - 0.6 * x)].map(|value| value.min(1.0)))
            })
            .collect()
    }

    fn find(pixels: &Pixels) -> [Adjustment; 5] {
        let light = pixels.iter().flatten().map(|pixel| luminance(*pixel));
        adjustments(
            pixels,
            Tones {
                curve: DEFAULT_CURVE,
                white: crate::local::white(light.collect()),
            },
        )
    }

    fn exposure(adjustment: &Adjustment) -> f64 {
        adjustment.0[0]
    }

    #[test]
    fn all_weights_are_used() {
        let mut expected = 0;
        let mut inputs = CHANNELS;
        for outputs in LAYERS {
            expected += (inputs * 9 + 1) * outputs;
            inputs = outputs;
        }
        expected += (STATISTICS + 2 * inputs + 1) * HIDDEN;
        expected += (HIDDEN + 1) * STYLES.len() * OUTPUTS;
        assert_eq!(WEIGHTS.len(), expected);
    }

    #[test]
    fn a_wrong_exposure_is_corrected_in_all_styles() {
        for (dark, bright) in find(&photo(-2.5)).iter().zip(find(&photo(1.5))) {
            assert!(exposure(dark) > 0.5, "{dark:?}");
            assert!(exposure(&bright) < exposure(dark) - 1.0, "{bright:?}");
        }
    }

    #[test]
    fn styles_differ() {
        let styles = find(&photo(0.0));
        for (i, style) in styles.iter().enumerate() {
            assert!(!styles[..i].contains(style), "{style:?}");
        }
    }

    #[test]
    fn unusual_photos_are_no_problem() {
        assert_eq!(find(&Vec::new()), [Adjustment::default(); 5]);
        assert_eq!(
            find(&vec![None; WIDTH * HEIGHT]),
            [Adjustment::default(); 5]
        );
        for value in [0.0, 1e-4, 0.18, 1.0, 4.0] {
            for adjustment in find(&vec![Some([value; 3]); WIDTH * HEIGHT]) {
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
    fn other_values_stay() {
        let mut values = UNEDITED;
        values.settings = [1.0; _];
        let [adjustment, ..] = find(&photo(-2.0));
        assert!(!adjustment.is_used(&values));
        adjustment.apply(&mut values);
        assert!(adjustment.is_used(&values));
        for (setting, value) in values.settings.iter().enumerate() {
            assert!(ADJUSTED.contains(&setting) || *value == 1.0);
        }
    }

    #[test]
    fn what_is_outside_of_the_photo_does_not_count() {
        let bytes: Vec<u8> = [0.1_f32, 0.2, 0.3, 1.0, 0.4, 0.5, 0.6, 0.0]
            .iter()
            .flat_map(|value| value.to_ne_bytes())
            .collect();
        assert_eq!(pixels(&bytes), [Some([0.1, 0.2, 0.3]), None]);

        let whole = find(&photo(0.0));
        let mut turned = photo(0.0);
        for i in (0..turned.len()).step_by(17) {
            turned[i] = None;
        }
        for (whole, turned) in whole.iter().zip(find(&turned)) {
            let difference = exposure(whole) - exposure(&turned);
            assert!(difference.abs() < 0.3, "{whole:?} {turned:?}");
        }
    }
}
