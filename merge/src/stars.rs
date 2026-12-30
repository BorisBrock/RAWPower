//! Finds stars, and how they have moved between photos.
//!
//! The ground stays where it is while the stars move, so whole pictures cannot be compared.
//! Each star is followed from photo to photo instead. All of them together tell how the sky has
//! turned, and how the lens bends the picture.

use std::collections::HashMap;

use rayon::prelude::*;

use crate::{
    IDENTITY,
    align::{ALL, Equations, Matrix, Units, apply, blur, multiply, solve},
};

/// In pixels of a photo, from its upper left corner.
pub type Place = [f64; 2];

/// How far around a star the sky is measured, in pixels of half the size.
const AROUND: usize = 6;
/// Per side of the areas for which the noise is measured.
const TILE: usize = 32;
/// How much stronger than the noise a star has to be.
const CLEAR: f32 = 6.0;
/// The photo is split into this many parts, and each has its own stars.
const PARTS: [usize; 2] = [12, 8];
const STARS_PER_PART: usize = 16;
/// What stays within this distance, in this part of the photos, does not move.
const STILL: f64 = 1.0;
const STILL_PHOTOS: f64 = 0.6;
/// Photos with fewer common stars do not fit.
const FEWEST: usize = 10;
/// The same as a part of the stars that should be visible.
const FEWEST_PART: f64 = 0.15;
/// How exactly stars have to fit in the end, in pixels.
const EXACT: f64 = 3.0;
/// For trying all shifts and turns: how many stars, how far as a part of the long edge, how many
/// degrees, and the size of a step in pixels.
const BRIGHTEST: usize = 150;
const REACH: f64 = 0.15;
const TURN: i32 = 12;
const STEP: f64 = 12.0;

/// How the sky of a photo is found in another one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Movement {
    /// Without what the lens bends.
    pub matrix: Matrix,
    /// How much it bends. 0 is not at all.
    pub bend: f64,
}

impl Movement {
    pub const NONE: Self = Self {
        matrix: IDENTITY,
        bend: 0.0,
    };
}

/// A movement that is ready to use for many places.
pub(crate) struct Way {
    units: Units,
    matrix: Matrix,
    bend: f64,
}

impl Way {
    pub fn new(size: [usize; 2], movement: &Movement) -> Self {
        let units = Units::new(size);
        Self {
            matrix: units.shrink(&movement.matrix),
            bend: movement.bend,
            units,
        }
    }

    pub fn to(&self, place: Place) -> Option<Place> {
        let straight = straighten(self.units.near(place), self.bend);
        let [x, y] = straight;
        let depth = self.matrix[2][0] * x + self.matrix[2][1] * y + self.matrix[2][2];
        if depth <= 0.1 {
            return None;
        }
        Some(
            self.units
                .far(bend(apply(&self.matrix, straight), self.bend)?),
        )
    }
}

/// As if the lens did not bend anything.
pub(crate) fn straighten([x, y]: Place, bend: f64) -> Place {
    let factor = 1.0 + bend * (x * x + y * y);
    [x * factor, y * factor]
}

/// The other way. `None` far outside of the photo.
pub(crate) fn bend([x, y]: Place, bend: f64) -> Option<Place> {
    if bend == 0.0 {
        return Some([x, y]);
    }
    let wanted = x.hypot(y);
    if wanted < 1e-9 {
        return Some([x, y]);
    }
    let mut own = wanted;
    for _ in 0..12 {
        let slope = 1.0 + 3.0 * bend * own * own;
        if slope < 0.05 {
            return None;
        }
        let step = (own * (1.0 + bend * own * own) - wanted) / slope;
        own -= step;
        if step.abs() < 1e-7 {
            break;
        }
    }
    let factor = own / wanted;
    (0.0..2.0)
        .contains(&own)
        .then_some([x * factor, y * factor])
}

/// The brightest points of light in all parts of a photo, from the brightest.
pub fn find_stars(pixels: &[[f32; 3]], width: usize) -> Vec<Place> {
    let height = pixels.len() / width;
    let (w, h) = (width / 2, height / 2);
    if w.min(h) <= 4 * AROUND {
        return Vec::new();
    }
    // Half of the size, for less noise.
    let light: Vec<[f32; 1]> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let at = i / w * 2 * width + i % w * 2;
            let four = [at, at + 1, at + width, at + width + 1];
            let sum: f32 = four
                .map(|i| 0.25 * pixels[i][0] + 0.5 * pixels[i][1] + 0.25 * pixels[i][2])
                .iter()
                .sum();
            [(sum / 4.0).max(0.0).sqrt()]
        })
        .collect();
    let sky = blur(&blur(&light, w, AROUND), w, AROUND);
    let bright: Vec<f32> = (light.par_iter().zip(&sky))
        .map(|([light], [sky])| light - sky)
        .collect();
    drop((light, sky));
    let columns = w.div_ceil(TILE);
    let noise: Vec<f32> = (0..columns * h.div_ceil(TILE))
        .into_par_iter()
        .map(|i| {
            let (left, top) = (i % columns * TILE, i / columns * TILE);
            let mut values: Vec<f32> = (top..(top + TILE).min(h))
                .flat_map(|y| &bright[y * w + left..y * w + (left + TILE).min(w)])
                .map(|value| value.abs())
                .collect();
            let middle = values.len() / 2;
            1.48 * *values.select_nth_unstable_by(middle, f32::total_cmp).1
        })
        .collect();

    let edge = AROUND;
    let mut found: Vec<(f32, Place)> = (edge..h - edge)
        .into_par_iter()
        .flat_map_iter(|y| {
            let (bright, noise) = (&bright, &noise);
            (edge..w - edge).filter_map(move |x| {
                let own = bright[y * w + x];
                let least = CLEAR * noise[y / TILE * columns + x / TILE];
                if own <= least.max(1e-4) {
                    return None;
                }
                let at = |right: isize, down: isize| {
                    bright[y.strict_add_signed(down) * w + x.strict_add_signed(right)]
                };
                // The brightest one around. If two are the same, the first.
                for down in -2..=2 {
                    for right in -2..=2 {
                        let other = at(right, down);
                        if other > own || (other == own && (down, right) < (0, 0)) {
                            return None;
                        }
                    }
                }
                // Dark on all sides, unlike edges and branches.
                let ring = [
                    [5, 0],
                    [4, 4],
                    [0, 5],
                    [-4, 4],
                    [-5, 0],
                    [-4, -4],
                    [0, -5],
                    [4, -4],
                ];
                if ring
                    .iter()
                    .any(|[right, down]| at(*right, *down) > 0.4 * own)
                {
                    return None;
                }
                let mut sums = [0.0; 3];
                for down in -2..=2 {
                    for right in -2..=2 {
                        let light = f64::from(at(right, down).max(0.0));
                        sums[0] += light;
                        sums[1] += light * right as f64;
                        sums[2] += light * down as f64;
                    }
                }
                let middle = [x as f64 + sums[1] / sums[0], y as f64 + sums[2] / sums[0]];
                Some((sums[0] as f32, middle.map(|at| 2.0 * (at + 0.5))))
            })
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut counts = [0; PARTS[0] * PARTS[1]];
    found.retain(|(_, [x, y])| {
        let column = (x / width as f64 * PARTS[0] as f64) as usize;
        let row = (y / height as f64 * PARTS[1] as f64) as usize;
        let count = &mut counts[row.min(PARTS[1] - 1) * PARTS[0] + column.min(PARTS[0] - 1)];
        *count += 1;
        *count <= STARS_PER_PART
    });
    found.into_iter().map(|(_, place)| place).collect()
}

/// Finds the nearest of many places.
struct Map<'a> {
    places: &'a [Place],
    cells: HashMap<[i32; 2], Vec<usize>>,
}

impl<'a> Map<'a> {
    const CELL: f64 = 16.0;

    fn new(places: &'a [Place]) -> Self {
        let mut cells: HashMap<_, Vec<usize>> = HashMap::new();
        for (i, place) in places.iter().enumerate() {
            let cell = place.map(|at| (at / Self::CELL).floor() as i32);
            cells.entry(cell).or_default().push(i);
        }
        Self { places, cells }
    }

    fn nearest(&self, [x, y]: Place, reach: f64) -> Option<Place> {
        let range = |at: f64| {
            let cell = |at: f64| (at / Self::CELL).floor() as i32;
            cell(at - reach)..=cell(at + reach)
        };
        let mut best = (reach, None);
        for row in range(y) {
            for column in range(x) {
                for i in self.cells.get(&[column, row]).into_iter().flatten() {
                    let [u, v] = self.places[*i];
                    let distance = (u - x).hypot(v - y);
                    if distance <= best.0 {
                        best = (distance, Some([u, v]));
                    }
                }
            }
        }
        best.1
    }
}

/// Keeps either what moves over the ground, or what stays, as with a camera that follows the
/// stars: whatever there is more of.
fn only_sky(photos: &[Vec<Place>]) -> Vec<Vec<Place>> {
    let maps: Vec<Map> = photos.iter().map(|places| Map::new(places)).collect();
    let needed = (STILL_PHOTOS * (photos.len() - 1) as f64).max(1.0);
    let split: Vec<(Vec<Place>, Vec<Place>)> = (photos.par_iter().enumerate())
        .map(|(own, places)| {
            places.iter().copied().partition(|place| {
                let others = maps.iter().enumerate().filter(|(other, _)| *other != own);
                let same = others.filter(|(_, map)| map.nearest(*place, STILL).is_some());
                same.count() as f64 >= needed
            })
        })
        .collect();
    let count = |still: bool| -> usize {
        let counts = split
            .iter()
            .map(|(a, b)| if still { a.len() } else { b.len() });
        counts.sum()
    };
    let is_still = count(true) > count(false);
    (split.into_iter())
        .map(|(still, moving)| if is_still { still } else { moving })
        .collect()
}

/// The movement from the photo at `main` to each one, for photos in the order of their time.
/// `None` for those that do not fit.
pub fn follow_stars(photos: &[Vec<Place>], size: [usize; 2], main: usize) -> Vec<Option<Movement>> {
    let photos = only_sky(photos);
    let units = Units::new(size);
    let stars = &photos[main];
    // Where each star of the main photo was found.
    let mut tracks: Vec<Option<Vec<Option<Place>>>> = photos.iter().map(|_| None).collect();
    tracks[main] = Some(stars.iter().copied().map(Some).collect());
    let earlier: Vec<usize> = (0..main).rev().collect();
    let later: Vec<usize> = (main + 1..photos.len()).collect();
    for direction in [earlier, later] {
        let mut now = stars.clone();
        let mut last: Option<Matrix> = None;
        for i in direction {
            let map = Map::new(&photos[i]);
            let inside = |[x, y]: &Place| {
                *x >= 0.0 && *y >= 0.0 && *x < size[0] as f64 && *y < size[1] as f64
            };
            let enough = |count: usize, step: &Matrix| {
                let visible = now.iter().filter(|star| {
                    inside(star) && inside(&units.far(apply(step, units.near(**star))))
                });
                let visible = visible.count() as f64;
                (
                    count >= FEWEST && count as f64 >= FEWEST_PART * visible,
                    count as f64 >= 0.5 * visible,
                )
            };
            // Usually like the last time. After a longer break, everything has to be tried.
            let mut best: Option<(Matrix, usize)> = None;
            let mut try_start = |start: Matrix, reach: f64| {
                if let Some(found) = improve(&now, &map, &units, start, reach)
                    && best.is_none_or(|best| found.1 > best.1)
                {
                    best = Some(found);
                }
                best.is_some_and(|(step, count)| enough(count, &step).1)
            };
            let _ = last.is_some_and(|last| try_start(last, 6.0))
                || try_start(IDENTITY, 6.0)
                || last.is_some_and(|last| try_start(multiply(&last, &last), 8.0))
                || try_all(&now, &photos[i], &units).is_some_and(|start| try_start(start, 24.0));
            let Some((step, _)) = best.filter(|(step, count)| enough(*count, step).0) else {
                continue;
            };
            let mut found = Vec::with_capacity(now.len());
            for star in &mut now {
                let expected = units.far(apply(&step, units.near(*star)));
                let own = map.nearest(expected, EXACT);
                *star = own.unwrap_or(expected);
                found.push(own);
            }
            tracks[i] = Some(found);
            last = Some(step);
        }
    }

    let pairs: Vec<Option<Vec<[Place; 2]>>> = (tracks.into_iter())
        .map(|track| {
            let pairs = stars.iter().zip(track?);
            let pairs: Vec<_> = pairs
                .filter_map(|(own, star)| Some([*own, star?]))
                .collect();
            (pairs.len() >= FEWEST).then_some(pairs)
        })
        .collect();
    let bend = find_bend(&pairs, &units);
    (pairs.iter().enumerate())
        .map(|(i, pairs)| {
            if i == main {
                return Some(Movement {
                    bend,
                    ..Movement::NONE
                });
            }
            let (matrix, _) = fit_bent(pairs.as_ref()?, &units, bend)?;
            Some(Movement {
                matrix: units.enlarge(&matrix),
                bend,
            })
        })
        .collect()
}

/// Fits better and better, with fewer and fewer wrong pairs. Also returns how many stars fit.
fn improve(
    stars: &[Place],
    map: &Map,
    units: &Units,
    start: Matrix,
    reach: f64,
) -> Option<(Matrix, usize)> {
    let mut matrix = start;
    let mut count = 0;
    let steps = [
        (reach, 6),
        (reach, 6),
        (reach, ALL),
        (reach / 2.0, ALL),
        (reach / 4.0, ALL),
        (EXACT, ALL),
        (EXACT, ALL),
    ];
    let mut usual = reach / 2.0;
    for (reach, free) in steps {
        let reach = reach.max(EXACT);
        let pairs: Vec<[Place; 2]> = (stars.iter())
            .filter_map(|star| {
                let own = units.near(*star);
                let found = map.nearest(units.far(apply(&matrix, own)), reach)?;
                Some([own, units.near(found)])
            })
            .collect();
        count = pairs.len();
        if count < FEWEST {
            return None;
        }
        matrix = fit(&pairs, matrix, free, usual / units.size)?;
        usual = (reach / 4.0).max(1.0);
    }
    Some((matrix, count))
}

/// The shift and turn for which the most of the brightest stars meet another one.
fn try_all(stars: &[Place], others: &[Place], units: &Units) -> Option<Matrix> {
    let near = |places: &[Place]| -> Vec<Place> {
        let places = places.iter().take(BRIGHTEST);
        places.map(|place| units.near(*place)).collect()
    };
    let (stars, others) = (near(stars), near(others));
    let step = STEP / units.size;
    // Units are half of the long edge.
    let reach = (2.0 * REACH / step) as isize;
    let side = 2 * reach as usize + 2;
    let best = (-2 * TURN..=2 * TURN)
        .into_par_iter()
        .filter_map(|turn| {
            let (sin, cos) = (f64::from(turn) / 2.0).to_radians().sin_cos();
            let mut counts = vec![0_u32; side * side];
            for [x, y] in &stars {
                let [x, y] = [cos * x - sin * y, sin * x + cos * y];
                for [u, v] in &others {
                    let [right, down] = [u - x, v - y].map(|v| (v / step).floor() as isize + reach);
                    if right.min(down) >= 0 && right.max(down) < side as isize {
                        counts[down as usize * side + right as usize] += 1;
                    }
                }
            }
            // Four neighbours together, as stars could be on both sides of a border.
            let four =
                |i: usize| counts[i] + counts[i + 1] + counts[i + side] + counts[i + side + 1];
            let places = (0..side * (side - 1)).filter(|i| i % side + 1 < side);
            let (count, i) = places.map(|i| (four(i), i)).max()?;
            let [right, down] =
                [i % side, i / side].map(|at| (at as f64 + 1.0 - reach as f64) * step);
            // The smallest turn, if there are several.
            Some((
                count,
                -turn.abs(),
                [[cos, -sin, right], [sin, cos, down], [0.0, 0.0, 1.0]],
            ))
        })
        .max_by_key(|(count, turn, _)| (*count, *turn))?;
    Some(best.2)
}

/// The matrix for pairs in units, where `usual` is a normal error. Only `free` numbers change.
pub(crate) fn fit(pairs: &[[Place; 2]], start: Matrix, free: usize, usual: f64) -> Option<Matrix> {
    let mut matrix = start;
    for _ in 0..8 {
        let mut sums = Equations::NONE;
        for [own, wanted] in pairs {
            let [u, v] = *own;
            let depth = matrix[2][0] * u + matrix[2][1] * v + matrix[2][2];
            let [x, y] = apply(&matrix, *own);
            let [right, down] = [x - wanted[0], y - wanted[1]];
            // Wrong pairs hardly count.
            let odd = (right * right + down * down) / (usual * usual);
            let weight = 1.0 / (1.0 + odd).powi(2);
            let changes = [
                ([1.0, 0.0, u, v, 0.0, 0.0, -x * u, -x * v], right),
                ([0.0, 1.0, 0.0, 0.0, u, v, -y * u, -y * v], down),
            ];
            for (change, difference) in changes {
                let change = change.map(|value| value / depth);
                for i in 0..free {
                    for j in 0..=i {
                        sums.left[i][j] += weight * change[i] * change[j];
                    }
                    sums.right[i] -= weight * change[i] * difference;
                }
            }
        }
        let change = solve(sums, free)?;
        let cells = [
            [0, 2],
            [1, 2],
            [0, 0],
            [0, 1],
            [1, 0],
            [1, 1],
            [2, 0],
            [2, 1],
        ];
        for ([row, column], change) in cells.into_iter().zip(change) {
            matrix[row][column] += change;
        }
        if change.iter().all(|change| change.abs() < 1e-8) {
            break;
        }
    }
    Some(matrix)
}

/// Fits pairs in pixels. Also returns the usual error in pixels.
fn fit_bent(pairs: &[[Place; 2]], units: &Units, bent: f64) -> Option<(Matrix, f64)> {
    let straight: Vec<[Place; 2]> = (pairs.iter())
        .map(|pair| pair.map(|place| straighten(units.near(place), bent)))
        .collect();
    let mut matrix = IDENTITY;
    // At first, the start is far away, and all count the same.
    for usual in [1e3, 2.0 / units.size, 1.0 / units.size] {
        matrix = fit(&straight, matrix, ALL, usual)?;
    }
    let mut errors: Vec<f64> = (pairs.iter().zip(&straight))
        .filter_map(|([_, wanted], [own, _])| {
            let [x, y] = units.far(bend(apply(&matrix, *own), bent)?);
            Some((x - wanted[0]).hypot(y - wanted[1]).min(EXACT))
        })
        .collect();
    if errors.len() < FEWEST {
        return None;
    }
    // The average of all but the worst, as only the corners tell much about the lens.
    errors.sort_by(f64::total_cmp);
    errors.truncate(errors.len() * 9 / 10);
    Some((matrix, errors.iter().sum::<f64>() / errors.len() as f64))
}

/// How much the lens bends, for which all pairs fit best. Photos in which the sky has moved
/// far tell the most.
fn find_bend(pairs: &[Option<Vec<[Place; 2]>>], units: &Units) -> f64 {
    let moved = |pairs: &[[Place; 2]]| {
        let distances = pairs.iter().map(|[[x, y], [u, v]]| (x - u).hypot(y - v));
        distances.sum::<f64>() / pairs.len() as f64
    };
    let mut far: Vec<(f64, &[[Place; 2]])> = (pairs.iter().flatten())
        .map(|pairs| (moved(pairs), pairs.as_slice()))
        .collect();
    far.sort_by(|a, b| b.0.total_cmp(&a.0));
    far.truncate(6);
    // Not enough to see it.
    far.retain(|(moved, _)| *moved > 5.0);
    if far.is_empty() {
        return 0.0;
    }
    let error = |bend: f64| -> f64 {
        let errors = far
            .par_iter()
            .map(|(_, pairs)| fit_bent(pairs, units, bend));
        errors
            .map(|fit| fit.map_or(EXACT, |(_, error)| error))
            .sum()
    };
    let straight = error(0.0);
    let (mut best, mut least) = (0.0, straight);
    for step in [0.04, 0.01, 0.002, 0.0005] {
        let middle: f64 = best;
        for i in -4..=4 {
            let bend = middle + f64::from(i) * step;
            if bend.abs() > 0.17 {
                continue;
            }
            let error = error(bend);
            if error < least {
                (best, least) = (bend, error);
            }
        }
    }
    // Without a clear answer, it is better to change nothing.
    if least < 0.97 * straight { best } else { 0.0 }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const SIZE: [usize; 2] = [3000, 2000];

    fn random(seed: &mut u64) -> f64 {
        *seed = seed
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (*seed >> 33) as f64 / (1_u64 << 31) as f64
    }

    /// The sky turns around a place outside of the photo, seen through a wide lens.
    pub fn turned(degrees: f64, bend: f64, size: [usize; 2]) -> Movement {
        let (sin, cos) = degrees.to_radians().sin_cos();
        let units = Units::new(size);
        // Around an axis that points up and to the front.
        let axis: [f64; 3] = [0.1, -0.7, 0.7];
        let length = axis.iter().map(|v| v * v).sum::<f64>().sqrt();
        let [x, y, z] = axis.map(|v| v / length);
        let other = 1.0 - cos;
        let turn = [
            [
                cos + x * x * other,
                x * y * other - z * sin,
                x * z * other + y * sin,
            ],
            [
                y * x * other + z * sin,
                cos + y * y * other,
                y * z * other - x * sin,
            ],
            [
                z * x * other - y * sin,
                z * y * other + x * sin,
                cos + z * z * other,
            ],
        ];
        Movement {
            matrix: units.enlarge(&turn),
            bend,
        }
    }

    fn sky(movement: &Movement, seed: u64) -> Vec<Place> {
        let mut stars = 7;
        let mut noise = seed;
        let way = Way::new(SIZE, movement);
        let mut places = Vec::new();
        for _ in 0..900 {
            let star = [0, 1].map(|i| random(&mut stars) * SIZE[i] as f64);
            // Not every star is found in every photo.
            if random(&mut noise) < 0.3 {
                continue;
            }
            let Some([x, y]) = way.to(star) else {
                continue;
            };
            if x > 0.0 && y > 0.0 && x < SIZE[0] as f64 && y < SIZE[1] as f64 {
                places.push([x, y].map(|at| at + 0.4 * (random(&mut noise) - 0.5)));
            }
        }
        // Lamps on the ground.
        let mut lamps = 99;
        places.extend((0..60).map(|_| {
            [
                random(&mut lamps) * SIZE[0] as f64,
                1700.0 + 300.0 * random(&mut lamps),
            ]
        }));
        places
    }

    #[test]
    fn the_sky_is_followed_through_a_bent_lens() {
        for (step, bend) in [(0.1, 0.0), (0.1, 0.06), (1.2, -0.05)] {
            let movements: Vec<Movement> = (0..9)
                .map(|i| turned(step * f64::from(i - 4), bend, SIZE))
                .collect();
            let photos: Vec<_> = (movements.iter().zip(1..))
                .map(|(movement, seed)| sky(movement, seed))
                .collect();
            let found = follow_stars(&photos, SIZE, 4);
            for (found, wanted) in found.iter().zip(&movements) {
                let found = Way::new(SIZE, &found.expect("does not fit"));
                let wanted = Way::new(SIZE, wanted);
                for place in [
                    [200.0, 200.0],
                    [1500.0, 900.0],
                    [2700.0, 300.0],
                    [1500.0, 1800.0],
                ] {
                    let [[x, y], [u, v]] = [&found, &wanted].map(|way| way.to(place).unwrap());
                    let error = (x - u).hypot(y - v);
                    assert!(error < 0.5, "{step} {bend}: {error} pixels at {place:?}");
                }
            }
        }
    }

    #[test]
    fn a_camera_may_follow_the_stars() {
        // The ground moves instead, but there is less of it.
        let mut photos: Vec<_> = (0..5).map(|seed| sky(&Movement::NONE, seed)).collect();
        for (i, places) in photos.iter_mut().enumerate() {
            let count = places.len();
            for place in &mut places[count - 60..] {
                place[0] += 4.0 * i as f64;
            }
        }
        for found in follow_stars(&photos, SIZE, 2) {
            let [x, y] = Way::new(SIZE, &found.unwrap()).to([300.0, 1500.0]).unwrap();
            assert!((x - 300.0).hypot(y - 1500.0) < 0.3, "{x} {y}");
        }
    }

    #[test]
    fn another_sky_does_not_fit() {
        let mut photos: Vec<_> = (0..4)
            .map(|i| sky(&turned(0.1 * f64::from(i), 0.0, SIZE), i as u64))
            .collect();
        let mut seed = 1234;
        photos[3] = (0..600)
            .map(|_| [0, 1].map(|i| random(&mut seed) * SIZE[i] as f64))
            .collect();
        let found = follow_stars(&photos, SIZE, 1);
        assert_eq!(found.iter().filter(|found| found.is_some()).count(), 3);
        assert!(found[3].is_none());
        // Clouds.
        photos[3].clear();
        assert!(follow_stars(&photos, SIZE, 1)[3].is_none());
    }
}
