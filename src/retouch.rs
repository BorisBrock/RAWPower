//! The tool that removes dust, pimples, scratches and the like: its panel, and what the
//! mouse does in the photo. `heal` calculates the result, and `retoucher` when.

use std::sync::Arc;

use eframe::egui::{
    Button, Color32, CursorIcon, Event, Frame, Key, Margin, Modifiers, MouseWheelUnit, Painter,
    PointerButton, Pos2, Rect, Response, RichText, ScrollArea, Spinner, Stroke, Ui, Vec2, vec2,
};

use crate::{
    gpu::GpuPhoto,
    heal::{FAINTEST, Method, RADII, Small, Spot, Spots, UNITS, distance_to_path, to_units},
    layers::{Place, WHEEL_STEP, moves_photo},
    retoucher::{DustCopier, is_dust},
    slider::SettingSlider,
    theme,
    viewer::Controls,
};

/// The dust that is still removed with a sensitivity of 0, in stops.
const STRONGEST: f32 = 0.16;
/// Spots can be grabbed at least this far from their middle, in points.
const GRAB: f32 = 8.0;
/// Shorter movements are clicks, in points.
const CLICK: f32 = 4.0;
/// Distance of the points of a painted line, as a part of the radius.
const SPACING: f64 = 0.25;

/// Where the photo is on the screen, and how it was taken.
pub struct Screen<'a> {
    pub place: Place,
    pub photo: &'a GpuPhoto,
    /// Whether the distortion of the lens is.
    pub corrected: bool,
}

impl Screen<'_> {
    fn to_sensor(&self, at: Pos2) -> [f64; 2] {
        self.photo
            .to_sensor(self.place.to_photo(at), self.corrected)
    }

    fn to_screen(&self, place: [f64; 2]) -> Pos2 {
        let place = self.photo.on_photo(place, self.corrected);
        self.place.to_screen(place)
    }

    /// At a place on the screen.
    fn radius(&self, radius: f64, at: Pos2) -> f32 {
        radius as f32 * self.place.long_edge(at)
    }

    fn is_in_photo(&self, at: Pos2) -> bool {
        let place = self.place.to_photo(at);
        place.iter().all(|v| (0.0..=1.0).contains(v))
    }
}

/// What the user wants, and only the app can do.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Action {
    Done,
    CopyDust,
}

/// As a part of the long edge, for a value of the slider. Finer for small spots.
fn radius(size: f64) -> f64 {
    let part = size / 100.0;
    let radius = RADII[0] + (RADII[1] - RADII[0]) * part * part;
    (radius * UNITS).round() / UNITS
}

/// The other way round.
fn size(radius: f64) -> f64 {
    let part = (radius - RADII[0]) / (RADII[1] - RADII[0]);
    100.0 * part.clamp(0.0, 1.0).sqrt()
}

#[derive(Clone, Debug)]
enum Drag {
    /// A new spot.
    Paint {
        points: Vec<[f64; 2]>,
    },
    /// `last` is where the pointer was before. It starts to move after a short way.
    Move {
        last: Pos2,
        moving: bool,
    },
    MoveSource {
        last: Pos2,
        moving: bool,
    },
}

/// How new spots are, which stays the same for all photos.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Brush {
    pub method: Method,
    /// From 0 to 100.
    pub size: f64,
    pub softness: f64,
}

pub const USUAL: Brush = Brush {
    method: Method::Heal,
    size: 28.0,
    softness: 20.0,
};
pub const USUAL_SENSITIVITY: f64 = 50.0;

pub struct Retouch {
    /// Whether the user is retouching at the moment.
    pub is_open: bool,
    /// Whether the photo is shown so that dust is easy to see.
    pub show_spots: bool,
    pub brush: Brush,
    /// From 0 to 100.
    pub sensitivity: f64,
    /// All others are only about the current photo. A position in its list.
    selected: Option<usize>,
    /// Finds sources, once it is there.
    small: Option<Arc<Small>>,
    drag: Option<Drag>,
    /// Where the last new spot ended, for straight lines.
    last_end: Option<[f64; 2]>,
    /// How often the user looked for dust, and whether the result is still missing.
    searches: u64,
    searching: bool,
    /// All dust in the photo with its strength, if the user has looked for it.
    dust: Option<Vec<(f32, Arc<Spot>)>>,
    /// Which of that the user does not want to be removed.
    dismissed: Vec<Arc<Spot>>,
}

impl Default for Retouch {
    fn default() -> Self {
        Self {
            is_open: false,
            show_spots: false,
            brush: USUAL,
            sensitivity: USUAL_SENSITIVITY,
            selected: None,
            small: None,
            drag: None,
            last_end: None,
            searches: 0,
            searching: false,
            dust: None,
            dismissed: Vec::new(),
        }
    }
}

impl Retouch {
    /// Forgets everything about the last photo.
    pub fn leave_photo(&mut self) {
        *self = Self {
            is_open: self.is_open,
            show_spots: self.show_spots,
            brush: self.brush,
            sensitivity: self.sensitivity,
            searches: self.searches,
            ..Default::default()
        };
    }

    pub fn close(&mut self) {
        self.is_open = false;
        self.show_spots = false;
        self.selected = None;
        self.drag = None;
        self.searching = false;
    }

    /// The list was replaced, for example by undoing something.
    pub fn deselect(&mut self) {
        self.selected = None;
        self.drag = None;
    }

    /// Different for each search; `None` while there is none.
    pub fn search(&self) -> Option<u64> {
        self.searching.then_some(self.searches)
    }

    pub fn needs_small(&self) -> bool {
        self.small.is_none()
    }

    pub fn set_small(&mut self, small: Arc<Small>) {
        self.small = Some(small);
    }

    /// Something went wrong in the background.
    pub fn stop_search(&mut self) {
        self.searching = false;
    }

    /// Removes the dust that was found.
    pub fn use_dust(&mut self, dust: Vec<(f32, Arc<Spot>)>, spots: &mut Spots) {
        if !std::mem::take(&mut self.searching) {
            return;
        }
        // Also what was found before, maybe with another sensitivity.
        *spots = spots.get().iter().filter(|s| !s.found).cloned().collect();
        self.dismissed.clear();
        self.dust = Some(dust);
        self.deselect();
        self.apply_sensitivity(spots);
    }

    /// Adds or removes spots that were found, but never touches those of the user.
    fn apply_sensitivity(&mut self, spots: &mut Spots) {
        let Some(dust) = &self.dust else {
            return;
        };
        let part = self.sensitivity as f32 / 100.0;
        let weakest = STRONGEST * (FAINTEST / STRONGEST).powf(part);
        let (wanted, unwanted): (Vec<_>, Vec<_>) =
            dust.iter().partition(|(strength, _)| *strength >= weakest);
        let unwanted = unwanted.into_iter().map(|(_, spot)| spot.clone()).collect();
        let mut new = spots.without(&unwanted);
        let own: Spots = new.get().iter().filter(|s| !s.found).cloned().collect();
        for (_, spot) in wanted {
            let is_known = new.get().contains(spot) || self.dismissed.contains(spot);
            if !is_known && !own.touch(&spot.path(), 0.0) {
                new.push(Spot::clone(spot));
            }
        }
        if new != *spots {
            *spots = new;
            self.deselect();
        }
    }

    /// Dust that the user changes or deletes does not come back.
    fn dismiss(&mut self, spots: &Spots, index: usize) {
        if let Some(spot) = spots.get().get(index)
            && spot.found
        {
            self.dismissed.push(spot.clone());
        }
    }

    fn delete(&mut self, spots: &mut Spots, index: usize) {
        self.dismiss(spots, index);
        spots.remove(index);
        self.deselect();
    }

    fn change(&mut self, spots: &mut Spots, index: usize, change: impl FnOnce(&mut Spot)) {
        let before = spots.clone();
        spots.change(index, change);
        if *spots != before {
            self.dismiss(&before, index);
        }
    }

    fn selected(&self, spots: &Spots) -> Option<(usize, Arc<Spot>)> {
        let index = self.selected?;
        Some((index, spots.get().get(index)?.clone()))
    }

    /// Uses the next best place that the pixels can come from.
    fn next_source(&mut self, spots: &mut Spots) {
        let (Some((index, spot)), Some(small)) = (self.selected(spots), self.small.clone()) else {
            return;
        };
        let sources = small.sources(&spot, &others(spots, index));
        let current = sources.iter().position(|source| *source == spot.source);
        let next = current.map_or(0, |current| (current + 1) % sources.len());
        self.change(spots, index, |spot| spot.source = sources[next]);
    }

    /// `pressed` tells whether a key without modifiers was. Returns true if the user is
    /// done.
    pub fn keys(&mut self, spots: &mut Spots, mut pressed: impl FnMut(Key) -> bool) -> bool {
        if pressed(Key::V) {
            self.show_spots = !self.show_spots;
        }
        if pressed(Key::N) {
            self.next_source(spots);
        }
        for (key, change) in [
            (Key::OpenBracket, -WHEEL_STEP),
            (Key::CloseBracket, WHEEL_STEP),
        ] {
            if pressed(key) {
                self.resize(change);
            }
        }
        // Both, as laptops do not always have the first one.
        let delete = pressed(Key::Delete) | pressed(Key::Backspace);
        if delete && let Some((index, _)) = self.selected(spots) {
            self.delete(spots, index);
        }
        pressed(Key::Enter) | pressed(Key::Escape)
    }

    fn resize(&mut self, change: f64) {
        self.brush.size = (self.brush.size + change).round().clamp(0.0, 100.0);
    }

    /// What is left for the view, before `interact`.
    pub fn controls(&self, ui: &Ui) -> Controls {
        ui.input(|i| Controls {
            click: false,
            drag: self.drag.is_none() && (moves_photo(i) || !i.pointer.primary_down()),
            wheel: !i.modifiers.shift,
        })
    }

    /// The spot at a place on the screen. The last one is above the others.
    fn spot_at(&self, spots: &Spots, at: Pos2, screen: &Screen) -> Option<usize> {
        let place = screen.to_sensor(at);
        let is_here = |index: &usize| {
            let spot = &spots.get()[*index];
            let reach = spot
                .radius
                .max(f64::from(GRAB / screen.place.long_edge(at)));
            distance_to_path(place, &spot.path()) < reach
        };
        let selected = self.selected.filter(|index| *index < spots.len());
        (selected.into_iter().chain((0..spots.len()).rev())).find(is_here)
    }

    fn is_on_source(&self, spots: &Spots, at: Pos2, screen: &Screen) -> bool {
        self.selected(spots).is_some_and(|(_, spot)| {
            let way = spot.way();
            let place = screen.to_sensor(at);
            let place = [place[0] - way[0], place[1] - way[1]];
            let reach = spot
                .radius
                .max(f64::from(GRAB / screen.place.long_edge(at)));
            distance_to_path(place, &spot.path()) < reach
        })
    }

    fn press(&mut self, spots: &Spots, at: Pos2, modifiers: Modifiers, screen: &Screen) {
        let place = screen.to_sensor(at);
        self.drag = if !modifiers.any() && self.is_on_source(spots, at, screen) {
            Some(Drag::MoveSource {
                last: at,
                moving: false,
            })
        } else if !modifiers.any()
            && let Some(index) = self.spot_at(spots, at, screen)
        {
            self.selected = Some(index);
            Some(Drag::Move {
                last: at,
                moving: false,
            })
        } else if screen.is_in_photo(at) {
            self.selected = None;
            let start = self.last_end.filter(|_| modifiers.shift);
            Some(Drag::Paint {
                points: start.into_iter().chain([place]).collect(),
            })
        } else {
            self.selected = None;
            None
        };
    }

    fn move_to(&mut self, spots: &mut Spots, at: Pos2, screen: &Screen) {
        let place = screen.to_sensor(at);
        let Some(mut drag) = self.drag.take() else {
            return;
        };
        match &mut drag {
            Drag::Paint { points } => {
                let last = points.last().copied().unwrap_or(place);
                let away = (place[0] - last[0]).hypot(place[1] - last[1]);
                if away > SPACING * radius(self.brush.size) {
                    points.push(place);
                }
            }
            Drag::Move { last, moving } | Drag::MoveSource { last, moving } => {
                *moving |= last.distance(at) > CLICK;
                if *moving && let Some(index) = self.selected {
                    let from = screen.to_sensor(*last);
                    let way = [0, 1].map(|i| to_units(place)[i] - to_units(from)[i]);
                    *last = at;
                    let only_source = matches!(drag, Drag::MoveSource { .. });
                    self.change(spots, index, |spot| {
                        for (i, way) in way.into_iter().enumerate() {
                            if only_source {
                                spot.source[i] += way;
                            } else {
                                // The source stays where it is.
                                spot.source[i] -= way;
                                for point in &mut spot.points {
                                    point[i] += way;
                                }
                            }
                        }
                    });
                }
            }
        }
        self.drag = Some(drag);
    }

    fn release(&mut self, spots: &mut Spots) {
        let (Some(Drag::Paint { points }), Some(small)) = (self.drag.take(), &self.small) else {
            return;
        };
        self.last_end = points.last().copied();
        let mut units: Vec<[i32; 2]> = points.into_iter().map(to_units).collect();
        units.dedup();
        let spot = Spot {
            points: units,
            source: [0; 2],
            radius: radius(self.brush.size),
            softness: self.brush.softness,
            strength: 100.0,
            method: self.brush.method,
            found: false,
        };
        let source = small.sources(&spot, spots.get())[0];
        spots.push(Spot { source, ..spot });
        self.selected = Some(spots.len() - 1);
    }

    /// Lets the user add and move spots. `response` is the one of the whole view.
    pub fn interact(
        &mut self,
        ui: &Ui,
        response: &Response,
        area: Rect,
        screen: &Screen,
        spots: &mut Spots,
    ) {
        let is_here = response.is_pointer_button_down_on() || response.clicked();
        let moves_photo = ui.input(moves_photo);
        let is_ready = self.small.is_some();
        ui.input(|i| {
            // All of them, as fast lines would have corners otherwise.
            for event in &i.events {
                match event {
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers,
                    } => {
                        if !pressed {
                            self.release(spots);
                        } else if is_here && !moves_photo && is_ready {
                            self.press(spots, *pos, *modifiers, screen);
                        }
                    }
                    Event::PointerMoved(pos) if self.drag.is_some() => {
                        self.move_to(spots, *pos, screen);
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
                        self.resize(f64::from(delta.x + delta.y) * steps);
                    }
                    _ => {}
                }
            }
            if !i.pointer.primary_down() {
                self.drag = None;
            }
        });
        if response.secondary_clicked()
            && let Some(at) = response.interact_pointer_pos()
            && let Some(index) = self.spot_at(spots, at, screen)
        {
            self.delete(spots, index);
        }
        let pointer = response.hover_pos().or(response.interact_pointer_pos());
        // They would only be in the way of judging the result.
        if ui.rect_contains_pointer(area) || self.drag.is_some() {
            self.paint(ui, area, screen, spots, pointer);
        }
    }

    fn paint(&self, ui: &Ui, area: Rect, screen: &Screen, spots: &Spots, pointer: Option<Pos2>) {
        let painter = ui.painter_at(area);
        let on_screen = |path: &[[f64; 2]]| -> Vec<Pos2> {
            path.iter().map(|place| screen.to_screen(*place)).collect()
        };
        if let Some(Drag::Paint { points }) = &self.drag {
            let points = on_screen(points);
            let radius = screen.radius(radius(self.brush.size), points[points.len() / 2]);
            paint_outline(&painter, &points, radius, theme::ON_PHOTO, false);
            ui.ctx().set_cursor_icon(CursorIcon::None);
            return;
        }
        let selected = self.selected(spots);
        for (index, spot) in spots.get().iter().enumerate() {
            if selected
                .as_ref()
                .is_some_and(|(selected, _)| *selected == index)
            {
                continue;
            }
            let path = on_screen(&spot.path());
            let radius = screen.radius(spot.radius, path[path.len() / 2]);
            let color = theme::ON_PHOTO.gamma_multiply(0.75);
            if Rect::from_points(&path).expand(radius).intersects(area) {
                paint_outline(&painter, &path, radius, color, false);
            }
        }
        if let Some((_, spot)) = &selected {
            let (path, way) = (spot.path(), spot.way());
            let source: Vec<[f64; 2]> = (path.iter())
                .map(|at| [at[0] + way[0], at[1] + way[1]])
                .collect();
            let (path, source) = (on_screen(&path), on_screen(&source));
            let middle = path.len() / 2;
            let color = theme::accent_on_photo();
            let radius = screen.radius(spot.radius, path[middle]);
            let source_radius = screen.radius(spot.radius, source[middle]);
            let line = source[middle] - path[middle];
            if line.length() > 2.0 * radius {
                let way = line.normalized();
                let ends = [
                    path[middle] + way * radius,
                    source[middle] - way * source_radius,
                ];
                painter.line_segment(ends, Stroke::new(1.5_f32, color));
            }
            paint_outline(&painter, &path, radius, color, false);
            paint_outline(&painter, &source, source_radius, color, true);
        }

        let Some(pointer) = pointer.filter(|at| area.contains(*at)) else {
            return;
        };
        let modifiers = ui.input(|i| i.modifiers);
        let cursor = if ui.input(moves_photo) {
            CursorIcon::Grab
        } else if self.small.is_none() {
            CursorIcon::Progress
        } else if self.drag.is_some() {
            CursorIcon::Grabbing
        } else if !modifiers.any()
            && (self.is_on_source(spots, pointer, screen)
                || self.spot_at(spots, pointer, screen).is_some())
        {
            CursorIcon::Grab
        } else if screen.is_in_photo(pointer) {
            let radius = screen.radius(radius(self.brush.size), pointer);
            let mut path = vec![pointer];
            if let Some(end) = self.last_end.filter(|_| modifiers.shift) {
                path.insert(0, screen.to_screen(end));
            }
            paint_outline(&painter, &path, radius, theme::ON_PHOTO, false);
            CursorIcon::None
        } else {
            CursorIcon::Default
        };
        ui.ctx().set_cursor_icon(cursor);
    }

    /// The panel that replaces the other tools. `can_copy` tells whether there are other
    /// photos, and nothing is copied at the moment.
    pub fn ui(&mut self, ui: &mut Ui, spots: &mut Spots, can_copy: bool) -> Option<Action> {
        let dim = |text: &str| RichText::new(text).color(theme::text_dim());
        let mut action = None;
        ui.spacing_mut().item_spacing.y = 10.0;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Retouch").size(16.0));
            if !spots.is_empty() {
                ui.label(dim(&count(spots.len(), "spot")));
            }
            if self.small.is_none() {
                ui.add(Spinner::new().size(14.0).color(theme::accent()));
            }
        });
        ui.label(dim("Click a spot to remove it. Paint over larger ones."));
        ScrollArea::vertical().show(ui, |ui| {
            card(ui, |ui| {
                method_buttons(ui, &mut self.brush.method);
                size_sliders(ui, &mut self.brush.size, &mut self.brush.softness);
            });
            card(ui, |ui| {
                if self.dust_ui(ui, spots, can_copy) {
                    action = Some(Action::CopyDust);
                }
            });
            if let Some((index, spot)) = self.selected(spots) {
                card(ui, |ui| self.selected_ui(ui, spots, index, &spot));
            }
            ui.horizontal(|ui| {
                let size = half_size(ui);
                let reset = ui.add_enabled(!spots.is_empty(), Button::new("Reset").min_size(size));
                if reset.on_hover_text("Remove all spots").clicked() {
                    *spots = Spots::default();
                    self.dust = None;
                    self.dismissed.clear();
                    self.deselect();
                }
                let done = RichText::new("Done").color(theme::on_accent());
                let done = Button::new(done).fill(theme::accent()).min_size(size);
                if ui.add(done).on_hover_text("Enter").clicked() {
                    action = Some(Action::Done);
                }
            });
            let hint = "Drag a spot or its source to move it, and right-click to delete it.\n\
                        Shift+click draws a straight line. Shift+wheel changes the size.\n\
                        Ctrl adds a spot on top of another. Space+drag moves the photo.";
            ui.label(dim(hint).size(11.0));
        });
        action
    }

    /// Returns true if the user wants to copy it.
    fn dust_ui(&mut self, ui: &mut Ui, spots: &mut Spots, can_copy: bool) -> bool {
        ui.label("Dust");
        let wide = vec2(ui.available_width(), 26.0);
        let find = Button::new(match self.searching {
            true => "Looking for dust…",
            false => "Find dust",
        });
        let can_find = self.small.is_some() && !self.searching;
        let hint = "Finds small dark spots in the sky and other smooth areas, and removes them";
        if (ui
            .add_enabled_ui(can_find, |ui| ui.add_sized(wide, find))
            .inner)
            .on_hover_text(hint)
            .clicked()
        {
            self.searching = true;
            self.searches += 1;
        }
        let found = spots.get().iter().filter(|spot| spot.found).count();
        if self.dust.is_some() || found > 0 {
            let text = match found {
                0 => "No dust found".to_owned(),
                found => format!("{} found and removed", count(found, "spot")),
            };
            ui.label(RichText::new(text).color(theme::accent()));
        }
        if self.dust.as_ref().is_some_and(|dust| !dust.is_empty()) {
            let before = self.sensitivity;
            ui.add(
                SettingSlider::new(&mut self.sensitivity, 0.0..=100.0, "Sensitivity")
                    .default(USUAL_SENSITIVITY),
            );
            if self.sensitivity != before {
                self.apply_sensitivity(spots);
            }
        }
        ui.checkbox(&mut self.show_spots, "Show spots")
            .on_hover_text("Makes everything visible that is a bit brighter or darker (V)");
        let is_possible = can_copy && spots.get().iter().any(|spot| is_dust(spot));
        let copy = Button::new("Copy dust to other photos…");
        let hint = "Dust stays in the same place. Each photo is checked first.";
        ui.add_enabled_ui(is_possible, |ui| ui.add_sized(wide, copy))
            .inner
            .on_hover_text(hint)
            .on_disabled_hover_text(hint)
            .clicked()
    }

    fn selected_ui(&mut self, ui: &mut Ui, spots: &mut Spots, index: usize, spot: &Spot) {
        ui.label("Selected spot");
        let mut new = spot.clone();
        method_buttons(ui, &mut new.method);
        let mut size = size(spot.radius).round();
        let before = size;
        ui.push_id("selected", |ui| {
            size_sliders(ui, &mut size, &mut new.softness);
            SettingSlider::new(&mut new.strength, 0.0..=100.0, "Strength")
                .default(100.0)
                .one_row(ui);
        });
        if size != before {
            new.radius = radius(size);
        }
        self.change(spots, index, |spot| {
            let found = spot.found;
            *spot = Spot { found, ..new };
        });
        ui.horizontal(|ui| {
            let half = half_size(ui);
            let source = Button::new("Other source").min_size(half);
            let hint = "Take the pixels from another place (N)";
            if (ui.add_enabled(self.small.is_some(), source))
                .on_hover_text(hint)
                .clicked()
            {
                self.next_source(spots);
            }
            let delete = Button::new("Delete").min_size(half);
            if ui.add(delete).on_hover_text("Delete").clicked() {
                self.delete(spots, index);
            }
        });
    }
}

fn others(spots: &Spots, index: usize) -> Vec<Arc<Spot>> {
    let mut others = spots.get().to_vec();
    others.remove(index);
    others
}

/// Such as "1 spot" or "2 spots".
fn count(count: usize, name: &str) -> String {
    match count {
        1 => format!("1 {name}"),
        _ => format!("{count} {name}s"),
    }
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    Frame::new()
        .fill(theme::panel())
        .stroke(Stroke::new(1.0_f32, theme::outline()))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui);
        });
}

/// Of one of two buttons next to each other.
fn half_size(ui: &Ui) -> Vec2 {
    let width = (ui.available_width() - ui.spacing().item_spacing.x) / 2.0;
    vec2(width.floor(), 28.0)
}

fn method_buttons(ui: &mut Ui, method: &mut Method) {
    ui.horizontal(|ui| {
        let size = half_size(ui);
        for (name, this, hint) in [
            (
                "Heal",
                Method::Heal,
                "Adapts brightness and color to the surroundings: best for nearly everything",
            ),
            (
                "Copy",
                Method::Copy,
                "Copies the source as it is, for edges and patterns",
            ),
        ] {
            let button = Button::new(name).selected(*method == this).min_size(size);
            if ui.add(button).on_hover_text(hint).clicked() {
                *method = this;
            }
        }
    });
}

fn size_sliders(ui: &mut Ui, size: &mut f64, softness: &mut f64) {
    SettingSlider::new(size, 0.0..=100.0, "Size")
        .default(USUAL.size)
        .one_row(ui);
    SettingSlider::new(softness, 0.0..=100.0, "Softness")
        .default(USUAL.softness)
        .one_row(ui);
}

/// The outline of a line with this radius around it. All in points.
fn outline(path: &[Pos2], radius: f32) -> Vec<[Pos2; 2]> {
    /// Long lines do not need all points to be recognized.
    const MOST: usize = 40;
    let count = path.len().min(MOST);
    let path: Vec<Pos2> = (0..count)
        .map(|i| path[i * (path.len() - 1) / (count - 1).max(1)])
        .collect();
    let exact: Vec<[f64; 2]> = (path.iter())
        .map(|at| [f64::from(at.x), f64::from(at.y)])
        .collect();
    let mut pieces = Vec::new();
    let steps = (radius.sqrt() * 6.0).clamp(16.0, 96.0) as usize & !1;
    let around = |step: usize| {
        let angle = step as f32 / steps as f32 * std::f32::consts::TAU;
        Vec2::angled(angle) * radius
    };
    for at in &path {
        pieces.extend((0..steps).map(|i| [*at + around(i), *at + around(i + 1)]));
    }
    for pair in path.windows(2) {
        let way = pair[1] - pair[0];
        let parts = (way.length() / 6.0).ceil().max(1.0);
        for side in [1.0, -1.0] {
            let side = way.normalized().rot90() * radius * side;
            pieces.extend(
                (0..parts as usize)
                    .map(|i| [i, i + 1].map(|i| pair[0] + way * (i as f32 / parts) + side)),
            );
        }
    }
    // What is inside of another part of the line does not belong to the outline.
    let is_outside = |piece: &[Pos2; 2]| {
        let middle = piece[0].lerp(piece[1], 0.5);
        let place = [middle.x, middle.y].map(f64::from);
        distance_to_path(place, &exact) > f64::from(radius) * 0.985 - 0.1
    };
    if path.len() > 1 {
        pieces.retain(is_outside);
    }
    pieces
}

fn paint_outline(painter: &Painter, path: &[Pos2], radius: f32, color: Color32, dashed: bool) {
    let radius = radius.max(2.5);
    // Visible on every photo.
    let shadow = Stroke::new(3.5_f32, Color32::from_black_alpha(80));
    let line = Stroke::new(1.5_f32, color);
    if !dashed && let [at] = path {
        painter.circle_stroke(*at, radius, shadow);
        painter.circle_stroke(*at, radius, line);
        return;
    }
    let mut pieces = outline(path, radius);
    if dashed {
        let mut index = 0;
        pieces.retain(|_| {
            index += 1;
            index % 4 < 2
        });
    }
    for stroke in [shadow, line] {
        for piece in &pieces {
            painter.line_segment(*piece, stroke);
        }
    }
}

/// How far copying dust is, at the bottom of the library. Returns true to end or hide it.
pub fn copy_status(ui: &mut Ui, copier: &DustCopier) -> bool {
    let is_running = copier.done < copier.total;
    let mut clicked = false;
    card(ui, |ui| {
        ui.spacing_mut().item_spacing.y = 6.0;
        let text = match is_running {
            true => format!("Checking for dust: {} of {}", copier.done + 1, copier.total),
            false => match copier.changed {
                0 => "No dust in the other photos".to_owned(),
                changed => format!("Dust removed from {}", count(changed, "photo")),
            },
        };
        ui.label(text);
        if is_running {
            let part = copier.done as f32 / copier.total as f32;
            ui.add(eframe::egui::ProgressBar::new(part).desired_height(6.0));
        }
        let button = Button::new(if is_running { "Stop" } else { "OK" }).small();
        clicked = ui.add(button).clicked();
    });
    clicked
}

#[cfg(test)]
mod tests {
    use eframe::egui::pos2;

    use super::*;

    fn dust(x: i32, strength: f32) -> (f32, Arc<Spot>) {
        let spot = Spot {
            points: vec![[x, 1000]],
            source: [500, 0],
            radius: 0.002,
            softness: 20.0,
            strength: 100.0,
            method: Method::Heal,
            found: true,
        };
        (strength, Arc::new(spot))
    }

    fn places(spots: &Spots) -> Vec<i32> {
        spots.get().iter().map(|spot| spot.points[0][0]).collect()
    }

    #[test]
    fn size_and_radius_fit_together() {
        for value in 0..=100 {
            let value = f64::from(value);
            assert!((size(radius(value)) - value).abs() < 0.5, "{value}");
        }
    }

    #[test]
    fn sensitivity_never_touches_spots_of_the_user() {
        let mut tool = Retouch {
            searching: true,
            ..Default::default()
        };
        let mut spots = Spots::default();
        spots.push(Spot {
            found: false,
            ..Spot::clone(&dust(10_000, 0.0).1)
        });
        let found = vec![
            // At a place where the user has already removed something.
            dust(10_050, 0.9),
            dust(20_000, 0.5),
            dust(30_000, 0.4),
            dust(40_000, 0.1),
            dust(50_000, 0.031),
        ];
        tool.use_dust(found, &mut spots);
        assert_eq!(places(&spots), [10_000, 20_000, 30_000, 40_000]);
        // One is wrong, and another one gets improved.
        tool.delete(&mut spots, 2);
        tool.change(&mut spots, 1, |spot| spot.strength = 50.0);
        for (sensitivity, expected) in [
            (100.0, &[10_000, 20_000, 40_000, 50_000][..]),
            (0.0, &[10_000, 20_000]),
            (50.0, &[10_000, 20_000, 40_000]),
        ] {
            tool.sensitivity = sensitivity;
            tool.apply_sensitivity(&mut spots);
            assert_eq!(places(&spots), expected);
        }
        assert_eq!(spots.get()[1].strength, 50.0);
    }

    #[test]
    fn outlines_do_not_cross_the_line() {
        let path = [pos2(0.0, 0.0), pos2(50.0, 0.0), pos2(50.0, 50.0)];
        let pieces = outline(&path, 10.0);
        let exact = path.map(|at| [f64::from(at.x), f64::from(at.y)]);
        for piece in pieces.iter().flatten() {
            let place = [piece.x, piece.y].map(f64::from);
            assert!(distance_to_path(place, &exact) > 9.0);
        }
        // Around both ends, but not inside of the corner.
        let is_near = |at: Pos2| pieces.iter().any(|piece| piece[0].distance(at) < 3.0);
        assert!(is_near(pos2(-10.0, 0.0)) && is_near(pos2(50.0, 60.0)));
        assert!(!is_near(pos2(50.0, 10.0)));
    }
}
