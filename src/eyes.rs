//! Finds the irises, the white of the eyes and the dark circles below them, in a picture of an
//! upright face.
//!
//! The landmarks of the face tell where they are, and the colors what really belongs to them:
//! the white of an eye is not as red as skin, and below the eyes, only what is darker than the
//! cheek is a dark circle. Glasses, lashes and hair are left out.

use rayon::prelude::*;

use crate::{blemishes::median, local::blur, smart::ramp};

/// All in parts of the face: how softly the iris and the eye end, and the dark circles, and what
/// is too small to look at.
const SOFT: f32 = 0.006;
const SOFT_BELOW: f32 = 0.035;
const FINE: f32 = 0.008;
/// How far around a place its darkness is measured. Wider than lines, as these are not what makes
/// dark circles, and "Soften wrinkles" would brighten them twice.
const SHADE: f32 = 0.02;
/// Eyes that are less open than this are closed, compared with their width.
const OPEN: f32 = 0.1;
/// If an eye looks this much narrower than the other one, the head is turned so far that the
/// landmarks are only a guess.
const TURNED: f32 = 0.55;
/// What is this much darker than the cheek, in stops, is something else, such as glasses, unless
/// it has at least this part of its redness.
const TOO_DARK: f32 = 1.5;
const STILL_RED: f32 = 0.3;
/// Skin in dark circles may be a bit bluish, but not more than this, in stops. Glasses often are.
const LEAST_RED: f32 = -0.2;
/// The white of an eye has less than these parts of it. Between them, it is partly white.
const WHITE: [f32; 2] = [0.5, 0.85];

/// A polygon.
pub struct Outline(pub Vec<[f32; 2]>);

impl Outline {
    /// How far away the edge is; negative inside.
    pub fn distance(&self, [x, y]: [f32; 2]) -> f32 {
        let mut inside = false;
        let mut closest = f32::MAX;
        let Some(mut last) = self.0.last().copied() else {
            return closest;
        };
        for point in &self.0 {
            let ([ax, ay], [bx, by]) = (last, *point);
            if (ay > y) != (by > y) && x < (bx - ax) * (y - ay) / (by - ay) + ax {
                inside = !inside;
            }
            let along = [bx - ax, by - ay];
            let length = (along[0] * along[0] + along[1] * along[1]).max(1e-9);
            let part = (((x - ax) * along[0] + (y - ay) * along[1]) / length).clamp(0.0, 1.0);
            closest = closest.min((x - ax - part * along[0]).hypot(y - ay - part * along[1]));
            last = *point;
        }
        if inside { -closest } else { closest }
    }

    fn extent(&self, i: usize) -> f32 {
        let all = || self.0.iter().map(|point| point[i]);
        all().fold(f32::MIN, f32::max) - all().fold(f32::MAX, f32::min)
    }
}

/// Where things are, in pixels of the picture.
pub struct Eye {
    pub opening: Outline,
    pub iris: [f32; 2],
    pub radius: f32,
    /// Where dark circles can be, and the skin to compare them with.
    pub below: Outline,
    pub cheek: Outline,
}

/// One value per pixel.
pub struct Parts {
    /// From 0 to 1.
    pub irises: Vec<f32>,
    pub whites: Vec<f32>,
    /// The skin where dark circles can be, from 0 to 1.
    pub below: Vec<f32>,
    /// How much darker than the cheek it is there, in stops.
    pub circles: Vec<f32>,
    /// The red, green and blue of the dark circles minus those of the cheeks, in stops.
    pub tone: [f32; 3],
}

/// Looks at a picture with red, green, blue and alpha. `skin` has one value per pixel, and `face` is
/// how large the face is in it.
/// `None` if the head is turned too far.
pub fn find(
    picture: &[u8],
    skin: &[bool],
    width: usize,
    face: f32,
    eyes: &[Eye; 2],
) -> Option<Parts> {
    let widths = [0, 1].map(|i| eyes[i].opening.extent(0));
    if widths[0].min(widths[1]) < TURNED * widths[0].max(widths[1]) {
        return None;
    }
    let count = skin.len();
    let light = |value: u8| {
        let value = f32::from(value) / 255.0;
        let linear = match value <= 0.04045 {
            true => value / 12.92,
            false => ((value + 0.055) / 1.055).powf(2.4),
        };
        (linear + 0.001).log2()
    };
    let colors: Vec<[f32; 3]> = (picture.par_chunks_exact(4))
        .map(|pixel| [0, 1, 2].map(|i| light(pixel[i])))
        .collect();
    let at = |i: usize| [(i % width) as f32 + 0.5, (i / width) as f32 + 0.5];
    let average = blur(colors.clone(), width, FINE * face);
    let mut parts = Parts {
        irises: vec![0.0; count],
        whites: vec![0.0; count],
        below: vec![0.0; count],
        circles: vec![0.0; count],
        tone: [0.0; 3],
    };
    let mut weight = 0.0;
    for (eye, own) in eyes.iter().zip(widths) {
        let in_cheek = (0..count).filter(|i| skin[*i] && eye.cheek.distance(at(*i)) < 0.0);
        let in_cheek: Vec<usize> = in_cheek.collect();
        let typical = |c: usize| median(in_cheek.iter().map(|i| colors[*i][c]));
        let (Some(red), Some(green), Some(blue)) = (typical(0), typical(1), typical(2)) else {
            continue;
        };
        let cheek = [red, green, blue];
        // In black and white photos, there is none.
        let redness = (red - green).max(0.1);

        let height = eye.opening.extent(1);
        if height > OPEN * own {
            let soft = SOFT * face;
            // Otherwise, little would be left of narrow eyes.
            let lid = (2.0 * soft).min(0.2 * height);
            let pixels = (parts.irises.par_iter_mut()).zip(&mut parts.whites);
            pixels.enumerate().for_each(|(i, (iris, white))| {
                let place = at(i);
                let open = ramp(-eye.opening.distance(place), [0.0, lid]);
                if open <= 0.0 {
                    return;
                }
                let away = (place[0] - eye.iris[0]).hypot(place[1] - eye.iris[1]) - eye.radius;
                let [red, green, _] = average[i];
                let is_white = 1.0 - ramp((red - green) / redness, WHITE);
                *iris = iris.max(open * ramp(-away, [-soft, soft]));
                *white = white.max(open * ramp(away, [0.0, soft]) * is_white);
            });
        }

        // Only skin, so that nothing else shines in.
        let is_skin = |i: usize| {
            let [red, green, _] = colors[i];
            let is_dark = brightness(cheek) - brightness(colors[i]) > TOO_DARK;
            let least = if is_dark {
                STILL_RED * redness
            } else {
                LEAST_RED
            };
            skin[i] && red - green > least
        };
        let pixel = |i: usize| match is_skin(i) {
            true => {
                let [red, green, blue] = colors[i];
                [red, green, blue, 1.0]
            }
            false => [0.0; 4],
        };
        let pixels: Vec<[f32; 4]> = (0..count).into_par_iter().map(pixel).collect();
        let near = blur(pixels.clone(), width, FINE * face);
        let wide = blur(pixels, width, SHADE * face);
        let places = parts.below.iter_mut().zip(&mut parts.circles);
        for (i, (below, circle)) in places.enumerate() {
            let is_skin = near[i][3];
            let soft = SOFT_BELOW * face;
            let inside = -eye.below.distance(at(i));
            *below = below.max(ramp(is_skin, [0.5, 0.7]) * ramp(inside, [-0.5 * soft, 0.0]));
            // Starts only where all is covered, as both become one mask.
            let sure = ramp(is_skin, [0.7, 0.95]) * ramp(inside, [0.0, 0.5 * soft]);
            if sure <= 0.0 {
                continue;
            }
            let [red, green, blue, amount] = wide[i];
            let color = [red, green, blue].map(|v| v / amount.max(1e-6));
            let darker = brightness(cheek) - brightness(color);
            let part = sure * darker;
            if part > 0.0 {
                *circle = circle.max(part);
                (0..3).for_each(|c| parts.tone[c] += part * (color[c] - cheek[c]));
                weight += part;
            }
        }
    }
    parts.tone = parts.tone.map(|sum| sum / f32::max(weight, 1e-6));
    Some(parts)
}

/// In stops, for a color in stops.
fn brightness([red, green, blue]: [f32; 3]) -> f32 {
    0.25 * red + 0.65 * green + 0.1 * blue
}

/// How dark the darkest circles are, apart from a few pixels.
pub fn darkest(circles: &[f32]) -> f32 {
    let mut all: Vec<f32> = circles.iter().copied().filter(|v| *v > 0.02).collect();
    let place = all.len() * 9 / 10;
    match all.is_empty() {
        true => 0.0,
        false => *all.select_nth_unstable_by(place, f32::total_cmp).1,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WIDTH: usize = 400;

    fn square([x, y]: [f32; 2], [width, height]: [f32; 2]) -> Outline {
        Outline(vec![
            [x - width, y - height],
            [x + width, y - height],
            [x + width, y + height],
            [x - width, y + height],
        ])
    }

    fn eye(x: f32, height: f32) -> Eye {
        Eye {
            opening: square([x, 100.0], [40.0, height]),
            iris: [x, 100.0],
            radius: 15.0,
            below: square([x, 170.0], [50.0, 30.0]),
            cheek: square([x, 250.0], [50.0, 20.0]),
        }
    }

    /// Skin with two eyes, a dark circle below the left one, and glasses across it.
    fn face() -> Vec<u8> {
        let pixel = |i: usize| {
            let (x, y) = ((i % WIDTH) as f32, (i / WIDTH) as f32);
            let side = if x < 200.0 { 100.0 } else { 300.0 };
            if (x - side).hypot(y - 100.0) < 15.0 {
                return [60, 90, 120, 255];
            }
            // The corner of the eye is as red as skin.
            if (x - side).abs() < 40.0 && (y - 100.0).abs() < 15.0 && x - side > -30.0 {
                return [200, 195, 190, 255];
            }
            if side < 200.0 && (160.0..166.0).contains(&y) {
                return [20, 30, 60, 255];
            }
            if side < 200.0 && (130.0..200.0).contains(&y) {
                return [150, 110, 105, 255];
            }
            [200, 150, 130, 255]
        };
        (0..WIDTH * WIDTH).flat_map(pixel).collect()
    }

    #[test]
    fn the_parts_of_an_eye_are_found() {
        let eyes = [eye(100.0, 15.0), eye(300.0, 15.0)];
        let parts = find(&face(), &[true; WIDTH * WIDTH], WIDTH, 400.0, &eyes).unwrap();
        let at = |values: &[f32], x: usize, y: usize| values[y * WIDTH + x];
        for x in [100, 300] {
            assert!(at(&parts.irises, x, 100) > 0.99 && at(&parts.whites, x, 100) < 0.01);
            assert!(at(&parts.irises, x + 28, 100) < 0.01 && at(&parts.whites, x + 28, 100) > 0.9);
            // Skin in the corner, and above the eye.
            assert!(at(&parts.whites, x - 36, 100) < 0.2);
            assert!(at(&parts.irises, x, 80) + at(&parts.whites, x, 80) == 0.0);
        }
        let dark = at(&parts.circles, 100, 185);
        assert!((0.7..1.1).contains(&dark), "{dark}");
        assert!((darkest(&parts.circles) - dark).abs() < 0.1);
        // All of the skin there, but not the glasses.
        assert!(at(&parts.below, 100, 185) > 0.99 && at(&parts.below, 300, 170) > 0.99);
        assert!(at(&parts.below, 100, 163) < 0.05 && at(&parts.below, 300, 250) < 0.05);
        // Neither the glasses, nor where the skin is as bright as the cheek.
        assert!(at(&parts.circles, 100, 163) < 0.05);
        assert!(at(&parts.circles, 300, 170) < 0.05);
        // It lost more red than blue.
        assert!(parts.tone[0] < parts.tone[2], "{:?}", parts.tone);
    }

    #[test]
    fn closed_eyes_and_turned_heads_are_left_out() {
        let skin = [true; WIDTH * WIDTH];
        let closed = [eye(100.0, 3.0), eye(300.0, 15.0)];
        let parts = find(&face(), &skin, WIDTH, 400.0, &closed).unwrap();
        assert_eq!(parts.irises[100 * WIDTH + 100], 0.0);
        assert!(parts.irises[100 * WIDTH + 300] > 0.99);
        let mut turned = [eye(100.0, 15.0), eye(300.0, 15.0)];
        turned[1].opening = square([300.0, 100.0], [18.0, 15.0]);
        assert!(find(&face(), &skin, WIDTH, 400.0, &turned).is_none());
        assert_eq!(darkest(&[0.0; 8]), 0.0);
    }
}
