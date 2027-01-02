//! Photos merged from others: HDR photos from different exposures, focus stacks, stars with less
//! noise, panoramas, scenes without what moves, and the lights of several photos.
//!
//! A merged photo is a small file next to its photos. It tells which ones were used and how
//! they fit, so its pixels can be made again at any time. They are kept in a cache.

use std::{
    collections::HashSet,
    fs::{self, File},
    hash::{DefaultHasher, Hash, Hasher},
    io::Write,
    path::{Path, PathBuf},
    process,
    sync::{Mutex, OnceLock},
    time::SystemTime,
};

use raw_power_merge::{
    Alignment, Background, Camera, Canvas, Exposure, FocusMerger, Glass, HotPixels, Matrix, Merger,
    Movement, Outline, Overlap, Patches, Points, Projection, SceneMerger, Sharpness, Sky, Small,
    SmallCopy, StarMerger, Stitcher, Summary, View, align, apply, faults, find_background,
    find_lights, find_seams, find_stars, find_turns, follow_stars, ghosts, inverse, multiply,
    prepare, repair, sharpest, stands_still, stops_between,
};
use rawler::Orientation;
use serde_json::{Value, json};

use crate::{
    denoise::{self, Image},
    file_name, info, jpeg,
    lens::{IDENTITY, Lens, Source},
    profile::{DEFAULT_CURVE, ToneCurve},
    raw::{self, Exposed, Photo, SameColors},
    thumbnails::prune,
    variants::original,
};

const EXTENSION: &str = "rawpower";
/// Increase when files change in a way that older versions of the app cannot read.
const VERSION: u64 = 1;
/// Increase when the pixels or their format change.
const CACHE_VERSION: u32 = 1;
/// Roughly 30 photos.
const MAX_CACHE_BYTES: u64 = 4 << 30;
/// Photos less similar than this do not show the same.
const SIMILAR: f64 = 0.5;
/// At least this part of a photo has to be comparable with the next one.
const COMPARED: f64 = 0.01;
/// The same for photos with a different focus, where most is blurred.
const COMPARED_FOCUS: f64 = 0.002;
/// How many stops the camera can be wrong about the exposure.
const PLAUSIBLE: f32 = 1.0;

const CANCELLED: &str = "Cancelled";

/// What to do about things that moved between the photos.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Ghosts {
    Off,
    #[default]
    Low,
    High,
}

impl Ghosts {
    pub const ALL: [Self; 3] = [Self::Off, Self::Low, Self::High];

    pub fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Low => "Low",
            Self::High => "High",
        }
    }

    fn strength(self) -> Option<usize> {
        match self {
            Self::Off => None,
            Self::Low => Some(0),
            Self::High => Some(1),
        }
    }
}

/// How to merge photos of the stars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stars {
    /// The ground does not move with the stars.
    pub sharp_ground: bool,
    /// Also planes, and everything else that is only bright in one photo.
    pub remove_satellites: bool,
}

impl Default for Stars {
    fn default() -> Self {
        Self {
            sharp_ground: true,
            remove_satellites: true,
        }
    }
}

/// How to merge photos side by side.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Panorama {
    pub projection: Projection,
    /// Leave out the borders, where no photo is.
    pub crop: bool,
}

impl Default for Panorama {
    fn default() -> Self {
        Self {
            projection: Projection::Automatic,
            crop: true,
        }
    }
}

pub const PROJECTIONS: [Projection; 4] = [
    Projection::Automatic,
    Projection::Flat,
    Projection::Cylinder,
    Projection::Sphere,
];

pub fn projection_name(projection: Projection) -> &'static str {
    match projection {
        Projection::Automatic => "Automatic",
        Projection::Flat => "Flat",
        Projection::Cylinder => "Cylinder",
        Projection::Sphere => "Sphere",
    }
}

/// Why photos are merged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    /// Different exposures, for all of the light.
    Hdr(Ghosts),
    /// Different focus, to make everything sharp.
    Focus,
    /// Stars, for less noise.
    Stars(Stars),
    /// Side by side, for a wide view.
    Panorama(Panorama),
    /// The same scene several times, to remove people and everything else that moves.
    Empty,
    /// The same scene at night, for the lights of all photos, such as fireworks.
    Lights(Overlap),
}

impl Kind {
    /// Part of the names of new files.
    fn name(self) -> &'static str {
        match self {
            Self::Hdr(_) => "HDR",
            Self::Focus => "Focus",
            Self::Stars(_) => "Stars",
            Self::Panorama(_) => "Panorama",
            Self::Empty => "Empty",
            Self::Lights(_) => "Lights",
        }
    }

    /// Whether the user can leave out photos and bring them back later.
    pub fn has_choice(self) -> bool {
        matches!(self, Self::Empty | Self::Lights(_))
    }

    /// What happens where lights meet.
    pub fn overlap(self) -> Overlap {
        match self {
            Self::Lights(overlap) => overlap,
            _ => Overlap::default(),
        }
    }

    /// How many photos are needed.
    pub fn least(self) -> usize {
        match self {
            // With two, nobody knows which one shows the background.
            Self::Empty => 3,
            _ => 2,
        }
    }
}

const OVERLAPS: [(Overlap, &str); 2] = [(Overlap::Brightest, "brightest"), (Overlap::Sum, "sum")];

/// What the file of a merged photo contains.
#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
    /// Names the pixels in the cache, so the file can be moved.
    id: String,
    size: [usize; 2],
    pub kind: Kind,
    /// Position of the photo that decides about the brightness and where things are.
    main: usize,
    /// How much the lens bends the sky, or a panorama.
    bend: f64,
    /// For panoramas, where 1 is half of the diagonal of a photo. Otherwise 0.
    focal: f64,
    /// From the longest to the shortest exposure, or in the order of their names.
    pub photos: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Part {
    /// In the same folder.
    pub name: String,
    /// For panoramas, the matrix is how the camera was turned.
    exposure: Exposure,
    /// Whether it is visible, and not left out by the user.
    pub is_used: bool,
}

/// The folder for the pixels. Without it, they are made each time.
static CACHE: OnceLock<PathBuf> = OnceLock::new();
/// Merging needs much memory, and nobody should do the same work twice.
static MERGING: Mutex<()> = Mutex::new(());

pub fn set_cache(folder: Option<PathBuf>) {
    if let Some(folder) = folder
        && fs::create_dir_all(&folder).is_ok()
    {
        // Set only once, when the app starts.
        let _ = CACHE.set(folder);
    }
}

pub fn is_merged(path: &Path) -> bool {
    original(path)
        .extension()
        .is_some_and(|ext| ext == EXTENSION)
}

/// What to show on a merged photo. Only looks at its name, so it is fast.
pub fn label(path: &Path) -> &'static str {
    let name = file_name(path);
    match () {
        () if name.contains("-Empty") => "Empty",
        () if name.contains("-Focus") => "Focus",
        () if name.contains("-HDR") => "HDR",
        () if name.contains("-Lights") => "Lights",
        () if name.contains("-Panorama") => "Panorama",
        () if name.contains("-Stars") => "Stars",
        // The user has renamed it.
        () => "Merged",
    }
}

impl Recipe {
    pub fn read(path: &Path) -> Result<Self, String> {
        if !is_merged(path) {
            return Err("This is not a merged photo.".to_owned());
        }
        let text = fs::read_to_string(original(path)).map_err(|e| e.to_string())?;
        Self::parse(&text)
    }

    fn parse(text: &str) -> Result<Self, String> {
        let json: Value = serde_json::from_str(text).map_err(|_| DAMAGED)?;
        let is_known = ["hdr", "focus", "stars", "panorama", "empty", "lights"]
            .iter()
            .any(|kind| json["kind"] == *kind);
        if json["version"].as_u64().is_some_and(|v| v > VERSION) || !is_known {
            return Err("This merged photo needs a newer version of Raw Power.".to_owned());
        }
        Self::from_json(&json).ok_or_else(|| DAMAGED.to_owned())
    }

    fn from_json(json: &Value) -> Option<Self> {
        let number = |value: &Value| Some(value.as_u64()? as usize);
        let id = json["id"].as_str()?;
        // It becomes the name of a file.
        let is_plain = !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit());
        let photos = json["photos"].as_array()?.iter().map(|part| {
            let name = part["file"].as_str()?;
            // Never outside of the folder.
            if Path::new(name).file_name()? != name {
                return None;
            }
            let numbers: Vec<f64> = (part["placement"].as_array()?.iter())
                .map(Value::as_f64)
                .collect::<Option<_>>()?;
            let matrix: &[f64; 9] = numbers.as_slice().try_into().ok()?;
            let matrix: Matrix = [0, 1, 2].map(|y| [0, 1, 2].map(|x| matrix[3 * y + x]));
            let stops = part["stops"].as_f64()? as f32;
            Some(Part {
                name: name.to_owned(),
                exposure: Exposure { matrix, stops },
                is_used: part["used"].as_bool().unwrap_or(true),
            })
        });
        let kind = match json["kind"].as_str()? {
            "focus" => Kind::Focus,
            "empty" => Kind::Empty,
            "lights" => Kind::Lights(
                (OVERLAPS.iter())
                    .find_map(|(overlap, name)| (json["overlap"] == *name).then_some(*overlap))?,
            ),
            "stars" => Kind::Stars(Stars {
                sharp_ground: json["sharp_ground"].as_bool()?,
                remove_satellites: json["remove_satellites"].as_bool()?,
            }),
            "panorama" => Kind::Panorama(Panorama {
                projection: (PROJECTIONS.into_iter())
                    .find(|projection| json["projection"] == projection_name(*projection))?,
                crop: json["crop"].as_bool()?,
            }),
            _ => Kind::Hdr(*(Ghosts::ALL.iter()).find(|ghosts| json["ghosts"] == ghosts.name())?),
        };
        let recipe = Self {
            id: id.to_owned(),
            size: [number(&json["width"])?, number(&json["height"])?],
            kind,
            main: number(&json["main"])?,
            bend: json["bend"].as_f64().unwrap_or(0.0),
            focal: json["focal"].as_f64().unwrap_or(0.0),
            photos: photos.collect::<Option<_>>()?,
        };
        let has_focal = recipe.focal > 0.0 || !matches!(kind, Kind::Panorama(_));
        let has_main = recipe
            .photos
            .get(recipe.main)
            .is_some_and(|main| main.is_used);
        (is_plain && has_focal && has_main).then_some(recipe)
    }

    fn to_json(&self) -> Value {
        let photos: Vec<Value> = (self.photos.iter())
            .map(|part| {
                let mut json = json!({
                    "file": part.name,
                    "stops": part.exposure.stops,
                    "placement": part.exposure.matrix.as_flattened(),
                });
                if !part.is_used {
                    json["used"] = json!(false);
                }
                json
            })
            .collect();
        let mut json = json!({
            "version": VERSION,
            "kind": self.kind.name().to_lowercase(),
            "id": self.id,
            "width": self.size[0],
            "height": self.size[1],
            "main": self.main,
            "photos": photos,
        });
        match self.kind {
            Kind::Hdr(ghosts) => json["ghosts"] = json!(ghosts.name()),
            Kind::Focus | Kind::Empty => {}
            Kind::Lights(overlap) => {
                let name = OVERLAPS.iter().find(|(own, _)| *own == overlap);
                json["overlap"] = json!(name.map(|(_, name)| name));
            }
            Kind::Stars(stars) => {
                json["sharp_ground"] = json!(stars.sharp_ground);
                json["remove_satellites"] = json!(stars.remove_satellites);
                json["bend"] = json!(self.bend);
            }
            Kind::Panorama(panorama) => {
                json["projection"] = json!(projection_name(panorama.projection));
                json["crop"] = json!(panorama.crop);
                json["bend"] = json!(self.bend);
                json["focal"] = json!(self.focal);
            }
        }
        json
    }

    /// `path` is that of the merged photo.
    pub fn main(&self, path: &Path) -> PathBuf {
        path.with_file_name(&self.photos[self.main].name)
    }

    pub fn paths(&self, path: &Path) -> Vec<PathBuf> {
        (self.photos.iter())
            .map(|part| path.with_file_name(&part.name))
            .collect()
    }

    /// How many photos are visible.
    pub fn count(&self) -> usize {
        self.photos.iter().filter(|part| part.is_used).count()
    }

    /// Without the photos that the user has left out.
    fn only_used(mut self) -> Self {
        let before = &self.photos[..self.main];
        self.main = before.iter().filter(|part| part.is_used).count();
        self.photos.retain(|part| part.is_used);
        self
    }

    fn cached(&self) -> Option<PathBuf> {
        Some(
            CACHE
                .get()?
                .join(format!("{}-{CACHE_VERSION}.bin", self.id)),
        )
    }
}

const DAMAGED: &str = "The file of this merged photo is damaged.";

/// Width and height, before rotation.
pub fn size(path: &Path) -> Option<(usize, usize)> {
    let [width, height] = Recipe::read(path).ok()?.size;
    Some((width, height))
}

pub fn load(path: &Path) -> Result<Photo, String> {
    let recipe = Recipe::read(path)?;
    let restore = || {
        let mut photo = from_bytes(&denoise::read(&recipe.cached()?)?)?;
        if let Kind::Panorama(_) = recipe.kind {
            photo.lens = Err(CORRECTED);
        }
        Some(photo)
    };
    if let Some(photo) = restore() {
        return Ok(photo);
    }
    let _lock = MERGING.lock().unwrap_or_else(|e| e.into_inner());
    // Somebody else may have just made it.
    if let Some(photo) = restore() {
        return Ok(photo);
    }
    let recipe = recipe.only_used();
    let photo = Series::new(recipe.paths(path)).merge(&recipe, &|_| true)?;
    keep(&recipe, &photo);
    Ok(photo)
}

fn keep(recipe: &Recipe, photo: &Photo) {
    if let Some(file) = recipe.cached() {
        denoise::write(&file, &to_bytes(photo));
        if let Some(cache) = CACHE.get() {
            prune(cache, "bin", MAX_CACHE_BYTES);
        }
    }
}

/// What the camera says about the exposure, in stops.
pub fn exposure(path: &Path) -> Option<f32> {
    let exif = info::metadata(path)?.exif;
    let number = |value: &Option<_>| info::ratio(value.as_ref()?).filter(|v| *v > 0.0);
    let time = number(&exif.exposure_time)?;
    // Lenses without contacts do not tell their aperture.
    let aperture = number(&exif.fnumber).unwrap_or(1.0);
    let iso = info::iso(&exif).map_or(100.0, f64::from);
    Some((time / (aperture * aperture) * iso / 100.0).log2() as f32)
}

/// Photos of the same scene. Only one is in the memory at a time, as they are large.
struct Series {
    paths: Vec<PathBuf>,
    colors: Option<SameColors>,
    /// The last one often is needed again.
    loaded: Option<(usize, Exposed)>,
}

impl Series {
    fn new(paths: Vec<PathBuf>) -> Self {
        Self {
            paths,
            colors: None,
            loaded: None,
        }
    }

    /// The first one that is loaded decides about the colours.
    fn load(&mut self, index: usize) -> Result<&Exposed, String> {
        if self.loaded.as_ref().is_none_or(|(i, _)| *i != index) {
            // Before loading the next one, or both would need memory.
            self.loaded = None;
            let path = &self.paths[index];
            let name = file_name(path);
            if !path.exists() {
                return Err(format!("“{name}” is missing. It is part of this photo."));
            }
            let photo =
                raw::exposed(path, self.colors).map_err(|error| format!("{name}: {error}"))?;
            self.colors.get_or_insert(photo.colors);
            self.loaded = Some((index, photo));
        }
        let (_, photo) = self.loaded.as_ref().ok_or(CANCELLED)?;
        Ok(photo)
    }

    /// `progress` gets values from 0 to 1, and returns false to stop.
    fn merge(&mut self, recipe: &Recipe, progress: &dyn Fn(f32) -> bool) -> Result<Photo, String> {
        let count = recipe.photos.len();
        if let Kind::Stars(stars) = recipe.kind {
            return self.merge_stars(recipe, stars, progress);
        }
        if let Kind::Panorama(panorama) = recipe.kind {
            let mut looks = Vec::new();
            self.look_around(
                recipe.main,
                &|done| progress(0.4 * done),
                &mut |_, photo, _| {
                    looks.push(Look::new(photo));
                },
            )?;
            // They came in this order.
            looks.rotate_right(recipe.main);
            return self.stitch(recipe, panorama, looks, &|done| progress(0.4 + 0.6 * done));
        }
        if recipe.kind.has_choice() {
            let mut patches: Vec<Option<Patches>> = (0..count).map(|_| None).collect();
            for done in 0..count {
                // The main one decides about the colours.
                let i = (recipe.main + done) % count;
                if !progress(0.5 * done as f32 / count as f32) {
                    return Err(CANCELLED.to_owned());
                }
                let photo = &self.load(i)?.photo;
                if [photo.width, photo.height] != recipe.size {
                    return Err("The photos do not have the same size any more.".to_owned());
                }
                patches[i] = Some(Patches::new(&photo.pixels, photo.width, Patches::CELL));
            }
            let patches: Vec<Patches> = patches.into_iter().flatten().collect();
            return self.bring_together(recipe, patches, &|done| progress(0.5 + 0.5 * done));
        }
        let mut seen = Vec::new();
        let [width, height] = recipe.size;
        let mut hot = HotPixels::new(width, height);
        for i in 0..count {
            // The main one decides about the colours.
            let i = (recipe.main + i) % count;
            if !progress(0.5 * seen.len() as f32 / count as f32) {
                return Err(CANCELLED.to_owned());
            }
            let Exposed { photo, lost, .. } = self.load(i)?;
            if [photo.width, photo.height] != recipe.size {
                return Err("The photos do not have the same size any more.".to_owned());
            }
            let pixels = &photo.pixels;
            seen.push(match recipe.kind {
                Kind::Hdr(_) => (i, Some(Summary::new(pixels, lost, width, false).0), None),
                _ => {
                    hot.look(pixels);
                    (i, None, Some(Sharpness::new(pixels, width)))
                }
            });
        }
        seen.sort_by_key(|(i, ..)| *i);
        let progress = |done| progress(0.5 + 0.5 * done);
        match recipe.kind {
            Kind::Hdr(ghosts) => {
                let summaries: Vec<Summary> = seen.into_iter().filter_map(|seen| seen.1).collect();
                self.add_up(recipe, ghosts, &summaries, &progress)
            }
            _ => {
                let sharpness = seen.into_iter().filter_map(|seen| seen.2).collect();
                self.blend(recipe, sharpness, &hot.found(), &progress)
            }
        }
    }

    fn merge_stars(
        &mut self,
        recipe: &Recipe,
        stars: Stars,
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<Photo, String> {
        let count = recipe.photos.len();
        let mut night = Night::new(count, recipe.main);
        for done in 0..count {
            // The main one decides about the colours.
            let i = (recipe.main + done) % count;
            if !progress(0.5 * done as f32 / count as f32) {
                return Err(CANCELLED.to_owned());
            }
            let photo = &self.load(i)?.photo;
            if [photo.width, photo.height] != recipe.size {
                return Err("The photos do not have the same size any more.".to_owned());
            }
            night.look(i, photo);
        }
        self.add_nights(recipe, stars, night, &|done| progress(0.5 + 0.5 * done))
    }

    /// For stars.
    fn add_nights(
        &mut self,
        recipe: &Recipe,
        stars: Stars,
        night: Night,
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<Photo, String> {
        let movements: Vec<Movement> = (recipe.photos.iter())
            .map(|part| Movement {
                matrix: part.exposure.matrix,
                bend: recipe.bend,
            })
            .collect();
        let hot = night.hot.map_or(Vec::new(), HotPixels::found);
        let faults = faults(hot, recipe.size, &movements);
        let mut order: Vec<usize> = (0..recipe.photos.len()).collect();
        order.sort_by_key(|i| *i != recipe.main);
        let sky = match stars.sharp_ground {
            true => {
                let small = order
                    .iter()
                    .filter_map(|i| Some((night.small[*i].as_ref()?, movements[*i])));
                Sky::find(&small.collect::<Vec<_>>(), recipe.size, &faults)
            }
            false => Sky::everywhere(recipe.size),
        };
        let mut merger = StarMerger::new(recipe.size, sky, faults, stars.remove_satellites);
        let mut main = None;
        for (done, i) in order.iter().enumerate() {
            if !progress(done as f32 / order.len() as f32) {
                return Err(CANCELLED.to_owned());
            }
            self.load(*i)?;
            let (_, Exposed { mut photo, .. }) = self.loaded.take().ok_or(CANCELLED)?;
            let gain = (-recipe.photos[*i].exposure.stops).exp2();
            merger.add(&mut photo.pixels, &movements[*i], gain);
            if *i == recipe.main {
                main = Some(photo.without_pixels());
            }
        }
        let mut photo = main.ok_or(DAMAGED)?;
        photo.pixels = merger.finish();
        Ok(photo)
    }

    /// Loads each photo once, starting with the main one, and makes sure that all have one size.
    fn same_size(
        &mut self,
        main: usize,
        look: &mut dyn FnMut(usize, &Photo),
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<[usize; 2], String> {
        let mut size = None;
        self.look_around(main, progress, &mut |i, photo, _| {
            let own = [photo.width, photo.height];
            // Otherwise, one is upright.
            if *size.get_or_insert(Some(own)) != Some(own) {
                size = Some(None);
            }
            look(i, photo);
        })?;
        let different = "All photos need to have the same size.";
        size.flatten().ok_or_else(|| different.to_owned())
    }

    /// Loads each photo once, starting with the main one, which decides about the colours.
    fn look_around(
        &mut self,
        main: usize,
        progress: &dyn Fn(f32) -> bool,
        look: &mut dyn FnMut(usize, &Photo, &[bool]),
    ) -> Result<(), String> {
        let count = self.paths.len();
        let mut sides = None;
        for done in 0..count {
            if !progress(done as f32 / count as f32) {
                return Err(CANCELLED.to_owned());
            }
            let i = (main + done) % count;
            let Exposed { photo, lost, .. } = self.load(i)?;
            // Some may be upright.
            let own = [photo.width.min(photo.height), photo.width.max(photo.height)];
            if *sides.get_or_insert(own) != own {
                return Err("All photos need to have the same size.".to_owned());
            }
            look(i, photo, lost);
        }
        Ok(())
    }

    /// For a panorama.
    fn stitch(
        &mut self,
        recipe: &Recipe,
        panorama: Panorama,
        looks: Vec<Look>,
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<Photo, String> {
        let (mut cameras, mut copies) = (Vec::new(), Vec::new());
        for (look, part) in looks.into_iter().zip(&recipe.photos) {
            cameras.push(Camera {
                view: look.view,
                turn: part.exposure.matrix,
                focal: recipe.focal,
                bend: recipe.bend,
            });
            copies.push(look.copy);
        }
        let canvas = Canvas::new(cameras, panorama.projection, panorama.crop)?;
        let [width, height] = canvas.size;
        let gains: Vec<f32> = (recipe.photos.iter())
            .map(|part| (-part.exposure.stops).exp2())
            .collect();
        let labels = find_seams(&canvas, &copies, &gains, recipe.main);
        drop(copies);
        let mut stitcher = Stitcher::new(canvas, labels);
        // The main one first, as it decides about the colours.
        let mut order: Vec<usize> = (0..recipe.photos.len())
            .filter(|i| *i == recipe.main || stitcher.needs(*i))
            .collect();
        order.sort_by_key(|i| *i != recipe.main);
        let mut main = None;
        for (done, i) in order.iter().enumerate() {
            if !progress((done as f32 + 0.5) / (order.len() + 1) as f32) {
                return Err(CANCELLED.to_owned());
            }
            self.load(*i)?;
            let (_, Exposed { mut photo, .. }) = self.loaded.take().ok_or(CANCELLED)?;
            stitcher.add(std::mem::take(&mut photo.pixels), *i, gains[*i]);
            if *i == recipe.main {
                main = Some(photo);
            }
        }
        let main = main.ok_or(DAMAGED)?;
        Ok(Photo {
            width,
            height,
            pixels: stitcher.finish(),
            orientation: Orientation::Normal,
            lens: Err(CORRECTED),
            ..main.without_pixels()
        })
    }

    /// For an empty scene, and for lights.
    fn bring_together(
        &mut self,
        recipe: &Recipe,
        patches: Vec<Patches>,
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<Photo, String> {
        let photos: Vec<_> = (patches.iter().zip(&recipe.photos))
            .map(|(patches, part)| (patches, part.exposure))
            .collect();
        let background = background(recipe.kind, &photos, recipe.main);
        drop(patches);
        let mut merger = SceneMerger::new(background, recipe.kind.overlap());
        // The main one first, as it decides about the colours.
        let mut order: Vec<usize> = (0..recipe.photos.len()).collect();
        order.sort_by_key(|i| *i != recipe.main);
        let mut main = None;
        for (done, i) in order.iter().enumerate() {
            if !progress(done as f32 / order.len() as f32) {
                return Err(CANCELLED.to_owned());
            }
            let photo = &self.load(*i)?.photo;
            merger.add(&photo.pixels, *i, &recipe.photos[*i].exposure);
            if *i == recipe.main {
                main = Some(photo.without_pixels());
            }
        }
        self.loaded = None;
        let mut photo = main.ok_or(DAMAGED)?;
        photo.pixels = merger.finish();
        Ok(photo)
    }

    /// For a focus stack.
    fn blend(
        &mut self,
        recipe: &Recipe,
        mut sharpness: Vec<Sharpness>,
        hot: &[usize],
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<Photo, String> {
        let matrices = recipe.photos.iter().map(|part| part.exposure.matrix);
        prepare(&mut sharpness);
        let pairs: Vec<_> = sharpness.iter().zip(matrices).collect();
        let mut merger = FocusMerger::new(recipe.size, sharpest(&pairs, recipe.main));
        drop(sharpness);
        // The main one first, as it decides about the colours.
        let mut order: Vec<usize> = (0..recipe.photos.len())
            .filter(|i| *i == recipe.main || merger.needs(*i))
            .collect();
        order.sort_by_key(|i| *i != recipe.main);
        let mut main = None;
        for (done, i) in order.iter().enumerate() {
            if !progress(done as f32 / order.len() as f32) {
                return Err(CANCELLED.to_owned());
            }
            self.load(*i)?;
            let (_, Exposed { mut photo, .. }) = self.loaded.take().ok_or(CANCELLED)?;
            repair(&mut photo.pixels, recipe.size, hot);
            let Exposure { matrix, stops } = recipe.photos[*i].exposure;
            merger.add(&photo.pixels, *i, &matrix, (-stops).exp2());
            if *i == recipe.main {
                main = Some(photo.without_pixels());
            }
        }
        let mut photo = main.ok_or(DAMAGED)?;
        photo.pixels = merger.finish();
        Ok(photo)
    }

    /// For an HDR photo.
    fn add_up(
        &mut self,
        recipe: &Recipe,
        ghosts_to_remove: Ghosts,
        summaries: &[Summary],
        progress: &dyn Fn(f32) -> bool,
    ) -> Result<Photo, String> {
        let exposures: Vec<Exposure> = recipe.photos.iter().map(|part| part.exposure).collect();
        let used = ghosts_to_remove.strength().map(|strength| {
            let photos: Vec<_> = summaries.iter().zip(exposures.iter().copied()).collect();
            ghosts(&photos, recipe.main, strength)
        });
        let darkest =
            (0..exposures.len()).min_by(|a, b| exposures[*a].stops.total_cmp(&exposures[*b].stops));
        let mut order: Vec<usize> = (0..exposures.len()).collect();
        // Saves loading that one again.
        if let Some((loaded, _)) = self.loaded {
            order.sort_by_key(|i| *i != loaded);
        }
        let [width, height] = recipe.size;
        let mut merger = Merger::new(width, height);
        let mut main = None;
        for (done, i) in order.into_iter().enumerate() {
            if !progress(done as f32 / exposures.len() as f32) {
                return Err(CANCELLED.to_owned());
            }
            let photo = &self.load(i)?.photo;
            let used = used.as_ref().map_or(&[][..], |used| &used[i]);
            let is_darkest = darkest == Some(i);
            merger.add(
                &photo.pixels,
                &summaries[i],
                &exposures[i],
                used,
                is_darkest,
            );
            if i == recipe.main {
                main = Some(photo.without_pixels());
            }
        }
        self.loaded = None;
        let mut photo = main.ok_or(DAMAGED)?;
        photo.pixels = merger.finish();
        Ok(photo)
    }
}

/// What all photos have in common. `main` only matters for an empty scene.
pub fn background(kind: Kind, photos: &[(&Patches, Exposure)], main: usize) -> Background {
    match kind {
        Kind::Lights(_) => {
            let photos = photos.iter().map(|(patches, e)| (*patches, e.stops));
            find_lights(&photos.collect::<Vec<_>>())
        }
        _ => find_background(photos, main),
    }
}

/// What has to be known about the photos of a panorama before merging them.
struct Look {
    view: View,
    copy: SmallCopy,
}

impl Look {
    fn new(photo: &Photo) -> Self {
        let size = [photo.width, photo.height];
        let glass = photo.lens.as_ref().map_or(Glass::default(), |lens| Glass {
            distortion: lens.distortion.map_or(Vec::new(), |v| v.to_vec()),
            fringes: lens.fringes.map_or(Vec::new(), |v| v.to_vec()),
            corners: lens.corners.map_or(Vec::new(), |v| v.to_vec()),
            to_camera: photo.to_camera,
        });
        Self {
            view: View {
                size,
                flips: photo.orientation.to_flips(),
                glass,
            },
            copy: SmallCopy::new(&photo.pixels, size),
        }
    }
}

/// What has to be known about photos of the stars before merging them.
struct Night {
    main: usize,
    small: Vec<Option<Small>>,
    hot: Option<HotPixels>,
}

impl Night {
    fn new(count: usize, main: usize) -> Self {
        Self {
            main,
            small: (0..count).map(|_| None).collect(),
            hot: None,
        }
    }

    fn look(&mut self, i: usize, photo: &Photo) {
        if Small::is_needed(i, self.small.len(), self.main) {
            self.small[i] = Some(Small::new(&photo.pixels, photo.width));
        }
        (self.hot)
            .get_or_insert_with(|| HotPixels::new(photo.width, photo.height))
            .look(&photo.pixels);
    }
}

impl Photo {
    /// What a merged photo gets from its main one.
    fn without_pixels(&self) -> Self {
        Self {
            pixels: Vec::new(),
            lens: self.lens.clone(),
            can_denoise: NO_DENOISING,
            ..*self
        }
    }
}

const CORRECTED: &str = "Panoramas are corrected already";
const NO_DENOISING: Result<(), &str> = Err("Does not work with merged photos");

type Fit = (Exposure, Summary);

/// How the photos of a series fit. Also returns those that do not. `look` gets each photo once.
fn find_exposures(
    series: &mut Series,
    stops: &[f32],
    main: usize,
    is_focus: bool,
    look: &mut dyn FnMut(usize, &Photo),
    progress: &dyn Fn(f32) -> bool,
) -> Result<(Vec<Option<Fit>>, [usize; 2]), String> {
    let mut found: Vec<Option<Fit>> = stops.iter().map(|_| None).collect();
    let mut load = |series: &mut Series, i: usize| -> Result<_, String> {
        let Exposed { photo, lost, .. } = series.load(i)?;
        let (summary, outline) = Summary::new(&photo.pixels, lost, photo.width, is_focus);
        look(i, photo);
        Ok((summary, outline, [photo.width, photo.height]))
    };
    let (summary, main_outline, size) = load(series, main)?;
    found[main] = Some((Exposure::MAIN, summary));
    // From the main one to longer and to shorter exposures, as neighbours are the most similar.
    let longer: Vec<usize> = (0..main).rev().collect();
    let shorter: Vec<usize> = (main + 1..stops.len()).collect();
    let mut done = 1;
    for direction in [longer, shorter] {
        let mut before: Option<(usize, Outline)> = None;
        for i in direction {
            if !progress(done as f32 / stops.len() as f32) {
                return Err(CANCELLED.to_owned());
            }
            done += 1;
            let (summary, outline, own_size) = load(series, i)?;
            if own_size != size {
                return Err("All photos need to have the same size.".to_owned());
            }
            let (last, last_outline) = match &before {
                Some((last, outline)) => (*last, outline),
                None => (main, &main_outline),
            };
            let Some((last_exposure, last_summary)) = &found[last] else {
                continue;
            };
            let compared = if is_focus { COMPARED_FOCUS } else { COMPARED };
            let fits =
                |found: &Alignment| found.similarity >= SIMILAR && found.compared >= compared;
            let Some(step) = align(last_outline, &outline, None).filter(fits) else {
                continue;
            };
            let expected = stops[i] - stops[last];
            let measured = stops_between(last_summary, &summary, &step.matrix)
                .filter(|measured| (measured - expected).abs() < PLAUSIBLE);
            let mut matrix = multiply(&step.matrix, &last_exposure.matrix);
            // Small errors would add up. With a different focus, only neighbours are similar.
            if last != main
                && !is_focus
                && let Some(direct) = align(&main_outline, &outline, Some(matrix)).filter(fits)
                && direct.compared > 0.2
            {
                matrix = direct.matrix;
            }
            let exposure = Exposure {
                matrix,
                stops: last_exposure.stops + measured.unwrap_or(expected),
            };
            found[i] = Some((exposure, summary));
            before = Some((i, outline));
        }
    }
    Ok((found, size))
}

/// A new merged photo.
#[derive(Clone, Debug, PartialEq)]
pub struct Created {
    pub path: PathBuf,
    pub kind: Kind,
    /// Names of photos that did not fit.
    pub left_out: Vec<String>,
}

/// Merges photos of the same folder. `progress` gets values from 0 to 1, and returns false to
/// stop.
pub fn create(
    photos: &[PathBuf],
    kind: Kind,
    progress: &dyn Fn(f32) -> bool,
) -> Result<Created, String> {
    check(photos)?;
    if kind.has_choice() {
        return create_chosen(photos, &[], kind, progress);
    }
    if let Kind::Stars(stars) = kind {
        return create_stars(photos, stars, progress);
    }
    if let Kind::Panorama(panorama) = kind {
        return create_panorama(photos, panorama, progress);
    }
    let is_focus = kind == Kind::Focus;
    let mut ordered = Vec::new();
    for photo in photos {
        let stops = match is_focus {
            // Cameras change the focus step by step, so the names are in the right order.
            true => 0.0,
            false => exposure(photo)
                .ok_or_else(|| format!("{} does not tell its exposure.", file_name(photo)))?,
        };
        ordered.push((stops, photo.clone()));
    }
    ordered.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let (stops, paths): (Vec<f32>, Vec<PathBuf>) = ordered.into_iter().unzip();
    let middle = paths.len() / 2;

    let _lock = MERGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut series = Series::new(paths.clone());
    let mut sharpness: Vec<Option<Sharpness>> = paths.iter().map(|_| None).collect();
    let mut hot: Option<HotPixels> = None;
    let mut look = |i: usize, photo: &Photo| {
        if is_focus {
            sharpness[i] = Some(Sharpness::new(&photo.pixels, photo.width));
            hot.get_or_insert_with(|| HotPixels::new(photo.width, photo.height))
                .look(&photo.pixels);
        }
    };
    let (found, size) =
        find_exposures(&mut series, &stops, middle, is_focus, &mut look, &|done| {
            progress(0.5 * done)
        })?;
    let (mut parts, mut summaries, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
    let (mut used, mut main) = (Vec::new(), 0);
    for (i, found) in found.into_iter().enumerate() {
        let name = file_name(&paths[i]);
        let Some((exposure, summary)) = found else {
            left_out.push(name);
            continue;
        };
        if i == middle {
            main = parts.len();
        }
        parts.push(Part {
            name,
            exposure,
            is_used: true,
        });
        summaries.push(summary);
        used.push(i);
    }
    if parts.len() < 2 {
        return Err("These photos do not show the same.".to_owned());
    }
    if is_focus {
        main = narrowest(&parts, size[0]);
        let to_main = parts[main].exposure;
        let back = inverse(&to_main.matrix);
        for part in &mut parts {
            part.exposure.matrix = multiply(&part.exposure.matrix, &back);
            part.exposure.stops -= to_main.stops;
        }
        parts[main].exposure = Exposure::MAIN;
    }
    series.paths = used.iter().map(|i| paths[*i].clone()).collect();
    series.loaded = (series.loaded.take())
        .and_then(|(i, photo)| Some((used.iter().position(|used| *used == i)?, photo)));
    let recipe = Recipe {
        id: new_id(&paths),
        size,
        kind,
        main,
        bend: 0.0,
        focal: 0.0,
        photos: parts,
    };
    let progress = |done: f32| progress(0.5 + 0.45 * done);
    let photo = match kind {
        Kind::Hdr(ghosts) => series.add_up(&recipe, ghosts, &summaries, &progress)?,
        _ => {
            // The main photo decides about the colours, now that it is known.
            series.colors = None;
            series.loaded = None;
            let sharpness = used.iter().filter_map(|i| sharpness[*i].take()).collect();
            let hot = hot.map_or(Vec::new(), HotPixels::found);
            series.blend(&recipe, sharpness, &hot, &progress)?
        }
    };
    if !progress(1.0) {
        return Err(CANCELLED.to_owned());
    }
    finish(&series, &recipe, &photo, left_out)
}

/// Whether these photos can be merged with each other at all.
pub fn check(photos: &[PathBuf]) -> Result<(), String> {
    if photos.iter().any(|photo| is_merged(photo)) {
        return Err("Merged photos cannot be merged again.".to_owned());
    }
    let jpegs = photos.iter().filter(|photo| jpeg::is_jpeg(photo)).count();
    if jpegs > 0 && jpegs < photos.len() {
        return Err("RAW photos and JPEGs cannot be merged with each other.".to_owned());
    }
    if photos.len() < 2 {
        return Err(TOO_FEW.to_owned());
    }
    Ok(())
}

/// The same as `create` for the kinds where the user can leave out some of the photos.
pub fn create_chosen(
    photos: &[PathBuf],
    unused: &[PathBuf],
    kind: Kind,
    progress: &dyn Fn(f32) -> bool,
) -> Result<Created, String> {
    check(photos)?;
    let (recipe, photo, left_out) = merge_chosen(photos, unused, kind, progress)?;
    keep(&recipe, &photo);
    let first = photos.iter().filter(|photo| !unused.contains(photo)).min();
    Ok(Created {
        path: write_new(first.ok_or(TOO_FEW)?, &recipe)?,
        kind,
        left_out,
    })
}

/// Makes a photo of `create_chosen` again, with other photos or settings.
pub fn change_chosen(
    path: &Path,
    unused: &[PathBuf],
    kind: Kind,
    progress: &dyn Fn(f32) -> bool,
) -> Result<(), String> {
    let old = Recipe::read(path)?;
    let (recipe, photo, left_out) = merge_chosen(&old.paths(path), unused, kind, progress)?;
    if let Some(name) = left_out.first() {
        return Err(format!("{name} does not fit to the others."));
    }
    replace(path, &old, &recipe, &photo)
}

/// The stops of photos, if all are known. Otherwise, they are treated as if they were the same.
pub fn exposures(photos: &[PathBuf]) -> Vec<f32> {
    let stops: Option<Vec<f32>> = photos.iter().map(|path| exposure(path)).collect();
    stops.unwrap_or_else(|| vec![0.0; photos.len()])
}

/// How a photo fits, without errors that are smaller than what is visible. Moving the pixels
/// would only make them softer.
pub fn steady(exposure: Exposure, size: [usize; 2]) -> Exposure {
    const VISIBLE: f64 = 0.3;
    let [width, height] = size.map(|size| size as f64);
    let corners = [[0.0, 0.0], [width, 0.0], [0.0, height], [width, height]];
    let is_still = corners.iter().all(|corner| {
        let [x, y] = apply(&exposure.matrix, *corner);
        (x - corner[0]).hypot(y - corner[1]) < VISIBLE
    });
    match is_still {
        true => Exposure {
            stops: exposure.stops,
            ..Exposure::MAIN
        },
        false => exposure,
    }
}

/// Returns the recipe with all photos that the user can choose from, the pixels, and the names of
/// photos that do not fit.
fn merge_chosen(
    photos: &[PathBuf],
    unused: &[PathBuf],
    kind: Kind,
    progress: &dyn Fn(f32) -> bool,
) -> Result<(Recipe, Photo, Vec<String>), String> {
    let too_few = || match kind {
        Kind::Empty => "At least three photos are needed.".to_owned(),
        _ => TOO_FEW.to_owned(),
    };
    let is_used = |path: &&PathBuf| !unused.contains(path);
    let mut paths: Vec<PathBuf> = photos.iter().filter(is_used).cloned().collect();
    if paths.len() < kind.least() {
        return Err(too_few());
    }
    // Neighbours are the most similar, also in their light.
    paths.sort();
    let stops = exposures(&paths);
    let middle = paths.len() / 2;

    let _lock = MERGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut series = Series::new(paths.clone());
    let mut patches: Vec<Option<Patches>> = paths.iter().map(|_| None).collect();
    let mut look = |i: usize, photo: &Photo| {
        patches[i] = Some(Patches::new(&photo.pixels, photo.width, Patches::CELL));
    };
    let first_half = |done: f32| progress(0.5 * done);
    let (found, size) = match kind {
        Kind::Empty => {
            let (found, size) =
                find_exposures(&mut series, &stops, middle, false, &mut look, &first_half)?;
            let found = found.into_iter().enumerate().map(|(i, found)| {
                if let Some((exposure, _)) = found {
                    return Some(steady(exposure, size));
                }
                let brighter = stops[i] - stops[middle];
                let (first, own) = (patches[middle].as_ref()?, patches[i].as_ref()?);
                stands_still(first, own, brighter).then_some(Exposure {
                    stops: brighter,
                    ..Exposure::MAIN
                })
            });
            (found.collect(), size)
        }
        _ => {
            // Fireworks would mislead the alignment, and the rest is too dark for it.
            let size = series.same_size(middle, &mut look, &first_half)?;
            let exposures = stops.iter().map(|own| {
                Some(Exposure {
                    stops: own - stops[middle],
                    ..Exposure::MAIN
                })
            });
            (exposures.collect::<Vec<_>>(), size)
        }
    };
    let (mut parts, mut kept, mut left_out) = (Vec::new(), Vec::new(), Vec::new());
    let (mut used, mut main) = (Vec::new(), 0);
    for (i, (found, patches)) in found.into_iter().zip(patches).enumerate() {
        let name = file_name(&paths[i]);
        let Some((exposure, patches)) = found.zip(patches) else {
            left_out.push(name);
            continue;
        };
        if i == middle {
            main = parts.len();
        }
        parts.push(Part {
            name,
            exposure,
            is_used: true,
        });
        kept.push(patches);
        used.push(i);
    }
    if parts.len() < kind.least() {
        return Err(match left_out.is_empty() {
            true => too_few(),
            false => "These photos do not show the same.".to_owned(),
        });
    }
    series.paths = used.iter().map(|i| paths[*i].clone()).collect();
    series.loaded = (series.loaded.take())
        .and_then(|(i, photo)| Some((used.iter().position(|used| *used == i)?, photo)));
    let mut recipe = Recipe {
        id: new_id(&paths),
        size,
        kind,
        main,
        bend: 0.0,
        focal: 0.0,
        photos: parts,
    };
    let photo = series.bring_together(&recipe, kept, &|done| progress(0.5 + 0.45 * done))?;
    if !progress(0.95) {
        return Err(CANCELLED.to_owned());
    }
    let rest = photos.iter().filter(|path| unused.contains(path));
    recipe.photos.extend(rest.map(|path| Part {
        name: file_name(path),
        exposure: Exposure::MAIN,
        is_used: false,
    }));
    Ok((recipe, photo, left_out))
}

fn finish(
    series: &Series,
    recipe: &Recipe,
    photo: &Photo,
    left_out: Vec<String>,
) -> Result<Created, String> {
    keep(recipe, photo);
    let first = series.paths.iter().min().ok_or(TOO_FEW)?;
    Ok(Created {
        path: write_new(first, recipe)?,
        kind: recipe.kind,
        left_out,
    })
}

fn create_stars(
    photos: &[PathBuf],
    stars: Stars,
    progress: &dyn Fn(f32) -> bool,
) -> Result<Created, String> {
    // Stars move step by step, and the names are in the order of the time.
    let mut paths = photos.to_vec();
    paths.sort();
    let stops: Vec<Option<f32>> = paths.iter().map(|path| exposure(path)).collect();
    let middle = paths.len() / 2;

    let _lock = MERGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut series = Series::new(paths.clone());
    let mut night = Night::new(paths.len(), middle);
    let mut places = vec![Vec::new(); paths.len()];
    let mut size = None;
    for done in 0..paths.len() {
        if !progress(0.5 * done as f32 / paths.len() as f32) {
            return Err(CANCELLED.to_owned());
        }
        let i = (middle + done) % paths.len();
        let photo = &series.load(i)?.photo;
        let own = [photo.width, photo.height];
        if *size.get_or_insert(own) != own {
            return Err("All photos need to have the same size.".to_owned());
        }
        places[i] = find_stars(&photo.pixels, photo.width);
        night.look(i, photo);
    }
    let size = size.ok_or(TOO_FEW)?;
    let found = follow_stars(&places, size, middle);
    if found.iter().flatten().count() < 2 {
        return Err("The app did not find the same stars in these photos.".to_owned());
    }
    let (mut parts, mut left_out, mut small) = (Vec::new(), Vec::new(), Vec::new());
    let (mut used, mut main, mut bend) = (Vec::new(), 0, 0.0);
    for (i, (found, own)) in found.into_iter().zip(night.small).enumerate() {
        let name = file_name(&paths[i]);
        let Some(movement) = found else {
            left_out.push(name);
            continue;
        };
        if i == middle {
            main = parts.len();
        }
        bend = movement.bend;
        // Cameras do what they say in the dark, where nothing else can be measured.
        let difference = stops[i].zip(stops[middle]).map(|(own, main)| own - main);
        parts.push(Part {
            name,
            exposure: Exposure {
                matrix: movement.matrix,
                stops: difference.unwrap_or(0.0),
            },
            is_used: true,
        });
        small.push(own);
        used.push(paths[i].clone());
    }
    night.small = small;
    series.paths = used;
    series.loaded = None;
    let recipe = Recipe {
        id: new_id(&paths),
        size,
        kind: Kind::Stars(stars),
        main,
        bend,
        focal: 0.0,
        photos: parts,
    };
    let photo = series.add_nights(&recipe, stars, night, &|done| progress(0.5 + 0.45 * done))?;
    if !progress(1.0) {
        return Err(CANCELLED.to_owned());
    }
    finish(&series, &recipe, &photo, left_out)
}

fn create_panorama(
    photos: &[PathBuf],
    panorama: Panorama,
    progress: &dyn Fn(f32) -> bool,
) -> Result<Created, String> {
    let mut paths = photos.to_vec();
    paths.sort();
    // Only the differences matter.
    let stops: Vec<Option<f32>> = paths.iter().map(|path| exposure(path)).collect();
    let stops: Vec<f32> = match stops.iter().all(Option::is_some) {
        true => stops.into_iter().flatten().collect(),
        false => vec![0.0; paths.len()],
    };
    let middle = paths.len() / 2;
    // Relative to half of the diagonal of 35 mm film.
    let focal = (info::read(&paths[middle]).focal).map(|focal| focal / 21.63);

    let _lock = MERGING.lock().unwrap_or_else(|e| e.into_inner());
    let mut series = Series::new(paths.clone());
    let mut found: Vec<(usize, Points, Look)> = Vec::new();
    series.look_around(
        middle,
        &|done| progress(0.4 * done),
        &mut |i, photo, lost| {
            let look = Look::new(photo);
            found.push((i, Points::find(&photo.pixels, lost, &look.view), look));
        },
    )?;
    series.loaded = None;
    found.sort_by_key(|(i, ..)| *i);
    let (points, looks): (Vec<Points>, Vec<Look>) = found
        .into_iter()
        .map(|(_, points, look)| (points, look))
        .unzip();
    if !progress(0.4) {
        return Err(CANCELLED.to_owned());
    }
    let turns = find_turns(&points, focal, &stops)
        .ok_or("These photos do not overlap enough, or show too few details.")?;
    drop(points);
    let (mut parts, mut left_out) = (Vec::new(), Vec::new());
    let (mut used, mut own_looks) = (Vec::new(), Vec::new());
    for (i, look) in looks.into_iter().enumerate() {
        let name = file_name(&paths[i]);
        let Some(matrix) = turns.cameras[i] else {
            left_out.push(name);
            continue;
        };
        let stops = turns.stops[i];
        parts.push(Part {
            name,
            exposure: Exposure { matrix, stops },
            is_used: true,
        });
        own_looks.push(look);
        used.push(i);
    }
    let main = (used.iter().position(|i| *i == middle)).unwrap_or(used.len() / 2);
    let own = parts[main].exposure.stops;
    for part in &mut parts {
        part.exposure.stops -= own;
    }
    if used[main] != middle {
        series.colors = None;
    }
    series.paths = used.iter().map(|i| paths[*i].clone()).collect();
    let mut recipe = Recipe {
        id: new_id(&paths),
        size: [0; 2],
        kind: Kind::Panorama(panorama),
        main,
        bend: turns.bend,
        focal: turns.focal,
        photos: parts,
    };
    let photo = series.stitch(&recipe, panorama, own_looks, &|done| {
        progress(0.45 + 0.5 * done)
    })?;
    recipe.size = [photo.width, photo.height];
    if !progress(1.0) {
        return Err(CANCELLED.to_owned());
    }
    finish(&series, &recipe, &photo, left_out)
}

/// The view changes a bit with the focus, from the first photo to the last one. All others show
/// everything that the narrowest one does, so it becomes the main one.
fn narrowest(parts: &[Part], width: usize) -> usize {
    let last = parts.len() - 1;
    let matrix = multiply(
        &parts[last].exposure.matrix,
        &inverse(&parts[0].exposure.matrix),
    );
    let width = width as f64;
    let [left, right] = [0.0, width].map(|x| apply(&matrix, [x, 0.0])[0]);
    if right - left > width { last } else { 0 }
}

const TOO_FEW: &str = "Select at least two photos.";

/// Merges the same photos again, with another setting.
pub fn change(path: &Path, kind: Kind, progress: &dyn Fn(f32) -> bool) -> Result<(), String> {
    let old = Recipe::read(path)?;
    let paths = old.paths(path);
    let mut new = Recipe {
        id: new_id(&paths),
        kind,
        ..old.clone()
    };
    let _lock = MERGING.lock().unwrap_or_else(|e| e.into_inner());
    let photo = Series::new(paths).merge(&new, &|done| progress(0.95 * done))?;
    if !progress(0.95) {
        return Err(CANCELLED.to_owned());
    }
    // Panoramas can get another one.
    new.size = [photo.width, photo.height];
    replace(path, &old, &new, &photo)
}

/// Writes another recipe to the same file.
fn replace(path: &Path, old: &Recipe, new: &Recipe, photo: &Photo) -> Result<(), String> {
    keep(new, photo);
    let temporary = path.with_extension(format!("{}.tmp", process::id()));
    let written = fs::write(&temporary, text(new)).and_then(|()| fs::rename(&temporary, path));
    if let Err(error) = written {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Could not write the file: {error}"));
    }
    if let Some(file) = old.cached() {
        let _ = fs::remove_file(file);
    }
    Ok(())
}

fn text(recipe: &Recipe) -> String {
    format!("{:#}\n", recipe.to_json())
}

/// Never replaces a file.
fn write_new(first: &Path, recipe: &Recipe) -> Result<PathBuf, String> {
    let stem = first.file_stem().unwrap_or_default().to_string_lossy();
    let kind = recipe.kind.name();
    for number in 1..1000 {
        let name = match number {
            1 => format!("{stem}-{kind}.{EXTENSION}"),
            _ => format!("{stem}-{kind}-{number}.{EXTENSION}"),
        };
        let path = first.with_file_name(name);
        let result = File::create_new(&path);
        let written = match result {
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            result => result.and_then(|mut file| file.write_all(text(recipe).as_bytes())),
        };
        return match written {
            Ok(()) => Ok(path),
            Err(error) => Err(format!("Could not write the file: {error}")),
        };
    }
    Err("There are too many merged photos with this name.".to_owned())
}

fn new_id(paths: &[PathBuf]) -> String {
    let mut hasher = DefaultHasher::new();
    (paths, SystemTime::now(), process::id()).hash(&mut hasher);
    format!("{:016x}", hasher.finish())
}

/// Those of `photos` that merged photos in the same list still need, although only `removed`
/// will be removed.
pub fn still_needed(photos: &[PathBuf], removed: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let staying = (photos.iter()).filter(|photo| is_merged(photo) && !removed.contains(*photo));
    let needed: HashSet<PathBuf> = staying
        .filter_map(|photo| Some(Recipe::read(photo).ok()?.paths(photo)))
        .flatten()
        .collect();
    (removed.iter())
        .filter(|photo| needed.contains(*photo))
        .cloned()
        .collect()
}

/// The pixels, and before them everything else about the photo.
fn to_bytes(photo: &Photo) -> Vec<u8> {
    let lens = photo.lens.as_ref().ok().map(|lens| {
        json!({
            "name": lens.name,
            "distortion": lens.distortion.map(|values| values.to_vec()),
            "from_camera": lens.distortion_source == Source::Camera,
            "fringes": lens.fringes.map(|values| values.as_flattened().to_vec()),
            "corners": lens.corners.map(|values| values.to_vec()),
            "has_bright_corners": lens.has_bright_corners,
        })
    });
    let header = json!({
        "orientation": photo.orientation.to_u16(),
        "curve": [photo.curve.power, photo.curve.middle],
        "is_raw": photo.is_raw,
        "kelvin": photo.kelvin,
        "lens": lens,
        "to_camera": photo.to_camera.as_flattened(),
    });
    let header = header.to_string();
    let mut bytes = (header.len() as u32).to_le_bytes().to_vec();
    bytes.extend(header.as_bytes());
    bytes.extend(denoise::pack(photo.width, &photo.pixels));
    bytes
}

fn from_bytes(bytes: &[u8]) -> Option<Photo> {
    let (length, rest) = bytes.split_first_chunk::<4>()?;
    let (header, rest) = rest.split_at_checked(u32::from_le_bytes(*length) as usize)?;
    let header: Value = serde_json::from_slice(header).ok()?;
    let numbers = |value: &Value| -> Option<Vec<f32>> {
        (value.as_array()?.iter())
            .map(|value| Some(value.as_f64()? as f32))
            .collect()
    };
    let lens = &header["lens"];
    // Older ones have it there, if they know the lens.
    let to_camera = numbers(&header["to_camera"]).or_else(|| numbers(&lens["to_camera"]));
    let to_camera = match to_camera {
        Some(values) => values.as_chunks().0.try_into().ok()?,
        None => IDENTITY,
    };
    let lens = match lens.is_null() {
        true => Err("There is no lens data in these photos"),
        false => Ok(Lens {
            name: lens["name"].as_str().map(str::to_owned),
            distortion: numbers(&lens["distortion"]).and_then(|v| v.try_into().ok()),
            distortion_source: match lens["from_camera"] == true {
                true => Source::Camera,
                false => Source::Database,
            },
            fringes: numbers(&lens["fringes"])
                .and_then(|values| values.as_chunks().0.try_into().ok()),
            corners: numbers(&lens["corners"]).and_then(|v| v.try_into().ok()),
            has_bright_corners: lens["has_bright_corners"] == true,
        }),
    };
    let curve = numbers(&header["curve"])?;
    let Image { width, pixels } = denoise::parse(rest)?;
    Some(Photo {
        width,
        height: pixels.len() / width,
        pixels,
        orientation: Orientation::from_u16(header["orientation"].as_u64()? as u16),
        curve: match curve[..] {
            [power, middle] => ToneCurve { power, middle },
            _ => DEFAULT_CURVE,
        },
        has_curve: false,
        is_raw: header["is_raw"] != false,
        kelvin: header["kelvin"].as_f64().map(|kelvin| kelvin as f32),
        lens,
        to_camera,
        can_denoise: NO_DENOISING,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn recipe() -> Recipe {
        let part = |name: &str, stops: f32| Part {
            name: name.to_owned(),
            exposure: Exposure {
                matrix: [[1.0, 0.001, 3.5], [0.0, 0.999, -2.25], [1e-7, 0.0, 1.0]],
                stops,
            },
            is_used: true,
        };
        Recipe {
            id: "00ff".to_owned(),
            size: [6, 4],
            kind: Kind::Hdr(Ghosts::High),
            main: 1,
            bend: 0.0,
            focal: 0.0,
            photos: vec![part("b.ARW", 2.1), part("a.ARW", 0.0)],
        }
    }

    #[test]
    fn recipes_can_be_read_again() {
        let recipe = recipe();
        assert_eq!(Recipe::parse(&text(&recipe)), Ok(recipe.clone()));
        let focus = Recipe {
            kind: Kind::Focus,
            ..recipe.clone()
        };
        assert_eq!(Recipe::parse(&text(&focus)), Ok(focus));
        let stars = Recipe {
            kind: Kind::Stars(Stars {
                sharp_ground: false,
                remove_satellites: true,
            }),
            bend: -0.031,
            ..recipe.clone()
        };
        assert_eq!(Recipe::parse(&text(&stars)), Ok(stars));
        let mut panorama = Recipe {
            kind: Kind::Panorama(Panorama {
                projection: Projection::Cylinder,
                crop: false,
            }),
            bend: 0.0125,
            focal: 1.75,
            ..recipe.clone()
        };
        assert_eq!(Recipe::parse(&text(&panorama)), Ok(panorama.clone()));
        panorama.focal = 0.0;
        assert_eq!(Recipe::parse(&text(&panorama)).unwrap_err(), DAMAGED);
        let main = recipe.main("/photos/a-HDR.rawpower".as_ref());
        assert_eq!(main, Path::new("/photos/a.ARW"));
    }

    #[test]
    fn photos_that_were_left_out_stay_in_the_recipe() {
        for kind in [
            Kind::Empty,
            Kind::Lights(Overlap::Brightest),
            Kind::Lights(Overlap::Sum),
        ] {
            let mut recipe = Recipe { kind, ..recipe() };
            recipe.photos[0].is_used = false;
            assert_eq!(Recipe::parse(&text(&recipe)), Ok(recipe.clone()));
            let path = Path::new("/photos/a-Empty.rawpower");
            assert_eq!((recipe.count(), recipe.paths(path).len()), (1, 2));
            let used = recipe.clone().only_used();
            assert_eq!(used.photos, recipe.photos[1..]);
            assert_eq!(used.main(path), recipe.main(path));
            // The main one has to be there.
            recipe.photos.swap(0, 1);
            assert_eq!(Recipe::parse(&text(&recipe)).unwrap_err(), DAMAGED);
        }
    }

    #[test]
    fn strange_recipes_are_refused() {
        let with = |key: &str, value: Value| {
            let mut json = recipe().to_json();
            json[key] = value;
            Recipe::parse(&json.to_string())
        };
        assert!(with("ghosts", json!("Off")).is_ok());
        assert!(with("version", json!(2)).unwrap_err().contains("newer"));
        assert!(
            with("kind", json!("hologram"))
                .unwrap_err()
                .contains("newer")
        );
        assert_eq!(with("id", json!("../secret")).unwrap_err(), DAMAGED);
        assert_eq!(with("main", json!(2)).unwrap_err(), DAMAGED);
        for name in ["../a.ARW", "/a.ARW", "..", ""] {
            let mut json = recipe().to_json();
            json["photos"][0]["file"] = json!(name);
            assert!(Recipe::parse(&json.to_string()).is_err(), "{name}");
        }
        assert!(Recipe::parse("{").is_err());
    }

    #[test]
    fn everything_about_a_photo_is_kept() {
        let lens = Lens {
            name: Some("50 mm".to_owned()),
            distortion: Some([1.01; 61]),
            distortion_source: Source::Camera,
            fringes: Some([[0.999, 1.001]; 61]),
            corners: None,
            has_bright_corners: true,
        };
        let mut photo = Photo {
            width: 3,
            height: 2,
            pixels: vec![[0.5, 0.25, 40.0]; 6],
            orientation: Orientation::Rotate90,
            curve: ToneCurve {
                power: 1.4,
                middle: 0.2,
            },
            has_curve: false,
            is_raw: true,
            kelvin: Some(5200.0),
            lens: Ok(lens),
            to_camera: [[1.0, 0.5, 0.0], [0.0, 1.0, 0.0], [0.0, 0.25, 1.0]],
            can_denoise: Ok(()),
        };
        let read = from_bytes(&to_bytes(&photo)).unwrap();
        assert_eq!((read.width, read.height), (3, 2));
        assert_eq!(read.pixels, photo.pixels);
        assert_eq!(read.orientation, photo.orientation);
        assert_eq!((read.curve, read.kelvin), (photo.curve, photo.kelvin));
        let lenses = [&read, &photo].map(|photo| format!("{:?}", photo.lens));
        assert_eq!(lenses[0], lenses[1]);
        assert_eq!(read.to_camera, photo.to_camera);
        assert!(read.is_raw);
        photo.is_raw = false;
        assert!(!from_bytes(&to_bytes(&photo)).unwrap().is_raw);
        photo.lens = Err("");
        assert!(from_bytes(&to_bytes(&photo)).unwrap().lens.is_err());
        assert!(from_bytes(&to_bytes(&photo)[..40]).is_none());
    }

    /// Merges real photos, and writes the result next to them.
    /// With `MERGE_KIND=focus`, as a focus stack, or with `stars` or `panorama`.
    /// `MERGE_FOLDER=photos cargo test merge_real_photos -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn merge_real_photos() {
        let Some(folder) = std::env::var_os("MERGE_FOLDER") else {
            println!("MERGE_FOLDER not set, skipped");
            return;
        };
        let files = fs::read_dir(folder).unwrap().flatten();
        let photos: Vec<PathBuf> = files
            .map(|file| file.path())
            .filter(|path| crate::library::is_raw(path) && !is_merged(path))
            .collect();
        let start = std::time::Instant::now();
        let kind = match std::env::var("MERGE_KIND").as_deref() {
            Ok("focus") => Kind::Focus,
            Ok("stars") => Kind::Stars(Stars::default()),
            Ok("panorama") => Kind::Panorama(Panorama::default()),
            _ => Kind::Hdr(Ghosts::Low),
        };
        let created = create(&photos, kind, &|_| true).unwrap();
        println!("{:.1?}, left out: {:?}", start.elapsed(), created.left_out);
        let recipe = Recipe::read(&created.path).unwrap();
        println!("{:?}, {}, {}", recipe.size, recipe.focal, recipe.bend);
        for part in recipe.photos {
            println!("{part:?}");
        }
        // The main photo at the top, and the merged one below, both also darker and brighter.
        let start = std::time::Instant::now();
        let merged = load(&created.path).unwrap();
        println!("again: {:.1?}", start.elapsed());
        let main = Recipe::read(&created.path).unwrap().main(&created.path);
        let main = raw::load(&main).unwrap();
        if let Kind::Panorama(_) = kind {
            let step = merged.width / 2400;
            let size = [merged.width / step, merged.height / step].map(|size| size as u32);
            let picture = image::RgbImage::from_fn(size[0], size[1], |x, y| {
                let pixel = merged.pixels[y as usize * step * merged.width + x as usize * step];
                let light = pixel.map(|v| merged.curve.apply(v).min(1.0).powf(1.0 / 2.2));
                image::Rgb(light.map(|v| (v * 255.0) as u8))
            });
            picture.save(created.path.with_extension("jpg")).unwrap();
            return;
        }
        let step = merged.width / 700;
        let (width, height) = (merged.width / step, merged.height / step);
        let picture = image::RgbImage::from_fn(3 * width as u32, 2 * height as u32, |x, y| {
            let (x, y) = (x as usize, y as usize);
            let photo = [&main, &merged][y / height];
            let gain = [0.06, 1.0, 8.0][x / width];
            let pixel = photo.pixels[y % height * step * photo.width + x % width * step];
            let light = pixel.map(|v| photo.curve.apply(v * gain).min(1.0).powf(1.0 / 2.2));
            image::Rgb(light.map(|v| (v * 255.0) as u8))
        });
        picture.save(created.path.with_extension("jpg")).unwrap();
    }

    /// Merges a photo again, and writes parts of it to target, with the main photo above.
    /// `MERGED_FILE=photo.rawpower PARTS="0.6,0.1 0.2,0.5" cargo test merged_details -- --ignored`
    #[test]
    #[ignore]
    fn merged_details() {
        let Some(path) = std::env::var_os("MERGED_FILE").map(PathBuf::from) else {
            println!("MERGED_FILE not set, skipped");
            return;
        };
        set_cache(Some("target/merged-cache".into()));
        let number =
            |name: &str, usual: f32| std::env::var(name).map_or(usual, |v| v.parse().unwrap());
        let (gain, zoom) = (number("GAIN", 0.5), number("ZOOM", 1.0));
        let merged = load(&path).unwrap();
        let main = raw::load(&Recipe::read(&path).unwrap().main(&path)).unwrap();
        let parts = std::env::var("PARTS").unwrap_or("0.5,0.5".to_owned());
        for (i, part) in parts.split(' ').enumerate() {
            let part: Vec<f64> = part.split(',').map(|v| v.parse().unwrap()).collect();
            let [left, top] = [part[0] * main.width as f64, part[1] * main.height as f64];
            let picture = image::RgbImage::from_fn(1400, 1200, |x, y| {
                let photo = [&main, &merged][y as usize / 600];
                let x = left as usize + (x as f32 / zoom) as usize;
                let y = top as usize + ((y % 600) as f32 / zoom) as usize;
                let pixel =
                    photo.pixels[y.min(photo.height - 1) * photo.width + x.min(photo.width - 1)];
                let shown = pixel.map(|v| DEFAULT_CURVE.apply(gain * v).min(1.0).powf(1.0 / 2.2));
                image::Rgb(shown.map(|v| (v * 255.0) as u8))
            });
            picture
                .save(format!("target/merged-details-{i}.png"))
                .unwrap();
        }
    }
}
