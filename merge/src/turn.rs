//! Finds out how the camera was turned for each photo of a panorama.
//!
//! All photos are fitted together ("bundle adjustment"), with one focal length and one number for
//! how the lens bends the picture. Then the horizon is made level (Brown and Lowe, 2007).

use rayon::prelude::*;

use crate::{
    IDENTITY,
    align::{Matrix, inverse, multiply},
    points::{Link, Points, link},
    stars::{Place, bend, straighten},
};

/// More pairs of two photos hardly make it better.
const PAIRS: usize = 200;
/// Focal lengths to try if the photos do not tell, relative to half of the diagonal.
const FOCALS: [f64; 5] = [0.8, 1.3, 2.1, 3.5, 6.0];
/// How wrong the focal length can be if it is known, and if not, as a logarithm.
const FOCAL_ERROR: [f64; 2] = [0.05, 1.0];
/// How much lenses usually bend a corrected photo.
const BEND_ERROR: f64 = 0.03;
/// Photos do not fit if their points usually are this far apart. Half of the diagonal is 1.
const WRONG: f64 = 0.012;
/// What sides that are not level cost, compared with photos that are upside down.
const UPRIGHT: f64 = 0.003;

/// How all photos of a panorama fit.
pub struct Turns {
    /// Relative to half of the diagonal of the photos.
    pub focal: f64,
    pub bend: f64,
    /// From the scene to the camera: x is to the right, y down, and z forwards. `None` for photos
    /// that do not fit.
    pub cameras: Vec<Option<Matrix>>,
    /// How many stops brighter than the main one each photo is.
    pub stops: Vec<f32>,
    /// The usual error, in the same unit as `focal`.
    pub error: f64,
}

pub(crate) type Vector = [f64; 3];

pub(crate) fn turned(matrix: &Matrix, v: Vector) -> Vector {
    matrix.map(|row| row[0] * v[0] + row[1] * v[1] + row[2] * v[2])
}

pub(crate) fn transposed(m: &Matrix) -> Matrix {
    [0, 1, 2].map(|i| [m[0][i], m[1][i], m[2][i]])
}

pub(crate) fn unit(v: Vector) -> Vector {
    let length = v.iter().map(|v| v * v).sum::<f64>().sqrt().max(1e-12);
    v.map(|v| v / length)
}

pub(crate) fn cross(a: Vector, b: Vector) -> Vector {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

/// The turn by the length of `v` around it.
fn rotation(v: Vector) -> Matrix {
    let angle = v.iter().map(|v| v * v).sum::<f64>().sqrt();
    if angle < 1e-15 {
        return IDENTITY;
    }
    let [x, y, z] = v.map(|v| v / angle);
    let (sin, cos) = angle.sin_cos();
    let rest = 1.0 - cos;
    [
        [
            cos + x * x * rest,
            x * y * rest - z * sin,
            x * z * rest + y * sin,
        ],
        [
            y * x * rest + z * sin,
            cos + y * y * rest,
            y * z * rest - x * sin,
        ],
        [
            z * x * rest - y * sin,
            z * y * rest + x * sin,
            cos + z * z * rest,
        ],
    ]
}

/// The turn that is the most similar to a matrix.
fn nearest_turn(matrix: Matrix) -> Option<Matrix> {
    let determinant = |m: &Matrix| {
        let [x, y, z] = cross(m[1], m[2]);
        m[0][0] * x + m[0][1] * y + m[0][2] * z
    };
    let size = determinant(&matrix).cbrt();
    if size.is_nan() || size <= 1e-6 {
        return None;
    }
    let mut own = matrix.map(|row| row.map(|v| v / size));
    for _ in 0..30 {
        let scale = determinant(&own);
        // The inverse, turned over.
        let other = [
            cross(own[1], own[2]),
            cross(own[2], own[0]),
            cross(own[0], own[1]),
        ];
        own = [0, 1, 2].map(|i| [0, 1, 2].map(|j| (own[i][j] + other[i][j] / scale) / 2.0));
    }
    let is_turn = (determinant(&own) - 1.0).abs() < 1e-6;
    is_turn.then_some(own)
}

#[derive(Clone)]
struct Model {
    cameras: Vec<Matrix>,
    /// Its logarithm.
    focal: f64,
    bend: f64,
}

/// What is known without the pairs.
struct Known {
    focal: f64,
    focal_error: f64,
}

impl Model {
    /// How far the second place of a pair is from where the first one should be.
    fn error(&self, [a, b]: [&Matrix; 2], [own, wanted]: &[Place; 2]) -> Option<Place> {
        let focal = self.focal.exp();
        let [x, y] = straighten(*own, self.bend);
        let scene = turned(&transposed(a), [x, y, focal]);
        let [x, y, z] = turned(b, scene);
        if z < 0.05 * focal {
            return None;
        }
        let [x, y] = bend([x / z * focal, y / z * focal], self.bend)?;
        Some([x - wanted[0], y - wanted[1]])
    }

    /// With small changes of the turns of both cameras, the focal length and the bend.
    fn changed(&self, change: &[f64], photos: [usize; 2]) -> (Self, [Matrix; 2]) {
        let turn = |i: usize| {
            let change = &change[3 * i..][..3];
            multiply(
                &rotation([change[0], change[1], change[2]]),
                &self.cameras[photos[i]],
            )
        };
        let own = Self {
            cameras: Vec::new(),
            focal: self.focal + change[6],
            bend: self.bend + change[7],
        };
        (own, [turn(0), turn(1)])
    }

    fn cost(&self, links: &[Link], usual: f64, known: &Known) -> f64 {
        let costs = links.par_iter().map(|link| {
            let cameras = link.photos.map(|i| &self.cameras[i]);
            let costs = link.pairs.iter().map(|pair| {
                let odd = self
                    .error(cameras, pair)
                    .map_or(f64::INFINITY, |[x, y]| (x * x + y * y) / (usual * usual));
                if odd.is_finite() {
                    odd / (1.0 + odd)
                } else {
                    1.0
                }
            });
            costs.sum::<f64>()
        });
        costs.sum::<f64>()
            + ((self.focal - known.focal) / known.focal_error).powi(2)
            + (self.bend / BEND_ERROR).powi(2)
    }

    /// Fits better and better, where `usual` is a normal error.
    fn improve(&mut self, links: &[Link], usual: f64, known: &Known) {
        const STEP: f64 = 1e-6;
        let photos = self.cameras.len();
        let count = 3 * photos + 2;
        let mut cost = self.cost(links, usual, known);
        let mut damping = 1e-3;
        for _ in 0..40 {
            let parts: Vec<_> = (links.par_iter())
                .map(|link| {
                    let changed: Vec<_> = (0..8)
                        .map(|i| {
                            let mut change = [0.0; 8];
                            change[i] = STEP;
                            self.changed(&change, link.photos)
                        })
                        .collect();
                    let (mut left, mut right) = ([[0.0; 8]; 8], [0.0; 8]);
                    let cameras = link.photos.map(|i| &self.cameras[i]);
                    for pair in &link.pairs {
                        let Some(error) = self.error(cameras, pair) else {
                            continue;
                        };
                        let odd = (error[0].powi(2) + error[1].powi(2)) / (usual * usual);
                        let weight = 1.0 / ((1.0 + odd) * usual).powi(2);
                        let mut slopes = [[0.0; 2]; 8];
                        for (slope, (model, [a, b])) in slopes.iter_mut().zip(&changed) {
                            if let Some(moved) = model.error([a, b], pair) {
                                *slope = [0, 1].map(|c| (moved[c] - error[c]) / STEP);
                            }
                        }
                        for i in 0..8 {
                            for j in 0..8 {
                                left[i][j] += weight
                                    * (slopes[i][0] * slopes[j][0] + slopes[i][1] * slopes[j][1]);
                            }
                            right[i] -=
                                weight * (slopes[i][0] * error[0] + slopes[i][1] * error[1]);
                        }
                    }
                    (link.photos, left, right)
                })
                .collect();
            let mut left = vec![0.0; count * count];
            let mut right = vec![0.0; count];
            for ([a, b], own_left, own_right) in parts {
                let place = |i: usize| match i {
                    0..3 => 3 * a + i,
                    3..6 => 3 * b + i - 3,
                    _ => 3 * photos + i - 6,
                };
                for i in 0..8 {
                    for j in 0..8 {
                        left[place(i) * count + place(j)] += own_left[i][j];
                    }
                    right[place(i)] += own_right[i];
                }
            }
            let (f, b) = (count - 2, count - 1);
            left[f * count + f] += known.focal_error.powi(-2);
            right[f] -= (self.focal - known.focal) * known.focal_error.powi(-2);
            left[b * count + b] += BEND_ERROR.powi(-2);
            right[b] -= self.bend * BEND_ERROR.powi(-2);

            let mut is_better = false;
            for _ in 0..8 {
                let mut damped = left.clone();
                for i in 0..count {
                    // Also keeps all of them from turning together.
                    damped[i * count + i] += damping * left[i * count + i] + 1e-6;
                }
                let Some(change) = solve(damped, right.clone()) else {
                    damping *= 10.0;
                    continue;
                };
                let next = Self {
                    cameras: (self.cameras.iter().zip(change.as_chunks::<3>().0))
                        .map(|(camera, change)| multiply(&rotation(*change), camera))
                        .collect(),
                    focal: self.focal + change[f],
                    bend: self.bend + change[b],
                };
                let next_cost = next.cost(links, usual, known);
                if next_cost < cost {
                    is_better = cost - next_cost > 1e-7 * cost;
                    (*self, cost) = (next, next_cost);
                    damping = (damping / 10.0).max(1e-9);
                    break;
                }
                damping *= 10.0;
            }
            if !is_better {
                break;
            }
        }
    }

    /// The usual distance between the places of each pair.
    fn usual(&self, link: &Link) -> f64 {
        let cameras = link.photos.map(|i| &self.cameras[i]);
        let errors = link.pairs.iter().map(|pair| {
            let error = self.error(cameras, pair);
            error.map_or(f64::INFINITY, |[x, y]| x.hypot(y))
        });
        middle(errors.collect())
    }
}

fn middle(mut values: Vec<f64>) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let half = values.len() / 2;
    *values.select_nth_unstable_by(half, f64::total_cmp).1
}

/// Solves equations with a symmetric matrix (Cholesky).
fn solve(mut left: Vec<f64>, mut right: Vec<f64>) -> Option<Vec<f64>> {
    let n = right.len();
    for i in 0..n {
        for j in 0..=i {
            let known: f64 = (0..j).map(|k| left[i * n + k] * left[j * n + k]).sum();
            let value = left[i * n + j] - known;
            if i == j {
                if value.is_nan() || value <= 0.0 {
                    return None;
                }
                left[i * n + i] = value.sqrt();
            } else {
                left[i * n + j] = value / left[j * n + j];
            }
        }
        let known: f64 = (0..i).map(|k| left[i * n + k] * right[k]).sum();
        right[i] = (right[i] - known) / left[i * n + i];
    }
    for i in (0..n).rev() {
        let known: f64 = (i + 1..n).map(|k| left[k * n + i] * right[k]).sum();
        right[i] = (right[i] - known) / left[i * n + i];
    }
    Some(right)
}

/// The photos that belong together, as many as possible: which ones, and the way to reach each
/// of them over the best links.
fn connected(count: usize, links: &[Link]) -> (Vec<usize>, Vec<usize>) {
    let mut order: Vec<usize> = (0..links.len()).collect();
    order.sort_by_key(|i| std::cmp::Reverse(links[*i].pairs.len()));
    let mut group: Vec<usize> = (0..count).collect();
    let mut way = Vec::new();
    for i in order {
        let [a, b] = links[i].photos.map(|photo| group[photo]);
        if a != b {
            group.iter_mut().filter(|own| **own == b).for_each(|own| {
                *own = a;
            });
            way.push(i);
        }
    }
    let size = |own: usize| group.iter().filter(|other| **other == own).count();
    let largest = (0..count).max_by_key(|i| (size(group[*i]), std::cmp::Reverse(*i)));
    let own = largest.map_or(0, |i| group[i]);
    let members = (0..count).filter(|i| group[*i] == own).collect();
    way.retain(|i| group[links[*i].photos[0]] == own);
    (members, way)
}

/// Follows the links from the first photo. `focal` is relative to half of the diagonal.
fn start(members: &[usize], way: &[usize], links: &[Link], focal: f64) -> Option<Model> {
    let count = members.iter().max()? + 1;
    let mut cameras: Vec<Option<Matrix>> = vec![None; count];
    cameras[members[0]] = Some(IDENTITY);
    for _ in 0..way.len() {
        for link in way.iter().map(|i| &links[*i]) {
            let [a, b] = link.photos;
            let to_places = [[focal, 0.0, 0.0], [0.0, focal, 0.0], [0.0, 0.0, 1.0]];
            let from_places = [
                [1.0 / focal, 0.0, 0.0],
                [0.0, 1.0 / focal, 0.0],
                [0.0, 0.0, 1.0],
            ];
            let turn = || nearest_turn(multiply(&from_places, &multiply(&link.matrix, &to_places)));
            match (cameras[a], cameras[b]) {
                (Some(own), None) => cameras[b] = Some(multiply(&turn()?, &own)),
                (None, Some(own)) => cameras[a] = Some(multiply(&transposed(&turn()?), &own)),
                _ => {}
            }
        }
    }
    Some(Model {
        cameras: members.iter().map(|i| cameras[*i]).collect::<Option<_>>()?,
        focal: focal.ln(),
        bend: 0.0,
    })
}

/// Finds out how all photos fit. `focal` is relative to half of the diagonal, if it is known, and
/// `stops` is what the camera says about the exposure. `None` if no photos overlap.
pub fn find_turns(points: &[Points], focal: Option<f64>, stops: &[f32]) -> Option<Turns> {
    let count = points.len();
    let mut links = Vec::new();
    for a in 0..count {
        for b in a + 1..count {
            links.extend(link(a, b, points));
        }
    }
    let mut excluded = vec![false; count];
    // Usually once. Every time, one photo that does not fit is left out.
    for _ in 0..count {
        links.retain(|link| link.photos.iter().all(|i| !excluded[*i]));
        let (members, way) = connected(count, &links);
        if members.len() < 2 {
            return None;
        }
        // With their positions among the members.
        let own: Vec<Link> = (links.iter())
            .filter_map(|link| {
                let [a, b] = link
                    .photos
                    .map(|photo| members.iter().position(|i| *i == photo));
                let step = link.pairs.len().div_ceil(PAIRS);
                Some(Link {
                    photos: [a?, b?],
                    pairs: link.pairs.iter().step_by(step).copied().collect(),
                    ..*link
                })
            })
            .collect();
        let tries: &[f64] = match &focal {
            Some(focal) => std::slice::from_ref(focal),
            None => &FOCALS,
        };
        let models = tries.iter().filter_map(|tried| {
            let known = Known {
                focal: focal.unwrap_or(2.0).ln(),
                focal_error: FOCAL_ERROR[usize::from(focal.is_none())],
            };
            let mut model = start(&members, &way, &links, *tried)?;
            for usual in [0.02, 0.005] {
                model.improve(&own, usual, &known);
            }
            let usual = middle(own.iter().map(|link| model.usual(link)).collect());
            model.improve(&own, (2.0 * usual).clamp(1e-4, 0.005), &known);
            let cost = model.cost(&own, 0.003, &known);
            Some((cost, model))
        });
        let (_, model) = models.min_by(|a, b| a.0.total_cmp(&b.0))?;
        let errors: Vec<f64> = own.iter().map(|link| model.usual(link)).collect();
        let error_of = |photo: usize| {
            let own = own.iter().zip(&errors);
            let own = own.filter(|(link, _)| link.photos.contains(&photo));
            own.map(|(_, error)| *error).fold(f64::INFINITY, f64::min)
        };
        let worst = (0..members.len()).max_by(|a, b| error_of(*a).total_cmp(&error_of(*b)))?;
        if error_of(worst) > WRONG {
            excluded[members[worst]] = true;
            continue;
        }
        let mut cameras = vec![None; count];
        for (camera, i) in level(&model.cameras).into_iter().zip(&members) {
            cameras[*i] = Some(camera);
        }
        return Some(Turns {
            focal: model.focal.exp(),
            bend: model.bend,
            stops: equal_light(&own, &members, stops),
            cameras,
            error: middle(errors),
        });
    }
    None
}

/// Turns everything so that the horizon is level: people hold the camera such that its lower edge
/// is, whether it looks up or down.
fn level(cameras: &[Matrix]) -> Vec<Matrix> {
    // The direction that differs the most from all lower edges, and a bit from the backs.
    let mut sums = [[0.0; 3]; 3];
    let mut down = [0.0; 3];
    for camera in cameras {
        for i in 0..3 {
            down[i] += camera[1][i];
            for j in 0..3 {
                sums[i][j] += camera[0][i] * camera[0][j];
            }
        }
    }
    let usual = unit(down);
    for i in 0..3 {
        for j in 0..3 {
            let same = f64::from(u8::from(i == j));
            sums[i][j] += cameras.len() as f64 * UPRIGHT * (same - usual[i] * usual[j]);
        }
        sums[i][i] += 1e-9;
    }
    let back = inverse(&sums);
    let mut down = usual;
    for _ in 0..200 {
        down = unit(turned(&back, down));
    }
    if (0..3).map(|i| down[i] * usual[i]).sum::<f64>() < 0.0 {
        down = down.map(|v| -v);
    }
    // Forwards is where the first camera looks.
    let right = unit(cross(down, cameras[0][2]));
    let axes = [right, down, cross(right, down)];
    let back = transposed(&axes);
    cameras
        .iter()
        .map(|camera| multiply(camera, &back))
        .collect()
}

/// How many stops brighter than the average of all each photo is, so that they are equally bright
/// where they overlap. `stops` are for all photos, and the result as well.
fn equal_light(links: &[Link], members: &[usize], stops: &[f32]) -> Vec<f32> {
    let n = members.len();
    let (mut left, mut right) = (vec![0.0; n * n], vec![0.0; n]);
    for link in links {
        let Some(measured) = link.stops else {
            continue;
        };
        let [a, b] = link.photos;
        // What the camera did not tell.
        let more = f64::from(measured - (stops[members[b]] - stops[members[a]]));
        left[a * n + a] += 1.0;
        left[b * n + b] += 1.0;
        left[a * n + b] -= 1.0;
        left[b * n + a] -= 1.0;
        right[a] -= more;
        right[b] += more;
    }
    for i in 0..n {
        // Cameras are mostly right, and small errors would add up over many photos.
        left[i * n + i] += 0.02;
    }
    let more = solve(left, right).unwrap_or(vec![0.0; n]);
    let mut result = stops.to_vec();
    for (more, i) in more.into_iter().zip(members) {
        result[*i] += more as f32;
    }
    result
}
