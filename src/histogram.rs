//! Shows how many dark and bright pixels the edited photo has.

use std::{sync::mpsc, time::Duration};

use eframe::egui::{Color32, Context, Pos2, Rect, Sense, Ui, Vec2, pos2, vec2};

use crate::{
    gpu::{GpuPhoto, Readback, Renderer},
    layers::Stack,
    theme,
};

const HEIGHT: f32 = 84.0;
const BINS: usize = 128;
/// While the GPU is still busy, look again after this time.
const POLL: Duration = Duration::from_millis(8);

/// Number of pixels for each brightness of red, green and blue.
pub type Bins = [[u32; BINS]; 3];

/// Photo, its visible part and settings: all that changes the histogram.
type Key = (u64, [Vec2; 3], Stack);

pub struct Histogram {
    renderer: Renderer,
    /// What `bins`, or the pending ones, were made from.
    key: Option<Key>,
    pending: Option<(Readback, mpsc::Receiver<bool>)>,
    bins: Option<Box<Bins>>,
}

impl Histogram {
    pub fn new(renderer: Renderer) -> Self {
        Self {
            renderer,
            key: None,
            pending: None,
            bins: None,
        }
    }

    pub fn bins(&self) -> Option<&Bins> {
        self.bins.as_deref()
    }

    /// `corners` are those of the cropped photo, as in `GpuPhoto::paint`.
    pub fn update(&mut self, ctx: &Context, photo: Option<(&GpuPhoto, [Vec2; 3], &Stack)>) {
        if let Some((readback, ready)) = &self.pending {
            self.renderer.poll();
            match ready.try_recv() {
                Ok(true) => {
                    self.bins = Some(count(&readback.pixels()));
                    self.pending = None;
                }
                Ok(false) | Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some((photo, corners, stack)) = photo else {
            self.key = None;
            self.pending = None;
            self.bins = None;
            return;
        };
        let key = (photo.id(), corners, stack.clone());
        // One at a time, so that fast drags do not pile up work.
        if self.pending.is_none() && self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.pending = Some(self.renderer.read_back(photo, corners, stack));
        }
        if self.pending.is_some() {
            ctx.request_repaint_after(POLL);
        }
    }
}

fn count(pixels: &[u8]) -> Box<Bins> {
    let mut bins = Box::new([[0; BINS]; 3]);
    for pixel in pixels.chunks_exact(4) {
        for (bins, value) in bins.iter_mut().zip(pixel) {
            bins[usize::from(*value) * BINS / 256] += 1;
        }
    }
    bins
}

pub fn show(ui: &mut Ui, bins: Option<&Bins>) {
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 5.0, theme::HISTOGRAM);
    for quarter in 1..4 {
        let x = rect.left() + rect.width() * quarter as f32 / 4.0;
        painter.vline(x, rect.y_range(), (1.0, theme::HISTOGRAM_LINE));
    }
    let Some(bins) = bins else {
        return;
    };
    // Black and white areas would make everything else tiny.
    let inner = bins.iter().flat_map(|bins| &bins[1..BINS - 1]);
    let highest = inner.copied().max().unwrap_or(0).max(1) as f32;
    let width = rect.width() / BINS as f32;
    for i in 0..BINS {
        let left = rect.left() + i as f32 * width;
        // Where the areas of several colours overlap, their light adds up.
        let mut heights = [0, 1, 2].map(|c| (bins[c][i], c));
        heights.sort();
        let mut color = [215_u8; 3];
        let mut bottom = rect.bottom();
        for (value, channel) in heights {
            let height = (value as f32 / highest).min(1.0) * (HEIGHT - 4.0);
            let top = rect.bottom() - height;
            if top < bottom {
                let [r, g, b] = color;
                let bar: [Pos2; 2] = [pos2(left, top), pos2(left + width, bottom)];
                let fill = Color32::from_rgb(r, g, b).gamma_multiply(0.75);
                painter.rect_filled(Rect::from_min_max(bar[0], bar[1]), 0.0, fill);
                bottom = top;
            }
            color[channel] = 70;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_are_counted_by_brightness() {
        let bins = count(&[0, 128, 255, 255, 1, 255, 255, 255]);
        assert_eq!(bins[0][0], 2);
        assert_eq!((bins[1][64], bins[1][BINS - 1]), (1, 1));
        assert_eq!(bins[2][BINS - 1], 2);
    }
}
