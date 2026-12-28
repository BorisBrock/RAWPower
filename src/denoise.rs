//! Removes noise from RAW photos with a neural network.
//!
//! The network is Okeinla, a NAFNet for sensor data, which also does the
//! interpolation. It is downloaded once the user agrees. The result is kept on
//! disk, and mixed with the original on the GPU, so the slider reacts at once.

use std::{
    fs::{self, File},
    io::{Read, Write},
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex, MutexGuard, mpsc},
    thread::{self, JoinHandle},
    time::{Duration, SystemTime},
};

use eframe::{egui::Context, wgpu};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use half::f16;
use ort::{
    environment::Environment,
    ep,
    session::{Session, builder::SessionBuilder},
    value::Tensor,
};
use rayon::prelude::*;
use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::{
    gpu::Renderer,
    raw::{self, Mosaic},
    thumbnails::{cache_name, prune},
};

/// The file of the network, in the version it was tested with.
struct Source {
    url: &'static str,
    bytes: u64,
    sha256: &'static str,
}

const MODEL: Source = Source {
    url: "https://huggingface.co/AyedaOk/okeinla/resolve/7d4480d305ac9a425832afb9c110ee0b1af0200a/onnx/model_bayer.onnx",
    bytes: 117_179_233,
    sha256: "76077c2312cae19eb87aa7f5c6879d29324f556d4ba06ed36c50c1f021cc9c7c",
};
pub const MODEL_FILE: &str = "okeinla-1.0.onnx";

/// Increase when the result changes.
const CACHE_VERSION: u32 = 1;
/// Roughly 50 photos.
const MAX_CACHE_BYTES: u64 = 4 << 30;

/// Width and height of what the network gets at once, in groups of 2 × 2 pixels.
const TILE: usize = 512;
/// How much neighbouring tiles share at least, to blend them smoothly.
const OVERLAP: usize = 96;
/// Distance of the places where the average colour is kept, in groups of 2 × 2 pixels.
const CELL: usize = 64;

/// What the tools panel shows.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Status {
    /// Nothing to do, or done.
    #[default]
    Idle,
    /// The network has not been downloaded, maybe for a reason.
    NoModel(Option<String>),
    /// From 0 to 1.
    Downloading(f32),
    Working {
        /// From 0 to 1.
        progress: f32,
        /// The graphics card cannot be used.
        slow: bool,
    },
    Failed(String),
}

enum Model {
    Missing(Option<String>),
    Downloading(f32),
    Ready,
}

struct State {
    model: Model,
    /// Changes with every download, so that a cancelled one notices it.
    download: u64,
    /// The photo to work on.
    wanted: Option<PathBuf>,
    progress: f32,
    slow: bool,
    failed: Option<(PathBuf, String)>,
    /// A photo for the export, which comes after the one on the screen.
    export: Option<Export>,
    closed: bool,
}

struct Export {
    photo: PathBuf,
    /// Gets values from 0 to 1, and returns false to stop.
    progress: Box<dyn Fn(f32) -> bool + Send>,
    result: mpsc::Sender<Result<Image, String>>,
}

struct Shared {
    state: Mutex<State>,
    wake: Condvar,
    ctx: Context,
    /// Where the network is.
    model: PathBuf,
    /// The folder with the results.
    cache: Option<PathBuf>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn is_wanted(&self, photo: &Path) -> bool {
        let state = self.lock();
        !state.closed && state.wanted.as_deref() == Some(photo)
    }

    fn set_progress(&self, progress: f32, slow: bool) {
        let mut state = self.lock();
        (state.progress, state.slow) = (progress, slow);
        drop(state);
        self.ctx.request_repaint();
    }
}

type Finished = (PathBuf, wgpu::TextureView);

pub struct Denoiser {
    shared: Arc<Shared>,
    results: mpsc::Receiver<Finished>,
    thread: Option<JoinHandle<()>>,
}

impl Denoiser {
    /// `model` is the file of the network, which may not exist yet, and `cache`
    /// the folder for the results.
    pub fn new(ctx: &Context, renderer: Renderer, model: PathBuf, cache: Option<PathBuf>) -> Self {
        let cache = cache.filter(|folder| fs::create_dir_all(folder).is_ok());
        if let Some(folder) = cache.clone() {
            thread::spawn(move || prune(&folder, "bin", MAX_CACHE_BYTES));
        }
        let complete = fs::metadata(&model).is_ok_and(|file| file.len() == MODEL.bytes);
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                model: if complete {
                    Model::Ready
                } else {
                    Model::Missing(None)
                },
                download: 0,
                wanted: None,
                progress: 0.0,
                slow: false,
                failed: None,
                export: None,
                closed: false,
            }),
            wake: Condvar::new(),
            ctx: ctx.clone(),
            model,
            cache,
        });
        let (sender, results) = mpsc::channel();
        let thread = thread::spawn({
            let shared = shared.clone();
            move || work(&shared, &sender, &renderer)
        });
        Self {
            shared,
            results,
            thread: Some(thread),
        }
    }

    /// Sets the photo to work on, and stops working on any other. Returns what
    /// has been finished; the caller must not ask for that again.
    pub fn request(&self, photo: Option<&Path>) -> Option<Finished> {
        // Results are sent under the same lock, so none is made twice.
        let mut state = self.shared.lock();
        if let Ok(finished) = self.results.try_recv() {
            // The next frame asks again if there is more to do.
            state.wanted = None;
            self.shared.ctx.request_repaint();
            return Some(finished);
        }
        let failed = state.failed.as_ref().map(|failed| failed.0.as_path());
        let photo = photo.filter(|photo| failed != Some(photo));
        if state.wanted.as_deref() != photo {
            state.wanted = photo.map(Path::to_owned);
            state.progress = 0.0;
            self.shared.wake.notify_all();
        }
        None
    }

    /// `wanted` tells whether this photo should be denoised, but is not yet.
    pub fn status(&self, photo: &Path, wanted: bool) -> Status {
        let state = self.shared.lock();
        match &state.model {
            Model::Missing(reason) => return Status::NoModel(reason.clone()),
            Model::Downloading(progress) => return Status::Downloading(*progress),
            Model::Ready => {}
        }
        match &state.failed {
            _ if !wanted => Status::Idle,
            Some((failed, error)) if failed == photo => Status::Failed(error.clone()),
            _ => Status::Working {
                progress: state.progress,
                slow: state.slow,
            },
        }
    }

    pub fn for_export(&self) -> ExportDenoiser {
        ExportDenoiser(self.shared.clone())
    }

    /// Tries a photo again that has failed.
    pub fn retry(&self) {
        self.shared.lock().failed = None;
    }

    /// Fetches the network from the internet, in the background.
    pub fn download(&self) {
        let mut state = self.shared.lock();
        if !matches!(state.model, Model::Missing(_)) {
            return;
        }
        state.model = Model::Downloading(0.0);
        state.download += 1;
        let id = state.download;
        let shared = self.shared.clone();
        // Not waited for when closing the app, as the network may be slow.
        thread::spawn(move || {
            let result = download(&MODEL, &shared.model, |progress| {
                let mut state = shared.lock();
                let active = !state.closed && state.download == id;
                if active {
                    state.model = Model::Downloading(progress);
                    drop(state);
                    shared.ctx.request_repaint();
                }
                active
            });
            let mut state = shared.lock();
            if state.download == id {
                state.model = match result {
                    Ok(()) => Model::Ready,
                    Err(error) => Model::Missing(Some(error)),
                };
                shared.wake.notify_all();
                shared.ctx.request_repaint();
            }
        });
    }

    pub fn cancel_download(&self) {
        let mut state = self.shared.lock();
        if matches!(state.model, Model::Downloading(_)) {
            state.download += 1;
            state.model = Model::Missing(None);
        }
    }
}

impl Drop for Denoiser {
    /// Waits for the current tile, as the app must not end while the graphics
    /// card is still working for it.
    fn drop(&mut self) {
        self.shared.lock().closed = true;
        self.shared.wake.notify_all();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Lets the export use the same thread and network.
#[derive(Clone)]
pub struct ExportDenoiser(Arc<Shared>);

impl ExportDenoiser {
    /// Waits for a photo without noise. `progress` gets values from 0 to 1, and
    /// returns false to stop.
    pub fn denoise(
        &self,
        photo: &Path,
        progress: impl Fn(f32) -> bool + Send + 'static,
    ) -> Result<Image, String> {
        let (result, receiver) = mpsc::channel();
        let mut state = self.0.lock();
        if state.closed {
            return Err(CANCELLED.to_owned());
        }
        if !matches!(state.model, Model::Ready) {
            return Err("Download the model for noise reduction first, in the tab “Detail”".into());
        }
        state.export = Some(Export {
            photo: photo.to_owned(),
            progress: Box::new(progress),
            result,
        });
        drop(state);
        self.0.wake.notify_all();
        // Fails only when the app is closing.
        receiver
            .recv()
            .unwrap_or_else(|_| Err(CANCELLED.to_owned()))
    }
}

const CANCELLED: &str = "Cancelled";

/// `progress` gets values from 0 to 1, and returns false to stop.
fn download(source: &Source, file: &Path, progress: impl Fn(f32) -> bool) -> Result<(), String> {
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    let result = fetch(source, &temporary, progress)
        .and_then(|()| fs::rename(&temporary, file).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|error| format!("The download failed: {error}"))
}

fn fetch(source: &Source, file: &Path, progress: impl Fn(f32) -> bool) -> Result<(), String> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    let response = ureq::get(source.url)
        .config()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::NativeTls)
                .root_certs(RootCerts::PlatformVerifier)
                .build(),
        )
        .build()
        .call()
        .map_err(|e| e.to_string())?;
    // One byte more shows that a file is too long.
    let mut body = response.into_body().into_reader().take(source.bytes + 1);
    let mut output = File::create(file).map_err(|e| e.to_string())?;
    let (mut hash, mut done) = (Sha256::new(), 0);
    let mut buffer = vec![0; 1 << 18];
    loop {
        let count = body.read(&mut buffer).map_err(|e| e.to_string())?;
        if count == 0 {
            break;
        }
        output
            .write_all(&buffer[..count])
            .map_err(|e| e.to_string())?;
        hash.update(&buffer[..count]);
        done += count as u64;
        if !progress(done as f32 / source.bytes as f32) {
            return Err("cancelled".to_owned());
        }
    }
    let sha256: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if sha256 != source.sha256 {
        return Err("the file is damaged".to_owned());
    }
    output.sync_all().map_err(|e| e.to_string())
}

fn work(shared: &Shared, sender: &mpsc::Sender<Finished>, renderer: &Renderer) {
    // Kept for all photos: whether the graphics card works does not change.
    let mut runtime = Runtime::default();
    loop {
        let job = {
            let mut state = shared.lock();
            loop {
                if state.closed {
                    // The export must not wait any longer.
                    state.export = None;
                    return;
                }
                if matches!(state.model, Model::Ready) {
                    if let Some(photo) = &state.wanted {
                        break Ok(photo.clone());
                    }
                    if let Some(export) = state.export.take() {
                        break Err(export);
                    }
                }
                state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
        };
        // Some unusual files make rawler panic; that must not end this thread.
        let mut process = |photo: &Path, progress: &dyn Fn(f32, bool) -> bool| {
            catch_unwind(AssertUnwindSafe(|| {
                process(shared, &mut runtime, photo, progress)
            }))
            .unwrap_or_else(|_| Err("This photo could not be denoised".to_owned()))
        };
        let photo = match job {
            Ok(photo) => photo,
            Err(export) => {
                let result = process(&export.photo, &|progress, _| {
                    !shared.lock().closed && (export.progress)(progress)
                });
                runtime.session = None;
                let result = result.map(|(image, file)| {
                    if let Some(file) = file {
                        store(&file, &image);
                        // An export can have many photos.
                        if let Some(cache) = &shared.cache {
                            prune(cache, "bin", MAX_CACHE_BYTES);
                        }
                    }
                    image
                });
                // Nobody listens any more while the app is closing.
                let _ = export.result.send(result);
                continue;
            }
        };
        let result = process(&photo, &|progress, slow| {
            let wanted = shared.is_wanted(&photo);
            if wanted {
                shared.set_progress(progress, slow);
            }
            wanted
        });
        // Frees the memory of the graphics card.
        runtime.session = None;
        let (pixels, file) = match result {
            Ok((image, file)) if shared.is_wanted(&photo) => {
                let view = renderer.upload_denoised(&image);
                let mut state = shared.lock();
                if sender.send((photo.clone(), view)).is_err() {
                    return;
                }
                if state.wanted.as_ref() == Some(&photo) {
                    state.wanted = None;
                }
                (image, file)
            }
            // The user has moved on, or turned it off.
            _ if !shared.is_wanted(&photo) => continue,
            Ok(_) => continue,
            Err(error) => {
                let mut state = shared.lock();
                state.failed = Some((photo, error));
                state.wanted = None;
                drop(state);
                shared.ctx.request_repaint();
                continue;
            }
        };
        shared.ctx.request_repaint();
        if let Some(file) = file {
            store(&file, &pixels);
        }
    }
}

/// Colours in linear sRGB, like in `Photo`.
#[derive(Debug, PartialEq)]
pub struct Image {
    pub width: usize,
    pub pixels: Vec<[f32; 3]>,
}

/// Also returns the file to store the result in, unless it is from there.
/// `progress` gets values from 0 to 1, and whether the graphics card cannot be
/// used. It returns false to stop.
fn process(
    shared: &Shared,
    runtime: &mut Runtime,
    photo: &Path,
    progress: &dyn Fn(f32, bool) -> bool,
) -> Result<(Image, Option<PathBuf>), String> {
    let (width, height) = raw::size(photo).ok_or("This photo could not be read")?;
    let file = shared.cache.as_ref().and_then(|cache| {
        let name = cache_name(photo, CACHE_VERSION)?;
        Some(cache.join(format!("{name}.bin")))
    });
    if let Some(file) = &file
        && let Some(image) = restore(file)
        && (image.width, image.pixels.len()) == (width, width * height)
    {
        return Ok((image, None));
    }
    let pixels = raw::denoised(photo, |mosaic| {
        denoise(mosaic, |tile, done| {
            if !progress(done, runtime.slow) {
                return Err(CANCELLED.to_owned());
            }
            runtime.run(&shared.model, tile)
        })
    })?;
    if pixels.len() != width * height {
        return Err("The photo has an unexpected size".to_owned());
    }
    Ok((Image { width, pixels }, file))
}

/// Runs the network, on the graphics card if possible.
#[derive(Default)]
struct Runtime {
    environment: Option<Environment>,
    session: Option<Session>,
    /// The graphics card does not work, so the processor is used.
    slow: bool,
}

impl Runtime {
    /// Red, two greens and blue of a tile become red, green and blue with twice
    /// the width and height.
    fn run(&mut self, model: &Path, tile: &[f32]) -> Result<Vec<f32>, String> {
        if !self.slow {
            match self.try_run(model, tile) {
                Ok(result) => return Ok(result),
                Err(error) => {
                    eprintln!("Denoising on the graphics card failed: {error}");
                    self.session = None;
                    self.slow = true;
                }
            }
        }
        self.try_run(model, tile)
            .map_err(|error| format!("The denoise model failed: {error}"))
    }

    fn try_run(&mut self, model: &Path, tile: &[f32]) -> Result<Vec<f32>, String> {
        let session = match &mut self.session {
            Some(session) => session,
            session => {
                let environment = match &mut self.environment {
                    Some(environment) => environment,
                    empty => {
                        let environment = ort::init().build().map_err(|e| e.to_string())?;
                        empty.insert(environment)
                    }
                };
                session.insert(open_session(environment, model, self.slow)?)
            }
        };
        let shape = [1, 4, TILE, TILE];
        let input = Tensor::from_array((shape, tile.to_vec())).map_err(|e| e.to_string())?;
        let output = session
            .run(ort::inputs!["input" => input])
            .map_err(|e| e.to_string())?;
        let (_, values) = output[0]
            .try_extract_tensor::<f32>()
            .map_err(|e| e.to_string())?;
        if values.len() != 12 * TILE * TILE || !values.iter().all(|v| v.is_finite()) {
            return Err("invalid result".to_owned());
        }
        Ok(values.to_vec())
    }
}

fn open_session(environment: &Environment, model: &Path, slow: bool) -> Result<Session, String> {
    let builder = Session::builder(environment).map_err(|e| e.to_string())?;
    let mut builder: SessionBuilder = if slow {
        // Leaves some cores to the UI.
        let cores = thread::available_parallelism().map_or(4, usize::from);
        builder
            .with_intra_threads(cores.saturating_sub(2).max(1))
            .map_err(|e| e.to_string())?
    } else {
        builder
            .with_execution_providers([ep::WebGPU::default().build().error_on_failure()])
            .map_err(|e| e.to_string())?
    };
    builder.commit_from_file(model).map_err(|e| e.to_string())
}

/// Returns the colours of the sensor for each pixel. `run` gets red, both greens
/// and blue of a tile, and how much is done.
fn denoise(
    mosaic: &Mosaic,
    mut run: impl FnMut(&[f32], f32) -> Result<Vec<f32>, String>,
) -> Result<Vec<[f32; 3]>, String> {
    let (width, height) = (mosaic.width / 2, mosaic.height / 2);
    let (columns, rows) = (tiles(width), tiles(height));
    let count = (columns.len() * rows.len()) as f32;
    let (x_weights, y_weights) = (weights(&columns, width), weights(&rows, height));
    let mut result = vec![[0.0; 3]; mosaic.values.len()];
    let mut done = 0.0;
    for (top, y_weights) in rows.iter().zip(&y_weights) {
        for (left, x_weights) in columns.iter().zip(&x_weights) {
            let tile = cut(mosaic, *left, *top);
            let mut clean = run(&tile, done / count)?;
            match_levels(&tile, &mut clean);
            done += 1.0;
            let channels: Vec<&[f32]> = clean.chunks_exact(4 * TILE * TILE).collect();
            let lines = result.par_chunks_exact_mut(mosaic.width).skip(2 * top);
            lines
                .zip(y_weights)
                .enumerate()
                .for_each(|(y, (line, y_weight))| {
                    let pixels = line[2 * left..].iter_mut().zip(x_weights);
                    for (x, (pixel, x_weight)) in pixels.enumerate() {
                        for (value, channel) in pixel.iter_mut().zip(&channels) {
                            *value += x_weight * y_weight * channel[y * 2 * TILE + x];
                        }
                    }
                });
        }
    }
    keep_colors(mosaic, &mut result);
    Ok(result)
}

/// Where tiles start to cover this size, evenly spaced.
fn tiles(size: usize) -> Vec<usize> {
    if size <= TILE {
        return vec![0];
    }
    let count = (size - OVERLAP).div_ceil(TILE - OVERLAP);
    (0..count)
        .map(|i| i * (size - TILE) / (count - 1))
        .collect()
}

/// For each tile, how much its pixels count. All of them add up to 1.
fn weights(starts: &[usize], size: usize) -> Vec<Vec<f32>> {
    let weight = |x: usize| {
        let from_edge = x.min(2 * TILE - 1 - x) as f32 + 0.5;
        (from_edge / (2 * OVERLAP) as f32).min(1.0)
    };
    let mut sums = vec![0.0; 2 * size];
    for start in starts {
        for (x, sum) in sums[2 * start..].iter_mut().take(2 * TILE).enumerate() {
            *sum += weight(x);
        }
    }
    let tile = |start: &usize| {
        let sums = sums[2 * start..].iter().take(2 * TILE).enumerate();
        sums.map(|(x, sum)| weight(x) / sum).collect()
    };
    starts.iter().map(tile).collect()
}

/// One channel after the other. Small photos are mirrored to fill the tile.
fn cut(mosaic: &Mosaic, left: usize, top: usize) -> Vec<f32> {
    let mirror = |i: usize, size: usize| {
        let i = i % (2 * size);
        i.min(2 * size - 1 - i)
    };
    let (width, height) = (mosaic.width / 2, mosaic.height / 2);
    let mut tile = vec![0.0; 4 * TILE * TILE];
    let rows = tile.par_chunks_exact_mut(TILE).enumerate();
    rows.for_each(|(i, row)| {
        let (channel, y) = (i / TILE, i % TILE);
        let y = 2 * mirror(top + y, height) + channel / 2;
        for (x, value) in row.iter_mut().enumerate() {
            let x = 2 * mirror(left + x, width) + channel % 2;
            // The network was trained with this range.
            *value = mosaic.values[y * mosaic.width + x].min(1.0);
        }
    });
    tile
}

/// Close to the limit, the noisy values are cut off, and so is their average.
const UNCLIPPED: f32 = 0.9;

/// The result of the network has an arbitrary scale, which can be negative.
/// This finds the one that fits best to the noisy tile, and gives each channel
/// the average it had.
fn match_levels(tile: &[f32], clean: &mut [f32]) {
    const SIZE: usize = TILE * TILE;
    let (noisy, clean_values) = (tile, &*clean);
    // The same places as in the mosaic.
    let pair = |i: usize| -> Option<[[f32; 2]; 3]> {
        let [red, green, green2, blue] = [0, 1, 2, 3].map(|channel| noisy[channel * SIZE + i]);
        if red.max(green).max(green2).max(blue) > UNCLIPPED {
            return None;
        }
        let at = 2 * (i / TILE) * 2 * TILE + 2 * (i % TILE);
        let clean = |channel: usize, x: usize, y: usize| {
            clean_values[channel * 4 * SIZE + at + y * 2 * TILE + x]
        };
        Some([
            [clean(0, 0, 0), red],
            [
                (clean(1, 1, 0) + clean(1, 0, 1)) / 2.0,
                (green + green2) / 2.0,
            ],
            [clean(2, 1, 1), blue],
        ])
    };
    let (count, sums) = (0..SIZE)
        .into_par_iter()
        .filter_map(pair)
        .fold(
            || (0.0, [[0.0; 2]; 3]),
            |(count, mut sums), pair| {
                for (sums, pair) in sums.as_flattened_mut().iter_mut().zip(pair.as_flattened()) {
                    *sums += f64::from(*pair);
                }
                (count + 1.0, sums)
            },
        )
        .reduce(
            || (0.0, [[0.0; 2]; 3]),
            |a, b| {
                let add = |i: usize| [0, 1].map(|j| a.1[i][j] + b.1[i][j]);
                (a.0 + b.0, [0, 1, 2].map(add))
            },
        );
    let averages = sums.map(|sums| sums.map(|sum| sum / f64::max(count, 1.0)));
    let (shared, own) = (0..SIZE)
        .into_par_iter()
        .filter_map(pair)
        .map(|pair| {
            let mut sums = (0.0, 0.0);
            for (pair, averages) in pair.iter().zip(&averages) {
                let clean = f64::from(pair[0]) - averages[0];
                sums.0 += clean * (f64::from(pair[1]) - averages[1]);
                sums.1 += clean * clean;
            }
            sums
        })
        .reduce(|| (0.0, 0.0), |a, b| (a.0 + b.0, a.1 + b.1));
    // Without any differences there is nothing to scale.
    let scale = if own > 0.0 { shared / own } else { 0.0 };
    let channels = clean.par_chunks_exact_mut(4 * SIZE).zip(averages);
    channels.for_each(|(channel, [clean, noisy])| {
        for value in channel {
            *value = ((f64::from(*value) - clean) * scale + noisy) as f32;
        }
    });
}

/// Noise averages out over larger areas. This gives them the colour the sensor
/// has measured, as the network is less precise there. Dark and bright parts are
/// treated separately, or there would be halos around lights.
fn keep_colors(mosaic: &Mosaic, clean: &mut [[f32; 3]]) {
    let (width, height) = (mosaic.width / 2, mosaic.height / 2);
    let (columns, rows) = (width.div_ceil(CELL) + 1, height.div_ceil(CELL) + 1);
    // Red, green and blue that are missing, and the number of pixels.
    let mut cells = vec![[[0.0_f32; 4]; LEVELS]; columns * rows];
    let sum_cell = |i: usize| {
        // Around the corners of the grid, so that each pixel is between four.
        let range = |i: usize, size: usize| {
            (i * CELL).saturating_sub(CELL / 2)..(i * CELL + CELL / 2).min(size)
        };
        let mut sums = [[0.0; 4]; LEVELS];
        for y in range(i / columns, height) {
            for x in range(i % columns, width) {
                let at = 2 * y * mosaic.width + 2 * x;
                let places = [at, at + 1, at + mosaic.width, at + mosaic.width + 1];
                let noisy = places.map(|i| mosaic.values[i]);
                if noisy.iter().any(|v| *v > UNCLIPPED) {
                    continue;
                }
                let clean = places.map(|i| clean[i]);
                let missing = [
                    noisy[0] - clean[0][0],
                    (noisy[1] + noisy[2] - clean[1][1] - clean[2][1]) / 2.0,
                    noisy[3] - clean[3][2],
                    1.0,
                ];
                let (level, share) = level(&clean[0]);
                for (level, share) in [(level, 1.0 - share), (level + 1, share)] {
                    for (sum, value) in sums[level].iter_mut().zip(missing) {
                        *sum += value * share;
                    }
                }
            }
        }
        sums
    };
    cells
        .par_iter_mut()
        .enumerate()
        .for_each(|(i, cell)| *cell = sum_cell(i));

    let lines = clean.par_chunks_exact_mut(mosaic.width).enumerate();
    lines.for_each(|(y, line)| {
        let near = |at: usize| {
            let at = (at as f32 + 0.5) / (2 * CELL) as f32;
            (at as usize, at.fract())
        };
        let (row, down) = near(y);
        for (x, pixel) in line.iter_mut().enumerate() {
            let (column, along) = near(x);
            let (level, share) = level(pixel);
            let mut sums = [0.0; 4];
            for (row, down) in [(row, 1.0 - down), (row + 1, down)] {
                for (column, along) in [(column, 1.0 - along), (column + 1, along)] {
                    let cell = &cells[row * columns + column];
                    for (level, share) in [(level, 1.0 - share), (level + 1, share)] {
                        for (sum, value) in sums.iter_mut().zip(cell[level]) {
                            *sum += value * down * along * share;
                        }
                    }
                }
            }
            // Few pixels say little, as their noise does not average out.
            let count = sums[3] + (CELL * CELL / 16) as f32;
            for (value, sum) in pixel.iter_mut().zip(sums) {
                *value += sum / count;
            }
        }
    });
}

/// Steps of brightness, each twice as bright as the one before.
const LEVELS: usize = 12;

/// The step below, and how close it is to the next one.
fn level(color: &[f32; 3]) -> (usize, f32) {
    let brightness = color.iter().sum::<f32>().max(1e-6);
    let level = (brightness.log2() + 10.0).clamp(0.0, LEVELS as f32 - 1.001);
    (level as usize, level.fract())
}

const MAGIC: [u8; 8] = *b"rawpower";
const ROWS_PER_CHUNK: usize = 64;

/// Failing to write the cache only costs time, so errors are ignored.
fn store(file: &Path, image: &Image) {
    let chunks: Vec<Vec<u8>> = image
        .pixels
        .par_chunks(image.width * ROWS_PER_CHUNK)
        .map(|pixels| compress(pixels, image.width))
        .collect();
    let mut bytes = MAGIC.to_vec();
    bytes.extend((image.width as u32).to_le_bytes());
    bytes.extend((image.pixels.len() as u32).to_le_bytes());
    for chunk in chunks {
        bytes.extend((chunk.len() as u32).to_le_bytes());
        bytes.extend(chunk);
    }
    // Renamed, so that nobody ever reads a half-written file.
    let temporary = file.with_extension(format!("{}.tmp", std::process::id()));
    if fs::write(&temporary, bytes)
        .and_then(|()| fs::rename(&temporary, file))
        .is_err()
    {
        let _ = fs::remove_file(&temporary);
    }
}

fn restore(file: &Path) -> Option<Image> {
    let bytes = fs::read(file).ok()?;
    let image = parse(&bytes)?;
    // Those used last are the last to be deleted.
    if let Ok(file) = File::options().append(true).open(file) {
        let _ = file.set_modified(SystemTime::now());
    }
    Some(image)
}

fn parse(bytes: &[u8]) -> Option<Image> {
    let number = |bytes: &mut &[u8]| {
        let (number, rest) = bytes.split_first_chunk::<4>()?;
        *bytes = rest;
        Some(u32::from_le_bytes(*number) as usize)
    };
    let mut bytes = bytes.strip_prefix(&MAGIC)?;
    let (width, count) = (number(&mut bytes)?, number(&mut bytes)?);
    if width == 0 {
        return None;
    }
    let mut chunks = Vec::new();
    while !bytes.is_empty() {
        let length = number(&mut bytes)?;
        let (chunk, rest) = bytes.split_at_checked(length)?;
        chunks.push(chunk);
        bytes = rest;
    }
    let chunks: Option<Vec<Vec<[f32; 3]>>> = chunks
        .par_iter()
        .map(|chunk| decompress(chunk, width))
        .collect();
    let pixels = chunks?.concat();
    (pixels.len() == count).then_some(Image { width, pixels })
}

/// Neighbouring pixels are similar, so only their differences are stored. Two
/// bits less than half precision are an error of 0.25 % at most.
fn compress(pixels: &[[f32; 3]], width: usize) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::fast());
    let mut bytes = vec![0; 2 * width];
    for row in pixels.chunks_exact(width) {
        for channel in 0..3 {
            let (low, high) = bytes.split_at_mut(width);
            let mut before = 0;
            for ((pixel, low), high) in row.iter().zip(low).zip(high) {
                let value = f16::from_f32(pixel[channel].max(0.0)).to_bits();
                let value = (value + 2) >> 2;
                let difference = value.wrapping_sub(before) as i16;
                before = value;
                // Small numbers, whether they are negative or not.
                let bits = (difference << 1) ^ (difference >> 15);
                [*low, *high] = bits.to_le_bytes();
            }
            // Writing to memory cannot fail.
            let _ = encoder.write_all(&bytes);
        }
    }
    encoder.finish().unwrap_or_default()
}

fn decompress(bytes: &[u8], width: usize) -> Option<Vec<[f32; 3]>> {
    let mut decoder = DeflateDecoder::new(bytes);
    let mut content = Vec::new();
    // More would not be valid.
    let limit = (6 * width * ROWS_PER_CHUNK) as u64;
    decoder
        .by_ref()
        .take(limit + 1)
        .read_to_end(&mut content)
        .ok()?;
    if content.len() as u64 > limit || content.len() % (6 * width) != 0 {
        return None;
    }
    let mut pixels = vec![[0.0; 3]; content.len() / 6];
    let rows = pixels.chunks_exact_mut(width);
    for (row, content) in rows.zip(content.chunks_exact(6 * width)) {
        for (channel, content) in content.chunks_exact(2 * width).enumerate() {
            let (low, high) = content.split_at(width);
            let mut value = 0_u16;
            for ((pixel, low), high) in row.iter_mut().zip(low).zip(high) {
                let bits = u16::from_le_bytes([*low, *high]);
                value = value.wrapping_add((bits >> 1) ^ (bits & 1).wrapping_neg());
                pixel[channel] = f16::from_bits(value << 2).to_f32();
            }
        }
    }
    Some(pixels)
}

#[cfg(test)]
mod tests {
    use std::{cell::Cell, net::TcpListener, time::Instant};

    use super::*;

    #[test]
    fn tiles_cover_everything_evenly() {
        for size in [1, 100, TILE, TILE + 1, 700, 2012, 3012] {
            let starts = tiles(size);
            let mut sums = vec![0.0; 2 * size];
            for (start, weights) in starts.iter().zip(weights(&starts, size)) {
                assert!(size <= TILE || start + TILE <= size);
                for (sum, weight) in sums[2 * start..].iter_mut().zip(weights) {
                    *sum += weight;
                }
            }
            assert!(sums.iter().all(|sum| (sum - 1.0).abs() < 1e-5), "{size}");
            let close = |pair: &[usize]| pair[0] + TILE >= pair[1] + OVERLAP;
            assert!(starts.windows(2).all(close), "{size}");
        }
    }

    /// Brighter towards the right, with a different colour for each channel.
    fn color(x: usize) -> [f32; 3] {
        [0.1, 0.3, 0.2].map(|level| level + x as f32 * 1e-4)
    }

    #[test]
    fn levels_of_the_photo_are_kept() {
        for (width, height) in [(1500, 1100), (300, 80)] {
            let value = |i: usize| {
                let (x, y) = (i % width, i / width);
                color(x)[x % 2 + y % 2]
            };
            let mosaic = Mosaic::new(width, height, (0..width * height).map(value).collect());
            let count = Cell::new(0);
            // Knows the right colours, but uses a scale of its own for each tile.
            let clean = denoise(&mosaic, |tile, progress| {
                assert!((0.0..1.0).contains(&progress));
                count.set(count.get() + 1);
                let scale = -500.0 * count.get() as f32;
                let mut result = Vec::new();
                for channel in [0, 1, 3] {
                    let tile = &tile[channel * TILE * TILE..][..TILE * TILE];
                    let shift = [0.0, 1e-4, 0.0, 1e-4][channel];
                    result.extend((0..4 * TILE * TILE).map(|i| {
                        let (x, y) = (i % (2 * TILE), i / (2 * TILE));
                        let value = tile[y / 2 * TILE + x / 2] - shift;
                        value * scale + 3.0
                    }));
                }
                Ok(result)
            })
            .unwrap();
            assert_eq!(count.get(), if width > 1024 { 4 } else { 1 });
            for (i, pixel) in clean.iter().enumerate() {
                let expected = color(i % width / 2 * 2);
                for (value, expected) in pixel.iter().zip(expected) {
                    assert!((value - expected).abs() < 3e-3, "{i}: {pixel:?}");
                }
            }
        }
    }

    #[test]
    fn black_photos_and_errors_are_no_problem() {
        let mosaic = Mosaic::new(200, 100, vec![0.0; 20_000]);
        let flat = |_: &[f32], _: f32| Ok(vec![7.0; 12 * TILE * TILE]);
        let clean = denoise(&mosaic, flat).unwrap();
        assert!(clean.iter().all(|pixel| *pixel == [0.0; 3]));
        assert!(denoise(&mosaic, |_, _| Err("no".to_owned())).is_err());
    }

    fn folder(name: &str) -> PathBuf {
        let id = std::process::id();
        let folder = std::env::temp_dir().join(format!("raw-power-denoise-{name}-{id}"));
        fs::create_dir_all(&folder).unwrap();
        folder
    }

    #[test]
    fn stored_photos_are_restored() {
        let folder = folder("store");
        let file = folder.join("a.bin");
        let value = |i: usize| (i as f32 * 0.7).sin().abs() * 0.5_f32.powi(i as i32 % 14);
        let image = Image {
            width: 70,
            pixels: (0..70 * 150)
                .map(|i| [value(i), value(i + 1), if i % 9 == 0 { 0.0 } else { 1.0 }])
                .collect(),
        };
        store(&file, &image);
        let restored = restore(&file).unwrap();
        assert_eq!(restored.width, 70);
        assert_eq!(restored.pixels.len(), image.pixels.len());
        for (a, b) in restored.pixels.iter().zip(&image.pixels) {
            for (a, b) in a.iter().zip(b) {
                assert!((a - b).abs() <= b * 0.0025 + 1e-6, "{a} {b}");
            }
        }
        let bytes = fs::read(&file).unwrap();
        for length in [0, 5, 14, 300, bytes.len() - 1] {
            assert!(parse(&bytes[..length]).is_none(), "{length}");
        }
        assert_eq!(fs::read_dir(&folder).unwrap().count(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Answers a single request.
    fn serve(content: &'static [u8]) -> &'static str {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let _ = stream.read(&mut [0; 4096]);
            let length = content.len();
            let header = format!("HTTP/1.1 200 OK\r\nContent-Length: {length}\r\n\r\n");
            let _ = stream.write_all(header.as_bytes());
            let _ = stream.write_all(content);
        });
        format!("http://{address}/model").leak()
    }

    #[test]
    fn only_the_right_file_is_downloaded() {
        let folder = folder("download");
        let file = folder.join("models/a.onnx");
        let source = |content| Source {
            url: serve(content),
            bytes: 5,
            sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
        };
        for content in [b"jello".as_slice(), b"hell", b"hello!"] {
            assert!(download(&source(content), &file, |_| true).is_err());
        }
        assert!(download(&source(b"hello"), &file, |_| false).is_err());
        assert_eq!(fs::read_dir(folder.join("models")).unwrap().count(), 0);
        download(&source(b"hello"), &file, |_| true).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"hello");
        fs::remove_dir_all(&folder).unwrap();
    }

    /// Needs the internet: `cargo test the_model_is_available -- --ignored`
    #[test]
    #[ignore]
    fn the_model_is_available() {
        let folder = folder("model");
        download(&MODEL, &folder.join(MODEL_FILE), |_| true).unwrap();
        fs::remove_dir_all(&folder).unwrap();
    }

    /// How much brighter areas became, for red, green and blue. They are not
    /// aligned with those in `keep_colors`.
    fn compare_colors(mosaic: &Mosaic, clean: &[[f32; 3]], shifts: &mut [Vec<f32>; 3]) {
        const SIZE: usize = 100;
        for top in (0..mosaic.height - SIZE).step_by(SIZE) {
            for left in (0..mosaic.width - SIZE).step_by(SIZE) {
                let mut sums = [[0.0; 2]; 3];
                let mut highest = 0.0_f32;
                for (y, x) in (0..SIZE * SIZE).map(|i| (top + i / SIZE, left + i % SIZE)) {
                    let i = y * mosaic.width + x;
                    let color = x % 2 + y % 2;
                    sums[color][0] += mosaic.values[i];
                    sums[color][1] += clean[i][color];
                    highest = highest.max(mosaic.values[i]);
                }
                for (shifts, [before, after]) in shifts.iter_mut().zip(sums) {
                    // Those that are almost black have no reliable colour.
                    if highest < UNCLIPPED && before / (SIZE * SIZE) as f32 > 0.002 {
                        shifts.push(after / before - 1.0);
                    }
                }
            }
        }
    }

    /// Writes target/denoise-*.png with the original, the result, and both in
    /// detail. Optionally with `CROP=x,y`, and `CPU=1` for the slow way.
    /// `RAW_FILE=photo.arw MODEL=okeinla.onnx cargo test --release
    /// real_photo_is_denoised -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn real_photo_is_denoised() {
        let (Some(photo), Some(model)) = (std::env::var_os("RAW_FILE"), std::env::var_os("MODEL"))
        else {
            println!("RAW_FILE or MODEL not set, skipped");
            return;
        };
        let (photo, model) = (PathBuf::from(photo), PathBuf::from(model));
        let original = raw::load(&photo).unwrap();
        let width = original.width;
        let mut runtime = Runtime {
            slow: std::env::var_os("CPU").is_some(),
            ..Default::default()
        };
        let slow = runtime.slow;
        let start = Instant::now();
        let mut tiles = 0;
        let mut shifts = [const { Vec::new() }; 3];
        let pixels = raw::denoised(&photo, |mosaic| {
            let clean = denoise(mosaic, |tile, _| {
                tiles += 1;
                runtime.run(&model, tile)
            })?;
            println!("{tiles} tiles in {:?}", start.elapsed());
            compare_colors(mosaic, &clean, &mut shifts);
            Ok(clean)
        })
        .unwrap();
        println!("{:?} with developing", start.elapsed());
        assert_eq!(runtime.slow, slow, "the graphics card failed");
        assert_eq!(pixels.len(), original.pixels.len());
        for shifts in &mut shifts {
            shifts.sort_by(f32::total_cmp);
            let at = |part: f32| 100.0 * shifts[(shifts.len() as f32 * part) as usize];
            println!(
                "{} areas are brighter by {:.2} % (median), {:.2} % to {:.2} % (90 %)",
                shifts.len(),
                at(0.5),
                at(0.05),
                at(0.95)
            );
        }

        let start = Instant::now();
        let clean = Image { width, pixels };
        let file = folder("real").join("a.bin");
        store(&file, &clean);
        let (stored, bytes) = (start.elapsed(), fs::metadata(&file).unwrap().len());
        let start = Instant::now();
        assert!(restore(&file).is_some());
        println!(
            "{} MB stored in {stored:?}, restored in {:?}",
            bytes >> 20,
            start.elapsed()
        );
        fs::remove_dir_all(file.parent().unwrap()).unwrap();

        let crop = std::env::var("CROP").unwrap_or("3000,2000".to_owned());
        let (left, top) = crop.split_once(',').unwrap();
        let (left, top): (usize, usize) = (left.parse().unwrap(), top.parse().unwrap());
        let mut sorted: Vec<f32> = clean.pixels.iter().step_by(97).map(|p| p[1]).collect();
        sorted.sort_by(f32::total_cmp);
        let gain = (0.02 / sorted[sorted.len() / 2]).max(1.0);
        let color = |pixel: &[f32; 3]| {
            image::Rgb(pixel.map(|v| {
                let v = v * gain;
                ((v * 1.3 / (v + 0.3)).powf(1.0 / 2.2) * 255.0) as u8
            }))
        };
        for (name, pixels) in [("original", &original.pixels), ("result", &clean.pixels)] {
            let whole =
                image::RgbImage::from_fn(width as u32 / 4, original.height as u32 / 4, |x, y| {
                    color(&pixels[y as usize * 4 * width + x as usize * 4])
                });
            whole.save(format!("target/denoise-{name}.png")).unwrap();
            let detail = image::RgbImage::from_fn(1000, 1000, |x, y| {
                color(&pixels[(top + y as usize) * width + left + x as usize])
            });
            detail
                .save(format!("target/denoise-{name}-detail.png"))
                .unwrap();
        }

        for shifts in shifts {
            let at = |part: f32| shifts[(shifts.len() as f32 * part) as usize];
            assert!(at(0.5).abs() < 0.01 && at(0.05) > -0.1 && at(0.95) < 0.1);
        }
    }
}
