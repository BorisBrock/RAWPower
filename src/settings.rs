//! The settings of the app and the dialog to change them.
//!
//! To add a setting: add an entry to `ENTRIES`, and show it in
//! `SettingsDialog::entry`. If it has to be kept, add it to `Settings` as well.

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use eframe::egui::{
    Align, Button, Context, CursorIcon, Frame, Id, Image, Key, Label, Layout, Margin, Modal,
    Modifiers, OpenUrl, RichText, ScrollArea, Sense, Stroke, TextEdit, Ui, WidgetInfo, WidgetType,
    vec2,
};
use serde_json::{Value, json};

use crate::{
    Pick,
    archive_dialog::{Folder, example, folder_field, pattern},
    crop::ASPECTS,
    groups::Grouping,
    icon,
    immich::{self, Client, Connection},
    import_dialog::row,
    places::Places,
    share,
    theme::{self, Accent, Look, Theme},
    thumbnails::{ANY, is_cached},
    tools::{card, matches, search_field},
    workspace::Workspace,
};

/// Of the dialog without the settings themselves, and some space around it.
const OTHER_HEIGHT: f32 = 160.0;
const REPOSITORY: &str = env!("CARGO_PKG_REPOSITORY");
/// The start page of the help. The others are below it.
pub const HELP: &str = "https://borisbrock.github.io/RawPower/";
pub const FIRST_STEPS: &str = "start/first-steps/";
/// How to connect to Immich.
const IMMICH_HELP: &str = "guide/export/#set-it-up";
/// Names and addresses of the pages the dialog links to.
const HELP_PAGES: [(&str, &str); 4] = [
    ("All topics", ""),
    ("First steps", FIRST_STEPS),
    ("Keyboard and mouse", "reference/shortcuts/"),
    ("Troubleshooting", "reference/troubleshooting/"),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Group {
    General,
    Folders,
    Connections,
    Storage,
    Help,
    About,
}

impl Group {
    const ALL: [Self; 6] = [
        Self::General,
        Self::Folders,
        Self::Connections,
        Self::Storage,
        Self::Help,
        Self::About,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::General => "General",
            Self::Folders => "Folders",
            Self::Connections => "Connections",
            Self::Storage => "Storage",
            Self::Help => "Help",
            Self::About => "About",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Content {
    Theme,
    Accent,
    ReopenFolder,
    NewPhotos,
    Archive,
    Library,
    Immich,
    /// Position in `SettingsDialog::caches`.
    Cache(usize),
    Help,
    Version,
    Links,
}

struct Entry {
    name: &'static str,
    /// Further words the search finds it by, in lower case.
    keywords: &'static str,
    group: Group,
    content: Content,
}

const ENTRIES: [Entry; 14] = [
    Entry {
        name: "Theme",
        keywords: "appearance dark light mode color colour",
        group: Group::General,
        content: Content::Theme,
    },
    Entry {
        name: "Accent color",
        keywords: "appearance theme colour highlight orange green blue purple pink gray grey",
        group: Group::General,
        content: Content::Accent,
    },
    Entry {
        name: "Start",
        keywords: "startup launch reopen restore remember previous recent directory",
        group: Group::General,
        content: Content::ReopenFolder,
    },
    Entry {
        name: "New photos",
        keywords: "import folder directory path location camera card target default",
        group: Group::Folders,
        content: Content::NewPhotos,
    },
    Entry {
        name: "Archive",
        keywords: "folder directory path nas network share smb server usb disk drive move backup \
                   name pattern year date",
        group: Group::Folders,
        content: Content::Archive,
    },
    Entry {
        name: "Library",
        keywords: "folders directory path nas network share smb server usb disk drive \
                   catalog album existing add remove",
        group: Group::Folders,
        content: Content::Library,
    },
    Entry {
        name: "Immich",
        keywords: "server upload export album api key address url connect account cloud nas",
        group: Group::Connections,
        content: Content::Immich,
    },
    Entry {
        name: "Thumbnails",
        keywords: "cache folder clean clear delete disk space previews",
        group: Group::Storage,
        content: Content::Cache(0),
    },
    Entry {
        name: "Denoised photos",
        keywords: "cache folder clean clear delete disk space noise reduction",
        group: Group::Storage,
        content: Content::Cache(1),
    },
    Entry {
        name: "Merged photos",
        keywords: "cache folder clean clear delete disk space hdr focus stack stars",
        group: Group::Storage,
        content: Content::Cache(2),
    },
    Entry {
        name: "Photos from the network",
        keywords: "cache folder clean clear delete disk space nas share smb copies originals cloud",
        group: Group::Storage,
        content: Content::Cache(3),
    },
    Entry {
        name: "Online help",
        keywords: "manual documentation guide tutorial first steps keyboard mouse shortcuts keys \
                   troubleshooting problem f1",
        group: Group::Help,
        content: Content::Help,
    },
    Entry {
        name: "Raw Power",
        keywords: "version copyright license agpl author",
        group: Group::About,
        content: Content::Version,
    },
    Entry {
        name: "Links",
        keywords: "github repository source code website issues bug report problem help feedback",
        group: Group::About,
        content: Content::Links,
    },
];

/// What is kept between starts.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub look: Look,
    /// Whether the app starts with the folder opened last.
    pub reopen_folder: bool,
    /// How the list of photos is divided. Chosen there, not in the dialog.
    pub grouping: Grouping,
    /// Whether rating a photo moves on to the next one. Chosen in the list as well.
    pub advance: bool,
    /// The shape used last in the crop tool, as an index in `ASPECTS`; `None` if free.
    pub crop_aspect: Option<usize>,
    /// Whether the user chose to remove noise without AI the last time.
    pub denoise_classic: bool,
    pub workspace: Workspace,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            look: Look::default(),
            reopen_folder: true,
            grouping: Grouping::default(),
            advance: true,
            crop_aspect: None,
            denoise_classic: false,
            workspace: Workspace::default(),
        }
    }
}

impl Settings {
    /// Unknown values are replaced by the default.
    fn from_json(json: &Value) -> Self {
        let name = |key| json.get(key).and_then(Value::as_str);
        let theme = |theme: &Theme| Some(theme.name()) == name("theme");
        let accent = |accent: &Accent| Some(accent.name()) == name("accent");
        let grouping = |grouping: &Grouping| Some(grouping.name()) == name("grouping");
        Self {
            look: Look {
                theme: Theme::ALL.into_iter().find(theme).unwrap_or_default(),
                accent: Accent::ALL.into_iter().find(accent).unwrap_or_default(),
            },
            reopen_folder: json
                .get("reopen_folder")
                .and_then(Value::as_bool)
                .unwrap_or(Self::default().reopen_folder),
            grouping: Grouping::ALL.into_iter().find(grouping).unwrap_or_default(),
            advance: json
                .get("advance")
                .and_then(Value::as_bool)
                .unwrap_or(Self::default().advance),
            crop_aspect: name("crop_aspect")
                .and_then(|name| ASPECTS.iter().position(|aspect| aspect.0 == name)),
            denoise_classic: json
                .get("denoise_classic")
                .and_then(Value::as_bool)
                .unwrap_or(Self::default().denoise_classic),
            workspace: json
                .get("workspace")
                .map_or_else(Workspace::default, Workspace::from_json),
        }
    }

    fn to_json(self) -> Value {
        json!({
            "theme": self.look.theme.name(),
            "accent": self.look.accent.name(),
            "reopen_folder": self.reopen_folder,
            "grouping": self.grouping.name(),
            "advance": self.advance,
            "crop_aspect": self.crop_aspect.map(|index| ASPECTS[index].0),
            "denoise_classic": self.denoise_classic,
            "workspace": self.workspace.to_json(),
        })
    }
}

/// A folder with files that can be made again.
struct Cache {
    /// `None` if the system has no place for it.
    folder: Option<PathBuf>,
    /// Of the files in it.
    extension: &'static str,
    note: &'static str,
    /// Size in bytes; `None` while it is measured or cleaned.
    size: Option<u64>,
    /// Why it could not be cleaned.
    error: Option<String>,
}

/// Position of a cache, its size, and why it could not be cleaned.
type Measured = (usize, u64, Option<String>);

/// Whether the connection to Immich works.
enum Test {
    Running(mpsc::Receiver<Result<String, String>>),
    /// The version of the server, or what is wrong.
    Done(Result<String, String>),
}

pub struct SettingsDialog {
    pub settings: Settings,
    /// Not in `settings`, as the key is a secret and gets its own file.
    pub immich: Connection,
    immich_file: Option<PathBuf>,
    /// As in the file.
    saved_immich: Connection,
    test: Option<Test>,
    /// Where the settings are saved.
    file: Option<PathBuf>,
    /// As on the previous frame, and when it last changed, if that is not saved yet.
    last_workspace: Option<Workspace>,
    workspace_changed: Option<f64>,
    is_open: bool,
    /// Set when the user wants to choose a folder.
    pick: Option<Pick>,
    /// Why a folder could not be added.
    places_error: Option<String>,
    /// The same for the archive.
    archive_error: Option<String>,
    group: Group,
    search: String,
    caches: [Cache; 4],
    sender: mpsc::Sender<Measured>,
    measured: mpsc::Receiver<Measured>,
}

impl SettingsDialog {
    /// Uses the settings from `file`, and saves changes there. The others are
    /// the folders for thumbnails, denoised and merged photos, and copies from the network.
    pub fn new(
        file: Option<PathBuf>,
        [thumbnails, denoised, merged, originals]: [Option<PathBuf>; 4],
    ) -> Self {
        let json = file.as_ref().and_then(|file| fs::read(file).ok());
        let json = json.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        let (sender, measured) = mpsc::channel();
        let cache = |folder, extension, note| Cache {
            folder,
            extension,
            note,
            size: None,
            error: None,
        };
        Self {
            settings: json.map_or_else(Settings::default, |json| Settings::from_json(&json)),
            immich: Connection::default(),
            immich_file: None,
            saved_immich: Connection::default(),
            test: None,
            file,
            last_workspace: None,
            workspace_changed: None,
            is_open: false,
            pick: None,
            places_error: None,
            archive_error: None,
            group: Group::General,
            search: String::new(),
            caches: [
                cache(
                    thumbnails,
                    "jpg",
                    "Up to 1 GB. They are made again when you open a folder.",
                ),
                cache(
                    denoised,
                    "bin",
                    "Up to 4 GB. Photos are denoised again when you open them, which takes a while.",
                ),
                cache(
                    merged,
                    "bin",
                    "Up to 4 GB. They are merged again when you open them, which takes a while.",
                ),
                cache(
                    originals,
                    ANY,
                    "Up to 20 GB. Copies, so that they open quickly. The photos themselves stay in \
                     the network.",
                ),
            ],
            sender,
            measured,
        }
    }

    /// Uses the connection to Immich from `file`, and saves changes there.
    pub fn load_immich(&mut self, file: PathBuf) {
        self.immich = Connection::load(&file);
        self.saved_immich = self.immich.clone();
        self.immich_file = Some(file);
    }

    pub fn save_immich(&mut self) -> Result<(), String> {
        if self.immich == self.saved_immich {
            return Ok(());
        }
        // Not tried again on every frame if it fails.
        self.saved_immich = self.immich.clone();
        let Some(file) = &self.immich_file else {
            return Ok(());
        };
        (self.immich.save(file))
            .map_err(|error| format!("Could not save the connection to Immich: {error}"))
    }

    pub fn is_open(&self) -> bool {
        self.is_open
    }

    pub fn open(&mut self, ctx: &Context) {
        self.is_open = true;
        self.search.clear();
        for index in 0..self.caches.len() {
            self.measure(ctx, index, false);
        }
    }

    /// Opens the page for Immich.
    pub fn open_connections(&mut self, ctx: &Context) {
        self.open(ctx);
        self.group = Group::Connections;
    }

    /// Finds out the size of a cache in the background, maybe after cleaning it.
    fn measure(&mut self, ctx: &Context, index: usize, clean_first: bool) {
        let cache = &mut self.caches[index];
        let Some(folder) = cache.folder.clone() else {
            return;
        };
        (cache.size, cache.error) = (None, None);
        let (extension, sender, ctx) = (cache.extension, self.sender.clone(), ctx.clone());
        thread::spawn(move || {
            let result = if clean_first {
                clean(&folder, extension)
            } else {
                Ok(())
            };
            let error = result.err().map(|error| error.to_string());
            // Fails only when the app is closing.
            let _ = sender.send((index, size(&folder, extension), error));
            ctx.request_repaint();
        });
    }

    /// Remembers how the list of photos is divided.
    pub fn set_grouping(&mut self, grouping: Grouping) -> Result<(), String> {
        if self.settings.grouping == grouping {
            return Ok(());
        }
        self.settings.grouping = grouping;
        self.save()
            .map_err(|error| format!("Could not save the settings: {error}"))
    }

    /// Remembers whether rating a photo moves on to the next one.
    pub fn set_advance(&mut self, advance: bool) -> Result<(), String> {
        if self.settings.advance == advance {
            return Ok(());
        }
        self.settings.advance = advance;
        self.save()
            .map_err(|error| format!("Could not save the settings: {error}"))
    }

    /// Remembers the shape for the next photo that is cropped.
    pub fn set_crop_aspect(&mut self, aspect: Option<usize>) -> Result<(), String> {
        if self.settings.crop_aspect == aspect {
            return Ok(());
        }
        self.settings.crop_aspect = aspect;
        self.save()
            .map_err(|error| format!("Could not save the settings: {error}"))
    }

    /// Remembers the method for the next photo that is denoised.
    pub fn set_denoise_classic(&mut self, classic: bool) -> Result<(), String> {
        if self.settings.denoise_classic == classic {
            return Ok(());
        }
        self.settings.denoise_classic = classic;
        self.save()
            .map_err(|error| format!("Could not save the settings: {error}"))
    }

    /// Saves the workspace once it has not changed for `delay` seconds. Returns how many
    /// of them are left.
    pub fn set_workspace(
        &mut self,
        workspace: Workspace,
        now: f64,
        delay: f64,
    ) -> Result<Option<f64>, String> {
        // What the window makes of the settings at the start is no change.
        if self.last_workspace.is_some_and(|last| last != workspace) {
            self.workspace_changed = Some(now);
        }
        self.last_workspace = Some(workspace);
        let Some(changed) = self.workspace_changed else {
            return Ok(None);
        };
        let remaining = changed + delay - now;
        if remaining > 0.0 {
            return Ok(Some(remaining));
        }
        self.save_workspace().map(|()| None)
    }

    /// Saves the last changes of the workspace now, if there are any.
    pub fn save_workspace(&mut self) -> Result<(), String> {
        let changed = self.workspace_changed.take().and(self.last_workspace);
        let Some(workspace) = changed.filter(|new| *new != self.settings.workspace) else {
            return Ok(());
        };
        self.settings.workspace = workspace;
        self.save()
            .map_err(|error| format!("Could not save the settings: {error}"))
    }

    fn save(&self) -> io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        if let Some(folder) = file.parent() {
            fs::create_dir_all(folder)?;
        }
        // Replaced in one step, so that a crash cannot leave half of it.
        let temporary = file.with_extension("tmp");
        fs::write(&temporary, format!("{:#}\n", self.settings.to_json()))?;
        fs::rename(&temporary, file)
    }

    /// The folder the user wants to choose, if any.
    pub fn take_pick(&mut self) -> Option<Pick> {
        self.pick.take()
    }

    /// Shows the dialog if it is open. Fails if the settings could not be saved.
    pub fn show(&mut self, ctx: &Context, places: &mut Places) -> Result<(), String> {
        while let Ok((index, size, error)) = self.measured.try_recv() {
            self.caches[index].size = Some(size);
            self.caches[index].error = error;
        }
        if !self.is_open {
            return Ok(());
        }
        let before = self.settings;
        let frame = Frame::popup(&ctx.style())
            .fill(theme::background())
            .inner_margin(Margin::same(16));
        let modal = Modal::new("settings".into())
            .frame(frame)
            .show(ctx, |ui| self.contents(ui, places));
        if modal.inner || modal.should_close() {
            self.is_open = false;
        }
        // Not on every letter that is typed.
        if !self.is_open || ctx.memory(|m| m.focused()).is_none() {
            self.save_immich()?;
        }
        if self.settings == before {
            return Ok(());
        }
        theme::apply(ctx, self.settings.look);
        // Some of this frame was drawn with the old colors.
        ctx.request_repaint();
        self.save()
            .map_err(|error| format!("Could not save the settings: {error}"))
    }

    /// Returns true if the user wants to close the dialog.
    fn contents(&mut self, ui: &mut Ui, places: &mut Places) -> bool {
        ui.set_width(760.0);
        ui.spacing_mut().item_spacing.y = 10.0;
        let mut close = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Settings").size(18.0));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                close = ui.button("Close").on_hover_text("Esc").clicked();
            });
        });
        let was_searching = !self.search.is_empty();
        search_field(
            ui,
            &mut self.search,
            Id::new("settings search"),
            "Search settings",
        );
        if was_searching && self.search.is_empty() {
            // Esc has cleared the search, and must not close the dialog as well.
            ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        }
        let searching = !self.search.trim().is_empty();
        ui.horizontal_top(|ui| {
            // The same for all groups, so that the dialog does not jump.
            let height = (ui.ctx().content_rect().height() - OTHER_HEIGHT).clamp(300.0, 520.0);
            ui.set_height(height);
            ui.allocate_ui_with_layout(vec2(120.0, height), Layout::top_down(Align::Min), |ui| {
                ui.set_width(120.0);
                ui.spacing_mut().item_spacing.y = 4.0;
                self.groups(ui, searching);
            });
            ui.vertical(|ui| {
                ScrollArea::vertical()
                    .id_salt((self.group.name(), searching))
                    .auto_shrink(false)
                    .show(ui, |ui| self.entries(ui, places, searching));
            });
        });
        close
    }

    fn groups(&mut self, ui: &mut Ui, searching: bool) {
        for group in Group::ALL {
            let button = Button::new(group.name())
                .selected(!searching && self.group == group)
                .frame_when_inactive(false)
                .min_size(vec2(120.0, 28.0));
            if ui.add(button).clicked() {
                self.group = group;
                self.search.clear();
            }
        }
    }

    fn entries(&mut self, ui: &mut Ui, places: &mut Places, searching: bool) {
        let mut found = false;
        for entry in &ENTRIES {
            let group = entry.group.name();
            let shown = if searching {
                let text = format!("{} {group} {}", entry.name, entry.keywords);
                matches(&text, &self.search)
            } else {
                entry.group == self.group
            };
            if !shown {
                continue;
            }
            found = true;
            card(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.label(RichText::new(entry.name).size(14.0));
                    if searching {
                        // Shows where to find it next time.
                        ui.label(dim(group).size(11.0));
                    }
                });
                self.entry(ui, places, entry.content);
            });
        }
        if !found {
            card(ui, |ui| ui.label(dim("No matching settings")));
        }
    }

    fn entry(&mut self, ui: &mut Ui, places: &mut Places, content: Content) {
        let look = &mut self.settings.look;
        match content {
            Content::Theme => {
                ui.horizontal(|ui| {
                    for theme in Theme::ALL {
                        let button = Button::new(theme.name()).selected(look.theme == theme);
                        if ui.add(button).clicked() {
                            look.theme = theme;
                        }
                    }
                });
            }
            Content::Accent => accents(ui, look),
            Content::ReopenFolder => {
                ui.checkbox(&mut self.settings.reopen_folder, "Open the last folder");
            }
            Content::NewPhotos => self.new_photos(ui, places),
            Content::Archive => self.archive(ui, places),
            Content::Library => self.library(ui, places),
            Content::Immich => self.immich(ui),
            Content::Cache(index) => {
                if self.cache(ui, index) {
                    self.measure(ui.ctx(), index, true);
                }
            }
            Content::Help => {
                ui.label(dim(
                    "Opens in your browser. You can also press F1 at any time.",
                ));
                for (name, page) in HELP_PAGES {
                    let address = format!("{HELP}{page}");
                    ui.hyperlink_to(name, &address).on_hover_text(&address);
                }
            }
            Content::Version => {
                ui.horizontal(|ui| {
                    let icon = icon::texture(ui.ctx());
                    ui.add(Image::new(&icon).fit_to_exact_size(icon::SIZE));
                    ui.vertical(|ui| {
                        ui.label(format!("Version {}", env!("CARGO_PKG_VERSION")));
                        ui.label(dim("Copyright © 2026 Boris Brock"));
                        ui.label(dim("Free software, under the GNU AGPL 3.0"));
                    });
                });
            }
            Content::Links => {
                ui.hyperlink_to("Project on GitHub", REPOSITORY)
                    .on_hover_text(REPOSITORY);
                let issues = format!("{REPOSITORY}/issues");
                ui.hyperlink_to("Report a problem or suggest something", &issues)
                    .on_hover_text(&issues);
            }
        }
    }

    fn new_photos(&mut self, ui: &mut Ui, places: &Places) {
        ui.label(dim(
            "\"Import…\" copies the photos from your camera or memory card into this folder. It is \
             always in your list of folders.",
        ));
        let folder = places.new_photos.as_deref();
        let path = folder.map_or("No folder".to_owned(), share::display);
        if folder_row(ui, &path, "Change…", "Change the folder for new photos") {
            self.pick = Some(Pick::ImportTo);
        }
    }

    fn archive(&mut self, ui: &mut Ui, places: &mut Places) {
        ui.label(dim(
            "A place for finished folders, on this computer, a USB disk or a NAS. To move one \
             there, open the list of folders, point to the folder and click the archive icon.",
        ));
        if let Some(folder) = &places.archive {
            let path = share::display(folder);
            if folder_row(ui, &path, "Remove", "Remove the archive") {
                self.archive_error = places.set_archive(None).err();
            }
        }
        let mut text = std::mem::take(&mut places.archive_address);
        let id = Id::new("address of the archive");
        let choose = match places.archive {
            Some(_) => "Change…",
            None => "Choose folder…",
        };
        match folder_field(ui, id, &mut text, &mut self.archive_error, choose, "Use") {
            Some(Folder::Choose) => self.pick = Some(Pick::Archive),
            Some(Folder::Typed(folder)) => {
                text.clear();
                self.archive_error = places.set_archive(Some(folder)).err();
            }
            None => {}
        }
        places.archive_address = text;
        row(ui, "Place", |ui| {
            pattern(ui, places, &mut self.archive_error);
            match example(places) {
                Ok(example) => ui.label(dim(&example)),
                Err(problem) => ui.label(RichText::new(problem).color(theme::accent())),
            };
        });
    }

    fn library(&mut self, ui: &mut Ui, places: &mut Places) {
        ui.label(dim(
            "Do you already have folders with photos? Add them here to see them in your list of \
             folders, which opens with the button at the top left. They can also be on a USB disk \
             or a NAS. The photos stay where they are.",
        ));
        let mut gone = None;
        for folder in places.folders() {
            let path = share::display(folder);
            if folder_row(ui, &path, "Remove", &format!("Remove: {path}")) {
                gone = Some(folder.clone());
            }
        }
        if let Some(folder) = gone {
            self.places_error = places.remove(&folder).err();
        }
        let mut text = std::mem::take(&mut places.address);
        let id = Id::new("address of a folder");
        match folder_field(
            ui,
            id,
            &mut text,
            &mut self.places_error,
            "Add folder…",
            "Add",
        ) {
            Some(Folder::Choose) => self.pick = Some(Pick::Library),
            Some(Folder::Typed(folder)) => {
                text.clear();
                self.places_error = places.add(folder).err();
            }
            None => {}
        }
        places.address = text;
    }

    fn immich(&mut self, ui: &mut Ui) {
        ui.label(dim(
            "Your own server for photos. Once it is set up, you can export to it.",
        ));
        let before = self.immich.clone();
        let Connection { address, key } = &mut self.immich;
        for (name, text, hint, is_secret) in [
            ("Address", address, "photos.example.org", false),
            ("API key", key, "", true),
        ] {
            ui.horizontal(|ui| {
                let label = ui.allocate_ui_with_layout(
                    vec2(60.0, 26.0),
                    Layout::left_to_right(Align::Center),
                    |ui| {
                        ui.set_min_width(60.0);
                        ui.label(name)
                    },
                );
                let field = TextEdit::singleline(text)
                    .hint_text(RichText::new(hint).color(theme::text_dim()))
                    .background_color(theme::field())
                    .password(is_secret)
                    .desired_width(300.0);
                ui.add(field).labelled_by(label.inner.id);
            });
        }
        if self.immich != before {
            self.test = None;
        }
        let url = self.immich.url();
        if url.as_ref().is_some_and(|url| url.starts_with("http://")) {
            let text = "Without encryption. Fine at home, but not over the internet.";
            ui.label(dim(text).size(11.0));
        }
        if url.is_none() && !self.immich.address.trim().is_empty() {
            let text = RichText::new("This is not a valid address").size(11.0);
            ui.label(text.color(theme::accent()));
        }
        if let Some(Test::Running(receiver)) = &self.test
            && let Ok(result) = receiver.try_recv()
        {
            self.test = Some(Test::Done(result));
        }
        ui.horizontal(|ui| {
            let is_running = matches!(self.test, Some(Test::Running(_)));
            let can_test = self.immich.is_complete() && !is_running;
            if ui.add_enabled(can_test, Button::new("Test")).clicked() {
                let connection = self.immich.clone();
                let receiver = immich::in_background(ui.ctx(), move || {
                    let client = Client::for_dialog(&connection)?;
                    client.check(true).map_err(immich::Error::text)
                });
                self.test = Some(Test::Running(receiver));
            }
            let create = ui.add_enabled(url.is_some(), Button::new("Create a key…"));
            if create.clicked()
                && let Some(url) = &url
            {
                let page = format!("{url}/user-settings?isOpen=api-keys");
                ui.ctx().open_url(OpenUrl::new_tab(page));
            }
        });
        match &self.test {
            None => {}
            Some(Test::Running(_)) => {
                ui.label(dim("Connecting…"));
            }
            Some(Test::Done(Ok(version))) => {
                ui.label(format!("Connected to Immich {version}"));
            }
            Some(Test::Done(Err(error))) => {
                ui.label(RichText::new(error).color(theme::accent()));
            }
        }
        let rights = immich::RIGHTS.join(", ");
        let text = format!(
            "The key needs only these permissions: {rights}. It cannot be used to view, download \
             or delete photos."
        );
        ui.label(dim(&text).size(11.0));
        let address = format!("{HELP}{IMMICH_HELP}");
        ui.hyperlink_to("How to create a key", &address)
            .on_hover_text(&address);
    }

    /// Returns true if the user wants to clean it.
    fn cache(&self, ui: &mut Ui, index: usize) -> bool {
        let cache = &self.caches[index];
        let Some(folder) = &cache.folder else {
            ui.label(dim("There is no folder for caches on this system"));
            return false;
        };
        let path = folder.display().to_string();
        ui.add(Label::new(dim(&path)).truncate());
        ui.label(dim(cache.note).size(11.0));
        if let Some(error) = &cache.error {
            let text = format!("Could not delete everything: {error}");
            ui.label(RichText::new(text).color(theme::accent()));
        }
        ui.horizontal(|ui| {
            let name = ENTRIES
                .iter()
                .find(|entry| entry.content == Content::Cache(index))
                .map_or("", |entry| entry.name);
            let button = ui.add_enabled(
                cache.size.is_some_and(|size| size > 0),
                Button::new("Clean"),
            );
            let enabled = button.enabled();
            button.widget_info(|| {
                WidgetInfo::labeled(WidgetType::Button, enabled, format!("Clean: {name}"))
            });
            ui.label(match cache.size {
                Some(size) => format_size(size),
                None => "…".to_owned(),
            });
            button.clicked()
        })
        .inner
    }
}

fn dim(text: &str) -> RichText {
    RichText::new(text).color(theme::text_dim())
}

/// A path with a button at the right. Returns whether that was clicked.
fn folder_row(ui: &mut Ui, path: &str, button: &str, label: &str) -> bool {
    let size = vec2(ui.available_width(), 24.0);
    let layout = Layout::right_to_left(Align::Center);
    let row = ui.allocate_ui_with_layout(size, layout, |ui| {
        let button = ui.button(button);
        button.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, label));
        ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
            ui.add(Label::new(path).truncate()).on_hover_text(path);
        });
        button.clicked()
    });
    row.inner
}

fn accents(ui: &mut Ui, look: &mut Look) {
    ui.horizontal(|ui| {
        for accent in Accent::ALL {
            let (rect, response) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::click());
            let selected = look.accent == accent;
            response.widget_info(|| {
                WidgetInfo::selected(WidgetType::RadioButton, true, selected, accent.name())
            });
            let painter = ui.painter();
            painter.circle_filled(rect.center(), 9.0, accent.color(look.theme));
            let ring = if selected {
                Some(theme::text())
            } else if response.hovered() || response.has_focus() {
                Some(theme::text_dim())
            } else {
                None
            };
            if let Some(color) = ring {
                painter.circle_stroke(rect.center(), 12.5, Stroke::new(1.5_f32, color));
            }
            if response.clicked() {
                look.accent = accent;
            }
            response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(accent.name());
        }
    });
}

/// The files of a cache, including half-written ones. Anything else in the
/// folder is not ours.
fn files(folder: &Path, extension: &str) -> io::Result<Vec<fs::DirEntry>> {
    let entries = match fs::read_dir(folder) {
        Ok(entries) => entries,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let is_ours = |entry: &fs::DirEntry| {
        let path = entry.path();
        entry.file_type().is_ok_and(|file| file.is_file())
            && (is_cached(&path, extension) || path.extension().is_some_and(|ext| ext == "tmp"))
    };
    Ok(entries.flatten().filter(is_ours).collect())
}

fn size(folder: &Path, extension: &str) -> u64 {
    let files = files(folder, extension).unwrap_or_default();
    let sizes = files.iter().filter_map(|file| file.metadata().ok());
    sizes.map(|file| file.len()).sum()
}

/// Deletes as much as possible, and returns the first error.
fn clean(folder: &Path, extension: &str) -> io::Result<()> {
    let mut result = Ok(());
    for file in files(folder, extension)? {
        match fs::remove_file(file.path()) {
            // Someone else was faster, for example when a file was completed.
            Err(error) if error.kind() != io::ErrorKind::NotFound => {
                result = result.and(Err(error));
            }
            _ => {}
        }
    }
    result
}

fn format_size(bytes: u64) -> String {
    match bytes {
        0 => "Empty".to_owned(),
        1..1_000_000 => format!("{} kB", bytes.div_ceil(1000)),
        1_000_000..1_000_000_000 => format!("{:.1} MB", bytes as f64 / 1e6),
        _ => format!("{:.2} GB", bytes as f64 / 1e9),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{brush, retouch};

    #[test]
    fn settings_survive_saving_and_damage() {
        let settings = Settings {
            look: Look {
                theme: Theme::Light,
                accent: Accent::Blue,
            },
            reopen_folder: false,
            grouping: Grouping::Time,
            advance: false,
            crop_aspect: Some(4),
            denoise_classic: true,
            workspace: Workspace {
                window: [1000.5, 700.0],
                maximized: true,
                library: 200.0,
                tools: 400.0,
                brush: brush::Brush {
                    size: 10.0,
                    softness: 20.0,
                    strength: 30.0,
                    ..Default::default()
                },
                retouch: retouch::Brush {
                    section: retouch::Section::Spots,
                    size: 40.0,
                    softness: 60.0,
                },
                sensitivity: 70.0,
                blemishes: 35.0,
            },
        };
        assert_eq!(Settings::from_json(&settings.to_json()), settings);
        let odd = json!({"theme": 3, "accent": "Blue"});
        let read = Settings::from_json(&odd).look;
        assert_eq!((read.theme, read.accent), (Theme::Dark, Accent::Blue));
        assert_eq!(Settings::from_json(&json!([])), Settings::default());
        let odd = json!({"workspace": {"window": {"width": 1, "height": "x"}, "brush": 3}});
        let read = Settings::from_json(&odd).workspace;
        assert_eq!(read.window, [900.0, 900.0]);
        assert_eq!(read.brush, brush::Brush::default());
        // From before the tabs were next to the tools, which keep their width.
        let old = json!({"workspace": {"window": {"tools": 330.0}}});
        assert_eq!(Settings::from_json(&old).workspace.tools, 386.0);
    }

    #[test]
    fn sizes_are_readable() {
        let sizes = [0, 1, 1_000, 2_500_000, 3_210_000_000].map(format_size);
        assert_eq!(sizes, ["Empty", "1 kB", "1 kB", "2.5 MB", "3.21 GB"]);
    }
}
