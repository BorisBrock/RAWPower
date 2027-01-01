//! Creates thumbnails on background threads, with a cache on disk.
//!
//! Photos on screen always come first, then those just outside of it. When
//! those are done, the rest of the folder is put into the disk cache. The
//! thumbnails also tell which photos belong together.
//!
//! Edited photos are developed from their thumbnail, which takes only milliseconds. That is done
//! when they get on screen, and cached separately, as edits do not change what belongs together.

use std::{
    collections::HashMap,
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, mpsc},
    thread,
    time::SystemTime,
};

use eframe::egui::{ColorImage, Context};
use image::{ImageReader, RgbImage, buffer::ConvertBuffer, codecs::jpeg::JpegEncoder};

use crate::{
    agent::develop,
    gpu::Renderer,
    groups::{Groups, Traits},
    jpeg,
    preview::{self, Large, THUMBNAIL_SIZE},
    sidecar::Look,
    tools::LUT_STRENGTH,
    variants::original,
};

const JPEG_QUALITY: u8 = 85;
/// Increase when thumbnails are made differently.
const CACHE_VERSION: u32 = 3;
/// Increase when edited thumbnails are made differently, or edits look different.
const EDITED_VERSION: u32 = 2;
/// A crop with fewer pixels of the thumbnail is made from a larger preview instead.
const MIN_CROPPED: u32 = 240;
/// Longest side of that preview.
const MAX_PREVIEW: u32 = 1600;
/// Photos are developed as if they were this much larger than their preview, so that crops are
/// not rounded to its pixels. More would only make painted masks slower.
const PHOTO_SCALE: u32 = 4;
/// Roughly 50,000 thumbnails.
const MAX_CACHE_BYTES: u64 = 1 << 30;

pub struct Thumbnail {
    pub folder: u64,
    pub index: usize,
    /// `None` if there is no usable image in the file.
    pub image: Option<ColorImage>,
}

#[derive(Default)]
struct Queue {
    /// Changes with every opened folder.
    folder: u64,
    photos: Arc<Vec<PathBuf>>,
    /// Photos whose thumbnail was requested by, or sent to, the UI.
    sent: Vec<bool>,
    /// Increased with every change of the edits, to recognize outdated thumbnails.
    revisions: Vec<u32>,
    /// Photos known to be in the disk cache, or that cannot be.
    cached: Vec<bool>,
    /// Photos to show, the most urgent ones first.
    wanted: Vec<usize>,
    /// Everything before this is cached or being worked on.
    next_uncached: usize,
    /// Whether the UI wants to know which photos belong together.
    group: bool,
    /// Everything before this is compared or being worked on.
    next_untold: usize,
    /// What is known about the photos for grouping them.
    traits: Vec<Option<Traits>>,
    /// Number of photos in `traits` that are done.
    told: usize,
    closed: bool,
}

enum Job {
    /// With the revision of the edits.
    Show(usize, u32),
    Cache(usize),
    /// Find out what is needed to group it.
    Tell(usize),
}

impl Queue {
    fn next_job(&mut self) -> Option<Job> {
        for &index in &self.wanted {
            if self.sent.get(index) == Some(&false) {
                self.sent[index] = true;
                self.cached[index] = true;
                return Some(Job::Show(index, self.revisions[index]));
            }
        }
        if self.group && self.next_untold < self.traits.len() {
            let index = self.next_untold;
            self.next_untold += 1;
            // This needs the thumbnail, and so caches it.
            self.cached[index] = true;
            return Some(Job::Tell(index));
        }
        while self.next_uncached < self.cached.len() {
            let index = self.next_uncached;
            self.next_uncached += 1;
            if !std::mem::replace(&mut self.cached[index], true) {
                return Some(Job::Cache(index));
            }
        }
        None
    }
}

struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
    cache: Option<PathBuf>,
    /// Without one, all photos are shown without their edits.
    renderer: Option<Renderer>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub struct Thumbnails {
    shared: Arc<Shared>,
    pub results: mpsc::Receiver<Thumbnail>,
    /// The groups of a folder, once all of its photos are compared.
    pub groups: mpsc::Receiver<(u64, Groups)>,
}

impl Thumbnails {
    /// `cache` is the folder for the disk cache. The `renderer` is for showing edits.
    pub fn new(ctx: &Context, cache: Option<PathBuf>, renderer: Option<Renderer>) -> Self {
        let cache = cache.filter(|folder| fs::create_dir_all(folder).is_ok());
        if let Some(folder) = cache.clone() {
            thread::spawn(move || prune(&folder, "jpg", MAX_CACHE_BYTES));
        }
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
            cache,
            renderer,
        });
        let (sender, results) = mpsc::channel();
        let (group_sender, groups) = mpsc::channel();
        // Leave some cores to the UI and the main photo.
        let cores = thread::available_parallelism().map_or(4, usize::from);
        for _ in 0..cores.saturating_sub(2).max(1) {
            let (shared, sender, ctx) = (shared.clone(), sender.clone(), ctx.clone());
            let groups = group_sender.clone();
            thread::spawn(move || work(&shared, &sender, &groups, &ctx));
        }
        Self {
            shared,
            results,
            groups,
        }
    }

    /// `group` tells whether to find out which photos belong together.
    pub fn open(&self, folder: u64, photos: Arc<Vec<PathBuf>>, group: bool) {
        let mut queue = self.shared.lock();
        *queue = Queue {
            folder,
            sent: vec![false; photos.len()],
            revisions: vec![0; photos.len()],
            cached: vec![false; photos.len()],
            traits: photos.iter().map(|_| None).collect(),
            group,
            photos,
            ..Default::default()
        };
    }

    /// Starts or stops finding out which photos belong together.
    pub fn group(&self, group: bool) {
        self.shared.lock().group = group;
        self.shared.wake.notify_all();
    }

    /// How many photos are compared already, in percent.
    pub fn progress(&self) -> usize {
        let queue = self.shared.lock();
        queue.told * 100 / queue.traits.len().max(1)
    }

    /// Tells which photos are on screen, followed by those that might be soon.
    pub fn request(&self, wanted: Vec<usize>) {
        self.shared.lock().wanted = wanted;
        self.shared.wake.notify_all();
    }

    /// The UI dropped this thumbnail; it must be sent again when needed.
    pub fn forget(&self, index: usize) {
        if let Some(sent) = self.shared.lock().sent.get_mut(index) {
            *sent = false;
        }
    }

    /// The edits have changed, so it is sent again when it is on screen.
    pub fn renew(&self, index: usize) {
        let mut queue = self.shared.lock();
        if let Some(revision) = queue.revisions.get_mut(index) {
            *revision += 1;
            queue.sent[index] = false;
            self.shared.wake.notify_all();
        }
    }
}

impl Drop for Thumbnails {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake.notify_all();
    }
}

fn work(
    shared: &Shared,
    sender: &mpsc::Sender<Thumbnail>,
    groups: &mpsc::Sender<(u64, Groups)>,
    ctx: &Context,
) {
    loop {
        let (folder, photos, job) = {
            let mut queue = shared.lock();
            loop {
                if queue.closed {
                    return;
                }
                if let Some(job) = queue.next_job() {
                    break (queue.folder, queue.photos.clone(), job);
                }
                queue = shared.wake.wait(queue).unwrap_or_else(|e| e.into_inner());
            }
        };
        let cache = shared.cache.as_deref();
        match job {
            Job::Show(index, revision) => {
                let image = load_edited(&photos[index], cache, shared.renderer.as_ref());
                let image = image.map(|image| {
                    let size = [image.width() as usize, image.height() as usize];
                    ColorImage::from_rgb(size, &image)
                });
                let result = Thumbnail {
                    folder,
                    index,
                    image,
                };
                // Another thread may already have sent a newer one.
                let queue = shared.lock();
                if queue.folder != folder || queue.revisions[index] != revision {
                    continue;
                }
                if sender.send(result).is_err() {
                    return;
                }
                drop(queue);
                ctx.request_repaint();
            }
            Job::Cache(index) => {
                let file = cache.and_then(|cache| cache_file(cache, &photos[index]));
                if let Some(file) = file
                    && !file.exists()
                    && let Some(image) = preview::thumbnail(&photos[index])
                {
                    store(&file, &image);
                }
            }
            Job::Tell(index) => {
                let traits = Traits::new(&photos[index], load(&photos[index], cache).as_ref());
                let mut queue = shared.lock();
                if queue.folder != folder {
                    continue;
                }
                queue.traits[index] = Some(traits);
                queue.told += 1;
                // The last one compares them all.
                if queue.told == queue.traits.len() {
                    let traits: Vec<_> = queue.traits.iter_mut().filter_map(Option::take).collect();
                    drop(queue);
                    if groups.send((folder, Groups::new(&traits))).is_err() {
                        return;
                    }
                }
                ctx.request_repaint();
            }
        }
    }
}

/// The thumbnail with the saved edits, or without them if that is not possible.
fn load_edited(
    photo: &Path,
    cache: Option<&Path>,
    renderer: Option<&Renderer>,
) -> Option<RgbImage> {
    let Some((renderer, look)) = renderer.zip(Look::read(photo)) else {
        return load(photo, cache);
    };
    let file = cache.and_then(|cache| {
        let mut hasher = DefaultHasher::new();
        look.text().hash(&mut hasher);
        let name = cache_name(photo, EDITED_VERSION)?;
        Some(cache.join(format!("{name}-{:016x}.jpg", hasher.finish())))
    });
    if let Some(image) = file.as_deref().and_then(read) {
        return Some(image);
    }

    let mut image = load(photo, cache)?;
    let edits = look.edits(photo);
    let long_edge = |image: &RgbImage| image.width().max(image.height());
    if let Some(crop) = edits.crop {
        let (_, size) = crop.to_pixels([image.width() as f32, image.height() as f32].into());
        let cropped = size[0].max(size[1]);
        if cropped < MIN_CROPPED {
            let wanted = (long_edge(&image) * THUMBNAIL_SIZE / cropped).min(MAX_PREVIEW);
            let larger = preview::medium(photo, wanted);
            image = larger.unwrap_or(image);
        }
    }
    let size = [image.width(), image.height()].map(|side| side * PHOTO_SCALE);
    let uploaded = renderer.upload_preview(&Large {
        image: image.convert(),
        size,
        curve: preview::curve(photo),
        is_raw: !jpeg::is_jpeg(photo),
    });
    let Ok(developed) = develop(renderer, &uploaded, &edits, THUMBNAIL_SIZE) else {
        return Some(image);
    };
    // With a missing LUT, it would look wrong once that is there.
    let lut = (edits.values.lut).filter(|_| edits.values[LUT_STRENGTH] > 0.0);
    if let Some(file) = file
        && lut.is_none_or(|lut| renderer.luts().has(lut))
    {
        store(&file, &developed);
    }
    Some(developed)
}

fn read(file: &Path) -> Option<RgbImage> {
    let image = ImageReader::open(file).ok()?.decode().ok()?;
    Some(image.into_rgb8())
}

/// The thumbnail without any edits.
pub fn load(photo: &Path, cache: Option<&Path>) -> Option<RgbImage> {
    let file = cache.and_then(|cache| cache_file(cache, photo));
    if let Some(image) = file.as_deref().and_then(read) {
        return Some(image);
    }
    let image = preview::thumbnail(photo)?;
    if let Some(file) = &file {
        store(file, &image);
    }
    Some(image)
}

fn cache_file(cache: &Path, photo: &Path) -> Option<PathBuf> {
    Some(cache.join(format!("{}.jpg", cache_name(photo, CACHE_VERSION)?)))
}

/// The name depends on the photo's path, size and time, so that changed photos
/// are not mixed up with what was cached for them before. Variants share it with their photo.
pub fn cache_name(photo: &Path, version: u32) -> Option<String> {
    let photo = &*original(photo);
    let metadata = fs::metadata(photo).ok()?;
    let mut hasher = DefaultHasher::new();
    version.hash(&mut hasher);
    photo.hash(&mut hasher);
    metadata.len().hash(&mut hasher);
    metadata.modified().ok().hash(&mut hasher);
    Some(format!("{:016x}", hasher.finish()))
}

/// The names in the cache for photos of a folder that is about to move, with their paths inside.
pub fn names<'a>(
    folder: &Path,
    photos: impl Iterator<Item = &'a PathBuf>,
) -> HashMap<String, (PathBuf, u32)> {
    let mut names = HashMap::new();
    for inside in photos {
        for version in [CACHE_VERSION, EDITED_VERSION] {
            if let Some(name) = cache_name(&folder.join(inside), version) {
                names.insert(name, (inside.clone(), version));
            }
        }
    }
    names
}

/// Keeps the thumbnails of photos that have moved, as making them again takes long on a NAS.
/// `names` are the ones from before.
pub fn rename(cache: &Path, names: HashMap<String, (PathBuf, u32)>, folder: &Path) {
    for entry in fs::read_dir(cache).into_iter().flatten().flatten() {
        let file = entry.file_name();
        let Some((old, rest)) = file.to_str().and_then(|name| name.split_at_checked(16)) else {
            continue;
        };
        if let Some((inside, version)) = names.get(old)
            && let Some(new) = cache_name(&folder.join(inside), *version)
        {
            // They would only be made again.
            let _ = fs::rename(entry.path(), cache.join(new + rest));
        }
    }
}

/// Failing to write the cache only costs speed, so errors are ignored.
fn store(file: &Path, image: &RgbImage) {
    let mut bytes = Vec::new();
    let encoder = JpegEncoder::new_with_quality(&mut bytes, JPEG_QUALITY);
    if image.write_with_encoder(encoder).is_ok() {
        // Rename, so that nobody ever reads a half-written file.
        let temporary = file.with_extension(format!("{:?}.tmp", thread::current().id()));
        if fs::write(&temporary, bytes).is_ok() {
            let _ = fs::rename(&temporary, file);
        }
    }
}

/// Instead of the extension of files in a cache that has photos of all kinds.
pub const ANY: &str = "*";

/// Whether a file belongs to a cache with files of this type.
pub fn is_cached(file: &Path, extension: &str) -> bool {
    match extension {
        ANY => (file.file_stem().and_then(|stem| stem.to_str()))
            .is_some_and(|stem| stem.len() == 16 && stem.bytes().all(|b| b.is_ascii_hexdigit())),
        _ => file.extension().is_some_and(|ext| ext == extension),
    }
}

/// Deletes the oldest files of one type if the cache has become too large.
pub fn prune(cache: &Path, extension: &str, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|entry| is_cached(&entry.path(), extension))
        .filter_map(|entry| {
            let metadata = entry.metadata().ok()?;
            Some((metadata.modified().ok()?, metadata.len(), entry.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|file| file.1).sum();
    if total <= max_bytes {
        return;
    }
    files.sort();
    for (_, size, path) in files {
        if total <= max_bytes / 5 * 4 {
            break;
        }
        if fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::{crop::Crop, sidecar};

    fn queue(count: usize) -> Queue {
        Queue {
            sent: vec![false; count],
            revisions: vec![0; count],
            cached: vec![false; count],
            ..Default::default()
        }
    }

    #[test]
    fn visible_photos_come_first_and_each_job_runs_once() {
        let mut queue = queue(10);
        queue.wanted = vec![4, 5, 3, 4, 5, 6];
        let mut jobs = Vec::new();
        while let Some(job) = queue.next_job() {
            jobs.push(match job {
                Job::Show(i, _) => ("show", i),
                Job::Cache(i) => ("cache", i),
                Job::Tell(i) => ("tell", i),
            });
        }
        let show = [4, 5, 3, 6].map(|i| ("show", i));
        let cache = [0, 1, 2, 7, 8, 9].map(|i| ("cache", i));
        assert_eq!(jobs, [&show[..], &cache[..]].concat());
    }

    #[test]
    fn a_change_of_the_edits_sends_it_again() {
        let mut queue = queue(2);
        queue.wanted = vec![0];
        assert!(matches!(queue.next_job(), Some(Job::Show(0, 0))));
        let shared = Shared {
            queue: Mutex::new(queue),
            wake: Condvar::new(),
            cache: None,
            renderer: None,
        };
        let thumbnails = Thumbnails {
            shared: Arc::new(shared),
            results: mpsc::channel().1,
            groups: mpsc::channel().1,
        };
        thumbnails.renew(0);
        thumbnails.renew(5);
        let job = thumbnails.shared.lock().next_job();
        assert!(matches!(job, Some(Job::Show(0, 1))));
    }

    #[test]
    #[ignore]
    fn edits_are_shown_and_cached_separately() {
        let id = std::process::id();
        let folder = std::env::temp_dir().join(format!("raw-power-edited-{id}"));
        let cache = folder.join("cache");
        fs::create_dir_all(&cache).unwrap();
        let photo = folder.join("a.jpg");
        // Red at the left, blue at the right, with fine lines.
        let image = RgbImage::from_fn(3000, 2000, |x, _| match (x < 1500, x % 20 < 10) {
            (true, _) => image::Rgb([120, 40, 40]),
            (false, true) => image::Rgb([40, 40, 160]),
            (false, false) => image::Rgb([40, 40, 80]),
        });
        image.save(&photo).unwrap();
        let renderer = Renderer::headless(&crate::wgpu_options()).unwrap();
        let show = || load_edited(&photo, Some(&cache), Some(&renderer)).unwrap();
        let cached = || fs::read_dir(&cache).unwrap().count();
        let save = |edits: Value| {
            let content = json!({"version": 1, "rating": 3, "edits": edits});
            fs::write(sidecar::sidecar(&photo), content.to_string()).unwrap();
        };

        // The first one is not from the cache, which loses a bit.
        show();
        let original = show();
        save(json!({}));
        assert!(show() == original);
        assert_eq!(cached(), 1);

        save(json!({"exposure": 1.0}));
        let brighter = show();
        assert_eq!(brighter.dimensions(), original.dimensions());
        let red = |image: &RgbImage| image.get_pixel(80, 100).0[0];
        assert!(red(&brighter) > red(&original) + 20);
        assert_eq!(cached(), 2);
        assert!(red(&show()).abs_diff(red(&brighter)) < 4);
        assert_eq!(cached(), 2);
        // Those for comparing photos stay the same.
        assert!(load(&photo, Some(&cache)) == Some(original));

        // A small crop is still sharp: 200 pixels of the photo with lines of 10 pixels.
        let crop = Crop {
            rect: eframe::egui::Rect::from_min_max([0.6, 0.4].into(), [0.7, 0.5].into()),
            ..Crop::WHOLE
        };
        save(json!({"crop": sidecar::crop_to_json(&crop)}));
        let cropped = show();
        assert_eq!(cropped.width(), 320);
        assert!(cropped.height().abs_diff(213) <= 1);
        let blue = cropped.rows().nth(100).unwrap().map(|pixel| pixel.0[2]);
        let (min, max) = (blue.clone().min().unwrap(), blue.max().unwrap());
        assert!(max - min > 25, "{min} to {max}");
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn pruning_removes_only_old_thumbnails() {
        let folder = std::env::temp_dir().join(format!("raw-power-prune-{}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        for i in 0..10 {
            let file = fs::File::create(folder.join(format!("{i}.jpg"))).unwrap();
            file.set_len(100).unwrap();
            let time = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(i);
            file.set_modified(time).unwrap();
        }
        fs::write(folder.join("other.txt"), "keep").unwrap();
        prune(&folder, "jpg", 1000);
        assert!(folder.join("0.jpg").exists());
        prune(&folder, "jpg", 500);
        assert!(!folder.join("5.jpg").exists());
        assert!(folder.join("6.jpg").exists() && folder.join("other.txt").exists());
        fs::remove_dir_all(&folder).unwrap();
    }
}
