//! How a photo was taken: which side is up, and what the lens has changed.

use crate::{align::inverse, stars::Place};

/// What a lens does, for distances from the middle to the corner, in equal steps.
#[derive(Clone, Default)]
pub struct Glass {
    /// The distance in the photo for one in a corrected photo, divided by it.
    pub distortion: Vec<f32>,
    /// Distances of red and blue, divided by that of green.
    pub fringes: Vec<[f32; 2]>,
    /// How much brighter the photo has to be.
    pub corners: Vec<f32>,
    /// From the colours of the pixels to those of the sensor, which the fringes are for.
    pub to_camera: [[f32; 3]; 3],
}

/// Places on a photo. "Straight" ones are relative to the middle of the upright, corrected photo,
/// where half of the diagonal is 1.
#[derive(Clone)]
pub struct View {
    /// In pixels, as they are stored.
    pub size: [usize; 2],
    /// Whether rows and columns are swapped, and then mirrored to the left and upwards.
    pub flips: (bool, bool, bool),
    pub glass: Glass,
}

/// Between the steps of a table. 1 without one.
fn value<const N: usize>(table: &[[f32; N]], distance: f64) -> [f64; N] {
    if table.len() < 2 {
        return [1.0; N];
    }
    let at = distance.clamp(0.0, 1.0) * (table.len() - 1) as f64;
    let i = (at as usize).min(table.len() - 2);
    let part = at - i as f64;
    let (a, b) = (table[i], table[i + 1]);
    std::array::from_fn(|c| f64::from(a[c]) * (1.0 - part) + f64::from(b[c]) * part)
}

impl View {
    /// Half of the diagonal, in pixels.
    pub fn reach(&self) -> f64 {
        let [w, h] = self.size.map(|size| size as f64);
        w.hypot(h) / 2.0
    }

    /// Half of the width and height of the upright photo.
    pub fn half(&self) -> [f64; 2] {
        let reach = 2.0 * self.reach();
        let [w, h] = self.size.map(|size| size as f64 / reach);
        if self.flips.0 { [h, w] } else { [w, h] }
    }

    /// A direction on the upright photo, as it is on the stored one.
    pub fn to_raw(&self, [x, y]: Place) -> Place {
        let (swap, left, up) = self.flips;
        let [x, y] = if swap { [y, x] } else { [x, y] };
        [if left { -x } else { x }, if up { -y } else { y }]
    }

    fn to_upright(&self, [x, y]: Place) -> Place {
        let (swap, left, up) = self.flips;
        let [x, y] = [if left { -x } else { x }, if up { -y } else { y }];
        if swap { [y, x] } else { [x, y] }
    }

    /// The straight place for one in pixels.
    pub fn straight(&self, [x, y]: Place) -> Place {
        let [w, h] = self.size.map(|size| size as f64 / 2.0);
        let reach = self.reach();
        let place = [(x - w) / reach, (y - h) / reach];
        let far = place[0].hypot(place[1]);
        let mut own = far;
        for _ in 0..12 {
            own = far / self.distortion(own);
        }
        let factor = if far > 0.0 { own / far } else { 1.0 };
        self.to_upright(place.map(|at| at * factor))
    }

    /// In pixels.
    pub fn pixel(&self, straight: Place) -> Place {
        let factor = self.distortion(straight[0].hypot(straight[1])) * self.reach();
        let [x, y] = self.to_raw(straight);
        let [w, h] = self.size.map(|size| size as f64 / 2.0);
        [w + x * factor, h + y * factor]
    }

    fn distortion(&self, distance: f64) -> f64 {
        value(self.glass.distortion.as_chunks::<1>().0, distance)[0]
    }

    /// How much brighter a straight place has to be.
    pub fn brighter(&self, straight: Place) -> f32 {
        let distance = straight[0].hypot(straight[1]);
        self.corner(distance * self.distortion(distance))
    }

    fn corner(&self, distance: f64) -> f32 {
        value(self.glass.corners.as_chunks::<1>().0, distance)[0] as f32
    }

    /// Makes the pixels ready for `Develop`.
    pub fn prepare(&self, pixels: &mut [[f32; 3]]) {
        use rayon::prelude::*;
        if !self.glass.fringes.is_empty() {
            let matrix = self.glass.to_camera;
            (pixels.par_iter_mut()).for_each(|pixel| *pixel = convert(&matrix, *pixel));
        }
    }
}

fn convert(matrix: &[[f32; 3]; 3], [r, g, b]: [f32; 3]) -> [f32; 3] {
    matrix.map(|row| row[0] * r + row[1] * g + row[2] * b)
}

/// Reads the corrected colours of a photo.
pub struct Develop<'a> {
    pixels: &'a [[f32; 3]],
    view: &'a View,
    from_camera: [[f32; 3]; 3],
    middle: [f64; 2],
    reach: f64,
}

impl<'a> Develop<'a> {
    /// `pixels` have to be prepared.
    pub fn new(pixels: &'a [[f32; 3]], view: &'a View) -> Self {
        let m = view.glass.to_camera.map(|row| row.map(f64::from));
        let determinant = m[0][0] * (m[1][1] * m[2][2] - m[1][2] * m[2][1])
            - m[0][1] * (m[1][0] * m[2][2] - m[1][2] * m[2][0])
            + m[0][2] * (m[1][0] * m[2][1] - m[1][1] * m[2][0]);
        // `inverse` makes the last number 1.
        let last = (m[0][0] * m[1][1] - m[0][1] * m[1][0]) / determinant;
        let from_camera = match view.glass.fringes.is_empty() {
            true => [[0.0; 3]; 3],
            false => inverse(&m).map(|row| row.map(|v| (v * last) as f32)),
        };
        Self {
            pixels,
            view,
            from_camera,
            middle: view.size.map(|size| size as f64 / 2.0),
            reach: view.reach(),
        }
    }

    /// At a place in pixels. Outside of the photo, it is the colour of the edge.
    pub fn at(&self, place: Place) -> [f32; 3] {
        use crate::hdr::between;
        let size = self.view.size;
        let place = [0, 1].map(|i| place[i].clamp(0.5, size[i] as f64 - 0.5));
        let glass = &self.view.glass;
        if glass.fringes.is_empty() && glass.corners.is_empty() {
            return between(self.pixels, size, place);
        }
        let away = [place[0] - self.middle[0], place[1] - self.middle[1]];
        let distance = away[0].hypot(away[1]) / self.reach;
        let mut color = between(self.pixels, size, place);
        if !glass.fringes.is_empty() {
            let factors = value(&glass.fringes, distance);
            for (c, factor) in [(0, factors[0]), (2, factors[1])] {
                let place = [0, 1].map(|i| self.middle[i] + away[i] * factor);
                color[c] = between(self.pixels, size, place)[c];
            }
            color = convert(&self.from_camera, color);
        }
        let brighter = self.view.corner(distance);
        color.map(|v| v * brighter)
    }
}
