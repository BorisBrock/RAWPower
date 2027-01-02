//! The dialog for copying photos from a memory card or camera.

use std::{
    collections::HashMap,
    fs, io,
    ops::Range,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering, mpsc},
    thread,
    time::Duration,
};

use eframe::egui::{
    Align, Align2, Button, Color32, ComboBox, Context, FontId, Frame, Key, Label, Layout, Margin,
    Modal, Modifiers, ProgressBar, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind, TextEdit,
    TextureHandle, TextureOptions, Ui, WidgetInfo, WidgetType, pos2,
    text::{LayoutJob, TextWrapping},
    vec2,
};
use serde_json::json;

use crate::{
    file_name,
    glide::Glide,
    import::{self, Device, Found, Importer, Job, Picture, Search, Status, Target},
    library::SCROLL_SPEED,
    theme,
    thumbnails::Thumbnails,
};

const WIDTH: f32 = 760.0;
/// While copying, there is less to show.
const NARROW: f32 = 420.0;
const NAME_WIDTH: f32 = 80.0;
const CELL_WIDTH: f32 = 130.0;
const GAP: f32 = 8.0;
const PHOTO_NAME: f32 = 18.0;
/// The height of everything but the photos.
const REST: f32 = 330.0;
const UPLOADS_PER_FRAME: usize = 48;
/// More would not fit into the dialog.
const MAX_ERRORS: usize = 5;
/// How often to look for new cards.
const LOOK_AGAIN: Duration = Duration::from_millis(1500);

/// What the user wants.
pub enum Answer {
    ChooseSource,
    ChooseTarget,
    /// The import is done.
    Open(PathBuf),
    /// The import has started, but its folder could not be remembered.
    NotSaved(io::Error),
}

/// The result of a thread that is told to stop when nobody needs it any more.
struct Task<T> {
    search: Arc<Search>,
    result: mpsc::Receiver<T>,
}

impl<T: Send + 'static> Task<T> {
    fn new(ctx: &Context, work: impl FnOnce(&Search) -> T + Send + 'static) -> Self {
        let search = Arc::new(Search::default());
        let (sender, result) = mpsc::channel();
        let (ctx, shared) = (ctx.clone(), search.clone());
        thread::spawn(move || {
            // Fails only if nobody waits for it any more.
            let _ = sender.send(work(&shared));
            ctx.request_repaint();
        });
        Self { search, result }
    }
}

impl<T> Drop for Task<T> {
    fn drop(&mut self) {
        self.search.stop.store(true, Ordering::Relaxed);
    }
}

/// Where the photos come from.
struct Source {
    path: PathBuf,
    /// Not just any folder.
    is_device: bool,
    /// Set while reading it.
    task: Option<Task<io::Result<Found>>>,
    found: Found,
    error: Option<String>,
    pictures: Arc<Vec<Picture>>,
    selected: Vec<bool>,
    /// Photos that are in the target already.
    imported: Vec<bool>,
    thumbnails: Thumbnails,
    /// Without an image if there is no preview.
    cells: HashMap<usize, Option<TextureHandle>>,
    /// The photos whose thumbnails are needed.
    kept: Range<usize>,
    glide: Glide,
    /// The photo clicked last.
    last: usize,
}

/// The state while the user chooses.
struct Choice {
    devices: Vec<Device>,
    /// Sends the devices whenever they change.
    watcher: mpsc::Receiver<Vec<Device>>,
    source: Option<Source>,
    /// The name of a new folder; can be empty.
    name: String,
    check: Option<Task<Target>>,
    target: Option<Target>,
}

enum State {
    Closed,
    Choosing(Box<Choice>),
    /// Also shows the result if there were problems.
    Copying(Importer),
}

pub struct ImportDialog {
    state: State,
    /// Where the folders with imported photos are.
    folder: Option<PathBuf>,
    /// Where `folder` is saved.
    file: Option<PathBuf>,
    /// Replaced in tests.
    pub devices: fn() -> Vec<Device>,
}

impl ImportDialog {
    /// Uses the folder from `file`, and saves changes there.
    pub fn new(file: Option<PathBuf>) -> Self {
        let json = file.as_ref().and_then(|file| fs::read(file).ok());
        let json: Option<serde_json::Value> =
            json.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let folder = json.and_then(|json| Some(PathBuf::from(json.get("folder")?.as_str()?)));
        Self {
            state: State::Closed,
            folder: folder.or_else(dirs::picture_dir).or_else(dirs::home_dir),
            file,
            devices: import::devices,
        }
    }

    pub fn is_open(&self) -> bool {
        !matches!(self.state, State::Closed)
    }

    pub fn is_importing(&self) -> bool {
        matches!(&self.state, State::Copying(importer) if importer.is_running())
    }

    pub fn cancel(&self) {
        if let State::Copying(importer) = &self.state {
            importer.cancel();
        }
    }

    pub fn open(&mut self, ctx: &Context) {
        if self.is_open() {
            return;
        }
        let (sender, watcher) = mpsc::channel();
        let (list, watcher_ctx) = (self.devices, ctx.clone());
        thread::spawn(move || {
            let mut last = Vec::new();
            loop {
                let devices = list();
                // Always sent, as this tells whether the dialog is still open.
                if sender.send(devices.clone()).is_err() {
                    return;
                }
                if devices != last {
                    watcher_ctx.request_repaint();
                    last = devices;
                }
                thread::sleep(LOOK_AGAIN);
            }
        });
        let mut choice = Choice {
            devices: Vec::new(),
            watcher,
            source: None,
            name: chrono::Local::now().format("%Y-%m-%d").to_string(),
            check: None,
            target: None,
        };
        choice.check(ctx, self.folder.as_deref());
        self.state = State::Choosing(Box::new(choice));
    }

    /// Where choosing the source starts.
    pub fn source(&self) -> Option<&Path> {
        match &self.state {
            State::Choosing(choice) => choice.source.as_ref().map(|source| source.path.as_path()),
            _ => None,
        }
    }

    /// Where choosing the target starts.
    pub fn target(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    /// The user has chosen a folder to import from.
    pub fn set_source(&mut self, ctx: &Context, path: PathBuf) {
        if let State::Choosing(choice) = &mut self.state {
            choice.set_source(ctx, path, false);
            choice.check(ctx, self.folder.as_deref());
        }
    }

    /// The user has chosen a folder to import to.
    pub fn set_target(&mut self, ctx: &Context, folder: PathBuf) {
        self.folder = Some(folder);
        if let State::Choosing(choice) = &mut self.state {
            choice.check(ctx, self.folder.as_deref());
        }
    }

    pub fn save(&self) -> io::Result<()> {
        // Paths that are not valid Unicode are only known until the app closes.
        let (Some(file), Some(path)) = (&self.file, self.folder.as_deref().and_then(Path::to_str))
        else {
            return Ok(());
        };
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        // Replaced in one step, so that a crash cannot leave half of it.
        let temporary = file.with_extension("tmp");
        fs::write(&temporary, format!("{:#}\n", json!({ "folder": path })))?;
        fs::rename(&temporary, file)
    }

    /// Shows the dialog if it is open.
    pub fn show(&mut self, ctx: &Context) -> Option<Answer> {
        match &mut self.state {
            State::Closed => None,
            State::Choosing(choice) => {
                choice.receive(ctx, self.folder.as_deref());
                match choice.show(ctx, self.folder.as_deref())? {
                    Chosen::Cancel => self.state = State::Closed,
                    Chosen::Source => return Some(Answer::ChooseSource),
                    Chosen::Target => return Some(Answer::ChooseTarget),
                    Chosen::Device(path) => {
                        choice.set_source(ctx, path, true);
                        choice.check(ctx, self.folder.as_deref());
                    }
                    Chosen::Import(job) => {
                        self.state = State::Copying(Importer::new(ctx, job));
                        return self.save().err().map(Answer::NotSaved);
                    }
                }
                None
            }
            State::Copying(importer) => {
                let status = importer.status();
                let done = if status.is_complete() {
                    Some(true)
                } else {
                    copying(ctx, importer, &status)
                };
                let open = done?;
                let folder = importer.folder.clone();
                self.state = State::Closed;
                open.then_some(Answer::Open(folder))
            }
        }
    }

    /// Whether everything is read.
    #[cfg(test)]
    pub fn is_ready(&self) -> bool {
        match &self.state {
            State::Choosing(choice) => {
                let source = choice.source.as_ref();
                source.is_some_and(|source| source.task.is_none()) && choice.check.is_none()
            }
            _ => false,
        }
    }

    #[cfg(test)]
    pub fn selected(&self) -> Vec<bool> {
        match &self.state {
            State::Choosing(choice) => choice.source.as_ref().unwrap().selected.clone(),
            _ => Vec::new(),
        }
    }

    #[cfg(test)]
    pub fn loaded_count(&self) -> usize {
        match &self.state {
            State::Choosing(choice) => choice.source.as_ref().map_or(0, |s| s.cells.len()),
            _ => 0,
        }
    }
}

/// What the user did in the dialog.
enum Chosen {
    Cancel,
    Source,
    Target,
    Device(PathBuf),
    Import(Job),
}

impl Choice {
    fn set_source(&mut self, ctx: &Context, path: PathBuf, is_device: bool) {
        let root = path.clone();
        self.source = Some(Source {
            path,
            is_device,
            task: Some(Task::new(ctx, move |search| import::find(&root, search))),
            found: Found::default(),
            error: None,
            pictures: Arc::default(),
            selected: Vec::new(),
            imported: Vec::new(),
            // Not kept on the disk, as most are needed only once.
            thumbnails: Thumbnails::new(ctx, None, None),
            cells: HashMap::new(),
            kept: 0..0,
            glide: Glide::default(),
            last: 0,
        });
    }

    /// Finds out what is in the target already.
    fn check(&mut self, ctx: &Context, folder: Option<&Path>) {
        self.target = None;
        let pictures = self.source.as_ref().map(|source| source.pictures.clone());
        let pictures = pictures.unwrap_or_default();
        self.check = folder
            .map(Path::to_owned)
            .map(|folder| Task::new(ctx, move |search| import::check(&folder, &pictures, search)));
    }

    fn receive(&mut self, ctx: &Context, folder: Option<&Path>) {
        if let Some(devices) = self.watcher.try_iter().last() {
            self.devices = devices;
            let is_gone = |source: &Source| {
                source.is_device && self.devices.iter().all(|device| device.path != source.path)
            };
            if self.source.as_ref().is_some_and(is_gone) {
                self.source = None;
                self.check(ctx, folder);
            }
            if self.source.is_none()
                && let [device] = self.devices.as_slice()
            {
                self.set_source(ctx, device.path.clone(), true);
            }
        }
        let mut is_read = false;
        if let Some(source) = &mut self.source {
            let result = source.task.as_ref().map(|task| task.result.try_recv());
            match result {
                None | Some(Err(mpsc::TryRecvError::Empty)) => {}
                Some(Err(mpsc::TryRecvError::Disconnected)) => {
                    source.task = None;
                    source.error = Some("The photos could not be read".to_owned());
                }
                Some(Ok(Err(error))) => {
                    source.task = None;
                    source.error = Some(format!("Could not open the folder: {error}"));
                }
                Some(Ok(Ok(mut found))) => {
                    source.task = None;
                    source.pictures = Arc::new(std::mem::take(&mut found.pictures));
                    source.found = found;
                    source.selected = vec![true; source.pictures.len()];
                    source.imported = vec![false; source.pictures.len()];
                    let paths = source.pictures.iter().map(|picture| picture.path.clone());
                    source.thumbnails.open(0, Arc::new(paths.collect()), false);
                    is_read = true;
                }
            }
            source.receive(ctx);
        }
        if is_read {
            self.check(ctx, folder);
        }
        match self.check.as_ref().map(|task| task.result.try_recv()) {
            None | Some(Err(mpsc::TryRecvError::Empty)) => {}
            Some(Err(mpsc::TryRecvError::Disconnected)) => self.check = None,
            Some(Ok(target)) => {
                self.check = None;
                if let Some(source) = &mut self.source {
                    // Only what has changed, to keep what the user has chosen.
                    for (index, imported) in target.imported.iter().enumerate() {
                        if source.imported[index] != *imported {
                            source.imported[index] = *imported;
                            source.selected[index] = !imported;
                        }
                    }
                }
                self.target = Some(target);
            }
        }
    }

    /// The number of selected photos, and their size.
    fn amount(&self) -> (usize, u64) {
        let Some(source) = &self.source else {
            return (0, 0);
        };
        let pictures = source.pictures.iter().zip(&source.selected);
        let sizes = pictures
            .filter(|(_, selected)| **selected)
            .map(|(picture, _)| picture.size());
        sizes.fold((0, 0), |(count, sum), size| (count + 1, sum + size))
    }

    /// Why the import cannot start, if the user can do something about it.
    fn problem(&self, folder: Option<&Path>, bytes: u64) -> Option<&'static str> {
        let Some(folder) = folder else {
            return Some("Choose a folder");
        };
        let name = self.name.trim();
        // Not all are forbidden everywhere, but the disk may be used elsewhere later.
        if name.contains(['/', '\\', ':', '*', '?', '"', '<', '>', '|'])
            || name.contains(char::is_control)
            || name.starts_with('.')
        {
            return Some("The new folder cannot have this name");
        }
        if let Some(source) = &self.source
            && source.is_device
            && folder.starts_with(&source.path)
        {
            return Some("Choose a folder that is not on the card");
        }
        let target = self.target.as_ref()?;
        if !target.exists {
            return Some("The folder does not exist");
        }
        if target.free.is_some_and(|free| free < bytes) {
            return Some("There is not enough space");
        }
        None
    }

    fn show(&mut self, ctx: &Context, folder: Option<&Path>) -> Option<Chosen> {
        // Otherwise, Enter belongs to a text field or a button.
        let enter = ctx.memory(|m| m.focused()).is_none()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let mut chosen = None;
        let modal = Modal::new("import".into())
            .frame(frame(ctx))
            .show(ctx, |ui| {
                ui.set_width(WIDTH);
                ui.spacing_mut().item_spacing.y = 10.0;
                ui.label(RichText::new("Import").size(18.0));
                row(ui, "From", |ui| self.sources(ui, &mut chosen));
                let height = (ctx.content_rect().height() - REST).clamp(110.0, 480.0);
                self.photos(ui, height);
                row(ui, "To", |ui| {
                    if ui.button("Change…").clicked() {
                        chosen = Some(Chosen::Target);
                    }
                    let path =
                        folder.map_or("No folder".to_owned(), |path| path.display().to_string());
                    ui.add(Label::new(dim(&path)).truncate())
                        .on_hover_text(path);
                });
                row(ui, "New folder", |ui| {
                    let field = TextEdit::singleline(&mut self.name)
                        .hint_text(dim("none"))
                        .background_color(theme::field())
                        .desired_width(220.0);
                    let field = ui.add(field);
                    field.widget_info(|| {
                        WidgetInfo::labeled(WidgetType::TextEdit, true, "Name of the new folder")
                    });
                });

                let (count, bytes) = self.amount();
                let problem = self.problem(folder, bytes);
                let is_ready = problem.is_none() && count > 0 && self.target.is_some();
                let layout = Layout::right_to_left(Align::Center);
                ui.allocate_ui_with_layout(vec2(WIDTH, 26.0), layout, |ui| {
                    let text = RichText::new(format!("Import {}", photos(count)));
                    let button = Button::new(text.color(theme::on_accent())).fill(theme::accent());
                    let confirmed = ui.add_enabled(is_ready, button).clicked() || enter && is_ready;
                    if ui.button("Cancel").on_hover_text("Esc").clicked() {
                        chosen = Some(Chosen::Cancel);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if let Some(problem) = problem {
                            ui.label(RichText::new(problem).color(theme::accent()));
                            return;
                        }
                        let mut text = size(bytes);
                        if let Some(free) = self.target.as_ref().and_then(|target| target.free) {
                            text += &format!(" of {} free", size(free));
                        }
                        ui.label(dim(text));
                    });
                    if confirmed
                        && let Some(source) = &self.source
                        && let Some(folder) = folder
                    {
                        let pictures = source.pictures.iter().zip(&source.selected);
                        let name = self.name.trim();
                        chosen = Some(Chosen::Import(Job {
                            pictures: pictures
                                .filter(|(_, selected)| **selected)
                                .map(|(picture, _)| picture.clone())
                                .collect(),
                            source: source.path.clone(),
                            // Joining an empty name would add a slash.
                            folder: match name {
                                "" => folder.to_owned(),
                                name => folder.join(name),
                            },
                        }));
                    }
                });
            });
        if chosen.is_none() && modal.should_close() {
            chosen = Some(Chosen::Cancel);
        }
        chosen
    }

    fn sources(&self, ui: &mut Ui, chosen: &mut Option<Chosen>) {
        let current = self.source.as_ref().map(|source| source.path.as_path());
        let device = self
            .devices
            .iter()
            .find(|device| Some(device.path.as_path()) == current);
        let text = match (device, current) {
            (Some(device), _) => device.name.clone(),
            (None, Some(path)) => path.display().to_string(),
            (None, None) if self.devices.is_empty() => "No card or camera found".to_owned(),
            (None, None) => "Choose…".to_owned(),
        };
        let list = ComboBox::from_id_salt("import from")
            .width(320.0)
            .truncate()
            .selected_text(text)
            .show_ui(ui, |ui| {
                for device in &self.devices {
                    let selected = Some(device.path.as_path()) == current;
                    let label = ui.selectable_label(selected, &device.name);
                    if label
                        .on_hover_text(device.path.display().to_string())
                        .clicked()
                        && !selected
                    {
                        *chosen = Some(Chosen::Device(device.path.clone()));
                    }
                }
            });
        list.response
            .widget_info(|| WidgetInfo::labeled(WidgetType::ComboBox, true, "Import from"));
        if ui.button("Other folder…").clicked() {
            *chosen = Some(Chosen::Source);
        }
    }

    /// The photos, and a line about them.
    fn photos(&mut self, ui: &mut Ui, height: f32) {
        let is_checking = self.check.is_some();
        let message = match &self.source {
            None if self.devices.is_empty() => "Insert a memory card, or connect a camera.\n\
                If the camera does not appear, choose \"Mass Storage\" in its USB settings."
                .to_owned(),
            None => "Choose where the photos are".to_owned(),
            Some(Source {
                error: Some(error), ..
            }) => error.clone(),
            Some(Source {
                task: Some(task), ..
            }) => match task.search.count.load(Ordering::Relaxed) {
                0 => "Looking for photos…".to_owned(),
                count => format!("Looking for photos… {count} found"),
            },
            Some(source) if source.pictures.is_empty() => "There are no photos here".to_owned(),
            Some(_) => String::new(),
        };
        if self
            .source
            .as_ref()
            .is_some_and(|source| source.task.is_some())
        {
            // For the number of photos.
            ui.ctx().request_repaint_after(Duration::from_millis(100));
        }
        ui.horizontal(|ui| {
            ui.set_height(24.0);
            let Some(source) = self.source.as_mut().filter(|s| s.task.is_none()) else {
                return;
            };
            let imported = source.imported.iter().filter(|imported| **imported).count();
            let mut text = photos(source.pictures.len());
            if is_checking {
                text += " · Looking for those you have already…";
            } else if imported > 0 {
                text += &format!(" · {imported} imported already");
            }
            ui.label(text);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_enabled_ui(!source.pictures.is_empty(), |ui| {
                    if ui.button("Select none").clicked() {
                        source.selected.fill(false);
                    }
                    if ui.button("Select all").clicked() {
                        source.selected.fill(true);
                    }
                });
            });
        });
        let frame = Frame::new()
            .fill(theme::canvas())
            .corner_radius(8)
            .inner_margin(Margin::same(8));
        frame.show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(height);
            match &mut self.source {
                Some(source) if message.is_empty() => source.grid(ui),
                _ => {
                    ui.centered_and_justified(|ui| ui.label(dim(message)));
                }
            }
        });
        // Always there, so that the dialog does not change its size.
        let note = self.source.as_ref().and_then(|source| source.note());
        ui.label(RichText::new(note.unwrap_or_default()).color(theme::accent()));
    }
}

impl Source {
    /// What will be missing. Somebody could delete it from the card, thinking it was copied.
    fn note(&self) -> Option<String> {
        let mut parts = Vec::new();
        for (count, one, many) in [
            (self.found.videos, "video", "videos"),
            (self.found.heifs, "HEIF photo", "HEIF photos"),
            (
                self.found.unreadable,
                "unreadable file or folder",
                "unreadable files or folders",
            ),
        ] {
            match count {
                0 => {}
                1 => parts.push(format!("1 {one}")),
                _ => parts.push(format!("{count} {many}")),
            }
        }
        (!parts.is_empty()).then(|| format!("Will not be copied: {}", parts.join(", ")))
    }

    fn receive(&mut self, ctx: &Context) {
        let mut uploads = 0;
        while uploads < UPLOADS_PER_FRAME
            && let Ok(result) = self.thumbnails.results.try_recv()
        {
            let index = result.index;
            if !self.kept.contains(&index) {
                // Scrolled away in the meantime.
                self.thumbnails.forget(index);
                continue;
            }
            uploads += 1;
            let texture = result.image.map(|image| {
                ctx.load_texture(format!("import {index}"), image, TextureOptions::LINEAR)
            });
            self.cells.insert(index, texture);
        }
        if uploads == UPLOADS_PER_FRAME {
            ctx.request_repaint();
        }
    }

    fn grid(&mut self, ui: &mut Ui) {
        ui.spacing_mut().item_spacing = vec2(GAP, GAP);
        // Room for the scroll bar.
        let width = ui.available_width() - 10.0;
        let columns = (((width + GAP) / (CELL_WIDTH + GAP)) as usize).max(1);
        let cell_width = (width + GAP) / columns as f32 - GAP;
        let image_height = (cell_width * 0.7).round();
        let height = image_height + PHOTO_NAME;
        let count = self.pictures.len();
        let area = ScrollArea::vertical()
            .auto_shrink([false, false])
            .wheel_scroll_multiplier(vec2(1.0, SCROLL_SPEED));
        let output = area.show_rows(ui, height, count.div_ceil(columns), |ui, rows| {
            let visible = rows.start * columns..(rows.end * columns).min(count);
            self.request(visible);
            for row in rows {
                ui.horizontal(|ui| {
                    for index in row * columns..((row + 1) * columns).min(count) {
                        let (rect, _) =
                            ui.allocate_exact_size(vec2(cell_width, height), Sense::hover());
                        self.cell(ui, index, rect, image_height);
                    }
                });
            }
        });
        self.glide.scroll(ui, output, SCROLL_SPEED);
    }

    /// Requests thumbnails of the visible photos and those around, and drops the others.
    fn request(&mut self, visible: Range<usize>) {
        let margin = visible.len();
        self.kept =
            visible.start.saturating_sub(margin)..(visible.end + margin).min(self.pictures.len());
        let (kept, thumbnails) = (&self.kept, &self.thumbnails);
        self.cells.retain(|index, _| {
            let keep = kept.contains(index);
            if !keep {
                thumbnails.forget(*index);
            }
            keep
        });
        thumbnails.request(visible.chain(kept.clone()).collect());
    }

    fn cell(&mut self, ui: &Ui, index: usize, rect: Rect, image_height: f32) {
        let picture = &self.pictures[index];
        let name = file_name(&picture.path);
        let response = ui
            .interact(rect, ui.id().with(("photo", index)), Sense::click())
            .on_hover_text(picture.path.display().to_string());
        if response.clicked() {
            let selected = !self.selected[index];
            // With Shift, all since the last click.
            let range = if ui.input(|i| i.modifiers.shift) {
                self.last.min(index)..=self.last.max(index)
            } else {
                index..=index
            };
            self.selected[range].fill(selected);
            self.last = index;
        }
        let selected = self.selected[index];
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::Checkbox, true, selected, name.as_str())
        });

        let painter = ui.painter();
        let frame = Rect::from_min_size(rect.min, vec2(rect.width(), image_height));
        let fill = if response.hovered() {
            theme::outline()
        } else {
            theme::panel()
        };
        painter.rect_filled(frame, 6.0, fill);
        match self.cells.get(&index) {
            Some(Some(texture)) => {
                let space = frame.shrink(5.0).size();
                let size = texture.size_vec2();
                let scale = (space.x / size.x).min(space.y / size.y);
                let image = Rect::from_center_size(frame.center(), size * scale);
                let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                let tint = if selected { 255 } else { 70 };
                painter.image(texture.id(), image, uv, Color32::from_gray(tint));
            }
            Some(None) => {
                painter.text(
                    frame.center(),
                    Align2::CENTER_CENTER,
                    "No preview",
                    FontId::proportional(11.0),
                    theme::text_dim(),
                );
            }
            None => {}
        }
        let mark = Rect::from_min_size(frame.min + vec2(7.0, 7.0), vec2(18.0, 18.0));
        if selected {
            painter.rect_filled(mark, 4.0, theme::accent());
            let at = |x: f32, y: f32| mark.lerp_inside(vec2(x, y));
            let stroke = Stroke::new(2.0_f32, theme::on_accent());
            painter.line(vec![at(0.24, 0.52), at(0.43, 0.7), at(0.76, 0.32)], stroke);
        } else {
            painter.rect_filled(mark, 4.0, Color32::from_black_alpha(150));
            let stroke = Stroke::new(1.5_f32, theme::ON_PHOTO);
            painter.rect_stroke(mark, 4.0, stroke, StrokeKind::Inside);
        }
        if self.imported[index] {
            let font = FontId::proportional(11.0);
            let galley = painter.layout_no_wrap("Imported".to_owned(), font, theme::ON_PHOTO);
            let size = galley.size() + vec2(8.0, 2.0);
            let space = Align2::LEFT_BOTTOM.align_size_within_rect(size, frame.shrink(5.0));
            painter.rect_filled(space, 4.0, Color32::from_black_alpha(190));
            painter.galley(space.min + vec2(4.0, 1.0), galley, theme::ON_PHOTO);
        }

        let color = if selected {
            theme::text()
        } else {
            theme::text_dim()
        };
        let mut job = LayoutJob::simple_singleline(name, FontId::proportional(11.0), color);
        job.wrap = TextWrapping::truncate_at_width(rect.width());
        let galley = painter.layout_job(job);
        let x = rect.center().x - galley.size().x / 2.0;
        painter.galley(pos2(x, frame.bottom() + 2.0), galley, color);
    }
}

/// Shows the progress, or what went wrong. Returns whether to open the folder once the user
/// closes the dialog.
fn copying(ctx: &Context, importer: &Importer, status: &Status) -> Option<bool> {
    let mut done = None;
    let modal = Modal::new("importing".into())
        .frame(frame(ctx))
        .show(ctx, |ui| {
            ui.set_width(NARROW);
            ui.spacing_mut().item_spacing.y = 8.0;
            if status.is_running {
                progress(ui, importer, status);
            } else {
                done = result(ui, status);
            }
        });
    // While copying, this would be too easy to do by accident.
    if done.is_none() && !status.is_running && modal.should_close() {
        done = Some(false);
    }
    done
}

fn progress(ui: &mut Ui, importer: &Importer, status: &Status) {
    let count = (status.finished() + 1).min(status.total);
    let title = if status.is_cancelled {
        "Stopping…".to_owned()
    } else {
        format!("Copying {count} of {}", photos(status.total))
    };
    ui.label(RichText::new(title).size(18.0));
    let part = status.bytes as f32 / status.total_bytes.max(1) as f32;
    ui.add(ProgressBar::new(part).desired_height(8.0));
    ui.horizontal(|ui| {
        ui.label(dim(format!(
            "{} of {}",
            size(status.bytes),
            size(status.total_bytes)
        )));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if let Some(left) = importer.time_left(status) {
                ui.label(dim(time(left)));
            }
        });
    });
    ui.add(Label::new(dim(&status.current).size(11.0)).truncate());
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        let cancel = ui.add_enabled(!status.is_cancelled, Button::new("Cancel"));
        if cancel.clicked() {
            importer.cancel();
        }
    });
}

fn result(ui: &mut Ui, status: &Status) -> Option<bool> {
    let there = status.copied + status.skipped;
    let title = if status.is_cancelled {
        "Import cancelled"
    } else {
        "Not all photos were copied"
    };
    ui.label(RichText::new(title).size(18.0));
    ui.label(format!(
        "{there} of {} are in the folder.",
        photos(status.total)
    ));
    if let Some(reason) = &status.stopped {
        ui.label(RichText::new(reason).color(theme::accent()));
    }
    for (name, error) in status.failed.iter().take(MAX_ERRORS) {
        ui.label(RichText::new(format!("{name}: {error}")).color(theme::accent()));
    }
    if status.failed.len() > MAX_ERRORS {
        let rest = &status.failed[MAX_ERRORS..];
        let names: Vec<_> = rest.iter().map(|(name, _)| name.as_str()).collect();
        ui.label(RichText::new(format!("{} more failed", rest.len())).color(theme::accent()))
            .on_hover_text(names.join("\n"));
    }
    ui.label(dim(
        "Import again to copy the rest. The photos on the card are unchanged.",
    ));
    let mut done = None;
    ui.with_layout(Layout::right_to_left(Align::Min), |ui| {
        if ui
            .add_enabled(there > 0, Button::new("Open folder"))
            .clicked()
        {
            done = Some(true);
        }
        if ui.button("Close").clicked() {
            done = Some(false);
        }
    });
    done
}

pub fn frame(ctx: &Context) -> Frame {
    Frame::popup(&ctx.style())
        .fill(theme::background())
        .inner_margin(Margin::same(16))
}

pub fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_dim())
}

pub fn row(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui)) {
    let layout = Layout::left_to_right(Align::Center);
    ui.allocate_ui_with_layout(vec2(ui.available_width(), 26.0), layout, |ui| {
        // Lists are centred with this height, and would be too low with a smaller one.
        ui.spacing_mut().interact_size.y = 26.0;
        ui.allocate_ui_with_layout(vec2(NAME_WIDTH, 26.0), layout, |ui| {
            ui.set_min_width(NAME_WIDTH);
            ui.label(name);
        });
        add(ui);
    });
}

pub fn photos(count: usize) -> String {
    match count {
        1 => "1 photo".to_owned(),
        count => format!("{count} photos"),
    }
}

pub fn size(bytes: u64) -> String {
    match bytes as f64 / 1e6 {
        mb if mb >= 1000.0 => format!("{:.1} GB", mb / 1000.0),
        mb => format!("{mb:.0} MB"),
    }
}

pub fn time(left: Duration) -> String {
    match left.as_secs() {
        seconds @ 0..60 => format!("{} seconds left", seconds + 1),
        seconds => match seconds.div_ceil(60) {
            1 => "1 minute left".to_owned(),
            minutes => format!("{minutes} minutes left"),
        },
    }
}
