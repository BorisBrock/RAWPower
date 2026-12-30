//! Merges photos of the stars into one with less noise.
//!
//! The sky is moved so that the stars meet, while the ground stays where it is. Which part is
//! sky is told by what fits better: photos that are moved with the stars, or those that are not.

use rayon::prelude::*;

use crate::{
    align::{blur, smoothstep},
    focus::{EVEN, Layer, fill, repair, ring},
    hdr::{between, highest},
    stars::{Movement, Way},
};

/// Pixels per side of the areas for which it is decided whether they are sky.
const CELL: usize = 4;
/// Pixels per side of the areas for which the brightness of the sky is measured.
const WIDE: usize = 64;
/// How much better one of both has to fit, to count, and to be certain. 1 is the most.
const BETTER: [f32; 2] = [0.2, 0.5];
/// For places without clear structures: how many areas around them are looked at together, and how
/// many times larger than by chance the difference has to be, to count, and to be certain.
const FURTHER: usize = 12;
const BY_CHANCE: [f32; 2] = [3.0, 8.0];
/// The brightness only tells sky and ground apart if it is wrong for at most this part of the areas
/// that are clear, and if there are enough of them.
const MIXED: f32 = 0.1;
const CLEAR_PART: f32 = 0.005;
/// How many areas around a place are close to it, and which part of them has to be clear.
const NEAR: usize = 40;
const ENOUGH_NEAR: f32 = 0.01;
/// Smaller parts of the ground in the sky, and of the sky in the ground, are errors. As a part of
/// the photo.
const SMALLEST: [f32; 2] = [0.002, 0.005];
/// Fainter bright pixels of the sensor are also replaced on the ground. The others could be lamps.
const LAMP: f32 = 0.05;
/// How much brighter than the noise coloured dots on the ground are.
const DOT: f32 = 6.0;
/// More photos do not tell more about the ground.
const ENOUGH: usize = 24;
/// How often the border of the ground is improved at most.
const ROUNDS: usize = 40;
/// How far stars have to move, so that bright pixels of the sensor are something else.
const MOVED: f64 = 6.0;
/// Close to the edge of a photo, it counts less, over this many pixels.
const BORDER: f64 = 32.0;
/// With fewer photos, nobody knows what is unusual.
const FEWEST: f32 = 4.0;
/// From this many photos on, unusual light is left out at once, if it is that far above the
/// usual noise.
const KNOWN: f32 = 12.0;
const FAR: f32 = 5.0;
/// The same for the brightest photo of each pixel, compared with that of all other pixels.
const UNUSUAL: f32 = 6.0;

/// A small copy of a photo, to find the ground.
pub struct Small {
    columns: usize,
    values: Vec<f32>,
}

impl Small {
    pub fn new(pixels: &[[f32; 3]], width: usize) -> Self {
        let height = pixels.len() / width;
        let [columns, rows] = [width, height].map(|size| size.div_ceil(CELL));
        let values = (0..columns * rows)
            .into_par_iter()
            .map(|i| {
                let (left, top) = (i % columns * CELL, i / columns * CELL);
                let (mut sum, mut count) = (0.0, 0);
                for y in top..(top + CELL).min(height) {
                    for pixel in &pixels[y * width + left..y * width + (left + CELL).min(width)] {
                        sum += light(*pixel);
                        count += 1;
                    }
                }
                // With the root, the noise is similar in dark and bright areas.
                (sum / count as f32).max(0.0).sqrt()
            })
            .collect();
        Self { columns, values }
    }

    /// Whether the photo at `i` is one of those that are needed.
    pub fn is_needed(i: usize, count: usize, main: usize) -> bool {
        i == main || i.is_multiple_of(count.div_ceil(ENOUGH))
    }

    /// Without single faults of the sensor and differences in brightness, and with less noise.
    fn prepared(&self, faults: &[usize], width: usize) -> Vec<f32> {
        let mut values = self.values.clone();
        let rows = values.len() / self.columns;
        for i in faults {
            let (x, y) = (i % width / CELL, i / width / CELL);
            let near = [
                (x.saturating_sub(2), y),
                ((x + 2).min(self.columns - 1), y),
                (x, y.saturating_sub(2)),
                (x, (y + 2).min(rows - 1)),
            ];
            let sum: f32 = near
                .map(|(x, y)| self.values[y * self.columns + x])
                .iter()
                .sum();
            values[y * self.columns + x] = sum / 4.0;
        }
        let mut sorted = values.clone();
        let half = sorted.len() / 2;
        let middle = *sorted.select_nth_unstable_by(half, f32::total_cmp).1;
        let values: Vec<[f32; 1]> = values.into_iter().map(|v| [v - middle]).collect();
        let smooth = blur(&values, self.columns, 1);
        smooth.into_iter().map(|[v]| v).collect()
    }
}

fn light([r, g, b]: [f32; 3]) -> f32 {
    0.25 * r + 0.5 * g + 0.25 * b
}

/// The bright pixels of the sensor among `hot`, which are too bright in all photos. Where the sky
/// does not move, they could be stars.
pub fn faults(hot: Vec<usize>, size: [usize; 2], movements: &[Movement]) -> Vec<usize> {
    let ways: Vec<Way> = movements.iter().map(|m| Way::new(size, m)).collect();
    let moves = |i: &usize| {
        let place = middle(*i, size[0], 1);
        ways.iter().any(|way| {
            way.to(place)
                .is_none_or(|[x, y]| (x - place[0]).hypot(y - place[1]) > MOVED)
        })
    };
    hot.into_par_iter().filter(moves).collect()
}

/// The middle of an area.
fn middle(i: usize, columns: usize, cell: usize) -> [f64; 2] {
    [i % columns, i / columns].map(|at| (at as f64 + 0.5) * cell as f64)
}

/// Smoothly between areas of `cell` pixels.
fn mix<const N: usize>(
    cells: &[[f32; N]],
    columns: usize,
    cell: usize,
    place: [f64; 2],
) -> [f32; N] {
    let rows = cells.len() / columns;
    let split = |at: f64, count: usize| {
        let at = (at / cell as f64 - 0.5).clamp(0.0, (count - 1) as f64);
        (
            at as usize,
            (at as usize + 1).min(count - 1),
            at.fract() as f32,
        )
    };
    let ((left, right, x), (top, bottom, y)) = (split(place[0], columns), split(place[1], rows));
    let [a, b, c, d] = [(top, left), (top, right), (bottom, left), (bottom, right)]
        .map(|(row, column)| cells[row * columns + column]);
    std::array::from_fn(|i| {
        let (upper, lower) = (a[i] + (b[i] - a[i]) * x, c[i] + (d[i] - c[i]) * x);
        upper + (lower - upper) * y
    })
}

/// Which part of a photo is sky, from 0 to 1 for each small area.
pub struct Sky(Vec<[f32; 1]>);

impl Sky {
    /// Everything moves with the stars.
    pub fn everywhere([width, height]: [usize; 2]) -> Self {
        Self(vec![[1.0]; width.div_ceil(CELL) * height.div_ceil(CELL)])
    }

    /// The first photo has to be the main one.
    pub fn find(photos: &[(&Small, Movement)], size: [usize; 2], faults: &[usize]) -> Self {
        let columns = size[0].div_ceil(CELL);
        let mut prepared = photos
            .iter()
            .map(|(small, _)| small.prepared(faults, size[0]));
        let Some(main) = prepared.next() else {
            return Self::everywhere(size);
        };
        let others: Vec<Vec<f32>> = prepared.collect();
        let ways: Vec<Way> = photos[1..].iter().map(|(_, m)| Way::new(size, m)).collect();
        // How far the others differ from the main one at each place, if they do not move.
        let still: Vec<f32> = (0..main.len())
            .into_par_iter()
            .map(|i| {
                let squares = others.iter().map(|other| (other[i] - main[i]).powi(2));
                squares.sum::<f32>() / others.len().max(1) as f32
            })
            .collect();
        let least = (others.len() as f32 / 8.0).max(1.0);
        // The same if they move with the stars, without what comes from the ground.
        let measure = |ground: &[bool]| -> Vec<[f32; 3]> {
            (0..main.len())
                .into_par_iter()
                .map(|i| {
                    let place = middle(i, columns, CELL);
                    let (mut sum, mut count) = (0.0, 0.0);
                    for (other, way) in others.iter().zip(&ways) {
                        let Some([x, y]) = way.to(place).filter(|place| is_inside(*place, size))
                        else {
                            continue;
                        };
                        if ground[y as usize / CELL * columns + x as usize / CELL] {
                            continue;
                        }
                        let [value] = mix(other.as_chunks::<1>().0, columns, CELL, [x, y]);
                        // Between the areas, there is less noise.
                        let less = [x, y].map(|at| {
                            let part = (at / CELL as f64 - 0.5).rem_euclid(1.0) as f32;
                            1.0 - 2.0 / 3.0 * part * (1.0 - part)
                        });
                        let missing = 0.5 * still[i] * (1.0 - less[0] * less[1]);
                        sum += (value - main[i]).powi(2) + missing;
                        count += 1.0;
                    }
                    match count >= least {
                        true => [sum / count, still[i], 1.0],
                        false => [0.0; 3],
                    }
                })
                .collect()
        };
        let compare = |ground: &[bool]| -> Vec<[f32; 2]> {
            let compared = measure(ground);
            (blur(&compared, columns, 2).into_iter())
                .map(|[moved, still, part]| match part > 0.2 {
                    // Above 0 for the ground.
                    true => {
                        let better = (moved - still) / (moved + still).max(1e-12);
                        [better, smoothstep(BETTER, better.abs())]
                    }
                    false => [0.0; 2],
                })
                .collect()
        };
        // At first, the sky next to the ground looks like ground, too, as other photos have moved
        // it there. Without what is ground for sure, less and less of it does.
        let mut found = compare(&vec![false; main.len()]);
        let mut ground: Vec<bool> = found
            .iter()
            .map(|[better, _]| *better > BETTER[0])
            .collect();
        for _ in 0..ROUNDS {
            let mut changed = 0;
            let new = compare(&ground);
            for ((old, new), ground) in found.iter_mut().zip(new).zip(&mut ground) {
                if *ground && new != [0.0; 2] && new[0] <= BETTER[0] {
                    *old = new;
                    *ground = false;
                    changed += 1;
                }
            }
            if changed < main.len() / 20_000 + 1 {
                break;
            }
        }
        // Where nothing is clear, many areas together may tell more.
        let unclear: Vec<[f32; 3]> = (measure(&ground).into_par_iter().zip(&found))
            .map(
                |([moved, still, part], [_, certain])| match part > 0.0 && *certain < 0.1 {
                    true => [moved - still, (moved - still).powi(2), 1.0],
                    false => [0.0; 3],
                },
            )
            .collect();
        let together = blur(&blur(&unclear, columns, FURTHER), columns, FURTHER);
        for (found, [difference, square, part]) in found.iter_mut().zip(together) {
            // Neighbours are not independent, as they were blurred.
            let count = part * (2 * FURTHER + 1).pow(2) as f32 / 9.0;
            if found[1] < 0.1 && count > 10.0 {
                let chance = (square / part / count).max(1e-20).sqrt();
                let better = difference / part / chance;
                *found = [better, 0.5 * smoothstep(BY_CHANCE, better.abs())];
            }
        }
        // Usually, the ground is much darker.
        let bright = blur(main.as_chunks::<1>().0, columns, 1);
        let clear = |is_ground: bool| -> Vec<f32> {
            let clear = found
                .iter()
                .zip(&bright)
                .filter(|([better, certain], _)| *certain > 0.5 && (*better > 0.0) == is_ground);
            clear.map(|(_, [bright])| *bright).collect()
        };
        if let Some([limit, difference]) = border(clear(true), clear(false), main.len()) {
            // The corners often are darker, so what is clear close to a place decides, if there is
            // enough of it.
            let near = |is_ground: bool| -> Vec<[f32; 2]> {
                let clear = (found.par_iter().zip(&bright)).map(|([better, certain], [bright])| {
                    match *certain > 0.5 && (*better > 0.0) == is_ground {
                        true => [*bright, 1.0],
                        false => [0.0; 2],
                    }
                });
                let clear: Vec<[f32; 2]> = clear.collect();
                let near = blur(&blur(&clear, columns, NEAR), columns, NEAR).into_iter();
                near.map(|[sum, part]| [sum / part.max(1e-9), part])
                    .collect()
            };
            let near = near(true).into_iter().zip(near(false));
            for ((found, [bright]), (ground, sky)) in found.iter_mut().zip(&bright).zip(near) {
                if found[1] > 0.5 {
                    continue;
                }
                let half = 0.5 * difference;
                let has_sky = sky[1] > ENOUGH_NEAR;
                // Clouds may look like ground, but not as dark.
                let has_ground = ground[1] > ENOUGH_NEAR && !(has_sky && ground[0] > sky[0] - half);
                let limit = match (has_ground, has_sky) {
                    (true, true) => 0.5 * (ground[0] + sky[0]),
                    (true, false) => ground[0] + half,
                    (false, true) => sky[0] - half,
                    (false, false) => limit,
                };
                let is_ground = *bright < limit;
                *found = [if is_ground { 1.0 } else { -1.0 }, 0.5];
            }
        }
        // What is neither belongs to what is around it.
        let certain = (found.into_iter())
            .map(|[better, certain]| [if better > 0.0 { certain } else { 0.0 }, certain])
            .collect();
        let rows = main.len() / columns;
        let filled = fill(Layer {
            width: columns,
            height: rows,
            pixels: certain,
        });
        // Single areas are errors.
        let sky: Vec<[f32; 1]> = filled
            .into_iter()
            .map(|ground| [1.0 - f32::from(ground)])
            .collect();
        let most = blur(&sky, columns, EVEN).into_iter();
        let mut sky: Vec<bool> = most.map(|[part]| part > 0.5).collect();
        for (value, smallest) in [false, true].into_iter().zip(SMALLEST) {
            remove_small(
                &mut sky,
                columns,
                value,
                (smallest * main.len() as f32) as usize,
            );
        }
        let sky: Vec<[f32; 1]> = sky
            .into_iter()
            .map(|sky| [f32::from(u8::from(sky))])
            .collect();
        Self(blur(&sky, columns, 1))
    }

    /// How much of the photo is ground.
    pub fn ground(&self) -> f32 {
        1.0 - self.0.iter().map(|[sky]| sky).sum::<f32>() / self.0.len() as f32
    }

    fn at(&self, width: usize, place: [f64; 2]) -> f32 {
        let [sky] = mix(&self.0, width.div_ceil(CELL), CELL, place);
        sky
    }
}

/// The brightness between the ground and the sky, if there is one, and how far both are from each
/// other. `count` is that of all areas.
fn border(mut ground: Vec<f32>, mut sky: Vec<f32>, count: usize) -> Option<[f32; 2]> {
    if (ground.len().min(sky.len()) as f32) < CLEAR_PART * count as f32 {
        return None;
    }
    ground.sort_by(f32::total_cmp);
    sky.sort_by(f32::total_cmp);
    let wrong = |limit: f32| {
        let bright = ground.len() - ground.partition_point(|v| *v < limit);
        let dark = sky.partition_point(|v| *v < limit);
        (bright as f32 / ground.len() as f32).max(dark as f32 / sky.len() as f32)
    };
    let limits = (0..200).map(|i| sky[sky.len() * i / 1000]);
    let (least, limit) = limits
        .map(|limit| (wrong(limit), limit))
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    let difference = sky[sky.len() / 2] - ground[ground.len() / 2];
    (least < MIXED).then_some([limit, difference])
}

/// Changes connected areas with this value, if there are fewer than `smallest`.
fn remove_small(areas: &mut [bool], columns: usize, value: bool, smallest: usize) {
    let mut seen = vec![false; areas.len()];
    let (mut group, mut next) = (Vec::new(), Vec::new());
    for start in 0..areas.len() {
        if seen[start] || areas[start] != value {
            continue;
        }
        seen[start] = true;
        group.clear();
        next.push(start);
        while let Some(i) = next.pop() {
            group.push(i);
            let x = i % columns;
            let near = [
                (x > 0).then(|| i - 1),
                (x + 1 < columns).then_some(i + 1),
                i.checked_sub(columns),
                Some(i + columns).filter(|i| *i < areas.len()),
            ];
            for i in near.into_iter().flatten() {
                if !seen[i] && areas[i] == value {
                    seen[i] = true;
                    next.push(i);
                }
            }
        }
        if group.len() < smallest {
            for i in &group {
                areas[*i] = !value;
            }
        }
    }
}

fn is_inside([x, y]: [f64; 2], [width, height]: [usize; 2]) -> bool {
    x >= 0.0 && y >= 0.0 && x < width as f64 && y < height as f64
}

/// Adds up photos. Only one of them has to be in the memory at a time.
pub struct StarMerger {
    size: [usize; 2],
    sky: Sky,
    faults: Vec<usize>,
    /// How bright the sky of the main photo is.
    wanted: Option<Vec<[f32; 3]>>,
    /// Colours, multiplied with how much they count, and that.
    sums: Vec<[f32; 4]>,
    /// What is needed to leave out satellites; empty to keep them.
    unusual: Vec<Unusual>,
}

#[derive(Clone, Copy)]
struct Unusual {
    /// Of the squares of the light.
    squares: f32,
    /// The brightest one of all photos, and how much it counts.
    brightest: [f32; 3],
    part: f32,
}

impl Unusual {
    /// The average light and its variance without the brightest photo, and how many are left.
    fn others(&self, sum: &[f32; 4]) -> [f32; 3] {
        let own = light(self.brightest);
        let count = (sum[3] - self.part).max(1e-3);
        let average = (light([sum[0], sum[1], sum[2]]) - self.part * own) / count;
        let squares = (self.squares - self.part * own * own) / count;
        [average, (squares - average * average).max(1e-12), count]
    }
}

impl StarMerger {
    /// `faults` are bright pixels of the sensor.
    pub fn new(size: [usize; 2], sky: Sky, faults: Vec<usize>, remove_satellites: bool) -> Self {
        let count = size[0] * size[1];
        let unusual = Unusual {
            squares: 0.0,
            brightest: [f32::NEG_INFINITY; 3],
            part: 0.0,
        };
        Self {
            size,
            sky,
            faults,
            wanted: None,
            sums: vec![[0.0; 4]; count],
            unusual: vec![unusual; if remove_satellites { count } else { 0 }],
        }
    }

    /// The main photo has to be the first one. `gain` makes this one as bright.
    pub fn add(&mut self, pixels: &mut [[f32; 3]], movement: &Movement, gain: f32) {
        let size = self.size;
        let [width, height] = size;
        if self.wanted.is_none() {
            let sky = &self.sky;
            self.faults
                .retain(|i| light(pixels[*i]) < LAMP || sky.at(width, middle(*i, width, 1)) > 0.5);
        }
        repair(pixels, size, &self.faults);
        let pixels = &*pixels;
        let own = self.brightness(pixels, gain);
        let is_main = self.wanted.is_none();
        let wanted = self.wanted.get_or_insert_with(|| own.clone());
        let way = Way::new(size, movement);
        let (sky, columns) = (&self.sky, width.div_ceil(WIDE));
        // What this photo tells about a pixel, and how much it counts.
        let color = |x: usize, y: usize| -> ([f32; 3], f32) {
            let place = [x as f64 + 0.5, y as f64 + 0.5];
            let still = pixels[y * width + x].map(|v| v * gain);
            if is_main {
                return (still, 1.0);
            }
            let part = sky.at(width, place);
            let ground = 1.0 - part;
            let moved = way.to(place).filter(|_| part > 0.0);
            let Some([u, v]) = moved.filter(|place| is_inside(*place, size)) else {
                return (still, ground);
            };
            let inside = u.min(v).min(width as f64 - u).min(height as f64 - v);
            // The other photo may have ground there.
            let clear = (2.0 * sky.at(width, [u, v]) - 1.0).max(0.0);
            let part = part * clear * (inside / BORDER).min(1.0) as f32;
            if part <= 0.0 {
                return (still, ground);
            }
            // The sky often is brighter on one side, and the corners darker. That does not move
            // with the stars.
            let here = mix(wanted, columns, WIDE, place);
            let there = mix(&own, columns, WIDE, [u, v]);
            let moved = between(pixels, size, [u, v]);
            let sum = part + ground;
            let color = [0, 1, 2].map(|c| {
                let moved = moved[c] * gain + here[c] - there[c];
                (part * moved + ground * still[c]) / sum
            });
            (color, sum)
        };
        let add = |sum: &mut [f32; 4], color: [f32; 3], part: f32| {
            for c in 0..3 {
                sum[c] += part * color[c];
            }
            sum[3] += part;
        };
        if self.unusual.is_empty() {
            self.sums.par_iter_mut().enumerate().for_each(|(i, sum)| {
                let (color, part) = color(i % width, i / width);
                add(sum, color, part);
            });
            return;
        }
        let all = self.sums.par_iter_mut().zip(&mut self.unusual).enumerate();
        all.for_each(|(i, (sum, unusual))| {
            let (color, part) = color(i % width, i / width);
            if part <= 0.0 {
                return;
            }
            let own = light(color);
            if sum[3] >= KNOWN {
                let [average, variance, _] = unusual.others(sum);
                if own > average + FAR * variance.sqrt() {
                    return;
                }
            }
            add(sum, color, part);
            unusual.squares += part * own * own;
            if own > light(unusual.brightest) {
                (unusual.brightest, unusual.part) = (color, part);
            }
        });
    }

    /// How bright the sky is in large areas, without its stars.
    fn brightness(&self, pixels: &[[f32; 3]], gain: f32) -> Vec<[f32; 3]> {
        let [width, height] = self.size;
        let [columns, rows] = self.size.map(|size| size.div_ceil(WIDE));
        let mut cells: Vec<[f32; 4]> = (0..columns * rows)
            .into_par_iter()
            .map(|i| {
                let (left, top) = (i % columns * WIDE, i / columns * WIDE);
                let mut values: [Vec<f32>; 3] = [const { Vec::new() }; 3];
                for y in (top..(top + WIDE).min(height)).step_by(2) {
                    for x in (left..(left + WIDE).min(width)).step_by(2) {
                        let [sky] = self.sky.0[y / CELL * width.div_ceil(CELL) + x / CELL];
                        if sky > 0.99 {
                            for (values, v) in values.iter_mut().zip(pixels[y * width + x]) {
                                values.push(v * gain);
                            }
                        }
                    }
                }
                let count = values[0].len();
                if count < 32 {
                    return [0.0; 4];
                }
                let part = count as f32 / (WIDE * WIDE / 4) as f32;
                let [r, g, b] = values.map(|mut values| {
                    part * *values.select_nth_unstable_by(count / 2, f32::total_cmp).1
                });
                [r, g, b, part]
            })
            .collect();
        if cells.iter().all(|cell| cell[3] <= 0.0) {
            return vec![[0.0; 3]; cells.len()];
        }
        cells = blur(&cells, columns, 1);
        // Continue it into the ground.
        while cells.iter().any(|cell| cell[3] <= 0.0) {
            let wider = blur(&cells, columns, 1);
            for (cell, wider) in cells.iter_mut().zip(wider) {
                if cell[3] <= 0.0 && wider[3] > 0.0 {
                    // Each step has the same weight. Otherwise, it would soon be too small for a
                    // number, and this would never end.
                    *cell = wider.map(|v| v / wider[3]);
                }
            }
        }
        let cells = cells.into_iter();
        cells
            .map(|[r, g, b, part]| [r, g, b].map(|v| v / part))
            .collect()
    }

    /// As bright as the main photo.
    pub fn finish(mut self) -> Vec<[f32; 3]> {
        if !self.unusual.is_empty() {
            let remove = self.satellites();
            let sums = self.sums.par_iter_mut().zip(&self.unusual).zip(remove);
            sums.for_each(|((sum, unusual), remove)| {
                if remove {
                    for (sum, v) in sum.iter_mut().zip(unusual.brightest) {
                        *sum -= unusual.part * v;
                    }
                    sum[3] -= unusual.part;
                }
            });
        }
        let sums = std::mem::take(&mut self.sums).into_par_iter();
        let mut pixels: Vec<[f32; 3]> = sums
            .map(|[r, g, b, count]| [r, g, b].map(|sum| sum / count.max(1e-12)))
            .collect();
        let dots = self.dots(&pixels);
        repair(&mut pixels, self.size, &dots);
        pixels
    }

    /// Single pixels on the ground with too much of one colour, which are faint faults of the
    /// sensor. They only become visible when the noise is gone.
    fn dots(&self, pixels: &[[f32; 3]]) -> Vec<usize> {
        let width = self.size[0];
        let is_ground = |i: usize| self.sky.at(width, middle(i, width, 1)) < 0.5;
        let above = |i: usize| {
            let around = ring(pixels, self.size, i);
            [0, 1, 2].map(|c| pixels[i][c] - around[c])
        };
        let some: Vec<[f32; 3]> = (0..pixels.len())
            .into_par_iter()
            .step_by(23)
            .filter(|i| is_ground(*i))
            .map(above)
            .collect();
        if some.is_empty() {
            return Vec::new();
        }
        let noise = [0, 1, 2].map(|c| {
            let mut values: Vec<f32> = some.iter().map(|above| above[c].abs()).collect();
            let half = values.len() / 2;
            1.48 * *values.select_nth_unstable_by(half, f32::total_cmp).1
        });
        (0..pixels.len())
            .into_par_iter()
            .filter(|i| {
                let above = above(*i);
                let is_clear = (0..3).any(|c| above[c] > DOT * noise[c].max(1e-7));
                if !is_clear || light(pixels[*i]) > LAMP || !is_ground(*i) {
                    return false;
                }
                let mut sorted = above;
                sorted.sort_by(f32::total_cmp);
                // Lamps and structures have more than one colour.
                sorted[1] < 0.35 * sorted[2]
            })
            .collect()
    }

    /// Where the brightest photo has something that the others do not have.
    fn satellites(&self) -> Vec<bool> {
        let width = self.size[0];
        let (sums, unusual) = (&self.sums, &self.unusual);
        let variance: Vec<[f32; 1]> = (sums.par_iter().zip(unusual))
            .map(|(sum, unusual)| [unusual.others(sum)[1]])
            .collect();
        // Single pixels of few photos do not tell enough.
        let variance = blur(&variance, width, 2);
        let above: Vec<[f32; 1]> = (sums.par_iter().zip(unusual).zip(&variance))
            .map(|((sum, unusual), [variance])| {
                let [average, _, count] = unusual.others(sum);
                [
                    match count + unusual.part < FEWEST || count < FEWEST - 1.5 {
                        true => 0.0,
                        false => (light(unusual.brightest) - average) / variance.sqrt(),
                    },
                ]
            })
            .collect();
        drop(variance);
        let above = blur(&above, width, 1);
        // By chance, the brightest one is always a bit above the others.
        let mut some: Vec<f32> = (above.iter().step_by(37))
            .map(|[above]| *above)
            .filter(|above| *above > 0.0)
            .collect();
        if some.is_empty() {
            return vec![false; above.len()];
        }
        let half = some.len() / 2;
        let usual = *some.select_nth_unstable_by(half, f32::total_cmp).1;
        (some.iter_mut()).for_each(|above| *above = (*above - usual).abs());
        let spread = 1.48 * *some.select_nth_unstable_by(half, f32::total_cmp).1;
        let limit = usual + UNUSUAL * spread.max(0.05);
        let found: Vec<f32> = (above.par_iter())
            .map(|[above]| f32::from(u8::from(*above > limit)))
            .collect();
        // With its soft edges.
        let found = highest(&found, width, 1);
        found.into_iter().map(|found| found > 0.0).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{HotPixels, find_stars, follow_stars, stars::tests::turned};

    const SIZE: [usize; 2] = [900, 600];
    const HORIZON: usize = 400;
    const FAULT: usize = 150 * SIZE[0] + 700;

    fn random(seed: &mut u64) -> f32 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) as f32 / (1_u64 << 31) as f32
    }

    /// Stars, a ground with structures, noise, and what `extra` adds.
    fn photo(
        movement: &Movement,
        seed: u64,
        noise: f32,
        extra: impl Fn(usize, usize) -> f32,
    ) -> Vec<[f32; 3]> {
        let mut light = vec![0.0; SIZE[0] * SIZE[1]];
        let mut stars = 5;
        let way = Way::new(SIZE, movement);
        for _ in 0..500 {
            let star =
                [0, 1].map(|i| f64::from(random(&mut stars)) * (SIZE[i] + 200) as f64 - 100.0);
            let strength = 0.05 + 0.3 * random(&mut stars).powi(3);
            let Some([x, y]) = way.to(star) else { continue };
            for row in (y - 6.0).max(0.0) as usize..((y + 7.0).max(0.0) as usize).min(SIZE[1]) {
                for column in
                    (x - 6.0).max(0.0) as usize..((x + 7.0).max(0.0) as usize).min(SIZE[0])
                {
                    let far = (column as f64 + 0.5 - x).powi(2) + (row as f64 + 0.5 - y).powi(2);
                    light[row * SIZE[0] + column] += strength * (-far / 3.0).exp() as f32;
                }
            }
        }
        let mut grains = seed + 1000;
        (0..light.len())
            .map(|i| {
                let (x, y) = (i % SIZE[0], i / SIZE[0]);
                // Brighter on the right, which does not move.
                let sky = 0.02 + 0.03 * x as f32 / SIZE[0] as f32;
                let own = if is_ground(x, y) {
                    ground(x, y)
                } else {
                    sky + light[i]
                };
                let fault = if i == FAULT { 0.3 } else { 0.0 };
                [own + extra(x, y) + fault + noise * (random(&mut grains) - 0.5); 3]
            })
            .collect()
    }

    fn is_ground(x: usize, y: usize) -> bool {
        // A tree.
        y > HORIZON || (x.abs_diff(300) < 30 && y > 250)
    }

    fn ground(x: usize, y: usize) -> f32 {
        let wave = |x: usize, length: f32| (x as f32 / length).sin();
        0.012 + 0.004 * (wave(x, 2.1) * wave(y, 2.7) + wave(x + y, 9.0))
    }

    fn error(a: &[[f32; 3]], b: &[[f32; 3]], used: impl Fn(usize, usize) -> bool) -> f32 {
        let (mut sum, mut count) = (0.0, 0);
        for i in (0..a.len()).filter(|i| used(i % SIZE[0], i / SIZE[0])) {
            sum += (a[i][1] - b[i][1]).powi(2);
            count += 1;
        }
        (sum / count as f32).sqrt()
    }

    #[test]
    fn stars_and_ground_are_both_sharp() {
        let noise = 0.02;
        let satellite = |x: usize, y: usize| match (x + 2 * y).abs_diff(700) < 3 {
            true => 0.03,
            false => 0.0,
        };
        let movements: Vec<Movement> = (0..10)
            .map(|i| turned(0.5 * f64::from(i - 5), 0.0, SIZE))
            .collect();
        let mut photos: Vec<_> = (movements.iter().enumerate())
            .map(|(i, movement)| {
                photo(movement, i as u64, noise, |x, y| {
                    if i == 3 { satellite(x, y) } else { 0.0 }
                })
            })
            .collect();
        let wanted = photo(&movements[5], 0, 0.0, |_, _| 0.0);

        let stars: Vec<_> = photos
            .iter()
            .map(|photo| find_stars(photo, SIZE[0]))
            .collect();
        let found = follow_stars(&stars, SIZE, 5);
        let found: Vec<Movement> = found.into_iter().map(|found| found.unwrap()).collect();
        let mut hot = HotPixels::new(SIZE[0], SIZE[1]);
        photos.iter().for_each(|photo| hot.look(photo));
        let faults = faults(hot.found(), SIZE, &found);
        assert!(faults.contains(&FAULT));
        let small: Vec<Small> = photos
            .iter()
            .map(|photo| Small::new(photo, SIZE[0]))
            .collect();
        let order = [5, 0, 1, 2, 3, 4, 6, 7, 8, 9];
        let sky = || {
            let photos: Vec<_> = order.iter().map(|i| (&small[*i], found[*i])).collect();
            Sky::find(&photos, SIZE, &faults)
        };
        let mask = sky();
        let wrong = (0..SIZE[0] * SIZE[1]).filter(|i| {
            let (x, y) = (i % SIZE[0], i / SIZE[0]);
            (mask.at(SIZE[0], middle(*i, SIZE[0], 1)) > 0.5) == is_ground(x, y)
        });
        let wrong = wrong.count() as f32 / (SIZE[0] * SIZE[1]) as f32;
        assert!(wrong < 0.05, "{wrong} of the ground is wrong");

        let mut merge = |sky: Sky, remove: bool| {
            let mut merger = StarMerger::new(SIZE, sky, faults.clone(), remove);
            for i in order {
                merger.add(&mut photos[i], &found[i], 1.0);
            }
            merger.finish()
        };
        let merged = merge(sky(), true);
        let single = noise / 12.0_f32.sqrt();
        let in_sky = |x: usize, y: usize| y < 240 && (50..850).contains(&x) && y > 50;
        let way = Way::new(SIZE, &movements[3]);
        let near = |x: usize, y: usize| {
            let [x, y] = way.to([x as f64 + 0.5, y as f64 + 0.5]).unwrap();
            (x + 2.0 * y - 700.0).abs() < 4.0
        };
        for (name, error) in [
            (
                "sky",
                error(&merged, &wanted, |x, y| in_sky(x, y) && !near(x, y)),
            ),
            (
                "satellite",
                error(&merged, &wanted, |x, y| in_sky(x, y) && near(x, y)),
            ),
            ("ground", error(&merged, &wanted, |_, y| y > HORIZON + 10)),
            (
                "border",
                error(&merged, &wanted, |_, y| y.abs_diff(HORIZON) < 10),
            ),
        ] {
            let limit = if name == "border" { 0.85 } else { 0.55 };
            assert!(
                error < limit * single,
                "{name}: {error} instead of {single}"
            );
        }
        assert!(merged[FAULT][1] < 0.1, "{}", merged[FAULT][1]);

        // The other settings.
        let kept = merge(sky(), false);
        let trace = error(&kept, &merged, |x, y| in_sky(x, y) && near(x, y));
        assert!(trace > 0.002, "{trace}");
        let blurred = merge(Sky::everywhere(SIZE), true);
        let ground = error(&blurred, &wanted, |_, y| y > HORIZON + 10);
        assert!(ground > 0.6 * single, "{ground}");
    }

    #[test]
    fn a_little_sky_is_enough() {
        // Only a small part at the left, and far more ground than usual.
        let size = [6400, 128];
        let mut sky = Sky::everywhere(size);
        let columns = size[0] / CELL;
        for (i, sky) in sky.0.iter_mut().enumerate() {
            sky[0] = f32::from(u8::from(i % columns < 32));
        }
        let merger = StarMerger::new(size, sky, Vec::new(), true);
        let pixels = vec![[0.1, 0.2, 0.3]; size[0] * size[1]];
        for cell in merger.brightness(&pixels, 1.0) {
            for (found, wanted) in cell.into_iter().zip([0.1, 0.2, 0.3]) {
                assert!((found - wanted).abs() < 1e-3, "{cell:?}");
            }
        }
    }
}
