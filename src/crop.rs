//! The crop tool: a frame over the photo, which can also be rotated, and whose perspective can
//! be corrected.
//!
//! The frame always stays upright while the photo turns below it. Positions are
//! in photo pixels, relative to the middle of the photo, unless noted otherwise. Those of the
//! frame are on the corrected photo, whose middle has the same size as before.

use eframe::egui::{
    Align2, Button, Color32, CursorIcon, FontId, Frame, Margin, Pos2, Rect, Response, RichText,
    Stroke, StrokeKind, Ui, Vec2, pos2, vec2,
};

use crate::{
    perspective::{
        Bounds, FOCALS, Guide, Line, MAX_ASPECT, MAX_GUIDES, MAX_TILT, Perspective, View, Warp,
        rounded, solve,
    },
    slider::SettingSlider,
    theme,
};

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
/// Shorter lines are accidental clicks, in points.
const SHORTEST_LINE: f32 = 20.0;
/// Size of the magnifier in points, and how much larger it shows the photo.
const LOUPE: f32 = 150.0;
const LOUPE_ZOOM: f32 = 4.0;
/// The diagonal of 35 mm film in millimetres.
const FILM: f64 = 43.27;

/// The finished crop of a photo.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crop {
    /// From 0 to 1, relative to the size of the unrotated photo.
    pub rect: Rect,
    /// Clockwise rotation of the photo around its middle, in degrees.
    pub angle: f64,
    /// Index in `ASPECTS` if the shape is locked.
    pub aspect: Option<usize>,
    pub perspective: Perspective,
}

impl Crop {
    /// Nothing is cut off.
    pub const WHOLE: Self = Self {
        rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        angle: 0.0,
        aspect: None,
        perspective: Perspective::NONE,
    };

    /// The crop closest to this one that shows nothing outside of the photo. `rect` is the one
    /// after the rotation; without it, as much as possible is kept.
    pub fn fitted(
        photo: Vec2,
        rect: Option<Rect>,
        angle: f64,
        aspect: Option<usize>,
        perspective: Perspective,
    ) -> Option<Self> {
        let mut tool = CropTool::new(photo, None);
        tool.perspective = perspective;
        tool.set_angle(angle);
        if let Some(rect) = rect {
            let position = |p: Pos2| ((p.to_vec2() - Vec2::splat(0.5)) * photo).to_pos2();
            tool.rect = Rect::from_min_max(position(rect.min), position(rect.max));
            tool.remember();
        }
        if aspect.is_some() {
            tool.set_aspect(aspect);
        }
        tool.refit();
        tool.crop()
    }

    /// Size of the cropped photo in pixels.
    pub fn size(&self, photo: Vec2) -> Vec2 {
        self.rect.size() * photo * self.density(photo)
    }

    /// Shape, size and rotation for the panel, such as "3:2  ·  6000 × 4000 px  ·  +1.50°".
    pub fn summary(&self, photo: Vec2) -> String {
        let size = self.size(photo).round();
        let shape = match self.aspect.map(|index| ASPECTS[index]) {
            Some((_, width, height)) if width > height && size.x < size.y => {
                format!("{height}:{width}")
            }
            Some((name, ..)) => name.to_owned(),
            None if self.rect == Self::WHOLE.rect => ASPECTS[0].0.to_owned(),
            None => "Free".to_owned(),
        };
        let mut text = format!("{shape}  ·  {} × {} px", size.x, size.y);
        if self.angle != 0.0 {
            text += &format!("  ·  {:+.2}°", self.angle);
        }
        text
    }

    /// Correcting the perspective enlarges parts of the photo. There is nothing to gain from
    /// more pixels than the photo has, so then there is less than one for each in the middle.
    fn density(&self, photo: Vec2) -> f32 {
        if self.perspective.is_flat() {
            return 1.0;
        }
        (photo.max_elem() / (self.rect.size() * photo).max_elem()).min(1.0)
    }

    fn warp(&self, photo: Vec2) -> Warp {
        Warp::new(photo, self.angle, &self.perspective)
    }

    /// The size in whole pixels, and the crop that covers exactly these. Without
    /// a rotation, they are pixels of the photo, which so stay sharp.
    pub fn to_pixels(self, photo: Vec2) -> (Self, [u32; 2]) {
        let size = self.size(photo);
        let is_flat = self.perspective.is_flat();
        let mut pixels = None;
        let rect = if self.angle == 0.0 && is_flat {
            let size = size.round().max(Vec2::splat(1.0)).min(photo);
            let min = (self.rect.min.to_vec2() * photo).round();
            Rect::from_min_size(min.clamp(Vec2::ZERO, photo - size).to_pos2(), size)
        } else {
            // Rounded down, as the frame may touch the edges of the photo.
            let size = (size + Vec2::splat(0.01)).floor().max(Vec2::splat(1.0));
            pixels = Some(size);
            let center = (self.rect.center().to_vec2() * photo).to_pos2();
            Rect::from_center_size(center, size / self.density(photo))
        };
        let position = |p: Pos2| (p.to_vec2() / photo).to_pos2();
        let crop = Self {
            rect: Rect::from_min_max(position(rect.min), position(rect.max)),
            ..self
        };
        let size = pixels.unwrap_or(rect.size());
        (crop, [size.x as u32, size.y as u32])
    }

    /// Finds the place in the photo for a place in the crop, both from 0 to 1.
    pub fn to_photo(self, position: Vec2, photo: Vec2) -> Vec2 {
        let in_crop = self.rect.min.to_vec2() + position * self.rect.size();
        let position = (in_crop - Vec2::splat(0.5)) * photo;
        if self.perspective.is_flat() {
            return photo_uv(position, photo, self.angle);
        }
        let place = self.warp(photo).to_photo(exact(position));
        vec2(place[0] as f32, place[1] as f32) / photo + Vec2::splat(0.5)
    }

    /// The same in the form of `gpu::Corners`.
    pub fn to_shader(self, position: Vec2, photo: Vec2) -> [f32; 3] {
        let in_crop = self.rect.min.to_vec2() + position * self.rect.size();
        let position = (in_crop - Vec2::splat(0.5)) * photo;
        shader_place(position, photo, self.angle, &self.perspective)
    }

    /// The other way round.
    pub fn to_crop(self, place: Vec2, photo: Vec2) -> Vec2 {
        let place = (place - Vec2::splat(0.5)) * photo;
        let position = if self.perspective.is_flat() {
            rotate(place, self.angle)
        } else {
            let [x, y] = self.warp(photo).to_frame(exact(place));
            vec2(x as f32, y as f32)
        };
        (position / photo + Vec2::splat(0.5) - self.rect.min.to_vec2()) / self.rect.size()
    }
}

fn exact(v: Vec2) -> [f64; 2] {
    [v.x, v.y].map(f64::from)
}

/// The place in the photo in the form of `gpu::Corners`, for a position on the corrected one.
fn shader_place(position: Vec2, photo: Vec2, angle: f64, perspective: &Perspective) -> [f32; 3] {
    if perspective.is_flat() {
        let place = photo_uv(position, photo, angle);
        return [place.x, place.y, 1.0];
    }
    let warp = Warp::new(photo, angle, perspective);
    let [x, y, depth] = warp.to_photo_with_depth(exact(position));
    let [width, height] = exact(photo);
    [x / width + 0.5 * depth, y / height + 0.5 * depth, depth].map(|v| v as f32)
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

/// Goes from one rectangle towards another, as far as the photo allows.
fn advance(from: Rect, to: Rect, bounds: &Bounds) -> Rect {
    if bounds.fits(to) {
        return to;
    }
    let at = |t: f32| Rect::from_min_max(from.min.lerp(to.min, t), from.max.lerp(to.max, t));
    let (mut good, mut bad) = (0.0, 1.0);
    for _ in 0..24 {
        let middle = (good + bad) / 2.0;
        if bounds.fits(at(middle)) {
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

fn resize(start: Rect, change: &Resize, photo: Vec2, bounds: &Bounds) -> Rect {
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
        let start = advance(start, with_size(width), bounds);
        let height = vec2(start.width(), wanted.y.max(min));
        let mut target = with_size(height);
        target.min.x = start.min.x;
        target.max.x = start.max.x;
        return advance(start, target, bounds);
    };
    let width = match (handle.x != 0.0, handle.y != 0.0) {
        (true, false) => wanted.x,
        (false, true) => wanted.y * ratio,
        _ => (wanted.x + wanted.y * ratio) / 2.0,
    };
    let width = width.max(min * ratio.max(1.0));
    advance(start, with_size(vec2(width, width / ratio)), bounds)
}

#[derive(Clone, Copy)]
enum Grab {
    Resize(Vec2),
    Move,
    Rotate,
    Level,
    NewGuide,
    /// One of the ends of a guide.
    Guide(usize, usize),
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
    /// The shape the user has clicked, if any. `Some(None)` is a free one.
    pub chosen: Option<Option<usize>>,
    /// Width divided by height, if locked.
    ratio: Option<f32>,
    /// The frame as last drawn by the user: its middle on the photo, and size.
    /// Rotating and changing the shape start from it, and so never add up.
    drawn: (Vec2, Vec2),
    drag: Option<Drag>,
    /// The next drag draws a line that becomes level.
    leveling: bool,
    perspective: Perspective,
    /// Drags draw and change guides instead of the frame.
    pub guiding: bool,
    /// Whether a slider of the perspective is dragged.
    is_tilting: bool,
    /// The guide that was changed last.
    selected: Option<usize>,
    /// Whether the photo tells its focal length, once that is known.
    has_focal: Option<bool>,
    /// Set until the search for lines has started.
    pub wants_lines: bool,
    pub is_searching: bool,
    /// Why lines cannot be searched at the moment.
    pub problem: Option<&'static str>,
    /// What could not be done.
    notice: Option<&'static str>,
}

impl CropTool {
    /// `photo` is the size of the upright photo in pixels.
    pub fn new(photo: Vec2, crop: Option<Crop>) -> Self {
        let mut tool = Self {
            photo,
            rect: Rect::from_center_size(Pos2::ZERO, photo),
            angle: 0.0,
            aspect: None,
            chosen: None,
            ratio: None,
            drawn: (Vec2::ZERO, photo),
            drag: None,
            leveling: false,
            perspective: Perspective::NONE,
            guiding: false,
            is_tilting: false,
            selected: None,
            has_focal: None,
            wants_lines: false,
            is_searching: false,
            problem: None,
            notice: None,
        };
        if let Some(crop) = crop {
            let position = |p: Pos2| ((p.to_vec2() - Vec2::splat(0.5)) * photo).to_pos2();
            tool.rect = Rect::from_min_max(position(crop.rect.min), position(crop.rect.max));
            tool.angle = crop.angle;
            tool.aspect = crop.aspect;
            tool.ratio = crop.aspect.map(|_| tool.rect.aspect_ratio());
            tool.perspective = crop.perspective;
            // If it is as large as possible, it should stay so.
            let ratio = tool.ratio.unwrap_or(photo.x / photo.y);
            let largest = tool.bounds().largest(ratio);
            let is_close = |a: Pos2, b: Pos2| (a - b).length() < photo.max_elem() * 1e-4;
            if !is_close(largest.min, tool.rect.min) || !is_close(largest.max, tool.rect.max) {
                tool.remember();
            }
        }
        tool
    }

    /// For a photo without a crop: starts with this shape.
    pub fn with_aspect(photo: Vec2, aspect: Option<usize>) -> Self {
        let mut tool = Self::new(photo, None);
        if aspect.is_some() {
            tool.set_aspect(aspect);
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
        let perspective = match self.perspective.is_unused() {
            true => Perspective::NONE,
            false => self.perspective,
        };
        let is_changed = !whole || self.angle != 0.0 || perspective != Perspective::NONE;
        is_changed.then_some(Crop {
            rect,
            angle: self.angle,
            aspect: self.aspect,
            perspective,
        })
    }

    fn warp(&self) -> Warp {
        Warp::new(self.photo, self.angle, &self.perspective)
    }

    fn bounds(&self) -> Bounds {
        Bounds::new(self.photo, &self.warp())
    }

    fn remember(&mut self) {
        let [x, y] = self.warp().to_photo(exact(self.rect.center().to_vec2()));
        let center = vec2(x as f32, y as f32);
        self.drawn = (center, self.rect.size());
    }

    /// Applies a new angle or shape to the frame as the user drew it.
    fn refit(&mut self) {
        let (center, mut size) = self.drawn;
        let bounds = self.bounds();
        if self.drawn == (Vec2::ZERO, self.photo) {
            // The user has not changed it.
            self.rect = bounds.largest(self.ratio.unwrap_or(size.x / size.y));
            return;
        }
        if let Some(ratio) = self.ratio {
            // Same area in the new shape.
            let width = (size.x * size.y * ratio).sqrt();
            size = vec2(width, width / ratio);
        }
        let [x, y] = self.warp().to_frame(exact(center));
        // The middle may now be where nothing is shown.
        let least = Vec2::splat(self.photo.max_elem() * MIN_SIZE);
        let middle = Rect::from_center_size(pos2(x as f32, y as f32), least);
        let center = bounds.move_inside(middle).center();
        self.rect = bounds.shrink_inside(Rect::from_center_size(center, size));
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
        *self = Self {
            has_focal: self.has_focal,
            perspective: Perspective {
                focal: self.perspective.focal,
                ..Perspective::NONE
            },
            problem: self.problem,
            ..Self::new(self.photo, None)
        };
    }

    /// The focal length in millimetres that shows the same on 35 mm film, once it is known
    /// whether the photo tells it.
    pub fn set_focal(&mut self, film: Option<f64>) {
        if self.has_focal.is_some() {
            return;
        }
        self.has_focal = Some(film.is_some());
        if let Some(film) = film
            && self.perspective.is_unused()
        {
            let part = f64::from(self.photo.length() / self.photo.max_elem());
            let focal = rounded(film / FILM * part, 1e5);
            self.perspective.focal = focal.clamp(FOCALS[0], FOCALS[1]);
        }
    }

    pub fn focal(&self) -> f64 {
        self.perspective.focal
    }

    pub fn clear_perspective(&mut self) {
        self.perspective = Perspective {
            focal: self.perspective.focal,
            ..Perspective::NONE
        };
        self.selected = None;
        self.notice = None;
        self.refit();
    }

    /// Changes the perspective so that the guides are upright and level.
    fn follow_guides(&mut self) {
        self.notice = None;
        let known = self.has_focal != Some(false);
        match (self.perspective).follow_guides(self.photo, known) {
            Some(angle) => self.angle = angle,
            None => self.notice = Some("These guides do not fit together"),
        }
        self.refit();
    }

    /// The lines that were found; none if it is not clear.
    pub fn use_lines(&mut self, lines: Vec<Guide>) {
        self.is_searching = false;
        if lines.is_empty() {
            self.notice = Some("No clear lines found. Draw guides instead.");
            return;
        }
        self.perspective.set_guides(lines);
        self.perspective.amount = 100.0;
        self.selected = None;
        self.guiding = true;
        self.follow_guides();
    }

    pub fn find_lines(&mut self) {
        if self.problem.is_none() && !self.is_searching {
            self.notice = None;
            self.wants_lines = true;
        }
    }

    pub fn toggle_guiding(&mut self) {
        self.guiding = !self.guiding;
        self.leveling = false;
    }

    /// Returns false if there is none.
    pub fn delete_guide(&mut self) -> bool {
        let Some(index) = self.selected.take().filter(|_| self.guiding) else {
            return false;
        };
        let guides: Vec<Guide> = self.perspective.guides().copied().collect();
        let left = guides.into_iter().enumerate();
        let left = left.filter(|(i, _)| *i != index).map(|(_, guide)| guide);
        self.perspective.set_guides(left);
        if self.perspective.guides().count() > 1 {
            self.follow_guides();
        } else {
            (self.perspective.vertical, self.perspective.horizontal) = (0.0, 0.0);
            self.notice = None;
            self.refit();
        }
        true
    }

    /// Between two points on the screen, as it looks now.
    fn guide(&self, [from, to]: [Pos2; 2], area: Rect) -> Guide {
        let way = (to - from).abs();
        Guide {
            ends: [from, to].map(|at| self.place(at, area)),
            upright: way.y > way.x,
        }
    }

    /// The place in the photo, from 0 to 1.
    fn place(&self, at: Pos2, area: Rect) -> [f64; 2] {
        let place = self.warp().to_photo(exact(self.position(at, area)));
        let photo = exact(self.photo);
        [0, 1].map(|i| (place[i] / photo[i] + 0.5).clamp(0.0, 1.0))
    }

    /// Where the ends of all guides are on the screen.
    fn guides(&self, area: Rect) -> Vec<[Pos2; 2]> {
        let warp = self.warp();
        let guides = self.perspective.guides();
        guides
            .map(|guide| {
                Line::new(guide, self.photo).ends.map(|end| {
                    let [x, y] = warp.to_frame(end);
                    self.to_screen(pos2(x as f32, y as f32), area)
                })
            })
            .collect()
    }

    fn guide_at(&self, pointer: Pos2, area: Rect) -> Option<(usize, usize)> {
        let guides = self.guides(area).into_iter().enumerate();
        let ends = guides.flat_map(|(i, ends)| [(i, 0, ends[0]), (i, 1, ends[1])]);
        ends.map(|(i, end, at)| (at.distance(pointer), i, end))
            .filter(|(distance, ..)| *distance < GRAB)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, i, end)| (i, end))
    }

    /// Straightens the photo along a line, which was meant to be level or upright.
    fn level(&mut self, from: Vec2, to: Vec2) {
        let way = (to - from).abs();
        let warp = self.warp();
        let line = Line {
            ends: [from, to].map(|at| warp.to_photo(exact(at))),
            upright: way.y > way.x,
        };
        let [vertical, horizontal] = self.perspective.tilt();
        let focal = self.perspective.focal * f64::from(self.photo.max_elem());
        let view = View::new([self.angle, vertical, horizontal], focal);
        if let Some(view) = solve(&[line], view, [true, false, false, false]) {
            self.set_angle(view.angles[0]);
        }
    }

    /// Points for each pixel in the middle of the photo, and what is in the middle of the
    /// screen: all of the photo is visible.
    fn view(&self, area: Rect) -> (f32, Pos2) {
        let space = (area.size() - Vec2::splat(2.0 * MARGIN)).max(Vec2::splat(1.0));
        let outer = self.bounds().outer();
        let scale = (space.x / outer.width()).min(space.y / outer.height());
        (scale, outer.center())
    }

    fn position(&self, at: Pos2, area: Rect) -> Vec2 {
        let (scale, center) = self.view(area);
        center.to_vec2() + (at - area.center()) / scale
    }

    fn to_screen(&self, position: Pos2, area: Rect) -> Pos2 {
        let (scale, center) = self.view(area);
        area.center() + (position - center) * scale
    }

    /// The frame in screen coordinates.
    pub fn frame(&self, area: Rect) -> Rect {
        let position = |p: Pos2| self.to_screen(p, area);
        Rect::from_min_max(position(self.rect.min), position(self.rect.max))
    }

    /// The place in the photo of a point on the screen, in the form of `gpu::Corners`.
    pub fn to_shader(&self, position: Pos2, area: Rect) -> [f32; 3] {
        let position = self.position(position, area);
        shader_place(position, self.photo, self.angle, &self.perspective)
    }

    /// While a guide is drawn or changed: where the magnifier is, which part of the screen it
    /// shows, and where that would have the frame.
    pub fn loupe(&self, ui: &Ui, area: Rect) -> Option<(Rect, Rect, Rect)> {
        let drag = self.drag.as_ref()?;
        if !matches!(drag.grab, Grab::NewGuide | Grab::Guide(..)) {
            return None;
        }
        let pointer = ui.input(|i| i.pointer.interact_pos())?;
        let size = Vec2::splat(LOUPE);
        // Beside the pointer, where there is space.
        let side = |at: f32, max: f32| match at + 30.0 + LOUPE < max {
            true => 1.0,
            false => -1.0,
        };
        let way = vec2(
            side(pointer.x, area.right()),
            side(pointer.y, area.bottom()),
        );
        let rect = Rect::from_center_size(pointer + way * (30.0 + LOUPE / 2.0), size);
        let part = Rect::from_center_size(pointer, size / LOUPE_ZOOM);
        let frame = self.frame(area);
        let larger = |at: Pos2| rect.center() + (at - pointer) * LOUPE_ZOOM;
        Some((
            rect,
            part,
            Rect::from_min_max(larger(frame.min), larger(frame.max)),
        ))
    }

    /// Draws the rest of the magnifier over the photo.
    pub fn paint_loupe(&self, ui: &Ui, area: Rect) {
        let (Some((rect, ..)), Some(drag)) = (self.loupe(ui, area), &self.drag) else {
            return;
        };
        let painter = ui.painter().with_clip_rect(area);
        if let Some(pointer) = ui.input(|i| i.pointer.interact_pos()) {
            let way = (pointer - self.other_end(drag, area)).normalized() * LOUPE;
            let line = Stroke::new(1.0_f32, theme::accent_on_photo());
            painter
                .with_clip_rect(rect.intersect(area))
                .line_segment([rect.center() - way, rect.center() + way], line);
        }
        let border = Stroke::new(1.5_f32, theme::ON_PHOTO);
        painter.rect_stroke(rect, 2.0, border, StrokeKind::Outside);
    }

    /// The end of the dragged guide that is not dragged.
    fn other_end(&self, drag: &Drag, area: Rect) -> Pos2 {
        match drag.grab {
            Grab::Guide(index, end) => {
                (self.guides(area).get(index)).map_or(drag.from, |guide| guide[1 - end])
            }
            _ => drag.from,
        }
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
            } else if tool.guiding {
                match tool.guide_at(pointer, area) {
                    Some((index, end)) => Grab::Guide(index, end),
                    None => Grab::NewGuide,
                }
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
            let delta = (pointer - drag.from) / self.view(area).0;
            match drag.grab {
                Grab::Resize(handle) => {
                    let current = drag.start.aspect_ratio();
                    let change = Resize {
                        handle,
                        delta,
                        ratio: self.ratio.or(modifiers.shift.then_some(current)),
                        from_center: modifiers.alt,
                    };
                    self.rect = resize(drag.start, &change, self.photo, &self.bounds());
                    self.remember();
                }
                Grab::Move => {
                    let moved = drag.start.translate(delta);
                    self.rect = self.bounds().move_inside(moved);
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
                    let ends = [drag.from, pointer].map(|at| self.position(at, area));
                    if response.drag_stopped() {
                        self.leveling = false;
                        // Ignore accidental clicks.
                        if line.length() > SHORTEST_LINE {
                            self.level(ends[0], ends[1]);
                        }
                    }
                }
                Grab::NewGuide | Grab::Guide(..) => {
                    // Until then, the photo stays as it is.
                    if response.drag_stopped() {
                        self.finish_guide(&drag, pointer, area);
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
                Grab::Level | Grab::NewGuide => CursorIcon::Crosshair,
                Grab::Guide(..) if self.drag.is_some() => CursorIcon::Crosshair,
                Grab::Guide(..) => CursorIcon::Grab,
            });
        }
        if self.guiding
            && self.drag.is_none()
            && (response.clicked() || response.secondary_clicked())
        {
            let at = response.interact_pointer_pos();
            self.selected = at.and_then(|at| Some(self.guide_at(at, area)?.0));
            if response.secondary_clicked() {
                self.delete_guide();
            }
        }
        let inside = response
            .hover_pos()
            .is_some_and(|pointer| self.frame(area).contains(pointer));
        (response.double_clicked() && inside && !self.guiding).then_some(Action::Done)
    }

    fn finish_guide(&mut self, drag: &Drag, pointer: Pos2, area: Rect) {
        let other = self.other_end(drag, area);
        if pointer.distance(other) < SHORTEST_LINE {
            return;
        }
        let guide = self.guide([other, pointer], area);
        let mut guides: Vec<Guide> = self.perspective.guides().copied().collect();
        match drag.grab {
            Grab::Guide(index, _) if index < guides.len() => {
                guides[index] = guide;
                self.selected = Some(index);
            }
            _ if guides.len() < MAX_GUIDES => {
                self.selected = Some(guides.len());
                guides.push(guide);
            }
            _ => {
                self.notice = Some("There is no space for more guides");
                return;
            }
        }
        self.perspective.set_guides(guides);
        // Turning the photo already now would make it harder to draw the second one.
        if self.perspective.guides().count() > 1 {
            self.follow_guides();
        } else {
            self.notice = Some("Draw at least one more guide");
        }
    }

    fn paint_guides(&self, ui: &Ui, area: Rect) {
        let painter = ui.painter().with_clip_rect(area);
        let mut guides = self.guides(area);
        let mut active = self.selected;
        if let Some(drag) = &self.drag
            && let Some(pointer) = ui.input(|i| i.pointer.interact_pos())
        {
            match drag.grab {
                Grab::Guide(index, end) if index < guides.len() => {
                    guides[index][end] = pointer;
                    active = Some(index);
                }
                Grab::NewGuide => {
                    active = Some(guides.len());
                    guides.push([drag.from, pointer]);
                }
                _ => {}
            }
        }
        for (index, ends) in guides.into_iter().enumerate() {
            let color = match active == Some(index) {
                true => theme::accent_on_photo(),
                false => theme::ON_PHOTO,
            };
            let shadow = Color32::from_black_alpha(110);
            painter.line_segment(ends, Stroke::new(3.5_f32, shadow));
            painter.line_segment(ends, Stroke::new(1.5_f32, color));
            for end in ends {
                painter.circle_filled(end, 6.0, shadow);
                painter.circle_filled(end, 4.5, color);
            }
        }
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
            _ if self.is_tilting => (9, 90),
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

        if self.guiding {
            self.paint_guides(ui, area);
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
        let crop = self.crop().unwrap_or(Crop::WHOLE);
        let size = crop.size(self.photo).round();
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
                        self.chosen = Some(aspect);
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
        Frame::new()
            .fill(theme::panel())
            .stroke(Stroke::new(1.0_f32, theme::outline()))
            .corner_radius(10)
            .inner_margin(Margin::symmetric(14, 12))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                self.perspective_ui(ui);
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
        let hint = match self.guiding {
            true => {
                "Drag along edges that are upright or level in reality, at least two of a kind.\n\
                 Drag the ends to change a guide. Right-click them to delete it."
            }
            false => {
                "Drag the frame to resize or move it, and drag outside of it to rotate.\n\
                 Shift keeps the shape. Alt resizes from the middle."
            }
        };
        ui.label(RichText::new(hint).size(11.0).color(theme::text_dim()));
        action
    }

    fn perspective_ui(&mut self, ui: &mut Ui) {
        ui.label(RichText::new("Perspective").color(theme::text_dim()));
        ui.horizontal(|ui| {
            let label = match self.is_searching {
                true => "Searching…",
                false => "Auto perspective",
            };
            let is_ready = self.problem.is_none() && !self.is_searching;
            let response = ui
                .add_enabled(is_ready, Button::new(label))
                .on_hover_text("Finds the edges of buildings (Shift+G)")
                .on_disabled_hover_text(self.problem.unwrap_or("Searching…"));
            if response.clicked() {
                self.find_lines();
            }
            let guides = Button::new("Draw guides").selected(self.guiding);
            let hint = "Then drag along edges that are upright or level in reality (G)";
            if ui.add(guides).on_hover_text(hint).clicked() {
                self.toggle_guiding();
            }
        });
        if let Some(notice) = self.notice {
            ui.label(RichText::new(notice).size(11.0).color(theme::accent()));
        }
        let before = self.perspective;
        let mut changed = before;
        let tilt = -MAX_TILT..=MAX_TILT;
        let degrees = |value, label| {
            SettingSlider::new(value, tilt.clone(), label)
                .unit("°")
                .step(0.1)
                .decimals(1)
        };
        let mut responses = vec![
            ui.add(degrees(&mut changed.vertical, "Vertical")),
            ui.add(degrees(&mut changed.horizontal, "Horizontal")),
            ui.add(
                SettingSlider::new(&mut changed.amount, 0.0..=100.0, "Amount")
                    .unit("%")
                    .default(100.0),
            ),
        ];
        // Only for photos whose proportions may be wrong afterwards.
        if self.has_focal == Some(false) || before.aspect != 0.0 {
            let aspect = -MAX_ASPECT..=MAX_ASPECT;
            let slider = SettingSlider::new(&mut changed.aspect, aspect, "Aspect");
            let hint = "The photo does not tell its focal length, so the proportions may be wrong";
            responses.push(ui.add(slider).on_hover_text(hint));
        }
        self.is_tilting = responses.iter().any(Response::dragged);
        if changed != before {
            self.perspective = changed;
            self.notice = None;
            self.refit();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PHOTO: Vec2 = vec2(6000.0, 4000.0);

    fn flat(angle: f64) -> Bounds {
        Bounds::new(PHOTO, &Warp::new(PHOTO, angle, &Perspective::NONE))
    }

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
        resize(rect, &change, PHOTO, &flat(0.0))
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
                assert!(flat(0.0).fits(rect));
            }
        }
    }

    #[test]
    fn frame_never_leaves_the_rotated_photo() {
        for angle in [-45.0, -10.0, 0.0, 3.0, 45.0] {
            let mut tool = CropTool::new(PHOTO, None);
            tool.set_angle(angle);
            assert!(flat(angle).fits(tool.rect), "{angle}");
            assert!((tool.rect.aspect_ratio() - 1.5).abs() < 0.01);
            let far = tool.rect.translate(vec2(5000.0, -3000.0));
            assert!(flat(angle).fits(flat(angle).move_inside(far)));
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
            tool.level(Vec2::ZERO, line);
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

    #[test]
    fn summary_tells_shape_size_and_angle() {
        let summary = |tool: &CropTool| tool.crop().unwrap_or(Crop::WHOLE).summary(PHOTO);
        let mut tool = CropTool::new(PHOTO, None);
        assert_eq!(summary(&tool), "Original  ·  6000 × 4000 px");
        tool.set_aspect(Some(1));
        assert_eq!(summary(&tool), "1:1  ·  4000 × 4000 px");
        tool.set_aspect(Some(5));
        assert_eq!(summary(&tool), "16:9  ·  6000 × 3375 px");
        tool.swap();
        assert_eq!(summary(&tool), "9:16  ·  2250 × 4000 px");
        tool.set_aspect(None);
        assert_eq!(summary(&tool), "Free  ·  2250 × 4000 px");
        tool.set_angle(1.5);
        assert!(summary(&tool).ends_with(" px  ·  +1.50°"));
    }

    #[test]
    fn perspective_changes_the_frame_only_as_needed() {
        let mut tool = CropTool::new(PHOTO, None);
        tool.set_focal(Some(24.0));
        tool.perspective.vertical = 20.0;
        tool.refit();
        assert!(tool.bounds().fits(tool.rect));
        assert!((tool.rect.aspect_ratio() - 1.5).abs() < 0.01);
        // It grows again, also after finishing.
        let crop = tool.crop().unwrap();
        let mut again = CropTool::new(PHOTO, Some(crop));
        assert_eq!(again.crop(), Some(crop));
        again.clear_perspective();
        assert_eq!(again.crop(), None);
        // Unless the user has changed it.
        let small = Rect::from_center_size(pos2(100.0, 200.0), vec2(900.0, 600.0));
        tool.rect = small;
        tool.remember();
        tool.perspective.vertical = 10.0;
        tool.refit();
        assert!(close(tool.rect.width(), 900.0), "{:?}", tool.rect);

        // Never more pixels than before.
        let wide = Crop {
            rect: Rect::from_min_max(pos2(-0.4, 0.1), pos2(1.4, 0.9)),
            ..crop
        };
        assert!((wide.size(PHOTO).max_elem() - 6000.0).abs() < 0.01);
        let (exact, size) = wide.to_pixels(PHOTO);
        assert_eq!(size[0], 6000);
        assert!((exact.rect.width() - 1.8).abs() < 0.001);
    }

    #[test]
    fn corrected_places_are_found_again() {
        let crop = Crop {
            rect: Rect::from_min_max(pos2(0.2, 0.1), pos2(0.7, 0.8)),
            angle: 4.0,
            perspective: Perspective {
                vertical: 20.0,
                horizontal: -10.0,
                ..Perspective::NONE
            },
            ..Crop::WHOLE
        };
        for at in [vec2(0.0, 0.0), vec2(0.3, 0.9), vec2(1.0, 0.5)] {
            let place = crop.to_photo(at, PHOTO);
            assert!((crop.to_crop(place, PHOTO) - at).length() < 1e-4);
            let [x, y, depth] = crop.to_shader(at, PHOTO);
            assert!((vec2(x, y) / depth - place).length() < 1e-5);
        }
        // Leveling a line keeps the correction.
        let mut tool = CropTool::new(PHOTO, Some(crop));
        let (from, to) = (vec2(-900.0, 300.0), vec2(1000.0, 420.0));
        let ends = [from, to].map(|at| tool.warp().to_photo(exact(at)));
        tool.level(from, to);
        assert_eq!(tool.perspective, crop.perspective);
        let [a, b] = ends.map(|end| tool.warp().to_frame(end));
        assert!((a[1] - b[1]).abs() < 1.0, "{a:?} {b:?}");
    }
}
