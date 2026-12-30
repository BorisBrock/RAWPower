//! Finds out how the camera has moved between two photos.
//!
//! Compares the pictures themselves, not single points, from a tiny copy to a large one (Lucas
//! and Kanade, 1981; Baker and Matthews, 2004). What is compared is how much brighter each
//! place is than its surroundings, in stops, as that is the same for all exposures.

use rayon::prelude::*;

/// From a place in one photo to the same thing in another one, both in pixels from the upper
/// left corner. The middle of the first pixel is at 0.5.
pub type Matrix = [[f64; 3]; 3];

/// The long edge of the largest copy has at most this many pixels.
const LARGEST: usize = 2400;
/// Of the smallest one, on which all shifts are tried.
const SMALLEST: usize = 100;
/// How far, as a part of the long edge.
const REACH: f64 = 0.25;
/// For photos with a different focus, which need a steady camera. Blurred patterns that repeat
/// could fit in a wrong place.
const REACH_FOCUS: f64 = 0.1;
/// How far the surroundings go, in pixels of each copy.
const AROUND: usize = 5;
/// Light that hardly differs from the noise, and light that surely does. 1 is overexposed.
const DARK: [f32; 2] = [0.0015, 0.006];
/// Added to the light, as the logarithm would make the noise near black very strong.
const OFFSET: f32 = 0.002;
/// How much of the surroundings has to be known before a place counts, and counts fully.
const KNOWN: [f32; 2] = [0.5, 1.0];
/// The same as `LARGEST` for photos with a different focus. Their finest details differ anyway.
const LARGEST_FOCUS: usize = 1300;
/// How much stronger than the noise structures have to be, to count, and to count fully.
const CLEAR: [f32; 2] = [2.0, 5.0];
/// How strong they are made then, in stops.
const STRENGTH: f32 = 0.4;
/// How many numbers of the matrix can change. Small copies do not tell more than the first ones.
const MOVED: usize = 2;
/// Size and turn. The numbers are combined differently here.
const RESIZED: usize = 4;
const SKEWED: usize = 6;
pub(crate) const ALL: usize = 8;

/// What is compared: copies of a photo, from the largest to the smallest.
pub struct Outline {
    size: [usize; 2],
    /// The focus differs, so only places with clear structures count.
    is_focus: bool,
    levels: Vec<Level>,
}

struct Level {
    width: usize,
    height: usize,
    /// Pixels of the photo per pixel of this copy.
    scale: f64,
    /// How many stops brighter than its surroundings each place is, and how far that can be
    /// trusted, from 0 to 1.
    values: Vec<[f32; 2]>,
}

pub struct Alignment {
    pub matrix: Matrix,
    /// How similar both photos are then, up to 1.
    pub similarity: f64,
    /// The part of the first photo that could be compared.
    pub compared: f64,
}

impl Outline {
    /// `light` is that of a pixel, where 1 is overexposed. `None` if it is lost.
    pub fn new([width, height]: [usize; 2], light: impl Fn(usize) -> Option<f32> + Sync) -> Self {
        Self::build([width, height], LARGEST, false, light)
    }

    /// For photos with a different focus, which are mostly blurred.
    pub fn for_focus(size: [usize; 2], light: impl Fn(usize) -> Option<f32> + Sync) -> Self {
        Self::build(size, LARGEST_FOCUS, true, light)
    }

    fn build(
        [width, height]: [usize; 2],
        largest: usize,
        is_focus: bool,
        light: impl Fn(usize) -> Option<f32> + Sync,
    ) -> Self {
        let step = width.max(height).div_ceil(largest);
        let (w, h) = ((width / step).max(1), (height / step).max(1));
        // The logarithm of the light, multiplied with how far it can be trusted; and that.
        let mut logs: Vec<[f32; 2]> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (mut sum, mut lost) = (0.0, false);
                for y in 0..step.min(height) {
                    for x in 0..step.min(width) {
                        match light((i / w * step + y) * width + i % w * step + x) {
                            Some(light) => sum += light.max(0.0),
                            None => lost = true,
                        }
                    }
                }
                let light = sum / (step * step) as f32;
                let trust = match lost {
                    true => 0.0,
                    false => smoothstep(DARK, light),
                };
                [(light + OFFSET).log2() * trust, trust]
            })
            .collect();
        let (mut w, mut h, mut scale) = (w, h, step as f64);
        let mut levels = Vec::new();
        loop {
            let mut level = Level::new(&logs, [w, h], scale);
            if is_focus {
                level.keep_structures();
            }
            levels.push(level);
            if w.max(h) / 2 < SMALLEST || w.min(h) < 2 {
                break;
            }
            let (half_w, half_h) = (w / 2, h / 2);
            logs = (0..half_w * half_h)
                .into_par_iter()
                .map(|i| {
                    let at = i / half_w * 2 * w + i % half_w * 2;
                    let four = [at, at + 1, at + w, at + w + 1].map(|i| logs[i]);
                    let sum = |i: usize| four.iter().map(|pixel| pixel[i]).sum::<f32>() / 4.0;
                    [sum(0), sum(1)]
                })
                .collect();
            (w, h, scale) = (half_w, half_h, 2.0 * scale);
        }
        Self {
            size: [width, height],
            is_focus,
            levels,
        }
    }
}

impl Level {
    fn new(logs: &[[f32; 2]], [width, height]: [usize; 2], scale: f64) -> Self {
        let around = blur(logs, width, AROUND);
        let around = blur(&around, width, AROUND);
        let values = (logs.par_iter().zip(&around))
            .map(|([log, trust], [log_around, trust_around])| {
                if *trust <= 0.01 {
                    return [0.0; 2];
                }
                // Partly unknown surroundings differ between exposures.
                let known = smoothstep(KNOWN, *trust_around);
                [log / trust - log_around / trust_around, trust * known]
            })
            .collect();
        Self {
            width,
            height,
            scale,
            values,
        }
    }

    /// The noise of a sensor partly stays the same in all photos. In blurred areas, it would look
    /// as if nothing had moved.
    fn keep_structures(&mut self) {
        let squares: Vec<[f32; 1]> = (self.values.par_iter())
            .map(|[value, _]| [value * value])
            .collect();
        let strength = blur(&blur(&squares, self.width, 2), self.width, 2);
        let mut sorted: Vec<f32> = strength.iter().map(|[strength]| *strength).collect();
        let quiet = sorted.len() / 5;
        let noise = *sorted.select_nth_unstable_by(quiet, f32::total_cmp).1;
        let clear = CLEAR.map(|factor| factor * noise.max(1e-9).sqrt());
        for (value, [strength]) in self.values.iter_mut().zip(strength) {
            let strength = strength.sqrt();
            value[1] *= smoothstep(clear, strength);
            // Equally strong everywhere. Otherwise, places that become more and more blurred
            // would look as if they had moved.
            value[0] *= STRENGTH / strength.max(clear[0]);
        }
    }

    /// Smoothly between the pixels, with the slopes to the right and downwards.
    fn at(&self, x: f64, y: f64) -> Option<([f32; 3], f32)> {
        let (x, y) = (x - 0.5, y - 0.5);
        if !(x >= 0.0 && y >= 0.0) {
            return None;
        }
        let (left, top) = (x as usize, y as usize);
        if left + 1 >= self.width || top + 1 >= self.height {
            return None;
        }
        let (x, y) = ((x - left as f64) as f32, (y - top as f64) as f32);
        let i = top * self.width + left;
        let [a, b, c, d] = [i, i + 1, i + self.width, i + self.width + 1].map(|i| self.values[i]);
        let trust = a[1].min(b[1]).min(c[1]).min(d[1]);
        let (upper, lower) = (a[0] + (b[0] - a[0]) * x, c[0] + (d[0] - c[0]) * x);
        let right = (b[0] - a[0]) * (1.0 - y) + (d[0] - c[0]) * y;
        let value = upper + (lower - upper) * y;
        Some(([value, right, lower - upper], trust))
    }
}

/// `start` is where to begin; without it, all shifts are tried. `None` if the photos have
/// nothing to compare.
pub fn align(first: &Outline, second: &Outline, start: Option<Matrix>) -> Option<Alignment> {
    if first.size != second.size {
        return None;
    }
    let units = Units::new(first.size);
    let mut change = match start {
        Some(matrix) => units.shrink(&matrix),
        None => {
            let reach = if first.is_focus { REACH_FOCUS } else { REACH };
            try_shifts(first.levels.last()?, second.levels.last()?, &units, reach)?
        }
    };
    let pairs = first.levels.iter().zip(&second.levels);
    for (a, b) in pairs.rev() {
        let free = match a.width.max(a.height) {
            150.. if first.is_focus => RESIZED,
            0..300 => MOVED,
            300..700 => SKEWED,
            _ => ALL,
        };
        improve(a, b, &units, &mut change, free);
    }
    let (a, b) = (&first.levels[0], &second.levels[0]);
    let (similarity, compared) = similarity(a, b, &units, &change);
    Some(Alignment {
        matrix: units.enlarge(&change),
        similarity,
        compared,
    })
}

/// Between pixels of the photo and units in which all numbers of the matrix are similar: from
/// the middle, where 1 is half of the long edge.
pub(crate) struct Units {
    middle: [f64; 2],
    pub size: f64,
}

impl Units {
    pub fn new([width, height]: [usize; 2]) -> Self {
        Self {
            middle: [width as f64 / 2.0, height as f64 / 2.0],
            size: width.max(height) as f64 / 2.0,
        }
    }

    fn to_pixels(&self) -> Matrix {
        let ([x, y], size) = (self.middle, self.size);
        [[size, 0.0, x], [0.0, size, y], [0.0, 0.0, 1.0]]
    }

    fn from_pixels(&self) -> Matrix {
        let ([x, y], size) = (self.middle, self.size);
        [
            [1.0 / size, 0.0, -x / size],
            [0.0, 1.0 / size, -y / size],
            [0.0, 0.0, 1.0],
        ]
    }

    pub fn enlarge(&self, matrix: &Matrix) -> Matrix {
        normalized(multiply(
            &self.to_pixels(),
            &multiply(matrix, &self.from_pixels()),
        ))
    }

    pub fn shrink(&self, matrix: &Matrix) -> Matrix {
        normalized(multiply(
            &self.from_pixels(),
            &multiply(matrix, &self.to_pixels()),
        ))
    }

    /// From a place in pixels.
    pub fn near(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [
            (x - self.middle[0]) / self.size,
            (y - self.middle[1]) / self.size,
        ]
    }

    /// To a place in pixels.
    pub fn far(&self, [x, y]: [f64; 2]) -> [f64; 2] {
        [
            x * self.size + self.middle[0],
            y * self.size + self.middle[1],
        ]
    }

    /// Of the middle of a pixel of a copy.
    fn place(&self, level: &Level, x: usize, y: usize) -> [f64; 2] {
        [
            ((x as f64 + 0.5) * level.scale - self.middle[0]) / self.size,
            ((y as f64 + 0.5) * level.scale - self.middle[1]) / self.size,
        ]
    }

    /// The other way, but between the pixels.
    fn in_level(&self, level: &Level, [x, y]: [f64; 2]) -> [f64; 2] {
        [
            (x * self.size + self.middle[0]) / level.scale,
            (y * self.size + self.middle[1]) / level.scale,
        ]
    }
}

/// Tries all shifts of a tiny copy.
fn try_shifts(a: &Level, b: &Level, units: &Units, reach: f64) -> Option<Matrix> {
    let reach = (reach * a.width.max(a.height) as f64) as isize;
    let shifts: Vec<[isize; 2]> = (-reach..=reach)
        .flat_map(|y| (-reach..=reach).map(move |x| [x, y]))
        .collect();
    let score = |[right, down]: [isize; 2]| {
        let (mut both, mut own, mut other, mut trusted) = (0.0_f64, 1e-9_f64, 1e-9_f64, 0.0);
        for y in 0..a.height {
            let Some(row) = y.checked_add_signed(down).filter(|y| *y < b.height) else {
                continue;
            };
            for x in 0..a.width {
                let Some(column) = x.checked_add_signed(right).filter(|x| *x < b.width) else {
                    continue;
                };
                let [first, first_trust] = a.values[y * a.width + x];
                let [second, second_trust] = b.values[row * b.width + column];
                let trust = f64::from(first_trust * second_trust);
                let (first, second) = (f64::from(first), f64::from(second));
                both += trust * first * second;
                own += trust * first * first;
                other += trust * second * second;
                trusted += trust;
            }
        }
        // Tiny parts can be similar by chance.
        let part = trusted / (a.width * a.height) as f64;
        both / (own * other).sqrt() * (part / 0.1).min(1.0)
    };
    let best = shifts
        .into_par_iter()
        .map(|shift| (score(shift), shift))
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    let (score, [right, down]) = best;
    let unit = a.scale / units.size;
    (score > 0.0).then_some([
        [1.0, 0.0, right as f64 * unit],
        [0.0, 1.0, down as f64 * unit],
        [0.0, 0.0, 1.0],
    ])
}

/// What all pixels together tell about the change of each number.
#[derive(Clone)]
pub(crate) struct Equations {
    pub left: [[f64; ALL]; ALL],
    pub right: [f64; ALL],
    /// Sum of the differences and of the trust.
    difference: f64,
    trust: f64,
}

impl Equations {
    pub const NONE: Self = Self {
        left: [[0.0; ALL]; ALL],
        right: [0.0; ALL],
        difference: 0.0,
        trust: 0.0,
    };

    fn add(mut self, other: Self) -> Self {
        for i in 0..ALL {
            for j in 0..ALL {
                self.left[i][j] += other.left[i][j];
            }
            self.right[i] += other.right[i];
        }
        self.difference += other.difference;
        self.trust += other.trust;
        self
    }
}

/// Changes the matrix step by step until both copies fit. Only `free` numbers of it change.
fn improve(a: &Level, b: &Level, units: &Units, matrix: &mut Matrix, free: usize) {
    const STEPS: usize = 20;
    // Differences far above the usual one are things that have moved, and hardly count.
    let mut usual = f64::INFINITY;
    let slope = units.size / b.scale;
    for _ in 0..STEPS {
        let rows = (0..a.height).into_par_iter().map(|y| {
            let mut sums = Equations::NONE;
            for x in 0..a.width {
                let [wanted, trust] = a.values[y * a.width + x];
                if trust <= 0.0 {
                    continue;
                }
                let [u, v] = units.place(a, x, y);
                let depth = matrix[2][0] * u + matrix[2][1] * v + matrix[2][2];
                let moved = apply(matrix, [u, v]);
                let [column, row] = units.in_level(b, moved);
                let Some(([value, right, down], other)) = b.at(column, row) else {
                    continue;
                };
                let trust = f64::from(trust * other);
                if trust <= 0.0 {
                    continue;
                }
                let difference = f64::from(value - wanted);
                let odd = difference / (3.0 * usual);
                let weight = trust / (1.0 + odd * odd).powi(2);
                let (right, down) = (f64::from(right) * slope, f64::from(down) * slope);
                let (right, down) = (right / depth, down / depth);
                let along = right * moved[0] + down * moved[1];
                // Shift, then the rest of the first two rows, and the perspective.
                let mut change = [
                    right,
                    down,
                    right * u,
                    right * v,
                    down * u,
                    down * v,
                    -along * u,
                    -along * v,
                ];
                if free == RESIZED {
                    change[2] += change[5];
                    change[3] = change[4] - change[3];
                }
                for i in 0..free {
                    for j in 0..=i {
                        sums.left[i][j] += weight * change[i] * change[j];
                    }
                    sums.right[i] -= weight * change[i] * difference;
                }
                sums.difference += trust * difference.abs();
                sums.trust += trust;
            }
            sums
        });
        let sums = rows.reduce(|| Equations::NONE, Equations::add);
        if sums.trust < 50.0 {
            return;
        }
        usual = (sums.difference / sums.trust).max(1e-3);
        let Some(mut change) = solve(sums, free) else {
            return;
        };
        if free == RESIZED {
            let [_, _, size, turn, ..] = change;
            [change[2], change[3], change[4], change[5]] = [size, -turn, turn, size];
        }
        matrix[0][2] += change[0];
        matrix[1][2] += change[1];
        matrix[0][0] += change[2];
        matrix[0][1] += change[3];
        matrix[1][0] += change[4];
        matrix[1][1] += change[5];
        matrix[2][0] += change[6];
        matrix[2][1] += change[7];
        let largest = change.iter().fold(0.0_f64, |max, v| max.max(v.abs()));
        // In pixels of this copy.
        if largest * slope < 0.003 {
            return;
        }
    }
}

/// `left` only has its lower half.
pub(crate) fn solve(mut sums: Equations, count: usize) -> Option<[f64; ALL]> {
    let (left, right) = (&mut sums.left, &mut sums.right);
    for i in 0..count {
        for j in 0..i {
            left[j][i] = left[i][j];
        }
    }
    // A tiny bit of resistance, for photos that do not tell everything.
    let average = (0..count).map(|i| left[i][i]).sum::<f64>() / count as f64;
    if average.is_nan() || average <= 0.0 {
        return None;
    }
    for i in 0..count {
        left[i][i] += 1e-5 * average;
    }
    for i in 0..count {
        let best = (i..count).max_by(|a, b| left[*a][i].abs().total_cmp(&left[*b][i].abs()))?;
        left.swap(i, best);
        right.swap(i, best);
        if left[i][i].abs() < 1e-12 * average {
            return None;
        }
        for below in i + 1..count {
            let factor = left[below][i] / left[i][i];
            for j in i..count {
                left[below][j] -= factor * left[i][j];
            }
            right[below] -= factor * right[i];
        }
    }
    let mut result = [0.0; ALL];
    for i in (0..count).rev() {
        let known: f64 = (i + 1..count).map(|j| left[i][j] * result[j]).sum();
        result[i] = (right[i] - known) / left[i][i];
    }
    result.iter().all(|v| v.is_finite()).then_some(result)
}

/// How similar two copies are, and which part of the first one could be compared.
fn similarity(a: &Level, b: &Level, units: &Units, matrix: &Matrix) -> (f64, f64) {
    let rows = (0..a.height).into_par_iter().map(|y| {
        let mut sums = [0.0_f64; 4];
        for x in 0..a.width {
            let [first, trust] = a.values[y * a.width + x];
            let [column, row] = units.in_level(b, apply(matrix, units.place(a, x, y)));
            if trust <= 0.0 {
                continue;
            }
            let Some(([second, ..], other)) = b.at(column, row) else {
                continue;
            };
            let trust = f64::from(trust * other);
            // Strong edges must not decide alone.
            let [first, second] = [first, second].map(|v| f64::from(v.clamp(-1.0, 1.0)));
            sums[0] += trust * first * second;
            sums[1] += trust * first * first;
            sums[2] += trust * second * second;
            sums[3] += trust;
        }
        sums
    });
    let [both, own, other, trust] = rows.reduce(
        || [0.0; 4],
        |a, b| [a[0] + b[0], a[1] + b[1], a[2] + b[2], a[3] + b[3]],
    );
    let similarity = both / (own * other).sqrt().max(1e-9);
    (similarity, trust / (a.width * a.height) as f64)
}

pub fn apply(matrix: &Matrix, [x, y]: [f64; 2]) -> [f64; 2] {
    let [u, v, depth] = matrix.map(|row| row[0] * x + row[1] * y + row[2]);
    [u / depth, v / depth]
}

/// First `b`, then `a`.
pub fn multiply(a: &Matrix, b: &Matrix) -> Matrix {
    a.map(|row| [0, 1, 2].map(|j| (0..3).map(|i| row[i] * b[i][j]).sum()))
}

/// The way back.
pub fn inverse(m: &Matrix) -> Matrix {
    let minor = |a: usize, b: usize, c: usize, d: usize| m[a][b] * m[c][d] - m[a][d] * m[c][b];
    normalized([
        [minor(1, 1, 2, 2), -minor(0, 1, 2, 2), minor(0, 1, 1, 2)],
        [-minor(1, 0, 2, 2), minor(0, 0, 2, 2), -minor(0, 0, 1, 2)],
        [minor(1, 0, 2, 1), -minor(0, 0, 2, 1), minor(0, 0, 1, 1)],
    ])
}

fn normalized(matrix: Matrix) -> Matrix {
    let last = matrix[2][2];
    matrix.map(|row| row.map(|value| value / last))
}

/// The average within `reach` pixels in each direction, for rows and then for columns.
pub fn blur<const N: usize>(values: &[[f32; N]], width: usize, reach: usize) -> Vec<[f32; N]> {
    let height = values.len() / width;
    let mut wide = vec![[0.0; N]; values.len()];
    let rows = wide.par_chunks_exact_mut(width);
    rows.zip(values.par_chunks_exact(width))
        .for_each(|(target, row)| {
            for (x, target) in target.iter_mut().enumerate() {
                let near = &row[x.saturating_sub(reach)..(x + reach + 1).min(width)];
                *target = average(near.iter());
            }
        });
    let mut result = vec![[0.0; N]; values.len()];
    let rows = result.par_chunks_exact_mut(width).enumerate();
    rows.for_each(|(y, target)| {
        let near = y.saturating_sub(reach)..(y + reach + 1).min(height);
        let part = 1.0 / near.len() as f32;
        for row in near.map(|y| &wide[y * width..][..width]) {
            for (target, value) in target.iter_mut().zip(row) {
                for i in 0..N {
                    target[i] += value[i] * part;
                }
            }
        }
    });
    result
}

fn average<'a, const N: usize>(values: impl ExactSizeIterator<Item = &'a [f32; N]>) -> [f32; N] {
    let part = 1.0 / values.len() as f32;
    let mut sum = [0.0; N];
    for value in values {
        for i in 0..N {
            sum[i] += value[i];
        }
    }
    sum.map(|sum| sum * part)
}

pub fn smoothstep([from, to]: [f32; 2], value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::IDENTITY;

    pub const SIZE: [usize; 2] = [900, 600];

    /// The light of an invented scene, with details of all sizes that never repeat.
    pub fn scene([x, y]: [f64; 2]) -> f32 {
        let random = |x: i64, y: i64, seed: i64| {
            let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263))
                .wrapping_add(seed.wrapping_mul(1_274_126_177));
            let n = (n ^ (n >> 13)).wrapping_mul(1_103_515_245);
            ((n ^ (n >> 16)) & 0xffff) as f64 / 32_767.5 - 1.0
        };
        let layer = |scale: f64, seed: i64| {
            let (x, y) = (x / scale, y / scale);
            let (left, top) = (x.floor() as i64, y.floor() as i64);
            let smooth = |t: f64| t * t * (3.0 - 2.0 * t);
            let (u, v) = (smooth(x - x.floor()), smooth(y - y.floor()));
            let row = |y: i64| random(left, y, seed) * (1.0 - u) + random(left + 1, y, seed) * u;
            row(top) * (1.0 - v) + row(top + 1) * v
        };
        let sum = 1.6 * layer(170.0, 1)
            + 1.1 * layer(60.0, 2)
            + 0.8 * layer(23.0, 3)
            + 0.6 * layer(8.0, 4);
        (0.1 * 2.0_f64.powf(1.5 * sum)) as f32
    }

    /// The photo of a camera that has moved, `stops` brighter than usual.
    pub fn light(moved: &Matrix, stops: f32) -> Vec<f32> {
        (0..SIZE[0] * SIZE[1])
            .map(|i| {
                let place = [(i % SIZE[0]) as f64 + 0.5, (i / SIZE[0]) as f64 + 0.5];
                (scene(apply(moved, place)) * stops.exp2()).min(1.0)
            })
            .collect()
    }

    fn outline(light: &[f32]) -> Outline {
        Outline::new(SIZE, |i| (light[i] < 0.95).then_some(light[i]))
    }

    /// The largest distance between both in the corners.
    pub fn error(a: &Matrix, b: &Matrix) -> f64 {
        let [w, h] = SIZE.map(|size| size as f64);
        let corners = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]];
        let distances = corners.map(|corner| {
            let ([x, y], [u, v]) = (apply(a, corner), apply(b, corner));
            (x - u).hypot(y - v)
        });
        distances.into_iter().fold(0.0, f64::max)
    }

    /// A camera held by hand: `inverse` is where the second photo has a place of the first.
    pub fn hand_held() -> (Matrix, Matrix) {
        let (sin, cos) = 0.02_f64.sin_cos();
        let moved = [[cos, -sin, 31.0], [sin, cos, -22.0], [6e-6, -4e-6, 1.0]];
        let inverse = inverse(&moved);
        (moved, inverse)
    }

    #[test]
    fn movements_are_found_in_all_exposures() {
        let first = outline(&light(&IDENTITY, 0.0));
        let (moved, wanted) = hand_held();
        for stops in [-3.0, -1.0, 0.0, 2.0] {
            let second = outline(&light(&moved, stops));
            let found = align(&first, &second, None).unwrap();
            let error = error(&found.matrix, &wanted);
            assert!(error < 0.15, "{stops} stops: {error} pixels");
            assert!(found.similarity > 0.95, "{}", found.similarity);
        }
    }

    #[test]
    fn a_tripod_stays_where_it_is() {
        let first = outline(&light(&IDENTITY, 0.0));
        let second = outline(&light(&IDENTITY, 2.5));
        let found = align(&first, &second, None).unwrap();
        let error = error(&found.matrix, &IDENTITY);
        assert!(error < 0.1, "{error} pixels");
    }

    #[test]
    fn something_that_moves_does_not_matter() {
        let (moved, wanted) = hand_held();
        let first = outline(&light(&IDENTITY, 0.0));
        let mut second = light(&moved, 0.0);
        for y in 200..400 {
            for x in 300..500 {
                second[y * SIZE[0] + x] = scene([x as f64 * 1.7 + 900.0, y as f64 * 0.6]).min(1.0);
            }
        }
        let found = align(&first, &outline(&second), None).unwrap();
        let error = error(&found.matrix, &wanted);
        assert!(error < 0.3, "{error} pixels");
    }

    #[test]
    fn other_scenes_are_not_similar() {
        let first = outline(&light(&IDENTITY, 0.0));
        let elsewhere = [[1.0, 0.0, 5000.0], [0.0, 1.0, 3000.0], [0.0, 0.0, 1.0]];
        let second = outline(&light(&elsewhere, 0.0));
        let found = align(&first, &second, None);
        let similarity = found.map_or(0.0, |found| found.similarity);
        assert!(similarity < 0.5, "{similarity}");
        // Nothing but white.
        let white = Outline::new(SIZE, |_| None);
        assert!(align(&first, &white, None).is_none_or(|found| found.compared < 0.01));
    }

    /// A photo that is only sharp between two columns, with noise that is the same in all of them.
    pub fn focused(moved: &Matrix, sharp: std::ops::Range<usize>) -> Vec<[f32; 3]> {
        let light: Vec<[f32; 3]> = light(moved, 0.0).into_iter().map(|v| [v; 3]).collect();
        let soft = blur(&blur(&light, SIZE[0], 7), SIZE[0], 7);
        (0..light.len())
            .map(|i| {
                let photo = if sharp.contains(&(i % SIZE[0])) {
                    &light
                } else {
                    &soft
                };
                let noise = (i.wrapping_mul(2_654_435_761) >> 7 & 0xff) as f32 / 255.0 - 0.5;
                photo[i].map(|v| v + 0.004 * noise)
            })
            .collect()
    }

    #[test]
    fn another_focus_changes_the_size() {
        let outline = |pixels: &[[f32; 3]]| Outline::for_focus(SIZE, |i| Some(pixels[i][1]));
        let first = outline(&focused(&IDENTITY, 0..600));
        let moved = [[1.004, 0.0, 2.0], [0.0, 1.004, -3.0], [0.0, 0.0, 1.0]];
        let second = outline(&focused(&moved, 300..900));
        let found = align(&first, &second, None).unwrap();
        let error = error(&found.matrix, &inverse(&moved));
        assert!(error < 0.6, "{error} pixels");
        assert!(found.similarity > 0.5, "{}", found.similarity);

        let elsewhere = [[1.0, 0.0, 5000.0], [0.0, 1.0, 3000.0], [0.0, 0.0, 1.0]];
        let other = outline(&focused(&elsewhere, 400..900));
        let similarity = align(&first, &other, None).map_or(0.0, |found| found.similarity);
        assert!(similarity < 0.5, "{similarity}");
    }
}
