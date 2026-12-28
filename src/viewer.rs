//! The main view: zooming and panning.

use std::ops::RangeInclusive;

use eframe::egui::{Event, MouseWheelUnit, Pos2, Rect, Response, Ui, Vec2, pos2, vec2};

/// Zoom levels for the buttons, in screen pixels per photo pixel.
const STEPS: [f32; 10] = [0.0625, 0.125, 0.25, 0.5, 0.75, 1.0, 1.5, 2.0, 4.0, 8.0];
const MAX_ZOOM: f32 = 8.0;
const MARGIN: f32 = 16.0;
/// How far to swipe on a touchpad to zoom by a factor of e, as egui does with Ctrl.
const POINTS_PER_ZOOM: f32 = 200.0;

/// What the mouse does with the photo at the moment.
#[derive(Clone, Copy)]
pub struct Controls {
    /// Double-clicks zoom.
    pub click: bool,
    /// Drags move the photo.
    pub drag: bool,
    /// The wheel zooms.
    pub wheel: bool,
}

impl Controls {
    pub const ALL: Self = Self {
        click: true,
        drag: true,
        wheel: true,
    };
}

/// The visible part of the photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    /// In screen pixels per photo pixel; `None` fits the photo to the window.
    zoom: Option<f32>,
    /// Point of the photo in the middle of the view, from 0 to 1.
    center: Vec2,
    /// Updated on every frame.
    fit_zoom: f32,
    /// How much of the photo there is room for at a zoom of 100%, as a part of
    /// its size. Updated on every frame.
    room: Vec2,
}

impl Default for View {
    fn default() -> Self {
        Self {
            zoom: None,
            center: vec2(0.5, 0.5),
            fit_zoom: 1.0,
            room: vec2(1.0, 1.0),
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
            room: self.room,
            ..Default::default()
        };
    }

    pub fn set_zoom(&mut self, zoom: f32) {
        let range = self.zoom_range();
        self.zoom = Some(zoom.clamp(*range.start(), *range.end()));
    }

    pub fn zoom_range(&self) -> RangeInclusive<f32> {
        self.fit_zoom.min(1.0)..=MAX_ZOOM
    }

    /// Fits the photo to the window if it was zoomed out that far.
    pub fn snap_to_fit(&mut self) {
        // Small photos may be shown at 100%, although there is more room.
        if self.fit_zoom <= 1.0 && self.zoom() <= self.fit_zoom * 1.001 {
            self.fit();
        }
    }

    /// The visible part of the photo, from 0 to 1.
    pub fn visible(&self) -> Rect {
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        Rect::from_center_size(self.center.to_pos2(), self.room / self.zoom()).intersect(whole)
    }

    pub fn shows_all(&self) -> bool {
        (self.room / self.zoom()).min_elem() >= 0.999
    }

    /// Shows this place of the photo, from 0 to 1, in the middle if possible.
    pub fn move_to(&mut self, center: Vec2) {
        self.center = center;
        self.keep_in_view();
    }

    /// Moves the photo by a distance in points; `size` is its size in pixels.
    pub fn pan(&mut self, distance: Vec2, size: Vec2, pixels_per_point: f32) {
        self.move_to(self.center - distance * pixels_per_point / (size * self.zoom()));
    }

    /// Changes the zoom, keeping this place of the photo where it is.
    pub fn zoom_around(&mut self, place: Vec2, zoom: f32) {
        let before = self.zoom();
        self.set_zoom(zoom);
        self.center = place - (place - self.center) * before / self.zoom();
        self.keep_in_view();
        self.snap_to_fit();
    }

    /// Leaves no gap at an edge while another is cut off.
    fn keep_in_view(&mut self) {
        for axis in 0..2 {
            let half = self.room[axis] / self.zoom() / 2.0;
            self.center[axis] = if half >= 0.5 {
                0.5
            } else {
                self.center[axis].clamp(half, 1.0 - half)
            };
        }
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
    pub fn update(
        &mut self,
        ui: &Ui,
        response: &Response,
        area: Rect,
        size: Vec2,
        controls: Controls,
    ) -> Rect {
        let ppp = ui.pixels_per_point();
        let space = (area.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(1.0)) * ppp;
        self.fit_zoom = (space.x / size.x).min(space.y / size.y);
        self.room = area.size() * ppp / size;

        if let Some(pointer) = response.hover_pos() {
            let factor = zoom_input(ui);
            if controls.wheel && factor != 1.0 {
                self.zoom_at(pointer, self.zoom() * factor, area, size, ppp);
                if self.zoom() <= self.fit_zoom {
                    self.fit();
                }
            }
            if controls.click && response.double_clicked() {
                if self.is_fit() {
                    self.zoom_at(pointer, 1.0, area, size, ppp);
                } else {
                    self.fit();
                }
            }
        }

        if controls.drag {
            self.pan(response.drag_delta(), size, ppp);
        }
        self.photo_rect(area, size, ppp)
    }
}

/// How much to zoom: with the mouse wheel, two fingers on a touchpad, or a pinch.
pub fn zoom_input(ui: &Ui) -> f32 {
    ui.input(|i| {
        let mut factor = i.zoom_delta();
        for event in &i.events {
            if let Event::MouseWheel {
                unit,
                delta,
                modifiers,
            } = event
                // Already part of `zoom_delta`.
                && !modifiers.command
            {
                factor *= match unit {
                    MouseWheelUnit::Point => (delta.y / POINTS_PER_ZOOM).exp(),
                    MouseWheelUnit::Line | MouseWheelUnit::Page => 1.2_f32.powf(delta.y),
                };
            }
        }
        factor
    })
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
    fn navigating_stays_inside_the_photo() {
        // A quarter of the width and half of the height are visible at 100%.
        let mut view = View {
            fit_zoom: 0.25,
            room: vec2(0.25, 0.5),
            ..Default::default()
        };
        assert!(view.shows_all());
        view.set_zoom(1.0);
        assert!(!view.shows_all());
        view.move_to(vec2(0.0, 0.6));
        let expected = Rect::from_min_max(pos2(0.0, 0.35), pos2(0.25, 0.85));
        assert!((view.visible().min - expected.min).length() < 1e-5);
        assert!((view.visible().max - expected.max).length() < 1e-5);
        // The place keeps its position within the visible part.
        let place = vec2(0.2, 0.7);
        let position = |view: &View| (place.to_pos2() - view.visible().min) / view.visible().size();
        let before = position(&view);
        view.zoom_around(place, 2.0);
        assert!((position(&view) - before).length() < 1e-4);
        view.zoom_around(place, 0.1);
        assert!(view.is_fit() && view.shows_all());
    }

    #[test]
    fn only_the_visible_part_is_drawn() {
        let photo = Rect::from_min_size(pos2(-700.0, -550.0), vec2(1600.0, 1200.0));
        let (visible, uv) = visible_part(photo, AREA);
        assert_eq!(visible, AREA);
        assert_eq!(uv, Rect::from_min_max(pos2(0.5, 0.5), pos2(1.0, 1.0)));
    }
}
