//! The main view: zooming and panning.

use eframe::egui::{Event, MouseWheelUnit, Pos2, Rect, Response, Ui, Vec2, pos2, vec2};

/// Zoom levels for the buttons, in screen pixels per photo pixel.
const STEPS: [f32; 10] = [0.0625, 0.125, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 4.0, 8.0];
const MAX_ZOOM: f32 = 8.0;
const MARGIN: f32 = 16.0;

/// The visible part of the photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// In screen pixels per photo pixel; `None` fits the photo to the window.
    zoom: Option<f32>,
    /// Point of the photo in the middle of the view, from 0 to 1.
    center: Vec2,
    /// Updated on every frame.
    fit_zoom: f32,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: None,
            center: vec2(0.5, 0.5),
            fit_zoom: 1.0,
        }
    }
}

impl View {
    pub fn zoom(&self) -> f32 {
        self.zoom.unwrap_or(self.fit_zoom)
    }

    pub fn is_fit(&self) -> bool {
        self.zoom.is_none()
    }

    pub fn fit(&mut self) {
        *self = Self {
            fit_zoom: self.fit_zoom,
            ..Default::default()
        };
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        let min = self.fit_zoom.min(1.0);
        self.zoom = Some(zoom.clamp(min, MAX_ZOOM));
    }

    pub fn zoom_in(&mut self) {
        let current = self.zoom() * 1.01;
        self.set_zoom(STEPS.into_iter().find(|s| *s > current).unwrap_or(MAX_ZOOM));
    }

    pub fn zoom_out(&mut self) {
        let current = self.zoom() * 0.99;
        let step = STEPS.into_iter().rev().find(|s| *s < current);
        match step {
            Some(step) if step > self.fit_zoom => self.set_zoom(step),
            _ => self.fit(),
        }
    }

    /// Where the whole photo is, in points; it may be larger than `area`.
    fn photo_rect(&self, area: Rect, size: Vec2, pixels_per_point: f32) -> Rect {
        let size = size * self.zoom() / pixels_per_point;
        Rect::from_min_size(area.center() - self.center * size, size)
    }

    /// Changes the zoom, keeping the photo under `pointer` in place.
    fn zoom_at(&mut self, pointer: Pos2, zoom: f32, area: Rect, size: Vec2, ppp: f32) {
        let before = self.photo_rect(area, size, ppp);
        let anchor = (pointer - before.min) / before.size();
        self.set_zoom(zoom);
        let size = size * self.zoom() / ppp;
        self.center = anchor - (pointer - area.center()) / size;
    }

    /// Handles mouse and touchpad input, and returns the photo's position.
    pub fn update(&mut self, ui: &Ui, response: &Response, area: Rect, size: Vec2) -> Rect {
        let ppp = ui.pixels_per_point();
        let space = (area.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(1.0)) * ppp;
        self.fit_zoom = (space.x / size.x).min(space.y / size.y);

        let mut pan = response.drag_delta();
        if let Some(pointer) = response.hover_pos() {
            // Wheel and pinch zoom; two fingers on a touchpad pan.
            let (mut factor, events) = ui.input(|i| (i.zoom_delta(), i.events.clone()));
            for event in events {
                if let Event::MouseWheel {
                    unit,
                    delta,
                    modifiers,
                } = event
                    // Already part of `zoom_delta`.
                    && !modifiers.command
                {
                    match unit {
                        MouseWheelUnit::Point => pan += delta,
                        MouseWheelUnit::Line | MouseWheelUnit::Page => {
                            factor *= 1.2_f32.powf(delta.y);
                        }
                    }
                }
            }
            if factor != 1.0 {
                self.zoom_at(pointer, self.zoom() * factor, area, size, ppp);
                if self.zoom() <= self.fit_zoom {
                    self.fit();
                }
            }
            if response.double_clicked() {
                if self.is_fit() {
                    self.zoom_at(pointer, 1.0, area, size, ppp);
                } else {
                    self.fit();
                }
            }
        }

        // Keep the photo in view: no gap at an edge while another is cut off.
        let shown = size * self.zoom() / ppp;
        self.center -= pan / shown;
        for axis in 0..2 {
            let half = area.size()[axis] / shown[axis] / 2.0;
            self.center[axis] = if half >= 0.5 {
                0.5
            } else {
                self.center[axis].clamp(half, 1.0 - half)
            };
        }
        self.photo_rect(area, size, ppp)
    }
}

/// The part of `rect` inside `area`, and which part of the photo that is.
pub fn visible_part(rect: Rect, area: Rect) -> (Rect, Rect) {
    let visible = rect.intersect(area);
    let min = (visible.min - rect.min) / rect.size();
    let max = (visible.max - rect.min) / rect.size();
    (
        visible,
        Rect::from_min_max(pos2(min.x, min.y), pos2(max.x, max.y)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: Rect = Rect {
        min: pos2(100.0, 50.0),
        max: pos2(900.0, 650.0),
    };
    const SIZE: Vec2 = vec2(6000.0, 4000.0);

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let mut view = View {
            fit_zoom: 0.1,
            ..Default::default()
        };
        let pointer = pos2(300.0, 200.0);
        let position = |view: &View| {
            let rect = view.photo_rect(AREA, SIZE, 2.0);
            (pointer - rect.min) / rect.size()
        };
        let before = position(&view);
        for zoom in [0.5, 2.0, 0.7] {
            view.zoom_at(pointer, zoom, AREA, SIZE, 2.0);
            assert!((position(&view) - before).length() < 1e-3);
        }
    }

    #[test]
    fn buttons_step_through_zoom_levels() {
        let mut view = View {
            fit_zoom: 0.2,
            ..Default::default()
        };
        view.zoom_in();
        assert_eq!(view.zoom(), 0.25);
        view.zoom_in();
        assert_eq!(view.zoom(), 0.5);
        view.zoom_out();
        assert_eq!(view.zoom(), 0.25);
        view.zoom_out();
        assert!(view.is_fit());
    }

    #[test]
    fn only_the_visible_part_is_drawn() {
        let photo = Rect::from_min_size(pos2(-700.0, -550.0), vec2(1600.0, 1200.0));
        let (visible, uv) = visible_part(photo, AREA);
        assert_eq!(visible, AREA);
        assert_eq!(uv, Rect::from_min_max(pos2(0.5, 0.5), pos2(1.0, 1.0)));
    }
}
