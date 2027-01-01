//! Replaces the spots of the current photo on a background thread, and copies dust to
//! other photos.
//!
//! The pixels are changed right where the shader reads them, so that all other edits and
//! the histogram work as always. For that, the whole photo is read back from the graphics
//! card, but only while somebody retouches it.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use eframe::egui::Context;

use crate::{
    gpu::{GpuPhoto, Light, Plane, Renderer},
    heal::{self, Canvas, Dust, Finding, Method, Pixels, Small, Spot, Spots},
    local::Surroundings,
    raw,
};

/// The surroundings are only measured once nothing has changed for a while.
const PAUSE: Duration = Duration::from_millis(150);

/// What to do with the current photo.
#[derive(Clone)]
struct Job {
    path: PathBuf,
    planes: Vec<Arc<Plane>>,
    light: Light,
    spots: Spots,
    /// Whether the user is retouching it.
    is_open: bool,
    /// Whether what finds sources is still missing there.
    needs_small: bool,
    /// Set while the user waits for dust to be found; different for each search.
    dust: Option<u64>,
    /// Set while something else needs the pixels with these spots; different each time.
    wanted: Option<(u64, Spots)>,
}

impl Job {
    fn has_same_photo(&self, other: &Self) -> bool {
        let same = |(a, b): (&Arc<Plane>, &Arc<Plane>)| Arc::ptr_eq(a, b);
        self.planes.len() == other.planes.len() && self.planes.iter().zip(&other.planes).all(same)
    }
}

/// Something that has been done for a photo.
pub enum News {
    /// Sources can be found from now on.
    Ready(Arc<Small>),
    /// Its pixels have changed.
    Changed,
    Measured(Box<Surroundings>),
    /// Spots that remove the dust, and how visible it is, the most visible first.
    Dust(Vec<(f32, Arc<Spot>)>),
    /// Those that were wanted.
    Pixels(u64, Arc<Pixels>),
    Failed(String),
}

struct Message {
    path: PathBuf,
    /// The photo may have been loaded again since.
    plane: Arc<Plane>,
    news: News,
}

#[derive(Default)]
struct State {
    /// Whatever is newest.
    job: Option<Job>,
    closed: bool,
    #[cfg(test)]
    is_busy: bool,
    #[cfg(test)]
    is_replacing: bool,
}

#[derive(Default)]
struct Shared {
    state: Mutex<State>,
    wake: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Retoucher {
    shared: Arc<Shared>,
    messages: mpsc::Receiver<Message>,
    thread: Option<JoinHandle<()>>,
    last: Option<Job>,
}

impl Retoucher {
    pub fn new(ctx: &Context, renderer: Renderer) -> Self {
        let shared = Arc::<Shared>::default();
        let (sender, messages) = mpsc::channel();
        let thread = thread::spawn({
            let (shared, ctx) = (shared.clone(), ctx.clone());
            move || {
                let mut worker = Worker {
                    renderer,
                    sender,
                    ctx,
                    current: None,
                    last_dust: 0,
                    last_wanted: 0,
                };
                worker.run(&shared);
            }
        });
        Self {
            shared,
            messages,
            thread: Some(thread),
            last: None,
        }
    }

    /// Sets how the current photo should look, once it is loaded. Call it on every frame.
    #[allow(clippy::too_many_arguments)]
    pub fn request(
        &mut self,
        path: &Path,
        photo: &GpuPhoto,
        spots: &Spots,
        is_open: bool,
        needs_small: bool,
        dust: Option<u64>,
        wanted: Option<(u64, Spots)>,
    ) {
        let job = Job {
            path: path.to_owned(),
            planes: photo.planes(),
            light: photo.light(),
            spots: spots.clone(),
            is_open,
            needs_small,
            dust,
            wanted,
        };
        let is_known = match &self.last {
            Some(last) => {
                let same_photo = last.has_same_photo(&job);
                let same = (last.is_open, last.needs_small, last.dust);
                let id = |job: &Job| job.wanted.as_ref().map(|(id, _)| *id);
                same_photo
                    && last.spots == job.spots
                    && same == (is_open, needs_small, dust)
                    && id(last) == id(&job)
            }
            // Most photos never have any.
            None => spots.is_empty() && !is_open && job.wanted.is_none(),
        };
        if !is_known {
            self.last = Some(job.clone());
            let mut state = self.shared.lock();
            state.job = Some(job);
            #[cfg(test)]
            {
                state.is_busy = true;
                state.is_replacing = true;
            }
            drop(state);
            self.shared.wake.notify_all();
        }
    }

    /// Whether everything that was requested is done, including the surroundings.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        !self.shared.lock().is_busy
    }

    /// Whether the pixels are not those that were requested yet.
    #[cfg(test)]
    pub fn is_replacing(&self) -> bool {
        self.shared.lock().is_replacing
    }

    /// What has happened since the last call. `find` returns a loaded photo.
    pub fn news<'a>(
        &self,
        find: impl FnOnce(&Path) -> Option<&'a mut GpuPhoto>,
    ) -> Option<(PathBuf, Option<&'a mut GpuPhoto>, News)> {
        let message = self.messages.try_recv().ok()?;
        let photo =
            find(&message.path).filter(|photo| Arc::ptr_eq(&photo.planes()[0], &message.plane));
        Some((message.path, photo, message.news))
    }
}

impl Drop for Retoucher {
    /// The app must not end while the graphics card is still working for it.
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The photo that is being retouched.
struct Current {
    job: Job,
    /// For each of the planes.
    canvases: Vec<Canvas>,
    /// Set while the surroundings are those of other pixels.
    is_stale: bool,
    has_small: Option<Arc<Small>>,
}

struct Worker {
    renderer: Renderer,
    sender: mpsc::Sender<Message>,
    ctx: Context,
    current: Option<Current>,
    /// The last search for dust.
    last_dust: u64,
    /// The last pixels that were wanted.
    last_wanted: u64,
}

impl Worker {
    fn run(&mut self, shared: &Shared) {
        loop {
            let is_stale = self.current.as_ref().is_some_and(|c| c.is_stale);
            let job = {
                let mut state = shared.lock();
                loop {
                    if state.closed {
                        return;
                    }
                    if let Some(job) = state.job.take() {
                        break Some(job);
                    }
                    if is_stale {
                        let result = self::wait(shared, state);
                        state = result.0;
                        if result.1 && state.job.is_none() && !state.closed {
                            break None;
                        }
                    } else {
                        #[cfg(test)]
                        {
                            state.is_busy = false;
                        }
                        state = (shared.wake.wait(state)).unwrap_or_else(PoisonError::into_inner);
                    }
                }
            };
            match job {
                Some(job) => {
                    self.work(job);
                    #[cfg(test)]
                    {
                        let mut state = shared.lock();
                        state.is_replacing = state.job.is_some();
                    }
                }
                None => self.measure(),
            }
        }
    }

    fn send(&self, job: &Job, news: News) {
        // Fails only while the app is closing.
        let _ = self.sender.send(Message {
            path: job.path.clone(),
            plane: job.planes[0].clone(),
            news,
        });
        self.ctx.request_repaint();
    }

    fn work(&mut self, job: Job) {
        let is_same = |current: &Current| current.job.has_same_photo(&job);
        if !self.current.as_ref().is_some_and(is_same) {
            self.leave();
            let is_done = |plane: &Arc<Plane>| lock(plane).is_up_to_date(&job.spots);
            if !job.is_open && job.wanted.is_none() && job.planes.iter().all(is_done) {
                return;
            }
            let load = |plane: &Arc<Plane>| {
                let pixels = self.renderer.download(plane)?;
                let history = std::mem::take(&mut *lock(plane));
                Ok(Canvas { pixels, history })
            };
            let canvases: Result<Vec<Canvas>, String> = job.planes.iter().map(load).collect();
            match canvases {
                Ok(canvases) => {
                    self.current = Some(Current {
                        job: job.clone(),
                        canvases,
                        is_stale: false,
                        has_small: None,
                    });
                }
                Err(error) => {
                    self.send(&job, News::Failed(error));
                    return;
                }
            }
        }
        let Some(mut current) = self.current.take() else {
            return;
        };
        current.job = job;
        let job = &current.job;
        let mut has_changed = false;
        for (plane, canvas) in job.planes.iter().zip(&mut current.canvases) {
            let changed = canvas.update(&job.spots);
            if !changed.is_empty() {
                (self.renderer).replace(plane, &canvas.pixels, &changed.areas());
                has_changed = true;
            }
        }
        if has_changed {
            current.is_stale = true;
            self.send(job, News::Changed);
        }
        if job.is_open {
            let small = match &current.has_small {
                Some(small) => small.clone(),
                None => {
                    let pixels = &current.canvases[0].pixels;
                    let size = [pixels.width, pixels.height];
                    let small = Arc::new(Small::new(size, |i| pixels.color(i)));
                    current.has_small.insert(small).clone()
                }
            };
            if job.needs_small {
                self.send(job, News::Ready(small.clone()));
            }
            if let Some(dust) = job.dust
                && dust != self.last_dust
            {
                self.last_dust = dust;
                let canvas = &mut current.canvases[0];
                // Also what has already been removed.
                canvas.update(&Spots::default());
                let dust = heal::find_dust([canvas.pixels.width, canvas.pixels.height], |i| {
                    canvas.pixels.color(i)
                });
                canvas.update(&job.spots);
                let spots = heal::remove_dust(&dust, &small);
                let strengths = dust.iter().map(|dust| dust.strength);
                self.send(job, News::Dust(strengths.zip(spots).collect()));
            }
        }
        if let Some((id, spots)) = &job.wanted
            && *id != self.last_wanted
        {
            self.last_wanted = *id;
            let canvas = &mut current.canvases[0];
            canvas.update(spots);
            let pixels = Arc::new(canvas.pixels.clone());
            canvas.update(&job.spots);
            self.send(job, News::Pixels(*id, pixels));
        }
        let can_leave = !job.is_open && job.spots.is_empty();
        self.current = Some(current);
        if can_leave {
            self.leave();
        }
    }

    /// Clarity and haze depend on what is around each pixel.
    fn measure(&mut self) {
        if let Some(current) = &mut self.current
            && std::mem::take(&mut current.is_stale)
        {
            let pixels = &current.canvases[0].pixels;
            let size = [pixels.width, pixels.height];
            let around = current.job.light.measure(size, |i| pixels.color(i));
            let job = current.job.clone();
            self.send(&job, News::Measured(Box::new(around)));
        }
    }

    /// Frees the memory. What is needed to go on later stays with the photo.
    fn leave(&mut self) {
        self.measure();
        if let Some(current) = self.current.take() {
            for (plane, canvas) in current.job.planes.iter().zip(current.canvases) {
                *lock(plane) = canvas.history;
            }
        }
    }
}

fn lock(plane: &Plane) -> MutexGuard<'_, heal::History> {
    (plane.history.lock()).unwrap_or_else(PoisonError::into_inner)
}

/// Also returns whether the time is up.
fn wait<'a>(shared: &Shared, state: MutexGuard<'a, State>) -> (MutexGuard<'a, State>, bool) {
    let result = shared.wake.wait_timeout(state, PAUSE);
    let (state, timeout) = result.unwrap_or_else(PoisonError::into_inner);
    (state, timeout.timed_out())
}

/// Removes the dust of one photo from others.
pub struct DustCopier {
    results: mpsc::Receiver<(PathBuf, Spots)>,
    cancelled: Arc<AtomicBool>,
    /// How many photos there are, are done, and had dust.
    pub total: usize,
    pub done: usize,
    pub changed: usize,
}

impl DustCopier {
    /// Only looks at spots that could be dust, and photos with this size on the sensor.
    pub fn start(ctx: &Context, photos: Vec<PathBuf>, spots: Spots, size: [usize; 2]) -> Self {
        let (sender, results) = mpsc::channel();
        let cancelled = Arc::new(AtomicBool::new(false));
        let total = photos.len();
        thread::spawn({
            let (ctx, cancelled) = (ctx.clone(), cancelled.clone());
            move || {
                for photo in photos {
                    if cancelled.load(Ordering::Relaxed) {
                        return;
                    }
                    let found = visible(&photo, &spots, size);
                    if sender.send((photo, found)).is_err() {
                        return;
                    }
                    ctx.request_repaint();
                }
            }
        });
        Self {
            results,
            cancelled,
            total,
            done: 0,
            changed: 0,
        }
    }

    /// The next finished photo, with new spots for it.
    pub fn result(&mut self) -> Option<(PathBuf, Spots)> {
        let result = self.results.try_recv().ok()?;
        self.done += 1;
        Some(result)
    }
}

impl Drop for DustCopier {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Whether a spot could be there because of dust.
pub fn is_dust(spot: &Spot) -> bool {
    spot.points.len() == 1 && spot.method == Method::Heal && spot.found != Some(Finding::Blemish)
}

/// Those of the spots that can be seen in this photo as well, each with a new source.
fn visible(photo: &Path, spots: &Spots, size: [usize; 2]) -> Spots {
    // Much faster than loading it, but not known for JPEGs.
    if raw::size(photo).is_some_and(|(width, height)| [width, height] != size) {
        return Spots::default();
    }
    let Ok(photo) = raw::load(photo) else {
        return Spots::default();
    };
    if [photo.width, photo.height] != size {
        return Spots::default();
    }
    let dust = heal::find_dust(size, |i| photo.pixels[i]);
    let found = |spot: &&Arc<Spot>| {
        let path = spot.path();
        let is_same = |dust: &Dust| heal::distance_to_path(dust.place, &path) < spot.radius;
        is_dust(spot) && dust.iter().any(is_same)
    };
    let found: Vec<Arc<Spot>> = spots.get().iter().filter(found).cloned().collect();
    if found.is_empty() {
        return Spots::default();
    }
    let small = Small::new(size, |i| photo.pixels[i]);
    heal::with_sources(&found, &small).into_iter().collect()
}
