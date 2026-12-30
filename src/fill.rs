//! What is put in the place of a removed object.
//!
//! A neural network (see `remover`) invents a small picture of the area. Fine details are too
//! small for it, so these are copied from similar places nearby in the photo. Only the
//! picture and these places are kept, and the pixels are calculated when they are needed. So
//! the version of the photo without noise gets a filling without noise.

use base64::{Engine as _, engine::general_purpose::STANDARD};
use half::f16;
use rayon::prelude::*;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::{heal::Pixels, local::blur};

/// Width and height of the pictures for the network.
pub const SIDE: usize = 768;
/// The network sees at least this much of the photo, in pixels.
const LEAST_VIEW: usize = 2 * SIDE;
/// Details are copied in blocks with this many cells to each side of their middle, which is also
/// their distance. So each place is in four blocks.
const STEP: usize = 8;
/// Light above this part of the brightest white is compressed, as the network has a limit.
const SHOULDER: f32 = 0.7;
const BRIGHTEST: f32 = 0.998;
/// The largest number of pixels on each side of a photo that makes sense.
const MOST: usize = 1 << 17;

/// From linear light to what the network sees, from 0 to 1.
fn to_picture(light: f32) -> f32 {
    let mut value = light.max(0.0);
    if value > SHOULDER {
        value = 1.0 - (1.0 - SHOULDER) * (-(value - SHOULDER) / (1.0 - SHOULDER)).exp();
    }
    match value <= 0.003_130_8 {
        true => value * 12.92,
        false => 1.055 * value.powf(1.0 / 2.4) - 0.055,
    }
}

/// The other way round.
fn to_light(value: f32) -> f32 {
    let value = value.clamp(0.0, BRIGHTEST);
    let light = match value <= 0.040_45 {
        true => value / 12.92,
        false => ((value + 0.055) / 1.055).powf(2.4),
    };
    match light > SHOULDER {
        true => SHOULDER - (1.0 - SHOULDER) * ((1.0 - light) / (1.0 - SHOULDER)).ln(),
        false => light,
    }
}

fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A value between those of a grid, whose `get` also has to work a bit outside of it.
fn between([x, y]: [f32; 2], get: impl Fn(i64, i64) -> [f32; 3]) -> [f32; 3] {
    let weights = |t: f32| {
        let (t2, t3) = (t * t, t * t * t);
        [
            0.5 * (-t3 + 2.0 * t2 - t),
            0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
            0.5 * (-3.0 * t3 + 4.0 * t2 + t),
            0.5 * (t3 - t2),
        ]
    };
    let (left, top) = (x.floor(), y.floor());
    let (across, down) = (weights(x - left), weights(y - top));
    let mut sum = [0.0; 3];
    for (row, down) in down.into_iter().enumerate() {
        for (column, across) in across.into_iter().enumerate() {
            let value = get(left as i64 + column as i64 - 1, top as i64 + row as i64 - 1);
            for (sum, value) in sum.iter_mut().zip(value) {
                *sum += down * across * value;
            }
        }
    }
    sum
}

/// A part of the photo as the network sees it: each cell is the average of some pixels.
struct Cells {
    /// The first cell, counted from the cell that starts at `origin`.
    min: [i64; 2],
    size: [usize; 2],
    colors: Vec<[f32; 3]>,
}

impl Cells {
    /// `origin` is a pixel, and `scale` the pixels on each side of a cell.
    fn new(
        photo: &Pixels,
        origin: [usize; 2],
        scale: usize,
        gain: f32,
        min: [i64; 2],
        size: [usize; 2],
    ) -> Self {
        let last = [photo.width as i64 - 1, photo.height as i64 - 1];
        let mut colors = vec![[0.0; 3]; size[0] * size[1]];
        let rows = colors.par_chunks_exact_mut(size[0]).enumerate();
        rows.for_each(|(row, colors)| {
            for (column, color) in colors.iter_mut().enumerate() {
                let start = [column, row];
                let start =
                    [0, 1].map(|i| origin[i] as i64 + (min[i] + start[i] as i64) * scale as i64);
                for y in start[1]..start[1] + scale as i64 {
                    for x in start[0]..start[0] + scale as i64 {
                        let at = [x.clamp(0, last[0]), y.clamp(0, last[1])].map(|v| v as usize);
                        let light = photo.color(at[1] * photo.width + at[0]);
                        for (sum, light) in color.iter_mut().zip(light) {
                            *sum += to_picture(light * gain);
                        }
                    }
                }
                *color = color.map(|sum| sum / (scale * scale) as f32);
            }
        });
        Self { min, size, colors }
    }

    /// Repeats those at the edges.
    fn get(&self, x: i64, y: i64) -> [f32; 3] {
        let at = [x, y];
        let [x, y] = [0, 1].map(|i| (at[i] - self.min[i]).clamp(0, self.size[i] as i64 - 1));
        self.colors[y as usize * self.size[0] + x as usize]
    }
}

/// Where the details of a block come from.
#[derive(Clone, Copy, PartialEq, Debug)]
struct Block {
    /// The way to the source, in cells.
    way: [i32; 2],
    /// How similar the source is, from 0 to 1.
    strength: f32,
}

struct Data {
    /// Size of the photo it was made for.
    photo: [usize; 2],
    /// The first pixel, the number of pixels on each side of a cell, and the size in cells.
    min: [usize; 2],
    scale: usize,
    size: [usize; 2],
    /// The light is multiplied with it for the picture.
    gain: f32,
    colors: Vec<[f32; 3]>,
    /// How much of the photo each cell covers, from 0 to 1.
    cover: Vec<f32>,
    /// In rows, starting around the corner of the first cell.
    blocks: Vec<Block>,
}

/// Replaces an object. It is saved in a file next to the photo, which may have been lost.
pub struct Fill {
    /// Depends on the content, so that equal ones are the same.
    pub id: String,
    data: Option<Data>,
    /// For the file.
    json: Value,
}

impl PartialEq for Fill {
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl std::fmt::Debug for Fill {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Fill({})", self.id)
    }
}

/// What a filling does to a pixel.
pub struct Filled {
    pub index: u32,
    pub color: [f32; 3],
    /// From 0 to 1.
    pub cover: f32,
}

/// How many blocks there are for this many cells.
fn block_count(cells: usize) -> usize {
    cells.div_ceil(STEP) + 1
}

impl Data {
    fn to_json(&self) -> Option<Value> {
        let deep = |v: f32| (v.clamp(0.0, 1.0) * 65535.0).round() as u16;
        let bytes: Vec<u8> = (self.colors.iter().zip(&self.cover))
            .flat_map(|(color, cover)| {
                // More than 12 bits would only be noise that takes space.
                let color = match *cover > 0.0 {
                    true => color.map(|v| deep(v) & 0xfff0),
                    false => [0; 3],
                };
                let [red, green, blue] = color;
                [red, green, blue, deep(*cover) & 0xff00].map(u16::to_be_bytes)
            })
            .flatten()
            .collect();
        let mut file = Vec::new();
        let [width, height] = self.size.map(|v| v as u32);
        let mut encoder = png::Encoder::new(&mut file, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Sixteen);
        let mut writer = encoder.write_header().ok()?;
        writer.write_image_data(&bytes).ok()?;
        writer.finish().ok()?;
        let blocks = self.blocks.iter().map(|block| {
            let [x, y] = block.way;
            format!("{x} {y} {:.0}", block.strength * 100.0)
        });
        Some(json!({
            "photo": self.photo,
            "from": self.min,
            "scale": self.scale,
            "gain": self.gain,
            "png": STANDARD.encode(file),
            "blocks": blocks.collect::<Vec<_>>().join(" "),
        }))
    }

    fn parse(json: &Value) -> Option<Self> {
        let number = |value: &Value| value.as_u64().map(|v| v as usize);
        let pair = |name: &str| match json.get(name)?.as_array()?.as_slice() {
            [x, y] => Some([number(x)?, number(y)?]),
            _ => None,
        };
        let photo = pair("photo")?;
        let min = pair("from")?;
        let scale = number(json.get("scale")?)?;
        let gain = json.get("gain")?.as_f64()? as f32;
        let file = STANDARD.decode(json.get("png")?.as_str()?).ok()?;
        let mut reader = png::Decoder::new(std::io::Cursor::new(file))
            .read_info()
            .ok()?;
        let info = reader.info();
        let size = [info.width as usize, info.height as usize];
        let is_known =
            (info.color_type, info.bit_depth) == (png::ColorType::Rgba, png::BitDepth::Sixteen);
        let fits = (0..2).all(|i| {
            (1..=MOST).contains(&photo[i]) && min[i] < photo[i] && (1..=SIDE).contains(&size[i])
        });
        if !is_known || !fits || !(1..=MOST / SIDE).contains(&scale) || gain.is_nan() || gain <= 0.0
        {
            return None;
        }
        let mut bytes = vec![0; size[0] * size[1] * 8];
        reader.next_frame(&mut bytes).ok()?;
        let pixels: Vec<[f32; 4]> = (bytes.chunks_exact(8))
            .map(|pixel| {
                let value = |i: usize| u16::from_be_bytes([pixel[2 * i], pixel[2 * i + 1]]);
                [0, 1, 2, 3].map(|i| f32::from(value(i)) / 65535.0)
            })
            .collect();
        let numbers = json.get("blocks")?.as_str()?.split_whitespace();
        let numbers: Vec<i32> = numbers.map(|v| v.parse().ok()).collect::<Option<_>>()?;
        let blocks: Vec<Block> = (numbers.chunks_exact(3))
            .map(|block| Block {
                way: [block[0], block[1]].map(|v| v.clamp(-(SIDE as i32), SIDE as i32)),
                strength: (block[2] as f32 / 100.0).clamp(0.0, 1.0),
            })
            .collect();
        (blocks.len() == block_count(size[0]) * block_count(size[1])).then(|| Self {
            photo,
            min,
            scale,
            size,
            gain,
            colors: pixels.iter().map(|[r, g, b, _]| [*r, *g, *b]).collect(),
            // White is a bit less than 1, as only half of the bits are kept.
            cover: (pixels.iter())
                .map(|pixel| (pixel[3] * 65535.0 / 65280.0).min(1.0))
                .collect(),
            blocks,
        })
    }

    /// For a place in cells.
    fn cover(&self, [x, y]: [f32; 2]) -> f32 {
        let get = |x: i64, y: i64| {
            let inside =
                (0..self.size[0] as i64).contains(&x) && (0..self.size[1] as i64).contains(&y);
            match inside {
                true => self.cover[y as usize * self.size[0] + x as usize],
                false => 0.0,
            }
        };
        let (left, top) = (x.floor(), y.floor());
        let (across, down) = (x - left, y - top);
        let row = |y: i64| get(left as i64, y) * (1.0 - across) + get(left as i64 + 1, y) * across;
        row(top as i64) * (1.0 - down) + row(top as i64 + 1) * down
    }

    fn apply(&self, photo: &Pixels) -> Vec<Filled> {
        // All cells that are needed: those of the filling and of all sources.
        let (mut low, mut high) = ([0_i64; 2], self.size.map(|v| v as i64));
        for block in self.blocks.iter().filter(|block| block.strength > 0.0) {
            for i in 0..2 {
                low[i] = low[i].min(i64::from(block.way[i]));
                high[i] = high[i].max(self.size[i] as i64 + i64::from(block.way[i]));
            }
        }
        // `between` needs two more. Far outside of the photo, there is nothing to copy.
        let (low, high) = (low.map(|v| v - 2), high.map(|v| v + 2));
        let size = [0, 1].map(|i| (high[i] - low[i]) as usize);
        let cells = Cells::new(photo, self.min, self.scale, self.gain, low, size);
        let last = self.size.map(|v| v as i64 - 1);
        let own = |x: i64, y: i64| {
            let (x, y) = (x.clamp(0, last[0]) as usize, y.clamp(0, last[1]) as usize);
            self.colors[y * self.size[0] + x]
        };
        let scale = self.scale as f32;
        let end = [0, 1].map(|i| {
            let size = [photo.width, photo.height];
            (self.min[i] + self.size[i] * self.scale).min(size[i])
        });
        (self.min[1]..end[1])
            .into_par_iter()
            .flat_map_iter(|y| {
                let (cells, own) = (&cells, &own);
                (self.min[0]..end[0]).filter_map(move |x| {
                    let place = [x - self.min[0], y - self.min[1]];
                    let place = place.map(|v| (v as f32 + 0.5) / scale - 0.5);
                    let cover = self.cover(place);
                    if cover <= 0.0 {
                        return None;
                    }
                    let details = self.details(photo, cells, [x, y], place);
                    let base = between(place, own);
                    let color = [0, 1, 2].map(|i| to_light(base[i] + details[i]) / self.gain);
                    Some(Filled {
                        index: (y * photo.width + x) as u32,
                        color,
                        cover,
                    })
                })
            })
            .collect()
    }

    /// What is too small for the network, for a pixel at a `place` in cells.
    fn details(
        &self,
        photo: &Pixels,
        cells: &Cells,
        pixel: [usize; 2],
        place: [f32; 2],
    ) -> [f32; 3] {
        if self.scale == 1 {
            return [0.0; 3];
        }
        let columns = block_count(self.size[0]);
        let at = place.map(|v| (v + 0.5) / STEP as f32);
        let first = at.map(|v| v as usize);
        // The weights of all blocks at a place are 1 together.
        let part = [0, 1].map(|i| {
            let away = std::f32::consts::FRAC_PI_2 * (at[i] - first[i] as f32);
            let near = away.cos() * away.cos();
            [near, 1.0 - near]
        });
        let mut sources: [Option<(Block, f32)>; 4] = [None; 4];
        for i in 0..4 {
            let (right, below) = (i % 2, i / 2);
            let block = self.blocks[(first[1] + below) * columns + first[0] + right];
            let weight = part[0][right] * part[1][below];
            // Blocks with the same way belong together.
            let same = sources
                .iter_mut()
                .find_map(|other| other.as_mut().filter(|(other, _)| other.way == block.way));
            match same {
                Some((other, sum)) => {
                    let strength = other.strength * *sum + block.strength * weight;
                    *sum += weight;
                    other.strength = strength / sum.max(1e-6);
                }
                None => sources[i] = Some((block, weight)),
            }
        }
        let mut sum = [0.0; 3];
        let mut squares = 0.0;
        for (block, weight) in sources.into_iter().flatten() {
            squares += weight * weight;
            let way = block.way.map(i64::from);
            let from = [0, 1].map(|i| pixel[i] as i64 + way[i] * self.scale as i64);
            let inside = (0..photo.width as i64).contains(&from[0])
                && (0..photo.height as i64).contains(&from[1]);
            if block.strength == 0.0 || !inside {
                continue;
            }
            let color = photo.color(from[1] as usize * photo.width + from[0] as usize);
            let smooth = between([0, 1].map(|i| place[i] + way[i] as f32), |x, y| {
                cells.get(x, y)
            });
            for i in 0..3 {
                let detail = to_picture(color[i] * self.gain) - smooth[i];
                sum[i] += weight * block.strength * detail;
            }
        }
        // The average of different noise would be weaker than each of it.
        sum.map(|sum| (sum / f32::sqrt(squares).max(1e-3)).clamp(-0.3, 0.3))
    }
}

impl Fill {
    fn new(data: Data) -> Option<Self> {
        let json = data.to_json()?;
        // Exactly what will be there after loading it again.
        let data = Data::parse(&json)?;
        let hash = Sha256::digest(json.to_string());
        Some(Self {
            id: hash.iter().take(8).map(|b| format!("{b:02x}")).collect(),
            data: Some(data),
            json,
        })
    }

    /// From the file next to the photo. Without a valid entry there, it does nothing, but is not
    /// forgotten, as the file could come back.
    pub fn load(id: String, json: Option<&Value>) -> Self {
        let data = json.and_then(Data::parse);
        Self {
            id,
            json: data.as_ref().and(json).cloned().unwrap_or_default(),
            data,
        }
    }

    /// `None` if it was lost.
    pub fn json(&self) -> Option<&Value> {
        self.data.as_ref().map(|_| &self.json)
    }

    pub fn is_lost(&self) -> bool {
        self.data.is_none()
    }

    /// The new pixels.
    pub fn apply(&self, photo: &Pixels) -> Vec<Filled> {
        match &self.data {
            Some(data) if data.photo == [photo.width, photo.height] => data.apply(photo),
            _ => Vec::new(),
        }
    }

    /// The first pixel and the size of all that it depends on.
    pub fn view(&self) -> [[usize; 2]; 2] {
        let Some(data) = &self.data else {
            return [[0; 2]; 2];
        };
        let (mut low, mut high) = (data.min, data.min);
        for i in 0..2 {
            let ways = data.blocks.iter().map(|b| i64::from(b.way[i]));
            let edge = |cells: i64| {
                let at = data.min[i] as i64 + cells * data.scale as i64;
                at.clamp(0, data.photo[i] as i64) as usize
            };
            low[i] = edge(ways.clone().min().unwrap_or(0).min(0) - 2);
            high[i] = edge(ways.max().unwrap_or(0).max(0) + data.size[i] as i64 + 2);
        }
        [low, [0, 1].map(|i| high[i] - low[i])]
    }

    /// Whether it covers a place, in parts of the long edge.
    pub fn covers(&self, place: [f64; 2]) -> bool {
        self.data.as_ref().is_some_and(|data| {
            let long = data.photo[0].max(data.photo[1]) as f64;
            let place = [0, 1]
                .map(|i| ((place[i] * long - data.min[i] as f64) / data.scale as f64 - 0.5) as f32);
            data.cover(place) > 0.5
        })
    }

    /// The same, but without its soft edge, so that a new attempt does not get larger.
    pub fn is_inside(&self, place: [f64; 2]) -> bool {
        const EDGE: f64 = 3.0;
        self.data.as_ref().is_some_and(|data| {
            let away = EDGE * data.scale as f64 / data.photo[0].max(data.photo[1]) as f64;
            [[0.0, 0.0], [-1.0, 0.0], [1.0, 0.0], [0.0, -1.0], [0.0, 1.0]]
                .iter()
                .all(|way| self.covers([place[0] + way[0] * away, place[1] + way[1] * away]))
        })
    }

    /// Lines around it, in parts of the long edge.
    pub fn outline(&self) -> Vec<[[f64; 2]; 2]> {
        let Some(data) = &self.data else {
            return Vec::new();
        };
        let long = data.photo[0].max(data.photo[1]) as f64;
        // Fewer cells look the same.
        let step = (data.size[0].max(data.size[1]) / 150).max(1);
        let get = |x: i64, y: i64| data.cover([x as f32, y as f32].map(|v| v * step as f32));
        let place = |at: [f64; 2]| {
            [0, 1].map(|i| {
                let pixel = (at[i] * step as f64 + 0.5) * data.scale as f64;
                (pixel + data.min[i] as f64) / long
            })
        };
        // Marching squares: a line through each square whose corners are not all on one side.
        let mut lines = Vec::new();
        let [columns, rows] = data.size.map(|v| v.div_ceil(step) as i64);
        for y in -1..=rows {
            for x in -1..=columns {
                let corners = [[x, y], [x + 1, y], [x + 1, y + 1], [x, y + 1]];
                let values = corners.map(|[x, y]| get(x, y) - 0.5);
                let crossings = (0..4).filter_map(|i| {
                    let (a, b) = (values[i], values[(i + 1) % 4]);
                    let part = f64::from(a / (a - b));
                    let (from, to) = (corners[i], corners[(i + 1) % 4]);
                    ((a > 0.0) != (b > 0.0)).then(|| {
                        place([0, 1].map(|i| from[i] as f64 + part * (to[i] - from[i]) as f64))
                    })
                });
                let crossings: Vec<_> = crossings.collect();
                lines.extend(crossings.chunks_exact(2).map(|pair| [pair[0], pair[1]]));
            }
        }
        lines
    }

    /// The middle and half of the smaller side, in parts of the long edge.
    pub fn circle(&self) -> ([f64; 2], f64) {
        let Some(data) = &self.data else {
            return ([0.5; 2], 0.0);
        };
        let long = data.photo[0].max(data.photo[1]) as f64;
        let size = data.size.map(|v| (v * data.scale) as f64);
        let middle = [0, 1].map(|i| (data.min[i] as f64 + size[i] / 2.0) / long);
        (middle, size[0].min(size[1]) / 2.0 / long)
    }
}

/// Which parts of a photo belong to the object: a coarse picture of it, on the sensor.
pub struct Marked {
    pub size: [usize; 2],
    pub mask: Vec<bool>,
    /// How far around it something is replaced as well, as a part of the long edge.
    pub margin: f64,
}

impl Marked {
    /// Width and height for a photo.
    pub fn size_for(photo: [usize; 2]) -> [usize; 2] {
        const LONG: usize = 2048;
        let long = photo[0].max(photo[1]);
        match long <= LONG {
            true => photo,
            false => photo.map(|v| (v * LONG).div_ceil(long)),
        }
    }

    /// `is_in` gets places on the sensor, in parts of the long edge.
    pub fn new(photo: [usize; 2], margin: f64, is_in: impl Fn([f64; 2]) -> bool + Sync) -> Self {
        let size = Self::size_for(photo);
        let long = photo[0].max(photo[1]) as f64;
        let part = [0, 1].map(|i| photo[i] as f64 / size[i] as f64 / long);
        let places = (0..size[0] * size[1]).into_par_iter();
        let mask = places.map(|i| {
            let cell = [i % size[0], i / size[0]];
            is_in([0, 1].map(|i| (cell[i] as f64 + 0.5) * part[i]))
        });
        Self {
            size,
            mask: mask.collect(),
            margin,
        }
    }

    /// The first and the last column and row with something.
    fn limits(&self) -> Option<[[usize; 2]; 2]> {
        let marked = self.mask.iter().enumerate().filter(|(_, v)| **v);
        marked.fold(None, |limits, (i, _)| {
            let at = [i % self.size[0], i / self.size[0]];
            let [low, high] = limits.unwrap_or([at; 2]);
            Some([
                [0, 1].map(|i| low[i].min(at[i])),
                [0, 1].map(|i| high[i].max(at[i])),
            ])
        })
    }
}

/// The part of a photo that the network sees, turned as it was on the sensor.
pub struct View {
    photo: [usize; 2],
    /// Whether to swap both sides, and then to flip each of them, to get to the sensor.
    flips: [bool; 3],
    min: [usize; 2],
    scale: usize,
    /// In cells, at most `SIDE`.
    size: [usize; 2],
    gain: f32,
    colors: Vec<[f32; 3]>,
    hole: Vec<bool>,
}

/// Adds everything within `reach` cells.
fn grow(mask: &[bool], width: usize, reach: f32) -> Vec<bool> {
    let height = mask.len() / width;
    let rows: Vec<Vec<u32>> = (mask.par_chunks_exact(width))
        .map(|row| {
            let mut sum = 0;
            let sums = row.iter().map(|v| {
                sum += u32::from(*v);
                sum
            });
            std::iter::once(0).chain(sums).collect()
        })
        .collect();
    let steps = reach as i64;
    let mut result = vec![false; mask.len()];
    let lines = result.par_chunks_exact_mut(width).enumerate();
    lines.for_each(|(y, line)| {
        for down in -steps..=steps {
            let Some(row) = usize::try_from(y as i64 + down)
                .ok()
                .filter(|y| *y < height)
            else {
                continue;
            };
            let side = (reach * reach - (down * down) as f32).max(0.0).sqrt() as usize;
            for (x, value) in line.iter_mut().enumerate() {
                let (left, right) = (x.saturating_sub(side), (x + side + 1).min(width));
                *value |= rows[row][right] > rows[row][left];
            }
        }
    });
    result
}

/// As if there was a mirror at both ends.
fn mirrored(at: usize, size: usize) -> usize {
    let at = at % (2 * size);
    at.min(2 * size - 1 - at)
}

impl View {
    pub fn new(photo: &Pixels, marked: &Marked, flips: [bool; 3]) -> Result<Self, String> {
        let limits = marked.limits().ok_or("nothing is marked")?;
        let size = [photo.width, photo.height];
        let long = size[0].max(size[1]);
        let margin = marked.margin * long as f64;
        let to_pixels = |i: usize, v: usize| (v * size[i]) as f64 / marked.size[i] as f64;
        let low = [0, 1].map(|i| to_pixels(i, limits[0][i]) - margin);
        let high = [0, 1].map(|i| to_pixels(i, limits[1][i] + 1) + margin);
        let wide = (high[0] - low[0]).max(high[1] - low[1]);
        let side = ((2.0 * wide) as usize).max(LEAST_VIEW).min(long);
        // A whole number, so that all cells are the average of equally many pixels.
        let scale = side.div_ceil(SIDE);
        let cells = size.map(|v| (v / scale).clamp(1, SIDE));
        let min = [0, 1].map(|i| {
            let start = (low[i] + high[i] - (cells[i] * scale) as f64) / 2.0;
            start.clamp(0.0, size[i].saturating_sub(cells[i] * scale) as f64) as usize
        });

        let hole: Vec<bool> = (0..cells[0] * cells[1])
            .into_par_iter()
            .map(|i| {
                let at = [i % cells[0], i / cells[0]];
                let at = [0, 1].map(|i| {
                    let pixel = min[i] + at[i] * scale + scale / 2;
                    (pixel * marked.size[i] / size[i]).min(marked.size[i] - 1)
                });
                marked.mask[at[1] * marked.size[0] + at[0]]
            })
            .collect();
        let hole = grow(&hole, cells[0], (margin / scale as f64) as f32 + 1.0);
        let known = hole.iter().filter(|v| !**v).count();
        if known * 10 < hole.len() {
            return Err("it is too large".to_owned());
        }

        // The network knows normal photos, and nothing about the light behind a dark one.
        let light = Cells::average_light(photo, min, scale, cells, &hole);
        let gain = (0.18 / light.max(1e-5)).clamp(0.25, 32.0);
        let colors = Cells::new(photo, min, scale, gain, [0; 2], cells).colors;
        Ok(Self {
            photo: size,
            flips,
            min,
            scale,
            size: cells,
            gain,
            colors,
            hole,
        })
    }

    /// The cell for a pixel of the upright square for the network, and whether the photo really
    /// is there.
    fn cell(&self, x: usize, y: usize) -> (usize, bool) {
        let [transpose, flip_x, flip_y] = self.flips;
        let [x, y] = if transpose { [y, x] } else { [x, y] };
        let inside = x < self.size[0] && y < self.size[1];
        let (x, y) = (mirrored(x, self.size[0]), mirrored(y, self.size[1]));
        let x = if flip_x { self.size[0] - 1 - x } else { x };
        let y = if flip_y { self.size[1] - 1 - y } else { y };
        (y * self.size[0] + x, inside)
    }

    /// Red, green and blue from -1 to 1, one after the other, and what to replace.
    pub fn input(&self) -> (Vec<f32>, Vec<bool>) {
        let cells: Vec<_> = (0..SIDE * SIDE)
            .map(|i| self.cell(i % SIDE, i / SIDE))
            .collect();
        let channel = |c: usize| (cells.iter()).map(move |(i, _)| self.colors[*i][c] * 2.0 - 1.0);
        let mask = cells.iter().map(|(i, _)| self.hole[*i]).collect();
        ((0..3).flat_map(channel).collect(), mask)
    }

    /// Makes the filling from what the network returns for `input`: colors like there, and how
    /// likely each pixel belongs to the object, its shadow or its reflection.
    pub fn finish(&self, output: &[f32], likely: &[f32]) -> Result<Fill, String> {
        let count = self.size[0] * self.size[1];
        let mut colors = vec![[0.0; 3]; count];
        let mut wanted = self.hole.clone();
        for i in 0..SIDE * SIDE {
            if let (cell, true) = self.cell(i % SIDE, i / SIDE) {
                let value = |c: usize| (output[c * SIDE * SIDE + i] + 1.0) / 2.0;
                colors[cell] = [0, 1, 2].map(|c| value(c).clamp(0.0, 1.0));
                wanted[cell] |= likely[i] > 0.4;
            }
        }
        let width = self.size[0];
        let area = connected(&wanted, &self.hole, width);
        let area = grow(&area, width, 2.0);
        self.adapt(&mut colors, &area);

        // Fades out over a few cells.
        let soft = area.iter().map(|v| [f32::from(*v)]).collect();
        let cover: Vec<f32> = (blur(soft, width, 1.2).iter())
            .map(|[v]| smoothstep(0.05, 0.95, *v))
            .collect();
        let used = |i: usize| {
            let used = cover.iter().enumerate().filter(|(_, v)| **v > 0.0);
            used.map(move |(at, _)| [at % width, at / width][i])
        };
        let [columns, rows] = [0, 1].map(|i| {
            let (low, high) = (used(i).min(), used(i).max());
            low.unwrap_or(0)..high.unwrap_or(0) + 1
        });
        let size = [columns.len(), rows.len()];
        let start = [columns.start, rows.start];
        let mixed: Vec<[f32; 3]> = (colors.iter().zip(&self.colors).zip(&area))
            .map(|((new, old), inside)| if *inside { *new } else { *old })
            .collect();
        let blocks = find_blocks(&mixed, &grow(&area, width, 3.0), width, start, size);
        let part = || {
            rows.clone()
                .flat_map(|y| columns.clone().map(move |x| y * width + x))
        };
        Fill::new(Data {
            photo: self.photo,
            min: [0, 1].map(|i| self.min[i] + start[i] * self.scale),
            scale: self.scale,
            size,
            gain: self.gain,
            colors: part().map(|i| colors[i]).collect(),
            cover: part().map(|i| cover[i]).collect(),
            blocks,
        })
        .ok_or("the result could not be used".to_owned())
    }

    /// The network changes colors a little. Around the area, the difference is known.
    fn adapt(&self, colors: &mut [[f32; 3]], area: &[bool]) {
        const REACH: f32 = 20.0;
        /// More than this is not a small mistake, but something else.
        const MOST: f32 = 0.08;
        let width = self.size[0];
        let near = grow(area, width, 8.0);
        let known = (0..colors.len()).map(|i| {
            let counts = near[i] && !area[i];
            let [red, green, blue] = [0, 1, 2].map(|c| match counts {
                true => (self.colors[i][c] - colors[i][c]).clamp(-MOST, MOST),
                false => 0.0,
            });
            [red, green, blue, f32::from(counts)]
        });
        let around = blur(known.collect(), width, REACH);
        for (color, [red, green, blue, weight]) in colors.iter_mut().zip(around) {
            // Far from the edge, nothing is known.
            for (color, sum) in color.iter_mut().zip([red, green, blue]) {
                *color += sum / (weight + 2e-3);
            }
        }
    }
}

impl Cells {
    /// Of all cells that are not in the hole. Very bright ones do not count more than white.
    fn average_light(
        photo: &Pixels,
        min: [usize; 2],
        scale: usize,
        size: [usize; 2],
        hole: &[bool],
    ) -> f32 {
        let known = (0..hole.len()).into_par_iter().filter(|i| !hole[*i]);
        let (sum, count) = known
            .map(|i| {
                let at = [i % size[0], i / size[0]];
                let at = [0, 1].map(|i| min[i] + at[i] * scale + scale / 2);
                let at = at[1].min(photo.height - 1) * photo.width + at[0].min(photo.width - 1);
                let [red, green, blue] = photo.color(at).map(|v| v.clamp(0.0, 1.0));
                (f64::from(0.2126 * red + 0.7152 * green + 0.0722 * blue), 1)
            })
            .reduce(|| (0.0, 0), |a, b| (a.0 + b.0, a.1 + b.1));
        (sum / f64::from(count.max(1))) as f32
    }
}

/// The parts of `mask` that touch `start`.
fn connected(mask: &[bool], start: &[bool], width: usize) -> Vec<bool> {
    let mut result = start.to_vec();
    let mut open: Vec<usize> = (0..start.len()).filter(|i| start[*i]).collect();
    while let Some(i) = open.pop() {
        let x = i % width;
        let next = [
            (x > 0).then(|| i - 1),
            (x + 1 < width).then(|| i + 1),
            i.checked_sub(width),
            Some(i + width).filter(|i| *i < mask.len()),
        ];
        for i in next.into_iter().flatten() {
            if mask[i] && !result[i] {
                result[i] = true;
                open.push(i);
            }
        }
    }
    result
}

/// Finds places outside of `blocked` that look like each block of the filling. This one starts at
/// `start` and has the size `size`.
fn find_blocks(
    colors: &[[f32; 3]],
    blocked: &[bool],
    width: usize,
    start: [usize; 2],
    size: [usize; 2],
) -> Vec<Block> {
    /// Distance of the places that are tried, and of the cells that are compared.
    const TRIED: usize = 6;
    const COMPARED: usize = 2;
    /// Close places are better: they are equally sharp, and usually of the same material.
    const DISTANCE: f32 = 0.02;
    /// The squared differences where a place starts to be too different, and is useless.
    const SIMILAR: [f32; 2] = [0.002, 0.012];
    let height = colors.len() / width;
    let light = |c: &[f32; 3]| 0.3 * c[0] + 0.6 * c[1] + 0.1 * c[2];
    let smooth = blur(colors.iter().map(|c| [light(c)]).collect(), width, 3.0);
    let features: Vec<[f32; 4]> = (colors.iter().zip(&smooth))
        .map(|(c, [smooth])| [c[0], c[1], c[2], 2.0 * (light(c) - smooth)])
        .collect();

    // How many cells above and to the left are blocked.
    let mut sums = vec![0_u32; (width + 1) * (height + 1)];
    for y in 0..height {
        let mut row = 0;
        for x in 0..width {
            row += u32::from(blocked[y * width + x]);
            sums[(y + 1) * (width + 1) + x + 1] = sums[y * (width + 1) + x + 1] + row;
        }
    }
    let reach = STEP as i64;
    // For the middle of a block.
    let is_free = |[x, y]: [i64; 2]| {
        let inside =
            x >= reach && y >= reach && x + reach <= width as i64 && y + reach <= height as i64;
        inside && {
            let sum = |x: i64, y: i64| sums[y as usize * (width + 1) + x as usize];
            sum(x + reach, y + reach) + sum(x - reach, y - reach)
                == sum(x - reach, y + reach) + sum(x + reach, y - reach)
        }
    };
    let places: Vec<[i64; 2]> = (STEP..height)
        .step_by(TRIED)
        .flat_map(|y| {
            (STEP..width)
                .step_by(TRIED)
                .map(move |x| [x as i64, y as i64])
        })
        .filter(|at| is_free(*at))
        .collect();
    // The average difference of the blocks around two places.
    let difference = |a: [i64; 2], b: [i64; 2], most: f32| {
        let (mut sum, mut count) = (0.0, 0);
        for down in (-reach..reach).step_by(COMPARED) {
            let y = a[1] + down;
            if !(0..height as i64).contains(&y) {
                continue;
            }
            for along in (-reach..reach).step_by(COMPARED) {
                let x = a[0] + along;
                if (0..width as i64).contains(&x) {
                    let own = features[y as usize * width + x as usize];
                    let other = (b[1] + down) as usize * width + (b[0] + along) as usize;
                    let other = features[other];
                    for i in 0..4 {
                        sum += (own[i] - other[i]) * (own[i] - other[i]);
                    }
                    count += 1;
                }
            }
            // Cannot become the best any more.
            if sum > most * 64.0 {
                return f32::INFINITY;
            }
        }
        sum / count.max(1) as f32
    };
    let far = |way: [i64; 2]| {
        let part = way.map(|v| v as f32 / SIDE as f32);
        DISTANCE * (part[0] * part[0] + part[1] * part[1])
    };
    let cost = |at: [i64; 2], way: [i64; 2]| {
        let from = [0, 1].map(|i| at[i] + way[i]);
        match is_free(from) {
            true => difference(at, from, f32::INFINITY) + far(way),
            false => f32::INFINITY,
        }
    };
    let [columns, rows] = size.map(block_count);
    let middle = |i: usize| {
        let at = [i % columns, i / columns];
        [0, 1].map(|i| (start[i] + at[i] * STEP) as i64)
    };
    let mut found: Vec<([i64; 2], f32)> = (0..columns * rows)
        .into_par_iter()
        .map(|i| {
            let at = middle(i);
            let mut best = ([0; 2], f32::INFINITY);
            for from in &places {
                let way = [from[0] - at[0], from[1] - at[1]];
                let far = far(way);
                if far < best.1 {
                    let cost = difference(at, *from, best.1 - far) + far;
                    if cost < best.1 {
                        best = (way, cost);
                    }
                }
            }
            for (x, y) in (-2..=2).flat_map(|y| (-2..=2).map(move |x| (x, y))) {
                let way = [best.0[0] + x, best.0[1] + y];
                let cost = cost(at, way);
                if cost < best.1 {
                    best = (way, cost);
                }
            }
            best
        })
        .collect();
    // Blocks next to each other should continue the same thing, such as a line.
    const TOGETHER: f32 = 1.4;
    for _ in 0..2 {
        for i in 0..found.len() {
            let (x, y) = (i % columns, i / columns);
            let next = [
                (x > 0).then(|| i - 1),
                (y > 0).then(|| i - columns),
                (x + 1 < columns).then(|| i + 1),
                (y + 1 < rows).then(|| i + columns),
            ];
            let best = found[i].1 * TOGETHER;
            let ways = next.into_iter().flatten().map(|next| found[next]);
            let ways = ways.filter(|(way, known)| known.is_finite() && *way != found[i].0);
            let ways = ways.map(|(way, _)| (way, cost(middle(i), way)));
            let better = ways.min_by(|a, b| a.1.total_cmp(&b.1));
            if let Some(better) = better.filter(|(_, cost)| *cost < best) {
                found[i] = better;
            }
        }
    }
    found
        .into_iter()
        .map(|(way, cost)| Block {
            way: way.map(|v| v as i32),
            strength: match cost.is_finite() {
                true => 1.0 - smoothstep(SIMILAR[0], SIMILAR[1], cost - far(way)),
                false => 0.0,
            },
        })
        .collect()
}

/// For `Applied`.
pub fn mix(old: [f16; 3], filled: &Filled, strength: f32) -> [f16; 3] {
    std::array::from_fn(|i| {
        let old = old[i].to_f32();
        f16::from_f32(old + strength * filled.cover * (filled.color[i] - old))
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;

    const SIZE: [usize; 2] = [1800, 1200];

    fn noise(x: usize, y: usize) -> f32 {
        let hash = (x as u32).wrapping_mul(73_856_093) ^ (y as u32).wrapping_mul(19_349_663);
        let hash = (hash ^ (hash >> 13)).wrapping_mul(1_274_126_177);
        (hash >> 16) as f32 / 65_536.0 - 0.5
    }

    fn ground(x: usize, y: usize) -> [f32; 3] {
        let light = 0.1 + 0.1 * x as f32 / SIZE[0] as f32 + 0.04 * noise(x, y);
        [light, 1.2 * light, 0.8 * light]
    }

    /// Noise with a bright square.
    fn photo() -> Pixels {
        let color = |i: usize| {
            let (x, y) = (i % SIZE[0], i / SIZE[0]);
            match is_object(x, y) {
                true => [0.9, 0.2, 0.1],
                false => ground(x, y),
            }
        };
        let colors: Vec<_> = (0..SIZE[0] * SIZE[1]).map(color).collect();
        Pixels::new(&colors, SIZE[0])
    }

    fn is_object(x: usize, y: usize) -> bool {
        (600..840).contains(&x) && (300..500).contains(&y)
    }

    fn marked() -> Marked {
        let size = Marked::size_for(SIZE);
        let mask = (0..size[0] * size[1]).map(|i| is_object(i % size[0], i / size[0]));
        Marked {
            size,
            mask: mask.collect(),
            margin: 0.005,
        }
    }

    /// As if the network was perfect, except that everything is a bit too bright.
    fn perfect(view: &View) -> Fill {
        let (mut output, mask) = view.input();
        for i in 0..SIDE * SIDE {
            if mask[i] {
                let (cell, _) = view.cell(i % SIDE, i / SIDE);
                let x = view.min[0] + cell % view.size[0] * view.scale;
                let light = 0.1 + 0.1 * x as f32 / SIZE[0] as f32;
                for (c, part) in [1.0, 1.2, 0.8].into_iter().enumerate() {
                    output[c * SIDE * SIDE + i] = to_picture(part * light * view.gain) * 2.0 - 1.0;
                }
            }
        }
        output.iter_mut().for_each(|v| *v += 0.04);
        view.finish(&output, &vec![0.0; SIDE * SIDE]).unwrap()
    }

    /// For tests of other modules, too.
    pub fn example() -> (Pixels, Fill) {
        let photo = photo();
        let fill = perfect(&View::new(&photo, &marked(), [false; 3]).unwrap());
        (photo, fill)
    }

    #[test]
    fn light_survives_the_way_to_the_picture_and_back() {
        for light in [0.0, 0.001, 0.02, 0.18, 0.5, 0.7, 0.9, 1.3, 1.8] {
            let back = to_light(to_picture(light));
            assert!(
                (back - light).abs() < 0.01 * light + 1e-4,
                "{light}: {back}"
            );
        }
        assert!(to_picture(50.0) <= 1.0);
    }

    #[test]
    fn objects_disappear_in_all_orientations_and_noise_stays() {
        let photo = photo();
        for flips in [
            [false; 3],
            [true, false, true],
            [false, true, true],
            [true; 3],
        ] {
            let view = View::new(&photo, &marked(), flips).unwrap();
            let fill = perfect(&view);
            let filled = fill.apply(&photo);
            // A bit more than the object, but not much.
            assert!((48_000..75_000).contains(&filled.len()), "{}", filled.len());
            let (mut sum, mut square, mut count) = (0.0, 0.0, 0.0);
            for pixel in &filled {
                let at = pixel.index as usize;
                let (x, y) = (at % SIZE[0], at / SIZE[0]);
                assert!(fill.covers([x, y].map(|v| v as f64 / 1800.0)) || pixel.cover < 0.8);
                if is_object(x, y) {
                    assert!(pixel.cover > 0.99);
                    let smooth = 0.1 + 0.1 * x as f32 / SIZE[0] as f32;
                    let difference = pixel.color[0] - smooth;
                    sum += difference;
                    square += difference * difference;
                    count += 1.0;
                }
            }
            assert_eq!(count, 48_000.0);
            let (average, spread) = (sum / count, f32::sqrt(square / count));
            assert!(average.abs() < 0.004, "{flips:?}: {average}");
            // Of the noise around it.
            let real = 0.04 / f32::sqrt(12.0);
            assert!(
                (spread / real - 1.0).abs() < 0.3,
                "{flips:?}: {spread} {real}"
            );
        }
    }

    #[test]
    fn fillings_are_saved_and_nonsense_ignored() {
        let (photo, fill) = example();
        let json = fill.json().unwrap().clone();
        let loaded = Fill::load(fill.id.clone(), Some(&json));
        let colors = |fill: &Fill| -> Vec<_> {
            (fill.apply(&photo).iter())
                .map(|pixel| (pixel.index, pixel.color, pixel.cover))
                .collect()
        };
        assert!(colors(&loaded) == colors(&fill));
        assert!(!loaded.outline().is_empty());
        for (name, value) in [
            ("photo", json!([0, 5])),
            ("from", json!([1, 99_999_999])),
            ("scale", json!(0)),
            ("gain", json!(-1)),
            ("png", json!("abc")),
            ("blocks", json!("1 2 3")),
        ] {
            let mut odd = json.clone();
            odd[name] = value;
            let lost = Fill::load("x".to_owned(), Some(&odd));
            assert!(lost.is_lost() && lost.json().is_none(), "{name}");
            assert!(lost.apply(&photo).is_empty() && lost.outline().is_empty());
        }
        // Of another photo.
        let other = Pixels::new(&[[0.5; 3]; 600], 30);
        assert!(fill.apply(&other).is_empty());
    }

    #[test]
    fn shadows_only_count_next_to_the_object() {
        let mask = [true, true, false, true, true, false, false, false];
        let start = [true, false, false, false, false, false, false, false];
        let expected = [true, true, false, false, true, false, false, false];
        assert_eq!(connected(&mask, &start, 4), expected);
        assert_eq!(
            [0, 1, 2, 3, 4, 5].map(|i| mirrored(i, 2)),
            [0, 1, 1, 0, 0, 1]
        );
    }
}
