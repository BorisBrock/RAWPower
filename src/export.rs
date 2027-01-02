//! Exports photos on a background thread, one after the other, to files or to Immich.
//!
//! The dialog for it is in `export_dialog`, and the file formats in `encode`.

use std::{
    collections::{HashSet, VecDeque},
    ffi::OsString,
    fs, io,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard},
    thread::{self, JoinHandle},
};

use eframe::egui::Context;
use serde_json::{Value, json};

use crate::{
    crop::Crop,
    denoise::{ExportDenoiser, Image, Method},
    encode::{Format, encode},
    file_name,
    gpu::Renderer,
    heal,
    immich::{self, Client, Connection, Error},
    info, raw,
    resize::limited,
    sidecar::{self, Edits},
    tools::{DENOISE, GRAIN, GRAIN_SIZE, shader_values},
    variants,
};

/// A choice in the dialog, which is saved by its name.
pub trait Choice: Copy + PartialEq + Default + 'static {
    const ALL: &'static [Self];

    fn name(self) -> &'static str;

    /// Unknown names are replaced by the default.
    fn from_json(json: Option<&Value>) -> Self {
        let name = json.and_then(Value::as_str);
        let is_it = |choice: &Self| Some(choice.name()) == name;
        Self::ALL.iter().copied().find(is_it).unwrap_or_default()
    }
}

impl Choice for Format {
    const ALL: &'static [Self] = &Format::ALL;

    fn name(self) -> &'static str {
        self.name()
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Sharpening {
    Off,
    Low,
    #[default]
    Standard,
    High,
}

impl Choice for Sharpening {
    const ALL: &'static [Self] = &[Self::Off, Self::Low, Self::Standard, Self::High];

    fn name(self) -> &'static str {
        match self {
            Self::Off => "Off",
            Self::Low => "Low",
            Self::Standard => "Standard",
            Self::High => "High",
        }
    }
}

impl Sharpening {
    fn amount(self) -> f32 {
        match self {
            Self::Off => 0.0,
            Self::Low => 0.4,
            Self::Standard => 0.8,
            Self::High => 1.4,
        }
    }
}

/// What to do if there is a file with the same name.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Existing {
    #[default]
    Number,
    Overwrite,
    Skip,
}

impl Choice for Existing {
    const ALL: &'static [Self] = &[Self::Number, Self::Overwrite, Self::Skip];

    fn name(self) -> &'static str {
        match self {
            Self::Number => "Add a number",
            Self::Overwrite => "Overwrite",
            Self::Skip => "Skip",
        }
    }
}

/// Which data of the camera the file gets.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Metadata {
    #[default]
    All,
    NoLocation,
    Nothing,
}

impl Choice for Metadata {
    const ALL: &'static [Self] = &[Self::All, Self::NoLocation, Self::Nothing];

    fn name(self) -> &'static str {
        match self {
            Self::All => "All",
            Self::NoLocation => "Without location",
            Self::Nothing => "None",
        }
    }
}

pub const LONG_EDGES: std::ops::RangeInclusive<u32> = 100..=30_000;

/// What the user can choose; the same for all photos.
#[derive(Clone, Debug, PartialEq)]
pub struct Options {
    pub format: Format,
    /// From 1 to 100, for each format, as the same number means something else.
    pub quality: [u8; Format::ALL.len()],
    /// 16 instead of 8 bits, if the format supports it.
    pub deep: bool,
    /// Whether `long_edge` is used.
    pub limit_size: bool,
    /// In pixels.
    pub long_edge: u32,
    pub sharpening: Sharpening,
    pub metadata: Metadata,
    pub existing: Existing,
    /// Whether `folder` is used, instead of `subfolder`.
    pub fixed_folder: bool,
    pub folder: Option<PathBuf>,
    /// Name of a folder next to the photos; empty for the one of the photos.
    pub subfolder: String,
    /// Sends the photos to Immich, instead of writing files.
    pub immich: bool,
    /// Whether `album` is used.
    pub use_album: bool,
    /// Name of the album in Immich.
    pub album: String,
    /// The folder with photos that `album` is meant for. Others get a new name.
    pub album_folder: Option<PathBuf>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            format: Format::default(),
            quality: Format::ALL.map(default_quality),
            deep: true,
            limit_size: false,
            long_edge: 2048,
            sharpening: Sharpening::default(),
            metadata: Metadata::default(),
            existing: Existing::default(),
            fixed_folder: false,
            folder: None,
            subfolder: "Exported".to_owned(),
            immich: false,
            use_album: true,
            album: String::new(),
            album_folder: None,
        }
    }
}

pub fn default_quality(format: Format) -> u8 {
    match format {
        Format::Avif => 80,
        _ => 90,
    }
}

impl Options {
    pub fn from_json(json: &Value) -> Self {
        let default = Self::default();
        let flag = |key: &str, default| json.get(key).and_then(Value::as_bool).unwrap_or(default);
        let text = |key: &str| json.get(key).and_then(Value::as_str);
        let long_edge = json.get("long_edge").and_then(Value::as_u64);
        Self {
            format: Choice::from_json(json.get("format")),
            quality: Format::ALL.map(|format| {
                let quality = json.get("quality").and_then(|all| all.get(format.name()));
                quality
                    .and_then(Value::as_u64)
                    .map_or(default_quality(format), |v| v.clamp(1, 100) as u8)
            }),
            deep: flag("16_bit", default.deep),
            limit_size: flag("limit_size", default.limit_size),
            long_edge: long_edge.map_or(default.long_edge, |v| {
                v.clamp((*LONG_EDGES.start()).into(), (*LONG_EDGES.end()).into()) as u32
            }),
            sharpening: Choice::from_json(json.get("sharpening")),
            metadata: Choice::from_json(json.get("metadata")),
            existing: Choice::from_json(json.get("existing_files")),
            fixed_folder: flag("fixed_folder", default.fixed_folder),
            folder: text("folder").map(PathBuf::from),
            subfolder: text("subfolder").map_or(default.subfolder, str::to_owned),
            immich: flag("immich", default.immich),
            use_album: flag("use_album", default.use_album),
            album: text("album").unwrap_or_default().to_owned(),
            album_folder: text("album_folder").map(PathBuf::from),
        }
    }

    pub fn to_json(&self) -> Value {
        let quality: serde_json::Map<String, Value> = Format::ALL
            .into_iter()
            .zip(self.quality)
            .filter(|(format, _)| format.has_quality())
            .map(|(format, quality)| (format.name().to_owned(), quality.into()))
            .collect();
        json!({
            "format": self.format.name(),
            "quality": quality,
            "16_bit": self.deep,
            "limit_size": self.limit_size,
            "long_edge": self.long_edge,
            "sharpening": self.sharpening.name(),
            "metadata": self.metadata.name(),
            "existing_files": self.existing.name(),
            "fixed_folder": self.fixed_folder,
            // Paths that are not valid Unicode have to be chosen again.
            "folder": self.folder.as_deref().and_then(Path::to_str),
            "subfolder": self.subfolder,
            "immich": self.immich,
            "use_album": self.use_album,
            "album": self.album,
            "album_folder": self.album_folder.as_deref().and_then(Path::to_str),
        })
    }

    /// Why nothing can be exported like this.
    pub fn problem(&self) -> Option<&'static str> {
        if self.immich {
            let is_missing = self.use_album && self.album.trim().is_empty();
            return is_missing.then_some("Enter a name for the album");
        }
        if self.fixed_folder {
            return self.folder.is_none().then_some("Choose a folder first");
        }
        let name = self.subfolder.trim();
        let is_bad = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
        (name.contains(is_bad) || [".", ".."].contains(&name))
            .then_some("This cannot be the name of a folder")
    }

    /// Where the file of a photo goes.
    fn folder_for(&self, photo: &Path) -> PathBuf {
        match &self.folder {
            Some(folder) if self.fixed_folder => folder.clone(),
            _ => {
                let parent = photo.parent().unwrap_or(Path::new(""));
                match self.subfolder.trim() {
                    "" => parent.to_owned(),
                    name => parent.join(name),
                }
            }
        }
    }

    /// Without the extension.
    fn stem(&self, photo: &Path) -> OsString {
        let original = variants::original(photo);
        let mut stem = (original.file_stem().unwrap_or(original.as_os_str())).to_owned();
        if let Some(number) = variants::number(photo) {
            stem.push(format!("-variant-{number}"));
        }
        stem
    }

    pub fn long_edge(&self) -> Option<u32> {
        self.limit_size.then_some(self.long_edge)
    }

    /// The file to write, or `None` if the photo has to be skipped. `written` are
    /// the files of this export, which never replace each other.
    fn target(&self, photo: &Path, written: &HashSet<PathBuf>) -> Option<PathBuf> {
        let folder = self.folder_for(photo);
        let stem = self.stem(photo);
        let with = |ending: &str| {
            let mut name = stem.clone();
            name.push(format!("{ending}.{}", self.format.extension()));
            folder.join(name)
        };
        let file = with("");
        if !file.exists() {
            return Some(file);
        }
        // The files next to the photo may be originals, too.
        let among_originals = || {
            let real = |folder: &Path| fs::canonicalize(folder).ok();
            photo.parent().and_then(real) == real(&folder)
        };
        match self.existing {
            Existing::Skip if !written.contains(&file) => None,
            Existing::Overwrite if !written.contains(&file) && !among_originals() => Some(file),
            _ => (2_u32..)
                .map(|number| with(&format!("-{number}")))
                .find(|file| !file.exists()),
        }
    }
}

/// Photos that are exported in the same way.
pub struct Job {
    /// Without edits, those in the file next to the photo are used.
    pub photos: Vec<(PathBuf, Option<Edits>)>,
    pub options: Options,
    pub denoiser: Option<ExportDenoiser>,
    /// Needed for Immich only.
    pub connection: Option<Connection>,
}

/// How far the export is, for all jobs since it was last idle.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub is_running: bool,
    pub is_cancelled: bool,
    pub total: usize,
    pub exported: usize,
    pub skipped: usize,
    /// Photos that were in Immich already.
    pub known: usize,
    /// Names of photos, and why they could not be exported.
    pub failed: Vec<(String, String)>,
    /// Name of the photo that is being worked on.
    pub current: String,
    /// How much of its noise has been removed, from 0 to 1.
    pub denoising: Option<f32>,
    /// It is on its way to Immich.
    pub is_sending: bool,
    /// Why Immich cannot be used, and how many photos were left out because of that.
    pub offline: Option<(String, usize)>,
    /// Whether `Exporter::retry` would do something.
    pub can_retry: bool,
    /// Where the last file is, whether it is new or not.
    pub folder: Option<PathBuf>,
    /// Address of the page in Immich with the last photo.
    pub page: Option<String>,
}

impl Status {
    pub fn finished(&self) -> usize {
        let left_out = self.offline.as_ref().map_or(0, |(_, count)| *count);
        self.exported + self.skipped + self.known + self.failed.len() + left_out
    }
}

#[derive(Default)]
struct State {
    /// With the number of each.
    jobs: VecDeque<(u64, Job)>,
    next_job: u64,
    /// All jobs before this one are cancelled.
    first_wanted: u64,
    status: Status,
    /// What did not get to Immich.
    retry: Vec<Job>,
    closed: bool,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    ctx: Context,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.lock().status);
        self.ctx.request_repaint();
    }

    fn should_stop(&self, job: u64) -> bool {
        let state = self.lock();
        state.closed || job < state.first_wanted
    }
}

pub struct Exporter {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Exporter {
    /// Without a renderer, every export fails.
    pub fn new(ctx: &Context, renderer: Option<Renderer>) -> Self {
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wake: Condvar::new(),
            ctx: ctx.clone(),
        });
        let thread = thread::spawn({
            let shared = shared.clone();
            move || work(&shared, renderer.as_ref())
        });
        Self {
            shared,
            thread: Some(thread),
        }
    }

    /// Exports these photos after those that are still waiting.
    pub fn add(&self, job: Job) {
        let mut state = self.shared.lock();
        if !state.status.is_running || state.status.is_cancelled {
            state.status = Status {
                is_running: true,
                ..Default::default()
            };
            state.retry.clear();
        }
        state.status.total += job.photos.len();
        let number = state.next_job;
        state.next_job += 1;
        state.jobs.push_back((number, job));
        self.shared.wake.notify_all();
    }

    /// Exports again what did not get to Immich.
    pub fn retry(&self, connection: &Connection) {
        let jobs = {
            let mut state = self.shared.lock();
            if state.status.is_running {
                return;
            }
            std::mem::take(&mut state.retry)
        };
        for job in jobs {
            // The user may have corrected it.
            self.add(Job {
                connection: Some(connection.clone()),
                ..job
            });
        }
    }

    /// Stops after the current photo.
    pub fn cancel(&self) {
        let mut state = self.shared.lock();
        if state.status.is_running {
            state.status.is_cancelled = true;
            state.first_wanted = state.next_job;
            state.jobs.clear();
        }
    }

    pub fn status(&self) -> Status {
        self.shared.lock().status.clone()
    }

    pub fn is_running(&self) -> bool {
        self.shared.lock().status.is_running
    }

    /// Forgets the result of the last export.
    pub fn clear(&self) {
        let mut state = self.shared.lock();
        if !state.status.is_running {
            state.status = Status::default();
            state.retry.clear();
        }
    }
}

impl Drop for Exporter {
    /// Waits for the current photo, so that no half of a file is left behind.
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn work(shared: &Arc<Shared>, renderer: Option<&Renderer>) {
    loop {
        let (number, job) = {
            let mut state = shared.lock();
            loop {
                if state.closed {
                    return;
                }
                if let Some(job) = state.jobs.pop_front() {
                    break job;
                }
                if state.status.is_running {
                    state.status.is_running = false;
                    state.status.current.clear();
                    shared.ctx.request_repaint();
                }
                state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        };
        run(shared, renderer, number, job);
    }
}

fn run(shared: &Arc<Shared>, renderer: Option<&Renderer>, number: u64, job: Job) {
    // Read now, so that later changes do not get into only some of the files.
    let photos: Vec<(PathBuf, Result<Edits, String>)> = job
        .photos
        .into_iter()
        .map(|(photo, edits)| {
            let edits = match edits {
                Some(edits) if edits != Edits::new(&photo) => Ok(edits),
                // None may also mean that the file with them is damaged.
                Some(none) => sidecar::load(&photo).map(|_| none),
                None => sidecar::load(&photo),
            };
            (photo, edits)
        })
        .collect();
    let mut immich = match job.options.immich {
        true => {
            shared.update(|status| status.current = "Connecting to Immich".to_owned());
            match Immich::connect(shared, number, job.connection.as_ref(), &job.options) {
                Ok(immich) => Some(immich),
                Err(error) => {
                    let left = photos.into_iter().map(|(photo, edits)| (photo, edits.ok()));
                    let left: Vec<_> = left.collect();
                    let offline = Some((error, left.len()));
                    return keep(shared, number, left, offline, job.options, job.denoiser);
                }
            }
        }
        false => None,
    };
    let mut written = HashSet::new();
    let mut offline = None;
    // Photos for another attempt.
    let mut left = Vec::new();
    let mut photos = photos.into_iter();
    while let Some((photo, edits)) = photos.next() {
        if shared.should_stop(number) {
            return;
        }
        let name = file_name(&photo);
        shared.update(|status| status.current.clone_from(&name));
        // Some unusual files make libraries panic; that must not end this thread.
        let result = catch_unwind(AssertUnwindSafe(|| {
            let edits = edits.as_ref().map_err(String::clone)?;
            let renderer = renderer.ok_or("The graphics card cannot be used")?;
            let task = Task {
                shared,
                job: number,
                renderer,
                options: &job.options,
                denoiser: job.denoiser.as_ref(),
            };
            task.export(&photo, edits, &written, immich.as_mut())
        }))
        .unwrap_or_else(|_| Err("This photo could not be exported".into()));
        let stopped = shared.should_stop(number);
        if stopped && result.is_err() {
            return;
        }
        if let Err(Error::Server(error)) = result {
            // Including this one. Those that failed before are listed already.
            offline = Some((error, photos.len() + 1));
            left.push((photo, edits.ok()));
            left.extend(photos.map(|(photo, edits)| (photo, edits.ok())));
            break;
        }
        if immich.is_some() && result.is_err() {
            left.push((photo.clone(), edits.ok()));
        }
        shared.update(|status| {
            if stopped && !status.is_cancelled {
                // This is already the status of the next export.
                return;
            }
            status.denoising = None;
            status.is_sending = false;
            match result {
                Ok(done) => {
                    match &immich {
                        Some(immich) => status.page = Some(immich.page()),
                        None => status.folder = Some(job.options.folder_for(&photo)),
                    }
                    match done {
                        Done::Written(file) => {
                            status.exported += 1;
                            written.insert(file);
                        }
                        Done::Skipped => status.skipped += 1,
                        Done::Sent => status.exported += 1,
                        Done::Known => status.known += 1,
                    }
                }
                Err(error) => status.failed.push((name, error.text())),
            }
        });
    }
    keep(shared, number, left, offline, job.options, job.denoiser);
}

/// Remembers photos that did not get to Immich, for another attempt. `offline` is why Immich cannot
/// be used, and how many of them were left out because of that.
fn keep(
    shared: &Shared,
    number: u64,
    photos: Vec<(PathBuf, Option<Edits>)>,
    offline: Option<(String, usize)>,
    options: Options,
    denoiser: Option<ExportDenoiser>,
) {
    let mut state = shared.lock();
    if photos.is_empty() || state.closed || number < state.first_wanted {
        return;
    }
    if let Some((error, count)) = offline {
        // Earlier jobs may have failed as well.
        let before = state.status.offline.take().map_or(0, |(_, count)| count);
        state.status.offline = Some((error, before + count));
    }
    state.status.denoising = None;
    state.status.is_sending = false;
    state.status.can_retry = true;
    state.retry.push(Job {
        photos,
        options,
        denoiser,
        connection: None,
    });
    shared.ctx.request_repaint();
}

/// What has become of a photo.
enum Done {
    Written(PathBuf),
    /// There is a file with this name.
    Skipped,
    Sent,
    /// Immich had it already.
    Known,
}

impl From<String> for Error {
    fn from(error: String) -> Self {
        Self::Request(error)
    }
}

impl From<&str> for Error {
    fn from(error: &str) -> Self {
        Self::Request(error.to_owned())
    }
}

/// Where the photos of a job are sent to.
struct Immich {
    client: Client,
    /// Its name, and its ID once it is known. It is created with the first photo, so that a failed
    /// export leaves no empty one.
    album: Option<(String, Option<String>)>,
}

impl Immich {
    /// Fails before the first photo is developed, if none could be sent.
    fn connect(
        shared: &Arc<Shared>,
        job: u64,
        connection: Option<&Connection>,
        options: &Options,
    ) -> Result<Self, String> {
        let connection = connection.ok_or("Immich is not set up")?;
        let stop = {
            let shared = shared.clone();
            move || shared.should_stop(job)
        };
        let client = Client::new(connection, stop)?;
        client.check(options.use_album).map_err(Error::text)?;
        let mut album = None;
        if options.use_album {
            let albums = client.albums().map_err(Error::text)?;
            let id = immich::find(&albums, &options.album).map(|album| album.id.clone());
            album = Some((options.album.clone(), id));
        }
        Ok(Self { client, album })
    }

    fn page(&self) -> String {
        let album = self.album.as_ref().and_then(|(_, id)| id.as_deref());
        self.client.page(album)
    }

    fn send(&mut self, name: &str, bytes: &[u8], taken: Option<String>) -> Result<Done, Error> {
        let photo = self.client.upload(name, bytes, taken)?;
        match &mut self.album {
            Some((_, Some(id))) => self.client.add_to_album(id, &photo.id)?,
            Some((name, id)) => *id = Some(self.client.create_album(name, &photo.id)?),
            None => {}
        }
        Ok(if photo.is_new {
            Done::Sent
        } else {
            Done::Known
        })
    }
}

struct Task<'a> {
    shared: &'a Arc<Shared>,
    job: u64,
    renderer: &'a Renderer,
    options: &'a Options,
    denoiser: Option<&'a ExportDenoiser>,
}

impl Task<'_> {
    /// Writes a file, or sends it to `immich`.
    fn export(
        &self,
        photo: &Path,
        edits: &Edits,
        written: &HashSet<PathBuf>,
        immich: Option<&mut Immich>,
    ) -> Result<Done, Error> {
        let options = self.options;
        if immich.is_none() && options.target(photo, written).is_none() {
            return Ok(Done::Skipped);
        }
        let mut pixels = raw::load(photo)?;
        heal::apply(&mut pixels.pixels, pixels.width, &edits.retouch);
        let mut loaded = self.renderer.upload(&pixels)?;
        drop(pixels);
        let stack = edits.stack();
        if stack.uses(DENOISE) && loaded.can_denoise().is_ok() {
            let method = stack.denoise_method();
            let mut image = self.denoised(photo, method)?;
            heal::apply(&mut image.pixels, image.width, &edits.retouch);
            let denoised = self.renderer.upload_denoised(&image);
            self.renderer.add_denoised(&mut loaded, denoised, method);
        }
        let photo_size = loaded.size();
        let (crop, size) = edits.crop.unwrap_or(Crop::WHOLE).to_pixels(photo_size);
        let to_photo = |position| crop.to_shader(position, photo_size);
        let picture = self.renderer.export(&loaded, size, to_photo, &stack)?;
        drop(loaded);

        let [width, height] = limited(size, options.long_edge());
        let mut picture = picture.shrink(width as usize, height as usize);
        picture.sharpen(options.sharpening.amount());
        let grain = shader_values(&stack.background);
        picture.add_grain(grain[GRAIN], grain[GRAIN_SIZE]);

        let mut metadata = match options.metadata {
            Metadata::Nothing => None,
            _ => info::metadata(photo),
        };
        if let Some(metadata) = &mut metadata
            && options.metadata == Metadata::NoLocation
        {
            metadata.exif.gps = None;
        }
        let quality = Format::ALL
            .iter()
            .position(|format| *format == options.format)
            .map_or(100, |index| options.quality[index]);
        let bytes = encode(
            &picture,
            options.format,
            quality,
            options.deep,
            metadata.as_ref(),
        )?;

        if let Some(immich) = immich {
            self.shared.update(|status| {
                status.denoising = None;
                status.is_sending = true;
            });
            let stem = options.stem(photo);
            let name = format!("{}.{}", stem.display(), options.format.extension());
            let taken = metadata.and_then(|metadata| {
                let exif = metadata.exif;
                let offset = exif.offset_time_original.or(exif.offset_time);
                immich::date(&exif.date_time_original?, offset.as_deref())
            });
            return immich.send(&name, &bytes, taken);
        }
        // Somebody may have created the file in the meantime.
        let Some(file) = options.target(photo, written) else {
            return Ok(Done::Skipped);
        };
        write(&file, &bytes).map_err(|error| format!("Could not write the file: {error}"))?;
        Ok(Done::Written(file))
    }

    fn denoised(&self, photo: &Path, method: Method) -> Result<Image, String> {
        let denoiser = self.denoiser.ok_or("Noise reduction is not available")?;
        let (shared, job) = (self.shared.clone(), self.job);
        denoiser.denoise(photo, method, move |progress| {
            shared.update(|status| status.denoising = Some(progress));
            !shared.should_stop(job)
        })
    }
}

/// Renamed at the end, so that nobody ever sees a half-written file.
fn write(file: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut temporary = file.as_os_str().to_owned();
    temporary.push(".tmp");
    let result = fs::write(&temporary, bytes).and_then(|()| fs::rename(&temporary, file));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn options_survive_saving_and_damage() {
        let mut options = Options {
            format: Format::Tiff,
            deep: false,
            limit_size: true,
            long_edge: 1200,
            sharpening: Sharpening::High,
            metadata: Metadata::NoLocation,
            existing: Existing::Skip,
            fixed_folder: true,
            folder: Some("/photos/web".into()),
            subfolder: String::new(),
            immich: true,
            use_album: false,
            album: "Trip".to_owned(),
            album_folder: Some("/photos/trip".into()),
            ..Default::default()
        };
        options.quality[1] = 75;
        assert_eq!(Options::from_json(&options.to_json()), options);
        assert_eq!(Options::from_json(&json!([])), Options::default());
        let odd = json!({"format": "BMP", "quality": {"JPEG": 500}, "long_edge": 1});
        let read = Options::from_json(&odd);
        assert_eq!((read.format, read.quality[0]), (Format::Jpeg, 100));
        assert_eq!(read.long_edge, 100);
    }

    #[test]
    fn only_possible_folders_are_accepted() {
        let with = |subfolder: &str| Options {
            subfolder: subfolder.to_owned(),
            ..Default::default()
        };
        for good in ["", "Exported", "For web 2.0"] {
            assert_eq!(with(good).problem(), None, "{good}");
        }
        for bad in ["..", "a/b", r"a\b", "what?"] {
            assert!(with(bad).problem().is_some(), "{bad}");
        }
        let mut fixed = with("a/b");
        fixed.fixed_folder = true;
        assert!(fixed.problem().is_some());
        fixed.folder = Some("/photos".into());
        assert_eq!(fixed.problem(), None);
        let mut immich = with("a/b");
        immich.immich = true;
        assert!(immich.problem().is_some(), "the album has no name");
        immich.use_album = false;
        assert_eq!(immich.problem(), None);
    }

    #[test]
    fn existing_files_are_kept_unless_the_user_wants_to_overwrite_them() {
        let id = std::process::id();
        let folder = std::env::temp_dir().join(format!("raw-power-target-{id}"));
        fs::create_dir_all(folder.join("out")).unwrap();
        let photo = folder.join("a.b.ARW");
        let target = |subfolder: &str, existing: Existing, written: &HashSet<PathBuf>| {
            let options = Options {
                subfolder: subfolder.to_owned(),
                existing,
                ..Default::default()
            };
            let file = options.target(&photo, written)?;
            Some(file.strip_prefix(&folder).unwrap().to_owned())
        };
        let path = |name: &str| Some(PathBuf::from(name));
        let none = HashSet::new();
        for existing in Existing::ALL {
            assert_eq!(target("out", *existing, &none), path("out/a.b.jpg"));
            assert_eq!(target("new", *existing, &none), path("new/a.b.jpg"));
        }
        let file = folder.join("out/a.b.jpg");
        fs::write(&file, "").unwrap();
        assert_eq!(
            target("out", Existing::Number, &none),
            path("out/a.b-2.jpg")
        );
        assert_eq!(
            target("out", Existing::Overwrite, &none),
            path("out/a.b.jpg")
        );
        assert_eq!(target("out", Existing::Skip, &none), None);
        fs::write(folder.join("out/a.b-2.jpg"), "").unwrap();
        assert_eq!(
            target("out", Existing::Number, &none),
            path("out/a.b-3.jpg")
        );
        let variant = Options::default().target(&variants::path(&photo, 2), &none);
        assert!(variant.unwrap().ends_with("a.b-variant-2.jpg"));
        // Two photos with the same name, such as a.b.ARW and a.b.DNG.
        let written = HashSet::from([file]);
        for existing in Existing::ALL {
            assert_eq!(target("out", *existing, &written), path("out/a.b-3.jpg"));
        }
        // This could be the JPEG of the camera.
        fs::write(folder.join("a.b.jpg"), "").unwrap();
        assert_eq!(target("", Existing::Overwrite, &none), path("a.b-2.jpg"));
        assert_eq!(target("", Existing::Skip, &none), None);
        fs::remove_dir_all(&folder).unwrap();
    }
}
