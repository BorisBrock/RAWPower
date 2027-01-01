//! The dialog for the export, and the card that shows how far it is.

use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc::Receiver,
    thread,
};

use eframe::egui::{
    Align, Button, Context, DragValue, Frame, Key, Label, Layout, Margin, Modal, Modifiers,
    OpenUrl, ProgressBar, RichText, ScrollArea, TextEdit, TopBottomPanel, Ui, WidgetInfo,
    WidgetType, vec2,
};

use crate::{
    encode::Format,
    export::{Choice, Exporter, LONG_EDGES, Metadata, Options, Status, default_quality},
    file_name,
    immich::{self, Album, Client, Connection},
    resize::limited,
    slider::SettingSlider,
    theme,
    tools::card,
};

const WIDTH: f32 = 580.0;
const NAME_WIDTH: f32 = 90.0;
/// More would not fit into the card.
const MAX_ERRORS: usize = 3;

/// Which photos to export.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    Current,
    /// All that are selected in the list.
    Selected,
    /// All that pass the filter.
    Shown,
}

/// What the user wants.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Answer {
    Export(Scope),
    ChooseFolder,
    SetUpImmich,
}

/// The albums in Immich, or why they are not known.
type Albums = Result<Vec<Album>, String>;

/// Fetched in the background, once the user wants to export to Immich.
struct AlbumList {
    /// Where they are from.
    connection: Connection,
    receiver: Receiver<Albums>,
    albums: Option<Albums>,
}

impl AlbumList {
    fn fetch(ctx: &Context, connection: &Connection) -> Self {
        let server = connection.clone();
        let receiver = immich::in_background(ctx, move || {
            let client = Client::for_dialog(&server)?;
            client.check(true).map_err(immich::Error::text)?;
            client.albums().map_err(immich::Error::text)
        });
        Self {
            connection: connection.clone(),
            receiver,
            albums: None,
        }
    }
}

pub struct ExportDialog {
    /// As last used.
    pub options: Options,
    /// Set while the dialog is open.
    draft: Option<Options>,
    /// Starts with a single photo each time, as exporting all takes long.
    scope: Scope,
    albums: Option<AlbumList>,
    /// Where the options are saved.
    file: Option<PathBuf>,
}

impl ExportDialog {
    /// Uses the options from `file`, and saves changes there.
    pub fn new(file: Option<PathBuf>) -> Self {
        let json = file.as_ref().and_then(|file| fs::read(file).ok());
        let json = json.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            options: json.map_or_else(Options::default, |json| Options::from_json(&json)),
            draft: None,
            scope: Scope::Current,
            albums: None,
            file,
        }
    }

    pub fn is_open(&self) -> bool {
        self.draft.is_some()
    }

    pub fn open(&mut self) {
        self.draft = Some(self.options.clone());
        self.scope = Scope::Current;
        // There may be new ones.
        self.albums = None;
    }

    /// Where choosing a folder starts.
    pub fn start_folder(&self) -> Option<&Path> {
        let options = self.draft.as_ref().unwrap_or(&self.options);
        options.folder.as_deref().filter(|folder| folder.is_dir())
    }

    /// The user has chosen a folder.
    pub fn set_folder(&mut self, folder: PathBuf) {
        if let Some(options) = &mut self.draft {
            options.folder = Some(folder);
            options.fixed_folder = true;
        }
    }

    /// Keeps the options for the next start.
    pub fn save(&self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        // Replaced in one step, so that a crash cannot leave half of it.
        let temporary = file.with_extension("tmp");
        fs::write(&temporary, format!("{:#}\n", self.options.to_json()))?;
        fs::rename(&temporary, file)
    }

    /// Shows the dialog if it is open. `selected` is the number of selected photos, and
    /// `shown` that of the photos in the list, and whether these are all. `size` is the
    /// one of the current photo, and `folder` the one it is in.
    pub fn show(
        &mut self,
        ctx: &Context,
        selected: usize,
        shown: (usize, bool),
        size: Option<[u32; 2]>,
        folder: Option<&Path>,
        connection: &Connection,
    ) -> Option<Answer> {
        let options = self.draft.as_mut()?;
        let is_connected = connection.is_complete();
        if options.immich
            && options.album_folder.as_deref() != folder
            && let Some(folder) = folder
        {
            options.album = file_name(folder);
            options.album_folder = Some(folder.to_owned());
        }
        if options.immich && options.use_album && is_connected {
            let list = self.albums.take();
            let list = list.filter(|list| list.connection == *connection);
            let mut list = list.unwrap_or_else(|| AlbumList::fetch(ctx, connection));
            if let Ok(albums) = list.receiver.try_recv() {
                list.albums = Some(albums);
            }
            self.albums = Some(list);
        }
        let albums = self.albums.as_ref().and_then(|list| list.albums.as_ref());
        // Otherwise, Enter belongs to a text field or a button.
        let enter = ctx.memory(|m| m.focused()).is_none()
            && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        let frame = Frame::popup(&ctx.style())
            .fill(theme::background())
            .inner_margin(Margin::same(16));
        let scope = &mut self.scope;
        let (mut confirmed, mut cancelled, mut choose) = (enter, false, None);
        let problem = |options: &Options| match options.immich && !is_connected {
            true => Some("Set up Immich first"),
            false => options.problem(),
        };
        let modal = Modal::new("export".into()).frame(frame).show(ctx, |ui| {
            ui.set_width(WIDTH);
            ui.spacing_mut().item_spacing.y = 10.0;
            ui.label(RichText::new("Export").size(18.0));
            // Small windows have no room for everything.
            ScrollArea::vertical()
                .max_height(ctx.content_rect().height() - 130.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    card(ui, |ui| photos(ui, scope, selected, shown));
                    card(ui, |ui| picture(ui, options, size));
                    card(ui, |ui| choose = target(ui, options, is_connected, albums));
                });
            let layout = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(vec2(WIDTH, 26.0), layout, |ui| {
                let count = match scope {
                    Scope::Current => 1,
                    Scope::Selected => selected,
                    Scope::Shown => shown.0,
                };
                let name = match count {
                    1 => "Export 1 photo".to_owned(),
                    count => format!("Export {count} photos"),
                };
                let text = RichText::new(name).color(theme::on_accent());
                let button = Button::new(text).fill(theme::accent());
                let problem = problem(options);
                confirmed |= ui.add_enabled(problem.is_none(), button).clicked();
                cancelled = ui.button("Cancel").on_hover_text("Esc").clicked();
                if let Some(problem) = problem {
                    ui.label(RichText::new(problem).color(theme::accent()));
                }
            });
        });
        if choose.is_some() {
            return choose;
        }
        if confirmed && problem(options).is_none() {
            self.options = options.clone();
            self.draft = None;
            return Some(Answer::Export(self.scope));
        }
        if cancelled || modal.should_close() {
            self.draft = None;
        }
        None
    }
}

fn dim(text: impl Into<String>) -> RichText {
    RichText::new(text).color(theme::text_dim())
}

/// A name with something to choose at the right of it.
fn row<R>(ui: &mut Ui, name: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    ui.horizontal_top(|ui| {
        ui.allocate_ui_with_layout(
            vec2(NAME_WIDTH, 26.0),
            Layout::left_to_right(Align::Center),
            |ui| {
                ui.set_min_width(NAME_WIDTH);
                ui.label(name);
            },
        );
        ui.vertical(|ui| {
            ui.spacing_mut().item_spacing.y = 6.0;
            add(ui)
        })
        .inner
    })
    .inner
}

/// A button for each value.
fn choices<T: PartialEq + Copy>(ui: &mut Ui, value: &mut T, all: &[(T, &str)]) {
    ui.horizontal(|ui| {
        for (choice, name) in all {
            let button = Button::new(*name).selected(value == choice);
            if ui.add(button).clicked() {
                *value = *choice;
            }
        }
    });
}

/// The same for all values of a type. `row` keeps equal names apart for tools
/// that read the screen.
fn choose<T: Choice>(ui: &mut Ui, row: &str, value: &mut T) {
    ui.horizontal(|ui| {
        for choice in T::ALL {
            let selected = value == choice;
            let button = ui.add(Button::new(choice.name()).selected(selected));
            button.widget_info(|| {
                let name = format!("{row}: {}", choice.name());
                WidgetInfo::selected(WidgetType::Button, true, selected, name)
            });
            if button.clicked() {
                *value = *choice;
            }
        }
    });
}

fn photos(ui: &mut Ui, scope: &mut Scope, selected: usize, (count, all): (usize, bool)) {
    row(ui, "Photos", |ui| {
        let shown = if all {
            format!("All photos ({count})")
        } else {
            format!("All shown by the filter ({count})")
        };
        let several = format!("All selected photos ({selected})");
        // Large numbers may need a second line.
        ui.horizontal_wrapped(|ui| {
            for (choice, name) in [
                (Scope::Current, "This photo"),
                (Scope::Selected, several.as_str()),
                (Scope::Shown, shown.as_str()),
            ] {
                // A single one is the same as "This photo".
                let is_enabled = choice != Scope::Selected || selected > 1;
                let button = Button::new(name).selected(*scope == choice);
                let button = ui.add_enabled(is_enabled, button).on_disabled_hover_text(
                    "Hold Ctrl and click photos in the list to select them",
                );
                if button.clicked() {
                    *scope = choice;
                }
            }
        });
    });
}

fn picture(ui: &mut Ui, options: &mut Options, size: Option<[u32; 2]>) {
    row(ui, "Format", |ui| {
        choose(ui, "Format", &mut options.format);
        ui.label(dim(options.format.note()).size(11.0));
    });
    let format = options.format;
    if format.has_quality() {
        let index = Format::ALL.iter().position(|f| *f == format).unwrap_or(0);
        let mut quality = f64::from(options.quality[index]);
        ui.push_id(format.name(), |ui| {
            let slider = SettingSlider::new(&mut quality, 1.0..=100.0, "Quality")
                .default(default_quality(format).into());
            ui.add(slider);
        });
        options.quality[index] = quality as u8;
    } else {
        row(ui, "Bit depth", |ui| {
            let depths = [(false, "8 bit"), (true, "16 bit")];
            choices(ui, &mut options.deep, &depths);
        });
    }
    row(ui, "Size", |ui| {
        ui.horizontal(|ui| {
            for (limit, name) in [(false, "Full size"), (true, "Long edge")] {
                let button = Button::new(name).selected(options.limit_size == limit);
                if ui.add(button).clicked() {
                    options.limit_size = limit;
                }
            }
            let value = DragValue::new(&mut options.long_edge)
                .range(LONG_EDGES)
                .speed(8.0)
                .suffix(" px")
                // Otherwise, the limits would get in the way while typing.
                .update_while_editing(false);
            ui.add_enabled(options.limit_size, value);
        });
        if let Some(size) = size {
            let [width, height] = limited(size, options.long_edge());
            let mut text = format!("This photo: {width} × {height}");
            if options.limit_size && [width, height] == size {
                text += ", as photos are never enlarged";
            }
            ui.label(dim(text).size(11.0));
        }
    });
    row(ui, "Sharpening", |ui| {
        choose(ui, "Sharpening", &mut options.sharpening);
    });
}

/// Where the photos go. Returns what the user has to do elsewhere.
fn target(
    ui: &mut Ui,
    options: &mut Options,
    is_connected: bool,
    albums: Option<&Albums>,
) -> Option<Answer> {
    let mut answer = None;
    row(ui, "Export to", |ui| {
        let targets = [(false, "Folder"), (true, "Immich")];
        choices(ui, &mut options.immich, &targets);
        if options.immich && !is_connected {
            ui.horizontal(|ui| {
                ui.label(dim("Immich is not connected yet."));
                if ui.button("Set up…").clicked() {
                    answer = Some(Answer::SetUpImmich);
                }
            });
        }
    });
    if options.immich {
        row(ui, "Album", |ui| album(ui, options, is_connected, albums));
    } else if files(ui, options) {
        answer = Some(Answer::ChooseFolder);
    }
    row(ui, "Camera data", |ui| {
        choose(ui, "Camera data", &mut options.metadata);
        if options.immich && options.metadata == Metadata::Nothing {
            let text = "Immich will sort the photos by the time of the export";
            ui.label(dim(text).size(11.0));
        }
    });
    answer
}

fn album(ui: &mut Ui, options: &mut Options, is_connected: bool, albums: Option<&Albums>) {
    ui.horizontal(|ui| {
        for (use_album, name, long_name) in [
            (false, "None", "Album: None"),
            (true, "Album", "Album: By name"),
        ] {
            let selected = options.use_album == use_album;
            let button = ui.add(Button::new(name).selected(selected));
            button.widget_info(|| {
                WidgetInfo::selected(WidgetType::Button, true, selected, long_name)
            });
            if button.clicked() {
                options.use_album = use_album;
            }
        }
        if options.use_album {
            let field = TextEdit::singleline(&mut options.album)
                .hint_text(RichText::new("Name").color(theme::text_dim()))
                .background_color(theme::field())
                .desired_width(240.0);
            ui.add(field);
        }
    });
    if !options.use_album || !is_connected || options.album.trim().is_empty() {
        return;
    }
    let text = match albums {
        None => dim("Looking for your albums…"),
        Some(Err(error)) => RichText::new(error).color(theme::accent()),
        Some(Ok(albums)) => dim(match immich::find(albums, &options.album) {
            Some(Album { count: 1, .. }) => "Adds to your album with 1 photo".to_owned(),
            Some(album) => format!("Adds to your album with {} photos", album.count),
            None => "Will be created".to_owned(),
        }),
    };
    ui.label(text.size(11.0));
}

/// Returns true if the user wants to choose a folder.
fn files(ui: &mut Ui, options: &mut Options) -> bool {
    let mut choose_folder = false;
    row(ui, "Folder", |ui| {
        let kinds = [(false, "Next to the photos"), (true, "Other folder")];
        let before = options.fixed_folder;
        choices(ui, &mut options.fixed_folder, &kinds);
        if options.fixed_folder {
            // Without one, choosing it is the only thing to do.
            choose_folder = !before && options.folder.is_none();
            ui.horizontal(|ui| {
                choose_folder |= ui.button("Choose…").clicked();
                let path = options.folder.as_ref();
                let path = path.map_or("No folder".to_owned(), |path| path.display().to_string());
                ui.add(Label::new(dim(&path)).truncate())
                    .on_hover_text(path);
            });
        } else {
            ui.horizontal(|ui| {
                let label = ui.label(dim("In the subfolder"));
                let hint = RichText::new("none").color(theme::text_dim());
                let field = TextEdit::singleline(&mut options.subfolder)
                    .hint_text(hint)
                    .background_color(theme::field())
                    .desired_width(180.0);
                ui.add(field).labelled_by(label.id);
            });
        }
    });
    row(ui, "Existing files", |ui| {
        choose(ui, "Existing files", &mut options.existing);
    });
    choose_folder
}

/// Shows the progress and result of the export at the bottom of a panel.
pub fn status(ui: &mut Ui, exporter: &Exporter, connection: &Connection) {
    let status = exporter.status();
    if status.total == 0 {
        return;
    }
    TopBottomPanel::bottom("export status")
        .frame(Frame::new().inner_margin(Margin {
            top: 8,
            ..Margin::ZERO
        }))
        .show_separator_line(false)
        .show_inside(ui, |ui| {
            card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                if status.is_running {
                    running(ui, exporter, &status);
                } else {
                    finished(ui, exporter, &status, connection);
                }
            });
        });
}

fn running(ui: &mut Ui, exporter: &Exporter, status: &Status) {
    let count = (status.finished() + 1).min(status.total);
    ui.horizontal(|ui| {
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            let cancel = Button::new("Cancel").small();
            let cancel = ui.add_enabled(!status.is_cancelled, cancel);
            cancel.widget_info(|| {
                WidgetInfo::labeled(WidgetType::Button, !status.is_cancelled, "Cancel export")
            });
            if cancel.clicked() {
                exporter.cancel();
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let text = if status.is_cancelled {
                    "Stopping…".to_owned()
                } else {
                    format!("Exporting {count} of {}", status.total)
                };
                ui.add(Label::new(text).truncate());
            });
        });
    });
    // Removing noise takes most of the time.
    let part = status.denoising.unwrap_or(0.0);
    let progress = (status.finished() as f32 + part) / status.total as f32;
    ui.add(ProgressBar::new(progress).desired_height(6.0));
    let text = match status.denoising {
        _ if status.is_sending => format!("{} · Sending", status.current),
        Some(_) => format!("{} · Denoising", status.current),
        None => status.current.clone(),
    };
    ui.add(Label::new(dim(text).size(11.0)).truncate());
}

fn finished(ui: &mut Ui, exporter: &Exporter, status: &Status, connection: &Connection) {
    let title = match status.exported {
        1 => "1 photo exported".to_owned(),
        count => format!("{count} photos exported"),
    };
    ui.label(title);
    if status.is_cancelled {
        ui.label(dim("Cancelled").size(11.0));
    }
    if status.skipped > 0 {
        let text = format!("{} skipped, as the files exist", status.skipped);
        ui.label(dim(text).size(11.0));
    }
    if status.known > 0 {
        let text = format!("{} already in Immich", status.known);
        ui.label(dim(text).size(11.0));
    }
    if let Some((error, count)) = &status.offline {
        ui.label(RichText::new(error).size(11.0).color(theme::accent()));
        ui.label(dim(format!("{count} not sent")).size(11.0));
    }
    for (name, error) in status.failed.iter().take(MAX_ERRORS) {
        let text = RichText::new(format!("{name}: {error}")).size(11.0);
        ui.label(text.color(theme::accent()));
    }
    if status.failed.len() > MAX_ERRORS {
        let rest = &status.failed[MAX_ERRORS..];
        let text = format!("{} more failed", rest.len());
        let names: Vec<String> = rest
            .iter()
            .map(|(name, error)| format!("{name}: {error}"))
            .collect();
        ui.label(RichText::new(text).size(11.0).color(theme::accent()))
            .on_hover_text(names.join("\n"));
    }
    ui.horizontal_wrapped(|ui| {
        if status.can_retry && ui.button("Try again").clicked() {
            exporter.retry(connection);
        }
        if let Some(page) = &status.page
            && ui.button("Open Immich").on_hover_text(page).clicked()
        {
            ui.ctx().open_url(OpenUrl::new_tab(page));
        }
        if let Some(folder) = &status.folder
            && ui.button("Show folder").clicked()
        {
            show_folder(folder);
        }
        if ui.button("OK").clicked() {
            exporter.clear();
        }
    });
}

/// Opens it in the file manager of the system.
fn show_folder(folder: &Path) {
    let program = if cfg!(target_os = "windows") {
        "explorer"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = Command::new(program);
    command.arg(folder);
    thread::spawn(move || {
        if let Err(error) = command.status() {
            eprintln!("Could not show the folder: {error}");
        }
    });
}
