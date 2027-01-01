//! The tool that removes dust, pimples, scratches and the like: its panel, and what the
//! mouse does in the photo. `heal` calculates the result, and `retoucher` when. Whole objects are
//! removed by a neural network (`remover`).

use std::{
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use eframe::egui::{
    Align2, Button, Color32, CursorIcon, Event, FontId, Frame, Key, Label, Margin, Modifiers,
    MouseWheelUnit, Painter, PointerButton, Pos2, ProgressBar, Rect, Response, RichText,
    ScrollArea, Sense, Spinner, Stroke, StrokeKind, TopBottomPanel, Ui, Vec2, WidgetInfo,
    WidgetType, vec2,
};

use crate::{
    blemishes,
    fill::Fill,
    gpu::GpuPhoto,
    heal::{
        FAINTEST, Finding, Method, Pixels, RADII, Small, Spot, Spots, UNITS, distance_to_path,
        to_units,
    },
    layers::{Choice, Place, WHEEL_STEP, choose_person, moves_photo},
    remover::{Order, Target},
    retoucher::{DustCopier, is_dust},
    slider::SettingSlider,
    smart::Smart,
    theme,
    viewer::Controls,
};

/// The dust that is still removed with a sensitivity of 0, in stops.
const STRONGEST: f32 = 0.16;
/// The same for blemishes, compared with the usual structure of the skin.
const STRONGEST_BLEMISH: f32 = 8.0;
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
    FindBlemishes,
    /// What the user does about several people.
    Choose(Choice),
    /// Of networks.
    Download(Smart),
    CancelDownload(Smart),
}

/// How far the search for blemishes is.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Search {
    #[default]
    Idle,
    /// The user has asked for it.
    Wanted,
    Faces,
    /// There are this many faces, and the user has to choose.
    Choosing(usize),
    /// Somebody has been chosen.
    Skin,
}

/// Whether a network can be used, such as for removing objects.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Removing {
    #[default]
    Unavailable,
    Missing,
    /// From 0 to 1.
    Downloading(f32),
    Ready {
        /// The graphics card cannot be used.
        slow: bool,
    },
}

/// An object that is being removed.
struct Removal {
    /// Also decides how the result looks.
    id: u64,
    target: Target,
    /// This one gets a new result.
    replaces: Option<Arc<Spot>>,
    /// The network sees the photo with these.
    before: Spots,
    /// It has the pixels.
    is_sent: bool,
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
    /// A rectangle around an object, on the screen.
    Select {
        from: Pos2,
        to: Pos2,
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

/// The parts of the panel. The open one decides what the mouse does in the photo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Section {
    Heal,
    Clone,
    /// Finds dust, and heals what the user clicks.
    Spots,
    /// The same for pimples in faces.
    Blemishes,
    /// By a neural network.
    Objects,
}

impl Section {
    pub const ALL: [Self; 5] = [
        Self::Heal,
        Self::Clone,
        Self::Spots,
        Self::Blemishes,
        Self::Objects,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Heal => "Healing",
            Self::Clone => "Cloning",
            Self::Spots => "Spot removal",
            Self::Blemishes => "Skin blemishes",
            Self::Objects => "AI object removal",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Heal => "Repairs pimples, scratches and other small flaws",
            Self::Clone => "Copies another place exactly as it is, for edges and patterns",
            Self::Spots => "Finds and removes dust, also in other photos",
            Self::Blemishes => "Finds and removes pimples in faces, but not moles",
            Self::Objects => "Removes whole objects, and invents what is behind them",
        }
    }
}

/// How new spots are, which stays the same for all photos.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Brush {
    pub section: Section,
    /// From 0 to 100.
    pub size: f64,
    pub softness: f64,
}

pub const USUAL: Brush = Brush {
    section: Section::Heal,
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
    /// Whether objects are painted over instead of selected.
    pub paints_objects: bool,
    /// The sensitivity for blemishes.
    pub blemish_sensitivity: f64,
    /// Set by the app, as is the next one.
    pub removing: Removing,
    /// The same for finding people.
    pub people: Removing,
    pub search_blemishes: Search,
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
    /// The same for blemishes, maybe of several people.
    blemishes: Option<Vec<(f32, Arc<Spot>)>>,
    /// What was found, but the user does not want to be removed.
    dismissed: Vec<Arc<Spot>>,
    removal: Option<Removal>,
}

impl Default for Retouch {
    fn default() -> Self {
        Self {
            is_open: false,
            show_spots: false,
            brush: USUAL,
            sensitivity: USUAL_SENSITIVITY,
            paints_objects: false,
            blemish_sensitivity: USUAL_SENSITIVITY,
            removing: Removing::Unavailable,
            people: Removing::Unavailable,
            search_blemishes: Search::Idle,
            selected: None,
            small: None,
            drag: None,
            last_end: None,
            searches: 0,
            searching: false,
            dust: None,
            blemishes: None,
            dismissed: Vec::new(),
            removal: None,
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
            paints_objects: self.paints_objects,
            blemish_sensitivity: self.blemish_sensitivity,
            removing: self.removing,
            people: self.people,
            searches: self.searches,
            ..Default::default()
        };
    }

    /// The removal of an object goes on.
    pub fn close(&mut self) {
        self.is_open = false;
        self.show_spots = false;
        self.selected = None;
        self.drag = None;
        self.searching = false;
        self.search_blemishes = Search::Idle;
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

    /// Finds sources for spots.
    pub fn small(&self) -> Option<Arc<Small>> {
        self.small.clone()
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
        let is_dust = |spot: &Arc<Spot>| spot.found == Some(Finding::Dust);
        *spots = (spots.get().iter())
            .filter(|spot| !is_dust(spot))
            .cloned()
            .collect();
        self.dismissed.retain(|spot| !is_dust(spot));
        self.dust = Some(dust);
        self.deselect();
        self.apply_sensitivity(spots, Finding::Dust);
    }

    /// Removes the blemishes that were found. What is known already stays, as it may belong to
    /// somebody else, and is not in the photo any more.
    pub fn use_blemishes(&mut self, found: Vec<(f32, Arc<Spot>)>, spots: &mut Spots) {
        if self.search_blemishes != Search::Skin {
            return;
        }
        self.search_blemishes = Search::Idle;
        let known = self.blemishes.get_or_insert_default();
        let old: Spots = known.iter().map(|(_, spot)| spot.clone()).collect();
        known.extend(
            (found.into_iter()).filter(|(_, spot)| {
                !old.touch(&spot.path(), 0.0) && !spots.touch(&spot.path(), 0.0)
            }),
        );
        self.deselect();
        self.apply_sensitivity(spots, Finding::Blemish);
    }

    /// Adds or removes spots that were found, but never touches those of the user.
    fn apply_sensitivity(&mut self, spots: &mut Spots, finding: Finding) {
        let (all, sensitivity, strongest, faintest) = match finding {
            Finding::Dust => (&self.dust, self.sensitivity, STRONGEST, FAINTEST),
            Finding::Blemish => (
                &self.blemishes,
                self.blemish_sensitivity,
                STRONGEST_BLEMISH,
                blemishes::FAINTEST,
            ),
        };
        let Some(all) = all else {
            return;
        };
        let weakest = strongest * (faintest / strongest).powf(sensitivity as f32 / 100.0);
        let (wanted, unwanted): (Vec<_>, Vec<_>) =
            all.iter().partition(|(strength, _)| *strength >= weakest);
        let unwanted = unwanted.into_iter().map(|(_, spot)| spot.clone()).collect();
        let mut new = spots.without(&unwanted);
        let own = new.get().iter().filter(|spot| spot.found.is_none());
        let own: Spots = own.cloned().collect();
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

    /// Something found that the user changes or deletes does not come back.
    fn dismiss(&mut self, spots: &Spots, index: usize) {
        if let Some(spot) = spots.get().get(index)
            && spot.found.is_some()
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

    fn start_removal(&mut self, target: Target, replaces: Option<Arc<Spot>>, before: Spots) {
        if !self.can_remove() {
            return;
        }
        let time = SystemTime::now().duration_since(UNIX_EPOCH);
        self.removal = Some(Removal {
            id: time.map_or(0, |time| time.as_nanos() as u64),
            target,
            replaces,
            before,
            is_sent: false,
        });
    }

    /// One after the other, as the network works for some seconds.
    fn can_remove(&self) -> bool {
        self.removal.is_none() && matches!(self.removing, Removing::Ready { .. })
    }

    /// Whether the user will probably click an object soon.
    pub fn is_selecting_objects(&self) -> bool {
        self.is_open && self.selects_objects() && self.can_remove()
    }

    pub fn is_removing(&self) -> bool {
        self.removal.is_some()
    }

    pub fn stop_removal(&mut self) {
        self.removal = None;
    }

    /// What pixels are needed to remove an object: those with these spots.
    pub fn wanted_pixels(&self) -> Option<(u64, Spots)> {
        let removal = self.removal.as_ref().filter(|removal| !removal.is_sent)?;
        Some((removal.id, removal.before.clone()))
    }

    /// Once they are there.
    pub fn order(&mut self, id: u64, pixels: Arc<Pixels>) -> Option<Order> {
        let removal = self.removal.as_mut().filter(|removal| removal.id == id)?;
        removal.is_sent = true;
        Some(Order {
            id,
            pixels,
            target: removal.target.clone(),
        })
    }

    /// Uses the result of the network.
    pub fn finish_removal(&mut self, id: u64, fill: Arc<Fill>, spots: &mut Spots) {
        let Some(removal) = self.removal.take_if(|removal| removal.id == id) else {
            return;
        };
        let index = match removal.replaces {
            None => {
                spots.push(Spot::from_fill(fill));
                spots.len() - 1
            }
            Some(old) => {
                // It may have been deleted, or changed.
                let is_same = |spot: &Arc<Spot>| spot.fill == old.fill;
                let Some(index) = spots.get().iter().position(is_same) else {
                    return;
                };
                spots.change(index, |spot| {
                    let strength = spot.strength;
                    *spot = Spot {
                        strength,
                        ..Spot::from_fill(fill)
                    };
                });
                index
            }
        };
        if self.is_open {
            self.selected = Some(index);
        }
    }

    /// Uses the next best place that the pixels can come from, or invents something else.
    fn next_source(&mut self, spots: &mut Spots) {
        if let Some((index, spot)) = self.selected(spots)
            && let Some(fill) = &spot.fill
        {
            if !fill.is_lost() {
                let before = spots.get()[..index].iter().cloned().collect();
                self.start_removal(Target::Again(fill.clone()), Some(spot), before);
            }
            return;
        }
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
        let (enter, escape) = (pressed(Key::Enter), pressed(Key::Escape));
        if escape && self.removal.is_some() {
            self.stop_removal();
            return false;
        }
        enter || escape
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
            if let Some(fill) = &spot.fill {
                // Otherwise, nothing in this area could be healed.
                return self.removes_objects() && fill.covers(place);
            }
            let reach = spot
                .radius
                .max(f64::from(GRAB / screen.place.long_edge(at)));
            distance_to_path(place, &spot.path()) < reach
        };
        let selected = self.selected.filter(|index| *index < spots.len());
        (selected.into_iter().chain((0..spots.len()).rev())).find(is_here)
    }

    fn choose(&mut self, section: Section) {
        if self.brush.section != section {
            self.brush.section = section;
            self.deselect();
            // Its checkbox is not there any more.
            self.show_spots = false;
        }
    }

    fn removes_objects(&self) -> bool {
        self.brush.section == Section::Objects
    }

    /// Whether the user can only click or drag rectangles.
    fn selects_objects(&self) -> bool {
        self.removes_objects() && !self.paints_objects
    }

    fn is_on_source(&self, spots: &Spots, at: Pos2, screen: &Screen) -> bool {
        self.selected(spots).is_some_and(|(_, spot)| {
            if spot.fill.is_some() {
                return false;
            }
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
            // A removed object fits only there.
            let can_move = spots.get()[index].fill.is_none();
            can_move.then_some(Drag::Move {
                last: at,
                moving: false,
            })
        } else if screen.is_in_photo(at) {
            self.selected = None;
            if self.removes_objects() && !self.can_remove() {
                return;
            }
            if self.selects_objects() {
                self.drag = Some(Drag::Select { from: at, to: at });
                return;
            }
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
            Drag::Select { to, .. } => *to = at,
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

    fn release(&mut self, spots: &mut Spots, screen: &Screen) {
        let points = match self.drag.take() {
            Some(Drag::Paint { points }) => points,
            Some(Drag::Select { from, to }) => {
                let place = |at| screen.place.to_photo(at).map(|v| v.clamp(0.0, 1.0));
                let corners = match from.distance(to) > CLICK {
                    true => [from.min(to), from.max(to)].map(place),
                    false => [place(from); 2],
                };
                self.start_removal(Target::Object(corners), None, spots.clone());
                return;
            }
            _ => return,
        };
        self.last_end = points.last().copied();
        if self.removes_objects() {
            let target = Target::Path(points, radius(self.brush.size));
            self.start_removal(target, None, spots.clone());
            return;
        }
        let Some(small) = &self.small else {
            return;
        };
        let mut units: Vec<[i32; 2]> = points.into_iter().map(to_units).collect();
        units.dedup();
        let (method, softness) = match self.brush.section {
            Section::Clone => (Method::Copy, self.brush.softness),
            // There is no slider for it.
            Section::Spots | Section::Blemishes => (Method::Heal, USUAL.softness),
            _ => (Method::Heal, self.brush.softness),
        };
        let spot = Spot {
            points: units,
            source: [0; 2],
            radius: radius(self.brush.size),
            softness,
            strength: 100.0,
            method,
            found: None,
            fill: None,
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
                            self.release(spots, screen);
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
        self.paint_removal(ui, area, screen);
        // They would only be in the way of judging the result.
        if ui.rect_contains_pointer(area) || self.drag.is_some() {
            self.paint(ui, area, screen, spots, pointer);
        }
    }

    /// What is being removed.
    fn paint_removal(&self, ui: &Ui, area: Rect, screen: &Screen) {
        let Some(removal) = &self.removal else {
            return;
        };
        let painter = ui.painter_at(area);
        let color = theme::accent_on_photo();
        let middle = match &removal.target {
            Target::Object(corners) => {
                let rect = Rect::from_points(&corners.map(|at| screen.place.to_screen(at)));
                if rect.is_positive() {
                    paint_rect(&painter, rect, color);
                }
                rect.center()
            }
            Target::Path(points, radius) => {
                let path: Vec<Pos2> = points.iter().map(|at| screen.to_screen(*at)).collect();
                let middle = path[path.len() / 2];
                paint_outline(
                    &painter,
                    &path,
                    screen.radius(*radius, middle),
                    color,
                    false,
                );
                middle
            }
            Target::Again(fill) => {
                paint_fill(&painter, fill, screen, color);
                screen.to_screen(fill.circle().0)
            }
        };
        if area.contains(middle) {
            painter.circle_filled(middle, 17.0, Color32::from_black_alpha(140));
            let rect = Rect::from_center_size(middle, Vec2::splat(20.0));
            Spinner::new().color(theme::ON_PHOTO).paint_at(ui, rect);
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
        if let Some(Drag::Select { from, to }) = &self.drag {
            paint_rect(&painter, Rect::from_two_pos(*from, *to), theme::ON_PHOTO);
            ui.ctx().set_cursor_icon(CursorIcon::Crosshair);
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
            let color = theme::ON_PHOTO.gamma_multiply(0.75);
            if let Some(fill) = &spot.fill {
                if self.removes_objects() {
                    paint_fill(&painter, fill, screen, color);
                }
                continue;
            }
            let path = on_screen(&spot.path());
            let radius = screen.radius(spot.radius, path[path.len() / 2]);
            if Rect::from_points(&path).expand(radius).intersects(area) {
                paint_outline(&painter, &path, radius, color, false);
            }
        }
        if let Some((_, spot)) = &selected
            && let Some(fill) = &spot.fill
        {
            paint_fill(&painter, fill, screen, theme::accent_on_photo());
        } else if let Some((_, spot)) = &selected {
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
            let at = self.spot_at(spots, pointer, screen);
            match at.is_some_and(|index| spots.get()[index].fill.is_some()) {
                true => CursorIcon::PointingHand,
                false => CursorIcon::Grab,
            }
        } else if self.removes_objects() && !self.can_remove() {
            match self.removal.is_some() {
                true => CursorIcon::Progress,
                false => CursorIcon::Default,
            }
        } else if self.selects_objects() && screen.is_in_photo(pointer) {
            CursorIcon::Crosshair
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
                ui.label(dim(&count(spots.len(), "place")));
            }
            if self.small.is_none() {
                ui.add(Spinner::new().size(14.0).color(theme::accent()));
            }
        });
        ui.label(dim("Choose a tool, then use it in the photo."));
        // Always in the same place, however long the sections are.
        let end = Frame::new().inner_margin(Margin {
            top: 10,
            ..Margin::ZERO
        });
        TopBottomPanel::bottom("end of retouch")
            .frame(end)
            .show_separator_line(false)
            .show_inside(ui, |ui| {
                ui.horizontal(|ui| {
                    let size = part_size(ui, 2);
                    let reset =
                        ui.add_enabled(!spots.is_empty(), Button::new("Reset").min_size(size));
                    if reset
                        .on_hover_text("Take back all retouching of this photo")
                        .clicked()
                    {
                        *spots = Spots::default();
                        self.dust = None;
                        self.blemishes = None;
                        self.dismissed.clear();
                        self.deselect();
                        self.stop_removal();
                    }
                    let done = RichText::new("Done").color(theme::on_accent());
                    let done = Button::new(done).fill(theme::accent()).min_size(size);
                    if ui.add(done).on_hover_text("Enter").clicked() {
                        action = Some(Action::Done);
                    }
                });
            });
        ScrollArea::vertical().show(ui, |ui| {
            for section in Section::ALL {
                let is_open = self.brush.section == section;
                let is_busy = match section {
                    Section::Spots => self.searching,
                    Section::Blemishes => {
                        use Search::{Faces, Skin, Wanted};
                        matches!(self.search_blemishes, Wanted | Faces | Skin)
                    }
                    Section::Objects => self.removal.is_some(),
                    _ => false,
                };
                let chosen = section_card(ui, section, is_open, is_busy, |ui| match section {
                    Section::Heal | Section::Clone => {
                        ui.label("Click a spot, or paint over it.");
                        size_sliders(ui, &mut self.brush.size, &mut self.brush.softness);
                    }
                    Section::Spots => {
                        if self.dust_ui(ui, spots, can_copy) {
                            action = Some(Action::CopyDust);
                        }
                    }
                    Section::Blemishes => {
                        if let Some(wanted) = self.blemishes_ui(ui, spots) {
                            action = Some(wanted);
                        }
                    }
                    Section::Objects => action = self.removal_ui(ui),
                });
                if chosen {
                    self.choose(section);
                }
            }
            if let Some((index, spot)) = self.selected(spots) {
                card(ui, |ui| self.selected_ui(ui, spots, index, &spot));
            }
            let hint = match (self.removes_objects(), self.paints_objects) {
                (false, _) => {
                    "Drag a spot or its source to move it, and right-click to delete it.\n\
                     Shift+click draws a straight line. Shift+wheel changes the size.\n\
                     Ctrl adds a spot on top of another. Space+drag moves the photo."
                }
                (true, false) => {
                    "Right-click a removed object to bring it back.\n\
                     Space+drag moves the photo."
                }
                (true, true) => {
                    "Right-click a removed object to bring it back.\n\
                     Ctrl paints on top of it. Shift+wheel changes the size.\n\
                     Space+drag moves the photo."
                }
            };
            ui.label(dim(hint).size(11.0));
        });
        action
    }

    /// The settings for removing objects.
    fn removal_ui(&mut self, ui: &mut Ui) -> Option<Action> {
        let dim = |text: &str| RichText::new(text).color(theme::text_dim());
        let wide = vec2(ui.available_width(), 26.0);
        let action = network_ui(ui, self.removing, Smart::Remove);
        if let Removing::Ready { slow } = self.removing {
            ui.horizontal(|ui| {
                let size = part_size(ui, 2);
                for (name, paints, hint) in [
                    ("Select", false, "Finds the object that you click"),
                    ("Paint", true, "Removes everything that you paint over"),
                ] {
                    let button = Button::new(name).min_size(size);
                    let button = button.selected(self.paints_objects == paints);
                    if ui.add(button).on_hover_text(hint).clicked() {
                        self.paints_objects = paints;
                    }
                }
            });
            ui.label(match self.paints_objects {
                false => "Click an object, or drag a rectangle around it.",
                true => "Paint over an object, and over its shadow.",
            });
            if self.paints_objects {
                size_slider(ui, &mut self.brush.size);
            }
            if self.removal.is_some() {
                ui.horizontal(|ui| {
                    ui.add(Spinner::new().size(14.0).color(theme::accent()));
                    ui.label("Removing the object…");
                });
                let stop = ui.add_sized(wide, Button::new("Stop"));
                if stop.on_hover_text("Esc").clicked() {
                    self.stop_removal();
                }
            }
            if slow {
                ui.label(dim(
                    "The graphics card cannot be used, so this takes some minutes.",
                ));
            }
        }
        action
    }

    fn blemishes_ui(&mut self, ui: &mut Ui, spots: &mut Spots) -> Option<Action> {
        let mut action = network_ui(ui, self.people, Smart::Skin);
        if let Search::Choosing(faces) = self.search_blemishes {
            let choice = choose_person(ui, faces, "Look at all faces");
            return choice.map(Action::Choose);
        }
        if matches!(self.people, Removing::Ready { .. }) {
            let is_idle = self.search_blemishes == Search::Idle;
            let find = Button::new(match is_idle {
                true => "Find blemishes",
                false => "Looking for blemishes…",
            });
            let can_find = self.small.is_some() && is_idle;
            let wide = vec2(ui.available_width(), 26.0);
            let hint = "Finds small, red places in the skin of a face, and removes them";
            if (ui
                .add_enabled_ui(can_find, |ui| ui.add_sized(wide, find))
                .inner)
                .on_hover_text(hint)
                .clicked()
            {
                action = Some(Action::FindBlemishes);
            }
        }
        let is_blemish = |spot: &&Arc<Spot>| spot.found == Some(Finding::Blemish);
        let found = spots.get().iter().filter(is_blemish).count();
        if self.blemishes.is_some() || found > 0 {
            let text = match found {
                0 => "No blemishes found".to_owned(),
                found => format!("{} found and removed", count(found, "spot")),
            };
            ui.label(RichText::new(text).color(theme::accent()));
        }
        if self.blemishes.as_ref().is_some_and(|all| !all.is_empty()) {
            let before = self.blemish_sensitivity;
            ui.add(
                SettingSlider::new(&mut self.blemish_sensitivity, 0.0..=100.0, "Sensitivity")
                    .default(USUAL_SENSITIVITY),
            );
            if self.blemish_sensitivity != before {
                self.apply_sensitivity(spots, Finding::Blemish);
            }
        }
        ui.label("Click what is left to remove it as well. Right-click brings something back.");
        size_slider(ui, &mut self.brush.size);
        action
    }

    /// Returns true if the user wants to copy it.
    fn dust_ui(&mut self, ui: &mut Ui, spots: &mut Spots, can_copy: bool) -> bool {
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
        let is_found = |spot: &&Arc<Spot>| spot.found == Some(Finding::Dust);
        let found = spots.get().iter().filter(is_found).count();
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
                self.apply_sensitivity(spots, Finding::Dust);
            }
        }
        ui.label("Click what is left to remove it as well.");
        size_slider(ui, &mut self.brush.size);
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

    fn selected_fill_ui(&mut self, ui: &mut Ui, spots: &mut Spots, index: usize, fill: &Fill) {
        ui.label("Removed object");
        if fill.is_lost() {
            let text = "What was behind it is missing: the file next to the photo is gone.";
            ui.label(RichText::new(text).color(theme::text_dim()));
        } else {
            let mut strength = spots.get()[index].strength;
            ui.push_id("selected", |ui| {
                SettingSlider::new(&mut strength, 0.0..=100.0, "Strength")
                    .default(100.0)
                    .one_row(ui);
            });
            self.change(spots, index, |spot| spot.strength = strength);
        }
        ui.horizontal(|ui| {
            let half = part_size(ui, 2);
            let again = Button::new("Try again").min_size(half);
            let is_possible = self.can_remove() && !fill.is_lost();
            if (ui.add_enabled(is_possible, again))
                .on_hover_text("Invent something else (N)")
                .clicked()
            {
                self.next_source(spots);
            }
            let delete = Button::new("Delete").min_size(half);
            if (ui.add(delete))
                .on_hover_text("Bring the object back")
                .clicked()
            {
                self.delete(spots, index);
            }
        });
    }

    fn selected_ui(&mut self, ui: &mut Ui, spots: &mut Spots, index: usize, spot: &Spot) {
        if let Some(fill) = &spot.fill {
            self.selected_fill_ui(ui, spots, index, fill);
            return;
        }
        ui.label("Selected spot");
        let hint = "Changes only this one, not those you add next";
        ui.label(RichText::new(hint).color(theme::text_dim()).size(11.0));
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
            let half = part_size(ui, 2);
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

/// Lets the user download a network, unless it is ready.
fn network_ui(ui: &mut Ui, state: Removing, smart: Smart) -> Option<Action> {
    let dim = |text: &str| RichText::new(text).color(theme::text_dim());
    let wide = vec2(ui.available_width(), 26.0);
    match state {
        Removing::Unavailable => {
            ui.label(dim("Not available on this computer"));
        }
        Removing::Missing => {
            ui.label(dim("The neural network for this must be downloaded once."));
            if ui.add_sized(wide, Button::new("Download…")).clicked() {
                return Some(Action::Download(smart));
            }
        }
        Removing::Downloading(part) => {
            ui.label(format!("Downloading… {:.0} %", part * 100.0));
            ui.add(ProgressBar::new(part).desired_height(6.0));
            if ui.add_sized(wide, Button::new("Cancel")).clicked() {
                return Some(Action::CancelDownload(smart));
            }
        }
        Removing::Ready { .. } => {}
    }
    None
}

/// Shows the settings of a section only while it is open. Returns whether the user has
/// clicked its title or description.
fn section_card(
    ui: &mut Ui,
    section: Section,
    is_open: bool,
    is_busy: bool,
    settings: impl FnOnce(&mut Ui),
) -> bool {
    let outline = match is_open {
        true => theme::accent(),
        false => theme::outline(),
    };
    outlined_card(ui, outline, |ui| {
        let width = ui.available_width();
        let top = ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            let (row, _) = ui.allocate_exact_size(vec2(width, 20.0), Sense::hover());
            let text = RichText::new(section.description());
            ui.add(Label::new(text.color(theme::text_dim()).size(11.5)).selectable(false));
            row
        });
        let row = top.inner;
        let area = top.response.rect.expand2(vec2(14.0, 8.0));
        let id = ui.id().with(("section", section.name()));
        let response =
            (ui.interact(area, id, Sense::click())).on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::RadioButton, true, is_open, section.name())
        });
        let is_marked = is_open || response.hovered() || response.has_focus();
        let color = match is_marked {
            true => theme::accent(),
            false => theme::text_dim(),
        };
        let circle = row.left_center() + vec2(6.0, 0.0);
        let painter = ui.painter();
        painter.circle_stroke(circle, 5.5, Stroke::new(1.5_f32, color));
        if is_open {
            painter.circle_filled(circle, 3.0, color);
        }
        painter.text(
            row.left_center() + vec2(20.0, 0.0),
            Align2::LEFT_CENTER,
            section.name(),
            FontId::proportional(14.0),
            theme::text(),
        );
        if is_busy {
            let middle = row.right_center() - vec2(7.0, 0.0);
            let rect = Rect::from_center_size(middle, Vec2::splat(14.0));
            Spinner::new().color(theme::accent()).paint_at(ui, rect);
        }
        if is_open {
            settings(ui);
        }
        response.clicked()
    })
}

fn card(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    outlined_card(ui, theme::outline(), add);
}

fn outlined_card<T>(ui: &mut Ui, outline: Color32, add: impl FnOnce(&mut Ui) -> T) -> T {
    Frame::new()
        .fill(theme::panel())
        .stroke(Stroke::new(1.0_f32, outline))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui)
        })
        .inner
}

/// Of one of some buttons next to each other.
fn part_size(ui: &Ui, count: usize) -> Vec2 {
    let gaps = ui.spacing().item_spacing.x * (count - 1) as f32;
    let width = (ui.available_width() - gaps) / count as f32;
    vec2(width.floor(), 28.0)
}

fn method_buttons(ui: &mut Ui, method: &mut Method) {
    ui.horizontal(|ui| {
        let size = part_size(ui, 2);
        let all = [
            (
                "Heal",
                Method::Heal,
                "Adapts brightness and color to the surroundings: best for nearly everything",
            ),
            (
                "Clone",
                Method::Copy,
                "Copies the source as it is, for edges and patterns",
            ),
        ];
        for (name, this, hint) in all {
            let button = Button::new(name).selected(*method == this).min_size(size);
            if ui.add(button).on_hover_text(hint).clicked() {
                *method = this;
            }
        }
    });
}

fn size_slider(ui: &mut Ui, size: &mut f64) {
    SettingSlider::new(size, 0.0..=100.0, "Size")
        .default(USUAL.size)
        .one_row(ui);
}

fn size_sliders(ui: &mut Ui, size: &mut f64, softness: &mut f64) {
    size_slider(ui, size);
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

/// Visible on every photo.
fn strokes(color: Color32) -> [Stroke; 2] {
    let shadow = Stroke::new(3.5_f32, Color32::from_black_alpha(80));
    [shadow, Stroke::new(1.5_f32, color)]
}

fn paint_rect(painter: &Painter, rect: Rect, color: Color32) {
    for stroke in strokes(color) {
        painter.rect_stroke(rect, 0.0, stroke, StrokeKind::Middle);
    }
}

fn paint_fill(painter: &Painter, fill: &Fill, screen: &Screen, color: Color32) {
    let lines = fill.outline();
    let lines: Vec<[Pos2; 2]> = (lines.into_iter())
        .map(|line| line.map(|place| screen.to_screen(place)))
        .collect();
    for stroke in strokes(color) {
        for line in &lines {
            painter.line_segment(*line, stroke);
        }
    }
}

fn paint_outline(painter: &Painter, path: &[Pos2], radius: f32, color: Color32, dashed: bool) {
    let radius = radius.max(2.5);
    let [shadow, line] = strokes(color);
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
            ui.add(ProgressBar::new(part).desired_height(6.0));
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
            found: Some(Finding::Dust),
            fill: None,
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
            found: None,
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
            tool.apply_sensitivity(&mut spots, Finding::Dust);
            assert_eq!(places(&spots), expected);
        }
        assert_eq!(spots.get()[1].strength, 50.0);
    }

    #[test]
    fn blemishes_of_several_people_add_up_and_leave_dust_alone() {
        let blemish = |x: i32, strength: f32| {
            let spot = Spot {
                found: Some(Finding::Blemish),
                ..Spot::clone(&dust(x, 0.0).1)
            };
            (strength, Arc::new(spot))
        };
        let mut tool = Retouch {
            searching: true,
            search_blemishes: Search::Skin,
            ..Default::default()
        };
        let mut spots = Spots::default();
        tool.use_dust(vec![dust(10_000, 0.9)], &mut spots);
        tool.use_blemishes(vec![blemish(20_000, 9.0), blemish(30_000, 3.0)], &mut spots);
        assert_eq!(places(&spots), [10_000, 20_000]);
        // Nobody waits for these.
        tool.use_blemishes(vec![blemish(60_000, 9.0)], &mut spots);
        assert_eq!(places(&spots), [10_000, 20_000]);
        // Somebody else, and one that is known already.
        tool.search_blemishes = Search::Skin;
        tool.use_blemishes(vec![blemish(40_000, 5.0), blemish(30_050, 9.0)], &mut spots);
        assert_eq!(places(&spots), [10_000, 20_000, 40_000]);
        // One is a mole.
        tool.delete(&mut spots, 1);
        tool.blemish_sensitivity = 100.0;
        tool.apply_sensitivity(&mut spots, Finding::Blemish);
        assert_eq!(places(&spots), [10_000, 40_000, 30_000]);
        // Another search for dust keeps them.
        tool.searching = true;
        tool.use_dust(Vec::new(), &mut spots);
        assert_eq!(places(&spots), [40_000, 30_000]);
    }

    #[test]
    fn objects_are_removed_one_after_the_other() {
        let (pixels, fill) = crate::fill::tests::example();
        let (pixels, fill) = (Arc::new(pixels), Arc::new(fill));
        let mut tool = Retouch {
            is_open: true,
            ..Default::default()
        };
        let object = || Target::Object([[0.5; 2]; 2]);
        let mut spots = Spots::default();
        spots.push(Spot::clone(&dust(10_000, 0.0).1));
        // Not without the network.
        tool.start_removal(object(), None, spots.clone());
        assert!(!tool.is_removing());
        tool.removing = Removing::Ready { slow: false };
        tool.start_removal(object(), None, spots.clone());
        let (id, before) = tool.wanted_pixels().unwrap();
        assert!(before == spots);
        tool.start_removal(Target::Path(vec![[0.1; 2]], 0.1), None, spots.clone());
        assert!(tool.order(id + 1, pixels.clone()).is_none());
        let order = tool.order(id, pixels.clone()).unwrap();
        assert!(order.target == object() && tool.wanted_pixels().is_none());
        // One that was stopped does not matter any more.
        tool.finish_removal(id + 1, fill.clone(), &mut spots);
        assert!(tool.is_removing() && spots.len() == 1);
        tool.finish_removal(id, fill.clone(), &mut spots);
        assert!(!tool.is_removing() && spots.len() == 2 && tool.selected == Some(1));

        // Another result replaces it, and does not see the first one.
        tool.change(&mut spots, 1, |spot| spot.strength = 70.0);
        tool.next_source(&mut spots);
        let (id, before) = tool.wanted_pixels().unwrap();
        assert_eq!(before.len(), 1);
        tool.finish_removal(id, fill.clone(), &mut spots);
        assert_eq!((spots.len(), spots.get()[1].strength), (2, 70.0));

        // Unless it was deleted, or the user has stopped it.
        tool.next_source(&mut spots);
        let (id, _) = tool.wanted_pixels().unwrap();
        spots.remove(1);
        tool.finish_removal(id, fill.clone(), &mut spots);
        assert_eq!(spots.len(), 1);
        tool.start_removal(object(), None, spots.clone());
        assert!(!tool.keys(&mut spots, |key| key == Key::Escape));
        assert!(!tool.is_removing());
        assert!(tool.keys(&mut spots, |key| key == Key::Escape));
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
