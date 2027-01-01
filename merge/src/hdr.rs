//! Merges different exposures of a scene into one photo with all of the light.
//!
//! As the light is linear, it is enough to divide each photo by its exposure and take the
//! average. Longer exposures count more, as they have less noise. What is overexposed does not
//! count (Debevec and Malik, 1997).

use rayon::prelude::*;

use crate::{
    IDENTITY,
    align::{Matrix, Outline, apply, blur, smoothstep},
};

/// Pixels per side of the areas for which it is decided how much a photo counts.
const CELL: usize = 8;
/// Close to the edge of a photo, it counts less, over this many pixels.
const BORDER: f64 = 32.0;
/// How much photos count where all are overexposed: the darkest one, and the main one if the
/// darkest does not reach there.
const LAST: f32 = 1e-4;
const VERY_LAST: f32 = 1e-7;
/// How many stops may be between two photos before something must have moved there: from where
/// on a photo counts less, and where it does not count at all. For few and for many ghosts.
const MOVED: [[f32; 2]; 2] = [[0.5, 1.0], [0.2, 0.5]];
/// How many areas around it have to be well exposed, so that a photo decides where things are.
/// Otherwise, leaves in the wind would be cut off next to a bright sky.
const CALM: usize = 12;
/// Over how many areas it changes from one photo to another one.
const SOFT: usize = 3;
/// Differences below this light are only noise. 1 is overexposed.
const NOISE: f32 = 0.004;

/// What has to be known about a photo before merging it.
pub struct Summary {
    size: [usize; 2],
    columns: usize,
    /// Average colours of small areas, which 1 is overexposed in.
    cells: Vec<[f32; 3]>,
    /// Which of these areas are overexposed: 0 or 1.
    exact: Vec<f32>,
    /// The same with a smooth border around them.
    lost: Vec<f32>,
}

/// How a photo fits to the main one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Exposure {
    /// From the main photo to this one.
    pub matrix: Matrix,
    /// How much brighter it is than the main one.
    pub stops: f32,
}

impl Exposure {
    pub const MAIN: Self = Self {
        matrix: IDENTITY,
        stops: 0.0,
    };
}

impl Summary {
    /// `lost` tells which pixels are overexposed. The outline is only needed for aligning.
    /// `is_focus` is for photos with a different focus.
    pub fn new(
        pixels: &[[f32; 3]],
        lost: &[bool],
        width: usize,
        is_focus: bool,
    ) -> (Self, Outline) {
        let size = [width, pixels.len() / width];
        let light = |i: usize| {
            let [r, g, b] = pixels[i];
            (!lost[i]).then_some(0.25 * r + 0.5 * g + 0.25 * b)
        };
        let [columns, rows] = size.map(|size| size.div_ceil(CELL));
        let measured: Vec<([f32; 3], bool)> = (0..columns * rows)
            .into_par_iter()
            .map(|i| {
                let (left, top) = (i % columns * CELL, i / columns * CELL);
                let (mut sum, mut count, mut is_lost) = ([0.0; 3], 0, false);
                for y in top..(top + CELL).min(size[1]) {
                    for i in y * width + left..y * width + (left + CELL).min(width) {
                        sum = [0, 1, 2].map(|c| sum[c] + pixels[i][c]);
                        count += 1;
                        is_lost |= lost[i];
                    }
                }
                (sum.map(|sum| sum / count as f32), is_lost)
            })
            .collect();
        let lost: Vec<f32> = measured
            .iter()
            .map(|(_, lost)| f32::from(u8::from(*lost)))
            .collect();
        let outline = match is_focus {
            true => Outline::for_focus(size, light),
            false => Outline::new(size, light),
        };
        let summary = Self {
            size,
            columns,
            cells: measured.into_iter().map(|(color, _)| color).collect(),
            lost: spread(&lost, columns, 2),
            exact: lost,
        };
        (summary, outline)
    }

    fn rows(&self) -> usize {
        self.cells.len() / self.columns
    }

    /// Smoothly between the areas. `None` outside of the photo.
    fn cell(&self, [x, y]: [f64; 2]) -> Option<([f32; 3], f32)> {
        let [width, height] = self.size.map(|size| size as f64);
        if !(x >= 0.0 && y >= 0.0 && x < width && y < height) {
            return None;
        }
        let near = Near::new([x, y], CELL, self.columns, self.rows());
        let color = [0, 1, 2].map(|c| near.mix(|i| self.cells[i][c]));
        Some((color, near.mix(|i| self.lost[i])))
    }
}

/// The four areas around a place, and how much each of them counts.
pub(crate) struct Near([(usize, f32); 4]);

impl Near {
    /// `cell` is how many pixels per side the areas have.
    pub fn new([x, y]: [f64; 2], cell: usize, columns: usize, rows: usize) -> Self {
        let place = |at: f64, count: usize| {
            let at = (at / cell as f64 - 0.5).clamp(0.0, (count - 1) as f64);
            let first = at as usize;
            (first, (first + 1).min(count - 1), at.fract() as f32)
        };
        let ((left, right, x), (top, bottom, y)) = (place(x, columns), place(y, rows));
        Self([
            (top * columns + left, (1.0 - x) * (1.0 - y)),
            (top * columns + right, x * (1.0 - y)),
            (bottom * columns + left, (1.0 - x) * y),
            (bottom * columns + right, x * y),
        ])
    }

    pub fn mix(&self, value: impl Fn(usize) -> f32) -> f32 {
        self.0.iter().map(|(i, part)| part * value(*i)).sum()
    }
}

/// The highest value within `reach` areas in each direction.
pub(crate) fn highest(values: &[f32], width: usize, reach: usize) -> Vec<f32> {
    let height = values.len() / width;
    let around = |at: usize, size: usize| at.saturating_sub(reach)..(at + reach + 1).min(size);
    let max = |values: &mut dyn Iterator<Item = f32>| values.fold(0.0, f32::max);
    let wide: Vec<f32> = (0..values.len())
        .into_par_iter()
        .map(|i| {
            let row = &values[i / width * width..][..width];
            max(&mut row[around(i % width, width)].iter().copied())
        })
        .collect();
    (0..values.len())
        .into_par_iter()
        .map(|i| max(&mut around(i / width, height).map(|y| wide[y * width + i % width])))
        .collect()
}

/// Makes high values reach `reach` areas further, and then fade out.
pub(crate) fn spread(values: &[f32], width: usize, reach: usize) -> Vec<f32> {
    let high = highest(values, width, reach);
    let mut smooth: Vec<[f32; 1]> = high.into_iter().map(|value| [value]).collect();
    // Together not further than before, so that the highest places stay as they are.
    for _ in 0..reach {
        smooth = blur(&smooth, width, 1);
    }
    smooth.into_iter().map(|[value]| value).collect()
}

/// How many stops brighter the second photo is, where both are well exposed. `None` if there
/// are not enough such places.
pub fn stops_between(first: &Summary, second: &Summary, matrix: &Matrix) -> Option<f32> {
    let bright = |[r, g, b]: [f32; 3]| 0.25 * r + 0.5 * g + 0.25 * b;
    let mut stops: Vec<f32> = (0..first.cells.len())
        .into_par_iter()
        .filter_map(|i| {
            let place = middle(i, first.columns);
            let place = apply(matrix, place);
            let (other, _) = second.cell(place)?;
            let lost = Near::new(place, CELL, second.columns, second.rows()).mix(|i| second.exact[i]);
            let (own, other) = (bright(first.cells[i]), bright(other));
            let is_good = first.exact[i] + lost <= 0.0 && own.min(other) > 0.01;
            is_good.then(|| (other / own).log2())
        })
        .collect();
    if stops.len() < 100.max(first.cells.len() / 500) {
        return None;
    }
    let half = stops.len() / 2;
    Some(*stops.select_nth_unstable_by(half, f32::total_cmp).1)
}

fn middle(i: usize, columns: usize) -> [f64; 2] {
    [i % columns, i / columns].map(|at| (at as f64 + 0.5) * CELL as f64)
}

/// For each photo, how much each area of the main photo may use it, as something could have
/// moved. The photo at `main` decides where things are; close to where it is overexposed, the
/// next darker one. The first level of `strength` is 0.
pub fn ghosts(photos: &[(&Summary, Exposure)], main: usize, strength: usize) -> Vec<Vec<f32>> {
    let (first, _) = photos[main];
    // As bright as in the main photo.
    let warped: Vec<Vec<Option<([f32; 3], f32)>>> = photos
        .iter()
        .map(|(photo, exposure)| {
            let gain = (-exposure.stops).exp2();
            let cell = |i: usize| {
                let place = apply(&exposure.matrix, middle(i, first.columns));
                let (color, lost) = photo.cell(place)?;
                Some((color.map(|v| v * gain), lost))
            };
            (0..first.cells.len()).into_par_iter().map(cell).collect()
        })
        .collect();
    let mut order: Vec<usize> = (0..photos.len())
        .filter(|i| photos[*i].1.stops <= photos[main].1.stops && *i != main)
        .collect();
    order.sort_by(|a, b| photos[*b].1.stops.total_cmp(&photos[*a].1.stops));
    order.insert(0, main);
    let near_lost: Vec<Vec<f32>> = warped
        .iter()
        .map(|cells| {
            let lost = |cell: &Option<_>| cell.map_or(0.0, |(_, lost): ([f32; 3], f32)| lost);
            let lost: Vec<f32> = cells.iter().map(lost).collect();
            highest(&lost, first.columns, CALM)
        })
        .collect();
    let decides: Vec<Option<usize>> = (0..first.cells.len())
        .into_par_iter()
        .map(|i| {
            let lost = |photo: usize| warped[photo][i].map_or(1.0, |(_, lost)| lost);
            let is_calm = |photo: &&usize| near_lost[**photo][i] < 0.5 && lost(**photo) < 0.5;
            let is_good = |photo: &&usize| lost(**photo) < 0.5;
            let photo = order.iter().find(is_calm);
            photo.or(order.iter().rev().find(is_good)).copied()
        })
        .collect();
    (0..photos.len())
        .map(|photo| {
            let moved: Vec<f32> = (0..first.cells.len())
                .into_par_iter()
                .map(|i| {
                    let Some(judge) = decides[i].filter(|judge| *judge != photo) else {
                        return 0.0;
                    };
                    let (Some((own, _)), Some((wanted, _))) = (warped[photo][i], warped[judge][i])
                    else {
                        return 0.0;
                    };
                    let noise = |photo: usize| NOISE * (-photos[photo].1.stops).exp2();
                    let noise = noise(photo).max(noise(judge));
                    let difference = (0..3).fold(0.0_f32, |max, c| {
                        let stops = ((own[c] + noise) / (wanted[c] + noise)).max(1e-3).log2();
                        max.max(stops.abs())
                    });
                    smoothstep(MOVED[strength], difference)
                })
                .collect();
            let moved = spread(&moved, first.columns, SOFT);
            moved.into_iter().map(|moved| 1.0 - moved).collect()
        })
        .collect()
}

/// Adds up photos. Only one of them has to be in the memory at a time.
pub struct Merger {
    size: [usize; 2],
    /// Colours, multiplied with how much they count, and that.
    sums: Vec<[f32; 4]>,
}

impl Merger {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            size: [width, height],
            sums: vec![[0.0; 4]; width * height],
        }
    }

    /// `used` is from `ghosts`, or empty to use everything.
    pub fn add(
        &mut self,
        pixels: &[[f32; 3]],
        summary: &Summary,
        exposure: &Exposure,
        used: &[f32],
        is_darkest: bool,
    ) {
        let [width, height] = self.size;
        let gain = (-exposure.stops).exp2();
        let time = exposure.stops.exp2();
        let is_main = *exposure == Exposure::MAIN;
        let least = match (is_darkest, is_main) {
            (true, _) => LAST,
            (_, true) => VERY_LAST,
            _ => 0.0,
        };
        let rows = self.sums.par_chunks_exact_mut(width).enumerate();
        rows.for_each(|(y, row)| {
            for (x, sum) in row.iter_mut().enumerate() {
                let own = [x as f64 + 0.5, y as f64 + 0.5];
                let place = match is_main {
                    true => own,
                    false => apply(&exposure.matrix, own),
                };
                let Some((_, lost)) = summary.cell(place) else {
                    continue;
                };
                let mut part = 1.0 - lost;
                if !is_main {
                    let [u, v] = place;
                    let inside = u.min(v).min(width as f64 - u).min(height as f64 - v);
                    part *= (inside / BORDER).clamp(0.0, 1.0) as f32;
                }
                if part > 0.0 && !used.is_empty() {
                    let near = Near::new(own, CELL, summary.columns, summary.rows());
                    part *= near.mix(|i| used[i]);
                }
                let weight = (part * time).max(least);
                if weight <= 0.0 {
                    continue;
                }
                let color = match is_main {
                    true => pixels[y * width + x],
                    false => between(pixels, self.size, place),
                };
                for c in 0..3 {
                    sum[c] += weight * gain * color[c];
                }
                sum[3] += weight;
            }
        });
    }

    /// As bright as the main photo, so the brightest areas can be far above 1.
    pub fn finish(self) -> Vec<[f32; 3]> {
        let sums = self.sums.into_par_iter();
        sums.map(|[r, g, b, weight]| [r, g, b].map(|sum| sum / weight.max(1e-12)))
            .collect()
    }
}

/// The colour at a place between the pixels, from 4 × 4 of them (Catmull and Rom), which stays
/// sharper than from 2 × 2.
pub(crate) fn between(
    pixels: &[[f32; 3]],
    [width, height]: [usize; 2],
    [x, y]: [f64; 2],
) -> [f32; 3] {
    let split = |at: f64| {
        let at = at - 0.5;
        (at.floor() as isize, (at - at.floor()) as f32)
    };
    let weights = |t: f32| {
        [
            ((-0.5 * t + 1.0) * t - 0.5) * t,
            (1.5 * t - 2.5) * t * t + 1.0,
            ((-1.5 * t + 2.0) * t + 0.5) * t,
            (0.5 * t - 0.5) * t * t,
        ]
    };
    let ((left, x), (top, y)) = (split(x), split(y));
    let (x_weights, y_weights) = (weights(x), weights(y));
    let limit = |at: isize, size: usize| at.clamp(0, size as isize - 1) as usize;
    let mut result = [0.0; 3];
    let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
    for (j, y_weight) in y_weights.iter().enumerate() {
        let row = limit(top + j as isize - 1, height) * width;
        for (i, x_weight) in x_weights.iter().enumerate() {
            let pixel = pixels[row + limit(left + i as isize - 1, width)];
            for c in 0..3 {
                result[c] += x_weight * y_weight * pixel[c];
                if (1..3).contains(&i) && (1..3).contains(&j) {
                    low[c] = low[c].min(pixel[c]);
                    high[c] = high[c].max(pixel[c]);
                }
            }
        }
    }
    // Next to very bright things, it would otherwise go far below black. Some of it is fine, as
    // it is what makes the result sharp.
    [0, 1, 2].map(|c| {
        let room = 0.25 * (high[c] - low[c]);
        result[c].clamp(low[c] - room, high[c] + room)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::align::{
        align,
        tests::{SIZE, hand_held, light, scene},
    };

    /// Noise that is the same each time.
    fn noise(i: usize) -> f32 {
        let mut n = (i as u32).wrapping_mul(1_597_334_677) ^ 0x5bd1_e995;
        n = (n ^ (n >> 15)).wrapping_mul(2_246_822_519);
        n = (n ^ (n >> 13)).wrapping_mul(3_266_489_917);
        (n >> 8) as f32 / 16_777_216.0 - 0.5
    }

    struct Shot {
        pixels: Vec<[f32; 3]>,
        summary: Summary,
        outline: Outline,
    }

    fn shot(moved: &Matrix, stops: f32, noisy: f32) -> Shot {
        let light = light(moved, stops);
        let seed = (stops * 1000.0) as usize + 5_000;
        let pixels: Vec<[f32; 3]> = (light.iter().enumerate())
            .map(|(i, light)| [*light + noisy * noise(i + seed * light_count()); 3])
            .collect();
        shot_of(pixels)
    }

    fn light_count() -> usize {
        SIZE[0] * SIZE[1]
    }

    fn shot_of(pixels: Vec<[f32; 3]>) -> Shot {
        let lost: Vec<bool> = pixels.iter().map(|pixel| pixel[1] >= 0.95).collect();
        let (summary, outline) = Summary::new(&pixels, &lost, SIZE[0], false);
        Shot {
            summary,
            outline,
            pixels,
        }
    }

    fn merge(shots: &[(&Shot, Exposure)], strength: Option<usize>) -> Vec<[f32; 3]> {
        let summaries: Vec<_> = shots.iter().map(|(shot, e)| (&shot.summary, *e)).collect();
        let used = strength.map(|strength| ghosts(&summaries, 0, strength));
        let darkest = shots.iter().map(|(_, e)| e.stops).fold(0.0, f32::min);
        let mut merger = Merger::new(SIZE[0], SIZE[1]);
        for (i, (shot, exposure)) in shots.iter().enumerate() {
            let used = used.as_ref().map_or(&[][..], |used| &used[i]);
            let is_darkest = exposure.stops == darkest;
            merger.add(&shot.pixels, &shot.summary, exposure, used, is_darkest);
        }
        merger.finish()
    }

    /// The typical difference from the real light, in stops, for places as bright as in `range`.
    fn typical(pixels: &[[f32; 3]], range: [f32; 2]) -> f32 {
        let mut errors: Vec<f32> = (0..pixels.len())
            .filter_map(|i| {
                let (x, y) = (i % SIZE[0], i / SIZE[0]);
                let inside = (50..SIZE[0] - 50).contains(&x) && (50..SIZE[1] - 50).contains(&y);
                let wanted = scene([x as f64 + 0.5, y as f64 + 0.5]);
                (inside && wanted > range[0] && wanted < range[1])
                    .then(|| (pixels[i][1].max(1e-6) / wanted).log2().abs())
            })
            .collect();
        assert!(errors.len() > 500);
        let half = errors.len() / 2;
        *errors.select_nth_unstable_by(half, f32::total_cmp).1
    }

    #[test]
    fn all_of_the_light_is_brought_together() {
        let (moved, _) = hand_held();
        let main = shot(&IDENTITY, 1.5, 0.004);
        let dark = shot(&moved, -1.5, 0.004);
        let bright = shot(&IDENTITY, 4.0, 0.004);
        let mut shots = vec![(&main, Exposure::MAIN)];
        for (shot, wanted) in [(&dark, -3.0), (&bright, 2.5)] {
            let found = align(&main.outline, &shot.outline, None).unwrap();
            let matrix = found.matrix;
            let stops = stops_between(&main.summary, &shot.summary, &matrix).unwrap();
            assert!((stops - wanted).abs() < 0.03, "{stops} instead of {wanted}");
            shots.push((shot, Exposure { matrix, stops }));
        }
        for strength in [None, Some(0), Some(1)] {
            let merged = merge(&shots, strength);
            let as_scene: Vec<_> = merged.iter().map(|p| p.map(|v| v / 2.83)).collect();
            // Overexposed in the main photo.
            let bright = typical(&as_scene, [0.4, 1.0]);
            assert!(bright < 0.03, "{strength:?}: {bright}");
            let single: Vec<_> = main.pixels.iter().map(|p| p.map(|v| v / 2.83)).collect();
            let [before, after] = [&single, &as_scene].map(|p| typical(p, [0.0, 0.02]));
            assert!(after < 0.5 * before, "{strength:?}: {before} {after}");
        }
    }

    #[test]
    fn where_everything_is_lost_the_darkest_photo_counts() {
        let full = |value: f32| shot_of(vec![[value; 3]; light_count()]);
        let (main, dark) = (full(1.0), full(0.99));
        let exposure = Exposure {
            stops: -2.0,
            ..Exposure::MAIN
        };
        let merged = merge(&[(&main, Exposure::MAIN), (&dark, exposure)], Some(0));
        assert!(merged.iter().all(|pixel| (pixel[0] - 3.96).abs() < 0.02));
    }

    #[test]
    fn moving_things_are_only_there_once() {
        // A dark thing on a gray wall, somewhere else in each photo.
        let photo = |left: usize, gain: f32| {
            let pixels = (0..light_count()).map(|i| {
                let (x, y) = (i % SIZE[0], i / SIZE[0]);
                let is_thing = (left..left + 80).contains(&x) && (200..400).contains(&y);
                [if is_thing { 0.05 } else { 0.2 } * gain; 3]
            });
            shot_of(pixels.collect())
        };
        let (main, bright) = (photo(200, 1.0), photo(500, 4.0));
        let exposure = Exposure {
            stops: 2.0,
            ..Exposure::MAIN
        };
        let shots = [(&main, Exposure::MAIN), (&bright, exposure)];
        let at = |pixels: &[[f32; 3]], x: usize| pixels[300 * SIZE[0] + x][0];
        let with = merge(&shots, None);
        assert!(at(&with, 540) < 0.1 && at(&with, 240) > 0.1);
        for strength in [0, 1] {
            let without = merge(&shots, Some(strength));
            assert!((at(&without, 540) - 0.2).abs() < 0.01);
            assert!((at(&without, 240) - 0.05).abs() < 0.01);
            assert!((at(&without, 700) - 0.2).abs() < 0.01);
        }
    }

    #[test]
    fn exposures_that_cannot_be_compared_are_unknown() {
        let main = shot(&IDENTITY, 0.0, 0.0);
        let white = shot_of(vec![[1.0; 3]; light_count()]);
        assert!(stops_between(&main.summary, &white.summary, &IDENTITY).is_none());
    }
}
