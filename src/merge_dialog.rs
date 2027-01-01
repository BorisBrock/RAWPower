//! Merges several photos into one: the dialog, and what does it in the background.

use std::{
    cmp::Ordering::Equal,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, Ordering::Relaxed},
        mpsc,
    },
    thread,
};

use eframe::egui::{
    Align, Align2, Button, Color32, Context, FontId, Frame, Key, Label, Layout, Margin, Modal,
    Modifiers, ProgressBar, Rect, RichText, ScrollArea, Sense, Spinner, Stroke, StrokeKind,
    TextureHandle, Ui, WidgetInfo, WidgetType, pos2, vec2,
};
use image::RgbImage;
use raw_power_merge::{Overlap, Projection};
use rayon::prelude::*;

use crate::{
    file_name, info,
    merge_preview::{Preview, Wish},
    merged::{self, Created, Ghosts, Kind, PROJECTIONS, Panorama, Recipe, Stars, projection_name},
    preview,
    symbols::Symbol,
    theme,
    tools::card,
};

const WIDTH: f32 = 604.0;
/// Of everything but the preview and the list of photos.
const OTHER_HEIGHT: f32 = 400.0;
/// Of the whole dialog when it is the highest, so that it stays where it is.
const HEIGHT: f32 = 730.0;
const TILE_HEIGHT: f32 = 62.0;
/// Of a photo in the strip below the preview.
const STRIP: f32 = 40.0;
/// With less than this many stops between the photos, there is not more light in the result.
const SAME: f32 = 0.3;
/// From this exposure on, it must be night: 5 seconds with f/2 and ISO 400.
const NIGHT: f32 = 2.3;

/// Shorter exposures do not show trails of lights, in seconds.
const LONG: f64 = 0.5;
/// How much of a picture is dark at night.
const MOSTLY_DARK: f32 = 0.7;
/// How much of a picture people hide in each photo. If less changes, it could be the focus.
const FEW_CHANGES: [f32; 2] = [0.002, 0.3];

/// Photos whose details have less than this in common show different parts of a scene.
const SHIFTED: f32 = 0.55;
/// More photos tell nothing new about that, and take time.
const COMPARED: usize = 6;

/// What to merge.
#[derive(Clone, Debug, PartialEq)]
pub enum Task {
    New(Vec<PathBuf>),
    /// A merged photo that gets other settings.
    Change(PathBuf),
}

/// What the user wants.
#[derive(Clone, Debug, PartialEq)]
pub struct Order {
    pub task: Task,
    pub kind: Kind,
    /// Photos that the user has left out.
    pub unused: Vec<PathBuf>,
}

/// What the files say, read in the background.
struct Facts {
    /// That of a merged photo, or what is probably wanted.
    kind: Kind,
    /// The names of the photos and how they were exposed.
    photos: Vec<(String, String)>,
    paths: Vec<PathBuf>,
    /// Which of them take part.
    used: Vec<bool>,
    /// All have the same exposure.
    is_same: bool,
}

/// The kind without its settings.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Purpose {
    Hdr,
    Focus,
    Stars,
    Panorama,
    Empty,
    Lights,
}

impl Purpose {
    const ALL: [Self; 6] = [
        Self::Hdr,
        Self::Focus,
        Self::Stars,
        Self::Panorama,
        Self::Empty,
        Self::Lights,
    ];

    fn tile(self) -> (Symbol, &'static str) {
        match self {
            Self::Hdr => (Symbol::Hdr, "HDR"),
            Self::Focus => (Symbol::Focus, "Focus stack"),
            Self::Stars => (Symbol::Stars, "Stars"),
            Self::Panorama => (Symbol::Panorama, "Panorama"),
            Self::Empty => (Symbol::Empty, "Empty scene"),
            Self::Lights => (Symbol::Lights, "Light trails"),
        }
    }

    fn create(self) -> &'static str {
        match self {
            Self::Hdr => "Create HDR photo",
            Self::Focus => "Create focus stack",
            Self::Stars => "Create star photo",
            Self::Panorama => "Create panorama",
            Self::Empty => "Create empty scene",
            Self::Lights => "Create light trails",
        }
    }

    fn description(self) -> &'static str {
        match self {
            Self::Hdr => {
                "For photos with different exposures. The new photo has all of their light."
            }
            Self::Focus => {
                "For photos with a different focus. Each part comes from the photo in which it is \
                    the sharpest."
            }
            Self::Stars => {
                "For photos of the night sky, taken one after the other. The stars are moved so \
                    that they meet. There is much less noise."
            }
            Self::Panorama => {
                "For photos side by side that overlap. The new photo shows all of the view."
            }
            Self::Empty => {
                "Removes people, cars and everything else that moves. Needs at least three photos \
                    of the same view, better five to ten."
            }
            Self::Lights => {
                "For fireworks, lightning, and cars at night. Shows the lights of all photos. \
                    Needs a tripod."
            }
        }
    }
}

pub struct MergeDialog {
    task: Task,
    /// Known when the photos have been read, unless the user is faster.
    purpose: Option<Purpose>,
    ghosts: Ghosts,
    stars: Stars,
    panorama: Panorama,
    overlap: Overlap,
    /// Which photos take part, if the kind allows to choose.
    used: Vec<bool>,
    /// Only made when it is needed.
    preview: Option<Preview>,
    facts: Option<Result<Facts, String>>,
    reading: mpsc::Receiver<Result<Facts, String>>,
}

impl MergeDialog {
    pub fn new(ctx: &Context, task: Task) -> Self {
        let (sender, reading) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn({
            let task = task.clone();
            move || {
                // Fails only if the dialog was closed.
                let _ = sender.send(read(&task));
                ctx.request_repaint();
            }
        });
        Self {
            task,
            purpose: None,
            ghosts: Ghosts::default(),
            stars: Stars::default(),
            panorama: Panorama::default(),
            overlap: Overlap::default(),
            used: Vec::new(),
            preview: None,
            facts: None,
            reading,
        }
    }

    /// Returns `None` while the dialog stays open, and `Some(None)` if the user cancels.
    pub fn show(&mut self, ctx: &Context) -> Option<Option<Order>> {
        if let Ok(facts) = self.reading.try_recv() {
            if let Ok(facts) = &facts {
                self.purpose.get_or_insert(match facts.kind {
                    Kind::Hdr(_) => Purpose::Hdr,
                    Kind::Focus => Purpose::Focus,
                    Kind::Stars(_) => Purpose::Stars,
                    Kind::Panorama(_) => Purpose::Panorama,
                    Kind::Empty => Purpose::Empty,
                    Kind::Lights(_) => Purpose::Lights,
                });
                self.used.clone_from(&facts.used);
                if let Task::Change(_) = self.task {
                    match facts.kind {
                        Kind::Hdr(ghosts) => self.ghosts = ghosts,
                        Kind::Focus | Kind::Empty => {}
                        Kind::Lights(overlap) => self.overlap = overlap,
                        Kind::Stars(stars) => self.stars = stars,
                        Kind::Panorama(panorama) => self.panorama = panorama,
                    }
                }
            }
            self.facts = Some(facts);
        }
        let is_new = matches!(self.task, Task::New(_));
        // Focus stacks have no settings.
        let is_ready =
            matches!(self.facts, Some(Ok(_))) && (is_new || self.purpose != Some(Purpose::Focus));
        let chosen = self
            .purpose
            .and_then(|_| self.kind().has_choice().then(|| self.kind()));
        let is_ready = is_ready
            && chosen
                .is_none_or(|kind| self.used.iter().filter(|used| **used).count() >= kind.least());
        // Otherwise, Enter belongs to a button.
        let enter = ctx.memory(|m| m.focused()).is_none()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let frame = Frame::popup(&ctx.style())
            .fill(theme::background())
            .inner_margin(Margin::same(16));
        let (mut confirmed, mut cancelled) = (enter, false);
        // Its top stays where it is, or the tiles would move away from the pointer.
        let top = (0.5 * (ctx.content_rect().height() - HEIGHT)).max(12.0);
        let area = Modal::default_area("merge".into()).anchor(Align2::CENTER_TOP, vec2(0.0, top));
        let modal = Modal::new("merge".into()).area(area).frame(frame);
        let modal = modal.show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 10.0;
            let title = match &self.task {
                Task::New(photos) => format!("Merge {} photos", photos.len()),
                Task::Change(photo) => format!("Change {}", file_name(photo)),
            };
            ui.add(Label::new(RichText::new(title).size(18.0)).truncate());
            if is_new {
                self.kinds(ui);
            }
            match chosen {
                Some(kind) => self.preview(ui, kind),
                None => card(ui, |ui| self.photos(ui)),
            }
            match self.purpose {
                Some(Purpose::Hdr) => {
                    card(ui, |ui| self.ghosts(ui));
                }
                Some(Purpose::Stars) => {
                    card(ui, |ui| self.stars(ui));
                }
                Some(Purpose::Panorama) => {
                    card(ui, |ui| self.panorama(ui));
                }
                Some(Purpose::Lights) => {
                    card(ui, |ui| self.lights(ui));
                }
                Some(Purpose::Focus) if !is_new => {
                    ui.label(dim("Focus stacks have no settings to change."));
                }
                _ => {}
            }
            let layout = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(vec2(WIDTH, 26.0), layout, |ui| {
                let text = match (&self.task, self.purpose) {
                    (Task::New(_), Some(purpose)) => purpose.create(),
                    (Task::New(_), None) => "Create",
                    (Task::Change(_), _) => "Merge again",
                };
                let button = Button::new(RichText::new(text).color(theme::on_accent()))
                    .fill(theme::accent());
                confirmed |= ui.add_enabled(is_ready, button).clicked();
                cancelled = ui.button("Cancel").on_hover_text("Esc").clicked();
            });
        });
        if confirmed && is_ready {
            let paths = match &self.facts {
                Some(Ok(facts)) if self.kind().has_choice() => facts.paths.as_slice(),
                _ => &[],
            };
            let unused = paths.iter().zip(&self.used).filter(|(_, used)| !**used);
            return Some(Some(Order {
                task: self.task.clone(),
                kind: self.kind(),
                unused: unused.map(|(path, _)| path.clone()).collect(),
            }));
        }
        (cancelled || modal.should_close()).then_some(None)
    }

    /// For tests.
    #[cfg(test)]
    pub fn is_preview_complete(&self) -> bool {
        self.facts.is_some()
            && (self.preview.as_ref())
                .is_none_or(|preview| preview.is_current() || preview.error.is_some())
    }

    /// What is chosen, with its settings.
    fn kind(&self) -> Kind {
        match self.purpose {
            Some(Purpose::Focus) => Kind::Focus,
            Some(Purpose::Stars) => Kind::Stars(self.stars),
            Some(Purpose::Panorama) => Kind::Panorama(self.panorama),
            Some(Purpose::Empty) => Kind::Empty,
            Some(Purpose::Lights) => Kind::Lights(self.overlap),
            Some(Purpose::Hdr) | None => Kind::Hdr(self.ghosts),
        }
    }

    fn kinds(&mut self, ui: &mut Ui) {
        const GAP: f32 = 5.0;
        let count = Purpose::ALL.len() as f32;
        let size = vec2((WIDTH - GAP * (count - 1.0)) / count, TILE_HEIGHT);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for purpose in Purpose::ALL {
                let is_selected = self.purpose == Some(purpose);
                if tile(ui, size, purpose.tile(), is_selected) {
                    self.purpose = Some(purpose);
                }
            }
        });
        if let Some(purpose) = self.purpose {
            ui.label(dim(purpose.description()));
        }
    }

    fn lights(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Where lights meet");
            ui.radio_value(&mut self.overlap, Overlap::Brightest, "Keep the brightest");
            ui.radio_value(&mut self.overlap, Overlap::Sum, "Add up");
        });
        ui.label(dim(match self.overlap {
            Overlap::Brightest => {
                "Lights in front of each other stay clear, and there is less smoke."
            }
            Overlap::Sum => "Like a single long exposure. Can become very bright.",
        }));
    }

    /// Shows the result, and lets the user choose the photos.
    fn preview(&mut self, ui: &mut Ui, kind: Kind) {
        let facts = match &self.facts {
            Some(Ok(facts)) => facts,
            _ => return card(ui, |ui| self.photos(ui)),
        };
        let preview =
            (self.preview).get_or_insert_with(|| Preview::new(ui.ctx(), facts.paths.clone()));
        // Small windows have no room for everything.
        let height = (ui.ctx().content_rect().height() - OTHER_HEIGHT).clamp(120.0, 352.0);
        let (area, picture) = ui.allocate_exact_size(vec2(WIDTH, height), Sense::hover());
        picture.widget_info(|| WidgetInfo::labeled(WidgetType::Image, true, "Preview"));

        let mut pointed = None;
        let count = facts.paths.len();
        let width = preview.small.first().map_or(1.5 * STRIP, |small| {
            (small.aspect_ratio() * STRIP).clamp(0.5 * STRIP, 2.5 * STRIP)
        });
        let unfit = match &preview.shown {
            Some(Ok(shown)) => shown.unfit.as_slice(),
            _ => &[],
        };
        ScrollArea::horizontal().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for i in 0..count {
                    let (name, exposure) = &facts.photos[i];
                    let (rect, response) =
                        ui.allocate_exact_size(vec2(width, STRIP), Sense::click());
                    let is_used = self.used[i];
                    response.widget_info(|| {
                        WidgetInfo::selected(WidgetType::Checkbox, true, is_used, name)
                    });
                    if response.hovered() || response.has_focus() {
                        pointed = Some(i);
                    }
                    if response.clicked() {
                        self.used[i] = !is_used;
                    }
                    paint_choice(
                        ui,
                        rect,
                        preview.small.get(i),
                        is_used,
                        response.has_focus(),
                    );
                    let note = if unfit.contains(&i) {
                        "\nDoes not fit to the others, and will be left out."
                    } else {
                        ""
                    };
                    response.on_hover_text(format!("{name}\n{exposure}{note}"));
                }
            });
        });

        preview.update(
            ui.ctx(),
            Wish {
                kind,
                used: self.used.clone(),
            },
            pointed,
        );
        let painter = ui.painter().with_clip_rect(area);
        painter.rect_filled(area, 4.0, theme::canvas());
        let message = |text: &str| {
            let font = FontId::proportional(13.0);
            painter.text(
                area.center(),
                Align2::CENTER_CENTER,
                text,
                font,
                theme::text_dim(),
            );
        };
        let alone = pointed.and_then(|i| preview.alone(i));
        let mut has_marks = false;
        let texture = match (alone, &preview.shown, &preview.error) {
            (Some(alone), ..) => Some(alone),
            (_, _, Some(error)) => {
                message(error);
                None
            }
            (_, Some(Ok(shown)), _) => {
                has_marks = shown.marked.is_some() && kind == Kind::Empty;
                match &shown.marked {
                    Some(marked) if !picture.hovered() => Some(marked),
                    _ => Some(&shown.plain),
                }
            }
            (_, Some(Err(error)), _) => {
                message(error);
                None
            }
            _ => None,
        };
        if let Some(texture) = texture {
            let size = texture.size_vec2();
            let scale = (area.size() / size).min_elem();
            let rect = Rect::from_center_size(area.center(), size * scale);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            painter.image(texture.id(), rect, whole, Color32::WHITE);
            let text = match (alone, pointed) {
                (Some(_), Some(i)) => facts.photos[i].0.as_str(),
                _ => "Preview",
            };
            let font = FontId::proportional(11.0);
            let galley = painter.layout_no_wrap(text.to_owned(), font, theme::ON_PHOTO);
            let corner = rect.left_top() + vec2(8.0, 8.0);
            let label = Rect::from_min_size(corner, galley.size() + vec2(14.0, 6.0));
            painter.rect_filled(label, 4.0, Color32::from_black_alpha(170));
            painter.galley(corner + vec2(7.0, 3.0), galley, theme::ON_PHOTO);
        }
        if !preview.is_current() && preview.error.is_none() {
            let space = Rect::from_min_size(area.right_top() + vec2(-28.0, 8.0), vec2(20.0, 20.0));
            Spinner::new().paint_at(ui, space);
        }

        let used = self.used.iter().filter(|used| **used).count();
        ui.label(dim(&format!(
            "{used} of {count} photos used. Click a photo to leave it out, or point at it to see \
                it alone."
        )));
        if has_marks {
            card(ui, |ui| {
                ui.horizontal(|ui| {
                    let (rect, _) = ui.allocate_exact_size(vec2(14.0, 12.0), Sense::hover());
                    ui.painter().rect_filled(rect, 3.0, theme::accent());
                    ui.label("Hardly any photos agree here, so something may still be visible.");
                });
                ui.label(dim(
                    "Point at the preview to hide the marks. More photos help. What is left can be \
                        removed from the new photo with the retouching tools.",
                ));
            });
        }
    }

    fn ghosts(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Remove ghosts");
            for ghosts in Ghosts::ALL {
                ui.radio_value(&mut self.ghosts, ghosts, ghosts.name());
            }
        });
        let note = "Ghosts are things that moved between the photos, such as people or leaves. \
            “High” finds more of them, but there may be more noise.";
        ui.label(dim(note));
    }

    fn stars(&mut self, ui: &mut Ui) {
        ui.checkbox(&mut self.stars.sharp_ground, "Sharp ground");
        ui.label(dim(
            "The ground does not move with the stars. Needs a tripod.",
        ));
        ui.checkbox(
            &mut self.stars.remove_satellites,
            "Remove satellites and planes",
        );
        ui.label(dim(
            "Leaves out what is bright in only one photo. Needs at least four.",
        ));
    }

    fn panorama(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Shape");
            for projection in PROJECTIONS {
                let name = projection_name(projection);
                ui.radio_value(&mut self.panorama.projection, projection, name);
            }
        });
        ui.label(dim(match self.panorama.projection {
            Projection::Automatic => {
                "Chooses one of the others, depending on how wide the view is."
            }
            Projection::Flat => {
                "All straight lines stay straight. Only for views that are not wide."
            }
            Projection::Cylinder => "Upright lines stay straight, and others bend. For wide views.",
            Projection::Sphere => "For views that are wide and high, up to all directions.",
        }));
        ui.checkbox(&mut self.panorama.crop, "Crop the borders");
        ui.label(dim(
            "Leaves out the uneven edges. Otherwise, they are black where no photo is.",
        ));
    }

    fn photos(&self, ui: &mut Ui) {
        let facts = match &self.facts {
            Some(Ok(facts)) => facts,
            Some(Err(error)) => {
                ui.label(RichText::new(error).color(theme::accent()));
                return;
            }
            None => {
                ui.label(dim("Reading the photos…"));
                return;
            }
        };
        // Small windows have no room for everything.
        ScrollArea::vertical()
            .max_height((ui.ctx().content_rect().height() - 360.0).clamp(60.0, 260.0))
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                for (name, exposure) in &facts.photos {
                    let size = vec2(ui.available_width(), 16.0);
                    let layout = Layout::right_to_left(Align::Center);
                    ui.allocate_ui_with_layout(size, layout, |ui| {
                        ui.label(dim(exposure));
                        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                            ui.add(Label::new(name).truncate());
                        });
                    });
                }
            });
        if facts.is_same && self.purpose == Some(Purpose::Hdr) {
            let note = "These photos have the same exposure. The result has less noise, but no \
                more light in it.";
            ui.label(RichText::new(note).size(11.0).color(theme::accent()));
        }
    }
}

/// A large button with a symbol. Returns whether it was clicked.
fn tile(ui: &mut Ui, size: eframe::egui::Vec2, (symbol, name): (Symbol, &str), on: bool) -> bool {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, on, name));
    let accent = theme::accent();
    let fill = match on {
        true => theme::panel().lerp_to_gamma(accent, 0.15),
        false => theme::panel(),
    };
    let outline = match (on, response.hovered() || response.has_focus()) {
        (true, _) => Stroke::new(1.5_f32, accent),
        (false, true) => Stroke::new(1.0_f32, theme::text_dim()),
        (false, false) => Stroke::new(1.0_f32, theme::outline()),
    };
    let painter = ui.painter();
    painter.rect(rect, 8.0, fill, outline, StrokeKind::Inside);
    let color = if on { accent } else { theme::text() };
    let icon = Rect::from_center_size(rect.center() - vec2(0.0, 9.0), vec2(24.0, 24.0));
    symbol.paint(painter, icon, color);
    let place = rect.center_bottom() - vec2(0.0, 7.0);
    let font = FontId::proportional(12.0);
    painter.text(place, Align2::CENTER_BOTTOM, name, font, color);
    response.clicked()
}

/// A small photo with a check mark.
fn paint_choice(
    ui: &Ui,
    rect: Rect,
    photo: Option<&TextureHandle>,
    is_used: bool,
    has_focus: bool,
) {
    let painter = ui.painter();
    painter.rect_filled(rect, 3.0, theme::canvas());
    if let Some(photo) = photo {
        let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        let tint = if is_used {
            Color32::WHITE
        } else {
            Color32::from_gray(70)
        };
        painter.image(photo.id(), rect, whole, tint);
    }
    if has_focus {
        let stroke = Stroke::new(1.5_f32, theme::accent());
        painter.rect_stroke(rect, 3.0, stroke, StrokeKind::Inside);
    }
    let check = Rect::from_min_size(rect.min + vec2(3.0, 3.0), vec2(13.0, 13.0));
    if is_used {
        painter.rect_filled(check, 3.0, theme::accent());
        let at = |x: f32, y: f32| check.min + vec2(x, y);
        let line = vec![at(3.0, 6.5), at(5.5, 9.0), at(10.0, 4.0)];
        painter.line(line, Stroke::new(1.8_f32, theme::on_accent()));
    } else {
        let stroke = Stroke::new(1.0_f32, theme::ON_PHOTO);
        let fill = Color32::from_black_alpha(150);
        painter.rect(check, 3.0, fill, stroke, StrokeKind::Inside);
    }
}

fn dim(text: &str) -> RichText {
    RichText::new(text).size(11.0).color(theme::text_dim())
}

fn read(task: &Task) -> Result<Facts, String> {
    let (kind, photos, used) = match task {
        Task::New(photos) => (None, photos.clone(), vec![true; photos.len()]),
        Task::Change(path) => {
            let recipe = Recipe::read(path)?;
            let used = recipe.photos.iter().map(|part| part.is_used);
            let mut photos: Vec<_> = recipe.paths(path).into_iter().zip(used).collect();
            if recipe.kind.has_choice() {
                // Those that were left out are at the end.
                photos.sort();
            }
            let (photos, used) = photos.into_iter().unzip();
            (Some(recipe.kind), photos, used)
        }
    };
    let stops: Vec<Option<f32>> = photos.iter().map(|photo| merged::exposure(photo)).collect();
    let known = || stops.iter().flatten().copied();
    let range = known().fold(f32::MIN, f32::max) - known().fold(f32::MAX, f32::min);
    let describe = |photo: &PathBuf| {
        let rows = info::read(photo).camera.into_iter();
        let exposure: Vec<String> = rows
            .filter(|(name, _)| ["Shutter", "Aperture", "ISO"].contains(name))
            .map(|(name, value)| match name {
                "ISO" => format!("ISO {value}"),
                _ => value,
            })
            .collect();
        (file_name(photo), exposure.join(" · "))
    };
    let all_known = known().count() == photos.len();
    let suggest = || match all_known && range >= SAME {
        _ if all_known && range < SAME && known().all(|stops| stops > NIGHT) => {
            Kind::Stars(Stars::default())
        }
        false if are_lights(&photos) => Kind::Lights(Overlap::default()),
        _ if are_side_by_side(&photos, &stops) => Kind::Panorama(Panorama::default()),
        false if is_busy_place(&photos) => Kind::Empty,
        true => Kind::Hdr(Ghosts::default()),
        false => Kind::Focus,
    };
    Ok(Facts {
        kind: kind.unwrap_or_else(suggest),
        photos: photos.iter().map(describe).collect(),
        used,
        is_same: all_known && range < SAME,
        paths: photos,
    })
}

/// Whether the photos show different lights at night, such as fireworks.
fn are_lights(photos: &[PathBuf]) -> bool {
    let is_long = photos.iter().all(|photo| {
        let time = info::metadata(photo).and_then(|all| info::ratio(&all.exif.exposure_time?));
        time.is_some_and(|time| time >= LONG)
    });
    is_long
        && Changes::find(photos)
            .is_some_and(|changes| changes.dark > MOSTLY_DARK && changes.brighter > 0.0)
}

/// Whether only some things move in front of the same view, such as people.
fn is_busy_place(photos: &[PathBuf]) -> bool {
    photos.len() >= Kind::Empty.least()
        && Changes::find(photos)
            .is_some_and(|changes| changes.least > FEW_CHANGES[0] && changes.most < FEW_CHANGES[1])
}

/// How much photos differ from what most of them show. All are parts of the picture.
#[derive(Debug)]
struct Changes {
    /// Is dark in most photos.
    dark: f32,
    /// Is much brighter in a typical photo.
    brighter: f32,
    /// Differs in the photos that differ the least and the most.
    least: f32,
    most: f32,
}

impl Changes {
    /// Pixels of the small copies.
    const SIDE: u32 = 48;
    /// Of 255.
    const DARK: f32 = 50.0;
    const CHANGED: f32 = 30.0;

    fn find(photos: &[PathBuf]) -> Option<Self> {
        let copies: Vec<Vec<f32>> = (photos.par_iter())
            .map(|photo| {
                let photo = preview::thumbnail(photo)?;
                let small = image::imageops::thumbnail(&photo, Self::SIDE, Self::SIDE);
                let light = small
                    .pixels()
                    .map(|p| p.0.iter().map(|v| f32::from(*v)).sum::<f32>() / 3.0);
                Some(light.collect())
            })
            .collect::<Option<_>>()?;
        let count = copies.first()?.len();
        let usual: Vec<f32> = (0..count)
            .map(|i| {
                let mut values: Vec<f32> = copies.iter().map(|copy| copy[i]).collect();
                values.sort_by(f32::total_cmp);
                // The darker one of two.
                values[(values.len() - 1) / 2]
            })
            .collect();
        let part = |is_so: &dyn Fn(usize) -> bool| {
            (0..count).filter(|i| is_so(*i)).count() as f32 / count as f32
        };
        let sorted = |is_so: &dyn Fn(f32) -> bool| {
            let mut parts: Vec<f32> = (copies.iter())
                .map(|copy| part(&|i| is_so(copy[i] - usual[i])))
                .collect();
            parts.sort_by(f32::total_cmp);
            parts
        };
        let brighter = sorted(&|difference| difference > Self::CHANGED);
        let changed = sorted(&|difference| difference.abs() > Self::CHANGED);
        Some(Self {
            dark: part(&|i| usual[i] < Self::DARK),
            brighter: brighter[brighter.len() / 2],
            least: *changed.first()?,
            most: *changed.last()?,
        })
    }
}

/// Whether the photos show different parts of a scene, as those of a panorama do.
fn are_side_by_side(photos: &[PathBuf], stops: &[Option<f32>]) -> bool {
    // Photos with a similar exposure are easier to compare.
    let mut order: Vec<usize> = (0..photos.len()).collect();
    order.sort_by(|a, b| stops[*a].partial_cmp(&stops[*b]).unwrap_or(Equal));
    order.truncate(COMPARED);
    let details: Vec<Details> = (order.par_iter())
        .filter_map(|i| Some(Details::new(&preview::thumbnail(&photos[*i])?)))
        .collect();
    let mut alike: Vec<f32> = (details.windows(2))
        .map(|pair| pair[0].in_common(&pair[1]))
        .collect();
    alike.sort_by(f32::total_cmp);
    (alike.get(alike.len() / 2)).is_some_and(|alike| *alike < SHIFTED)
}

/// How much brighter than its surroundings each part of a photo is.
struct Details(Vec<f32>);

impl Details {
    const SIDE: usize = 64;
    const AROUND: usize = 3;

    fn new(thumbnail: &RgbImage) -> Self {
        let side = Self::SIDE;
        let small = image::imageops::thumbnail(thumbnail, side as u32, side as u32);
        let light: Vec<f32> = (small.pixels())
            .map(|pixel| pixel.0.iter().map(|v| f32::from(*v)).sum())
            .collect();
        let near = |at: usize| at.saturating_sub(Self::AROUND)..(at + Self::AROUND + 1).min(side);
        let brighter = (0..side * side).map(|i| {
            let around = near(i / side).flat_map(|y| near(i % side).map(move |x| y * side + x));
            let (sum, count) =
                around.fold((0.0, 0.0), |(sum, count), i| (sum + light[i], count + 1.0));
            light[i] - sum / count
        });
        Self(brighter.collect())
    }

    /// 1 if both show the same, even if the camera has moved a bit, and about 0 for other scenes.
    fn in_common(&self, other: &Self) -> f32 {
        const MOVED: usize = 3;
        let side = Self::SIDE;
        let shifts =
            (0..(2 * MOVED + 1).pow(2)).map(|i| [i % (2 * MOVED + 1), i / (2 * MOVED + 1)]);
        let common = shifts.map(|[right, down]| {
            let (mut both, mut own, mut others) = (0.0, 1e-3, 1e-3);
            for y in MOVED..side - MOVED {
                for x in MOVED..side - MOVED {
                    let a = self.0[y * side + x];
                    let b = other.0[(y + down - MOVED) * side + x + right - MOVED];
                    both += a * b;
                    own += a * a;
                    others += b * b;
                }
            }
            both / (own * others).sqrt()
        });
        common.fold(-1.0, f32::max)
    }
}

/// What has been done.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    Created(Created),
    Changed(PathBuf),
    Cancelled,
    Failed(String),
}

#[derive(Default)]
struct Shared {
    /// From 0 to 1, as the bits of a number.
    progress: AtomicU32,
    cancelled: AtomicBool,
}

/// Merges photos in the background.
pub struct Merging {
    title: &'static str,
    shared: Arc<Shared>,
    result: mpsc::Receiver<Outcome>,
}

impl Merging {
    pub fn start(ctx: &Context, order: Order) -> Self {
        let (sender, result) = mpsc::channel();
        let shared = Arc::<Shared>::default();
        let title = match order.task {
            Task::New(_) => "Merging photos",
            Task::Change(_) => "Merging photos again",
        };
        thread::spawn({
            let (shared, ctx) = (shared.clone(), ctx.clone());
            move || {
                let progress = |done: f32| {
                    shared.progress.store(done.to_bits(), Relaxed);
                    ctx.request_repaint();
                    !shared.cancelled.load(Relaxed)
                };
                let (kind, unused) = (order.kind, &order.unused);
                let done = match order.task {
                    Task::New(photos) if kind.has_choice() => {
                        merged::create_chosen(&photos, unused, kind, &progress)
                            .map(Outcome::Created)
                    }
                    Task::Change(path) if kind.has_choice() => {
                        merged::change_chosen(&path, unused, kind, &progress)
                            .map(|()| Outcome::Changed(path))
                    }
                    Task::New(photos) => {
                        merged::create(&photos, kind, &progress).map(Outcome::Created)
                    }
                    Task::Change(path) => {
                        merged::change(&path, kind, &progress).map(|()| Outcome::Changed(path))
                    }
                };
                let outcome = match done {
                    Ok(outcome) => outcome,
                    Err(_) if shared.cancelled.load(Relaxed) => Outcome::Cancelled,
                    Err(error) => Outcome::Failed(error),
                };
                // Fails only when the app is closing.
                let _ = sender.send(outcome);
                ctx.request_repaint();
            }
        });
        Self {
            title,
            shared,
            result,
        }
    }

    pub fn outcome(&self) -> Option<Outcome> {
        match self.result.try_recv() {
            Ok(outcome) => Some(outcome),
            Err(mpsc::TryRecvError::Empty) => None,
            // Unusual files can make the decoder panic.
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Outcome::Failed("The photos could not be read.".to_owned()))
            }
        }
    }

    /// Shows the progress.
    pub fn ui(&self, ui: &mut Ui) {
        card(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            ui.horizontal(|ui| {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let cancelled = self.shared.cancelled.load(Relaxed);
                    let cancel = ui.add_enabled(!cancelled, Button::new("Cancel").small());
                    cancel.widget_info(|| {
                        WidgetInfo::labeled(WidgetType::Button, !cancelled, "Cancel merging")
                    });
                    if cancel.clicked() {
                        self.shared.cancelled.store(true, Relaxed);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        let title = if cancelled { "Stopping…" } else { self.title };
                        ui.add(Label::new(title).truncate());
                    });
                });
            });
            let progress = f32::from_bits(self.shared.progress.load(Relaxed));
            ui.add(ProgressBar::new(progress).desired_height(6.0));
        });
    }
}

impl Drop for Merging {
    fn drop(&mut self) {
        self.shared.cancelled.store(true, Relaxed);
    }
}

/// What to tell the user about a new photo.
pub fn created_text(created: &Created) -> String {
    let name = file_name(&created.path);
    match created.left_out.as_slice() {
        [] => format!("{name} created"),
        [one] => format!("{name} created. {one} did not fit, and was left out."),
        several => format!(
            "{name} created. These did not fit, and were left out: {}",
            several.join(", ")
        ),
    }
}

/// The question whether to throw photos away that merged ones still need.
pub fn needed_text(needed: &[PathBuf]) -> Option<String> {
    let name = |path: &PathBuf| file_name(Path::new(path));
    match needed {
        [] => None,
        [one] => Some(format!(
            "{} is part of a merged photo that stays. That one may not open any more.",
            name(one)
        )),
        several => Some(format!(
            "{} of them are part of merged photos that stay. Those may not open any more.",
            several.len()
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Prints how similar the photos of each folder are, to check `SHIFTED`.
    /// `MERGE_FOLDERS="a b" cargo test photos_side_by_side -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn photos_side_by_side() {
        let folders = std::env::var("MERGE_FOLDERS").unwrap_or_default();
        for folder in folders.split_whitespace() {
            let files = std::fs::read_dir(folder).unwrap().flatten();
            let mut photos: Vec<PathBuf> = files
                .map(|file| file.path())
                .filter(|path| crate::library::is_raw(path) && !merged::is_merged(path))
                .collect();
            photos.sort();
            let stops: Vec<_> = photos.iter().map(|path| merged::exposure(path)).collect();
            let details: Vec<Details> = (photos.par_iter())
                .map(|path| Details::new(&preview::thumbnail(path).unwrap()))
                .collect();
            let alike: Vec<f32> = (details.windows(2))
                .map(|pair| pair[0].in_common(&pair[1]))
                .collect();
            let found = are_side_by_side(&photos, &stops);
            println!("{folder}: {found} {alike:.2?} {stops:.1?}");
            let found = [are_lights(&photos), is_busy_place(&photos)];
            println!(
                "lights and people: {found:?} {:.3?}",
                Changes::find(&photos)
            );
        }
    }
}
