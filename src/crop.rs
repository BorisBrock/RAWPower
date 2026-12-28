//! The crop tool: a frame over the photo, which can also be rotated.
//!
//! The frame always stays upright while the photo turns below it. Positions are
//! in photo pixels, relative to the middle of the photo, unless noted otherwise.

use eframe::egui::{
    Align2, Button, Color32, CursorIcon, FontId, Frame, Margin, Pos2, Rect, Response, RichText,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::{slider::SettingSlider, theme};

pub const MAX_ANGLE: f64 = 45.0;
/// Names in the panel and in sidecar files, with width and height.
/// The first one stands for the shape of the photo.
pub const ASPECTS: [(&str, f32, f32); 6] = [
    ("Original", 0.0, 0.0),
    ("1:1", 1.0, 1.0),
    ("5:4", 5.0, 4.0),
    ("4:3", 4.0, 3.0),
    ("3:2", 3.0, 2.0),
    ("16:9", 16.0, 9.0),
];
/// Smallest side of the frame, as a part of the photo's longer side.
const MIN_SIZE: f32 = 0.02;
/// Space around the photo in points, for turning it.
const MARGIN: f32 = 44.0;
/// How close to a handle the pointer must be, in points.
const GRAB: f32 = 14.0;

/// The finished crop of a photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    /// From 0 to 1, relative to the size of the unrotated photo.
    pub rect: Rect,
    /// Clockwise rotation of the photo around its middle, in degrees.
    pub angle: f64,
    /// Index in `ASPECTS` if the shape is locked.
    pub aspect: Option<usize>,
}

impl Crop {
    /// Nothing is cut off.
    pub const WHOLE: Self = Self {
        rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        angle: 0.0,
        aspect: None,
    };

    /// Size of the cropped photo in pixels.
    pub fn size(&self, photo: Vec2) -> Vec2 {
        self.rect.size() * photo
    }

    /// The size in whole pixels, and the crop that covers exactly these. Without
    /// a rotation, they are pixels of the photo, which so stay sharp.
    pub fn to_pixels(self, photo: Vec2) -> (Self, [u32; 2]) {
        let size = self.size(photo);
        let rect = if self.angle == 0.0 {
            let size = size.round().max(Vec2::splat(1.0)).min(photo);
            let min = (self.rect.min.to_vec2() * photo).round();
            Rect::from_min_size(min.clamp(Vec2::ZERO, photo - size).to_pos2(), size)
        } else {
            // Rounded down, as the frame may touch the edges of the photo.
            let size = (size + Vec2::splat(0.01)).floor().max(Vec2::splat(1.0));
            Rect::from_center_size((self.rect.center().to_vec2() * photo).to_pos2(), size)
        };
        let position = |p: Pos2| (p.to_vec2() / photo).to_pos2();
        let crop = Self {
            rect: Rect::from_min_max(position(rect.min), position(rect.max)),
            ..self
        };
        (crop, [rect.width() as u32, rect.height() as u32])
    }

    /// Finds the place in the photo for a place in the crop, both from 0 to 1.
    pub fn to_photo(self, position: Vec2, photo: Vec2) -> Vec2 {
        let in_crop = self.rect.min.to_vec2() + position * self.rect.size();
        photo_uv((in_crop - Vec2::splat(0.5)) * photo, photo, self.angle)
    }

    /// The other way round.
    pub fn to_crop(self, place: Vec2, photo: Vec2) -> Vec2 {
        let position = rotate((place - Vec2::splat(0.5)) * photo, self.angle);
        (position / photo + Vec2::splat(0.5) - self.rect.min.to_vec2()) / self.rect.size()
    }
}

/// Converts a position on the rotated photo to its place in it, from 0 to 1.
fn photo_uv(position: Vec2, photo: Vec2, angle: f64) -> Vec2 {
    rotate(position, -angle) / photo + Vec2::splat(0.5)
}

/// Rotates clockwise, as y points down.
pub fn rotate(v: Vec2, degrees: f64) -> Vec2 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let (sin, cos) = (sin as f32, cos as f32);
    vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

/// Half the size of the box around a rotated rectangle.
fn extent(half: Vec2, angle: f64) -> Vec2 {
    let (sin, cos) = angle.to_radians().sin_cos();
    let (sin, cos) = (sin.abs() as f32, cos.abs() as f32);
    vec2(half.x * cos + half.y * sin, half.x * sin + half.y * cos)
}

fn fits(rect: Rect, photo: Vec2, angle: f64) -> bool {
    let center = rotate(rect.center().to_vec2(), -angle).abs();
    let needed = center + extent(rect.size() / 2.0, angle);
    needed.x <= photo.x / 2.0 + 0.01 && needed.y <= photo.y / 2.0 + 0.01
}

/// Moves a rectangle into the photo, if it is not too large.
fn move_inside(rect: Rect, photo: Vec2, angle: f64) -> Rect {
    let limit = (photo / 2.0 - extent(rect.size() / 2.0, angle)).max(Vec2::ZERO);
    let center = rotate(rect.center().to_vec2(), -angle).clamp(-limit, limit);
    Rect::from_center_size(rotate(center, angle).to_pos2(), rect.size())
}

/// Shrinks a rectangle around its middle until it is inside the photo.
fn shrink_inside(rect: Rect, photo: Vec2, angle: f64) -> Rect {
    let room = photo / 2.0 - rotate(rect.center().to_vec2(), -angle).abs();
    let needed = extent(rect.size() / 2.0, angle);
    let scale = (room.x / needed.x).min(room.y / needed.y).clamp(0.0, 1.0);
    Rect::from_center_size(rect.center(), rect.size() * scale)
}

/// Goes from one rectangle towards another, as far as the photo allows.
fn advance(from: Rect, to: Rect, photo: Vec2, angle: f64) -> Rect {
    if fits(to, photo, angle) {
        return to;
    }
    let at = |t: f32| Rect::from_min_max(from.min.lerp(to.min, t), from.max.lerp(to.max, t));
    let (mut good, mut bad) = (0.0, 1.0);
    for _ in 0..24 {
        let middle = (good + bad) / 2.0;
        if fits(at(middle), photo, angle) {
            good = middle;
        } else {
            bad = middle;
        }
    }
    at(good)
}

/// `handle` is the dragged corner or side: -1, 0 or 1 in each direction.
struct Resize {
    handle: Vec2,
    delta: Vec2,
    ratio: Option<f32>,
    from_center: bool,
}

fn resize(start: Rect, change: &Resize, photo: Vec2, angle: f64) -> Rect {
    let Resize { handle, delta, .. } = *change;
    let min = photo.max_elem() * MIN_SIZE;
    let factor = if change.from_center { 2.0 } else { 1.0 };
    let wanted = start.size() + handle * delta * factor;
    // The middle of the frame, when the opposite side stays in place.
    let with_size = |size: Vec2| {
        let shift = if change.from_center {
            Vec2::ZERO
        } else {
            handle * (size - start.size()) / 2.0
        };
        Rect::from_center_size(start.center() + shift, size)
    };
    let Some(ratio) = change.ratio else {
        // One direction after the other, to slide along the photo's edges.
        let width = vec2(wanted.x.max(min), start.height());
        let start = advance(start, with_size(width), photo, angle);
        let height = vec2(start.width(), wanted.y.max(min));
        let mut target = with_size(height);
        target.min.x = start.min.x;
        target.max.x = start.max.x;
        return advance(start, target, photo, angle);
    };
    let width = match (handle.x != 0.0, handle.y != 0.0) {
        (true, false) => wanted.x,
        (false, true) => wanted.y * ratio,
        _ => (wanted.x + wanted.y * ratio) / 2.0,
    };
    let width = width.max(min * ratio.max(1.0));
    advance(start, with_size(vec2(width, width / ratio)), photo, angle)
}

#[derive(Clone, Copy)]
enum Grab {
    Resize(Vec2),
    Move,
    Rotate,
    Level,
}

struct Drag {
    grab: Grab,
    from: Pos2,
    start: Rect,
    /// For rotating: the exact angle, and the pointer's last direction.
    angle: f64,
    direction: f32,
}

/// What the user decided.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Done,
    Cancel,
}

/// The state while cropping.
pub struct CropTool {
    photo: Vec2,
    rect: Rect,
    angle: f64,
    aspect: Option<usize>,
    /// Width divided by height, if locked.
    ratio: Option<f32>,
    /// The frame as last drawn by the user: its middle on the photo, and size.
    /// Rotating and changing the shape start from it, and so never add up.
    drawn: (Vec2, Vec2),
    drag: Option<Drag>,
    /// The next drag draws a line that becomes level.
    leveling: bool,
}

impl CropTool {
    /// `photo` is the size of the upright photo in pixels.
    pub fn new(photo: Vec2, crop: Option<Crop>) -> Self {
        let mut tool = Self {
            photo,
            rect: Rect::from_center_size(Pos2::ZERO, photo),
            angle: 0.0,
            aspect: None,
            ratio: None,
            drawn: (Vec2::ZERO, photo),
            drag: None,
            leveling: false,
        };
        if let Some(crop) = crop {
            let position = |p: Pos2| ((p.to_vec2() - Vec2::splat(0.5)) * photo).to_pos2();
            tool.rect = Rect::from_min_max(position(crop.rect.min), position(crop.rect.max));
            tool.angle = crop.angle;
            tool.aspect = crop.aspect;
            tool.ratio = crop.aspect.map(|_| tool.rect.aspect_ratio());
            tool.remember();
        }
        tool
    }

    /// The result; `None` if nothing is cropped.
    pub fn crop(&self) -> Option<Crop> {
        let position = |p: Pos2| (p.to_vec2() / self.photo + Vec2::splat(0.5)).to_pos2();
        let mut rect = Rect::from_min_max(position(self.rect.min), position(self.rect.max));
        // Remove tiny calculation errors.
        for value in [
            &mut rect.min.x,
            &mut rect.min.y,
            &mut rect.max.x,
            &mut rect.max.y,
        ] {
            *value = (*value * 1e5).round() / 1e5;
        }
        let whole = rect == Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        (!whole || self.angle != 0.0).then_some(Crop {
            rect,
            angle: self.angle,
            aspect: self.aspect,
        })
    }

    fn remember(&mut self) {
        let center = rotate(self.rect.center().to_vec2(), -self.angle);
        self.drawn = (center, self.rect.size());
    }

    /// Applies a new angle or shape to the frame as the user drew it.
    fn refit(&mut self) {
        let (center, mut size) = self.drawn;
        if let Some(ratio) = self.ratio {
            // Same area in the new shape.
            let width = (size.x * size.y * ratio).sqrt();
            size = vec2(width, width / ratio);
        }
        let center = rotate(center, self.angle).to_pos2();
        let rect = Rect::from_center_size(center, size);
        self.rect = shrink_inside(rect, self.photo, self.angle);
    }

    fn set_angle(&mut self, angle: f64) {
        self.angle = (angle.clamp(-MAX_ANGLE, MAX_ANGLE) * 100.0).round() / 100.0;
        self.refit();
    }

    fn set_aspect(&mut self, aspect: Option<usize>) {
        self.aspect = aspect;
        self.ratio = aspect.map(|index| {
            let (_, width, height) = ASPECTS[index];
            if width == 0.0 {
                return self.photo.x / self.photo.y;
            }
            // Keep portrait frames portrait.
            if self.rect.width() < self.rect.height() {
                height / width
            } else {
                width / height
            }
        });
        if self.ratio.is_some() {
            self.refit();
        } else {
            self.remember();
        }
    }

    /// Switches between landscape and portrait.
    pub fn swap(&mut self) {
        let ratio = 1.0 / self.rect.aspect_ratio();
        self.ratio = Some(ratio);
        self.refit();
        if self.aspect.is_none() {
            self.ratio = None;
            self.remember();
        }
    }

    pub fn is_unchanged(&self) -> bool {
        self.crop().is_none() && self.aspect.is_none()
    }

    fn reset(&mut self) {
        *self = Self::new(self.photo, None);
    }

    /// Straightens the photo along a line, which was meant to be level or upright.
    fn level(&mut self, line: Vec2) {
        let mut slope = f64::from(line.angle().to_degrees());
        slope -= (slope / 90.0).round() * 90.0;
        self.set_angle(self.angle - slope);
    }

    fn scale(&self, area: Rect) -> f32 {
        let space = (area.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(1.0));
        let size = extent(self.photo, self.angle);
        (space.x / size.x).min(space.y / size.y)
    }

    /// The frame in screen coordinates.
    pub fn frame(&self, area: Rect) -> Rect {
        let scale = self.scale(area);
        let position = |p: Pos2| area.center() + p.to_vec2() * scale;
        Rect::from_min_max(position(self.rect.min), position(self.rect.max))
    }

    /// The place in the photo (from 0 to 1) of a point on the screen.
    pub fn to_photo(&self, position: Pos2, area: Rect) -> Vec2 {
        let position = (position - area.center()) / self.scale(area);
        photo_uv(position, self.photo, self.angle)
    }

    fn grab_at(&self, pointer: Pos2, area: Rect) -> Grab {
        let frame = self.frame(area);
        // On small frames, leave some room in the middle for moving.
        let reach = |length: f32| GRAB.min(length / 4.0);
        let side = |value: f32, min: f32, max: f32| {
            let inside = reach(max - min);
            if (min - GRAB..=min + inside).contains(&value) {
                -1.0
            } else if (max - inside..=max + GRAB).contains(&value) {
                1.0
            } else {
                0.0
            }
        };
        if !frame.expand(GRAB).contains(pointer) {
            return Grab::Rotate;
        }
        let handle = vec2(
            side(pointer.x, frame.left(), frame.right()),
            side(pointer.y, frame.top(), frame.bottom()),
        );
        if handle == Vec2::ZERO {
            Grab::Move
        } else {
            Grab::Resize(handle)
        }
    }

    /// Handles the mouse over the photo.
    pub fn interact(&mut self, ui: &Ui, response: &Response, area: Rect) -> Option<Action> {
        let (modifiers, origin) = ui.input(|i| (i.modifiers, i.pointer.press_origin()));
        let leveling = self.leveling || modifiers.command;
        let grab_at = |tool: &Self, pointer| {
            if leveling {
                Grab::Level
            } else {
                tool.grab_at(pointer, area)
            }
        };
        let center = self.frame(area).center();

        if response.drag_started()
            && let Some(from) = origin
        {
            self.drag = Some(Drag {
                grab: grab_at(self, from),
                from,
                start: self.rect,
                angle: self.angle,
                direction: (from - center).angle(),
            });
        }
        if let Some(mut drag) = self.drag.take() {
            let pointer = response.interact_pointer_pos().unwrap_or(drag.from);
            let delta = (pointer - drag.from) / self.scale(area);
            match drag.grab {
                Grab::Resize(handle) => {
                    let current = drag.start.aspect_ratio();
                    let change = Resize {
                        handle,
                        delta,
                        ratio: self.ratio.or(modifiers.shift.then_some(current)),
                        from_center: modifiers.alt,
                    };
                    self.rect = resize(drag.start, &change, self.photo, self.angle);
                    self.remember();
                }
                Grab::Move => {
                    let moved = drag.start.translate(delta);
                    self.rect = move_inside(moved, self.photo, self.angle);
                    self.remember();
                }
                Grab::Rotate => {
                    let direction = (pointer - center).angle();
                    let mut turn = f64::from((direction - drag.direction).to_degrees());
                    turn -= (turn / 360.0).round() * 360.0;
                    let speed = if modifiers.shift { 0.1 } else { 1.0 };
                    drag.angle = (drag.angle + turn * speed).clamp(-MAX_ANGLE, MAX_ANGLE);
                    drag.direction = direction;
                    self.set_angle(drag.angle);
                }
                Grab::Level => {
                    let line = pointer - drag.from;
                    if response.drag_stopped() {
                        self.leveling = false;
                        // Ignore accidental clicks.
                        if line.length() > 20.0 {
                            self.level(line);
                        }
                    }
                }
            }
            if !response.drag_stopped() && response.dragged() {
                self.drag = Some(drag);
            }
        }

        let grab = match (&self.drag, response.hover_pos()) {
            (Some(drag), _) => Some(drag.grab),
            (None, Some(pointer)) => Some(grab_at(self, pointer)),
            (None, None) => None,
        };
        if let Some(grab) = grab {
            ui.ctx().set_cursor_icon(match grab {
                Grab::Resize(handle) if handle.x == 0.0 => CursorIcon::ResizeVertical,
                Grab::Resize(handle) if handle.y == 0.0 => CursorIcon::ResizeHorizontal,
                Grab::Resize(handle) if handle.x == handle.y => CursorIcon::ResizeNwSe,
                Grab::Resize(_) => CursorIcon::ResizeNeSw,
                Grab::Move => CursorIcon::Move,
                Grab::Rotate => CursorIcon::Alias,
                Grab::Level => CursorIcon::Crosshair,
            });
        }
        let inside = response
            .hover_pos()
            .is_some_and(|pointer| self.frame(area).contains(pointer));
        (response.double_clicked() && inside).then_some(Action::Done)
    }

    /// Draws the frame over the photo.
    pub fn paint(&self, ui: &Ui, area: Rect) {
        let painter = ui.painter().with_clip_rect(area);
        let frame = self.frame(area);
        let shade = Color32::from_black_alpha(165);
        for outside in [
            area.with_max_y(frame.top()),
            area.with_min_y(frame.bottom()),
            Rect::from_x_y_ranges(area.left()..=frame.left(), frame.y_range()),
            Rect::from_x_y_ranges(frame.right()..=area.right(), frame.y_range()),
        ] {
            painter.rect_filled(outside, 0.0, shade);
        }

        // Thirds for composing, and a finer grid for judging straight lines.
        let grab = self.drag.as_ref().map(|drag| drag.grab);
        let (cells, alpha) = match grab {
            Some(Grab::Rotate) => (9, 90),
            Some(_) => (3, 130),
            None => (3, 60),
        };
        let line = Stroke::new(1.0_f32, Color32::from_white_alpha(alpha));
        for i in 1..cells {
            let at = i as f32 / cells as f32;
            let position = frame.lerp_inside(Vec2::splat(at));
            painter.vline(position.x, frame.y_range(), line);
            painter.hline(frame.x_range(), position.y, line);
        }

        let white = Color32::from_gray(240);
        painter.rect_stroke(frame, 0.0, Stroke::new(1.0_f32, white), StrokeKind::Middle);
        let thick = Stroke::new(3.0_f32, white);
        let length = 18.0_f32.min(frame.size().min_elem() / 3.0);
        for x in [-1.0, 0.0, 1.0] {
            for y in [-1.0, 0.0, 1.0] {
                let at = frame.center() + vec2(x, y) * (frame.size() / 2.0 + Vec2::splat(1.5));
                match (x != 0.0, y != 0.0) {
                    (true, true) => {
                        painter.line_segment(
                            [at + vec2(x * 1.5, 0.0), at - vec2(x * length, 0.0)],
                            thick,
                        );
                        painter.line_segment(
                            [at + vec2(0.0, y * 1.5), at - vec2(0.0, y * length)],
                            thick,
                        );
                    }
                    (true, false) => {
                        let half = vec2(0.0, length / 2.0);
                        painter.line_segment([at - half, at + half], thick);
                    }
                    (false, true) => {
                        let half = vec2(length / 2.0, 0.0);
                        painter.line_segment([at - half, at + half], thick);
                    }
                    (false, false) => {}
                }
            }
        }

        let text = match (grab, &self.drag) {
            (Some(Grab::Resize(_)), _) => self.size_text(),
            (Some(Grab::Rotate), _) => format!("{:+.1}°", self.angle),
            (Some(Grab::Level), Some(drag)) => {
                if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
                    let stroke = Stroke::new(2.0_f32, theme::accent());
                    painter.line_segment([drag.from, pointer], stroke);
                    painter.circle_filled(drag.from, 4.0, theme::accent());
                    painter.circle_filled(pointer, 4.0, theme::accent());
                }
                return;
            }
            _ => return,
        };
        let font = FontId::proportional(13.0);
        let galley = painter.layout_no_wrap(text, font, theme::text());
        let rect = Align2::CENTER_CENTER.anchor_size(frame.center(), galley.size());
        painter.rect_filled(rect.expand2(vec2(10.0, 5.0)), 6.0, theme::panel());
        painter.galley(rect.min, galley, theme::text());
    }

    fn size_text(&self) -> String {
        let size = self.rect.size().round();
        format!("{} × {} px", size.x, size.y)
    }

    /// The panel that replaces the other tools while cropping.
    pub fn ui(&mut self, ui: &mut Ui) -> Option<Action> {
        ui.spacing_mut().item_spacing.y = 10.0;
        let mut action = None;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Crop").size(16.0));
            ui.label(RichText::new(self.size_text()).color(theme::text_dim()));
        });
        Frame::new()
            .fill(theme::panel())
            .stroke(Stroke::new(1.0_f32, theme::outline()))
            .corner_radius(10)
            .inner_margin(Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("Aspect ratio").color(theme::text_dim()));
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                    let mut chosen = None;
                    let free = Button::new("Free").selected(self.aspect.is_none());
                    if ui.add(free).clicked() {
                        chosen = Some(None);
                    }
                    for (index, (name, ..)) in ASPECTS.iter().enumerate() {
                        let button = Button::new(*name).selected(self.aspect == Some(index));
                        if ui.add(button).clicked() {
                            chosen = Some(Some(index));
                        }
                    }
                    if let Some(aspect) = chosen {
                        self.set_aspect(aspect);
                    }
                });
                if ui
                    .button("Swap landscape / portrait")
                    .on_hover_text("X")
                    .clicked()
                {
                    self.swap();
                }
                ui.add_space(4.0);
                let mut angle = self.angle;
                let limits = -MAX_ANGLE..=MAX_ANGLE;
                ui.add(
                    SettingSlider::new(&mut angle, limits, "Straighten")
                        .unit("°")
                        .step(0.1)
                        .decimals(2),
                );
                if angle != self.angle {
                    self.set_angle(angle);
                }
                let level = Button::new("Draw a level line").selected(self.leveling);
                if ui
                    .add(level)
                    .on_hover_text("Then drag along the horizon or an upright edge (Ctrl+drag)")
                    .clicked()
                {
                    self.leveling = !self.leveling;
                }
            });

        ui.horizontal(|ui| {
            let width = (ui.available_width() - 2.0 * ui.spacing().item_spacing.x) / 3.0;
            let size = vec2(width, 30.0);
            let reset = Button::new("Reset").min_size(size);
            if ui.add_enabled(!self.is_unchanged(), reset).clicked() {
                self.reset();
            }
            let cancel = Button::new("Cancel").min_size(size);
            if ui.add(cancel).on_hover_text("Esc").clicked() {
                action = Some(Action::Cancel);
            }
            let done = RichText::new("Done").color(theme::on_accent());
            let done = Button::new(done).fill(theme::accent()).min_size(size);
            if ui.add(done).on_hover_text("Enter").clicked() {
                action = Some(Action::Done);
            }
        });
        let hint = "Drag the frame to resize or move it, and drag outside of it to rotate.\n\
                    Shift keeps the shape. Alt resizes from the middle.";
        ui.label(RichText::new(hint).size(11.0).color(theme::text_dim()));
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: Vec2 = vec2(6000.0, 4000.0);

    fn close(a: f32, b: f32) -> bool {
        (a - b).abs() < 1.0
    }

    fn drag(rect: Rect, handle: Vec2, delta: Vec2, ratio: Option<f32>) -> Rect {
        let change = Resize {
            handle,
            delta,
            ratio,
            from_center: false,
        };
        resize(rect, &change, PHOTO, 0.0)
    }

    #[test]
    fn resizing_keeps_the_opposite_corner_and_stays_inside() {
        let start = Rect::from_center_size(Pos2::ZERO, vec2(2000.0, 1000.0));
        let rect = drag(start, vec2(1.0, 1.0), vec2(300.0, 200.0), None);
        assert_eq!(rect.min, start.min);
        assert!(close(rect.width(), 2300.0) && close(rect.height(), 1200.0));
        // Beyond the right edge, but the height still follows the pointer.
        let rect = drag(start, vec2(1.0, 1.0), vec2(9000.0, 200.0), None);
        assert!(close(rect.right(), 3000.0) && close(rect.height(), 1200.0));
        // Never inside out.
        let rect = drag(start, vec2(1.0, 1.0), vec2(-9000.0, -9000.0), None);
        assert!(close(rect.width(), 120.0) && close(rect.height(), 120.0));
        assert_eq!(rect.min, start.min);
    }

    #[test]
    fn locked_ratio_is_kept_by_all_handles() {
        let start = Rect::from_center_size(pos2(500.0, 300.0), vec2(1500.0, 1000.0));
        for handle in [
            vec2(1.0, 1.0),
            vec2(-1.0, 1.0),
            vec2(1.0, 0.0),
            vec2(0.0, -1.0),
        ] {
            for delta in [
                vec2(400.0, 100.0),
                vec2(-300.0, -200.0),
                vec2(9000.0, 9000.0),
            ] {
                let rect = drag(start, handle, delta, Some(1.5));
                assert!((rect.aspect_ratio() - 1.5).abs() < 0.01, "{rect:?}");
                assert!(fits(rect, PHOTO, 0.0));
            }
        }
    }

    #[test]
    fn frame_never_leaves_the_rotated_photo() {
        for angle in [-45.0, -10.0, 0.0, 3.0, 45.0] {
            let mut tool = CropTool::new(PHOTO, None);
            tool.set_angle(angle);
            assert!(fits(tool.rect, PHOTO, angle), "{angle}");
            assert!((tool.rect.aspect_ratio() - 1.5).abs() < 0.01);
            let far = tool.rect.translate(vec2(5000.0, -3000.0));
            assert!(fits(move_inside(far, PHOTO, angle), PHOTO, angle));
        }
    }

    #[test]
    fn rotating_and_trying_shapes_does_not_shrink_the_frame() {
        let mut tool = CropTool::new(PHOTO, None);
        tool.set_angle(20.0);
        assert!(tool.rect.width() < 5000.0);
        tool.set_angle(0.0);
        assert!(close(tool.rect.width(), 6000.0));
        for aspect in 0..ASPECTS.len() {
            tool.set_aspect(Some(aspect));
        }
        tool.set_aspect(Some(1));
        assert!(close(tool.rect.width(), 4000.0) && close(tool.rect.height(), 4000.0));
        tool.set_aspect(Some(0));
        assert!(close(tool.rect.width(), 6000.0));
        assert_eq!(tool.crop(), None);
    }

    #[test]
    fn swapping_turns_the_frame() {
        let mut tool = CropTool::new(PHOTO, None);
        tool.set_aspect(Some(4));
        tool.swap();
        assert!((tool.rect.aspect_ratio() - 2.0 / 3.0).abs() < 0.01);
        assert!(close(tool.rect.height(), 4000.0));
        tool.swap();
        assert!(close(tool.rect.width(), 6000.0));
    }

    #[test]
    fn drawn_line_becomes_level_or_upright() {
        for (line, angle) in [
            (vec2(1000.0, 100.0), -5.71),
            (vec2(-1000.0, -100.0), -5.71),
            (vec2(100.0, -1000.0), -5.71),
            (vec2(1000.0, -100.0), 5.71),
        ] {
            let mut tool = CropTool::new(PHOTO, None);
            tool.level(line);
            assert!((tool.angle - angle).abs() < 0.01, "{line:?} {}", tool.angle);
        }
    }

    #[test]
    fn finished_crop_can_be_edited_again() {
        let mut tool = CropTool::new(PHOTO, None);
        tool.set_aspect(Some(3));
        tool.set_angle(-7.5);
        let crop = tool.crop().unwrap();
        let again = CropTool::new(PHOTO, Some(crop));
        assert_eq!(again.crop(), Some(crop));
        // Its middle is the middle of the photo.
        let middle = crop.to_photo(vec2(0.5, 0.5), PHOTO);
        assert!((middle - vec2(0.5, 0.5)).length() < 1e-3);
    }
}
