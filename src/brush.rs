//! Masks that are painted with a brush.
//!
//! They are kept as strokes, so that they are small, fit any size of the photo, and each
//! stroke can be undone. A `Raster` turns them into pixels.

use std::{io::Cursor, sync::Arc};

use base64::{Engine, engine::general_purpose::STANDARD};
use eframe::egui::Vec2;
use rayon::prelude::*;

/// Places are whole numbers in the file; this one is the right or lower edge.
const UNITS: f64 = 1e5;
/// How far strokes can reach beyond the photo, in photos.
const FARTHEST: f64 = 2.0;
/// As parts of the long edge of the photo.
const RADII: [f64; 2] = [0.001, 0.3];
/// Distance of the points of a stroke, as a part of its radius.
const SPACING: f64 = 0.08;

/// The largest mask that can be in a file, in pixels.
const MAX_FOUND: usize = 8192;

/// An area that a neural network has found. It is kept as pixels, so that the photo stays
/// the same on another computer, or with a newer network.
#[derive(PartialEq, Eq)]
pub struct Found {
    /// Of the mask for the whole photo.
    whole: [usize; 2],
    /// The part with pixels; all others are empty.
    area: Area,
    pixels: Vec<u8>,
    /// The pixels as a PNG file in Base64.
    text: String,
    /// See `ellipse`.
    ellipse: [[u32; 2]; 2],
}

impl std::fmt::Debug for Found {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Found({:?} of {:?})", self.area, self.whole)
    }
}

impl Found {
    /// From the mask of a whole photo; `None` if it is empty.
    pub fn new(mask: &[u8], whole: [usize; 2]) -> Option<Self> {
        let used = |(i, _): (usize, &u8)| [i % whole[0], i / whole[0]];
        let used = mask.iter().enumerate().filter(|(_, v)| **v > 0).map(used);
        let area = used.fold(None, |area: Option<Area>, [x, y]| {
            let pixel = Area {
                min: [x, y],
                max: [x + 1, y + 1],
            };
            Some(area.map_or(pixel, |area| area.union(pixel)))
        })?;
        let rows = mask.chunks_exact(whole[0]);
        let rows = rows.skip(area.min[1]).take(area.height());
        let pixels: Vec<u8> = rows
            .flat_map(|row| &row[area.min[0]..area.max[0]])
            .copied()
            .collect();
        let mut file = Vec::new();
        let mut encoder = png::Encoder::new(&mut file, area.width() as u32, area.height() as u32);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&pixels).ok()?;
        writer.finish().ok()?;
        Some(Self {
            whole,
            area,
            ellipse: ellipse(&pixels, area),
            pixels,
            text: STANDARD.encode(file),
        })
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    /// Where the pixels start, and the size of the whole mask.
    pub fn place(&self) -> [[usize; 2]; 2] {
        [self.area.min, self.whole]
    }

    /// The other way round; `None` if it makes no sense.
    pub fn parse(text: &str, [min, whole]: [[usize; 2]; 2]) -> Option<Self> {
        if whole.iter().any(|size| !(1..=MAX_FOUND).contains(size)) {
            return None;
        }
        let file = STANDARD.decode(text).ok()?;
        let mut reader = png::Decoder::new(Cursor::new(file)).read_info().ok()?;
        let info = reader.info();
        let size = [info.width as usize, info.height as usize];
        let is_gray =
            (info.color_type, info.bit_depth) == (png::ColorType::Grayscale, png::BitDepth::Eight);
        let max = [0, 1].map(|i| min[i].saturating_add(size[i]));
        if !is_gray || max[0] > whole[0] || max[1] > whole[1] {
            return None;
        }
        let mut pixels = vec![0; size[0] * size[1]];
        reader.next_frame(&mut pixels).ok()?;
        let area = Area { min, max };
        Some(Self {
            whole,
            area,
            ellipse: ellipse(&pixels, area),
            pixels,
            text: text.to_owned(),
        })
    }

    /// The middle of an ellipse around it, and how far it reaches to the right and down, as parts of
    /// the whole mask. A few pixels elsewhere do not matter.
    fn ellipse(&self) -> [[f32; 2]; 2] {
        (self.ellipse).map(|v| [0, 1].map(|i| v[i] as f32 / 16.0 / self.whole[i] as f32))
    }

    fn at(&self, x: isize, y: isize) -> f32 {
        let place = [x, y].map(|v| usize::try_from(v).unwrap_or(usize::MAX));
        let inside = |i: usize| (self.area.min[i]..self.area.max[i]).contains(&place[i]);
        if !inside(0) || !inside(1) {
            return 0.0;
        }
        let [x, y] = [0, 1].map(|i| place[i] - self.area.min[i]);
        f32::from(self.pixels[y * self.area.width() + x])
    }

    /// The corners of the part with pixels, as parts of the whole mask.
    pub fn corners(&self) -> [[f64; 2]; 2] {
        let corner = |at: [usize; 2]| [0, 1].map(|i| at[i] as f64 / self.whole[i] as f64);
        [corner(self.area.min), corner(self.area.max)]
    }

    /// Divides that part into this many columns and rows, and tells how much of each is covered,
    /// from 0 to 1.
    fn cells(&self, [columns, rows]: [usize; 2]) -> Vec<f32> {
        let size = [self.area.width(), self.area.height()];
        let cell = |i: usize| {
            let range = |at: usize, count: usize, size: usize| {
                let start = at * size / count;
                start..((at + 1) * size / count).max(start + 1)
            };
            let across = range(i % columns, columns, size[0]);
            let sum = |y: usize| {
                let row = &self.pixels[y * size[0]..][across.clone()];
                row.iter().map(|v| f32::from(*v)).sum::<f32>()
            };
            let down = range(i / columns, rows, size[1]);
            let count = (across.len() * down.len()) as f32;
            down.map(sum).sum::<f32>() / count / 255.0
        };
        (0..columns * rows).map(cell).collect()
    }

    /// The pixel of a mask with another size.
    fn scaled(&self, place: [usize; 2], size: [usize; 2]) -> u8 {
        if size == self.whole {
            return self.at(place[0] as isize, place[1] as isize) as u8;
        }
        let at =
            [0, 1].map(|i| (place[i] as f32 + 0.5) * self.whole[i] as f32 / size[i] as f32 - 0.5);
        let [x, y] = at.map(|v| v.floor() as isize);
        let [right, down] = at.map(|v| v - v.floor());
        let row = |y| self.at(x, y) * (1.0 - right) + self.at(x + 1, y) * right;
        (row(y) * (1.0 - down) + row(y + 1) * down + 0.5) as u8
    }
}

/// The middle and the reach in 16ths of a pixel.
fn ellipse(pixels: &[u8], area: Area) -> [[u32; 2]; 2] {
    let (mut count, mut sum, mut squares) = (0.0_f64, [0.0; 2], [0.0; 2]);
    for (i, _) in pixels.iter().enumerate().filter(|(_, v)| **v > 127) {
        let at = [i % area.width(), i / area.width()].map(|v| v as f64 + 0.5);
        count += 1.0;
        for i in 0..2 {
            sum[i] += at[i];
            squares[i] += at[i] * at[i];
        }
    }
    let count = count.max(1.0);
    let middle = sum.map(|sum| sum / count);
    // It reaches twice as far as the standard deviation.
    let reach = [0, 1].map(|i| 2.0 * (squares[i] / count - middle[i] * middle[i]).max(0.0).sqrt());
    let middle = [0, 1].map(|i| middle[i] + area.min[i] as f64);
    [middle, reach].map(|v| v.map(|v| (16.0 * v).round() as u32))
}

/// What a found area is, if a layer has several that can be turned off.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Part {
    Face,
    Body,
    /// The skin below the eyes. Its mask has `BELOW_EYES` where that is as bright as the cheek, and
    /// more where it is darker.
    BelowEyes,
}

/// Also in the shader.
pub const BELOW_EYES: f32 = 0.5;

impl Part {
    pub const ALL: [Self; 3] = [Self::Face, Self::Body, Self::BelowEyes];

    pub fn name(self) -> &'static str {
        match self {
            Self::Face => "Face",
            Self::Body => "Body",
            Self::BelowEyes => "Below the eyes",
        }
    }
}

/// One movement with the brush, or something that was found.
#[derive(Clone, PartialEq, Debug)]
pub struct Stroke {
    /// In the upright photo with a corrected lens, before it is cropped. See `UNITS`.
    points: Vec<[i32; 2]>,
    /// As a part of the long edge of the photo.
    pub radius: f64,
    /// How much of the radius fades out, from 0 to 100.
    pub softness: f64,
    /// From 0 to 100.
    pub strength: f64,
    pub erase: bool,
    /// Then there are no points.
    pub found: Option<Arc<Found>>,
    pub part: Option<Part>,
    /// Has no effect, until the user turns it on.
    pub hidden: bool,
}

/// The first point, and the way from each one to the next. Much shorter than JSON.
pub fn points_to_text(points: &[[i32; 2]]) -> String {
    let mut last = [0; 2];
    let mut text = String::new();
    for point in points {
        if !text.is_empty() {
            text.push(' ');
        }
        text += &format!("{} {}", point[0] - last[0], point[1] - last[1]);
        last = *point;
    }
    text
}

/// The other way round. Numbers stay within `limit`; `None` if it is not such a text.
pub fn points_from_text(text: &str, limit: i32) -> Option<Vec<[i32; 2]>> {
    let numbers: Option<Vec<i32>> = text
        .split_ascii_whitespace()
        .map(|number| number.parse().ok())
        .collect();
    let mut last = [0_i32; 2];
    let (pairs, rest) = numbers.as_deref()?.as_chunks::<2>();
    let points = pairs.iter().map(|change| {
        for (last, change) in last.iter_mut().zip(change) {
            *last = last.saturating_add(*change).clamp(-limit, limit);
        }
        last
    });
    rest.is_empty().then(|| points.collect())
}

fn to_units(place: [f64; 2]) -> [i32; 2] {
    place.map(|v| (v.clamp(-FARTHEST, FARTHEST) * UNITS).round() as i32)
}

impl Stroke {
    /// Keeps everything within what is possible; `None` without any points or numbers.
    fn limited(self) -> Option<Self> {
        let numbers = [self.radius, self.softness, self.strength];
        let is_empty = self.points.is_empty() && self.found.is_none();
        (!is_empty && numbers.iter().all(|v| v.is_finite())).then(|| Self {
            radius: self.radius.clamp(RADII[0], RADII[1]),
            softness: self.softness.clamp(0.0, 100.0),
            strength: self.strength.clamp(0.0, 100.0),
            ..self
        })
    }

    /// From a text made by `points_text`.
    pub fn parse(
        points: &str,
        radius: f64,
        softness: f64,
        strength: f64,
        erase: bool,
    ) -> Option<Self> {
        let stroke = Self {
            points: points_from_text(points, (FARTHEST * UNITS) as i32)?,
            radius,
            softness,
            strength,
            erase,
            found: None,
            part: None,
            hidden: false,
        };
        stroke.limited()
    }

    pub fn from_found(found: Arc<Found>, erase: bool) -> Self {
        Self {
            points: Vec::new(),
            radius: 0.0,
            softness: 0.0,
            strength: 100.0,
            erase,
            found: Some(found),
            part: None,
            hidden: false,
        }
    }

    /// The same for a part of a person.
    pub fn from_part(found: Arc<Found>, erase: bool, part: Option<Part>, hidden: bool) -> Self {
        Self {
            part,
            hidden,
            ..Self::from_found(found, erase)
        }
    }

    pub fn points_text(&self) -> String {
        points_to_text(&self.points)
    }

    /// Whether this is `old` with more points at the end.
    fn continues(&self, old: &Self) -> bool {
        let same = |a: &Self, b: &Self| {
            (a.radius, a.softness, a.strength, a.erase)
                == (b.radius, b.softness, b.strength, b.erase)
        };
        let is_painted = self.found.is_none() && old.found.is_none();
        is_painted && same(self, old) && self.points.starts_with(&old.points)
    }
}

/// All strokes of a mask, the first one first. Copies are cheap.
#[derive(Clone, Default, Debug)]
pub struct Strokes(Arc<Vec<Arc<Stroke>>>);

fn is_same(a: &Arc<Stroke>, b: &Arc<Stroke>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

impl PartialEq for Strokes {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
            || self.0.len() == other.0.len()
                && self.0.iter().zip(&*other.0).all(|(a, b)| is_same(a, b))
    }
}

impl FromIterator<Stroke> for Strokes {
    fn from_iter<T: IntoIterator<Item = Stroke>>(strokes: T) -> Self {
        Self(Arc::new(strokes.into_iter().map(Arc::new).collect()))
    }
}

impl Strokes {
    pub fn iter(&self) -> impl Iterator<Item = &Stroke> {
        self.0.iter().map(|stroke| &**stroke)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// Whether a part is on; `None` if it does not exist.
    pub fn shows(&self, part: Part) -> Option<bool> {
        let stroke = self.iter().find(|stroke| stroke.part == Some(part));
        stroke.map(|stroke| !stroke.hidden)
    }

    pub fn show(&mut self, part: Part, shown: bool) {
        let strokes = Arc::make_mut(&mut self.0).iter_mut();
        for stroke in strokes.filter(|stroke| stroke.part == Some(part)) {
            Arc::make_mut(stroke).hidden = !shown;
        }
    }

    /// An ellipse around the face, if the mask has one that is shown: its middle and its reach, from 0
    /// to 1.
    pub fn face(&self) -> Option<[[f32; 2]; 2]> {
        let is_face = |stroke: &&Stroke| stroke.part == Some(Part::Face) && !stroke.hidden;
        Some(self.iter().find(is_face)?.found.as_ref()?.ellipse())
    }

    /// The corners of a part, from 0 to 1, and how much it covers of these columns and rows in
    /// between. Rather of the face, as its color matters most.
    pub fn cells_of_part(&self, count: [usize; 2]) -> Option<([[f64; 2]; 2], Vec<f32>)> {
        let found = |part: Part| {
            let stroke = self.iter().find(|stroke| stroke.part == Some(part));
            stroke?.found.as_ref()
        };
        let found = Part::ALL.into_iter().find_map(found)?;
        Some((found.corners(), found.cells(count)))
    }

    pub fn push(&mut self, stroke: Stroke) {
        Arc::make_mut(&mut self.0).push(Arc::new(stroke));
    }

    /// Adds a point to the last stroke, unless it is too close to the one before.
    /// `size` is the one of the photo.
    pub fn extend(&mut self, place: [f64; 2], size: Vec2) {
        // Undo may have removed the one that was being painted.
        let Some(stroke) = self.0.last().filter(|stroke| stroke.found.is_none()) else {
            return;
        };
        let point = to_units(place);
        if let Some(last) = stroke.points.last() {
            let long = f64::from(size.max_elem());
            let away = |i: usize| {
                f64::from(point[i] - last[i]) / UNITS * f64::from([size.x, size.y][i]) / long
            };
            if away(0).hypot(away(1)) < (stroke.radius * SPACING).max(3e-4) {
                return;
            }
        }
        if let Some(stroke) = Arc::make_mut(&mut self.0).last_mut() {
            Arc::make_mut(stroke).points.push(point);
        }
    }
}

/// How the user paints at the moment; the same for all photos.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Brush {
    /// From 0 to 100, like the others.
    pub size: f64,
    pub softness: f64,
    pub strength: f64,
    pub erase: bool,
    /// Clicks look for objects, instead of painting.
    pub click: bool,
}

impl Default for Brush {
    fn default() -> Self {
        Self {
            size: 40.0,
            softness: 50.0,
            strength: 100.0,
            erase: false,
            click: false,
        }
    }
}

impl Brush {
    /// As a part of the long edge of the photo. Finer for small brushes.
    pub fn radius(&self) -> f64 {
        let part = self.size / 100.0;
        let radius = RADII[0] + (RADII[1] - RADII[0]) * part * part;
        (radius * UNITS).round() / UNITS
    }

    pub fn resize(&mut self, change: f64) {
        self.size = (self.size + change).round().clamp(0.0, 100.0);
    }

    /// Starts a new stroke at a place in the photo.
    pub fn start(&self, strokes: &mut Strokes, place: [f64; 2], erase: bool) {
        strokes.push(Stroke {
            points: vec![to_units(place)],
            radius: self.radius(),
            softness: self.softness,
            strength: self.strength,
            erase,
            found: None,
            part: None,
            hidden: false,
        });
    }
}

/// Columns and rows: the first ones, and the first ones that are no longer part of it.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Area {
    pub min: [usize; 2],
    pub max: [usize; 2],
}

impl Area {
    pub fn width(&self) -> usize {
        self.max[0] - self.min[0]
    }

    pub fn height(&self) -> usize {
        self.max[1] - self.min[1]
    }

    fn union(self, other: Self) -> Self {
        Self {
            min: [0, 1].map(|i| self.min[i].min(other.min[i])),
            max: [0, 1].map(|i| self.max[i].max(other.max[i])),
        }
    }
}

/// The pixels of a mask. Only draws what has changed since the last time.
pub struct Raster {
    size: [usize; 2],
    /// What is there without any strokes.
    start: u8,
    /// Those that have been drawn.
    strokes: Vec<Arc<Stroke>>,
    /// Whether the last one is only in `cover`, as it may still go on.
    is_open: bool,
    /// The mask of all other strokes.
    below: Vec<u8>,
    /// Where the last stroke is, for a strength of 100.
    cover: Vec<u8>,
}

impl Raster {
    /// For a photo of this size, but with at most `long_edge` pixels.
    pub fn new(photo: Vec2, long_edge: usize) -> Self {
        Self::starting_with(0, photo, long_edge)
    }

    /// The same, but the strokes are painted on a mask that is not empty.
    pub fn starting_with(start: u8, photo: Vec2, long_edge: usize) -> Self {
        let scale = (long_edge as f32 / photo.max_elem()).min(1.0);
        let size = [photo.x, photo.y].map(|v| ((v * scale).round() as usize).max(1));
        Self {
            size,
            start,
            strokes: Vec::new(),
            is_open: false,
            below: vec![start; size[0] * size[1]],
            cover: vec![0; size[0] * size[1]],
        }
    }

    pub fn size(&self) -> [usize; 2] {
        self.size
    }

    pub fn whole(&self) -> Area {
        Area {
            min: [0; 2],
            max: self.size,
        }
    }

    /// Returns what has changed, if anything.
    pub fn update(&mut self, strokes: &Strokes) -> Option<Area> {
        let new = &*strokes.0;
        let pairs = self.strokes.iter().zip(new);
        let same = pairs.take_while(|(a, b)| is_same(a, b)).count();
        let finished = self.strokes.len() - usize::from(self.is_open);
        let mut changed: Option<Area> = None;
        if same < finished {
            // Something in the middle was removed, such as by undoing twice.
            self.strokes.clear();
            self.is_open = false;
            self.below.fill(self.start);
            self.cover.fill(0);
            changed = Some(self.whole());
        } else if same < self.strokes.len() {
            let old = self.strokes[same].clone();
            match new.get(same) {
                Some(longer) if longer.continues(&old) => {
                    changed = self.draw(longer, old.points.len() - 1);
                    self.strokes[same] = longer.clone();
                }
                _ => {
                    changed = self.area(&old, 0);
                    self.clear_cover(changed);
                    self.strokes.truncate(same);
                    self.is_open = false;
                }
            }
        }
        for stroke in &new[self.strokes.len()..] {
            self.finish_last();
            let drawn = self.draw(stroke, 0);
            self.strokes.push(stroke.clone());
            self.is_open = true;
            changed = match (changed, drawn) {
                (Some(a), Some(b)) => Some(a.union(b)),
                (a, b) => a.or(b),
            };
        }
        changed
    }

    /// The mask in an area, row by row.
    pub fn pixels(&self, area: Area) -> Vec<u8> {
        let last = self.strokes.last().filter(|_| self.is_open);
        let mut pixels = vec![0; area.width() * area.height()];
        let rows = pixels.par_chunks_exact_mut(area.width().max(1));
        rows.enumerate().for_each(|(row, pixels)| {
            let start = (area.min[1] + row) * self.size[0] + area.min[0];
            let row = start..start + pixels.len();
            pixels.copy_from_slice(&self.below[row.clone()]);
            if let Some(stroke) = last {
                for (pixel, cover) in pixels.iter_mut().zip(&self.cover[row]) {
                    *pixel = combine(*pixel, *cover, stroke);
                }
            }
        });
        pixels
    }

    fn finish_last(&mut self) {
        if !std::mem::take(&mut self.is_open) {
            return;
        }
        let Some(stroke) = self.strokes.last().cloned() else {
            return;
        };
        let Some(area) = self.area(&stroke, 0) else {
            return;
        };
        let width = self.size[0];
        let rows = area.min[1] * width..area.max[1] * width;
        let below = self.below[rows.clone()].par_chunks_exact_mut(width);
        let cover = self.cover[rows].par_chunks_exact_mut(width);
        below.zip(cover).for_each(|(below, cover)| {
            let columns = area.min[0]..area.max[0];
            for (below, cover) in below[columns.clone()].iter_mut().zip(&mut cover[columns]) {
                *below = combine(*below, *cover, &stroke);
                *cover = 0;
            }
        });
    }

    fn clear_cover(&mut self, area: Option<Area>) {
        let Some(area) = area else {
            return;
        };
        for y in area.min[1]..area.max[1] {
            let start = y * self.size[0];
            self.cover[start + area.min[0]..start + area.max[0]].fill(0);
        }
    }

    fn radius(&self, stroke: &Stroke) -> f32 {
        let long = self.size[0].max(self.size[1]) as f32;
        // Smaller ones would fall between the pixels.
        (stroke.radius as f32 * long).max(0.75)
    }

    /// In pixels, from this point on.
    fn points(&self, stroke: &Stroke, first: usize) -> Vec<[f32; 2]> {
        let place = |point: &[i32; 2]| {
            [0, 1].map(|i| (f64::from(point[i]) / UNITS * self.size[i] as f64) as f32)
        };
        stroke.points[first..].iter().map(place).collect()
    }

    /// What a stroke can reach from this point on; `None` if that is outside.
    fn area(&self, stroke: &Stroke, first: usize) -> Option<Area> {
        if stroke.hidden {
            return None;
        }
        if let Some(found) = &stroke.found {
            let scale = |i: usize| self.size[i] as f32 / found.whole[i] as f32;
            // Pixels in between are mixed, so it reaches a bit further.
            let min = |i| {
                ((found.area.min[i] as f32 - 1.0) * scale(i))
                    .floor()
                    .max(0.0)
            };
            let max = |i| ((found.area.max[i] as f32 + 1.0) * scale(i)).ceil();
            return Some(Area {
                min: [0, 1].map(|i| min(i) as usize),
                max: [0, 1].map(|i| (max(i) as usize).min(self.size[i])),
            });
        }
        let points = self.points(stroke, first);
        let radius = self.radius(stroke);
        let edge = |i: usize, side: f32| {
            let values = points.iter().map(|point| side * point[i]);
            let farthest = values.fold(f32::NEG_INFINITY, f32::max) + radius;
            (side * farthest).clamp(0.0, self.size[i] as f32)
        };
        let area = Area {
            min: [0, 1].map(|i| edge(i, -1.0).floor() as usize),
            max: [0, 1].map(|i| edge(i, 1.0).ceil() as usize),
        };
        (area.min[0] < area.max[0] && area.min[1] < area.max[1]).then_some(area)
    }

    /// Adds a stroke to `cover`, from this point on.
    fn draw(&mut self, stroke: &Stroke, first: usize) -> Option<Area> {
        let area = self.area(stroke, first)?;
        if let Some(found) = &stroke.found {
            let size = self.size;
            let rows = &mut self.cover[area.min[1] * size[0]..area.max[1] * size[0]];
            let rows = rows.par_chunks_exact_mut(size[0]).enumerate();
            rows.for_each(|(row, pixels)| {
                for x in area.min[0]..area.max[0] {
                    pixels[x] = found.scaled([x, area.min[1] + row], size);
                }
            });
            return Some(area);
        }
        let points = self.points(stroke, first);
        let radius = self.radius(stroke);
        // At least one pixel, or the edge would look jagged.
        let soft = (stroke.softness as f32 / 100.0 * radius)
            .max(1.0)
            .min(radius);
        let single = [[points[0]; 2]];
        let lines: Vec<[[f32; 2]; 2]> = points.windows(2).map(|w| [w[0], w[1]]).collect();
        let lines = if lines.is_empty() {
            &single
        } else {
            &lines[..]
        };
        let width = self.size[0];
        let rows = &mut self.cover[area.min[1] * width..area.max[1] * width];
        let columns = area.min[0]..area.max[0];
        // The squared distance to the closest line. Only simple steps for each line, which
        // the compiler can do for several pixels at once.
        let buffer = || vec![0.0_f32; columns.len()];
        rows.par_chunks_exact_mut(width).enumerate().for_each_init(
            buffer,
            |distances, (row, pixels)| {
                let y = (area.min[1] + row) as f32 + 0.5;
                distances.fill(f32::INFINITY);
                for [a, b] in lines {
                    let (top, bottom) = (a[1].min(b[1]) - radius, a[1].max(b[1]) + radius);
                    if y < top || y > bottom {
                        continue;
                    }
                    let column = |x: f32| (x.max(0.0) as usize).clamp(columns.start, columns.end);
                    let left = column(a[0].min(b[0]) - radius);
                    let right = column((a[0].max(b[0]) + radius).ceil());
                    let along = [b[0] - a[0], b[1] - a[1]];
                    let length = (along[0] * along[0] + along[1] * along[1]).max(1e-9);
                    let part = [along[0] / length, along[1] / length];
                    let down = y - a[1];
                    let start = left as f32 + 0.5 - a[0];
                    let distances = &mut distances[left - columns.start..right - columns.start];
                    for (i, closest) in distances.iter_mut().enumerate() {
                        let right = start + i as u32 as f32;
                        let at = (right * part[0] + down * part[1]).clamp(0.0, 1.0);
                        let away = [right - at * along[0], down - at * along[1]];
                        let distance = away[0] * away[0] + away[1] * away[1];
                        *closest = if distance < *closest {
                            distance
                        } else {
                            *closest
                        };
                    }
                }
                for (pixel, distance) in pixels[columns.clone()].iter_mut().zip(distances) {
                    if *distance < radius * radius {
                        let t = ((radius - distance.sqrt()) / soft).min(1.0);
                        let cover = (t * t * (3.0 - 2.0 * t) * 255.0 + 0.5) as u8;
                        *pixel = (*pixel).max(cover);
                    }
                }
            },
        );
        Some(area)
    }
}

/// A stroke is even where it crosses itself, but several strokes add up.
fn combine(below: u8, cover: u8, stroke: &Stroke) -> u8 {
    let part = f32::from(cover) * stroke.strength as f32 / 100.0 / 255.0;
    let target = if stroke.erase { 0.0 } else { 255.0 };
    let below = f32::from(below);
    // Faster than `round`, and the same, as it is never negative.
    (below + (target - below) * part + 0.5) as u8
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ellipse_is_around_most_of_it() {
        let is_inside = |x: f32, y: f32| ((x - 60.0) / 20.0).hypot((y - 50.0) / 30.0) < 1.0;
        let mut mask: Vec<u8> = (0..200 * 100)
            .map(|i| is_inside((i % 200) as f32 + 0.5, (i / 200) as f32 + 0.5))
            .map(|inside| if inside { 255 } else { 0 })
            .collect();
        // Something faint far away.
        mask[20 * 200 + 190] = 100;
        let found = Found::new(&mask, [200, 100]).unwrap();
        let expected = [[0.3, 0.5], [0.1, 0.3]];
        for (found, expected) in found
            .ellipse()
            .iter()
            .flatten()
            .zip(expected.iter().flatten())
        {
            assert!((found - expected).abs() < 0.005, "{found} {expected}");
        }
        let again = Found::parse(found.text(), found.place()).unwrap();
        assert_eq!(again, found);
    }
    use eframe::egui::vec2;

    const PHOTO: Vec2 = vec2(6000.0, 4000.0);

    fn hard(size: f64) -> Brush {
        Brush {
            size,
            softness: 0.0,
            ..Default::default()
        }
    }

    fn paint(strokes: &mut Strokes, brush: Brush, places: &[[f64; 2]]) {
        brush.start(strokes, places[0], brush.erase);
        for place in &places[1..] {
            strokes.extend(*place, PHOTO);
        }
    }

    fn drawn(strokes: &Strokes) -> Raster {
        let mut raster = Raster::new(PHOTO, 600);
        raster.update(strokes);
        raster
    }

    fn at(raster: &Raster, x: f64, y: f64) -> u8 {
        let [width, height] = raster.size();
        let (x, y) = ((x * width as f64) as usize, (y * height as f64) as usize);
        raster.pixels(raster.whole())[y * width + x]
    }

    #[test]
    fn strokes_cover_what_the_brush_touches() {
        let mut strokes = Strokes::default();
        // A radius of 0.0758 of the long edge.
        paint(&mut strokes, hard(50.0), &[[0.2, 0.5], [0.8, 0.5]]);
        let raster = drawn(&strokes);
        for (x, y, expected) in [
            (0.2, 0.5, 255),
            (0.5, 0.5, 255),
            (0.13, 0.5, 255),
            (0.11, 0.5, 0),
            // The same distance is a larger part of the short edge.
            (0.5, 0.6, 255),
            (0.5, 0.63, 0),
        ] {
            assert_eq!(at(&raster, x, y), expected, "{x} {y}");
        }
        let mut soft = Strokes::default();
        let brush = Brush {
            size: 50.0,
            softness: 100.0,
            ..Default::default()
        };
        paint(&mut soft, brush, &[[0.5, 0.5]]);
        let raster = drawn(&soft);
        let half = at(&raster, 0.5 + 0.0758 / 2.0, 0.5);
        assert!(
            at(&raster, 0.5, 0.5) > 250 && half.abs_diff(128) < 8,
            "{half}"
        );
    }

    #[test]
    fn strokes_add_up_and_can_be_erased() {
        let weak = Brush {
            strength: 50.0,
            ..hard(50.0)
        };
        let mut strokes = Strokes::default();
        // It crosses itself, which must not be visible.
        paint(&mut strokes, weak, &[[0.3, 0.5], [0.7, 0.5], [0.3, 0.5]]);
        assert_eq!(at(&drawn(&strokes), 0.5, 0.5), 128);
        paint(&mut strokes, weak, &[[0.5, 0.5]]);
        assert_eq!(at(&drawn(&strokes), 0.5, 0.5), 192);
        assert_eq!(at(&drawn(&strokes), 0.3, 0.5), 128);
        let eraser = Brush {
            erase: true,
            ..hard(50.0)
        };
        paint(&mut strokes, eraser, &[[0.5, 0.5]]);
        assert_eq!(at(&drawn(&strokes), 0.5, 0.5), 0);
        assert_eq!(at(&drawn(&strokes), 0.3, 0.5), 128);
    }

    /// Updates a raster step by step, as while painting, and compares it with a new one.
    #[test]
    fn drawing_only_the_changes_gives_the_same() {
        let mut raster = Raster::new(PHOTO, 600);
        let mut shown = raster.pixels(raster.whole());
        let mut check = |strokes: &Strokes| {
            let area = raster.update(strokes);
            if let Some(area) = area {
                // As for the texture, where only the changed part is replaced.
                let pixels = raster.pixels(area);
                for (row, pixels) in pixels.chunks_exact(area.width()).enumerate() {
                    let start = (area.min[1] + row) * raster.size()[0] + area.min[0];
                    shown[start..start + pixels.len()].copy_from_slice(pixels);
                }
            }
            let expected = drawn(strokes);
            assert!(shown == expected.pixels(expected.whole()));
            area
        };
        let mut strokes = Strokes::default();
        let mut history = vec![strokes.clone()];
        for i in 0..4 {
            let brush = Brush {
                size: 20.0 + 10.0 * f64::from(i),
                softness: 30.0 * f64::from(i),
                strength: 100.0 - 20.0 * f64::from(i),
                erase: i == 2,
                click: false,
            };
            let start = [0.2 + 0.1 * f64::from(i), 0.3];
            brush.start(&mut strokes, start, brush.erase);
            check(&strokes);
            for step in 1..8 {
                let step = f64::from(step);
                strokes.extend([start[0] + 0.05 * step, 0.3 + 0.07 * step], PHOTO);
                let area = check(&strokes).unwrap();
                assert!(area.width() < 400, "only a part is drawn");
            }
            assert_eq!(check(&strokes), None);
            history.push(strokes.clone());
        }
        // Undo, also several times, and then another stroke.
        for strokes in history.iter().rev() {
            check(strokes);
        }
        check(&history[4]);
        let mut other = history[3].clone();
        paint(&mut other, hard(10.0), &[[0.9, 0.9], [0.95, 0.5]]);
        check(&other);
        // Completely outside.
        paint(&mut other, hard(10.0), &[[1.9, 1.9]]);
        check(&other);
    }

    /// An ellipse with a soft edge, in a mask of this size.
    fn found(center: [f32; 2], [width, height]: [usize; 2]) -> Arc<Found> {
        let pixel = |i: usize| {
            let at = [i % width, i / width].map(|v| v as f32 + 0.5);
            let (x, y) = (at[0] / width as f32, at[1] / height as f32);
            let away = (x - center[0]).hypot(y - center[1]);
            ((0.22 - away) / 0.04 * 255.0).clamp(0.0, 255.0) as u8
        };
        let mask: Vec<u8> = (0..width * height).map(pixel).collect();
        Arc::new(Found::new(&mask, [width, height]).unwrap())
    }

    #[test]
    fn found_areas_are_part_of_the_strokes() {
        // The raster is smaller, larger and as large as the mask.
        for size in [[1200, 800], [300, 200], [600, 400]] {
            let mut strokes = Strokes::default();
            strokes.push(Stroke::from_found(found([0.3, 0.5], size), false));
            let mut raster = drawn(&strokes);
            for (x, y, expected) in [(0.3, 0.5, 255), (0.45, 0.5, 255), (0.55, 0.5, 0)] {
                assert_eq!(at(&raster, x, y), expected, "{size:?} {x} {y}");
            }
            // Another one adds to it, the next one is taken away, and then the user paints.
            strokes.push(Stroke::from_found(found([0.6, 0.5], size), false));
            let two = strokes.clone();
            raster.update(&strokes);
            assert_eq!(at(&raster, 0.6, 0.5), 255);
            strokes.push(Stroke::from_found(found([0.3, 0.5], size), true));
            raster.update(&strokes);
            assert_eq!([0.2, 0.7].map(|x| at(&raster, x, 0.5)), [0, 255]);
            paint(&mut strokes, hard(20.0), &[[0.1, 0.1], [0.2, 0.1]]);
            raster.update(&strokes);
            assert_eq!(at(&raster, 0.15, 0.1), 255);
            let fresh = drawn(&strokes);
            assert!(raster.pixels(raster.whole()) == fresh.pixels(fresh.whole()));
            // As with undo.
            raster.update(&two);
            let fresh = drawn(&two);
            assert!(raster.pixels(raster.whole()) == fresh.pixels(fresh.whole()));
            // Nothing is added to what was found.
            let mut same = two.clone();
            same.extend([0.9, 0.9], PHOTO);
            assert_eq!(same, two);
        }
    }

    #[test]
    fn two_drawings_are_enough_for_any_mask_below() {
        let mut strokes = Strokes::default();
        for i in 0..30 {
            let brush = Brush {
                size: 40.0 + f64::from(i),
                softness: 60.0,
                strength: 30.0 + 2.0 * f64::from(i),
                erase: i % 3 == 1,
                click: false,
            };
            let x = 0.2 + 0.02 * f64::from(i);
            paint(&mut strokes, brush, &[[x, 0.2], [1.0 - x, 0.8]]);
        }
        let drawn = |start: u8| {
            let mut raster = Raster::starting_with(start, PHOTO, 300);
            raster.update(&strokes);
            raster.pixels(raster.whole())
        };
        let (empty, full) = (drawn(0), drawn(255));
        for start in [40, 128, 220] {
            let pixels = drawn(start).into_iter().zip(empty.iter().zip(&full));
            for (direct, (empty, full)) in pixels {
                let [empty, full] = [*empty, *full].map(f32::from);
                let mixed = empty + (full - empty) * f32::from(start) / 255.0;
                assert!((mixed - f32::from(direct)).abs() < 3.0, "{mixed} {direct}");
            }
        }
    }

    #[test]
    fn found_areas_are_saved_exactly() {
        let found = found([0.9, 0.5], [300, 200]);
        assert_eq!(
            Found::parse(found.text(), found.place()).as_ref(),
            Some(&*found)
        );
        let [min, whole] = found.place();
        assert!(min[0] > 150);
        assert_eq!(Found::new(&[0; 6], [3, 2]), None);
        for (text, place) in [
            ("", [min, whole]),
            ("nonsense", [min, whole]),
            // It would reach beyond the mask.
            (found.text(), [[min[0] + 1, min[1]], whole]),
            (found.text(), [[usize::MAX, 0], whole]),
            (found.text(), [min, [1 << 40, 200]]),
            (found.text(), [[0, 0], [0, 0]]),
        ] {
            assert_eq!(Found::parse(text, place), None, "{place:?}");
        }
    }

    #[test]
    fn points_are_saved_as_a_short_text() {
        let mut strokes = Strokes::default();
        paint(
            &mut strokes,
            hard(30.0),
            &[[0.5, 0.25], [0.6, 0.2], [0.6001, 0.2], [-0.1, 5.0]],
        );
        let stroke = strokes.iter().next().unwrap();
        // The third one is too close to the second one, and the last one too far away.
        let text = stroke.points_text();
        assert_eq!(text, "50000 25000 10000 -5000 -70000 180000");
        let parse = |text: &str| {
            Stroke::parse(text, stroke.radius, stroke.softness, stroke.strength, false)
        };
        assert_eq!(parse(&text).as_ref(), Some(stroke));
        for bad in ["", "1", "1 2 3", "1 x", "1.5 2"] {
            assert_eq!(parse(bad), None, "{bad}");
        }
        assert!(parse("2000000000 1 2000000000 1").is_some());
        assert_eq!(Stroke::parse("1 1", f64::NAN, 0.0, 0.0, false), None);
    }

    #[test]
    fn hidden_parts_have_no_effect() {
        let part = |columns: std::ops::Range<usize>, part: Part, hidden: bool| {
            let mask: Vec<u8> = (0..60 * 40)
                .map(|i| if columns.contains(&(i % 60)) { 255 } else { 0 })
                .collect();
            let found = Arc::new(Found::new(&mask, [60, 40]).unwrap());
            Stroke::from_part(found, false, Some(part), hidden)
        };
        let parts = [
            part(0..20, Part::Face, false),
            part(20..60, Part::Body, true),
        ];
        let mut strokes: Strokes = parts.into_iter().collect();
        let mut raster = Raster::new(vec2(60.0, 40.0), 60);
        let mut shown = |strokes: &Strokes| {
            raster.update(strokes);
            let pixels = raster.pixels(raster.whole());
            [10, 40].map(|x| pixels[20 * 60 + x] > 0)
        };
        assert_eq!(shown(&strokes), [true, false]);
        strokes.show(Part::Body, true);
        assert_eq!(shown(&strokes), [true, true]);
        assert!(strokes.face().is_some());
        strokes.show(Part::Face, false);
        assert!(strokes.face().is_none());
        assert_eq!(shown(&strokes), [false, true]);
        strokes.show(Part::Body, false);
        assert_eq!(shown(&strokes), [false, false]);
        assert_eq!(strokes.shows(Part::Face), Some(false));
        assert_eq!(Strokes::default().shows(Part::Face), None);

        // The face is 20 pixels wide and 40 high.
        let (corners, cells) = strokes.cells_of_part([4, 4]).unwrap();
        assert_eq!(corners, [[0.0, 0.0], [20.0 / 60.0, 1.0]]);
        assert_eq!(cells, [1.0; 16]);
        let found = Found::new(&[255, 0, 0, 0, 0, 255], [3, 2]).unwrap();
        assert_eq!(found.cells([3, 2]), [1.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
    }
}
