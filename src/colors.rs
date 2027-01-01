//! Finds out what the colours of a sensor mean: from the data about the camera, and from the
//! JPEG that the camera has put into the RAW file.

use std::collections::HashMap;

use image::RgbImage;
use rawler::{
    RawImage,
    imgop::{
        Rect,
        chromatic_adaption::{BRADFORD_ADAPTION, BRADFORD_ADAPTION_INVERSE},
        matrix::{multiply, multiply_row1, normalize, pseudo_inverse},
        xyz::{CIE_1931_TRISTIMULUS_D65, Illuminant, SRGB_TO_XYZ_D65},
    },
};
use rayon::prelude::*;

use crate::{
    lens::IDENTITY,
    profile::{ColorSpace, DEFAULT_CURVE, ToneCurve},
};

pub type Matrix = [[f32; 3]; 3];

/// How much red, green and blue have to be multiplied with to make white things white.
pub fn gains(raw: &RawImage) -> [f32; 3] {
    let [red, green, blue, _] = raw.wb_coeffs;
    if red.is_nan() {
        [1.0; 3]
    } else {
        [red, green, blue]
    }
}

/// From linear sRGB to the colours of the sensor after the white balance. `None` if the
/// camera is unknown, or does not have three colours.
pub fn srgb_to_camera(raw: &RawImage) -> Option<Matrix> {
    for_light(&matrices(raw), gains(raw)).map(|(matrix, _)| matrix)
}

/// The temperature of the light that the white balance of the camera is for. `None` if it is
/// unknown, or no usual light.
pub fn kelvin(raw: &RawImage) -> Option<f32> {
    let [red, ..] = raw.wb_coeffs;
    let kelvin = for_light(&matrices(raw), gains(raw))?.1?;
    (!red.is_nan() && (1500.0..=50_000.0).contains(&kelvin)).then_some(kelvin)
}

/// From XYZ to the sensor for each known temperature, the lowest first.
fn matrices(raw: &RawImage) -> Vec<(f32, Matrix)> {
    let mut known: Vec<_> = (raw.color_matrix.iter())
        .filter_map(|(light, matrix)| {
            let &[a, b, c, d, e, f, g, h, i] = matrix.as_slice() else {
                return None;
            };
            let matrix = [[a, b, c], [d, e, f], [g, h, i]];
            Some((temperature(*light), *light, matrix))
        })
        .collect();
    known.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    known.dedup_by_key(|(temperature, ..)| *temperature);
    known
        .into_iter()
        .map(|(t, _, matrix)| (t, matrix))
        .collect()
}

/// In Kelvin.
fn temperature(light: Illuminant) -> f32 {
    match light {
        Illuminant::A | Illuminant::Tungsten => 2856.0,
        Illuminant::IsoStudioTungsten => 3200.0,
        Illuminant::B => 4874.0,
        Illuminant::D50 => 5003.0,
        Illuminant::D55 | Illuminant::Daylight | Illuminant::Flash | Illuminant::FineWeather => {
            5503.0
        }
        Illuminant::C => 6774.0,
        Illuminant::D75 | Illuminant::Shade => 7504.0,
        _ => 6504.0,
    }
}

/// Cameras see colours differently in the light of lamps and of the sun. `known` has matrices
/// from XYZ to the sensor for some temperatures, the lowest first. The white balance tells
/// which light there was, as described in the DNG specification. Also returns its temperature,
/// unless it cannot be a light.
fn for_light(known: &[(f32, Matrix)], gains: [f32; 3]) -> Option<(Matrix, Option<f32>)> {
    let mut found = None;
    let mut matrix = known.last()?.1;
    let neutral = gains.map(|gain| 1.0 / gain);
    let white_for = |matrix: Matrix| {
        let white = multiply_row1(&pseudo_inverse(matrix), &neutral);
        let white = white.map(|value| value / white[1]);
        let cones = multiply_row1(&BRADFORD_ADAPTION, &white);
        // Not even close to a light: a camera can be set to anything.
        let is_valid = cones.iter().all(|value| (0.05..20.0).contains(value));
        is_valid.then_some((white, cones))
    };
    // Which light it was depends on the matrix, and the other way round.
    for _ in 0..10 {
        let Some(([x, y, z], _)) = white_for(matrix) else {
            found = None;
            break;
        };
        // McCamy's formula.
        let n = (x / (x + y + z) - 0.3320) / (0.1858 - y / (x + y + z));
        let kelvin = ((449.0 * n + 3525.0) * n + 6823.3) * n + 5520.33;
        matrix = between(known, kelvin);
        found = Some(kelvin);
    }
    let daylight = multiply_row1(&BRADFORD_ADAPTION, &CIE_1931_TRISTIMULUS_D65);
    let cones = white_for(matrix).map_or(daylight, |(_, cones)| cones);
    let mut adapted = BRADFORD_ADAPTION;
    for i in 0..3 {
        adapted[i] = adapted[i].map(|value| value * cones[i] / daylight[i]);
    }
    let to_light = multiply(&BRADFORD_ADAPTION_INVERSE, &adapted);
    let to_camera = multiply(&multiply(&matrix, &to_light), &SRGB_TO_XYZ_D65);
    Some((normalize(to_camera), found))
}

/// In between, matrices change evenly with one divided by the temperature.
fn between(known: &[(f32, Matrix)], kelvin: f32) -> Matrix {
    let next = known.iter().position(|(other, _)| *other >= kelvin);
    let (low, high) = match next {
        Some(0) => (known[0], known[0]),
        Some(i) => (known[i - 1], known[i]),
        None => (known[known.len() - 1], known[known.len() - 1]),
    };
    if low.0 == high.0 {
        return low.1;
    }
    let part = (1.0 / low.0 - 1.0 / kelvin) / (1.0 / low.0 - 1.0 / high.0);
    let mut matrix = low.1;
    for (value, high) in matrix
        .as_flattened_mut()
        .iter_mut()
        .zip(high.1.as_flattened())
    {
        *value += (high - *value) * part;
    }
    matrix
}

/// What the camera does to the colours of its own JPEGs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub curve: ToneCurve,
    /// Applied to linear sRGB. Keeps grey.
    pub matrix: Matrix,
}

/// The JPEG in a RAW file, not yet rotated.
pub struct Reference {
    pub image: RgbImage,
    pub space: &'static ColorSpace,
}

/// Pixels of the RAW file, as the sensor has measured them.
pub struct Sensor<'a> {
    pub pixels: &'a [[f32; 3]],
    pub width: usize,
    /// The part that belongs to the photo.
    pub area: Rect,
    /// From there to linear sRGB, with the white balance.
    pub to_srgb: Matrix,
}

/// Cells for the long side when comparing a photo with its JPEG. That few, as the JPEG has a
/// corrected lens, and is not exactly in the same place.
const CELLS: usize = 90;
/// Pixels per cell and direction that are looked at.
const PROBES: usize = 12;
/// Part of each side that is ignored: dark corners and distortion are strongest there.
const MARGIN: f32 = 0.1;
/// Part of the cells to use: those with the least detail, which need not match exactly.
const SMOOTH: f32 = 0.85;
const MIN_CELLS: usize = 200;
/// Black and white JPEGs must have tones that differ by that much on the screen. Otherwise,
/// they tell too little about the curve, such as a photo of a wall.
const MIN_RANGE: f32 = 0.2;
/// The JPEG shows something else if the brightness on the screen is typically that far off.
const MAX_ERROR: f32 = 0.05;
/// Phones brighten parts of the photo, which no look can do. Still, one that halves the
/// difference is better than none.
const MAX_ERROR_IF_HALVED: f32 = 0.12;

struct Pair {
    /// Linear sRGB.
    photo: [f32; 3],
    /// As it is on the screen, from 0 to 1.
    shown: [f32; 3],
    /// How much it counts, 1 on average.
    weight: f32,
}

impl Pair {
    fn without_colors(&self) -> Self {
        let [r, g, b] = self.photo;
        Self {
            photo: [0.2126 * r + 0.7152 * g + 0.0722 * b; 3],
            ..*self
        }
    }
}

/// Lets rare colours count more, or a blue sky would decide what happens to yellow rocks.
fn weigh(pairs: &mut [Pair]) {
    let kind = |pair: &Pair| {
        let [r, g, b] = pair.shown;
        [r - g, b - g, g / 3.0].map(|value| (value * 12.0).round() as i32)
    };
    let mut counts = HashMap::new();
    for pair in pairs.iter() {
        *counts.entry(kind(pair)).or_insert(0.0_f32) += 1.0;
    }
    let mut sum = 0.0;
    for pair in pairs.iter_mut() {
        // Single cells may just be in the wrong place.
        pair.weight = counts[&kind(pair)].max(5.0).powf(-0.7);
        sum += pair.weight;
    }
    let average = sum / pairs.len().max(1) as f32;
    pairs.iter_mut().for_each(|pair| pair.weight /= average);
}

impl Look {
    /// The one that makes the photo look like the JPEG. `None` if there is no such look. If
    /// the JPEG is black and white, only its brightness is used, and the colours stay.
    pub fn find(sensor: &Sensor, reference: &Reference) -> Option<Self> {
        Self::fit(&pairs(sensor, reference)?)
    }

    fn fit(pairs: &[Pair]) -> Option<Self> {
        let range = |[r, g, b]: [f32; 3]| r.max(g).max(b) - r.min(g).min(b);
        let colorful = pairs.iter().filter(|pair| range(pair.shown) > 0.02).count();
        if pairs.len() < MIN_CELLS {
            return None;
        }
        if colorful * 100 < pairs.len() {
            return Self::fit_grey(pairs);
        }
        Self::fit_all(pairs)
    }

    /// For a JPEG without colours.
    fn fit_grey(pairs: &[Pair]) -> Option<Self> {
        let mut tones: Vec<_> = pairs.iter().map(|pair| pair.shown[1]).collect();
        tones.sort_by(f32::total_cmp);
        let at = |percent: usize| tones[tones.len() * percent / 100];
        if at(95) - at(5) < MIN_RANGE {
            return None;
        }
        let pairs: Vec<_> = pairs.iter().map(Pair::without_colors).collect();
        let curve = Self::fit_all(&pairs)?.curve;
        Some(Self { curve, ..NO_LOOK })
    }

    fn fit_all(pairs: &[Pair]) -> Option<Self> {
        let mut values = START;
        let mut error = total_error(pairs, &values);
        // Levenberg-Marquardt: big steps far away from the solution, and exact ones near it.
        let mut caution = 1e-2;
        for _ in 0..40 {
            let (matrix, vector) = slopes(pairs, &values);
            let mut damped = matrix;
            for i in 0..VALUES {
                damped[i][i] *= 1.0 + caution;
            }
            let mut next = values;
            for (value, step) in next.iter_mut().zip(solve(damped, vector)?) {
                *value += step;
            }
            let next_error = total_error(pairs, &next);
            if next_error < error {
                let is_done = error - next_error < 1e-6 * error;
                (values, error) = (next, next_error);
                caution *= 0.3;
                if is_done {
                    break;
                }
            } else {
                caution *= 5.0;
            }
        }
        let look = Self::from_values(&values);
        let error = look.typical_error(pairs);
        let is_similar = error < MAX_ERROR
            || error < MAX_ERROR_IF_HALVED && error < 0.5 * NO_LOOK.typical_error(pairs);
        let strongest = values[2..].iter().fold(0.0_f64, |max, v| max.max(v.abs()));
        let is_sensible = (0.8..3.5).contains(&look.curve.power)
            && (0.005..3.0).contains(&look.curve.middle)
            && strongest < 0.8;
        (is_sensible && is_similar).then_some(look)
    }

    /// The median.
    fn typical_error(&self, pairs: &[Pair]) -> f32 {
        let mut errors = self.errors(pairs);
        errors.sort_by(f32::total_cmp);
        errors[errors.len() / 2]
    }

    /// Of the colour that is furthest off, for each pair.
    fn errors(&self, pairs: &[Pair]) -> Vec<f32> {
        let error = |pair: &Pair| {
            let shown = self.shown(pair.photo);
            let errors = [0, 1, 2].map(|c| (shown[c] - pair.shown[c]).abs());
            errors.into_iter().fold(0.0, f32::max)
        };
        pairs.iter().map(error).collect()
    }

    fn from_values(values: &[f64; VALUES]) -> Self {
        let [power, middle, a, b, c, d, e, f] = values.map(|value| value as f32);
        Self {
            curve: ToneCurve {
                power: power.exp(),
                middle: middle.exp(),
            },
            matrix: [
                [1.0 - a - b, a, b],
                [c, 1.0 - c - d, d],
                [e, f, 1.0 - e - f],
            ],
        }
    }

    /// The colour on the screen for one in linear sRGB.
    fn shown(&self, color: [f32; 3]) -> [f32; 3] {
        let color = compress_gamut(multiply_row1(&self.matrix, &color));
        color.map(|value| on_screen(self.curve.apply(value)))
    }
}

/// Linear light as the eye sees it.
fn on_screen(value: f32) -> f32 {
    value.clamp(0.0, 1.0).powf(1.0 / 2.2)
}

/// Logarithms of both values of the curve, and what each row of the matrix takes from the two
/// other colours.
const VALUES: usize = 8;
const START: [f64; VALUES] = [
    0.438_254_93,             // ln(1.55)
    -std::f64::consts::LN_10, // ln(0.1)
    0.0,
    0.0,
    0.0,
    0.0,
    0.0,
    0.0,
];
/// How much to stay near `START` if the photo does not tell, for example as it has no red.
const HOLD: [f64; VALUES] = [1e-3, 1e-4, 1e-2, 1e-2, 1e-2, 1e-2, 1e-2, 1e-2];
/// Bigger differences count less: the camera may have brightened some shadows only, or
/// something is not in the same place.
const TOLERANCE: f64 = 0.03;

fn total_error(pairs: &[Pair], values: &[f64; VALUES]) -> f64 {
    let look = Look::from_values(values);
    let sum: f64 = (pairs.iter())
        .map(|pair| {
            let shown = look.shown(pair.photo);
            let errors = [0, 1, 2].map(|c| f64::from(shown[c] - pair.shown[c]) / TOLERANCE);
            f64::from(pair.weight)
                * errors
                    .map(|e| 2.0 * ((1.0 + e * e).sqrt() - 1.0))
                    .iter()
                    .sum::<f64>()
        })
        .sum();
    let held = (0..VALUES).map(|i| HOLD[i] * (values[i] - START[i]).powi(2));
    // The more is known, the less it is held.
    sum / pairs.len() as f64 + held.sum::<f64>() / TOLERANCE
}

/// The linear equations for the next step.
fn slopes(pairs: &[Pair], values: &[f64; VALUES]) -> ([[f64; VALUES]; VALUES], [f64; VALUES]) {
    const STEP: f64 = 1e-3;
    let look = Look::from_values(values);
    let changed: [Look; VALUES] = std::array::from_fn(|i| {
        let mut values = *values;
        values[i] += STEP;
        Look::from_values(&values)
    });
    let mut matrix = [[0.0; VALUES]; VALUES];
    let mut vector = [0.0; VALUES];
    for pair in pairs {
        let shown = look.shown(pair.photo);
        let changed = changed.each_ref().map(|look| look.shown(pair.photo));
        for c in 0..3 {
            let error = f64::from(shown[c] - pair.shown[c]) / TOLERANCE;
            let weight =
                f64::from(pair.weight) / ((1.0 + error * error).sqrt() * pairs.len() as f64);
            let slope = changed.map(|other| f64::from(other[c] - shown[c]) / (STEP * TOLERANCE));
            for i in 0..VALUES {
                vector[i] -= weight * slope[i] * error;
                for j in 0..VALUES {
                    matrix[i][j] += weight * slope[i] * slope[j];
                }
            }
        }
    }
    for i in 0..VALUES {
        matrix[i][i] += HOLD[i] / TOLERANCE;
        vector[i] -= HOLD[i] / TOLERANCE * (values[i] - START[i]);
    }
    (matrix, vector)
}

/// Gaussian elimination. The matrix is symmetric and positive, so no rows have to be swapped.
fn solve(mut matrix: [[f64; VALUES]; VALUES], mut vector: [f64; VALUES]) -> Option<[f64; VALUES]> {
    for i in 0..VALUES {
        let pivot = matrix[i][i];
        if !(pivot.is_finite() && pivot > 0.0) {
            return None;
        }
        for row in i + 1..VALUES {
            let factor = matrix[row][i] / pivot;
            for column in i..VALUES {
                matrix[row][column] -= factor * matrix[i][column];
            }
            vector[row] -= factor * vector[i];
        }
    }
    for i in (0..VALUES).rev() {
        let known: f64 = (i + 1..VALUES).map(|j| matrix[i][j] * vector[j]).sum();
        vector[i] = (vector[i] - known) / matrix[i][i];
    }
    Some(vector)
}

/// The same places in the photo and its JPEG.
fn pairs(sensor: &Sensor, reference: &Reference) -> Option<Vec<Pair>> {
    let (jpeg_width, jpeg_height) = reference.image.dimensions();
    let jpeg = [jpeg_width as usize, jpeg_height as usize];
    let [left, top] = [sensor.area.p.x, sensor.area.p.y];
    let photo = [sensor.area.d.w, sensor.area.d.h];
    let aspect = |[width, height]: [usize; 2]| width as f32 / height as f32;
    let ratio = aspect(jpeg) / aspect(photo);
    // Cameras can cut off a part for photos in 16:9, but nothing should be turned.
    if !(0.7..1.45).contains(&ratio) || (aspect(jpeg) > 1.0) != (aspect(photo) > 1.0) {
        return None;
    }
    let used = [
        photo[0] as f32 * ratio.min(1.0),
        photo[1] as f32 / ratio.max(1.0),
    ];
    let start = [0, 1].map(|i| (photo[i] as f32 - used[i]) / 2.0);

    let long = used[0].max(used[1]);
    let cells = used.map(|side| (side / long * CELLS as f32).round().max(1.0) as usize);
    let to_linear = reference.space.to_linear();
    // Averages of the photo and the JPEG, and whether something is overexposed.
    let cell = |column: usize, row: usize| {
        let (mut color, mut shown, mut is_lost) = ([0.0; 3], [0.0; 3], false);
        for i in 0..PROBES * PROBES {
            let part = [
                (column as f32 + ((i % PROBES) as f32 + 0.5) / PROBES as f32) / cells[0] as f32,
                (row as f32 + ((i / PROBES) as f32 + 0.5) / PROBES as f32) / cells[1] as f32,
            ];
            let at = [0, 1].map(|i| ((start[i] + part[i] * used[i]) as usize).min(photo[i] - 1));
            let pixel = sensor.pixels[(top + at[1]) * sensor.width + left + at[0]];
            let at = [0, 1].map(|i| ((part[i] * jpeg[i] as f32) as usize).min(jpeg[i] - 1));
            let own = reference.image.get_pixel(at[0] as u32, at[1] as u32).0;
            is_lost |= pixel.iter().any(|value| *value > 0.9);
            let own = to_linear(own);
            for c in 0..3 {
                color[c] += pixel[c];
                shown[c] += own[c];
            }
        }
        let count = (PROBES * PROBES) as f32;
        let photo = multiply_row1(&sensor.to_srgb, &color.map(|sum| sum / count));
        let shown = shown.map(|sum| on_screen(sum / count));
        let pair = Pair {
            photo,
            shown,
            weight: 1.0,
        };
        (pair, is_lost)
    };
    let grid: Vec<_> = (0..cells[0] * cells[1])
        .into_par_iter()
        .map(|i| cell(i % cells[0], i / cells[0]))
        .collect();

    let margin = cells.map(|count| ((count as f32 * MARGIN) as usize).max(1));
    let mut found = Vec::new();
    for row in margin[1]..cells[1].saturating_sub(margin[1]) {
        for column in margin[0]..cells[0].saturating_sub(margin[0]) {
            let i = row * cells[0] + column;
            let near = [i - 1, i + 1, i - cells[0], i + cells[0]];
            if grid[i].1 || near.iter().any(|near| grid[*near].1) {
                continue;
            }
            let own = grid[i].0.shown;
            let difference = |near: usize| {
                let near = grid[near].0.shown;
                [0, 1, 2]
                    .map(|c| (near[c] - own[c]).abs())
                    .iter()
                    .sum::<f32>()
            };
            found.push((near.map(difference).iter().sum::<f32>(), i));
        }
    }
    found.sort_by(|a, b| a.0.total_cmp(&b.0));
    found.truncate((found.len() as f32 * SMOOTH) as usize);
    let mut grid: Vec<_> = grid.into_iter().map(|(pair, _)| Some(pair)).collect();
    let mut pairs: Vec<_> = found
        .into_iter()
        .filter_map(|(_, i)| grid[i].take())
        .collect();
    weigh(&mut pairs);
    Some(pairs)
}

/// Used for cameras whose JPEG cannot be compared.
pub const NO_LOOK: Look = Look {
    curve: DEFAULT_CURVE,
    matrix: IDENTITY,
};

/// Brings colours that sRGB does not have, such as the light of violet LEDs, close
/// to its edge. They have negative parts; making those 0 would turn different
/// colours into the same one.
///
/// Works on how far each part is below the highest one: 0 for grey, 1 at the edge of
/// sRGB. The formula is the one of the ACES gamut compression.
pub fn compress_gamut(color: [f32; 3]) -> [f32; 3] {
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

/// Median, 90 % and average for all colours of the differences to the JPEG on the screen, from 0 to 1: with nothing but
/// the usual curve, with the curve of the look, and with all of it.
#[cfg(test)]
pub fn compare(sensor: &Sensor, reference: &Reference) -> String {
    let Some(pairs) = pairs(sensor, reference) else {
        return "other shape".to_owned();
    };
    let found = Look::fit(&pairs);
    let look = found.unwrap_or(NO_LOOK);
    let curve_only = Look {
        matrix: IDENTITY,
        ..look
    };
    let errors = [NO_LOOK, curve_only, look].map(|look| {
        let mut errors = look.errors(&pairs);
        let colors = errors
            .iter()
            .zip(&pairs)
            .map(|(error, pair)| error * pair.weight);
        let colors = colors.sum::<f32>() / pairs.len().max(1) as f32;
        errors.sort_by(f32::total_cmp);
        let at = |part: usize| {
            errors
                .get(errors.len() * part / 100)
                .copied()
                .unwrap_or(0.0)
        };
        format!("{:.3}/{:.3}/{colors:.3}", at(50), at(90))
    });
    format!(
        "{} cells, {}, found {}",
        pairs.len(),
        errors.join("  "),
        found.is_some()
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Of a Sony A7 III.
    const LAMP: Matrix = [
        [0.8664, -0.4056, 0.0403],
        [-0.4565, 1.2378, 0.2453],
        [-0.0301, 0.0889, 0.7157],
    ];
    const DAYLIGHT: Matrix = [
        [0.7374, -0.2389, -0.0551],
        [-0.5435, 1.3162, 0.2519],
        [-0.1006, 0.1795, 0.6552],
    ];
    const KNOWN: [(f32, Matrix); 2] = [(2856.0, LAMP), (6504.0, DAYLIGHT)];

    fn close(a: Matrix, b: Matrix, limit: f32) -> bool {
        let mut pairs = a.as_flattened().iter().zip(b.as_flattened());
        pairs.all(|(a, b)| (a - b).abs() < limit)
    }

    #[test]
    fn the_light_decides_about_the_matrix() {
        // How the sensor sees something white in that light.
        let gains = |matrix: &Matrix, white: [f32; 3]| {
            let seen = multiply_row1(matrix, &white);
            seen.map(|value| seen[1] / value)
        };
        let lamp = gains(&LAMP, rawler::imgop::xyz::CIE_1931_TRISTIMULUS_A);
        let day = gains(&DAYLIGHT, CIE_1931_TRISTIMULUS_D65);
        for (gains, known) in [(lamp, KNOWN[0]), (day, KNOWN[1])] {
            let (found, kelvin) = for_light(&KNOWN, gains).unwrap();
            assert!((kelvin.unwrap() / known.0 - 1.0).abs() < 0.02, "{kelvin:?}");
            let expected = for_light(&[known], gains).unwrap().0;
            assert!(close(found, expected, 0.01), "{found:?} {expected:?}");
            for row in found {
                assert!((row.iter().sum::<f32>() - 1.0).abs() < 1e-5);
            }
        }
        // In daylight, nothing has to be adapted.
        let simple = normalize(multiply(&DAYLIGHT, &SRGB_TO_XYZ_D65));
        assert!(close(for_light(&KNOWN, day).unwrap().0, simple, 0.01));
        // Nonsense, which some files contain.
        assert!(for_light(&KNOWN, [0.01, 1.0, 50.0]).unwrap().1.is_none());
        assert!(for_light(&[], [1.0; 3]).is_none());
    }

    fn example(look: Look) -> Vec<Pair> {
        (0..1000)
            .map(|i| {
                let part = |step: usize| (i * step % 101) as f32 / 101.0;
                let light = 0.5 * part(7).powi(2) + 0.002;
                let photo = [part(13), part(29), part(47)].map(|v| light * (0.3 + 0.7 * v));
                let shown = look.shown(photo);
                Pair {
                    photo,
                    shown,
                    weight: 1.0,
                }
            })
            .collect()
    }

    #[test]
    fn the_look_of_a_camera_is_found() {
        let wanted = Look {
            curve: ToneCurve {
                power: 1.3,
                middle: 0.2,
            },
            matrix: [[1.2, -0.15, -0.05], [-0.1, 1.15, -0.05], [0.0, -0.2, 1.2]],
        };
        let mut pairs = example(wanted);
        // Some places show something else.
        for pair in pairs.iter_mut().step_by(12) {
            pair.shown = [0.9, 0.1, 0.4];
        }
        let found = Look::fit(&pairs).unwrap();
        assert!(close(found.matrix, wanted.matrix, 0.03), "{found:?}");
        assert!((found.curve.power - 1.3).abs() < 0.03, "{found:?}");
        assert!((found.curve.middle - 0.2).abs() < 0.02, "{found:?}");
    }

    #[test]
    fn black_and_white_only_tells_the_brightness() {
        let wanted = Look {
            curve: ToneCurve {
                power: 1.3,
                middle: 0.2,
            },
            ..NO_LOOK
        };
        let mut pairs = example(wanted);
        for pair in &mut pairs {
            pair.shown = wanted.shown(pair.without_colors().photo);
        }
        let found = Look::fit(&pairs).unwrap();
        assert_eq!(found.matrix, IDENTITY);
        assert!((found.curve.power - 1.3).abs() < 0.03, "{found:?}");
        assert!((found.curve.middle - 0.2).abs() < 0.02, "{found:?}");
        // A wall, or a photo with the lens cap on.
        for pair in &mut pairs {
            pair.shown = [0.1; 3];
        }
        assert_eq!(Look::fit(&pairs), None);
    }

    #[test]
    fn other_pictures_are_not_imitated() {
        let mut pairs = example(NO_LOOK);
        for (i, pair) in pairs.iter_mut().enumerate() {
            pair.shown = [3, 5, 11].map(|step| (i * step % 17) as f32 / 17.0);
        }
        assert_eq!(Look::fit(&pairs), None, "something else");
        assert_eq!(Look::fit(&example(NO_LOOK)[..50]), None, "too little");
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
