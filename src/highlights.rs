//! Rebuilds colours where the light was too bright for some colours of the sensor.
//!
//! Usually, green is lost first. Red and blue then still tell how bright a place is, and the
//! surroundings tell which colour it probably has. Where all three are lost, it becomes white.

use rawler::{
    CFA,
    imgop::Rect,
    rawimage::{RawImage, RawImageData, RawPhotometricInterpretation},
};
use rayon::prelude::*;

/// Pixels per side of the areas whose colour is measured. Even, like the pattern of most
/// sensors.
const CELL: usize = 16;
/// A colour is lost to an increasing degree between these parts of the highest value.
const LOST: [f32; 2] = [0.93, 0.99];

/// Needs values from 0 to 1, before the colours are interpolated.
pub fn rebuild(raw: &mut RawImage, gains: [f32; 3]) {
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return;
    };
    if !config.cfa.is_rgb() || !gains.iter().all(|gain| *gain > 0.0 && gain.is_finite()) {
        return;
    }
    if let RawImageData::Float(pixels) = &mut raw.data {
        rebuild_pixels(pixels, raw.width, &config.cfa, gains);
    }
}

/// Which pixels of a part of the photo are overexposed, before `rebuild` hides it.
pub fn lost_pixels(raw: &RawImage, area: Rect) -> Vec<bool> {
    let values = raw.data.as_f32();
    let cfa = match &raw.photometric {
        RawPhotometricInterpretation::Cfa(config) if config.cfa.is_rgb() && raw.cpp == 1 => {
            Some(&config.cfa)
        }
        _ => None,
    };
    let highest = cfa.map_or([1.0; 3], |cfa| highest_values(&values, raw.width, cfa));
    (0..area.d.w * area.d.h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (area.p.x + i % area.d.w, area.p.y + i / area.d.w);
            let first = (y * raw.width + x) * raw.cpp;
            let highest = cfa.map_or(1.0, |cfa| highest[cfa.color_at(y, x)]);
            (values[first..first + raw.cpp].iter()).any(|value| *value > LOST[0] * highest)
        })
        .collect()
}

fn rebuild_pixels(pixels: &mut [f32], width: usize, cfa: &CFA, gains: [f32; 3]) {
    let highest = highest_values(pixels, width, cfa);
    if !(pixels.par_iter()).any(|value| *value > LOST[0] * highest.into_iter().fold(9.0, f32::min))
    {
        return;
    }
    let source = pixels.to_vec();
    let height = source.len() / width;
    let tints = Tints::measure(&source, width, cfa, gains, highest);
    let rows = pixels.par_chunks_exact_mut(width).enumerate();
    rows.for_each(|(y, row)| {
        for (x, value) in row.iter_mut().enumerate() {
            let own = cfa.color_at(y, x);
            if *value <= LOST[0] * highest[own] {
                continue;
            }
            // The other colours were only measured next to it.
            let mut sums = [[0.0_f32; 2]; 3];
            for y in y.saturating_sub(1)..(y + 2).min(height) {
                for x in x.saturating_sub(1)..(x + 2).min(width) {
                    let sum = &mut sums[cfa.color_at(y, x)];
                    sum[0] += source[y * width + x];
                    sum[1] += 1.0;
                }
            }
            let mut near = sums.map(|[sum, count]| sum / count.max(1.0));
            near[own] = *value;
            let lost = [0, 1, 2].map(|c| lost(near[c], highest[c]));
            let light = [0, 1, 2].map(|c| near[c] * gains[c]);
            let rebuilt = rebuilt(light, lost, tints.at(x, y))[own] / gains[own];
            *value += (rebuilt - *value).max(0.0) * lost[own];
        }
    });
}

/// How much a value is lost, from 0 to 1.
fn lost(value: f32, highest: f32) -> f32 {
    let t = ((value / highest - LOST[0]) / (LOST[1] - LOST[0])).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The probable colour after the white balance. `tint` has the logarithms of the usual parts
/// of red, green and blue around there.
fn rebuilt(light: [f32; 3], lost: [f32; 3], tint: [f32; 3]) -> [f32; 3] {
    let known = lost.map(|lost| 1.0 - lost);
    let sum: f32 = known.iter().sum();
    // White where nothing is known.
    let certain = sum.min(1.0);
    let tint = tint.map(|value| (value * certain).exp());
    let levels = [0, 1, 2].map(|c| light[c] / tint[c]);
    let highest = levels.into_iter().fold(0.0, f32::max);
    // The average in stops. Otherwise, white clouds in a blue sky would get green edges.
    let logs = levels.map(|level| level.max(1e-6).ln());
    let measured = (0..3).map(|c| known[c] * logs[c]).sum::<f32>() / sum.max(1e-6);
    let level = highest + (measured.exp() - highest) * certain;
    // It was at least as bright as what the sensor could measure.
    let level = (0..3).fold(level, |level, c| level.max(lost[c] * levels[c]));
    // Only as far above the measured colours as it is around there.
    let most = |values: [f32; 3]| (0..3).map(|c| values[c] * known[c]).fold(0.0, f32::max);
    let (most_light, most_tint) = (most(light), most(tint).max(1e-6));
    tint.map(|tint| {
        let limit = most_light * (tint / most_tint).max(1.0);
        let value = tint * level;
        value + (value.min(limit) - value) * certain
    })
}

/// The value at which each colour is overexposed. Not always the 1 that the data about the
/// camera promise: then, many pixels have the same lower or higher value.
fn highest_values(pixels: &[f32], width: usize, cfa: &CFA) -> [f32; 3] {
    const FROM: f32 = 0.7;
    /// Up to 2.3, as some cameras go far beyond 1.
    const BINS: usize = 1600;
    const STEP: f32 = 0.001;
    let empty = || vec![[0_u32; BINS]; 3];
    let counts = (pixels.par_chunks_exact(width).enumerate())
        .fold(empty, |mut counts, (y, row)| {
            for (x, value) in row.iter().enumerate() {
                let bin = ((value - FROM) / STEP) as usize;
                if *value >= FROM && bin < BINS {
                    counts[cfa.color_at(y, x)][bin] += 1;
                }
            }
            counts
        })
        .reduce(empty, |mut a, b| {
            for (a, b) in a.iter_mut().flatten().zip(b.iter().flatten()) {
                *a += b;
            }
            a
        });
    [0, 1, 2].map(|color| {
        let counts = &counts[color];
        let (peak, count) = (counts.iter().enumerate())
            .max_by_key(|(_, count)| **count)
            .unwrap_or((0, &0));
        let below = &counts[peak.saturating_sub(30)..peak.saturating_sub(5)];
        let usual = below.iter().sum::<u32>() / below.len().max(1) as u32;
        let above: u32 = counts[(peak + 15).min(BINS)..].iter().sum();
        // Hardly anything can be brighter.
        let is_limit = !below.is_empty()
            && *count as usize > pixels.len() / 50_000
            && *count > 8 * usual
            && above < *count / 4;
        if is_limit {
            FROM + STEP * peak as f32
        } else {
            1.0
        }
    })
}

/// Colours of small areas. Those of overexposed ones come from their surroundings.
struct Tints {
    width: usize,
    height: usize,
    tints: Vec<[f32; 3]>,
}

impl Tints {
    fn measure(
        pixels: &[f32],
        width: usize,
        cfa: &CFA,
        gains: [f32; 3],
        highest: [f32; 3],
    ) -> Self {
        let height = pixels.len() / width;
        let (columns, rows) = (width.div_ceil(CELL), height.div_ceil(CELL));
        let cell = |i: usize| {
            let (left, top) = (i % columns * CELL, i / columns * CELL);
            let mut sums = [[0.0_f32; 2]; 3];
            for y in top..(top + CELL).min(height) {
                for x in left..(left + CELL).min(width) {
                    let color = cfa.color_at(y, x);
                    let value = pixels[y * width + x];
                    if value > LOST[0] * highest[color] {
                        return [0.0; 4];
                    }
                    sums[color][0] += value;
                    sums[color][1] += 1.0;
                }
            }
            let light = [0, 1, 2].map(|c| sums[c][0] / sums[c][1].max(1.0) * gains[c]);
            if light.iter().any(|light| *light < 1e-3) {
                return [0.0; 4];
            }
            let logs = light.map(f32::ln);
            let average = logs.iter().sum::<f32>() / 3.0;
            // Bright areas are more likely to be a part of the same thing.
            let weight = light.into_iter().fold(0.0, f32::max).min(1.0).powi(2);
            let [r, g, b] = logs.map(|log| (log - average).clamp(-1.0, 1.0) * weight);
            [r, g, b, weight]
        };
        let cells = (0..columns * rows).into_par_iter().map(cell).collect();
        Self {
            width: columns,
            height: rows,
            tints: spread(cells, columns, rows),
        }
    }

    /// Smoothly for a pixel.
    fn at(&self, x: usize, y: usize) -> [f32; 3] {
        let place = |at: usize, size: usize| {
            let at = ((at as f32 + 0.5) / CELL as f32 - 0.5).clamp(0.0, (size - 1) as f32);
            (at as usize, (at as usize + 1).min(size - 1), at.fract())
        };
        let (left, right, x) = place(x, self.width);
        let (top, bottom, y) = place(y, self.height);
        let cell = |x: usize, y: usize| self.tints[y * self.width + x];
        let mix = |a: [f32; 3], b: [f32; 3], t: f32| [0, 1, 2].map(|c| a[c] + (b[c] - a[c]) * t);
        let above = mix(cell(left, top), cell(right, top), x);
        let below = mix(cell(left, bottom), cell(right, bottom), x);
        mix(above, below, y)
    }
}

/// Fills gaps from smaller and smaller copies. The last value of each cell is its weight,
/// which the others have been multiplied with.
fn spread(cells: Vec<[f32; 4]>, width: usize, height: usize) -> Vec<[f32; 3]> {
    if width == 1 && height == 1 {
        let [r, g, b, weight] = cells[0];
        return vec![[r, g, b].map(|value| value / weight.max(1e-6))];
    }
    let (columns, rows) = (width.div_ceil(2), height.div_ceil(2));
    let mut smaller = vec![[0.0; 4]; columns * rows];
    for (i, cell) in cells.iter().enumerate() {
        let target = &mut smaller[i / width / 2 * columns + i % width / 2];
        for (sum, value) in target.iter_mut().zip(cell) {
            *sum += value;
        }
    }
    let smaller = Tints {
        width: columns,
        height: rows,
        tints: spread(smaller, columns, rows),
    };
    (cells.iter().enumerate())
        .map(|(i, [r, g, b, weight])| {
            // As if each cell of the smaller copy had `CELL` pixels per side.
            let place = |at: usize| at * CELL / 2 + CELL / 4;
            let around = smaller.at(place(i % width), place(i / width));
            // Cells that are dark compared to their surroundings know less.
            const ENOUGH: f32 = 0.05;
            let own = (weight / ENOUGH).min(1.0);
            let value = [r, g, b].map(|value| value / weight.max(1e-6));
            [0, 1, 2].map(|c| around[c] + (value[c] - around[c]) * own)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const GAINS: [f32; 3] = [2.0, 1.0, 1.5];
    const SIZE: usize = 192;

    /// A round light in front of a dark background, as the sensor sees it. Returns what it
    /// should be and what is rebuilt, both after the white balance, from the middle outwards.
    fn light(pattern: &str, color: [f32; 3], highest: f32) -> Vec<([f32; 3], [f32; 3])> {
        let cfa = CFA::new(pattern);
        let brightness = |x: usize, y: usize| {
            let middle = (SIZE / 2) as f32;
            let away = (x as f32 - middle).hypot(y as f32 - middle) / middle;
            (-2.0 * away * away).exp()
        };
        let mut pixels: Vec<f32> = (0..SIZE * SIZE)
            .map(|i| {
                let c = cfa.color_at(i / SIZE, i % SIZE);
                (brightness(i % SIZE, i / SIZE) * color[c] / GAINS[c]).min(highest)
            })
            .collect();
        rebuild_pixels(&mut pixels, SIZE, &cfa, GAINS);
        (SIZE / 2..SIZE - 6)
            .step_by(6)
            .map(|x| {
                let mut found = [0.0; 3];
                for (x, y) in (0..36).map(|i| (x + i % 6, SIZE / 2 + i / 6)) {
                    let c = cfa.color_at(y, x);
                    found[c] = pixels[y * SIZE + x] * GAINS[c] / brightness(x, y);
                }
                let light = brightness(x, SIZE / 2);
                (color.map(|c| c * light), found.map(|c| c * light))
            })
            .collect()
    }

    const BAYER: &str = "RGGB";
    const X_TRANS: &str = "GBGGRGRGRBGBGBGGRGGRGGBGBGBRGRGRGGBG";

    #[test]
    fn a_lost_color_is_rebuilt_from_the_others() {
        for pattern in [BAYER, X_TRANS] {
            // Also if the camera stops earlier than it should.
            for highest in [1.0, 0.9] {
                // Only green is overexposed.
                for (wanted, found) in light(pattern, [1.5, 1.4, 1.2], highest) {
                    for c in 0..3 {
                        let error = found[c] / wanted[c] - 1.0;
                        assert!(error.abs() < 0.06, "{pattern} {wanted:?} {found:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn what_is_lost_completely_is_white_and_brightest() {
        let found = light(BAYER, [9.0, 8.0, 7.0], 1.0);
        let [r, g, b] = found[0].1;
        assert!((r / g - 1.0).abs() < 0.02 && (b / g - 1.0).abs() < 0.02);
        assert!(r >= 1.99, "{r}");
        // No dark ring around it.
        for pair in found.windows(2) {
            let [inside, outside] = [pair[0].1, pair[1].1];
            for c in 0..3 {
                assert!(outside[c] < inside[c] * 1.05, "{inside:?} {outside:?}");
            }
        }
    }

    #[test]
    fn other_colors_stay_the_same() {
        // Bright, but nothing is lost.
        for (wanted, found) in light(BAYER, [1.8, 0.9, 0.3], 1.0) {
            for c in 0..3 {
                assert!((wanted[c] - found[c]).abs() < 1e-3, "{wanted:?} {found:?}");
            }
        }
    }

    /// Overexposes real photos on purpose, and tells how far the lost values are from the
    /// original ones: typically, and on average, in stops. Writes the original, the
    /// overexposed and the rebuilt one to target/highlights, all of them darker.
    /// `RAW_FOLDER=photos cargo test --release overexposed_photos -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn overexposed_photos_are_rebuilt() {
        let Some(folder) = std::env::var_os("RAW_FOLDER") else {
            println!("RAW_FOLDER not set, skipped");
            return;
        };
        std::fs::create_dir_all("target/highlights").unwrap();
        for file in std::fs::read_dir(folder).unwrap().flatten() {
            let source = rawler::rawsource::RawSource::new(&file.path()).unwrap();
            let decoder = rawler::get_decoder(&source).unwrap();
            let mut raw = decoder
                .raw_image(&source, &Default::default(), false)
                .unwrap();
            let gains = crate::colors::gains(&raw);
            raw.apply_scaling().unwrap();
            let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
                continue;
            };
            let (cfa, width) = (&config.cfa, raw.width);
            let mut original = raw.data.as_f32().into_owned();
            let mut sorted: Vec<f32> = original.iter().step_by(101).copied().collect();
            sorted.sort_by(f32::total_cmp);
            // A tenth of the values are lost.
            let limit = sorted[sorted.len() * 9 / 10];
            original.iter_mut().for_each(|value| *value /= limit);
            let lost: Vec<f32> = original.iter().map(|value| value.min(1.0)).collect();
            let mut rebuilt = lost.clone();
            let start = std::time::Instant::now();
            rebuild_pixels(&mut rebuilt, width, cfa, gains);
            let time = start.elapsed();
            let error = |pixels: &[f32]| {
                let pairs = original.iter().zip(pixels).step_by(7);
                let mut errors: Vec<f32> = pairs
                    .filter(|(original, _)| **original > 1.05)
                    .map(|(original, value)| (original / value).log2().abs())
                    .collect();
                errors.sort_by(f32::total_cmp);
                let average = errors.iter().sum::<f32>() / errors.len() as f32;
                format!("{:.2}/{average:.2}", errors[errors.len() / 2])
            };
            let name = file.file_name().to_string_lossy().into_owned();
            let (lost_error, error) = (error(&lost), error(&rebuilt));
            println!("{name}: {lost_error} becomes {error}, in {time:.1?}");
            let matrix =
                rawler::imgop::matrix::pseudo_inverse(crate::colors::srgb_to_camera(&raw).unwrap());
            let step = width.div_ceil(700) / 6 * 6 + 6;
            let (columns, rows) = (width / step, original.len() / width / step);
            let size = [columns as u32, rows as u32];
            let mut picture = image::RgbImage::new(3 * size[0], size[1]);
            let brightest = sorted[sorted.len() * 999 / 1000] / limit;
            for (part, pixels) in [&original, &lost, &rebuilt].into_iter().enumerate() {
                for (x, y) in (0..columns * rows).map(|i| (i % columns, i / columns)) {
                    let mut sums = [[0.0_f32; 2]; 3];
                    for (x, y) in (0..36).map(|i| (x * step + i % 6, y * step + i / 6)) {
                        let sum = &mut sums[cfa.color_at(y, x)];
                        sum[0] += pixels[y * width + x];
                        sum[1] += 1.0;
                    }
                    let light = [0, 1, 2].map(|c| sums[c][0] / sums[c][1] * gains[c] / brightest);
                    let color = rawler::imgop::matrix::multiply_row1(&matrix, &light);
                    let color = color.map(|v| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8);
                    picture.put_pixel((part * columns + x) as u32, y as u32, image::Rgb(color));
                }
            }
            picture
                .save(format!("target/highlights/{name}.png"))
                .unwrap();
        }
    }
}
