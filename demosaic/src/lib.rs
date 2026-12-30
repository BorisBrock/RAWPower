//! Finds the two colours that each pixel of a Bayer sensor has not measured.
//!
//! Based on "Gradient based threshold free color filter array interpolation" (Pekkucuksen and
//! Altunbasak, 2010): the difference between green and the other colours is estimated along
//! rows and columns, and mixed depending on how smooth it is on each side. There are three
//! additions:
//! - It works after the white balance and with square roots, so that edges are similar in all
//!   colours, and in dark and bright areas.
//! - Details of one colour are only used for another as far as the two agree nearby. Otherwise,
//!   colourful things such as flowers would get wrong details.
//! - Red and blue follow edges, too.
//!
//! A crate of its own, so that it is optimized while developing the app, too.

use rayon::prelude::*;

/// Size of the parts to work on, small enough for the cache of the processor. Even.
const TILE: [usize; 2] = [512, 128];
/// How many pixels around a tile have an effect on it. Even.
const EDGE: usize = 14;
const STRIDE: usize = TILE[0] + 2 * EDGE;
const ROWS: usize = TILE[1] + 2 * EDGE;
/// Makes the square root less steep near black, where there is mostly noise.
const OFFSET: f32 = 0.02;
/// How much the differences count, starting at the pixel itself.
const WEIGHTS: [f32; 3] = [0.55, 0.3, 0.15];

/// What the sensor has measured, from 0 to 1.
pub struct Mosaic<'a> {
    pub values: &'a [f32],
    pub width: usize,
    /// First column and row to use, and the ones after the last.
    pub columns: [usize; 2],
    pub rows: [usize; 2],
    /// Column and row of a red pixel, 0 or 1. Blue ones are diagonal to it.
    pub red: (usize, usize),
}

impl Mosaic<'_> {
    /// All colours of the part that starts at `left` and `top`. `gains` are those of the white
    /// balance; the result is without them.
    pub fn interpolate(
        &self,
        gains: [f32; 3],
        [left, top]: [usize; 2],
        [width, height]: [usize; 2],
    ) -> Vec<[f32; 3]> {
        let usable = gains.iter().all(|gain| *gain > 0.0 && gain.is_finite());
        let gains = if usable {
            gains.map(|gain| gain / gains[1])
        } else {
            [1.0; 3]
        };
        let mut pixels = vec![[0.0; 3]; width * height];
        let strips = pixels.par_chunks_mut(width * TILE[1]).enumerate();
        strips.for_each_init(Tile::new, |tile, (strip, pixels)| {
            let y = top + strip * TILE[1];
            for x in (0..width).step_by(TILE[0]) {
                tile.load(self, gains, [left + x, y]);
                tile.interpolate();
                let used = TILE[0].min(width - x);
                for (row, pixels) in pixels.chunks_exact_mut(width).enumerate() {
                    tile.store(row, gains, &mut pixels[x..][..used]);
                }
            }
        });
        pixels
    }
}

/// Position in the mosaic of a pixel that may be outside. Mirrors at the first and last pixel,
/// as this keeps the pattern.
fn mirror(position: isize, [first, end]: [usize; 2]) -> usize {
    let (first, last) = (first as isize, end as isize - 1);
    let position = if position < first {
        2 * first - position
    } else {
        position
    };
    let position = if position > last {
        2 * last - position
    } else {
        position
    };
    position.clamp(first, last) as usize
}

type Plane = Vec<f32>;

/// Everything has the size of the tile with its edges, and the stages need fewer and fewer of
/// them.
struct Tile {
    /// Column and row of a red pixel, 0 or 1.
    red: (usize, usize),
    /// 1 for green and -1 for others, starting with green, and one more to start with another.
    signs: Vec<f32>,
    values: Plane,
    green: Plane,
    /// Red and blue minus green.
    others: [Plane; 2],
    /// Green minus the other colour, along rows and columns.
    differences: [Plane; 2],
    /// How rough these are.
    roughness: [Plane; 2],
    /// How far the details of neighbouring colours agree, from 0 to 1.
    agreement: [Plane; 2],
    detail: Plane,
    scratch: [Plane; 3],
}

/// `length` values of a row, starting `offset` values from the one at `start`.
#[inline(always)]
fn at(plane: &[f32], start: usize, offset: isize, length: usize) -> &[f32] {
    &plane[start.wrapping_add_signed(offset)..][..length]
}

/// Start of each row and its length, without the outer `edge` pixels.
fn rows(edge: usize) -> impl Iterator<Item = (usize, usize)> {
    (edge..ROWS - edge).map(move |y| (y * STRIDE + edge, STRIDE - 2 * edge))
}

/// Sum of 3 × 3 values around each one, which are `distance` pixels apart.
fn sum_around(plane: &mut [f32], scratch: &mut [f32], distance: usize, edge: usize) {
    let distance = distance as isize;
    let sum = |from: &[f32], to: &mut [f32], start: usize, length: usize, step: isize| {
        let to = &mut to[start..][..length];
        to.copy_from_slice(at(from, start, 0, length));
        let before = at(from, start, -distance * step, length);
        let after = at(from, start, distance * step, length);
        for x in 0..length {
            to[x] += before[x] + after[x];
        }
    };
    let reach = distance.unsigned_abs();
    for y in edge - reach..ROWS - edge + reach {
        sum(plane, scratch, y * STRIDE + edge, STRIDE - 2 * edge, 1);
    }
    for (start, length) in rows(edge) {
        sum(scratch, plane, start, length, STRIDE as isize);
    }
}

impl Tile {
    fn new() -> Self {
        let plane = || vec![0.0; STRIDE * ROWS];
        Self {
            red: (0, 0),
            signs: (0..STRIDE + 1)
                .map(|x| if x % 2 == 0 { 1.0 } else { -1.0 })
                .collect(),
            values: plane(),
            green: plane(),
            others: [plane(), plane()],
            differences: [plane(), plane()],
            roughness: [plane(), plane()],
            agreement: [plane(), plane()],
            detail: plane(),
            scratch: [plane(), plane(), plane()],
        }
    }

    /// `left` and `top` are where the tile starts, without its edges.
    fn load(&mut self, mosaic: &Mosaic, gains: [f32; 3], [left, top]: [usize; 2]) {
        // The edges are even, so they do not change the pattern.
        self.red = ((mosaic.red.0 + left) % 2, (mosaic.red.1 + top) % 2);
        let edge = EDGE as isize;
        let columns: Vec<usize> = (0..STRIDE as isize)
            .map(|x| mirror(left as isize + x - edge, mosaic.columns))
            .collect();
        for (y, values) in self.values.chunks_exact_mut(STRIDE).enumerate() {
            let source = mirror(top as isize + y as isize - edge, mosaic.rows);
            let source = &mosaic.values[source * mosaic.width..][..mosaic.width];
            let is_red = y % 2 == self.red.1;
            let gains = [0, 1].map(|x| match (is_red, x == self.red.0) {
                (true, true) => gains[0],
                (false, false) => gains[2],
                _ => gains[1],
            });
            for (x, (value, column)) in values.iter_mut().zip(&columns).enumerate() {
                *value = (source[*column] * gains[x % 2] + OFFSET).max(0.0).sqrt();
            }
        }
    }

    fn store(&self, row: usize, gains: [f32; 3], pixels: &mut [[f32; 3]]) {
        let start = (row + EDGE) * STRIDE + EDGE;
        let [green, red, blue] = [&self.green, &self.others[0], &self.others[1]]
            .map(|plane| at(plane, start, 0, pixels.len()));
        let factors = gains.map(|gain| 1.0 / gain);
        let linear = |value: f32| value.max(0.0).powi(2) - OFFSET;
        for (x, pixel) in pixels.iter_mut().enumerate() {
            *pixel = [
                linear(green[x] + red[x]) * factors[0],
                linear(green[x]) * factors[1],
                linear(green[x] + blue[x]) * factors[2],
            ];
        }
    }

    /// 1 for the green pixels of the row at `start`, and -1 for others.
    fn signs(signs: &[f32], red: (usize, usize), start: usize, length: usize) -> &[f32] {
        let (x, y) = (start % STRIDE, start / STRIDE);
        &signs[(x + y + red.0 + red.1 + 1) % 2..][..length]
    }

    fn interpolate(&mut self) {
        self.find_differences(0, 1);
        self.find_differences(1, STRIDE as isize);
        self.find_green();
        self.find_opposite();
        self.find_others();
    }

    /// Along rows if `step` is 1, and otherwise along columns.
    fn find_differences(&mut self, direction: usize, step: isize) {
        let values = &self.values;
        let [common, strength, scratch] = &mut self.scratch;
        // Neighbours have different colours, but those next to them the same one.
        for y in 0..ROWS {
            let (margin_x, margin_y) = if step == 1 { (2, 0) } else { (0, 2) };
            if y < margin_y || y >= ROWS - margin_y {
                continue;
            }
            let (start, length) = (y * STRIDE + margin_x, STRIDE - 2 * margin_x);
            let own = at(values, start, 0, length);
            let before = at(values, start, -2 * step, length);
            let after = at(values, start, 2 * step, length);
            let detail = &mut self.detail[start..][..length];
            for x in 0..length {
                detail[x] = own[x] - (before[x] + after[x]) * 0.5;
            }
        }
        for (start, length) in rows(3) {
            let own = at(&self.detail, start, 0, length);
            let before = at(&self.detail, start, -step, length);
            let after = at(&self.detail, start, step, length);
            let common = &mut common[start..][..length];
            let strength = &mut strength[start..][..length];
            for x in 0..length {
                common[x] = own[x] * (before[x] + after[x]) * 0.5;
                strength[x] = own[x] * own[x];
            }
        }
        // Only pixels of the same colour, as others can have much stronger details.
        sum_around(common, scratch, 2, 5);
        sum_around(strength, scratch, 2, 5);
        let differences = &mut self.differences[direction];
        let agreement = &mut self.agreement[direction];
        for (start, length) in rows(5) {
            /// Without details, assume that the colours agree.
            const FEW: f32 = 1e-5;
            let signs = Self::signs(&self.signs, self.red, start, length);
            let own = at(values, start, 0, length);
            let before = at(values, start, -step, length);
            let after = at(values, start, step, length);
            let detail = at(&self.detail, start, 0, length);
            let common = at(common, start, 0, length);
            let strength = at(strength, start, 0, length);
            let agreement = &mut agreement[start..][..length];
            let differences = &mut differences[start..][..length];
            for x in 0..length {
                let agree = ((common[x] + FEW) / (strength[x] + FEW)).clamp(0.0, 1.0);
                agreement[x] = agree;
                let other = (before[x] + after[x] + agree * detail[x]) * 0.5;
                differences[x] = (own[x] - other) * signs[x];
            }
        }
        let roughness = &mut self.roughness[direction];
        for (start, length) in rows(6) {
            let before = at(differences, start, -step, length);
            let after = at(differences, start, step, length);
            let roughness = &mut roughness[start..][..length];
            for x in 0..length {
                roughness[x] = (before[x] - after[x]).abs();
            }
        }
        sum_around(roughness, scratch, 1, 7);
    }

    fn find_green(&mut self) {
        for (start, length) in rows(8) {
            let signs = Self::signs(&self.signs, self.red, start, length);
            let own = at(&self.values, start, 0, length);
            let sides = [
                (0, -1),
                (0, 1),
                (1, -(STRIDE as isize)),
                (1, STRIDE as isize),
            ];
            let sides = sides.map(|(direction, step)| {
                let differences = &self.differences[direction];
                (
                    at(&self.roughness[direction], start, step, length),
                    [0, 1, 2].map(|i| at(differences, start, i * step, length)),
                )
            });
            let [across, down] = [0, 1].map(|i| at(&self.agreement[i], start, 0, length));
            let green = &mut self.green[start..][..length];
            for x in 0..length {
                // The differences of neighbours contain the details of the other colour, so they
                // are no help if green does not have those. It would get dots.
                let agree = (3.0 * across[x].max(down[x])).min(1.0);
                let [next_weight, far_weight] = [WEIGHTS[1] * agree, WEIGHTS[2] * agree];
                let near_weight = 1.0 - next_weight - far_weight;
                let (mut sum, mut weights) = (0.0, 0.0);
                for (roughness, [near, next, far]) in &sides {
                    let weight = 1.0 / (1e-6 + roughness[x] * roughness[x]);
                    let difference =
                        near[x] * near_weight + next[x] * next_weight + far[x] * far_weight;
                    sum += weight * difference;
                    weights += weight;
                }
                let found = own[x] + sum / weights;
                green[x] = if signs[x] > 0.0 { own[x] } else { found };
            }
        }
    }

    /// Blue where red was measured, and the other way round. Its neighbours are diagonal.
    fn find_opposite(&mut self) {
        let (values, green) = (&self.values, &self.green);
        for (start, length) in rows(10) {
            let own_green = at(green, start, 0, length);
            let own = at(values, start, 0, length);
            let down = STRIDE as isize;
            let sides = [-down - 1, -down + 1, down - 1, down + 1].map(|step| {
                [
                    at(values, start, step, length),
                    at(values, start, -step, length),
                    at(values, start, 3 * step, length),
                    at(green, start, step, length),
                    at(green, start, 2 * step, length),
                ]
            });
            let row = start / STRIDE;
            let is_red = row % 2 == self.red.1;
            let [red, blue] = &mut self.others;
            let (measured, opposite) = if is_red { (red, blue) } else { (blue, red) };
            let measured = &mut measured[start..][..length];
            let opposite = &mut opposite[start..][..length];
            // Values for green pixels make no sense, but `find_others` replaces them.
            for x in 0..length {
                let (mut sum, mut weights) = (0.0, 0.0);
                for [near, behind, far, near_green, far_green] in &sides {
                    let rough = (near[x] - behind[x]).abs()
                        + (near[x] - far[x]).abs()
                        + (own_green[x] - far_green[x]).abs();
                    let weight = 1.0 / (1e-4 + rough);
                    sum += weight * (near[x] - near_green[x]);
                    weights += weight;
                }
                measured[x] = own[x] - own_green[x];
                opposite[x] = sum / weights;
            }
        }
    }

    /// Red and blue where green was measured.
    fn find_others(&mut self) {
        let green = &self.green;
        let [scratch, ..] = &mut self.scratch;
        for others in &mut self.others {
            for (start, length) in rows(EDGE) {
                let signs = Self::signs(&self.signs, self.red, start, length);
                let own_green = at(green, start, 0, length);
                let own = at(others, start, 0, length);
                let down = STRIDE as isize;
                let sides = [-down, down, -1, 1].map(|step| {
                    [
                        at(others, start, step, length),
                        at(others, start, 3 * step, length),
                        at(green, start, step, length),
                        at(green, start, -step, length),
                        at(green, start, 2 * step, length),
                    ]
                });
                let result = &mut scratch[start..][..length];
                for x in 0..length {
                    let (mut sum, mut weights) = (0.0, 0.0);
                    for [near, far, near_green, behind_green, far_green] in &sides {
                        let rough = (own_green[x] - far_green[x]).abs()
                            + (near_green[x] - behind_green[x]).abs()
                            + (near[x] - far[x]).abs();
                        let weight = 1.0 / (1e-4 + rough);
                        sum += weight * near[x];
                        weights += weight;
                    }
                    let found = sum / weights;
                    result[x] = if signs[x] > 0.0 { found } else { own[x] };
                }
            }
            std::mem::swap(others, scratch);
        }
    }
}
