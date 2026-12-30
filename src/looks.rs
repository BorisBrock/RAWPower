//! The looks that come with the app, which are calculated instead of read from files.
//!
//! Photos only remember the name. So a look has to stay as it is once it was released: a better
//! version needs another name.

use crate::{
    color_editor::{from_oklab, to_oklab},
    resize::{to_linear, to_srgb},
};

pub struct Look {
    pub name: &'static str,
    /// How steep the midtones get; negative is flatter.
    contrast: f32,
    /// How bright black becomes, and white.
    black: f32,
    white: f32,
    /// 1 keeps the colors.
    colors: f32,
    /// How far all hues move towards orange and its opposite, teal.
    two_tones: f32,
    /// Added to dark and to bright areas, as the a (green to red) and b (blue to yellow) of
    /// Oklab.
    shadows: [f32; 2],
    highlights: [f32; 2],
    /// How bright red, green and blue get in black and white, instead of colors.
    gray: Option<[f32; 3]>,
}

const NEUTRAL: Look = Look {
    name: "",
    contrast: 0.0,
    black: 0.0,
    white: 1.0,
    colors: 1.0,
    two_tones: 0.0,
    shadows: [0.0; 2],
    highlights: [0.0; 2],
    gray: None,
};

/// From natural to strong ones, and black and white at the end.
pub const LOOKS: [Look; 10] = [
    Look {
        name: "Soft portrait",
        contrast: -0.15,
        black: 0.03,
        white: 0.99,
        colors: 0.88,
        shadows: [0.001, 0.0],
        highlights: [0.002, 0.004],
        ..NEUTRAL
    },
    Look {
        name: "Vivid slide",
        contrast: 0.4,
        colors: 1.22,
        shadows: [0.0, -0.008],
        ..NEUTRAL
    },
    Look {
        name: "Warm film",
        contrast: 0.2,
        black: 0.04,
        white: 0.98,
        colors: 0.95,
        shadows: [0.004, 0.006],
        highlights: [0.006, 0.032],
        ..NEUTRAL
    },
    Look {
        name: "Cool film",
        contrast: 0.2,
        black: 0.04,
        white: 0.98,
        colors: 0.88,
        shadows: [-0.014, -0.020],
        highlights: [-0.010, 0.004],
        ..NEUTRAL
    },
    Look {
        name: "Faded print",
        contrast: -0.1,
        black: 0.13,
        white: 0.94,
        colors: 0.72,
        shadows: [0.004, -0.018],
        highlights: [0.002, 0.026],
        ..NEUTRAL
    },
    Look {
        name: "Golden evening",
        contrast: 0.15,
        black: 0.02,
        colors: 1.05,
        shadows: [0.014, 0.004],
        highlights: [0.016, 0.060],
        ..NEUTRAL
    },
    Look {
        name: "Teal and orange",
        contrast: 0.3,
        black: 0.02,
        colors: 1.05,
        two_tones: 0.65,
        shadows: [-0.022, -0.022],
        highlights: [0.010, 0.024],
        ..NEUTRAL
    },
    Look {
        name: "Bleached",
        contrast: 0.65,
        colors: 0.42,
        shadows: [-0.003, -0.006],
        ..NEUTRAL
    },
    Look {
        name: "Soft black and white",
        contrast: -0.05,
        black: 0.05,
        white: 0.98,
        gray: Some([0.35, 0.5, 0.15]),
        shadows: [0.001, 0.003],
        highlights: [0.001, 0.006],
        ..NEUTRAL
    },
    Look {
        name: "Dramatic black and white",
        contrast: 0.75,
        gray: Some([0.65, 0.35, 0.0]),
        ..NEUTRAL
    },
];

impl Look {
    /// For a color in sRGB, from 0 to 1.
    pub fn apply(&self, color: [f32; 3]) -> [f32; 3] {
        let color = match self.gray {
            Some(parts) => [color.iter().zip(parts).map(|(v, part)| v * part).sum(); 3],
            None => color,
        };
        let color = color.map(|value| self.tone(value));
        let [light, a, b] = to_oklab(color.map(to_linear));
        let strength = a.hypot(b);
        let [mut a, mut b] = [a, b].map(|v| v * self.colors);
        if self.two_tones > 0.0 && strength > 0.0 {
            // Along the line between both, and across it, which gets weaker.
            let [x, y] = [0.60, 0.80];
            let along = a * x + b * y;
            let across = (b * x - a * y) * (1.0 - self.two_tones);
            [a, b] = [along * x - across * y, along * y + across * x];
        }
        // None in black and white, which stay clean.
        let bright = light.clamp(0.0, 1.0);
        let dark = 1.0 - bright;
        let shadows = 6.75 * bright * dark * dark;
        let highlights = 6.75 * bright * bright * dark;
        a += shadows * self.shadows[0] + highlights * self.highlights[0];
        b += shadows * self.shadows[1] + highlights * self.highlights[1];
        let color = from_oklab([light, a, b]);
        color.map(|value| to_srgb(value.max(0.0)))
    }

    fn tone(&self, value: f32) -> f32 {
        let curve = value * value * (3.0 - 2.0 * value);
        let value = value + self.contrast * (curve - value);
        self.black + (self.white - self.black) * value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_keep_the_order_of_tones() {
        for look in &LOOKS {
            let mut last = -1.0;
            for step in 0..=100 {
                let color = look.apply([step as f32 / 100.0; 3]);
                assert!(
                    color.iter().all(|v| (0.0..=1.0).contains(v)),
                    "{}",
                    look.name
                );
                let light = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
                assert!(light > last, "{} {step}", look.name);
                last = light;
            }
        }
    }
}
