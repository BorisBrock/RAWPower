//! Removes noise from the values of a Bayer sensor, without a neural network.
//!
//! Based on "DCT image denoising: a simple and effective image denoising algorithm" (Yu and Sapiro,
//! 2011): small squares become sums of waves, of which the weak ones are noise. Every pixel is part
//! of many squares, and their average hides the seams. There are four additions:
//! - The noise is measured in the photo, and made equally strong in dark and bright areas (Anscombe,
//!   1948).
//! - Brightness and colors are separate, as the eye sees less detail in colors.
//! - A second pass uses the first result to decide more carefully, like a Wiener filter.
//! - Smaller copies of the photo show coarse noise, which is larger than the squares.
//!
//! A crate of its own, so that it is optimized while developing the app, too.

use std::f32::consts::{FRAC_1_SQRT_2, PI};

use rayon::prelude::*;

/// Width and height of the squares.
const SIZE: usize = 8;
/// Distance between them. With more, they leave a faint grid.
const STEP: usize = 2;
/// Rows of squares that are processed together.
const ROWS: usize = 32;
/// Waves below this are noise, which has a strength of 1.
const THRESHOLD: f32 = 2.7;

/// How many sizes of the photo are used for brightness, two colors, and the difference between both
/// greens. Each has half of the width of the one before. Coarse noise is most visible in colors.
const SCALES: [usize; 4] = [3, 5, 5, 3];

/// Returns the values without noise, or `None` if `progress` returns false. It gets values from 0
/// to 1.
///
/// The first row starts with a red and a green pixel, and the second one with a green and a blue
/// one. Width and height are even. 0 is black, and noise can make values negative.
pub fn denoise(values: &[f32], width: usize, progress: &dyn Fn(f32) -> bool) -> Option<Vec<f32>> {
    let height = values.len() / width.max(1);
    let (columns, rows) = (width / 2, height / 2);
    if columns < SIZE || rows < SIZE {
        return Some(values.to_vec());
    }
    let Some(noise) = Noise::measure(values, width) else {
        return Some(values.to_vec());
    };
    let mut steps = Steps {
        done: 0,
        count: 2 * SCALES.iter().sum::<usize>(),
        progress,
    };
    let mut planes = split(values, width, &noise);
    for (plane, scales) in planes.iter_mut().zip(SCALES) {
        *plane = clean(plane, columns, scales, &mut steps)?;
    }
    Some(join(&planes, width, &noise))
}

struct Steps<'a> {
    done: usize,
    count: usize,
    progress: &'a dyn Fn(f32) -> bool,
}

impl Steps<'_> {
    /// Before each step. `None` stops.
    fn next(&mut self) -> Option<()> {
        let goes_on = (self.progress)(self.done as f32 / self.count as f32);
        self.done += 1;
        goes_on.then_some(())
    }
}

/// How strong the noise is. The light comes in portions, so bright areas have more of it.
#[derive(Debug)]
struct Noise {
    /// Its variance is `light` times the value, plus `dark`.
    light: f32,
    dark: f32,
}

impl Noise {
    /// Looks for areas without texture, in all levels of brightness. `None` if there are none, such
    /// as in a black photo.
    fn measure(values: &[f32], width: usize) -> Option<Self> {
        /// Width and height of the areas, in groups of 2 × 2 pixels.
        const AREA: usize = 4;
        const LEVELS: usize = 40;
        /// Fewer areas of a level say little.
        const FEWEST: usize = 50;
        /// A quarter of the areas are quieter than this part of the noise, by chance (chi-squared
        /// with four degrees of freedom).
        const QUARTER: f32 = 0.4807;

        let strips = values.par_chunks_exact(2 * AREA * width);
        let areas = strips.flat_map_iter(|strip| {
            let area = move |left: usize, channel: usize| {
                let value = |x: usize, y: usize| {
                    strip[(2 * y + channel / 2) * width + left + 2 * x + channel % 2]
                };
                let places = (0..AREA * AREA).map(|i| value(i % AREA, i / AREA));
                let average = places.sum::<f32>() / (AREA * AREA) as f32;
                // What is different in neighbours along both directions is mostly noise.
                let details = [(0, 0), (2, 0), (0, 2), (2, 2)].map(|(x, y)| {
                    let sums = [
                        value(x, y) + value(x + 1, y + 1),
                        value(x + 1, y) + value(x, y + 1),
                    ];
                    ((sums[0] - sums[1]) / 2.0).powi(2)
                });
                (average, details.iter().sum::<f32>() / 4.0)
            };
            let lefts = (0..width / (2 * AREA)).map(|i| i * 2 * AREA);
            lefts.flat_map(move |left| (0..4).map(move |channel| area(left, channel)))
        });
        let areas: Vec<(f32, f32)> = areas
            // Overexposed pixels have no noise.
            .filter(|(average, _)| (0.0005..0.8).contains(average))
            .collect();
        let mut levels = vec![Vec::new(); LEVELS];
        for area in areas {
            let level = (area.0.log2() + 11.0) * 3.5;
            levels[(level.max(0.0) as usize).min(LEVELS - 1)].push(area);
        }

        // The line with the smallest errors in percent.
        let mut sums = [0.0_f64; 5];
        for level in &mut levels {
            let count = level.len();
            if count < FEWEST {
                continue;
            }
            let quiet = level.select_nth_unstable_by(count / 4, |a, b| a.1.total_cmp(&b.1));
            let y = f64::from(quiet.1.1 / QUARTER).max(1e-12);
            let x = level.iter().map(|area| f64::from(area.0)).sum::<f64>() / count as f64;
            let weight = (count as f64).sqrt() / (y * y);
            for (sum, value) in sums.iter_mut().zip([1.0, x, y, x * x, x * y]) {
                *sum += weight * value;
            }
        }
        let [weight, x, y, xx, xy] = sums;
        if weight == 0.0 {
            return None;
        }
        let spread = weight * xx - x * x;
        // With a single level, the noise could be from either.
        let light = match spread > 1e-9 * weight * xx {
            true => (weight * xy - x * y) / spread,
            false => y / x,
        };
        // Neither can be negative, whatever the texture of the photo looks like.
        let light = light.clamp(0.0, y / x);
        let dark = (y - light * x) / weight;
        Some(Self {
            light: (light as f32).max(1e-7),
            dark: (dark as f32).max(1e-10),
        })
    }

    /// Makes the noise 1 everywhere.
    fn even_out(&self, value: f32) -> f32 {
        let Self { light, dark } = self;
        2.0 / light * (light * value + 0.375 * light * light + dark).max(0.0).sqrt()
    }

    /// The opposite, for an average. An average of square roots is a little too dark.
    fn restore(&self, value: f32) -> f32 {
        self.light * (value * value / 4.0 - 0.125) - self.dark / self.light
    }
}

/// The noise stays 1, and is independent in all four. They are in the order of `SCALES`.
fn split(values: &[f32], width: usize, noise: &Noise) -> [Vec<f32>; 4] {
    let mut planes = [(); 4].map(|()| vec![0.0; values.len() / 4]);
    let [brightness, first, second, greens] = &mut planes;
    let targets = (brightness.par_chunks_exact_mut(width / 2))
        .zip(first.par_chunks_exact_mut(width / 2))
        .zip(second.par_chunks_exact_mut(width / 2))
        .zip(greens.par_chunks_exact_mut(width / 2));
    let sources = values.par_chunks_exact(2 * width);
    targets
        .zip(sources)
        .for_each(|((((brightness, first), second), greens), rows)| {
            let (upper, lower) = rows.split_at(width);
            for x in 0..width / 2 {
                let [red, green, green2, blue] =
                    [upper[2 * x], upper[2 * x + 1], lower[2 * x], lower[2 * x + 1]]
                        .map(|value| noise.even_out(value));
                brightness[x] = (red + green + green2 + blue) / 2.0;
                first[x] = (red - blue) * FRAC_1_SQRT_2;
                second[x] = (red + blue - green - green2) / 2.0;
                greens[x] = (green - green2) * FRAC_1_SQRT_2;
            }
        });
    planes
}

/// The opposite of `split`.
fn join(planes: &[Vec<f32>; 4], width: usize, noise: &Noise) -> Vec<f32> {
    let mut values = vec![0.0; 4 * planes[0].len()];
    let rows = values.par_chunks_exact_mut(2 * width).enumerate();
    rows.for_each(|(y, rows)| {
        let (upper, lower) = rows.split_at_mut(width);
        let [brightness, first, second, greens] =
            [0, 1, 2, 3].map(|i| &planes[i][y * width / 2..][..width / 2]);
        for x in 0..width / 2 {
            let (brightness, second) = (brightness[x] / 2.0, second[x] / 2.0);
            let (first, greens) = (first[x] * FRAC_1_SQRT_2, greens[x] * FRAC_1_SQRT_2);
            upper[2 * x] = noise.restore(brightness + second + first);
            upper[2 * x + 1] = noise.restore(brightness - second + greens);
            lower[2 * x] = noise.restore(brightness - second - greens);
            lower[2 * x + 1] = noise.restore(brightness + second - first);
        }
    });
    values
}

/// Removes noise of 1 from a plane, and with more than one scale also from smaller copies of it.
fn clean(
    plane: &[f32],
    width: usize,
    scales: usize,
    steps: &mut Steps,
) -> Option<Vec<f32>> {
    steps.next()?;
    let first = filter(plane, width, None);
    steps.next()?;
    let mut result = filter(plane, width, Some(&first));
    drop(first);
    let height = plane.len() / width;
    if scales > 1 && width.min(height) >= 4 * SIZE {
        let (mut small, small_width) = shrink(plane, width);
        // An average of four has half of the noise.
        small.par_iter_mut().for_each(|value| *value *= 2.0);
        let mut small = clean(&small, small_width, scales - 1, steps)?;
        let (own, _) = shrink(&result, width);
        let pairs = small.par_iter_mut().zip(&own);
        pairs.for_each(|(value, own)| *value = *value / 2.0 - own);
        add_enlarged(&mut result, width, &small, small_width);
    }
    Some(result)
}

type Square = [[f32; SIZE]; SIZE];

/// The waves that a square is made of (discrete cosine transform).
struct Waves(Square);

impl Waves {
    fn new() -> Self {
        Self(std::array::from_fn(|wave| {
            let height = if wave == 0 { 0.125_f32.sqrt() } else { 0.5 };
            std::array::from_fn(|i| {
                height * ((2 * i + 1) as f32 * wave as f32 * PI / (2 * SIZE) as f32).cos()
            })
        }))
    }

    /// How strong they are. The first one is the average.
    #[inline(always)]
    fn find(&self, square: &Square) -> Square {
        transpose(&self.find_down(&transpose(&self.find_down(square))))
    }

    /// The opposite of `find`.
    #[inline(always)]
    fn add_up(&self, waves: &Square) -> Square {
        self.add_up_down(&transpose(&self.add_up_down(&transpose(waves))))
    }

    /// Only from top to bottom. Waves are symmetric, which saves half of the work.
    #[inline(always)]
    fn find_down(&self, square: &Square) -> Square {
        let mut sums = [[[0.0; SIZE]; SIZE / 2]; 2];
        for y in 0..SIZE / 2 {
            for x in 0..SIZE {
                let (a, b) = (square[y][x], square[SIZE - 1 - y][x]);
                sums[0][y][x] = a + b;
                sums[1][y][x] = a - b;
            }
        }
        let mut waves = [[0.0; SIZE]; SIZE];
        for (i, (wave, factors)) in waves.iter_mut().zip(&self.0).enumerate() {
            let rows = &sums[i % 2];
            for x in 0..SIZE {
                wave[x] = factors[0] * rows[0][x]
                    + factors[1] * rows[1][x]
                    + factors[2] * rows[2][x]
                    + factors[3] * rows[3][x];
            }
        }
        waves
    }

    #[inline(always)]
    fn add_up_down(&self, waves: &Square) -> Square {
        let mut square = [[0.0; SIZE]; SIZE];
        for y in 0..SIZE / 2 {
            for x in 0..SIZE {
                let wave = |i: usize| self.0[i][y] * waves[i][x];
                let even = wave(0) + wave(2) + wave(4) + wave(6);
                let odd = wave(1) + wave(3) + wave(5) + wave(7);
                square[y][x] = even + odd;
                square[SIZE - 1 - y][x] = even - odd;
            }
        }
        square
    }
}

#[inline(always)]
fn transpose(square: &Square) -> Square {
    let mut result = [[0.0; SIZE]; SIZE];
    for y in 0..SIZE {
        for x in 0..SIZE {
            result[x][y] = square[y][x];
        }
    }
    result
}

#[inline(always)]
fn square_at(plane: &[f32], width: usize, left: usize, top: usize) -> Square {
    let mut square = [[0.0; SIZE]; SIZE];
    for (y, row) in square.iter_mut().enumerate() {
        row.copy_from_slice(&plane[(top + y) * width + left..][..SIZE]);
    }
    square
}

/// Where squares start to cover this size, which is not smaller than one of them.
fn starts(size: usize) -> Vec<usize> {
    let last = size - SIZE;
    let mut starts: Vec<usize> = (0..last).step_by(STEP).collect();
    starts.push(last);
    starts
}

/// Removes noise of 1. With `clean`, which is a first result, it decides more carefully.
fn filter(plane: &[f32], width: usize, clean: Option<&[f32]>) -> Vec<f32> {
    let waves = Waves::new();
    // The middle of a square is more reliable than its edges.
    let from_middle = |i: usize| (i as f32 - (SIZE - 1) as f32 / 2.0) / (SIZE + 1) as f32 * 2.0;
    let weights: [f32; SIZE] = std::array::from_fn(|i| (1.0 - from_middle(i).powi(2)).sqrt());
    let weights: Square = weights.map(|a| weights.map(|b| a * b));
    let lefts = starts(width);
    let tops = starts(plane.len() / width);

    // Each part has sums and weights for its rows, and some of these are also in the next one.
    let parts: Vec<(usize, Vec<[f32; 2]>)> = tops
        .par_chunks(ROWS)
        .map(|tops| {
            let (first, last) = (tops[0], tops[tops.len() - 1]);
            let mut sums = vec![[0.0; 2]; (last + SIZE - first) * width];
            for top in tops {
                for left in &lefts {
                    let mut square = waves.find(&square_at(plane, width, *left, *top));
                    let average = square[0][0];
                    // Squares with few waves have little noise left, so they count more.
                    let mut kept = 0.0;
                    if let Some(clean) = clean {
                        let clean = waves.find(&square_at(clean, width, *left, *top));
                        for (row, clean) in square.iter_mut().zip(&clean) {
                            for (wave, clean) in row.iter_mut().zip(clean) {
                                let power = clean * clean;
                                let part = power / (power + 1.0);
                                *wave *= part;
                                kept += part * part;
                            }
                        }
                    } else {
                        for wave in square.as_flattened_mut() {
                            let part = f32::from(u8::from(wave.abs() > THRESHOLD));
                            *wave *= part;
                            kept += part;
                        }
                    }
                    square[0][0] = average;
                    let square = waves.add_up(&square);
                    let weight = 1.0 / (1.0 + kept);
                    for (y, (row, weights)) in square.iter().zip(&weights).enumerate() {
                        let sums = &mut sums[(top + y - first) * width + left..][..SIZE];
                        for ((sum, value), own) in sums.iter_mut().zip(row).zip(weights) {
                            let own = weight * own;
                            sum[0] += own * value;
                            sum[1] += own;
                        }
                    }
                }
            }
            (first, sums)
        })
        .collect();

    let mut result = vec![0.0; plane.len()];
    let rows = result.par_chunks_exact_mut(width).enumerate();
    rows.for_each(|(y, result)| {
        let of_part = |(first, sums): &'_ (usize, Vec<[f32; 2]>)| {
            let start = y.checked_sub(*first)? * width;
            (start < sums.len()).then_some(start)
        };
        // At most two have this row.
        let mut found = parts.iter().filter_map(|part| Some((of_part(part)?, &part.1)));
        let first = found.next().map(|(start, sums)| &sums[start..][..width]);
        let second = found.next().map(|(start, sums)| &sums[start..][..width]);
        for (x, result) in result.iter_mut().enumerate() {
            let a = first.map_or([0.0; 2], |sums| sums[x]);
            let b = second.map_or([0.0; 2], |sums| sums[x]);
            *result = (a[0] + b[0]) / (a[1] + b[1]);
        }
    });
    result
}

/// Half of the width and height, which are rounded up. Also returns the new width.
fn shrink(plane: &[f32], width: usize) -> (Vec<f32>, usize) {
    let height = plane.len() / width;
    let small_width = width.div_ceil(2);
    let mut small = vec![0.0; small_width * height.div_ceil(2)];
    let rows = small.par_chunks_exact_mut(small_width).enumerate();
    rows.for_each(|(y, row)| {
        let [upper, lower] =
            [2 * y, (2 * y + 1).min(height - 1)].map(|y| &plane[y * width..][..width]);
        for (x, value) in row.iter_mut().enumerate() {
            let (a, b) = (2 * x, (2 * x + 1).min(width - 1));
            *value = (upper[a] + upper[b] + lower[a] + lower[b]) / 4.0;
        }
    });
    (small, small_width)
}

/// Adds what `shrink` has made smaller, smoothly.
fn add_enlarged(plane: &mut [f32], width: usize, small: &[f32], small_width: usize) {
    let small_height = small.len() / small_width;
    // The pixel it was part of, and the next closest one.
    let near = |i: usize, size: usize| {
        let own = i / 2;
        let next = match i % 2 {
            0 => own.saturating_sub(1),
            _ => (own + 1).min(size - 1),
        };
        (own, next)
    };
    let rows = plane.par_chunks_exact_mut(width).enumerate();
    rows.for_each(|(y, row)| {
        let (own, next) = near(y, small_height);
        let [own, next] = [own, next].map(|y| &small[y * small_width..][..small_width]);
        for (x, value) in row.iter_mut().enumerate() {
            let (a, b) = near(x, small_width);
            *value += (9.0 * own[a] + 3.0 * (own[b] + next[a]) + next[b]) / 16.0;
        }
    });
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use super::*;

    /// Random numbers with a standard deviation of 1.
    fn random(count: usize) -> Vec<f32> {
        let mut state = 88_172_645_463_325_252_u64;
        let mut next = || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            ((state >> 40) as f32 + 0.5) / (1_u64 << 24) as f32
        };
        let normal = |_| (-2.0 * next().ln()).sqrt() * (2.0 * PI * next()).cos();
        (0..count).map(normal).collect()
    }

    /// Brighter towards the right, with a disc and a color.
    fn scene(width: usize, height: usize) -> Vec<f32> {
        let value = |i: usize| {
            let (x, y) = (i % width, i / width);
            let color = [0.5, 1.0, 0.7][x % 2 + y % 2];
            let far = (x as f32 - 200.0).hypot(y as f32 - 150.0);
            let light = 0.01 + 0.3 * x as f32 / width as f32;
            color * if far < 60.0 { 0.5 } else { light }
        };
        (0..width * height).map(value).collect()
    }

    fn with_noise(values: &[f32], light: f32, dark: f32) -> Vec<f32> {
        let random = random(values.len());
        (values.iter().zip(random))
            .map(|(value, random)| value + (light * value + dark).sqrt() * random)
            .collect()
    }

    /// The usual difference between two photos.
    fn error(a: &[f32], b: &[f32]) -> f32 {
        let sum: f32 = a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum();
        (sum / a.len() as f32).sqrt()
    }

    #[test]
    fn the_noise_is_measured() {
        let scene = scene(600, 400);
        for (light, dark) in [(2e-3, 6e-6), (5e-5, 4e-7), (5e-4, 1e-6)] {
            let noise = Noise::measure(&with_noise(&scene, light, dark), 600).unwrap();
            for value in [0.02, 0.1, 0.3] {
                let found = (noise.light * value + noise.dark) / (light * value + dark);
                assert!((0.8..1.3).contains(&found), "{noise:?}: {found}");
            }
        }
    }

    #[test]
    fn noise_is_removed_but_not_edges_and_brightness() {
        let clean = scene(600, 400);
        let noisy = with_noise(&clean, 2e-3, 6e-6);
        let steps = RefCell::new(Vec::new());
        let result = denoise(&noisy, 600, &|done| {
            steps.borrow_mut().push(done);
            true
        });
        let result = result.unwrap();
        let (before, after) = (error(&noisy, &clean), error(&result, &clean));
        assert!(after < 0.25 * before, "{before} {after}");
        let average = |values: &[f32]| values.iter().sum::<f32>() / values.len() as f32;
        let change = average(&result) / average(&noisy);
        assert!((change - 1.0).abs() < 0.01, "{change}");
        // Just inside and outside of the disc.
        let at = |x: usize| result[150 * 600 + x];
        assert!(at(252) > 2.0 * at(268), "{} {}", at(252), at(268));
        let steps = steps.into_inner();
        assert!(steps[0] == 0.0 && steps.is_sorted() && steps.iter().all(|done| *done < 1.0));
    }

    #[test]
    fn photos_without_noise_stay_the_same() {
        let clean = scene(600, 400);
        let result = denoise(&clean, 600, &|_| true).unwrap();
        assert!(error(&result, &clean) < 1e-3);
    }

    #[test]
    fn unusual_photos_are_no_problem() {
        for (width, height) in [(2, 2), (16, 16), (18, 90), (70, 34), (600, 16)] {
            for value in [-0.01, 0.0, 0.3, 1.0] {
                let values = vec![value; width * height];
                let result = denoise(&values, width, &|_| true).unwrap();
                assert_eq!(result.len(), values.len());
                assert!(error(&result, &values) < 0.01, "{width} × {height}: {value}");
            }
        }
    }

    #[test]
    fn it_can_be_stopped() {
        let noisy = with_noise(&scene(600, 400), 2e-3, 6e-6);
        assert!(denoise(&noisy, 600, &|done| done < 0.3).is_none());
    }
}
