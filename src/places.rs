//! The folders the user works with, and the list to switch between them.
//!
//! The library consists of the folder for imports and those the user has added. Nothing is copied
//! or moved for it. Folders are only read when they are shown, and never on the thread of the user
//! interface, as they can be on a disk that sleeps or on a NAS that is switched off.

use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use eframe::egui::{
    Align2, Color32, Context, FontId, Id, Key, Label, Painter, Pos2, Rect, RichText, ScrollArea,
    Sense, Shape, Stroke, Ui, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};
use serde_json::{Value, json};

use crate::{
    archive::Job,
    archive_dialog::valid_pattern,
    file_name, jpeg,
    library::is_raw,
    merged, share,
    symbols::Symbol,
    theme,
    tools::{matches, search_field},
};

const ROW: f32 = 24.0;
const INDENT: f32 = 16.0;
/// The box that marks the archive.
const SYMBOL: f32 = 14.0;
/// How many folders outside of the library are remembered.
const RECENT: usize = 5;
/// The search does not look deeper, and not at more folders in one place.
const MAX_DEPTH: usize = 6;
const MAX_FOLDERS: usize = 50_000;
/// More than anybody reads.
const MAX_FOUND: usize = 60;

/// What is in a folder.
#[derive(Clone, Debug, Default, PartialEq)]
struct Content {
    folders: Vec<PathBuf>,
    has_photos: bool,
}

#[derive(Default)]
struct Listing {
    /// `None` until it is read. Stays while it is read again.
    content: Option<Result<Content, String>>,
    is_loading: bool,
}

/// Folders found for the search, with the place in the library they are in.
struct Finder {
    /// Each with its text for the search.
    folders: Vec<(PathBuf, String)>,
    /// `None` once all are found.
    results: Option<mpsc::Receiver<Vec<(PathBuf, String)>>>,
}

/// What the user has chosen in the list.
#[derive(Clone, Debug, PartialEq)]
pub enum Choice {
    Open(PathBuf),
    /// With the dialog of the system.
    Other,
    /// To the archive, or back from there.
    Move(PathBuf),
}

pub struct Places {
    /// The folder for imports, which is part of the library.
    pub new_photos: Option<PathBuf>,
    /// The others in the library.
    folders: Vec<PathBuf>,
    /// Opened last outside of the library, the latest first.
    recent: Vec<PathBuf>,
    /// Where these are saved.
    file: Option<PathBuf>,
    listings: HashMap<PathBuf, Listing>,
    sender: mpsc::Sender<(PathBuf, Result<Content, String>)>,
    results: mpsc::Receiver<(PathBuf, Result<Content, String>)>,
    unfolded: HashSet<PathBuf>,
    /// A folder that was clicked before it was known what is in it.
    clicked: Option<PathBuf>,
    search: String,
    finder: Option<Finder>,
    /// Typed in the settings.
    pub address: String,
    /// The same for the archive.
    pub archive_address: String,
    /// Where finished folders go. It is part of the library.
    pub archive: Option<PathBuf>,
    /// The names of folders in it, see `archive::place`.
    pub pattern: String,
    /// The folder that is being moved. Kept in case the app is closed.
    pub moving: Option<Job>,
}

impl Places {
    /// Uses the folders from `file`, and saves changes there.
    pub fn new(file: Option<PathBuf>) -> Self {
        let json = file.as_ref().and_then(|file| fs::read(file).ok());
        let json: Option<Value> = json.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let list = |key: &str| -> Vec<PathBuf> {
            let list = json.as_ref().and_then(|json| json.get(key)?.as_array());
            let texts = list.into_iter().flatten().filter_map(Value::as_str);
            texts.filter_map(share::parse).collect()
        };
        let folder = |json: &Value, key: &str| share::parse(json.get(key)?.as_str()?);
        let job = |json: &Value| {
            Some(Job {
                from: folder(json, "from")?,
                to: folder(json, "to")?,
                root: folder(json, "root")?,
                // Older versions always moved them.
                with_rejected: json
                    .get("with_rejected")
                    .and_then(Value::as_bool)
                    .unwrap_or(true),
                is_removing: json.get("is_removing")?.as_bool()?,
            })
        };
        let json = json.as_ref();
        let pattern = json.and_then(|json| json.get("pattern")?.as_str());
        let (sender, results) = mpsc::channel();
        Self {
            archive: json.and_then(|json| folder(json, "archive")),
            pattern: valid_pattern(pattern.unwrap_or_default()),
            moving: json.and_then(|json| job(json.get("moving")?)),
            archive_address: String::new(),
            new_photos: None,
            folders: list("folders"),
            recent: list("recent"),
            file,
            listings: HashMap::new(),
            sender,
            results,
            unfolded: HashSet::new(),
            clicked: None,
            search: String::new(),
            finder: None,
            address: String::new(),
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        // Shares by their address, as their path depends on the user. Paths that are not valid
        // Unicode are only known until the app closes.
        let list = |paths: &[PathBuf]| -> Vec<String> {
            let valid = paths.iter().filter(|path| path.to_str().is_some());
            valid.map(|path| share::display(path)).collect()
        };
        let text = |path: &Path| path.to_str().map(|_| share::display(path));
        let moving = self.moving.as_ref().map(|job| {
            json!({
                "from": text(&job.from),
                "to": text(&job.to),
                "root": text(&job.root),
                "with_rejected": job.with_rejected,
                "is_removing": job.is_removing,
            })
        });
        let json = json!({
            "folders": list(&self.folders),
            "recent": list(&self.recent),
            "archive": self.archive.as_deref().and_then(text),
            "pattern": self.pattern,
            "moving": moving,
        });
        let write = || -> io::Result<()> {
            if let Some(folder) = file.parent() {
                fs::create_dir_all(folder)?;
            }
            // Replaced in one step, so that a crash cannot leave half of it.
            let temporary = file.with_extension("tmp");
            fs::write(&temporary, format!("{json:#}\n"))?;
            fs::rename(&temporary, file)
        };
        write().map_err(|error| format!("Could not save the list of folders: {error}"))
    }

    /// The folders of the library.
    fn tops(&self) -> Vec<PathBuf> {
        let mut tops: Vec<PathBuf> = self.new_photos.iter().cloned().collect();
        for folder in self.archive.iter().chain(&self.folders) {
            if !tops.contains(folder) {
                tops.push(folder.clone());
            }
        }
        tops
    }

    /// Those the user has added.
    pub fn folders(&self) -> &[PathBuf] {
        &self.folders
    }

    /// Whether this folder is in the archive, but not the archive itself.
    pub fn is_archived(&self, folder: &Path) -> bool {
        (self.archive.as_ref()).is_some_and(|top| folder != top && folder.starts_with(top))
    }

    /// Changes where the archive is. Nothing is moved, and the old one stays in the library.
    pub fn set_archive(&mut self, archive: Option<PathBuf>) -> Result<(), String> {
        if let (Some(archive), Some(new)) = (&archive, &self.new_photos)
            && new.starts_with(archive)
        {
            return Err("The folder for new photos cannot be in the archive".to_owned());
        }
        let old = std::mem::replace(&mut self.archive, archive);
        if let Some(old) = old
            && !self.tops().contains(&old)
        {
            self.folders.insert(0, old);
        }
        if let Some(archive) = self.archive.clone() {
            self.folders.retain(|folder| *folder != archive);
            self.recent.retain(|recent| !recent.starts_with(&archive));
            self.unfolded.insert(archive);
        }
        self.finder = None;
        self.save()
    }

    /// A folder has a new place.
    pub fn moved(&mut self, from: &Path, to: &Path) -> Result<(), String> {
        self.recent.retain(|recent| !recent.starts_with(from));
        for folder in &mut self.folders {
            if let Ok(inside) = folder.strip_prefix(from) {
                *folder = to.join(inside);
            }
        }
        self.unfolded.retain(|folder| !folder.starts_with(from));
        self.listings.clear();
        self.finder = None;
        self.save()
    }

    /// Adds a folder to the library.
    pub fn add(&mut self, folder: PathBuf) -> Result<(), String> {
        if self.tops().contains(&folder) {
            return Ok(());
        }
        self.recent.retain(|recent| !recent.starts_with(&folder));
        self.unfolded.insert(folder.clone());
        self.folders.push(folder);
        self.finder = None;
        self.save()
    }

    /// Takes a folder out of the library. Nothing is deleted.
    pub fn remove(&mut self, folder: &Path) -> Result<(), String> {
        self.folders.retain(|known| known != folder);
        self.finder = None;
        self.save()
    }

    /// Remembers a folder that could be opened, if the library does not have it.
    pub fn opened(&mut self, folder: &Path) -> Result<(), String> {
        if self.tops().iter().any(|top| folder.starts_with(top))
            || self.recent.first().is_some_and(|first| first == folder)
        {
            return Ok(());
        }
        self.recent.retain(|recent| recent != folder);
        self.recent.insert(0, folder.to_owned());
        self.recent.truncate(RECENT);
        self.save()
    }

    /// Call it when the list opens. Reads again what it shows, as folders may be new.
    pub fn refresh(&mut self, ctx: &Context, current: Option<&Path>) {
        self.search.clear();
        self.finder = None;
        self.clicked = None;
        let tops = self.tops();
        if let [top] = tops.as_slice() {
            self.unfolded.insert(top.clone());
        }
        // Shows the current folder.
        for top in &tops {
            if let Some(current) = current.filter(|current| current.starts_with(top)) {
                let parents = current.ancestors().skip(1);
                let inside = parents.take_while(|parent| parent.starts_with(top));
                self.unfolded.extend(inside.map(Path::to_owned));
            }
        }
        for folder in tops
            .iter()
            .chain(&self.unfolded)
            .cloned()
            .collect::<HashSet<_>>()
        {
            self.request(ctx, &folder);
        }
    }

    fn request(&mut self, ctx: &Context, folder: &Path) {
        let listing = self.listings.entry(folder.to_owned()).or_default();
        if listing.is_loading {
            return;
        }
        listing.is_loading = true;
        let (sender, ctx, folder) = (self.sender.clone(), ctx.clone(), folder.to_owned());
        thread::spawn(move || {
            let content = read(&folder);
            // Fails only when the app is closing.
            let _ = sender.send((folder, content));
            ctx.request_repaint();
        });
    }

    fn receive(&mut self) -> Option<Choice> {
        let mut choice = None;
        while let Ok((folder, content)) = self.results.try_recv() {
            if self.clicked.as_ref() == Some(&folder) {
                self.clicked = None;
                choice = self.open_or_unfold(&folder, &content);
            }
            let listing = self.listings.entry(folder).or_default();
            listing.content = Some(content);
            listing.is_loading = false;
        }
        if let Some(finder) = &mut self.finder
            && let Some(results) = &finder.results
        {
            loop {
                match results.try_recv() {
                    Ok(folders) => finder.folders.extend(folders),
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        finder.results = None;
                        break;
                    }
                }
            }
        }
        choice
    }

    /// A folder that only has other folders in it unfolds, as it would be an empty place.
    fn open_or_unfold(
        &mut self,
        folder: &Path,
        content: &Result<Content, String>,
    ) -> Option<Choice> {
        if let Ok(content) = content
            && !content.has_photos
            && !content.folders.is_empty()
        {
            if !self.unfolded.remove(folder) {
                self.unfolded.insert(folder.to_owned());
            }
            return None;
        }
        // If it cannot be read, the panel tells why.
        Some(Choice::Open(folder.to_owned()))
    }

    fn click(&mut self, ctx: &Context, folder: &Path) -> Option<Choice> {
        let content = self.listings.get(folder).and_then(|l| l.content.clone());
        if let Some(Ok(_)) = &content {
            return self.open_or_unfold(folder, &content?);
        }
        self.clicked = Some(folder.to_owned());
        self.request(ctx, folder);
        None
    }

    /// The list of all places. `shortcut` opens another folder.
    pub fn list(
        &mut self,
        ui: &mut Ui,
        current: Option<&Path>,
        can_open: bool,
        shortcut: &str,
    ) -> Option<Choice> {
        let mut choice = self.receive();
        ui.spacing_mut().item_spacing.y = 0.0;
        let id = Id::new("places search");
        search_field(ui, &mut self.search, id, "Find a folder");
        ui.add_space(6.0);
        let searching = !self.search.trim().is_empty();
        let height = (ui.ctx().content_rect().height() * 0.65).max(160.0);
        ScrollArea::vertical()
            .max_height(height)
            .id_salt(searching)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let chosen = match searching {
                    true => self.found(ui, current),
                    false => self.tree(ui, current),
                };
                choice = choice.take().or(chosen);
            });
        ui.separator();
        ui.add_enabled_ui(can_open, |ui| {
            let row = Row {
                name: "Open other folder…",
                note: shortcut,
                ..Default::default()
            };
            if row.show(ui).clicked {
                choice = Some(Choice::Other);
            }
        });
        choice
    }

    fn tree(&mut self, ui: &mut Ui, current: Option<&Path>) -> Option<Choice> {
        let mut choice = None;
        heading(ui, "Folders");
        for top in self.tops() {
            choice = choice.or(self.branch(ui, &top, 0, current));
        }
        if !self.recent.is_empty() {
            heading(ui, "Recent");
        }
        for folder in self.recent.clone() {
            let path = share::display(&folder);
            let row = Row {
                name: &share::name(&folder),
                hover: &path,
                is_current: current == Some(&*folder),
                button: Some(RowButton::Add),
                ..Default::default()
            };
            let done = row.show(ui);
            if done.button {
                // Told by the next change, if it still fails then.
                let _ = self.add(folder.clone());
                self.request(ui.ctx(), &folder);
            } else if done.clicked {
                choice = Some(Choice::Open(folder));
            }
        }
        choice
    }

    /// A folder, and those inside if it is unfolded.
    fn branch(
        &mut self,
        ui: &mut Ui,
        folder: &Path,
        depth: usize,
        current: Option<&Path>,
    ) -> Option<Choice> {
        let is_unfolded = self.unfolded.contains(folder);
        let listing = self.listings.get(folder);
        let is_loading = listing.is_some_and(|listing| listing.is_loading);
        let content = listing.and_then(|listing| listing.content.as_ref());
        let has_failed = matches!(content, Some(Err(_)));
        let folders = match content {
            Some(Ok(content)) => content.folders.clone(),
            _ => Vec::new(),
        };
        let may_unfold = !matches!(content, Some(Ok(content)) if content.folders.is_empty());
        let error = match content {
            Some(Err(error)) => format!("\n{error}"),
            _ => String::new(),
        };
        // Those inside need no mark, as they are below it.
        let is_archive = self.archive.as_deref() == Some(folder);
        let row = Row {
            name: &match depth {
                0 => share::name(folder),
                _ => file_name(folder),
            },
            hover: &(share::display(folder) + &error),
            note: match has_failed {
                true if share::is_connected_on_demand(folder) => "not connected",
                true => "not found",
                false if is_loading && content.is_none() => "…",
                false if is_archive => "Archive",
                false => "",
            },
            depth,
            arrow: may_unfold.then_some(is_unfolded),
            is_current: current == Some(folder),
            is_dim: has_failed,
            is_archive,
            button: match self.is_archived(folder) {
                // One folder at a time, and never a whole place of the library.
                _ if self.moving.is_some() || self.tops().iter().any(|top| top == folder) => None,
                true => Some(RowButton::MoveBack),
                false => Some(RowButton::Archive),
            },
        };
        let done = row.show(ui);
        let mut choice = None;
        if done.button {
            choice = Some(Choice::Move(folder.to_owned()));
        } else if done.arrow {
            if is_unfolded {
                self.unfolded.remove(folder);
            } else {
                self.unfolded.insert(folder.to_owned());
                self.request(ui.ctx(), folder);
            }
        } else if done.clicked {
            choice = self.click(ui.ctx(), folder);
        }
        if is_unfolded {
            for folder in folders {
                choice = choice.or(self.branch(ui, &folder, depth + 1, current));
            }
        }
        choice
    }

    /// Folders with this name anywhere in the library.
    fn found(&mut self, ui: &mut Ui, current: Option<&Path>) -> Option<Choice> {
        if self.finder.is_none() {
            self.finder = Some(Finder::new(ui.ctx(), self.tops()));
        }
        let finder = self.finder.as_ref()?;
        let recent = self.recent.iter().map(|path| (path, share::name(path)));
        let known = finder
            .folders
            .iter()
            .map(|(path, text)| (path, text.clone()));
        let words = self.search.to_lowercase();
        let mut found: Vec<(PathBuf, String)> = known
            .chain(recent)
            .filter(|(path, text)| {
                // One word has to be in the name itself. Otherwise, all folders inside of a
                // match would be found, too.
                let name = file_name(path).to_lowercase();
                matches(text, &self.search) && words.split_whitespace().any(|w| name.contains(w))
            })
            .map(|(path, text)| (path.clone(), text))
            .collect();
        let count = found.len();
        found.sort_by_cached_key(|(path, _)| order(path));
        found.truncate(MAX_FOUND);
        let is_searching = finder.results.is_some();
        // The text field has just lost the focus to it.
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        let mut choice = None;
        for (i, (path, text)) in found.iter().enumerate() {
            let parent = Path::new(text).parent().map(|p| p.display().to_string());
            let is_archived = self.is_archived(path);
            let row = Row {
                name: &share::name(path),
                note: parent.as_deref().unwrap_or_default(),
                hover: &match is_archived {
                    true => share::display(path) + "\nIn the archive",
                    false => share::display(path),
                },
                is_archive: is_archived || self.archive.as_ref() == Some(path),
                is_current: current == Some(path),
                ..Default::default()
            };
            if row.show(ui).clicked || enter && i == 0 {
                choice = Some(Choice::Open(path.clone()));
            }
        }
        let message = match count {
            _ if is_searching => "Searching…".to_owned(),
            0 => "No folder with this name".to_owned(),
            _ if count > MAX_FOUND => format!("{} more", count - MAX_FOUND),
            _ => return choice,
        };
        ui.add_space(4.0);
        ui.label(RichText::new(message).color(theme::text_dim()));
        choice
    }

    /// Whether everything asked for is read.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        !self.listings.values().any(|listing| listing.is_loading)
            && !(self.finder.as_ref()).is_some_and(|finder| finder.results.is_some())
    }
}

impl Finder {
    fn new(ctx: &Context, tops: Vec<PathBuf>) -> Self {
        let (sender, results) = mpsc::channel();
        // One thread for each, as one of them may be on a slow disk.
        for top in tops {
            let (sender, ctx) = (sender.clone(), ctx.clone());
            thread::spawn(move || {
                find(&top, &sender, &ctx);
                drop(sender);
                ctx.request_repaint();
            });
        }
        Self {
            folders: Vec::new(),
            results: Some(results),
        }
    }
}

/// Sends all folders in a place, those further up first.
fn find(top: &Path, sender: &mpsc::Sender<Vec<(PathBuf, String)>>, ctx: &Context) {
    let text = |path: &Path| {
        let inside = path.strip_prefix(top).unwrap_or(path);
        let text = Path::new(&share::name(top)).join(inside);
        text.display().to_string()
    };
    if share::connect(top).is_err()
        || sender
            .send(vec![(top.to_owned(), share::name(top))])
            .is_err()
    {
        return;
    }
    let mut waiting = VecDeque::from([(top.to_owned(), 1)]);
    let mut count = 0;
    while let Some((folder, depth)) = waiting.pop_front() {
        let Ok(entries) = fs::read_dir(&folder) else {
            continue;
        };
        // Without links, as they could lead around in circles.
        let folders: Vec<PathBuf> = entries
            .flatten()
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| entry.path())
            .filter(|path| !is_internal(path))
            .collect();
        count += folders.len();
        if folders.is_empty() {
            continue;
        }
        if depth < MAX_DEPTH {
            waiting.extend(folders.iter().map(|folder| (folder.clone(), depth + 1)));
        }
        let found = folders.into_iter().map(|path| {
            let text = text(&path);
            (path, text)
        });
        // Fails if the list was closed.
        if sender.send(found.collect()).is_err() || count > MAX_FOLDERS {
            return;
        }
        ctx.request_repaint();
    }
}

/// Folders that belong to the system, a NAS or another app.
fn is_internal(path: &Path) -> bool {
    let name = file_name(path);
    let extension = path.extension().and_then(|extension| extension.to_str());
    name.starts_with(['.', '@', '#', '$'])
        || ["System Volume Information", "lost+found", "CaptureOne"].contains(&&*name)
        || extension.is_some_and(|ext| ["lrdata", "cocatalog"].contains(&&*ext.to_lowercase()))
}

fn read(folder: &Path) -> Result<Content, String> {
    share::connect(folder)?;
    let entries = fs::read_dir(folder).map_err(|error| error.to_string())?;
    let mut content = Content::default();
    for entry in entries.flatten() {
        let path = entry.path();
        let is_folder = match entry.file_type() {
            Ok(kind) if kind.is_symlink() => path.is_dir(),
            Ok(kind) => kind.is_dir(),
            Err(_) => false,
        };
        if is_folder {
            if !is_internal(&path) {
                content.folders.push(path);
            }
        } else if !file_name(&path).starts_with('.') {
            content.has_photos |= is_raw(&path) || jpeg::is_jpeg(&path) || merged::is_merged(&path);
        }
    }
    content.folders.sort_by_cached_key(|path| order(path));
    Ok(content)
}

/// Folders that start with a year or a date come first, the latest of them at the top.
fn order(path: &Path) -> (bool, std::cmp::Reverse<String>, String) {
    let name = file_name(path).to_lowercase();
    let is_dated = name.starts_with(|c: char| c.is_ascii_digit());
    let (dated, other) = match is_dated {
        true => (name, String::new()),
        false => (String::new(), name),
    };
    (!is_dated, std::cmp::Reverse(dated), other)
}

fn heading(ui: &mut Ui, text: &str) {
    ui.add_space(6.0);
    let text = RichText::new(text).size(11.0).color(theme::text_dim());
    ui.add(Label::new(text).selectable(false));
    ui.add_space(2.0);
}

/// A line of the list.
#[derive(Default)]
struct Row<'a> {
    name: &'a str,
    /// At the right.
    note: &'a str,
    hover: &'a str,
    depth: usize,
    /// Whether it is unfolded, if it can be.
    arrow: Option<bool>,
    is_current: bool,
    is_dim: bool,
    /// Marks it with a box.
    is_archive: bool,
    /// At the right.
    button: Option<RowButton>,
}

#[derive(Clone, Copy, PartialEq)]
enum RowButton {
    Add,
    Archive,
    MoveBack,
}

impl RowButton {
    fn name(self) -> &'static str {
        match self {
            Self::Add => "Add to library",
            Self::Archive => "Move to archive…",
            Self::MoveBack => "Move back to this computer…",
        }
    }
}

/// Marks the archive and folders in it. Returns the width it needs before a name.
pub fn archive_symbol(painter: &Painter, left: Pos2, color: Color32) -> f32 {
    let center = left + vec2(SYMBOL / 2.0, 0.0);
    let rect = Rect::from_center_size(center, Vec2::splat(SYMBOL));
    Symbol::Archive.paint(painter, rect, color);
    SYMBOL + 6.0
}

/// A box with an arrow into it, or out of it if `direction` is -1.
fn box_symbol(painter: &Painter, center: Pos2, color: Color32, direction: f32) {
    let stroke = Stroke::new(1.3_f32, color);
    let points = [(-5.5, 0.5), (-5.5, 5.5), (5.5, 5.5), (5.5, 0.5)];
    let points = points.map(|(x, y)| center + vec2(x, y)).to_vec();
    painter.add(Shape::line(points, stroke));
    let middle = center - vec2(0.0, 2.0);
    let tip = middle + vec2(0.0, 4.0 * direction);
    painter.line_segment([middle - vec2(0.0, 4.0 * direction), tip], stroke);
    let wings = [-3.0, 0.0, 3.0].map(|x: f32| tip + vec2(x, -x.abs() * direction));
    painter.add(Shape::line(wings.to_vec(), stroke));
}

/// What was clicked.
#[derive(Default)]
struct Clicked {
    clicked: bool,
    arrow: bool,
    button: bool,
}

impl Row<'_> {
    fn show(self, ui: &mut Ui) -> Clicked {
        let size = vec2(ui.available_width(), ROW);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let enabled = ui.is_enabled();
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::Button, enabled, self.is_current, self.name)
        });
        let left = rect.left() + 4.0 + self.depth as f32 * INDENT;
        let mut done = Clicked::default();
        let mut right = rect.right() - 6.0;
        let is_hovered = response.hovered() || response.has_focus();
        let fill = match (self.is_current, is_hovered) {
            (true, _) => Some(theme::accent().gamma_multiply(0.35)),
            (false, true) => Some(theme::outline()),
            _ => None,
        };
        if let Some(fill) = fill {
            ui.painter().rect_filled(rect, 4.0, fill);
        }
        let dim = theme::text_dim();
        if let Some(is_unfolded) = self.arrow {
            let area = rect.with_max_x(left + 16.0);
            let arrow = ui.interact(area, response.id.with("arrow"), Sense::click());
            arrow.widget_info(|| {
                let action = if is_unfolded { "Fold" } else { "Unfold" };
                WidgetInfo::labeled(
                    WidgetType::Button,
                    enabled,
                    format!("{action}: {}", self.name),
                )
            });
            let color = match arrow.hovered() {
                true => theme::text(),
                false => dim,
            };
            let symbol = if is_unfolded { "⏷" } else { "⏵" };
            let center = pos2(left + 7.0, rect.center().y);
            let font = FontId::proportional(12.0);
            (ui.painter()).text(center, Align2::CENTER_CENTER, symbol, font, color);
            done.arrow = arrow.clicked();
        }
        // Moving is rare, so it does not fill the list with buttons.
        let is_shown = self.button == Some(RowButton::Add)
            || self.is_current
            || response.has_focus()
            || ui.rect_contains_pointer(rect);
        if let Some(kind) = self.button {
            let name = kind.name();
            let area = rect.with_min_x(rect.right() - ROW);
            let button = ui.interact(area, response.id.with("button"), Sense::click());
            button.widget_info(|| {
                WidgetInfo::labeled(
                    WidgetType::Button,
                    enabled,
                    format!("{name}: {}", self.name),
                )
            });
            let color = match button.hovered() {
                true => theme::text(),
                false => dim,
            };
            if is_shown || button.has_focus() {
                match kind {
                    RowButton::Add => {
                        let font = FontId::proportional(16.0);
                        let center = area.center();
                        (ui.painter()).text(center, Align2::CENTER_CENTER, "+", font, color);
                    }
                    RowButton::Archive => box_symbol(ui.painter(), area.center(), color, 1.0),
                    RowButton::MoveBack => box_symbol(ui.painter(), area.center(), color, -1.0),
                }
                right = area.left();
            }
            done.button = button.on_hover_text(name).clicked();
        }
        // The name is more important, but should not push the note out completely.
        let text = |text: &str, size, color, width: f32| {
            let mut job = eframe::egui::text::LayoutJob::simple_singleline(
                text.to_owned(),
                FontId::proportional(size),
                color,
            );
            job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(width.max(0.0));
            ui.painter().layout_job(job)
        };
        let mut start = left + 18.0;
        let color = match self.is_dim || !enabled {
            true => dim,
            false => theme::text(),
        };
        if self.is_archive {
            start += archive_symbol(ui.painter(), pos2(start, rect.center().y), dim);
        }
        let full = text(self.name, 14.0, color, f32::INFINITY).size().x;
        let room = right - start;
        if !self.note.is_empty() {
            let width = (room - full - 10.0).max(room * 0.35);
            let note = text(self.note, 11.0, dim, width);
            right -= note.size().x;
            let top = rect.center().y - note.size().y / 2.0;
            ui.painter().galley(pos2(right, top), note, dim);
            right -= 8.0;
        }
        let name = text(self.name, 14.0, color, right - start);
        let top = rect.center().y - name.size().y / 2.0;
        ui.painter().galley(pos2(start, top), name, color);
        done.clicked = response.clicked() && !done.arrow && !done.button;
        if !self.hover.is_empty() {
            response.on_hover_text(self.hover);
        }
        done
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder(name: &str) -> PathBuf {
        let id = std::process::id();
        std::env::temp_dir().join(format!("raw-power-places-{name}-{id}"))
    }

    #[test]
    fn folders_are_kept_and_recent_ones_are_limited() {
        let folder = folder("kept");
        let file = folder.join("new/places.json");
        let mut places = Places::new(Some(file.clone()));
        places.new_photos = Some(folder.join("Pictures"));
        for i in 0..7 {
            places.opened(&folder.join(format!("other/{i}"))).unwrap();
        }
        // These are in the library already.
        places.opened(&folder.join("Pictures/Trip")).unwrap();
        places.add(folder.join("Pictures")).unwrap();
        places.opened(&folder.join("other/4")).unwrap();
        let recent = [4, 6, 5, 3, 2].map(|i| folder.join(format!("other/{i}")));
        assert_eq!(places.recent, recent);
        places.add(folder.join("Archive")).unwrap();
        places.add(folder.join("Archive")).unwrap();
        // It has the recent one.
        places.add(folder.join("other/5")).unwrap();

        let mut again = Places::new(Some(file.clone()));
        assert_eq!(again.folders, places.folders);
        assert_eq!(
            again.folders,
            [folder.join("Archive"), folder.join("other/5")]
        );
        assert_eq!(again.recent.len(), 4);
        again.remove(&folder.join("Archive")).unwrap();
        assert_eq!(
            Places::new(Some(file.clone())).folders,
            [folder.join("other/5")]
        );
        fs::write(&file, "{").unwrap();
        assert!(Places::new(Some(file)).folders.is_empty());
        fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn folders_are_read_in_order() {
        let folder = folder("read");
        for name in [
            "2024",
            "2026 - Trip",
            "2025 - Trip",
            "Zoo",
            "animals",
            ".git",
            "@eaDir",
            "CaptureOne",
        ] {
            fs::create_dir_all(folder.join(name)).unwrap();
        }
        fs::write(folder.join("notes.txt"), "").unwrap();
        let content = read(&folder).unwrap();
        let names: Vec<String> = content.folders.iter().map(|path| file_name(path)).collect();
        assert_eq!(
            names,
            ["2026 - Trip", "2025 - Trip", "2024", "animals", "Zoo"]
        );
        assert!(!content.has_photos);
        fs::write(folder.join("a.ARW"), "").unwrap();
        assert!(read(&folder).unwrap().has_photos);
        assert!(read(&folder.join("missing")).is_err());
        fs::remove_dir_all(folder).unwrap();
    }
}
