//! Finds pimples and other small, red flaws in the skin of a face.
//!
//! Blood absorbs green light, but hardly any red light. So a pimple is a small, round place with
//! less green than the skin around it, while a mole, a nostril or a wrinkle has less of both. How
//! much counts depends on the face: where skin has a lot of structure, a flaw must be stronger.

use rayon::prelude::*;

use crate::local::blur;

/// How much the picture is blurred to find flaws of different sizes, as parts of a face.
const SIZES: [f32; 5] = [0.0045, 0.007, 0.011, 0.017, 0.025];
/// What is around it is measured with this many times its size.
const AROUND: f32 = 2.5;
/// Weaker places are not found: compared with the usual structure of the skin, and in stops.
pub const FAINTEST: f32 = 2.0;
const LEAST: f32 = 0.04;
/// Even smooth skin has some noise, in stops.
const NOISE: f32 = 0.008;
/// A place is dark, such as a mole, if it loses more red light than this part of its redness.
const DARK: f32 = 0.6;
/// How much darker than usual the skin may be, in stops. Nostrils and deep shadows are not skin.
const SHADOW: f32 = 1.3;
/// 1 is round, and 0 a line, such as a hair or a wrinkle.
const ROUND: f32 = 0.35;
/// How far the edge of a spot is from the middle of the flaw, compared with its size. That is where
/// the change is strongest, which is only 0.63 times the standard deviation of the flaw.
const REACH: f32 = 3.6;
const MAX_COUNT: usize = 80;
/// Skin is even if it is not darker or brighter than what is around it by more than this, in
/// stops, for the sizes in the middle. Other skin should not be copied.
const EVEN: f32 = 0.2;
/// Flaws stronger than this should not be copied.
const CLEAR: f32 = 4.0;

/// All in pixels of the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blemish {
    pub place: [f32; 2],
    pub radius: f32,
    /// Compared with the usual structure of this skin.
    pub strength: f32,
}

/// Looks at a picture with red, green, blue and alpha. Only where there is `skin`, which has one
/// value per pixel, and only keeps what is even. `face` is how large the face is in it. The strongest
/// ones come first.
pub fn find(picture: &[u8], skin: &mut [bool], width: usize, face: f32) -> Vec<Blemish> {
    let mut even = skin.to_vec();
    let height = skin.len() / width;
    let light: Vec<f32> = (0..256)
        .map(|v| {
            let v = v as f32 / 255.0;
            let linear = match v <= 0.04045 {
                true => v / 12.92,
                false => ((v + 0.055) / 1.055).powf(2.4),
            };
            (linear + 0.001).log2()
        })
        .collect();
    // Red, green, and how much of it is skin, so that nothing else shines in.
    let values: Vec<[f32; 3]> = (picture.par_chunks_exact(4).zip(&*skin))
        .map(|(pixel, is_skin)| match is_skin {
            true => [light[pixel[0] as usize], light[pixel[1] as usize], 1.0],
            false => [0.0; 3],
        })
        .collect();
    let Some(usual) = median(values.iter().filter(|v| v[2] > 0.0).map(|v| v[1])) else {
        return Vec::new();
    };

    let mut found = Vec::new();
    for size in SIZES.map(|size| size * face) {
        let average = |reach: f32| blur(values.clone(), width, reach);
        let (near, wide) = (average(size), average(AROUND * size));
        // Of red and green.
        let change = |i: usize, color: usize| {
            near[i][color] / near[i][2].max(1e-4) - wide[i][color] / wide[i][2].max(1e-4)
        };
        if size > SIZES[0] * face && size < SIZES[4] * face {
            (even.par_iter_mut().enumerate()).for_each(|(i, even)| {
                *even &= change(i, 1).abs() < EVEN;
            });
        }
        let is_inside = |i: usize| skin[i] && near[i][2] > 0.9;
        let redness = |i: usize| match is_inside(i) {
            true => change(i, 0) - change(i, 1),
            false => 0.0,
        };
        let all = (0..skin.len()).filter(|i| is_inside(*i));
        let Some(middle) = median(all.clone().map(redness)) else {
            continue;
        };
        let spread = median(all.map(|i| (redness(i) - middle).abs())).unwrap_or(0.0);
        let structure = 1.4826 * spread + NOISE;
        // A bright place may also be red, but is no flaw.
        let strengths: Vec<f32> = (0..skin.len())
            .into_par_iter()
            .map(|i| redness(i).min(-change(i, 1)))
            .collect();
        let step = size as usize;
        let edge = (size.ceil() as usize + 1).max(step);
        let round_at = |x: usize, y: usize| {
            let red = |x: usize, y: usize| {
                let [red, green, skin] = near[y * width + x];
                (red - green) / skin.max(1e-4)
            };
            let step = (size / 2.0).round().max(1.0) as usize;
            let (left, right, up, down) = (x - step, x + step, y - step, y + step);
            let own = 2.0 * red(x, y);
            let across = red(left, y) + red(right, y) - own;
            let along = red(x, up) + red(x, down) - own;
            let slanted = red(left, up) + red(right, down) - red(right, up) - red(left, down);
            let middle = (across + along) / 2.0;
            let differ = ((across - along) / 2.0).hypot(slanted / 4.0);
            (middle + differ) / (middle - differ - 1e-9)
        };
        let has_edge = |x: usize, y: usize| {
            (0..16).any(|i| {
                let angle = i as f32 / 16.0 * std::f32::consts::TAU;
                let at = |v: usize, way: f32| (v as f32 + 1.2 * size * way).round() as usize;
                let (x, y) = (at(x, angle.cos()), at(y, angle.sin()));
                x >= width || y >= height || !skin[y * width + x]
            })
        };
        let places: Vec<(Blemish, f32)> = (edge..height.saturating_sub(edge))
            .into_par_iter()
            .flat_map_iter(|y| (edge..width.saturating_sub(edge)).map(move |x| (x, y)))
            .filter(|(x, y)| {
                let i = y * width + x;
                let own = strengths[i];
                own > LEAST
                    && own >= FAINTEST * structure
                    && change(i, 0) > -DARK * redness(i)
                    && wide[i][1] / wide[i][2].max(1e-4) > usual - SHADOW
                    && (y - step..=y + step).all(|y| {
                        let row = &strengths[y * width + x - step..=y * width + x + step];
                        row.iter().all(|other| *other <= own)
                    })
                    && !has_edge(*x, *y)
                    && round_at(*x, *y) > ROUND
            })
            .map(|(x, y)| {
                let change = strengths[y * width + x];
                let found = Blemish {
                    place: [x as f32 + 0.5, y as f32 + 0.5],
                    radius: REACH * size,
                    strength: change / structure,
                };
                (found, change)
            })
            .collect();
        found.extend(places);
    }
    found.sort_by(|(a, _), (b, _)| b.strength.total_cmp(&a.strength));
    let mut kept: Vec<(Blemish, f32)> = Vec::new();
    for (one, change) in found {
        let is_same = |(other, _): &(Blemish, f32)| {
            let away = (one.place[0] - other.place[0]).hypot(one.place[1] - other.place[1]);
            away < 0.5 * one.radius.max(other.radius)
        };
        match kept.iter().position(is_same) {
            // Its real size is the one with the strongest change.
            Some(i) if change > kept[i].1 => {
                kept[i].0.radius = one.radius;
                kept[i].1 = change;
            }
            Some(_) => {}
            None if kept.len() < MAX_COUNT => kept.push((one, change)),
            None => {}
        }
    }
    // Weak ones may look even, but should not be copied either.
    for (one, _) in kept.iter().filter(|(one, _)| one.strength > CLEAR) {
        let reach = 0.6 * one.radius;
        let range = |middle: f32, end: usize| {
            (middle - reach).max(0.0) as usize..((middle + reach).ceil() as usize).min(end)
        };
        for y in range(one.place[1], height) {
            for x in range(one.place[0], width) {
                let away = [x as f32 + 0.5 - one.place[0], y as f32 + 0.5 - one.place[1]];
                even[y * width + x] &= away[0].hypot(away[1]) > reach;
            }
        }
    }
    skin.copy_from_slice(&even);
    kept.into_iter().map(|(found, _)| found).collect()
}

pub fn median(values: impl Iterator<Item = f32>) -> Option<f32> {
    let mut values: Vec<f32> = values.collect();
    let middle = values.len() / 2;
    (!values.is_empty()).then(|| *values.select_nth_unstable_by(middle, f32::total_cmp).1)
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 400;
    const FACE: f32 = 400.0;

    /// Skin with some structure and these spots: place, size, and the changes of red and green in
    /// stops.
    fn face(spots: &[([f32; 2], [f32; 2], [f32; 2])]) -> Vec<u8> {
        let pixel = |i: usize| {
            let (x, y) = ((i % WIDTH) as f32, (i / WIDTH) as f32);
            let noise = ((x * 12.9898 + y * 78.233).sin() * 43758.547).fract() * 0.05;
            let mut stops = [noise, noise];
            for (place, size, change) in spots {
                let away = ((x - place[0]) / size[0]).powi(2) + ((y - place[1]) / size[1]).powi(2);
                for (stops, change) in stops.iter_mut().zip(change) {
                    *stops += change * (-away / 2.0).exp();
                }
            }
            let value = |light: f32, stops: f32| {
                let linear = light * stops.exp2();
                ((1.055 * linear.powf(1.0 / 2.4) - 0.055) * 255.0).round() as u8
            };
            [value(0.45, stops[0]), value(0.25, stops[1]), 120, 255]
        };
        (0..WIDTH * WIDTH).flat_map(pixel).collect()
    }

    #[test]
    fn only_pimples_are_found() {
        let round = [3.5; 2];
        let picture = face(&[
            ([100.0, 100.0], round, [-0.03, -0.5]),
            ([300.0, 120.0], [6.0; 2], [0.0, -0.3]),
            // A mole, a shiny place, and a hair.
            ([100.0, 300.0], round, [-1.2, -1.6]),
            ([200.0, 200.0], round, [0.5, 0.2]),
            ([300.0, 300.0], [2.0, 40.0], [0.0, -1.0]),
            // In the lips.
            ([200.0, 350.0], round, [0.0, -0.5]),
        ]);
        let mut skin: Vec<bool> = (0..WIDTH * WIDTH)
            .map(|i| i / WIDTH < 330 || !(150..250).contains(&(i % WIDTH)))
            .collect();
        let strong: Vec<Blemish> = (find(&picture, &mut skin, WIDTH, FACE).into_iter())
            .filter(|found| found.strength > 4.0)
            .collect();
        assert_eq!(strong.len(), 2, "{strong:?}");
        for (place, size) in [([100.0, 100.0], 3.5), ([300.0, 120.0], 6.0)] {
            let near = |found: &&Blemish| (0..2).all(|i| (found.place[i] - place[i]).abs() < 2.5);
            let found = strong.iter().find(near).unwrap();
            assert!(
                (1.5 * size..4.0 * size).contains(&found.radius),
                "{found:?}"
            );
        }
        assert!(strong[0].strength >= strong[1].strength);
        // Nothing of these is copied, but the skin between them can be.
        let is_even = |x: usize, y: usize| skin[y * WIDTH + x];
        assert!(!is_even(100, 100) && !is_even(100, 300) && !is_even(300, 300));
        assert!(!is_even(200, 350) && is_even(200, 100) && is_even(50, 200));
    }

    #[test]
    fn without_skin_there_is_nothing() {
        let picture = face(&[([100.0, 100.0], [3.5; 2], [0.0, -0.5])]);
        let mut none = vec![false; WIDTH * WIDTH];
        assert!(find(&picture, &mut none, WIDTH, FACE).is_empty());
        // Far too small to see anything.
        let mut skin = vec![true; 16];
        assert!(find(&picture[..64], &mut skin, 4, 3.0).is_empty());
    }
}
