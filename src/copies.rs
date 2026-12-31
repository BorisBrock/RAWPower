//! Copies of photos from the network on this computer, as reading a RAW file from a NAS can take
//! many seconds.
//!
//! What reads the pixels asks for the copy here. Those of the open folder are made in the
//! background. This is safe, as photos never change; edits are never copied, but always read from
//! and saved to the network.

use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{Read, Write},
    ops::Deref,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, OnceLock, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, SystemTime},
};

use eframe::egui::Context;

use crate::{
    import::free_space,
    merged, share,
    thumbnails::{ANY, cache_name, prune},
    variants::original,
};

/// Increase when the files are not just copies any more.
const VERSION: u32 = 100;
const MAX_CACHE_BYTES: u64 = 20_000_000_000;
/// Of one folder. Less than what `prune` leaves, so that it does not delete them again.
const MAX_FOLDER_BYTES: u64 = MAX_CACHE_BYTES / 4 * 3;
/// Never fills the disk of the user.
const MIN_FREE_BYTES: u64 = 10_000_000_000;
const BLOCK: usize = 1 << 19;
/// Then the network is probably gone.
const MAX_FAILURES_IN_A_ROW: usize = 3;

/// The folder for the copies. Without it, there are none.
static CACHE: OnceLock<PathBuf> = OnceLock::new();
/// How many threads read from the network for the user, who should not have to share it with the
/// background.
static READING: AtomicUsize = AtomicUsize::new(0);
static STATE: Mutex<Option<State>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();

#[derive(Default)]
struct State {
    /// Whether there is a copy, for photos in the network that were looked at.
    known: HashMap<PathBuf, bool>,
    /// Photos being copied.
    loading: HashSet<PathBuf>,
    /// Those of them the user waits for.
    urgent: HashSet<PathBuf>,
}

fn lock() -> MutexGuard<'static, Option<State>> {
    STATE.lock().unwrap_or_else(PoisonError::into_inner)
}

fn change<T>(change: impl FnOnce(&mut State) -> T) -> T {
    change(lock().get_or_insert_default())
}

pub fn set_cache(folder: Option<PathBuf>) {
    if let Some(folder) = folder
        && fs::create_dir_all(&folder).is_ok()
    {
        // Set only once, when the app starts.
        let _ = CACHE.set(folder);
    }
}

/// Whether copies of the photos in this folder make sense.
fn is_slow(path: &Path) -> bool {
    share::is_remote(path) || cfg!(test) && path.iter().any(|part| part == "fake-nas")
}

/// Whether opening this photo takes a moment, as it is not on this computer yet. False if that is
/// not known.
pub fn is_away(photo: &Path) -> bool {
    let state = lock();
    let known = state
        .as_ref()
        .and_then(|state| state.known.get(&*original(photo)));
    known == Some(&false)
}

/// Counts as long as it is there.
struct Reading;

impl Reading {
    fn new() -> Self {
        READING.fetch_add(1, Ordering::AcqRel);
        Self
    }
}

impl Drop for Reading {
    fn drop(&mut self) {
        READING.fetch_sub(1, Ordering::AcqRel);
    }
}

/// The file to read a photo from.
pub struct Source {
    path: PathBuf,
    /// Holds back copying in the background.
    _reading: Option<Reading>,
}

impl Deref for Source {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.path
    }
}

fn copy_of(photo: &Path) -> Option<PathBuf> {
    let name = cache_name(photo, VERSION)?;
    // It tells which kind of file it is.
    let extension = photo.extension()?.to_str()?;
    Some(CACHE.get()?.join(format!("{name}.{extension}")))
}

/// The copy if there is one, or else the photo itself. For reading only parts of it.
pub fn open(photo: &Path) -> Source {
    let photo = &*original(photo);
    let is_slow = is_slow(photo);
    let copy = copy_of(photo).filter(|copy| is_slow && copy.exists());
    Source {
        _reading: (is_slow && copy.is_none()).then(Reading::new),
        path: copy.unwrap_or_else(|| photo.to_owned()),
    }
}

/// The same for reading all of it. Makes a copy if there is none.
pub fn fetch(photo: &Path) -> Source {
    let photo = &*original(photo);
    // A merged photo is only a short list of others, which are in the same folder.
    if is_slow(photo)
        && !merged::is_merged(photo)
        && let Some(copy) = copy_of(photo)
    {
        make(photo, &copy, &AtomicBool::new(false), true);
        if copy.exists() {
            // The ones used last are kept the longest.
            let _ = (File::options().write(true).open(&copy))
                .and_then(|file| file.set_modified(SystemTime::now()));
        }
    }
    open(photo)
}

/// Makes a copy if there is none, or waits for another thread that does it. Returns whether it is
/// there.
fn make(photo: &Path, copy: &Path, stop: &AtomicBool, is_urgent: bool) -> bool {
    let mut state = lock();
    loop {
        let now = state.get_or_insert_default();
        if !now.loading.contains(photo) {
            if copy.exists() {
                now.known.insert(photo.to_owned(), true);
                return true;
            }
            now.loading.insert(photo.to_owned());
            break;
        }
        if is_urgent {
            now.urgent.insert(photo.to_owned());
        }
        state = CHANGED.wait(state).unwrap_or_else(PoisonError::into_inner);
    }
    drop(state);
    let is_there = write(photo, copy, stop, is_urgent).is_some();
    change(|state| {
        state.loading.remove(photo);
        state.urgent.remove(photo);
        state.known.insert(photo.to_owned(), is_there);
    });
    CHANGED.notify_all();
    if let Some(cache) = CACHE.get()
        && is_there
    {
        prune(cache, ANY, MAX_CACHE_BYTES);
    }
    is_there
}

fn write(photo: &Path, copy: &Path, stop: &AtomicBool, is_urgent: bool) -> Option<()> {
    let _reading = is_urgent.then(Reading::new);
    let mut source = File::open(photo).ok()?;
    let size = source.metadata().ok()?.len();
    // Only half of the file must never have the name of the copy.
    let temporary = copy.with_extension("tmp");
    let mut write = || {
        let mut target = File::create(&temporary).ok()?;
        let mut block = vec![0; BLOCK];
        let mut copied = 0;
        loop {
            while !is_urgent
                && READING.load(Ordering::Acquire) > 0
                && !change(|state| state.urgent.contains(photo))
                && !stop.load(Ordering::Relaxed)
            {
                thread::sleep(Duration::from_millis(20));
            }
            if stop.load(Ordering::Relaxed) && !change(|state| state.urgent.contains(photo)) {
                return None;
            }
            let length = source.read(&mut block).ok()?;
            if length == 0 {
                break;
            }
            target.write_all(&block[..length]).ok()?;
            copied += length as u64;
        }
        (copied == size).then_some(())
    };
    let result = write().and_then(|()| fs::rename(&temporary, copy).ok());
    if result.is_none() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

struct Shared {
    stop: AtomicBool,
    /// Begins with this photo.
    first: AtomicUsize,
}

/// Copies the photos of a folder in the background, until it is dropped.
pub struct Fetcher(Arc<Shared>);

impl Fetcher {
    /// `None` if this makes no sense for the folder.
    pub fn start(ctx: &Context, photos: Arc<Vec<PathBuf>>) -> Option<Self> {
        CACHE.get()?;
        if !is_slow(photos.first()?) {
            return None;
        }
        let shared = Arc::new(Shared {
            stop: AtomicBool::new(false),
            first: AtomicUsize::new(0),
        });
        let (thread_shared, ctx) = (shared.clone(), ctx.clone());
        thread::spawn(move || fetch_all(&thread_shared, &photos, &ctx));
        Some(Self(shared))
    }

    /// Goes on with the photos around this one.
    pub fn select(&self, index: usize) {
        self.0.first.store(index, Ordering::Relaxed);
    }
}

impl Drop for Fetcher {
    fn drop(&mut self) {
        self.0.stop.store(true, Ordering::Relaxed);
    }
}

fn fetch_all(shared: &Shared, photos: &[PathBuf], ctx: &Context) {
    let mut missing = Vec::new();
    let mut bytes = 0;
    for (index, photo) in photos.iter().enumerate() {
        if shared.stop.load(Ordering::Relaxed) {
            return;
        }
        // Variants share the file.
        if *original(photo) != **photo || merged::is_merged(photo) {
            continue;
        }
        let Some(copy) = copy_of(photo) else {
            continue;
        };
        let size = fs::metadata(&copy).map(|copy| copy.len());
        change(|state| state.known.insert(photo.clone(), size.is_ok()));
        match size {
            Ok(size) => bytes += size,
            Err(_) => missing.push((index, photo, copy)),
        }
        ctx.request_repaint();
    }
    let mut failures = 0;
    while failures < MAX_FAILURES_IN_A_ROW && !shared.stop.load(Ordering::Relaxed) {
        let first = shared.first.load(Ordering::Relaxed);
        // Most people go forward.
        let distance = |index: usize| match index.checked_sub(first) {
            Some(after) => after,
            None => 3 * (first - index),
        };
        let next = (0..missing.len()).min_by_key(|i| distance(missing[*i].0));
        let Some((_, photo, copy)) = next.map(|next| missing.swap_remove(next)) else {
            return;
        };
        let is_full = CACHE.get().and_then(|cache| free_space(cache));
        if bytes > MAX_FOLDER_BYTES || is_full.is_some_and(|free| free < MIN_FREE_BYTES) {
            return;
        }
        if make(photo, &copy, &shared.stop, false) {
            failures = 0;
            bytes += fs::metadata(&copy).map_or(0, |copy| copy.len());
        } else {
            failures += 1;
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    /// All tests share it.
    pub fn use_cache() -> &'static Path {
        let name = format!("raw-power-copies-{}", std::process::id());
        set_cache(Some(std::env::temp_dir().join(name)));
        CACHE.get().unwrap()
    }

    #[test]
    fn photos_from_the_network_are_copied_once() {
        use_cache();
        let id = std::process::id();
        let root = std::env::temp_dir().join(format!("raw-power-fetch-{id}"));
        let folder = root.join("fake-nas");
        fs::create_dir_all(&folder).unwrap();
        let (photo, local) = (folder.join("a.ARW"), root.join("a.ARW"));
        for file in [&photo, &local] {
            fs::write(file, vec![1; 3 * BLOCK]).unwrap();
        }
        assert_eq!(*fetch(&local), *local, "is on this computer already");
        assert!(!is_away(&photo), "not known yet");
        assert_eq!(*open(&photo), *photo);

        // Several threads want it at once, also in the background.
        thread::scope(|scope| {
            scope.spawn(|| {
                let copy = copy_of(&photo).unwrap();
                assert!(make(&photo, &copy, &AtomicBool::new(false), false));
            });
            for _ in 0..3 {
                scope.spawn(|| assert_ne!(*fetch(&photo), *photo));
            }
        });
        let copy = open(&photo);
        assert_eq!(copy.extension(), photo.extension());
        assert_eq!(fs::read(&*copy).unwrap(), vec![1; 3 * BLOCK]);
        // A variant has the same pixels.
        assert_eq!(*open(&crate::variants::path(&photo, 1)), *copy);

        // Another photo with this name is not mixed up with it.
        fs::write(&photo, vec![2; BLOCK]).unwrap();
        assert_eq!(*open(&photo), *photo);
        let new = fetch(&photo);
        assert_eq!(fs::read(&*new).unwrap(), vec![2; BLOCK]);
        // Without it, everything is as before.
        fs::remove_file(&photo).unwrap();
        assert_eq!(*fetch(&photo), *photo);
        for file in [copy, new] {
            fs::remove_file(&*file).unwrap();
        }
        fs::remove_dir_all(root).unwrap();
    }
}
