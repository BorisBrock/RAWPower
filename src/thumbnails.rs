//! Creates thumbnails on background threads, with a cache on disk.
//!
//! Photos on screen always come first, then those just outside of it. When
//! those are done, the rest of the folder is put into the disk cache. The
//! thumbnails also tell which photos belong together.

use std::{
    fs,
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, mpsc},
    thread,
    time::SystemTime,
};

use eframe::egui::{ColorImage, Context};
use image::{ImageReader, RgbImage, codecs::jpeg::JpegEncoder};

use crate::{
    groups::{Groups, Traits},
    preview,
};

const JPEG_QUALITY: u8 = 85;
/// Increase when thumbnails are made differently.
const CACHE_VERSION: u32 = 3;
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
    Show(usize),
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
                return Some(Job::Show(index));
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
    /// `cache` is the folder for the disk cache.
    pub fn new(ctx: &Context, cache: Option<PathBuf>) -> Self {
        let cache = cache.filter(|folder| fs::create_dir_all(folder).is_ok());
        if let Some(folder) = cache.clone() {
            thread::spawn(move || prune(&folder, "jpg", MAX_CACHE_BYTES));
        }
        let shared = Arc::new(Shared {
            queue: Mutex::default(),
            wake: Condvar::new(),
            cache,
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
            Job::Show(index) => {
                let image = load(&photos[index], cache).map(|image| {
                    let size = [image.width() as usize, image.height() as usize];
                    ColorImage::from_rgb(size, &image)
                });
                let result = Thumbnail {
                    folder,
                    index,
                    image,
                };
                if sender.send(result).is_err() {
                    return;
                }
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

pub fn load(photo: &Path, cache: Option<&Path>) -> Option<RgbImage> {
    let file = cache.and_then(|cache| cache_file(cache, photo));
    if let Some(file) = &file
        && let Ok(reader) = ImageReader::open(file)
        && let Ok(image) = reader.decode()
    {
        return Some(image.into_rgb8());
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
/// are not mixed up with what was cached for them before.
pub fn cache_name(photo: &Path, version: u32) -> Option<String> {
    let metadata = fs::metadata(photo).ok()?;
    let mut hasher = DefaultHasher::new();
    version.hash(&mut hasher);
    photo.hash(&mut hasher);
    metadata.len().hash(&mut hasher);
    metadata.modified().ok().hash(&mut hasher);
    Some(format!("{:016x}", hasher.finish()))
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

/// Deletes the oldest files of one type if the cache has become too large.
pub fn prune(cache: &Path, extension: &str, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(cache) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|entry| entry.path().extension().is_some_and(|ext| ext == extension))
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
    use super::*;

    fn queue(count: usize) -> Queue {
        Queue {
            sent: vec![false; count],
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
                Job::Show(i) => ("show", i),
                Job::Cache(i) => ("cache", i),
                Job::Tell(i) => ("tell", i),
            });
        }
        let show = [4, 5, 3, 6].map(|i| ("show", i));
        let cache = [0, 1, 2, 7, 8, 9].map(|i| ("cache", i));
        assert_eq!(jobs, [&show[..], &cache[..]].concat());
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
