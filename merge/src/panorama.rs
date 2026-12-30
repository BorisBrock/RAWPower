//! Merges photos side by side into one with a wide view.
//!
//! Each area comes from a single photo. The seams between them go where both photos differ the
//! least, and are blended separately for each size of details (Burt and Adelson, 1983).

use std::{collections::VecDeque, f64::consts::PI};

use rayon::prelude::*;

use crate::{
    align::{Matrix, multiply},
    focus::Layer,
    lens::{Develop, View},
    stars::{Place, bend, straighten},
    turn::{Vector, transposed, turned},
};

/// Pixels per side of the areas that come from a single photo.
const CELL: usize = 8;
/// Photos are blended in so many sizes, from single pixels on.
const LEVELS: usize = 7;
/// How far photos reach into each other for that, in areas.
const MARGIN: usize = 32;
/// The parts of a panorama that are blended at once start at multiples of this, in areas, as each
/// size has half of the pixels of the last one.
const ALIGNED: usize = (1 << (LEVELS - 1)) / CELL;
/// Graphics cards often have a limit of 16,384.
const MAX_SIDE: f64 = 16_000.0;
const MAX_PIXELS: f64 = 100e6;
/// Up to these angles, a flat picture and a cylinder look natural.
const FLAT: f64 = 70.0;
const CYLINDER: f64 = 50.0;
/// Farther from the middle, a flat picture would be stretched too much.
const FLATTEST: f64 = 65.0;
/// Larger gaps between the photos are not covered by the points that are tried.
const GAP: f64 = 0.08;
/// The long edge of the copies on which seams are searched has at most this many pixels.
const COPY: usize = 1000;
/// What a seam costs per area, so that it is short where the photos are the same.
const SHORT: f32 = 0.01;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Projection {
    #[default]
    Automatic,
    /// Straight lines stay straight.
    Flat,
    /// Vertical lines stay straight.
    Cylinder,
    /// For views up to all directions.
    Sphere,
}

/// How a photo was taken.
#[derive(Clone)]
pub struct Camera {
    pub view: View,
    /// From the scene to the camera.
    pub turn: Matrix,
    /// Both are relative to half of the diagonal of the photo.
    pub focal: f64,
    pub bend: f64,
}

impl Camera {
    /// The direction of a straight place.
    fn direction(&self, place: Place) -> Vector {
        let [x, y] = straighten(place, self.bend);
        turned(&transposed(&self.turn), [x, y, self.focal])
    }

    /// The straight place where something in this direction is. May be outside of the photo.
    fn place(&self, direction: Vector) -> Option<Place> {
        let [x, y, z] = turned(&self.turn, direction);
        if z <= 0.0 {
            return None;
        }
        bend([x / z * self.focal, y / z * self.focal], self.bend)
    }

    fn sees(&self, direction: Vector) -> bool {
        let [w, h] = self.view.half();
        (self.place(direction)).is_some_and(|[x, y]| x.abs() < w && y.abs() < h)
    }

    /// Many directions that it sees, also along the edges.
    fn samples(&self) -> impl Iterator<Item = Vector> {
        const SIDE: usize = 48;
        let [w, h] = self.view.half();
        (0..=SIDE * (SIDE + 2)).map(move |i| {
            let at = |i: usize, half: f64| (2.0 * i as f64 / SIDE as f64 - 1.0) * half;
            self.direction([at(i % (SIDE + 1), w), at(i / (SIDE + 1), h)])
        })
    }
}

/// The picture that is made, on which photos are placed.
#[derive(Clone)]
pub struct Canvas {
    pub size: [usize; 2],
    /// Never automatic.
    pub projection: Projection,
    /// Pixels per unit, and the place of the upper left corner in units.
    scale: f64,
    start: Place,
    /// Turned so that the middle of the panorama is in front.
    pub cameras: Vec<Camera>,
}

fn to_plane(projection: Projection, [x, y, z]: Vector) -> Place {
    match projection {
        Projection::Flat => [x / z, y / z],
        Projection::Cylinder => [x.atan2(z), y / x.hypot(z).max(1e-9)],
        _ => [x.atan2(z), y.atan2(x.hypot(z))],
    }
}

fn from_plane(projection: Projection, [x, y]: Place) -> Vector {
    match projection {
        Projection::Flat => [x, y, 1.0],
        Projection::Cylinder => [x.sin(), y, x.cos()],
        _ => [x.sin() * y.cos(), y.sin(), x.cos() * y.cos()],
    }
}

/// From this angle to the right, and then this one down, to the front.
fn to_front(right: f64, down: f64) -> Matrix {
    let ((sin, cos), (sin_down, cos_down)) = (right.sin_cos(), down.sin_cos());
    let turn = [[cos, 0.0, -sin], [0.0, 1.0, 0.0], [sin, 0.0, cos]];
    let tilt = [
        [1.0, 0.0, 0.0],
        [0.0, cos_down, -sin_down],
        [0.0, sin_down, cos_down],
    ];
    multiply(&tilt, &turn)
}

impl Canvas {
    /// `crop` leaves out the borders, where no photo is.
    pub fn new(
        mut cameras: Vec<Camera>,
        projection: Projection,
        crop: bool,
    ) -> Result<Self, String> {
        let turn_all = |cameras: &mut [Camera], front: Matrix| {
            let back = transposed(&front);
            for camera in cameras {
                camera.turn = multiply(&camera.turn, &back);
            }
        };
        // The middle is opposite of the largest gap.
        let mut angles: Vec<f64> = (cameras.iter())
            .flat_map(|camera| camera.samples().map(|[x, _, z]| x.atan2(z)))
            .collect();
        angles.sort_by(f64::total_cmp);
        let (Some(first), Some(last)) = (angles.first(), angles.last()) else {
            return Err("There are no photos.".to_owned());
        };
        let mut gap = (first + 2.0 * PI - last, *last);
        for pair in angles.windows(2) {
            if pair[1] - pair[0] > gap.0 {
                gap = (pair[1] - pair[0], pair[0]);
            }
        }
        let is_circle = gap.0 < GAP;
        if !is_circle {
            turn_all(&mut cameras, to_front(gap.1 + gap.0 / 2.0 + PI, 0.0));
        }
        let extent = |cameras: &[Camera], projection: Projection| {
            let mut low = [f64::INFINITY; 2];
            let mut high = [f64::NEG_INFINITY; 2];
            for direction in cameras.iter().flat_map(Camera::samples) {
                let place = to_plane(projection, direction);
                for i in 0..2 {
                    low[i] = low[i].min(place[i]);
                    high[i] = high[i].max(place[i]);
                }
            }
            (low, high)
        };
        let (mut low, mut high) = extent(&cameras, Projection::Sphere);
        for (pole, y) in [(-1.0, &mut low[1]), (1.0, &mut high[1])] {
            if cameras.iter().any(|camera| camera.sees([0.0, pole, 0.0])) {
                *y = pole * PI / 2.0;
            }
        }
        let wide = if is_circle {
            2.0 * PI
        } else {
            high[0] - low[0]
        };
        let steepest = high[1].max(-low[1]);
        let projection = match projection {
            Projection::Automatic => {
                if wide.max(high[1] - low[1]) < FLAT.to_radians() {
                    Projection::Flat
                } else if steepest < CYLINDER.to_radians() {
                    Projection::Cylinder
                } else {
                    Projection::Sphere
                }
            }
            chosen => chosen,
        };
        let too_wide = |kind: &str, other: &str| {
            Err(format!(
                "The view is too wide for a {kind} panorama. Choose “{other}”."
            ))
        };
        match projection {
            Projection::Flat => {
                turn_all(&mut cameras, to_front(0.0, (low[1] + high[1]) / 2.0));
                let limit = FLATTEST.to_radians().cos();
                let mut all = cameras.iter().flat_map(Camera::samples);
                if is_circle || all.any(|[x, y, z]| z < limit * (x * x + y * y + z * z).sqrt()) {
                    return too_wide("flat", "Automatic");
                }
                (low, high) = extent(&cameras, projection);
            }
            Projection::Cylinder => {
                if steepest > 1.2 {
                    return too_wide("cylinder", "Sphere");
                }
                (low, high) = extent(&cameras, projection);
            }
            _ => {}
        }
        if is_circle {
            (low[0], high[0]) = (-PI, PI);
        }
        if crop {
            (low, high) = largest_inside(&cameras, projection, low, high)
                .ok_or("The photos overlap too little to crop the borders.")?;
        }
        // As many pixels as in the photos, if possible.
        let Some(camera) = cameras.first() else {
            return Err("There are no photos.".to_owned());
        };
        let [w, h] = [high[0] - low[0], high[1] - low[1]];
        let scale = (camera.focal * camera.view.reach())
            .min(MAX_SIDE / w.max(h))
            .min((MAX_PIXELS / (w * h)).sqrt());
        let size = [w, h].map(|side| (side * scale).floor() as usize);
        if size[0].min(size[1]) < 2 * CELL {
            return Err("The photos overlap too little to crop the borders.".to_owned());
        }
        Ok(Self {
            size,
            projection,
            scale,
            start: low,
            cameras,
        })
    }

    /// The focal length in pixels in the middle of the picture.
    pub fn focal(&self) -> f64 {
        self.scale
    }

    fn cells(&self) -> [usize; 2] {
        self.size.map(|size| size.div_ceil(CELL))
    }

    /// The direction of a place in pixels.
    fn direction(&self, [x, y]: Place) -> Vector {
        let place = [
            self.start[0] + x / self.scale,
            self.start[1] + y / self.scale,
        ];
        from_plane(self.projection, place)
    }
}

/// The largest area without borders.
fn largest_inside(
    cameras: &[Camera],
    projection: Projection,
    low: Place,
    high: Place,
) -> Option<(Place, Place)> {
    let step = (high[0] - low[0]).max(high[1] - low[1]) / 1200.0;
    let [columns, rows] = [0, 1].map(|i| ((high[i] - low[i]) / step) as usize);
    let covered: Vec<bool> = (0..columns * rows)
        .into_par_iter()
        .map(|i| {
            let at = |i: usize, low: f64| low + (i as f64 + 0.5) * step;
            let place = [at(i % columns, low[0]), at(i / columns, low[1])];
            let direction = from_plane(projection, place);
            cameras.iter().any(|camera| camera.sees(direction))
        })
        .collect();
    let [left, top, width, height] = largest_rectangle(&covered, columns)?;
    // A bit less, as the edges are slanted.
    if width < 4 || height < 4 {
        return None;
    }
    let start = [left + 1, top + 1];
    let end = [left + width - 1, top + height - 1];
    let place = |cell: [usize; 2]| [0, 1].map(|i| low[i] + cell[i] as f64 * step);
    Some((place(start), place(end)))
}

/// Left, top, width and height of the largest rectangle in which everything is true.
fn largest_rectangle(covered: &[bool], columns: usize) -> Option<[usize; 4]> {
    let mut above = vec![0; columns + 1];
    let mut best = [0; 4];
    for (row, covered) in covered.chunks_exact(columns).enumerate() {
        for (above, covered) in above.iter_mut().zip(covered) {
            *above = if *covered { *above + 1 } else { 0 };
        }
        // Columns from which on all are at least this high. The last height is always 0.
        let mut open: Vec<(usize, usize)> = Vec::new();
        for (column, height) in above.iter().copied().enumerate() {
            let mut start = column;
            while let Some((left, open_height)) = open.pop_if(|(_, open)| *open > height) {
                if open_height * (column - left) > best[2] * best[3] {
                    best = [left, row + 1 - open_height, column - left, open_height];
                }
                start = left;
            }
            if height > 0 && open.last().is_none_or(|(_, open)| *open < height) {
                open.push((start, height));
            }
        }
    }
    (best[2] > 0).then_some(best)
}

/// A small copy of a photo, on which seams are searched.
pub struct SmallCopy {
    step: usize,
    size: [usize; 2],
    /// The root of the light, as differences look the same everywhere then.
    pixels: Vec<[f32; 3]>,
}

impl SmallCopy {
    pub fn new(pixels: &[[f32; 3]], [width, height]: [usize; 2]) -> Self {
        let step = width.max(height).div_ceil(COPY);
        let size = [width / step, height / step].map(|size| size.max(1));
        let small = (0..size[0] * size[1])
            .into_par_iter()
            .map(|i| {
                let mut sum = [0.0; 3];
                for y in 0..step.min(height) {
                    for x in 0..step.min(width) {
                        let at = (i / size[0] * step + y) * width + i % size[0] * step + x;
                        sum = [0, 1, 2].map(|c| sum[c] + pixels[at][c]);
                    }
                }
                sum.map(|v| (v / (step * step) as f32).max(0.0))
            })
            .collect();
        Self {
            step,
            size,
            pixels: small,
        }
    }

    /// At a place in pixels of the photo.
    fn at(&self, place: Place) -> [f32; 3] {
        let [x, y] = [0, 1].map(|i| {
            let at = place[i] / self.step as f64 - 0.5;
            at.clamp(0.0, (self.size[i] - 1) as f64)
        });
        let (left, top) = (x as usize, y as usize);
        let (u, v) = ((x - left as f64) as f32, (y - top as f64) as f32);
        let right = (left + 1).min(self.size[0] - 1);
        let below = (top + 1).min(self.size[1] - 1);
        let pixel = |x: usize, y: usize| self.pixels[y * self.size[0] + x];
        let four = [
            pixel(left, top),
            pixel(right, top),
            pixel(left, below),
            pixel(right, below),
        ];
        [0, 1, 2].map(|c| {
            (four[0][c] * (1.0 - u) + four[1][c] * u) * (1.0 - v)
                + (four[2][c] * (1.0 - u) + four[3][c] * u) * v
        })
    }
}

const NOBODY: u16 = u16::MAX;

/// Which photo each area of the canvas comes from. `gains` make the photos equally bright.
pub fn find_seams(canvas: &Canvas, copies: &[SmallCopy], gains: &[f32], main: usize) -> Vec<u16> {
    let [columns, rows] = canvas.cells();
    let mut labels = vec![NOBODY; columns * rows];
    let mut colors = vec![[0.0; 3]; columns * rows];
    let look = |i: usize| canvas.cameras[i].turn[2];
    let front = look(main);
    let angle = |i: usize| -(0..3).map(|c| look(i)[c] * front[c]).sum::<f64>();
    let mut order: Vec<usize> = (0..copies.len()).collect();
    order.sort_by(|a, b| angle(*a).total_cmp(&angle(*b)).then(a.cmp(b)));
    for i in order {
        let camera = &canvas.cameras[i];
        let at = |x: f64, y: f64| {
            // The last areas are cut off by the edge.
            let inside = |at: f64, size: usize| (at * CELL as f64).min(size as f64);
            canvas.direction([inside(x, canvas.size[0]), inside(y, canvas.size[1])])
        };
        let corners: Vec<bool> = (0..(columns + 1) * (rows + 1))
            .into_par_iter()
            .map(|i| camera.sees(at((i % (columns + 1)) as f64, (i / (columns + 1)) as f64)))
            .collect();
        // 0 is outside, 1 at the edge, 2 completely inside.
        let seen: Vec<(u8, [f32; 3])> = (0..columns * rows)
            .into_par_iter()
            .map(|cell| {
                let (x, y) = (cell % columns, cell / columns);
                let direction = at(x as f64 + 0.5, y as f64 + 0.5);
                let [w, h] = camera.view.half();
                let Some(place) = camera
                    .place(direction)
                    .filter(|[x, y]| x.abs() < w && y.abs() < h)
                else {
                    return (0, [0.0; 3]);
                };
                let corner = y * (columns + 1) + x;
                let whole = [
                    corner,
                    corner + 1,
                    corner + columns + 1,
                    corner + columns + 2,
                ];
                let is_whole = whole.iter().all(|i| corners[*i]);
                let light = gains[i] * camera.view.brighter(place);
                let color = copies[i].at(camera.view.pixel(place));
                (1 + u8::from(is_whole), color.map(|v| (v * light).sqrt()))
            })
            .collect();
        let is_new = divide(&labels, &colors, &seen, columns);
        for (cell, is_new) in is_new.into_iter().enumerate() {
            if is_new {
                labels[cell] = i as u16;
                colors[cell] = seen[cell].1;
            }
        }
    }
    labels
}

/// Which areas to take from the new photo. Where both show something, the seam goes where they
/// differ the least.
fn divide(
    labels: &[u16],
    colors: &[[f32; 3]],
    seen: &[(u8, [f32; 3])],
    columns: usize,
) -> Vec<bool> {
    let rows = labels.len() / columns;
    // Areas at the edge of the new photo only count if nobody else has them.
    let mut is_new: Vec<bool> = (labels.iter().zip(seen))
        .map(|(label, (seen, _))| *label == NOBODY && *seen > 0)
        .collect();
    let both: Vec<bool> = (labels.iter().zip(seen))
        .map(|(label, (seen, _))| *label != NOBODY && *seen == 2)
        .collect();
    let (mut left, mut right, mut top, mut bottom) = (columns, 0, rows, 0);
    for cell in (0..both.len()).filter(|cell| both[*cell]) {
        let (x, y) = (cell % columns, cell / columns);
        (left, right) = (left.min(x), right.max(x + 1));
        (top, bottom) = (top.min(y), bottom.max(y + 1));
    }
    if left >= right {
        return is_new;
    }
    let (w, h) = (right - left, bottom - top);
    let whole = |i: usize| (top + i / w) * columns + left + i % w;
    let difference: Vec<f32> = (0..w * h)
        .map(|i| {
            let (a, b) = (colors[whole(i)], seen[whole(i)].1);
            (0..3).map(|c| (a[c] - b[c]).abs()).sum()
        })
        .collect();
    let used: Vec<bool> = (0..w * h).map(|i| both[whole(i)]).collect();
    let mut ends = vec![0; w * h];
    let neighbours = |cell: usize| {
        let (x, y) = (cell % columns, cell / columns);
        [
            (x + 1 < columns).then(|| cell + 1),
            (x > 0).then(|| cell - 1),
            (y + 1 < rows).then(|| cell + columns),
            (y > 0).then(|| cell - columns),
        ]
    };
    for i in 0..w * h {
        let cell = whole(i);
        if !both[cell] {
            continue;
        }
        let (mut old, mut new) = (false, false);
        for other in neighbours(cell).into_iter().flatten() {
            if !both[other] {
                old |= labels[other] != NOBODY;
                new |= labels[other] == NOBODY && seen[other].0 > 0;
            }
        }
        ends[i] = match (old, new) {
            (true, false) => 1,
            (false, true) => 2,
            _ => 0,
        };
    }
    // One of them shows nothing of its own.
    if !ends.contains(&2) {
        return is_new;
    }
    let old = cheapest_border(w, &used, &difference, ends);
    for i in 0..w * h {
        let cell = whole(i);
        if both[cell] {
            is_new[cell] = !old[i];
        }
    }
    is_new
}

/// Which places of a grid are on the side of those whose `ends` are 1, and not of those with 2. The
/// border between them goes through `used` places that differ little. On large grids, it is
/// searched roughly at first, and then only close to that.
fn cheapest_border(
    width: usize,
    used: &[bool],
    difference: &[f32],
    mut ends: Vec<u8>,
) -> Vec<bool> {
    const STEP: usize = 4;
    const SMALL: usize = 64;
    let height = used.len() / width;
    if width.min(height) > SMALL {
        let (w, h) = (width.div_ceil(STEP), height.div_ceil(STEP));
        let block = |i: usize| {
            let (left, top) = (i % w * STEP, i / w * STEP);
            (top..(top + STEP).min(height))
                .flat_map(move |y| (left..(left + STEP).min(width)).map(move |x| y * width + x))
        };
        let rough_used: Vec<bool> = (0..w * h).map(|i| block(i).any(|i| used[i])).collect();
        let rough_difference: Vec<f32> = (0..w * h)
            .map(|i| {
                let own = block(i).filter(|i| used[*i]);
                let (sum, count) =
                    own.fold((0.0, 0), |(sum, count), i| (sum + difference[i], count + 1));
                sum / count.max(1) as f32
            })
            .collect();
        let rough_ends: Vec<u8> = (0..w * h)
            .map(
                |i| match [1, 2].map(|end| block(i).any(|i| ends[i] == end)) {
                    [true, false] => 1,
                    [false, true] => 2,
                    _ => 0,
                },
            )
            .collect();
        if rough_ends.contains(&1) && rough_ends.contains(&2) {
            let rough = cheapest_border(w, &rough_used, &rough_difference, rough_ends);
            for i in (0..w * h).filter(|i| rough_used[*i]) {
                let (x, y) = (i % w, i / w);
                let mut near = (y.saturating_sub(1)..(y + 2).min(h))
                    .flat_map(|y| (x.saturating_sub(1)..(x + 2).min(w)).map(move |x| y * w + x))
                    .filter(|i| rough_used[*i]);
                if near.all(|other| rough[other] == rough[i]) {
                    for i in block(i).filter(|i| used[*i]) {
                        if ends[i] == 0 {
                            ends[i] = if rough[i / width / STEP * w + i % width / STEP] {
                                1
                            } else {
                                2
                            };
                        }
                    }
                }
            }
        }
    }
    let mut flow = Flow::new(width, height);
    flow.ends = ends;
    for i in (0..used.len()).filter(|i| used[*i]) {
        let (x, y) = (i % width, i / width);
        for (side, is_inside) in [x + 1 < width, x > 0, y + 1 < height, y > 0]
            .into_iter()
            .enumerate()
        {
            if is_inside && used[flow.step(i, side)] {
                let cost = SHORT + difference[i] + difference[flow.step(i, side)];
                flow.room[side][i] = (cost.min(8.0) * 1000.0) as i32;
            }
        }
    }
    flow.divide()
}

/// The cheapest border between two sides of a grid, as the most that can flow from one to the
/// other (Dinic, 1970).
struct Flow {
    width: usize,
    /// To the right, left, down and up.
    room: [Vec<i32>; 4],
    /// 1 is a source and 2 a drain.
    ends: Vec<u8>,
}

impl Flow {
    fn new(width: usize, height: usize) -> Self {
        Self {
            width,
            room: [(); 4].map(|()| vec![0; width * height]),
            ends: vec![0; width * height],
        }
    }

    fn step(&self, i: usize, side: usize) -> usize {
        match side {
            0 => i + 1,
            1 => i - 1,
            2 => i + self.width,
            _ => i - self.width,
        }
    }

    /// How many steps each place is away from a source. Places that nothing reaches have
    /// `u32::MAX`. Also returns whether something reaches a drain.
    fn distances(&self) -> (Vec<u32>, bool) {
        let mut distances = vec![u32::MAX; self.ends.len()];
        let mut queue: VecDeque<usize> = (0..self.ends.len())
            .filter(|i| self.ends[*i] == 1)
            .collect();
        for i in &queue {
            distances[*i] = 0;
        }
        let mut found = false;
        while let Some(i) = queue.pop_front() {
            if self.ends[i] == 2 {
                found = true;
                continue;
            }
            for side in 0..4 {
                if self.room[side][i] > 0 {
                    let next = self.step(i, side);
                    if distances[next] == u32::MAX {
                        distances[next] = distances[i] + 1;
                        queue.push_back(next);
                    }
                }
            }
        }
        (distances, found)
    }

    /// Whether each place is on the side of the sources.
    fn divide(mut self) -> Vec<bool> {
        let sources: Vec<usize> = (0..self.ends.len())
            .filter(|i| self.ends[*i] == 1)
            .collect();
        loop {
            let (mut distances, found) = self.distances();
            if !found {
                return distances.into_iter().map(|d| d != u32::MAX).collect();
            }
            // The sides that have been tried.
            let mut tried = vec![0_u8; self.ends.len()];
            let mut way: Vec<(usize, usize)> = Vec::new();
            for source in &sources {
                let mut i = *source;
                way.clear();
                loop {
                    if self.ends[i] == 2 {
                        let most = way.iter().map(|(i, side)| self.room[*side][*i]).min();
                        let most = most.unwrap_or(0);
                        let mut full = way.len();
                        for (step, (from, side)) in way.iter().enumerate().rev() {
                            self.room[*side][*from] -= most;
                            let to = self.step(*from, *side);
                            self.room[side ^ 1][to] += most;
                            if self.room[*side][*from] == 0 {
                                full = step;
                            }
                        }
                        // Goes on before the first step that has no room any more.
                        let Some((from, _)) = way.get(full).copied() else {
                            break;
                        };
                        i = from;
                        way.truncate(full);
                        continue;
                    }
                    let side = usize::from(tried[i]);
                    if side == 4 {
                        // A dead end.
                        distances[i] = u32::MAX;
                        let Some((from, _)) = way.pop() else {
                            break;
                        };
                        tried[from] += 1;
                        i = from;
                        continue;
                    }
                    if self.room[side][i] > 0 {
                        let next = self.step(i, side);
                        if distances[next] == distances[i].wrapping_add(1) {
                            way.push((i, side));
                            i = next;
                            continue;
                        }
                    }
                    tried[i] += 1;
                }
            }
        }
    }
}

/// Blends the photos. Only one of them has to be in the memory at a time.
pub struct Stitcher {
    canvas: Canvas,
    labels: Vec<u16>,
    /// The details of each size, from the finest, and what is left at the end. The last number is
    /// how much there is of all photos.
    levels: Vec<Layer<4>>,
}

impl Stitcher {
    /// `labels` are from `find_seams`.
    pub fn new(canvas: Canvas, labels: Vec<u16>) -> Self {
        let [mut width, mut height] = canvas.size;
        let mut levels = Vec::new();
        for _ in 0..LEVELS {
            levels.push(Layer {
                width,
                height,
                pixels: vec![[0.0; 4]; width * height],
            });
            (width, height) = (width.div_ceil(2), height.div_ceil(2));
        }
        Self {
            canvas,
            labels,
            levels,
        }
    }

    /// Whether anything comes from this photo.
    pub fn needs(&self, photo: usize) -> bool {
        self.labels.contains(&(photo as u16))
    }

    /// `gain` makes it as bright as the others.
    pub fn add(&mut self, mut pixels: Vec<[f32; 3]>, photo: usize, gain: f32) {
        self.canvas.cameras[photo].view.prepare(&mut pixels);
        for area in self.areas(photo) {
            self.add_area(&pixels, photo, gain, area);
        }
    }

    /// Left, top, right and bottom of the parts for which a photo is needed, in areas. In a full
    /// circle, it can be at both ends.
    fn areas(&self, photo: usize) -> Vec<[usize; 4]> {
        let [columns, rows] = self.canvas.cells();
        // The first and last row in each column.
        let mut used = vec![(usize::MAX, 0); columns];
        for (cell, label) in self.labels.iter().enumerate() {
            if *label == photo as u16 {
                let (first, last) = &mut used[cell % columns];
                (*first, *last) = ((*first).min(cell / columns), cell / columns);
            }
        }
        let mut parts: Vec<[usize; 4]> = Vec::new();
        for (x, (first, last)) in used.into_iter().enumerate() {
            if first > last {
                continue;
            }
            match parts.last_mut() {
                Some([_, top, right, bottom]) if x - *right <= 2 * MARGIN + ALIGNED => {
                    (*top, *right, *bottom) = ((*top).min(first), x + 1, (*bottom).max(last + 1));
                }
                _ => parts.push([x, first, x + 1, last + 1]),
            }
        }
        for [left, top, right, bottom] in &mut parts {
            let before = |at: usize| at.saturating_sub(MARGIN) / ALIGNED * ALIGNED;
            let after = |at: usize, end: usize| (at + MARGIN).next_multiple_of(ALIGNED).min(end);
            (*left, *top) = (before(*left), before(*top));
            (*right, *bottom) = (after(*right, columns), after(*bottom, rows));
        }
        parts
    }

    fn add_area(
        &mut self,
        pixels: &[[f32; 3]],
        photo: usize,
        gain: f32,
        [left, top, right, bottom]: [usize; 4],
    ) {
        let (canvas, camera) = (&self.canvas, &self.canvas.cameras[photo]);
        let nodes = right - left + 1;
        // Places in the photo for the corners of all areas. Between them, it is nearly even.
        let corners: Vec<Place> = (0..nodes * (bottom - top + 1))
            .into_par_iter()
            .map(|i| {
                let place = [left + i % nodes, top + i / nodes].map(|at| (at * CELL) as f64);
                let straight = camera.place(canvas.direction(place));
                // Only for what is far outside, and hardly counts.
                camera.view.pixel(straight.unwrap_or([0.0; 2]))
            })
            .collect();
        let [columns, rows] = canvas.cells();
        let part =
            |x: usize, y: usize| f32::from(u8::from(self.labels[y * columns + x] == photo as u16));
        let end = [right, bottom];
        let [width, height] =
            [0, 1].map(|i| (end[i] * CELL).min(canvas.size[i]) - [left, top][i] * CELL);
        let develop = Develop::new(pixels, &camera.view);
        // The areas around a pixel, and how close it is to the second.
        let around = |at: usize, end: usize| {
            let at = (at as f32 + 0.5) / CELL as f32 - 0.5;
            let first = at.max(0.0) as usize;
            let part = (at - first as f32).clamp(0.0, 1.0);
            (first.min(end - 1), (first + 1).min(end - 1), part)
        };
        let mut own = Layer {
            width,
            height,
            pixels: vec![[0.0; 4]; width * height],
        };
        let lines = own.pixels.par_chunks_exact_mut(width).enumerate();
        lines.for_each(|(y, line)| {
            let v = ((y % CELL) as f64 + 0.5) / CELL as f64;
            let (above, below, down) = around(top * CELL + y, rows);
            for (x, pixel) in line.iter_mut().enumerate() {
                let u = ((x % CELL) as f64 + 0.5) / CELL as f64;
                let i = y / CELL * nodes + x / CELL;
                let [a, b, c, d] = [i, i + 1, i + nodes, i + nodes + 1].map(|i| corners[i]);
                let place = [0, 1].map(|k| {
                    (a[k] * (1.0 - u) + b[k] * u) * (1.0 - v) + (c[k] * (1.0 - u) + d[k] * u) * v
                });
                // With the root, bright lights do not outshine what is around them.
                let [r, g, b] = develop.at(place).map(|v| {
                    let v = v * gain;
                    v.abs().sqrt().copysign(v)
                });
                let (before, after, across) = around(left * CELL + x, columns);
                let row = |y: usize| part(before, y) * (1.0 - across) + part(after, y) * across;
                *pixel = [r, g, b, row(above) * (1.0 - down) + row(below) * down];
            }
        });
        let last = self.levels.len() - 1;
        for (i, level) in self.levels.iter_mut().enumerate() {
            let next = (i < last).then(|| own.half());
            let [left, top] = [left, top].map(|at| (at * CELL) >> i);
            let lines = level.pixels.par_chunks_exact_mut(level.width).skip(top);
            lines.take(own.height).enumerate().for_each(|(y, line)| {
                let smooth = next.as_ref().map(|next| next.doubled_row(y, own.width));
                let source = &own.pixels[y * own.width..][..own.width];
                for (x, (sum, pixel)) in line[left..].iter_mut().zip(source).enumerate() {
                    let part = pixel[3];
                    if part <= 0.0 {
                        continue;
                    }
                    for c in 0..3 {
                        let coarse = smooth.as_ref().map_or(0.0, |smooth| smooth[x][c]);
                        sum[c] += part * (pixel[c] - coarse);
                    }
                    sum[3] += part;
                }
            });
            if let Some(next) = next {
                own = next;
            }
        }
    }

    /// Black where no photo is.
    pub fn finish(mut self) -> Vec<[f32; 3]> {
        let mut result: Option<Layer<4>> = None;
        while let Some(mut level) = self.levels.pop() {
            let lines = level.pixels.par_chunks_exact_mut(level.width).enumerate();
            lines.for_each(|(y, line)| {
                let coarse = result.as_ref().map(|r| r.doubled_row(y, level.width));
                for (x, pixel) in line.iter_mut().enumerate() {
                    let part = pixel[3].max(1e-6);
                    let coarse = coarse.as_ref().map_or([0.0; 4], |coarse| coarse[x]);
                    for c in 0..3 {
                        pixel[c] = pixel[c] / part + coarse[c];
                    }
                }
            });
            result = Some(level);
        }
        let columns = self.canvas.cells()[0];
        let width = self.canvas.size[0];
        let pixels = result.map_or(Vec::new(), |result| result.pixels);
        (pixels.into_par_iter().enumerate())
            .map(|(i, [r, g, b, _])| {
                let cell = i / width / CELL * columns + i % width / CELL;
                match self.labels[cell] {
                    NOBODY => [0.0; 3],
                    _ => [r, g, b].map(|v| v * v.abs()),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Points, Turns,
        align::tests::{SIZE, scene},
        find_turns,
        lens::Glass,
        turn::unit,
    };

    const FOCAL: f64 = 1.6;

    fn view() -> View {
        View {
            size: SIZE,
            flips: (false, false, false),
            glass: Glass::default(),
        }
    }

    /// Angles to the right, downwards and of the horizon, in degrees.
    fn camera([right, down, roll]: [f64; 3]) -> Camera {
        let front = to_front(right.to_radians(), down.to_radians());
        let (sin, cos) = roll.to_radians().sin_cos();
        let roll = [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]];
        Camera {
            view: view(),
            turn: multiply(&roll, &front),
            focal: FOCAL,
            bend: 0.0,
        }
    }

    /// The light from a direction, with details as large as pixels of the photos.
    fn light(direction: Vector) -> f32 {
        let place = to_plane(Projection::Sphere, direction);
        let scale = FOCAL * view().reach();
        scene(place.map(|at| at * scale + 3000.0))
    }

    fn take(camera: &Camera, stops: f32) -> Vec<[f32; 3]> {
        (0..SIZE[0] * SIZE[1])
            .into_par_iter()
            .map(|i| {
                let place = [i % SIZE[0], i / SIZE[0]].map(|at| at as f64 + 0.5);
                let light = light(camera.direction(camera.view.straight(place)));
                // The corners are dark if the lens says so.
                let corner = camera.view.brighter(camera.view.straight(place));
                [light * stops.exp2() / corner; 3]
            })
            .collect()
    }

    fn turns(photos: &[Vec<[f32; 3]>], view: &View, focal: Option<f64>) -> Option<Turns> {
        let points: Vec<Points> = (photos.iter())
            .map(|pixels| Points::find(pixels, &vec![false; pixels.len()], view))
            .collect();
        find_turns(&points, focal, &vec![0.0; photos.len()])
    }

    fn angle(a: Vector, b: Vector) -> f64 {
        let (a, b) = (unit(a), unit(b));
        let cos: f64 = (0..3).map(|i| a[i] * b[i]).sum();
        cos.clamp(-1.0, 1.0).acos()
    }

    const ANGLES: [[f64; 3]; 4] = [
        [-32.0, -6.0, 0.0],
        [-9.0, -7.0, 0.0],
        [15.0, -5.0, 0.0],
        [38.0, -6.0, 0.0],
    ];

    #[test]
    fn turns_and_the_focal_length_are_found() {
        let cameras = ANGLES.map(camera);
        let stops = [0.0, 0.5, -1.0, 0.3];
        let mut photos: Vec<_> = (cameras.iter().zip(stops))
            .map(|(camera, stops)| take(camera, stops))
            .collect();
        // Something else.
        photos.push(take(&camera([150.0, 20.0, 0.0]), 0.0));
        for (known, exact) in [(Some(FOCAL * 1.02), 0.002), (None, 0.004)] {
            let found = turns(&photos, &view(), known).unwrap();
            assert!((found.focal / FOCAL - 1.0).abs() < 0.01, "{}", found.focal);
            assert!(found.bend.abs() < 0.005, "{}", found.bend);
            assert!(found.cameras[4].is_none());
            for (a, b) in [(0, 1), (1, 2), (0, 3)] {
                let own = |i: usize| found.cameras[i].unwrap()[2];
                let wanted = angle(cameras[a].turn[2], cameras[b].turn[2]);
                let error = angle(own(a), own(b)) - wanted;
                assert!(error.abs() < exact, "{a} {b}: {error}");
                let step = found.stops[b] - found.stops[a];
                assert!((step - (stops[b] - stops[a])).abs() < 0.05, "{step}");
            }
            // The horizon is level, although all of them look up.
            for i in 0..4 {
                let down = found.cameras[i].unwrap()[2][1];
                let wanted = cameras[i].turn[2][1];
                assert!((down - wanted).abs() < 0.015, "{i}: {down} {wanted}");
            }
        }
    }

    fn stitch(
        photos: Vec<Vec<[f32; 3]>>,
        canvas: &Canvas,
        gains: &[f32],
    ) -> (Vec<u16>, Vec<[f32; 3]>) {
        let copies: Vec<SmallCopy> = photos.iter().map(|p| SmallCopy::new(p, SIZE)).collect();
        let labels = find_seams(canvas, &copies, gains, 1);
        let mut stitcher = Stitcher::new(canvas.clone(), labels.clone());
        for (i, photo) in photos.into_iter().enumerate() {
            stitcher.add(photo, i, gains[i]);
        }
        (labels, stitcher.finish())
    }

    /// The usual difference to the scene in stops, and the largest but for a few.
    fn errors(canvas: &Canvas, pixels: &[[f32; 3]], front: &Camera, own: usize) -> [f32; 2] {
        let back = transposed(&canvas.cameras[own].turn);
        let mut errors: Vec<f32> = (0..pixels.len())
            .map(|i| {
                let place = [i % canvas.size[0], i / canvas.size[0]].map(|at| at as f64 + 0.5);
                // To the camera, and from there to the scene.
                let direction = turned(&transposed(&back), canvas.direction(place));
                let wanted = light(turned(&transposed(&front.turn), direction));
                (pixels[i][1].max(1e-4) / wanted).log2().abs()
            })
            .collect();
        errors.sort_by(f32::total_cmp);
        [errors[errors.len() / 2], errors[errors.len() * 99 / 100]]
    }

    #[test]
    fn photos_become_one_without_seams() {
        let mut cameras = ANGLES.map(camera);
        // Stored on its side, with a lens that bends and darkens.
        for camera in &mut cameras {
            camera.view.flips = (true, false, true);
            camera.view.glass = Glass {
                distortion: (0..61).map(|i| 1.0 - 1e-5 * (i * i) as f32).collect(),
                corners: (0..61).map(|i| 1.0 + 2e-4 * (i * i) as f32).collect(),
                ..Glass::default()
            };
            camera.bend = 0.02;
        }
        let stops: [f32; 4] = [0.0, 0.5, -1.0, 0.3];
        let photos: Vec<_> = (cameras.iter().zip(stops))
            .map(|(camera, stops)| take(camera, stops))
            .collect();
        let gains = stops.map(|stops| (-stops).exp2());
        for projection in [
            Projection::Automatic,
            Projection::Cylinder,
            Projection::Sphere,
        ] {
            let canvas = Canvas::new(cameras.to_vec(), projection, true).unwrap();
            let (labels, pixels) = stitch(photos.clone(), &canvas, &gains);
            assert!(!labels.contains(&NOBODY));
            assert!((0..4).all(|i| labels.contains(&i)));
            let [usual, most] = errors(&canvas, &pixels, &cameras[1], 1);
            assert!(usual < 0.03 && most < 0.2, "{projection:?}: {usual} {most}");
        }
        // Everything that the photos show.
        let canvas = Canvas::new(cameras.to_vec(), Projection::Cylinder, false).unwrap();
        let (labels, _) = stitch(photos, &canvas, &gains);
        let empty = labels.iter().filter(|label| **label == NOBODY).count();
        assert!(empty > 0 && empty < labels.len() / 4, "{empty}");
    }

    /// Finds the turns, stitches, and compares with the scene.
    fn check(cameras: &[Camera], projection: Projection) -> Canvas {
        let photos: Vec<_> = cameras.iter().map(|camera| take(camera, 0.0)).collect();
        let found = turns(&photos, &view(), Some(FOCAL)).unwrap();
        let own = (cameras.iter().zip(&found.cameras)).map(|(camera, turn)| Camera {
            turn: turn.unwrap(),
            focal: found.focal,
            bend: found.bend,
            ..camera.clone()
        });
        let canvas = Canvas::new(own.collect(), projection, true).unwrap();
        let (labels, pixels) = stitch(photos, &canvas, &vec![1.0; cameras.len()]);
        assert!(!labels.contains(&NOBODY));
        let [usual, most] = errors(&canvas, &pixels, &cameras[1], 1);
        assert!(usual < 0.05 && most < 0.4, "{usual} {most}");
        canvas
    }

    #[test]
    fn several_rows_become_one() {
        let cameras: Vec<Camera> = (0..6)
            .map(|i| camera([f64::from(i % 3) * 24.0, f64::from(i / 3) * -20.0, 0.0]))
            .collect();
        let canvas = check(&cameras, Projection::Automatic);
        assert!(canvas.size[1] > SIZE[1]);
    }

    #[test]
    fn a_full_circle_is_closed() {
        let cameras: Vec<Camera> = (0..12)
            .map(|i| camera([f64::from(i) * 30.0, 0.0, 0.0]))
            .collect();
        let canvas = check(&cameras, Projection::Cylinder);
        let width = canvas.size[0] as f64 / canvas.scale;
        assert!((width - 2.0 * PI).abs() < 0.03, "{width}");
    }

    #[test]
    fn views_choose_their_projection() {
        let around = |count: usize, step: f64, down: f64| -> Vec<Camera> {
            (0..count)
                .map(|i| camera([i as f64 * step + 70.0, down, 0.0]))
                .collect()
        };
        let new = |cameras: Vec<Camera>, projection| Canvas::new(cameras, projection, true);
        let narrow = new(around(2, 15.0, 0.0), Projection::Automatic).unwrap();
        assert_eq!(narrow.projection, Projection::Flat);
        let wide = new(around(6, 25.0, 0.0), Projection::Automatic).unwrap();
        assert_eq!(wide.projection, Projection::Cylinder);
        assert!(new(around(6, 25.0, 0.0), Projection::Flat).is_err());
        let up = new(around(6, 25.0, -45.0), Projection::Automatic).unwrap();
        assert_eq!(up.projection, Projection::Sphere);
        // All around.
        let circle = new(around(15, 24.0, 0.0), Projection::Automatic).unwrap();
        let width = circle.size[0] as f64 / circle.scale;
        assert!((width - 2.0 * PI).abs() < 0.03, "{width}");
        assert_eq!(circle.projection, Projection::Cylinder);
    }

    #[test]
    fn seams_go_around_what_has_moved() {
        // A bright thing in the overlap of the first photo only.
        let cameras = [camera([-10.0, 0.0, 0.0]), camera([10.0, 0.0, 0.0])];
        let mut photos: Vec<_> = cameras.iter().map(|camera| take(camera, 0.0)).collect();
        let canvas = Canvas::new(cameras.to_vec(), Projection::Automatic, true).unwrap();
        let (_, without) = stitch(photos.clone(), &canvas, &[1.0; 2]);
        for y in 200..330 {
            for x in 600..680 {
                photos[0][y * SIZE[0] + x] = [2.0; 3];
            }
        }
        let (_, pixels) = stitch(photos, &canvas, &[1.0; 2]);
        // It is there completely, or not at all.
        let bright = |pixels: &[[f32; 3]]| pixels.iter().filter(|pixel| pixel[1] > 1.6).count();
        let more = bright(&pixels).abs_diff(bright(&without));
        let whole = 130 * 80;
        assert!(more < whole / 50 || more > whole * 8 / 10, "{more}");
    }

    #[test]
    fn large_borders_stay_in_the_cheap_places() {
        // A valley that winds through a large grid.
        let (width, height) = (300, 500);
        let middle = |y: usize| 150.0 + 30.0 * (y as f32 / 60.0).sin();
        let difference: Vec<f32> = (0..width * height)
            .map(|i| ((i % width) as f32 - middle(i / width)).abs().min(20.0) / 40.0)
            .collect();
        let ends = (0..width * height)
            .map(|i| match i % width {
                0 => 1,
                299 => 2,
                _ => 0,
            })
            .collect();
        let old = cheapest_border(width, &vec![true; width * height], &difference, ends);
        for (y, row) in old.chunks_exact(width).enumerate() {
            let border = row.iter().filter(|old| **old).count() as f32;
            assert!((border - middle(y)).abs() < 8.0, "{y}: {border}");
        }
    }

    #[test]
    fn the_largest_rectangle_is_found() {
        let picture = [
            "..####..", //
            ".######.", "########", "..#####.", "#...##..",
        ];
        let covered: Vec<bool> = picture
            .iter()
            .flat_map(|row| row.bytes().map(|b| b == b'#'))
            .collect();
        assert_eq!(largest_rectangle(&covered, 8), Some([2, 0, 4, 4]));
        assert_eq!(largest_rectangle(&[false; 8], 8), None);
    }
}
