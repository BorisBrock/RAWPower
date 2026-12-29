//! Finds the edges of buildings in a photo, for correcting its perspective automatically.
//!
//! Straight edges are collected by joining neighbouring pixels with a similar slope, like the
//! "Line Segment Detector" of Grompone von Gioi and others does it. Those that are upright in
//! reality all point to the same place, which tells how the camera was held. If this is not
//! clear, nothing is found, as a wrong correction is worse than none.

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
    time::Duration,
};

use eframe::egui::{Context, Vec2, vec2};

use crate::{
    gpu::{GpuPhoto, Readback, Renderer},
    perspective::{Guide, Line, View, apply, cross, normalized, rotation, solve},
    tools::{DISTORTION_OFF, UNEDITED, Values},
};

/// While the GPU is still busy, look again after this time.
const POLL: Duration = Duration::from_millis(8);
/// Long edge of the copy that is searched.
const SIZE: u32 = 1152;
/// Change of brightness from one pixel to the next, from 0 to 1.
const WEAKEST: f32 = 0.012;
/// Pixels of an edge may differ this much in their direction, in degrees. The second one is for
/// another try.
const TOLERANCES: [f32; 2] = [22.5, 11.0];
/// Shortest edge, as part of the long edge of the photo.
const SHORTEST: f64 = 0.04;
/// How far the pixels of a straight edge are from it on average.
const THICKEST: f64 = 1.4;
/// How far lines may be from upright or level in the photo.
const MAX_SLOPE: f64 = 40.0;
/// Lines that point past the common place by more than this do not belong to it, in degrees.
const REACH: f64 = 1.0;
/// Larger corrections are unlikely: straighten and vertical, and horizontal.
const LIKELY: [f64; 2] = [15.0, 32.0];
const LIKELY_HORIZONTAL: f64 = 18.0;
/// Only this many of the longest lines are used for guessing.
const GUESSES: usize = 60;

/// Searches on a thread of its own.
pub struct LineFinder {
    renderer: Renderer,
    photo: PathBuf,
    pending: Option<Pending>,
}

enum Pending {
    Copy {
        readback: Readback,
        ready: mpsc::Receiver<bool>,
        size: [u32; 2],
        photo: Vec2,
        /// As part of the long edge.
        focal: f64,
    },
    Search(mpsc::Receiver<Vec<Guide>>),
}

impl LineFinder {
    pub fn new(renderer: Renderer) -> Self {
        Self {
            renderer,
            photo: PathBuf::new(),
            pending: None,
        }
    }

    pub fn start(&mut self, path: &Path, photo: &GpuPhoto, focal: f64, edits: &Values) {
        let shown = photo.size();
        let (readback, ready, size) = copy(&self.renderer, photo, edits);
        self.photo = path.to_owned();
        self.pending = Some(Pending::Copy {
            readback,
            ready,
            size,
            photo: shown,
            focal,
        });
    }

    /// The photo and its lines, once they have been found. There are none if it is not clear.
    pub fn result(&mut self, ctx: &Context) -> Option<(PathBuf, Vec<Guide>)> {
        match self.pending.take()? {
            Pending::Copy {
                readback,
                ready,
                size,
                photo,
                focal,
            } => {
                self.renderer.poll();
                match ready.try_recv() {
                    Ok(true) => {
                        let pixels = readback.pixels();
                        let (sender, receiver) = mpsc::channel();
                        let ctx = ctx.clone();
                        thread::spawn(move || {
                            let image = Image::new(&pixels, size.map(|v| v as usize));
                            let _ = sender.send(find(&image, photo, focal));
                            ctx.request_repaint();
                        });
                        self.pending = Some(Pending::Search(receiver));
                    }
                    Err(mpsc::TryRecvError::Empty) => {
                        ctx.request_repaint_after(POLL);
                        self.pending = Some(Pending::Copy {
                            readback,
                            ready,
                            size,
                            photo,
                            focal,
                        });
                    }
                    _ => return Some((self.photo.clone(), Vec::new())),
                }
                None
            }
            Pending::Search(receiver) => match receiver.try_recv() {
                Err(mpsc::TryRecvError::Empty) => {
                    self.pending = Some(Pending::Search(receiver));
                    None
                }
                result => Some((self.photo.clone(), result.unwrap_or_default())),
            },
        }
    }
}

/// A small copy without edits, and its size.
fn copy(
    renderer: &Renderer,
    photo: &GpuPhoto,
    edits: &Values,
) -> (Readback, mpsc::Receiver<bool>, [u32; 2]) {
    let mut values = UNEDITED;
    values[DISTORTION_OFF] = edits[DISTORTION_OFF];
    // The rows of the copy have no gaps if the width is a multiple of 64.
    let shown = photo.size();
    let scale = SIZE as f32 / shown.max_elem();
    let size = [
        ((shown.x * scale / 64.0).round() as u32).max(1) * 64,
        ((shown.y * scale).round() as u32).max(1),
    ];
    let (readback, ready) = renderer.copy(photo, &values.into(), size);
    (readback, ready, size)
}

/// Finds the lines at once. Not for the thread of the user interface.
pub fn find_now(renderer: &Renderer, photo: &GpuPhoto, focal: f64, edits: &Values) -> Vec<Guide> {
    let (readback, done, size) = copy(renderer, photo, edits);
    if !renderer.wait(&done) {
        return Vec::new();
    }
    let image = Image::new(&readback.pixels(), size.map(|v| v as usize));
    find(&image, photo.size(), focal)
}

/// Brightness from 0 to 1.
struct Image {
    width: usize,
    height: usize,
    pixels: Vec<f32>,
}

impl Image {
    /// From red, green, blue and alpha as bytes. Slightly blurred, against noise.
    fn new(bytes: &[u8], [width, height]: [usize; 2]) -> Self {
        let brightness = |p: &[u8]| {
            (0.3 * f32::from(p[0]) + 0.59 * f32::from(p[1]) + 0.11 * f32::from(p[2])) / 255.0
        };
        let mut pixels: Vec<f32> = bytes.chunks_exact(4).map(brightness).collect();
        for step in [1, width] {
            let old = pixels.clone();
            for (i, pixel) in pixels.iter_mut().enumerate().skip(step) {
                if let Some(next) = old.get(i + step) {
                    *pixel = (old[i - step] + 2.0 * old[i] + next) / 4.0;
                }
            }
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// All straight edges, the longest first, in pixels of a photo of this size.
    fn edges(&self, photo: Vec2) -> Vec<Line> {
        let (width, height) = (self.width, self.height);
        let mut slopes = vec![[0.0_f32; 2]; self.pixels.len()];
        let mut starts = Vec::new();
        for y in 2..height.saturating_sub(2) {
            for x in 2..width - 2 {
                let i = y * width + x;
                let at = |i: usize| self.pixels[i];
                let slope = [
                    (at(i + 1) - at(i - 1)) / 2.0,
                    (at(i + width) - at(i - width)) / 2.0,
                ];
                let strength = slope[0].hypot(slope[1]);
                if strength > WEAKEST {
                    slopes[i] = slope;
                    starts.push((strength, i));
                }
            }
        }
        starts.sort_unstable_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));

        // Pixels that already belong to an edge.
        let mut used = vec![false; self.pixels.len()];
        let shortest = SHORTEST * width.max(height) as f64;
        let scale = [
            f64::from(photo.x) / width as f64,
            f64::from(photo.y) / height as f64,
        ];
        let middle = [f64::from(photo.x) / 2.0, f64::from(photo.y) / 2.0];
        let mut lines = Vec::new();
        for &(_, start) in &starts {
            if used[start] {
                continue;
            }
            for tolerance in TOLERANCES {
                let region = self.grow(start, tolerance, &slopes, &mut used);
                // Even the thinnest edge has more than one pixel for each step.
                if (region.len() as f64) < shortest {
                    break;
                }
                if let Some(ends) = self.straight(&region, &slopes, shortest) {
                    let ends = ends.map(|end| [0, 1].map(|i| end[i] * scale[i] - middle[i]));
                    lines.push(Line {
                        ends,
                        upright: false,
                    });
                    break;
                }
                if tolerance != TOLERANCES[TOLERANCES.len() - 1] {
                    for i in region {
                        used[i] = false;
                    }
                }
            }
        }
        lines.sort_by(|a, b| b.length().total_cmp(&a.length()));
        lines
    }

    /// Joins all neighbours with a similar slope, and marks them as used.
    fn grow(
        &self,
        start: usize,
        tolerance: f32,
        slopes: &[[f32; 2]],
        used: &mut [bool],
    ) -> Vec<usize> {
        let least = tolerance.to_radians().cos();
        let unit = |i: usize| vec2(slopes[i][0], slopes[i][1]).normalized();
        let mut sum = unit(start);
        let mut region = vec![start];
        used[start] = true;
        let mut next = 0;
        while let Some(&i) = region.get(next) {
            next += 1;
            for row in [i - self.width, i, i + self.width] {
                for near in row - 1..=row + 1 {
                    if used[near] || slopes[near] == [0.0; 2] {
                        continue;
                    }
                    let own = unit(near);
                    if own.dot(sum.normalized()) > least {
                        used[near] = true;
                        sum += own;
                        region.push(near);
                    }
                }
            }
        }
        region
    }

    /// Both ends, if the pixels are a straight line.
    fn straight(
        &self,
        region: &[usize],
        slopes: &[[f32; 2]],
        shortest: f64,
    ) -> Option<[[f64; 2]; 2]> {
        // The middles of the pixels, and how strong the edge is there.
        let points = || {
            region.iter().map(|&i| {
                let at = [i % self.width, i / self.width].map(|v| v as f64 + 0.5);
                (at, f64::from(slopes[i][0].hypot(slopes[i][1])))
            })
        };
        let all: f64 = points().map(|(_, weight)| weight).sum();
        let average = |value: &dyn Fn([f64; 2]) -> f64| {
            points().map(|(at, weight)| value(at) * weight).sum::<f64>() / all
        };
        let middle = [average(&|at| at[0]), average(&|at| at[1])];
        let xx = average(&|at| (at[0] - middle[0]).powi(2));
        let yy = average(&|at| (at[1] - middle[1]).powi(2));
        let xy = average(&|at| (at[0] - middle[0]) * (at[1] - middle[1]));
        let angle = 0.5 * (2.0 * xy).atan2(xx - yy);
        let (sin, cos) = angle.sin_cos();
        let across = xx * sin * sin + yy * cos * cos - 2.0 * xy * sin * cos;
        let along = points().map(|(at, _)| (at[0] - middle[0]) * cos + (at[1] - middle[1]) * sin);
        let (from, to) = along.fold((0.0, 0.0), |(from, to): (f64, f64), at| {
            (from.min(at), to.max(at))
        });
        let is_straight = across.max(0.0).sqrt() < THICKEST && to - from > shortest;
        is_straight.then(|| [from, to].map(|at| [middle[0] + at * cos, middle[1] + at * sin]))
    }
}

/// In degrees, between a line and the direction from its middle to the place where all lines
/// with the direction `way` meet.
fn deviation(line: &Line, way: [f64; 3], focal: f64) -> f64 {
    let [a, b] = line.ends;
    let own = [b[0] - a[0], b[1] - a[1]];
    let wanted = towards(line, way, focal);
    let (cross, dot) = (
        own[0] * wanted[1] - own[1] * wanted[0],
        own[0] * wanted[0] + own[1] * wanted[1],
    );
    cross.abs().atan2(dot.abs()).to_degrees()
}

fn towards(line: &Line, way: [f64; 3], focal: f64) -> [f64; 2] {
    let [a, b] = line.ends;
    [0, 1].map(|i| way[i] - (a[i] + b[i]) / 2.0 / focal * way[2])
}

/// How much of a line belongs to those with this direction.
fn score(line: &Line, way: [f64; 3], focal: f64) -> f64 {
    let part = deviation(line, way, focal) / REACH;
    line.length() * (1.0 - part * part).max(0.0)
}

/// Turns a line around its middle, so that it fits exactly.
fn fitted(line: &Line, way: [f64; 3], focal: f64) -> Line {
    let [x, y] = towards(line, way, focal);
    let scale = line.length() / 2.0 / x.hypot(y).max(1e-12);
    let [a, b] = line.ends;
    let middle = [(a[0] + b[0]) / 2.0, (a[1] + b[1]) / 2.0];
    Line {
        ends: [-scale, scale].map(|s| [middle[0] + x * s, middle[1] + y * s]),
        ..*line
    }
}

/// The direction in the photo of what is upright or level once the camera is turned.
fn direction(angles: [f64; 3], upright: bool) -> [f64; 3] {
    rotation(angles)[usize::from(upright)]
}

fn total(lines: &[Line]) -> f64 {
    lines.iter().map(Line::length).sum()
}

/// The best guides for a photo of this size; none if it is not clear. `focal` is a part of the
/// long edge.
fn find(image: &Image, photo: Vec2, focal: f64) -> Vec<Guide> {
    let focal = focal * f64::from(photo.max_elem());
    let lines = image.edges(photo);
    let found: Vec<Line> = match upright(&lines, photo, focal) {
        Some((view, mut uprights)) => {
            let (view, level) = match level(&lines, &uprights, view, photo) {
                Some((view, line)) => (view, Some(line)),
                None => (view, None),
            };
            uprights = pair(&uprights);
            let guides = uprights.into_iter().chain(level);
            let fit = |line: Line| fitted(&line, direction(view.angles, line.upright), focal);
            guides.map(fit).collect()
        }
        None => horizon(&lines, photo, focal).into_iter().collect(),
    };
    let size = [photo.x, photo.y].map(f64::from);
    let guide = |line: Line| Guide {
        ends: line.ends.map(|end| [0, 1].map(|i| end[i] / size[i] + 0.5)),
        upright: line.upright,
    };
    found.into_iter().map(guide).collect()
}

/// Straighten and vertical, and the lines that are upright.
fn upright(lines: &[Line], photo: Vec2, focal: f64) -> Option<(View, Vec<Line>)> {
    let is_steep = |line: &&Line| {
        let [a, b] = line.ends;
        let slope = (b[0] - a[0]).abs().atan2((b[1] - a[1]).abs());
        slope.to_degrees() < MAX_SLOPE
    };
    let steep: Vec<Line> = (lines.iter().filter(is_steep))
        .map(|line| Line {
            upright: true,
            ..*line
        })
        .collect();
    // Any two lines may be the right ones.
    let normals: Vec<_> = (steep.iter().take(GUESSES))
        .map(|line| line.normal(focal))
        .collect();
    let mut best = (0.0, [0.0; 3]);
    let mut attempt = |way: [f64; 3]| {
        // All of them are the same direction.
        let way = if way[1] < 0.0 { way.map(|v| -v) } else { way };
        let turn = way[0].atan2(way[1]).to_degrees();
        let tilt = -way[2].atan2(way[0].hypot(way[1])).to_degrees();
        if turn.abs() > LIKELY[0] || tilt.abs() > LIKELY[1] {
            return;
        }
        // If in doubt, the smaller correction.
        let doubt = 1.0 - 0.2 * (tilt / LIKELY[1]).powi(2) - 0.2 * (turn / LIKELY[0]).powi(2);
        let sum: f64 = steep.iter().map(|line| score(line, way, focal)).sum();
        if sum * doubt > best.0 {
            best = (sum * doubt, way);
        }
    };
    attempt([0.0, 1.0, 0.0]);
    for i in 0..normals.len() {
        for j in 0..i {
            attempt(normalized(cross(normals[i], normals[j])));
        }
    }
    let way = best.1;
    let fits = |line: &&Line| deviation(line, way, focal) < REACH;
    let uprights: Vec<Line> = steep.iter().filter(fits).copied().collect();

    let middles = uprights
        .iter()
        .map(|line| (line.ends[0][0] + line.ends[1][0]) / 2.0);
    let (left, right) = middles.fold((f64::MAX, f64::MIN), |(left, right), x| {
        (left.min(x), right.max(x))
    });
    let is_clear = uprights.len() >= 3
        && right - left > 0.15 * f64::from(photo.x)
        && total(&uprights) > 0.6 * f64::from(photo.y)
        && total(&uprights) > 0.4 * total(&steep);
    if !is_clear {
        return None;
    }
    let start = View::new([0.0; 3], focal);
    let view = solve(&uprights, start, [true, true, false, false])?;
    let is_likely = view.angles[0].abs() <= LIKELY[0] && view.angles[1].abs() <= LIKELY[1];
    is_likely.then_some((view, uprights))
}

/// The two lines that are long and far apart.
fn pair(lines: &[Line]) -> Vec<Line> {
    let middle = |line: &Line| (line.ends[0][0] + line.ends[1][0]) / 2.0;
    let mut best = (0.0, Vec::new());
    for (i, a) in lines.iter().enumerate() {
        for b in &lines[..i] {
            let quality = (middle(a) - middle(b)).abs() * (a.length() * b.length()).sqrt();
            if quality > best.0 {
                best = (quality, vec![*a, *b]);
            }
        }
    }
    best.1
}

/// Adds the horizontal angle and a level line, if a wall was seen a little from the side. Walls
/// along a street are left alone.
fn level(lines: &[Line], uprights: &[Line], view: View, photo: Vec2) -> Option<(View, Line)> {
    let focal = view.focal;
    let turned = |horizontal: f64| {
        let [straighten, vertical, _] = view.angles;
        [straighten, vertical, horizontal]
    };
    let forward = rotation(view.angles);
    let is_shallow = |line: &&Line| {
        let [a, b] = line.ends.map(|[x, y]| {
            let [x, y, depth] = apply(&forward, [x / focal, y / focal, 1.0]);
            [x / depth, y / depth]
        });
        let slope = (b[1] - a[1]).abs().atan2((b[0] - a[0]).abs());
        slope.to_degrees() < MAX_SLOPE
    };
    let shallow: Vec<Line> = lines.iter().filter(is_shallow).copied().collect();
    let sum = |horizontal: f64| {
        let way = direction(turned(horizontal), false);
        (shallow.iter().map(|line| score(line, way, focal))).sum::<f64>()
    };
    // In steps of a quarter of a degree.
    let best = (-180..=180)
        .map(|step| f64::from(step) / 4.0)
        .map(|horizontal| (sum(horizontal), horizontal))
        .max_by(|a, b| a.0.total_cmp(&b.0))?;
    let way = direction(turned(best.1), false);
    let fits = |line: &&Line| deviation(line, way, focal) < REACH;
    let levels: Vec<Line> = shallow.iter().filter(fits).copied().collect();
    let is_clear = levels.len() >= 3
        && best.1.abs() <= LIKELY_HORIZONTAL
        && total(&levels) > 0.6 * f64::from(photo.x)
        && total(&levels) > 0.5 * total(&shallow)
        && sum(0.0) < 0.8 * best.0;
    if !is_clear {
        return None;
    }
    let all: Vec<Line> = uprights.iter().chain(&levels).copied().collect();
    let start = View::new(turned(best.1), focal);
    let view = solve(&all, start, [true, true, true, false])?;
    // Those at the height of the camera are always level, so they tell nothing.
    let forward = rotation(view.angles);
    let quality = |line: &Line| line.length() * apply(&forward, line.normal(focal))[2].abs();
    let line = (levels.iter()).max_by(|a, b| quality(a).total_cmp(&quality(b)))?;
    Some((view, *line))
}

/// Without buildings, a long level line, such as the sea.
fn horizon(lines: &[Line], photo: Vec2, focal: f64) -> Option<Line> {
    let slope = |line: &Line| {
        let [a, b] = line.ends;
        let slope = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees();
        slope - (slope / 180.0).round() * 180.0
    };
    let is_shallow = |line: &&Line| slope(line).abs() < LIKELY[0];
    let shallow: Vec<Line> = lines.iter().filter(is_shallow).copied().collect();
    // The longest one.
    let line = shallow.first()?;
    let way = direction([-slope(line), 0.0, 0.0], false);
    let others = shallow.iter().map(|line| score(line, way, focal));
    let is_clear =
        line.length() > 0.4 * f64::from(photo.x) && others.sum::<f64>() > 0.6 * total(&shallow);
    is_clear.then_some(*line)
}

#[cfg(test)]
mod tests {
    use rayon::prelude::*;

    use super::*;
    use crate::perspective::Perspective;

    const PHOTO: Vec2 = vec2(6000.0, 4000.0);
    const WIDTH: usize = 1152;
    const HEIGHT: usize = 768;

    /// The photo of a wall with windows, by a camera that has to be turned by these angles.
    fn house(angles: [f64; 3], focal: f64) -> Image {
        let forward = rotation(angles);
        let long = WIDTH as f64;
        let mut bytes = Vec::new();
        let mut state = 1_u32;
        for y in 0..HEIGHT {
            for x in 0..WIDTH {
                // Four samples for smooth edges.
                let mut sum = 0.0;
                for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let ray = [
                        (x as f64 + dx - WIDTH as f64 / 2.0) / long / focal,
                        (y as f64 + dy - HEIGHT as f64 / 2.0) / long / focal,
                        1.0,
                    ];
                    let [x, y, depth] = apply(&forward, ray);
                    let place = [x / depth / 0.2, y / depth / 0.25].map(|v| v - v.floor());
                    let is_window = place.iter().all(|v| (0.3..0.7).contains(v));
                    sum += if is_window { 60.0 } else { 180.0 };
                }
                // Some noise.
                state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let value = (sum / 4.0) as u8 + (state >> 24) as u8 / 20;
                bytes.extend([value, value, value, 255]);
            }
        }
        Image::new(&bytes, [WIDTH, HEIGHT])
    }

    #[test]
    fn houses_are_straightened() {
        for angles in [
            [0.0, 0.0, 0.0],
            [2.0, 15.0, 0.0],
            [-3.0, 22.0, 0.0],
            [1.0, 10.0, 8.0],
            [0.0, -12.0, -12.0],
        ] {
            let guides = find(&house(angles, 0.8), PHOTO, 0.8);
            let mut perspective = Perspective {
                focal: 0.8,
                ..Perspective::NONE
            };
            perspective.set_guides(guides);
            let straighten = perspective.follow_guides(PHOTO, true).unwrap();
            let found = [straighten, perspective.vertical, perspective.horizontal];
            let is_close = |i: usize| (found[i] - angles[i]).abs() < 0.3;
            assert!((0..3).all(is_close), "{angles:?} {found:?}");
        }
    }

    #[test]
    fn walls_along_a_street_only_become_upright() {
        let guides = find(&house([0.0, 10.0, 35.0], 0.8), PHOTO, 0.8);
        assert_eq!(guides.len(), 2);
        assert!(guides.iter().all(|guide| guide.upright));
    }

    #[test]
    fn horizon_becomes_level_and_chaos_stays() {
        let image = |value: &dyn Fn(f64, f64) -> f64| {
            let pixels = (0..WIDTH * HEIGHT)
                .map(|i| value((i % WIDTH) as f64, (i / WIDTH) as f64) as f32)
                .collect();
            Image {
                width: WIDTH,
                height: HEIGHT,
                pixels,
            }
        };
        // Falls by 5 %.
        let sea = image(&|x, y| ((y - 300.0 - 0.05 * x) / 3.0).clamp(-0.5, 0.5) * 0.5 + 0.5);
        let guides = find(&sea, PHOTO, 0.8);
        assert_eq!(guides.len(), 1);
        let mut perspective = Perspective::NONE;
        perspective.set_guides(guides);
        let straighten = perspective.follow_guides(PHOTO, true).unwrap();
        assert!((straighten + 2.86).abs() < 0.1, "{straighten}");

        let hills = image(&|x, y| ((x / 31.0).sin() * (y / 23.0).cos() + 1.0) / 2.0);
        assert_eq!(find(&hills, PHOTO, 0.8), []);
        let noise = image(&|x, y| {
            ((x * 12.9898 + y * 78.233).sin() * 43758.5453)
                .fract()
                .abs()
        });
        assert_eq!(find(&noise, PHOTO, 0.8), []);
        // Branches in all directions.
        let mut state = 1_u32;
        let mut random = || {
            state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            f64::from(state >> 8) / f64::from(1_u32 << 24)
        };
        let branches: Vec<[f64; 4]> = (0..60)
            .map(|_| {
                let angle = random() * std::f64::consts::PI;
                [
                    random() * 1152.0,
                    random() * 768.0,
                    angle.cos(),
                    angle.sin(),
                ]
            })
            .collect();
        let tree = image(&|x, y| {
            let is_on = branches.iter().any(|[bx, by, cos, sin]| {
                let (x, y) = (x - bx, y - by);
                (x * cos + y * sin).abs() < 80.0 && (y * cos - x * sin).abs() < 2.0
            });
            if is_on { 0.2 } else { 0.8 }
        });
        assert_eq!(find(&tree, PHOTO, 0.8), []);
    }

    /// Corrects photos in `RAW_FOLDER`, and writes each one before and after that to `target`.
    /// `SKIP` is how many to leave out after each.
    #[test]
    #[ignore]
    fn try_real_photos() {
        let Some(folder) = std::env::var_os("RAW_FOLDER") else {
            return;
        };
        let skip = std::env::var("SKIP").map_or(0, |skip| skip.parse().unwrap());
        let files = std::fs::read_dir(folder).unwrap().flatten();
        let mut files: Vec<_> = files.map(|file| file.path()).collect();
        files.sort();
        let files: Vec<_> = files.iter().step_by(skip + 1).collect();
        files.into_par_iter().for_each(|path| {
            let Some(large) = crate::preview::large(path) else {
                return;
            };
            let size = [large.image.width(), large.image.height()];
            let scale = f64::from(SIZE) / f64::from(size[0].max(size[1]));
            let size = size.map(|v| (f64::from(v) * scale) as u32);
            let small = image::imageops::thumbnail(&large.image, size[0], size[1]);
            let photo = vec2(size[0] as f32, size[1] as f32);
            let film = crate::info::read(path).focal.unwrap_or(28.0);
            let mut perspective = Perspective {
                focal: film / 43.27 * f64::from(photo.length() / photo.max_elem()),
                ..Perspective::NONE
            };
            let start = std::time::Instant::now();
            let image = Image::new(small.as_raw(), size.map(|v| v as usize));
            let guides = find(&image, photo, perspective.focal);
            let time = start.elapsed().as_millis();
            let count = guides.len();
            perspective.set_guides(guides);
            let name = path.file_stem().unwrap().to_string_lossy();
            if count == 0 {
                println!("{name}: nothing, {time} ms");
                return;
            }
            let angle = perspective.follow_guides(photo, true).unwrap();
            let [vertical, horizontal] = perspective.tilt();
            println!("{name}: {angle:.1} {vertical:.1} {horizontal:.1}, {film:.0} mm, {time} ms");
            let warp = crate::perspective::Warp::new(photo, angle, &perspective);
            let after = image::RgbaImage::from_fn(size[0], size[1], |x, y| {
                let at = [x, y].map(f64::from);
                let place = warp.to_photo([0, 1].map(|i| at[i] - f64::from(photo[i]) / 2.0));
                let [x, y] = [0, 1].map(|i| place[i] + f64::from(photo[i]) / 2.0);
                let inside = x >= 0.0 && y >= 0.0 && x < size[0].into() && y < size[1].into();
                match inside {
                    true => *small.get_pixel(x as u32, y as u32),
                    false => image::Rgba([0, 0, 0, 255]),
                }
            });
            let mut both = image::RgbImage::new(2 * size[0] + 10, size[1]);
            for (image, left) in [(&small, 0), (&after, size[0] + 10)] {
                for (x, y, pixel) in image.enumerate_pixels() {
                    let [r, g, b, _] = pixel.0;
                    both.put_pixel(left + x, y, image::Rgb([r, g, b]));
                }
            }
            both.save(format!("target/lines-{name}.jpg")).unwrap();
        });
    }
}
