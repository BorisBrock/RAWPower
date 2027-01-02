//! Measures a photo for clarity, texture, glow and the removal of haze, which depend on
//! what is around a pixel. The result is small and does not depend on the sliders, so it
//! is only made once; the shader combines it with the pixels.
//!
//! Based on LightCraft and craft-libs, see licenses/LightCraft-MIT.txt. The haze
//! is found with the dark channel prior (He, Sun and Tang, 2009), and all
//! effects follow edges with guided filters (by the same authors, 2010).

use rayon::prelude::*;

use crate::lens::KNOTS;

/// Longest edge of the small copy that is measured. More would take longer, but look
/// the same, as the filters below are much wider than its pixels.
const LONG_EDGE: usize = 512;
/// The same for texture, which is about smaller details.
const FINE_EDGE: usize = 1024;

/// How far clarity looks around, as a part of the long edge, and how strong edges
/// have to be to be kept, in stops squared. The same for haze follows below, but
/// for square roots of the light.
const CLARITY_REACH: f32 = 0.012;
const CLARITY_EDGES: f32 = 0.8;
/// Lower than for clarity, so that wrinkles and edges stay when skin becomes smooth.
const TEXTURE_REACH: f32 = 0.002;
const TEXTURE_EDGES: f32 = 0.2;
/// For highlights: wider, and without details up to the size of the stones in a wall, which
/// would otherwise count as edges and lose their contrast.
const AREA_REACH: f32 = 0.012;
const AREA_EDGES: f32 = 0.4;
const AREA_DETAILS: f32 = 0.005;
const HAZE_REACH: f32 = 0.029;
const HAZE_EDGES: f32 = 1e-3;
/// Something within this distance is expected to be dark, unless there is haze.
const PATCH: f32 = 0.012;

/// How far the light of the glow gets, as parts of the long edge, and how much of it. Like the
/// mist filters for lenses: bright close to a lamp, and with a wide, weak end.
const GLOW: [(f32, f32); 4] = [(0.004, 0.3), (0.012, 0.3), (0.035, 0.25), (0.09, 0.15)];
/// The brightness of which half glows, compared with `Surroundings::white`.
const GLOW_START: f32 = 0.25;

/// How many values there are in `Haze::gains`. Also in `develop.wgsl`.
pub const GAINS: usize = 20;
/// Only some pixels are used for those.
const GAIN_STEP: usize = 7;
const MAX_GAIN: f32 = 2.64;
const GAIN_POWER: f32 = 0.55;

// The same as in the shader.
const MIDDLE_GREY: f32 = 0.18;
const DARKEST: f32 = 1e-5;
const MAX_DARK: f32 = 1.5;
const HAZE_REMOVED: f32 = 0.95;
const MIN_TRANSMISSION: f32 = 0.35;
const SKY_RANGE: f32 = 0.3;
const MAX_VEIL: f32 = 0.9;

/// What the shader needs to know about the surroundings of each pixel.
pub struct Surroundings {
    pub width: usize,
    pub height: usize,
    /// Two lines, as slope and offset. The first one tells how bright the
    /// surroundings are, for the brightness of a pixel, both in stops from middle
    /// grey. The other one does so for the haze and the darkest color.
    pub guides: Vec<[f32; 4]>,
    /// The first one again, but for closer surroundings, and with more pixels.
    pub fine_width: usize,
    /// Then those for highlights, which ignore coarse texture.
    pub fine_guides: Vec<[f32; 4]>,
    /// The light that bright areas would scatter to each place, in Rec. 2020. As large as `guides`.
    pub glow: Vec<[f32; 3]>,
    pub haze: Haze,
    /// How bright the brightest areas are, in stops from the brightest light that the sensor
    /// can measure. More if that has been rebuilt.
    pub white: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Haze {
    /// Square roots of its color in Rec. 2020.
    pub color: [f32; 3],
    /// How much brighter the photo has to be when haze is removed, for evenly
    /// spaced strengths up to 1. The shader blends between them.
    pub gains: [f32; GAINS],
}

/// `average` returns the light of an area. It gets the column and row of its first
/// pixel, and of the first one to the right and below that is no longer part of it. `corners` is
/// that of the lens.
pub fn measure(
    [width, height]: [usize; 2],
    average: impl Fn([usize; 2], [usize; 2]) -> [f32; 3] + Sync,
    corners: Option<&[f32; KNOTS]>,
) -> Surroundings {
    let ([fine_w, fine_h], fine) = shrink([width, height], FINE_EDGE, |from, to| {
        let light = average(from, to);
        // Dark corners would look like less haze.
        let middle = |from: usize, to: usize, length: usize| (from + to) as f32 - length as f32;
        let (across, down) = (
            middle(from[0], to[0], width),
            middle(from[1], to[1], height),
        );
        let distance = across.hypot(down) / (width as f32).hypot(height as f32);
        let brighter = corners.map_or(1.0, |corners| at_distance(corners, distance));
        to_rec2020(light).map(|v| if v > 0.0 { v * brighter } else { 0.0 })
    });
    // From the first copy, as it takes long to go through all pixels of the photo.
    let ([w, h], pixels) = shrink(
        [fine_w, fine_h],
        LONG_EDGE,
        |[left, top], [right, bottom]| {
            let mut sum = [0.0; 3];
            for pixel in (top..bottom).flat_map(|y| &fine[y * fine_w..][left..right]) {
                sum = [0, 1, 2].map(|i| sum[i] + pixel[i]);
            }
            sum.map(|sum| sum / ((right - left) * (bottom - top)) as f32)
        },
    );

    let around = |pixels: &[[f32; 3]], width: usize, reach: f32, edges: f32| {
        let light: Vec<f32> = pixels.par_iter().map(|pixel| stops(*pixel)).collect();
        let long_edge = width.max(pixels.len() / width) as f32;
        guided(&light, &light, width, reach * long_edge, edges)
    };
    let ((texture, areas), (clarity, (haze_guides, haze))) = rayon::join(
        || {
            rayon::join(
                || around(&fine, fine_w, TEXTURE_REACH, TEXTURE_EDGES),
                || areas(&fine, fine_w),
            )
        },
        || {
            rayon::join(
                || around(&pixels, w, CLARITY_REACH, CLARITY_EDGES),
                || find_haze(&pixels, w),
            )
        },
    );
    let white = white(pixels.iter().map(|pixel| luminance(*pixel)).collect());
    Surroundings {
        width: w,
        height: h,
        guides: clarity
            .iter()
            .zip(&haze_guides)
            .map(|(clarity, haze)| [clarity[0], clarity[1], haze[0], haze[1]])
            .collect(),
        fine_width: fine_w,
        fine_guides: (texture.iter().zip(&areas))
            .map(|(texture, area)| [texture[0], texture[1], area[0], area[1]])
            .collect(),
        glow: glow(&pixels, w, white),
        haze,
        white,
    }
}

/// Lines that turn the brightness of a pixel into that of the area it is in.
fn areas(pixels: &[[f32; 3]], width: usize) -> Vec<[f32; 2]> {
    let long_edge = width.max(pixels.len() / width) as f32;
    let light = pixels.par_iter().map(|pixel| [stops(*pixel)]).collect();
    // Only edges between areas are left.
    let smooth = blur(light, width, AREA_DETAILS * long_edge).into_flattened();
    guided(&smooth, &smooth, width, AREA_REACH * long_edge, AREA_EDGES)
}

/// A copy whose longest edge has up to `long_edge` pixels, and its size. `average` is like that
/// of `measure`.
fn shrink(
    [width, height]: [usize; 2],
    long_edge: usize,
    average: impl Fn([usize; 2], [usize; 2]) -> [f32; 3] + Sync,
) -> ([usize; 2], Vec<[f32; 3]>) {
    let scale = (width.max(height) as f32 / long_edge as f32).max(1.0);
    let small = |length: usize| ((length as f32 / scale).round() as usize).clamp(1, length);
    let (w, h) = (small(width), small(height));
    let pixels = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            average(
                [x * width / w, y * height / h],
                [(x + 1) * width / w, (y + 1) * height / h],
            )
        })
        .collect();
    ([w, h], pixels)
}

/// Mostly the light of bright areas, spread over what is around them. As light adds up, this
/// stays right for any exposure.
fn glow(pixels: &[[f32; 3]], width: usize, white: f32) -> Vec<[f32; 3]> {
    let height = pixels.len() / width;
    let long_edge = width.max(height) as f32;
    // Mirrors the photo at its edges. `blur` would repeat the last pixels, so that a lamp there
    // became a long line.
    let border = (2.0 * GLOW[GLOW.len() - 1].0 * long_edge).ceil() as usize;
    let mirrored = |at: usize, length: usize| {
        let at = (at + 2 * length * border - border) % (2 * length);
        at.min(2 * length - 1 - at)
    };
    let (wide, high) = (width + 2 * border, height + 2 * border);
    let start = GLOW_START * white.exp2();
    let source: Vec<[f32; 3]> = (0..wide * high)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (mirrored(i % wide, width), mirrored(i / wide, height));
            let pixel = pixels[y * width + x];
            // The same as in the shader.
            let light = luminance(pixel);
            pixel.map(|v| v * light / (light + start))
        })
        .collect();
    let blurred: Vec<_> = (GLOW.par_iter())
        .map(|(reach, part)| (blur(source.clone(), wide, reach * long_edge), part))
        .collect();
    (0..pixels.len())
        .map(|i| {
            let at = (i / width + border) * wide + i % width + border;
            let mut sum = [0.0; 3];
            for (light, part) in &blurred {
                sum = [0, 1, 2].map(|c| sum[c] + *part * light[at][c]);
            }
            sum
        })
        .collect()
}

/// Without the very brightest pixels, which are often lamps or reflections.
pub fn white(light: Vec<f32>) -> f32 {
    let skipped = light.len() * 3 / 1000;
    let last = light.len().saturating_sub(1 + skipped);
    nth(light, last).max(DARKEST).log2()
}

fn at_distance(table: &[f32; KNOTS], distance: f32) -> f32 {
    let at = distance.clamp(0.0, 1.0) * (KNOTS - 1) as f32;
    let i = (at as usize).min(KNOTS - 2);
    table[i] + (table[i + 1] - table[i]) * (at - i as f32)
}

/// With this larger color space, vivid colors rarely lack one of the three
/// completely, which would look as if they had no haze.
fn to_rec2020([r, g, b]: [f32; 3]) -> [f32; 3] {
    [
        0.6274039 * r + 0.329283 * g + 0.0433131 * b,
        0.0690973 * r + 0.9195404 * g + 0.0113623 * b,
        0.0163914 * r + 0.0880133 * g + 0.8955953 * b,
    ]
}

fn luminance([r, g, b]: [f32; 3]) -> f32 {
    0.2627002 * r + 0.6779981 * g + 0.0593017 * b
}

fn stops(pixel: [f32; 3]) -> f32 {
    (luminance(pixel).max(DARKEST) / MIDDLE_GREY).log2()
}

fn lowest([r, g, b]: [f32; 3]) -> f32 {
    r.min(g).min(b)
}

fn highest([r, g, b]: [f32; 3]) -> f32 {
    r.max(g).max(b)
}

fn mix(a: f32, b: f32, at: f32) -> f32 {
    a + (b - a) * at
}

/// Returns the guides, and what is the same for the whole photo.
fn find_haze(pixels: &[[f32; 3]], width: usize) -> (Vec<[f32; 2]>, Haze) {
    let long_edge = width.max(pixels.len() / width) as f32;
    let patch = ((PATCH * long_edge).round() as usize).max(1);
    let roots: Vec<[f32; 3]> = pixels
        .par_iter()
        .map(|pixel| pixel.map(f32::sqrt))
        .collect();
    let darkest: Vec<f32> = roots.par_iter().map(|pixel| lowest(*pixel)).collect();
    let found = haze_color(&roots, &minimum(&darkest, width, patch));
    // Haze is nearly grey; the rest of the color is probably that of the light.
    let grey = luminance(found);
    let color = found.map(|v| mix(v, grey, 0.7).max(0.05));

    let dark: Vec<f32> = roots.par_iter().map(|pixel| dark(*pixel, color)).collect();
    // Shrinks bright areas and lets them grow again. Otherwise, the sky would seem to
    // have less haze next to trees, and get a bright seam there.
    let around = minimum(&dark, width, patch);
    let around: Vec<f32> = around.iter().map(|v| -v).collect();
    let around = minimum(&around, width, patch);
    let around: Vec<f32> = around.iter().map(|v| -v).collect();
    let guides = guided(&dark, &around, width, HAZE_REACH * long_edge, HAZE_EDGES);

    let samples: Vec<_> = (0..pixels.len())
        .step_by(GAIN_STEP)
        .map(|i| {
            let [slope, offset] = guides[i];
            let haze = (slope * dark[i] + offset).clamp(0.0, 1.0);
            (pixels[i], haze, unlike_haze(roots[i], color))
        })
        .collect();
    let before = median(samples.iter().map(|(pixel, ..)| luminance(*pixel)));
    let gains: Vec<f32> = (1..=GAINS)
        .into_par_iter()
        .map(|i| {
            let strength = strength(i as f32 / GAINS as f32);
            let clear = samples.iter().map(|(pixel, haze, unlike)| {
                luminance(without_haze(*pixel, color, *haze, *unlike, strength))
            });
            let after = median(clear);
            if before > 0.0 && after > 0.0 {
                (before / after).clamp(1.0, MAX_GAIN).powf(GAIN_POWER)
            } else {
                1.0
            }
        })
        .collect();
    let haze = Haze {
        color,
        gains: gains.try_into().unwrap_or([1.0; GAINS]),
    };
    (guides, haze)
}

/// The darkest color compared with the haze: 1 is nothing but haze.
fn dark(root: [f32; 3], haze: [f32; 3]) -> f32 {
    lowest([0, 1, 2].map(|i| root[i] / haze[i])).min(MAX_DARK)
}

/// The color of the haziest places, except for the brightest pixels, as those are
/// often lamps or overexposed.
fn haze_color(roots: &[[f32; 3]], around: &[f32]) -> [f32; 3] {
    let light: Vec<f32> = roots.iter().map(|pixel| luminance(*pixel)).collect();
    let skipped = roots.len() / 100;
    let limit = nth(light.clone(), roots.len() - 1 - skipped);
    // Also skips what is as bright as the limit, unless that is nearly all.
    let tied = limit * 0.995;
    let below = light.iter().filter(|light| **light < tied).count();
    let skip_tied = skipped > 0 && below >= roots.len() / 10;
    let usable: Vec<usize> = (0..roots.len())
        .filter(|i| {
            if skip_tied {
                light[*i] < tied
            } else {
                light[*i] <= limit
            }
        })
        .collect();
    let count = usable.len().div_ceil(1000);
    let haziest = nth(
        usable.iter().map(|i| around[*i]).collect(),
        usable.len().saturating_sub(count),
    );
    let haziest: Vec<usize> = usable
        .into_iter()
        .filter(|i| around[*i] >= haziest)
        .collect();
    [0, 1, 2].map(|color| median(haziest.iter().map(|i| roots[*i][color])))
}

fn nth(mut values: Vec<f32>, n: usize) -> f32 {
    if n >= values.len() {
        return 0.0;
    }
    *values.select_nth_unstable_by(n, f32::total_cmp).1
}

fn median(values: impl Iterator<Item = f32>) -> f32 {
    let values: Vec<f32> = values.collect();
    let middle = values.len() / 2;
    nth(values, middle)
}

/// For slider values from 0 to 1: finer at the start.
fn strength(value: f32) -> f32 {
    value * (0.4 + 0.6 * value)
}

/// 0 for the color of the haze, such as in the sky, which would become dark and
/// noisy; 1 for all that is different enough.
fn unlike_haze(root: [f32; 3], haze: [f32; 3]) -> f32 {
    let distance = highest([0, 1, 2].map(|i| (root[i] - haze[i]).abs())) / highest(haze);
    let t = (distance / SKY_RANGE).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The shader has the same formula.
fn without_haze(
    pixel: [f32; 3],
    haze_root: [f32; 3],
    haze: f32,
    unlike: f32,
    strength: f32,
) -> [f32; 3] {
    let color = haze_root.map(|v| v * v);
    let transmission =
        (1.0 - HAZE_REMOVED * strength * haze * haze).max(mix(1.0, MIN_TRANSMISSION, strength));
    let removed = (1.0 - transmission) * unlike;
    let limit = MAX_VEIL * lowest([0, 1, 2].map(|i| pixel[i] / color[i]));
    let veil = (removed / (transmission + removed)).min(limit);
    [0, 1, 2].map(|i| ((pixel[i] - color[i] * veil) / (1.0 - veil)).max(0.0))
}

/// The lowest value within `reach` pixels in each direction. Takes equally long for
/// any reach (van Herk, 1992): with blocks as long as the window, each window is the
/// end of one block and the start of the next.
fn minimum(values: &[f32], width: usize, reach: usize) -> Vec<f32> {
    let window = 2 * reach + 1;
    let rows = |values: &[f32], width: usize| {
        let mut result = vec![0.0; values.len()];
        let rows = result.par_chunks_exact_mut(width);
        rows.zip(values.par_chunks_exact(width)).for_each_init(
            || (vec![f32::INFINITY; width + 2 * reach], Vec::new()),
            |(starts, ends), (result, row)| {
                // The lowest value from here to the end of the block, and from its
                // start to here. There is nothing beyond the edges of the photo.
                starts.fill(f32::INFINITY);
                starts[reach..reach + width].copy_from_slice(row);
                ends.clone_from(starts);
                for block in ends.chunks_mut(window) {
                    for i in (1..block.len()).rev() {
                        block[i - 1] = block[i - 1].min(block[i]);
                    }
                }
                for block in starts.chunks_mut(window) {
                    for i in 1..block.len() {
                        block[i] = block[i].min(block[i - 1]);
                    }
                }
                let windows = ends.iter().zip(&starts[2 * reach..]);
                for (result, (end, start)) in result.iter_mut().zip(windows) {
                    *result = end.min(*start);
                }
            },
        );
        result
    };
    let height = values.len() / width;
    let turned = transpose(&rows(values, width), width);
    transpose(&rows(&turned, height), height)
}

fn transpose<T: Copy + Send + Sync>(values: &[T], width: usize) -> Vec<T> {
    let height = values.len() / width;
    (0..values.len())
        .into_par_iter()
        .map(|i| values[i % height * width + i / height])
        .collect()
}

/// A guided filter: smooths `values`, except at the edges of `guide`. Returns the
/// slope and offset that turn a value of `guide` into the result.
fn guided(guide: &[f32], values: &[f32], width: usize, reach: f32, edges: f32) -> Vec<[f32; 2]> {
    let products = guide.iter().zip(values);
    let products = products.map(|(g, v)| [*g, *v, g * g, g * v]).collect();
    let lines = blur(products, width, reach)
        .into_iter()
        .map(|[g, v, gg, gv]| {
            let slope = (gv - g * v) / ((gg - g * g).max(0.0) + edges);
            [slope, v - slope * g]
        })
        .collect();
    blur(lines, width, reach)
}

/// Three box blurs, which are nearly the same as a Gaussian one with this standard
/// deviation.
pub fn blur<const N: usize>(values: Vec<[f32; N]>, width: usize, sigma: f32) -> Vec<[f32; N]> {
    let reach = (((4.0 * sigma * sigma + 1.0).sqrt() - 1.0) / 2.0).round();
    let reach = (reach as usize).max(1);
    let rows = |values: &mut [[f32; N]], width: usize| {
        values.par_chunks_exact_mut(width).for_each_init(
            || vec![[0.0; N]; width],
            |copy, row| {
                for _ in 0..3 {
                    copy.copy_from_slice(row);
                    box_blur(copy, row, reach);
                }
            },
        );
    };
    let height = values.len() / width;
    let mut values = values;
    rows(&mut values, width);
    let mut turned = transpose(&values, width);
    rows(&mut turned, height);
    transpose(&turned, height)
}

/// Repeats the pixels at the ends.
fn box_blur<const N: usize>(row: &[[f32; N]], result: &mut [[f32; N]], reach: usize) {
    let last = row.len() - 1;
    let count = (2 * reach + 1) as f64;
    // Exact enough to add and subtract many values.
    let mut sum = [0.0_f64; N];
    for i in 0..=2 * reach {
        for (sum, value) in sum.iter_mut().zip(row[i.saturating_sub(reach).min(last)]) {
            *sum += f64::from(value);
        }
    }
    for (x, result) in result.iter_mut().enumerate() {
        *result = sum.map(|sum| (sum / count) as f32);
        let (new, old) = (row[(x + reach + 1).min(last)], row[x.saturating_sub(reach)]);
        for (sum, (new, old)) in sum.iter_mut().zip(new.into_iter().zip(old)) {
            *sum += f64::from(new) - f64::from(old);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [usize; 2] = [300, 200];

    fn measured(pixel: impl Fn(usize, usize) -> [f32; 3] + Sync) -> Surroundings {
        measure(SIZE, |[x, y], _| pixel(x, y), None)
    }

    #[test]
    fn surroundings_are_smooth_but_keep_edges() {
        // Four stops apart, with a fine pattern.
        let light = |x: usize| {
            let side = if x < 150 { 0.045 } else { 0.72 };
            side * if x.is_multiple_of(2) { 1.1 } else { 0.9 }
        };
        let measured = measured(|x, _| [light(x); 3]);
        for x in 0..300 {
            let own = stops([light(x); 3]);
            let [slope, offset, ..] = measured.guides[100 * 300 + x];
            let around = slope * own + offset;
            let side = if x < 150 { -2.0 } else { 2.0 };
            assert!((around - side).abs() < 0.5, "{x}: {around}");
            if !(100..200).contains(&x) {
                assert!((around - side).abs() < 0.05, "{x}: {around}");
            }
        }
    }

    #[test]
    fn areas_ignore_stones_but_keep_edges() {
        // Dark and bright stones in two walls that are four stops apart.
        let light = |x: usize, y: usize| {
            let side = if x < 150 { 0.045 } else { 0.72 };
            side * if (x / 2 + y / 2).is_multiple_of(2) {
                2.0
            } else {
                0.5
            }
        };
        let measured = measured(|x, y| [light(x, y); 3]);
        for x in (20..280).filter(|x| !(140..160).contains(x)) {
            let [.., slope, offset] = measured.fine_guides[100 * 300 + x];
            let around = slope * stops([light(x, 100); 3]) + offset;
            let side = if x < 150 { -2.0 } else { 2.0 };
            assert!((around - side).abs() < 0.7, "{x}: {around}");
        }
    }

    #[test]
    fn haze_is_found_where_it_is() {
        let color = [0.6, 0.62, 0.65];
        // Clear on the left, more and more haze to the right, and only haze at the
        // top, a bit uneven. The scene has something dark everywhere.
        let measured = measured(|x, y| {
            let scene = if (x / 2 + y / 2) % 2 == 0 { 0.01 } else { 0.3 };
            let haze = if y < 40 { 1.0 } else { x as f32 / 400.0 };
            let light = if y < 40 {
                0.95 + x as f32 / 3000.0
            } else {
                1.0
            };
            color.map(|v| (scene * (1.0 - haze) + v * haze) * light)
        });
        for (found, real) in measured.haze.color.iter().zip(to_rec2020(color)) {
            assert!((found * found - real).abs() < 0.03, "{found} {real}");
        }
        let haze = |x: usize| {
            let [.., slope, offset] = measured.guides[120 * 300 + x];
            let haze = x as f32 / 400.0;
            let dark = (0.01 * (1.0 - haze) + 0.62 * haze) / 0.62;
            slope * dark.sqrt() + offset
        };
        assert!(haze(20) < 0.45 && haze(280) > 0.75);
        assert!(haze(100) > haze(20) + 0.1 && haze(280) > haze(100) + 0.1);
        let [weak, middle, full] = [5, 11, 19].map(|i| measured.haze.gains[i]);
        let gains = [1.0, weak, middle, full];
        assert!(gains.is_sorted() && full > 1.05, "{gains:?}");
    }

    #[test]
    fn corrected_corners_are_not_mistaken_for_detail() {
        let corners = crate::lens::knots(|distance| 1.0 + distance as f32);
        let light = |x: usize, y: usize| {
            let from = (x as f32 - 149.5).hypot(y as f32 - 99.5) / 300_f32.hypot(200.0);
            0.18 / at_distance(&corners, 2.0 * from)
        };
        let measured = measure(SIZE, |[x, y], _| [light(x, y); 3], Some(&corners));
        let fine = measured
            .fine_guides
            .into_iter()
            .flat_map(|[a, b, c, d]| [[a, b], [c, d]]);
        let guides = measured.guides.into_iter().map(|[a, b, ..]| [a, b]);
        for [slope, offset] in guides.chain(fine) {
            assert!(slope.abs() < 0.01 && offset.abs() < 0.01);
        }
    }

    #[test]
    fn glow_is_even_and_has_no_lines_at_the_edges() {
        let even = measured(|_, _| [0.3; 3]);
        // As much as each place scatters itself.
        let expected = 0.3 / (1.0 + GLOW_START);
        for value in even.glow.as_flattened() {
            assert!((value - expected).abs() < 1e-3, "{value}");
        }

        // The same lamp in the middle and at the left edge, where half of it is missing.
        let glow = |lamp: usize, away: usize| {
            let is_lit = |x: usize, y: usize| x.abs_diff(lamp) < 10 && y.abs_diff(100) < 10;
            let lit = measured(|x, y| [f32::from(is_lit(x, y)); 3]);
            lit.glow[100 * 300 + lamp + away][0]
        };
        for away in [15, 30, 60] {
            let (middle, edge) = (glow(150, away), glow(0, away));
            assert!(
                middle > 0.0 && edge < 1.1 * middle,
                "{away}: {middle} {edge}"
            );
        }
    }

    #[test]
    fn minimum_is_the_lowest_value_around() {
        for (width, height, reach) in [(50, 37, 4), (7, 5, 9), (1, 30, 2), (19, 19, 1)] {
            let values: Vec<f32> = (0..width * height)
                .map(|i| (i as f32 * 12.9898).sin())
                .collect();
            let found = minimum(&values, width, reach);
            for (i, found) in found.into_iter().enumerate() {
                let (x, y) = (i % width, i / width);
                let columns = x.saturating_sub(reach)..(x + reach + 1).min(width);
                let lowest = (y.saturating_sub(reach)..(y + reach + 1).min(height))
                    .flat_map(|y| columns.clone().map(move |x| (x, y)))
                    .map(|(x, y)| values[y * width + x])
                    .fold(f32::INFINITY, f32::min);
                assert_eq!(found, lowest, "{x} {y}, {width} {reach}");
            }
        }
    }

    #[test]
    fn unusual_photos_can_be_measured() {
        for size in [[1, 1], [1, 5000], [5000, 1], [3, 2]] {
            for light in [0.0, 1.0, -0.5, f32::NAN, 60_000.0] {
                let measured = measure(size, |_, _| [light; 3], None);
                assert_eq!(measured.guides.len(), measured.width * measured.height);
                let numbers = measured.guides.as_flattened().iter();
                let numbers = numbers.chain(measured.fine_guides.as_flattened());
                let numbers = numbers.chain(measured.glow.as_flattened());
                let mut numbers = numbers.chain(&measured.haze.color);
                assert!(numbers.all(|v| v.is_finite()), "{size:?} {light}");
            }
        }
    }
}
