//! Finds the two colours that each pixel of a Bayer sensor has not measured, with the crate
//! `raw-power-demosaic`.

use raw_power_demosaic::Mosaic;
use rawler::{
    imgop::Rect,
    pixarray::Color2D,
    rawimage::{RawImage, RawPhotometricInterpretation},
};

use crate::raw::whole;

/// Fewer pixels per side are no photo.
const SMALLEST: usize = 32;

/// The colours of the sensor in `area`, or `None` if it is no usual Bayer sensor. Needs
/// values from 0 to 1. `gains` are those of the white balance; the result is without them.
pub fn demosaic(raw: &RawImage, gains: [f32; 3], area: Rect) -> Option<Color2D<f32, 3>> {
    let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
        return None;
    };
    let cfa = &config.cfa;
    let is_bayer = raw.cpp == 1 && (cfa.width, cfa.height) == (2, 2) && cfa.is_rgb();
    if !is_bayer || raw.fuji_rotation_width.is_some() {
        return None;
    }
    // The pixels outside of it have not seen any light.
    let lit = raw.active_area.unwrap_or(whole(raw));
    let starts = [(0, 0), (1, 0), (0, 1), (1, 1)];
    let red = starts.into_iter().find(|&(x, y)| cfa.color_at(y, x) == 0)?;
    // Green and red are never on the same diagonal.
    if cfa.color_at(red.1 + 1, red.0 + 1) != 2 {
        return None;
    }
    let mosaic = Mosaic {
        values: &raw.data.as_f32(),
        width: raw.width,
        columns: [lit.p.x, lit.p.x + lit.d.w],
        rows: [lit.p.y, lit.p.y + lit.d.h],
        red,
    };
    let inside = area.p.x >= lit.p.x
        && area.p.y >= lit.p.y
        && area.p.x + area.d.w <= mosaic.columns[1]
        && area.p.y + area.d.h <= mosaic.rows[1];
    if !inside || lit.d.w < SMALLEST || lit.d.h < SMALLEST || area.d.w == 0 {
        return None;
    }
    let [width, height] = [area.d.w, area.d.h];
    let pixels = mosaic.interpolate(gains, [area.p.x, area.p.y], [width, height]);
    Some(Color2D::new_with(pixels, width, height))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use rawler::{
        CFA,
        cfa::PlaneColor,
        imgop::sensor::{Demosaic, bayer::ppg::PPGDemosaic},
        pixarray::PixF32,
    };
    use rayon::prelude::*;

    use super::*;

    const GAINS: [f32; 3] = [2.0, 1.0, 1.5];

    /// Measures only one colour per pixel, and finds the others again.
    fn restore(
        picture: &[[f32; 3]],
        width: usize,
        cfa: &CFA,
        gains: [f32; 3],
    ) -> (Vec<f32>, Vec<[f32; 3]>) {
        let height = picture.len() / width;
        let values: Vec<f32> = picture
            .iter()
            .enumerate()
            .map(|(i, pixel)| pixel[cfa.color_at(i / width, i % width)])
            .collect();
        let starts = [(0, 0), (1, 0), (0, 1), (1, 1)];
        let mosaic = Mosaic {
            values: &values,
            width,
            columns: [0, width],
            rows: [0, height],
            red: (starts.into_iter())
                .find(|&(x, y)| cfa.color_at(y, x) == 0)
                .unwrap(),
        };
        let result = mosaic.interpolate(gains, [0, 0], [width, height]);
        (values, result)
    }

    /// More than one tile, and with odd sizes.
    const SIZE: [usize; 2] = [701, 203];

    fn picture(color: impl Fn(f32, f32) -> [f32; 3]) -> Vec<[f32; 3]> {
        let [width, height] = SIZE;
        (0..width * height)
            .map(|i| color((i % width) as f32, (i / width) as f32))
            .collect()
    }

    fn worst(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
        let pairs = a.as_flattened().iter().zip(b.as_flattened());
        pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
    }

    #[test]
    fn finds_smooth_colors_in_all_patterns() {
        let picture = picture(|x, y| [0.1 + x / 3000.0, 0.5 - y / 1000.0, 0.2 + (x + y) / 5000.0]);
        for pattern in ["RGGB", "BGGR", "GRBG", "GBRG"] {
            let (_, found) = restore(&picture, SIZE[0], &CFA::new(pattern), GAINS);
            let worst = worst(&picture, &found);
            assert!(worst < 0.002, "{pattern}: {worst}");
        }
    }

    #[test]
    fn keeps_what_was_measured() {
        let noise = |x: f32, y: f32| ((x * 12.9898 + y * 78.233).sin() * 43758.547).fract().abs();
        let picture = picture(|x, y| [0.0, 1.0, 2.0].map(|c| noise(x + c * 7.0, y) * 1.5));
        let cfa = CFA::new("GRBG");
        let (values, found) = restore(&picture, SIZE[0], &cfa, GAINS);
        for (i, (value, pixel)) in values.iter().zip(&found).enumerate() {
            let own = pixel[cfa.color_at(i / SIZE[0], i % SIZE[0])];
            assert!((own - value).abs() < 1e-5, "{own} instead of {value}");
            assert!(pixel.iter().all(|value| value.is_finite()));
        }
    }

    #[test]
    fn gray_edges_stay_gray() {
        let edges = [
            picture(|x, _| [if x < 100.0 { 0.05 } else { 0.8 }; 3]),
            picture(|_, y| [if y < 101.0 { 0.05 } else { 0.8 }; 3]),
        ];
        for edge in edges {
            // What the sensor sees before the white balance.
            let seen: Vec<_> = (edge.iter())
                .map(|pixel| [0, 1, 2].map(|c| pixel[c] / GAINS[c]))
                .collect();
            let (_, found) = restore(&seen, SIZE[0], &CFA::new("RGGB"), GAINS);
            let found: Vec<_> = (found.iter())
                .map(|pixel| [0, 1, 2].map(|c| pixel[c] * GAINS[c]))
                .collect();
            let worst = worst(&edge, &found);
            assert!(worst < 0.02, "{worst}");
        }
    }

    #[test]
    fn details_of_red_do_not_become_green() {
        let lines = picture(|x, y| {
            let light = (1.0 + ((x * 0.8 + y * 1.3).sin())) / 2.0;
            [0.05 + 0.4 * light, 0.1, 0.05]
        });
        let cfa = CFA::new("RGGB");
        let (_, found) = restore(&lines, SIZE[0], &cfa, GAINS);
        let errors = found.iter().map(|pixel| (pixel[1] - 0.1).abs());
        let average = errors.sum::<f32>() / found.len() as f32;
        assert!(average < 0.003, "{average}");
    }

    /// Compares it with the simple method of rawler: how long it takes, and how close it gets
    /// to photos that were made smaller, so that all colours are known. Higher is better.
    /// `RAW_FOLDER=photos cargo test --release compare_demosaic -- --ignored --nocapture`
    /// `PICTURES` is a folder for the results.
    #[test]
    #[ignore]
    fn compare_demosaic() {
        let Some(folder) = std::env::var_os("RAW_FOLDER") else {
            println!("RAW_FOLDER not set, skipped");
            return;
        };
        let mut files: Vec<_> = std::fs::read_dir(folder)
            .unwrap()
            .map(|file| file.unwrap().path())
            .collect();
        files.sort();
        let simple = |values: Vec<f32>, width: usize, cfa: &CFA, colors: &PlaneColor| {
            let height = values.len() / width;
            let pixels = PixF32::new_with(values, width, height);
            let area = pixels.rect();
            PPGDemosaic::new().demosaic(&pixels, cfa, colors, area).data
        };
        let mut sums = [0.0; 5];
        for path in &files {
            let source = rawler::rawsource::RawSource::new(path).unwrap();
            let decoder = rawler::get_decoder(&source).unwrap();
            let mut raw = decoder
                .raw_image(&source, &Default::default(), false)
                .unwrap();
            raw.apply_scaling().unwrap();
            let gains = crate::colors::gains(&raw);
            let RawPhotometricInterpretation::Cfa(config) = &raw.photometric else {
                continue;
            };
            let (cfa, width, height) = (&config.cfa, raw.width, raw.height);
            let values = raw.data.as_f32().into_owned();

            // The best of some runs, as the first ones include getting memory.
            let area = raw.active_area.unwrap();
            let time = |run: &dyn Fn() -> Vec<[f32; 3]>| {
                let times = (0..4).map(|_| {
                    let start = Instant::now();
                    std::hint::black_box(run());
                    start.elapsed().as_secs_f32() * 1000.0
                });
                times.fold(f32::MAX, f32::min)
            };
            use rawler::imgop::develop::{Intermediate, ProcessingStep, RawDevelop};
            let steps = vec![
                ProcessingStep::Demosaic,
                ProcessingStep::CropActiveArea,
                ProcessingStep::CropDefault,
            ];
            let develop = RawDevelop { steps };
            let crop = raw.crop_area.unwrap_or(area);
            let times = [
                time(&|| match develop.develop_intermediate(&raw).unwrap() {
                    Intermediate::ThreeColor(image) => image.data,
                    _ => unreachable!(),
                }),
                time(&|| demosaic(&raw, gains, crop).unwrap().data),
                time(&|| crate::raw::load(path).ok().unwrap().pixels),
            ];

            // Symmetric around a pixel, so all colours are from the same place.
            const WEIGHTS: [f32; 5] = [0.5, 1.0, 1.0, 1.0, 0.5];
            let size = [area.d.w / 4 - 2, area.d.h / 4 - 2];
            let truth: Vec<[f32; 3]> = (0..size[0] * size[1])
                .into_par_iter()
                .map(|i| {
                    let (x, y) = (i % size[0] * 4 + area.p.x, i / size[0] * 4 + area.p.y);
                    let mut sums = [[0.0; 2]; 3];
                    for (dx, dy) in (0..25).map(|i| (i % 5, i / 5)) {
                        let weight = WEIGHTS[dx] * WEIGHTS[dy];
                        let sum = &mut sums[cfa.color_at(y + dy, x + dx)];
                        sum[0] += values[(y + dy) * width + x + dx] * weight;
                        sum[1] += weight;
                    }
                    sums.map(|[sum, weight]| sum / weight)
                })
                .collect();
            let (small, found) = restore(&truth, size[0], cfa, gains);
            let old = simple(small, size[0], cfa, &config.colors);
            let mut greens: Vec<f32> = truth.iter().map(|pixel| pixel[1]).collect();
            greens.sort_by(f32::total_cmp);
            let brighter = 1.0 / greens[greens.len() * 99 / 100].max(0.001);
            let shown = |pixel: &[f32; 3]| {
                [0, 1, 2].map(|c| {
                    let value = pixel[c] * gains[c] / gains[1] * brighter;
                    value.clamp(0.0, 1.0).powf(1.0 / 2.2)
                })
            };
            let quality = |found: &[[f32; 3]]| {
                let errors = truth.iter().zip(found).map(|(a, b)| {
                    let (a, b) = (shown(a), shown(b));
                    (0..3).map(|c| (a[c] - b[c]).powi(2) as f64).sum::<f64>() / 3.0
                });
                -10.0 * (errors.sum::<f64>() / truth.len() as f64).log10()
            };
            let result = [quality(&old), quality(&found)];
            let name = path.file_stem().unwrap().to_string_lossy();
            println!(
                "{name}: {:.1} → {:.1} dB, {:.0} → {:.0} ms, {:.0} ms to load it",
                result[0], result[1], times[0], times[1], times[2]
            );
            let [before, after, load] = times.map(f64::from);
            for (sum, value) in (sums.iter_mut()).zip([result[0], result[1], before, after, load]) {
                *sum += value / files.len() as f64;
            }

            let Some(folder) = std::env::var_os("PICTURES") else {
                continue;
            };
            let folder = std::path::PathBuf::from(folder);
            let save = |title: &str, pixels: &[[f32; 3]], width: usize| {
                let height = pixels.len() / width;
                let bytes = pixels.iter().flat_map(shown).map(|v| (v * 255.0) as u8);
                image::RgbImage::from_raw(width as u32, height as u32, bytes.collect())
                    .unwrap()
                    .save(folder.join(format!("{name}-{title}.png")))
                    .unwrap();
            };
            save("small-truth", &truth, size[0]);
            save("small-old", &old, size[0]);
            save("small-new", &found, size[0]);
            let pixels = PixF32::new_with(values.clone(), width, height);
            let method = PPGDemosaic::new();
            let old = method.demosaic(&pixels, cfa, &config.colors, area).data;
            save("full-old", &old, area.d.w);
            let new = demosaic(&raw, gains, area).unwrap().data;
            save("full-new", &new, area.d.w);
        }
        println!("Average: {sums:.2?}");
    }
}
