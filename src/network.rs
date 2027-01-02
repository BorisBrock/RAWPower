//! Fetches neural networks from the internet, and runs them on the graphics card.

use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::Duration,
};

use eframe::egui::Context;
use ort::{
    environment::Environment,
    ep::{self, ArbitrarilyConfigurableExecutionProvider, webgpu::BufferCacheMode},
    session::{Session, builder::SessionBuilder},
};
use sha2::{Digest, Sha256};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

/// Our copies of all networks, as others may delete theirs.
const COPIES: &str = "https://huggingface.co/Bernd3001/raw-power-models/resolve/a8232a85995997116910c89d26eefa6258115afc";

/// A file of a network, in the version it was tested with.
#[derive(Clone, Copy)]
pub struct Source {
    /// Where it is in `COPIES`.
    pub name: &'static str,
    /// Where it comes from. Used if our copy cannot be downloaded.
    pub url: &'static str,
    pub bytes: u64,
    pub sha256: &'static str,
}

/// Whether a network can be used.
#[derive(Clone, Debug, PartialEq)]
pub enum Model {
    /// Not downloaded, maybe for a reason.
    Missing(Option<String>),
    /// From 0 to 1.
    Downloading(f32),
    Ready,
}

/// A network on the disk, or on its way there. Copies are the same one.
#[derive(Clone)]
pub struct Download {
    files: Arc<[(Source, PathBuf)]>,
    state: Arc<Mutex<State>>,
}

struct State {
    model: Model,
    /// Changes with every download, so that a cancelled one notices it.
    id: u64,
}

impl Download {
    /// All files of a network, and where they belong.
    pub fn new(files: Vec<(Source, PathBuf)>) -> Self {
        let model = match files.iter().all(|(source, file)| exists(source, file)) {
            true => Model::Ready,
            false => Model::Missing(None),
        };
        Self {
            files: files.into(),
            state: Arc::new(Mutex::new(State { model, id: 0 })),
        }
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn model(&self) -> Model {
        self.lock().model.clone()
    }

    pub fn is_ready(&self) -> bool {
        self.lock().model == Model::Ready
    }

    /// Looks at the disk again, as another download may have fetched the same files.
    pub fn refresh(&self) {
        let mut state = self.lock();
        let is_there = || self.files.iter().all(|(source, file)| exists(source, file));
        if matches!(state.model, Model::Missing(_)) && is_there() {
            state.model = Model::Ready;
        }
    }

    /// Fetches what is missing, in the background. `ready` is called once all is there.
    pub fn start(&self, ctx: &Context, ready: impl FnOnce() + Send + 'static) {
        let mut state = self.lock();
        if !matches!(state.model, Model::Missing(_)) {
            return;
        }
        state.model = Model::Downloading(0.0);
        state.id += 1;
        let id = state.id;
        let (download, ctx) = (self.clone(), ctx.clone());
        // Not waited for when closing the app, as the network may be slow.
        thread::spawn(move || {
            let result = fetch_all(&download.files, |progress| {
                let mut state = download.lock();
                let active = state.id == id;
                if active {
                    state.model = Model::Downloading(progress);
                    drop(state);
                    ctx.request_repaint();
                }
                active
            });
            let mut state = download.lock();
            if state.id != id {
                return;
            }
            let is_ready = result.is_ok();
            state.model = match result {
                Ok(()) => Model::Ready,
                Err(error) => Model::Missing(Some(error)),
            };
            drop(state);
            if is_ready {
                ready();
            }
            ctx.request_repaint();
        });
    }

    pub fn cancel(&self) {
        let mut state = self.lock();
        if matches!(state.model, Model::Downloading(_)) {
            state.id += 1;
            state.model = Model::Missing(None);
        }
    }
}

fn exists(source: &Source, file: &Path) -> bool {
    fs::metadata(file).is_ok_and(|file| file.len() == source.bytes)
}

/// `progress` gets values from 0 to 1, and returns false to stop.
fn fetch_all(files: &[(Source, PathBuf)], progress: impl Fn(f32) -> bool) -> Result<(), String> {
    let missing = || files.iter().filter(|(source, file)| !exists(source, file));
    // As some may be there from the last attempt.
    let missing: Vec<_> = missing().collect();
    let all: u64 = missing.iter().map(|(source, _)| source.bytes).sum();
    let mut done = 0;
    for (source, file) in missing {
        download(source, file, |part| {
            progress((done as f32 + part * source.bytes as f32) / all as f32)
        })?;
        done += source.bytes;
    }
    Ok(())
}

/// `progress` gets values from 0 to 1, and returns false to stop.
pub fn download(
    source: &Source,
    file: &Path,
    progress: impl Fn(f32) -> bool,
) -> Result<(), String> {
    let copy = format!("{COPIES}/{}", source.name);
    download_from(&[&copy, source.url], source, file, progress)
}

/// Tries one address after the other.
fn download_from(
    urls: &[&str],
    source: &Source,
    file: &Path,
    progress: impl Fn(f32) -> bool,
) -> Result<(), String> {
    // Two downloads may need the same file.
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let id = NEXT.fetch_add(1, Ordering::Relaxed);
    let temporary = file.with_extension(format!("{}-{id}.tmp", std::process::id()));
    let mut result = Err(String::new());
    for url in urls {
        result = fetch(url, source, &temporary, &progress);
        match &result {
            Err(error) if error != CANCELLED => eprintln!("Could not download {url}: {error}"),
            _ => break,
        }
    }
    let result = result.and_then(|()| fs::rename(&temporary, file).map_err(|e| e.to_string()));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result.map_err(|error| format!("The download failed: {error}"))
}

/// Encrypted connections, with the certificates that the system trusts.
pub fn tls() -> TlsConfig {
    TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build()
}

const CANCELLED: &str = "cancelled";

fn fetch(
    url: &str,
    source: &Source,
    file: &Path,
    progress: impl Fn(f32) -> bool,
) -> Result<(), String> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    }
    let response = ureq::get(url)
        .config()
        .timeout_connect(Some(Duration::from_secs(20)))
        .timeout_per_read(Some(Duration::from_secs(30)))
        .tls_config(tls())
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
            return Err(CANCELLED.to_owned());
        }
    }
    let sha256: String = hash.finalize().iter().map(|b| format!("{b:02x}")).collect();
    if sha256 != source.sha256 {
        return Err("the file is damaged".to_owned());
    }
    output.sync_all().map_err(|e| e.to_string())
}

/// Whether the processor can run networks. Without this check, the app might crash, as ONNX Runtime
/// may use these instructions without asking.
pub fn check_processor() -> Result<(), String> {
    #[cfg(target_arch = "x86_64")]
    if !(is_x86_feature_detected!("avx2")
        && is_x86_feature_detected!("bmi2")
        && is_x86_feature_detected!("fma"))
    {
        return Err("AI features need a newer processor, with AVX2".to_owned());
    }
    Ok(())
}

/// Loads ONNX Runtime, which `build.rs` puts next to the app. It is not linked, as its code would then
/// run when the app starts, and crash on processors that `check_processor` rejects.
pub fn load() -> Result<Environment, String> {
    let name = match std::env::consts::OS {
        "windows" => "onnxruntime.dll",
        "macos" => "libonnxruntime.1.dylib",
        _ => "libonnxruntime.so.1",
    };
    let app = std::env::current_exe().map_err(|e| e.to_string())?;
    // The full path, as the system may have another version. Tests are one folder deeper.
    let folder = app.ancestors().nth(if cfg!(test) { 2 } else { 1 });
    let file = folder.unwrap_or(Path::new("")).join(name);
    let builder = ort::init_from(file).map_err(|e| e.to_string())?;
    builder.build().map_err(|e| e.to_string())
}

/// What all networks share. Copies are the same one.
#[derive(Clone, Default)]
pub struct Engine {
    /// There can only be one for the whole app, which starts with the first network.
    environment: Arc<Mutex<Option<Environment>>>,
    /// Only one network works at a time, to save memory of the graphics card.
    turn: Arc<Mutex<()>>,
}

impl Engine {
    fn open(&self, model: &Path, slow: bool) -> Result<Session, String> {
        let mut environment = (self.environment.lock()).unwrap_or_else(PoisonError::into_inner);
        let environment = match &mut *environment {
            Some(environment) => environment,
            empty => empty.insert(load()?),
        };
        open_session(environment, model, slow)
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
        // Small portions let the graphics card draw the windows in between. Memory that is not
        // needed any more is freed at once, as the graphics card may run out of it, and then the
        // app crashes. Networks share what is set here, so it has to be the same for all.
        let graphics_card = ep::WebGPU::default()
            .with_storage_buffer_cache_mode(BufferCacheMode::Disabled)
            .with_arbitrary_config("maxNumPendingDispatches", 1);
        builder
            .with_execution_providers([graphics_card.build().error_on_failure()])
            .map_err(|e| e.to_string())?
    };
    builder.commit_from_file(model).map_err(|e| e.to_string())
}

/// Runs a network, on the graphics card if possible.
pub struct Runner {
    engine: Engine,
    session: Option<Session>,
    /// The graphics card does not work, so the processor is used.
    pub slow: bool,
}

impl Runner {
    pub fn new(engine: Engine, slow: bool) -> Self {
        Self {
            engine,
            session: None,
            slow,
        }
    }

    #[cfg(test)]
    pub fn engine(&self) -> Engine {
        self.engine.clone()
    }

    /// `run` may be called again if it fails, which is then on the processor.
    pub fn run<T>(
        &mut self,
        model: &Path,
        run: impl Fn(&mut Session) -> Result<T, String>,
    ) -> Result<T, String> {
        check_processor()?;
        if !self.slow {
            match self.try_run(model, &run) {
                Ok(result) => return Ok(result),
                Err(error) => {
                    eprintln!("The graphics card could not run the network: {error}");
                    self.session = None;
                    self.slow = true;
                }
            }
        }
        self.try_run(model, &run)
    }

    fn try_run<T>(
        &mut self,
        model: &Path,
        run: impl Fn(&mut Session) -> Result<T, String>,
    ) -> Result<T, String> {
        let _turn = (self.engine.turn.lock()).unwrap_or_else(PoisonError::into_inner);
        let session = match &mut self.session {
            Some(session) => session,
            session => session.insert(self.engine.open(model, self.slow)?),
        };
        run(session)
    }

    /// Frees the memory, until the next call of `run`.
    pub fn close(&mut self) {
        self.session = None;
    }
}

#[cfg(test)]
mod tests {
    use std::net::TcpListener;

    use super::*;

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
        let folder =
            std::env::temp_dir().join(format!("raw-power-download-{}", std::process::id()));
        let file = folder.join("models/a.onnx");
        let source = Source {
            name: "",
            url: "",
            bytes: 5,
            sha256: "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824",
        };
        let download = |contents: &[&'static [u8]], go_on: bool| {
            let urls: Vec<_> = contents.iter().map(|content| serve(content)).collect();
            download_from(&urls, &source, &file, |_| go_on)
        };
        for content in [b"jello".as_slice(), b"hell", b"hello!"] {
            assert!(download(&[content], true).is_err());
        }
        assert!(download(&[b"hello", b"hello"], false).is_err());
        assert_eq!(fs::read_dir(folder.join("models")).unwrap().count(), 0);
        // The second address helps if the first one has something else.
        for contents in [[b"hello".as_slice(), b"jello"], [b"jello", b"hello"]] {
            download(&contents, true).unwrap();
            assert_eq!(fs::read(&file).unwrap(), b"hello");
            fs::remove_file(&file).unwrap();
        }
        fs::remove_dir_all(&folder).unwrap();
    }
}
