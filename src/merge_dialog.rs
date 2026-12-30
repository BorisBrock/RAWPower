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
    Align, Button, Context, Frame, Key, Label, Layout, Margin, Modal, Modifiers, ProgressBar,
    RichText, ScrollArea, Ui, WidgetInfo, WidgetType, vec2,
};
use image::RgbImage;
use raw_power_merge::Projection;
use rayon::prelude::*;

use crate::{
    file_name, info,
    merged::{self, Created, Ghosts, Kind, PROJECTIONS, Panorama, Recipe, Stars, projection_name},
    preview, theme,
    tools::card,
};

const WIDTH: f32 = 400.0;
/// With less than this many stops between the photos, there is not more light in the result.
const SAME: f32 = 0.3;
/// From this exposure on, it must be night: 5 seconds with f/2 and ISO 400.
const NIGHT: f32 = 2.3;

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
}

/// What the files say, read in the background.
struct Facts {
    /// That of a merged photo, or what is probably wanted.
    kind: Kind,
    /// The names of the photos and how they were exposed.
    photos: Vec<(String, String)>,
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
}

pub struct MergeDialog {
    task: Task,
    /// Known when the photos have been read, unless the user is faster.
    purpose: Option<Purpose>,
    ghosts: Ghosts,
    stars: Stars,
    panorama: Panorama,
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
                });
                if let Task::Change(_) = self.task {
                    match facts.kind {
                        Kind::Hdr(ghosts) => self.ghosts = ghosts,
                        Kind::Focus => {}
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
        // Otherwise, Enter belongs to a button.
        let enter = ctx.memory(|m| m.focused()).is_none()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let frame = Frame::popup(&ctx.style())
            .fill(theme::background())
            .inner_margin(Margin::same(16));
        let (mut confirmed, mut cancelled) = (enter, false);
        let modal = Modal::new("merge".into()).frame(frame).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 10.0;
            let title = match &self.task {
                Task::New(photos) => format!("Merge {} photos", photos.len()),
                Task::Change(photo) => format!("Change {}", file_name(photo)),
            };
            ui.add(Label::new(RichText::new(title).size(18.0)).truncate());
            card(ui, |ui| self.photos(ui));
            if is_new {
                card(ui, |ui| self.kinds(ui));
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
                Some(Purpose::Focus) if !is_new => {
                    ui.label(dim("Focus stacks have no settings to change."));
                }
                _ => {}
            }
            let layout = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(vec2(WIDTH, 26.0), layout, |ui| {
                let text = match (&self.task, self.purpose) {
                    (Task::New(_), Some(Purpose::Focus)) => "Create focus stack",
                    (Task::New(_), Some(Purpose::Hdr)) => "Create HDR photo",
                    (Task::New(_), Some(Purpose::Stars)) => "Create star photo",
                    (Task::New(_), Some(Purpose::Panorama)) => "Create panorama",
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
            return Some(Some(Order {
                task: self.task.clone(),
                kind: match self.purpose {
                    Some(Purpose::Focus) => Kind::Focus,
                    Some(Purpose::Stars) => Kind::Stars(self.stars),
                    Some(Purpose::Panorama) => Kind::Panorama(self.panorama),
                    _ => Kind::Hdr(self.ghosts),
                },
            }));
        }
        (cancelled || modal.should_close()).then_some(None)
    }

    fn kinds(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            ui.label("Merge to");
            ui.radio_value(&mut self.purpose, Some(Purpose::Hdr), "HDR");
            ui.radio_value(&mut self.purpose, Some(Purpose::Focus), "Focus stack");
            ui.radio_value(&mut self.purpose, Some(Purpose::Stars), "Stars");
            ui.radio_value(&mut self.purpose, Some(Purpose::Panorama), "Panorama");
        });
        ui.label(dim(match self.purpose {
            Some(Purpose::Stars) => {
                "For photos of the night sky, taken one after the other. The stars are moved so that \
                    they meet. There is much less noise."
            }
            Some(Purpose::Panorama) => {
                "For photos side by side that overlap. The new photo shows all of the view."
            }
            Some(Purpose::Focus) => {
                "For photos with a different focus. Each part comes from the photo in which it is \
                    the sharpest."
            }
            _ => "For photos with different exposures. The new photo has all of their light.",
        }));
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

fn dim(text: &str) -> RichText {
    RichText::new(text).size(11.0).color(theme::text_dim())
}

fn read(task: &Task) -> Result<Facts, String> {
    let (kind, photos) = match task {
        Task::New(photos) => (None, photos.clone()),
        Task::Change(path) => {
            let recipe = Recipe::read(path)?;
            (Some(recipe.kind), recipe.paths(path))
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
        _ if are_side_by_side(&photos, &stops) => Kind::Panorama(Panorama::default()),
        true => Kind::Hdr(Ghosts::default()),
        false => Kind::Focus,
    };
    Ok(Facts {
        kind: kind.unwrap_or_else(suggest),
        photos: photos.iter().map(describe).collect(),
        is_same: all_known && range < SAME,
    })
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
                let done = match order.task {
                    Task::New(photos) => {
                        merged::create(&photos, order.kind, &progress).map(Outcome::Created)
                    }
                    Task::Change(path) => merged::change(&path, order.kind, &progress)
                        .map(|()| Outcome::Changed(path)),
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
        }
    }
}
