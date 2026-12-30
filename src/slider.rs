//! A slider like the ones in photo editing tools: label, editable value, and a
//! track that fills from the default value.
//!
//! - Drag anywhere on the track; hold Shift for fine control
//! - Double-click the track or label, or click the reset icon, to reset
//! - Click the number to type; Enter/Tab applies, Esc cancels, Up/Down nudges
//! - Arrow keys nudge a focused track (Shift for smaller steps)

use std::ops::RangeInclusive;

use eframe::egui::{
    Align2, Color32, CursorIcon, EventFilter, FontId, Id, Key, Margin, Mesh, Modifiers, Pos2, Rect,
    Response, Sense, Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Widget, WidgetInfo, pos2,
    text::{CCursor, CCursorRange},
    vec2,
};

use crate::theme;

const HEADER_HEIGHT: f32 = 24.0;
const TRACK_HEIGHT: f32 = 24.0;
const FIELD_WIDTH: f32 = 64.0;
const THUMB_RADIUS: f32 = 7.0;
/// Speed of drags and steps while holding Shift.
pub const FINE: f64 = 0.1;

pub struct SettingSlider<'a> {
    value: &'a mut f64,
    label: &'a str,
    unit: &'a str,
    range: RangeInclusive<f64>,
    default: f64,
    /// Where the coloured part of the track starts.
    origin: f64,
    step: f64,
    decimals: usize,
    colors: Option<Vec<Color32>>,
}

impl<'a> SettingSlider<'a> {
    pub fn new(value: &'a mut f64, range: RangeInclusive<f64>, label: &'a str) -> Self {
        assert!(
            range.start() < range.end(),
            "slider range must not be empty"
        );
        Self {
            value,
            label,
            unit: "",
            default: 0.0_f64.clamp(*range.start(), *range.end()),
            origin: 0.0_f64.clamp(*range.start(), *range.end()),
            range,
            step: 1.0,
            decimals: 0,
            colors: None,
        }
    }

    /// What resetting it returns to; otherwise 0, or the closest value to that.
    pub fn default(mut self, default: f64) -> Self {
        self.default = default;
        self
    }

    /// Unit shown next to the label.
    pub fn unit(mut self, unit: &'a str) -> Self {
        self.unit = unit;
        self
    }

    /// Change per arrow key press.
    pub fn step(mut self, step: f64) -> Self {
        self.step = step;
        self
    }

    /// Number of decimals shown; values are rounded to it.
    pub fn decimals(mut self, decimals: usize) -> Self {
        self.decimals = decimals;
        self
    }

    /// Colors of the track from its left to its right end, at least two.
    pub fn colors(mut self, colors: impl Into<Vec<Color32>>) -> Self {
        self.colors = Some(colors.into());
        self
    }

    /// Shows only the track, without the label and number, filled from the left.
    pub fn track_only(mut self, ui: &mut Ui) -> Response {
        self.origin = *self.range.start();
        let (id, rect) = ui.allocate_space(vec2(ui.available_width(), TRACK_HEIGHT));
        self.track(ui, rect, id)
    }

    /// Shows everything in one row, for short names. Those above each other line up.
    pub fn one_row(mut self, ui: &mut Ui) -> Response {
        const LABEL_WIDTH: f32 = 58.0;
        /// For the icon that resets it.
        const RESET_WIDTH: f32 = 28.0;
        let width = ui.available_width().max(200.0);
        let (id, rect) = ui.allocate_space(vec2(width, HEADER_HEIGHT));
        let track = Rect::from_min_max(
            pos2(rect.left() + LABEL_WIDTH, rect.top()),
            pos2(rect.right() - FIELD_WIDTH - RESET_WIDTH, rect.bottom()),
        );
        self.header(ui, rect, id);
        self.track(ui, track, id.with("track"))
    }

    fn set(&mut self, value: f64) {
        let scale = 10_f64.powi(self.decimals as i32);
        let rounded = (value * scale).round() / scale;
        // Adding 0.0 turns -0.0 into 0.0.
        *self.value = rounded.clamp(*self.range.start(), *self.range.end()) + 0.0;
    }

    fn nudge(&mut self, steps: f64) {
        // Always move by at least the smallest displayed amount.
        let smallest = 10_f64.powi(-(self.decimals as i32));
        let delta = (steps * self.step).abs().max(smallest).copysign(steps);
        self.set(*self.value + delta);
    }

    fn span(&self) -> f64 {
        self.range.end() - self.range.start()
    }

    fn fraction(&self, value: f64) -> f32 {
        ((value - self.range.start()) / self.span()).clamp(0.0, 1.0) as f32
    }

    fn format(&self) -> String {
        let d = self.decimals;
        if *self.range.start() < 0.0 && *self.value > 0.0 {
            format!("{:+.d$}", self.value)
        } else {
            format!("{:.d$}", self.value)
        }
    }

    fn header(&mut self, ui: &mut Ui, rect: Rect, id: Id) {
        let field = Rect::from_min_max(pos2(rect.right() - FIELD_WIDTH, rect.top()), rect.max);

        let painter = ui.painter();
        let font = FontId::proportional(14.0);
        let left = rect.left_center();
        let mut text = painter.text(left, Align2::LEFT_CENTER, self.label, font, theme::text());
        if !self.unit.is_empty() {
            let pos = pos2(text.right() + 6.0, left.y);
            let font = FontId::proportional(11.0);
            text = text.union(painter.text(
                pos,
                Align2::LEFT_CENTER,
                self.unit,
                font,
                theme::text_dim(),
            ));
        }

        let label = ui
            .interact(text, id.with("label"), Sense::click())
            .on_hover_text("Double-click to reset");
        if label.double_clicked() {
            self.set(self.default);
        }

        if *self.value != self.default {
            let center = pos2(field.left() - 16.0, rect.center().y);
            let icon = Rect::from_center_size(center, vec2(22.0, 22.0));
            let reset = ui
                .interact(icon, id.with("reset"), Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text("Reset");
            let name = format!("Reset {}", self.label);
            reset.widget_info(|| {
                WidgetInfo::labeled(eframe::egui::WidgetType::Button, true, name.as_str())
            });
            let color = if reset.hovered() || reset.has_focus() {
                theme::accent()
            } else {
                theme::text_dim()
            };
            let font = FontId::proportional(15.0);
            ui.painter()
                .text(center, Align2::CENTER_CENTER, "⟲", font, color);
            if reset.clicked() {
                self.set(self.default);
            }
        }

        self.value_field(ui, field, id.with("field"));
    }

    fn value_field(&mut self, ui: &mut Ui, rect: Rect, id: Id) {
        let buffer_id = id.with("buffer");
        let editing = ui.memory(|m| m.has_focus(id));
        let mut buffer = if editing {
            ui.data(|d| d.get_temp(buffer_id))
        } else {
            None
        }
        .unwrap_or_else(|| self.format());

        if editing {
            let steps = take_steps(ui, &[(Key::ArrowUp, 1.0), (Key::ArrowDown, -1.0)]);
            if steps != 0.0 {
                if let Some(typed) = parse(&buffer) {
                    self.set(typed);
                }
                self.nudge(steps);
                buffer = self.format();
            }
        }

        let hovered = ui.rect_contains_pointer(rect);
        let border = if editing {
            theme::accent()
        } else if hovered {
            theme::text_dim()
        } else {
            theme::outline()
        };
        let stroke = Stroke::new(1.0_f32, border);
        ui.painter()
            .rect(rect, 5.0, theme::field(), stroke, StrokeKind::Inside);

        let edit = TextEdit::singleline(&mut buffer)
            .id(id)
            .frame(false)
            .font(FontId::proportional(13.0))
            .margin(Margin::symmetric(8, 0))
            .horizontal_align(eframe::egui::Align::RIGHT)
            .vertical_align(eframe::egui::Align::Center)
            .desired_width(rect.width());
        // A child ui, because `put` would move the parent's layout cursor back up.
        let response = ui
            .new_child(UiBuilder::new().max_rect(rect))
            .put(rect, edit);

        if response.gained_focus() || response.double_clicked() {
            // Select everything, so typing replaces the old number.
            let mut state = TextEdit::load_state(ui.ctx(), id).unwrap_or_default();
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(buffer.chars().count()));
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), id);
        }
        if response.lost_focus() {
            let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
            if let (false, Some(typed)) = (cancelled, parse(&buffer)) {
                self.set(typed);
            }
            ui.data_mut(|d| d.remove::<String>(buffer_id));
        } else if response.has_focus() {
            ui.data_mut(|d| d.insert_temp(buffer_id, buffer));
        }
    }

    fn track(&mut self, ui: &mut Ui, rect: Rect, id: Id) -> Response {
        let mut response = ui
            .interact(rect, id, Sense::click_and_drag())
            .on_hover_cursor(CursorIcon::ResizeHorizontal);
        let before = *self.value;

        // Inset, so the thumb stays inside at both ends.
        let left = rect.left() + THUMB_RADIUS + 1.0;
        let width = (rect.width() - 2.0 * (THUMB_RADIUS + 1.0)).max(1.0);
        let x_of = |fraction: f32| left + fraction * width;

        let held = response.is_pointer_button_down_on();
        if held {
            // The unrounded, unclamped position is kept between frames, so slow
            // drags are not lost and the thumb stays under the pointer.
            let raw_id = id.with("raw");
            let (pressed, delta, fine) = ui.input(|i| {
                (
                    i.pointer.primary_pressed(),
                    i.pointer.delta().x,
                    i.modifiers.shift,
                )
            });
            let mut raw = ui.data(|d| d.get_temp(raw_id)).unwrap_or(*self.value);
            if pressed {
                response.request_focus();
                raw = *self.value;
                if let Some(pointer) = response.interact_pointer_pos() {
                    let on_thumb =
                        (pointer.x - x_of(self.fraction(raw))).abs() <= THUMB_RADIUS + 2.0;
                    if !on_thumb {
                        let fraction = f64::from((pointer.x - left) / width);
                        raw = self.range.start() + fraction * self.span();
                        self.set(raw);
                    }
                }
            } else if delta != 0.0 {
                let speed = if fine { FINE } else { 1.0 };
                raw += f64::from(delta / width) * self.span() * speed;
                self.set(raw);
            }
            ui.data_mut(|d| d.insert_temp(raw_id, raw));
        }
        if response.double_clicked() {
            self.set(self.default);
        }

        if response.has_focus() {
            let filter = EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            };
            ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
            let steps = take_steps(
                ui,
                &[
                    (Key::ArrowRight, 1.0),
                    (Key::ArrowUp, 1.0),
                    (Key::ArrowLeft, -1.0),
                    (Key::ArrowDown, -1.0),
                ],
            );
            if steps != 0.0 {
                self.nudge(steps);
            }
        }

        if *self.value != before {
            response.mark_changed();
        }
        response.widget_info(|| WidgetInfo::slider(ui.is_enabled(), *self.value, self.label));

        // Follow the pointer directly, but glide on reset and typed values.
        let glide = if held { 0.0 } else { 0.12 };
        let target = self.fraction(*self.value);
        let shown = ui
            .ctx()
            .animate_value_with_time(id.with("position"), target, glide);
        let hot = response.hovered() || held || response.has_focus();
        let glow = ui.ctx().animate_bool(id.with("glow"), hot);

        let y = rect.center().y;
        let (thumb_x, origin_x) = (x_of(shown), x_of(self.fraction(self.origin)));
        let default_x = x_of(self.fraction(self.default));
        let bar =
            |a: f32, b: f32| Rect::from_min_max(pos2(a.min(b), y - 1.5), pos2(a.max(b), y + 1.5));
        let painter = ui.painter();
        if let Some(colors) = &self.colors {
            const HALF: f32 = 2.0;
            let mut mesh = Mesh::default();
            let last = colors.len() - 1;
            // Round ends, like those of the other tracks.
            let (start, end) = (x_of(0.0) + HALF, x_of(1.0) - HALF);
            painter.circle_filled(pos2(start, y), HALF, colors[0]);
            painter.circle_filled(pos2(end, y), HALF, colors[last]);
            for (i, color) in colors.iter().enumerate() {
                let x = x_of(i as f32 / last as f32).clamp(start, end);
                mesh.colored_vertex(pos2(x, y - HALF), *color);
                mesh.colored_vertex(pos2(x, y + HALF), *color);
            }
            for i in (0..last as u32).map(|i| 2 * i) {
                mesh.add_triangle(i, i + 1, i + 2);
                mesh.add_triangle(i + 1, i + 2, i + 3);
            }
            painter.add(mesh);
        } else {
            painter.rect_filled(bar(x_of(0.0), x_of(1.0)), 1.5, theme::track());
        }
        let tick = Rect::from_center_size(pos2(default_x, y), vec2(2.0, 9.0));
        painter.rect_filled(tick, 1.0, theme::track());
        if self.colors.is_none() {
            painter.rect_filled(bar(origin_x, thumb_x), 1.5, theme::accent());
        }

        let thumb: Pos2 = pos2(thumb_x, y);
        let halo = theme::accent().gamma_multiply(0.25 * glow);
        painter.circle_filled(thumb, THUMB_RADIUS + 4.0 * glow, halo);
        painter.circle(
            thumb,
            THUMB_RADIUS,
            theme::thumb(),
            Stroke::new(2.0_f32, theme::panel().lerp_to_gamma(theme::accent(), glow)),
        );
        response
    }
}

impl Widget for SettingSlider<'_> {
    fn ui(mut self, ui: &mut Ui) -> Response {
        let before = *self.value;
        let size = vec2(
            ui.available_width().max(160.0),
            HEADER_HEIGHT + TRACK_HEIGHT,
        );
        let (id, rect) = ui.allocate_space(size);
        let (header, track) = rect.split_top_bottom_at_y(rect.top() + HEADER_HEIGHT);
        self.header(ui, header, id);
        let mut response = self.track(ui, track, id.with("track"));
        if *self.value != before {
            response.mark_changed();
        }
        response
    }
}

/// Consumes arrow key presses and returns the steps to move; Shift is finer.
pub fn take_steps(ui: &Ui, keys: &[(Key, f64)]) -> f64 {
    ui.input_mut(|i| {
        keys.iter()
            .map(|&(key, direction)| {
                let fine = i.count_and_consume_key(Modifiers::SHIFT, key) as f64;
                let normal = i.count_and_consume_key(Modifiers::NONE, key) as f64;
                direction * (normal + fine * FINE)
            })
            .sum()
    })
}

/// Parses user input; accepts a decimal comma as well as a point.
fn parse(text: &str) -> Option<f64> {
    let number: f64 = text.trim().replace(',', ".").parse().ok()?;
    number.is_finite().then_some(number)
}
