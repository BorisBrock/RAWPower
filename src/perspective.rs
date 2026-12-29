//! Corrects the perspective, such as falling lines, by turning the camera afterwards: what it
//! would have seen if it had been held straight. See concepts/perspective.md.
//!
//! The photo is turned by three angles: first clockwise around its middle (straightened),
//! then up or down (vertical), then to the side (horizontal). In this order, upright lines stay
//! upright when the last one changes.
//!
//! Positions are in photo pixels, relative to the middle of the photo, unless noted otherwise.

use eframe::egui::{Pos2, Rect, Vec2, pos2, vec2};

/// Limit for both angles.
pub const MAX_TILT: f64 = 45.0;
pub const MAX_ASPECT: f64 = 50.0;
pub const MAX_GUIDES: usize = 8;
/// Of a wide-angle lens with 28 mm, as part of the long edge; for photos that do not tell theirs.
pub const ASSUMED_FOCAL: f64 = 28.0 / 36.0;
/// Reasonable focal lengths, as part of the long edge.
pub const FOCALS: [f64; 2] = [0.2, 60.0];
/// Strong corrections enlarge a part of the photo enormously. This is how far from the middle it
/// may reach, as part of the long edge.
const REACH: f64 = 1.0;
/// Keeps places that would be behind the camera far away.
const MIN_DEPTH: f64 = 1e-6;

/// Rows of a matrix.
type Matrix = [[f64; 3]; 3];

/// A line along something that is upright or level in reality.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Guide {
    /// Places in the photo, from 0 to 1.
    pub ends: [[f64; 2]; 2],
    pub upright: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Perspective {
    /// In degrees. Makes the top larger, for a camera that was pointed upwards.
    pub vertical: f64,
    /// Makes the right side larger.
    pub horizontal: f64,
    /// How much of both angles is used, in percent.
    pub amount: f64,
    /// Above 0, the photo gets wider and less high.
    pub aspect: f64,
    /// Focal length as part of the long edge.
    pub focal: f64,
    /// The first ones are used.
    pub guides: [Option<Guide>; MAX_GUIDES],
}

impl Perspective {
    pub const NONE: Self = Self {
        vertical: 0.0,
        horizontal: 0.0,
        amount: 100.0,
        aspect: 0.0,
        focal: ASSUMED_FOCAL,
        guides: [None; MAX_GUIDES],
    };

    /// Whether it does not change the photo.
    pub fn is_flat(&self) -> bool {
        let [vertical, horizontal] = self.tilt();
        vertical == 0.0 && horizontal == 0.0 && self.aspect == 0.0
    }

    /// Whether there is nothing to keep.
    pub fn is_unused(&self) -> bool {
        let values = [self.vertical, self.horizontal, self.aspect];
        values == [0.0; 3] && self.guides[0].is_none()
    }

    /// Both angles, as far as they are used.
    pub fn tilt(&self) -> [f64; 2] {
        [self.vertical, self.horizontal].map(|angle| angle * self.amount / 100.0)
    }

    pub fn guides(&self) -> impl Iterator<Item = &Guide> {
        self.guides.iter().flatten()
    }

    pub fn set_guides(&mut self, guides: impl IntoIterator<Item = Guide>) {
        self.guides = [None; MAX_GUIDES];
        for (place, mut guide) in self.guides.iter_mut().zip(guides) {
            // As exact as in the file.
            guide.ends = guide.ends.map(|end| end.map(|v| rounded(v, 1e6)));
            *place = Some(guide);
        }
    }

    /// Finds the angles that make all guides upright or level, starting with the `straighten`
    /// angle, which it returns. If the focal length is not `known`, it is taken from the guides
    /// when there are enough. Changes nothing if that is not possible.
    pub fn follow_guides(&mut self, photo: Vec2, known: bool) -> Option<f64> {
        let lines: Vec<Line> = self.guides().map(|guide| Line::new(guide, photo)).collect();
        let upright = lines.iter().filter(|line| line.upright).count();
        let level = lines.len() - upright;
        let long = f64::from(photo.max_elem());
        let start = View::new([0.0; 3], self.focal * long);
        // A single line, or one of each, tells nothing about the perspective.
        let both = upright > 0 && level > 0 && lines.len() > 2;
        let free = [true, both || upright > 1, both || level > 1, false];
        let mut found = None;
        if !known && upright > 1 && level > 1 {
            // It would not get from any focal length to any other one.
            let views = [0.5, 0.8, 1.3, 2.5].into_iter().filter_map(|focal| {
                let start = View::new([0.0; 3], focal * long);
                let start = solve(&lines, start, free).unwrap_or(start);
                solve(&lines, start, [true; 4])
            });
            let error = |view: &View| view.errors(&lines).iter().map(|e| e * e).sum::<f64>();
            let best = views.min_by(|a, b| error(a).total_cmp(&error(b)));
            found = best.filter(|view| {
                // Hardly tilted photos tell nothing about it.
                let is_tilted = view.angles[1..].iter().all(|angle| angle.abs() > 3.0);
                is_tilted && (0.4..8.0).contains(&(view.focal / long))
            });
        }
        let found = found.or_else(|| solve(&lines, start, free))?;
        self.vertical = rounded(found.angles[1], 1e3);
        self.horizontal = rounded(found.angles[2], 1e3);
        self.focal = rounded(found.focal / long, 1e5);
        Some(rounded(found.angles[0], 1e3))
    }
}

/// `scale` is the number of steps for 1. Adding 0.0 turns -0.0 into 0.0.
pub fn rounded(value: f64, scale: f64) -> f64 {
    (value * scale).round() / scale + 0.0
}

fn product(a: &Matrix, b: &Matrix) -> Matrix {
    let entry = |i: usize, j: usize| (0..3).map(|k| a[i][k] * b[k][j]).sum();
    std::array::from_fn(|i| std::array::from_fn(|j| entry(i, j)))
}

pub fn apply(matrix: &Matrix, v: [f64; 3]) -> [f64; 3] {
    matrix.map(|row| dot(row, v))
}

pub fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

pub fn normalized(v: [f64; 3]) -> [f64; 3] {
    let length = dot(v, v).sqrt().max(1e-300);
    v.map(|v| v / length)
}

/// How directions change when the camera is turned by these angles in degrees: straighten,
/// vertical and horizontal.
pub fn rotation(angles: [f64; 3]) -> Matrix {
    let [(s0, c0), (s1, c1), (s2, c2)] = angles.map(|angle| angle.to_radians().sin_cos());
    let straighten = [[c0, -s0, 0.0], [s0, c0, 0.0], [0.0, 0.0, 1.0]];
    let vertical = [[1.0, 0.0, 0.0], [0.0, c1, -s1], [0.0, s1, c1]];
    let horizontal = [[c2, 0.0, s2], [0.0, 1.0, 0.0], [-s2, 0.0, c2]];
    product(&horizontal, &product(&vertical, &straighten))
}

/// Up to a factor.
fn inverse(m: &Matrix) -> Matrix {
    let columns = [cross(m[1], m[2]), cross(m[2], m[0]), cross(m[0], m[1])];
    std::array::from_fn(|i| std::array::from_fn(|j| columns[j][i]))
}

/// From positions on the photo to those on the corrected one, and back. The middle stays.
pub struct Warp {
    to_frame: Matrix,
    to_photo: Matrix,
}

impl Warp {
    pub fn new(photo: Vec2, angle: f64, perspective: &Perspective) -> Self {
        let [vertical, horizontal] = perspective.tilt();
        let focal = perspective.focal * f64::from(photo.max_elem());
        let turned = rotation([angle, vertical, horizontal]);
        let middle = turned.map(|row| row[2]);
        let width = 2_f64.powf(perspective.aspect / MAX_ASPECT / 2.0);
        // Divided by the depth, which is 1 in the middle.
        let mut to_frame = [[0.0; 3]; 3];
        for (i, scale) in [focal * width, focal / width, 1.0].into_iter().enumerate() {
            for j in 0..3 {
                let moved = match i {
                    2 => turned[2][j],
                    _ => turned[i][j] - middle[i] / middle[2] * turned[2][j],
                };
                let focal = if j < 2 { focal } else { 1.0 };
                to_frame[i][j] = moved * scale / focal / middle[2];
            }
        }
        let to_photo = inverse(&to_frame);
        let depth = to_photo[2][2];
        Self {
            to_frame,
            to_photo: to_photo.map(|row| row.map(|v| v / depth)),
        }
    }

    pub fn to_frame(&self, at: [f64; 2]) -> [f64; 2] {
        divided(apply(&self.to_frame, [at[0], at[1], 1.0]))
    }

    pub fn to_photo(&self, at: [f64; 2]) -> [f64; 2] {
        divided(self.to_photo_with_depth(at))
    }

    /// The first two values still have to be divided by the third one. Without that, they change
    /// evenly across the corrected photo.
    pub fn to_photo_with_depth(&self, at: [f64; 2]) -> [f64; 3] {
        apply(&self.to_photo, [at[0], at[1], 1.0])
    }
}

fn divided([x, y, depth]: [f64; 3]) -> [f64; 2] {
    let depth = depth.max(MIN_DEPTH);
    [x / depth, y / depth]
}

/// The area on the corrected photo where a frame may be: inside of the photo, and not where it
/// is enlarged enormously.
pub struct Bounds {
    /// For each edge, the direction to the inside, and what to add for the distance to it.
    edges: [([f64; 2], f64); 8],
}

impl Bounds {
    pub fn new(photo: Vec2, warp: &Warp) -> Self {
        let [width, height] = [photo.x, photo.y].map(|v| f64::from(v) / 2.0);
        let [x, y, depth] = warp.to_photo;
        // For example, x > -width, where x still has to be divided by the depth.
        let edge = |row: [f64; 3], sign: f64, half: f64| {
            let v: [f64; 3] = std::array::from_fn(|i| sign * row[i] + half * depth[i]);
            let length = v[0].hypot(v[1]).max(1e-12);
            ([v[0] / length, v[1] / length], v[2] / length)
        };
        let reach = REACH * f64::from(photo.max_elem());
        Self {
            edges: [
                edge(x, 1.0, width),
                edge(x, -1.0, width),
                edge(y, 1.0, height),
                edge(y, -1.0, height),
                ([1.0, 0.0], reach),
                ([-1.0, 0.0], reach),
                ([0.0, 1.0], reach),
                ([0.0, -1.0], reach),
            ],
        }
    }

    /// For each edge: how far the middle of a rectangle is from it, and how far it has to be.
    fn distances(&self, rect: Rect) -> impl Iterator<Item = (f64, f64)> {
        let (center, half) = (rect.center(), rect.size() / 2.0);
        self.edges.iter().map(move |(way, add)| {
            let distance = way[0] * f64::from(center.x) + way[1] * f64::from(center.y) + add;
            (distance, needed(*way, half))
        })
    }

    pub fn fits(&self, rect: Rect) -> bool {
        self.distances(rect)
            .all(|(distance, needed)| distance + 0.01 >= needed)
    }

    /// Moves a rectangle to the closest place inside, if it is not too large.
    pub fn move_inside(&self, rect: Rect) -> Rect {
        if self.fits(rect) {
            return rect;
        }
        let half = rect.size() / 2.0;
        let edges = self.edges.map(|(way, add)| (way, add - needed(way, half)));
        let center = [rect.center().x, rect.center().y].map(f64::from);
        let on_edges = edges.iter().map(|(way, add)| {
            let distance = way[0] * center[0] + way[1] * center[1] + add;
            [0, 1].map(|i| center[i] - way[i] * distance)
        });
        let away = |at: [f64; 2]| (at[0] - center[0]).hypot(at[1] - center[1]);
        on_edges
            .chain(crossings(&edges))
            .filter(|at| is_inside(&edges, *at))
            .min_by(|a, b| away(*a).total_cmp(&away(*b)))
            .map_or(rect, |[x, y]| {
                Rect::from_center_size(pos2(x as f32, y as f32), rect.size())
            })
    }

    /// Shrinks a rectangle around its middle until it is inside.
    pub fn shrink_inside(&self, rect: Rect) -> Rect {
        let scales = (self.distances(rect)).map(|(distance, needed)| distance / needed.max(1e-9));
        let scale = scales.fold(1.0, f64::min).max(0.0);
        Rect::from_center_size(rect.center(), rect.size() * scale as f32)
    }

    /// The largest rectangle with this ratio of width to height.
    pub fn largest(&self, ratio: f32) -> Rect {
        // A place and a size, where the rectangle touches three edges.
        let edges = self.edges.map(|(way, add)| {
            let needed = needed(way, vec2(ratio, 1.0) / 2.0);
            ([way[0], way[1], -needed], add)
        });
        let mut best: Vec<[f64; 3]> = Vec::new();
        for i in 0..edges.len() {
            for j in 0..i {
                for k in 0..j {
                    let [(a, da), (b, db), (c, dc)] = [edges[i], edges[j], edges[k]];
                    let factors = [cross(b, c), cross(c, a), cross(a, b)];
                    let size = dot(a, factors[0]);
                    if size.abs() < 1e-9 {
                        continue;
                    }
                    let at: [f64; 3] = std::array::from_fn(|i| {
                        -(da * factors[0][i] + db * factors[1][i] + dc * factors[2][i]) / size
                    });
                    let fits = edges.iter().all(|(way, add)| dot(*way, at) + add > -1e-3);
                    let largest = best.first().map_or(0.0, |best| best[2]);
                    if fits && at[2] > largest * (1.0 - 1e-6) {
                        if at[2] > largest * (1.0 + 1e-6) {
                            best.clear();
                        }
                        best.push(at);
                    }
                }
            }
        }
        // It may be possible to move it without making it smaller. Then, use the middle.
        let count = best.len().max(1) as f64;
        let [x, y, height] =
            [0, 1, 2].map(|i| (best.iter().map(|at| at[i]).sum::<f64>() / count) as f32);
        Rect::from_center_size(pos2(x, y), vec2(height * ratio, height))
    }

    /// The box around the whole area.
    pub fn outer(&self) -> Rect {
        let corners = crossings(&self.edges).filter(|at| is_inside(&self.edges, *at));
        let corners: Vec<Pos2> = corners.map(|[x, y]| pos2(x as f32, y as f32)).collect();
        Rect::from_points(&corners)
    }
}

/// How far the middle of a rectangle has to be from an edge, for half of its size.
fn needed(way: [f64; 2], half: Vec2) -> f64 {
    way[0].abs() * f64::from(half.x) + way[1].abs() * f64::from(half.y)
}

fn is_inside(edges: &[([f64; 2], f64)], at: [f64; 2]) -> bool {
    let mut distances = (edges.iter()).map(|(way, add)| way[0] * at[0] + way[1] * at[1] + add);
    distances.all(|distance| distance > -1e-3)
}

/// Where any two edges meet.
fn crossings(edges: &[([f64; 2], f64); 8]) -> impl Iterator<Item = [f64; 2]> {
    (0..edges.len()).flat_map(move |i| {
        (0..i).filter_map(move |j| {
            let [([a, b], c), ([d, e], f)] = [edges[i], edges[j]];
            let size = a * e - b * d;
            (size.abs() > 1e-9).then(|| [(b * f - c * e) / size, (c * d - a * f) / size])
        })
    })
}

/// A guide in pixels.
#[derive(Clone, Copy)]
pub struct Line {
    pub ends: [[f64; 2]; 2],
    pub upright: bool,
}

impl Line {
    pub fn new(guide: &Guide, photo: Vec2) -> Self {
        let size = [photo.x, photo.y].map(f64::from);
        Self {
            ends: (guide.ends).map(|end| [0, 1].map(|i| (end[i] - 0.5) * size[i])),
            upright: guide.upright,
        }
    }

    pub fn length(&self) -> f64 {
        let [a, b] = self.ends;
        (b[0] - a[0]).hypot(b[1] - a[1])
    }

    /// The direction at a right angle to both ends, as seen from the camera.
    pub fn normal(&self, focal: f64) -> [f64; 3] {
        let [a, b] = self.ends.map(|[x, y]| [x / focal, y / focal, 1.0]);
        normalized(cross(a, b))
    }
}

/// How the camera has to be turned.
#[derive(Clone, Copy, Debug)]
pub struct View {
    /// Straighten, vertical and horizontal, in degrees.
    pub angles: [f64; 3],
    /// In pixels.
    pub focal: f64,
}

impl View {
    pub fn new(angles: [f64; 3], focal: f64) -> Self {
        Self { angles, focal }
    }

    /// Changes in degrees, and in percent for the focal length.
    fn changed(&self, change: [f64; 4]) -> Self {
        Self {
            angles: std::array::from_fn(|i| self.angles[i] + change[i]),
            focal: self.focal * (change[3] / 100.0).clamp(-1.0, 1.0).exp(),
        }
    }

    /// How far each line is from being upright or level.
    fn errors(&self, lines: &[Line]) -> Vec<f64> {
        let rotation = rotation(self.angles);
        let longest = lines.iter().map(Line::length).fold(1e-9, f64::max);
        let error = |line: &Line| {
            let axis = rotation[usize::from(line.upright)];
            // Long lines are more exact.
            dot(axis, line.normal(self.focal)) * line.length() / longest
        };
        lines.iter().map(error).collect()
    }
}

/// Finds the view in which all lines are upright or level, or as close to that as possible. Only
/// the `free` ones of its values are changed: the angles and the focal length. `None` if the
/// camera would have to be turned too much.
pub fn solve(lines: &[Line], start: View, free: [bool; 4]) -> Option<View> {
    const STEP: f64 = 1e-4;
    let sum = |errors: &[f64]| errors.iter().map(|error| error * error).sum::<f64>();
    let mut view = start;
    let mut errors = view.errors(lines);
    let mut damping = 1e-3;
    // The method of Levenberg and Marquardt.
    for _ in 0..60 {
        let slopes: [Vec<f64>; 4] = std::array::from_fn(|i| {
            if !free[i] {
                return vec![0.0; errors.len()];
            }
            let mut change = [0.0; 4];
            change[i] = STEP;
            let moved = view.changed(change).errors(lines);
            let slopes = moved.iter().zip(&errors).map(|(a, b)| (a - b) / STEP);
            slopes.collect()
        });
        let sums = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
        let mut system = [[0.0; 5]; 4];
        for i in 0..4 {
            for j in 0..4 {
                system[i][j] = sums(&slopes[i], &slopes[j]);
            }
            system[i][i] += system[i][i] * damping + 1e-14;
            system[i][4] = -sums(&slopes[i], &errors);
        }
        let change = solve_system(system);
        let next = view.changed(change);
        let next_errors = next.errors(lines);
        if sum(&next_errors) <= sum(&errors) {
            (view, errors) = (next, next_errors);
            damping = (damping * 0.2).max(1e-9);
            if change.iter().all(|change| change.abs() < 1e-7) {
                break;
            }
        } else {
            damping = (damping * 5.0).min(1e9);
        }
    }
    let limits = [crate::crop::MAX_ANGLE, MAX_TILT, MAX_TILT];
    let is_possible = |i: usize| view.angles[i].abs() <= limits[i];
    ((0..3).all(is_possible) && view.focal.is_finite()).then_some(view)
}

/// Four equations; the last column is the right side.
fn solve_system(mut rows: [[f64; 5]; 4]) -> [f64; 4] {
    for i in 0..4 {
        let best = (i..4).max_by(|a, b| rows[*a][i].abs().total_cmp(&rows[*b][i].abs()));
        rows.swap(i, best.unwrap_or(i));
        let pivot = rows[i];
        if pivot[i].abs() < 1e-300 {
            continue;
        }
        for (j, row) in rows.iter_mut().enumerate() {
            if j != i {
                let factor = row[i] / pivot[i];
                for k in i..5 {
                    row[k] -= factor * pivot[k];
                }
            }
        }
    }
    std::array::from_fn(|i| match rows[i][i].abs() < 1e-300 {
        true => 0.0,
        false => rows[i][4] / rows[i][i],
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: Vec2 = vec2(6000.0, 4000.0);
    const LONG: f64 = 6000.0;

    /// The photo of a camera that would have to be turned by `angles`, of a wall with this line.
    fn guide(angles: [f64; 3], focal: f64, wall: [[f64; 2]; 2], photo: Vec2) -> Guide {
        let turned = rotation(angles);
        let back: Matrix = std::array::from_fn(|i| std::array::from_fn(|j| turned[j][i]));
        let size = [photo.x, photo.y].map(f64::from);
        let long = size[0].max(size[1]);
        let ends = wall.map(|[x, y]| {
            let [x, y, depth] = apply(&back, [x, y, 1.0]);
            [
                x / depth * focal * long / size[0] + 0.5,
                y / depth * focal * long / size[1] + 0.5,
            ]
        });
        let upright = wall[0][0] == wall[1][0];
        Guide { ends, upright }
    }

    const LEFT: [[f64; 2]; 2] = [[-0.3, -0.3], [-0.3, 0.2]];
    const RIGHT: [[f64; 2]; 2] = [[0.4, 0.2], [0.4, -0.1]];
    const TOP: [[f64; 2]; 2] = [[-0.3, -0.3], [0.2, -0.3]];
    const BOTTOM: [[f64; 2]; 2] = [[-0.2, 0.25], [0.4, 0.25]];

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 0.01
    }

    #[test]
    fn guides_tell_how_the_camera_was_held() {
        for angles in [
            [0.0, 0.0, 0.0],
            [3.0, 20.0, 0.0],
            [-8.0, -25.0, 30.0],
            [5.0, 12.0, -20.0],
        ] {
            let lines = |walls: &[[[f64; 2]; 2]], focal: f64| {
                let mut perspective = Perspective {
                    focal,
                    ..Perspective::NONE
                };
                perspective.set_guides(walls.iter().map(|w| guide(angles, 0.9, *w, PHOTO)));
                perspective
            };
            let mut exact = lines(&[LEFT, RIGHT, TOP], 0.9);
            let straighten = exact.follow_guides(PHOTO, true).unwrap();
            let found = [straighten, exact.vertical, exact.horizontal];
            assert!((0..3).all(|i| close(found[i], angles[i])), "{found:?}");

            // Upright lines alone say nothing about the other direction.
            let mut upright = lines(&[LEFT, RIGHT], 0.9);
            upright.follow_guides(PHOTO, true).unwrap();
            assert_eq!(upright.horizontal, 0.0);
            assert!(close(upright.vertical, angles[1]));

            // One of each only turns the photo.
            let mut turned = lines(&[LEFT, TOP], 0.9);
            turned.follow_guides(PHOTO, true).unwrap();
            assert_eq!([turned.vertical, turned.horizontal], [0.0; 2]);

            // Without the focal length, two of each are needed.
            if angles[2] != 0.0 {
                let mut unknown = lines(&[LEFT, RIGHT, TOP, BOTTOM], ASSUMED_FOCAL);
                unknown.follow_guides(PHOTO, false).unwrap();
                assert!((unknown.focal - 0.9).abs() < 0.001, "{unknown:?}");
                assert!(close(unknown.horizontal, angles[2]));
            }
        }
    }

    #[test]
    fn corrected_walls_are_rectangles_with_the_right_shape() {
        let angles = [4.0, 18.0, -15.0];
        let perspective = Perspective {
            vertical: angles[1],
            horizontal: angles[2],
            focal: 0.8,
            ..Perspective::NONE
        };
        let warp = Warp::new(PHOTO, angles[0], &perspective);
        let shown = |wall| {
            let line = Line::new(&guide(angles, 0.8, wall, PHOTO), PHOTO);
            line.ends.map(|end| warp.to_frame(end))
        };
        let [top, bottom] = shown([[-0.2, -0.1], [-0.2, 0.3]]);
        let [left, right] = shown([[-0.2, 0.3], [0.2, 0.3]]);
        assert!((top[0] - bottom[0]).abs() < 1e-6 && (left[1] - right[1]).abs() < 1e-6);
        assert!((right[0] - left[0] - (bottom[1] - top[1])).abs() < 1e-6);
        // And back. The middle stays.
        let again = warp.to_photo(warp.to_frame([700.0, -900.0]));
        assert!((again[0] - 700.0).abs() < 1e-6 && (again[1] + 900.0).abs() < 1e-6);
        assert!(warp.to_frame([0.0; 2]).iter().all(|v| v.abs() < 1e-6));
    }

    #[test]
    fn largest_frame_touches_the_edges() {
        for (angle, vertical, horizontal) in [
            (0.0, 0.0, 0.0),
            (10.0, 0.0, 0.0),
            (0.0, 25.0, 0.0),
            (-5.0, 45.0, -45.0),
        ] {
            let perspective = Perspective {
                vertical,
                horizontal,
                focal: 0.5,
                ..Perspective::NONE
            };
            let warp = Warp::new(PHOTO, angle, &perspective);
            let bounds = Bounds::new(PHOTO, &warp);
            for ratio in [0.5, 1.0, 1.5, 3.0] {
                let rect = bounds.largest(ratio);
                assert!((rect.aspect_ratio() - ratio).abs() < 0.01, "{rect:?}");
                assert!(rect.height() > 300.0 && bounds.fits(rect), "{rect:?}");
                assert!(!bounds.fits(rect.expand(2.0)));
                for corner in [rect.left_top(), rect.right_bottom()] {
                    let at = warp.to_photo([corner.x, corner.y].map(f64::from));
                    assert!(at[0].abs() < LONG / 2.0 + 0.1 && at[1].abs() < 2000.1);
                }
                if [angle, vertical, horizontal] == [0.0; 3] {
                    assert!(rect.center().to_vec2().length() < 0.01, "{rect:?}");
                }
            }
        }
    }
}
