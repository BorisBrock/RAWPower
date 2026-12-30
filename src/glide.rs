//! Lets a list glide on after a swipe on a touchpad, until friction stops it.
//!
//! macOS and Windows do this themselves. On Linux every application has to.

use eframe::egui::{Event, MouseWheelUnit, Rect, Ui, scroll_area::ScrollAreaOutput};

/// Only movement this recent counts for the speed, in seconds.
const RECENT: f64 = 0.1;
/// Fingers that rested this long before they were lifted stop the list, in seconds.
const REST: f64 = 0.06;
/// Time in which friction reduces the speed by a factor of e, in seconds.
const FRICTION: f32 = 0.325;
/// Slower than this is standing still, in points per second.
const MIN_SPEED: f32 = 20.0;
/// A very short swipe is taken to last at least one frame, in seconds.
const FRAME: f64 = 1.0 / 60.0;

#[derive(Default)]
pub struct Glide {
    /// Recent movements of the fingers, with their times.
    moves: Vec<(f64, f32)>,
    /// In points per second, not zero while gliding.
    speed: f32,
}

impl Glide {
    pub fn stop(&mut self) {
        *self = Self::default();
    }

    /// Lets a vertical scroll area glide on, which was just shown and moves `factor` times as
    /// fast as the fingers.
    pub fn scroll<R>(&mut self, ui: &Ui, mut output: ScrollAreaOutput<R>, factor: f32) {
        let distance = self.update(ui, output.inner_rect) * factor;
        if distance != 0.0 {
            let end = (output.content_size.y - output.inner_rect.height()).max(0.0);
            let wanted = output.state.offset.y - distance;
            output.state.offset.y = wanted.clamp(0.0, end);
            if output.state.offset.y != wanted {
                self.stop();
            }
            // Shown in the next frame.
            output.state.store(ui.ctx(), output.id);
            ui.ctx().request_repaint();
        }
    }

    /// Follows the fingers over `area`. Returns how far the content moves down in this
    /// frame, in addition to following the fingers.
    fn update(&mut self, ui: &Ui, area: Rect) -> f32 {
        if !cfg!(target_os = "linux") {
            return 0.0;
        }
        let hovered = ui.is_enabled() && ui.rect_contains_pointer(area);
        let (distance, gliding) = ui.input(|i| {
            if i.pointer.any_pressed() {
                self.stop();
            }
            for event in &i.events {
                let Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                } = event
                else {
                    continue;
                };
                if *unit != MouseWheelUnit::Point || !hovered || modifiers.any() {
                    self.stop();
                } else if delta.x == 0.0 && delta.y == 0.0 {
                    // Wayland reports lifted fingers like this.
                    self.release(i.time);
                } else {
                    self.follow(i.time, delta.y);
                }
            }
            (self.advance(i.stable_dt.min(0.1)), self.speed != 0.0)
        });
        if gliding {
            ui.ctx().request_repaint();
        }
        distance
    }

    fn follow(&mut self, time: f64, delta: f32) {
        self.speed = 0.0;
        self.moves.retain(|(at, _)| time - at <= RECENT);
        self.moves.push((time, delta));
    }

    fn release(&mut self, time: f64) {
        let moves = std::mem::take(&mut self.moves);
        if let (Some((first, _)), Some((last, _))) = (moves.first(), moves.last())
            && time - last <= REST
        {
            let distance: f32 = moves.iter().map(|(_, delta)| delta).sum();
            self.speed = distance / (last - first + FRAME) as f32;
        }
    }

    /// Returns the distance for this time.
    fn advance(&mut self, seconds: f32) -> f32 {
        if self.speed.abs() < MIN_SPEED {
            self.speed = 0.0;
            return 0.0;
        }
        let before = self.speed;
        self.speed *= (-seconds / FRICTION).exp();
        (before - self.speed) * FRICTION
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Moves by 10 points in each of 10 frames, and lifts the fingers after a pause.
    fn swipe(pause: f64) -> Glide {
        let mut glide = Glide::default();
        for frame in 0..10 {
            glide.follow(f64::from(frame) * FRAME, 10.0);
        }
        glide.release(9.0 * FRAME + pause);
        glide
    }

    #[test]
    fn glides_on_at_the_speed_of_the_fingers_and_stops() {
        for frames_per_second in [30.0, 60.0, 144.0] {
            let mut glide = swipe(0.01);
            assert!((glide.speed - 600.0).abs() < 1.0, "{}", glide.speed);
            let mut distance = 0.0;
            for _ in 0..(3.0 * frames_per_second) as usize {
                distance += glide.advance(1.0 / frames_per_second);
            }
            assert_eq!(glide.speed, 0.0);
            // The same distance at any frame rate.
            assert!((distance - 190.0).abs() < 5.0, "{distance}");
        }
    }

    #[test]
    fn resting_fingers_do_not_start_it() {
        assert_eq!(swipe(0.2).speed, 0.0);
    }

    #[test]
    fn touching_again_stops_it() {
        let mut glide = swipe(0.01);
        glide.follow(1.0, 1.0);
        assert_eq!(glide.advance(0.1), 0.0);
    }
}
