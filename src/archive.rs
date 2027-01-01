//! Moves whole folders to the archive and back.
//!
//! These can be the only copies of the photos. So all files are copied to a hidden folder next to
//! the target first, read again and compared. Only when all of them are there does this folder get
//! its name, and only then is the old one removed. If anything goes wrong before that, the old
//! folder is as it was. The dialog is in `archive_dialog`.

use std::{
    collections::{HashMap, HashSet},
    ffi::OsString,
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant, SystemTime},
};

use chrono::{DateTime, Datelike, Local};
use eframe::egui::Context;
use sha2::{Digest, Sha256};

use crate::{
    file_name,
    import::free_space,
    info, jpeg,
    library::is_raw,
    merged, share,
    sidecar::{load_mark, move_to_trash, objects_file, sidecar, sync},
    thumbnails, variants,
};

/// Where a folder goes in the archive, with the names for the user.
pub const PATTERNS: [(&str, &str); 4] = [
    ("Name", "{name}"),
    ("Year - Name", "{year} - {name}"),
    ("Year / Name", "{year}/{name}"),
    ("Year / Year - Name", "{year}/{year} - {name}"),
];
pub const DEFAULT_PATTERN: &str = PATTERNS[1].1;

const BLOCK: usize = 1 << 20;
/// Of the folder that has the files until all are there.
const STAGING: &str = ".raw-power-moving-";
/// Protects from folders that contain themselves.
const MAX_DEPTH: usize = 32;
/// Somebody else keeps changing the files if this is not enough.
const MAX_ROUNDS: usize = 20;

/// When a photo was taken.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Date {
    pub year: u32,
    pub month: u32,
    pub day: u32,
}

impl Date {
    /// From "2026:05:12 10:30:00".
    fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split([':', '-', ' ', 'T']);
        let mut next = || parts.next()?.parse::<u32>().ok();
        let (year, month, day) = (next()?, next()?, next()?);
        let is_date = (1900..2100).contains(&year) && (1..=12).contains(&month) && day <= 31;
        (is_date && day > 0).then_some(Self { year, month, day })
    }
}

/// The year that a name starts with, if it does.
fn year_of(name: &str) -> Option<&str> {
    let year = name.get(..4)?;
    let is_year =
        year.bytes().all(|byte| byte.is_ascii_digit()) && ["19", "20"].contains(&&year[..2]);
    let goes_on = name[4..].starts_with(|c: char| c.is_ascii_digit());
    (is_year && !goes_on).then_some(year)
}

fn is_name(name: &str) -> bool {
    let is_bad = |c: char| c.is_control() || r#"/\:*?"<>|{}"#.contains(c);
    // Windows cannot open names that end like this.
    !name.is_empty()
        && !name.starts_with('.')
        && !name.ends_with(['.', ' '])
        && !name.contains(is_bad)
}

/// Where a folder goes inside of the archive. A year is not added to a name that has one.
pub fn place(pattern: &str, name: &str, date: Date) -> Result<PathBuf, &'static str> {
    let name = name.trim();
    if !is_name(name) {
        return Err("This cannot be the name of a folder");
    }
    if !pattern.contains("{name}") {
        return Err("The pattern needs {name}");
    }
    let own_year = year_of(name);
    let year = own_year.map_or(format!("{:04}", date.year), str::to_owned);
    let mut path = PathBuf::new();
    for part in pattern.split('/').map(str::trim) {
        let part = match own_year {
            Some(_)
                if part.contains("{name}")
                    && (part.contains("{year}") || part.contains("{date}")) =>
            {
                name.to_owned()
            }
            // The name last, as it could contain anything.
            _ => part
                .replace("{year}", &year)
                .replace("{month}", &format!("{:02}", date.month))
                .replace(
                    "{date}",
                    &format!("{:04}-{:02}-{:02}", date.year, date.month, date.day),
                )
                .replace("{name}", name),
        };
        if !is_name(&part) {
            return Err("This pattern does not make names for folders");
        }
        path.push(part);
    }
    Ok(path)
}

/// What the dialog shows about a folder.
#[derive(Clone, Debug, PartialEq)]
pub struct Contents {
    pub photos: usize,
    pub bytes: u64,
    /// Of the first photo.
    pub date: Option<Date>,
    /// How many photos can be left out, and the size of their files.
    pub rejected: usize,
    pub rejected_bytes: u64,
}

/// Looks at everything in a folder. Can take long.
pub fn measure(folder: &Path) -> Result<Contents, String> {
    share::connect(folder)?;
    let files = scan(folder)?.files;
    let is_photo = |path: &Path| is_raw(path) || jpeg::is_jpeg(path);
    let mut photos: Vec<_> = files
        .iter()
        .filter(|(inside, _)| is_photo(inside))
        .collect();
    photos.sort_by_key(|(inside, _)| *inside);
    let date = photos.first().and_then(|(inside, state)| {
        let exif = info::metadata(&folder.join(inside)).map(|metadata| metadata.exif);
        let taken = exif.and_then(|exif| exif.date_time_original.or(exif.create_date));
        taken.and_then(|text| Date::parse(&text)).or_else(|| {
            let day = DateTime::<Local>::from(state.modified?).date_naive();
            Some(Date {
                year: day.year().try_into().ok()?,
                month: day.month(),
                day: day.day(),
            })
        })
    });
    let rejected = rejected(folder, &files);
    Ok(Contents {
        photos: photos.len(),
        bytes: files.values().map(|state| state.size).sum(),
        date,
        rejected: rejected.photos,
        rejected_bytes: (rejected.files.iter())
            .filter_map(|inside| files.get(inside))
            .map(|state| state.size)
            .sum(),
    })
}

/// What stays behind if rejected photos do not move along.
#[derive(Default)]
struct Rejected {
    photos: usize,
    /// Also those with the edits, and the JPEG copies of cameras, which would show up otherwise.
    files: HashSet<PathBuf>,
}

/// Looks for rejected photos that nothing else in the folder needs. Paths are inside of `folder`.
fn rejected(folder: &Path, files: &HashMap<PathBuf, State>) -> Rejected {
    let mut photos: Vec<PathBuf> = (files.keys())
        .filter(|inside| is_photo(inside))
        .cloned()
        .collect();
    photos.extend(files.keys().filter_map(|file| variants::from_sidecar(file)));
    let is_rejected = |photo: &PathBuf| {
        files.contains_key(&sidecar(photo)) && load_mark(&folder.join(photo)).rejected
    };
    let mut gone: HashSet<PathBuf> = photos.iter().filter(|p| is_rejected(p)).cloned().collect();
    let staying: Vec<_> = (photos.iter())
        .filter(|photo| !gone.contains(*photo))
        .collect();
    for photo in staying {
        gone.remove(variants::original(photo).as_ref());
    }
    // A merged photo that stays for another one needs its own photos as well.
    let all: Vec<PathBuf> = photos.iter().map(|photo| folder.join(photo)).collect();
    while !gone.is_empty() {
        let removed = gone.iter().map(|photo| folder.join(photo)).collect();
        let needed = merged::still_needed(&all, &removed);
        if needed.is_empty() {
            break;
        }
        gone.retain(|photo| !needed.contains(&folder.join(photo)));
    }
    let stem = |photo: &PathBuf| photo.with_extension("");
    let raws = || (files.keys()).filter(|file| is_raw(file));
    let gone_raws: HashSet<_> = raws().filter(|raw| gone.contains(*raw)).map(stem).collect();
    let other_raws: HashSet<_> = raws()
        .filter(|raw| !gone.contains(*raw))
        .map(stem)
        .collect();
    let copies = files.keys().filter(|file| {
        let stem = stem(file);
        jpeg::is_jpeg(file) && gone_raws.contains(&stem) && !other_raws.contains(&stem)
    });
    let own = (gone.iter()).flat_map(|photo| [photo.clone(), sidecar(photo), objects_file(photo)]);
    Rejected {
        photos: gone.len(),
        files: own
            .filter(|file| files.contains_key(file))
            .chain(copies.cloned())
            .collect(),
    }
}

/// What is known about the place for a folder.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Space {
    /// In bytes, if known.
    pub free: Option<u64>,
    /// Whether nothing has to be copied, as it is on the same disk.
    pub is_same_disk: bool,
}

/// Whether a folder can go to a place. Can take long.
pub fn check(job: &Job) -> Result<Space, String> {
    share::connect(&job.root)?;
    if !job.root.is_dir() {
        return Err(format!("{} is not connected", share::display(&job.root)));
    }
    if exists(&job.to) {
        return Err("There is already a folder with this name".to_owned());
    }
    overlap(job)?;
    Ok(Space {
        free: free_space(&job.root),
        is_same_disk: is_same_disk(job),
    })
}

fn overlap(job: &Job) -> Result<(), String> {
    let real = |path: &Path| -> Option<PathBuf> {
        // The target is not there yet.
        let there = path.ancestors().find(|path| path.exists())?;
        Some(
            fs::canonicalize(there)
                .ok()?
                .join(path.strip_prefix(there).ok()?),
        )
    };
    match (real(&job.from), real(&job.to)) {
        (Some(from), Some(to)) if from.starts_with(&to) || to.starts_with(&from) => {
            Err("A folder cannot be moved into itself".to_owned())
        }
        _ => Ok(()),
    }
}

/// Also for broken links, and if there was an error, to be safe.
fn exists(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

/// Tells whether a file has changed.
#[derive(Clone, Copy, Debug, PartialEq)]
struct State {
    size: u64,
    modified: Option<SystemTime>,
}

impl State {
    fn of(file: &Path) -> io::Result<Self> {
        let metadata = fs::symlink_metadata(file)?;
        Ok(Self {
            size: metadata.len(),
            modified: metadata.modified().ok(),
        })
    }
}

/// Everything in a folder, with paths inside of it.
#[derive(Default)]
struct Scan {
    files: HashMap<PathBuf, State>,
    /// Those further up first.
    folders: Vec<PathBuf>,
}

fn scan(root: &Path) -> Result<Scan, String> {
    let mut scan = Scan::default();
    let mut waiting = vec![(PathBuf::new(), 0)];
    while let Some((inside, depth)) = waiting.pop() {
        let folder = root.join(&inside);
        let failed = |error: io::Error| format!("Could not read {}: {error}", file_name(&folder));
        for entry in fs::read_dir(&folder).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let path = inside.join(entry.file_name());
            let kind = entry.file_type().map_err(failed)?;
            if kind.is_dir() {
                if depth == MAX_DEPTH {
                    return Err("There are too many folders inside of each other".to_owned());
                }
                scan.folders.push(path.clone());
                waiting.push((path, depth + 1));
            } else if kind.is_file() {
                let state = State::of(&entry.path()).map_err(failed)?;
                scan.files.insert(path, state);
            } else {
                let name = path.display();
                return Err(format!("\"{name}\" is a link, which cannot be moved"));
            }
        }
    }
    scan.folders.sort();
    Ok(scan)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Job {
    pub from: PathBuf,
    pub to: PathBuf,
    /// The archive or folder that `to` is in. It has to be there, or its disk is not connected.
    pub root: PathBuf,
    /// Otherwise, they go to the trash, or stay in the old folder if that has none.
    pub with_rejected: bool,
    /// Whether the old folder may already be half removed.
    pub is_removing: bool,
}

impl Job {
    /// Takes the rejected photos off a list of files in `folder`, if they do not move along.
    /// Returns their files.
    fn leave_out(&self, folder: &Path, scan: &mut Scan) -> HashSet<PathBuf> {
        if self.with_rejected {
            return HashSet::new();
        }
        let gone = rejected(folder, &scan.files).files;
        scan.files.retain(|inside, _| !gone.contains(inside));
        gone
    }

    fn staging(&self) -> PathBuf {
        let mut name = OsString::from(STAGING);
        name.push(self.to.file_name().unwrap_or_default());
        self.to.with_file_name(name)
    }

    /// Deletes what was copied so far. The old folder stays.
    fn discard(&self) {
        // Only this app makes folders with this name.
        let _ = fs::remove_dir_all(self.staging());
        // The one for the year, if it was only made for this. Fails if anything is in it.
        for parent in self.to.ancestors().skip(1) {
            let is_inside = parent.starts_with(&self.root) && parent != self.root;
            if !is_inside || fs::remove_dir(parent).is_err() {
                break;
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Phase {
    #[default]
    Copying,
    /// Waits for `Mover::finish`, as the app may still use the old folder.
    Ready,
    Finishing,
    Done,
    /// Nothing has changed.
    Cancelled,
    /// See `Status::problem`. The old folder is still there, and it can go on later.
    Failed,
}

#[derive(Clone, Debug, Default)]
pub struct Status {
    pub phase: Phase,
    pub bytes: u64,
    pub total_bytes: u64,
    pub current: String,
    /// Why it has failed, or why the old folder is still there.
    pub problem: Option<String>,
}

struct Shared {
    status: Mutex<Status>,
    stop: AtomicBool,
    discard: AtomicBool,
    ctx: Context,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.lock());
        self.ctx.request_repaint();
    }

    fn check(&self) -> Result<(), Problem> {
        match self.stop.load(Ordering::Relaxed) {
            true => Err(Problem::Stopped),
            false => Ok(()),
        }
    }
}

enum Problem {
    Stopped,
    Other(String),
}

impl From<String> for Problem {
    fn from(error: String) -> Self {
        Self::Other(error)
    }
}

/// Moves a folder on a thread of its own.
pub struct Mover {
    pub job: Job,
    shared: Arc<Shared>,
    start: Instant,
    go: mpsc::Sender<()>,
    thread: Option<JoinHandle<()>>,
}

impl Mover {
    /// Goes on if a part was copied before. `thumbnails` is the cache with those of the photos.
    pub fn new(ctx: &Context, job: Job, thumbnails: Option<PathBuf>) -> Self {
        let shared = Arc::new(Shared {
            status: Mutex::default(),
            stop: AtomicBool::new(false),
            discard: AtomicBool::new(false),
            ctx: ctx.clone(),
        });
        let (go, wait) = mpsc::channel();
        let thread = thread::spawn({
            let (shared, job) = (shared.clone(), job.clone());
            move || {
                let result = run(&shared, &job, &wait, thumbnails.as_deref());
                let is_discarded = shared.discard.load(Ordering::Relaxed);
                if is_discarded && result.is_err() {
                    job.discard();
                }
                shared.update(|status| match result {
                    Ok(note) => (status.phase, status.problem) = (Phase::Done, note),
                    Err(Problem::Stopped) => status.phase = Phase::Cancelled,
                    Err(Problem::Other(_)) if is_discarded => status.phase = Phase::Cancelled,
                    Err(Problem::Other(error)) => {
                        (status.phase, status.problem) = (Phase::Failed, Some(error));
                    }
                });
            }
        });
        Self {
            job,
            shared,
            start: Instant::now(),
            go,
            thread: Some(thread),
        }
    }

    pub fn status(&self) -> Status {
        self.shared.lock().clone()
    }

    /// Call it when it is ready and the app does not use the old folder any more.
    pub fn finish(&self) {
        self.shared.update(|status| status.phase = Phase::Finishing);
        // Fails only if it was stopped.
        let _ = self.go.send(());
    }

    /// Stops, and deletes what was copied. Too late once it is done.
    pub fn cancel(&self) {
        self.shared.discard.store(true, Ordering::Relaxed);
        self.shared.stop.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.shared.discard.load(Ordering::Relaxed)
    }

    /// `None` until it can be estimated.
    pub fn time_left(&self, status: &Status) -> Option<Duration> {
        let elapsed = self.start.elapsed();
        let done = status.bytes as f64 / status.total_bytes.max(1) as f64;
        (elapsed > Duration::from_secs(3) && done > 0.01)
            .then(|| elapsed.mul_f64((1.0 / done - 1.0).max(0.0)))
    }
}

impl Drop for Mover {
    /// Waits, so that nothing is removed only by half. What was copied stays, to go on later.
    fn drop(&mut self) {
        self.shared.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Deletes in the background what was copied for a job that is not running.
pub fn discard(job: Job) {
    thread::spawn(move || {
        if share::connect(&job.root).is_ok() {
            job.discard();
        }
    });
}

/// Files that were copied and compared, with the state of the old ones.
type Copied = HashMap<PathBuf, State>;

/// Returns why the old folder is still there, if it is.
fn run(
    shared: &Shared,
    job: &Job,
    go: &mpsc::Receiver<()>,
    cache: Option<&Path>,
) -> Result<Option<String>, Problem> {
    share::connect(&job.from)?;
    share::connect(&job.root)?;
    if !job.root.is_dir() {
        let root = share::display(&job.root);
        return Err(Problem::Other(format!("{root} is not connected")));
    }
    let staging = job.staging();
    let is_there = job.is_removing && !exists(&staging) && job.to.is_dir();
    if is_there && !exists(&job.from) {
        return Ok(None);
    }
    if !job.from.is_dir() {
        let from = share::display(&job.from);
        return Err(Problem::Other(format!("{from} is not there")));
    }
    if !is_there && exists(&job.to) {
        let error = "There is already a folder with this name";
        return Err(Problem::Other(error.to_owned()));
    }
    overlap(job)?;
    let is_quick = !is_there && !exists(&staging) && is_same_disk(job);
    let mut copied = Copied::new();
    let mut left_out = HashSet::new();
    if !is_there && !is_quick {
        copy_all(shared, job, &staging, &mut copied)?;
    }
    shared.update(|status| status.phase = Phase::Ready);
    while go.recv_timeout(Duration::from_millis(100)).is_err() {
        shared.check()?;
    }
    if is_there {
        // The app was closed or has crashed while removing the old folder.
        copied = same_files(shared, job)?;
    } else {
        if !is_quick {
            // The last edits may have been saved only now.
            copy_all(shared, job, &staging, &mut copied)?;
        }
        // Some systems would replace it.
        if exists(&job.to) {
            let error = "There is already a folder with this name";
            return Err(Problem::Other(error.to_owned()));
        }
        let writing = |error| format!("Could not create the folder: {error}");
        let source = if is_quick {
            // Its thumbnails have the old path in their name.
            let mut source = scan(&job.from)?;
            left_out = job.leave_out(&job.from, &mut source);
            copied = source.files;
            let parent = job.to.parent().unwrap_or(&job.root);
            fs::create_dir_all(parent).map_err(writing)?;
            &job.from
        } else {
            &staging
        };
        let names =
            cache.map(|_| thumbnails::names(&job.from, copied.keys().filter(|p| is_photo(p))));
        fs::rename(source, &job.to).map_err(writing)?;
        sync_folder(job.to.parent());
        if let Some((cache, names)) = cache.zip(names) {
            thumbnails::rename(cache, names, &job.to);
        }
        if is_quick {
            sync_folder(job.from.parent());
            return Ok(trash_rejected(&job.to, &left_out).err());
        }
    }
    Ok(remove(job, &copied).err())
}

/// For folders that only got a new name, so the rejected photos are in the new place.
fn trash_rejected(folder: &Path, files: &HashSet<PathBuf>) -> Result<(), String> {
    for inside in files {
        move_to_trash(&folder.join(inside)).map_err(|error| {
            format!("Rejected photos could not be moved to the trash, so some moved along: {error}")
        })?;
    }
    Ok(())
}

fn is_photo(path: &Path) -> bool {
    is_raw(path) || jpeg::is_jpeg(path) || merged::is_merged(path)
}

/// Whether the folder only needs a new name. Not for shares, as they do not tell reliably.
fn is_same_disk(job: &Job) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let disk = |path: &Path| fs::metadata(path).ok().map(|metadata| metadata.dev());
        // The first folder of the target that is there, as it could be a disk of its own.
        let to = job.to.ancestors().skip(1).find(|path| path.is_dir());
        !share::is_remote(&job.from)
            && !share::is_remote(&job.to)
            && disk(&job.from).is_some()
            && disk(&job.from) == to.and_then(disk)
            && !has_disk_inside(&job.from, disk(&job.from))
    }
    #[cfg(not(unix))]
    {
        let _ = job;
        false
    }
}

#[cfg(unix)]
fn has_disk_inside(folder: &Path, disk: Option<u64>) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(scan) = scan(folder) else {
        return true;
    };
    let other = |inside: &PathBuf| fs::metadata(folder.join(inside)).ok().map(|m| m.dev()) != disk;
    scan.folders.iter().any(other)
}

/// Not all file systems can do this. Without it, names of files could still be lost.
fn sync_folder(folder: Option<&Path>) {
    #[cfg(unix)]
    if let Some(folder) = folder.and_then(|folder| File::open(folder).ok()) {
        let _ = folder.sync_all();
    }
    #[cfg(not(unix))]
    let _ = folder;
}

/// Copies until nothing in the old folder is new or has changed.
fn copy_all(
    shared: &Shared,
    job: &Job,
    staging: &Path,
    copied: &mut Copied,
) -> Result<(), Problem> {
    fs::create_dir_all(staging).map_err(|error| writing(&error))?;
    for _ in 0..MAX_ROUNDS {
        let mut source = scan(&job.from)?;
        job.leave_out(&job.from, &mut source);
        // Files that are gone, renamed or rejected by now must not come back.
        let target = scan(staging)?;
        for inside in target.files.keys() {
            if !source.files.contains_key(inside) {
                fs::remove_file(staging.join(inside)).map_err(|error| writing(&error))?;
                copied.remove(inside);
            }
        }
        for inside in target.folders.iter().rev() {
            if !source.folders.contains(inside) {
                fs::remove_dir(staging.join(inside)).map_err(|error| writing(&error))?;
            }
        }
        for inside in &source.folders {
            fs::create_dir_all(staging.join(inside)).map_err(|error| writing(&error))?;
        }
        let mut missing: Vec<_> = (source.files.iter())
            .filter(|(inside, state)| copied.get(*inside) != Some(*state))
            .collect();
        if missing.is_empty() {
            for inside in source.folders.iter().rev() {
                sync_folder(Some(&staging.join(inside)));
            }
            sync_folder(Some(staging));
            return Ok(());
        }
        missing.sort_by_key(|(inside, _)| *inside);
        let all: u64 = source.files.values().map(|state| state.size).sum();
        let left: u64 = missing.iter().map(|(_, state)| state.size).sum();
        // Each byte is read from both.
        shared.update(|status| {
            status.total_bytes = 2 * all;
            status.bytes = 2 * (all - left);
        });
        for (inside, state) in missing {
            let before = {
                let mut status = shared.lock();
                status.current = inside.display().to_string();
                status.bytes
            };
            let (from, to) = (job.from.join(inside), staging.join(inside));
            // `None` if it has changed while it was copied. Then, the next round does it again.
            if copy(shared, &from, &to, *state)? {
                copied.insert(inside.clone(), *state);
            }
            shared.update(|status| status.bytes = before + 2 * state.size);
        }
    }
    let error = "Another program keeps changing the files";
    Err(Problem::Other(error.to_owned()))
}

fn reading(error: &io::Error) -> Problem {
    Problem::Other(format!("Could not read the file: {error}"))
}

fn writing(error: &io::Error) -> Problem {
    Problem::Other(match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => "The disk is full".to_owned(),
        _ => format!("Could not write the file: {error}"),
    })
}

/// Copies a file and compares it. Returns false if it was changed in the meantime.
fn copy(shared: &Shared, from: &Path, to: &Path, state: State) -> Result<bool, Problem> {
    let is_current = || State::of(from).is_ok_and(|now| now == state);
    // From an earlier try.
    if State::of(to).is_ok_and(|there| there.size == state.size) {
        let is_same = read(shared, from, |_| Ok(()))? == read(shared, to, |_| Ok(()))?;
        if is_same {
            keep_time(to, state);
            return Ok(is_current());
        }
    }
    let mut target = File::create(to).map_err(|error| writing(&error))?;
    let hash = read(shared, from, |block| {
        target.write_all(block).map_err(|error| writing(&error))
    });
    let hash = match hash {
        Ok(hash) => hash,
        Err(_) if !exists(from) && from.parent().is_some_and(Path::is_dir) => return Ok(false),
        Err(error) => return Err(error),
    };
    sync(&target).map_err(|error| writing(&error))?;
    drop(target);
    keep_time(to, state);
    forget_cached(to);
    if read(shared, to, |_| Ok(()))? != hash {
        let name = file_name(from);
        let error = format!("The copy of {name} is damaged. The disk or connection may be faulty");
        return Err(Problem::Other(error));
    }
    Ok(is_current())
}

/// Reads a whole file, and returns its hash.
fn read(
    shared: &Shared,
    file: &Path,
    mut each: impl FnMut(&[u8]) -> Result<(), Problem>,
) -> Result<[u8; 32], Problem> {
    let mut file = File::open(file).map_err(|error| reading(&error))?;
    let mut block = vec![0; BLOCK];
    let mut hash = Sha256::new();
    loop {
        shared.check()?;
        match file.read(&mut block) {
            Ok(0) => return Ok(hash.finalize().into()),
            Ok(length) => {
                hash.update(&block[..length]);
                each(&block[..length])?;
                shared.update(|status| {
                    status.bytes = (status.bytes + length as u64).min(status.total_bytes);
                });
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            Err(error) => return Err(reading(&error)),
        }
    }
}

/// Only nice to have; not all file systems can do this.
fn keep_time(file: &Path, state: State) {
    if let Some(time) = state.modified {
        let _ = (File::options().write(true).open(file)).and_then(|file| file.set_modified(time));
    }
}

/// So that the file is read from the disk again, and not from the memory.
fn forget_cached(file: &Path) {
    #[cfg(target_os = "linux")]
    if let Ok(file) = File::open(file) {
        let _ = rustix::fs::fadvise(&file, 0, None, rustix::fs::Advice::DontNeed);
    }
    #[cfg(not(target_os = "linux"))]
    let _ = file;
}

/// The files of the old folder that are also in the new one.
fn same_files(shared: &Shared, job: &Job) -> Result<Copied, Problem> {
    let mut same = Copied::new();
    for (inside, state) in scan(&job.from)?.files {
        let (from, to) = (job.from.join(&inside), job.to.join(&inside));
        if State::of(&to).is_ok_and(|there| there.size == state.size)
            && read(shared, &from, |_| Ok(()))? == read(shared, &to, |_| Ok(()))?
        {
            same.insert(inside, state);
        }
    }
    Ok(same)
}

/// Removes the old folder. Fails if something in it is not in the new one, except for rejected
/// photos that were left out on purpose.
fn remove(job: &Job, copied: &Copied) -> Result<(), String> {
    let from = share::display(&job.from);
    let failed = |error: String| {
        format!("All photos are in the new folder, but the old one could not be removed: {error}")
    };
    let mut source = scan(&job.from).map_err(failed)?;
    let left_out = job.leave_out(&job.from, &mut source);
    if !share::is_remote(&job.from) {
        if (source.files.iter()).any(|(inside, state)| copied.get(inside) != Some(state)) {
            return Err(format!(
                "Files have changed in the old folder, so it is still there: {from}"
            ));
        }
        return move_to_trash(&job.from).map_err(failed);
    }
    remove_files(&job.from, &source, copied)
        .map_err(|error| failed(error.to_string()))?
        .then_some(())
        .ok_or_else(|| {
            let is_same = |(inside, state)| copied.get(inside) == Some(state);
            match !left_out.is_empty() && source.files.iter().all(is_same) {
                true => format!("The rejected photos are still in the old folder: {from}"),
                false => {
                    format!("Files have changed in the old folder. They are still there: {from}")
                }
            }
        })
}

/// Shares have no trash, so only files that were compared are deleted. Returns whether these were
/// all.
fn remove_files(folder: &Path, source: &Scan, copied: &Copied) -> io::Result<bool> {
    let mut is_all = true;
    for inside in source.files.keys() {
        let file = folder.join(inside);
        // Looked at again, as deleting many files takes a while.
        if copied.get(inside) == Some(&State::of(&file)?) {
            fs::remove_file(&file)?;
        } else {
            is_all = false;
        }
    }
    // Folders are only deleted if they are empty.
    for inside in source.folders.iter().rev() {
        is_all &= fs::remove_dir(folder.join(inside)).is_ok();
    }
    Ok(fs::remove_dir(folder).is_ok() && is_all)
}

#[cfg(test)]
mod tests {
    use super::*;

    const DATE: Date = Date {
        year: 2025,
        month: 5,
        day: 9,
    };

    struct Folders(PathBuf);

    impl Folders {
        fn new(name: &str) -> Self {
            let id = std::process::id();
            let root = std::env::temp_dir().join(format!("raw-power-archive-{name}-{id}"));
            let _ = fs::remove_dir_all(&root);
            for folder in [
                "Pictures/Coast/more",
                "Pictures/Coast/empty",
                "Pictures/trash",
                "NAS",
            ] {
                fs::create_dir_all(root.join(folder)).unwrap();
            }
            fs::write(root.join("Pictures/Coast/a.ARW"), vec![7; 3 << 20]).unwrap();
            fs::write(root.join("Pictures/Coast/a.ARW.rawpower.json"), "{}").unwrap();
            fs::write(root.join("Pictures/Coast/more/b.txt"), "b").unwrap();
            Self(root)
        }

        fn job(&self) -> Job {
            Job {
                from: self.0.join("Pictures/Coast"),
                to: self.0.join("NAS/2025/2025 - Coast"),
                root: self.0.join("NAS"),
                with_rejected: true,
                is_removing: false,
            }
        }
    }

    impl Drop for Folders {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn shared() -> Shared {
        Shared {
            status: Mutex::default(),
            stop: AtomicBool::new(false),
            discard: AtomicBool::new(false),
            ctx: Context::default(),
        }
    }

    fn copy_staged(job: &Job) -> Copied {
        let mut copied = Copied::new();
        let result = copy_all(&shared(), job, &job.staging(), &mut copied);
        assert!(result.is_ok());
        copied
    }

    fn wait(mover: &Mover, wanted: Phase) -> Status {
        let start = Instant::now();
        loop {
            let status = mover.status();
            if status.phase == wanted {
                return status;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "{status:?}");
            thread::sleep(Duration::from_millis(5));
        }
    }

    #[test]
    fn patterns_make_places_and_years_are_not_doubled() {
        let place = |pattern: usize, name: &str| {
            let path = place(PATTERNS[pattern].1, name, DATE).unwrap();
            path.to_str().unwrap().replace('\\', "/")
        };
        assert_eq!(place(0, "Coast"), "Coast");
        assert_eq!(place(1, " Coast "), "2025 - Coast");
        assert_eq!(place(2, "Coast"), "2025/Coast");
        assert_eq!(place(3, "Coast"), "2025/2025 - Coast");
        assert_eq!(place(1, "2024 - Coast"), "2024 - Coast");
        assert_eq!(place(3, "2024-08-01"), "2024/2024-08-01");
        assert_eq!(place(1, "20250 steps"), "2025 - 20250 steps");
        let own = super::place("{year}/{month}/{date} {name}", "Zoo", DATE).unwrap();
        assert_eq!(own, Path::new("2025/05/2025-05-09 Zoo"));
        for (pattern, name) in [
            ("{year}", "Zoo"),
            ("../{name}", "Zoo"),
            ("/{name}", "Zoo"),
            ("{yaer} {name}", "Zoo"),
            ("{name}", ""),
            ("{name}", ".."),
            ("{name}", "a/b"),
        ] {
            assert!(
                super::place(pattern, name, DATE).is_err(),
                "{pattern} {name}"
            );
        }
    }

    #[test]
    fn dates_are_read() {
        assert_eq!(Date::parse("2025:05:09 10:00:00"), Some(DATE));
        assert_eq!(Date::parse("0000:00:00 00:00:00"), None);
    }

    #[test]
    fn a_folder_on_the_same_disk_is_renamed() {
        let folders = Folders::new("rename");
        let job = folders.job();
        assert!(check(&job).is_ok());
        let mover = Mover::new(&Context::default(), job.clone(), None);
        wait(&mover, Phase::Ready);
        assert!(job.from.is_dir() && !job.to.exists());
        mover.finish();
        assert_eq!(wait(&mover, Phase::Done).problem, None);
        assert!(!job.from.exists());
        assert!(job.to.join("a.ARW").exists() && job.to.join("empty").is_dir());
        assert!(check(&job).is_err(), "the name is taken");
    }

    #[test]
    fn everything_is_copied_and_the_old_folder_goes_to_the_trash() {
        let folders = Folders::new("copy");
        let job = folders.job();
        // As if it was interrupted: one file is damaged, and one was renamed since.
        fs::create_dir_all(job.staging()).unwrap();
        fs::write(job.staging().join("a.ARW"), vec![8; 3 << 20]).unwrap();
        fs::write(job.staging().join("old.ARW"), "old").unwrap();
        let mover = Mover::new(&Context::default(), job.clone(), None);
        wait(&mover, Phase::Ready);
        assert!(!job.to.exists());
        // Saved at the last moment.
        fs::write(job.from.join("a.ARW.rawpower.json"), "{\"rating\": 3}").unwrap();
        fs::write(job.from.join("new.txt"), "new").unwrap();
        fs::remove_file(job.from.join("more/b.txt")).unwrap();
        let time = fs::metadata(job.from.join("a.ARW"))
            .unwrap()
            .modified()
            .unwrap();
        mover.finish();
        assert_eq!(wait(&mover, Phase::Done).problem, None);
        let read = |name: &str| fs::read(job.to.join(name)).unwrap();
        assert_eq!(read("a.ARW"), vec![7; 3 << 20]);
        assert_eq!(read("a.ARW.rawpower.json"), b"{\"rating\": 3}");
        assert_eq!(read("new.txt"), b"new");
        assert!(job.to.join("empty").is_dir());
        assert!(!job.to.join("old.ARW").exists() && !job.to.join("more/b.txt").exists());
        let copied = fs::metadata(job.to.join("a.ARW"))
            .unwrap()
            .modified()
            .unwrap();
        let apart = copied
            .duration_since(time)
            .unwrap_or_else(|error| error.duration());
        assert!(apart <= Duration::from_secs(2), "{apart:?}");
        assert!(!job.from.exists() && !job.staging().exists());
        assert!(folders.0.join("Pictures/trash/Coast/a.ARW").exists());
    }

    /// Adds photos to the folder, and returns the names of those that should be left out.
    fn reject(job: &Job) -> [&'static str; 4] {
        let write = |name: &str, text: &str| fs::write(job.from.join(name), text).unwrap();
        let rejected = r#"{"version": 1, "rejected": true}"#;
        for name in ["bad.ARW", "varied.ARW", "part.ARW"] {
            write(name, name);
            write(&format!("{name}.rawpower.json"), rejected);
        }
        write("bad.JPG", "copy of the camera");
        write("bad.ARW.rawpower.objects.json", "{}");
        write("varied.ARW.variant-1.rawpower.json", r#"{"version": 1}"#);
        let part = r#"{"file": "part.ARW", "placement": [1,0,0,0,1,0,0,0,1], "stops": 0}"#;
        let recipe = format!(
            r#"{{"version": 1, "kind": "focus", "id": "1", "width": 6, "height": 4, "main": 0, "photos": [{part}, {part}]}}"#
        );
        write("a-HDR.rawpower", &recipe);
        assert!(merged::Recipe::read(&job.from.join("a-HDR.rawpower")).is_ok());
        [
            "bad.ARW",
            "bad.ARW.rawpower.json",
            "bad.ARW.rawpower.objects.json",
            "bad.JPG",
        ]
    }

    #[test]
    fn rejected_photos_can_be_left_out() {
        for is_same_disk in [true, false] {
            let folders = Folders::new(&format!("rejected-{is_same_disk}"));
            let job = Job {
                with_rejected: false,
                ..folders.job()
            };
            let bad = reject(&job);
            let contents = measure(&job.from).unwrap();
            assert_eq!(contents.rejected, 1);
            let trash = if is_same_disk {
                // Stands in for the trash of files in the new folder.
                fs::create_dir(job.from.join("trash")).unwrap();
                job.to.join("trash")
            } else {
                // Goes on with copies from before, so it does not only rename. One was rejected
                // since.
                fs::create_dir_all(job.staging()).unwrap();
                fs::write(job.staging().join("bad.ARW"), "bad.ARW").unwrap();
                folders.0.join("Pictures/trash/Coast")
            };
            let mover = Mover::new(&Context::default(), job.clone(), None);
            wait(&mover, Phase::Ready);
            mover.finish();
            assert_eq!(wait(&mover, Phase::Done).problem, None);
            assert!(!job.from.exists());
            for name in bad {
                assert!(!job.to.join(name).exists(), "{name}");
                assert!(trash.join(name).exists(), "{name}");
            }
            // Something that stays needs the others.
            for name in ["a.ARW", "varied.ARW", "part.ARW", "a-HDR.rawpower"] {
                assert!(job.to.join(name).exists(), "{name}");
            }
        }
    }

    #[test]
    fn rejected_photos_are_never_deleted_from_shares() {
        let folders = Folders::new("rejected-share");
        let job = Job {
            with_rejected: false,
            ..folders.job()
        };
        let bad = reject(&job);
        let copied = copy_staged(&job);
        let mut source = scan(&job.from).unwrap();
        assert_eq!(job.leave_out(&job.from, &mut source).len(), bad.len());
        assert!(!remove_files(&job.from, &source, &copied).unwrap());
        assert_eq!(fs::read_dir(&job.from).unwrap().count(), bad.len());
        assert!(bad.iter().all(|name| job.from.join(name).exists()));
    }

    #[test]
    fn cancelling_leaves_no_trace() {
        let folders = Folders::new("cancel");
        let job = folders.job();
        copy_staged(&job);
        let mover = Mover::new(&Context::default(), job.clone(), None);
        wait(&mover, Phase::Ready);
        mover.cancel();
        wait(&mover, Phase::Cancelled);
        assert!(job.from.join("a.ARW").exists());
        assert_eq!(fs::read_dir(&job.root).unwrap().count(), 0);
        // Closing the app keeps the copies.
        copy_staged(&job);
        drop(Mover::new(&Context::default(), job.clone(), None));
        assert!(job.staging().exists() && job.from.join("a.ARW").exists());
    }

    #[test]
    fn a_half_removed_folder_is_removed_later() {
        let folders = Folders::new("removing");
        let mut job = folders.job();
        copy_staged(&job);
        fs::rename(job.staging(), &job.to).unwrap();
        fs::remove_file(job.from.join("a.ARW")).unwrap();
        job.is_removing = true;
        let mover = Mover::new(&Context::default(), job.clone(), None);
        mover.finish();
        assert_eq!(wait(&mover, Phase::Done).problem, None);
        assert!(!job.from.exists() && job.to.join("a.ARW").exists());
    }

    #[test]
    fn only_compared_files_are_deleted_from_shares() {
        let folders = Folders::new("delete");
        let job = folders.job();
        let copied = copy_staged(&job);
        fs::write(job.from.join("more/b.txt"), "changed").unwrap();
        fs::write(job.from.join("new.ARW"), "new").unwrap();
        let source = scan(&job.from).unwrap();
        assert!(!remove_files(&job.from, &source, &copied).unwrap());
        assert!(!job.from.join("a.ARW").exists() && !job.from.join("empty").exists());
        assert_eq!(fs::read(job.from.join("more/b.txt")).unwrap(), b"changed");
        assert!(job.from.join("new.ARW").exists());
        // Changed files stop the trash as well.
        assert!(remove(&job, &copied).is_err());
        assert!(job.from.join("new.ARW").exists());
        let copied = scan(&job.from).unwrap().files;
        assert!(remove_files(&job.from, &scan(&job.from).unwrap(), &copied).unwrap());
        assert!(!job.from.exists());
    }

    #[cfg(unix)]
    #[test]
    fn links_and_folders_inside_of_each_other_are_refused() {
        let folders = Folders::new("refused");
        let mut job = folders.job();
        std::os::unix::fs::symlink("/", job.from.join("link")).unwrap();
        assert!(measure(&job.from).unwrap_err().contains("link"));
        fs::remove_file(job.from.join("link")).unwrap();
        let contents = measure(&job.from).unwrap();
        assert_eq!((contents.photos, contents.bytes), (1, (3 << 20) + 3));
        assert!(contents.date.is_some());
        job.root = job.from.clone();
        job.to = job.from.join("Coast");
        assert!(check(&job).is_err());
        job.root = folders.0.join("missing");
        job.to = job.root.join("Coast");
        assert!(check(&job).unwrap_err().contains("not connected"));
    }

    /// Set ARCHIVE_FOLDER to a folder on another disk or a share. It is as before afterwards.
    #[test]
    #[ignore]
    fn a_folder_goes_to_another_disk_and_back() {
        let Some(root) = std::env::var_os("ARCHIVE_FOLDER").map(PathBuf::from) else {
            return;
        };
        let folders = Folders::new("round-trip");
        let there = Job {
            to: root.join("2025 test ä/Coast"),
            root,
            ..folders.job()
        };
        assert!(!there.to.parent().unwrap().exists());
        let back = Job {
            from: there.to.clone(),
            to: folders.0.join("NAS/Coast"),
            root: folders.0.join("NAS"),
            with_rejected: true,
            is_removing: false,
        };
        for job in [&there, &back] {
            println!("{:?}", check(job).unwrap());
            fs::create_dir_all(job.from.with_file_name("trash")).unwrap();
            let start = Instant::now();
            let mover = Mover::new(&Context::default(), job.clone(), None);
            wait(&mover, Phase::Ready);
            mover.finish();
            assert_eq!(wait(&mover, Phase::Done).problem, None);
            println!("{:?}", start.elapsed());
            assert!(!job.from.exists() && !job.staging().exists());
            assert_eq!(fs::read(job.to.join("a.ARW")).unwrap(), vec![7; 3 << 20]);
            assert!(job.to.join("empty").is_dir());
        }
        // A disk has a trash next to it here, a share does not.
        let parent = there.to.parent().unwrap();
        let _ = fs::remove_dir_all(parent.join("trash"));
        fs::remove_dir(parent).unwrap();
    }
}
