//! Layers: further edits for parts of the photo, chosen by a mask.
//!
//! Each layer changes the result of those below it. At the bottom is the background,
//! which always exists and has the edits for the whole photo.

use std::{collections::HashMap, sync::Arc};

use eframe::egui::{
    Align, Button, Color32, CursorIcon, Event, Id, InputState, Key, Layout, Mesh, MouseWheelUnit,
    PointerButton, Pos2, Rect, Response, RichText, ScrollArea, Sense, Shape as Paint, Spinner,
    Stroke, StrokeKind, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, pos2,
    text::{CCursor, CCursorRange},
    vec2,
};

use crate::{
    brush::{Brush, Part, Raster, Strokes},
    color_editor::{self, ColorEdit},
    crop::{Crop, rotate},
    curve::Curve,
    denoise::Method,
    slider::SettingSlider,
    smart::{Click, Smart, Status},
    theme,
    tools::{GRAIN, UNEDITED, Values, icon_area, paint_eye, progress_row},
    viewer::Controls,
};

/// Without the background. Also in `develop.wgsl`.
pub const MAX_LAYERS: usize = 15;
/// The colors of one mask. Also in `develop.wgsl`.
pub const MAX_COLORS: usize = 8;
/// The smallest and largest radius, as parts of the long edge.
const RADII: [f64; 2] = [0.005, 5.0];
/// How far masks can reach beyond the photo.
const FARTHEST: f64 = 10.0;
/// The background is no layer of its own, so none has this one.
pub const BACKGROUND: LayerId = 0;

/// Stays the same when layers are moved, but is not saved.
pub type LayerId = u32;

/// Which part of the photo a layer changes. Places are relative to the upright photo
/// with a corrected lens before it is cropped, from 0 to 1.
#[derive(Clone, PartialEq, Debug)]
pub enum Shape {
    /// Everything before `from`, and nothing after `to`.
    Linear { from: [f64; 2], to: [f64; 2] },
    /// The inside of an ellipse.
    Radial {
        center: [f64; 2],
        /// As parts of the long edge of the photo.
        radii: [f64; 2],
        /// In degrees, clockwise.
        angle: f64,
        /// How much of it fades out, from 0 to 100.
        feather: f64,
    },
    /// What the user has painted.
    Brush(Strokes),
    /// All places with one of these colors, which the user has corrected with the brush.
    Color {
        /// Only their ranges matter.
        colors: Vec<ColorEdit>,
        strokes: Strokes,
    },
}

/// What a mask can be, without where it is.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Kind {
    Linear,
    Radial,
    Brush,
    Color,
}

impl Kind {
    const ALL: [Self; 4] = [Self::Linear, Self::Radial, Self::Brush, Self::Color];

    fn name(self) -> &'static str {
        match self {
            Self::Linear => "Linear",
            Self::Radial => "Radial",
            Self::Brush => "Brush",
            Self::Color => "Color",
        }
    }

    /// What the menu says.
    fn title(self) -> &'static str {
        match self {
            Self::Linear => "Linear gradient",
            Self::Radial => "Radial gradient",
            Self::Brush => "Custom brush",
            Self::Color => "Color range",
        }
    }

    fn hint(self) -> &'static str {
        match self {
            Self::Linear => "Add a layer that fades out evenly, such as for the sky",
            Self::Radial => "Add a layer for an oval area",
            Self::Brush => "Add a layer for an area you paint",
            Self::Color => "Add a layer for everything with a color you click",
        }
    }

    fn new_shape(self, size: Vec2, crop: Crop) -> Shape {
        match self {
            Self::Linear => new_linear(size, crop),
            Self::Radial => new_radial(size, crop),
            Self::Brush => Shape::Brush(Strokes::default()),
            Self::Color => Shape::Color {
                colors: Vec::new(),
                strokes: Strokes::default(),
            },
        }
    }
}

/// Turns places in the photo into the distance that the mask depends on.
pub struct Distance {
    /// For each of the two parts of the result: factors for x and y, and what to add.
    pub rows: [[f64; 3]; 2],
    /// Whether it is the length of both parts, or only the first one.
    pub is_radial: bool,
    /// The mask ends at 1, and starts to fade out this much before.
    pub feather: f64,
}

impl Shape {
    fn kind(&self) -> Kind {
        match self {
            Self::Linear { .. } => Kind::Linear,
            Self::Radial { .. } => Kind::Radial,
            Self::Brush(_) => Kind::Brush,
            Self::Color { .. } => Kind::Color,
        }
    }

    /// Those of a mask of colors.
    pub fn colors(&self) -> &[ColorEdit] {
        match self {
            Self::Color { colors, .. } => colors,
            _ => &[],
        }
    }

    /// `None` if nothing can be painted in this mask.
    pub fn strokes_mut(&mut self) -> Option<&mut Strokes> {
        match self {
            Self::Brush(strokes) | Self::Color { strokes, .. } => Some(strokes),
            _ => None,
        }
    }

    /// Adds a color, which is linear sRGB, to a mask of colors. Returns its index.
    pub fn add_color(&mut self, color: [f32; 3]) -> Option<usize> {
        let Self::Color { colors, .. } = self else {
            return None;
        };
        (colors.len() < MAX_COLORS).then(|| {
            colors.push(ColorEdit::around(color).only_range());
            colors.len() - 1
        })
    }

    /// Another kind of mask. Gradients stay at the same place, and switching twice brings
    /// most of them back, except for the feather and the second radius. Strokes only stay
    /// between a brush and colors.
    fn switched(&self, kind: Kind, size: Vec2, crop: Crop) -> Self {
        let long = f64::from(size.max_elem());
        let switched = match (kind, self.clone()) {
            (Kind::Radial, Self::Linear { from, to }) => {
                let along = vec2((to[0] - from[0]) as f32, (to[1] - from[1]) as f32) * size;
                // Large enough to be seen and dragged.
                let radius = (f64::from(along.length()) / 2.0 / long).max(0.05);
                Self::Radial {
                    center: [0, 1].map(|i| (from[i] + to[i]) / 2.0),
                    radii: [radius; 2],
                    // The start becomes the top.
                    angle: f64::from((-along.x).atan2(along.y).to_degrees()),
                    feather: NEW_FEATHER,
                }
            }
            (
                Kind::Linear,
                Self::Radial {
                    center,
                    radii,
                    angle,
                    ..
                },
            ) => {
                let edge = |side: f64| around(center, [0.0, side * radii[1] * long], angle, size);
                Self::Linear {
                    from: edge(-1.0),
                    to: edge(1.0),
                }
            }
            (Kind::Color, Self::Brush(strokes)) => Self::Color {
                colors: Vec::new(),
                strokes,
            },
            (Kind::Brush, Self::Color { strokes, .. }) => Self::Brush(strokes),
            _ => kind.new_shape(size, crop),
        };
        switched.limited().unwrap_or_else(|| self.clone())
    }

    /// `size` is the one of the photo. `None` if the mask is painted or depends on colors.
    pub fn distance(&self, size: Vec2) -> Option<Distance> {
        let [width, height] = [size.x, size.y].map(f64::from);
        Some(match *self {
            Self::Brush(_) | Self::Color { .. } => return None,
            Self::Linear { from, to } => {
                let along = [(to[0] - from[0]) * width, (to[1] - from[1]) * height];
                let length = (along[0].powi(2) + along[1].powi(2)).max(1e-3);
                let [x, y] = [along[0] * width / length, along[1] * height / length];
                Distance {
                    rows: [[x, y, -(x * from[0] + y * from[1])], [0.0; 3]],
                    is_radial: false,
                    feather: 1.0,
                }
            }
            Self::Radial {
                center,
                radii,
                angle,
                feather,
            } => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let radii = radii.map(|radius| radius * width.max(height));
                let row = |x: f64, y: f64| [x, y, -(x * center[0] + y * center[1])];
                Distance {
                    rows: [
                        row(cos * width / radii[0], sin * height / radii[0]),
                        row(-sin * width / radii[1], cos * height / radii[1]),
                    ],
                    is_radial: true,
                    // Never completely hard, which would look jagged.
                    feather: (feather / 100.0).max(0.005),
                }
            }
        })
    }

    /// Leaves out nothing that is possible; `None` if it makes no sense.
    pub fn limited(self) -> Option<Self> {
        let place = |place: [f64; 2]| {
            let valid = place.iter().all(|v| v.is_finite());
            valid.then(|| place.map(|v| round(v.clamp(-FARTHEST, FARTHEST))))
        };
        Some(match self {
            // Strokes have limits of their own.
            Self::Brush(_) => self,
            Self::Color { colors, strokes } => Self::Color {
                colors: (colors.into_iter().take(MAX_COLORS))
                    .map(ColorEdit::only_range)
                    .collect(),
                strokes,
            },
            Self::Linear { from, to } => Self::Linear {
                from: place(from)?,
                to: place(to)?,
            },
            Self::Radial {
                center,
                radii,
                angle,
                feather,
            } => Self::Radial {
                center: place(center)?,
                radii: place(radii)?.map(|radius| radius.clamp(RADII[0], RADII[1])),
                angle: round(angle.is_finite().then_some(angle)? % 360.0),
                feather: feather.is_finite().then_some(feather)?.clamp(0.0, 100.0),
            },
        })
    }
}

/// Exact enough for any photo, and short in the file.
fn round(value: f64) -> f64 {
    (value * 1e5).round() / 1e5
}

#[derive(Clone, PartialEq, Debug)]
pub struct Mask {
    pub shape: Shape,
    pub inverted: bool,
}

impl Mask {
    /// How much a place belongs to it, from 0 to 1. The shader has the same formula.
    /// `None` if the mask is painted or depends on colors.
    fn weight(&self, place: [f64; 2], size: Vec2) -> Option<f64> {
        let distance = self.shape.distance(size)?;
        let [x, y] = (distance.rows).map(|[x, y, add]| x * place[0] + y * place[1] + add);
        let away = if distance.is_radial { x.hypot(y) } else { x };
        let t = ((away - 1.0) / distance.feather + 1.0).clamp(0.0, 1.0);
        let weight = 1.0 - t * t * (3.0 - 2.0 * t);
        Some(if self.inverted { 1.0 - weight } else { weight })
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Layer {
    pub id: LayerId,
    pub name: String,
    pub visible: bool,
    /// From 0 to 100.
    pub opacity: f64,
    pub mask: Mask,
    pub values: Values,
}

impl Layer {
    /// Whether the app has found skin for it.
    pub fn has_skin(&self) -> bool {
        let Shape::Brush(strokes) = &self.mask.shape else {
            return false;
        };
        Part::ALL.iter().any(|part| strokes.shows(*part).is_some())
    }

    /// Whether the app has made it for dark circles below the eyes.
    pub fn has_dark_circles(&self) -> bool {
        let Shape::Brush(strokes) = &self.mask.shape else {
            return false;
        };
        strokes.shows(Part::BelowEyes).is_some()
    }
}

/// The layers above the background, the lowest first. Copies are cheap, as they are
/// shared until one of them changes.
#[derive(Clone, Default, Debug)]
pub struct Layers(Arc<Vec<Layer>>);

impl PartialEq for Layers {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0) || self.0 == other.0
    }
}

impl Layers {
    pub fn get(&self) -> &[Layer] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn is_full(&self) -> bool {
        self.0.len() >= MAX_LAYERS
    }

    pub fn find(&self, id: LayerId) -> Option<&Layer> {
        self.0.iter().find(|layer| layer.id == id)
    }

    /// Changes a layer, but only makes a copy if there is something to change.
    pub fn change(&mut self, id: LayerId, change: impl FnOnce(&mut Layer)) {
        if let Some(index) = self.position(id) {
            let mut layer = self.0[index].clone();
            change(&mut layer);
            if layer != self.0[index] {
                Arc::make_mut(&mut self.0)[index] = layer;
            }
        }
    }

    /// Adds a layer at the top, and returns its id unless there are too many.
    pub fn add(&mut self, shape: Shape) -> Option<LayerId> {
        // Not the number of layers, as some may have been removed.
        self.add_named(shape, |number| format!("Layer {number}"))
    }

    /// The same for one that a neural network makes.
    pub fn add_smart(&mut self, smart: Smart, strokes: Strokes) -> Option<LayerId> {
        let id = self.add_found(smart.name(), strokes)?;
        self.change(id, |layer| {
            layer.mask.inverted = smart == Smart::Surroundings;
        });
        Some(id)
    }

    /// With this name, or a number after it if there is already one.
    pub fn add_found(&mut self, name: &str, strokes: Strokes) -> Option<LayerId> {
        self.add_named(Shape::Brush(strokes), |number| match number {
            1 => name.to_owned(),
            _ => format!("{name} {number}"),
        })
    }

    /// Takes the first name that is free.
    fn add_named(&mut self, shape: Shape, name: impl Fn(usize) -> String) -> Option<LayerId> {
        let is_free = |name: &String| self.0.iter().all(|layer| layer.name != *name);
        let name = (1..).map(name).find(is_free)?;
        self.push(Layer {
            id: BACKGROUND,
            name,
            visible: true,
            opacity: 100.0,
            mask: Mask {
                shape,
                inverted: false,
            },
            values: UNEDITED,
        })
    }

    /// The layer gets a new id.
    pub fn push(&mut self, layer: Layer) -> Option<LayerId> {
        if self.is_full() {
            return None;
        }
        let highest = self.0.iter().map(|layer| layer.id).max();
        let id = highest.unwrap_or(BACKGROUND) + 1;
        Arc::make_mut(&mut self.0).push(Layer { id, ..layer });
        Some(id)
    }

    pub fn remove(&mut self, id: LayerId) {
        Arc::make_mut(&mut self.0).retain(|layer| layer.id != id);
    }

    fn position(&self, id: LayerId) -> Option<usize> {
        self.0.iter().position(|layer| layer.id == id)
    }

    /// Where a layer would be after moving it; `None` if that is not possible.
    fn neighbor(&self, id: LayerId, up: bool) -> Option<usize> {
        let index = self.position(id)?;
        let next = if up { index + 1 } else { index.checked_sub(1)? };
        (next < self.0.len()).then_some(next)
    }

    pub fn shift(&mut self, id: LayerId, up: bool) {
        if let (Some(from), Some(to)) = (self.position(id), self.neighbor(id, up)) {
            Arc::make_mut(&mut self.0).swap(from, to);
        }
    }
}

/// All values a photo is developed with.
#[derive(Clone, PartialEq, Debug)]
pub struct Stack {
    pub background: Values,
    pub layers: Layers,
}

impl From<Values> for Stack {
    fn from(background: Values) -> Self {
        Self {
            background,
            layers: Layers::default(),
        }
    }
}

impl Stack {
    /// `None` if there is no such layer.
    pub fn values(&self, id: LayerId) -> Option<&Values> {
        match id {
            BACKGROUND => Some(&self.background),
            _ => self.layers.find(id).map(|layer| &layer.values),
        }
    }

    /// What makes the tones that one of the curves of this layer changes: everything except for
    /// that curve and what follows it.
    pub fn before_curve(&self, id: LayerId, color: usize) -> Self {
        // The curve for all colors is applied before the others.
        let first = color.min(1);
        let mut stack = self.clone();
        stack.background.set_lut(None);
        stack.background[GRAIN] = 0.0;
        if id == BACKGROUND {
            stack.background.curves[first..].fill(Curve::NEUTRAL);
        }
        let layers = self.layers.get().iter().map(|layer| layer.id);
        for other in layers.skip_while(|other| id != BACKGROUND && *other != id) {
            let first = if other == id { first } else { 0 };
            (stack.layers).change(other, |layer| {
                layer.values.curves[first..].fill(Curve::NEUTRAL);
            });
        }
        stack
    }

    /// Whether a setting is above zero anywhere in the photo.
    pub fn uses(&self, setting: usize) -> bool {
        let is_shown = |layer: &&Layer| layer.visible && layer.opacity > 0.0;
        let mut layers = self.layers.get().iter().filter(is_shown);
        self.background[setting] > 0.0 || layers.any(|layer| layer.values[setting] > 0.0)
    }

    /// The same for the whole photo, as the amounts of all layers are added up.
    pub fn denoise_method(&self) -> Method {
        self.background.denoise_method()
    }
}

/// Where the photo is on the screen.
pub struct Place {
    /// Of the cropped photo.
    rect: Rect,
    pub size: Vec2,
    crop: Crop,
}

impl Place {
    /// `size` is the one of the whole photo.
    pub fn new(rect: Rect, size: Vec2, crop: Crop) -> Self {
        Self { rect, size, crop }
    }

    pub fn to_photo(&self, at: Pos2) -> [f64; 2] {
        let in_crop = (at - self.rect.min) / self.rect.size();
        let place = self.crop.to_photo(in_crop, self.size);
        [place.x, place.y].map(f64::from)
    }

    /// Points on the screen for the whole long edge of the photo, if all of it was as large as
    /// at this place on the screen. That only differs if the perspective is corrected.
    pub fn long_edge(&self, at: Pos2) -> f32 {
        if !self.crop.perspective.is_flat() {
            const STEP: f64 = 0.01;
            let place = self.to_photo(at);
            let long = f64::from(self.size.max_elem());
            let [x, y] = [self.size.x, self.size.y].map(|v| STEP * long / f64::from(v));
            let middle = self.to_screen(place);
            let right = self.to_screen([place[0] + x, place[1]]) - middle;
            let down = self.to_screen([place[0], place[1] + y]) - middle;
            let area = (right.x * down.y - right.y * down.x).abs();
            return area.sqrt() / STEP as f32;
        }
        self.size.max_elem() * self.rect.width() / self.crop.size(self.size).x
    }

    pub fn to_screen(&self, place: [f64; 2]) -> Pos2 {
        let place = vec2(place[0] as f32, place[1] as f32);
        self.rect.min + self.crop.to_crop(place, self.size) * self.rect.size()
    }
}

/// What can be dragged in the photo.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Handle {
    From,
    To,
    /// Moves all of it.
    Middle,
    /// One of the radii, on one of the two sides.
    Radius(usize, f64),
    Turn,
}

const LINEAR_HANDLES: [Handle; 3] = [Handle::Middle, Handle::From, Handle::To];
const RADIAL_HANDLES: [Handle; 6] = [
    Handle::Middle,
    Handle::Radius(0, 1.0),
    Handle::Radius(0, -1.0),
    Handle::Radius(1, 1.0),
    Handle::Radius(1, -1.0),
    Handle::Turn,
];

impl Handle {
    fn name(self) -> &'static str {
        match self {
            Self::From => "Start of the mask",
            Self::To => "End of the mask",
            Self::Middle => "Move the mask",
            Self::Radius(0, side) if side > 0.0 => "Right edge of the mask",
            Self::Radius(0, _) => "Left edge of the mask",
            Self::Radius(_, side) if side > 0.0 => "Bottom edge of the mask",
            Self::Radius(..) => "Top edge of the mask",
            Self::Turn => "Turn the mask",
        }
    }
}

/// From a place in an ellipse, relative to its middle in pixels, to one in the photo.
fn around(center: [f64; 2], offset: [f64; 2], angle: f64, size: Vec2) -> [f64; 2] {
    let turned = rotate(vec2(offset[0] as f32, offset[1] as f32), angle) / size;
    [
        center[0] + f64::from(turned.x),
        center[1] + f64::from(turned.y),
    ]
}

impl Shape {
    fn handles(&self) -> &'static [Handle] {
        match self {
            Self::Linear { .. } => &LINEAR_HANDLES,
            Self::Radial { .. } => &RADIAL_HANDLES,
            Self::Brush(_) | Self::Color { .. } => &[],
        }
    }

    /// Where a handle is on the screen.
    fn handle(&self, handle: Handle, place: &Place) -> Pos2 {
        let at = match (self, handle) {
            (Self::Brush(_) | Self::Color { .. }, _) => [0.5; 2],
            (Self::Linear { from, .. }, Handle::From) => *from,
            (Self::Linear { to, .. }, Handle::To) => *to,
            (Self::Linear { from, to }, _) => [0, 1].map(|i| (from[i] + to[i]) / 2.0),
            (
                Self::Radial {
                    center,
                    radii,
                    angle,
                    ..
                },
                handle,
            ) => {
                let long = f64::from(place.size.max_elem());
                let offset = match handle {
                    Handle::Radius(0, side) => [side * radii[0] * long, 0.0],
                    Handle::Radius(_, side) => [0.0, side * radii[1] * long],
                    Handle::Turn => {
                        let top = self.handle(Handle::Radius(1, -1.0), place);
                        let middle = place.to_screen(*center);
                        let away = (top - middle).normalized();
                        return top + away * 24.0;
                    }
                    _ => [0.0; 2],
                };
                around(*center, offset, *angle, place.size)
            }
        };
        place.to_screen(at)
    }

    /// Moves a handle to a place in the photo. `even` changes both radii.
    fn drag(&mut self, handle: Handle, to: [f64; 2], size: Vec2, even: bool) {
        let moved = match self {
            Self::Brush(_) | Self::Color { .. } => return,
            Self::Linear { from, to: end } => {
                let (mut new_from, mut new_end) = (*from, *end);
                match handle {
                    Handle::From => new_from = to,
                    Handle::To => new_end = to,
                    _ => {
                        for i in 0..2 {
                            let change = to[i] - (from[i] + end[i]) / 2.0;
                            new_from[i] += change;
                            new_end[i] += change;
                        }
                    }
                }
                Self::Linear {
                    from: new_from,
                    to: new_end,
                }
            }
            Self::Radial {
                center,
                radii,
                angle,
                feather,
            } => {
                let (mut center, mut radii, mut angle) = (*center, *radii, *angle);
                let offset = vec2((to[0] - center[0]) as f32, (to[1] - center[1]) as f32) * size;
                match handle {
                    Handle::Radius(axis, _) => {
                        let along = rotate(offset, -angle)[axis].abs() / size.max_elem();
                        let new = f64::from(along).clamp(RADII[0], RADII[1]);
                        if even {
                            radii[1 - axis] *= new / radii[axis];
                        }
                        radii[axis] = new;
                    }
                    Handle::Turn => angle = f64::from(offset.x.atan2(-offset.y).to_degrees()),
                    _ => center = to,
                }
                Self::Radial {
                    center,
                    radii,
                    angle,
                    feather: *feather,
                }
            }
        };
        if let Some(moved) = moved.limited() {
            *self = moved;
        }
    }

    fn paint(&self, ui: &Ui, area: Rect, place: &Place) {
        let painter = ui.painter_at(area);
        let line = |points: Vec<Pos2>, width: f32| {
            // Visible on dark and bright photos.
            let shadow = Stroke::new(width + 2.0, Color32::from_black_alpha(90));
            painter.add(Paint::line(points.clone(), shadow));
            painter.add(Paint::line(points, Stroke::new(width, theme::ON_PHOTO)));
        };
        match *self {
            Self::Brush(_) | Self::Color { .. } => {}
            Self::Linear { from, to } => {
                // At a right angle in the photo, which may not be one on the screen.
                let size = [place.size.x, place.size.y].map(f64::from);
                let way = [0, 1].map(|i| (to[i] - from[i]) * size[i]);
                let scale = 0.01 * size[0].max(size[1]) / way[0].hypot(way[1]).max(1e-9);
                let across = [-way[1] * scale / size[0], way[0] * scale / size[1]];
                let middle = [0, 1].map(|i| (from[i] + to[i]) / 2.0);
                for (at, width) in [(from, 1.5), (middle, 0.75), (to, 1.5)] {
                    let end = |side: f64| place.to_screen([0, 1].map(|i| at[i] + side * across[i]));
                    let along = (end(1.0) - end(-1.0)).normalized();
                    let across = along * area.size().length() * 2.0;
                    let at = place.to_screen(at);
                    // Crosses the visible part, however far the handle is away.
                    let near = area.center() - at;
                    let middle = at + along * near.dot(along);
                    line(vec![middle - across, middle + across], width);
                }
            }
            Self::Radial {
                center,
                radii,
                angle,
                feather,
            } => {
                let long = f64::from(place.size.max_elem());
                let ellipse = |scale: f64| {
                    let at = |step: i32| {
                        let (sin, cos) = (f64::from(step) * std::f64::consts::TAU / 96.0).sin_cos();
                        let offset = [cos * radii[0], sin * radii[1]].map(|v| v * long * scale);
                        place.to_screen(around(center, offset, angle, place.size))
                    };
                    (0..=96).map(at).collect::<Vec<_>>()
                };
                line(ellipse(1.0), 1.5);
                if feather > 0.0 {
                    line(ellipse(1.0 - feather / 100.0), 0.75);
                }
                let top = self.handle(Handle::Radius(1, -1.0), place);
                line(vec![top, self.handle(Handle::Turn, place)], 0.75);
            }
        }
    }
}

/// Shows the mask of a layer on the photo, and lets the user drag its handles. They are
/// only painted if `visible`, but always there, so that they can be found.
pub fn edit_mask(ui: &Ui, area: Rect, place: &Place, layer: &mut Layer, visible: bool) {
    let shape = &mut layer.mask.shape;
    let id = Id::new(("mask", layer.id));
    let mut responses = Vec::new();
    for handle in shape.handles() {
        let at = shape.handle(*handle, place);
        let rect = Rect::from_center_size(at, Vec2::splat(18.0)).intersect(area);
        if !rect.is_positive() && !ui.ctx().is_being_dragged(id.with(handle.name())) {
            continue;
        }
        let response = ui.interact(rect, id.with(handle.name()), Sense::drag());
        response.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, handle.name()));
        if response.drag_started()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            // The handle does not jump to the pointer.
            ui.data_mut(|d| d.insert_temp(id, at - pointer));
        }
        if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            let offset: Vec2 = ui.data(|d| d.get_temp(id)).unwrap_or_default();
            let even = ui.input(|i| i.modifiers.shift);
            shape.drag(*handle, place.to_photo(pointer + offset), place.size, even);
        }
        let active = response.hovered() || response.dragged();
        if active {
            ui.ctx()
                .set_cursor_icon(match (response.dragged(), handle) {
                    (true, _) => CursorIcon::Grabbing,
                    _ => CursorIcon::Grab,
                });
        }
        responses.push((*handle, active));
    }
    if !visible && !responses.iter().any(|(_, active)| *active) {
        return;
    }
    shape.paint(ui, area, place);
    let painter = ui.painter_at(area);
    for (handle, active) in responses {
        let at = shape.handle(handle, place);
        let color = match active {
            true => theme::accent_on_photo(),
            false => theme::ON_PHOTO,
        };
        painter.circle_filled(at, 6.5, Color32::from_black_alpha(110));
        painter.circle_filled(at, 5.0, color);
    }
}

/// What the user does with the brush at the moment.
#[derive(Default)]
pub struct Painting {
    pub brush: Brush,
    /// The selected one of a mask of colors.
    pub color: usize,
    /// Whether dragging paints in a mask of colors, where it moves the photo otherwise.
    pub in_colors: bool,
    /// The layer of the current stroke.
    layer: Option<LayerId>,
    /// Where the rectangle around an object starts, while it is drawn.
    corner: Option<Pos2>,
    /// An object the user has just selected.
    pub click: Option<Click>,
}

impl Painting {
    /// For another layer or photo.
    pub fn leave_layer(&mut self) {
        (self.color, self.in_colors) = (0, false);
    }

    pub fn can_paint(&self, shape: &Shape) -> bool {
        match shape {
            Shape::Brush(_) => true,
            Shape::Color { .. } => self.in_colors,
            _ => false,
        }
    }

    /// What is left for the view, before `paint`.
    pub fn controls(&self, ui: &Ui) -> Controls {
        ui.input(|i| Controls {
            click: false,
            drag: self.layer.is_none()
                && self.corner.is_none()
                && (moves_photo(i) || !i.pointer.primary_down()),
            wheel: !i.modifiers.shift || self.brush.click,
        })
    }

    /// Adds strokes to the mask of a layer. `response` is the one of the whole view.
    pub fn paint(&mut self, ui: &Ui, response: &Response, place: &Place, layer: &mut Layer) {
        if !self.can_paint(&layer.mask.shape) {
            return;
        }
        let Some(strokes) = layer.mask.shape.strokes_mut() else {
            return;
        };
        if self.layer != Some(layer.id) || self.brush.click {
            self.layer = None;
        }
        if self.brush.click {
            self.select(ui, response, place, layer.id);
            return;
        }
        self.corner = None;
        let is_here = response.is_pointer_button_down_on() || response.clicked();
        let moves_photo = ui.input(moves_photo);
        ui.input(|i| {
            // All of them, as fast strokes would have corners otherwise.
            for event in &i.events {
                match event {
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers,
                    } => {
                        if !pressed {
                            self.layer = None;
                        } else if is_here && !moves_photo {
                            let erase = self.brush.erase != modifiers.command;
                            self.brush.start(strokes, place.to_photo(*pos), erase);
                            self.layer = Some(layer.id);
                        }
                    }
                    Event::PointerMoved(pos) if self.layer.is_some() => {
                        strokes.extend(place.to_photo(*pos), place.size);
                    }
                    Event::MouseWheel {
                        unit,
                        delta,
                        modifiers,
                    } if modifiers.shift && !modifiers.command && response.hovered() => {
                        let steps = match unit {
                            MouseWheelUnit::Point => 0.1,
                            _ => WHEEL_STEP,
                        };
                        // Some systems turn it into horizontal scrolling.
                        self.brush.resize(f64::from(delta.x + delta.y) * steps);
                    }
                    _ => {}
                }
            }
            if !i.pointer.primary_down() {
                self.layer = None;
            }
        });
        let Some(pointer) = response.hover_pos().or(response.interact_pointer_pos()) else {
            return;
        };
        if moves_photo {
            ui.ctx().set_cursor_icon(CursorIcon::Grab);
            return;
        }
        ui.ctx().set_cursor_icon(CursorIcon::None);
        let painter = ui.painter_at(response.rect);
        let ring = |radius: f32, width: f32| {
            let shadow = Stroke::new(width + 2.0, Color32::from_black_alpha(90));
            painter.circle_stroke(pointer, radius, shadow);
            painter.circle_stroke(pointer, radius, Stroke::new(width, theme::ON_PHOTO));
        };
        let radius = self.brush.radius() as f32 * place.long_edge(pointer);
        ring(radius.max(1.0), 1.5);
        let inner = radius * (1.0 - self.brush.softness as f32 / 100.0);
        if inner > 4.0 && inner < radius - 2.0 {
            ring(inner, 0.75);
        }
        // Plus or minus, for painting or erasing.
        let erase = self.brush.erase != ui.input(|i| i.modifiers.command);
        for (width, color) in [
            (3.0_f32, Color32::from_black_alpha(90)),
            (1.0_f32, theme::ON_PHOTO),
        ] {
            let stroke = Stroke::new(width, color);
            painter.line_segment([pointer - vec2(4.0, 0.0), pointer + vec2(4.0, 0.0)], stroke);
            if !erase {
                painter.line_segment([pointer - vec2(0.0, 4.0), pointer + vec2(0.0, 4.0)], stroke);
            }
        }
    }
}

impl Painting {
    /// Notes clicks on objects, and rectangles around them.
    fn select(&mut self, ui: &Ui, response: &Response, place: &Place, layer: LayerId) {
        let (moves_photo, erase) = ui.input(|i| {
            // As it was when the button was released, if that is now.
            let modifiers = i.events.iter().rev().find_map(|event| match event {
                Event::PointerButton { modifiers, .. } => Some(*modifiers),
                _ => None,
            });
            let modifiers = modifiers.unwrap_or(i.modifiers);
            (moves_photo(i), modifiers.command)
        });
        let corners = select_corners(ui, response, place, &mut self.corner);
        if erase && !moves_photo && response.hovered() {
            ui.ctx().set_cursor_icon(CursorIcon::NotAllowed);
        }
        if let Some(corners) = corners {
            self.click = Some(Click {
                layer,
                corners,
                erase,
            });
        }
    }
}

/// Two corners in the photo, from 0 to 1, once the user has drawn a rectangle. The same place twice
/// if it was a click. `corner` is where the rectangle starts.
pub fn select_corners(
    ui: &Ui,
    response: &Response,
    place: &Place,
    start: &mut Option<Pos2>,
) -> Option<[[f64; 2]; 2]> {
    let (moves_photo, origin) = ui.input(|i| (moves_photo(i), i.pointer.press_origin()));
    if response.drag_started_by(PointerButton::Primary) && !moves_photo {
        *start = origin;
    }
    let pointer = response.interact_pointer_pos().or(response.hover_pos());
    let Some(pointer) = pointer else {
        *start = None;
        return None;
    };
    ui.ctx().set_cursor_icon(match moves_photo {
        true => CursorIcon::Grab,
        false => CursorIcon::Crosshair,
    });
    let limited = |at: [f64; 2]| at.map(|v| v.clamp(0.0, 1.0));
    let Some(corner) = *start else {
        let at = place.to_photo(pointer);
        let is_click = response.clicked() && !moves_photo && at == limited(at);
        return is_click.then_some([at; 2]);
    };
    let rect = Rect::from_two_pos(corner, pointer);
    if !response.drag_stopped() {
        let painter = ui.painter_at(response.rect);
        for (width, color) in [
            (3.5_f32, Color32::from_black_alpha(90)),
            (1.5_f32, theme::ON_PHOTO),
        ] {
            let stroke = Stroke::new(width, color);
            painter.rect_stroke(rect, 0.0, stroke, StrokeKind::Middle);
        }
        return None;
    }
    *start = None;
    // The photo may be rotated.
    let places = [
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ]
    .map(|at| limited(place.to_photo(at)));
    let edge = |pick: fn(f64, f64) -> f64| {
        [0, 1].map(|i| {
            let values = places.iter().map(|at| at[i]);
            values.reduce(pick).unwrap_or_default()
        })
    };
    let (min, max) = (edge(f64::min), edge(f64::max));
    // Otherwise, it is next to the photo.
    (min[0] < max[0] && min[1] < max[1]).then_some([min, max])
}

/// Whether a drag moves the photo, although the brush is selected.
pub fn moves_photo(input: &InputState) -> bool {
    input.key_down(Key::Space)
}

/// How much the size of the brush changes with one step of the wheel or a key.
pub const WHEEL_STEP: f64 = 4.0;

/// Until the one of the photo is known.
const USUAL_SIZE: Vec2 = vec2(3.0, 2.0);
/// Of the small pictures of the masks.
pub const PICTURE: Vec2 = vec2(30.0, 20.0);

/// The list of layers, as far as it is not saved.
#[derive(Default)]
pub struct List {
    /// The layer whose name is being changed, the new one, and whether the text field
    /// has been there before.
    renaming: Option<(LayerId, String, bool)>,
    /// Small pictures of painted masks, for this size of the photo.
    pictures: HashMap<LayerId, Raster>,
    size: Vec2,
}

enum Action {
    Select(LayerId),
    Rename(LayerId),
    Toggle(LayerId),
    Remove(LayerId),
}

impl List {
    /// `size` is the one of the photo, once it is loaded.
    pub fn ui(
        &mut self,
        ui: &mut Ui,
        layers: &mut Layers,
        selected: &mut LayerId,
        size: Option<Vec2>,
    ) {
        if !layers.is_empty() {
            self.rows(ui, layers, selected, size.unwrap_or(USUAL_SIZE));
        }
    }

    /// Keeps the pictures of the painted masks up to date.
    fn update_pictures(&mut self, layers: &Layers, size: Vec2) {
        if self.size != size {
            self.size = size;
            self.pictures.clear();
        }
        (self.pictures).retain(|id, _| layers.find(*id).is_some());
        for layer in layers.get() {
            if let Shape::Brush(strokes) = &layer.mask.shape {
                let new = || Raster::new(size, PICTURE_SIZE);
                self.pictures
                    .entry(layer.id)
                    .or_insert_with(new)
                    .update(strokes);
            }
        }
    }

    /// The small picture of a mask; `None` is the background.
    pub fn picture(
        &mut self,
        ui: &Ui,
        rect: Rect,
        layers: &Layers,
        id: LayerId,
        size: Option<Vec2>,
    ) {
        let size = size.unwrap_or(USUAL_SIZE);
        self.update_pictures(layers, size);
        paint_picture(ui, rect, layers.find(id), size, self.pictures.get(&id));
    }

    fn rows(&mut self, ui: &mut Ui, layers: &mut Layers, selected: &mut LayerId, size: Vec2) {
        self.update_pictures(layers, size);
        let mut action = None;
        let area = ScrollArea::vertical()
            .id_salt("layers")
            .max_height(4.0 * ROW_HEIGHT)
            .auto_shrink([false, true]);
        area.show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            for layer in layers.get().iter().rev() {
                if let Some((id, name, started)) = &mut self.renaming
                    && *id == layer.id
                {
                    let field = Id::new("layer name");
                    if !std::mem::replace(started, true) {
                        // Typing replaces the old name.
                        let mut state = TextEdit::load_state(ui.ctx(), field).unwrap_or_default();
                        let end = CCursor::new(name.chars().count());
                        let all = CCursorRange::two(CCursor::new(0), end);
                        state.cursor.set_char_range(Some(all));
                        state.store(ui.ctx(), field);
                        ui.memory_mut(|m| m.request_focus(field));
                    }
                    let edit = TextEdit::singleline(name).id(field);
                    let field = ui.add(edit.desired_width(f32::INFINITY));
                    if field.lost_focus() {
                        let name = name.trim().to_owned();
                        let cancelled = ui.input(|i| i.key_pressed(Key::Escape));
                        action = (!name.is_empty() && !cancelled).then_some(Action::Rename(*id));
                        if action.is_none() {
                            self.renaming = None;
                        }
                        break;
                    }
                    continue;
                }
                ui.push_id(layer.id, |ui| {
                    let picture = self.pictures.get(&layer.id);
                    let is_selected = *selected == layer.id;
                    let (response, wanted) = row(ui, Some(layer), is_selected, size, picture);
                    if response.double_clicked() {
                        self.renaming = Some((layer.id, layer.name.clone(), false));
                    }
                    action = action.take().or(wanted);
                });
            }
            ui.push_id(BACKGROUND, |ui| {
                let (_, wanted) = row(ui, None, *selected == BACKGROUND, size, None);
                action = action.take().or(wanted);
            });
        });
        match action {
            Some(Action::Select(id)) => *selected = id,
            Some(Action::Rename(id)) => {
                if let Some((_, name, _)) = self.renaming.take() {
                    layers.change(id, |layer| layer.name = name.trim().to_owned());
                }
            }
            Some(Action::Toggle(id)) => layers.change(id, |layer| layer.visible ^= true),
            Some(Action::Remove(id)) => {
                layers.remove(id);
                if *selected == id {
                    *selected = BACKGROUND;
                }
            }
            None => {}
        }
    }
}

/// What the user wants from a neural network, or a layer that was added.
pub enum Added {
    Layer(LayerId),
    /// Its colors still have to be picked.
    Color(LayerId),
    Smart(Smart),
}

/// The button to add a layer, only with a plus if it `is_small`. `smart_problem` is why
/// there can be no smart masks.
pub fn add_button(
    ui: &mut Ui,
    layers: &mut Layers,
    size: Option<Vec2>,
    crop: Crop,
    smart_problem: Option<&str>,
    is_small: bool,
) -> Option<Added> {
    const NAME: &str = "+ Add layer";
    let problem = match size {
        None => "No photo",
        Some(_) => "There is no space for more layers",
    };
    let is_possible = size.is_some() && !layers.is_full();
    let mut added = None;
    let button = ui.add_enabled_ui(is_possible, |ui| {
        ui.menu_button(if is_small { "+" } else { NAME }, |ui| {
            for smart in Smart::LAYERS {
                if smart == Smart::Object {
                    ui.separator();
                }
                let button = ui
                    .add_enabled(smart_problem.is_none(), Button::new(smart.title()))
                    .on_hover_text(smart.hint())
                    .on_disabled_hover_text(smart_problem.unwrap_or_default());
                if button.clicked() {
                    added = Some(Added::Smart(smart));
                }
            }
            ui.separator();
            for kind in Kind::ALL {
                if kind == Kind::Brush {
                    ui.separator();
                }
                let button = ui.button(kind.title()).on_hover_text(kind.hint());
                if button.clicked()
                    && let Some(size) = size
                {
                    added = layers.add(kind.new_shape(size, crop)).map(match kind {
                        Kind::Color => Added::Color,
                        _ => Added::Layer,
                    });
                }
            }
        })
    });
    let button = button.inner.response;
    button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, is_possible, NAME));
    if !is_possible {
        button.on_disabled_hover_text(problem);
    } else if is_small {
        button.on_hover_text("Add layer");
    }
    added
}

/// What a neural network does at the moment. Returns whether to stop it.
pub fn smart_status(ui: &mut Ui, status: Status) -> bool {
    let (smart, slow) = match status {
        Status::Idle => return false,
        Status::Downloading(progress) => {
            let text = format!("Downloading… {:.0}%", progress * 100.0);
            return progress_row(ui, progress, text);
        }
        Status::Working { smart, slow } => (smart, slow),
    };
    let text = match smart {
        Smart::Sky => "Finding the sky…",
        Smart::Skin => "Finding the skin…",
        Smart::Eyes => "Finding the eyes…",
        _ => "Finding the subject…",
    };
    let cancel = ui.horizontal(|ui| {
        ui.add(Spinner::new().size(14.0).color(theme::accent()));
        ui.label(RichText::new(text).color(theme::text_dim()));
        let layout = Layout::right_to_left(Align::Center);
        ui.with_layout(layout, |ui| ui.button("Cancel").clicked())
            .inner
    });
    if slow {
        let text = "Takes longer, as the graphics card does not support it";
        ui.label(RichText::new(text).size(12.0).color(theme::text_dim()));
    }
    cancel.inner
}

/// What clicks in the photo should do from now on.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Clicks {
    SelectObjects,
    PickColors,
}

/// What the buttons for clicks in the photo need to know.
pub struct Picks<'a> {
    /// Whether colors for the mask are being picked.
    pub is_active: bool,
    /// Why that is not possible at the moment.
    pub problem: Option<&'static str>,
    /// The same for selecting objects.
    pub smart_problem: Option<&'a str>,
}

/// What the user does about the people in the photo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Choice {
    Everyone,
    Cancel,
}

/// While the user has to choose one of several people in the photo. `faces` is how many there are,
/// and `everyone` tells what happens if all of them are chosen.
pub fn choose_person(ui: &mut Ui, faces: usize, everyone: &str) -> Option<Choice> {
    let text = match faces {
        0 => "No face was found. Drag a rectangle around the skin.",
        _ => "Click a face, or drag a rectangle around a face or a whole person.",
    };
    ui.label(RichText::new(text).color(theme::text_dim()));
    ui.horizontal(|ui| {
        let everyone = ui
            .add_enabled(faces > 0, Button::new("Everyone"))
            .on_hover_text(everyone);
        if everyone.clicked() {
            return Some(Choice::Everyone);
        }
        ui.button("Cancel").clicked().then_some(Choice::Cancel)
    })
    .inner
}

/// What belongs to the layer itself, and not to one of its tools. `photo` is its
/// size and crop, once it is loaded.
pub fn settings(
    ui: &mut Ui,
    layers: &mut Layers,
    id: LayerId,
    photo: Option<(Vec2, Crop)>,
    show_mask: &mut bool,
    painting: &mut Painting,
    picks: &Picks,
) -> Option<Clicks> {
    let smart_problem = picks.smart_problem;
    let mut wanted = None;
    ui.spacing_mut().item_spacing.y = 6.0;
    ui.separator();
    let row = ui.horizontal(|ui| {
        // As high as the buttons, to be in line with them.
        ui.set_min_height(26.0);
        if ui.available_width() < 270.0 {
            ui.spacing_mut().item_spacing.x = 2.0;
        } else {
            ui.label("Mask");
        }
        layers.change(id, |layer| {
            let shape = &mut layer.mask.shape;
            let current = shape.kind();
            for kind in Kind::ALL {
                let button = Button::new(kind.name()).selected(current == kind);
                let clicked = ui.add_enabled(photo.is_some(), button).clicked();
                if let Some((size, crop)) = photo
                    && clicked
                    && current != kind
                {
                    *shape = shape.switched(kind, size, crop);
                    painting.leave_layer();
                    if kind == Kind::Color && picks.problem.is_none() {
                        wanted = Some(Clicks::PickColors);
                    }
                }
            }
        });
    });
    if layers.get().len() > 1 {
        let right = pos2(ui.max_rect().right(), row.response.rect.center().y);
        for (name, up, from_right) in [("Move up", true, 37.0), ("Move down", false, 13.0)] {
            let center = right - vec2(from_right, 0.0);
            if move_button(ui, center, name, up, layers.neighbor(id, up).is_some()) {
                layers.shift(id, up);
            }
        }
    }
    layers.change(id, |layer| {
        SettingSlider::new(&mut layer.opacity, 0.0..=100.0, "Opacity")
            .default(100.0)
            .one_row(ui);
        if let Shape::Radial { feather, .. } = &mut layer.mask.shape {
            SettingSlider::new(feather, 0.0..=100.0, "Feather")
                .default(NEW_FEATHER)
                .one_row(ui);
        }
        match &mut layer.mask.shape {
            Shape::Brush(strokes) => {
                ui.horizontal(|ui| {
                    // Without the area below the eyes, nothing would be left.
                    for part in [Part::Face, Part::Body] {
                        if let Some(mut shown) = strokes.shows(part)
                            && ui.checkbox(&mut shown, part.name()).changed()
                        {
                            strokes.show(part, shown);
                        }
                    }
                });
                if brush_settings(ui, &mut painting.brush, None, strokes, smart_problem) {
                    wanted = Some(Clicks::SelectObjects);
                }
            }
            Shape::Color { colors, strokes } => {
                if color_settings(ui, colors, painting, picks) {
                    wanted = Some(Clicks::PickColors);
                }
                let (brush, in_colors) = (&mut painting.brush, &mut painting.in_colors);
                if brush_settings(ui, brush, Some(in_colors), strokes, smart_problem) {
                    wanted = Some(Clicks::SelectObjects);
                }
            }
            _ => {}
        }
        ui.horizontal(|ui| {
            ui.checkbox(&mut layer.mask.inverted, "Invert mask");
            ui.checkbox(show_mask, "Show mask").on_hover_text("M");
        });
    });
    wanted
}

/// The colors of a mask, and the range of the selected one. Returns whether to start or stop
/// picking colors.
fn color_settings(
    ui: &mut Ui,
    colors: &mut Vec<ColorEdit>,
    painting: &mut Painting,
    picks: &Picks,
) -> bool {
    const SWATCH: f32 = 20.0;
    let mut pick = false;
    painting.color = painting.color.min(colors.len().saturating_sub(1));
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let button = Button::new("Pick mask color").selected(picks.is_active);
        pick = ui
            .add_enabled(picks.problem.is_none(), button)
            .on_hover_text("Click a color in the photo to add it to the mask")
            .on_disabled_hover_text(picks.problem.unwrap_or_default())
            .clicked();
        for (i, color) in colors.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(Vec2::splat(SWATCH), Sense::click());
            let is_selected = painting.color == i;
            response.widget_info(|| {
                let name = format!("Mask color {}", i + 1);
                WidgetInfo::selected(WidgetType::SelectableLabel, true, is_selected, name)
            });
            if response.clicked() {
                // Its range is hidden while painting.
                (painting.color, painting.in_colors) = (i, false);
            }
            let border = match is_selected {
                true => Stroke::new(2.0_f32, theme::accent()),
                false => Stroke::new(1.0_f32, theme::outline()),
            };
            let rect = rect.shrink(2.0);
            ui.painter()
                .rect(rect, 3.0, color.swatch(), border, StrokeKind::Outside);
        }
        if !colors.is_empty()
            && ui
                .button("Remove color")
                .on_hover_text("Remove the selected color from the mask")
                .clicked()
        {
            colors.remove(painting.color);
            painting.color = painting.color.min(colors.len().saturating_sub(1));
        }
    });
    if picks.is_active {
        let hint = "Click the photo. Shift-click picks several colors.";
        ui.label(RichText::new(hint).color(theme::text_dim()).size(11.0));
    }
    // The wheel is large, and nobody needs it while painting.
    if !painting.in_colors
        && let Some(color) = colors.get_mut(painting.color)
    {
        ui.push_id(("mask color", painting.color), |ui| {
            color_editor::range_ui(ui, color, |_, _| {});
        });
    }
    pick
}

/// Returns whether clicks should select objects from now on. With `in_colors`, the brush can
/// also be turned off.
fn brush_settings(
    ui: &mut Ui,
    brush: &mut Brush,
    mut in_colors: Option<&mut bool>,
    strokes: &mut Strokes,
    smart_problem: Option<&str>,
) -> bool {
    let usual = Brush::default();
    let can_turn_off = in_colors.is_some();
    let is_on = in_colors.as_deref().is_none_or(|on| *on);
    let is_painting = is_on && !brush.click;
    for (value, default, name) in [
        (&mut brush.size, usual.size, "Size"),
        (&mut brush.softness, usual.softness, "Softness"),
        (&mut brush.strength, usual.strength, "Strength"),
    ] {
        if !is_on {
            break;
        }
        ui.add_enabled_ui(is_painting, |ui| {
            SettingSlider::new(value, 0.0..=100.0, name)
                .default(default)
                .one_row(ui);
        });
    }
    let mut wants_click = false;
    ui.horizontal(|ui| {
        if ui.available_width() < 270.0 {
            ui.spacing_mut().item_spacing.x = 2.0;
        }
        for (name, erase) in [("Paint", false), ("Erase", true)] {
            let button = Button::new(name).selected(is_painting && brush.erase == erase);
            if ui.add(button).on_hover_text("E").clicked() {
                let was_active = is_painting && brush.erase == erase;
                (brush.erase, brush.click) = (erase, false);
                if let Some(on) = &mut in_colors {
                    **on = !was_active;
                }
            }
        }
        wants_click = ui
            .add_enabled(
                smart_problem.is_none(),
                Button::new("Select").selected(is_on && brush.click),
            )
            .on_hover_text(
                "Click an object, or drag a rectangle around it. With Ctrl, it is taken away",
            )
            .on_disabled_hover_text(smart_problem.unwrap_or_default())
            .clicked();
        if wants_click
            && is_on
            && brush.click
            && let Some(on) = &mut in_colors
        {
            **on = false;
            wants_click = false;
        }
        let name = match can_turn_off {
            true => "Clear strokes",
            false => "Clear mask",
        };
        let clear = ui.add_enabled(!strokes.is_empty(), Button::new(name));
        if clear.clicked() {
            *strokes = Strokes::default();
        }
    });
    wants_click
}

/// An arrow that moves the layer in the list. Returns whether it was clicked.
fn move_button(ui: &mut Ui, center: Pos2, name: &str, up: bool, possible: bool) -> bool {
    // Takes no space of its own.
    let mut ui = ui.new_child(UiBuilder::new());
    if !possible {
        ui.disable();
    }
    let (response, color) = icon_area(&ui, center, name, name, false);
    let tip = if up { -2.5 } else { 2.5 };
    let arrow = [vec2(-5.0, -tip), vec2(0.0, tip), vec2(5.0, -tip)];
    let arrow = arrow.map(|point| center + point).to_vec();
    ui.painter()
        .add(Paint::line(arrow, Stroke::new(1.5_f32, color)));
    response.clicked()
}

const ROW_HEIGHT: f32 = 28.0;
/// Long edge of the small pictures of painted masks.
const PICTURE_SIZE: usize = 60;
const NEW_FEATHER: f64 = 50.0;

fn in_photo(crop: Crop, size: Vec2, x: f32, y: f32) -> [f64; 2] {
    let place = crop.to_photo(vec2(x, y), size);
    [place.x, place.y].map(|v| round(f64::from(v)))
}

/// Starts at the top, as it is mostly used for the sky.
fn new_linear(size: Vec2, crop: Crop) -> Shape {
    Shape::Linear {
        from: in_photo(crop, size, 0.5, 0.25),
        to: in_photo(crop, size, 0.5, 0.75),
    }
}

fn new_radial(size: Vec2, crop: Crop) -> Shape {
    let radius = f64::from(crop.size(size).min_elem() / size.max_elem()) * 0.3;
    Shape::Radial {
        center: in_photo(crop, size, 0.5, 0.5),
        radii: [round(radius.max(RADII[0])); 2],
        angle: 0.0,
        feather: NEW_FEATHER,
    }
}

/// One entry of the list; `None` is the background.
fn row(
    ui: &mut Ui,
    layer: Option<&Layer>,
    is_selected: bool,
    size: Vec2,
    painted: Option<&Raster>,
) -> (Response, Option<Action>) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW_HEIGHT), Sense::click());
    let id = layer.map_or(BACKGROUND, |layer| layer.id);
    let name = layer.map_or("Background", |layer| &layer.name);
    response.widget_info(|| {
        let label = match layer {
            Some(_) => format!("Layer: {name}"),
            None => name.to_owned(),
        };
        WidgetInfo::selected(WidgetType::SelectableLabel, true, is_selected, label)
    });
    if is_selected {
        ui.painter()
            .rect_filled(rect, 5.0, theme::accent().gamma_multiply(0.22));
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5.0, theme::outline());
    }
    let mut action = response.clicked().then_some(Action::Select(id));

    let picture = Rect::from_min_size(rect.min + vec2(32.0, 4.0), PICTURE);
    let is_visible = layer.is_none_or(|layer| layer.visible);
    paint_picture(ui, picture, layer, size, painted);

    let color = if is_visible {
        theme::text()
    } else {
        theme::text_dim()
    };
    let room = Rect::from_min_max(
        pos2(picture.right() + 10.0, rect.top()),
        pos2(rect.right() - 82.0, rect.bottom()),
    );
    let text = egui_label(ui, name, 13.0, color, room.width());
    let at = pos2(room.left(), rect.center().y - text.size().y / 2.0);
    ui.painter().galley(at, text, color);

    let Some(layer) = layer else {
        let kind = egui_label(ui, "Whole photo", 11.0, theme::text_dim(), 80.0);
        let at = rect.right_center() - vec2(kind.size().x + 8.0, kind.size().y / 2.0);
        ui.painter().galley(at, kind, theme::text_dim());
        return (response, action);
    };
    let kind = egui_label(
        ui,
        layer.mask.shape.kind().name(),
        11.0,
        theme::text_dim(),
        60.0,
    );
    let at = rect.right_center() - vec2(kind.size().x + 30.0, kind.size().y / 2.0);
    ui.painter().galley(at, kind, theme::text_dim());

    let center = rect.left_center() + vec2(15.0, 0.0);
    let hint = match layer.visible {
        true => "Hide the layer",
        false => "Show the layer",
    };
    let (eye, color) = icon_area(ui, center, &format!("{hint}: {name}"), hint, !layer.visible);
    paint_eye(ui, center, color, !layer.visible);
    if eye.clicked() {
        action = Some(Action::Toggle(id));
    }
    let center = rect.right_center() - vec2(13.0, 0.0);
    let label = format!("Remove layer: {name}");
    let (remove, color) = icon_area(ui, center, &label, "Remove", false);
    for side in [-1.0, 1.0] {
        let reach = vec2(3.5, 3.5 * side);
        let line = [center - reach, center + reach];
        ui.painter().line_segment(line, Stroke::new(1.5_f32, color));
    }
    if remove.clicked() {
        action = Some(Action::Remove(id));
    }
    (response, action)
}

fn paint_picture(ui: &Ui, rect: Rect, layer: Option<&Layer>, size: Vec2, painted: Option<&Raster>) {
    match layer {
        Some(layer) => paint_mask(ui, rect, &layer.mask, size, painted),
        None => {
            ui.painter().rect_filled(rect, 2.0, Color32::WHITE);
        }
    }
    let border = Stroke::new(1.0_f32, theme::outline());
    ui.painter()
        .rect_stroke(rect, 2.0, border, StrokeKind::Outside);
}

/// One line that ends with … if there is not enough room.
pub fn egui_label(
    ui: &Ui,
    text: &str,
    size: f32,
    color: Color32,
    width: f32,
) -> Arc<eframe::egui::Galley> {
    let text = RichText::new(text).size(size).color(color);
    eframe::egui::WidgetText::from(text).into_galley(
        ui,
        Some(eframe::egui::TextWrapMode::Truncate),
        width,
        eframe::egui::TextStyle::Body,
    )
}

/// A small picture of the mask: white is where the layer changes the photo. A mask of colors
/// shows these instead.
fn paint_mask(ui: &Ui, rect: Rect, mask: &Mask, size: Vec2, painted: Option<&Raster>) {
    if let Shape::Color { colors, .. } = &mask.shape {
        ui.painter().rect_filled(rect, 2.0, Color32::BLACK);
        let width = rect.width() / colors.len().max(1) as f32;
        for (i, color) in colors.iter().enumerate() {
            let left = rect.left() + i as f32 * width;
            let part = Rect::from_min_size(pos2(left, rect.top()), vec2(width, rect.height()));
            ui.painter().rect_filled(part, 0.0, color.swatch());
        }
        return;
    }
    // As many as there are points on the screen.
    const COLUMNS: u32 = 30;
    const ROWS: u32 = 20;
    let painted = painted.map(|raster| (raster.size(), raster.pixels(raster.whole())));
    let in_painted = |at: [f64; 2]| {
        let Some(([width, height], pixels)) = &painted else {
            return 0.0;
        };
        let column = ((at[0] * *width as f64) as usize).min(width - 1);
        let row = ((at[1] * *height as f64) as usize).min(height - 1);
        let weight = f64::from(pixels[row * width + column]) / 255.0;
        if mask.inverted { 1.0 - weight } else { weight }
    };
    let mut mesh = Mesh::default();
    for y in 0..=ROWS {
        for x in 0..=COLUMNS {
            let at = [
                f64::from(x) / f64::from(COLUMNS),
                f64::from(y) / f64::from(ROWS),
            ];
            let weight = mask.weight(at, size).unwrap_or_else(|| in_painted(at));
            let light = (weight * 255.0) as u8;
            let place = rect.lerp_inside(vec2(at[0] as f32, at[1] as f32));
            mesh.colored_vertex(place, Color32::from_gray(light));
        }
    }
    for y in 0..ROWS {
        for x in 0..COLUMNS {
            let i = y * (COLUMNS + 1) + x;
            mesh.add_triangle(i, i + 1, i + COLUMNS + 1);
            mesh.add_triangle(i + 1, i + COLUMNS + 1, i + COLUMNS + 2);
        }
    }
    ui.painter().add(Paint::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: Vec2 = vec2(6000.0, 4000.0);
    const RADIAL: Shape = Shape::Radial {
        center: [0.5, 0.5],
        radii: [0.2, 0.1],
        angle: 0.0,
        feather: 50.0,
    };

    fn weight(shape: &Shape, x: f64, y: f64) -> f64 {
        let mask = Mask {
            shape: shape.clone(),
            inverted: false,
        };
        let inverted = Mask {
            inverted: true,
            ..mask.clone()
        };
        let weight = mask.weight([x, y], SIZE).unwrap();
        assert!((inverted.weight([x, y], SIZE).unwrap() - 1.0 + weight).abs() < 1e-9);
        weight
    }

    #[test]
    fn only_later_curves_are_left_out() {
        let mut values = UNEDITED;
        values.curves = [Curve::from_points(&[[0.0, 10.0], [100.0, 100.0]]).unwrap(); 4];
        let mut stack = Stack::from(values);
        let ids = [0, 1, 2].map(|_| stack.layers.add(RADIAL).unwrap());
        for id in ids {
            stack.layers.change(id, |layer| layer.values = values);
        }
        // How many curves are left in the background and in each layer.
        let left = |id, color| {
            let before = stack.before_curve(id, color);
            [BACKGROUND, ids[0], ids[1], ids[2]].map(|id| {
                let curves = before.values(id).unwrap().curves;
                curves.iter().filter(|c| **c != Curve::NEUTRAL).count()
            })
        };
        assert_eq!(left(BACKGROUND, 0), [0, 0, 0, 0]);
        assert_eq!(left(BACKGROUND, 2), [1, 0, 0, 0]);
        assert_eq!(left(ids[1], 0), [4, 4, 0, 0]);
        assert_eq!(left(ids[1], 3), [4, 4, 1, 0]);
    }

    #[test]
    fn masks_fade_out_where_they_should() {
        let close = |a: f64, b: f64| assert!((a - b).abs() < 1e-6, "{a} {b}");
        let linear = Shape::Linear {
            from: [0.5, 0.2],
            to: [0.5, 0.6],
        };
        for (y, expected) in [(0.0, 1.0), (0.2, 1.0), (0.4, 0.5), (0.6, 0.0), (1.0, 0.0)] {
            close(weight(&linear, 0.1, y), expected);
            close(weight(&linear, 0.9, y), expected);
        }
        // Radii are parts of the long edge: 1200 and 600 pixels.
        for (x, y, expected) in [
            (0.5, 0.5, 1.0),
            (0.6, 0.5, 1.0),
            (0.65, 0.5, 0.5),
            (0.7, 0.5, 0.0),
            (0.5, 0.6125, 0.5),
            (0.5, 0.65, 0.0),
        ] {
            close(weight(&RADIAL, x, y), expected);
        }
        let Shape::Radial {
            center,
            radii,
            feather,
            ..
        } = RADIAL
        else {
            unreachable!()
        };
        let turned = Shape::Radial {
            center,
            radii,
            angle: 90.0,
            feather,
        };
        close(weight(&turned, 0.5, 0.5 + 900.0 / 4000.0), 0.5);
        close(weight(&turned, 0.6, 0.5), 0.0);
        // Nothing breaks if both ends are at the same place.
        let point = Shape::Linear {
            from: [0.5; 2],
            to: [0.5; 2],
        };
        assert!(weight(&point, 0.3, 0.3).is_finite());
    }

    #[test]
    fn handles_follow_the_pointer_in_rotated_crops() {
        let crop = Crop {
            rect: Rect::from_min_max(pos2(0.2, 0.3), pos2(0.8, 0.7)),
            angle: 12.0,
            ..Crop::WHOLE
        };
        let rect = Rect::from_min_size(pos2(300.0, 50.0), vec2(900.0, 400.0));
        let place = Place::new(rect, SIZE, crop);
        let linear = new_linear(SIZE, crop);
        // New masks are upright in the crop.
        let from = linear.handle(Handle::From, &place);
        assert!((from - rect.lerp_inside(vec2(0.5, 0.25))).length() < 0.1);
        let turned = Shape::Radial {
            center: [0.45, 0.5],
            radii: [0.2, 0.1],
            angle: 30.0,
            feather: 20.0,
        };
        for mut shape in [linear, turned] {
            for handle in shape.handles() {
                let before = shape.handle(*handle, &place);
                let same = shape.clone();
                shape.drag(*handle, place.to_photo(before), SIZE, false);
                let after = shape.handle(*handle, &place);
                assert!((after - before).length() < 0.1, "{handle:?}");
                shape = same;
                // Radii only follow along their axis.
                let middle = shape.handle(Handle::Middle, &place);
                let target = match handle {
                    Handle::Radius(..) => before + (before - middle) * 0.3,
                    _ => before + vec2(30.0, -20.0),
                };
                shape.drag(*handle, place.to_photo(target), SIZE, false);
                let moved = shape.handle(*handle, &place);
                if *handle == Handle::Turn {
                    let (a, b) = (moved - middle, target - middle);
                    assert!((a.angle() - b.angle()).abs() < 0.01);
                } else {
                    assert!((moved - target).length() < 0.1, "{handle:?}");
                }
            }
        }
    }

    #[test]
    fn both_radii_can_keep_their_ratio() {
        let mut shape = RADIAL;
        shape.drag(Handle::Radius(0, 1.0), [0.9, 0.5], SIZE, true);
        let Shape::Radial { radii, .. } = shape else {
            unreachable!()
        };
        assert!((radii[0] - 0.4).abs() < 1e-4 && (radii[1] - 0.2).abs() < 1e-4);
    }

    #[test]
    fn switching_the_kind_of_mask_keeps_its_place() {
        for (from, to) in [([0.5, 0.25], [0.5, 0.75]), ([0.7, 0.4], [0.2, 0.6])] {
            let linear = Shape::Linear { from, to };
            let radial = linear.switched(Kind::Radial, SIZE, Crop::WHOLE);
            let Shape::Radial { center, .. } = radial else {
                panic!("{radial:?}")
            };
            assert!((0..2).all(|i| (center[i] - (from[i] + to[i]) / 2.0).abs() < 1e-4));
            let Shape::Linear { from: a, to: b } = radial.switched(Kind::Linear, SIZE, Crop::WHOLE)
            else {
                panic!("not linear")
            };
            for i in 0..2 {
                assert!((a[i] - from[i]).abs() < 1e-4, "{a:?} {from:?}");
                assert!((b[i] - to[i]).abs() < 1e-4, "{b:?} {to:?}");
            }
            let brush = radial.switched(Kind::Brush, SIZE, Crop::WHOLE);
            assert_eq!(brush, Shape::Brush(Strokes::default()));
            let again = brush.switched(Kind::Linear, SIZE, Crop::WHOLE);
            assert_eq!(again, new_linear(SIZE, Crop::WHOLE));
        }
    }

    #[test]
    fn layers_keep_their_ids_when_they_move() {
        let mut layers = Layers::default();
        let ids = [(); 3].map(|()| layers.add(RADIAL).unwrap());
        let order = |layers: &Layers| layers.get().iter().map(|l| l.id).collect::<Vec<_>>();
        assert!(!ids.contains(&BACKGROUND));
        layers.shift(ids[0], true);
        assert_eq!(order(&layers), [ids[1], ids[0], ids[2]]);
        layers.shift(ids[2], true);
        layers.shift(ids[1], false);
        assert_eq!(order(&layers), [ids[1], ids[0], ids[2]]);
        layers.remove(ids[0]);
        let new = layers.add(RADIAL).unwrap();
        assert!(![ids[1], ids[2]].contains(&new));
        assert_eq!(layers.find(new).unwrap().name, "Layer 1");
        while layers.add(RADIAL).is_some() {}
        assert_eq!(layers.get().len(), MAX_LAYERS);
    }

    #[test]
    fn copies_are_shared_until_something_changes() {
        let mut layers = Layers::default();
        let id = layers.add(RADIAL).unwrap();
        let copy = layers.clone();
        layers.change(id, |layer| layer.opacity = 100.0);
        assert!(Arc::ptr_eq(&layers.0, &copy.0));
        layers.change(id, |layer| layer.opacity = 50.0);
        assert_eq!(copy.find(id).unwrap().opacity, 100.0);
        assert_ne!(layers, copy);
    }

    #[test]
    fn hidden_layers_need_nothing() {
        let mut stack = Stack::from(UNEDITED);
        let id = stack.layers.add(RADIAL).unwrap();
        assert!(!stack.uses(3));
        stack.layers.change(id, |layer| layer.values[3] = 10.0);
        assert!(stack.uses(3));
        stack.layers.change(id, |layer| layer.visible = false);
        assert!(!stack.uses(3));
    }

    #[test]
    fn places_and_sizes_follow_the_perspective() {
        let crop = Crop {
            rect: Rect::from_min_max(pos2(0.1, 0.1), pos2(0.9, 0.9)),
            perspective: crate::perspective::Perspective {
                vertical: 25.0,
                ..Crop::WHOLE.perspective
            },
            ..Crop::WHOLE
        };
        let rect = Rect::from_min_size(pos2(300.0, 50.0), vec2(900.0, 600.0));
        let place = Place::new(rect, SIZE, crop);
        let (top, bottom) = (pos2(500.0, 100.0), pos2(500.0, 600.0));
        for at in [top, bottom] {
            assert!((place.to_screen(place.to_photo(at)) - at).length() < 0.1);
        }
        // The top was further away, so it is enlarged. In the middle, it is about the same.
        assert!(place.long_edge(top) > 1.3 * place.long_edge(bottom));
        let flat = Place::new(
            rect,
            SIZE,
            Crop {
                perspective: Crop::WHOLE.perspective,
                ..crop
            },
        );
        let middle = place.to_screen([0.5, 0.5]);
        let ratio = place.long_edge(middle) / flat.long_edge(middle);
        assert!((0.9..1.3).contains(&ratio), "{ratio}");
    }
}
