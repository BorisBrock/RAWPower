//! What AI agents can do with photos: look at them, measure, edit, rate and export them.
//!
//! `mcp` does the talking. An agent only gets into one folder, never changes or deletes a photo,
//! and does not touch what the user has edited or rated unless the user wants it. Everything it
//! changed can be taken back, as `sidecar` remembers what was there before.

use std::{
    collections::HashMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};

use base64::{Engine, prelude::BASE64_STANDARD};
use eframe::egui::{Context, Rect, Vec2, pos2, vec2};
use image::{RgbImage, codecs::jpeg::JpegEncoder};
use rayon::prelude::*;
use serde_json::{Map, Value, json};

use crate::{
    analysis::{self, Facts},
    auto::{self, STYLES},
    crop::{ASPECTS, Crop, MAX_ANGLE},
    curve::Curve,
    denoise::{Denoiser, Method, Status},
    encode::Format,
    export::{Choice, Existing, Exporter, Job, LONG_EDGES, Metadata, Options, Sharpening},
    gpu::{GpuPhoto, Renderer},
    groups::{Grouping, Groups, Traits},
    heal::{self, Spots},
    info, jpeg,
    layers::Stack,
    library, lines, lock,
    lut::{LutName, Luts},
    mcp::{Tools, text},
    merged,
    perspective::{ASSUMED_FOCAL, Perspective},
    preview, raw,
    resize::limited,
    sidecar::{self, Author, Edits, MAX_STARS, Mark},
    thumbnails,
    tools::{self, DENOISE, DENOISE_CLASSIC, SETTINGS},
    variants,
};

/// Long edge of a picture for the agent. More would cost it more, and is often scaled down anyway.
const PICTURE: u32 = 1024;
/// Largest part of a photo that is shown in full size.
const DETAIL: [u32; 2] = [1024, 768];
const SHEET_CELL: u32 = 300;
const SHEET_COLUMNS: usize = 5;
const MOST_ON_SHEET: usize = 20;
const MOST_LISTED: usize = 200;
/// Some agents refuse answers of a megabyte, and pictures get a third larger on the way.
const MOST_BYTES: usize = 600_000;
/// Some agents give up after a minute. What is left has to be asked for again.
const PATIENCE: Duration = Duration::from_secs(35);

const INSTRUCTIONS: &str = "\
Raw Power develops RAW photos and JPEGs, and HDR photos, focus stacks, star photos and others \
that the user has merged from them (.rawpower). Edits are saved next to each photo; the \
photos themselves never change. Name photos as list_photos does. An entry with `variant` is the same \
photo as the one before, which the user edits in another way.

A good way to develop a folder:
1. list_photos. Photos with the same `group` show nearly the same.
2. contact_sheet to see what there is. In each group, compare the candidates with analyze_photos and \
view_photo, and rate the best. Only reject photos if the user wants that; rejected photos are \
hidden, never deleted.
3. auto_adjust all photos you keep. It does not know what is in a photo.
4. For each scene with the same light, develop one photo with care: read describe_settings once, \
change a few settings with set_edits, look at the result, and correct it. Small changes are usually \
better. Then copy_edits to the rest of the scene, and check these on a contact_sheet.
5. export_photos only if the user wants files. Ask export_status until it is done.

Judge the colors and the light by looking, and use the numbers to notice what you cannot see: lost \
areas, noise, blur. They are facts, not faults: the sun may be white, and a blurred background can be \
intended. Never judge the sharpness of a whole photo by one number; check that the subject is sharp, \
with view_photo and `detail_at`.

Photos the user has edited or rated are left alone unless the user explicitly asks you to change them. \
restore takes back all you did to a photo. If a tool returns `remaining`, call it again with those.";

/// Changes with the photo, even if its name stays.
type Stamp = (u64, Option<SystemTime>);

fn stamp(photo: &Path) -> Stamp {
    fs::metadata(variants::original(photo))
        .map_or((0, None), |data| (data.len(), data.modified().ok()))
}

struct Loaded {
    path: PathBuf,
    stamp: Stamp,
    /// These are already removed from it.
    retouch: Spots,
    photo: GpuPhoto,
}

/// What does not change about a photo in the list.
struct Listed {
    path: PathBuf,
    stamp: Stamp,
    about: Vec<info::Row>,
    group: usize,
}

/// Files of the app that the agent uses as well. Without them, it is only slower, or cannot remove
/// noise.
#[derive(Clone, Default)]
pub struct Files {
    pub lock: PathBuf,
    pub thumbnails: Option<PathBuf>,
    pub denoised: Option<PathBuf>,
    pub merged: Option<PathBuf>,
    /// Copies of photos from the network.
    pub originals: Option<PathBuf>,
    pub model: PathBuf,
    /// The folder with the LUTs.
    pub luts: PathBuf,
}

pub struct Agent {
    /// The agent cannot leave it. Without links.
    root: PathBuf,
    files: Files,
    start_gpu: Box<dyn Fn() -> Result<Renderer, String> + Send>,
    /// Started once it is needed.
    renderer: Option<Renderer>,
    exporter: Option<Exporter>,
    denoiser: Option<Denoiser>,
    /// Only one, as they take a lot of memory. The next request is often about the same.
    loaded: Option<Loaded>,
    facts: HashMap<PathBuf, (Stamp, Arc<Facts>)>,
    folders: HashMap<PathBuf, Arc<Vec<Listed>>>,
}

type Arguments = Map<String, Value>;
type Content = Result<Vec<Value>, String>;

impl Agent {
    pub fn new(
        folder: &Path,
        files: Files,
        start_gpu: impl Fn() -> Result<Renderer, String> + Send + 'static,
    ) -> Result<Self, String> {
        let failed = |error| format!("Could not open the folder {}: {error}", folder.display());
        let root = fs::canonicalize(folder).map_err(failed)?;
        fs::read_dir(&root).map_err(failed)?;
        Ok(Self {
            root,
            files,
            start_gpu: Box::new(start_gpu),
            renderer: None,
            exporter: None,
            denoiser: None,
            loaded: None,
            facts: HashMap::new(),
            folders: HashMap::new(),
        })
    }

    /// Finds a file or folder that the agent named. It must be inside of the folder, also after
    /// following links.
    fn find(&self, name: &str) -> Result<PathBuf, String> {
        // `join` replaces everything if the name is absolute, which is fine if it is inside.
        let path: PathBuf = (self.root.join(name).components())
            .filter(|part| *part != Component::CurDir)
            .collect();
        let real = fs::canonicalize(variants::original(&path))
            .map_err(|_| format!("There is no “{name}”"))?;
        let climbs = path.components().any(|part| part == Component::ParentDir);
        if climbs || !real.starts_with(&self.root) {
            return Err(format!("“{name}” is outside of the folder you may use"));
        }
        Ok(path)
    }

    /// Links may lead outside.
    fn is_inside(&self, path: &Path) -> bool {
        self.find(&path.to_string_lossy()).is_ok()
    }

    fn find_photo(&self, name: &str) -> Result<PathBuf, String> {
        let path = self.find(name)?;
        // A variant only has a file with edits.
        let is_there = match variants::number(&path) {
            Some(_) => sidecar::sidecar(&path).is_file(),
            None => path.is_file(),
        };
        if is_there && (library::is_raw(&path) || jpeg::is_jpeg(&path) || merged::is_merged(&path))
        {
            Ok(path)
        } else {
            Err(format!("“{name}” is not a photo"))
        }
    }

    fn photos(&self, arguments: &Arguments, key: &str) -> Result<Vec<PathBuf>, String> {
        let names = arguments.get(key).and_then(Value::as_array);
        let names = names.filter(|names| !names.is_empty());
        let names = names.ok_or_else(|| format!("“{key}” must be a list of photos"))?;
        let photo = |name: &Value| self.find_photo(name.as_str().unwrap_or_default());
        names.iter().map(photo).collect()
    }

    fn photo(&self, arguments: &Arguments, key: &str) -> Result<PathBuf, String> {
        let name = arguments.get(key).and_then(Value::as_str);
        self.find_photo(name.ok_or_else(|| format!("“{key}” is missing"))?)
    }

    /// How the agent names it, the same on all systems.
    fn name(&self, path: &Path) -> String {
        let inside = path.strip_prefix(&self.root).unwrap_or(path);
        let parts = inside.iter().map(|part| part.to_string_lossy());
        parts.collect::<Vec<_>>().join("/")
    }

    fn renderer(&mut self) -> Result<Renderer, String> {
        if self.renderer.is_none() {
            let renderer = (self.start_gpu)()?;
            renderer.luts().set_folder(self.files.luts.clone());
            self.renderer = Some(renderer);
        }
        Ok(self.renderer.clone().expect("just started"))
    }

    fn denoiser(&mut self) -> Result<&Denoiser, String> {
        if self.denoiser.is_none() {
            let (model, cache) = (self.files.model.clone(), self.files.denoised.clone());
            let denoiser = Denoiser::new(
                &Context::default(),
                self.renderer()?,
                crate::network::Engine::default(),
                model,
                cache,
            );
            self.denoiser = Some(denoiser);
        }
        Ok(self.denoiser.as_ref().expect("just started"))
    }

    fn load(&mut self, path: &Path, retouch: &Spots) -> Result<GpuPhoto, String> {
        let stamp = stamp(path);
        if let Some(old) = &self.loaded
            && old.path == path
            && old.stamp == stamp
            && old.retouch == *retouch
        {
            return Ok(old.photo.clone());
        }
        let renderer = self.renderer()?;
        // First makes room for the new one.
        self.loaded = None;
        let mut photo = raw::load(path)?;
        if !self.facts.get(path).is_some_and(|(old, _)| *old == stamp) {
            let facts = Arc::new(analysis::measure(&photo));
            self.facts.insert(path.to_owned(), (stamp, facts));
        }
        heal::apply(&mut photo.pixels, photo.width, retouch);
        let photo = renderer.upload(&photo)?;
        self.loaded = Some(Loaded {
            path: path.to_owned(),
            stamp,
            retouch: retouch.clone(),
            photo: photo.clone(),
        });
        Ok(photo)
    }

    fn facts(&mut self, path: &Path) -> Result<Arc<Facts>, String> {
        let known = self.facts.get(path).filter(|facts| facts.0 == stamp(path));
        if let Some((_, facts)) = known {
            return Ok(facts.clone());
        }
        self.load(path, &Spots::default())?;
        Ok(self.facts[path].1.clone())
    }

    /// Does something with each photo, until the time is up. What fails does not stop the others.
    fn each(
        &mut self,
        photos: &[PathBuf],
        stop: &dyn Fn() -> bool,
        mut work: impl FnMut(&mut Self, &Path) -> Result<Value, String>,
    ) -> Content {
        let start = Instant::now();
        let mut results = Vec::new();
        let mut left = photos.iter();
        while start.elapsed() < PATIENCE
            && !stop()
            && let Some(photo) = left.next()
        {
            let result = work(self, photo).unwrap_or_else(|error| json!({"error": error}));
            let mut entry = json!({"file": self.name(photo)});
            if let (Value::Object(entry), Value::Object(result)) = (&mut entry, result) {
                entry.extend(result);
            }
            results.push(entry);
        }
        let mut answer = json!({"photos": results});
        let left: Vec<String> = left.map(|photo| self.name(photo)).collect();
        if !left.is_empty() {
            answer["remaining"] = left.into();
        }
        Ok(vec![text(answer.to_string())])
    }

    /// Edits to change, unless they belong to the user.
    fn own_edits(&self, photo: &Path, arguments: &Arguments) -> Result<Edits, String> {
        let edits = sidecar::load(photo)?;
        let [author, _] = sidecar::authors(photo);
        if author == Author::User && !flag(arguments, "overwrite_user_edits") {
            return Err(
                "Left alone, as the user has edited this photo. Only if the user explicitly wants \
                 you to change it, set overwrite_user_edits"
                    .to_owned(),
            );
        }
        Ok(edits)
    }

    fn save(&self, photo: &Path, edits: &Edits) -> Result<(), String> {
        lock::while_closed(&self.files.lock, || sidecar::save_from_agent(photo, edits))
    }

    fn list_photos(&mut self, arguments: &Arguments) -> Content {
        let name = arguments
            .get("folder")
            .and_then(Value::as_str)
            .unwrap_or("");
        let folder = self.find(name)?;
        if !folder.is_dir() {
            return Err(format!("“{name}” is not a folder"));
        }
        let number = |key: &str| arguments.get(key).and_then(Value::as_u64);
        let first = number("offset").unwrap_or(0) as usize;
        let count = number("limit").map_or(MOST_LISTED, |limit| limit as usize);

        let photos = library::scan(&folder)?;
        let photos = photos.into_iter().filter(|(path, _)| self.is_inside(path));
        let photos: Vec<(PathBuf, Mark)> = photos.collect();
        let listed = self.listed(&folder, &photos);
        let mut entries = Vec::new();
        let shown = listed.iter().zip(&photos).skip(first);
        for (listed, (path, mark)) in shown.take(count.min(MOST_LISTED)) {
            let mut entry = json!({"file": self.name(path), "group": listed.group});
            for (name, value) in &listed.about {
                entry[name.to_lowercase().replace(' ', "_")] = value.clone().into();
            }
            if let Some(number) = variants::number(path) {
                entry["variant"] = number.into();
            }
            let [edits, rating] = sidecar::authors(path);
            entry["edited_by"] = author_to_json(edits);
            entry["stars"] = mark.stars.into();
            entry["rejected"] = mark.rejected.into();
            if rating != Author::Nobody {
                entry["rated_by"] = author_to_json(rating);
            }
            entries.push(entry);
        }
        let mut answer = json!({"total": photos.len(), "photos": entries});
        let next = first.saturating_add(entries.len());
        if next < photos.len() && !entries.is_empty() {
            answer["next_offset"] = next.into();
        }
        let mut folders: Vec<String> = fs::read_dir(&folder)
            .map_err(|error| format!("Could not open the folder: {error}"))?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.is_dir() && self.is_inside(path))
            .map(|path| self.name(&path))
            .filter(|name| !name.rsplit('/').next().unwrap_or_default().starts_with('.'))
            .collect();
        folders.sort();
        if !folders.is_empty() {
            answer["folders"] = folders.into();
        }
        Ok(vec![text(answer.to_string())])
    }

    /// Reads all photos of a folder, unless they are known.
    fn listed(&mut self, folder: &Path, photos: &[(PathBuf, Mark)]) -> Arc<Vec<Listed>> {
        let stamps: Vec<Stamp> = photos.iter().map(|(path, _)| stamp(path)).collect();
        if let Some(known) = self.folders.get(folder)
            && known.len() == photos.len()
            && (known.iter().zip(photos).zip(&stamps))
                .all(|((old, (path, _)), stamp)| old.path == *path && old.stamp == *stamp)
        {
            return known.clone();
        }
        let cache = self.files.thumbnails.as_deref();
        let read: Vec<(Traits, Vec<info::Row>)> = photos
            .par_iter()
            .map(|(path, _)| {
                let data = info::metadata(path);
                let thumbnail = thumbnails::load(path, cache);
                let about = data.as_ref().map_or_else(Vec::new, |data| {
                    let lens = info::text(data.exif.lens_model.as_deref());
                    // The location is private, so it is never told.
                    info::camera(&data.make, &data.model, lens, &data.exif)
                });
                let traits = Traits::from_metadata(data.as_ref(), thumbnail.as_ref());
                (traits, about)
            })
            .collect();
        let (traits, about): (Vec<Traits>, Vec<_>) = read.into_iter().unzip();
        let groups = Groups::new(&traits);
        let groups = groups.of(Grouping::Similar).1.unwrap_or_default();
        let listed = photos.iter().zip(stamps).zip(about).zip(groups);
        let listed = listed.map(|((((path, _), stamp), about), group)| Listed {
            path: path.clone(),
            stamp,
            about,
            group: *group,
        });
        let listed: Arc<Vec<Listed>> = Arc::new(listed.collect());
        self.folders.insert(folder.to_owned(), listed.clone());
        listed
    }

    fn contact_sheet(&mut self, arguments: &Arguments) -> Content {
        let photos = self.photos(arguments, "files")?;
        if photos.len() > MOST_ON_SHEET {
            return Err(format!("At most {MOST_ON_SHEET} photos fit on a sheet"));
        }
        let renderer = self.renderer()?;
        // Those that the camera has made are quick to load, and good enough for this size.
        let previews: Vec<_> = photos.par_iter().map(|path| preview::large(path)).collect();
        let mut cells = Vec::new();
        let mut names = Vec::new();
        for (i, (path, preview)) in photos.iter().zip(previews).enumerate() {
            let mut name = format!("{}: {}", i + 1, self.name(path));
            let picture = sidecar::load(path).and_then(|edits| {
                let photo = match preview {
                    Some(large) => renderer.upload_preview(&large),
                    None => self.load(path, &edits.retouch)?,
                };
                develop(&renderer, &photo, &edits, SHEET_CELL)
            });
            match picture {
                Ok(picture) => cells.push(Some(picture)),
                Err(error) => {
                    name += &format!(" ({error})");
                    cells.push(None);
                }
            }
            names.push(name);
        }
        Ok(vec![
            picture_to_json(&sheet(&cells))?,
            text(names.join("\n")),
        ])
    }

    fn view_photo(&mut self, arguments: &Arguments) -> Content {
        let path = self.photo(arguments, "file")?;
        let edits = if flag(arguments, "original") {
            Edits::new(&path)
        } else {
            sidecar::load(&path)?
        };
        let detail = match arguments.get("detail_at") {
            None | Some(Value::Null) => None,
            Some(at) => Some(place(at).ok_or("“detail_at” must be [x, y], both from 0 to 1")?),
        };
        self.view(&path, &edits, detail)
    }

    fn view(&mut self, path: &Path, edits: &Edits, detail: Option<[f64; 2]>) -> Content {
        let photo = self.load(path, &edits.retouch)?;
        let renderer = self.renderer()?;
        if let Some(at) = detail {
            let picture = develop_detail(&renderer, &photo, edits, at)?;
            let size = [picture.width(), picture.height()];
            let about = json!({"file": self.name(path), "shown_pixels": size, "zoom": "100%"});
            return Ok(vec![picture_to_json(&picture)?, text(about.to_string())]);
        }
        let (crop, size) = edits.crop.unwrap_or(Crop::WHOLE).to_pixels(photo.size());
        let shown = limited(size, Some(PICTURE));
        let pixels =
            renderer.picture(&photo, corners(crop, photo.size()), &edits.stack(), shown)?;
        let mut about = analysis::look(&pixels, shown[0] as usize);
        about["lost_in_file"] = self.facts(path)?.lost_in_file();
        about["file"] = self.name(path).into();
        about["size"] = size.to_vec().into();
        about["edits"] = edits_to_json(edits);
        if edits.values[DENOISE] != 0.0 {
            about["note"] = "Noise is only removed during the export".into();
        }
        let picture = picture_to_json(&to_rgb(&pixels, shown)?)?;
        Ok(vec![picture, text(about.to_string())])
    }

    fn analyze(&mut self, path: &Path) -> Result<Value, String> {
        let edits = sidecar::load(path)?;
        // First, as this measures it as well.
        let photo = self.load(path, &edits.retouch)?;
        let mut result = self.facts(path)?.to_json();
        // Only the rotation is used, which hardly depends on the focal length.
        let renderer = self.renderer()?;
        let lines = lines::find_now(&renderer, &photo, ASSUMED_FOCAL, &edits.values);
        if !lines.is_empty() {
            let mut perspective = Perspective::NONE;
            perspective.set_guides(lines);
            if let Some(angle) = perspective.follow_guides(photo.size(), true) {
                result["level_with_angle"] = ((angle * 10.0).round() / 10.0 + 0.0).into();
                let is_tilted = perspective.vertical.abs() > 1.0;
                result["leaning_verticals"] = is_tilted.into();
            }
        }
        Ok(result)
    }

    fn get_edits(&self, path: &Path) -> Result<Value, String> {
        let edits = sidecar::load(path)?;
        let [author, _] = sidecar::authors(path);
        let mut result = edits_to_json(&edits);
        result["edited_by"] = author_to_json(author);
        Ok(result)
    }

    fn set_edits(&mut self, arguments: &Arguments) -> Content {
        let path = self.photo(arguments, "file")?;
        let mut edits = self.own_edits(&path, arguments)?;
        if flag(arguments, "reset") {
            // Agents cannot make these, so they are the user's.
            edits.values = tools::unedited(&path);
            edits.crop = None;
        }
        let was_denoised = edits.values[DENOISE] != 0.0;
        let mut has_method = false;
        for (key, value) in object(arguments, "settings")? {
            let index = SETTINGS.iter().position(|setting| setting.key == key);
            let index = index.ok_or_else(|| {
                format!("There is no setting “{key}”. describe_settings lists all of them")
            })?;
            let value = match value {
                Value::Null => tools::unedited(&path)[index],
                value => value.as_f64().ok_or(format!("“{key}” must be a number"))?,
            };
            if let Some(problem) = SETTINGS[index].problem(value) {
                return Err(problem);
            }
            has_method |= index == DENOISE_CLASSIC;
            edits.values[index] = value;
        }
        for (key, value) in object(arguments, "curves")? {
            let index = sidecar::CURVES.iter().position(|name| name == key);
            let index = index.ok_or_else(|| {
                format!(
                    "There is no curve “{key}”, only {}",
                    sidecar::CURVES.join(", ")
                )
            })?;
            edits.values.curves[index] = match value {
                Value::Null => Curve::NEUTRAL,
                value => sidecar::parse_curve(value).ok_or(
                    "A curve needs 2 to 16 points [x, y] from 0 to 100, from left to right",
                )?,
            };
        }
        match arguments.get("lut") {
            None => {}
            Some(Value::Null) => edits.values.set_lut(None),
            Some(lut) => {
                let name = lut.as_str().ok_or("“lut” must be a name or null")?;
                let lut = self.luts().into_iter().find(|lut| lut.as_str() == name);
                let lut = lut.ok_or_else(|| {
                    format!("There is no LUT “{name}”. describe_settings lists all of them")
                })?;
                edits.values.set_lut(Some(lut));
            }
        }
        if edits.values[DENOISE] != 0.0 {
            // First, as choosing a method starts the graphics card.
            if !library::is_raw(&path) {
                return Err("“denoise” only works with RAW photos".to_owned());
            }
            if !was_denoised && !has_method {
                let method = self.denoiser()?.usual_method();
                edits.values.set_denoise_method(method);
            }
            self.check_denoise(&path, edits.values.denoise_method())?;
        } else if !tools::has_denoise(&edits.values, &edits.layers) {
            edits.values[DENOISE_CLASSIC] = 0.0;
        }
        match arguments.get("crop") {
            None => {}
            Some(Value::Null) => edits.crop = None,
            Some(crop) => {
                let photo = self.load(&path, &edits.retouch)?;
                edits.crop = parse_crop(crop, edits.crop.as_ref(), photo.size())?;
            }
        }
        self.save(&path, &edits)?;
        // Read again, as this is what the app will show.
        let saved = sidecar::load(&path)?;
        match arguments.get("preview") {
            Some(Value::Bool(false)) => Ok(vec![text(
                json!({"edits": edits_to_json(&saved)}).to_string(),
            )]),
            _ => self.view(&path, &saved, None),
        }
    }

    /// Those that come with the app, and those that the user has imported.
    fn luts(&self) -> Vec<LutName> {
        let luts = Luts::default();
        luts.set_folder(self.files.luts.clone());
        LutName::built_in().chain(luts.read_names()).collect()
    }

    fn describe_luts(&self) -> String {
        (self.luts().iter())
            .map(|lut| format!("- {}\n", lut.as_str()))
            .collect()
    }

    fn check_denoise(&mut self, path: &Path, method: Method) -> Result<(), String> {
        if method == Method::Classic {
            return Ok(());
        }
        crate::network::check_processor()?;
        match self.denoiser()?.status(path, method, false) {
            Status::NoModel(_) => Err(
                "Without “denoise_classic”, “denoise” needs a network that the user has to download \
                 first: in Raw Power, in the tab “Detail”"
                    .to_owned(),
            ),
            _ => Ok(()),
        }
    }

    fn auto_adjust(&mut self, path: &Path, arguments: &Arguments) -> Result<Value, String> {
        let mut edits = self.own_edits(path, arguments)?;
        let photo = self.load(path, &edits.retouch)?;
        let corners = corners(edits.crop.unwrap_or(Crop::WHOLE), photo.size());
        let wanted = arguments.get("style").and_then(Value::as_str);
        let style = match wanted {
            None => 0,
            Some(name) => (STYLES.iter().position(|style| style.name == name))
                .ok_or_else(|| format!("There is no style “{name}”"))?,
        };
        let styles = auto::find(&self.renderer()?, &photo, corners, &edits.values)?;
        styles[style].apply(&mut edits.values);
        self.save(path, &edits)?;
        Ok(json!({"edits": edits_to_json(&edits)}))
    }

    fn copy_edits(&mut self, arguments: &Arguments, stop: &dyn Fn() -> bool) -> Content {
        let from = self.photo(arguments, "from")?;
        let values = sidecar::load(&from)?.values;
        let photos = self.photos(arguments, "to")?;
        self.each(&photos, stop, |agent, path| {
            let mut edits = agent.own_edits(path, arguments)?;
            edits.values = values;
            if !library::is_raw(path) {
                edits.values[DENOISE] = 0.0;
                edits.values[DENOISE_CLASSIC] = 0.0;
            }
            agent.save(path, &edits)?;
            Ok(json!({"copied": true}))
        })
    }

    fn rate(&mut self, arguments: &Arguments, stop: &dyn Fn() -> bool) -> Content {
        let photos = self.photos(arguments, "files")?;
        let stars = match arguments.get("stars") {
            None | Some(Value::Null) => None,
            Some(stars) => {
                let stars = stars.as_u64().filter(|stars| *stars <= MAX_STARS.into());
                Some(stars.ok_or("“stars” must be from 0 to 5")? as u8)
            }
        };
        let rejected = arguments.get("rejected").and_then(Value::as_bool);
        if stars.is_none() && rejected.is_none() {
            return Err("“stars” or “rejected” is missing".to_owned());
        }
        self.each(&photos, stop, |agent, path| {
            // Reports files that are damaged.
            sidecar::load(path)?;
            let [_, author] = sidecar::authors(path);
            if author == Author::User && !flag(arguments, "overwrite_user_ratings") {
                return Err(
                    "Left alone, as the user has rated this photo. Only if the user explicitly \
                     wants you to change it, set overwrite_user_ratings"
                        .to_owned(),
                );
            }
            let old = sidecar::load_mark(path);
            let mark = Mark {
                stars: stars.unwrap_or(old.stars),
                rejected: rejected.unwrap_or(old.rejected),
            };
            let save = || sidecar::save_mark_from_agent(path, mark);
            lock::while_closed(&agent.files.lock, save)?;
            Ok(json!({"stars": mark.stars, "rejected": mark.rejected}))
        })
    }

    fn restore(&mut self, path: &Path) -> Result<Value, String> {
        let restored = lock::while_closed(&self.files.lock, || sidecar::restore(path))?;
        if restored {
            return Ok(json!({"restored": true}));
        }
        let note = "You have not changed it, or the user has changed it since then";
        Ok(json!({"restored": false, "note": note}))
    }

    fn export_photos(&mut self, arguments: &Arguments) -> Content {
        let photos = self.photos(arguments, "files")?;
        let options = parse_options(arguments)?;
        for photo in &photos {
            // A link could lead outside.
            let folder = photo.with_file_name(options.subfolder.trim());
            if folder.exists() {
                self.find(&folder.to_string_lossy())?;
            }
        }
        let denoiser = Some(self.denoiser()?.for_export());
        if self.exporter.is_none() {
            let renderer = Some(self.renderer()?);
            self.exporter = Some(Exporter::new(&Context::default(), renderer));
        }
        let count = photos.len();
        if let Some(exporter) = &self.exporter {
            exporter.add(Job {
                photos: photos.into_iter().map(|photo| (photo, None)).collect(),
                options,
                denoiser,
                connection: None,
            });
        }
        let note = "Ask export_status until it is done. The export stops if you disconnect before.";
        Ok(vec![text(
            json!({"started": count, "note": note}).to_string(),
        )])
    }

    fn export_status(&self, arguments: &Arguments) -> Content {
        let Some(exporter) = &self.exporter else {
            return Err("Nothing has been exported yet".to_owned());
        };
        if flag(arguments, "cancel") {
            exporter.cancel();
        }
        let status = exporter.status();
        let failed: Vec<Value> = (status.failed.iter())
            .map(|(file, error)| json!({"file": file, "error": error}))
            .collect();
        let mut answer = json!({
            "running": status.is_running,
            "cancelled": status.is_cancelled,
            "total": status.total,
            "exported": status.exported,
            "skipped": status.skipped,
            "failed": failed,
        });
        if status.is_running {
            answer["current"] = status.current.into();
        }
        if let Some(folder) = &status.folder {
            answer["folder"] = self.name(folder).into();
        }
        Ok(vec![text(answer.to_string())])
    }
}

impl Tools for Agent {
    const INSTRUCTIONS: &'static str = INSTRUCTIONS;

    fn list() -> Value {
        let file = json!({"type": "string", "description": "As list_photos names it"});
        let files = |most: Option<usize>| {
            let mut files = json!({"type": "array", "items": {"type": "string"}, "minItems": 1,
                                   "description": "As list_photos names them"});
            if let Some(most) = most {
                files["maxItems"] = most.into();
            }
            files
        };
        let switch = |text: &str| json!({"type": "boolean", "description": text});
        let choice = |names: Vec<&str>| json!({"type": "string", "enum": names});
        let overwrite = switch(
            "Also change photos that the user has edited. Only if the user explicitly wants that",
        );
        let schema = |properties: Value, required: &[&str]| {
            json!({"type": "object", "properties": properties, "required": required,
                   "additionalProperties": false})
        };
        let tool = |name: &str, title: &str, reads: bool, text: &str, schema: Value| {
            json!({
                "name": name,
                "title": title,
                "description": text,
                "inputSchema": schema,
                "annotations": {
                    "title": title,
                    "readOnlyHint": reads,
                    "destructiveHint": false,
                    "idempotentHint": name != "export_photos",
                    "openWorldHint": false,
                },
            })
        };
        let aspects: Vec<&str> = ASPECTS.iter().map(|aspect| aspect.0).collect();
        json!([
            tool(
                "list_photos",
                "List photos",
                true,
                "Lists the photos of a folder with camera data, ratings and who edited them, and \
                 its subfolders. Neighbours with the same `group` show nearly the same.",
                schema(
                    json!({
                        "folder": {"type": "string", "description": "A subfolder, or nothing for \
                                   the main folder"},
                        "offset": {"type": "integer", "minimum": 0},
                        "limit": {"type": "integer", "minimum": 1, "maximum": MOST_LISTED},
                    }),
                    &[],
                ),
            ),
            tool(
                "contact_sheet",
                "Contact sheet",
                true,
                "Shows many photos with their edits in one picture, with a number at the top left \
                 of each. Quick, but made from the small previews in the files: use view_photo to \
                 judge a photo.",
                schema(json!({"files": files(Some(MOST_ON_SHEET))}), &["files"]),
            ),
            tool(
                "view_photo",
                "View photo",
                true,
                "Shows a photo with its edits, and measures what it looks like: `lost_highlights` \
                 and `lost_shadows` have no details in the result, while `lost_in_file` cannot be \
                 brought back by any setting. Lightness is from 0 to 100. `color_balance` compares \
                 the average color to gray, in stops, which is only a hint.",
                schema(
                    json!({
                        "file": file,
                        "original": switch("Without any edits and uncropped"),
                        "detail_at": {
                            "type": "array", "items": {"type": "number"}, "minItems": 2,
                            "maxItems": 2,
                            "description": "[x, y] from 0 to 1, from the top left: shows the part \
                                            around it at 100%, to check the sharpness and noise. \
                                            For places from analyze_photos, also set `original`",
                        },
                    }),
                    &["file"],
                ),
            ),
            tool(
                "analyze_photos",
                "Analyze photos",
                true,
                "Measures the full size files, without edits and uncropped. `sharpness` has a map \
                 of the photo, row by row, from 0 (soft) to 100, null where there are no clear \
                 edges, and the place of the best. Only compare it between photos of the same \
                 group, and check that the subject is sharp, not the background. `noise` is in \
                 percent of the full brightness: a full-frame camera has about 0.1 at ISO 100 and \
                 0.3 at ISO 3200. `level_with_angle` is \
                 the crop angle that makes the photo level, if there are clear lines. Takes about \
                 half a second per photo.",
                schema(json!({"files": files(None)}), &["files"]),
            ),
            tool(
                "describe_settings",
                "Describe settings",
                true,
                "Explains all settings, curves and the crop for set_edits. Read it once.",
                schema(json!({}), &[]),
            ),
            tool(
                "get_edits",
                "Get edits",
                true,
                "Returns the edits of photos. Settings that are not listed are 0.",
                schema(json!({"files": files(None)}), &["files"]),
            ),
            tool(
                "set_edits",
                "Edit photo",
                false,
                "Changes the edits of a photo, saves them, and shows the result like view_photo. \
                 Everything you do not name stays as it is.",
                schema(
                    json!({
                        "file": file,
                        "settings": {
                            "type": "object",
                            "additionalProperties": {"type": "number"},
                            "description": "Such as {\"exposure\": 0.5, \"highlights\": -30}. 0 \
                                            resets a setting. See describe_settings",
                        },
                        "curves": {
                            "type": "object",
                            "description": "Such as {\"curve\": [[0, 0], [25, 20], [100, 100]]}, \
                                            or null to reset one",
                        },
                        "lut": {
                            "type": ["string", "null"],
                            "description": "The name of a LUT from describe_settings; null \
                                            removes it",
                        },
                        "crop": {
                            "type": ["object", "null"],
                            "description": "Replaces the crop; null removes it",
                            "properties": {
                                "angle": {"type": "number", "minimum": -MAX_ANGLE,
                                          "maximum": MAX_ANGLE,
                                          "description": "Turns the photo clockwise, in degrees"},
                                "left": {"type": "number"},
                                "top": {"type": "number"},
                                "right": {"type": "number"},
                                "bottom": {"type": "number"},
                                "aspect": choice(aspects),
                            },
                            "additionalProperties": false,
                        },
                        "reset": switch("Start without any settings, curves and crop"),
                        "preview": switch("false: do not show the result"),
                        "overwrite_user_edits": overwrite,
                    }),
                    &["file"],
                ),
            ),
            tool(
                "auto_adjust",
                "Auto adjust",
                false,
                "Finds a good start for exposure, brightness, contrast, highlights, shadows, whites, \
                 blacks, vibrance and saturation, and replaces them. Crop first, as it only looks at \
                 that part. Takes about half a second per photo.",
                schema(
                    json!({
                        "files": files(None),
                        "style": choice(STYLES.iter().map(|style| style.name).collect()),
                        "overwrite_user_edits": overwrite,
                    }),
                    &["files"],
                ),
            ),
            tool(
                "copy_edits",
                "Copy edits",
                false,
                "Replaces the settings and curves of photos with those of another one, for the \
                 same look. The crop, layers and removed spots are not copied.",
                schema(
                    json!({"from": file, "to": files(None), "overwrite_user_edits": overwrite}),
                    &["from", "to"],
                ),
            ),
            tool(
                "rate_photos",
                "Rate photos",
                false,
                "Gives photos stars, or rejects them, which only hides them. What you do not name \
                 stays as it is.",
                schema(
                    json!({
                        "files": files(None),
                        "stars": {"type": "integer", "minimum": 0, "maximum": MAX_STARS},
                        "rejected": {"type": "boolean"},
                        "overwrite_user_ratings": switch(
                            "Also change ratings of the user. Only if the user explicitly wants \
                             that"
                        ),
                    }),
                    &["files"],
                ),
            ),
            tool(
                "restore",
                "Restore",
                false,
                "Brings back the edits and ratings that photos had before you changed them. What the \
                 user has changed since then stays.",
                schema(json!({"files": files(None)}), &["files"]),
            ),
            tool(
                "export_photos",
                "Export photos",
                false,
                "Saves photos with their edits as new files into a subfolder next to them, in the \
                 background. Never replaces a file. Files contain the camera data, also the \
                 location, unless `metadata` says otherwise.",
                schema(
                    json!({
                        "files": files(None),
                        "format": choice(Format::ALL.map(Format::name).to_vec()),
                        "quality": {"type": "integer", "minimum": 1, "maximum": 100},
                        "long_edge": {"type": "integer", "minimum": LONG_EDGES.start(),
                                      "maximum": LONG_EDGES.end(),
                                      "description": "In pixels; full size without it"},
                        "sharpening": choice(names::<Sharpening>()),
                        "metadata": choice(names::<Metadata>()),
                        "subfolder": {"type": "string", "description": "“Exported” without it"},
                        "skip_existing": switch("Skip photos that were exported before, instead \
                                                 of adding a number to the name"),
                    }),
                    &["files"],
                ),
            ),
            tool(
                "export_status",
                "Export status",
                false,
                "Tells how far the export is.",
                schema(
                    json!({"cancel": switch("Stop it after the current photo")}),
                    &[]
                ),
            ),
        ])
    }

    fn call(&mut self, name: &str, arguments: &Arguments, stop: &dyn Fn() -> bool) -> Content {
        match name {
            "list_photos" => self.list_photos(arguments),
            "contact_sheet" => self.contact_sheet(arguments),
            "view_photo" => self.view_photo(arguments),
            "describe_settings" => Ok(vec![text(format!(
                "{}\n## Names for “lut”: looks on top of all other edits, some from the user\n{}\n{DESCRIPTION}",
                tools::describe(),
                self.describe_luts()
            ))]),
            "set_edits" => self.set_edits(arguments),
            "copy_edits" => self.copy_edits(arguments, stop),
            "rate_photos" => self.rate(arguments, stop),
            "export_photos" => self.export_photos(arguments),
            "export_status" => self.export_status(arguments),
            "analyze_photos" | "get_edits" | "auto_adjust" | "restore" => {
                let photos = self.photos(arguments, "files")?;
                self.each(&photos, stop, |agent, path| match name {
                    "analyze_photos" => agent.analyze(path),
                    "get_edits" => agent.get_edits(path),
                    "auto_adjust" => agent.auto_adjust(path, arguments),
                    _ => agent.restore(path),
                })
            }
            _ => Err(format!("There is no tool “{name}”")),
        }
    }
}

/// What `tools::describe` does not know.
const DESCRIPTION: &str = "\
## Tone curves, after all other settings
Points [x, y] from left to right: the brightness before and after, from 0 to 100. A straight line \
from [0, 0] to [100, 100] changes nothing. An S adds contrast.
- curve: all colors
- red_curve, green_curve, blue_curve: tint the photo

## Crop
- angle: turns the photo clockwise. Without a frame, the largest one that fits is used, so the angle \
is all you need to level a horizon
- left, top, right, bottom: the frame, from 0 to 1 of the uncropped photo, from the top left. It is \
moved or made smaller if it would reach beyond the turned photo
- aspect: the shape. Portrait photos and frames stay so";

fn flag(arguments: &Arguments, key: &str) -> bool {
    arguments.get(key).and_then(Value::as_bool) == Some(true)
}

fn object<'a>(
    arguments: &'a Arguments,
    key: &str,
) -> Result<impl Iterator<Item = (&'a String, &'a Value)> + use<'a>, String> {
    match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(object)) => Ok(Some(object)),
        Some(_) => Err(format!("“{key}” must be an object")),
    }
    .map(|object| object.into_iter().flatten())
}

fn place(value: &Value) -> Option<[f64; 2]> {
    let [x, y] = value.as_array()?.as_slice() else {
        return None;
    };
    let place = [x.as_f64()?, y.as_f64()?];
    place
        .iter()
        .all(|v| (0.0..=1.0).contains(v))
        .then_some(place)
}

fn names<T: Choice>() -> Vec<&'static str> {
    T::ALL.iter().map(|choice| choice.name()).collect()
}

fn author_to_json(author: Author) -> Value {
    match author {
        Author::Nobody => Value::Null,
        Author::User => "user".into(),
        Author::Agent => "agent".into(),
    }
}

/// Only what differs from an unedited photo.
fn edits_to_json(edits: &Edits) -> Value {
    let settings: Map<String, Value> = (SETTINGS.iter().zip(&edits.values.settings))
        .filter(|(_, value)| **value != 0.0)
        .map(|(setting, value)| (setting.key.to_owned(), json!(value)))
        .collect();
    let mut result = json!({"settings": settings});
    for (name, curve) in sidecar::CURVES.iter().zip(&edits.values.curves) {
        if *curve != Curve::NEUTRAL {
            result["curves"][name] = json!(curve.points());
        }
    }
    if let Some(lut) = edits.values.lut {
        result["lut"] = lut.as_str().into();
    }
    if let Some(crop) = &edits.crop {
        result["crop"] = sidecar::crop_to_json(crop);
    }
    // Agents cannot change these, but should know about them.
    for (name, count) in [
        ("layers", edits.layers.get().len()),
        ("removed_spots", edits.retouch.len()),
        ("color_edits", edits.values.color_edits.get().len()),
    ] {
        if count > 0 {
            result[name] = count.into();
        }
    }
    result
}

/// `old` is the crop so far, whose perspective stays.
fn parse_crop(value: &Value, old: Option<&Crop>, photo: Vec2) -> Result<Option<Crop>, String> {
    let value = value.as_object().ok_or("“crop” must be an object")?;
    let number = |key: &str| match value.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => match value.as_f64() {
            Some(value) => Ok(Some(value)),
            None => Err(format!("“{key}” must be a number")),
        },
    };
    let angle = number("angle")?.unwrap_or(0.0);
    if angle.abs() > MAX_ANGLE {
        return Err(format!("“angle” must be from -{MAX_ANGLE} to {MAX_ANGLE}"));
    }
    let sides = [
        number("left")?,
        number("top")?,
        number("right")?,
        number("bottom")?,
    ];
    let rect = if sides == [None; 4] {
        None
    } else {
        let [left, top] = [0, 1].map(|i| sides[i].unwrap_or(0.0).clamp(0.0, 1.0) as f32);
        let [right, bottom] = [2, 3].map(|i| sides[i].unwrap_or(1.0).clamp(0.0, 1.0) as f32);
        if right - left < 0.02 || bottom - top < 0.02 {
            return Err("The crop is too small. The sides are from 0 to 1".to_owned());
        }
        Some(Rect::from_min_max(pos2(left, top), pos2(right, bottom)))
    };
    let aspect = match value.get("aspect").and_then(Value::as_str) {
        None => None,
        Some(name) => {
            let found = ASPECTS.iter().position(|aspect| aspect.0 == name);
            Some(found.ok_or_else(|| format!("There is no aspect “{name}”"))?)
        }
    };
    let perspective = old.map_or(Perspective::NONE, |crop| crop.perspective);
    Ok(Crop::fitted(photo, rect, angle, aspect, perspective))
}

fn parse_options(arguments: &Arguments) -> Result<Options, String> {
    fn choice<T: Choice>(arguments: &Arguments, key: &str) -> Result<T, String> {
        match arguments.get(key) {
            None | Some(Value::Null) => Ok(T::default()),
            Some(value) => (T::ALL.iter().copied())
                .find(|choice| value == choice.name())
                .ok_or_else(|| format!("“{key}” must be one of {}", names::<T>().join(", "))),
        }
    }
    let number = |key: &str, range: std::ops::RangeInclusive<u32>| match arguments.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(value) => {
            let value = value.as_u64().and_then(|value| u32::try_from(value).ok());
            let value = value.filter(|value| range.contains(value));
            let (from, to) = (range.start(), range.end());
            let problem = || format!("“{key}” must be from {from} to {to}");
            value.map(Some).ok_or_else(problem)
        }
    };
    let long_edge = number("long_edge", LONG_EDGES)?;
    let mut options = Options {
        format: choice(arguments, "format")?,
        limit_size: long_edge.is_some(),
        sharpening: choice(arguments, "sharpening")?,
        metadata: choice(arguments, "metadata")?,
        existing: match flag(arguments, "skip_existing") {
            true => Existing::Skip,
            false => Existing::Number,
        },
        ..Default::default()
    };
    options.long_edge = long_edge.unwrap_or(options.long_edge);
    if let Some(quality) = number("quality", 1..=100)? {
        options.quality = [quality as u8; Format::ALL.len()];
    }
    if let Some(subfolder) = arguments.get("subfolder").and_then(Value::as_str) {
        subfolder.clone_into(&mut options.subfolder);
    }
    if options.subfolder.trim().is_empty() {
        return Err("“subfolder” must have a name".to_owned());
    }
    match options.problem() {
        Some(problem) => Err(problem.to_owned()),
        None => Ok(options),
    }
}

/// Where the corners of what is shown are in the photo.
fn corners(crop: Crop, photo: Vec2) -> [[f32; 3]; 3] {
    [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)].map(|at| crop.to_shader(at, photo))
}

fn to_rgb(pixels: &[u8], [width, height]: [u32; 2]) -> Result<RgbImage, String> {
    let pixels = pixels.chunks_exact(4).flat_map(|pixel| &pixel[..3]);
    RgbImage::from_raw(width, height, pixels.copied().collect())
        .ok_or_else(|| "The graphics card could not develop the photo".to_owned())
}

/// The cropped photo with this long edge.
pub fn develop(
    renderer: &Renderer,
    photo: &GpuPhoto,
    edits: &Edits,
    long_edge: u32,
) -> Result<RgbImage, String> {
    let (crop, size) = edits.crop.unwrap_or(Crop::WHOLE).to_pixels(photo.size());
    let size = limited(size, Some(long_edge));
    let corners = corners(crop, photo.size());
    to_rgb(
        &renderer.picture(photo, corners, &edits.stack(), size)?,
        size,
    )
}

/// The part of the cropped photo around a place, where each pixel is one of the photo.
fn develop_detail(
    renderer: &Renderer,
    photo: &GpuPhoto,
    edits: &Edits,
    at: [f64; 2],
) -> Result<RgbImage, String> {
    let (crop, whole) = edits.crop.unwrap_or(Crop::WHOLE).to_pixels(photo.size());
    let size = [0, 1].map(|i| whole[i].min(DETAIL[i]));
    let start = [0, 1].map(|i| {
        let start = (at[i] * f64::from(whole[i])) as u32;
        start.saturating_sub(size[i] / 2).min(whole[i] - size[i])
    });
    let position = |x: u32, y: u32| {
        let at = vec2(x as f32 / whole[0] as f32, y as f32 / whole[1] as f32);
        crop.to_shader(at, photo.size())
    };
    let [left, top] = start;
    let corners = [
        position(left, top),
        position(left + size[0], top),
        position(left, top + size[1]),
    ];
    let stack: Stack = edits.stack();
    to_rgb(&renderer.picture(photo, corners, &stack, size)?, size)
}

fn picture_to_json(picture: &RgbImage) -> Result<Value, String> {
    let mut quality = 85;
    loop {
        let mut bytes = Vec::new();
        picture
            .write_with_encoder(JpegEncoder::new_with_quality(&mut bytes, quality))
            .map_err(|error| format!("Could not make a picture: {error}"))?;
        if bytes.len() <= MOST_BYTES || quality <= 45 {
            let data = BASE64_STANDARD.encode(bytes);
            return Ok(json!({"type": "image", "data": data, "mimeType": "image/jpeg"}));
        }
        quality -= 10;
    }
}

/// Puts photos next to each other, with their numbers. Those that could not be loaded stay empty.
fn sheet(photos: &[Option<RgbImage>]) -> RgbImage {
    const GAP: u32 = 8;
    let columns = photos.len().min(SHEET_COLUMNS);
    let height = |row: &[Option<RgbImage>]| {
        let heights = row.iter().flatten().map(RgbImage::height);
        heights.max().unwrap_or(SHEET_CELL / 2)
    };
    let total: u32 = photos.chunks(columns).map(|row| height(row) + GAP).sum();
    let width = columns as u32 * (SHEET_CELL + GAP) + GAP;
    let mut sheet = RgbImage::from_pixel(width, total + GAP, image::Rgb([64; 3]));
    let mut top = GAP;
    for (row, cells) in photos.chunks(columns).enumerate() {
        for (column, photo) in cells.iter().enumerate() {
            let left = GAP + column as u32 * (SHEET_CELL + GAP);
            if let Some(photo) = photo {
                image::imageops::replace(&mut sheet, photo, left.into(), top.into());
            }
            draw_number(&mut sheet, [left, top], row * columns + column + 1);
        }
        top += height(cells) + GAP;
    }
    sheet
}

/// White on black, so that it can be read on any photo.
fn draw_number(sheet: &mut RgbImage, [left, top]: [u32; 2], number: usize) {
    /// Three columns and five rows for each digit, the top left one first.
    const DIGITS: [u16; 10] = [
        0b111_101_101_101_111,
        0b010_110_010_010_111,
        0b111_001_111_100_111,
        0b111_001_111_001_111,
        0b101_101_111_001_001,
        0b111_100_111_001_111,
        0b111_100_111_101_111,
        0b111_001_001_001_001,
        0b111_101_111_101_111,
        0b111_101_111_001_111,
    ];
    const SCALE: u32 = 4;
    let digits: Vec<u16> = (number.to_string().bytes())
        .map(|digit| DIGITS[usize::from(digit - b'0')])
        .collect();
    let (width, height) = (digits.len() as u32 * 4 + 1, 7);
    for y in 0..height * SCALE {
        for x in 0..width * SCALE {
            let (column, row) = (x / SCALE, y / SCALE);
            let is_set = column % 4 != 0 && (1..6).contains(&row) && {
                let bit = 14 - ((row - 1) * 3 + column % 4 - 1);
                digits[(column / 4) as usize] >> bit & 1 == 1
            };
            let color = if is_set { [255; 3] } else { [0; 3] };
            if let Some(pixel) = sheet.get_pixel_mut_checked(left + x, top + y) {
                *pixel = image::Rgb(color);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        /// With the photos `trip/a.jpg` and `trip/b.jpg`, which are dark at the left.
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let folder = std::env::temp_dir().join(format!("raw-power-agent-{name}-{id}"));
            fs::create_dir_all(folder.join("photos/trip")).unwrap();
            let photo = RgbImage::from_fn(600, 400, |x, y| {
                let detail = ((x / 8 + y / 8) % 2) as u8 * 30;
                image::Rgb([20 + (x / 6) as u8 + detail; 3])
            });
            for name in ["a.jpg", "b.jpg"] {
                photo.save(folder.join("photos/trip").join(name)).unwrap();
            }
            fs::write(folder.join("secret.jpg"), "").unwrap();
            fs::write(folder.join("photos/notes.txt"), "").unwrap();
            Self(folder)
        }

        fn agent(&self) -> Agent {
            let files = Files {
                lock: self.0.join("app.lock"),
                ..Default::default()
            };
            let start_gpu = || Renderer::headless(&crate::wgpu_options());
            Agent::new(&self.0.join("photos"), files, start_gpu).unwrap()
        }

        fn photo(&self, name: &str) -> PathBuf {
            self.0.join("photos/trip").join(name)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn call(agent: &mut Agent, name: &str, arguments: Value) -> Result<Vec<Value>, String> {
        agent.call(name, arguments.as_object().unwrap(), &|| false)
    }

    /// The text of the answer.
    fn ask(agent: &mut Agent, name: &str, arguments: Value) -> Value {
        let content = call(agent, name, arguments).unwrap();
        let text = content.iter().find_map(|part| part["text"].as_str());
        serde_json::from_str(text.unwrap()).unwrap()
    }

    fn picture(content: &[Value]) -> RgbImage {
        let data = content.iter().find_map(|part| part["data"].as_str());
        let bytes = BASE64_STANDARD.decode(data.unwrap()).unwrap();
        image::load_from_memory(&bytes).unwrap().into_rgb8()
    }

    fn with_exposure(exposure: f64) -> Edits {
        let mut edits = Edits::new(Path::new("a.ARW"));
        edits.values[tools::EXPOSURE] = exposure;
        edits
    }

    #[test]
    fn the_agent_stays_in_its_folder() {
        let folder = Folder::new("folder");
        let mut agent = folder.agent();
        let list = ask(&mut agent, "list_photos", json!({}));
        assert_eq!(list, json!({"total": 0, "photos": [], "folders": ["trip"]}));
        let list = ask(
            &mut agent,
            "list_photos",
            json!({"folder": "trip", "limit": 1}),
        );
        assert_eq!(list["photos"][0]["file"], "trip/a.jpg");
        assert_eq!(
            (&list["total"], &list["next_offset"]),
            (&json!(2), &json!(1))
        );
        let rest = ask(
            &mut agent,
            "list_photos",
            json!({"folder": "trip", "offset": 1}),
        );
        assert_eq!(rest["photos"][0]["file"], "trip/b.jpg");
        // They are the same, so they belong together.
        assert_eq!(rest["photos"][0]["group"], list["photos"][0]["group"]);

        fs::write(folder.photo("a.jpg.variant-1.rawpower.json"), "{}").unwrap();
        let list = ask(&mut agent, "list_photos", json!({"folder": "trip"}));
        assert_eq!(list["photos"][1]["file"], "trip/a.jpg.variant-1");
        assert_eq!(list["photos"][1]["variant"], 1);
        assert!(agent.find_photo("trip/a.jpg.variant-1").is_ok());
        assert!(agent.find_photo("trip/a.jpg.variant-2").is_err());
        fs::remove_file(folder.photo("a.jpg.variant-1.rawpower.json")).unwrap();

        let inside = folder.photo("a.jpg").canonicalize().unwrap();
        assert!(agent.find_photo(inside.to_str().unwrap()).is_ok());
        let outside = folder.0.join("secret.jpg");
        for bad in [
            "../secret.jpg",
            "trip/../../secret.jpg",
            "trip",
            "notes.txt",
            "no.jpg",
        ] {
            assert!(agent.find_photo(bad).is_err(), "{bad}");
        }
        assert!(agent.find_photo(outside.to_str().unwrap()).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, folder.photo("link.jpg")).unwrap();
            assert!(agent.find_photo("trip/link.jpg").is_err());
            let list = ask(&mut agent, "list_photos", json!({"folder": "trip"}));
            assert_eq!(list["total"], 2);
        }
    }

    #[test]
    fn work_of_the_user_is_left_alone_and_that_of_the_agent_can_be_undone() {
        let folder = Folder::new("authors");
        let mut agent = folder.agent();
        let (a, b) = (folder.photo("a.jpg"), folder.photo("b.jpg"));
        let set = |file: &str, exposure: f64, overwrite: bool| {
            json!({"file": file, "settings": {"exposure": exposure}, "preview": false,
                   "overwrite_user_edits": overwrite})
        };
        // As if the app had saved it.
        let user = |photo: &Path, exposure: f64| {
            let saver = sidecar::Saver::new(&Context::default());
            saver.save(photo.to_owned(), with_exposure(exposure));
        };
        let exposure = |photo: &Path| sidecar::load(photo).unwrap().values[tools::EXPOSURE];
        user(&a, 1.0);
        let original = fs::read(sidecar::sidecar(&a)).unwrap();

        assert!(call(&mut agent, "set_edits", set("trip/a.jpg", 2.0, false)).is_err());
        call(&mut agent, "set_edits", set("trip/b.jpg", 2.0, false)).unwrap();
        let arguments = json!({"from": "trip/b.jpg", "to": ["trip/a.jpg"]});
        let copied = ask(&mut agent, "copy_edits", arguments);
        assert!(copied["photos"][0]["error"].is_string());
        assert_eq!((exposure(&a), exposure(&b)), (1.0, 2.0));

        // With permission, and then again without: now they are the agent's.
        call(&mut agent, "set_edits", set("trip/a.jpg", 2.0, true)).unwrap();
        call(&mut agent, "set_edits", set("trip/a.jpg", 3.0, false)).unwrap();
        assert_eq!(exposure(&a), 3.0);
        let both = json!({"files": ["trip/a.jpg", "trip/b.jpg"]});
        ask(
            &mut agent,
            "rate_photos",
            json!({"files": ["trip/a.jpg"], "stars": 4}),
        );
        assert_eq!(sidecar::load_mark(&a).stars, 4);
        ask(&mut agent, "restore", both.clone());
        assert_eq!(fs::read(sidecar::sidecar(&a)).unwrap(), original);
        assert!(!sidecar::sidecar(&b).exists());

        // The user goes on after the agent, and so gets that back.
        call(&mut agent, "set_edits", set("trip/b.jpg", 2.0, false)).unwrap();
        user(&b, 0.5);
        ask(&mut agent, "restore", both.clone());
        assert_eq!(exposure(&b), 0.5);
        assert!(call(&mut agent, "set_edits", set("trip/b.jpg", 2.0, false)).is_err());
        call(&mut agent, "set_edits", set("trip/b.jpg", 2.0, true)).unwrap();
        ask(&mut agent, "restore", both);
        assert_eq!(exposure(&b), 0.5);
    }

    #[test]
    fn nothing_is_saved_while_the_app_is_open_or_the_file_is_damaged() {
        let folder = Folder::new("open");
        let mut agent = folder.agent();
        let edit = json!({"file": "trip/a.jpg", "settings": {"contrast": 10}, "preview": false});
        let rate = json!({"files": ["trip/a.jpg"], "rejected": true});
        let app = lock::hold(&folder.0.join("app.lock")).unwrap();
        let error = call(&mut agent, "set_edits", edit.clone()).unwrap_err();
        assert!(error.contains("Raw Power is open"), "{error}");
        let answer = ask(&mut agent, "rate_photos", rate.clone());
        assert!(answer["photos"][0]["error"].is_string());
        drop(app);
        let file = sidecar::sidecar(&folder.photo("a.jpg"));
        assert!(!file.exists());

        fs::write(&file, "{").unwrap();
        assert!(call(&mut agent, "set_edits", edit).is_err());
        let answer = ask(&mut agent, "rate_photos", rate);
        assert!(answer["photos"][0]["error"].is_string());
        ask(&mut agent, "restore", json!({"files": ["trip/a.jpg"]}));
        assert_eq!(fs::read(&file).unwrap(), b"{");
    }

    #[test]
    fn mistakes_are_explained_and_change_nothing() {
        let folder = Folder::new("mistakes");
        let mut agent = folder.agent();
        for (wrong, hint) in [
            (json!({"settings": {"exposure": 7}}), "from -5 to 5"),
            (
                json!({"settings": {"exposure": "high"}}),
                "must be a number",
            ),
            (json!({"settings": {"light": 7}}), "describe_settings"),
            (json!({"settings": {"black_white": 0.5}}), "whole number"),
            (json!({"settings": {"denoise": 50}}), "RAW"),
            (json!({"settings": [1]}), "must be an object"),
            (
                json!({"curves": {"curve": [[0, 0], [0, 50]]}}),
                "2 to 16 points",
            ),
            (json!({"curves": {"pink_curve": null}}), "red_curve"),
            (json!({"lut": "Gone"}), "There is no LUT"),
        ] {
            let mut arguments = wrong.clone();
            arguments["file"] = "trip/a.jpg".into();
            let error = call(&mut agent, "set_edits", arguments).unwrap_err();
            assert!(error.contains(hint), "{wrong}: {error}");
        }
        assert!(!sidecar::sidecar(&folder.photo("a.jpg")).exists());
        for wrong in [
            json!({"subfolder": ".."}),
            json!({"subfolder": " "}),
            json!({"format": "BMP"}),
            json!({"quality": 0}),
            json!({"long_edge": 5}),
        ] {
            assert!(
                parse_options(wrong.as_object().unwrap()).is_err(),
                "{wrong}"
            );
        }
        let options = json!({"format": "PNG", "long_edge": 500, "metadata": "Without location"});
        let options = parse_options(options.as_object().unwrap()).unwrap();
        assert_eq!(
            (options.format, options.long_edge()),
            (Format::Png, Some(500))
        );
        assert_eq!(options.metadata, Metadata::NoLocation);
    }

    #[test]
    fn crops_stay_inside_of_the_photo() {
        let photo = vec2(600.0, 400.0);
        let crop = |value: Value| parse_crop(&value, None, photo).map(|crop| crop.unwrap());
        // The largest frame that fits, in the shape of the photo.
        let turned = crop(json!({"angle": 10})).unwrap();
        let size = turned.size(photo);
        assert!(
            (size.x / size.y - 1.5).abs() < 0.01 && size.x < 520.0,
            "{size}"
        );
        for at in [
            vec2(0.0, 0.0),
            vec2(1.0, 0.0),
            vec2(0.0, 1.0),
            vec2(1.0, 1.0),
        ] {
            let at = turned.to_photo(at, photo);
            assert!(at.min_elem() > -0.001 && at.max_elem() < 1.001, "{at}");
        }
        let frame = json!({"left": 0.25, "top": 0.5, "right": 0.75});
        let rect = crop(frame).unwrap().rect;
        assert_eq!(rect, Rect::from_min_max(pos2(0.25, 0.5), pos2(0.75, 1.0)));
        let square = crop(json!({"aspect": "1:1"})).unwrap().size(photo);
        assert!(
            (square.x - square.y).abs() < 1.0 && square.y > 399.0,
            "{square}"
        );
        assert_eq!(parse_crop(&json!({}), None, photo), Ok(None));
        assert!(crop(json!({"angle": 50})).is_err());
        assert!(crop(json!({"left": 0.6, "right": 0.5})).is_err());
        assert!(crop(json!({"aspect": "2:7"})).is_err());
    }

    #[test]
    fn long_work_is_continued_later() {
        let folder = Folder::new("remaining");
        let mut agent = folder.agent();
        let files = json!({"files": ["trip/a.jpg", "trip/b.jpg"]});
        let calls = std::cell::Cell::new(0);
        let stop = || calls.replace(calls.get() + 1) > 0;
        let content = agent.call("get_edits", files.as_object().unwrap(), &stop);
        let text = content.unwrap()[0]["text"].as_str().unwrap().to_owned();
        let answer: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(answer["photos"][0]["file"], "trip/a.jpg");
        assert_eq!(answer["remaining"], json!(["trip/b.jpg"]));
    }

    #[test]
    fn all_tools_are_described() {
        let list = Agent::list();
        let folder = Folder::new("tools");
        let mut agent = folder.agent();
        for tool in list.as_array().unwrap() {
            let name = tool["name"].as_str().unwrap();
            // Each one does something, if only to complain about what is missing.
            let result = agent.call(name, &Map::new(), &|| false);
            assert!(
                !matches!(result, Err(e) if e.contains("There is no tool")),
                "{name}"
            );
        }
        let text = call(&mut agent, "describe_settings", json!({})).unwrap();
        // The app sets the size of the face.
        for setting in SETTINGS.iter().filter(|s| s.key != "smoothness_size") {
            let line = format!("- {}: ", setting.key);
            assert!(text[0]["text"].as_str().unwrap().contains(&line), "{line}");
        }
    }

    #[test]
    #[ignore]
    fn agents_see_edit_and_export_photos() {
        let folder = Folder::new("gpu");
        let mut agent = folder.agent();
        let average = |image: &RgbImage| {
            image.as_raw().iter().map(|v| u64::from(*v)).sum::<u64>() / image.as_raw().len() as u64
        };
        let file = json!({"file": "trip/a.jpg"});
        let before = picture(&call(&mut agent, "view_photo", file).unwrap());
        assert_eq!(before.dimensions(), (600, 400));

        let edit = json!({"file": "trip/a.jpg", "settings": {"exposure": 1},
                          "crop": {"left": 0.5, "top": 0, "right": 1, "bottom": 1}});
        let content = call(&mut agent, "set_edits", edit).unwrap();
        let after = picture(&content);
        assert_eq!(after.dimensions(), (300, 400));
        assert!(average(&after) > average(&before) + 40);

        let detail = json!({"file": "trip/a.jpg", "original": true, "detail_at": [0.0, 1.0]});
        let detail = picture(&call(&mut agent, "view_photo", detail).unwrap());
        assert_eq!(detail.dimensions(), (600, 400));

        let both = json!({"files": ["trip/a.jpg", "trip/b.jpg"]});
        let sheet = picture(&call(&mut agent, "contact_sheet", both.clone()).unwrap());
        assert_eq!(sheet.width(), 2 * SHEET_CELL + 24);
        let analyzed = ask(&mut agent, "analyze_photos", both.clone());
        assert!(analyzed["photos"][1]["sharpness"]["best"].as_u64().unwrap() > 50);
        let adjusted = ask(&mut agent, "auto_adjust", both.clone());
        assert!(adjusted["photos"][1]["edits"]["settings"]["exposure"].is_number());

        let options = json!({"files": ["trip/a.jpg"], "format": "PNG"});
        ask(&mut agent, "export_photos", options);
        let start = Instant::now();
        while ask(&mut agent, "export_status", json!({}))["running"] == true {
            assert!(start.elapsed() < Duration::from_secs(60), "timeout");
            std::thread::sleep(Duration::from_millis(20));
        }
        let status = ask(&mut agent, "export_status", json!({}));
        assert_eq!(
            (&status["exported"], &status["folder"]),
            (&json!(1), &json!("trip/Exported"))
        );
        let exported = image::open(folder.photo("Exported/a.png"))
            .unwrap()
            .into_rgb8();
        assert_eq!(exported.dimensions(), (300, 400));
        // The same as in the picture for the agent.
        let shown =
            picture(&call(&mut agent, "view_photo", json!({"file": "trip/a.jpg"})).unwrap());
        assert!(average(&exported).abs_diff(average(&shown)) <= 2);
    }
}
