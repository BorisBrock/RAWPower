//! Reads the colors of single places in the photo back from the GPU.

use std::{sync::mpsc, time::Duration};

use eframe::egui::{Context, Rect, Vec2};

use crate::{
    gpu::{GpuPhoto, Output, Readback, Renderer},
    layers::Stack,
};

/// While the GPU is still busy, look again after this time.
const POLL: Duration = Duration::from_millis(8);

/// A small area of the photo.
pub struct Area<'a> {
    pub photo: &'a GpuPhoto,
    /// As in `GpuPhoto::paint`.
    pub corners: [Vec2; 3],
    /// Its place in the cropped photo, which is 0 to 1.
    pub in_frame: Rect,
    pub stack: &'a Stack,
    /// `Picked` for linear light, and `Photo` for the color on the screen.
    pub output: Output,
}

/// Photo, place, settings and output: all that changes the color.
type Key = (u64, [Vec2; 3], Rect, Stack, Output);

pub struct Picker {
    renderer: Renderer,
    /// What `color`, or the pending one, was read with.
    key: Option<Key>,
    /// With whether the user has clicked there.
    pending: Option<(Readback, mpsc::Receiver<bool>, bool)>,
    /// The sRGB color below the pointer. See `Area::output`.
    pub color: Option<[f32; 3]>,
}

impl Picker {
    pub fn new(renderer: Renderer) -> Self {
        Self {
            renderer,
            key: None,
            pending: None,
            color: None,
        }
    }

    /// Forgets what it was doing, such as for another photo.
    pub fn clear(&mut self) {
        self.key = None;
        self.pending = None;
        self.color = None;
    }

    /// Reads the color at a place, if there is one. Returns the color the user has clicked, a
    /// few frames later.
    pub fn update(
        &mut self,
        ctx: &Context,
        place: Option<Area>,
        clicked: bool,
    ) -> Option<[f32; 3]> {
        let mut picked = None;
        if let Some((readback, ready, was_clicked)) = &self.pending {
            self.renderer.poll();
            match ready.try_recv() {
                Ok(true) => {
                    self.color = average(&readback.pixels());
                    picked = self.color.filter(|_| *was_clicked);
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
                self.key = Some(key);
                let (readback, ready) = self.renderer.pick(&area);
                self.pending = Some((readback, ready, clicked));
            }
        }
        if self.pending.is_some() {
            ctx.request_repaint_after(POLL);
        }
        picked
    }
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
