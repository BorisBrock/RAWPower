//! Removes spots from a photo: finds dust, chooses where to take pixels from, and blends
//! them in.
//!
//! Healing keeps the texture of the source and adapts its brightness and color: the
//! difference between photo and source is only taken along the edge of the spot, and
//! continued smoothly into it (Georgiev, "Photoshop Healing Brush", 2004; Pérez et al.,
//! "Poisson Image Editing", 2003). It works with square roots of the light, as noise is
//! equally strong everywhere then.
//!
//! The search for the source and for dust are based on LightCraft, see
//! licenses/LightCraft-MIT.txt.

use std::{collections::VecDeque, sync::Arc};

use half::f16;
use rayon::prelude::*;

use crate::{
    fill::{Fill, mix},
    local::blur,
};

/// Places and ways are whole numbers; this one is the long edge of the photo.
pub const UNITS: f64 = 1e5;
/// How far away things can be, in long edges.
const FARTHEST: f64 = 2.0;
/// As parts of the long edge.
pub const RADII: [f64; 2] = [0.0005, 0.1];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Method {
    /// Adapts brightness and color to the surroundings.
    #[default]
    Heal,
    /// Copies the pixels as they are.
    Copy,
    /// For objects: replaces them with what a neural network has invented.
    Remove,
}

/// What the app can look for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Finding {
    Dust,
    Blemish,
}

/// A place in the photo that is replaced. All places are those on the sensor: before the
/// photo is rotated, and with the distortion of the lens. This way, the same dust has the
/// same place in all photos.
#[derive(Clone, PartialEq, Debug)]
pub struct Spot {
    /// A single one, or a line that was painted. See `UNITS`.
    pub points: Vec<[i32; 2]>,
    /// The way from each pixel to the one it is replaced with.
    pub source: [i32; 2],
    /// As a part of the long edge.
    pub radius: f64,
    /// How much of the radius fades out, from 0 to 100.
    pub softness: f64,
    /// From 0 to 100.
    pub strength: f64,
    pub method: Method,
    /// Found by the app, and not changed by the user since.
    pub found: Option<Finding>,
    /// Only for `Method::Remove`. The points are its middle then, and the source is not used.
    pub fill: Option<Arc<Fill>>,
}

pub fn to_units(place: [f64; 2]) -> [i32; 2] {
    place.map(|v| (v.clamp(-FARTHEST, FARTHEST) * UNITS).round() as i32)
}

fn length([x, y]: [f64; 2]) -> f64 {
    x.hypot(y)
}

fn minus(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] - b[0], a[1] - b[1]]
}

fn plus(a: [f64; 2], b: [f64; 2]) -> [f64; 2] {
    [a[0] + b[0], a[1] + b[1]]
}

/// From a place to a line between two others.
fn distance_to_line(place: [f64; 2], [from, to]: [[f64; 2]; 2]) -> f64 {
    let (way, own) = (minus(to, from), minus(place, from));
    let square = way[0] * way[0] + way[1] * way[1];
    let part = match square > 0.0 {
        true => ((own[0] * way[0] + own[1] * way[1]) / square).clamp(0.0, 1.0),
        false => 0.0,
    };
    length(minus(own, way.map(|v| v * part)))
}

/// All lines of a path, or the only point as a line without a length.
fn lines(path: &[[f64; 2]]) -> impl Iterator<Item = [[f64; 2]; 2]> {
    let single = path.first().filter(|_| path.len() == 1);
    (path.windows(2).map(|pair| [pair[0], pair[1]])).chain(single.map(|point| [*point; 2]))
}

pub fn distance_to_path(place: [f64; 2], path: &[[f64; 2]]) -> f64 {
    lines(path)
        .map(|line| distance_to_line(place, line))
        .fold(f64::INFINITY, f64::min)
}

impl Spot {
    /// Removes an object.
    pub fn from_fill(fill: Arc<Fill>) -> Self {
        let (middle, radius) = fill.circle();
        Self {
            points: vec![to_units(middle)],
            source: [0; 2],
            radius: radius.clamp(RADII[0], RADII[1]),
            softness: 0.0,
            strength: 100.0,
            method: Method::Remove,
            found: None,
            fill: Some(fill),
        }
    }

    /// Keeps everything within what is possible; `None` without any points or numbers.
    pub fn limited(self) -> Option<Self> {
        let limit = (FARTHEST * UNITS) as i32;
        let inside = |place: [i32; 2]| place.map(|v| v.clamp(-limit, limit));
        let numbers = [self.radius, self.softness, self.strength];
        (!self.points.is_empty() && numbers.iter().all(|v| v.is_finite())).then(|| Self {
            points: self.points.into_iter().map(inside).collect(),
            source: inside(self.source),
            radius: self.radius.clamp(RADII[0], RADII[1]),
            softness: self.softness.clamp(0.0, 100.0),
            strength: self.strength.clamp(0.0, 100.0),
            ..self
        })
    }

    /// The points as parts of the long edge.
    pub fn path(&self) -> Vec<[f64; 2]> {
        let place = |point: &[i32; 2]| point.map(|v| f64::from(v) / UNITS);
        self.points.iter().map(place).collect()
    }

    /// The way to the source as parts of the long edge.
    pub fn way(&self) -> [f64; 2] {
        self.source.map(|v| f64::from(v) / UNITS)
    }

    fn touches(&self, path: &[[f64; 2]], reach: f64) -> bool {
        let own = self.path();
        let near = |place: &[f64; 2]| distance_to_path(*place, &own) < self.radius + reach;
        path.iter().any(near)
            || own
                .iter()
                .any(|place| distance_to_path(*place, path) < self.radius + reach)
    }
}

/// All spots of a photo, in the order they are applied. Copies are cheap.
#[derive(Clone, Default, Debug)]
pub struct Spots(Arc<Vec<Arc<Spot>>>);

fn is_same(a: &Arc<Spot>, b: &Arc<Spot>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

impl PartialEq for Spots {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || self.0.len() == other.0.len()
                && self.0.iter().zip(&*other.0).all(|(a, b)| is_same(a, b))
    }
}

impl FromIterator<Arc<Spot>> for Spots {
    fn from_iter<T: IntoIterator<Item = Arc<Spot>>>(spots: T) -> Self {
        Self(Arc::new(spots.into_iter().collect()))
    }
}

impl Spots {
    pub fn get(&self) -> &[Arc<Spot>] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn push(&mut self, spot: Spot) {
        Arc::make_mut(&mut self.0).push(Arc::new(spot));
    }

    pub fn remove(&mut self, index: usize) {
        if index < self.len() {
            Arc::make_mut(&mut self.0).remove(index);
        }
    }

    /// Without those that are also in `others`.
    pub fn without(&self, others: &Self) -> Self {
        let keep = |spot: &&Arc<Spot>| !others.0.iter().any(|other| is_same(spot, other));
        self.0.iter().filter(keep).cloned().collect()
    }

    /// Does nothing if the spot stays the same.
    pub fn change(&mut self, index: usize, change: impl FnOnce(&mut Spot)) {
        let Some(old) = self.0.get(index) else {
            return;
        };
        let mut new = Spot::clone(old);
        change(&mut new);
        if new != **old {
            new.found = None;
            Arc::make_mut(&mut self.0)[index] = Arc::new(new);
        }
    }

    /// Whether any of them covers a part of this path, which has a radius, too.
    pub fn touch(&self, path: &[[f64; 2]], radius: f64) -> bool {
        self.0.iter().any(|spot| spot.touches(path, radius))
    }
}

/// All pixels of a photo in linear light, as the graphics card has them.
#[derive(Clone)]
pub struct Pixels {
    pub width: usize,
    pub height: usize,
    pub colors: Vec<[f16; 3]>,
}

impl Pixels {
    pub fn new(colors: &[[f32; 3]], width: usize) -> Self {
        Self {
            width,
            height: colors.len() / width,
            colors: colors.par_iter().map(|c| c.map(f16::from_f32)).collect(),
        }
    }

    pub fn color(&self, index: usize) -> [f32; 3] {
        self.colors[index].map(f16::to_f32)
    }

    fn long_edge(&self) -> f64 {
        self.width.max(self.height) as f64
    }
}

/// Side of the squares that changes are noted for, in pixels.
const TILE: usize = 64;

/// A part of the photo, in squares.
#[derive(Clone)]
pub struct Tiles {
    size: [usize; 2],
    columns: usize,
    marked: Vec<bool>,
}

impl Tiles {
    fn new(pixels: &Pixels) -> Self {
        let (columns, rows) = (pixels.width.div_ceil(TILE), pixels.height.div_ceil(TILE));
        Self {
            size: [pixels.width, pixels.height],
            columns,
            marked: vec![false; columns * rows],
        }
    }

    pub fn is_empty(&self) -> bool {
        !self.marked.contains(&true)
    }

    fn at(&self, x: usize, y: usize) -> usize {
        y / TILE * self.columns + x / TILE
    }

    fn mark(&mut self, pixels: &[u32]) {
        for index in pixels {
            let index = *index as usize;
            let tile = self.at(index % self.size[0], index / self.size[0]);
            self.marked[tile] = true;
        }
    }

    /// Whether something within `REACH` of these pixels is marked.
    fn is_near(&self, pixels: &[u32], way: [i64; 2]) -> bool {
        let edge = |index: u32, step: i64| {
            let index = index as usize;
            let at = [index % self.size[0], index / self.size[0]];
            let [x, y] = std::array::from_fn(|i| {
                let last = self.size[i] as i64 - 1;
                (at[i] as i64 + way[i] + step).clamp(0, last) as usize
            });
            (x, y)
        };
        pixels.iter().any(|index| {
            let ((left, top), (right, bottom)) = (edge(*index, -REACH), edge(*index, REACH));
            self.marked[self.at(left, top)]
                || self.marked[self.at(right, top)]
                || self.marked[self.at(left, bottom)]
                || self.marked[self.at(right, bottom)]
        })
    }

    /// Whether something in an area with this first pixel and size is marked.
    fn is_in(&self, [min, size]: [[usize; 2]; 2]) -> bool {
        let end = |i: usize| (min[i] + size[i]).min(self.size[i]);
        let rows = (min[1] / TILE..end(1).div_ceil(TILE)).map(|row| row * self.columns);
        let columns = min[0] / TILE..end(0).div_ceil(TILE);
        rows.into_iter()
            .any(|row| columns.clone().any(|column| self.marked[row + column]))
    }

    /// First column and row, and width and height of what is marked, in pixels.
    pub fn areas(&self) -> Vec<[usize; 4]> {
        let mut areas = Vec::new();
        for (row, tiles) in self.marked.chunks(self.columns).enumerate() {
            let mut column = 0;
            for run in tiles.chunk_by(|a, b| a == b) {
                if run[0] {
                    let (x, y) = (column * TILE, row * TILE);
                    let width = (run.len() * TILE).min(self.size[0] - x);
                    areas.push([x, y, width, TILE.min(self.size[1] - y)]);
                }
                column += run.len();
            }
        }
        areas
    }
}

/// How far around the replaced pixels others have an influence.
const REACH: i64 = 6;

/// What a spot has done.
struct Applied {
    spot: Arc<Spot>,
    /// The pixels that were replaced, and their colors before and after that.
    pixels: Vec<u32>,
    before: Vec<[f16; 3]>,
    after: Vec<[f16; 3]>,
}

/// All that is needed to take spots back.
#[derive(Default)]
pub struct History {
    applied: Vec<Applied>,
    /// Those of the last time there were any, while there are none.
    spare: Vec<Applied>,
}

impl History {
    /// Whether exactly these have been replaced.
    pub fn is_up_to_date(&self, spots: &Spots) -> bool {
        let same = |(a, b): (&Applied, &Arc<Spot>)| is_same(&a.spot, b);
        self.applied.len() == spots.len() && self.applied.iter().zip(spots.get()).all(same)
    }
}

/// A photo with its spots replaced.
pub struct Canvas {
    pub pixels: Pixels,
    pub history: History,
}

impl Canvas {
    /// Replaces these spots, and brings back what was below all others. Only calculates
    /// what is different. Returns where something may have changed.
    pub fn update(&mut self, spots: &Spots) -> Tiles {
        let mut changed = Tiles::new(&self.pixels);
        let History { applied, spare } = &mut self.history;
        let pairs = applied.iter().zip(spots.get());
        let same = pairs.take_while(|(a, b)| is_same(&a.spot, b)).count();
        let applied_before = !applied.is_empty();
        let mut old: VecDeque<Applied> = match applied_before {
            true => applied.split_off(same).into(),
            false => std::mem::take(spare).into(),
        };
        // Those would be too old the next time.
        spare.clear();
        if applied_before {
            for applied in old.iter().rev() {
                for (index, color) in applied.pixels.iter().zip(&applied.before) {
                    self.pixels.colors[*index as usize] = *color;
                }
                changed.mark(&applied.pixels);
            }
        }
        if spots.is_empty() {
            self.history.spare = old.into();
            return changed;
        }
        // Where the pixels are not the ones that `old` was made for.
        let mut different = Tiles::new(&self.pixels);
        for spot in &spots.get()[same..] {
            let mut known = None;
            if let Some(index) = old.iter().position(|old| is_same(&old.spot, spot)) {
                for skipped in old.drain(..index) {
                    different.mark(&skipped.pixels);
                }
                known = old.pop_front();
            }
            let way = way_in_pixels(spot, &self.pixels);
            let is_same_ground = |known: &Applied| match &spot.fill {
                Some(fill) => !different.is_in(fill.view()),
                None => {
                    !different.is_near(&known.pixels, [0; 2])
                        && !different.is_near(&known.pixels, way)
                }
            };
            let applied = match known {
                Some(known) if is_same_ground(&known) => known,
                known => {
                    if let Some(known) = known {
                        different.mark(&known.pixels);
                    }
                    let applied = replace(&self.pixels, spot);
                    different.mark(&applied.pixels);
                    applied
                }
            };
            for (index, color) in applied.pixels.iter().zip(&applied.after) {
                self.pixels.colors[*index as usize] = *color;
            }
            changed.mark(&applied.pixels);
            self.history.applied.push(applied);
        }
        changed
    }
}

/// Replaces the spots of a photo that is not on the screen.
pub fn apply(colors: &mut [[f32; 3]], width: usize, spots: &Spots) {
    if spots.is_empty() {
        return;
    }
    let mut canvas = Canvas {
        pixels: Pixels::new(colors, width),
        history: History::default(),
    };
    canvas.update(spots);
    for applied in &canvas.history.applied {
        for index in &applied.pixels {
            colors[*index as usize] = canvas.pixels.color(*index as usize);
        }
    }
}

/// Whole pixels, or the texture would become blurred.
fn way_in_pixels(spot: &Spot, pixels: &Pixels) -> [i64; 2] {
    spot.way().map(|v| (v * pixels.long_edge()).round() as i64)
}

/// Finds the new colors of a spot.
fn replace(photo: &Pixels, spot: &Arc<Spot>) -> Applied {
    if let Some(fill) = &spot.fill {
        return replace_object(photo, spot, fill);
    }
    let long = photo.long_edge();
    let path: Vec<[f64; 2]> = (spot.path().iter()).map(|p| p.map(|v| v * long)).collect();
    let radius = spot.radius * long;
    let covered = Covered::new([photo.width, photo.height], &path, radius);
    let way = way_in_pixels(spot, photo);
    let last = [photo.width as i64 - 1, photo.height as i64 - 1];
    let index = |x: usize, y: usize| y * photo.width + x;
    let source = |x: usize, y: usize| {
        let [x, y] = [x as i64 + way[0], y as i64 + way[1]];
        photo.color(index(
            x.clamp(0, last[0]) as usize,
            y.clamp(0, last[1]) as usize,
        ))
    };

    let mut sources: Vec<[f32; 3]> = (covered.pixels.par_iter())
        .map(|(at, _)| source(at[0], at[1]))
        .collect();
    if spot.method == Method::Heal {
        let ring = covered.ring();
        let difference = |at: &[usize; 2]| {
            let mut sum = [0.0; 3];
            let mut weights = 0.0;
            // Blurred, or the noise of single pixels would be continued into the spot.
            covered.around(*at, |x, y, weight| {
                let (own, other) = (photo.color(index(x, y)), source(x, y));
                for i in 0..3 {
                    sum[i] += weight * (root(own[i]) - root(other[i]));
                }
                weights += weight;
            });
            sum.map(|sum| sum / weights)
        };
        let ring: Vec<([usize; 2], [f32; 3])> = (ring.into_par_iter())
            .map(|at| (at, difference(&at)))
            .collect();
        let inside: Vec<[usize; 2]> = covered.pixels.iter().map(|(at, _)| *at).collect();
        let differences = stretch(&ring, &inside, covered.min, covered.size);
        sources
            .par_iter_mut()
            .zip(differences)
            .for_each(|(source, difference)| {
                for (source, difference) in source.iter_mut().zip(difference) {
                    let root = root(*source) + difference;
                    *source = root * root.abs();
                }
            });
    }

    let fade = (radius * spot.softness / 100.0).max(1.0);
    let strength = spot.strength as f32 / 100.0;
    let pixels: Vec<u32> = (covered.pixels.iter())
        .map(|(at, _)| index(at[0], at[1]) as u32)
        .collect();
    let before: Vec<[f16; 3]> = (pixels.iter())
        .map(|index| photo.colors[*index as usize])
        .collect();
    let after = (covered.pixels.iter())
        .zip(sources.iter().zip(&before))
        .map(|((_, distance), (new, old))| {
            let part = ((radius + 0.5 - f64::from(*distance)) / fade).clamp(0.0, 1.0) as f32;
            let part = strength * part * part * (3.0 - 2.0 * part);
            std::array::from_fn(|i| {
                let old = old[i].to_f32();
                f16::from_f32(old + part * (new[i] - old))
            })
        })
        .collect();
    Applied {
        spot: spot.clone(),
        pixels,
        before,
        after,
    }
}

fn replace_object(photo: &Pixels, spot: &Arc<Spot>, fill: &Fill) -> Applied {
    let filled = fill.apply(photo);
    let pixels: Vec<u32> = filled.iter().map(|pixel| pixel.index).collect();
    let before: Vec<[f16; 3]> = (pixels.iter())
        .map(|index| photo.colors[*index as usize])
        .collect();
    let strength = spot.strength as f32 / 100.0;
    let after = (before.iter().zip(&filled))
        .map(|(old, new)| mix(*old, new, strength))
        .collect();
    Applied {
        spot: spot.clone(),
        pixels,
        before,
        after,
    }
}

/// Noise can be negative.
fn root(light: f32) -> f32 {
    light.abs().sqrt().copysign(light)
}

/// The pixels a spot replaces.
struct Covered {
    /// Of the box with all of them, and some space around.
    min: [usize; 2],
    size: [usize; 2],
    /// Whether each pixel of the box is one of them.
    mask: Vec<bool>,
    /// With their distance from the path.
    pixels: Vec<([usize; 2], f32)>,
}

impl Covered {
    /// All in pixels of the photo, which has the size `photo`.
    fn new(photo: [usize; 2], path: &[[f64; 2]], radius: f64) -> Self {
        let limits = |i: usize, reach: f64| {
            let values = path.iter().map(|point| point[i]);
            let low = values.clone().fold(f64::INFINITY, f64::min) - reach;
            let high = values.fold(f64::NEG_INFINITY, f64::max) + reach;
            let limit = |v: f64| v.clamp(0.0, photo[i] as f64) as usize;
            (limit(low.floor()), limit(high.ceil()))
        };
        let reach = radius + REACH as f64;
        let ((left, right), (top, bottom)) = (limits(0, reach), limits(1, reach));
        let (min, size) = ([left, top], [right - left, bottom - top]);

        // Only near each line, as the box around a long one can be the whole photo.
        let mut distances = vec![f32::INFINITY; size[0] * size[1]];
        for line in lines(path) {
            let part = |i: usize| {
                let low = line[0][i].min(line[1][i]) - radius - 1.0 - min[i] as f64;
                let high = line[0][i].max(line[1][i]) + radius + 1.0 - min[i] as f64;
                let limit = |v: f64| v.clamp(0.0, size[i] as f64) as usize;
                limit(low.floor())..limit(high.ceil())
            };
            let columns = part(0);
            for y in part(1) {
                let row = &mut distances[y * size[0]..][..size[0]];
                for x in columns.clone() {
                    let middle = [(min[0] + x) as f64 + 0.5, (min[1] + y) as f64 + 0.5];
                    row[x] = row[x].min(distance_to_line(middle, line) as f32);
                }
            }
        }
        let limit = (radius + 0.5) as f32;
        let pixels = (distances.iter().enumerate())
            .filter(|(_, distance)| **distance < limit)
            .map(|(i, distance)| {
                let at = [min[0] + i % size[0], min[1] + i / size[0]];
                (at, *distance)
            })
            .collect();
        Self {
            min,
            size,
            mask: distances.iter().map(|distance| *distance < limit).collect(),
            pixels,
        }
    }

    fn contains(&self, x: usize, y: usize) -> bool {
        self.mask[(y - self.min[1]) * self.size[0] + x - self.min[0]]
    }

    /// The pixels right next to the others.
    fn ring(&self) -> Vec<[usize; 2]> {
        let [width, height] = self.size;
        let mut found = Vec::new();
        let mut seen = vec![false; self.mask.len()];
        for (at, _) in &self.pixels {
            let (x, y) = (at[0] - self.min[0], at[1] - self.min[1]);
            let i = y * width + x;
            for (inside, next) in neighbors(x, y, width, height, i) {
                if inside && !self.mask[next] && !seen[next] {
                    seen[next] = true;
                    found.push([self.min[0] + next % width, self.min[1] + next / width]);
                }
            }
        }
        found
    }

    /// Calls `add` with the pixels around this one that are not replaced, and how much
    /// each one counts.
    fn around(&self, at: [usize; 2], mut add: impl FnMut(usize, usize, f32)) {
        const SIGMA: f32 = 1.5;
        let range = |i: usize| {
            let end = self.min[i] + self.size[i];
            at[i].saturating_sub(4).max(self.min[i])..(at[i] + 5).min(end)
        };
        for y in range(1) {
            for x in range(0) {
                if !self.contains(x, y) {
                    let (dx, dy) = (x as f32 - at[0] as f32, y as f32 - at[1] as f32);
                    let weight = (-(dx * dx + dy * dy) / (2.0 * SIGMA * SIGMA)).exp();
                    add(x, y, weight);
                }
            }
        }
    }
}

/// The four pixels next to one, and whether they exist.
fn neighbors(x: usize, y: usize, width: usize, height: usize, i: usize) -> [(bool, usize); 4] {
    [
        (x > 0, i.wrapping_sub(1)),
        (x + 1 < width, i + 1),
        (y > 0, i.wrapping_sub(width)),
        (y + 1 < height, i + width),
    ]
}

const NOTHING: u32 = u32::MAX;

/// Continues the values of `ring` smoothly to the pixels `inside`, like a skin that is
/// stretched between them. The box with all of them starts at `min`.
fn stretch(
    ring: &[([usize; 2], [f32; 3])],
    inside: &[[usize; 2]],
    min: [usize; 2],
    size: [usize; 2],
) -> Vec<[f32; 3]> {
    if ring.is_empty() {
        // The spot is larger than the photo.
        return vec![[0.0; 3]; inside.len()];
    }
    let place = |at: [usize; 2]| [(at[0] - min[0]) as u32, (at[1] - min[1]) as u32];
    let known = ring.iter().map(|(at, value)| (place(*at), *value));
    let unknown: Vec<[u32; 2]> = inside.iter().map(|at| place(*at)).collect();
    solve(known.collect(), &unknown, size)
}

/// The same with a coarser version first, so that far ways are short. Pixels are red or black, like
/// the squares of a chessboard: each only depends on those of the other color, so that all
/// of one color can be calculated at once.
fn solve(
    known: Vec<([u32; 2], [f32; 3])>,
    unknown: &[[u32; 2]],
    size: [usize; 2],
) -> Vec<[f32; 3]> {
    let color = |at: [u32; 2]| ((at[0] + at[1]) % 2) as usize;
    let place = |at: [u32; 2]| at[1] as usize * size[0] + at[0] as usize;
    // Where each pixel is among those with its color.
    let mut index = vec![NOTHING; size[0] * size[1]];
    let mut values: [Vec<[f32; 3]>; 2] = Default::default();
    let mut places: [Vec<[u32; 2]>; 2] = Default::default();
    for (at, value) in &known {
        index[place(*at)] = values[color(*at)].len() as u32;
        values[color(*at)].push(*value);
    }
    let first = [values[0].len(), values[1].len()];

    let starts = match size[0].max(size[1]) > 6 {
        true => solve_coarser(&known, unknown, size),
        false => vec![[0.0; 3]; unknown.len()],
    };
    for (at, start) in unknown.iter().zip(starts) {
        index[place(*at)] = values[color(*at)].len() as u32;
        values[color(*at)].push(start);
        places[color(*at)].push(*at);
    }

    let next: [Vec<[u32; 4]>; 2] = places.each_ref().map(|places| {
        let next = |at: &[u32; 2]| {
            let (x, y) = (at[0] as usize, at[1] as usize);
            neighbors(x, y, size[0], size[1], place(*at))
                .map(|(exists, i)| if exists { index[i] } else { NOTHING })
        };
        places.par_iter().map(next).collect()
    });
    /// Goes further than to the average, which needs fewer steps.
    const FURTHER: f32 = 1.6;
    /// Fewer pixels are not worth another thread.
    const TOGETHER: usize = 4096;
    let steps = if unknown.len() < 2000 { 60 } else { 24 };
    for step in 0..2 * steps {
        let own = step % 2;
        let [red, black] = &mut values;
        let (own_values, others) = if own == 0 {
            (red, &*black)
        } else {
            (black, &*red)
        };
        own_values[first[own]..]
            .par_iter_mut()
            .zip(&next[own])
            .with_min_len(TOGETHER)
            .for_each(|(value, next)| {
                let mut sum = [0.0; 3];
                let mut count = 0.0;
                for i in next.iter().filter(|i| **i != NOTHING) {
                    let other = others[*i as usize];
                    for (sum, other) in sum.iter_mut().zip(other) {
                        *sum += other;
                    }
                    count += 1.0;
                }
                if count > 0.0 {
                    for (value, sum) in value.iter_mut().zip(sum) {
                        *value += FURTHER * (sum / count - *value);
                    }
                }
            });
    }
    let value = |at: &[u32; 2]| values[color(*at)][index[place(*at)] as usize];
    unknown.iter().map(value).collect()
}

fn solve_coarser(
    known: &[([u32; 2], [f32; 3])],
    unknown: &[[u32; 2]],
    size: [usize; 2],
) -> Vec<[f32; 3]> {
    let size = size.map(|v| v.div_ceil(2));
    let parent = |at: [u32; 2]| (at[1] / 2) as usize * size[0] + (at[0] / 2) as usize;
    let mut index = vec![NOTHING; size[0] * size[1]];
    let mut averages: Vec<([u32; 2], [f32; 3], f32)> = Vec::new();
    for (at, value) in known {
        let index = &mut index[parent(*at)];
        if *index == NOTHING {
            *index = averages.len() as u32;
            averages.push((at.map(|v| v / 2), [0.0; 3], 0.0));
        }
        let (_, sum, count) = &mut averages[*index as usize];
        for (sum, value) in sum.iter_mut().zip(value) {
            *sum += value;
        }
        *count += 1.0;
    }
    let known: Vec<([u32; 2], [f32; 3])> = (averages.iter())
        .map(|(at, sum, count)| (*at, sum.map(|sum| sum / count)))
        .collect();
    let mut coarse = Vec::new();
    for at in unknown {
        let index = &mut index[parent(*at)];
        if *index == NOTHING {
            *index = (known.len() + coarse.len()) as u32;
            coarse.push(at.map(|v| v / 2));
        }
    }
    let mut values: Vec<[f32; 3]> = known.iter().map(|(_, value)| *value).collect();
    values.extend(solve(known, &coarse, size));
    let value = |at: &[u32; 2]| values[index[parent(*at)] as usize];
    unknown.iter().map(value).collect()
}

/// Shrinks a photo by a whole factor, so that it is about as long as `wanted`. Also returns
/// its width and that factor. `convert` gets the light.
fn shrink<T: Send>(
    [width, height]: [usize; 2],
    color: impl Fn(usize) -> [f32; 3] + Sync,
    wanted: usize,
    convert: impl Fn([f32; 3]) -> T + Sync,
) -> (Vec<T>, usize, usize) {
    let factor = width
        .max(height)
        .div_ceil(wanted)
        .min(width.min(height))
        .max(1);
    let (columns, rows) = (width / factor, height / factor);
    let pixels = (0..columns * rows).into_par_iter().map(|i| {
        let (x, y) = (i % columns * factor, i / columns * factor);
        let mut sum = [0.0; 3];
        for y in y..y + factor {
            for x in x..x + factor {
                for (sum, value) in sum.iter_mut().zip(color(y * width + x)) {
                    *sum += value;
                }
            }
        }
        convert(sum.map(|sum| sum / (factor * factor) as f32))
    });
    (pixels.collect(), columns, factor)
}

/// A small copy of a photo, to find good sources.
#[derive(Debug, PartialEq)]
pub struct Small {
    width: usize,
    height: usize,
    /// Its size for a long edge of 1.
    scale: f64,
    /// Square roots of the light.
    colors: Vec<[f32; 3]>,
}

impl Small {
    /// `color` returns the light of a pixel.
    pub fn new(size: [usize; 2], color: impl Fn(usize) -> [f32; 3] + Sync) -> Self {
        const LONG_EDGE: usize = 1500;
        let (colors, width, factor) = shrink(size, color, LONG_EDGE, |light| light.map(root));
        Self {
            width,
            height: colors.len() / width,
            scale: size[0].max(size[1]) as f64 / factor as f64,
            colors,
        }
    }

    fn color(&self, place: [f64; 2]) -> Option<[f32; 3]> {
        let [x, y] = place.map(|v| v * self.scale);
        let inside = x >= 0.0 && y >= 0.0 && x < self.width as f64 && y < self.height as f64;
        inside.then(|| self.colors[y as usize * self.width + x as usize])
    }

    /// Ways to possible sources for a spot, the best one first. They are close, as light and
    /// texture are most similar there. The source should not touch other spots.
    pub fn sources(&self, spot: &Spot, others: &[Arc<Spot>]) -> Vec<[i32; 2]> {
        const DIRECTIONS: usize = 16;
        const RINGS: [f64; 3] = [1.05, 1.3, 1.6];
        const DISTANCES: [f64; 5] = [2.4, 3.2, 4.2, 6.0, 9.0];
        /// Worse than any difference of colors.
        const UNWANTED: f32 = 10.0;
        let path = spot.path();
        let is_line = path.len() > 1;
        let radius = spot.radius;
        // Some points along the path are enough.
        let count = path.len().min(12);
        let samples: Vec<[f64; 2]> = (0..count)
            .map(|i| path[i * (path.len() - 1) / (count - 1).max(1)])
            .collect();
        let circle = |count: usize, distance: f64| {
            (0..count).map(move |i| {
                let angle = i as f64 / count as f64 * std::f64::consts::TAU;
                [angle.cos() * distance, angle.sin() * distance]
            })
        };
        let spokes = if is_line { 8 } else { 24 };
        // For each sample, what is around the spot, and its average.
        let around: Vec<Vec<([f64; 2], [f32; 3])>> = (samples.iter())
            .map(|sample| {
                (RINGS.iter())
                    .flat_map(|ring| circle(spokes, ring * radius))
                    .map(|way| plus(*sample, way))
                    .filter(|at| !is_line || distance_to_path(*at, &path) > radius)
                    .filter_map(|at| Some((at, self.color(at)?)))
                    .collect()
            })
            .collect();
        let near: Vec<(&Arc<Spot>, Vec<[f64; 2]>)> = (others.iter())
            .filter(|other| other.touches(&path, 12.0 * radius))
            .map(|other| (other, other.path()))
            .collect();

        let distances = if is_line { 5 } else { 3 };
        let mut found: Vec<(f32, [i32; 2])> = Vec::new();
        for way in (DISTANCES[..distances].iter()).flat_map(|d| circle(DIRECTIONS, d * radius)) {
            let square = |a: [f32; 3], b: [f32; 3]| -> f32 {
                a.iter().zip(b).map(|(a, b)| (a - b) * (a - b)).sum()
            };
            let (mut edge, mut edges, mut middle, mut middles) = (0.0, 0.0_f32, 0.0, 0.0_f32);
            let mut unwanted = 0.0;
            for (sample, around) in samples.iter().zip(&around) {
                let mut average = [0.0; 3];
                for (at, color) in around {
                    if let Some(other) = self.color(plus(*at, way)) {
                        edge += square(*color, other);
                        edges += 1.0;
                    }
                    for (average, color) in average.iter_mut().zip(color) {
                        *average += color / around.len() as f32;
                    }
                }
                let source = plus(*sample, way);
                let inside = (circle(8, 0.2 * radius))
                    .chain(circle(8, 0.5 * radius))
                    .chain(circle(8, 0.8 * radius));
                for at in inside.map(|way| plus(source, way)) {
                    if let Some(color) = self.color(at) {
                        middle += square(color, average);
                        middles += 1.0;
                    }
                }
                let is_outside =
                    circle(4, radius).any(|way| self.color(plus(source, way)).is_none());
                let overlaps = distance_to_path(source, &path) < 2.0 * radius;
                let is_spot = (near.iter())
                    .any(|(other, path)| distance_to_path(source, path) < other.radius + radius);
                for problem in [is_outside, overlaps, is_spot] {
                    unwanted += UNWANTED * f32::from(problem);
                }
            }
            let score = edge / edges.max(1.0) + middle / middles.max(1.0) / 3.0 + unwanted;
            found.push((score, to_units(way)));
        }
        found.sort_by(|a, b| a.0.total_cmp(&b.0));
        found.into_iter().map(|(_, way)| way).collect()
    }
}

/// Dust on the sensor: a small, round and darker place.
#[derive(Clone, Debug)]
pub struct Dust {
    /// Like those of a `Spot`, but as parts of the long edge.
    pub place: [f64; 2],
    pub radius: f64,
    /// How much darker it is, in stops.
    pub strength: f32,
}

/// Fainter spots are not found.
pub const FAINTEST: f32 = 0.018;

/// Finds dust, the most visible first. `color` returns the light of a pixel.
pub fn find_dust(size: [usize; 2], color: impl Fn(usize) -> [f32; 3] + Sync) -> Vec<Dust> {
    const LONG_EDGE: usize = 3000;
    const MAX_COUNT: usize = 300;
    /// How much to blur the photo, and its surroundings as a part of the long edge. The
    /// second one finds larger and fainter spots, which would drown in the noise.
    const SCALES: [(f32, f32); 2] = [(1.2, 0.01), (4.0, 0.015)];

    let stops = |light: [f32; 3]| {
        let light = 0.2126 * light[0] + 0.7152 * light[1] + 0.0722 * light[2];
        [(light.max(0.0) + 1.0 / 4096.0).log2()]
    };
    let (light, width, factor) = shrink(size, &color, LONG_EDGE, stops);
    let long = width.max(light.len() / width) as f32;
    if width.min(light.len() / width) < 32 {
        return Vec::new();
    }
    let mut all: Vec<Dust> = (SCALES.into_iter())
        .flat_map(|(own, around)| {
            let light = blur(light.clone(), width, own);
            darker_places(&light, width, around * long)
        })
        .collect();
    let scale = factor as f64 / size[0].max(size[1]) as f64;
    for dust in &mut all {
        dust.place = dust.place.map(|v| v * scale);
        dust.radius *= scale;
    }
    // Most are found twice. The larger one also covers the soft edge.
    all.sort_by(|a, b| b.radius.total_cmp(&a.radius));
    all.retain(|dust| only_takes_light(size, &color, dust));
    let mut found: Vec<Dust> = Vec::new();
    for dust in all {
        let is_same = |other: &&mut Dust| length(minus(dust.place, other.place)) < other.radius;
        match found.iter_mut().find(is_same) {
            Some(other) => other.strength = other.strength.max(dust.strength),
            None => found.push(dust),
        }
    }
    found.sort_by(|a, b| b.strength.total_cmp(&a.strength));
    found.truncate(MAX_COUNT);
    found
}

/// Whether all colors are darker by the same amount, unlike for things in the photo.
fn only_takes_light(
    size: [usize; 2],
    color: impl Fn(usize) -> [f32; 3],
    Dust { place, radius, .. }: &Dust,
) -> bool {
    const TURNS: usize = 60;
    /// In stops, also for faint spots, as there is always some noise.
    const TOLERANCE: f32 = 0.03;
    let long = size[0].max(size[1]) as f64;
    // The average of circles with these radii.
    let average = |radii: [f64; 5]| {
        let (mut sum, mut count) = ([0.0_f32; 3], 0.0_f32);
        for (i, distance) in radii.into_iter().enumerate() {
            for turn in 0..TURNS {
                let angle = (turn as f64 + 0.2 * i as f64) / TURNS as f64 * std::f64::consts::TAU;
                let way = [angle.cos(), angle.sin()].map(|v| v * distance * radius);
                let [x, y] = plus(*place, way).map(|v| v * long);
                if x >= 0.0 && y >= 0.0 && x < size[0] as f64 && y < size[1] as f64 {
                    let color = color(y as usize * size[0] + x as usize);
                    for (sum, value) in sum.iter_mut().zip(color) {
                        *sum += value;
                    }
                    count += 1.0;
                }
            }
        }
        sum.map(|sum| sum / count.max(1.0))
    };
    let own = average([0.05, 0.12, 0.18, 0.24, 0.3]);
    let around = average([1.0, 1.05, 1.1, 1.15, 1.2]);
    let brightest = around.iter().copied().fold(0.0, f32::max);
    // Others are too dark to be compared, such as red in a deep blue sky.
    let darker = own
        .iter()
        .zip(around)
        .filter(|(_, around)| *around > 0.15 * brightest);
    let darker = darker.map(|(own, around)| (around / own.max(1e-6)).log2());
    let (low, high) = darker.fold((f32::MAX, f32::MIN), |(a, b), v| (a.min(v), b.max(v)));
    high - low < TOLERANCE + 0.3 * high.max(0.0)
}

/// Small round places that are darker than what is around them within `reach`. `light` is
/// in stops, and everything else in pixels.
fn darker_places(light: &[[f32; 1]], width: usize, reach: f32) -> Vec<Dust> {
    /// In stops. Structures like clouds and leaves are full of small dark places.
    const MAX_TEXTURE: f32 = 0.04;
    /// How much a spot has to stand out from the texture around it, at its edge and at
    /// its darkest place.
    const DISTINCT: [f32; 2] = [3.0, 4.5];
    /// Nothing can be told apart from noise, or seen, below that.
    const DARKEST: f32 = -8.0;
    /// As parts of the long edge.
    const SIZES: [f32; 2] = [0.0012, 0.02];

    let count = light.len();
    let height = count / width;
    let long = width.max(height) as f32;
    let around = blur(light.to_vec(), width, reach);
    let darker: Vec<f32> = (around.par_iter().zip(light))
        .map(|(around, own)| around[0] - own[0])
        .collect();
    let texture = darker.par_iter().map(|v| [v.abs()]).collect();
    let texture = blur(texture, width, 2.0 * reach);
    let mut left: Vec<bool> = (0..count)
        .into_par_iter()
        .map(|i| {
            darker[i] > FAINTEST.max(DISTINCT[0] * texture[i][0])
                && texture[i][0] < MAX_TEXTURE
                && light[i][0] > DARKEST
        })
        .collect();

    let mut found = Vec::new();
    for start in 0..count {
        if !left[start] {
            continue;
        }
        left[start] = false;
        let mut pixels = vec![start];
        let mut next = 0;
        while let Some(i) = pixels.get(next).copied() {
            next += 1;
            for (exists, other) in neighbors(i % width, i / width, width, height, i) {
                if exists && left[other] {
                    left[other] = false;
                    pixels.push(other);
                }
            }
        }
        let limits = |values: &dyn Fn(usize) -> usize| {
            let values = pixels.iter().map(|i| values(*i));
            let (low, high) = values.fold((usize::MAX, 0), |(a, b), v| (a.min(v), b.max(v)));
            (low as f32, (high - low + 1) as f32)
        };
        let ((left, across), (top, down)) = (limits(&|i| i % width), limits(&|i| i / width));
        let radius = across.max(down) / 2.0;
        let is_round = across.max(down) <= 1.8 * across.min(down)
            && pixels.len() as f32 >= 0.45 * across * down;
        let is_dust_size = (SIZES[0] * long..=SIZES[1] * long).contains(&radius);
        let is_distinct = (pixels.iter()).any(|i| darker[*i] > DISTINCT[1] * texture[*i][0]);
        if !is_round || !is_dust_size || !is_distinct {
            continue;
        }
        found.push(Dust {
            place: [left + across / 2.0, top + down / 2.0].map(f64::from),
            // Its soft edge is hardly darker, but should also go.
            radius: 1.9 * f64::from(radius),
            strength: (pixels.iter()).map(|i| darker[*i]).fold(0.0, f32::max),
        });
    }
    found
}

/// Spots that remove this dust, in the same order.
pub fn remove_dust(dust: &[Dust], small: &Small) -> Vec<Arc<Spot>> {
    let places: Vec<_> = dust.iter().map(|dust| (dust.place, dust.radius)).collect();
    let spots = remove_places(&places, Finding::Dust, small, |_, _| true);
    spots.into_iter().flatten().collect()
}

/// The same for anything else that was found. Places and radii are parts of the long edge.
/// `is_good` tells whether the pixels around a place can be used. `None` for those without any
/// good source nearby.
pub fn remove_places(
    places: &[([f64; 2], f64)],
    found: Finding,
    small: &Small,
    is_good: impl Fn([f64; 2], f64) -> bool + Sync,
) -> Vec<Option<Arc<Spot>>> {
    let spots: Vec<Arc<Spot>> = (places.iter())
        .map(|(place, radius)| {
            Arc::new(Spot {
                points: vec![to_units(*place)],
                source: [0; 2],
                radius: (radius.clamp(RADII[0], RADII[1]) * UNITS).round() / UNITS,
                softness: 20.0,
                strength: 100.0,
                method: Method::Heal,
                found: Some(found),
                fill: None,
            })
        })
        .collect();
    with_good_sources(&spots, small, is_good)
}

/// Gives each spot a new source, which none of the others touches.
pub fn with_sources(spots: &[Arc<Spot>], small: &Small) -> Vec<Arc<Spot>> {
    let spots = with_good_sources(spots, small, |_, _| true);
    spots.into_iter().flatten().collect()
}

fn with_good_sources(
    spots: &[Arc<Spot>],
    small: &Small,
    is_good: impl Fn([f64; 2], f64) -> bool + Sync,
) -> Vec<Option<Arc<Spot>>> {
    (spots.par_iter().enumerate())
        .map(|(i, spot)| {
            let others: Vec<Arc<Spot>> = (spots.iter().enumerate())
                .filter(|(other, _)| *other != i)
                .map(|(_, spot)| spot.clone())
                .collect();
            let sources = small.sources(spot, &others);
            let place = spot.path()[0];
            let good = |part: f64| {
                let is_good = |way: &&[i32; 2]| {
                    let way = way.map(|v| f64::from(v) / UNITS);
                    is_good(plus(place, way), part * spot.radius)
                };
                sources.iter().find(is_good)
            };
            // In a narrow place, at least most of it.
            let source = *good(1.0).or_else(|| good(0.6))?;
            Some(Arc::new(Spot {
                source,
                ..Spot::clone(spot)
            }))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [usize; 2] = [600, 400];

    fn photo(light: impl Fn(f32, f32) -> f32) -> Pixels {
        let colors: Vec<[f32; 3]> = (0..SIZE[0] * SIZE[1])
            .map(|i| [light((i % SIZE[0]) as f32, (i / SIZE[0]) as f32); 3])
            .collect();
        Pixels::new(&colors, SIZE[0])
    }

    /// The same every time, from -1 to 1.
    fn noise(x: f32, y: f32) -> f32 {
        let value = (x * 12.9898 + y * 78.233).sin() * 43758.547;
        2.0 * (value - value.floor()) - 1.0
    }

    /// All in pixels.
    fn spot(place: [f64; 2], radius: f64, way: [f64; 2]) -> Spot {
        Spot {
            points: vec![to_units(place.map(|v| v / 600.0))],
            source: to_units(way.map(|v| v / 600.0)),
            radius: radius / 600.0,
            softness: 0.0,
            strength: 100.0,
            method: Method::Heal,
            found: None,
            fill: None,
        }
    }

    fn list(spots: &[Spot]) -> Spots {
        spots.iter().cloned().map(Arc::new).collect()
    }

    fn canvas(pixels: Pixels) -> Canvas {
        Canvas {
            pixels,
            history: History::default(),
        }
    }

    fn at(pixels: &Pixels, x: usize, y: usize) -> f32 {
        pixels.color(y * pixels.width + x)[1]
    }

    /// The largest difference around a place.
    fn error(a: &Pixels, b: &Pixels, [x, y]: [usize; 2], reach: usize) -> f32 {
        (y - reach..=y + reach)
            .flat_map(|y| (x - reach..=x + reach).map(move |x| (x, y)))
            .map(|(x, y)| (at(a, x, y) - at(b, x, y)).abs())
            .fold(0.0, f32::max)
    }

    fn stain(x: f32, y: f32, [left, top]: [f32; 2], radius: f32) -> bool {
        (x - left).hypot(y - top) < radius
    }

    #[test]
    fn healed_gradients_have_no_visible_edge() {
        let sky = |x: f32, y: f32| 0.2 + 0.0005 * x + 0.0003 * y;
        let clean = photo(sky);
        let mut canvas = canvas(photo(|x, y| match stain(x, y, [300.0, 200.0], 15.0) {
            true => 0.01,
            false => sky(x, y),
        }));
        // The source is much darker.
        canvas.update(&list(&[spot([300.5, 200.5], 20.0, [-150.0, -90.0])]));
        let error = error(&canvas.pixels, &clean, [300, 200], 30);
        assert!(error < 0.003, "{error}");
    }

    #[test]
    fn healing_keeps_noise_and_copying_keeps_colors() {
        let grainy = |x: f32, y: f32| {
            let light = if x < 300.0 { 0.1_f32 } else { 0.4 };
            light + 0.05 * light.sqrt() * noise(x, y)
        };
        let clean = photo(grainy);
        let spread = |pixels: &Pixels, left: usize| {
            let values: Vec<f32> = (190..210)
                .flat_map(|y| (left..left + 20).map(move |x| (x, y)))
                .map(|(x, y)| at(pixels, x, y))
                .collect();
            let mean = values.iter().sum::<f32>() / values.len() as f32;
            let square = values.iter().map(|v| (v - mean).powi(2)).sum::<f32>();
            (mean, (square / values.len() as f32).sqrt())
        };
        let mut canvas = canvas(photo(grainy));
        let dark = spot([450.0, 200.0], 20.0, [-300.0, 0.0]);
        canvas.update(&list(std::slice::from_ref(&dark)));
        let ((mean, noise), (healed_mean, healed_noise)) =
            (spread(&clean, 440), spread(&canvas.pixels, 440));
        assert!((healed_mean / mean - 1.0).abs() < 0.03, "{healed_mean}");
        assert!((healed_noise / noise - 1.0).abs() < 0.15, "{healed_noise}");

        let copy = Spot {
            method: Method::Copy,
            ..dark
        };
        canvas.update(&list(&[copy]));
        assert_eq!(at(&canvas.pixels, 450, 200), at(&clean, 150, 200));
        assert_eq!(at(&canvas.pixels, 480, 200), at(&clean, 480, 200));
    }

    #[test]
    fn strength_and_softness_blend_with_the_photo() {
        let dark = |x: f32, y: f32| {
            if stain(x, y, [300.0, 200.0], 30.0) {
                0.1
            } else {
                0.5
            }
        };
        let result = |strength: f64, softness: f64| {
            let mut canvas = canvas(photo(dark));
            canvas.update(&list(&[Spot {
                strength,
                softness,
                method: Method::Copy,
                ..spot([300.5, 200.5], 20.0, [100.0, 0.0])
            }]));
            canvas.pixels
        };
        assert!((at(&result(100.0, 0.0), 300, 200) - 0.5).abs() < 1e-3);
        assert!((at(&result(50.0, 0.0), 300, 200) - 0.3).abs() < 1e-3);
        assert!((at(&result(0.0, 0.0), 300, 200) - 0.1).abs() < 1e-3);
        assert!((at(&result(100.0, 0.0), 315, 200) - 0.5).abs() < 1e-3);
        let soft = at(&result(100.0, 100.0), 310, 200);
        assert!((0.25..0.35).contains(&soft), "{soft}");
    }

    #[test]
    fn changes_give_the_same_result_as_starting_again_and_can_be_undone() {
        let textured = |x: f32, y: f32| 0.3 + 0.1 * noise(x, y) + 0.0002 * x;
        let original = photo(textured);
        // The second uses pixels of the first, the third covers both, and the last is far away.
        let a = spot([200.0, 200.0], 12.0, [40.0, 0.0]);
        let b = spot([230.0, 200.0], 10.0, [-30.0, 0.0]);
        let c = spot([215.0, 205.0], 15.0, [0.0, 60.0]);
        let d = spot([500.0, 100.0], 9.0, [30.0, 0.0]);
        let moved = spot([204.0, 200.0], 12.0, [40.0, 0.0]);
        let lists = [
            vec![&a],
            vec![&a, &b, &c, &d],
            vec![&moved, &b, &c, &d],
            vec![&b, &c, &d],
            vec![&b, &d],
            vec![],
            vec![&b, &d],
            vec![&d, &a, &b],
            vec![&a, &c, &d],
            vec![],
        ];
        let mut changing = canvas(photo(textured));
        for spots in &lists {
            let spots = list(&spots.iter().copied().cloned().collect::<Vec<Spot>>());
            let before = changing.pixels.colors.clone();
            let changed = changing.update(&spots);
            let mut fresh = canvas(photo(textured));
            fresh.update(&spots);
            assert!(changing.pixels.colors == fresh.pixels.colors, "{spots:?}");
            // Everything that is different is in what it returns.
            let areas = changed.areas();
            for (i, (old, new)) in before.iter().zip(&changing.pixels.colors).enumerate() {
                let (x, y) = (i % SIZE[0], i / SIZE[0]);
                let inside = |[left, top, width, height]: &[usize; 4]| {
                    (*left..left + width).contains(&x) && (*top..top + height).contains(&y)
                };
                assert!(old == new || areas.iter().any(inside));
            }
        }
        assert!(changing.pixels.colors == original.colors);
        assert!(changing.update(&Spots::default()).is_empty());
    }

    #[test]
    fn spots_at_the_edge_or_larger_than_the_photo_are_no_problem() {
        let mut canvas = canvas(photo(|_, _| 0.3));
        for place in [[0.0, 0.0], [600.0, 400.0], [300.0, -5.0], [900.0, 200.0]] {
            for way in [[50.0, 30.0], [-500.0, 0.0], [5000.0, 5000.0]] {
                canvas.update(&list(&[spot(place, 20.0, way)]));
                let same = |c: &[f16; 3]| c.iter().all(|v| (v.to_f32() - 0.3).abs() < 1e-2);
                assert!(canvas.pixels.colors.iter().all(same));
            }
        }
        let small = Small::new(SIZE, |i| canvas.pixels.color(i));
        let huge = Spot {
            radius: 0.9,
            ..spot([300.0, 200.0], 1.0, [10.0, 0.0])
        };
        assert!(!small.sources(&huge, &[]).is_empty());
        canvas.update(&list(&[huge]));
        assert!((at(&canvas.pixels, 300, 200) - 0.3).abs() < 1e-2);
    }

    #[test]
    fn painted_lines_are_removed_as_a_whole() {
        let sky = |x: f32, _: f32| 0.3 + 0.0003 * x;
        let clean = photo(sky);
        // A cable from one corner to the other.
        let mut canvas = canvas(photo(|x, y| match (y - x * 2.0 / 3.0).abs() < 3.0 {
            true => 0.02,
            false => sky(x, y),
        }));
        let small = Small::new(SIZE, |i| canvas.pixels.color(i));
        let mut line = spot([-5.0, -4.0], 6.0, [0.0; 2]);
        line.points.push(to_units([605.0 / 600.0, 404.0 / 600.0]));
        line.source = small.sources(&line, &[])[0];
        canvas.update(&list(&[line]));
        let error = error(&canvas.pixels, &clean, [300, 200], 199);
        assert!(error < 0.01, "{error}");
    }

    #[test]
    fn sources_avoid_edges_other_spots_and_the_border() {
        // Bright at the right.
        let pixels = photo(|x, _| if x < 330.0 { 0.2 } else { 0.8 });
        let small = Small::new(SIZE, |i| pixels.color(i));
        let own = spot([300.0, 200.0], 12.0, [0.0; 2]);
        let ways = small.sources(&own, &[]);
        let pixels = |way: [i32; 2]| way.map(|v| f64::from(v) / UNITS * 600.0);
        assert!(pixels(ways[0])[0] < 20.0, "{:?}", pixels(ways[0]));
        assert_eq!(ways.len(), 48);

        let other = spot(plus([300.0, 200.0], pixels(ways[0])), 12.0, [0.0; 2]);
        let next = small.sources(&own, &[Arc::new(other)])[0];
        assert!(length(minus(pixels(next), pixels(ways[0]))) > 20.0);

        let corner = small.sources(&spot([5.0, 5.0], 12.0, [0.0; 2]), &[])[0];
        let [x, y] = pixels(corner);
        assert!(x >= 6.0 && y >= 6.0, "{x} {y}");
    }

    #[test]
    fn finds_dust_in_the_sky_but_not_in_structures() {
        let size = [1500, 1000];
        let dust = [
            ([300.0, 200.0], 9.0),
            ([900.0, 150.0], 14.0),
            ([700.0, 420.0], 6.0),
        ];
        let light = |i: usize, dusty: bool| {
            let (x, y) = ((i % 1500) as f32, (i / 1500) as f32);
            let mut light = 0.3 + 0.0002 * y + 0.004 * noise(x, y);
            if y > 600.0 {
                // Leaves.
                let spots = (x / 7.0).sin() * (y / 6.0).sin();
                light = 0.2 * (0.9 * spots).exp2();
            }
            for ([left, top], radius) in dust.iter().filter(|_| dusty) {
                let away = (x - left).hypot(y - top) / radius;
                light *= 1.0 - 0.15 * (1.0 - away * away).max(0.0).sqrt();
            }
            [light; 3]
        };
        assert!(find_dust(size, |i| light(i, false)).is_empty());
        // Something in the photo has another color.
        let berries = |i: usize| {
            let (own, around) = (light(i, true), light(i, false));
            [own[0] * own[0] / around[0], own[1], around[2]]
        };
        assert!(find_dust(size, berries).is_empty());
        let found = find_dust(size, |i| light(i, true));
        assert_eq!(found.len(), dust.len(), "{found:?}");
        for ([x, y], radius) in dust {
            let near = |dust: &&Dust| {
                let away = minus(dust.place, [x, y].map(|v| f64::from(v) / 1500.0));
                length(away) * 1500.0 < 2.0
            };
            let dust = found.iter().find(near).unwrap();
            assert!(dust.radius * 1500.0 > f64::from(radius), "{dust:?}");
        }

        let small = Small::new(size, |i| light(i, true));
        let mut colors: Vec<[f32; 3]> = (0..1500 * 1000).map(|i| light(i, true)).collect();
        apply(
            &mut colors,
            1500,
            &remove_dust(&found, &small).into_iter().collect(),
        );
        assert!(find_dust(size, |i| colors[i]).is_empty());
    }

    /// `cargo test --release heal_speed -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn heal_speed() {
        let colors: Vec<[f32; 3]> = (0..6000 * 4000)
            .map(|i| [(i % 977) as f32 / 977.0; 3])
            .collect();
        let pixels = Pixels::new(&colors, 6000);
        let time = |name: &str, act: &mut dyn FnMut()| {
            let start = std::time::Instant::now();
            act();
            println!("{name}: {:?}", start.elapsed());
        };
        time("dust", &mut || {
            drop(find_dust([6000, 4000], |i| pixels.color(i)))
        });
        time("small copy", &mut || {
            drop(Small::new([6000, 4000], |i| pixels.color(i)))
        });
        let small = Small::new([6000, 4000], |i| pixels.color(i));
        for radius in [15.0, 40.0, 120.0, 300.0, 600.0] {
            let mut spot = Spot {
                points: vec![[50000, 30000]],
                radius: radius / 6000.0,
                ..spot([0.0; 2], 1.0, [0.0; 2])
            };
            time("source", &mut || spot.source = small.sources(&spot, &[])[0]);
            let spot = Arc::new(spot);
            time(&format!("radius {radius}"), &mut || {
                drop(replace(&pixels, &spot))
            });
        }
        let long = Arc::new(Spot {
            points: vec![[0, 0], [100_000, 66_000]],
            radius: 20.0 / 6000.0,
            ..spot([0.0; 2], 1.0, [500.0, 0.0])
        });
        time("across the photo", &mut || drop(replace(&pixels, &long)));
    }
}
