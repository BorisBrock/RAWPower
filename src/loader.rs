//! Loads the selected photo, and those around it, on background threads.
//!
//! The JPEG preview inside a RAW file is ready in a fraction of the time, so it
//! is shown until the RAW data is decoded.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, mpsc},
    thread,
    time::{Duration, Instant},
};

use eframe::egui::Context;

use crate::{
    gpu::{GpuPhoto, Renderer},
    preview, raw,
};

/// How many photos are fully loaded (about 250 MB of GPU memory each, or
/// twice as much if denoised).
const FULL: usize = 3;
const PREVIEW_THREADS: usize = 2;
/// Switching photos faster than this shows only previews. Decoding photos that
/// are gone before they are ready would slow down everything else.
const QUICK: Duration = Duration::from_millis(200);

#[derive(Default)]
struct Queue {
    /// The most urgent ones first.
    wanted: Vec<PathBuf>,
    /// Photos being loaded, or sent to the UI and not dropped since.
    full: HashSet<PathBuf>,
    previews: HashSet<PathBuf>,
    /// No photo is decoded before this.
    pause: Option<Instant>,
    closed: bool,
}

impl Queue {
    fn wanted_full(&self) -> &[PathBuf] {
        &self.wanted[..self.wanted.len().min(FULL)]
    }

    fn remaining_pause(&self) -> Option<Duration> {
        let remaining = self.pause?.saturating_duration_since(Instant::now());
        (!remaining.is_zero()).then_some(remaining)
    }

    fn next_full(&mut self) -> Option<PathBuf> {
        if self.remaining_pause().is_some() {
            return None;
        }
        let path = self.wanted_full().iter().find(|p| !self.full.contains(*p));
        let path = path.cloned()?;
        self.full.insert(path.clone());
        Some(path)
    }

    fn next_preview(&mut self) -> Option<PathBuf> {
        let missing = |p: &&PathBuf| !self.previews.contains(*p);
        let path = self.wanted.iter().find(missing).cloned()?;
        self.previews.insert(path.clone());
        Some(path)
    }
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Waits for work; returns `None` when the app is closing.
    fn wait(&self, next: impl Fn(&mut Queue) -> Option<PathBuf>) -> Option<PathBuf> {
        let mut queue = self.lock();
        loop {
            if queue.closed {
                return None;
            }
            if let Some(path) = next(&mut queue) {
                return Some(path);
            }
            queue = match queue.remaining_pause() {
                Some(pause) => {
                    let result = self.wake.wait_timeout(queue, pause);
                    result.unwrap_or_else(|e| e.into_inner()).0
                }
                None => self.wake.wait(queue).unwrap_or_else(|e| e.into_inner()),
            };
        }
    }
}

enum Loaded {
    Full(PathBuf, Result<GpuPhoto, String>),
    Preview(PathBuf, GpuPhoto),
}

pub struct Loader {
    shared: Arc<Shared>,
    results: mpsc::Receiver<Loaded>,
    /// As last passed to the threads.
    wanted: Vec<PathBuf>,
    last_request: Option<Instant>,
    full: HashMap<PathBuf, Result<GpuPhoto, String>>,
    previews: HashMap<PathBuf, GpuPhoto>,
}

impl Loader {
    pub fn new(ctx: &Context, renderer: Renderer) -> Self {
        let shared = Arc::<Shared>::default();
        let (sender, results) = mpsc::channel();
        // Only one, as decoding uses all CPU cores.
        thread::spawn({
            let (shared, sender) = (shared.clone(), sender.clone());
            let (renderer, ctx) = (renderer.clone(), ctx.clone());
            move || load_full(&shared, &sender, &renderer, &ctx)
        });
        for _ in 0..PREVIEW_THREADS {
            let (shared, sender) = (shared.clone(), sender.clone());
            let (renderer, ctx) = (renderer.clone(), ctx.clone());
            thread::spawn(move || load_previews(&shared, &sender, &renderer, &ctx));
        }
        Self {
            shared,
            results,
            wanted: Vec::new(),
            last_request: None,
            full: HashMap::new(),
            previews: HashMap::new(),
        }
    }

    /// Sets which photos to load, the most urgent ones first, and drops others.
    pub fn request(&mut self, wanted: Vec<PathBuf>) {
        if wanted != self.wanted {
            self.wanted = wanted;
            let now = Instant::now();
            let last = self.last_request.replace(now);
            let quick = last.is_some_and(|last| now - last < QUICK);
            let mut queue = self.shared.lock();
            queue.pause = quick.then(|| now + QUICK);
            queue.wanted.clone_from(&self.wanted);
            self.full.retain(|path, _| {
                let keep = queue.wanted_full().contains(path);
                if !keep {
                    queue.full.remove(path);
                }
                keep
            });
            self.previews.retain(|path, _| {
                let keep = queue.wanted.contains(path);
                if !keep {
                    queue.previews.remove(path);
                }
                keep
            });
            self.shared.wake.notify_all();
        }
        self.receive();
    }

    fn receive(&mut self) {
        while let Ok(loaded) = self.results.try_recv() {
            let mut queue = self.shared.lock();
            match loaded {
                Loaded::Full(path, photo) => {
                    if queue.wanted_full().contains(&path) {
                        self.full.insert(path, photo);
                    } else {
                        queue.full.remove(&path);
                    }
                }
                Loaded::Preview(path, photo) => {
                    if queue.wanted.contains(&path) {
                        self.previews.insert(path, photo);
                    } else {
                        queue.previews.remove(&path);
                    }
                }
            }
        }
    }

    /// Returns the photo, its preview, or `None` while neither is loaded.
    pub fn get(&self, path: &Path) -> Option<Result<&GpuPhoto, &str>> {
        match self.full.get(path) {
            Some(photo) => Some(photo.as_ref().map_err(String::as_str)),
            None => self.previews.get(path).map(Ok),
        }
    }

    /// Loads a photo again, as its file has changed.
    pub fn forget(&mut self, path: &Path) {
        let mut queue = self.shared.lock();
        self.full.remove(path);
        self.previews.remove(path);
        queue.full.remove(path);
        queue.previews.remove(path);
        self.shared.wake.notify_all();
    }

    /// Whether loading has finished, so that `get` does not return a preview.
    pub fn is_complete(&self, path: &Path) -> bool {
        self.full.contains_key(path)
    }

    /// The photo itself, once it is loaded.
    pub fn get_full(&mut self, path: &Path) -> Option<&mut GpuPhoto> {
        self.full.get_mut(path)?.as_mut().ok()
    }

    #[cfg(test)]
    pub fn insert(&mut self, path: PathBuf, photo: GpuPhoto) {
        self.shared.lock().full.insert(path.clone());
        self.full.insert(path, Ok(photo));
    }

    /// Number of loaded photos and previews.
    #[cfg(test)]
    pub fn counts(&self) -> (usize, usize) {
        (self.full.len(), self.previews.len())
    }
}

impl Drop for Loader {
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake.notify_all();
    }
}

fn load_full(shared: &Shared, sender: &mpsc::Sender<Loaded>, renderer: &Renderer, ctx: &Context) {
    while let Some(path) = shared.wait(Queue::next_full) {
        let photo = raw::load(&path);
        {
            // The user may have moved on; then save the GPU memory.
            let mut queue = shared.lock();
            if !queue.wanted_full().contains(&path) {
                queue.full.remove(&path);
                continue;
            }
        }
        let photo = photo.and_then(|photo| renderer.upload(&photo));
        if sender.send(Loaded::Full(path, photo)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

fn load_previews(
    shared: &Shared,
    sender: &mpsc::Sender<Loaded>,
    renderer: &Renderer,
    ctx: &Context,
) {
    while let Some(path) = shared.wait(Queue::next_preview) {
        // Without a preview, the thumbnail is shown until the photo is loaded.
        let Some(large) = preview::large(&path) else {
            continue;
        };
        let photo = renderer.upload_preview(&large.image, large.size, large.curve);
        if sender.send(Loaded::Preview(path, photo)).is_err() {
            return;
        }
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urgent_photos_come_first_and_only_some_are_fully_loaded() {
        let paths = |names: &str| -> Vec<PathBuf> {
            names
                .chars()
                .map(|c| PathBuf::from(c.to_string()))
                .collect()
        };
        let mut queue = Queue {
            wanted: paths("cdbefg"),
            ..Default::default()
        };
        let drain = |queue: &mut Queue, next: fn(&mut Queue) -> Option<PathBuf>| {
            std::iter::from_fn(|| next(queue)).collect::<Vec<_>>()
        };
        assert_eq!(drain(&mut queue, Queue::next_full), paths("cdb"));
        assert_eq!(drain(&mut queue, Queue::next_preview), paths("cdbefg"));
        // After moving on, only what is new is loaded.
        queue.wanted = paths("decfgh");
        assert_eq!(drain(&mut queue, Queue::next_full), paths("e"));
        assert_eq!(drain(&mut queue, Queue::next_preview), paths("h"));
    }
}
