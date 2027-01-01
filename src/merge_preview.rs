//! Shows what merging will do, before it is done: the same steps with small copies of the photos,
//! which are the previews inside of the files.

use std::{path::PathBuf, sync::mpsc, thread};

use eframe::egui::{Color32, ColorImage, Context, TextureHandle, TextureOptions};
use image::{RgbImage, imageops};
use raw_power_merge::{
    Exposure, IDENTITY, Outline, Patches, SceneMerger, align, inverse, multiply, stands_still,
};
use rayon::prelude::*;

use crate::{
    merged::{self, Kind},
    preview,
    profile::{SRGB, ToneCurve},
    theme,
};

/// Long edge of the copies.
const SIZE: u32 = 1000;
/// Of those in the strip.
const SMALL: u32 = 140;
/// Pixels per side of the areas. Together with `SIZE`, it is a bit coarser than in the real one.
const CELL: usize = 2;
/// Photos less similar than this do not show the same, as when they are really merged.
const SIMILAR: f64 = 0.5;
/// How visible the marks are.
const MARK: f32 = 0.45;

/// What to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Wish {
    pub kind: Kind,
    /// Which photos take part.
    pub used: Vec<bool>,
}

enum Question {
    Merge(Wish),
    /// Only this photo.
    Alone(usize),
}

enum Answer {
    Small(Vec<ColorImage>),
    Merged {
        wish: Wish,
        picture: Result<Merged, String>,
    },
    Alone(usize, ColorImage),
    Failed(String),
}

struct Merged {
    plain: ColorImage,
    /// With marks where something may still be visible. `None` if there are no such places.
    marked: Option<ColorImage>,
    /// Photos that do not fit to the others.
    unfit: Vec<usize>,
}

/// The merged picture, on the graphics card.
pub struct Shown {
    pub plain: TextureHandle,
    pub marked: Option<TextureHandle>,
    pub unfit: Vec<usize>,
}

/// Lives as long as the dialog. All work is done in a thread of its own.
pub struct Preview {
    questions: mpsc::Sender<Question>,
    answers: mpsc::Receiver<Answer>,
    asked: Option<Wish>,
    asked_alone: Option<usize>,
    pub small: Vec<TextureHandle>,
    /// What the last finished wish has led to.
    pub shown: Option<Result<Shown, String>>,
    is_current: bool,
    alone: Option<(usize, TextureHandle)>,
    /// Why there is nothing to see.
    pub error: Option<String>,
}

impl Preview {
    pub fn new(ctx: &Context, photos: Vec<PathBuf>) -> Self {
        let (questions, asked) = mpsc::channel();
        let (sender, answers) = mpsc::channel();
        let (ctx, accent) = (ctx.clone(), theme::accent_on_photo());
        thread::spawn(move || {
            // Sending fails only if the dialog was closed.
            let answer = |answer: Answer| {
                let is_open = sender.send(answer).is_ok();
                ctx.request_repaint();
                is_open
            };
            let copies = match Copies::read(&photos, accent) {
                Ok(copies) => copies,
                Err(error) => {
                    answer(Answer::Failed(error));
                    return;
                }
            };
            if answer(Answer::Small(copies.small())) {
                copies.serve(&asked, &answer);
            }
        });
        Self {
            questions,
            answers,
            asked: None,
            asked_alone: None,
            small: Vec::new(),
            shown: None,
            is_current: false,
            alone: None,
            error: None,
        }
    }

    /// Call it in each frame. `alone` is the photo to show instead of all of them.
    pub fn update(&mut self, ctx: &Context, wish: Wish, alone: Option<usize>) {
        if self.asked.as_ref() != Some(&wish) {
            self.asked = Some(wish.clone());
            self.is_current = false;
            // Fails only if there was an error, which is shown.
            let _ = self.questions.send(Question::Merge(wish));
        }
        if let Some(alone) = alone
            && self.asked_alone != Some(alone)
        {
            self.asked_alone = Some(alone);
            let _ = self.questions.send(Question::Alone(alone));
        }
        let load = |name: &str, image: ColorImage| {
            ctx.load_texture(format!("merge {name}"), image, TextureOptions::LINEAR)
        };
        loop {
            match self.answers.try_recv() {
                Ok(Answer::Small(images)) => {
                    let images = images.into_iter();
                    self.small = images.map(|image| load("strip", image)).collect();
                }
                Ok(Answer::Merged { wish, picture }) => {
                    self.is_current = self.asked.as_ref() == Some(&wish);
                    self.shown = Some(picture.map(|merged| Shown {
                        plain: load("preview", merged.plain),
                        marked: merged.marked.map(|image| load("marks", image)),
                        unfit: merged.unfit,
                    }));
                }
                Ok(Answer::Alone(i, image)) => self.alone = Some((i, load("photo", image))),
                Ok(Answer::Failed(error)) => self.error = Some(error),
                Err(mpsc::TryRecvError::Empty) => break,
                Err(mpsc::TryRecvError::Disconnected) => {
                    // Unusual files can make a decoder panic.
                    let error = || "There is no preview for these photos.".to_owned();
                    self.error.get_or_insert_with(error);
                    break;
                }
            }
        }
    }

    /// Whether it shows what was asked for, or is still busy.
    pub fn is_current(&self) -> bool {
        self.is_current
    }

    pub fn alone(&self, photo: usize) -> Option<&TextureHandle> {
        let (i, texture) = self.alone.as_ref()?;
        (*i == photo).then_some(texture)
    }
}

struct Copies {
    /// Of the marks. The theme is only known to the thread of the user interface.
    accent: Color32,
    images: Vec<RgbImage>,
    curves: Vec<ToneCurve>,
    stops: Vec<f32>,
}

impl Copies {
    fn read(photos: &[PathBuf], accent: Color32) -> Result<Self, String> {
        let images: Option<Vec<RgbImage>> = (photos.par_iter())
            .map(|photo| preview::medium(photo, SIZE))
            .collect();
        let images = images.ok_or("There is no preview for these photos.")?;
        let size = images.first().map(RgbImage::dimensions);
        if images.iter().any(|image| Some(image.dimensions()) != size) {
            return Err("All photos need to have the same size.".to_owned());
        }
        Ok(Self {
            accent,
            images,
            curves: photos.iter().map(|photo| preview::curve(photo)).collect(),
            stops: merged::exposures(photos),
        })
    }

    fn size(&self) -> [usize; 2] {
        let (width, height) = self.images[0].dimensions();
        [width as usize, height as usize]
    }

    fn small(&self) -> Vec<ColorImage> {
        let [width, height] = self.size();
        let part = SMALL as f32 / width.max(height) as f32;
        let [width, height] = [width, height].map(|side| (side as f32 * part).max(1.0) as u32);
        (self.images.par_iter())
            .map(|image| shown(&imageops::thumbnail(image, width, height)))
            .collect()
    }

    /// The light as the sensor has measured it, as far as the preview tells.
    fn light(&self, photo: usize) -> Vec<[f32; 3]> {
        let (to_linear, curve) = (SRGB.to_linear(), self.curves[photo]);
        let pixels = self.images[photo].par_chunks_exact(3);
        pixels
            .map(|rgb| to_linear([rgb[0], rgb[1], rgb[2]]).map(|v| curve.invert(v)))
            .collect()
    }

    fn serve(&self, asked: &mpsc::Receiver<Question>, answer: &dyn Fn(Answer) -> bool) {
        let mut exposures = None;
        while let Ok(first) = asked.recv() {
            // Only the newest ones count.
            let (mut wish, mut alone) = (None, None);
            for question in std::iter::once(first).chain(asked.try_iter()) {
                match question {
                    Question::Merge(new) => wish = Some(new),
                    Question::Alone(photo) => alone = Some(photo),
                }
            }
            if let Some(photo) = alone
                && !answer(Answer::Alone(photo, shown(&self.images[photo])))
            {
                return;
            }
            if let Some(wish) = wish {
                let picture = self.merge(&wish, &mut exposures);
                if !answer(Answer::Merged { wish, picture }) {
                    return;
                }
            }
        }
    }

    /// How each photo fits to the one in the middle.
    fn align(&self) -> Vec<Option<Exposure>> {
        let size = self.size();
        let middle = self.images.len() / 2;
        let outline = |photo: usize| {
            let light = self.light(photo);
            Outline::new(size, |i| {
                let [r, g, b] = light[i];
                (r.max(g).max(b) < 0.95).then_some(0.25 * r + 0.5 * g + 0.25 * b)
            })
        };
        let first = outline(middle);
        (0..self.images.len())
            .map(|photo| {
                let stops = self.stops[photo] - self.stops[middle];
                if photo == middle {
                    return Some(Exposure::MAIN);
                }
                let found = align(&first, &outline(photo), None);
                if let Some(found) = found.filter(|found| found.similarity >= SIMILAR) {
                    let matrix = found.matrix;
                    return Some(Exposure { matrix, stops });
                }
                let patches = |photo: usize| Patches::new(&self.light(photo), size[0], CELL);
                stands_still(&patches(middle), &patches(photo), stops).then_some(Exposure {
                    stops,
                    ..Exposure::MAIN
                })
            })
            .collect()
    }

    fn merge(
        &self,
        Wish { kind, used }: &Wish,
        aligned: &mut Option<Vec<Option<Exposure>>>,
    ) -> Result<Merged, String> {
        let wanted: Vec<usize> = (0..used.len()).filter(|i| used[*i]).collect();
        if wanted.len() < kind.least() {
            return Err(format!("At least {} photos are needed.", kind.least()));
        }
        let size = self.size();
        let mut main = wanted[wanted.len() / 2];
        let exposures: Vec<Option<Exposure>> = match kind {
            Kind::Empty => aligned.get_or_insert_with(|| self.align()).clone(),
            _ => (self.stops.iter())
                .map(|stops| {
                    Some(Exposure {
                        matrix: IDENTITY,
                        stops: *stops,
                    })
                })
                .collect(),
        };
        let fitting = |photo: &usize| exposures[*photo].is_some();
        let unfit = wanted.iter().copied().filter(|i| !fitting(i)).collect();
        let photos: Vec<usize> = wanted.into_iter().filter(fitting).collect();
        if photos.len() < kind.least() {
            return Err("These photos do not show the same.".to_owned());
        }
        if !photos.contains(&main) {
            main = photos[photos.len() / 2];
        }
        let own = exposures[main].unwrap_or(Exposure::MAIN);
        let back = inverse(&own.matrix);
        let lights: Vec<Vec<[f32; 3]>> = photos.iter().map(|i| self.light(*i)).collect();
        let patches: Vec<Patches> = (lights.iter())
            .map(|light| Patches::new(light, size[0], CELL))
            .collect();
        let exposures: Vec<Exposure> = (photos.iter())
            .filter_map(|i| exposures[*i])
            .map(|exposure| {
                let exposure = Exposure {
                    matrix: multiply(&exposure.matrix, &back),
                    stops: exposure.stops - own.stops,
                };
                merged::steady(exposure, size)
            })
            .collect();
        let pairs: Vec<_> = patches.iter().zip(exposures.iter().copied()).collect();
        let position = photos.iter().position(|i| *i == main).unwrap_or(0);
        let background = merged::background(*kind, &pairs, position);
        let marks: Option<Vec<bool>> = background.has_unsure().then(|| {
            (0..size[0] * size[1])
                .map(|i| background.is_unsure(i % size[0], i / size[0]))
                .collect()
        });
        let mut merger = SceneMerger::new(background, kind.overlap());
        for (i, (light, exposure)) in lights.iter().zip(&exposures).enumerate() {
            merger.add(light, i, exposure);
        }
        let curve = self.curves[main];
        let pixels: Vec<Color32> = (merger.finish().into_par_iter())
            .map(|pixel| {
                let [r, g, b] = pixel.map(|v| {
                    let v = curve.apply(v).clamp(0.0, 1.0);
                    let v = match v <= 0.0031308 {
                        true => 12.92 * v,
                        false => 1.055 * v.powf(1.0 / 2.4) - 0.055,
                    };
                    (255.0 * v + 0.5) as u8
                });
                Color32::from_rgb(r, g, b)
            })
            .collect();
        let marked = marks.map(|marks| {
            let pixels = pixels.iter().zip(marks);
            let pixels = pixels.map(|(pixel, is_marked)| match is_marked {
                true => pixel.lerp_to_gamma(self.accent, MARK),
                false => *pixel,
            });
            ColorImage::new(size, pixels.collect())
        });
        Ok(Merged {
            plain: ColorImage::new(size, pixels),
            marked,
            unfit,
        })
    }
}

fn shown(image: &RgbImage) -> ColorImage {
    let size = [image.width() as usize, image.height() as usize];
    ColorImage::from_rgb(size, image)
}
