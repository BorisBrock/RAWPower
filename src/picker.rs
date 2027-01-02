//! Reads the colors of single places in the photo back from the GPU.

use std::{sync::mpsc, time::Duration};

use eframe::egui::{Context, Rect};

use crate::{
    curve::End,
    gpu::{Corners, GpuPhoto, Output, Readback, Renderer},
    layers::Stack,
};

/// While the GPU is still busy, look again after this time.
const POLL: Duration = Duration::from_millis(8);

/// What a click on the photo picks.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Picking {
    /// A color for the color editor.
    Color,
    /// A color for the mask of a layer.
    Mask,
    /// A place that should be gray, for the white balance.
    Gray,
    /// A place that the tone curve should make black or white.
    End(End),
}

/// A small area of the photo.
pub struct Area<'a> {
    pub photo: &'a GpuPhoto,
    /// As in `GpuPhoto::paint`.
    pub corners: Corners,
    /// Its place in the cropped photo, which is 0 to 1.
    pub in_frame: Rect,
    pub stack: &'a Stack,
    /// `Picked`, `Unbalanced` or `MaskColors` for linear light, and `Photo` for the color on the screen.
    pub output: Output,
}

/// Photo, place, settings and output: all that changes the color.
type Key = (u64, Corners, Rect, Stack, Output);

pub struct Picker {
    renderer: Renderer,
    /// What `color`, or the pending one, was read with.
    key: Option<Key>,
    /// With the output that the user has clicked, if so.
    pending: Option<(Readback, mpsc::Receiver<bool>, Option<Output>)>,
    /// How much each pixel of the pending area counts, for its typical color instead of the
    /// average.
    weights: Option<Vec<f32>>,
    /// The sRGB color below the pointer. See `Area::output`.
    pub color: Option<[f32; 3]>,
}

impl Picker {
    pub fn new(renderer: Renderer) -> Self {
        Self {
            renderer,
            key: None,
            pending: None,
            weights: None,
            color: None,
        }
    }

    /// Forgets what it was doing, such as for another photo.
    pub fn clear(&mut self) {
        self.key = None;
        self.pending = None;
        self.weights = None;
        self.color = None;
    }

    /// Picks the typical color of an area, as if the user had clicked it. `weights` are for each of
    /// its `PICKED` pixels.
    pub fn pick_typical(&mut self, ctx: &Context, area: &Area, weights: Vec<f32>) {
        let (readback, ready) = self.renderer.pick(area);
        self.pending = Some((readback, ready, Some(area.output)));
        self.weights = Some(weights);
        self.key = None;
        ctx.request_repaint_after(POLL);
    }

    /// Reads the color at a place, if there is one. Returns the color the user has clicked,
    /// and its output, a few frames later.
    pub fn update(
        &mut self,
        ctx: &Context,
        place: Option<Area>,
        clicked: bool,
    ) -> Option<([f32; 3], Output)> {
        let mut picked = None;
        if let Some((readback, ready, clicked)) = &self.pending {
            self.renderer.poll();
            match ready.try_recv() {
                Ok(true) => {
                    let pixels = readback.pixels();
                    self.color = match self.weights.take() {
                        Some(weights) => typical(&pixels, &weights),
                        None => average(&pixels),
                    };
                    picked = self.color.zip(*clicked);
                    self.pending = None;
                }
                Ok(false) | Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if let Some(area) = place {
            let key = (
                area.photo.id(),
                area.corners,
                area.in_frame,
                area.stack.clone(),
                area.output,
            );
            let is_new = self.pending.is_none() && self.key.as_ref() != Some(&key);
            // Clicks do not wait for the color below the moving pointer.
            if is_new || clicked {
                self.weights = None;
                self.key = Some(key);
                let (readback, ready) = self.renderer.pick(&area);
                self.pending = Some((readback, ready, clicked.then_some(area.output)));
            }
        }
        if self.pending.is_some() {
            ctx.request_repaint_after(POLL);
        }
        picked
    }
}

/// The color in the middle of all that count, so that spots and shadows do not matter.
fn typical(bytes: &[u8], weights: &[f32]) -> Option<[f32; 3]> {
    let (values, _) = bytes.as_chunks::<4>();
    let (pixels, _) = values.as_chunks::<4>();
    let pixels = pixels.iter().map(|pixel| pixel.map(f32::from_ne_bytes));
    // Cells at the edge of the mask also contain other things.
    let most = weights.iter().copied().fold(0.0, f32::max);
    let counts = |(pixel, weight): &([f32; 4], &f32)| {
        **weight > 0.0 && **weight >= 0.95 * most && pixel[3] > 0.5 && pixel[1] > 1e-5
    };
    let pixels = pixels.zip(weights).filter(counts).map(|(pixel, _)| pixel);
    let pixels: Vec<[f32; 4]> = pixels.collect();
    let median = |value: fn(&[f32; 4]) -> f32| {
        let mut values: Vec<f32> = pixels.iter().map(value).collect();
        values.sort_unstable_by(f32::total_cmp);
        values.get(values.len() / 2).copied()
    };
    // The color and the brightness on their own, as bright places may have another color.
    let green = median(|pixel| pixel[1])?;
    let red = median(|pixel| pixel[0] / pixel[1])?;
    let blue = median(|pixel| pixel[2] / pixel[1])?;
    Some([red * green, green, blue * green])
}

/// `None` outside of the photo.
fn average(bytes: &[u8]) -> Option<[f32; 3]> {
    let (values, _) = bytes.as_chunks::<4>();
    let (pixels, _) = values.as_chunks::<4>();
    let mut sum = [0.0; 4];
    for pixel in pixels {
        let [r, g, b, inside] = pixel.map(f32::from_ne_bytes);
        for (sum, value) in sum
            .iter_mut()
            .zip([r * inside, g * inside, b * inside, inside])
        {
            *sum += value;
        }
    }
    let [r, g, b, inside] = sum;
    (inside > 0.0).then(|| [r, g, b].map(|value| value / inside))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spots_do_not_change_the_typical_color() {
        let skin = [0.4, 0.2, 0.1, 1.0_f32];
        let mut pixels = [skin; 9];
        // Red, dark, at the edge of the mask, and outside of the photo.
        pixels[1] = [0.8, 0.2, 0.2, 1.0];
        pixels[2] = [0.04, 0.02, 0.01, 1.0];
        pixels[3] = [0.0, 0.0, 9.0, 1.0];
        pixels[4] = [0.0; 4];
        let weights = [1.0, 1.0, 1.0, 0.5, 1.0, 1.0, 1.0, 1.0, 1.0];
        let bytes: Vec<u8> = pixels
            .as_flattened()
            .iter()
            .flat_map(|v| v.to_ne_bytes())
            .collect();
        let color = typical(&bytes, &weights).unwrap();
        for (found, wanted) in color.iter().zip(skin) {
            assert!((found - wanted).abs() < 1e-6, "{color:?}");
        }
        assert_eq!(typical(&bytes, &[0.0; 9]), None);
    }
}
