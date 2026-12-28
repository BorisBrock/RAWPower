//! Loads the selected photo on a background thread.

use std::{
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use eframe::egui::Context;

use crate::{
    gpu::{GpuPhoto, Renderer},
    raw,
};

/// Recently shown photos stay in GPU memory (about 250 MB each).
const KEEP: usize = 3;

pub struct Loader {
    requests: mpsc::Sender<PathBuf>,
    results: mpsc::Receiver<(PathBuf, Result<GpuPhoto, String>)>,
    requested: Option<PathBuf>,
    /// The most recently used one is last.
    recent: Vec<(PathBuf, Result<GpuPhoto, String>)>,
}

impl Loader {
    pub fn new(ctx: &Context, renderer: Renderer) -> Self {
        let (requests, receiver) = mpsc::channel::<PathBuf>();
        let (sender, results) = mpsc::channel();
        let ctx = ctx.clone();
        thread::spawn(move || {
            while let Ok(mut path) = receiver.recv() {
                // When moving through photos quickly, skip to the latest.
                while let Ok(newer) = receiver.try_recv() {
                    path = newer;
                }
                let photo = raw::load(&path).and_then(|photo| renderer.upload(&photo));
                if sender.send((path, photo)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self {
            requests,
            results,
            requested: None,
            recent: Vec::new(),
        }
    }

    /// Returns the photo, or `None` while it is loading.
    pub fn get(&mut self, path: &Path) -> Option<&Result<GpuPhoto, String>> {
        while let Ok((path, photo)) = self.results.try_recv() {
            if self.requested.as_ref() == Some(&path) {
                self.requested = None;
            }
            self.insert(path, photo);
        }
        if let Some(index) = self.recent.iter().position(|(p, _)| p == path) {
            let entry = self.recent.remove(index);
            self.recent.push(entry);
            return self.recent.last().map(|(_, photo)| photo);
        }
        if self.requested.as_deref() != Some(path) {
            self.requested = Some(path.to_owned());
            // Fails only if the thread is gone; the photo then stays "loading".
            let _ = self.requests.send(path.to_owned());
        }
        None
    }

    pub fn insert(&mut self, path: PathBuf, photo: Result<GpuPhoto, String>) {
        self.recent.retain(|(p, _)| *p != path);
        self.recent.push((path, photo));
        if self.recent.len() > KEEP {
            drop(self.recent.remove(0));
        }
    }
}
