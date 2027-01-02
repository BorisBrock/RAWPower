//! Measures photos for AI agents, which are good at seeing what is in a photo, but bad at telling
//! numbers.
//!
//! It only tells facts and where they are. Whether a lost highlight is just the sun, or a blurred
//! background is intended, only somebody who sees the photo can say. The sharpness can only be
//! compared between similar photos.

use rayon::prelude::*;
use serde_json::{Value, json};

use crate::{auto::lightness, raw::Photo, resize::to_linear};

/// Side of the areas that are measured, in pixels of the sensor.
const BLOCK: usize = 128;
/// How far an edge is followed to each side, to tell how strong it is.
const FAR: usize = 4;
/// Weaker edges say nothing about the sharpness, on a scale from 0 to 1.
const WEAKEST_EDGE: f32 = 0.05;
/// An edge must also be this much stronger than the noise.
const ABOVE_NOISE: f32 = 10.0;
/// A block with fewer pixels on edges is not judged.
const FEWEST: usize = 40;
/// Of these, the sharpest part counts: pixels next to the middle of an edge look softer.
const PART: f32 = 0.9;
/// How much of an even slope is within one pixel to each side.
const SLOPE: f32 = 1.0 / FAR as f32;
/// The noise is that of the most even blocks, as details look like noise.
const EVEN: f32 = 0.1;
/// Where noise is measured; black and white areas have none.
const MIDDLE: std::ops::Range<f32> = 0.1..0.9;
/// All colors are at their limit in areas that are lost in the file. Almost, as others were mixed
/// in between the pixels of the sensor.
const FULL: f32 = 0.98;
/// Cells of the map along the long and the short edge.
const CELLS: [usize; 2] = [6, 4];

/// What does not depend on the edits.
#[derive(Clone, Debug)]
pub struct Facts {
    /// Areas without any details in the file.
    overexposed: Areas,
    /// In percent of the full brightness.
    noise: Option<f32>,
    /// From 0 to 100, by row, of the upright photo.
    map: Vec<Vec<Option<u8>>>,
    /// The highest sharpness and its place, from 0 to 1.
    sharpest: Option<(u8, [f32; 2])>,
}

/// How much of a photo something covers, by ninths of the photo, row by row.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Areas([u64; 9], u64);

impl Areas {
    fn add(&mut self, [x, y]: [f32; 2], found: u64, all: u64) {
        let third = |v: f32| ((v * 3.0) as usize).min(2);
        self.0[third(y) * 3 + third(x)] += found;
        self.1 += all;
    }

    fn percent(&self) -> f64 {
        let share = self.0.iter().sum::<u64>() as f64 / self.1.max(1) as f64;
        // Two digits, so that small areas do not vanish.
        (share * 1e4).round() / 100.0
    }

    /// Where most of it is.
    fn places(&self) -> Vec<&'static str> {
        const NAMES: [&str; 9] = [
            "top left",
            "top",
            "top right",
            "left",
            "center",
            "right",
            "bottom left",
            "bottom",
            "bottom right",
        ];
        let sum: u64 = self.0.iter().sum();
        let mut found: Vec<_> = self.0.iter().zip(NAMES).collect();
        found.retain(|(count, _)| **count * 5 > sum);
        found.sort_by(|a, b| b.0.cmp(a.0));
        found.into_iter().map(|(_, name)| name).collect()
    }

    fn to_json(self) -> Value {
        match self.percent() {
            0.0 => json!({"percent": 0}),
            percent => json!({"percent": percent, "where": self.places()}),
        }
    }
}

struct Block {
    /// The middle, from 0 to 1, in the upright photo.
    place: [f32; 2],
    lost: u64,
    all: u64,
    noise: Option<f32>,
    sharpness: Option<f32>,
}

/// Uses all cores, for a fraction of a second.
pub fn measure(photo: &Photo) -> Facts {
    let (width, height) = (photo.width, photo.height);
    let (transpose, flip_x, flip_y) = photo.orientation.to_flips();
    let upright = |x: f32, y: f32| {
        let x = if flip_x { 1.0 - x } else { x };
        let y = if flip_y { 1.0 - y } else { y };
        if transpose { [y, x] } else { [x, y] }
    };
    let (columns, rows) = (width.div_ceil(BLOCK), height.div_ceil(BLOCK));
    let blocks: Vec<Block> = (0..columns * rows)
        .into_par_iter()
        .map(|i| {
            let (left, top) = (i % columns * BLOCK, i / columns * BLOCK);
            let (right, bottom) = ((left + BLOCK).min(width), (top + BLOCK).min(height));
            let lost = (top..bottom).flat_map(|y| &photo.pixels[y * width..][left..right]);
            let lost = lost
                .filter(|pixel| pixel.iter().all(|v| *v >= FULL))
                .count();
            let light = |x: usize, y: usize| {
                let [r, g, b] = photo.pixels[y * width + x];
                // Noise is about the same everywhere in square roots of the light.
                (0.2126 * r + 0.7152 * g + 0.0722 * b).max(0.0).sqrt()
            };
            let is_whole = right - left == BLOCK && bottom - top == BLOCK;
            let (noise, sharpness) = if is_whole {
                details(|x, y| light(left + x, top + y))
            } else {
                (None, None)
            };
            Block {
                place: upright(
                    (left + right) as f32 / 2.0 / width as f32,
                    (top + bottom) as f32 / 2.0 / height as f32,
                ),
                lost: lost as u64,
                all: ((right - left) * (bottom - top)) as u64,
                noise,
                sharpness,
            }
        })
        .collect();

    let mut overexposed = Areas::default();
    for block in &blocks {
        overexposed.add(block.place, block.lost, block.all);
    }
    let mut noise: Vec<f32> = blocks.iter().filter_map(|block| block.noise).collect();
    noise.sort_by(f32::total_cmp);
    let noise = noise.get((noise.len() as f32 * EVEN) as usize);

    let is_landscape = (width >= height) != transpose;
    let [across, down] = if is_landscape {
        CELLS
    } else {
        [CELLS[1], CELLS[0]]
    };
    let mut cells = vec![Vec::new(); across * down];
    for block in &blocks {
        let at = |v: f32, count: usize| ((v * count as f32) as usize).min(count - 1);
        let cell = at(block.place[1], down) * across + at(block.place[0], across);
        cells[cell].extend(block.sharpness);
    }
    let score = |mut values: Vec<f32>| {
        // A single block can be wrong.
        values.sort_by(|a, b| b.total_cmp(a));
        values.truncate(3);
        let average = values.iter().sum::<f32>() / values.len() as f32;
        (!values.is_empty()).then(|| to_score(average))
    };
    let cells: Vec<Option<u8>> = cells.into_iter().map(score).collect();
    let best = (cells.iter().enumerate())
        .filter_map(|(i, score)| Some(((*score)?, i)))
        .max_by_key(|(score, i)| (*score, usize::MAX - i));
    Facts {
        overexposed,
        noise: noise.map(|noise| noise * 100.0),
        sharpest: best.map(|(score, i)| {
            let middle = |i: usize, count: usize| (i as f32 + 0.5) / count as f32;
            (
                score,
                [middle(i % across, across), middle(i / across, down)],
            )
        }),
        map: cells.chunks(across).map(<[_]>::to_vec).collect(),
    }
}

/// From the part of an edge that is within one pixel to each side.
fn to_score(part: f32) -> u8 {
    ((part - SLOPE) / (1.0 - SLOPE) * 100.0)
        .clamp(0.0, 100.0)
        .round() as u8
}

/// The noise and the sharpness of a block, if it is even enough or has edges.
fn details(light: impl Fn(usize, usize) -> f32) -> (Option<f32>, Option<f32>) {
    let mut values = vec![0.0; BLOCK * BLOCK];
    for (i, value) in values.iter_mut().enumerate() {
        *value = light(i % BLOCK, i / BLOCK);
    }
    let average = values.iter().sum::<f32>() / values.len() as f32;

    // Neither even areas nor slopes count, only what differs from both (Immerkær, 1996).
    let mut sum = 0.0;
    for y in 1..BLOCK - 1 {
        for x in 1..BLOCK - 1 {
            let row = |y: usize| {
                let row = &values[y * BLOCK + x - 1..][..3];
                row[0] - 2.0 * row[1] + row[2]
            };
            sum += (row(y - 1) - 2.0 * row(y) + row(y + 1)).abs();
        }
    }
    let count = (BLOCK - 2) * (BLOCK - 2);
    let noise = (std::f32::consts::PI / 2.0).sqrt() / 6.0 * sum / count as f32;

    let weakest = WEAKEST_EDGE.max(ABOVE_NOISE * noise.min(WEAKEST_EDGE));
    let mut parts = Vec::new();
    for (step, side) in [(1, BLOCK), (BLOCK, 1)] {
        // Averaged along the edge, against noise.
        let at = |i: usize| (values[i - side] + values[i] + values[i + side]) / 3.0;
        for y in FAR..BLOCK - FAR {
            for x in FAR..BLOCK - FAR {
                let i = y * BLOCK + x;
                let edge = (at(i + FAR * step) - at(i - FAR * step)).abs();
                if edge > weakest {
                    parts.push(((at(i + step) - at(i - step)).abs() / edge).min(1.0));
                }
            }
        }
    }
    let sharpness = (parts.len() >= FEWEST).then(|| {
        let place = (parts.len() as f32 * PART) as usize;
        *parts.select_nth_unstable_by(place, f32::total_cmp).1
    });
    (MIDDLE.contains(&average).then_some(noise), sharpness)
}

impl Facts {
    pub fn to_json(&self) -> Value {
        let round = |v: f32| (f64::from(v) * 100.0).round() / 100.0;
        json!({
            "lost_in_file": self.overexposed.to_json(),
            "noise": self.noise.map(round),
            "sharpness": self.sharpest.map(|(score, at)| json!({
                "best": score,
                "best_at": at.map(round),
                "map": self.map,
            })),
        })
    }

    /// Only what matters for the light.
    pub fn lost_in_file(&self) -> Value {
        self.overexposed.to_json()
    }
}

/// What the photo looks like with its edits. `pixels` are red, green, blue and alpha as bytes.
pub fn look(pixels: &[u8], width: usize) -> Value {
    let (pixels, _) = pixels.as_chunks::<4>();
    let height = pixels.len() / width;
    let (mut bright, mut dark) = (Areas::default(), Areas::default());
    let mut light = Vec::with_capacity(pixels.len());
    let mut sums = [0.0_f64; 3];
    let linear: [f32; 256] = std::array::from_fn(|v| to_linear(v as f32 / 255.0));
    for (i, pixel) in pixels.iter().enumerate() {
        let place = [
            (i % width) as f32 / width as f32,
            (i / width) as f32 / height as f32,
        ];
        let [r, g, b, _] = *pixel;
        bright.add(place, u64::from(r.max(g).max(b) == 255), 1);
        dark.add(place, u64::from(r.max(g).max(b) == 0), 1);
        let [r, g, b] = [r, g, b].map(|v| linear[usize::from(v)]);
        light.push(lightness(0.2126 * r + 0.7152 * g + 0.0722 * b));
        for (sum, value) in sums.iter_mut().zip([r, g, b]) {
            *sum += f64::from(value);
        }
    }
    let average = light.iter().sum::<f32>() / light.len().max(1) as f32;
    light.sort_by(f32::total_cmp);
    let part = |part: f32| {
        let i = (light.len().saturating_sub(1) as f32 * part) as usize;
        light.get(i).copied().unwrap_or(0.0).round()
    };
    // The average color compared to gray of the same brightness, in stops.
    let [r, g, b] = sums.map(|sum| (sum / pixels.len().max(1) as f64).max(1e-6));
    let stops = |v: f64| (v.log2() * 100.0).round() / 100.0;
    json!({
        "lost_highlights": bright.to_json(),
        "lost_shadows": dark.to_json(),
        "lightness": {
            "average": average.round(),
            "darkest_1_percent": part(0.01),
            "median": part(0.5),
            "brightest_1_percent": part(0.99),
        },
        "color_balance": {
            "warm": stops(r / b),
            "green": stops(g / (r * b).sqrt()),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::profile::DEFAULT_CURVE;
    use rawler::Orientation;

    fn photo(light: impl Fn(usize, usize) -> f32) -> Photo {
        let (width, height) = (6 * BLOCK, 4 * BLOCK);
        Photo {
            width,
            height,
            pixels: (0..width * height)
                .map(|i| [light(i % width, i / width); 3])
                .collect(),
            orientation: Orientation::Normal,
            curve: DEFAULT_CURVE,
            has_curve: false,
            is_raw: false,
            kelvin: None,
            lens: Err(""),
            to_camera: crate::lens::IDENTITY,
            can_denoise: Ok(()),
        }
    }

    /// The same for each pixel, from -1 to 1.
    fn random(x: usize, y: usize) -> f32 {
        let v = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77);
        let v = (v ^ (v >> 15)).wrapping_mul(0x2c1b_3c6d);
        let v = (v ^ (v >> 12)).wrapping_mul(0x297a_2d39);
        ((v ^ (v >> 15)) & 0xffff) as f32 / 32767.5 - 1.0
    }

    /// Upright edges every 32 pixels, which are `blur` pixels wide.
    fn edges(x: usize, blur: f32) -> f32 {
        let at = (x % 64) as f32 + 0.5;
        let up = ((at - 16.0) / blur + 0.5).clamp(0.0, 1.0);
        let down = ((at - 48.0) / blur + 0.5).clamp(0.0, 1.0);
        0.2 + 0.4 * (up - down)
    }

    #[test]
    fn the_sharpest_place_is_found_in_the_upright_photo() {
        let light = |x: usize, y: usize| {
            let is_sharp = x < BLOCK && y < BLOCK;
            edges(x, if is_sharp { 1.0 } else { 6.0 })
        };
        let mut photo = photo(light);
        let facts = measure(&photo);
        let (best, at) = facts.sharpest.unwrap();
        assert!(best > 80, "{best}");
        assert!(at[0] < 0.2 && at[1] < 0.2, "{at:?}");
        assert!(facts.map[2][3].unwrap() < best / 2, "{:?}", facts.map);
        assert_eq!((facts.map.len(), facts.map[0].len()), (4, 6));

        // Turned clockwise, the top left corner is at the top right.
        photo.orientation = Orientation::from_u16(6);
        let facts = measure(&photo);
        assert_eq!((facts.map.len(), facts.map[0].len()), (6, 4));
        let at = facts.sharpest.unwrap().1;
        assert!(at[0] > 0.8 && at[1] < 0.2, "{at:?}");
    }

    #[test]
    fn noise_is_measured_and_not_mistaken_for_sharpness() {
        let noise = |amount: f32| {
            let light = move |x, y| (0.5 + amount * random(x, y)).powi(2);
            measure(&photo(light))
        };
        assert!(noise(0.0).noise.unwrap() < 0.01);
        assert_eq!(noise(0.0).sharpest, None);
        // Values that are spread evenly have a deviation of 1/√3.
        let facts = noise(0.03);
        assert!((facts.noise.unwrap() - 1.73).abs() < 0.2, "{facts:?}");
        assert_eq!(facts.sharpest, None);
        // Noise on soft edges does not make them sharp.
        let clean = measure(&photo(|x, _| edges(x, 8.0))).sharpest.unwrap().0;
        let noisy = photo(|x, y| (edges(x, 8.0).sqrt() + 0.01 * random(x, y)).powi(2));
        let noisy = measure(&noisy).sharpest.unwrap().0;
        assert!(noisy < clean + 20, "{clean} {noisy}");
    }

    #[test]
    fn lost_areas_are_located() {
        let facts = measure(&photo(|x, y| {
            let is_lost = x >= 5 * BLOCK && y < BLOCK;
            if is_lost { 1.0 } else { 0.3 }
        }));
        let lost = facts.lost_in_file();
        assert_eq!(lost["percent"], 4.17);
        assert_eq!(lost["where"], json!(["top right"]));

        let mut pixels = [128, 128, 128, 255].repeat(90 * 60);
        pixels[..4 * 90 * 3].fill(0);
        let last = pixels.len() - 4;
        pixels[last..].copy_from_slice(&[255, 90, 0, 255]);
        let look = look(&pixels, 90);
        assert_eq!(look["lost_shadows"]["percent"], 5.0);
        assert_eq!(look["lost_highlights"]["percent"], 0.02);
        assert_eq!(look["lost_highlights"]["where"], json!(["bottom right"]));
        assert_eq!(look["lightness"]["median"], 54.0);
    }
}
