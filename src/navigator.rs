//! A small picture of the whole photo in a corner of the main view, which shows and moves the
//! visible part. It only appears while a part of the photo is not visible.
//!
//! - Drag the frame to move the main view, or click anywhere to go there
//! - Mouse wheel and touchpad zoom; double-click for the whole photo

use eframe::egui::{
    Align2, Color32, CursorIcon, PointerButton, Rect, Sense, Stroke, StrokeKind, Ui, Vec2,
    WidgetInfo, WidgetType, vec2,
};

use crate::{
    crop::Crop,
    gpu::GpuPhoto,
    layers::Stack,
    symbols::Symbol,
    theme,
    tools::icon_area,
    viewer::{View, zoom_input},
};

/// Largest size of the picture. In small windows, it also takes up at most this part.
const SIZE: Vec2 = vec2(180.0, 130.0);
const PART: f32 = 0.35;
/// Between the picture and the edge of its card.
const MARGIN: f32 = 6.0;
/// Between the card and the edges of the main view.
const GAP: f32 = 12.0;
/// Of the button that brings it back.
const BUTTON: f32 = 30.0;
/// Smallest side of the frame in points, to find it at high zoom levels.
const MIN_FRAME: f32 = 6.0;
const NAME: &str = "Visible part of the photo";

/// `area` is the main view. Returns true if the user wants to hide or show it.
pub fn show(
    ui: &mut Ui,
    area: Rect,
    view: &mut View,
    photo: &GpuPhoto,
    crop: Option<Crop>,
    stack: &Stack,
    is_open: bool,
) -> bool {
    if view.shows_all() {
        return false;
    }
    let crop = crop.unwrap_or(Crop::WHOLE);
    let size = match is_open {
        true => {
            let room = SIZE.min(area.size() * PART);
            fit_inside(room, crop.size(photo.size())) + Vec2::splat(2.0 * MARGIN)
        }
        false => Vec2::splat(BUTTON),
    };
    let card = Align2::LEFT_BOTTOM.align_size_within_rect(size, area.shrink(GAP));
    let painter = ui.painter();
    painter.rect_filled(card, 7.0, theme::panel());
    let outline = Stroke::new(1.0_f32, theme::outline());
    painter.rect_stroke(card, 7.0, outline, StrokeKind::Inside);
    if !is_open {
        let name = "Show the navigator";
        let (response, color) = icon_area(ui, card.center(), name, name, false);
        let icon = Rect::from_center_size(card.center(), Vec2::splat(18.0));
        Symbol::Navigator.paint(ui.painter(), icon, color);
        return response.clicked();
    }

    let image = card.shrink(MARGIN);
    let corners = [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)]
        .map(|corner| crop.to_shader(corner, photo.size()));
    navigate(ui, view, card, image, |ui| {
        ui.painter()
            .add(photo.paint_small(image, corners, image, stack));
    });

    if !ui.rect_contains_pointer(card) {
        return false;
    }
    let center = card.right_top() + vec2(-15.0, 15.0);
    let name = "Hide the navigator";
    let (response, color) = icon_area(ui, center, name, name, false);
    let painter = ui.painter();
    painter.circle_filled(center, 9.0, theme::panel());
    for side in [-1.0, 1.0] {
        let reach = vec2(3.5, 3.5 * side);
        painter.line_segment(
            [center - reach, center + reach],
            Stroke::new(1.5_f32, color),
        );
    }
    response.clicked()
}

/// The size of a photo in points, if it should be as large as possible.
fn fit_inside(room: Vec2, size: Vec2) -> Vec2 {
    size * (room.x / size.x).min(room.y / size.y)
}

/// `image` is the place of the photo inside of `area`.
fn navigate(ui: &mut Ui, view: &mut View, area: Rect, image: Rect, paint: impl FnOnce(&Ui)) {
    let id = ui.id().with("navigator");
    let response = ui.interact(area, id, Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, NAME));

    if let Some(pointer) = response.hover_pos() {
        let place = ((pointer - image.min) / image.size()).clamp(Vec2::ZERO, Vec2::splat(1.0));
        let factor = zoom_input(ui);
        if factor != 1.0 {
            view.zoom_around(place, view.zoom() * factor);
        }
        if response.double_clicked() {
            view.fit();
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn photos_fit_into_the_box() {
        let room = vec2(280.0, 140.0);
        let wide = fit_inside(room, vec2(6000.0, 1000.0));
        assert!((wide.x - 280.0).abs() < 0.01 && wide.y < 50.0);
        let tall = fit_inside(room, vec2(4000.0, 6000.0));
        assert!((tall.y - 140.0).abs() < 0.01 && tall.x < 100.0);
    }
}
