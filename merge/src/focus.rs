//! Merges photos with a different focus into one that is sharp everywhere.
//!
//! For each place, the photo with the strongest fine details is used. The photos are blended
//! separately for each size of details (Burt and Adelson, 1983), so that no borders are visible.

use rayon::prelude::*;

use crate::{
    align::{Matrix, apply, blur, smoothstep},
    hdr::between,
};

/// Pixels per side of the areas for which the sharpness is measured.
const CELL: usize = 4;
/// How far around a place details count, in areas, and how much. Where there are none close to
/// it, those further away decide, instead of the noise.
const AROUND: [(usize, f32); 3] = [(1, 1.0), (4, 0.25), (16, 0.05)];
/// With fewer photos, details could be sharp in all of them, and look like faults of the sensor.
const ENOUGH: usize = 5;
/// How much brighter than its surroundings a pixel of the sensor has to be in all photos to be a
/// fault: the part of their light, and in addition to that.
const HOT: [f32; 2] = [0.03, 0.001];
/// Single areas that differ from those around them are errors. This is how far these are.
pub(crate) const EVEN: usize = 2;
/// How much sharper than the usual photo the sharpest one has to be, so that it is not chosen
/// by noise, and so that this is certain.
const CERTAIN: [f32; 2] = [1.5, 2.5];
/// The coarsest copy has at least this many pixels on its short edge.
const COARSEST: usize = 16;

/// How strong the fine details are in each area of a photo.
pub struct Sharpness {
    size: [usize; 2],
    columns: usize,
    values: Vec<[f32; 1]>,
}

/// Finds pixels of the sensor that are too bright in all photos. As the photos are moved to fit,
/// each of them would become a line of dots.
pub struct HotPixels {
    size: [usize; 2],
    count: usize,
    /// The least that each pixel was brighter than those around it, as a part of what is needed.
    least: Vec<f32>,
}

impl HotPixels {
    pub fn new(width: usize, height: usize) -> Self {
        Self {
            size: [width, height],
            count: 0,
            least: vec![f32::INFINITY; width * height],
        }
    }

    pub fn look(&mut self, pixels: &[[f32; 3]]) {
        self.count += 1;
        let size = self.size;
        let least = self.least.par_iter_mut().enumerate();
        least.for_each(|(i, least)| {
            let around = ring(pixels, size, i);
            let brighter =
                |c: usize| (pixels[i][c] - around[c]) / (HOT[0] * around[c].max(0.0) + HOT[1]);
            *least = least.min(brighter(0).max(brighter(1)).max(brighter(2)));
        });
    }

    /// Their positions.
    pub fn found(self) -> Vec<usize> {
        if self.count < ENOUGH {
            return Vec::new();
        }
        // Noise can be bright in all of them by chance. A sample tells how much.
        let mut some: Vec<f32> = self.least.iter().step_by(61).copied().collect();
        let most = some.len() * 99 / 100;
        let noise = *some.select_nth_unstable_by(most, f32::total_cmp).1;
        let needed = (4.0 * noise).max(1.0);
        (0..self.least.len())
            .into_par_iter()
            .filter(|i| self.least[*i] >= needed)
            .collect()
    }
}

/// The average of the pixels at a distance of two, as the colours of a hot pixel have spread to
/// its neighbours.
pub(crate) fn ring(pixels: &[[f32; 3]], [width, height]: [usize; 2], i: usize) -> [f32; 3] {
    const RING: [[isize; 2]; 12] = [
        [-2, -1],
        [-2, 0],
        [-2, 1],
        [2, -1],
        [2, 0],
        [2, 1],
        [-1, -2],
        [0, -2],
        [1, -2],
        [-1, 2],
        [0, 2],
        [1, 2],
    ];
    let mut sum = [0.0; 3];
    for [right, down] in RING {
        let x = (i % width).saturating_add_signed(right).min(width - 1);
        let y = (i / width).saturating_add_signed(down).min(height - 1);
        let pixel = pixels[y * width + x];
        sum = [0, 1, 2].map(|c| sum[c] + pixel[c]);
    }
    sum.map(|sum| sum / RING.len() as f32)
}

/// Replaces hot pixels, and those next to them.
pub fn repair(pixels: &mut [[f32; 3]], size: [usize; 2], hot: &[usize]) {
    let new: Vec<(usize, [f32; 3])> = (hot.par_iter())
        .map(|i| (*i, ring(pixels, size, *i)))
        .collect();
    for (i, color) in new {
        pixels[i] = color;
    }
}

impl Sharpness {
    pub fn new(pixels: &[[f32; 3]], width: usize) -> Self {
        let size = [width, pixels.len() / width];
        // Half of the size, as single pixels are mostly noise. With the root, the noise is similar
        // in dark and bright areas.
        let [w, h] = size.map(|size| (size / 2).max(1));
        let light: Vec<f32> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let at = |x: usize, y: usize| {
                    let row = (i / w * 2 + y).min(size[1] - 1) * width;
                    let [r, g, b] = pixels[row + (i % w * 2 + x).min(width - 1)];
                    0.25 * r + 0.5 * g + 0.25 * b
                };
                let sum = at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1);
                (sum / 4.0).max(0.0).sqrt()
            })
            .collect();
        let [columns, rows] = size.map(|size| size.div_ceil(CELL));
        let reach = CELL / 2;
        let values = (0..columns * rows)
            .into_par_iter()
            .map(|i| {
                let (left, top) = (i % columns * reach, i / columns * reach);
                let mut sum = 0.0;
                for y in top..top + reach {
                    for x in left..left + reach {
                        let at = |x: usize, y: usize| light[y.min(h - 1) * w + x.min(w - 1)];
                        let own = 2.0 * at(x, y);
                        let across = own - at(x.saturating_sub(1), y) - at(x + 1, y);
                        let down = own - at(x, y.saturating_sub(1)) - at(x, y + 1);
                        sum += across * across + down * down;
                    }
                }
                [sum]
            })
            .collect();
        Self {
            size,
            columns,
            values,
        }
    }
}

/// What is needed from all photos before `sharpest`.
pub fn prepare(photos: &mut [Sharpness]) {
    let Some(first) = photos.first() else {
        return;
    };
    // What stays at the same place of the sensor, and stands out from the noise.
    let mut fixed: Vec<f32> = vec![0.0; first.values.len()];
    if photos.len() >= ENOUGH {
        let least = |i: usize| {
            let values = photos.iter().map(|photo| photo.values[i][0]);
            values.fold(f32::INFINITY, f32::min)
        };
        fixed = (0..fixed.len()).into_par_iter().map(least).collect();
        let mut sorted = fixed.clone();
        let middle = sorted.len() / 2;
        let noise = *sorted.select_nth_unstable_by(middle, f32::total_cmp).1;
        (fixed.par_iter_mut()).for_each(|value| *value = (*value - noise).max(0.0));
    }
    for photo in photos {
        (photo.values.par_iter_mut().zip(&fixed)).for_each(|(value, fixed)| value[0] -= fixed);
        let mut sums = vec![[0.0]; photo.values.len()];
        for (reach, weight) in AROUND {
            let smooth = blur(&photo.values, photo.columns, reach);
            let smooth = blur(&smooth, photo.columns, reach);
            for (sum, [smooth]) in sums.iter_mut().zip(smooth) {
                sum[0] += weight * smooth;
            }
        }
        photo.values = sums;
    }
}

/// Which photo is the sharpest in each area of the main one. The photos must be in the order
/// of their focus. Each comes with the way from the main photo to it.
pub fn sharpest(photos: &[(&Sharpness, Matrix)], main: usize) -> Vec<u16> {
    let (first, _) = photos[main];
    let columns = first.columns;
    let rows = first.values.len() / columns;
    let found: Vec<[f32; 2]> = (0..first.values.len())
        .into_par_iter()
        .map_init(Vec::new, |values, i| {
            let place = [i % columns, i / columns].map(|at| (at as f64 + 0.5) * CELL as f64);
            values.clear();
            let mut best = (f32::NEG_INFINITY, main);
            for (photo, (sharpness, matrix)) in photos.iter().enumerate() {
                let [x, y] = apply(matrix, place);
                let [width, height] = sharpness.size.map(|size| size as f64);
                if x >= 0.0 && y >= 0.0 && x < width && y < height {
                    let cell = y as usize / CELL * columns + x as usize / CELL;
                    let [value] = sharpness.values[cell];
                    values.push(value);
                    if value > best.0 {
                        best = (value, photo);
                    }
                }
            }
            let middle = values.len().saturating_sub(1) / 2;
            let certain = match values.is_empty() {
                true => 0.0,
                false => {
                    let usual = *values.select_nth_unstable_by(middle, f32::total_cmp).1;
                    smoothstep(CERTAIN, best.0 / usual.max(1e-12))
                }
            };
            [best.1 as f32 * certain, certain]
        })
        .collect();
    let picks: Vec<u16> = fill(Layer {
        width: columns,
        height: rows,
        pixels: found,
    });
    // The one in the middle, as neighbours have a similar focus.
    (0..picks.len())
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % columns, i / columns);
            let mut near = [0; (2 * EVEN + 1) * (2 * EVEN + 1)];
            let mut count = 0;
            for y in y.saturating_sub(EVEN)..(y + EVEN + 1).min(rows) {
                for x in x.saturating_sub(EVEN)..(x + EVEN + 1).min(columns) {
                    near[count] = picks[y * columns + x];
                    count += 1;
                }
            }
            *near[..count].select_nth_unstable(count / 2).1
        })
        .collect()
}

/// Continues what is certain into the areas around it. Gets values times how certain they are,
/// and that.
pub(crate) fn fill(found: Layer<2>) -> Vec<u16> {
    let mut levels = vec![found];
    while let Some(last) = levels.last()
        && last.width.max(last.height) > 1
    {
        levels.push(last.half());
    }
    let mut coarse: Option<Layer<1>> = None;
    for level in levels.into_iter().rev() {
        let mut pixels = vec![[0.0]; level.pixels.len()];
        let rows = pixels.par_chunks_exact_mut(level.width).enumerate();
        rows.for_each(|(y, row)| {
            let around = (coarse.as_ref()).map(|coarse| coarse.doubled_row(y, level.width));
            for (x, target) in row.iter_mut().enumerate() {
                let [value, certain] = level.pixels[y * level.width + x];
                let own = value / certain.max(1e-9);
                target[0] = match &around {
                    // A quarter of the places is enough.
                    Some(around) => {
                        let [other] = around[x];
                        other + (own - other) * (4.0 * certain).min(1.0)
                    }
                    None => own,
                };
            }
        });
        coarse = Some(Layer {
            width: level.width,
            height: level.height,
            pixels,
        });
    }
    let filled = coarse.map_or(Vec::new(), |layer| layer.pixels);
    filled.into_iter().map(|[v]| v.round() as u16).collect()
}

/// Blends the photos. Only one of them has to be in the memory at a time.
pub struct FocusMerger {
    size: [usize; 2],
    picks: Vec<u16>,
    /// The details of each size, from the finest, and what is left at the end.
    levels: Vec<Layer<3>>,
}

pub(crate) struct Layer<const N: usize> {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; N]>,
}

impl FocusMerger {
    /// `picks` are from `sharpest`.
    pub fn new([width, height]: [usize; 2], picks: Vec<u16>) -> Self {
        let mut levels = Vec::new();
        let (mut w, mut h) = (width, height);
        loop {
            levels.push(Layer {
                width: w,
                height: h,
                pixels: vec![[0.0; 3]; w * h],
            });
            if w.min(h) / 2 < COARSEST {
                break;
            }
            (w, h) = (w.div_ceil(2), h.div_ceil(2));
        }
        Self {
            size: [width, height],
            picks,
            levels,
        }
    }

    /// Whether the photo is the sharpest one anywhere.
    pub fn needs(&self, photo: usize) -> bool {
        self.picks.contains(&(photo as u16))
    }

    /// `matrix` is from the main photo to this one, and `gain` makes it as bright.
    pub fn add(&mut self, pixels: &[[f32; 3]], photo: usize, matrix: &Matrix, gain: f32) {
        let [width, height] = self.size;
        let columns = width.div_ceil(CELL);
        let mut mask = Layer {
            width,
            height,
            pixels: (0..width * height)
                .into_par_iter()
                .map(|i| {
                    let cell = i / width / CELL * columns + i % width / CELL;
                    [f32::from(u8::from(self.picks[cell] == photo as u16))]
                })
                .collect(),
        };
        // With the root, bright lights do not outshine what is around them.
        let mut own = Layer {
            width,
            height,
            pixels: (0..width * height)
                .into_par_iter()
                .map(|i| {
                    let place = [(i % width) as f64 + 0.5, (i / width) as f64 + 0.5];
                    between(pixels, self.size, apply(matrix, place)).map(|v| {
                        let v = v * gain;
                        v.abs().sqrt().copysign(v)
                    })
                })
                .collect(),
        };
        let last = self.levels.len() - 1;
        for (i, level) in self.levels.iter_mut().enumerate() {
            let next = (i < last).then(|| own.half());
            let rows = level.pixels.par_chunks_exact_mut(level.width).enumerate();
            rows.for_each(|(y, row)| {
                let smooth = next.as_ref().map(|next| next.doubled_row(y, own.width));
                for (x, sum) in row.iter_mut().enumerate() {
                    let at = y * own.width + x;
                    let [part] = mask.pixels[at];
                    if part <= 0.0 {
                        continue;
                    }
                    for c in 0..3 {
                        let coarse = smooth.as_ref().map_or(0.0, |smooth| smooth[x][c]);
                        sum[c] += part * (own.pixels[at][c] - coarse);
                    }
                }
            });
            if let Some(next) = next {
                own = next;
                mask = mask.half();
            }
        }
    }

    pub fn finish(mut self) -> Vec<[f32; 3]> {
        let Some(mut result) = self.levels.pop() else {
            return Vec::new();
        };
        while let Some(mut level) = self.levels.pop() {
            let rows = level.pixels.par_chunks_exact_mut(level.width).enumerate();
            rows.for_each(|(y, row)| {
                for (pixel, coarse) in row.iter_mut().zip(result.doubled_row(y, level.width)) {
                    for c in 0..3 {
                        pixel[c] += coarse[c];
                    }
                }
            });
            result = level;
        }
        let pixels = result.pixels.into_par_iter();
        pixels.map(|pixel| pixel.map(|v| v * v.abs())).collect()
    }
}

/// Weights of a pixel and its neighbours.
const KERNEL: [f32; 5] = [0.0625, 0.25, 0.375, 0.25, 0.0625];

impl<const N: usize> Layer<N> {
    /// Without details that would not fit into half of the size.
    pub(crate) fn half(&self) -> Self {
        let (width, height) = (self.width.div_ceil(2), self.height.div_ceil(2));
        let near = |at: usize, i: usize, size: usize| (2 * at + i).saturating_sub(2).min(size - 1);
        let mut pixels = vec![[0.0; N]; width * height];
        let rows = pixels.par_chunks_exact_mut(width).enumerate();
        rows.for_each(|(y, row)| {
            let mut wide = vec![[0.0; N]; self.width];
            for (i, weight) in KERNEL.into_iter().enumerate() {
                let source = &self.pixels[near(y, i, self.height) * self.width..][..self.width];
                for (sum, pixel) in wide.iter_mut().zip(source) {
                    for c in 0..N {
                        sum[c] += weight * pixel[c];
                    }
                }
            }
            for (x, pixel) in row.iter_mut().enumerate() {
                for (i, weight) in KERNEL.into_iter().enumerate() {
                    let source = wide[near(x, i, self.width)];
                    for c in 0..N {
                        pixel[c] += weight * source[c];
                    }
                }
            }
        });
        Self {
            width,
            height,
            pixels,
        }
    }

    /// A row of the smooth copy with twice the size.
    pub(crate) fn doubled_row(&self, y: usize, width: usize) -> Vec<[f32; N]> {
        // Which pixels are around it, and how much each of them counts.
        let near = |at: usize, size: usize| {
            let own = at / 2;
            match at % 2 {
                0 => [
                    (own.saturating_sub(1), 0.125),
                    (own, 0.75),
                    ((own + 1).min(size - 1), 0.125),
                ],
                _ => [(own, 0.5), ((own + 1).min(size - 1), 0.5), (own, 0.0)],
            }
        };
        let mut narrow = vec![[0.0; N]; self.width];
        for (row, weight) in near(y, self.height) {
            for (sum, pixel) in narrow.iter_mut().zip(&self.pixels[row * self.width..]) {
                for c in 0..N {
                    sum[c] += weight * pixel[c];
                }
            }
        }
        (0..width)
            .map(|x| {
                let mut sum = [0.0; N];
                for (column, weight) in near(x, self.width) {
                    for c in 0..N {
                        sum[c] += weight * narrow[column][c];
                    }
                }
                sum
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        IDENTITY,
        align::tests::{SIZE, focused, light},
        inverse,
    };

    fn merge(photos: &[(Vec<[f32; 3]>, Matrix, f32)]) -> (Vec<u16>, Vec<[f32; 3]>) {
        let mut sharpness: Vec<Sharpness> = (photos.iter())
            .map(|(pixels, ..)| Sharpness::new(pixels, SIZE[0]))
            .collect();
        prepare(&mut sharpness);
        let matrices = photos.iter().map(|(_, matrix, _)| *matrix);
        let picks = sharpest(&sharpness.iter().zip(matrices).collect::<Vec<_>>(), 0);
        let mut merger = FocusMerger::new(SIZE, picks.clone());
        for (i, (pixels, matrix, gain)) in photos.iter().enumerate() {
            if merger.needs(i) {
                merger.add(pixels, i, matrix, *gain);
            }
        }
        (picks, merger.finish())
    }

    /// The usual difference in stops, for columns of the photo.
    fn error(pixels: &[[f32; 3]], wanted: &[f32], columns: std::ops::Range<usize>) -> f32 {
        let mut errors: Vec<f32> = (0..pixels.len())
            .filter(|i| columns.contains(&(i % SIZE[0])))
            .map(|i| (pixels[i][1].max(0.001) / wanted[i]).log2().abs())
            .collect();
        let middle = errors.len() / 2;
        *errors.select_nth_unstable_by(middle, f32::total_cmp).1
    }

    #[test]
    fn everything_becomes_sharp() {
        let wanted = light(&IDENTITY, 0.0);
        // The size changes with the focus, and the last photo is darker.
        let moved = [[1.006, 0.0, -2.7], [0.0, 1.006, -1.8], [0.0, 0.0, 1.0]];
        let mut last = focused(&moved, 550..900);
        for pixel in &mut last {
            *pixel = pixel.map(|v| v / 1.25);
        }
        let photos = [
            (focused(&IDENTITY, 0..350), IDENTITY, 1.0),
            (focused(&IDENTITY, 250..650), IDENTITY, 1.0),
            (last, inverse(&moved), 1.25),
        ];
        let single = error(&photos[1].0, &wanted, 0..200);
        let (picks, merged) = merge(&photos);
        for part in 0..9 {
            let error = error(&merged, &wanted, part * 100..(part + 1) * 100);
            assert!(
                error < 0.05 && error < single / 3.0,
                "{part}: {error}, {single}"
            );
        }
        let columns = SIZE[0].div_ceil(CELL);
        let row = &picks[60 * columns..][..columns];
        assert_eq!([row[20], row[112], row[200]], [0, 1, 2]);
    }

    #[test]
    fn a_single_photo_stays_the_same() {
        let photo = focused(&IDENTITY, 0..450);
        let (_, merged) = merge(&[(photo.clone(), IDENTITY, 1.0)]);
        for (a, b) in photo.iter().zip(&merged) {
            assert!((a[0] - b[0]).abs() < 1e-3, "{a:?} {b:?}");
        }
    }

    #[test]
    fn flat_areas_follow_what_is_next_to_them() {
        // Nothing but noise below the first rows, and that is stronger in the second photo.
        let photo = |sharp, strength: f32| {
            let mut pixels = focused(&IDENTITY, sharp);
            for (i, pixel) in pixels.iter_mut().enumerate().skip(200 * SIZE[0]) {
                let noise = (i.wrapping_mul(2_246_822_519) >> 9 & 0xff) as f32 / 255.0 - 0.5;
                *pixel = [0.2 + strength * noise; 3];
            }
            (pixels, IDENTITY, 1.0)
        };
        let (picks, _) = merge(&[photo(0..900, 0.002), photo(0..0, 0.0022)]);
        let wrong = picks.iter().filter(|pick| **pick == 1).count();
        assert!(wrong < picks.len() / 100, "{wrong} of {}", picks.len());
    }

    #[test]
    fn hot_pixels_are_found_and_replaced() {
        let broken = [100 * SIZE[0] + 100, 300 * SIZE[0] + 700];
        let mut photos: Vec<Vec<[f32; 3]>> = (0..5)
            .map(|i| focused(&IDENTITY, i * 180..(i + 1) * 180))
            .collect();
        let mut hot = HotPixels::new(SIZE[0], SIZE[1]);
        for (i, photo) in photos.iter_mut().enumerate() {
            for broken in broken {
                photo[broken][0] += 0.3;
            }
            // Something bright in only one of them is real.
            photo[200 * SIZE[0] + 10 * i] = [0.9; 3];
            hot.look(photo);
        }
        let hot = hot.found();
        assert!(hot == broken, "{} found", hot.len());
        repair(&mut photos[0], SIZE, &hot);
        let [r, g, _] = photos[0][broken[0]];
        assert!((r - g).abs() < 0.01, "{r} {g}");
    }
}
