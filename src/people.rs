//! Finds people in a photo, and the skin of each one.
//!
//! YuNet finds the faces. For each one, a network from MediaPipe tells what is skin, in a small
//! part of the photo around the head, the upper body and the whole body: it only sees 256 x 256
//! pixels, and would miss small faces in the whole photo. Another one finds the eyes, brows and
//! lips, which are left out.

use std::path::{Path, PathBuf};

use eframe::egui::{Color32, CursorIcon, Pos2, Rect, Response, Stroke, StrokeKind, Ui, Vec2};
use ort::{session::Session, value::Tensor};
use rayon::prelude::*;

use crate::{
    blemishes::{self, Blemish},
    eyes::{self, Eye, Outline},
    gpu::Corners,
    layers::{self, Place, moves_photo},
    network::{Engine, Runner, Source},
    smart::{is_valid, numbers, ramp},
    theme,
    viewer::Controls,
};

const FACES_FILE: &str = "people/yunet-2023mar.onnx";
const SKIN_FILE: &str = "people/mediapipe-selfie-multiclass.onnx";
const LANDMARKS_FILE: &str = "people/mediapipe-face-landmarks.onnx";

/// The names of the files are also above.
pub const FILES: [(&str, Source); 3] = [
    (
        FACES_FILE,
        Source {
            name: FACES_FILE,
            url: "https://huggingface.co/opencv/face_detection_yunet/resolve/3cc26e7f1014a5ee5d74a42acee58bafc9d0a310/face_detection_yunet_2023mar.onnx",
            bytes: 232_589,
            sha256: "8f2383e4dd3cfbb4553ea8718107fc0423210dc964f9f4280604804ed2552fa4",
        },
    ),
    (
        SKIN_FILE,
        Source {
            name: SKIN_FILE,
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/mediapipe_selfie_multiclass.onnx",
            bytes: 16_454_469,
            sha256: "a198470a4edec350a33b8182c149e417effc5e61c0506b947f226e7a81b9a08e",
        },
    ),
    (
        LANDMARKS_FILE,
        Source {
            name: LANDMARKS_FILE,
            url: "https://huggingface.co/CyberTimon/RapidRAW-Models/resolve/16c1e0f0a03839bfba2fae0553400440500df561/mediapipe_face_landmarks.onnx",
            bytes: 4_920_998,
            sha256: "6524d596b4d9151b0d8d590844566261f21de5186ac38125bdcd1de6974b0bb4",
        },
    ),
];

/// Width and height of the pictures for YuNet, and for the others.
const FACES_INPUT: usize = 640;
const INPUT: usize = 256;
/// YuNet looks for faces in cells with these widths.
const STRIDES: [usize; 3] = [8, 16, 32];
/// Less sure ones are often something else.
const SURE: f32 = 0.7;
/// YuNet misses very large and very small faces. So it also sees the photo at half the size, and
/// in parts with this width, whose starts are this far apart. All as parts of the long edge.
const SIDES: [f32; 2] = [1.0, 2.0];
const TILE: f32 = 0.4;
const TILE_STEP: f32 = 0.3;
/// Two faces that share more than this part of the smaller one are the same.
const SAME: f32 = 0.5;
const MAX_FACES: usize = 32;

/// What the network for skin sees of a person: how wide, how far below the middle of the face,
/// and how much it counts. All but the last one are in sizes of the face.
const VIEWS: [[f32; 3]; 3] = [[3.2, 0.0, 1.0], [7.0, 2.0, 0.2], [12.0, 4.0, 0.04]];
/// It is unsure at the edges of its picture, so they count less, up to this many pixels.
const EDGE: f32 = 40.0;
/// Its classes, and how many there are.
const BODY: usize = 2;
const FACE: usize = 3;
const CLASSES: usize = 6;
/// The network for the eyes sees this much around the face.
const LANDMARKS_VIEW: f32 = 1.5;
/// Skin that is farther from a face belongs to nobody, in sizes of the face. See `distance`.
const FARTHEST: [f32; 2] = [6.0, 8.0];
/// A rectangle that is higher than this many faces is around the whole person.
const WITH_BODY: f64 = 2.2;

/// The points around the eyes, the brows and the lips, among those of the network.
const EYES: [&[usize]; 2] = [
    &[
        33, 246, 161, 160, 159, 158, 157, 173, 133, 155, 154, 153, 145, 144, 163, 7,
    ],
    &[
        263, 466, 388, 387, 386, 385, 384, 398, 362, 382, 381, 380, 374, 373, 390, 249,
    ],
];
const BROWS: [&[usize]; 2] = [
    &[70, 63, 105, 66, 107, 55, 65, 52, 53, 46],
    &[300, 293, 334, 296, 336, 285, 295, 282, 283, 276],
];
const LIPS: &[usize] = &[
    61, 185, 40, 39, 37, 0, 267, 269, 270, 409, 291, 375, 321, 405, 314, 17, 84, 181, 91, 146,
];
const LANDMARKS: usize = 478;
/// Around the whole face, and around each nostril.
const OVAL: &[usize] = &[
    10, 338, 297, 332, 284, 251, 389, 356, 454, 323, 361, 288, 397, 365, 379, 378, 400, 377, 152,
    148, 176, 149, 150, 136, 172, 58, 132, 93, 234, 127, 162, 21, 54, 103, 67, 109,
];
const NOSTRILS: [&[usize]; 2] = [
    &[98, 97, 2, 164, 60, 99, 240, 64],
    &[327, 326, 2, 164, 290, 328, 460, 294],
];
/// The outline ends below the hair, so its upper part reaches this much further up from the brows.
const FOREHEAD: f32 = 1.35;
/// The iris of each eye: its middle, and four points around it.
const IRISES: [usize; 2] = [468, 473];
/// Below each eye: the edge of the lower lid, and where the cheek starts, from one side to the
/// other.
const LIDS: [[usize; 7]; 2] = [
    [25, 110, 24, 23, 22, 26, 112],
    [255, 339, 254, 253, 252, 256, 341],
];
const BAGS: [[usize; 7]; 2] = [
    [111, 117, 118, 119, 120, 121, 128],
    [340, 346, 347, 348, 349, 350, 357],
];
/// For the eyes: how much of the photo is seen around them, and how high the cheek is that dark
/// circles are compared with. Both in sizes of the face.
const EYES_VIEW: f32 = 1.0;
const CHEEK: f32 = 0.1;
/// For blemishes: how much of the photo is seen around a face, as how many pixels, and how large
/// it must be in the photo, or there would be nothing to see.
const BLEMISHES_VIEW: f32 = 1.6;
const BLEMISHES_INPUT: usize = 1024;
const LEAST_FACE: f32 = 160.0;
/// How far away they have to be from the eyes, the brows, the lips and the nostrils, as parts
/// of the face. Lids and lips are red.
const MARGINS: [f32; 4] = [0.045, 0.015, 0.012, 0.01];
/// How sure the network for skin has to be.
const SURE_SKIN: f32 = 0.8;

/// Places are in pixels of the upright photo with a corrected lens.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Face {
    min: [f32; 2],
    max: [f32; 2],
    /// How much the head is tilted, in radians.
    tilt: f32,
    score: f32,
}

impl Face {
    #[cfg(test)]
    pub fn new(min: [f32; 2], max: [f32; 2]) -> Self {
        Self {
            min,
            max,
            tilt: 0.0,
            score: 1.0,
        }
    }

    pub fn middle(&self) -> [f32; 2] {
        [0, 1].map(|i| (self.min[i] + self.max[i]) / 2.0)
    }

    fn size(&self) -> f32 {
        (self.max[0] - self.min[0]).max(self.max[1] - self.min[1])
    }

    fn area(&self) -> f32 {
        (self.max[0] - self.min[0]).max(0.0) * (self.max[1] - self.min[1]).max(0.0)
    }

    fn shared(&self, other: &Self) -> f32 {
        let both = Self {
            min: [0, 1].map(|i| self.min[i].max(other.min[i])),
            max: [0, 1].map(|i| self.max[i].min(other.max[i])),
            ..*self
        };
        both.area() / self.area().min(other.area()).max(1e-6)
    }

    /// How unlikely something belongs to this person. The body is below the head.
    fn distance(&self, place: [f32; 2]) -> f32 {
        let middle = self.middle();
        let [right, down] = [0, 1].map(|i| (place[i] - middle[i]) / self.size());
        right.hypot(down * if down > 0.0 { 0.5 } else { 1.5 })
    }
}

/// Whose skin is wanted.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Who {
    /// The number of the face.
    Person(usize),
    Everyone,
    /// Two corners in the photo, from 0 to 1.
    Inside([[f64; 2]; 2]),
}

/// The skin of somebody, for each pixel of a mask from 0 to 1.
pub struct Skin {
    pub face: Vec<f32>,
    pub body: Vec<f32>,
    /// Whether the user wants the body as well.
    pub with_body: bool,
    /// How large the faces are, as a part of the long edge of the photo.
    pub face_size: Option<f32>,
    /// One pixel of the networks in pixels of the mask, for the edges of the face and the body.
    pub blocks: [f32; 2],
}

/// The eyes of somebody, for each pixel of a mask.
pub struct Eyes {
    /// From 0 to 1.
    pub irises: Vec<f32>,
    pub whites: Vec<f32>,
    /// The skin where dark circles can be.
    pub below: Vec<f32>,
    /// How much darker than the cheek it is there, in stops.
    pub circles: Vec<f32>,
    /// The red, green and blue of the dark circles minus those of the cheeks, in stops.
    pub tone: [f32; 3],
    /// See `Skin`.
    pub face_size: Option<f32>,
}

/// A square part of the photo, in its pixels, which may reach beyond it.
#[derive(Clone, Copy)]
struct View {
    middle: [f32; 2],
    side: f32,
    tilt: f32,
}

impl View {
    /// From a place in the view, from 0 to 1, to one in the photo.
    fn to_photo(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let (sin, cos) = self.tilt.sin_cos();
        let (x, y) = ((x - 0.5) * self.side, (y - 0.5) * self.side);
        [
            self.middle[0] + x * cos - y * sin,
            self.middle[1] + x * sin + y * cos,
        ]
    }

    /// The other way round.
    fn to_view(self, [x, y]: [f32; 2]) -> [f32; 2] {
        let (sin, cos) = self.tilt.sin_cos();
        let (x, y) = (x - self.middle[0], y - self.middle[1]);
        [x * cos + y * sin, y * cos - x * sin].map(|v| v / self.side + 0.5)
    }

    fn corners(self, photo: Vec2) -> Corners {
        [[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]].map(|at| {
            let [x, y] = self.to_photo(at);
            [x / photo.x, y / photo.y, 1.0]
        })
    }
}

/// Develops a part of the photo, as a square with this many pixels on each side.
pub type Picture<'a> = &'a dyn Fn(Corners, usize) -> Result<Vec<u8>, String>;

pub struct People {
    folder: PathBuf,
    faces: Runner,
    skin: Runner,
    landmarks: Runner,
}

impl People {
    /// All are small, so they are fast enough on the processor.
    pub fn new(engine: &Engine, folder: &Path) -> Self {
        let runner = || Runner::new(engine.clone(), true);
        Self {
            folder: folder.to_owned(),
            faces: runner(),
            skin: runner(),
            landmarks: runner(),
        }
    }

    /// All faces in a photo of this size, the largest one first.
    pub fn faces(&mut self, photo: Vec2, picture: Picture) -> Result<Vec<Face>, String> {
        let model = self.folder.join(FACES_FILE);
        let mut all = Vec::new();
        for view in search_views(photo) {
            let input = picture(view.corners(photo), FACES_INPUT)?;
            // Blue first.
            let input = channels(&input, [2, 1, 0]);
            let found = self.faces.run(&model, |session| look(session, &input))?;
            let is_tile = view.side < photo.max_elem();
            let found = found.into_iter().filter(|face| {
                // The other views see all of it.
                !is_tile || !is_cut(face, view, photo)
            });
            all.extend(found.map(|face| in_photo(face, view)));
        }
        Ok(without_doubles(all))
    }

    /// The skin in a mask of this size. `None` if nobody is there.
    pub fn skin(
        &mut self,
        photo: Vec2,
        picture: Picture,
        faces: &[Face],
        who: Who,
        size: [usize; 2],
    ) -> Result<Option<Skin>, String> {
        let chosen = choose(faces, who, photo);
        // Of the mask, in pixels of the photo.
        let pixel = photo.max_elem() / size[0].max(size[1]) as f32;
        let (mut views, blocks, with_body) = if chosen.is_empty() {
            let Who::Inside([min, max]) = who else {
                return Ok(None);
            };
            // Maybe a hand, or someone from behind.
            let (min, max) = (on_photo(min, photo), on_photo(max, photo));
            let side = 1.3 * (max[0] - min[0]).max(max[1] - min[1]);
            let middle = [0, 1].map(|i| (min[i] + max[i]) / 2.0);
            let view = View {
                middle,
                side,
                tilt: 0.0,
            };
            (vec![(view, 1.0)], [side; 2], true)
        } else {
            let average = chosen.iter().map(|i| faces[*i].size()).sum::<f32>();
            let average = average / chosen.len() as f32;
            let with_body = match who {
                Who::Inside([min, max]) => {
                    let largest = chosen.iter().map(|i| faces[*i].size()).fold(0.0, f32::max);
                    let [width, height] = [0, 1].map(|i| (max[i] - min[i]) * f64::from(photo[i]));
                    width.max(height) > WITH_BODY * f64::from(largest)
                }
                _ => true,
            };
            let blocks = [VIEWS[0][0] * average, VIEWS[1][0] * average];
            (views_of(faces, &chosen), blocks, with_body)
        };
        // Something too small would only show a few pixels of the photo.
        views.retain(|(view, _)| view.side > 8.0);
        if views.is_empty() {
            return Ok(None);
        }

        let mut sums = vec![[0.0_f32; 3]; size[0] * size[1]];
        let model = self.folder.join(SKIN_FILE);
        for (view, weight) in views {
            let input = picture(view.corners(photo), INPUT)?;
            let input = pixels(&input);
            let parts = self.skin.run(&model, |session| classify(session, &input))?;
            add_view(&mut sums, size, pixel, view, weight, &parts);
        }

        let mut holes = Vec::new();
        for i in &chosen {
            holes.extend(self.holes(photo, picture, &faces[*i])?);
        }
        let limits = match who {
            Who::Inside([min, max]) if with_body => {
                Some([on_photo(min, photo), on_photo(max, photo)])
            }
            _ => None,
        };
        let part = |(i, sum): (usize, &[f32; 3])| {
            let [face, body, weight] = *sum;
            if weight <= 1e-5 || face + body <= 0.01 * weight {
                return [0.0; 2];
            }
            let at = [i % size[0], i / size[0]].map(|v| (v as f32 + 0.5) * pixel);
            let inside =
                limits.is_none_or(|[min, max]| (0..2).all(|i| (min[i]..=max[i]).contains(&at[i])));
            let own = match (inside, who) {
                (false, _) => 0.0,
                // Also hands of someone whose face is hidden.
                (true, Who::Everyone) => 1.0,
                _ if chosen.is_empty() => 1.0,
                _ => belongs(faces, &chosen, at),
            };
            [face, body].map(|part| part / weight * own)
        };
        let parts: Vec<[f32; 2]> = sums.par_iter().enumerate().map(part).collect();
        let mut skin = Skin {
            face: parts.iter().map(|part| part[0]).collect(),
            body: parts.iter().map(|part| part[1]).collect(),
            with_body,
            face_size: face_size(faces, &chosen, photo),
            blocks: blocks.map(|side| side / INPUT as f32 / pixel),
        };
        skin.holes(&holes, size, pixel);
        Ok(Some(skin))
    }

    /// Pimples and the like in some of the faces, in pixels of the photo, and where it has looked.
    pub fn blemishes(
        &mut self,
        photo: Vec2,
        picture: Picture,
        faces: &[Face],
        who: Who,
    ) -> Result<(Vec<Blemish>, Vec<Searched>), String> {
        let mut all = Vec::new();
        let mut searched = Vec::new();
        for i in choose(faces, who, photo) {
            let face = &faces[i];
            if face.size() < LEAST_FACE {
                continue;
            }
            // Where the face cannot be seen well, it could be anything.
            let Some(points) = self.landmarks(photo, picture, face)? else {
                continue;
            };
            let view = View {
                middle: face.middle(),
                side: BLEMISHES_VIEW * face.size(),
                tilt: face.tilt,
            };
            let input = pixels(&picture(view.corners(photo), INPUT)?);
            let model = self.folder.join(SKIN_FILE);
            let parts = self.skin.run(&model, |session| classify(session, &input))?;
            let size = BLEMISHES_INPUT;
            let pixel = view.side / size as f32;
            let areas = Areas::new(&points, |at| view.to_view(at).map(|v| v * size as f32), {
                face.size() / pixel
            });
            let is_skin = |i: usize| {
                let at = [i % size, i / size].map(|v| v as f32 + 0.5);
                areas.contains(at) && skin_at(&parts, at.map(|v| v / size as f32)) > SURE_SKIN
            };
            let mut skin: Vec<bool> = (0..size * size).into_par_iter().map(is_skin).collect();
            let seen = picture(view.corners(photo), size)?;
            let found = blemishes::find(&seen, &mut skin, size, face.size() / pixel);
            all.extend(found.into_iter().map(|one| Blemish {
                place: view.to_photo(one.place.map(|v| v / size as f32)),
                radius: one.radius * pixel,
                ..one
            }));
            searched.push(Searched { view, skin });
        }
        Ok((all, searched))
    }

    /// The eyes in a mask of this size. `None` if there are none that can be seen well enough.
    pub fn eyes(
        &mut self,
        photo: Vec2,
        picture: Picture,
        faces: &[Face],
        who: Who,
        size: [usize; 2],
    ) -> Result<Option<Eyes>, String> {
        let count = size[0] * size[1];
        let chosen = choose(faces, who, photo);
        let mut all = Eyes {
            irises: vec![0.0; count],
            whites: vec![0.0; count],
            below: vec![0.0; count],
            circles: vec![0.0; count],
            tone: [0.0; 3],
            face_size: face_size(faces, &chosen, photo),
        };
        // Of the mask, in pixels of the photo.
        let pixel = photo.max_elem() / size[0].max(size[1]) as f32;
        let mut found = 0.0;
        for i in chosen {
            let face = &faces[i];
            if face.size() < LEAST_FACE {
                continue;
            }
            let Some(points) = self.landmarks(photo, picture, face)? else {
                continue;
            };
            let around = View {
                middle: face.middle(),
                side: BLEMISHES_VIEW * face.size(),
                tilt: face.tilt,
            };
            let input = pixels(&picture(around.corners(photo), INPUT)?);
            let model = self.folder.join(SKIN_FILE);
            let skin = self.skin.run(&model, |session| classify(session, &input))?;

            let middle = [0, 1].map(|i| IRISES.iter().map(|iris| points[*iris][i]).sum::<f32>());
            let view = View {
                middle: middle.map(|sum| sum / IRISES.len() as f32),
                side: EYES_VIEW * face.size(),
                tilt: face.tilt,
            };
            let side = BLEMISHES_INPUT;
            let place = |at: [f32; 2]| view.to_view(at).map(|v| v * side as f32);
            let is_skin = |i: usize| {
                let at = [i % side, i / side].map(|v| (v as f32 + 0.5) / side as f32);
                let at = around.to_view(view.to_photo(at));
                at.iter().all(|v| (0.0..1.0).contains(v)) && skin_at(&skin, at) > 0.5
            };
            let skin: Vec<bool> = (0..side * side).into_par_iter().map(is_skin).collect();
            let face_size = side as f32 / EYES_VIEW;
            let seen = picture(view.corners(photo), side)?;
            let eyes = [0, 1].map(|i| eye(&points, i, place, face_size));
            let Some(parts) = eyes::find(&seen, &skin, side, face_size, &eyes) else {
                continue;
            };
            let pairs = [
                (&mut all.irises, &parts.irises),
                (&mut all.whites, &parts.whites),
                (&mut all.below, &parts.below),
                (&mut all.circles, &parts.circles),
            ];
            for (all, part) in pairs {
                add_part(all, size, pixel, view, part);
            }
            (0..3).for_each(|c| all.tone[c] += parts.tone[c]);
            found += 1.0;
        }
        all.tone = all.tone.map(|sum| sum / f32::max(found, 1.0));
        Ok((found > 0.0).then_some(all))
    }

    /// The eyes, brows and lips of a face, and how softly they end. Empty if they are hidden.
    fn holes(&mut self, photo: Vec2, picture: Picture, face: &Face) -> Result<Vec<Hole>, String> {
        let Some(points) = self.landmarks(photo, picture, face)? else {
            return Ok(Vec::new());
        };
        let list = [EYES[0], EYES[1], BROWS[0], BROWS[1], LIPS];
        let hole = |list: &[usize]| Hole {
            outline: Outline(list.iter().map(|i| points[*i]).collect()),
            soft: 0.02 * face.size(),
        };
        Ok(list.into_iter().map(hole).collect())
    }

    /// All points of a face in pixels of the photo, or `None` if it is hidden.
    fn landmarks(
        &mut self,
        photo: Vec2,
        picture: Picture,
        face: &Face,
    ) -> Result<Option<Vec<[f32; 2]>>, String> {
        let view = View {
            middle: face.middle(),
            side: LANDMARKS_VIEW * face.size(),
            tilt: face.tilt,
        };
        let input = pixels(&picture(view.corners(photo), INPUT)?);
        let model = self.folder.join(LANDMARKS_FILE);
        let points = self.landmarks.run(&model, |session| {
            let input = tensor([1, INPUT, INPUT, 3], &input)?;
            let output = session.run(ort::inputs!["input_12" => input]);
            let output = output.map_err(|e| e.to_string())?;
            let (_, points) = numbers(output.get("Identity").ok_or("missing result")?)?;
            let (_, score) = numbers(output.get("Identity_1").ok_or("missing result")?)?;
            is_valid(points, 3 * LANDMARKS)?;
            is_valid(score, 1)?;
            Ok((score[0] > 0.0).then(|| points.to_vec()))
        })?;
        let place = |point: &[f32]| view.to_photo([point[0], point[1]].map(|v| v / INPUT as f32));
        Ok(points.map(|points| points.chunks_exact(3).map(place).collect()))
    }
}

impl Skin {
    fn holes(&mut self, holes: &[Hole], size: [usize; 2], pixel: f32) {
        for hole in holes {
            let edge = |i: usize, pick: fn(f32, f32) -> f32, start: f32, beyond: f32| {
                let farthest = hole
                    .outline
                    .0
                    .iter()
                    .map(|point| point[i])
                    .fold(start, pick);
                (((farthest + beyond * hole.soft) / pixel).max(0.0) as usize).min(size[i])
            };
            let min = [0, 1].map(|i| edge(i, f32::min, f32::MAX, -2.0));
            let max = [0, 1].map(|i| edge(i, f32::max, f32::MIN, 2.0));
            for y in min[1]..max[1] {
                for x in min[0]..max[0] {
                    let at = [x, y].map(|v| (v as f32 + 0.5) * pixel);
                    let keep = ramp(hole.distance(at) / hole.soft, [0.0, 1.0]);
                    self.face[y * size[0] + x] *= keep;
                    self.body[y * size[0] + x] *= keep;
                }
            }
        }
    }
}

/// Something in a face that is not skin, in pixels of the photo.
struct Hole {
    outline: Outline,
    soft: f32,
}

impl Hole {
    /// To the edge, or 0 inside.
    fn distance(&self, at: [f32; 2]) -> f32 {
        self.outline.distance(at).max(0.0)
    }
}

/// Where a face has been searched for blemishes.
pub struct Searched {
    view: View,
    /// A square of `BLEMISHES_INPUT` pixels, and whether each one is even skin.
    skin: Vec<bool>,
}

impl Searched {
    /// Whether there is only such skin around a place in the photo. All in its pixels.
    pub fn is_skin(&self, place: [f32; 2], radius: f32) -> bool {
        let size = BLEMISHES_INPUT as f32;
        let [x, y] = self.view.to_view(place).map(|v| v * size);
        let radius = radius * size / self.view.side;
        let ring = (0..24).map(|i| {
            let angle = (i % 12) as f32 / 12.0 * std::f32::consts::TAU;
            let away = if i < 12 { radius } else { radius / 2.0 };
            [x + away * angle.cos(), y + away * angle.sin()]
        });
        ring.chain([[x, y]]).all(|at| {
            at.iter().all(|v| (0.0..size).contains(v))
                && self.skin[at[1] as usize * BLEMISHES_INPUT + at[0] as usize]
        })
    }
}

/// Where blemishes can be: in the face, but not at its eyes, brows, lips and nostrils. In pixels of
/// a picture, where the face is upright.
struct Areas {
    outline: Hole,
    /// With how far away they have to be.
    others: Vec<(Hole, f32)>,
}

impl Areas {
    /// `place` turns a landmark into one of the picture, where the face has this size.
    fn new(points: &[[f32; 2]], place: impl Fn([f32; 2]) -> [f32; 2], face: f32) -> Self {
        let hole = |list: &[usize]| Hole {
            outline: Outline(list.iter().map(|i| place(points[*i])).collect()),
            soft: 1.0,
        };
        let brows = BROWS.map(hole);
        let heights =
            || (brows.iter()).flat_map(|brow| brow.outline.0.iter().map(|point| point[1]));
        let brow = heights().sum::<f32>() / heights().count() as f32;
        let mut outline = hole(OVAL);
        for point in &mut outline.outline.0 {
            // Nothing moves below the brows.
            point[1] = point[1].min(brow + FOREHEAD * (point[1] - brow));
        }
        let [eyes, brow_margin, lips, nostrils] = MARGINS.map(|margin| margin * face);
        let mut others = vec![(hole(LIPS), lips)];
        others.extend(EYES.map(|list| (hole(list), eyes)));
        others.extend(brows.map(|brow| (brow, brow_margin)));
        others.extend(NOSTRILS.map(|list| {
            let mut hole = hole(list);
            // One after the other around their middle.
            let count = hole.outline.0.len() as f32;
            let sum = |i: usize| hole.outline.0.iter().map(|point| point[i]).sum::<f32>() / count;
            let middle = [sum(0), sum(1)];
            let angle = |point: &[f32; 2]| (point[1] - middle[1]).atan2(point[0] - middle[0]);
            hole.outline.0.sort_by(|a, b| angle(a).total_cmp(&angle(b)));
            (hole, nostrils)
        }));
        Self { outline, others }
    }

    fn contains(&self, at: [f32; 2]) -> bool {
        self.outline.distance(at) == 0.0
            && (self.others.iter()).all(|(hole, margin)| hole.distance(at) > *margin)
    }
}

/// One of the two eyes. `place` turns a landmark into one of the picture, where the face has this
/// size.
fn eye(points: &[[f32; 2]], i: usize, place: impl Fn([f32; 2]) -> [f32; 2], face: f32) -> Eye {
    let at = |i: &usize| place(points[*i]);
    let iris = at(&IRISES[i]);
    let ring = (1..5).map(|next| at(&(IRISES[i] + next)));
    let radius = ring
        .map(|[x, y]| (x - iris[0]).hypot(y - iris[1]))
        .sum::<f32>()
        / 4.0;
    // From one side to the other, and back below.
    let between = |top: Vec<[f32; 2]>, bottom: Vec<[f32; 2]>| {
        Outline(top.into_iter().chain(bottom.into_iter().rev()).collect())
    };
    let bag: Vec<[f32; 2]> = BAGS[i].iter().map(at).collect();
    let lower = bag.iter().map(|[x, y]| [*x, y + CHEEK * face]).collect();
    Eye {
        opening: Outline(EYES[i].iter().map(at).collect()),
        iris,
        radius,
        below: between(LIDS[i].iter().map(at).collect(), bag.clone()),
        cheek: between(bag, lower),
    }
}

/// Adds what was found in a view, a square of `BLEMISHES_INPUT` pixels, to a mask for the photo.
fn add_part(mask: &mut [f32], size: [usize; 2], pixel: f32, view: View, part: &[f32]) {
    /// In each direction, as the pixels of a mask may be larger.
    const SAMPLES: usize = 4;
    // Also if it is tilted.
    let reach = view.side * std::f32::consts::FRAC_1_SQRT_2;
    let range = |i: usize| {
        let edge = |at: f32| ((at / pixel).max(0.0) as usize).min(size[i]);
        edge(view.middle[i] - reach)..edge(view.middle[i] + reach + pixel)
    };
    let (columns, rows) = (range(0), range(1));
    let side = BLEMISHES_INPUT;
    let lines = mask.par_chunks_exact_mut(size[0]).enumerate();
    lines
        .skip(rows.start)
        .take(rows.len())
        .for_each(|(y, line)| {
            for x in columns.clone() {
                let sample = |i: usize| {
                    let inside =
                        [i % SAMPLES, i / SAMPLES].map(|v| (v as f32 + 0.5) / SAMPLES as f32);
                    let at = view.to_view([
                        (x as f32 + inside[0]) * pixel,
                        (y as f32 + inside[1]) * pixel,
                    ]);
                    match at.iter().all(|v| (0.0..1.0).contains(v)) {
                        true => {
                            let [x, y] = at.map(|v| (v * side as f32) as usize);
                            part[y.min(side - 1) * side + x.min(side - 1)]
                        }
                        false => 0.0,
                    }
                };
                let sum: f32 = (0..SAMPLES * SAMPLES).map(sample).sum();
                line[x] = line[x].max(sum / (SAMPLES * SAMPLES) as f32);
            }
        });
}

/// How sure the network is that there is skin at a place from 0 to 1, between its pixels.
fn skin_at(parts: &[[f32; 2]], at: [f32; 2]) -> f32 {
    let at = at.map(|v| (v * INPUT as f32 - 0.5).clamp(0.0, INPUT as f32 - 1.001));
    let [x, y] = at.map(|v| v as usize);
    let [right, down] = at.map(|v| v.fract());
    let pixel = |x: usize, y: usize| parts[y * INPUT + x].iter().sum::<f32>();
    let row = |y: usize| pixel(x, y) * (1.0 - right) + pixel(x + 1, y) * right;
    row(y) * (1.0 - down) + row(y + 1) * down
}

fn on_photo(place: [f64; 2], photo: Vec2) -> [f32; 2] {
    [place[0] as f32 * photo.x, place[1] as f32 * photo.y]
}

/// The faces that are meant.
fn choose(faces: &[Face], who: Who, photo: Vec2) -> Vec<usize> {
    match who {
        Who::Person(i) => (i < faces.len()).then_some(i).into_iter().collect(),
        Who::Everyone => (0..faces.len()).collect(),
        Who::Inside([min, max]) => {
            let (min, max) = (on_photo(min, photo), on_photo(max, photo));
            let is_inside = |i: &usize| {
                let middle = faces[*i].middle();
                (0..2).all(|i| (min[i]..=max[i]).contains(&middle[i]))
            };
            (0..faces.len()).filter(is_inside).collect()
        }
    }
}

/// How much a place belongs to the chosen people, from 0 to 1, and not to others.
fn belongs(faces: &[Face], chosen: &[usize], at: [f32; 2]) -> f32 {
    let (mut own, mut other) = (f32::MAX, f32::MAX);
    for (i, face) in faces.iter().enumerate() {
        let closest = match chosen.contains(&i) {
            true => &mut own,
            false => &mut other,
        };
        *closest = closest.min(face.distance(at));
    }
    let is_closer = ramp(other - own, [-0.05, 0.05]);
    is_closer * (1.0 - ramp(own, FARTHEST))
}

/// That of the face in the middle, if there are several.
fn face_size(faces: &[Face], chosen: &[usize], photo: Vec2) -> Option<f32> {
    let mut sizes: Vec<f32> = chosen.iter().map(|i| faces[*i].size()).collect();
    sizes.sort_by(f32::total_cmp);
    Some(sizes.get(sizes.len() / 2)? / photo.max_elem())
}

/// What the network for skin has to see, and how much each view counts.
fn views_of(faces: &[Face], chosen: &[usize]) -> Vec<(View, f32)> {
    let mut views: Vec<(View, f32)> = Vec::new();
    for [side, down, weight] in VIEWS {
        for i in chosen {
            let size = faces[*i].size();
            let [x, y] = faces[*i].middle();
            let view = View {
                middle: [x, y + down * size],
                side: side * size,
                tilt: 0.0,
            };
            // In groups, others nearby are already in it.
            let is_known = |(other, _): &(View, f32)| {
                let away = [0, 1].map(|i| view.middle[i] - other.middle[i]);
                let is_similar = (0.7..1.4).contains(&(view.side / other.side));
                is_similar && away[0].hypot(away[1]) < 0.15 * view.side
            };
            if !views.iter().any(is_known) {
                views.push((view, weight));
            }
        }
    }
    views
}

/// Adds the parts of the face and the body that a view has found, and how much it counts.
fn add_view(
    sums: &mut [[f32; 3]],
    size: [usize; 2],
    pixel: f32,
    view: View,
    weight: f32,
    parts: &[[f32; 2]],
) {
    let start = [0, 1].map(|i| view.middle[i] - view.side / 2.0);
    let scale = INPUT as f32 / view.side;
    // In the picture of the network.
    let place = |i: usize, at: usize| ((at as f32 + 0.5) * pixel - start[i]) * scale;
    let range = |i: usize| {
        let first = (start[i] / pixel).max(0.0) as usize;
        let last = ((start[i] + view.side) / pixel).ceil().max(0.0) as usize;
        first.min(size[i])..last.min(size[i])
    };
    let (columns, rows) = (range(0), range(1));
    let skipped = rows.start;
    let rows = &mut sums[rows.start * size[0]..rows.end * size[0]];
    let rows = rows.par_chunks_exact_mut(size[0]).enumerate();
    rows.for_each(|(row, sums)| {
        let y = place(1, skipped + row);
        for column in columns.clone() {
            let x = place(0, column);
            let from_edge = [x, y, INPUT as f32 - x, INPUT as f32 - y];
            let from_edge = from_edge.into_iter().fold(EDGE, f32::min).max(0.0) / EDGE;
            let weight = weight * from_edge * from_edge;
            if weight <= 0.0 {
                continue;
            }
            let near = |at: f32| {
                let at = (at - 0.5).clamp(0.0, (INPUT - 1) as f32);
                (at as usize, (at as usize + 1).min(INPUT - 1), at.fract())
            };
            let ((left, right, along), (top, bottom, down)) = (near(x), near(y));
            let sum = &mut sums[column];
            for i in 0..2 {
                let mix = |row: usize| {
                    let row = &parts[row * INPUT..];
                    row[left][i] * (1.0 - along) + row[right][i] * along
                };
                sum[i] += weight * (mix(top) * (1.0 - down) + mix(bottom) * down);
            }
            sum[2] += weight;
        }
    });
}

/// Where to look for faces.
fn search_views(photo: Vec2) -> Vec<View> {
    let long = photo.max_elem();
    let view = |middle: [f32; 2], side: f32| View {
        middle,
        side,
        tilt: 0.0,
    };
    let middle = [photo.x / 2.0, photo.y / 2.0];
    let mut views: Vec<View> = SIDES.iter().map(|side| view(middle, side * long)).collect();
    let side = TILE * long;
    let middles = |length: f32| {
        let steps = ((length - side) / (TILE_STEP * long)).ceil().max(0.0);
        let first = if steps > 0.0 { side } else { length } / 2.0;
        let step = (length - side) / steps.max(1.0);
        (0..=steps as usize).map(move |i| first + i as f32 * step)
    };
    for y in middles(photo.y) {
        views.extend(middles(photo.x).map(|x| view([x, y], side)));
    }
    views
}

/// Whether a face in a part of the photo, from 0 to 1, may go on outside of it.
fn is_cut(face: &Face, view: View, photo: Vec2) -> bool {
    const NEAR: f32 = 0.02;
    (0..2).any(|i| {
        let start = view.middle[i] - view.side / 2.0;
        // Nothing is beyond the edge of the photo.
        let before = face.min[i] < NEAR && start > 1.0;
        let after = face.max[i] > 1.0 - NEAR && start + view.side < photo[i] - 1.0;
        before || after
    })
}

fn in_photo(face: Face, view: View) -> Face {
    Face {
        min: view.to_photo(face.min),
        max: view.to_photo(face.max),
        ..face
    }
}

/// The surest one of those that are the same face.
fn without_doubles(mut faces: Vec<Face>) -> Vec<Face> {
    faces.sort_by(|a, b| b.score.total_cmp(&a.score));
    let mut kept: Vec<Face> = Vec::new();
    for face in faces {
        if kept.iter().all(|other| other.shared(&face) < SAME) {
            kept.push(face);
        }
    }
    kept.sort_by(|a, b| b.area().total_cmp(&a.area()));
    kept.truncate(MAX_FACES);
    kept
}

/// From red, green, blue and alpha to one of them after the other, from 0 to 255.
fn channels(picture: &[u8], order: [usize; 3]) -> Vec<f32> {
    let channel = |i: usize| {
        picture
            .chunks_exact(4)
            .map(move |pixel| f32::from(pixel[i]))
    };
    order.into_iter().flat_map(channel).collect()
}

/// The same pixel by pixel, from 0 to 1.
fn pixels(picture: &[u8]) -> Vec<f32> {
    let pixel = |pixel: &[u8]| [0, 1, 2].map(|i| f32::from(pixel[i]) / 255.0);
    picture.chunks_exact(4).flat_map(pixel).collect()
}

fn tensor(shape: [usize; 4], values: &[f32]) -> Result<Tensor<f32>, String> {
    Tensor::from_array((shape, values.to_vec())).map_err(|e| e.to_string())
}

/// The faces in a picture, whose places are from 0 to 1.
fn look(session: &mut Session, input: &[f32]) -> Result<Vec<Face>, String> {
    let input = tensor([1, 3, FACES_INPUT, FACES_INPUT], input)?;
    let output = session.run(ort::inputs!["input" => input]);
    let output = output.map_err(|e| e.to_string())?;
    let mut faces = Vec::new();
    for stride in STRIDES {
        let width = FACES_INPUT / stride;
        let list = |name: &str, count: usize| {
            let value = output.get(format!("{name}_{stride}"));
            let (_, values) = numbers(value.ok_or("missing result")?)?;
            is_valid(values, count * width * width)?;
            Ok::<_, String>(values)
        };
        let (classes, objects) = (list("cls", 1)?, list("obj", 1)?);
        let (boxes, points) = (list("bbox", 4)?, list("kps", 10)?);
        for i in 0..width * width {
            let score = (classes[i].clamp(0.0, 1.0) * objects[i].clamp(0.0, 1.0)).sqrt();
            if score < SURE {
                continue;
            }
            let cell = [(i % width) as f32, (i / width) as f32];
            let part = stride as f32 / FACES_INPUT as f32;
            let (place, points) = (&boxes[i * 4..][..4], &points[i * 10..][..10]);
            let middle = [0, 1].map(|i| (cell[i] + place[i]) * part);
            let half = [0, 1].map(|i| place[2 + i].min(10.0).exp() * part / 2.0);
            // From the eye at the left of the picture to the other one.
            let eye = |i: usize| [0, 1].map(|axis| points[2 * i + axis] + cell[axis]);
            let (left, right) = (eye(0), eye(1));
            let between = [0, 1].map(|i| right[i] - left[i]);
            let tilt = between[1].atan2(between[0]);
            let apart = between[0].hypot(between[1]) * part;
            faces.push(Face {
                min: [0, 1].map(|i| middle[i] - half[i]),
                max: [0, 1].map(|i| middle[i] + half[i]),
                // Seen from the side, the eyes are too close to tell.
                tilt: if apart > 0.3 * half[0] { tilt } else { 0.0 },
                score,
            });
        }
    }
    Ok(faces)
}

/// How likely each pixel belongs to the skin of a face and of a body.
fn classify(session: &mut Session, input: &[f32]) -> Result<Vec<[f32; 2]>, String> {
    let input = tensor([1, INPUT, INPUT, 3], input)?;
    let output = session.run(ort::inputs!["input_29" => input]);
    let output = output.map_err(|e| e.to_string())?;
    let (_, values) = numbers(output.get("Identity").ok_or("missing result")?)?;
    is_valid(values, INPUT * INPUT * CLASSES)?;
    let pixel = |values: &[f32]| {
        let highest = values.iter().copied().fold(f32::MIN, f32::max);
        let sum: f32 = values.iter().map(|v| (v - highest).exp()).sum();
        [FACE, BODY].map(|i| (values[i] - highest).exp() / sum)
    };
    Ok(values.chunks_exact(CLASSES).map(pixel).collect())
}

/// Lets the user choose between several people in the photo.
pub struct Chooser {
    pub faces: Vec<Face>,
    /// Whether it is for blemishes, and not for a layer.
    pub for_blemishes: bool,
    /// Where the rectangle starts, while it is drawn.
    corner: Option<Pos2>,
}

impl Chooser {
    pub fn new(faces: Vec<Face>) -> Self {
        Self {
            faces,
            for_blemishes: false,
            corner: None,
        }
    }

    pub fn for_blemishes(faces: Vec<Face>) -> Self {
        Self {
            for_blemishes: true,
            ..Self::new(faces)
        }
    }

    /// What is left for the view.
    pub fn controls(&self, ui: &Ui) -> Controls {
        ui.input(|i| Controls {
            click: false,
            drag: self.corner.is_none() && (moves_photo(i) || !i.pointer.primary_down()),
            wheel: true,
        })
    }

    /// Shows the faces. Returns whom the user has chosen.
    pub fn interact(&mut self, ui: &Ui, response: &Response, place: &Place) -> Option<Who> {
        let painter = ui.painter_at(response.rect);
        let on_screen = |face: &Face| {
            // A bit larger, to see all of the face.
            let (middle, half) = (face.middle(), 0.6 * face.size());
            let corners = [[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]].map(|side| {
                let at = [0, 1].map(|i| middle[i] + side[i] * half);
                place.to_screen([0, 1].map(|i| f64::from(at[i] / place.size[i])))
            });
            Rect::from_points(&corners)
        };
        let frames: Vec<Rect> = self.faces.iter().map(on_screen).collect();
        let pointer = response.hover_pos().filter(|_| self.corner.is_none());
        let pointed = pointer.and_then(|at| {
            let near = frames
                .iter()
                .enumerate()
                .filter(|(_, rect)| rect.contains(at));
            let near = near.min_by(|(_, a), (_, b)| {
                (a.center().distance(at)).total_cmp(&b.center().distance(at))
            });
            near.map(|(i, _)| i)
        });
        for (i, frame) in frames.iter().enumerate() {
            let (width, color) = match pointed == Some(i) {
                true => (3.0_f32, theme::accent()),
                false => (1.5_f32, theme::ON_PHOTO),
            };
            let shadow = Stroke::new(width + 2.0, Color32::from_black_alpha(90));
            for stroke in [shadow, Stroke::new(width, color)] {
                painter.rect_stroke(*frame, 4.0, stroke, StrokeKind::Middle);
            }
        }
        let corners = layers::select_corners(ui, response, place, &mut self.corner)?;
        if pointed.is_some() && !ui.input(moves_photo) {
            ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
        }
        match corners[0] == corners[1] {
            true => pointed.map(Who::Person),
            false => Some(Who::Inside(corners)),
        }
    }
}

#[cfg(test)]
mod tests {
    use eframe::egui::vec2;

    use super::*;

    const PHOTO: Vec2 = vec2(6000.0, 4000.0);

    fn face(x: f32, y: f32, size: f32, score: f32) -> Face {
        Face {
            min: [x - size / 2.0, y - size / 2.0],
            max: [x + size / 2.0, y + size / 2.0],
            tilt: 0.0,
            score,
        }
    }

    #[test]
    fn the_search_covers_the_whole_photo() {
        for photo in [
            PHOTO,
            vec2(4000.0, 6000.0),
            vec2(9000.0, 1000.0),
            vec2(500.0, 500.0),
        ] {
            let views = search_views(photo);
            let tiles = &views[SIDES.len()..];
            for i in 0..100 {
                let at = [(i % 10) as f32, (i / 10) as f32].map(|v| (v + 0.5) / 10.0);
                let at = [at[0] * photo.x, at[1] * photo.y];
                let has =
                    |view: &View| (0..2).all(|i| (at[i] - view.middle[i]).abs() <= view.side / 2.0);
                assert!(tiles.iter().any(has), "{photo} {at:?}");
            }
            assert!(tiles.len() <= 9, "{}", tiles.len());
        }
    }

    #[test]
    fn faces_are_only_found_once() {
        let faces = without_doubles(vec![
            face(1000.0, 1000.0, 400.0, 0.8),
            face(1010.0, 990.0, 420.0, 0.9),
            // A part of the same one.
            face(1100.0, 1100.0, 150.0, 0.75),
            face(2000.0, 1000.0, 700.0, 0.8),
        ]);
        let found: Vec<_> = faces.iter().map(|f| (f.middle()[0], f.score)).collect();
        assert_eq!(found, [(2000.0, 0.8), (1010.0, 0.9)]);
    }

    #[test]
    fn rectangles_choose_who_is_inside() {
        let faces = [
            face(1000.0, 1000.0, 300.0, 0.9),
            face(3000.0, 1000.0, 300.0, 0.9),
        ];
        let inside = |min: [f64; 2], max: [f64; 2]| choose(&faces, Who::Inside([min, max]), PHOTO);
        assert_eq!(inside([0.1, 0.1], [0.3, 0.9]), [0]);
        assert_eq!(inside([0.4, 0.1], [0.6, 0.4]), [1]);
        assert_eq!(inside([0.0, 0.0], [1.0, 1.0]), [0, 1]);
        assert!(inside([0.7, 0.5], [0.9, 0.9]).is_empty());
        assert_eq!(choose(&faces, Who::Person(1), PHOTO), [1]);
        assert!(choose(&faces, Who::Person(2), PHOTO).is_empty());
        assert_eq!(choose(&faces, Who::Everyone, PHOTO), [0, 1]);
    }

    #[test]
    fn skin_belongs_to_the_closest_person() {
        let faces = [
            face(1000.0, 1000.0, 300.0, 0.9),
            face(1600.0, 1000.0, 300.0, 0.9),
        ];
        // The own face, a hand far below, and the other face.
        assert_eq!(belongs(&faces, &[0], [1000.0, 1000.0]), 1.0);
        assert_eq!(belongs(&faces, &[0], [900.0, 2500.0]), 1.0);
        assert_eq!(belongs(&faces, &[0], [1600.0, 1000.0]), 0.0);
        assert!((belongs(&faces, &[0], [1300.0, 1400.0]) - 0.5).abs() < 0.01);
        // Both, and nobody.
        assert_eq!(belongs(&faces, &[0, 1], [1300.0, 1400.0]), 1.0);
        assert_eq!(belongs(&faces, &[0, 1], [5500.0, 1000.0]), 0.0);
    }

    #[test]
    fn eyes_and_lips_are_left_out() {
        let size = [60, 40];
        let mut skin = Skin {
            face: vec![1.0; 60 * 40],
            body: vec![0.5; 60 * 40],
            with_body: true,
            face_size: None,
            blocks: [1.0; 2],
        };
        let hole = Hole {
            outline: Outline(vec![
                [1000.0, 1000.0],
                [2000.0, 1000.0],
                [2000.0, 2000.0],
                [1000.0, 2000.0],
            ]),
            soft: 200.0,
        };
        skin.holes(&[hole], size, 100.0);
        let at = |x: usize, y: usize| (skin.face[y * 60 + x], skin.body[y * 60 + x]);
        assert_eq!(at(15, 15), (0.0, 0.0));
        assert_eq!(at(25, 15), (1.0, 0.5));
        let soft = at(20, 15).0;
        assert!(soft > 0.0 && soft < 0.5, "{soft}");
    }

    #[test]
    fn views_are_added_where_they_are() {
        let size = [60, 40];
        let mut sums = vec![[0.0; 3]; 60 * 40];
        let view = View {
            middle: [1000.0, 1000.0],
            side: 2000.0,
            tilt: 0.0,
        };
        // A face in the left half.
        let parts: Vec<_> = (0..INPUT * INPUT)
            .map(|i| {
                if i % INPUT < INPUT / 2 {
                    [1.0, 0.0]
                } else {
                    [0.0, 1.0]
                }
            })
            .collect();
        add_view(&mut sums, size, 100.0, view, 1.0, &parts);
        let at = |x: usize, y: usize| sums[y * 60 + x];
        assert_eq!(at(6, 10), [1.0, 0.0, 1.0]);
        assert_eq!(at(13, 10), [0.0, 1.0, 1.0]);
        assert!(at(0, 10)[2] < 0.1, "unsure at the edge");
        assert_eq!(at(25, 10), [0.0; 3]);
    }

    /// Needs the internet: `cargo test the_networks_for_skin_are_available -- --ignored`
    #[test]
    #[ignore]
    fn the_networks_for_skin_are_available() {
        let folder = std::env::temp_dir().join(format!("raw-power-skin-{}", std::process::id()));
        for (name, source) in &FILES {
            crate::network::download(source, &folder.join(name), |_| true).unwrap();
        }
        std::fs::remove_dir_all(&folder).unwrap();
    }
}
