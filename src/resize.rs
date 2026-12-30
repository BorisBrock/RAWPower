//! Scales finished photos down and sharpens them, for the export.

use std::f32::consts::PI;

use rayon::prelude::*;

/// How many pixels of the result the filter reaches in each direction.
const REACH: f32 = 3.0;
/// Stronger changes would show as bright and dark lines along edges.
const MAX_SHARPENING: f32 = 0.15;

/// Pixels in sRGB, from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub width: usize,
    pub height: usize,
    pub pixels: Vec<[f32; 3]>,
}

pub fn to_linear(value: f32) -> f32 {
    if value <= 0.04045 {
        value / 12.92
    } else {
        ((value + 0.055) / 1.055).powf(2.4)
    }
}

pub fn to_srgb(value: f32) -> f32 {
    let value = value.clamp(0.0, 1.0);
    if value <= 0.0031308 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

/// The size with this long edge, or the same if it is not larger.
pub fn limited(size: [u32; 2], long_edge: Option<u32>) -> [u32; 2] {
    let longest = size[0].max(size[1]);
    match long_edge {
        Some(limit) if limit < longest => size.map(|side| {
            let side = f64::from(side) * f64::from(limit) / f64::from(longest);
            (side.round() as u32).max(1)
        }),
        _ => size,
    }
}

/// For each pixel of the result, the first one that counts, and the weights.
fn weights(from: usize, to: usize) -> Vec<(usize, Vec<f32>)> {
    let scale = from as f32 / to as f32;
    let sinc = |x: f32| {
        if x.abs() < 1e-5 {
            1.0
        } else {
            (PI * x).sin() / (PI * x)
        }
    };
    (0..to)
        .map(|i| {
            let center = (i as f32 + 0.5) * scale;
            let reach = REACH * scale;
            let first = (center - reach).floor().max(0.0) as usize;
            let last = ((center + reach).ceil() as usize).min(from);
            let weight = |x: usize| {
                let x = (x as f32 + 0.5 - center) / scale;
                if x.abs() < REACH {
                    sinc(x) * sinc(x / REACH)
                } else {
                    0.0
                }
            };
            let mut weights: Vec<f32> = (first..last).map(weight).collect();
            let sum: f32 = weights.iter().sum();
            weights.iter_mut().for_each(|weight| *weight /= sum);
            (first, weights)
        })
        .collect()
}

impl Picture {
    /// Lanczos, with linear light, or fine bright details would get darker.
    /// Only for smaller sizes.
    pub fn shrink(self, width: usize, height: usize) -> Self {
        if (width, height) == (self.width, self.height) {
            return self;
        }
        let add = |sum: &mut [f32; 3], pixel: &[f32; 3], weight: f32| {
            for (sum, value) in sum.iter_mut().zip(pixel) {
                *sum += value * weight;
            }
        };
        let columns = weights(self.width, width);
        let mut narrow = vec![[0.0; 3]; width * self.height];
        let rows = narrow
            .par_chunks_exact_mut(width)
            .zip(self.pixels.par_chunks_exact(self.width));
        rows.for_each_init(Vec::new, |linear, (target, source)| {
            linear.clear();
            linear.extend(source.iter().map(|pixel| pixel.map(to_linear)));
            for (target, (first, weights)) in target.iter_mut().zip(&columns) {
                for (pixel, weight) in linear[*first..].iter().zip(weights) {
                    add(target, pixel, *weight);
                }
            }
        });
        drop(self.pixels);

        let mut pixels = vec![[0.0; 3]; width * height];
        let rows = pixels
            .par_chunks_exact_mut(width)
            .zip(weights(self.height, height));
        rows.for_each(|(target, (first, weights))| {
            let sources = narrow[first * width..].chunks_exact(width);
            for (source, weight) in sources.zip(weights) {
                for (target, pixel) in target.iter_mut().zip(source) {
                    add(target, pixel, weight);
                }
            }
            for pixel in target {
                *pixel = pixel.map(to_srgb);
            }
        });
        Self {
            width,
            height,
            pixels,
        }
    }

    /// Makes the finest details stronger. Only changes the brightness, so that
    /// edges do not get colored lines.
    pub fn sharpen(&mut self, amount: f32) {
        if amount <= 0.0 {
            return;
        }
        // A blur with a radius of 0.6 pixels.
        const SIDE: f32 = 0.166;
        const MIDDLE: f32 = 1.0 - 2.0 * SIDE;
        let (width, height) = (self.width, self.height);
        let light: Vec<f32> = self
            .pixels
            .par_iter()
            .map(|[r, g, b]| 0.2126 * r + 0.7152 * g + 0.0722 * b)
            .collect();
        let mut blurred = vec![0.0; light.len()];
        let rows = blurred.par_chunks_exact_mut(width).enumerate();
        rows.for_each(|(y, target)| {
            let row = |y: usize| &light[y * width..][..width];
            let (above, here) = (row(y.saturating_sub(1)), row(y));
            let below = row((y + 1).min(height - 1));
            for (x, target) in target.iter_mut().enumerate() {
                *target = MIDDLE * here[x] + SIDE * (above[x] + below[x]);
            }
        });
        let rows = self.pixels.par_chunks_exact_mut(width).enumerate();
        rows.for_each(|(y, pixels)| {
            let (light, blurred) = (&light[y * width..], &blurred[y * width..][..width]);
            for (x, pixel) in pixels.iter_mut().enumerate() {
                let sides = blurred[x.saturating_sub(1)] + blurred[(x + 1).min(width - 1)];
                let blurred = MIDDLE * blurred[x] + SIDE * sides;
                let change = amount * (light[x] - blurred);
                let change = change.clamp(-MAX_SHARPENING, MAX_SHARPENING);
                *pixel = pixel.map(|value| (value + change).clamp(0.0, 1.0));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn picture(width: usize, height: usize, pixel: impl Fn(usize, usize) -> f32) -> Picture {
        Picture {
            width,
            height,
            pixels: (0..width * height)
                .map(|i| [pixel(i % width, i / width); 3])
                .collect(),
        }
    }

    #[test]
    fn the_long_edge_is_limited_but_never_enlarged() {
        assert_eq!(limited([6000, 4000], Some(2048)), [2048, 1365]);
        assert_eq!(limited([4000, 6000], Some(2048)), [1365, 2048]);
        assert_eq!(limited([600, 400], Some(2048)), [600, 400]);
        assert_eq!(limited([6000, 4000], None), [6000, 4000]);
        assert_eq!(limited([6000, 2], Some(100)), [100, 1]);
    }

    #[test]
    fn shrinking_keeps_places_and_the_amount_of_light() {
        let flat = picture(90, 60, |_, _| 0.4).shrink(41, 27);
        assert_eq!((flat.width, flat.height, flat.pixels.len()), (41, 27, 1107));
        assert!(flat.pixels.iter().all(|p| (p[0] - 0.4).abs() < 1e-4));

        // Half of the light, which is not the middle of the sRGB values.
        let lines = picture(400, 40, |x, _| (x % 2) as f32).shrink(100, 10);
        let middle = lines.pixels[5 * 100 + 50][1];
        assert!((middle - to_srgb(0.5)).abs() < 0.01, "{middle}");

        let halves = picture(400, 200, |x, y| f32::from(x >= 200 && y >= 100)).shrink(100, 50);
        let at = |x: usize, y: usize| halves.pixels[y * 100 + x][0];
        assert!(at(45, 40) < 0.05 && at(55, 20) < 0.05 && at(55, 30) > 0.95);
    }

    #[test]
    fn sharpening_only_changes_edges() {
        let before = picture(20, 20, |x, _| if x < 10 { 0.3 } else { 0.6 });
        let mut after = before.clone();
        after.sharpen(1.0);
        let row = |picture: &Picture| picture.pixels[5 * 20..][..20].to_vec();
        let (before, after) = (row(&before), row(&after));
        assert!(after[9][0] < 0.28 && after[10][0] > 0.62, "{after:?}");
        for x in (0..8).chain(12..20) {
            assert!((before[x][0] - after[x][0]).abs() < 1e-5);
        }
    }
}
