//! A small picture of the whole photo, which shows and moves the visible part.
//!
//! - Drag the frame to move the main view, or click anywhere to go there
//! - Mouse wheel, pinch and the slider zoom; double-click for fit or 100%

use eframe::egui::{
    Color32, CursorIcon, PointerButton, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, Vec2,
    WidgetInfo, WidgetType, pos2, vec2,
};

use crate::{
    crop::Crop,
    gpu::GpuPhoto,
    slider::SettingSlider,
    theme,
    tools::Values,
    viewer::{View, scroll_input},
};

/// The same for all photos, so that the tools below do not move.
const HEIGHT: f32 = 144.0;
/// Smallest side of the frame in points, to find it at high zoom levels.
const MIN_FRAME: f32 = 6.0;
const NAME: &str = "Visible part of the photo";
const WHOLE: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));

pub enum Picture<'a> {
    Photo(&'a GpuPhoto),
    /// Stands in until the photo is ready.
    Thumbnail(&'a TextureHandle),
    Nothing,
}

pub fn show(ui: &mut Ui, view: &mut View, picture: &Picture, crop: Option<Crop>, values: &Values) {
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    ui.painter().rect_filled(rect, 5.0, theme::field());
    match picture {
        Picture::Photo(photo) => {
            let crop = crop.unwrap_or(Crop::WHOLE);
            let size = crop.size(photo.size());
            let image = fit_inside(rect, size);
            let corners = [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)]
                .map(|corner| crop.to_photo(corner, photo.size()));
            navigate(ui, view, size, rect, image, |ui| {
                ui.painter()
                    .add(photo.paint_small(image, corners, image, values));
            });
        }
        Picture::Thumbnail(thumbnail) => {
            let image = fit_inside(rect, thumbnail.size_vec2());
            ui.painter()
                .image(thumbnail.id(), image, WHOLE, Color32::from_gray(200));
        }
        Picture::Nothing => {}
    }
    let loaded = matches!(picture, Picture::Photo(_));
    ui.add_enabled_ui(loaded, |ui| zoom_slider(ui, view));
}

fn fit_inside(area: Rect, size: Vec2) -> Rect {
    let scale = (area.width() / size.x).min(area.height() / size.y);
    Rect::from_center_size(area.center(), size * scale)
}

/// `size` is that of the photo in pixels, and `image` its place inside of `area`.
fn navigate(
    ui: &mut Ui,
    view: &mut View,
    size: Vec2,
    area: Rect,
    image: Rect,
    paint: impl FnOnce(&Ui),
) {
    let id = ui.id().with("navigator");
    let response = ui.interact(area, id, Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, NAME));

    if let Some(pointer) = response.hover_pos() {
        let place = ((pointer - image.min) / image.size()).clamp(Vec2::ZERO, Vec2::splat(1.0));
        let (factor, pan) = scroll_input(ui);
        if factor != 1.0 {
            view.zoom_around(place, view.zoom() * factor);
        }
        if pan != Vec2::ZERO {
            // The photo follows the fingers, as in the main view.
            view.pan(pan, size, ui.pixels_per_point());
        }
        if response.double_clicked() {
            if view.is_fit() {
                view.set_zoom(1.0);
                view.move_to(place);
            } else {
                view.fit();
            }
        }
    }

    let (pressed, down) = ui.input(|i| {
        let pointer = &i.pointer;
        (
            pointer.primary_pressed(),
            pointer.button_down(PointerButton::Primary),
        )
    });
    let held = down && response.is_pointer_button_down_on() && !view.shows_all();
    if held && let Some(pointer) = response.interact_pointer_pos() {
        let place = (pointer - image.min) / image.size();
        // From the pointer to the middle of the frame. Kept for the whole drag,
        // so that the frame stays under the pointer after touching an edge.
        let offset = if pressed {
            let offset = if frame(view, image).contains(pointer) {
                view.visible().center().to_vec2() - place
            } else {
                Vec2::ZERO
            };
            ui.data_mut(|d| d.insert_temp(id, offset));
            offset
        } else {
            ui.data(|d| d.get_temp(id)).unwrap_or_default()
        };
        view.move_to(place + offset);
    }

    paint(ui);
    if view.shows_all() {
        return;
    }
    let frame = frame(view, image);
    let over_frame = response.hover_pos().is_some_and(|p| frame.contains(p));
    if held {
        ui.ctx().set_cursor_icon(CursorIcon::Grabbing);
    } else if over_frame {
        ui.ctx().set_cursor_icon(CursorIcon::Grab);
    }
    let painter = ui.painter_at(area);
    let shade = Color32::from_black_alpha(130);
    for part in [
        image.with_max_y(frame.top()),
        image.with_min_y(frame.bottom()),
        Rect::from_x_y_ranges(image.left()..=frame.left(), frame.y_range()),
        Rect::from_x_y_ranges(frame.right()..=image.right(), frame.y_range()),
    ] {
        if part.is_positive() {
            painter.rect_filled(part, 0.0, shade);
        }
    }
    let color = if held || over_frame {
        theme::accent()
    } else {
        theme::ON_PHOTO
    };
    painter.rect_stroke(frame, 1.0, Stroke::new(1.5_f32, color), StrokeKind::Inside);
}

/// The visible part on the small picture.
fn frame(view: &View, image: Rect) -> Rect {
    let visible = view.visible();
    let min = image.lerp_inside(visible.min.to_vec2());
    let max = image.lerp_inside(visible.max.to_vec2());
    let size = (max - min).max(Vec2::splat(MIN_FRAME)).min(image.size());
    let half = size / 2.0;
    let center = (min + (max - min) / 2.0).clamp(image.min + half, image.max - half);
    Rect::from_center_size(center, size)
}

/// Each doubling of the zoom has the same length. The mark is at 100%.
fn zoom_slider(ui: &mut Ui, view: &mut View) {
    let range = view.zoom_range();
    let (min, max) = (f64::from(*range.start()), f64::from(*range.end()));
    let mut level = f64::from(view.zoom()).log2();
    let slider = SettingSlider::new(&mut level, min.log2()..=max.log2(), "Zoom")
        .step(0.25)
        .decimals(3);
    let response = slider.track_only(ui);
    if response.changed() {
        view.set_zoom(level.exp2() as f32);
        view.snap_to_fit();
    }
    // The arrow keys should still switch photos after zooming with the mouse.
    if response.drag_stopped() || response.clicked() {
        response.surrender_focus();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_fit_into_the_box() {
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(280.0, 140.0));
        let wide = fit_inside(area, vec2(6000.0, 1000.0));
        assert!((wide.width() - 280.0).abs() < 0.01 && wide.height() < 50.0);
        let tall = fit_inside(area, vec2(4000.0, 6000.0));
        assert!((tall.height() - 140.0).abs() < 0.01 && tall.width() < 100.0);
        assert!((tall.center() - area.center()).length() < 0.01);
    }
}
