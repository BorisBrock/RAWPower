//! The wheels of the color grading, which tint the shadows, midtones and highlights.
//!
//! - Drag anywhere on a wheel; hold Shift for fine control
//! - Double-click it to reset
//! - Arrow keys move the color of a focused wheel (Shift for smaller steps)

use eframe::egui::{
    Align2, Color32, CursorIcon, EventFilter, FontId, Key, Pos2, Rect, Response, Sense, Stroke, Ui,
    UiBuilder, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use crate::{
    color_editor::{Place, paint_wheel, round},
    slider::{FINE, SettingSlider, take_steps},
    theme,
};

/// Names, also for screen readers. The same order as in `SETTINGS` and `develop.wgsl`.
const WHEELS: [[&str; 3]; 4] = [
    [
        "Shadows",
        "Color of the shadows",
        "Lightness of the shadows",
    ],
    [
        "Midtones",
        "Color of the midtones",
        "Lightness of the midtones",
    ],
    [
        "Highlights",
        "Color of the highlights",
        "Lightness of the highlights",
    ],
    [
        "Whole photo",
        "Color of the whole photo",
        "Lightness of the whole photo",
    ],
];
/// Hue, strength and lightness.
const VALUES: usize = 3;
const HANDLE: f32 = 5.0;

/// `values` has all values of all wheels. Two wheels per row are big enough to be precise.
pub fn show(ui: &mut Ui, values: &mut [f64]) {
    let mut wheels = WHEELS.iter().zip(values.chunks_exact_mut(VALUES));
    // Keeps the numbers of one wheel apart from the name of the next one.
    ui.spacing_mut().item_spacing.x = 16.0;
    for _ in 0..WHEELS.len() / 2 {
        ui.columns(2, |columns| {
            for (ui, (names, values)) in columns.iter_mut().zip(&mut wheels) {
                ui.spacing_mut().item_spacing.y = 4.0;
                if let [hue, strength, lightness] = values {
                    ui.push_id(names[0], |ui| one(ui, names, hue, strength, lightness));
                }
            }
        });
    }
}

fn one(
    ui: &mut Ui,
    [name, color_name, lightness_name]: &[&str; 3],
    hue: &mut f64,
    strength: &mut f64,
    lightness: &mut f64,
) {
    let width = ui.available_width();
    let (row, _) = ui.allocate_exact_size(vec2(width, 18.0), Sense::hover());
    // Before the text above it, which shows its values.
    wheel(ui, color_name, hue, strength);
    let small = FontId::proportional(11.0);
    let painter = ui.painter();
    let font = FontId::proportional(13.0);
    painter.text(
        row.left_center(),
        Align2::LEFT_CENTER,
        name,
        font,
        theme::text(),
    );
    if *strength != 0.0 {
        let text = format!("{hue:.0}°  {strength:.0}");
        let at = row.right_center();
        painter.text(
            at,
            Align2::RIGHT_CENTER,
            text,
            small.clone(),
            theme::text_dim(),
        );
    }

    const NUMBER_WIDTH: f32 = 28.0;
    let (row, _) = ui.allocate_exact_size(vec2(width, 24.0), Sense::hover());
    let mut track = row;
    track.max.x -= NUMBER_WIDTH;
    let mut child = ui.new_child(UiBuilder::new().max_rect(track));
    SettingSlider::new(lightness, -100.0..=100.0, lightness_name)
        .colors([
            Color32::from_gray(20),
            Color32::from_gray(128),
            Color32::from_gray(235),
        ])
        .track_only(&mut child)
        .on_hover_text("Lightness");
    let text = if *lightness > 0.0 {
        format!("+{lightness:.0}")
    } else {
        format!("{lightness:.0}")
    };
    let at = row.right_center();
    ui.painter()
        .text(at, Align2::RIGHT_CENTER, text, small, theme::text_dim());
}

fn wheel(ui: &mut Ui, name: &str, hue: &mut f64, strength: &mut f64) {
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::splat(width), Sense::hover());
    let place = Place {
        center: rect.center(),
        radius: width / 2.0 - HANDLE - 1.0,
    };
    let response = ui.interact(rect, ui.id().with("wheel"), Sense::click_and_drag());
    change(ui, &response, rect, place, hue, strength);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, name));

    let is_active = response.is_pointer_button_down_on() || response.has_focus();
    let is_hot = is_active || response.hovered();
    response.on_hover_cursor(CursorIcon::Crosshair);

    let painter = ui.painter();
    paint_wheel(painter, place, |_, color| color);
    if is_active {
        let ring = Stroke::new(1.5_f32, theme::accent());
        painter.circle_stroke(place.center, place.radius, ring);
    }
    // Visible on all colors.
    let dark = Color32::from_gray(30);
    let at = place.at(*hue, *strength);
    if *strength > 0.0 {
        painter.line_segment([place.center, at], Stroke::new(1.5_f32, dark));
    }
    let size = if is_hot { HANDLE + 1.0 } else { HANDLE };
    painter.circle(at, size, theme::thumb(), Stroke::new(1.5_f32, dark));
}

/// Lets the user move the color.
fn change(
    ui: &Ui,
    response: &Response,
    rect: Rect,
    place: Place,
    hue: &mut f64,
    strength: &mut f64,
) {
    let now = place.at(*hue, *strength);
    let mut set = |at: Pos2| {
        let [new_hue, new_strength] = place.position(at);
        *strength = round(new_strength.min(100.0));
        // The middle has no hue.
        *hue = match *strength {
            0.0 => 0.0,
            _ => round(new_hue) % 360.0,
        };
    };
    let id = response.id;
    if response.double_clicked() {
        set(place.center);
        ui.data_mut(|d| d.remove::<Pos2>(id));
        return;
    }
    if response.is_pointer_button_down_on() {
        let (pressed, delta, fine) = ui.input(|i| {
            (
                i.pointer.primary_pressed(),
                i.pointer.delta(),
                i.modifiers.shift,
            )
        });
        if pressed {
            // Not in the corners around the wheel.
            let pressed_at = response
                .interact_pointer_pos()
                .filter(|at| at.distance(place.center) <= rect.width() / 2.0);
            let Some(pointer) = pressed_at else {
                ui.data_mut(|d| d.remove::<Pos2>(id));
                return;
            };
            response.request_focus();
            let raw = if pointer.distance(now) <= HANDLE + 3.0 {
                now
            } else {
                set(pointer);
                pointer
            };
            ui.data_mut(|d| d.insert_temp(id, raw));
        } else if delta != Vec2::ZERO
            && let Some(raw) = ui.data(|d| d.get_temp::<Pos2>(id))
        {
            // Without rounding, so that slow drags are not lost.
            let raw = raw + delta * if fine { FINE as f32 } else { 1.0 };
            set(raw);
            ui.data_mut(|d| d.insert_temp(id, raw));
        }
    } else if response.has_focus() {
        let filter = EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        let right = take_steps(ui, &[(Key::ArrowRight, 1.0), (Key::ArrowLeft, -1.0)]);
        let down = take_steps(ui, &[(Key::ArrowDown, 1.0), (Key::ArrowUp, -1.0)]);
        if right != 0.0 || down != 0.0 {
            let step = f64::from(place.radius) / 100.0;
            set(pos2(
                now.x + (right * step) as f32,
                now.y + (down * step) as f32,
            ));
        }
    }
}
