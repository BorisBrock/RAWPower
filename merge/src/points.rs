//! Finds the same details in photos that only partly show the same.
//!
//! Corners are found in three sizes, and described by a small, blurred picture of what is around
//! them (Brown, Szeliski and Winder, 2005). It has the same contrast in all photos, so the
//! exposure does not matter.

use rayon::prelude::*;

use crate::{
    align::{ALL, Equations, Matrix, apply, blur, solve},
    lens::View,
    stars::{Place, fit},
};

/// The long edge of the largest copy has at most this many pixels.
const LARGEST: usize = 2400;
/// The photo is split into this many parts, and each has its own points: so many in the largest
/// copy, in one of half the size, and in one of a quarter.
const PARTS: [usize; 2] = [12, 8];
const POINTS_PER_PART: [usize; 3] = [20, 12, 6];
/// Points per side of the small pictures, and the pixels between them.
const SIDE: usize = 8;
const SPACING: f64 = 5.0;
/// How close to the edge of a copy they can be.
const EDGE: usize = 24;
/// How much better than the second best a pair has to be, as the square of the difference.
const CLEARLY: f32 = 0.6;
/// Within this distance, the second best is the same thing. Half of the diagonal is 1.
const SAME: f64 = 0.01;
/// How exactly pairs have to fit, in the same unit. Unknown lenses bend a lot.
const FITS: f64 = 0.01;
const TRIES: usize = 1500;

struct Point {
    /// From the middle of the upright photo, where half of the diagonal is 1.
    place: Place,
    /// In stops. `None` if it is overexposed.
    light: Option<f32>,
    patch: [f32; SIDE * SIDE],
}

/// Where a photo has details that can be found again.
pub struct Points {
    levels: Vec<Vec<Point>>,
}

/// The same details in two photos.
pub struct Link {
    pub photos: [usize; 2],
    pub pairs: Vec<[Place; 2]>,
    /// From the first to the second, if the lens did not bend anything.
    pub matrix: Matrix,
    /// How many stops brighter the second is.
    pub stops: Option<f32>,
}

impl Points {
    pub fn find(pixels: &[[f32; 3]], lost: &[bool], view: &View) -> Self {
        let [width, height] = view.size;
        let step = width.max(height).div_ceil(LARGEST);
        let (mut w, mut h, mut scale) = (width / step, height / step, step as f64);
        // With the root, noise is similar in dark and bright areas.
        let mut copy: Vec<[f32; 2]> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (mut sum, mut is_lost) = (0.0, 0.0_f32);
                for y in 0..step {
                    for x in 0..step {
                        let at = (i / w * step + y) * width + i % w * step + x;
                        let [r, g, b] = pixels[at];
                        sum += 0.25 * r + 0.5 * g + 0.25 * b;
                        is_lost = is_lost.max(f32::from(u8::from(lost[at])));
                    }
                }
                [(sum / (step * step) as f32).max(0.0).sqrt(), is_lost]
            })
            .collect();
        let mut levels = Vec::new();
        for count in POINTS_PER_PART {
            if w.min(h) <= 3 * EDGE {
                break;
            }
            levels.push(find_level(&copy, [w, h], scale, count, view));
            let (half_w, half_h) = (w / 2, h / 2);
            copy = (0..half_w * half_h)
                .into_par_iter()
                .map(|i| {
                    let at = i / half_w * 2 * w + i % half_w * 2;
                    let four = [at, at + 1, at + w, at + w + 1].map(|i| copy[i]);
                    [0, 1].map(|c| four.iter().map(|pixel| pixel[c]).sum::<f32>() / 4.0)
                })
                .collect();
            (w, h, scale) = (half_w, half_h, 2.0 * scale);
        }
        Self { levels }
    }
}

fn find_level(
    copy: &[[f32; 2]],
    [w, h]: [usize; 2],
    scale: f64,
    count: usize,
    view: &View,
) -> Vec<Point> {
    let smooth = blur(&blur(copy, w, 1), w, 1);
    let slopes: Vec<[f32; 3]> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x + 1 == w || y + 1 == h {
                return [0.0; 3];
            }
            let right = smooth[i + 1][0] - smooth[i - 1][0];
            let down = smooth[i + w][0] - smooth[i - w][0];
            [right * right, right * down, down * down]
        })
        .collect();
    let slopes = blur(&blur(&slopes, w, 2), w, 2);
    // High only if there are slopes in all directions.
    let corner: Vec<f32> = (slopes.par_iter())
        .map(|[a, b, c]| (a * c - b * b) / (a + c + 1e-9))
        .collect();
    drop(slopes);
    let mut found: Vec<(f32, [usize; 2])> = (EDGE..h - EDGE)
        .into_par_iter()
        .flat_map_iter(|y| {
            let corner = &corner;
            (EDGE..w - EDGE).filter_map(move |x| {
                let own = corner[y * w + x];
                if own <= 1e-9 {
                    return None;
                }
                for v in y - 2..=y + 2 {
                    for u in x - 2..=x + 2 {
                        let other = corner[v * w + u];
                        if other > own || (other == own && (v, u) < (y, x)) {
                            return None;
                        }
                    }
                }
                Some((own, [x, y]))
            })
        })
        .collect();
    found.sort_by(|a, b| b.0.total_cmp(&a.0));
    let mut counts = [0; PARTS[0] * PARTS[1]];
    found.retain(|(_, [x, y])| {
        let own = &mut counts[y * PARTS[1] / h * PARTS[0] + x * PARTS[0] / w];
        *own += 1;
        *own <= count
    });

    let soft = blur(&blur(&smooth, w, 2), w, 2);
    let at = |x: f64, y: f64| -> [f32; 2] {
        let (left, top) = (x.floor(), y.floor());
        let (u, v) = ((x - left) as f32, (y - top) as f32);
        let left = (left.max(0.0) as usize).min(w - 2);
        let i = (top.max(0.0) as usize).min(h - 2) * w + left;
        [0, 1].map(|c| {
            let row = |i: usize| soft[i][c] * (1.0 - u) + soft[i + 1][c] * u;
            row(i) * (1.0 - v) + row(i + w) * v
        })
    };
    (found.into_par_iter())
        .filter_map(|(_, [x, y])| {
            // The top of a curve through the neighbours.
            let top = |step: usize| {
                let i = y * w + x;
                let [a, b, c] = [corner[i - step], corner[i], corner[i + step]];
                let bent = f64::from(a - 2.0 * b + c);
                let shift = f64::from(a - c) / (2.0 * bent);
                if bent < 0.0 {
                    shift.clamp(-0.5, 0.5)
                } else {
                    0.0
                }
            };
            let (x, y) = (x as f64 + top(1), y as f64 + top(w));
            let mut patch = [0.0; SIDE * SIDE];
            let mut lost = 0.0_f32;
            for (i, value) in patch.iter_mut().enumerate() {
                let far = |i: usize| (i as f64 - (SIDE - 1) as f64 / 2.0) * SPACING;
                let [right, down] = view.to_raw([far(i % SIDE), far(i / SIDE)]);
                let [light, own_lost] = at(x + right, y + down);
                *value = light;
                lost = lost.max(own_lost);
            }
            let average = patch.iter().sum::<f32>() / patch.len() as f32;
            let strength = patch.iter().map(|v| (v - average).powi(2)).sum::<f32>();
            if strength < 1e-7 {
                return None;
            }
            let place = view.straight([(x + 0.5) * scale, (y + 0.5) * scale]);
            let light = 2.0 * average.max(1e-4).log2() + view.brighter(place).log2();
            Some(Point {
                place,
                light: (lost < 0.02).then_some(light),
                patch: patch.map(|v| (v - average) / strength.sqrt()),
            })
        })
        .collect()
}

/// What both have in common, from 1 for the same to -1.
fn same(a: &[f32; SIDE * SIDE], b: &[f32; SIDE * SIDE]) -> f32 {
    let mut sums = [0.0; 8];
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for i in 0..8 {
            sums[i] += a[i] * b[i];
        }
    }
    sums.iter().sum()
}

/// The best one, if it is clearly better than all others.
fn best(own: &Point, others: &[Point]) -> Option<usize> {
    let mut first = (f32::NEG_INFINITY, 0);
    let mut second = (f32::NEG_INFINITY, 0);
    let near = |a: usize, b: usize| {
        let ([x, y], [u, v]) = (others[a].place, others[b].place);
        (x - u).hypot(y - v) < SAME
    };
    for (i, other) in others.iter().enumerate() {
        let value = same(&own.patch, &other.patch);
        if value > first.0 {
            if !near(i, first.1) {
                second = first;
            }
            first = (value, i);
        } else if value > second.0 && !near(i, first.1) {
            second = (value, i);
        }
    }
    let difference = |value: f32| 2.0 - 2.0 * value.max(-1.0);
    let is_clear = difference(first.0) < CLEARLY * difference(second.0) && first.0 > 0.5;
    is_clear.then_some(first.1)
}

/// `None` if these photos do not show the same.
pub fn link(a: usize, b: usize, points: &[Points]) -> Option<Link> {
    let mut pairs: Vec<([Place; 2], Option<f32>)> = Vec::new();
    for (own, others) in points[a].levels.iter().zip(&points[b].levels) {
        if own.is_empty() || others.is_empty() {
            continue;
        }
        pairs.par_extend(own.par_iter().enumerate().filter_map(|(i, point)| {
            let other = &others[best(point, others)?];
            if best(other, own)? != i {
                return None;
            }
            let stops = point.light.zip(other.light).map(|(a, b)| b - a);
            Some(([point.place, other.place], stops))
        }));
    }
    let places: Vec<[Place; 2]> = pairs.iter().map(|(places, _)| *places).collect();
    let matrix = most_fitting(&places)?;
    let fits = |[own, wanted]: &[Place; 2]| {
        let depth = matrix[2][0] * own[0] + matrix[2][1] * own[1] + matrix[2][2];
        let [x, y] = apply(&matrix, *own);
        depth > 0.0 && (x - wanted[0]).hypot(y - wanted[1]) < FITS
    };
    // Those that could fit, as both photos show this place.
    let is_inside = |[own, _]: &[Place; 2]| {
        let [x, y] = apply(&matrix, *own);
        x.hypot(y) < 0.9
    };
    let possible = places.iter().filter(|pair| is_inside(pair)).count();
    pairs.retain(|(pair, _)| fits(pair));
    // Chance does not find more than this (Brown and Lowe, 2007).
    if (pairs.len() as f64) < 10.0 + 0.3 * possible as f64 {
        return None;
    }
    let mut stops: Vec<f32> = pairs.iter().filter_map(|(_, stops)| *stops).collect();
    stops.sort_by(f32::total_cmp);
    Some(Link {
        photos: [a, b],
        stops: (stops.len() >= 8).then(|| stops[stops.len() / 2]),
        pairs: pairs.into_iter().map(|(places, _)| places).collect(),
        matrix,
    })
}

/// Tries many times with four pairs, and takes what most of the others agree with.
fn most_fitting(pairs: &[[Place; 2]]) -> Option<Matrix> {
    if pairs.len() < 10 {
        return None;
    }
    let count = |matrix: &Matrix| {
        let fits = |[own, wanted]: &&[Place; 2]| {
            let [x, y] = apply(matrix, *own);
            (x - wanted[0]).hypot(y - wanted[1]) < FITS
        };
        pairs.iter().filter(fits).count()
    };
    let (_, _, matrix) = (0..TRIES)
        .into_par_iter()
        .filter_map(|seed| {
            let mut state = (seed as u64 + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15);
            let four = [(); 4].map(|()| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                pairs[(state >> 20) as usize % pairs.len()]
            });
            let matrix = through(&four)?;
            Some((count(&matrix), usize::MAX - seed, matrix))
        })
        .max_by_key(|(count, seed, _)| (*count, *seed))?;
    let near: Vec<[Place; 2]> = (pairs.iter().copied())
        .filter(|[own, wanted]| {
            let [x, y] = apply(&matrix, *own);
            (x - wanted[0]).hypot(y - wanted[1]) < 2.0 * FITS
        })
        .collect();
    let better = fit(&near, matrix, ALL, 0.5 * FITS);
    Some(
        better
            .filter(|m| count(m) > count(&matrix))
            .unwrap_or(matrix),
    )
}

/// The matrix that moves four places to four others.
fn through(pairs: &[[Place; 2]; 4]) -> Option<Matrix> {
    let mut sums = Equations::NONE;
    for [[u, v], [x, y]] in pairs {
        let rows = [
            ([*u, *v, 1.0, 0.0, 0.0, 0.0, -x * u, -x * v], x),
            ([0.0, 0.0, 0.0, *u, *v, 1.0, -y * u, -y * v], y),
        ];
        for (row, wanted) in rows {
            for i in 0..ALL {
                for j in 0..=i {
                    sums.left[i][j] += row[i] * row[j];
                }
                sums.right[i] += row[i] * wanted;
            }
        }
    }
    let [a, b, c, d, e, f, g, h] = solve(sums, ALL)?;
    let matrix = [[a, b, c], [d, e, f], [g, h, 1.0]];
    // Mirrored, or extremely stretched.
    let size = a * e - b * d;
    (0.1..10.0).contains(&size).then_some(matrix)
}
