//! Copies photos from a memory card or camera to a folder.
//!
//! These are often the only copies. So nothing is ever changed in the source or replaced in
//! the target, and a file only gets its name once it is complete. The dialog is in
//! `import_dialog`.

use std::{
    collections::{BTreeMap, HashMap},
    ffi::{OsStr, OsString},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use eframe::egui::Context;
use sysinfo::{DiskRefreshKind, Disks};

use crate::{
    file_name, jpeg,
    library::is_raw,
    sidecar::{objects_file, sidecar, sync},
    variants,
};

/// Enough for a smooth progress bar.
const BLOCK: usize = 1 << 20;
/// Of two files with the same name and size, this much is compared. It contains the time
/// and usually a part of the preview. RAW files of one camera often have the same size.
const COMPARED: u64 = 128 << 10;
/// Then something is wrong with the card or the disk, and not with single photos.
const MAX_FAILURES_IN_A_ROW: usize = 3;
/// Protects from folders that contain themselves, which some devices make up.
const MAX_DEPTH: usize = 16;

const VIDEOS: [&str; 14] = [
    "mp4", "mov", "mts", "m2ts", "avi", "mxf", "m4v", "3gp", "crm", "mkv", "wmv", "insv", "360",
    "braw",
];
const HEIFS: [&str; 3] = ["heic", "heif", "hif"];

/// A connected memory card, stick, camera or disk.
#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    pub name: String,
    pub path: PathBuf,
}

/// Lists what is connected. Can take long if a device does not answer.
pub fn devices() -> Vec<Device> {
    let disks = Disks::new_with_refreshed_list_specifics(DiskRefreshKind::nothing());
    let mut devices: Vec<Device> = disks
        .iter()
        // Card readers inside the computer do not count as removable on Linux.
        .filter(|disk| disk.is_removable() || is_for_media(disk.mount_point()))
        .filter(|disk| !is_of_system(disk.mount_point()))
        .map(|disk| {
            let path = disk.mount_point().to_owned();
            let name = match path.file_name() {
                Some(name) => name.to_string_lossy().into_owned(),
                // On Windows, this is only a letter.
                None => format!("{} ({})", disk.name().to_string_lossy(), path.display()),
            };
            Device { name, path }
        })
        .collect();
    devices.sort_by(|a, b| a.path.cmp(&b.path));
    devices.dedup_by(|a, b| a.path == b.path);
    devices
}

/// Where Linux desktops show what the user has connected.
fn is_for_media(path: &Path) -> bool {
    cfg!(target_os = "linux") && ["/run/media", "/media"].iter().any(|p| path.starts_with(p))
}

/// The system itself can be on a USB disk.
fn is_of_system(path: &Path) -> bool {
    cfg!(unix)
        && (path == Path::new("/")
            || ["/boot", "/efi", "/home", "/usr", "/var"]
                .iter()
                .any(|p| path.starts_with(p)))
}

/// Free space in a folder, if known.
pub fn free_space(folder: &Path) -> Option<u64> {
    let folder = fs::canonicalize(folder).ok()?;
    let kind = DiskRefreshKind::nothing().with_storage();
    let disks = Disks::new_with_refreshed_list_specifics(kind);
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        // Not by path, as network folders are missing in the list. The space of the disk
        // around them would be wrong.
        let device = |path: &Path| fs::metadata(path).ok().map(|metadata| metadata.dev());
        let wanted = device(&folder)?;
        let disk = disks
            .iter()
            .find(|disk| device(disk.mount_point()) == Some(wanted));
        disk.map(sysinfo::Disk::available_space)
    }
    #[cfg(not(unix))]
    {
        // Windows adds this when it makes paths canonical.
        let folder = folder.to_string_lossy().replace(r"\\?\", "");
        let disk = disks
            .iter()
            .find(|disk| Path::new(&folder).starts_with(disk.mount_point()));
        disk.map(sysinfo::Disk::available_space)
    }
}

/// A file that belongs to a picture.
#[derive(Clone, Debug, PartialEq)]
struct Part {
    path: PathBuf,
    /// What follows the name of the picture, such as ".ARW".
    ending: OsString,
    size: u64,
}

impl Part {
    /// Whether these are edits of this photo, or of a variant of it.
    fn belongs_to(&self, photo: &Self) -> bool {
        let photo = photo.ending.as_encoded_bytes();
        let rest = self.ending.as_encoded_bytes().strip_prefix(photo);
        rest.is_some_and(|rest| rest.starts_with(b"."))
    }
}

/// What the user sees as one photo: a RAW file, its JPEG copy and the edits.
#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    /// The file to show.
    pub path: PathBuf,
    stem: OsString,
    photos: Vec<Part>,
    /// Files with edits.
    edits: Vec<Part>,
}

impl Picture {
    pub fn size(&self) -> u64 {
        let parts = self.photos.iter().chain(&self.edits);
        parts.map(|part| part.size).sum()
    }
}

/// What there is to import.
#[derive(Debug, Default, PartialEq)]
pub struct Found {
    pub pictures: Vec<Picture>,
    pub videos: usize,
    pub heifs: usize,
    /// Folders and files that could not be read.
    pub unreadable: usize,
}

/// Tells a thread to stop, and how many photos it has found.
#[derive(Default)]
pub struct Search {
    pub count: AtomicUsize,
    pub stop: AtomicBool,
}

impl Search {
    fn is_stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
}

fn has_extension(path: &Path, extensions: &[&str]) -> bool {
    let extension = path.extension().and_then(OsStr::to_str);
    extension.is_some_and(|ext| extensions.iter().any(|e| ext.eq_ignore_ascii_case(e)))
}

/// Finds all photos in a folder and those inside. Fails only if the folder itself cannot be
/// read.
pub fn find(root: &Path, search: &Search) -> io::Result<Found> {
    let mut found = Found::default();
    let mut folders = vec![(root.to_owned(), 0, false)];
    let mut pictures: BTreeMap<(PathBuf, OsString), Vec<PathBuf>> = BTreeMap::new();
    // Numbers of the variants of each photo.
    let mut variants: HashMap<PathBuf, Vec<u32>> = HashMap::new();
    while let Some((folder, depth, only_videos)) = folders.pop() {
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(error) if depth == 0 => return Err(error),
            Err(_) => {
                found.unreadable += 1;
                continue;
            }
        };
        for entry in entries {
            if search.is_stopped() {
                return Ok(found);
            }
            let Ok((path, kind)) = entry.and_then(|entry| Ok((entry.path(), entry.file_type()?)))
            else {
                found.unreadable += 1;
                continue;
            };
            let name = file_name(&path);
            // Hidden, or the trash of Windows.
            if name.starts_with(['.', '$']) {
                continue;
            }
            if kind.is_dir() {
                if depth < MAX_DEPTH {
                    // Cameras keep videos here, with small JPEGs of them.
                    let is_private = depth == 0 && name.eq_ignore_ascii_case("PRIVATE");
                    folders.push((path, depth + 1, only_videos || is_private));
                } else {
                    found.unreadable += 1;
                }
            } else if !kind.is_file() {
                // Links could lead anywhere.
            } else if has_extension(&path, &VIDEOS) {
                found.videos += 1;
            } else if only_videos {
            } else if let Some(variant) = variants::from_sidecar(&path) {
                let photo = variants::original(&variant).into_owned();
                let numbers = variants.entry(photo).or_default();
                numbers.extend(variants::number(&variant));
            } else if has_extension(&path, &HEIFS) {
                found.heifs += 1;
            } else if (is_raw(&path) || jpeg::is_jpeg(&path))
                && let Some(stem) = path.file_stem()
            {
                let key = (folder.clone(), stem.to_owned());
                let files = pictures.entry(key).or_default();
                if files.is_empty() {
                    search.count.fetch_add(1, Ordering::Relaxed);
                }
                files.push(path);
            }
        }
    }
    for ((_, stem), files) in pictures {
        if search.is_stopped() {
            break;
        }
        match picture(stem, files, &variants) {
            Ok(picture) => found.pictures.push(picture),
            Err(_) => found.unreadable += 1,
        }
    }
    Ok(found)
}

fn picture(
    stem: OsString,
    mut files: Vec<PathBuf>,
    variants: &HashMap<PathBuf, Vec<u32>>,
) -> io::Result<Picture> {
    // The RAW file first, as it is the one to show.
    files.sort_by_key(|path| (!is_raw(path), path.clone()));
    let (mut photos, mut edits) = (Vec::new(), Vec::new());
    for path in &files {
        let mut ending = OsString::from(".");
        ending.push(path.extension().unwrap_or_default());
        let mut versions = vec![(path.clone(), PathBuf::from(&ending))];
        for number in variants.get(path).into_iter().flatten() {
            let variant = |photo: &Path| variants::path(photo, *number);
            versions.push((variant(path), variant(Path::new(&ending))));
        }
        for (photo, ending) in versions {
            for name in [sidecar, objects_file] {
                let file = name(&photo);
                match fs::metadata(&file) {
                    Ok(metadata) => edits.push(Part {
                        ending: name(&ending).into(),
                        path: file,
                        size: metadata.len(),
                    }),
                    Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                    Err(error) => return Err(error),
                }
            }
        }
        photos.push(Part {
            size: fs::metadata(path)?.len(),
            path: path.clone(),
            ending,
        });
    }
    Ok(Picture {
        path: files.swap_remove(0),
        stem,
        photos,
        edits,
    })
}

/// What is known about the folder the user wants to import to.
#[derive(Debug, PartialEq)]
pub struct Target {
    pub exists: bool,
    /// `None` if unknown.
    pub free: Option<u64>,
    /// For each picture, whether it is there already.
    pub imported: Vec<bool>,
}

/// Looks for the pictures in the folder and in those directly inside, as each import may
/// have its own.
pub fn check(folder: &Path, pictures: &[Picture], search: &Search) -> Target {
    let mut files: HashMap<String, Vec<PathBuf>> = HashMap::new();
    let mut add = |folder: &Path| {
        let mut folders = Vec::new();
        for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
            if search.is_stopped() {
                break;
            }
            let path = entry.path();
            // Follows links, unlike the type of the entry.
            let is_link = entry.file_type().is_ok_and(|kind| kind.is_symlink());
            if entry.file_type().is_ok_and(|kind| kind.is_dir()) || is_link && path.is_dir() {
                folders.push(path);
            } else if is_raw(&path) || jpeg::is_jpeg(&path) {
                files.entry(key(&path)).or_default().push(path);
            }
        }
        folders
    };
    if !pictures.is_empty() {
        for folder in add(folder) {
            add(&folder);
        }
    }
    let is_there = |part: &Part| {
        let candidates = files.get(&key(&part.path)).into_iter().flatten();
        candidates.into_iter().any(|file| is_same(part, file))
    };
    let is_imported =
        |picture: &Picture| !search.is_stopped() && picture.photos.iter().all(is_there);
    Target {
        exists: folder.is_dir(),
        free: free_space(folder),
        imported: pictures.iter().map(is_imported).collect(),
    }
}

/// The same for all names a photo can get by an import.
fn key(path: &Path) -> String {
    let stem = path.file_stem().unwrap_or_default().to_string_lossy();
    let stem = match stem.rsplit_once('-') {
        Some((start, number))
            // Some cameras also have a hyphen in their names, but fill up with zeros.
            if (1..=3).contains(&number.len())
                && !number.starts_with('0')
                && number.bytes().all(|b| b.is_ascii_digit()) =>
        {
            start
        }
        _ => &stem,
    };
    let extension = path.extension().unwrap_or_default().to_string_lossy();
    format!("{stem}.{extension}").to_lowercase()
}

/// Whether a file is a copy of this one. If in doubt, it is not.
fn is_same(part: &Part, file: &Path) -> bool {
    let start = |path: &Path| {
        let mut bytes = Vec::new();
        let file = File::open(path)?;
        file.take(COMPARED).read_to_end(&mut bytes)?;
        io::Result::Ok(bytes)
    };
    fs::metadata(file).is_ok_and(|metadata| metadata.is_file() && metadata.len() == part.size)
        && matches!((start(&part.path), start(file)), (Ok(a), Ok(b)) if a == b)
}

/// Finds names for the files of a picture. All of them get the same number if one is needed.
/// The result lists those that are not there yet.
fn place<'a>(picture: &'a Picture, folder: &Path) -> Vec<(&'a Part, PathBuf)> {
    let target = |number: u32, part: &Part| {
        let mut name = picture.stem.clone();
        if number > 1 {
            name.push(format!("-{number}"));
        }
        name.push(&part.ending);
        folder.join(name)
    };
    let fits = |number: u32| {
        picture.photos.iter().all(|part| {
            let file = target(number, part);
            if exists(&file) {
                return is_same(part, &file);
            }
            let mut own = picture.edits.iter().filter(|edits| edits.belongs_to(part));
            let is_free = own.all(|edits| {
                let file = target(number, edits);
                !exists(&file) || is_same(edits, &file)
            });
            // Edits without a photo would become those of this one.
            is_free
                && [sidecar(&file), objects_file(&file)].iter().all(|edits| {
                    let mut own = picture.edits.iter();
                    !exists(edits) || own.any(|e| target(number, e) == *edits && is_same(e, edits))
                })
        })
    };
    let number = (1..).find(|number| fits(*number)).unwrap_or(1);
    let missing = |parts: &'a [Part]| {
        let files = parts.iter().map(|part| (part, target(number, part)));
        files.filter(|(_, file)| !exists(file)).collect::<Vec<_>>()
    };
    let photos = missing(&picture.photos);
    let mut files = missing(&picture.edits);
    // The user may have removed the edits of those that are there.
    files.retain(|(edits, _)| photos.iter().any(|(photo, _)| edits.belongs_to(photo)));
    // The edits first. If the import is interrupted, a photo is never without them.
    files.extend(photos);
    files
}

/// Also for broken links, and if there was an error, to be safe.
fn exists(path: &Path) -> bool {
    !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

pub struct Job {
    pub pictures: Vec<Picture>,
    /// Where they come from.
    pub source: PathBuf,
    /// Created if necessary.
    pub folder: PathBuf,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Status {
    pub is_running: bool,
    pub is_cancelled: bool,
    pub total: usize,
    pub copied: usize,
    /// These were in the folder already.
    pub skipped: usize,
    /// Names of photos, and why they could not be copied.
    pub failed: Vec<(String, String)>,
    /// Why the rest was not tried.
    pub stopped: Option<String>,
    /// The photo being copied.
    pub current: String,
    pub bytes: u64,
    pub total_bytes: u64,
}

impl Status {
    pub fn finished(&self) -> usize {
        self.copied + self.skipped + self.failed.len()
    }

    /// Whether all photos are in the folder now.
    pub fn is_complete(&self) -> bool {
        !self.is_running && self.copied + self.skipped == self.total
    }
}

struct Shared {
    status: Mutex<Status>,
    cancel: AtomicBool,
    ctx: Context,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Status> {
        self.status.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn update(&self, change: impl FnOnce(&mut Status)) {
        change(&mut self.lock());
        self.ctx.request_repaint();
    }

    fn is_cancelled(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }
}

/// An import on a thread of its own.
pub struct Importer {
    pub folder: PathBuf,
    shared: Arc<Shared>,
    start: Instant,
    thread: Option<JoinHandle<()>>,
}

impl Importer {
    pub fn new(ctx: &Context, job: Job) -> Self {
        let shared = Arc::new(Shared {
            status: Mutex::new(Status {
                is_running: true,
                total: job.pictures.len(),
                total_bytes: job.pictures.iter().map(Picture::size).sum(),
                ..Default::default()
            }),
            cancel: AtomicBool::new(false),
            ctx: ctx.clone(),
        });
        let folder = job.folder.clone();
        let thread = thread::spawn({
            let shared = shared.clone();
            move || {
                let stopped = run(&shared, &job).err();
                shared.update(|status| {
                    status.stopped = stopped;
                    status.is_running = false;
                });
            }
        });
        Self {
            folder,
            shared,
            start: Instant::now(),
            thread: Some(thread),
        }
    }

    pub fn status(&self) -> Status {
        self.shared.lock().clone()
    }

    pub fn is_running(&self) -> bool {
        self.shared.lock().is_running
    }

    /// Stops at once. Only complete photos stay.
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
        self.shared.update(|status| status.is_cancelled = true);
    }

    /// `None` until it can be estimated.
    pub fn time_left(&self, status: &Status) -> Option<Duration> {
        let elapsed = self.start.elapsed();
        let done = status.bytes as f64 / status.total_bytes.max(1) as f64;
        (elapsed > Duration::from_secs(3) && done > 0.01)
            .then(|| elapsed.mul_f64((1.0 / done - 1.0).max(0.0)))
    }
}

impl Drop for Importer {
    /// Waits, so that no half of a file is left behind.
    fn drop(&mut self) {
        self.cancel();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Why a file was not copied.
enum Problem {
    Cancelled,
    /// More photos would not fit either.
    Full,
    Other(String),
}

/// Fails if it makes no sense to go on.
fn run(shared: &Shared, job: &Job) -> Result<(), String> {
    fs::create_dir_all(&job.folder)
        .map_err(|error| format!("Could not create the folder: {error}"))?;
    let mut failures = 0;
    for picture in &job.pictures {
        if shared.is_cancelled() {
            break;
        }
        let name = file_name(&picture.path);
        let before = {
            let mut status = shared.lock();
            status.current.clone_from(&name);
            status.bytes
        };
        let files = place(picture, &job.folder);
        let is_new = !files.is_empty();
        let result = files
            .into_iter()
            .try_for_each(|(part, file)| copy(shared, &part.path, &file));
        let error = match result {
            Ok(()) => None,
            Err(Problem::Cancelled) => break,
            Err(Problem::Full) => return Err("The disk is full".to_owned()),
            Err(Problem::Other(error)) => Some(error),
        };
        if error.is_some() && fs::read_dir(&job.source).is_err() {
            return Err("The card or camera was disconnected".to_owned());
        }
        failures = if error.is_some() { failures + 1 } else { 0 };
        shared.update(|status| {
            // Also counts what was there already, or failed.
            status.bytes = before + picture.size();
            match error {
                Some(error) => status.failed.push((name, error)),
                None if is_new => status.copied += 1,
                None => status.skipped += 1,
            }
        });
        if failures == MAX_FAILURES_IN_A_ROW {
            return Err("Stopped after several errors in a row".to_owned());
        }
    }
    // Otherwise, the names of the files could still be lost.
    #[cfg(unix)]
    for folder in [Some(job.folder.as_path()), job.folder.parent()] {
        if let Some(folder) = folder.and_then(|folder| File::open(folder).ok()) {
            // Not all file systems can do this.
            let _ = folder.sync_all();
        }
    }
    Ok(())
}

/// The new file gets its name at the end, so that nobody ever sees half of it.
fn copy(shared: &Shared, from: &Path, to: &Path) -> Result<(), Problem> {
    let mut temporary = to.as_os_str().to_owned();
    temporary.push(".part");
    let temporary = PathBuf::from(temporary);
    let result = copy_to(shared, from, &temporary).and_then(|()| {
        // Somebody may have created it in the meantime.
        if exists(to) {
            return Err(Problem::Other("There is a file with this name".to_owned()));
        }
        fs::rename(&temporary, to).map_err(writing)
    });
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

fn reading(error: io::Error) -> Problem {
    Problem::Other(format!("Could not read the photo: {error}"))
}

fn writing(error: io::Error) -> Problem {
    match error.kind() {
        io::ErrorKind::StorageFull | io::ErrorKind::QuotaExceeded => Problem::Full,
        _ => Problem::Other(format!("Could not write the file: {error}")),
    }
}

fn copy_to(shared: &Shared, from: &Path, to: &Path) -> Result<(), Problem> {
    let mut source = File::open(from).map_err(reading)?;
    let metadata = source.metadata().map_err(reading)?;
    let mut target = File::create(to).map_err(writing)?;
    let mut block = vec![0; BLOCK];
    let mut copied = 0;
    loop {
        if shared.is_cancelled() {
            return Err(Problem::Cancelled);
        }
        let length = match source.read(&mut block) {
            Ok(0) => break,
            Ok(length) => length,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(reading(error)),
        };
        target.write_all(&block[..length]).map_err(writing)?;
        copied += length as u64;
        shared.update(|status| status.bytes += length as u64);
    }
    if copied != metadata.len() {
        return Err(Problem::Other("Could not read all of the photo".to_owned()));
    }
    if let Ok(time) = metadata.modified() {
        // Only nice to have; not all file systems can do this.
        let _ = target.set_modified(time);
    }
    sync(&target).map_err(writing)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new(name: &str) -> Self {
            let name = format!("raw-power-import-{name}-{}", std::process::id());
            let path = std::env::temp_dir().join(name);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn write(&self, name: &str, content: &str) {
            let file = self.0.join(name);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, content).unwrap();
        }

        fn read(&self, name: &str) -> String {
            fs::read_to_string(self.0.join(name)).unwrap()
        }

        fn names(&self, folder: &str) -> Vec<String> {
            let entries = fs::read_dir(self.0.join(folder)).unwrap();
            let mut names: Vec<_> = entries.map(|e| file_name(&e.unwrap().path())).collect();
            names.sort();
            names
        }

        fn find(&self) -> Found {
            find(&self.0.join("card"), &Search::default()).unwrap()
        }

        fn import(&self) -> Status {
            let job = Job {
                pictures: self.find().pictures,
                source: self.0.join("card"),
                folder: self.0.join("photos/new"),
            };
            let importer = Importer::new(&Context::default(), job);
            while importer.is_running() {
                thread::sleep(Duration::from_millis(1));
            }
            importer.status()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn photos_are_found_in_all_folders() {
        let folder = Folder::new("find");
        for name in [
            "DCIM/100MSDCF/a.ARW",
            "DCIM/100MSDCF/a.JPG",
            "DCIM/100MSDCF/a.ARW.rawpower.json",
            "DCIM/101MSDCF/b.jpg",
            "DCIM/101MSDCF/._b.jpg",
            "DCIM/101MSDCF/c.HIF",
            "DCIM/101MSDCF/d.MP4",
            "PRIVATE/M4ROOT/CLIP/e.MP4",
            "PRIVATE/M4ROOT/THMBNL/e.JPG",
            ".Trashes/f.ARW",
            "notes.txt",
        ] {
            folder.write(&format!("card/{name}"), "12345");
        }
        let found = folder.find();
        let names: Vec<_> = found.pictures.iter().map(|p| file_name(&p.path)).collect();
        assert_eq!(names, ["a.ARW", "b.jpg"]);
        assert_eq!(found.pictures[0].size(), 15);
        assert_eq!((found.videos, found.heifs, found.unreadable), (2, 1, 0));
        assert!(find(&folder.0.join("missing"), &Search::default()).is_err());
    }

    #[test]
    fn variants_are_copied_with_their_photo() {
        let folder = Folder::new("variants");
        folder.write("card/a.ARW", "raw");
        folder.write("card/a.ARW.variant-1.rawpower.json", "one");
        folder.write("card/a.ARW.variant-3.rawpower.json", "three");
        folder.write("card/a.ARW.variant-3.rawpower.objects.json", "objects");
        folder.write("card/gone.ARW.variant-1.rawpower.json", "alone");
        assert_eq!(folder.import().copied, 1);
        let names = [
            "a.ARW",
            "a.ARW.variant-1.rawpower.json",
            "a.ARW.variant-3.rawpower.json",
            "a.ARW.variant-3.rawpower.objects.json",
        ];
        assert_eq!(folder.names("photos/new"), names);
        assert_eq!(folder.import().skipped, 1);

        // Another variant that has lost its photo is neither replaced nor used.
        fs::remove_file(folder.0.join("photos/new/a.ARW")).unwrap();
        folder.write("photos/new/a.ARW.variant-1.rawpower.json", "other");
        assert_eq!(folder.import().copied, 1);
        assert_eq!(
            folder.read("photos/new/a.ARW.variant-1.rawpower.json"),
            "other"
        );
        assert_eq!(
            folder.read("photos/new/a-2.ARW.variant-1.rawpower.json"),
            "one"
        );
    }

    #[test]
    fn copies_are_complete_and_a_second_import_changes_nothing() {
        let folder = Folder::new("copy");
        folder.write("card/a.ARW", "raw");
        folder.write("card/a.JPG", "jpeg");
        folder.write("card/a.ARW.rawpower.json", "edits");
        folder.write("card/a.ARW.rawpower.objects.json", "objects");
        let time = std::time::SystemTime::UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        let file = File::options()
            .write(true)
            .open(folder.0.join("card/a.ARW"));
        file.unwrap().set_modified(time).unwrap();

        let status = folder.import();
        assert_eq!((status.copied, status.bytes), (1, status.total_bytes));
        assert!(status.is_complete());
        let names = [
            "a.ARW",
            "a.ARW.rawpower.json",
            "a.ARW.rawpower.objects.json",
            "a.JPG",
        ];
        assert_eq!(folder.names("photos/new"), names);
        assert_eq!(folder.names("card"), names);
        assert_eq!(folder.read("photos/new/a.JPG"), "jpeg");
        let copy = fs::metadata(folder.0.join("photos/new/a.ARW")).unwrap();
        assert_eq!(copy.modified().unwrap(), time);

        // Later edits must survive, and what is missing is added.
        folder.write("photos/new/a.ARW.rawpower.json", "newer edits");
        assert_eq!(folder.import().skipped, 1);
        fs::remove_file(folder.0.join("photos/new/a.JPG")).unwrap();
        assert_eq!(folder.import().copied, 1);
        assert_eq!(folder.names("photos/new"), names);
        assert_eq!(folder.read("photos/new/a.ARW.rawpower.json"), "newer edits");
    }

    #[test]
    fn different_photos_with_the_same_name_are_all_kept() {
        let folder = Folder::new("names");
        // The same size is not enough to be the same photo.
        folder.write("card/100/a.ARW", "one");
        folder.write("card/100/a.JPG", "one");
        folder.write("card/101/a.ARW", "two");
        folder.write("card/101/a.JPG", "two");
        folder.write("photos/new/a.JPG", "old");
        for copied in [2, 0] {
            let status = folder.import();
            assert_eq!((status.copied, status.skipped), (copied, 2 - copied));
            assert_eq!(folder.read("photos/new/a.JPG"), "old");
            for (number, content) in [(2, "one"), (3, "two")] {
                for ending in ["ARW", "JPG"] {
                    let name = format!("photos/new/a-{number}.{ending}");
                    assert_eq!(folder.read(&name), content);
                }
            }
            assert_eq!(folder.names("photos/new").len(), 5);
        }
        // Also if they are looked for one folder above.
        let target = check(
            &folder.0.join("photos"),
            &folder.find().pictures,
            &Search::default(),
        );
        assert_eq!(target.imported, [true, true]);
    }

    #[test]
    fn photos_do_not_get_edits_of_others() {
        let folder = Folder::new("edits");
        folder.write("card/a.ARW", "raw");
        folder.write("photos/new/a.ARW.rawpower.json", "of a deleted photo");
        assert_eq!(folder.import().copied, 1);
        assert_eq!(
            folder.names("photos/new"),
            ["a-2.ARW", "a.ARW.rawpower.json"]
        );
    }

    #[test]
    fn imported_photos_are_recognized() {
        let folder = Folder::new("check");
        for name in ["a", "b", "c"] {
            folder.write(&format!("card/{name}.ARW"), name);
        }
        folder.write("photos/a.ARW", "a");
        folder.write("photos/yesterday/b.ARW", "b");
        folder.write("photos/yesterday/c.ARW", "x");
        let pictures = folder.find().pictures;
        let target = check(&folder.0.join("photos"), &pictures, &Search::default());
        assert!(target.exists);
        assert_eq!(target.imported, [true, true, false]);
        let target = check(&folder.0.join("missing"), &pictures, &Search::default());
        assert_eq!((target.exists, target.imported), (false, vec![false; 3]));
    }

    #[test]
    fn problems_stop_the_import_and_leave_nothing_behind() {
        let folder = Folder::new("problems");
        for name in ["a", "b", "c", "d"] {
            folder.write(&format!("card/{name}.ARW"), name);
        }
        let job = |pictures| Job {
            pictures,
            source: folder.0.join("card"),
            folder: folder.0.join("photos"),
        };
        let wait = |importer: &Importer| {
            while importer.is_running() {
                thread::sleep(Duration::from_millis(1));
            }
            importer.status()
        };
        let pictures = folder.find().pictures;
        // A single one does not stop the others.
        fs::remove_file(folder.0.join("card/b.ARW")).unwrap();
        let status = wait(&Importer::new(&Context::default(), job(pictures.clone())));
        assert_eq!((status.copied, status.failed.len()), (3, 1));
        assert!(!status.is_complete() && status.stopped.is_none());
        assert_eq!(folder.names("photos"), ["a.ARW", "c.ARW", "d.ARW"]);

        fs::remove_dir_all(folder.0.join("card")).unwrap();
        fs::remove_dir_all(folder.0.join("photos")).unwrap();
        let status = wait(&Importer::new(&Context::default(), job(pictures)));
        assert_eq!(status.copied, 0);
        assert!(status.stopped.unwrap().contains("disconnected"));
        assert!(folder.names("photos").is_empty());
    }
}
