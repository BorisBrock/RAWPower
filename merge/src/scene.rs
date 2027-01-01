//! Merges photos of a scene in which something changes: without what moves, such as people, or with
//! the lights of all photos, such as fireworks.
//!
//! Both first find the background. For each small area, it is what most photos agree on. This needs
//! fewer free views than a median, and has less noise, as it is an average. For lights, it is the
//! darkest thing that at least two photos show, as lights only ever add to it.

use rayon::prelude::*;

use crate::{
    IDENTITY,
    align::{apply, blur, smoothstep},
    hdr::{Exposure, Near, between, highest, spread},
};

/// Two photos show the same in an area if they differ by less than this many stops.
const SAME: f32 = 0.2;
/// Added to the light before comparing it, so that noise does not count: this many times the usual
/// difference between two photos, and the least and the most of it. 1 is overexposed.
const NOISY: f32 = 15.0;
const NOISE: [f32; 2] = [0.004, 0.03];
/// The same for lights, where even the sky is dark.
const DARK_NOISE: [f32; 2] = [0.001, 0.03];
/// How many areas around a place also tell which photo shows the background.
const AROUND: usize = 2;
/// Over how many areas it changes from one photo to another one.
const SOFT: usize = 2;
/// How much photos count that were only left out as they are close to something that moved, and
/// where nothing else is known.
const CLOSE: f32 = 1e-3;
const LAST: f32 = 1e-7;
/// Close to the edge of a photo that was moved, it counts less, over this many pixels.
const BORDER: f64 = 32.0;
/// From how many stops above the background on there is a light, and where it counts fully.
const GLOW: [f32; 2] = [0.2, 0.4];
/// The same for the brightest pixel of an area, as the average hardly shows thin sparks.
const SPARK: [f32; 2] = [0.5, 1.0];
/// Like `NOISY` and `NOISE`, for these pixels.
const SPARK_NOISY: f32 = 8.0;
const SPARK_NOISE: [f32; 2] = [0.004, 0.06];

/// To tell that the camera stood still: how many areas further nothing may fit, how much of a photo
/// has to be the same, how much of it has to show details, and how much better these have to fit.
const STILL_SHIFT: usize = 2;
const STILL_PART: f32 = 0.25;
const STILL_DETAILS: f32 = 0.005;
const STILL_BETTER: usize = 2;

/// What to do where the lights of several photos meet.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Overlap {
    /// Only the brightest one is visible.
    #[default]
    Brightest,
    /// As if all had been in a single long exposure.
    Sum,
}

fn light([r, g, b]: [f32; 3]) -> f32 {
    0.25 * r + 0.5 * g + 0.25 * b
}

/// What has to be known about a photo before merging it: the light of small areas.
pub struct Patches {
    size: [usize; 2],
    /// Pixels per side of each area.
    cell: usize,
    columns: usize,
    colors: Vec<[f32; 3]>,
    /// The brightest pixels.
    peaks: Vec<f32>,
}

impl Patches {
    /// For photos in full size.
    pub const CELL: usize = 8;

    pub fn new(pixels: &[[f32; 3]], width: usize, cell: usize) -> Self {
        let size = [width, pixels.len() / width];
        let [columns, rows] = size.map(|size| size.div_ceil(cell));
        let (colors, peaks) = (0..columns * rows)
            .into_par_iter()
            .map(|i| {
                let (left, top) = (i % columns * cell, i / columns * cell);
                let (mut sum, mut count, mut peak) = ([0.0; 3], 0, 0.0_f32);
                for y in top..(top + cell).min(size[1]) {
                    for pixel in &pixels[y * width + left..y * width + (left + cell).min(width)] {
                        sum = [0, 1, 2].map(|c| sum[c] + pixel[c]);
                        peak = peak.max(light(*pixel));
                        count += 1;
                    }
                }
                (sum.map(|sum| sum / count as f32), peak)
            })
            .unzip();
        Self {
            size,
            cell,
            columns,
            colors,
            peaks,
        }
    }

    fn rows(&self) -> usize {
        self.colors.len() / self.columns
    }

    fn middle(&self, i: usize) -> [f64; 2] {
        [i % self.columns, i / self.columns].map(|at| (at as f64 + 0.5) * self.cell as f64)
    }

    /// Smoothly between the areas. `None` outside of the photo.
    fn color(&self, [x, y]: [f64; 2]) -> Option<[f32; 3]> {
        let [width, height] = self.size.map(|size| size as f64);
        (x >= 0.0 && y >= 0.0 && x < width && y < height).then(|| {
            let near = Near::new([x, y], self.cell, self.columns, self.rows());
            [0, 1, 2].map(|c| near.mix(|i| self.colors[i][c]))
        })
    }
}

/// What belongs to the background. All of it is about the areas of the main photo.
pub struct Background {
    size: [usize; 2],
    cell: usize,
    columns: usize,
    /// How much each photo counts for the background.
    used: Vec<Vec<f32>>,
    /// How much of each photo is lights above it. Empty if there are none to keep.
    lights: Vec<Vec<f32>>,
    /// How bright it is, only known for lights.
    dark: Vec<f32>,
    /// Where hardly any photos agree, so that something that moves could still be visible.
    unsure: Vec<bool>,
}

impl Background {
    pub fn is_unsure(&self, x: usize, y: usize) -> bool {
        let at = y / self.cell * self.columns + x / self.cell;
        self.unsure.get(at).is_some_and(|unsure| *unsure)
    }

    pub fn has_unsure(&self) -> bool {
        self.unsure.contains(&true)
    }
}

/// The most different colour of two, in stops.
fn difference(a: [f32; 3], b: [f32; 3]) -> f32 {
    (0..3).fold(0.0, |max: f32, c| max.max((a[c] - b[c]).abs()))
}

fn stops(value: f32, noise: f32) -> f32 {
    (value.max(0.0) + noise).log2()
}

/// Half of `values` are smaller.
fn median(mut values: Vec<f32>) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let half = values.len() / 2;
    *values.select_nth_unstable_by(half, f32::total_cmp).1
}

/// The usual difference between two photos, which is noise, as most of a scene does not change.
fn usual(count: usize, photos: usize, between: impl Fn(usize, usize, usize) -> Option<f32>) -> f32 {
    let step = (count / 20_000).max(1);
    let pairs: Vec<f32> = (1..photos)
        .map(|photo| {
            let cells = (0..count).step_by(step);
            median(cells.filter_map(|i| between(photo - 1, photo, i)).collect())
        })
        .collect();
    median(pairs)
}

/// Whether the camera has not moved between two photos. Aligning fails if more moves than stays, as
/// in a crowd. The second photo is `brighter` by this many stops.
pub fn stands_still(first: &Patches, second: &Patches, brighter: f32) -> bool {
    if first.size != second.size || first.cell != second.cell {
        return false;
    }
    let [columns, rows] = [first.columns, first.rows()];
    let gain = (-brighter).exp2();
    let color = |i: usize| second.colors[i].map(|v| v * gain);
    let noise = usual(columns * rows, 2, |_, _, i| {
        Some(difference(first.colors[i], color(i)))
    });
    let noise = (NOISY * noise).clamp(NOISE[0], NOISE[1]);
    let agrees = |a: usize, b: usize| {
        let in_stops = |color: [f32; 3]| color.map(|v| stops(v, noise));
        difference(in_stops(first.colors[a]), in_stops(color(b))) < SAME
    };
    // If it has moved, some things fit better when they are moved back.
    let far = STILL_SHIFT;
    if columns <= 2 * far || rows <= 2 * far {
        return false;
    }
    let inside: Vec<usize> = (0..columns * rows)
        .filter(|i| {
            (far..columns - far).contains(&(i % columns)) && (far..rows - far).contains(&(i / columns))
        })
        .collect();
    let count = inside.len() as f32;
    let agreeing = inside.par_iter().filter(|i| agrees(**i, **i)).count();
    let shifts = [far as isize, -(far as isize)].into_iter();
    agreeing as f32 > STILL_PART * count
        && shifts
            .flat_map(|by| [by, by * columns as isize])
            .all(|by| {
                let (better, worse) = (inside.par_iter())
                    .map(|i| {
                        let moved = agrees(*i, i.wrapping_add_signed(by));
                        let own = agrees(*i, *i);
                        (usize::from(own && !moved), usize::from(moved && !own))
                    })
                    .reduce(|| (0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
                better as f32 > STILL_DETAILS * count && better > STILL_BETTER * worse
            })
}

/// What most photos agree on. `exposures` tell how they fit to the one at `main`.
pub fn find_background(photos: &[(&Patches, Exposure)], main: usize) -> Background {
    let (first, _) = photos[main];
    let (count, columns) = (first.colors.len(), first.columns);
    // As bright as in the main photo.
    let warped: Vec<Vec<Option<[f32; 3]>>> = photos
        .iter()
        .map(|(photo, exposure)| {
            let gain = (-exposure.stops).exp2();
            let color = |i: usize| match exposure.matrix == IDENTITY {
                true => Some(photo.colors[i]),
                false => photo.color(apply(&exposure.matrix, first.middle(i))),
            };
            (0..count)
                .into_par_iter()
                .map(|i| Some(color(i)?.map(|v| v * gain)))
                .collect()
        })
        .collect();
    let noise = usual(count, photos.len(), |a, b, i| {
        Some(difference(warped[a][i]?, warped[b][i]?))
    });
    let noise = (NOISY * noise).clamp(NOISE[0], NOISE[1]);
    let warped: Vec<Vec<Option<[f32; 3]>>> = warped
        .into_par_iter()
        .map(|cells| {
            let cells = cells.into_iter();
            let in_stops = |color: [f32; 3]| color.map(|v| stops(v, noise));
            cells.map(|color| color.map(in_stops)).collect()
        })
        .collect();
    let is_same = |a: usize, b: usize, i: usize| {
        let pair = warped[a][i].zip(warped[b][i]);
        pair.is_some_and(|(a, b)| difference(a, b) < SAME)
    };
    // How many photos show the same as each one.
    let votes: Vec<Vec<[f32; 1]>> = (0..photos.len())
        .map(|photo| {
            let count_same = |i: usize| {
                let others = 0..photos.len();
                others.filter(|other| is_same(photo, *other, i)).count()
            };
            (0..count)
                .into_par_iter()
                .map(|i| [count_same(i) as f32])
                .collect()
        })
        .collect();
    // A photo that shows the background next to a place probably shows it there as well.
    let around: Vec<Vec<[f32; 1]>> = (votes.iter())
        .map(|votes| blur(votes, columns, AROUND))
        .collect();
    let best: Vec<usize> = (0..count)
        .into_par_iter()
        .map(|i| {
            let score = |photo: usize| match warped[photo][i] {
                Some(_) => votes[photo][i][0] + around[photo][i][0],
                None => -1.0,
            };
            (0..photos.len()).fold(main, |best, photo| {
                match score(photo) > score(best) {
                    true => photo,
                    false => best,
                }
            })
        })
        .collect();
    let used = (0..photos.len())
        .map(|photo| {
            let shows = |i: usize| is_same(photo, best[i], i);
            near_others(count, columns, shows)
        })
        .collect();
    // With three photos, two that agree are the best there can be.
    let few = if photos.len() > 3 { 2.0 } else { 1.0 };
    let unsure: Vec<[f32; 1]> = (0..count)
        .map(|i| [f32::from(u8::from(votes[best[i]][i][0] <= few))])
        .collect();
    let unsure = blur(&unsure, columns, 1);
    Background {
        size: first.size,
        cell: first.cell,
        columns,
        used,
        lights: Vec::new(),
        dark: Vec::new(),
        unsure: unsure.into_iter().map(|[part]| part > 0.5).collect(),
    }
}

/// How much a photo counts, if it only shows the background in some areas.
fn near_others(count: usize, columns: usize, shows: impl Fn(usize) -> bool + Sync) -> Vec<f32> {
    let hides: Vec<f32> = (0..count)
        .into_par_iter()
        .map(|i| f32::from(u8::from(!shows(i))))
        .collect();
    // One area further, or its edge would shine through between the areas.
    let near = spread(&highest(&hides, columns, 1), columns, SOFT);
    (near.into_iter().zip(hides))
        .map(|(near, hides)| (1.0 - near).max(CLOSE * (1.0 - hides)))
        .collect()
}

/// The darkest thing that photos agree on, and what is brighter. The camera must not have moved.
/// Next to each photo is how many stops brighter it is than the main one.
pub fn find_lights(photos: &[(&Patches, f32)]) -> Background {
    let (first, _) = photos[0];
    let (count, columns) = (first.colors.len(), first.columns);
    let gains: Vec<f32> = photos.iter().map(|(_, stops)| (-stops).exp2()).collect();
    let color = |photo: usize, i: usize| photos[photo].0.colors[i].map(|v| v * gains[photo]);
    let peak = |photo: usize, i: usize| photos[photo].0.peaks[i] * gains[photo];
    let noise = usual(count, photos.len(), |a, b, i| {
        Some(difference(color(a, i), color(b, i)))
    });
    let noise = (NOISY * noise).clamp(DARK_NOISE[0], DARK_NOISE[1]);
    let spark_noise = usual(count, photos.len(), |a, b, i| {
        Some((peak(a, i) - peak(b, i)).abs())
    });
    let spark_noise = (SPARK_NOISY * spark_noise).clamp(SPARK_NOISE[0], SPARK_NOISE[1]);
    let in_stops = |photo: usize, i: usize| color(photo, i).map(|v| stops(v, noise));
    let is_same = |a: usize, b: usize, i: usize| difference(in_stops(a, i), in_stops(b, i)) < SAME;
    let best: Vec<usize> = (0..count)
        .into_par_iter()
        .map(|i| {
            let mut order: Vec<usize> = (0..photos.len()).collect();
            order.sort_by(|a, b| light(color(*a, i)).total_cmp(&light(color(*b, i))));
            // A single dark one could be somebody who walked through the picture.
            let agrees =
                |photo: &&usize| (order.iter()).any(|o| o != *photo && is_same(**photo, *o, i));
            let found = order.iter().find(agrees).or(order.first());
            found.copied().unwrap_or(0)
        })
        .collect();
    let (dark, calm): (Vec<[f32; 3]>, Vec<f32>) = (0..count)
        .into_par_iter()
        .map(|i| {
            let same = || (0..photos.len()).filter(|photo| is_same(*photo, best[i], i));
            let (sum, number) = same().fold(([0.0; 3], 0.0), |(sum, number), photo| {
                let color = color(photo, i);
                ([0, 1, 2].map(|c| sum[c] + color[c]), number + 1.0)
            });
            // The lowest, as a spark may hardly change the average.
            let calm = same().map(|photo| peak(photo, i)).fold(f32::MAX, f32::min);
            (sum.map(|sum| sum / number), calm)
        })
        .unzip();
    // Faint glow is as weak as the noise, but reaches further.
    let wide_dark = blur(&dark, columns, AROUND);
    let lights: Vec<Vec<f32>> = (0..photos.len())
        .map(|photo| {
            let own: Vec<[f32; 3]> = (0..count).map(|i| color(photo, i)).collect();
            let wide = blur(&own, columns, AROUND);
            let found: Vec<f32> = (0..count)
                .into_par_iter()
                .map(|i| {
                    let above = |c: usize| stops(wide[i][c], noise) - stops(wide_dark[i][c], noise);
                    let glow = above(0).max(above(1)).max(above(2));
                    let spark = stops(peak(photo, i), spark_noise) - stops(calm[i], spark_noise);
                    smoothstep(GLOW, glow).max(smoothstep(SPARK, spark))
                })
                .collect();
            spread(&found, columns, SOFT)
        })
        .collect();
    let used = (lights.iter().enumerate())
        .map(|(photo, lights)| {
            let used = near_others(count, columns, |i| is_same(photo, best[i], i));
            let used = used.into_iter().zip(lights);
            used.map(|(used, lights)| used * (1.0 - lights).max(CLOSE))
                .collect()
        })
        .collect();
    Background {
        size: first.size,
        cell: first.cell,
        columns,
        used,
        lights,
        dark: dark.into_iter().map(light).collect(),
        unsure: Vec::new(),
    }
}

/// Puts the photos together. Only one of them has to be in the memory at a time.
pub struct SceneMerger {
    background: Background,
    overlap: Overlap,
    /// Colours, multiplied with how much they count, and that.
    sums: Vec<[f32; 4]>,
    /// The same for lights.
    lights: Vec<[f32; 4]>,
}

impl SceneMerger {
    pub fn new(background: Background, overlap: Overlap) -> Self {
        let count = background.size[0] * background.size[1];
        let has_lights = !background.lights.is_empty();
        Self {
            background,
            overlap,
            sums: vec![[0.0; 4]; count],
            lights: vec![[0.0; 4]; if has_lights { count } else { 0 }],
        }
    }

    /// `photo` is its position when looking for the background, and `exposure` how it fits.
    pub fn add(&mut self, pixels: &[[f32; 3]], photo: usize, exposure: &Exposure) {
        let Background {
            size,
            cell,
            columns,
            ..
        } = self.background;
        let [width, height] = size;
        let gain = (-exposure.stops).exp2();
        let is_still = exposure.matrix == IDENTITY;
        let used = &self.background.used[photo];
        let near = |x: usize, y: usize| {
            let own = [x as f64 + 0.5, y as f64 + 0.5];
            Near::new(own, cell, columns, used.len() / columns)
        };
        let rows = self.sums.par_chunks_exact_mut(width).enumerate();
        rows.for_each(|(y, row)| {
            for (x, sum) in row.iter_mut().enumerate() {
                let (mut part, mut color) = (near(x, y).mix(|i| used[i]), pixels[y * width + x]);
                if !is_still {
                    let [u, v] = apply(&exposure.matrix, [x as f64 + 0.5, y as f64 + 0.5]);
                    let inside = u.min(v).min(width as f64 - u).min(height as f64 - v);
                    if inside <= 0.0 {
                        continue;
                    }
                    part *= (inside / BORDER).min(1.0) as f32;
                    color = between(pixels, size, [u, v]);
                }
                let part = part.max(LAST);
                for c in 0..3 {
                    sum[c] += part * gain * color[c];
                }
                sum[3] += part;
            }
        });
        let Some(found) = self.background.lights.get(photo) else {
            return;
        };
        let (dark, overlap) = (&self.background.dark, self.overlap);
        let rows = self.lights.par_chunks_exact_mut(width).enumerate();
        rows.for_each(|(y, row)| {
            for (x, lights) in row.iter_mut().enumerate() {
                let near = near(x, y);
                let part = near.mix(|i| found[i]);
                if part <= 0.0 {
                    continue;
                }
                let [r, g, b] = pixels[y * width + x].map(|v| part * gain * v);
                match overlap {
                    Overlap::Sum => {
                        let own = [r, g, b, part];
                        *lights = [0, 1, 2, 3].map(|c| lights[c] + own[c]);
                    }
                    Overlap::Brightest => {
                        let dark = near.mix(|i| dark[i]);
                        let above = |[r, g, b, part]: [f32; 4]| light([r, g, b]) - part * dark;
                        let own = [r, g, b, part];
                        if lights[3] <= 0.0 || above(own) > above(*lights) {
                            *lights = own;
                        }
                    }
                }
            }
        });
    }

    /// As bright as the main photo. Lights that were added up can be far above 1.
    pub fn finish(self) -> Vec<[f32; 3]> {
        let mut pixels: Vec<[f32; 3]> = (self.sums.into_par_iter())
            .map(|[r, g, b, part]| [r, g, b].map(|sum| sum / part.max(LAST)))
            .collect();
        // Each light replaces the background below it, which is part of its photo.
        let lights = pixels.par_iter_mut().zip(&self.lights);
        lights.for_each(|(pixel, lights)| {
            for c in 0..3 {
                pixel[c] += lights[c] - lights[3] * pixel[c];
            }
        });
        pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::align::tests::{SIZE, hand_held, light as light_of, scene};

    /// Noise between -0.5 and 0.5 that is the same each time.
    fn noise(i: usize) -> f32 {
        let mut n = (i as u32).wrapping_mul(1_597_334_677) ^ 0x5bd1_e995;
        n = (n ^ (n >> 15)).wrapping_mul(2_246_822_519);
        n = (n ^ (n >> 13)).wrapping_mul(3_266_489_917);
        (n >> 8) as f32 / 16_777_216.0 - 0.5
    }

    fn photo(number: usize, color: impl Fn(usize, usize) -> [f32; 3]) -> Vec<[f32; 3]> {
        let [width, height] = SIZE;
        (0..width * height)
            .map(|i| {
                let noise = 0.004 * noise(i + number * width * height);
                color(i % width, i / width).map(|v| v + noise)
            })
            .collect()
    }

    fn patches(photos: &[Vec<[f32; 3]>]) -> Vec<Patches> {
        (photos.iter())
            .map(|pixels| Patches::new(pixels, SIZE[0], Patches::CELL))
            .collect()
    }

    fn merge(photos: &[Vec<[f32; 3]>], background: Background, overlap: Overlap) -> Vec<[f32; 3]> {
        let mut merger = SceneMerger::new(background, overlap);
        for (i, pixels) in photos.iter().enumerate() {
            merger.add(pixels, i, &Exposure::MAIN);
        }
        merger.finish()
    }

    fn at(pixels: &[[f32; 3]], x: usize, y: usize) -> [f32; 3] {
        pixels[y * SIZE[0] + x]
    }

    fn wall(x: usize, y: usize) -> [f32; 3] {
        [0.3 * (1.0 + 0.3 * scene([x as f64, y as f64]).min(1.0)); 3]
    }

    /// Somebody is somewhere else in each photo, but the middle is hidden in most of them.
    #[test]
    fn what_moves_disappears() {
        let photos: Vec<_> = (0..5)
            .map(|number| {
                photo(number, |x, y| {
                    let is_person = (100 + 60 * number..180 + 60 * number).contains(&x);
                    let clothes = [0.05 + 0.15 * number as f32, 0.1, 0.9 - 0.2 * number as f32];
                    match is_person && (200..400).contains(&y) {
                        true => clothes,
                        false => wall(x, y),
                    }
                })
            })
            .collect();
        let patches = patches(&photos);
        let fitting: Vec<_> = patches.iter().map(|p| (p, Exposure::MAIN)).collect();
        let background = find_background(&fitting, 2);
        assert!(!background.has_unsure());
        let merged = merge(&photos, background, Overlap::default());
        let worst = (0..merged.len())
            .map(|i| difference(merged[i], wall(i % SIZE[0], i / SIZE[0])))
            .fold(0.0, f32::max);
        assert!(worst < 0.01, "{worst}");
        // Where all agree, there is less noise than in one photo.
        let noise = |pixels: &[[f32; 3]]| {
            let row = (500..SIZE[0]).map(|x| at(pixels, x, 100)[0] - wall(x, 100)[0]);
            row.map(|v| v * v).sum::<f32>().sqrt()
        };
        assert!(noise(&merged) < 0.55 * noise(&photos[0]));
    }

    #[test]
    fn places_that_are_never_free_are_marked() {
        let photos: Vec<_> = (0..5)
            .map(|number| {
                photo(number, |x, y| {
                    match (300..400).contains(&x) && (200..400).contains(&y) {
                        true => [0.02 * 3.0_f32.powi(number as i32), 0.1, 0.1],
                        false => wall(x, y),
                    }
                })
            })
            .collect();
        let patches = patches(&photos);
        let fitting: Vec<_> = patches.iter().map(|p| (p, Exposure::MAIN)).collect();
        let background = find_background(&fitting, 0);
        assert!(background.is_unsure(350, 300));
        assert!(!background.is_unsure(100, 300) && !background.is_unsure(350, 100));
    }

    #[test]
    fn photos_taken_by_hand_are_moved() {
        let (moved, inverse) = hand_held();
        let gray = |light: Vec<f32>| -> Vec<[f32; 3]> { light.iter().map(|v| [*v; 3]).collect() };
        let mut photos = vec![
            gray(light_of(&IDENTITY, 0.0)),
            gray(light_of(&moved, 1.0)),
            gray(light_of(&IDENTITY, 0.0)),
        ];
        // Somebody in the main photo.
        for y in 200..400 {
            photos[0][y * SIZE[0] + 400..][..80].fill([0.9, 0.0, 0.0]);
        }
        let moved = Exposure {
            matrix: inverse,
            stops: 1.0,
        };
        let exposures = [Exposure::MAIN, moved, Exposure::MAIN];
        let patches = patches(&photos);
        let fitting: Vec<_> = patches.iter().zip(exposures).collect();
        let mut merger = SceneMerger::new(find_background(&fitting, 0), Overlap::default());
        for (i, (pixels, exposure)) in photos.iter().zip(&exposures).enumerate() {
            merger.add(pixels, i, exposure);
        }
        let merged = merger.finish();
        for (x, y) in [(440, 300), (410, 250), (700, 500)] {
            let (found, wanted) = (at(&merged, x, y)[0], at(&photos[2], x, y)[0]);
            assert!(
                (found / wanted).log2().abs() < 0.1,
                "{x} {y}: {found} {wanted}"
            );
        }
    }

    #[test]
    fn a_still_camera_is_recognised_in_a_crowd() {
        let crowd = |number: usize, moved: usize| {
            photo(number, |x, y| {
                let person = (x / 50 * 7 + number * 11) % 5;
                match person < 3 && (150..500).contains(&y) {
                    true => [[0.6, 0.1, 0.1], [0.05, 0.05, 0.3], [0.02; 3]][(person + number) % 3],
                    false => [0.25 * scene([(x + moved) as f64, y as f64]); 3],
                }
            })
        };
        let photos = patches(&[crowd(0, 0), crowd(1, 0), crowd(2, 24)]);
        assert!(stands_still(&photos[0], &photos[1], 0.0));
        assert!(!stands_still(&photos[0], &photos[2], 0.0));
        // Without any details, nobody knows.
        let sky = patches(&[photo(0, |_, _| [0.4; 3]), photo(1, |_, _| [0.4; 3])]);
        assert!(!stands_still(&sky[0], &sky[1], 0.0));
    }

    fn night(x: usize, y: usize) -> [f32; 3] {
        // Lamps on a dark ground.
        match y > 450 && x % 40 < 3 && y % 40 < 3 {
            true => [0.6, 0.4, 0.2],
            false => [0.003, 0.004, 0.006],
        }
    }

    /// In each photo, a wide light, and a thin line of sparks.
    fn fireworks() -> Vec<Vec<[f32; 3]>> {
        (0..4)
            .map(|number| {
                photo(number, |x, y| {
                    let far = (x as f32 - 200.0 - 100.0 * number as f32).hypot(y as f32 - 200.0);
                    let wide = 0.5 * (1.0 - far / 80.0).clamp(0.0, 1.0);
                    let is_spark = x == 100 + 10 * number && (300..420).contains(&y);
                    let mut color = night(x, y).map(|v| v + if is_spark { 0.1 } else { 0.0 });
                    color[number % 3] += wide;
                    color
                })
            })
            .collect()
    }

    #[test]
    fn lights_of_all_photos_are_kept() {
        let photos = fireworks();
        let patches = patches(&photos);
        let fitting: Vec<_> = patches.iter().map(|p| (p, 0.0)).collect();
        let merge = |overlap| merge(&photos, find_lights(&fitting), overlap);
        let (bright, sum) = (merge(Overlap::Brightest), merge(Overlap::Sum));
        for merged in [&bright, &sum] {
            for number in 0..4 {
                let middle = at(merged, 200 + 100 * number, 200)[number % 3];
                assert!((middle - 0.5).abs() < 0.02, "{number}: {middle}");
                let spark = at(merged, 100 + 10 * number, 350)[1];
                assert!((spark - 0.104).abs() < 0.01, "{number}: {spark}");
            }
            // Lamps do not get brighter.
            let lamp = at(merged, 401, 481);
            assert!((lamp[0] - 0.6).abs() < 0.01, "{lamp:?}");
            // The sky is neither brighter nor has it more noise.
            let sky: Vec<f32> = (600..900).map(|x| at(merged, x, 100)[1] - 0.004).collect();
            let average = sky.iter().sum::<f32>() / 300.0;
            let noise = (sky.iter().map(|v| v * v).sum::<f32>() / 300.0).sqrt();
            assert!(average.abs() < 0.0002, "{average}");
            assert!(noise < 0.0008, "{noise}");
        }
        // Between two lights. The green one is twice as bright for the eye as the red one.
        let between = |pixels: &[[f32; 3]]| light(at(pixels, 250, 200));
        let single = light(at(&photos[0], 250, 200));
        assert!(between(&bright) < 2.2 * single);
        assert!(between(&sum) > 2.5 * single);
    }
}
