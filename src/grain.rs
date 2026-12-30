//! Grain like that of film. The preview gets it from `develop.wgsl`, which does the same. Files
//! only get it once they have their final size, as scaling them down would remove most of it.

use rayon::prelude::*;

use crate::{encode::noise, resize::Picture};

/// Grains along the long edge of the photo with a neutral size.
const GRAINS: f32 = 2000.0;
/// How much the size changes this at the ends of the slider, in powers of two.
const SIZE_RANGE: f32 = 1.5;
/// How far the brightness varies around the middle tones, if the slider is at its end.
const STRENGTH: f32 = 0.12;

/// For a place in pixels, and grains that are this large. Varies around 0 by about 1.
fn layer([x, y]: [f32; 2], cell: f32, [cos, sin]: [f32; 2], start: i32) -> f32 {
    // Finer grains than pixels cancel each other out.
    let size = cell.max(1.0);
    let at = [cos * x - sin * y, sin * x + cos * y].map(|v| v / size);
    let whole = at.map(f32::floor);
    // Added to whole numbers, as `at` would lose its precision.
    let corner = whole.map(|v| (v as i32 + start) as usize);
    let [right, below] = [0, 1].map(|i| {
        let part = at[i] - whole[i];
        part * part * (3.0 - 2.0 * part)
    });
    let weights = [
        (1.0 - right) * (1.0 - below),
        right * (1.0 - below),
        (1.0 - right) * below,
        right * below,
    ];
    let (mut sum, mut squares) = (0.0, 0.0);
    for (i, weight) in weights.into_iter().enumerate() {
        let value = noise(corner[0] + i % 2, corner[1] + i / 2);
        sum += weight * (value - 0.5);
        squares += weight * weight;
    }
    // Divided, so that it varies as much between the corners as on them.
    3.4641 * sum / squares.sqrt() * cell.min(1.0)
}

/// Turned against each other, so that nobody sees their squares.
fn grain(place: [f32; 2], cell: f32) -> f32 {
    0.8 * layer(place, cell, [0.8829, 0.4695], 10000)
        + 0.6 * layer(place, 2.1 * cell, [0.6157, -0.7880], 30000)
}

impl Picture {
    /// `amount` is from 0 to 1, and `size` from -1 to 1.
    pub fn add_grain(&mut self, amount: f32, size: f32) {
        if amount <= 0.0 {
            return;
        }
        let long = self.width.max(self.height) as f32;
        let cell = long / GRAINS * (SIZE_RANGE * size).exp2();
        let rows = self.pixels.par_chunks_exact_mut(self.width).enumerate();
        rows.for_each(|(y, pixels)| {
            for (x, pixel) in pixels.iter_mut().enumerate() {
                let [r, g, b] = *pixel;
                let light = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
                // Film has none where it is black or white.
                let strength = STRENGTH * amount * 4.0 * light * (1.0 - light);
                let change = strength * grain([x as f32 + 0.5, y as f32 + 0.5], cell);
                *pixel = pixel.map(|value| (value + change).clamp(0.0, 1.0));
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How far gray pixels of a picture with this width are from their average.
    fn variation(width: usize, value: f32, size: f32) -> f32 {
        let mut picture = Picture {
            width,
            height: 200,
            pixels: vec![[value; 3]; width * 200],
        };
        picture.add_grain(1.0, size);
        assert!(picture.pixels.iter().all(|[r, g, b]| r == g && g == b));
        let count = picture.pixels.len() as f32;
        let average = picture.pixels.iter().map(|p| p[0]).sum::<f32>() / count;
        assert!((average - value).abs() < 0.01, "{average}");
        let squares = picture.pixels.iter().map(|p| (p[0] - average).powi(2));
        (squares.sum::<f32>() / count).sqrt()
    }

    #[test]
    fn grain_is_strongest_in_the_midtones() {
        let middle = variation(4000, 0.5, 0.0);
        assert!((0.1..0.14).contains(&middle), "{middle}");
        assert!(variation(4000, 0.1, 0.0) < 0.5 * middle);
        assert_eq!(variation(4000, 0.0, 0.0), 0.0);
        assert_eq!(variation(4000, 1.0, 0.0), 0.0);
    }

    #[test]
    fn small_pictures_show_less_of_fine_grain() {
        let [large, small] = [4000, 500].map(|width| variation(width, 0.5, 0.0));
        assert!(
            small < 0.5 * large && small > 0.1 * large,
            "{small} {large}"
        );
        assert!(variation(500, 0.5, 1.0) > 1.5 * small);
    }
}
