//! The panel with the opened folder and its grid of thumbnails.

use std::{
    collections::{BTreeSet, HashMap, HashSet},
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

use eframe::egui::{
    Align, Align2, Button, Color32, Context, FontId, Layout, Painter, Popup, PopupCloseBehavior,
    Rect, Response, RichText, ScrollArea, Sense, Shape, Stroke, StrokeKind, TextureHandle,
    TextureOptions, Ui, WidgetInfo, WidgetType, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};

use crate::{
    COPY, EXPORT, MERGE, PASTE, PASTE_MORE,
    copies::{self, Fetcher},
    file_name,
    glide::Glide,
    gpu::Renderer,
    groups::{Grouping, Groups},
    jpeg, merged,
    places::{self, Choice, Places},
    share,
    sidecar::{self, MAX_STARS, Mark},
    symbols::Symbol,
    theme,
    thumbnails::{Thumbnail, Thumbnails},
    variants,
};

/// Columns are added or removed to keep cells near this width.
const CELL_WIDTH: f32 = 130.0;
const GAP: f32 = 8.0;
/// From this width on, there is room for all buttons in one row.
const WIDE: f32 = 264.0;
/// From this width on, the number of photos fits next to the filter and the groups.
const ONE_ROW: f32 = 280.0;
const NAME_HEIGHT: f32 = 20.0;
/// Of each line in the title above a group.
const TITLE_LINE: f32 = 17.0;
/// Between a title and its photos.
const TITLE_GAP: f32 = 5.0;
/// Between groups, in addition to `GAP`.
const GROUP_SPACE: f32 = 16.0;
/// Between the box around a group and its photos.
const BOX_MARGIN: f32 = 6.0;
/// How much faster than the fingers on a touchpad the photos move. A notch of the mouse
/// wheel is then about one row.
pub const SCROLL_SPEED: f32 = 3.0;
/// Uploading more at once could make scrolling stutter.
const UPLOADS_PER_FRAME: usize = 48;
/// How many screens around the visible one are loaded, and kept.
const LOAD_SCREENS: usize = 2;
const KEEP_SCREENS: usize = 5;

enum Cell {
    Empty,
    Ready(TextureHandle),
    Failed,
}

pub type Scan = Result<Vec<(PathBuf, Mark)>, String>;

/// What the button with the name of the folder says without one.
pub const NO_FOLDER: &str = "Choose a folder";
/// The list of places.
const PLACES: &str = "places";

/// Which photos are shown.
#[derive(Clone, Copy, Default, PartialEq)]
struct Filter {
    /// `None` for all photos, 0 for those without a rating.
    stars: Option<u8>,
    /// Hides photos with more stars, too.
    exact: bool,
    rejected: bool,
}

impl Filter {
    fn shows(self, mark: Mark) -> bool {
        let stars = match self.stars {
            None => true,
            Some(stars) if stars == 0 || self.exact => mark.stars == stars,
            Some(stars) => mark.stars >= stars,
        };
        stars && (self.rejected || !mark.rejected)
    }

    fn name(self) -> String {
        match self.stars {
            None => "Filter".to_owned(),
            Some(0) => "Unrated".to_owned(),
            Some(stars) if self.exact || stars == MAX_STARS => format!("★ {stars}"),
            Some(stars) => format!("★ {stars}+"),
        }
    }
}

/// Photos in the grid that start in a new row.
struct Section {
    /// Positions in `shown`.
    range: Range<usize>,
    /// Whether these photos get a box, as they are similar.
    is_boxed: bool,
    /// The photos the title above this section is for. They can be in several sections.
    title: Option<Range<usize>>,
}

/// A row of photos in the grid.
struct Row {
    /// Positions in `shown`.
    range: Range<usize>,
    top: f32,
}

/// What the user did with a photo in the grid.
enum Clicked {
    Select,
    /// Adds the photo to the selected ones, or removes it.
    Toggle,
    /// Selects all photos up to this one.
    Extend,
    /// Opens the menu.
    Menu,
    Rate(u8),
    Reject(bool),
    Merge,
    SelectSimilar,
    Edits(EditsRequest),
    Export,
}

/// What to do with the edits of the selected photo.
#[derive(Clone, Copy, PartialEq)]
pub enum EditsRequest {
    Copy,
    Paste,
    /// To several photos.
    PasteMore,
    Reset,
    /// Copies them to a new variant.
    Variant,
}

pub struct Library {
    pub places: Places,
    /// Whether the list of places was open on the previous frame.
    places_open: bool,
    folder: Option<PathBuf>,
    /// Set when a folder could be read, until somebody asks.
    opened: Option<PathBuf>,
    /// Set while a folder is opened that may be gone, and is no loss then.
    is_optional: bool,
    folder_id: u64,
    photos: Arc<Vec<PathBuf>>,
    /// Ratings of all photos.
    marks: Vec<Mark>,
    /// The photos that pass the filter, in ascending order.
    shown: Vec<usize>,
    filter: Filter,
    /// Whether rating a photo with the keyboard moves on to the next one.
    pub advance: bool,
    pub grouping: Grouping,
    /// `None` until all photos are compared.
    groups: Option<Groups>,
    /// Photos with their previous ratings, the latest change last. A change can be for several.
    undo: Vec<Vec<(usize, Mark)>>,
    /// The same for what was taken back.
    redo: Vec<Vec<(usize, Mark)>>,
    /// Ratings changed since the start. Files may not be up to date yet.
    changed: HashMap<PathBuf, Mark>,
    /// Set when the user wants to move the rejected photos to the trash.
    trash_requested: bool,
    /// Set when the user wants to open the settings.
    settings_requested: bool,
    /// Set when the user wants to import photos.
    import_requested: bool,
    /// Set when the user chose this in the menu of a photo.
    edits_request: Option<EditsRequest>,
    /// Set when the user wants to export the selected photo.
    export_requested: bool,
    /// Set when the user wants to merge the selected photos.
    merge_requested: bool,
    /// Whether there are copied edits.
    pub can_paste: bool,
    /// Changed ratings that were not passed on for saving yet.
    unsaved: Vec<(PathBuf, Mark)>,
    cells: Vec<Cell>,
    /// Cells that may hold a texture, in ascending order.
    kept: Vec<usize>,
    /// Also tells the folder, as it could be one of a photo.
    scan: Option<mpsc::Receiver<(PathBuf, Scan)>>,
    error: Option<String>,
    thumbnails: Thumbnails,
    /// Copies the photos to this computer if they are in the network.
    fetcher: Option<Fetcher>,
    /// The photo in the main view.
    selected: Option<usize>,
    /// If several photos are selected, all of them, including that one.
    chosen: BTreeSet<usize>,
    /// Photo to select once the folder is read.
    select_after_scan: Option<PathBuf>,
    scroll_to_selected: bool,
    /// The first photo on screen, and how far below the upper edge it starts.
    first_visible: Option<(usize, f32)>,
    /// Set when the rows change, but the user should still see the same photos.
    keep_place: bool,
    glide: Glide,
    columns: usize,
}

impl Library {
    pub fn new(ctx: &Context, cache: Option<PathBuf>, renderer: Option<Renderer>) -> Self {
        Self {
            places: Places::new(None),
            places_open: false,
            folder: None,
            opened: None,
            is_optional: false,
            folder_id: 0,
            photos: Arc::default(),
            marks: Vec::new(),
            shown: Vec::new(),
            filter: Filter::default(),
            advance: true,
            grouping: Grouping::default(),
            groups: None,
            undo: Vec::new(),
            redo: Vec::new(),
            changed: HashMap::new(),
            trash_requested: false,
            settings_requested: false,
            import_requested: false,
            edits_request: None,
            export_requested: false,
            merge_requested: false,
            can_paste: false,
            unsaved: Vec::new(),
            cells: Vec::new(),
            kept: Vec::new(),
            scan: None,
            error: None,
            thumbnails: Thumbnails::new(ctx, cache, renderer),
            fetcher: None,
            selected: None,
            chosen: BTreeSet::new(),
            select_after_scan: None,
            scroll_to_selected: false,
            first_visible: None,
            keep_place: false,
            glide: Glide::default(),
            columns: 1,
        }
    }

    pub fn selected_path(&self) -> Option<&Path> {
        self.photos.get(self.selected?).map(PathBuf::as_path)
    }

    /// The selected photo and those around it, the most likely next ones first.
    pub fn nearby_paths(&self) -> Vec<PathBuf> {
        [0, 1, -1, 2, 3, 4]
            .into_iter()
            .filter_map(|offset| self.neighbour(offset))
            .map(|index| self.photos[index].clone())
            .collect()
    }

    /// The thumbnail of the selected photo, if it is loaded.
    pub fn selected_thumbnail(&self) -> Option<&TextureHandle> {
        match self.cells.get(self.selected?)? {
            Cell::Ready(texture) => Some(texture),
            _ => None,
        }
    }

    /// Opens a folder, or the folder of a photo. Whether it is there is only found out in the
    /// background, as this can take long on a network. If it is gone and `is_optional`, no folder
    /// is open afterwards.
    pub fn open(&mut self, ctx: &Context, path: PathBuf, is_optional: bool) {
        let is_photo = is_raw(&path) || jpeg::is_jpeg(&path) || merged::is_merged(&path);
        let (folder, select) = match path.parent() {
            Some(folder) if is_photo => (folder.to_owned(), Some(path)),
            _ => (path, None),
        };
        self.set_photos(Vec::new());
        self.error = None;
        self.opened = None;
        self.is_optional = is_optional;
        self.select_after_scan = select;
        self.folder = Some(folder.clone());
        let (sender, receiver) = mpsc::channel();
        self.scan = Some(receiver);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let result = share::connect(&folder);
            let folder = match folder.parent() {
                // Some other file.
                Some(parent) if folder.is_file() => parent.to_owned(),
                _ => folder,
            };
            let result = result.and_then(|()| scan(&folder));
            // Fails only if another folder was opened in the meantime.
            let _ = sender.send((folder, result));
            ctx.request_repaint();
        });
    }

    /// Shows no folder any more.
    pub fn close(&mut self) {
        self.set_photos(Vec::new());
        (self.folder, self.scan, self.opened) = (None, None, None);
        (self.error, self.select_after_scan) = (None, None);
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// The photos in this folder are gone. Others with the same paths may follow.
    pub fn forget(&mut self, folder: &Path) {
        self.changed.retain(|photo, _| !photo.starts_with(folder));
    }

    fn set_photos(&mut self, photos: Vec<(PathBuf, Mark)>) {
        self.folder_id += 1;
        let (photos, marks): (Vec<_>, Vec<_>) = photos
            .into_iter()
            .map(|(path, mark)| {
                let mark = self.changed.get(&path).copied().unwrap_or(mark);
                (path, mark)
            })
            .unzip();
        self.photos = Arc::new(photos);
        self.marks = marks;
        self.shown.clear();
        self.undo.clear();
        self.redo.clear();
        self.filter = Filter::default();
        self.cells = self.photos.iter().map(|_| Cell::Empty).collect();
        self.kept.clear();
        self.selected = None;
        self.chosen.clear();
        self.first_visible = None;
        self.groups = None;
        self.fetcher = None;
        self.open_thumbnails();
    }

    fn open_thumbnails(&mut self) {
        let group = self.is_grouping();
        self.thumbnails
            .open(self.folder_id, self.photos.clone(), group);
    }

    /// Whether the groups are wanted, but not known yet.
    pub fn is_grouping(&self) -> bool {
        self.grouping != Grouping::Off && self.groups.is_none() && !self.photos.is_empty()
    }

    pub fn set_grouping(&mut self, grouping: Grouping) {
        if grouping != self.grouping {
            self.grouping = grouping;
            self.thumbnails.group(self.is_grouping());
            self.scroll_to_selected = true;
        }
    }

    fn receive(&mut self, ctx: &Context) {
        let scanned = self.scan.as_ref().and_then(|scan| scan.try_recv().ok());
        if let Some((folder, result)) = scanned {
            self.scan = None;
            match result {
                Err(_) if self.is_optional => self.folder = None,
                Err(_) => {}
                Ok(_) => {
                    self.folder = Some(folder.clone());
                    self.opened = Some(folder);
                }
            }
            match result {
                Ok(photos) => {
                    self.set_photos(photos);
                    self.fetcher = Fetcher::start(ctx, self.photos.clone());
                    let wanted = self.select_after_scan.take();
                    let find =
                        |wanted: &dyn Fn(&PathBuf) -> bool| self.photos.iter().position(wanted);
                    self.selected = wanted.and_then(|path| {
                        let stem = path.with_extension("");
                        // JPEG copies are not listed; then select the RAW photo.
                        find(&|p| *p == path).or_else(|| find(&|p| p.with_extension("") == stem))
                    });
                    // A photo that was asked for must not be hidden.
                    self.filter.rejected = self.selected.is_some_and(|i| self.marks[i].rejected);
                    self.apply_filter();
                    self.scroll_to_selected = true;
                }
                Err(_) if self.is_optional => {}
                Err(error) => self.error = Some(error),
            }
        }

        while let Ok((folder, groups)) = self.thumbnails.groups.try_recv() {
            if folder == self.folder_id {
                self.groups = Some(groups);
                self.keep_place = true;
            }
        }

        if let (Some(fetcher), Some(selected)) = (&self.fetcher, self.selected) {
            fetcher.select(selected);
        }

        let mut uploads = 0;
        while uploads < UPLOADS_PER_FRAME
            && let Ok(result) = self.thumbnails.results.try_recv()
        {
            let Thumbnail {
                folder,
                index,
                image,
            } = result;
            if folder != self.folder_id {
                continue;
            }
            if self.kept.binary_search(&index).is_err() {
                // Scrolled away in the meantime.
                self.thumbnails.forget(index);
                continue;
            }
            self.cells[index] = match image {
                Some(image) => {
                    uploads += 1;
                    let name = format!("thumbnail {index}");
                    Cell::Ready(ctx.load_texture(name, image, TextureOptions::LINEAR))
                }
                None => Cell::Failed,
            };
        }
        if uploads == UPLOADS_PER_FRAME {
            ctx.request_repaint();
        }
    }

    /// A folder that was opened, and could be read.
    pub fn take_opened(&mut self) -> Option<PathBuf> {
        self.opened.take()
    }

    pub fn toggle_places(ctx: &Context) {
        Popup::toggle_id(ctx, PLACES.into());
    }

    /// Moves the selection, in photos and rows.
    pub fn move_selection(&mut self, photos: isize, rows: isize) {
        let target = if rows == 0 {
            self.neighbour(photos)
        } else {
            self.above_or_below(rows)
        };
        if let Some(target) = target {
            self.select(target);
        }
    }

    /// The photo this many rows below the selected one. Rows can be shorter than others.
    fn above_or_below(&self, offset: isize) -> Option<usize> {
        let position = self.shown.binary_search(&self.selected?).ok()?;
        let rows: Vec<_> = self
            .sections()
            .into_iter()
            .flat_map(|section| split(section.range, self.columns))
            .collect();
        let row = rows.iter().position(|row| row.contains(&position))?;
        let target = rows.get(row.checked_add_signed(offset)?)?;
        let column = position - rows[row].start;
        self.shown
            .get((target.start + column).min(target.end - 1))
            .copied()
    }

    /// Divides the shown photos into groups. Single photos next to each other share a section,
    /// as each of them in its own row would waste much space.
    fn sections(&self) -> Vec<Section> {
        let (titles, boxes) = match &self.groups {
            Some(groups) => groups.of(self.grouping),
            None => (None, None),
        };
        let mut sections: Vec<Section> = Vec::new();
        let mut start = 0;
        let same = |groups: &[usize], a: &usize, b: &usize| groups[*a] == groups[*b];
        for photos in self
            .shown
            .chunk_by(|a, b| titles.is_none_or(|titles| same(titles, a, b)))
        {
            let mut title = titles.map(|_| start..start + photos.len());
            for photos in photos.chunk_by(|a, b| boxes.is_none_or(|boxes| same(boxes, a, b))) {
                let range = start..start + photos.len();
                start = range.end;
                let is_boxed = boxes.is_some() && photos.len() > 1;
                match sections.last_mut() {
                    Some(last) if title.is_none() && !is_boxed && !last.is_boxed => {
                        last.range.end = range.end;
                    }
                    _ => sections.push(Section {
                        range,
                        is_boxed,
                        title: title.take(),
                    }),
                }
            }
        }
        sections
    }

    fn select(&mut self, index: usize) {
        self.selected = Some(index);
        self.chosen.clear();
        self.scroll_to_selected = true;
    }

    /// All selected photos.
    fn all_selected(&self) -> Vec<usize> {
        match self.chosen.is_empty() {
            true => self.selected.into_iter().collect(),
            false => self.chosen.iter().copied().collect(),
        }
    }

    pub fn selected_paths(&self) -> Vec<PathBuf> {
        let selected = self.all_selected().into_iter();
        selected.map(|index| self.photos[index].clone()).collect()
    }

    /// How many photos `selected_paths` has.
    pub fn selected_count(&self) -> usize {
        self.all_selected().len()
    }

    /// Selects only the photo in the main view again. Returns whether there were others.
    pub fn select_one(&mut self) -> bool {
        !std::mem::take(&mut self.chosen).is_empty()
    }

    fn toggle_chosen(&mut self, index: usize) {
        self.chosen.extend(self.selected);
        if !self.chosen.remove(&index) {
            self.chosen.insert(index);
        }
        self.check_chosen();
    }

    /// Selects everything from the photo in the main view to this one.
    fn extend_chosen(&mut self, index: usize) {
        let start = self.selected.unwrap_or(index);
        let range = start.min(index)..=start.max(index);
        let shown = self.shown.iter().copied();
        self.chosen = shown.filter(|index| range.contains(index)).collect();
        self.check_chosen();
    }

    /// Makes sure that the photo in the main view is among the selected ones.
    fn check_chosen(&mut self) {
        if let Some(selected) = self.selected
            && !self.chosen.is_empty()
            && !self.chosen.contains(&selected)
        {
            let next = self.chosen.range(selected..).next();
            self.selected = next.or(self.chosen.last()).copied();
        }
        if self.chosen.len() < 2 {
            self.chosen.clear();
        }
    }

    /// The photos in the same box as this one.
    fn similar(&self, index: usize) -> &[usize] {
        let position = self.shown.binary_search(&index).unwrap_or(usize::MAX);
        let mut sections = self.sections().into_iter();
        let own = sections.find(|section| section.is_boxed && section.range.contains(&position));
        own.map_or(&[], |section| &self.shown[section.range])
    }

    /// The photo this many places after the selected one.
    fn neighbour(&self, offset: isize) -> Option<usize> {
        let position = self.shown.binary_search(&self.selected?).ok()?;
        let target = position.checked_add_signed(offset)?;
        self.shown.get(target).copied()
    }

    /// Whether there are photos, but the filter hides all of them.
    pub fn is_reading(&self) -> bool {
        self.scan.is_some()
    }

    /// Whether a folder is open that has no photos.
    pub fn is_empty(&self) -> bool {
        self.folder.is_some() && self.error.is_none() && self.photos.is_empty()
    }

    pub fn all_hidden(&self) -> bool {
        self.shown.is_empty() && !self.photos.is_empty()
    }

    /// Rates the selected photos. After a single one, it moves on to the next one.
    pub fn rate(&mut self, stars: u8) {
        self.mark_selected(true, |mark| mark.stars = stars);
    }

    /// Rejects the selected photos and moves on, or takes the rejection back.
    pub fn toggle_rejected(&mut self) {
        if let Some(selected) = self.selected {
            let rejected = !self.marks[selected].rejected;
            // After taking it back, the user may want to rate it.
            self.mark_selected(rejected, |mark| mark.rejected = rejected);
        }
    }

    fn mark_selected(&mut self, advance: bool, change: impl Fn(&mut Mark)) {
        let advance = advance && self.advance && self.chosen.is_empty();
        let next = self.neighbour(1).filter(|_| advance);
        let mut old = Vec::new();
        for index in self.all_selected() {
            let mut mark = self.marks[index];
            change(&mut mark);
            if mark != self.marks[index] {
                old.push((index, self.marks[index]));
                self.set_mark(index, mark);
            }
        }
        if !old.is_empty() {
            self.undo.push(old);
            self.redo.clear();
            self.apply_filter();
        }
        if let Some(next) = next {
            self.select(next);
        }
    }

    /// Takes back the last rating or rejection, and returns to its photos.
    pub fn undo(&mut self) {
        if let Some(step) = self.undo.pop() {
            let back = self.take_step(step);
            self.redo.push(back);
        }
    }

    /// Returns the ratings before that.
    fn take_step(&mut self, step: Vec<(usize, Mark)>) -> Vec<(usize, Mark)> {
        let back = step.iter().map(|(index, _)| (*index, self.marks[*index]));
        let back = back.collect();
        if let Some((first, _)) = step.first() {
            self.select(*first);
        }
        if step.len() > 1 {
            self.chosen = step.iter().map(|(index, _)| *index).collect();
        }
        for (index, mark) in step {
            self.set_mark(index, mark);
        }
        self.apply_filter();
        back
    }

    /// Does again what `undo` took back last.
    pub fn redo(&mut self) {
        if let Some(step) = self.redo.pop() {
            let back = self.take_step(step);
            self.undo.push(back);
        }
    }

    pub fn clear_redo(&mut self) {
        self.redo.clear();
    }

    /// How many times `undo` and `redo` have something to do.
    pub fn undo_counts(&self) -> [usize; 2] {
        [self.undo.len(), self.redo.len()]
    }

    /// Selects a photo, unless it is not in the list.
    pub fn select_path(&mut self, path: &Path) -> bool {
        let find = |index: &&usize| self.photos[**index] == path;
        let Some(index) = self.shown.iter().find(find).copied() else {
            return false;
        };
        self.select(index);
        true
    }

    /// The caller has to apply the filter afterwards.
    fn set_mark(&mut self, index: usize, mark: Mark) {
        self.marks[index] = mark;
        let path = &self.photos[index];
        self.changed.insert(path.clone(), mark);
        self.unsaved.push((path.clone(), mark));
    }

    /// Ratings that must be saved.
    pub fn take_unsaved(&mut self) -> Vec<(PathBuf, Mark)> {
        std::mem::take(&mut self.unsaved)
    }

    /// Whether the user just chose to move the rejected photos to the trash.
    pub fn take_trash_request(&mut self) -> bool {
        std::mem::take(&mut self.trash_requested)
    }

    /// Whether the user just chose to open the settings.
    pub fn take_settings_request(&mut self) -> bool {
        std::mem::take(&mut self.settings_requested)
    }

    /// Whether the user just chose to import photos.
    pub fn take_import_request(&mut self) -> bool {
        std::mem::take(&mut self.import_requested)
    }

    /// What the user just chose to do with the edits of the selected photo.
    pub fn take_edits_request(&mut self) -> Option<EditsRequest> {
        self.edits_request.take()
    }

    /// Whether the user just chose to export the selected photo.
    pub fn take_export_request(&mut self) -> bool {
        std::mem::take(&mut self.export_requested)
    }

    /// Whether the user just chose to merge the selected photos.
    pub fn take_merge_request(&mut self) -> bool {
        std::mem::take(&mut self.merge_requested)
    }

    /// All photos that pass the filter.
    pub fn shown_paths(&self) -> Vec<PathBuf> {
        let shown = self.shown.iter();
        shown.map(|index| self.photos[*index].clone()).collect()
    }

    /// Which photos edits can be pasted to, from the fewest to the most. The first one is the
    /// selected photo. The others leave out `source`, which has these edits already, and all
    /// variants of the same photo, as they should stay different.
    pub fn paste_scopes(&self, source: &Path) -> Vec<(String, Vec<PathBuf>)> {
        let Some(selected) = self.selected else {
            return Vec::new();
        };
        let mut scopes = vec![("This photo".to_owned(), vec![self.photos[selected].clone()])];
        let position = self.shown.binary_search(&selected).unwrap_or(0);
        let (mut similar, mut group) = (0..0, 0..0);
        for section in self.sections() {
            if section.is_boxed && section.range.contains(&position) {
                similar = section.range;
            }
            if let Some(title) = section.title.filter(|title| title.contains(&position)) {
                group = title;
            }
        }
        let same = match self.grouping {
            Grouping::Time => "Same time",
            Grouping::Location => "Same location",
            Grouping::Lens => "Same lens",
            _ => "Same time, location and lens",
        };
        let has_source = self.shown.iter().any(|index| self.photos[*index] == source);
        let all = match (self.shown_count().1, has_source) {
            (true, true) => "All other photos",
            (true, false) => "All photos",
            (false, true) => "All others shown by the filter",
            (false, false) => "All shown by the filter",
        };
        let original = variants::original(source);
        let ranges = [
            ("Similar photos", similar),
            (same, group),
            (all, 0..self.shown.len()),
        ];
        for (name, range) in ranges {
            let photos = self.shown[range].iter().map(|index| &self.photos[*index]);
            let photos: Vec<_> = (photos.filter(|path| variants::original(path) != original))
                .cloned()
                .collect();
            // Otherwise, it would be the same photos again.
            let is_same = scopes.last().is_some_and(|(_, last)| *last == photos);
            if !photos.is_empty() && !is_same {
                scopes.push((format!("{name} ({})", photos.len()), photos));
            }
        }
        scopes
    }

    /// How many photos `shown_paths` has, and whether these are all.
    pub fn shown_count(&self) -> (usize, bool) {
        (self.shown.len(), self.shown.len() == self.photos.len())
    }

    /// The path and the rating for a new variant of a photo in the list.
    pub fn new_variant(&self, photo: &Path) -> Option<(PathBuf, Mark)> {
        let index = self.photos.iter().position(|path| path == photo)?;
        let original = variants::original(photo);
        let variants = self.with_variants(&original);
        let highest = variants
            .iter()
            .filter_map(|path| variants::number(path))
            .max();
        // Never one that was made by somebody else in the meantime.
        let path = (highest.unwrap_or(0) + 1..)
            .map(|number| variants::path(&original, number))
            .find(|path| !sidecar::sidecar(path).exists())?;
        let mark = Mark {
            stars: self.marks[index].stars,
            rejected: false,
        };
        Some((path, mark))
    }

    /// The rating for a variant of this photo.
    pub fn mark_of(&self, photo: &Path) -> Mark {
        let index = self.photos.iter().position(|path| path == photo);
        Mark {
            stars: index.map_or(0, |index| self.marks[index].stars),
            rejected: false,
        }
    }

    /// A photo and all variants of it.
    pub fn with_variants(&self, original: &Path) -> Vec<PathBuf> {
        let photos = self.photos.iter();
        photos
            .filter(|path| variants::original(path) == original)
            .cloned()
            .collect()
    }

    /// All photos, including hidden ones.
    pub fn all_paths(&self) -> Arc<Vec<PathBuf>> {
        self.photos.clone()
    }

    /// The rejected photos, and how many of them are left out, as a variant that is not rejected
    /// needs them.
    pub fn paths_to_trash(&self) -> (Vec<PathBuf>, usize) {
        let photos = || self.photos.iter().zip(&self.marks);
        let needed: HashSet<_> = photos()
            .filter(|(path, mark)| !mark.rejected && variants::number(path).is_some())
            .map(|(path, _)| variants::original(path))
            .collect();
        let rejected = photos().filter(|(_, mark)| mark.rejected);
        let (kept, moved): (Vec<_>, Vec<_>) = rejected
            .map(|(path, _)| path.clone())
            .partition(|path| needed.contains(path.as_path()));
        (moved, kept.len())
    }

    /// Takes photos off the list that are not in the folder any more.
    pub fn remove(&mut self, gone: &HashSet<PathBuf>) {
        let old = std::mem::take(&mut self.photos);
        let left: Vec<usize> = (0..old.len())
            .filter(|index| !gone.contains(&old[*index]))
            .collect();
        if left.len() == old.len() {
            self.photos = old;
            return;
        }
        let new_index = |index: usize| left.binary_search(&index).ok();
        self.photos = Arc::new(left.iter().map(|index| old[*index].clone()).collect());
        self.marks = left.iter().map(|index| self.marks[*index]).collect();
        self.cells = left
            .iter()
            .map(|index| std::mem::replace(&mut self.cells[*index], Cell::Empty))
            .collect();
        self.kept = self.kept.iter().copied().filter_map(new_index).collect();
        for steps in [&mut self.undo, &mut self.redo] {
            for step in steps.iter_mut() {
                let left = step.iter();
                *step = left
                    .filter_map(|(index, mark)| Some((new_index(*index)?, *mark)))
                    .collect();
            }
            steps.retain(|step| !step.is_empty());
        }
        self.chosen = self.chosen.iter().copied().filter_map(new_index).collect();
        // Without the selected photo, this is the one after it.
        self.selected = self
            .selected
            .map(|selected| left.partition_point(|index| *index < selected));
        self.changed.retain(|path, _| !gone.contains(path));
        self.folder_id += 1;
        if let Some(groups) = &mut self.groups {
            groups.keep(&left);
        }
        self.open_thumbnails();
        self.apply_filter();
        self.scroll_to_selected = true;
    }

    /// Adds a photo or a variant that was just made in this folder.
    pub fn insert(&mut self, path: &Path, mark: Mark) {
        if self.scan.is_some()
            || self.folder.as_deref() != path.parent()
            || self.photos.iter().any(|photo| photo == path)
        {
            return;
        }
        let mut photos = self.photos.to_vec();
        let new = photos.partition_point(|photo| sort_key(photo) < sort_key(path));
        photos.insert(new, path.to_owned());
        self.photos = Arc::new(photos);
        self.marks.insert(new, mark);
        if mark != Mark::default() {
            self.set_mark(new, mark);
        }
        self.cells.insert(new, Cell::Empty);
        let moved = |index: usize| index + usize::from(index >= new);
        self.kept
            .iter_mut()
            .for_each(|index| *index = moved(*index));
        for (index, _) in (self.undo.iter_mut().chain(&mut self.redo)).flatten() {
            *index = moved(*index);
        }
        self.selected = self.selected.map(moved);
        self.chosen = self.chosen.iter().copied().map(moved).collect();
        self.first_visible = self
            .first_visible
            .map(|(index, below)| (moved(index), below));
        self.keep_place = true;
        self.folder_id += 1;
        if variants::number(path).is_some() {
            // It looks like its photo, which is before it, so nothing has to be compared again.
            if let Some(groups) = &mut self.groups {
                let count = self.photos.len();
                let old: Vec<usize> = (0..new).chain(new.saturating_sub(1)..count - 1).collect();
                groups.keep(&old);
            }
        } else {
            self.groups = None;
        }
        self.open_thumbnails();
        self.apply_filter();
    }

    /// Makes the thumbnail of a photo again, as its file has changed.
    pub fn refresh(&mut self, path: &Path) {
        if let Some(index) = self.photos.iter().position(|photo| photo == path) {
            self.cells[index] = Cell::Empty;
            self.folder_id += 1;
            self.open_thumbnails();
        }
    }

    /// Updates the thumbnail of a photo whose edits were saved. Shows the old one until then.
    pub fn edited(&mut self, path: &Path) {
        if let Some(index) = self.photos.iter().position(|photo| photo == path) {
            self.thumbnails.renew(index);
        }
    }

    /// If this hides the selected photo, the one after it is selected.
    fn apply_filter(&mut self) {
        self.shown = (0..self.photos.len())
            .filter(|index| self.filter.shows(self.marks[*index]))
            .collect();
        let shown = &self.shown;
        (self.chosen).retain(|index| shown.binary_search(index).is_ok());
        self.check_chosen();
        let wanted = self.selected.unwrap_or(0);
        let position = self.shown.partition_point(|index| *index < wanted);
        let nearest = self.shown.get(position).or(self.shown.last()).copied();
        if nearest != self.selected {
            self.selected = nearest;
            self.scroll_to_selected = true;
        }
    }

    /// Shows the panel; returns true if the user wants to open a folder. The
    /// shortcuts are for that, for the import and for the settings.
    pub fn ui(&mut self, ui: &mut Ui, can_open: bool, shortcuts: [&str; 3]) -> Option<Choice> {
        self.receive(ui.ctx());
        ui.spacing_mut().item_spacing.y = 8.0;
        let size = vec2(ui.available_width(), 32.0);
        let [open, import, settings] = shortcuts;
        let import_button = |ui: &mut Ui, width: f32| {
            let button = Button::new(RichText::new("Import…").size(14.0));
            ui.add_enabled_ui(can_open, |ui| ui.add_sized(vec2(width, 32.0), button))
                .inner
                .on_hover_text(format!("From a memory card or camera ({import})"))
                .clicked()
        };
        let is_wide = size.x >= WIDE;
        // From the right, so that the first button gets exactly what is left.
        let layout = Layout::right_to_left(Align::Center);
        let row = ui.allocate_ui_with_layout(size, layout, |ui| {
            let gear = Button::new(RichText::new("⚙").size(16.0)).min_size(vec2(32.0, 32.0));
            let gear = ui.add(gear).on_hover_text(format!("Settings ({settings})"));
            gear.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Settings"));
            self.settings_requested |= gear.clicked();
            if is_wide {
                self.import_requested |= import_button(ui, 76.0);
            }
            self.place_button(ui)
        });
        let choice = self.show_places(&row.inner, can_open, open);
        if !is_wide {
            self.import_requested |= import_button(ui, size.x);
        }
        if self.folder.is_some() && !self.photos.is_empty() {
            self.header(ui);
        }

        let message = if self.scan.is_some() {
            Some("Reading folder…")
        } else if let Some(error) = &self.error {
            Some(error.as_str())
        } else if self.folder.is_none() {
            Some("Choose a folder to see its photos")
        } else if self.photos.is_empty() {
            Some("No photos in this folder")
        } else if self.all_hidden() {
            Some("All photos are hidden by the filter")
        } else {
            None
        };
        if let Some(message) = message {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(message).color(theme::text_dim()));
            });
            // Fill the panel, or it would shrink to its contents.
            ui.allocate_space(ui.available_size());
        } else {
            self.grid(ui);
        }
        choice
    }

    /// The name of the folder. Opens the list of places.
    fn place_button(&self, ui: &mut Ui) -> Response {
        let name = match &self.folder {
            Some(folder) => share::name(folder),
            None => NO_FOLDER.to_owned(),
        };
        let button = Button::new("").min_size(ui.available_size());
        let is_open = Popup::is_id_open(ui.ctx(), PLACES.into());
        let button = ui.add(button.selected(is_open));
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &name));
        let mut area = button.rect.shrink2(vec2(10.0, 0.0));
        let folder = self.folder.as_deref();
        let is_archived = folder.is_some_and(|folder| self.places.is_archived(folder));
        if is_archived {
            let left = area.left_center();
            area.min.x += places::archive_symbol(ui.painter(), left, theme::text_dim());
        }
        let color = ui.style().interact(&button).text_color();
        let mut job = LayoutJob::simple_singleline(name, FontId::proportional(15.0), color);
        job.wrap = TextWrapping::truncate_at_width(area.width() - 18.0);
        let text = ui.painter().layout_job(job);
        let top = area.center().y - text.size().y / 2.0;
        ui.painter().galley(pos2(area.left(), top), text, color);
        ui.painter().text(
            area.right_center(),
            Align2::RIGHT_CENTER,
            "⏷",
            FontId::proportional(12.0),
            theme::text_dim(),
        );
        let mut hint = folder.map_or(String::new(), |path| share::display(path) + "\n");
        if is_archived {
            hint += "In the archive\n";
        }
        button.on_hover_text(format!("{hint}Switch to another folder (L)"))
    }

    fn show_places(&mut self, button: &Response, can_open: bool, open: &str) -> Option<Choice> {
        let ctx = button.ctx.clone();
        let is_open = Popup::is_id_open(&ctx, PLACES.into()) || button.clicked();
        if is_open && !self.places_open {
            self.places.refresh(&ctx, self.folder.as_deref());
        }
        let popup = Popup::menu(button)
            .id(PLACES.into())
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(300.0);
        let folder = self.folder.as_deref();
        let shown = popup.show(|ui| {
            ui.set_width(300.0);
            self.places.list(ui, folder, can_open, open)
        });
        if shown.is_some() && !self.places_open {
            ctx.memory_mut(|m| m.request_focus("places search".into()));
        }
        self.places_open = shown.is_some();
        let choice = shown?.inner?;
        Popup::close_id(&ctx, PLACES.into());
        Some(choice)
    }

    /// What is shown of the photos, and how many there are.
    fn header(&mut self, ui: &mut Ui) {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            ui.spacing_mut().button_padding = vec2(8.0, 3.0);
            if ui.available_width() < ONE_ROW {
                let size = vec2(ui.available_width(), 18.0);
                // Goes from right to left.
                let layout = Layout::right_to_left(Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| self.count(ui));
                // In narrow panels, the buttons are below each other.
                ui.horizontal_wrapped(|ui| {
                    self.filter_button(ui);
                    self.group_button(ui);
                });
                return;
            }
            let size = vec2(ui.available_width(), 24.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                // Has more parts while photos are hidden, which must not close the menu of the filter.
                ui.scope(|ui| self.count(ui));
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    self.filter_button(ui);
                    self.group_button(ui);
                });
            });
        });
    }

    /// Tells how many photos there are, and stands out if some of them are hidden.
    /// Goes from right to left.
    fn count(&self, ui: &mut Ui) {
        let (shown, all) = (self.shown.len(), self.photos.len());
        let photos = if all == 1 { "photo" } else { "photos" };
        if !self.chosen.is_empty() {
            let text = format!("{} selected", self.chosen.len());
            ui.label(RichText::new(text).size(12.0).color(theme::accent()));
            return;
        }
        if shown == all {
            let text = RichText::new(format!("{all} {photos}")).size(12.0);
            ui.label(text.color(theme::text_dim()));
            return;
        }
        let rejected = if self.filter.rejected {
            0
        } else {
            self.marks.iter().filter(|mark| mark.rejected).count()
        };
        let mut hint = format!("The filter hides {} of {all} {photos}", all - shown);
        if rejected > 0 {
            hint += &format!(", {rejected} of them rejected");
        }
        let text = RichText::new(format!("{shown} of {all}")).size(12.0);
        let label = ui.label(text.color(theme::accent()));
        let (rect, icon) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
        funnel(ui, rect);
        icon.union(label).on_hover_text(hint);
    }

    fn group_button(&mut self, ui: &mut Ui) {
        let text = if self.is_grouping() {
            format!("Group: {} %", self.thumbnails.progress())
        } else {
            match self.grouping {
                Grouping::Off => "Group",
                Grouping::Smart => "Group: Smart",
                Grouping::Time => "Group: Time",
                Grouping::Location => "Group: Location",
                Grouping::Lens => "Group: Lens",
                Grouping::Similar => "Group: Similarity",
            }
            .to_owned()
        };
        let button = menu_button(ui, "Group", &text, false)
            .on_hover_text("Show which photos belong together");
        let mut grouping = self.grouping;
        Popup::menu(&button).show(|ui| {
            for choice in Grouping::ALL {
                ui.radio_value(&mut grouping, choice, choice.name())
                    .on_hover_text(choice.hint());
                if matches!(choice, Grouping::Smart | Grouping::Similar) {
                    ui.separator();
                }
            }
        });
        self.set_grouping(grouping);
    }

    fn filter_button(&mut self, ui: &mut Ui) {
        let active = self.filter != Filter::default();
        let name = self.filter.name();
        let button =
            menu_button(ui, &name, &name, active).on_hover_text("Choose which photos are shown");
        let mut filter = self.filter;
        Popup::menu(&button)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .show(|ui| {
                ui.radio_value(&mut filter.stars, None, "All photos");
                ui.radio_value(&mut filter.stars, Some(0), "Unrated");
                for stars in 1..=MAX_STARS {
                    ui.radio_value(&mut filter.stars, Some(stars), star_text(stars));
                }
                let mut higher = !filter.exact;
                ui.add_enabled_ui(filter.stars.is_some_and(|stars| stars > 0), |ui| {
                    ui.checkbox(&mut higher, "Or more stars");
                });
                filter.exact = !higher;
                ui.separator();
                let rejected = self.marks.iter().filter(|mark| mark.rejected).count();
                ui.checkbox(&mut filter.rejected, format!("Show rejected ({rejected})"));
                let button = Button::new("Move rejected to trash…");
                if ui.add_enabled(rejected > 0, button).clicked() {
                    self.trash_requested = true;
                    ui.close();
                }
                ui.separator();
                ui.checkbox(&mut self.advance, "Next photo after rating")
                    .on_hover_text("When rating or rejecting photos with the keyboard");
            });
        if filter != self.filter {
            self.filter = filter;
            self.apply_filter();
            self.scroll_to_selected = true;
        }
    }

    fn grid(&mut self, ui: &mut Ui) {
        // Room for the scroll bar.
        let full_width = ui.available_width() - 10.0;
        let sections = self.sections();
        let has_boxes = sections.iter().any(|section| section.is_boxed);
        let margin = if has_boxes { BOX_MARGIN } else { 0.0 };
        let title_height = match self.grouping {
            _ if sections.iter().all(|section| section.title.is_none()) => 0.0,
            Grouping::Smart => 2.0 * TITLE_LINE + TITLE_GAP,
            _ => TITLE_LINE + TITLE_GAP,
        };
        let width = full_width - 2.0 * margin;
        // Not the width without the margin, so that boxes do not cost a column.
        self.columns = (((full_width + GAP) / (CELL_WIDTH + GAP)) as usize).max(1);
        let cell_width = (width + GAP) / self.columns as f32 - GAP;
        let image_height = (cell_width * 0.75).round();
        let row_height = image_height + NAME_HEIGHT + GAP;
        let columns = self.columns;
        let mut rows = Vec::new();
        // Top and bottom of each section, without the margin of its box.
        let mut spans = Vec::with_capacity(sections.len());
        let mut top = 0.0;
        for section in &sections {
            if !rows.is_empty() {
                top += GROUP_SPACE;
            }
            if section.title.is_some() {
                top += title_height;
            }
            top += margin;
            let start = top;
            for range in split(section.range.clone(), columns) {
                rows.push(Row { range, top });
                top += row_height;
            }
            spans.push(start..top - GAP);
            top += margin;
        }
        let height = top;

        if self.scroll_to_selected {
            self.glide.stop();
        }
        let mut area = ScrollArea::vertical();
        if std::mem::take(&mut self.keep_place)
            && let Some((index, below)) = self.first_visible
            && let Ok(position) = self.shown.binary_search(&index)
        {
            let row = rows.partition_point(|row| row.range.end <= position);
            // At the start, the first title should be visible as well.
            let offset = if row == 0 { 0.0 } else { rows[row].top - below };
            area = area.vertical_scroll_offset(offset.max(0.0));
        }
        let output = area
            .auto_shrink(false)
            .wheel_scroll_multiplier(vec2(1.0, SCROLL_SPEED))
            .show_viewport(ui, |ui, viewport| {
                ui.set_height(height);
                ui.set_width(full_width);
                let origin = ui.min_rect().min + vec2(margin, 0.0);
                let cell_rect = |position: usize| {
                    let row = rows.partition_point(|row| row.range.end <= position);
                    let column = (position - rows[row].range.start) as f32;
                    Rect::from_min_size(
                        origin + vec2(column * (cell_width + GAP), rows[row].top),
                        vec2(cell_width, image_height + NAME_HEIGHT),
                    )
                };

                if std::mem::take(&mut self.scroll_to_selected)
                    && let Some(selected) = self.selected
                    && let Ok(position) = self.shown.binary_search(&selected)
                {
                    let mut target = cell_rect(position).expand(GAP);
                    target.min.y -= title_height;
                    ui.scroll_to_rect(target, None);
                }

                // Only what is on screen is drawn, however large the folder is.
                let first = rows.partition_point(|row| row.top + row_height <= viewport.top());
                let last = rows.partition_point(|row| row.top < viewport.bottom());
                let visible = match rows.get(first..last) {
                    Some([first, .., last]) => first.range.start..last.range.end,
                    Some([row]) => row.range.clone(),
                    _ => 0..0,
                };
                self.first_visible = rows
                    .get(first)
                    .map(|row| (self.shown[row.range.start], row.top - viewport.top()));
                self.update_requests(visible.clone());

                for (section, span) in sections.iter().zip(&spans) {
                    let area = Rect::from_min_max(
                        origin + vec2(0.0, span.start),
                        origin + vec2(width, span.end),
                    );
                    let area = area.expand(margin);
                    if section.is_boxed && ui.is_rect_visible(area) {
                        let line = Stroke::new(1.0_f32, theme::track());
                        let fill = theme::outline().gamma_multiply(0.6);
                        ui.painter().rect(area, 8.0, fill, line, StrokeKind::Inside);
                    }
                    if let Some(range) = &section.title {
                        let mut above = area;
                        above.max.y = area.top();
                        above.min.y = area.top() - title_height;
                        // Else, the number would touch the scroll bar.
                        above.max.x -= BOX_MARGIN;
                        if ui.is_rect_visible(above) {
                            self.title(ui, above, range.clone());
                        }
                    }
                }

                let mut clicked = None;
                for position in visible {
                    let index = self.shown[position];
                    if let Some(action) = self.cell(ui, index, cell_rect(position), image_height) {
                        clicked = Some((index, action));
                    }
                }
                if let Some((index, action)) = clicked {
                    // What the menu does is for all selected photos if it is for one of them.
                    match action {
                        Clicked::Toggle => self.toggle_chosen(index),
                        Clicked::Extend => self.extend_chosen(index),
                        _ => {
                            let keep = !matches!(action, Clicked::Select);
                            if !keep || !self.chosen.contains(&index) {
                                self.chosen.clear();
                            }
                            self.selected = Some(index);
                        }
                    }
                    match action {
                        Clicked::Select | Clicked::Toggle | Clicked::Extend | Clicked::Menu => {}
                        Clicked::Rate(stars) => {
                            self.mark_selected(false, |mark| mark.stars = stars);
                        }
                        Clicked::Reject(rejected) => {
                            self.mark_selected(false, |mark| mark.rejected = rejected);
                        }
                        Clicked::Merge => self.merge_requested = true,
                        Clicked::SelectSimilar => {
                            self.chosen = self.similar(index).iter().copied().collect();
                        }
                        Clicked::Edits(request) => self.edits_request = Some(request),
                        Clicked::Export => self.export_requested = true,
                    }
                    // So that the arrow keys move through the photos.
                    ui.memory_mut(|m| {
                        if let Some(id) = m.focused() {
                            m.surrender_focus(id);
                        }
                    });
                }
            });

        self.glide.scroll(ui, output, SCROLL_SPEED);
    }

    /// Draws what the photos of a group have in common, and how many there are.
    fn title(&self, ui: &Ui, area: Rect, range: Range<usize>) {
        let Some(groups) = &self.groups else {
            return;
        };
        let (painter, font) = (ui.painter(), FontId::proportional(12.0));
        let middle = area.top() + TITLE_LINE / 2.0;
        let count = painter.text(
            pos2(area.right(), middle),
            Align2::RIGHT_CENTER,
            range.len(),
            font.clone(),
            theme::text_dim(),
        );
        let draw = |text: String, color, middle: f32, right: f32| {
            let mut job = LayoutJob::simple_singleline(text, font.clone(), color);
            job.wrap = TextWrapping::truncate_at_width(right - area.left());
            let galley = painter.layout_job(job);
            let end = area.left() + galley.size().x;
            let top = middle - galley.size().y / 2.0;
            painter.galley(pos2(area.left(), top), galley, color);
            end
        };
        let (title, details) = groups.title(self.grouping, &self.shown[range]);
        let end = draw(title, theme::text(), middle, count.left() - GAP);
        let line = end + GAP..=count.left() - GAP;
        if line.start() < line.end() {
            painter.hline(line, middle, Stroke::new(1.0_f32, theme::track()));
        }
        if self.grouping == Grouping::Smart {
            draw(
                details,
                theme::text_dim(),
                middle + TITLE_LINE,
                area.right(),
            );
        }
    }

    /// Requests thumbnails around the visible ones, and drops distant ones.
    /// The range is one of positions in `shown`.
    fn update_requests(&mut self, visible: Range<usize>) {
        let around = |screens: usize| {
            let margin = visible.len() * screens;
            visible.start.saturating_sub(margin)..(visible.end + margin).min(self.shown.len())
        };
        let kept = self.shown[around(KEEP_SCREENS)].to_vec();
        let wanted = [visible.clone(), around(LOAD_SCREENS)]
            .into_iter()
            .flat_map(|range| &self.shown[range])
            .copied()
            .collect();
        for index in std::mem::replace(&mut self.kept, kept) {
            if self.kept.binary_search(&index).is_err() && !matches!(self.cells[index], Cell::Empty)
            {
                self.cells[index] = Cell::Empty;
                self.thumbnails.forget(index);
            }
        }
        self.thumbnails.request(wanted);
    }

    /// Draws one photo; returns what the user did with it.
    fn cell(&self, ui: &Ui, index: usize, rect: Rect, image_height: f32) -> Option<Clicked> {
        let mark = self.marks[index];
        let photo = &self.photos[index];
        let name = file_name(photo);
        let is_open = self.selected == Some(index);
        let selected = is_open || self.chosen.contains(&index);
        let response = ui.interact(rect, ui.id().with(index), Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, name.as_str())
        });

        let frame = Rect::from_min_size(rect.min, vec2(rect.width(), image_height));
        let fill = if response.hovered() {
            theme::outline()
        } else {
            theme::panel()
        };
        let painter = ui.painter().with_clip_rect(ui.clip_rect());
        painter.rect_filled(frame, 6.0, fill);
        match &self.cells[index] {
            Cell::Ready(texture) => {
                let space = frame.shrink(5.0).size();
                let size = texture.size_vec2();
                let scale = (space.x / size.x).min(space.y / size.y);
                let image = Rect::from_center_size(frame.center(), size * scale);
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                let tint = if mark.rejected { 70 } else { 255 };
                painter.image(texture.id(), image, uv, Color32::from_gray(tint));
            }
            Cell::Failed => {
                painter.text(
                    frame.center(),
                    Align2::CENTER_CENTER,
                    "No preview",
                    FontId::proportional(11.0),
                    theme::text_dim(),
                );
            }
            Cell::Empty => {}
        }
        let mut corner = frame.shrink(5.0);
        // On a dark background, to be readable on any photo.
        let badge = |text: String, area: Rect, align: Align2, color: Color32| {
            let font = FontId::proportional(12.0);
            let galley = painter.layout_no_wrap(text, font, color);
            let space = align.align_size_within_rect(galley.size() + vec2(8.0, 2.0), area);
            painter.rect_filled(space, 4.0, Color32::from_black_alpha(190));
            painter.galley(space.min + vec2(4.0, 1.0), galley, color);
        };
        if mark.stars > 0 {
            badge(
                star_text(mark.stars),
                corner,
                Align2::LEFT_BOTTOM,
                theme::accent_on_photo(),
            );
        }
        if mark.rejected {
            badge(
                "Rejected".to_owned(),
                corner,
                Align2::LEFT_TOP,
                theme::ON_PHOTO,
            );
        }
        if merged::is_merged(photo) {
            merged_badge(&painter, corner, merged::label(photo));
            corner.min.y += 20.0;
        }
        if let Some(number) = variants::number(photo) {
            badge(
                variants::label(number),
                corner,
                Align2::RIGHT_TOP,
                theme::ON_PHOTO,
            );
        }
        if copies::is_away(photo) {
            let place = Align2::RIGHT_BOTTOM.align_size_within_rect(vec2(22.0, 18.0), corner);
            painter.rect_filled(place, 4.0, Color32::from_black_alpha(190));
            let symbol = Rect::from_center_size(place.center(), vec2(15.0, 15.0));
            Symbol::Cloud.paint(&painter, symbol, theme::ON_PHOTO);
            ui.interact(place, response.id.with("cloud"), Sense::hover())
                .on_hover_text("Not on this computer yet, so opening it takes a moment");
        }
        if selected {
            // The open photo stands out from others that are selected.
            let width = if is_open { 2.0_f32 } else { 1.0 };
            if !self.chosen.is_empty() {
                let fill = theme::accent().gamma_multiply(0.15);
                painter.rect_filled(frame, 6.0, fill);
            }
            let stroke = Stroke::new(width, theme::accent());
            painter.rect_stroke(frame, 6.0, stroke, StrokeKind::Inside);
        }

        let color = if selected {
            theme::text()
        } else {
            theme::text_dim()
        };
        // The badge tells that it is a variant.
        let shown_name = file_name(&variants::original(photo));
        let mut job = LayoutJob::simple_singleline(shown_name, FontId::proportional(11.0), color);
        job.wrap = TextWrapping::truncate_at_width(rect.width());
        let galley = painter.layout_job(job);
        let position = pos2(
            rect.center().x - galley.size().x / 2.0,
            frame.bottom() + 3.0,
        );
        painter.galley(position, galley, color);

        let modifiers = ui.input(|i| i.modifiers);
        let mut action = if response.secondary_clicked() {
            Some(Clicked::Menu)
        } else if !response.clicked() {
            None
        } else if modifiers.command {
            Some(Clicked::Toggle)
        } else if modifiers.shift {
            Some(Clicked::Extend)
        } else {
            Some(Clicked::Select)
        };
        response.context_menu(|ui| {
            for stars in (0..=MAX_STARS).rev() {
                let text = match stars {
                    0 => "No rating".to_owned(),
                    _ => star_text(stars),
                };
                let button = Button::new(text)
                    .selected(mark.stars == stars)
                    .shortcut_text(stars.to_string());
                if ui.add(button).clicked() {
                    action = Some(Clicked::Rate(stars));
                }
            }
            ui.separator();
            let text = if mark.rejected { "Take back" } else { "Reject" };
            if ui.add(Button::new(text).shortcut_text("X")).clicked() {
                action = Some(Clicked::Reject(!mark.rejected));
            }
            ui.separator();
            self.merge_menu(ui, index, &mut action);
            ui.separator();
            for (text, shortcut, request, enabled) in [
                ("Copy edits", COPY, EditsRequest::Copy, true),
                ("Paste edits", PASTE, EditsRequest::Paste, self.can_paste),
                (
                    "Paste to more photos…",
                    PASTE_MORE,
                    EditsRequest::PasteMore,
                    self.can_paste,
                ),
            ] {
                let button = Button::new(text).shortcut_text(ui.ctx().format_shortcut(&shortcut));
                if ui.add_enabled(enabled, button).clicked() {
                    action = Some(Clicked::Edits(request));
                }
            }
            if ui.button("Reset all edits").clicked() {
                action = Some(Clicked::Edits(EditsRequest::Reset));
            }
            if ui.button("Create variant").clicked() {
                action = Some(Clicked::Edits(EditsRequest::Variant));
            }
            ui.separator();
            let shortcut = ui.ctx().format_shortcut(&EXPORT);
            if ui
                .add(Button::new("Export…").shortcut_text(shortcut))
                .clicked()
            {
                action = Some(Clicked::Export);
            }
        });
        action
    }

    fn merge_menu(&self, ui: &mut Ui, index: usize, action: &mut Option<Clicked>) {
        let count = match self.chosen.contains(&index) {
            true => {
                // Variants have the same pixels, and are next to their photo.
                let chosen = self.chosen.iter().map(|index| &self.photos[*index]);
                let mut originals: Vec<_> = chosen.map(|p| variants::original(p)).collect();
                originals.dedup();
                originals.len()
            }
            false => 1,
        };
        let photo = &self.photos[index];
        let is_merged = merged::is_merged(photo) && variants::number(photo).is_none();
        let (text, hint) = match count {
            1 if is_merged => ("Change merged photo…".to_owned(), ""),
            1 => (
                "Merge…".to_owned(),
                "Select the photos first: hold Ctrl or Shift, and click on them",
            ),
            _ => (format!("Merge {count} photos…"), ""),
        };
        let button = Button::new(text).shortcut_text(ui.ctx().format_shortcut(&MERGE));
        let button = ui.add_enabled(count > 1 || is_merged, button);
        if button.on_disabled_hover_text(hint).clicked() {
            *action = Some(Clicked::Merge);
        }
        let similar = self.similar(index).len();
        if similar > 1 && count < similar {
            let text = format!("Select similar photos ({similar})");
            if ui.button(text).clicked() {
                *action = Some(Clicked::SelectSimilar);
            }
        }
    }

    #[cfg(test)]
    pub fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }

    #[cfg(test)]
    pub fn marks(&self) -> &[Mark] {
        &self.marks
    }

    #[cfg(test)]
    pub fn photo_count(&self) -> usize {
        self.photos.len()
    }

    /// Number of photos in each section of the grid.
    #[cfg(test)]
    pub fn group_sizes(&self) -> Vec<usize> {
        let sections = self.sections().into_iter();
        sections.map(|section| section.range.len()).collect()
    }

    /// Number of thumbnails on the GPU.
    #[cfg(test)]
    pub fn loaded_count(&self) -> usize {
        let ready = |cell: &&Cell| matches!(cell, Cell::Ready(_));
        self.cells.iter().filter(ready).count()
    }
}

/// Divides positions into rows.
fn split(range: Range<usize>, columns: usize) -> impl Iterator<Item = Range<usize>> {
    let end = range.end;
    let starts = range.step_by(columns);
    starts.map(move |start| start..(start + columns).min(end))
}

/// A button with an arrow, as it opens a menu. The name is for screen readers.
fn menu_button(ui: &mut Ui, name: &str, text: &str, selected: bool) -> Response {
    let button = ui.add(Button::new(format!("{text} ⏷")).selected(selected));
    button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    button
}

/// The sign for a filter, as the font has none.
fn funnel(ui: &Ui, rect: Rect) {
    let at = |x: f32, y: f32| rect.lerp_inside(vec2(x, y));
    // Only convex shapes can be filled.
    for points in [
        vec![at(0.0, 0.05), at(1.0, 0.05), at(0.6, 0.55), at(0.4, 0.55)],
        vec![at(0.4, 0.5), at(0.6, 0.5), at(0.6, 0.85), at(0.4, 1.0)],
    ] {
        let shape = Shape::convex_polygon(points, theme::accent(), Stroke::NONE);
        ui.painter().add(shape);
    }
}

/// Two photos behind each other, and what they became.
fn merged_badge(painter: &Painter, area: Rect, label: &str) {
    let color = theme::ON_PHOTO;
    let galley = painter.layout_no_wrap(label.to_owned(), FontId::proportional(11.0), color);
    let size = galley.size() + vec2(23.0, 3.0);
    let space = Align2::RIGHT_TOP.align_size_within_rect(size, area);
    painter.rect_filled(space, 4.0, Color32::from_black_alpha(190));
    let sheet = Rect::from_center_size(space.left_center() + vec2(9.0, 0.0), vec2(8.0, 6.0));
    let stroke = Stroke::new(1.0_f32, color);
    let behind = sheet.translate(vec2(1.5, -1.5));
    painter.line(
        vec![behind.left_top(), behind.right_top(), behind.right_bottom()],
        stroke,
    );
    let front = sheet.translate(vec2(-1.0, 1.0));
    painter.rect_stroke(front, 1.0, stroke, StrokeKind::Middle);
    painter.galley(space.min + vec2(19.0, 1.5), galley, color);
}

fn star_text(stars: u8) -> String {
    "★".repeat(stars.into())
}

pub fn is_raw(path: &Path) -> bool {
    let path = variants::original(path);
    let supported = rawler::decoders::supported_extensions();
    let extension = path.extension().and_then(|ext| ext.to_str());
    extension.is_some_and(|ext| supported.iter().any(|s| s.eq_ignore_ascii_case(ext)))
}

/// The names themselves decide between those that differ only in case. Variants follow their photo.
fn sort_key(path: &Path) -> (String, PathBuf, Option<u32>) {
    let original = variants::original(path).into_owned();
    let name = file_name(&original).to_lowercase();
    (name, original, variants::number(path))
}

pub fn scan(folder: &Path) -> Scan {
    let entries = std::fs::read_dir(folder).map_err(|e| format!("Could not open folder: {e}"))?;
    let files: HashSet<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    // Without hidden files, such as the ones macOS leaves on memory cards.
    let visible = || {
        files
            .iter()
            .filter(|path| !file_name(path).starts_with('.'))
    };
    let raws = visible().filter(|path| is_raw(path));
    let raw_stems: HashSet<PathBuf> = raws.map(|path| path.with_extension("")).collect();
    let mut photos: Vec<PathBuf> = visible()
        .filter(|path| {
            // Cameras can save a JPEG copy next to each RAW file.
            is_raw(path)
                || merged::is_merged(path)
                || jpeg::is_jpeg(path) && !raw_stems.contains(&path.with_extension(""))
        })
        .cloned()
        .collect();
    let listed: HashSet<&PathBuf> = photos.iter().collect();
    let variants: Vec<PathBuf> = (files.iter())
        .filter_map(|file| variants::from_sidecar(file))
        .filter(|variant| listed.contains(&variants::original(variant).into_owned()))
        .collect();
    photos.extend(variants);
    photos.sort_by_cached_key(|path| sort_key(path));
    let with_mark = |path: PathBuf| {
        let mark = if files.contains(&sidecar::sidecar(&path)) {
            sidecar::load_mark(&path)
        } else {
            Mark::default()
        };
        (path, mark)
    };
    Ok(photos.into_iter().map(with_mark).collect())
}
