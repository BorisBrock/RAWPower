#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod analysis;
mod archive;
mod archive_dialog;
mod auto;
mod blemishes;
mod brush;
mod color_editor;
mod colors;
mod copies;
mod crop;
mod curve;
mod demosaic;
mod denoise;
mod encode;
mod export;
mod export_dialog;
mod eyes;
mod fill;
mod glide;
mod gpu;
mod grading;
mod grain;
mod groups;
mod heal;
mod highlights;
mod histogram;
mod icon;
mod immich;
mod import;
mod import_dialog;
mod info;
mod jpeg;
mod layers;
mod lens;
mod lensfun;
mod library;
mod lines;
mod loader;
mod local;
mod lock;
mod looks;
mod lut;
mod mcp;
mod merge_dialog;
mod merge_preview;
mod merged;
mod navigator;
mod network;
mod paste;
mod people;
mod perspective;
mod picker;
mod places;
mod preview;
mod profile;
mod raw;
mod remover;
mod resize;
mod retouch;
mod retoucher;
mod settings;
mod share;
mod sidecar;
mod slider;
mod smart;
mod strips;
mod symbols;
#[cfg(test)]
mod tests;
mod theme;
mod thumbnails;
mod tools;
mod variants;
mod viewer;
mod workspace;

use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
    time::Duration,
};

use archive::{Mover, Phase};
use archive_dialog::ArchiveDialog;
use auto::{Adjustment, Auto, STYLES};
use brush::{Brush, Stroke, Strokes};
use color_editor::ColorEdit;
use crop::{Action, Crop, CropTool};
use curve::End;
use denoise::{Denoiser, Method};
use eframe::egui::{
    self, Align, Align2, Button, CentralPanel, Color32, Event, FontId, Frame, Key,
    KeyboardShortcut, Layout, Margin, Modifiers, Rect, RichText, Sense, SidePanel, Spinner,
    TextEdit, TopBottomPanel, Ui, UiBuilder, Vec2, ViewportCommand, WidgetInfo, WidgetType, pos2,
    text_selection::LabelSelectionState, vec2,
};
use eframe::egui_wgpu::{RenderState, WgpuConfiguration, WgpuSetup, WgpuSetupCreateNew};
use eframe::wgpu::Dx12Compiler;
use export::{Exporter, Job};
use export_dialog::{Answer, ExportDialog, Scope};
use gpu::{Corners, GpuPhoto, Output, PICKED, Renderer};
use heal::Spots;
use histogram::{Clipping, Histogram};
use import_dialog::ImportDialog;
use info::InfoLoader;
use layers::{BACKGROUND, LayerId, Layers, MAX_COLORS, Painting, Place, Shape, Stack, WHEEL_STEP};
use library::{EditsRequest, Library};
use lines::LineFinder;
use loader::Loader;
use lut::Luts;
use merge_dialog::{MergeDialog, Merging, Outcome as Merged, Task};
use merged::Kind;
use network::{Engine, Model};
use paste::{Order, PasteDialog, Paster};
use people::{Chooser, Face, Who};
use picker::{Area, Picker, Picking};
use places::{Choice, Places};
use retouch::{Removing, Retouch, Screen, Search};
use retoucher::{DustCopier, News, Retoucher};
use settings::{FIRST_STEPS, HELP, SettingsDialog};
use sidecar::{Done, Edits, Mark, Saver};
use smart::{EyeLayer, MaskFinder, Outcome, Smart, Wish};
use symbols::{Symbol, SymbolButton};
use tools::{
    DENOISE, DENOISE_CLASSIC, DENOISE_FULLY, Hidden, NEW_HDR, PanelPhoto, Picture, Request,
    SMOOTH_SIZE, TONE_MAPPING, ToolsPanel, UNEDITED, Values, smooth_size,
};
use viewer::{Controls, View};

const TITLE: &str = "Raw Power";
/// Width of the main view that the tools leave free if possible.
const MIN_VIEW: f32 = 320.0;
/// Opens the help in the browser.
const SHOW_HELP: Key = Key::F1;
const OPEN: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const IMPORT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::I);
const EXPORT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::E);
/// Makes one photo of the selected ones.
const MERGE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::M);
const SETTINGS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma);
const FIT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num0);
const ACTUAL_SIZE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Num1);
const ZOOM_IN: [KeyboardShortcut; 2] = [
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Plus),
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Equals),
];
const ZOOM_OUT: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Minus);
const COMPARE: Key = Key::B;
/// Opens the list of places.
const PLACES: Key = Key::L;
const CROP: Key = Key::R;
/// Draws guides for the perspective while cropping. With Shift, it finds them.
const GUIDES: Key = Key::G;
const RETOUCH: Key = Key::H;
const AUTO: Key = Key::A;
const STYLE_MENU: &str = "styles";
/// Picks a color for the color editor.
const PICK: Key = Key::P;
/// Pick a gray area for the white balance.
const PICK_GRAY: Key = Key::W;
/// Shows the mask of the selected layer.
const MASK: Key = Key::M;
/// Marks lost shadows and highlights.
const CLIPPING: Key = Key::J;
/// Switches between painting and erasing.
const ERASE: Key = Key::E;
const SMALLER: Key = Key::OpenBracket;
const LARGER: Key = Key::CloseBracket;
const SWAP: Key = Key::X;
/// The same key as `SWAP`, which only works while cropping.
const REJECT: Key = Key::X;
const UNDO: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Z);
const REDO: [KeyboardShortcut; 2] = [
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::Z),
    KeyboardShortcut::new(Modifiers::COMMAND, Key::Y),
];
/// Only for display: egui turns these into events of their own.
const COPY: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::C);
const PASTE: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::V);
/// Pastes to several photos.
const PASTE_MORE: KeyboardShortcut =
    KeyboardShortcut::new(Modifiers::COMMAND.plus(Modifiers::SHIFT), Key::V);
/// The number of stars is the position.
const RATINGS: [Key; 6] = [
    Key::Num0,
    Key::Num1,
    Key::Num2,
    Key::Num3,
    Key::Num4,
    Key::Num5,
];
/// The second click of a double-click is not for the photo if the first one picked a
/// color; in seconds.
const AFTER_PICKING: f64 = 0.5;
/// Colors are the average of this distance around the pointer, in points.
const PICK_REACH: f32 = 2.5;
/// Edits are saved when nothing has changed for this many seconds.
const SAVE_DELAY: f64 = 0.5;

/// What the user wants to choose a folder or files for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    Open,
    Export,
    ImportFrom,
    ImportTo,
    /// A folder for the library.
    Library,
    /// The folder that is the archive.
    Archive,
    Luts,
}

/// Something Ctrl+Z takes back, or Ctrl+Shift+Z does again.
enum Undo {
    /// The library knows which one.
    Rating,
    /// A photo and the edits to return to.
    Edits(PathBuf, Box<Edits>),
    /// Spots that were added to other photos, or still are.
    CopiedDust(Vec<(PathBuf, Spots)>),
    /// Photos that edits were pasted to, and the values to return to.
    Pasted(Vec<(PathBuf, Values)>),
}

struct App {
    library: Library,
    /// `None` without a GPU, which only happens in tests.
    loader: Option<Loader>,
    /// `None` without a GPU.
    histogram: Option<Histogram>,
    /// The one behind the tone curve, while that is shown. `None` without a GPU.
    curve_histogram: Option<Histogram>,
    /// `None` without a GPU.
    auto: Option<Auto>,
    /// What the styles of Auto do with a photo, while their menu is open.
    styles: Option<(PathBuf, [Adjustment; STYLES.len()])>,
    /// The style that the user points at, to see it in the photo.
    pointed_style: Option<Adjustment>,
    /// Whether the menu was opened with the keyboard, which needs a place to start.
    focus_styles: bool,
    /// `None` without a GPU.
    renderer: Option<Renderer>,
    /// Those of the renderer, if there is one.
    luts: Luts,
    /// Set until the dialog to choose files for them is open.
    import_luts: bool,
    /// `None` until `enable_denoise`.
    denoiser: Option<Denoiser>,
    /// Set while asking whether to download the model for it.
    confirm_download: bool,
    /// What all neural networks share.
    engine: Engine,
    /// `None` until `enable_smart_masks`.
    mask_finder: Option<MaskFinder>,
    /// Set while asking whether to download the network for this.
    confirm_smart: Option<Smart>,
    /// What to do with a photo once the network is there.
    wanted_smart: Option<(PathBuf, Smart)>,
    /// While the user has to choose a person in the photo.
    chooser: Option<Chooser>,
    /// Whose skin should be found.
    wanted_skin: Option<Who>,
    /// Whether their eyes are meant, and not the skin.
    wants_eyes: bool,
    /// Whether the layer for dark circles should be selected once the eyes are found.
    wants_dark_circles: bool,
    /// Pick the color of this part of the photo, and how much of it is skin.
    skin_to_pick: Option<(Corners, Vec<f32>)>,
    /// The color that is being picked is that one.
    picks_skin: bool,
    /// The end of which tone curve the last click was for, as an index in `Curves`.
    picked_end: Option<(End, usize)>,
    settings: SettingsDialog,
    exporter: Exporter,
    export_dialog: ExportDialog,
    import_dialog: ImportDialog,
    archive: ArchiveDialog,
    /// The cache for thumbnails.
    thumbnails: Option<PathBuf>,
    /// A folder that was closed to move it, and is opened again afterwards.
    closed_folder: Option<PathBuf>,
    /// Set while asking whether to stop the export or import by closing the app.
    confirm_close: bool,
    info: InfoLoader,
    tools: ToolsPanel,
    view: View,
    /// Shows the photo without edits.
    compare: bool,
    hidden: Hidden,
    /// The photo in the main view.
    current: Option<PathBuf>,
    /// Edits of the current photo; the values are those of the background.
    values: Values,
    crop: Option<Crop>,
    layers: Layers,
    retouch: Spots,
    /// The layer the tools change.
    selected: LayerId,
    /// Whether the photo is shown with its mask.
    show_mask: bool,
    /// The layer whose mask the user does not want to see, even if it has no edits yet.
    hidden_mask: Option<LayerId>,
    painting: Painting,
    /// Copied edits, and their photo. The crop is not among them,
    /// as it rarely fits another photo, and neither are the layers and removed spots.
    copied: Option<(PathBuf, Values)>,
    /// Set while asking which photos to paste to.
    paste_dialog: Option<PasteDialog>,
    paster: Option<Paster>,
    /// What pasting to several photos has done, until the user has read it.
    paste_status: Option<String>,
    /// Set while asking how to merge photos.
    merge_dialog: Option<MergeDialog>,
    /// With the photo that was open at the start.
    merging: Option<(Merging, Option<PathBuf>)>,
    /// What merging has done, until the user has read it.
    merge_status: Option<String>,
    /// Set while cropping. Changes go to `crop` when done.
    crop_tool: Option<CropTool>,
    /// Finds lines for the perspective. `None` without a GPU.
    line_finder: Option<LineFinder>,
    retouch_tool: Retouch,
    /// `None` without a GPU.
    retoucher: Option<Retoucher>,
    /// Set until the user has seen the result.
    dust_copier: Option<DustCopier>,
    /// Set while asking whether to copy dust.
    confirm_dust: bool,
    /// `None` without a GPU.
    picker: Option<Picker>,
    /// Reads the color below the pointer for the histogram. `None` without a GPU.
    probe: Option<Picker>,
    /// The lost areas that are marked in the photo.
    clipping: Clipping,
    /// What a click on the photo picks, if anything.
    picking: Option<Picking>,
    /// When that happened last.
    last_pick: f64,
    /// Whether a text field had the focus on the previous frame.
    was_typing: bool,
    /// Edits of all photos shown so far, as last passed to `saver`.
    edits: HashMap<PathBuf, Edits>,
    saver: Saver,
    /// The edits on the previous frame, and when they last changed.
    last_edits: Edits,
    last_change: f64,
    /// The latest change last.
    undo: Vec<Undo>,
    /// What was taken back, the latest last. Any new change clears it.
    redo: Vec<Undo>,
    /// The edits of the current photo after the last change in `undo`.
    settled: Edits,
    /// Rejected photos, while asking whether to move them to the trash.
    confirm_trash: Option<Vec<PathBuf>>,
    /// How many rejected photos stay, as variants of them do.
    kept_for_variants: usize,
    /// Finds out which of these are part of merged photos that stay.
    needed: Option<mpsc::Receiver<Vec<PathBuf>>>,
    /// What to tell the user about that.
    needed_text: Option<String>,
    /// Why edits could not be loaded or saved.
    warning: Option<String>,
    /// Whether it tells about a new variant, which saving the next change must not remove.
    keep_warning: bool,
    /// Set while the file dialog of the system is open. It gets nothing if that was cancelled.
    dialog: Option<(Pick, mpsc::Receiver<Vec<PathBuf>>)>,
    /// The folder opened last, maybe before the app was started.
    last_folder: Option<PathBuf>,
    /// Whether the window was active on the previous frame.
    was_focused: bool,
    /// Where `last_folder` is kept.
    last_folder_file: Option<PathBuf>,
}

impl App {
    fn new(
        ctx: &egui::Context,
        render_state: Option<&RenderState>,
        cache: Option<PathBuf>,
    ) -> Self {
        // Ctrl with +, - and 0 zooms the photo instead of the user interface.
        ctx.options_mut(|options| options.zoom_with_keyboard = false);
        let renderer = render_state.map(Renderer::new);
        let retoucher = renderer.clone().map(|r| Retoucher::new(ctx, r));
        Self {
            library: Library::new(ctx, cache.clone(), renderer.clone()),
            loader: renderer.clone().map(|renderer| Loader::new(ctx, renderer)),
            histogram: renderer.clone().map(Histogram::new),
            curve_histogram: renderer.clone().map(Histogram::new),
            auto: renderer.clone().map(Auto::new),
            styles: None,
            pointed_style: None,
            focus_styles: false,
            exporter: Exporter::new(ctx, renderer.clone()),
            export_dialog: ExportDialog::new(None),
            import_dialog: ImportDialog::new(None),
            archive: ArchiveDialog::default(),
            thumbnails: cache,
            closed_folder: None,
            confirm_close: false,
            luts: (renderer.as_ref()).map_or_else(Luts::default, |r| r.luts().clone()),
            import_luts: false,
            renderer: renderer.clone(),
            denoiser: None,
            confirm_download: false,
            engine: Engine::default(),
            mask_finder: None,
            confirm_smart: None,
            wanted_smart: None,
            chooser: None,
            wanted_skin: None,
            wants_eyes: false,
            wants_dark_circles: false,
            skin_to_pick: None,
            picks_skin: false,
            picked_end: None,
            settings: SettingsDialog::new(None, Default::default()),
            info: InfoLoader::new(ctx),
            tools: ToolsPanel::default(),
            view: View::default(),
            compare: false,
            hidden: Hidden::default(),
            current: None,
            values: UNEDITED,
            edits: HashMap::new(),
            saver: Saver::new(ctx),
            last_edits: Edits::default(),
            crop: None,
            layers: Layers::default(),
            retouch: Spots::default(),
            selected: BACKGROUND,
            show_mask: false,
            hidden_mask: None,
            painting: Painting::default(),
            copied: None,
            paste_dialog: None,
            paster: None,
            paste_status: None,
            merge_dialog: None,
            merging: None,
            merge_status: None,
            crop_tool: None,
            line_finder: renderer.clone().map(LineFinder::new),
            retouch_tool: Retouch::default(),
            retoucher,
            dust_copier: None,
            confirm_dust: false,
            picker: renderer.clone().map(Picker::new),
            probe: renderer.map(Picker::new),
            clipping: Clipping::default(),
            picking: None,
            last_pick: f64::NEG_INFINITY,
            was_typing: false,
            last_change: 0.0,
            undo: Vec::new(),
            redo: Vec::new(),
            settled: Edits::default(),
            confirm_trash: None,
            kept_for_variants: 0,
            needed: None,
            needed_text: None,
            warning: None,
            keep_warning: false,
            dialog: None,
            last_folder: None,
            was_focused: true,
            last_folder_file: None,
        }
    }

    /// `model` is where the model is kept once it is downloaded, and `cache` the
    /// folder for denoised photos.
    fn enable_denoise(&mut self, ctx: &egui::Context, model: PathBuf, cache: Option<PathBuf>) {
        let renderer = self.renderer.clone();
        let engine = self.engine.clone();
        self.denoiser = renderer.map(|r| Denoiser::new(ctx, r, engine, model, cache));
    }

    /// `folder` is where the networks are kept once they are downloaded.
    fn enable_smart_masks(&mut self, ctx: &egui::Context, folder: &Path) {
        let (renderer, engine) = (self.renderer.clone(), self.engine.clone());
        self.mask_finder = renderer.map(|r| MaskFinder::new(ctx, r, engine, folder));
    }

    /// Continues with what was saved.
    fn use_settings(&mut self, settings: SettingsDialog) {
        let saved = settings.settings;
        self.library.set_grouping(saved.grouping);
        self.library.advance = saved.advance;
        self.painting.brush = saved.workspace.brush;
        self.retouch_tool.brush = saved.workspace.retouch;
        self.retouch_tool.sensitivity = saved.workspace.sensitivity;
        self.retouch_tool.blemish_sensitivity = saved.workspace.blemishes;
        self.settings = settings;
    }

    /// Reads the folder opened last from `file`, and keeps it there from now on.
    fn load_last_folder(&mut self, file: PathBuf) {
        self.last_folder = fs::read_to_string(&file).ok().map(PathBuf::from);
        self.last_folder_file = Some(file);
    }

    fn save_last_folder(&self) -> io::Result<()> {
        // Paths that are not valid Unicode are only known until the app closes.
        if let Some(file) = &self.last_folder_file
            && let Some(path) = self.last_folder.as_deref().and_then(Path::to_str)
        {
            if let Some(folder) = file.parent() {
                fs::create_dir_all(folder)?;
            }
            fs::write(file, path)?;
        }
        Ok(())
    }

    /// Where the folder dialog starts; `None` for the default of the system.
    fn start_folder(&self) -> Option<&Path> {
        // It may be gone, for example with a memory card. Asking for one on a NAS that is
        // switched off could take very long.
        let folder = self.last_folder.as_deref()?;
        (!share::is_remote(folder) && folder.is_dir()).then_some(folder)
    }

    /// Opens `path`, or else the last folder if the settings say so.
    fn open_at_start(&mut self, ctx: &egui::Context, path: Option<PathBuf>) {
        if let Some(path) = path {
            self.open(ctx, path);
        } else if self.settings.settings.reopen_folder
            && let Some(folder) = self.last_folder.clone()
        {
            self.library.open(ctx, folder, true);
        }
    }

    /// Opens a folder, or the folder of a photo.
    fn open(&mut self, ctx: &egui::Context, path: PathBuf) {
        let path = std::path::absolute(&path).unwrap_or(path);
        if let Some(mover) = &self.archive.mover
            && mover.status().phase == Phase::Finishing
            && [&mover.job.from, &mover.job.to]
                .iter()
                .any(|folder| path.starts_with(folder))
        {
            // Edits could get lost, as its files are removed just now.
            self.warning = Some("This folder is being moved. It opens again soon.".to_owned());
            return;
        }
        self.view.fit();
        self.library.open(ctx, path, false);
    }

    fn show_archive_dialog(&mut self, ctx: &egui::Context) -> Option<Pick> {
        match self.archive.show(ctx, &mut self.library.places)? {
            archive_dialog::Answer::ChooseArchive => return Some(Pick::Archive),
            archive_dialog::Answer::Start(job) => self.start_moving(ctx, job),
        }
        None
    }

    fn start_moving(&mut self, ctx: &egui::Context, job: archive::Job) {
        // The old one first, as it may still write.
        self.archive.mover = None;
        self.set_moving(Some(job.clone()));
        self.archive.mover = Some(Mover::new(ctx, job, self.thumbnails.clone()));
    }

    /// Remembers which folder is being moved, in case the app is closed.
    fn set_moving(&mut self, job: Option<archive::Job>) {
        self.library.places.moving = job;
        if let Err(error) = self.library.places.save() {
            self.warning = Some(error);
        }
    }

    fn show_archive_status(&mut self, ui: &mut Ui) {
        let waiting = self.library.places.moving.clone();
        match archive_dialog::status(ui, &mut self.archive, waiting.as_ref()) {
            Some(archive_dialog::Wish::Open(folder)) => self.open(ui.ctx(), folder),
            Some(archive_dialog::Wish::Continue(job)) => {
                // It may have failed after this was noted.
                let is_removing = waiting.is_some_and(|waiting| waiting.is_removing);
                self.start_moving(ui.ctx(), archive::Job { is_removing, ..job });
            }
            Some(archive_dialog::Wish::Discard(job)) => {
                self.archive.mover = None;
                self.set_moving(None);
                archive::discard(job);
            }
            None => {}
        }
    }

    /// Lets go of a folder once it is copied, and shows it in its new place.
    fn update_archive(&mut self, ctx: &egui::Context) {
        let Some(mover) = &self.archive.mover else {
            return;
        };
        let job = mover.job.clone();
        match mover.status().phase {
            Phase::Ready if !mover.is_cancelled() => {
                let is_busy = self.exporter.is_running()
                    || self.import_dialog.is_importing()
                    || self.paster.is_some()
                    || self.merging.is_some()
                    || self
                        .dust_copier
                        .as_ref()
                        .is_some_and(|copier| copier.done < copier.total);
                if is_busy {
                    return;
                }
                self.finish_crop(Some(Action::Done));
                if let Some(folder) = self.library.folder()
                    && folder.starts_with(&job.from)
                {
                    self.closed_folder = Some(folder.to_owned());
                    self.library.close();
                }
                // Saves the edits.
                self.update_current(ctx);
                self.save_ratings();
                if self.saver.is_idle() {
                    self.set_moving(Some(archive::Job {
                        is_removing: true,
                        ..job
                    }));
                    if let Some(mover) = &self.archive.mover {
                        mover.finish();
                    }
                }
            }
            Phase::Done if self.library.places.moving.is_some() => {
                self.library.places.moving = None;
                if let Err(error) = self.library.places.moved(&job.from, &job.to) {
                    self.warning = Some(error);
                }
                self.forget_folder(&job.from);
                let new = |folder: &Path| Some(job.to.join(folder.strip_prefix(&job.from).ok()?));
                if let Some(folder) = self.last_folder.as_deref().and_then(new) {
                    self.last_folder = Some(folder);
                    if let Err(error) = self.save_last_folder() {
                        self.warning = Some(format!("Could not remember the folder: {error}"));
                    }
                }
                let folder = self.closed_folder.take().and_then(|folder| new(&folder));
                // Unless the user has opened another one.
                if let Some(folder) = folder.filter(|_| self.library.folder().is_none()) {
                    self.open(ctx, folder);
                }
            }
            Phase::Cancelled => {
                self.archive.mover = None;
                self.set_moving(None);
                self.reopen_closed(ctx);
            }
            Phase::Failed => self.reopen_closed(ctx),
            _ => {}
        }
    }

    /// Shows the folder again that could not be moved.
    fn reopen_closed(&mut self, ctx: &egui::Context) {
        if let Some(folder) = self.closed_folder.take()
            && self.library.folder().is_none()
        {
            self.open(ctx, folder);
        }
    }

    /// Photos in this folder have moved. If they come back, their edits may have changed.
    fn forget_folder(&mut self, folder: &Path) {
        let is_gone = |path: &PathBuf| path.starts_with(folder);
        self.saver.forget(folder);
        self.library.forget(folder);
        self.edits.retain(|path, _| !is_gone(path));
        self.forget_steps(is_gone);
    }

    /// Remembers a folder that could be opened.
    fn remember_folder(&mut self) {
        let Some(folder) = self.library.take_opened() else {
            return;
        };
        if let Err(error) = self.library.places.opened(&folder) {
            self.warning = Some(error);
        }
        if self.last_folder.as_ref() != Some(&folder) {
            self.last_folder = Some(folder);
            if let Err(error) = self.save_last_folder() {
                self.warning = Some(format!("Could not remember the folder: {error}"));
            }
        }
    }

    fn open_dialog(&mut self, ctx: &egui::Context, frame: &eframe::Frame, pick: Pick) {
        let (title, folder) = match pick {
            Pick::Open => ("Open folder", self.start_folder()),
            Pick::Export => ("Export to", self.export_dialog.start_folder()),
            Pick::ImportFrom => ("Import from", self.import_dialog.source()),
            Pick::ImportTo => ("Import to", self.import_dialog.target()),
            Pick::Library => ("Add a folder to the library", self.start_folder()),
            Pick::Archive => ("Choose the archive", self.start_folder()),
            Pick::Luts => ("Import LUTs", None),
        };
        let mut dialog = rfd::AsyncFileDialog::new()
            .set_title(title)
            .set_parent(frame);
        if let Some(folder) = folder {
            dialog = dialog.set_directory(folder);
        }
        let (sender, receiver) = mpsc::channel();
        self.dialog = Some((pick, receiver));
        let ctx = ctx.clone();
        let send = move |paths: Vec<rfd::FileHandle>| {
            let paths = paths.iter().map(|path| path.path().to_owned()).collect();
            // Fails only when the app is closing.
            let _ = sender.send(paths);
            ctx.request_repaint();
        };
        // Some systems only show dialogs that were made in this thread.
        if pick == Pick::Luts {
            let dialog = dialog
                .add_filter("LUTs", &["cube", "CUBE", "png", "PNG"])
                .pick_files();
            thread::spawn(move || send(pollster::block_on(dialog).unwrap_or_default()));
        } else {
            let dialog = dialog.pick_folder();
            thread::spawn(move || send(pollster::block_on(dialog).into_iter().collect()));
        }
    }

    /// Returns whether the user wants to choose a folder.
    fn show(&mut self, ctx: &egui::Context) -> Option<Pick> {
        if let Some((pick, receiver)) = &self.dialog {
            let pick = *pick;
            match receiver.try_recv() {
                Ok(mut paths) => {
                    self.dialog = None;
                    if pick == Pick::Luts && !paths.is_empty() {
                        self.luts.import(std::mem::take(&mut paths));
                    }
                    match (paths.pop(), pick) {
                        (Some(folder), Pick::Open) => self.open(ctx, folder),
                        (Some(folder), Pick::Export) => self.export_dialog.set_folder(folder),
                        (Some(folder), Pick::ImportFrom) => {
                            self.import_dialog.set_source(ctx, folder);
                        }
                        (Some(folder), Pick::ImportTo) => {
                            self.import_dialog.set_target(ctx, folder);
                            // Otherwise, it is saved with the import.
                            if self.settings.is_open()
                                && let Err(error) = self.import_dialog.save()
                            {
                                let error = format!("Could not remember the folder: {error}");
                                self.warning = Some(error);
                            }
                        }
                        (Some(folder), Pick::Library) => {
                            self.warning = self.library.places.add(folder).err();
                        }
                        (Some(folder), Pick::Archive) => {
                            self.warning = self.library.places.set_archive(Some(folder)).err();
                        }
                        (_, Pick::Luts) | (None, _) => {}
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => self.dialog = None,
            }
        }

        let is_focused = ctx.input(|i| i.focused);
        if is_focused && !self.was_focused {
            // Somebody may have worked on another computer, or with an AI agent.
            self.saver.check();
        }
        self.was_focused = is_focused;
        let new_photos = self.import_dialog.target();
        if self.library.places.new_photos.as_deref() != new_photos {
            self.library.places.new_photos = new_photos.map(Path::to_owned);
        }

        let mut open = self.shortcuts(ctx);
        let mut place = None;
        let can_open = self.dialog.is_none();
        let panel = Frame::new()
            .fill(theme::background())
            .inner_margin(Margin::same(tools::MARGIN as i8));
        // Always leaves some room for the photo.
        let max_width = ctx.content_rect().width() * 0.4;

        // Only for the start. Then, egui knows them.
        let widths = self.settings.settings.workspace;
        SidePanel::left(workspace::LIBRARY)
            .resizable(true)
            .default_width(widths.library)
            .width_range(170.0..=max_width.max(170.0))
            .frame(panel)
            .show(ctx, |ui| {
                export_dialog::status(ui, &self.exporter, &self.settings.immich);
                self.show_dust_status(ui);
                self.show_paste_status(ui);
                self.show_merge_status(ui);
                self.show_archive_status(ui);
                let shortcuts =
                    [&OPEN, &IMPORT, &SETTINGS].map(|shortcut| ctx.format_shortcut(shortcut));
                let shortcuts = shortcuts.each_ref().map(String::as_str);
                place = self.library.ui(ui, can_open, shortcuts);
            });
        self.remember_folder();
        match place {
            Some(Choice::Open(folder)) => self.open(ctx, folder),
            Some(Choice::Other) => open = true,
            Some(Choice::Move(folder)) => self.archive.ask(ctx, folder, &self.library.places),
            None => {}
        }
        if self.library.take_import_request() {
            self.import_dialog.open(ctx);
        }
        if self.library.take_settings_request() {
            self.settings.open(ctx);
        }
        // Even if it closes now, as the same key could close the next dialog, too.
        let in_settings = self.settings.is_open();
        if let Err(error) = self.settings.show(ctx, &mut self.library.places) {
            self.warning = Some(error);
        }
        let settings_pick = self.settings.take_pick().filter(|_| can_open);
        if let Err(error) = self.settings.set_grouping(self.library.grouping) {
            self.warning = Some(error);
        }
        if let Err(error) = self.settings.set_advance(self.library.advance) {
            self.warning = Some(error);
        }
        if self.library.take_trash_request() {
            self.ask_for_trash(ctx);
        }
        if let Some(error) = self.luts.take_error() {
            self.warning = Some(error);
        }
        self.show_trash_dialog(ctx);
        self.show_download_dialog(ctx);
        self.show_smart_dialog(ctx);
        self.show_dust_dialog(ctx);
        self.update_current(ctx);
        // After the photo with the menu became the current one.
        match self.library.take_edits_request() {
            Some(EditsRequest::Copy) => self.copy_edits(ctx),
            Some(EditsRequest::Paste) => self.paste_edits(),
            Some(EditsRequest::PasteMore) => self.open_paste(),
            Some(EditsRequest::Reset) => self.reset_edits(),
            Some(EditsRequest::Variant) => self.create_variant(ctx),
            None => {}
        }
        self.show_paste_dialog(ctx);
        self.receive_paste(false);
        if self.library.take_merge_request() {
            self.open_merge(ctx);
        }
        self.show_merge_dialog(ctx);
        self.receive_merged(ctx);
        if self.library.take_export_request() {
            self.open_export();
        }
        // It opens the settings for Immich, and comes back after them.
        let choose_folder = !in_settings && self.show_export_dialog(ctx) && can_open;
        let import_pick = self.show_import_dialog(ctx).filter(|_| can_open);
        let archive_pick = self.show_archive_dialog(ctx).filter(|_| can_open);
        self.update_archive(ctx);
        self.show_close_dialog(ctx);
        // While a folder is being read, the last photos are kept.
        if let Some(loader) = &mut self.loader
            && self.current.is_some()
        {
            loader.request(self.library.nearby_paths());
        }
        self.update_denoised();
        self.update_retouch();
        self.update_smart(ctx);
        self.finish_auto(ctx);
        self.info.request(self.current.as_deref());
        self.find_lines(ctx);
        let shown_curve = self.tools.shown_curve.take();
        self.update_histogram(ctx, shown_curve);
        // Undo may have removed it.
        if self.layers.find(self.selected).is_none() {
            self.selected = BACKGROUND;
            self.painting.leave_layer();
            self.picking.take_if(|picking| *picking == Picking::Mask);
        }
        // A new layer may get the same ID.
        let layers = &self.layers;
        self.hidden_mask.take_if(|id| layers.find(*id).is_none());
        let edits = self.current_edits();
        let (compare, hidden) = (self.compare, self.hidden.clone());
        let (selected, shows_mask) = (self.selected, self.shows_mask());
        let mut clipping = self.clipping;
        let pointed_lut = self.tools.pointed_lut.take();
        let pointed_style = self.pointed_style.take();
        // The buttons of the toolbar need some space, too.
        let room = ctx.available_rect().width() - MIN_VIEW;
        let max_width = max_width.min(room);
        // With its own width, so that the usual one is back once there is enough room.
        let panel_id = match room < widths.tools {
            true => "narrow tools",
            false => workspace::TOOLS,
        };
        SidePanel::right(panel_id)
            .resizable(true)
            .default_width(widths.tools)
            .width_range(tools::MIN_WIDTH..=max_width.max(tools::MIN_WIDTH))
            .frame(panel)
            .show(ctx, |ui| match &mut self.crop_tool {
                Some(tool) => {
                    let action = tool.ui(ui);
                    self.finish_crop(action);
                }
                None if self.retouch_tool.is_open => self.show_retouch(ui),
                None => self.tools(ui, &mut clipping),
            });
        let view = self.view;
        CentralPanel::default()
            .frame(Frame::new().fill(theme::canvas()))
            .show(ctx, |ui| {
                let bar = Frame::new()
                    .fill(theme::background())
                    .inner_margin(Margin::symmetric(12, 8));
                TopBottomPanel::top("toolbar")
                    .frame(bar)
                    .show_inside(ui, |ui| self.toolbar(ui));
                let area = ui.available_rect_before_wrap();
                if self.current.is_some() {
                    self.canvas(ui, clipping);
                } else {
                    open |= self.start_hint(ui, area, can_open);
                }
                if let Some(warning) = &self.warning {
                    let bottom = area.with_min_y(area.bottom() - 70.0);
                    show_message(ui, bottom, warning, theme::accent(), true);
                }
            });
        self.hidden.update(&self.stack());
        // The panel and the toolbar were drawn before these changes.
        if self.current_edits() != edits
            || self.compare != compare
            || self.hidden != hidden
            || self.selected != selected
            || self.shows_mask() != shows_mask
            || self.view != view
            || self.tools.pointed_lut != pointed_lut
            || self.tools.shown_curve != shown_curve
            || self.pointed_style != pointed_style
        {
            ctx.request_repaint();
        }
        // A drag is a single change.
        if !ctx.input(|i| i.pointer.any_down()) {
            self.record_changes();
        }
        self.autosave(ctx);
        self.keep_workspace(ctx);
        self.was_typing = is_typing(ctx);
        if choose_folder {
            return Some(Pick::Export);
        }
        let pick = import_pick.or(settings_pick).or(archive_pick);
        if pick.is_some() {
            return pick;
        }
        if std::mem::take(&mut self.import_luts) && can_open {
            return Some(Pick::Luts);
        }
        (open && can_open).then_some(Pick::Open)
    }

    fn open_export(&mut self) {
        if self.current.is_some() {
            self.finish_crop(Some(Action::Done));
            self.retouch_tool.close();
            self.export_dialog.open();
        }
    }

    /// Returns true if the user wants to choose a folder.
    fn show_export_dialog(&mut self, ctx: &egui::Context) -> bool {
        let Some(current) = self.current.clone() else {
            return false;
        };
        let size = self.photo_size().map(|size| {
            let crop = self.crop.unwrap_or(Crop::WHOLE);
            crop.to_pixels(size).1
        });
        let answer = self.export_dialog.show(
            ctx,
            self.library.selected_count(),
            self.library.shown_count(),
            size,
            current.parent(),
            &self.settings.immich,
        );
        match answer {
            Some(Answer::SetUpImmich) => self.settings.open_connections(ctx),
            Some(Answer::ChooseFolder) => return true,
            Some(Answer::Export(scope)) => self.export(current, scope),
            None => {}
        }
        false
    }

    /// Returns what the user wants to choose a folder for.
    fn show_import_dialog(&mut self, ctx: &egui::Context) -> Option<Pick> {
        match self.import_dialog.show(ctx)? {
            import_dialog::Answer::ChooseSource => return Some(Pick::ImportFrom),
            import_dialog::Answer::ChooseTarget => return Some(Pick::ImportTo),
            import_dialog::Answer::Open(folder) => self.open(ctx, folder),
            import_dialog::Answer::NotSaved(error) => {
                self.warning = Some(format!("Could not remember the folder: {error}"));
            }
        }
        None
    }

    fn export(&mut self, current: PathBuf, scope: Scope) {
        if let Err(error) = self.export_dialog.save() {
            self.warning = Some(format!("Could not remember the export settings: {error}"));
        }
        // The export uses `edits`, or the files next to the photos.
        self.save();
        let photos = match scope {
            Scope::Current => vec![current],
            Scope::Selected => self.library.selected_paths(),
            Scope::Shown => self.library.shown_paths(),
        };
        let with_edits = |photo: PathBuf| {
            let edits = self.edits.get(&photo).cloned();
            (photo, edits)
        };
        self.exporter.add(Job {
            photos: photos.into_iter().map(with_edits).collect(),
            options: self.export_dialog.options.clone(),
            denoiser: self.denoiser.as_ref().map(Denoiser::for_export),
            connection: Some(self.settings.immich.clone()),
        });
    }

    /// Asks before closing the app would stop an export or import.
    fn show_close_dialog(&mut self, ctx: &egui::Context) {
        let is_importing = self.import_dialog.is_importing();
        let is_busy = is_importing || self.exporter.is_running();
        if ctx.input(|i| i.viewport().close_requested()) && is_busy && !self.confirm_close {
            ctx.send_viewport_cmd(ViewportCommand::CancelClose);
            self.confirm_close = true;
        }
        if !self.confirm_close {
            return;
        }
        let (mut confirmed, mut cancelled) = (false, false);
        let modal = egui::Modal::new("close".into()).show(ctx, |ui| {
            ui.set_width(360.0);
            let (job, done) = match is_importing {
                true => ("import", "copied"),
                false => ("export", "exported"),
            };
            ui.label(RichText::new(format!("Stop the {job}?")).size(16.0));
            ui.add_space(4.0);
            let text = format!(
                "Not all photos are {done} yet. If you close the app now, the rest will be missing."
            );
            ui.label(RichText::new(text).color(theme::text_dim()));
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                confirmed = ui.button("Stop and close").clicked();
                cancelled = ui.button("Go on").clicked();
            });
        });
        if confirmed {
            self.exporter.cancel();
            self.import_dialog.cancel();
            // `confirm_close` stays set, so it is not asked again.
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else if cancelled || modal.should_close() {
            self.confirm_close = false;
        } else if !is_busy {
            // Finished while asking, so there is nothing to stop.
            self.confirm_close = false;
            ctx.send_viewport_cmd(ViewportCommand::Close);
        }
    }

    /// Sets `clipping` to the lost areas that should be marked in the photo.
    fn tools(&mut self, ui: &mut Ui, clipping: &mut Clipping) {
        let was_cropped = self.crop.is_some();
        let denoise = match (&self.denoiser, &self.current) {
            (Some(denoiser), Some(path)) => {
                denoiser.status(path, self.values.denoise_method(), self.needs_denoise())
            }
            _ => Default::default(),
        };
        let best_method = self
            .denoiser
            .as_ref()
            .map_or(Method::Ai, Denoiser::usual_method);
        let usual_method = match self.settings.settings.denoise_classic {
            true => Method::Classic,
            false => best_method,
        };
        let loaded = self
            .current
            .as_ref()
            .and_then(|path| self.loader.as_ref()?.get(path));
        let picture = match loaded {
            Some(Ok(photo)) => Picture::Photo(photo),
            None if self.library.selected_thumbnail().is_some() => Picture::Loading,
            Some(Err(_)) | None => Picture::Nothing,
        };
        let pick_problem = self.pick_problem(Picking::Color);
        let gray_problem = self.pick_problem(Picking::Gray);
        let end_problem = self.pick_problem(Picking::End(End::Black));
        let mask_problem = self.pick_problem(Picking::Mask);
        let smart_problem = self.smart_problem();
        let size = self.photo_size();
        let shown = self.shown_stack();
        let unedited = self.unedited();
        let layer = self.selected;
        let shows_mask = self.shows_mask();
        let mut show_mask = shows_mask;
        // The panel can also change the list of layers.
        let mut layer_values = self.layers.find(layer).map(|layer| layer.values);
        let (values, background) = match &mut layer_values {
            Some(values) => (values, Some(&mut self.values)),
            None => (&mut self.values, None),
        };
        let mut photo = PanelPhoto {
            size,
            unedited,
            values,
            background,
            layers: &mut self.layers,
            selected: &mut self.selected,
            layer,
            show_mask: &mut show_mask,
            painting: &mut self.painting,
            shown,
            crop: &mut self.crop,
            retouch: &mut self.retouch,
            info: self.info.get(),
            histogram: self.histogram.as_ref().and_then(Histogram::counts),
            curve_histogram: self.curve_histogram.as_ref().and_then(Histogram::counts),
            color: self.probe.as_ref().and_then(|probe| probe.color),
            clipping: &mut self.clipping,
            shown_clipping: clipping,
            picture,
            compare: &mut self.compare,
            hidden: &mut self.hidden,
            is_open: self.current.is_some(),
            denoise,
            usual_method,
            can_use_ai: best_method == Method::Ai,
            smart: (self.mask_finder.as_ref()).map_or_else(Default::default, MaskFinder::status),
            luts: &self.luts,
            smart_problem,
            choosing: (self.chooser.as_ref())
                .filter(|chooser| !chooser.for_blemishes)
                .map(|chooser| chooser.faces.len()),
            picking: self.picking,
            pick_problem,
            gray_problem,
            end_problem,
            mask_problem,
        };
        let request = self.tools.ui(ui, &mut photo);
        if let Some(values) = layer_values {
            self.layers.change(layer, |layer| layer.values = values);
        }
        if show_mask != shows_mask {
            self.set_show_mask(show_mask);
        }
        // Before the request, which may be about the new layer.
        if self.selected != layer {
            self.picking = None;
            self.painting.leave_layer();
            self.tools.reset_selection();
        }
        // Both need the clicks in the photo, and the kind of the mask may have changed.
        let mask = self.layers.find(self.selected).map(|layer| &layer.mask);
        let has_colors = mask.is_some_and(|mask| matches!(mask.shape, Shape::Color { .. }));
        if self.painting.in_colors || !has_colors {
            self.picking.take_if(|picking| *picking == Picking::Mask);
        }
        if matches!(request, Ok(Some(_))) {
            // The dialogs and the denoiser come before the tools.
            ui.ctx().request_repaint();
        }
        match request {
            Ok(Some(Request::Crop)) => self.toggle_crop(),
            Ok(Some(Request::Retouch)) => self.toggle_retouch(),
            Ok(Some(Request::Pick(picking))) => self.toggle_picking(picking),
            Ok(Some(Request::DownloadModel)) => self.confirm_download = true,
            Ok(Some(Request::DenoiseMethod(method))) => self.choose_denoise_method(method),
            Ok(Some(Request::Smart(smart))) => self.start_smart(smart),
            Ok(Some(Request::DarkCircles)) => {
                self.start_smart(Smart::Eyes);
                self.wants_dark_circles = true;
            }
            Ok(Some(Request::Everyone)) => {
                self.chooser = None;
                self.wanted_skin = Some(Who::Everyone);
            }
            Ok(Some(Request::PickSkin)) => self.pick_skin(),
            Ok(Some(Request::CancelSmart)) => {
                self.wanted_smart = None;
                self.chooser = None;
                self.wanted_skin = None;
                self.retouch_tool.stop_removal();
                if let Some(finder) = &mut self.mask_finder {
                    finder.cancel();
                }
            }
            Ok(Some(Request::CancelDownload)) => {
                if let Some(denoiser) = &self.denoiser {
                    denoiser.cancel_download();
                }
            }
            Ok(Some(Request::ImportLuts)) => self.import_luts = true,
            Ok(Some(Request::RetryDenoise)) => {
                if let Some(denoiser) = &self.denoiser {
                    denoiser.retry();
                }
            }
            Ok(None) => {}
            Err(error) => self.warning = Some(error),
        }
        if was_cropped && self.crop.is_none() {
            self.view.fit();
        }
    }

    /// Why this cannot be picked at the moment.
    fn pick_problem(&self, picking: Picking) -> Option<&'static str> {
        let (Some(current), Some(loader)) = (&self.current, &self.loader) else {
            return Some("No photo");
        };
        match loader.get(current) {
            Some(Err(_)) => Some("No photo"),
            // The preview has other colors.
            _ if !loader.is_complete(current) => Some("Loading…"),
            _ if picking == Picking::Color && self.selected_values().color_edits.is_full() => {
                Some("There is no space for more edits")
            }
            _ if picking == Picking::Mask => {
                let layer = self.layers.find(self.selected);
                let is_full = layer.is_some_and(|l| l.mask.shape.colors().len() >= MAX_COLORS);
                is_full.then_some("There is no space for more colors")
            }
            _ => None,
        }
    }

    /// Why the photo cannot be adjusted automatically at the moment.
    fn auto_problem(&self) -> Option<&'static str> {
        let (Some(current), Some(loader)) = (&self.current, &self.loader) else {
            return Some("No photo");
        };
        match loader.get(current) {
            Some(Err(_)) => Some("No photo"),
            // The preview has other colors.
            _ if !loader.is_complete(current) => Some("Loading…"),
            _ if self.selected != BACKGROUND => {
                Some("Only for the whole photo: select the background first")
            }
            _ => None,
        }
    }

    /// Measures the photo for the menu with the styles; `finish_auto` does the rest.
    fn start_auto(&mut self) {
        if let (Some(auto), Some(path), Some(loader)) =
            (&mut self.auto, &self.current, &self.loader)
            && let Some(Ok(photo)) = loader.get(path)
        {
            let corners = cropped_corners(self.crop, photo);
            auto.start(path, photo, corners, &self.values);
        }
    }

    /// Does what the crop tool needs for correcting the perspective.
    fn find_lines(&mut self, ctx: &egui::Context) {
        let found = (self.line_finder.as_mut()).and_then(|finder| finder.result(ctx));
        let Some(tool) = &mut self.crop_tool else {
            return;
        };
        if let Some(info) = self.info.get() {
            tool.set_focal(info.focal);
        }
        let (Some(finder), Some(path), Some(loader)) =
            (&mut self.line_finder, &self.current, &self.loader)
        else {
            return;
        };
        // The distortion of the preview may be another one.
        tool.problem = (!loader.is_complete(path)).then_some("Loading…");
        if let Some((photo, lines)) = found
            && tool.is_searching
            && photo == *path
        {
            tool.use_lines(lines);
        }
        if std::mem::take(&mut tool.wants_lines)
            && let Some(Ok(photo)) = loader.get(path)
        {
            finder.start(path, photo, tool.focal(), &self.values);
            tool.is_searching = true;
            ctx.request_repaint();
        }
    }

    fn finish_auto(&mut self, ctx: &egui::Context) {
        if let Some(found) = self.auto.as_mut().and_then(|auto| auto.result(ctx)) {
            self.styles = Some(found);
        }
    }

    /// The styles of Auto. Pointing at one shows it in the photo.
    fn style_menu(&mut self, button: &egui::Response) {
        let ctx = &button.ctx;
        let id = STYLE_MENU.into();
        if self.auto_problem().is_some() {
            egui::Popup::close_id(ctx, id);
        }
        let styles = (self.styles.as_ref())
            .filter(|(path, _)| self.current.as_ref() == Some(path))
            .map(|(_, styles)| *styles);
        let mut focus = self.focus_styles;
        let mut chosen = None;
        let mut pointed = None;
        let menu = egui::Popup::menu(button).id(id).show(|ui| {
            ui.spacing_mut().button_padding = vec2(8.0, 4.0);
            for (i, style) in STYLES.iter().enumerate() {
                let adjustment = styles.map(|styles| styles[i]);
                let is_used = adjustment.is_some_and(|style| style.is_used(&self.values));
                let text = format!("{}\n", style.name);
                let mut text = egui::text::LayoutJob::simple_singleline(
                    text,
                    egui::TextStyle::Button.resolve(ui.style()),
                    theme::text(),
                );
                text.break_on_newline = true;
                let format =
                    egui::TextFormat::simple(egui::FontId::proportional(11.0), theme::text_dim());
                text.append(style.hint, 0.0, format);
                let choice = egui::Button::selectable(is_used, text);
                let choice = ui.add_enabled(adjustment.is_some(), choice);
                choice.widget_info(|| {
                    egui::WidgetInfo::selected(
                        egui::WidgetType::Button,
                        adjustment.is_some(),
                        is_used,
                        style.name,
                    )
                });
                if adjustment.is_some() && std::mem::take(&mut focus) {
                    choice.request_focus();
                }
                // The mouse wins against the keyboard.
                if choice.hovered() || (pointed.is_none() && choice.has_focus()) {
                    pointed = adjustment;
                }
                if choice.clicked() {
                    chosen = adjustment;
                    // By itself, it would only do that for the mouse.
                    ui.close();
                }
            }
        });
        self.focus_styles = focus;
        if let Some(adjustment) = chosen {
            self.use_style(adjustment);
        } else if menu.is_some() {
            self.pointed_style = pointed;
            if styles.is_none() && self.auto.as_ref().is_some_and(|auto| !auto.is_busy()) {
                self.start_auto();
                // The result is only looked for before the toolbar.
                ctx.request_repaint();
            }
        } else {
            // The crop or the lens may be another one next time.
            self.styles = None;
        }
    }

    fn use_style(&mut self, adjustment: Adjustment) {
        // Keeps earlier changes a separate step for `undo`.
        self.record_changes();
        adjustment.apply(&mut self.values);
        // Otherwise, nothing would seem to happen.
        self.compare = false;
        self.hidden.clear();
    }

    fn toggle_picking(&mut self, picking: Picking) {
        let start = self.picking != Some(picking) && self.pick_problem(picking).is_none();
        self.picking = start.then_some(picking);
        self.chooser = None;
        if picking == Picking::Mask {
            self.painting.in_colors = false;
        }
    }

    fn add_mask_color(&mut self, color: [f32; 3]) {
        let mut index = None;
        self.layers.change(self.selected, |layer| {
            index = layer.mask.shape.add_color(color);
        });
        if let Some(index) = index {
            self.painting.color = index;
            self.compare = false;
        }
        if self.pick_problem(Picking::Mask).is_some() {
            self.picking.take_if(|picking| *picking == Picking::Mask);
        }
    }

    /// Makes this color gray, which is from before the white balance.
    fn balance(&mut self, color: [f32; 3]) {
        let Some(balance) = tools::balance(color) else {
            // Too dark to tell, so the user can try another place.
            self.picking = Some(Picking::Gray);
            return;
        };
        self.change_selected(|values| balance.apply(values));
        // Otherwise, nothing would seem to happen.
        self.compare = false;
        self.hidden.clear();
    }

    /// Makes this color black or white with a tone curve, which has not changed it yet.
    fn pick_end(&mut self, color: [f32; 3]) {
        if let Some((end, curve)) = self.picked_end.take() {
            let tone = curve::tone_to_pick(curve, end, color);
            self.change_selected(|values| values.curves[curve].pick_end(end, tone));
            // Otherwise, nothing would seem to happen.
            self.compare = false;
        }
    }

    /// Picks the typical color of the skin that the selected layer contains.
    fn pick_skin(&mut self) {
        let Some(layer) = self.layers.find(self.selected) else {
            return;
        };
        if let Shape::Brush(strokes) = &layer.mask.shape
            && let Some((corners, cells)) = strokes.cells_of_part(PICKED.map(|v| v as usize))
        {
            let [[left, top], [right, bottom]] = corners.map(|at| at.map(|v| v as f32));
            let corners = [[left, top, 1.0], [right, top, 1.0], [left, bottom, 1.0]];
            self.picking = None;
            self.skin_to_pick = Some((corners, cells));
        }
    }

    fn add_color_edit(&mut self, color: [f32; 3]) {
        let mut index = None;
        let edit = match std::mem::take(&mut self.picks_skin) {
            true => ColorEdit::around_skin(color),
            false => ColorEdit::around(color),
        };
        self.change_selected(|values| index = values.color_edits.add(edit));
        if let Some(index) = index {
            self.tools.select_color_edit(index);
            // Otherwise, nothing would seem to happen.
            self.compare = false;
        }
        if self.selected_values().color_edits.is_full() {
            self.picking = None;
        }
    }

    /// Whether the current photo should be denoised, but is not yet.
    fn needs_denoise(&self) -> bool {
        let photo = self.current.as_ref().and_then(|path| {
            let loader = self.loader.as_ref()?;
            loader.get(path)?.ok().filter(|_| loader.is_complete(path))
        });
        self.stack().uses(DENOISE)
            && photo.is_some_and(|photo| {
                photo.can_denoise().is_ok() && !photo.is_denoised(self.values.denoise_method())
            })
    }

    fn update_denoised(&mut self) {
        let Some(denoiser) = &self.denoiser else {
            return;
        };
        let photo = self.current.as_deref().filter(|_| self.needs_denoise());
        let wanted = photo.map(|photo| (photo, self.values.denoise_method()));
        if let Some((path, method, denoised)) = denoiser.request(wanted)
            && let (Some(loader), Some(renderer)) = (&mut self.loader, &self.renderer)
            // It may have been closed in the meantime.
            && let Some(photo) = loader.get_full(&path)
        {
            renderer.add_denoised(photo, denoised, method);
        }
    }

    /// Why there can be no smart masks at the moment.
    fn smart_problem(&self) -> Option<&'static str> {
        if self.mask_finder.is_none() {
            return Some("Not available on this computer");
        }
        let (Some(current), Some(loader)) = (&self.current, &self.loader) else {
            return Some("No photo");
        };
        match loader.get(current) {
            Some(Err(_)) => Some("No photo"),
            // The distortion of the preview may be another one.
            _ if !loader.is_complete(current) => Some("Loading…"),
            _ => None,
        }
    }

    /// Asks for a download first if necessary.
    fn start_smart(&mut self, smart: Smart) {
        let (Some(finder), Some(path)) = (&self.mask_finder, &self.current) else {
            return;
        };
        match finder.model(smart) {
            Model::Missing(_) => self.confirm_smart = Some(smart),
            _ => self.wanted_smart = Some((path.clone(), smart)),
        }
        self.chooser = None;
        self.wanted_skin = None;
        self.wants_dark_circles = false;
    }

    fn update_smart(&mut self, ctx: &egui::Context) {
        self.update_removal();
        self.update_chooser();
        let is_possible = self.smart_problem().is_none();
        let is_clicking = self.can_paint() && self.painting.brush.click;
        let click = self.painting.click.take();
        let (Some(finder), Some(path)) = (&mut self.mask_finder, &self.current) else {
            return;
        };
        let values = self.values.only_distortion();
        let photo = self.loader.as_ref().and_then(|loader| loader.get(path));
        let mut added = None;
        if let Some(Ok(photo)) = photo
            && is_possible
        {
            // The photo may be another one by the time the download is done.
            self.wanted_smart.take_if(|(wanted, _)| wanted != path);
            if let Some((_, smart)) = &self.wanted_smart {
                let smart = *smart;
                match finder.model(smart) {
                    Model::Ready if smart.is_automatic() => {
                        finder.add(path, photo, values, Wish::Layer(smart));
                        self.wanted_smart = None;
                    }
                    Model::Ready => {
                        added = Some(smart);
                        self.wanted_smart = None;
                    }
                    Model::Downloading(_) => {}
                    Model::Missing(reason) => {
                        self.warning = reason.or(self.warning.take());
                        self.wanted_smart = None;
                    }
                }
            }
            let tool = &mut self.retouch_tool;
            if tool.search_blemishes == Search::Wanted {
                tool.search_blemishes = Search::Faces;
                finder.add(path, photo, values, Wish::Faces);
            }
            if let Some(who) = self.wanted_skin.take() {
                let small = tool
                    .small()
                    .filter(|_| tool.search_blemishes == Search::Skin);
                let wish = match small {
                    Some(small) => Wish::Blemishes(who, small),
                    None if self.wants_eyes => Wish::Eyes(who),
                    None => Wish::Skin(who),
                };
                finder.add(path, photo, values, wish);
            }
            if let Some(click) = click {
                finder.add(path, photo, values, Wish::Object(click));
            } else if is_clicking || self.retouch_tool.is_selecting_objects() {
                finder.prepare(path, photo, values);
            }
        }
        let answer = finder.answer().filter(|(photo, ..)| photo == path);
        if let Some(smart) = added {
            if smart == Smart::Object {
                self.add_smart_layer(smart, Strokes::default());
            }
            (self.painting.brush.click, self.painting.in_colors) = (true, true);
        }
        let Some((_, wish, found)) = answer else {
            return;
        };
        if wish == Wish::Faces
            && let Ok(Some(Outcome::Faces(faces))) = &found
        {
            self.choose_face(faces);
            ctx.request_repaint();
            return;
        }
        if let Ok(Some(Outcome::Faces(faces))) = found {
            self.wants_eyes = wish == Wish::Layer(Smart::Eyes);
            if self.wants_eyes && faces.is_empty() {
                self.warning = Some("No face was found in this photo".to_owned());
                return;
            }
            // With a single person, there is nothing to choose.
            if faces.len() == 1 {
                self.wanted_skin = Some(Who::Person(0));
            } else if self.crop_tool.is_none() && !self.retouch_tool.is_open {
                self.picking = None;
                // The frames are only shown with the edits.
                self.compare = false;
                self.chooser = Some(Chooser::new(faces));
            }
            ctx.request_repaint();
            return;
        }
        // Keeps earlier changes a separate step for `undo`.
        self.record_changes();
        let id = match &wish {
            Wish::Remove(order) => order.id,
            _ => 0,
        };
        match (wish, found) {
            (Wish::Remove(_), Ok(Some(Outcome::Fill(fill)))) => {
                (self.retouch_tool).finish_removal(id, fill, &mut self.retouch);
            }
            (Wish::Remove(_), result) => {
                self.retouch_tool.stop_removal();
                self.warning = Some(match result {
                    Err(error) => format!("Could not remove the object: {error}"),
                    Ok(_) => "No object was found at this place".to_owned(),
                });
            }
            (Wish::Blemishes(..), Ok(Some(Outcome::Blemishes(found)))) => {
                self.retouch_tool.use_blemishes(found, &mut self.retouch);
            }
            (Wish::Faces | Wish::Blemishes(..), Err(error)) => {
                self.retouch_tool.search_blemishes = Search::Idle;
                self.warning = Some(format!("Could not look for blemishes: {error}"));
            }
            (_, Err(error)) => self.warning = Some(format!("Could not make the mask: {error}")),
            (Wish::Layer(smart), Ok(Some(Outcome::Mask(found)))) => {
                let stroke = Stroke::from_found(found, false);
                self.add_smart_layer(smart, [stroke].into_iter().collect());
                // To correct it.
                self.painting.brush.click = false;
            }
            (Wish::Skin(_), Ok(Some(Outcome::Skin(parts, face_size)))) => {
                let strokes = parts.into_iter().map(|(part, found, shown)| {
                    Stroke::from_part(found, false, Some(part), !shown)
                });
                self.add_smart_layer(Smart::Skin, strokes.collect());
                if let Some(size) = face_size {
                    self.change_selected(|values| values[SMOOTH_SIZE] = smooth_size(size));
                }
                // To correct it.
                self.painting.brush.click = false;
            }
            (Wish::Eyes(_), Ok(Some(Outcome::Eyes(layers)))) => self.add_eyes(layers),
            (Wish::Eyes(_), Ok(_)) => {
                self.warning = Some(
                    "No eyes were found. The face may be too small, or turned away".to_owned(),
                );
            }
            (Wish::Skin(_), Ok(_)) => {
                self.warning = Some("No skin was found at this place".to_owned());
            }
            (Wish::Layer(smart), Ok(_)) => {
                let what = if smart == Smart::Sky {
                    "sky"
                } else {
                    "subject"
                };
                self.warning = Some(format!("No {what} was found in this photo"));
            }
            (Wish::Object(click), Ok(Some(Outcome::Mask(found)))) => {
                self.layers.change(click.layer, |layer| {
                    if let Some(strokes) = layer.mask.shape.strokes_mut() {
                        strokes.push(Stroke::from_found(found, click.erase));
                    }
                });
            }
            (Wish::Object(_), Ok(_)) => {
                self.warning = Some("No object was found at this place".to_owned());
            }
            (Wish::Prepare | Wish::Faces | Wish::Blemishes(..), Ok(_)) => {}
        }
    }

    /// Tells the tool whether objects can be removed, and stops the network if the user wants to.
    fn update_removal(&mut self) {
        let tool = &mut self.retouch_tool;
        let Some(finder) = &mut self.mask_finder else {
            return;
        };
        tool.removing = match finder.model(Smart::Remove) {
            Model::Missing(reason) => {
                // Only once after each attempt.
                if let (Removing::Downloading(_), Some(reason)) = (tool.removing, reason) {
                    self.warning = Some(reason);
                }
                Removing::Missing
            }
            Model::Downloading(part) => Removing::Downloading(part),
            Model::Ready => Removing::Ready {
                slow: finder.removes_slowly(),
            },
        };
        tool.people = match finder.model(Smart::Skin) {
            Model::Missing(reason) => {
                if let (Removing::Downloading(_), Some(reason)) = (tool.people, reason) {
                    self.warning = Some(reason);
                }
                Removing::Missing
            }
            Model::Downloading(part) => Removing::Downloading(part),
            Model::Ready => Removing::Ready { slow: false },
        };
        if finder.is_removing() && !tool.is_removing() {
            finder.leave_photo();
        }
    }

    /// Looks for blemishes in the only face, or lets the user choose.
    fn choose_face(&mut self, faces: &[Face]) {
        let tool = &mut self.retouch_tool;
        if tool.search_blemishes != Search::Faces {
            return;
        }
        match faces.len() {
            0 => {
                tool.search_blemishes = Search::Idle;
                self.warning = Some("No face was found in this photo".to_owned());
            }
            1 => {
                tool.search_blemishes = Search::Skin;
                self.wanted_skin = Some(Who::Person(0));
            }
            count => {
                tool.search_blemishes = Search::Choosing(count);
                // The frames are only shown with the edits.
                self.compare = false;
                self.chooser = Some(Chooser::for_blemishes(faces.to_vec()));
            }
        }
    }

    /// The choice for blemishes ends if the user does something else.
    fn update_chooser(&mut self) {
        let tool = &mut self.retouch_tool;
        let is_choosing = matches!(tool.search_blemishes, Search::Choosing(_));
        (self.chooser).take_if(|chooser| chooser.for_blemishes && !is_choosing);
        if is_choosing && self.chooser.is_none() {
            tool.search_blemishes = Search::Idle;
        }
    }

    fn add_smart_layer(&mut self, smart: Smart, strokes: Strokes) {
        if let Some(id) = self.layers.add_smart(smart, strokes) {
            self.selected = id;
            self.painting.leave_layer();
            // Otherwise, nothing would seem to happen.
            self.compare = false;
        }
    }

    /// One layer for each part of the eyes, so that each can be weaker or stronger.
    fn add_eyes(&mut self, layers: Vec<EyeLayer>) {
        let count = layers.len();
        let added = layers.into_iter().map_while(|layer| {
            let strokes = [Stroke::from_part(layer.found, false, layer.part, false)];
            let id = (self.layers).add_found(layer.name, strokes.into_iter().collect())?;
            self.layers.change(id, |new| {
                (new.values, new.opacity) = (layer.values, layer.opacity);
            });
            Some(id)
        });
        let added: Vec<LayerId> = added.collect();
        if added.len() < count {
            self.warning = Some("There is no space for more layers".to_owned());
        }
        let is_wanted = |id: &&LayerId| {
            let layer = self.layers.find(**id);
            self.wants_dark_circles && layer.is_some_and(layers::Layer::has_dark_circles)
        };
        if let Some(id) = added.iter().find(is_wanted).or(added.last()) {
            self.selected = *id;
            self.painting.leave_layer();
            self.compare = false;
            // To correct it.
            self.painting.brush.click = false;
        }
    }

    /// Lets the pixels of the photo follow the list of its spots.
    fn update_retouch(&mut self) {
        // The user may undo what was copied last.
        self.receive_dust();
        let (Some(retoucher), Some(loader), Some(renderer), Some(current)) = (
            &mut self.retoucher,
            &mut self.loader,
            &self.renderer,
            &self.current,
        ) else {
            return;
        };
        if let Some(photo) = loader.get_full(current) {
            let spots = match self.compare {
                true => &Spots::default(),
                false => &self.retouch,
            };
            let tool = &self.retouch_tool;
            let (needs_small, search) = (tool.needs_small(), tool.search());
            let wanted = tool.wanted_pixels();
            let is_open = tool.is_open;
            retoucher.request(current, photo, spots, is_open, needs_small, search, wanted);
        }
        while let Some((path, photo, news)) = retoucher.news(|path| loader.get_full(path)) {
            let is_current = path == *current;
            match (news, photo) {
                (News::Ready(small), Some(_)) if is_current => self.retouch_tool.set_small(small),
                (News::Changed, Some(photo)) => photo.changed(),
                (News::Measured(around), Some(photo)) => {
                    renderer.use_surroundings(photo, &around);
                }
                (News::Dust(dust), Some(_)) if is_current => {
                    self.retouch_tool.use_dust(dust, &mut self.retouch);
                }
                (News::Pixels(id, pixels), Some(photo)) if is_current => {
                    let order = self.retouch_tool.order(id, pixels);
                    if let (Some(order), Some(finder)) = (order, &self.mask_finder) {
                        let values = self.values.only_distortion();
                        finder.add(&path, photo, values, Wish::Remove(order));
                    }
                }
                (News::Failed(error), _) if is_current => {
                    self.retouch_tool.stop_removal();
                    self.retouch_tool.stop_search();
                    self.warning = Some(error);
                }
                _ => {}
            }
        }
    }

    fn toggle_retouch(&mut self) {
        if self.retouch_tool.is_open {
            self.retouch_tool.close();
        } else if self.photo_size().is_some() {
            self.finish_crop(Some(Action::Done));
            self.retouch_tool.is_open = true;
            self.picking = None;
            self.chooser = None;
            // The spots would not be seen.
            self.compare = false;
        }
    }

    fn show_retouch(&mut self, ui: &mut Ui) {
        let others = self.library.shown_count().0 > 1;
        let can_copy = others && self.dust_copier.is_none();
        match self.retouch_tool.ui(ui, &mut self.retouch, can_copy) {
            Some(retouch::Action::Done) => self.retouch_tool.close(),
            Some(retouch::Action::CopyDust) => self.confirm_dust = true,
            Some(retouch::Action::FindBlemishes) => {
                self.retouch_tool.search_blemishes = Search::Wanted;
            }
            Some(retouch::Action::Choose(choice)) => {
                self.chooser = None;
                self.retouch_tool.search_blemishes = match choice {
                    layers::Choice::Everyone => {
                        self.wanted_skin = Some(Who::Everyone);
                        Search::Skin
                    }
                    layers::Choice::Cancel => Search::Idle,
                };
            }
            Some(retouch::Action::Download(smart)) => self.confirm_smart = Some(smart),
            Some(retouch::Action::CancelDownload(smart)) => {
                if let Some(finder) = &self.mask_finder {
                    finder.cancel_download(smart);
                }
            }
            None => {}
        }
    }

    fn show_dust_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_dust {
            return;
        }
        let mut photos = self.library.shown_paths();
        photos.retain(|path| self.current.as_ref() != Some(path));
        let (mut confirmed, mut cancelled) = (false, false);
        let modal = egui::Modal::new("dust".into()).show(ctx, |ui| {
            ui.set_width(360.0);
            let title = match photos.len() {
                1 => "Remove this dust from 1 other photo?".to_owned(),
                count => format!("Remove this dust from {count} other photos?"),
            };
            ui.label(RichText::new(title).size(16.0));
            ui.add_space(4.0);
            let text = "These are all photos in the list at the left. Spots are only removed \
                where dust can really be seen, and photos of other cameras or sizes stay as \
                they are.";
            ui.label(RichText::new(text).color(theme::text_dim()));
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                confirmed = ui.button("Remove dust").clicked();
                cancelled = ui.button("Cancel").clicked();
            });
        });
        if confirmed {
            self.copy_dust(ctx, photos);
        }
        if confirmed || cancelled || modal.should_close() {
            self.confirm_dust = false;
        }
    }

    fn copy_dust(&mut self, ctx: &egui::Context, photos: Vec<PathBuf>) {
        let photo = (self.current.as_ref()).and_then(|path| self.loader.as_ref()?.get(path));
        if let Some(Ok(photo)) = photo {
            let (spots, size) = (self.retouch.clone(), photo.sensor_size());
            self.record_changes();
            self.dust_copier = Some(DustCopier::start(ctx, photos, spots, size));
            self.clear_redo();
            self.undo.push(Undo::CopiedDust(Vec::new()));
        }
    }

    /// Adds the spots of photos that have been checked.
    fn receive_dust(&mut self) {
        while let Some((path, spots)) = self.dust_copier.as_mut().and_then(DustCopier::result) {
            let known = match self.edits.get(&path) {
                Some(edits) => Ok(edits.clone()),
                None => sidecar::load(&path),
            };
            // With a damaged file, the user sees the reason when opening the photo.
            let Ok(mut edits) = known else {
                continue;
            };
            let is_current = self.current.as_ref() == Some(&path);
            if is_current {
                // Keeps earlier changes a separate step for `undo`.
                self.record_changes();
                edits = self.current_edits();
            }
            let is_new = |spot: &&Arc<heal::Spot>| !edits.retouch.touch(&spot.path(), 0.0);
            let new: Spots = spots.get().iter().filter(is_new).cloned().collect();
            if new.is_empty() {
                continue;
            }
            let all = edits.retouch.get().iter().chain(new.get());
            edits.retouch = all.cloned().collect();
            if let Some(copier) = &mut self.dust_copier {
                copier.changed += 1;
            }
            let copied = self.undo.iter_mut().rev().find_map(|undo| match undo {
                Undo::CopiedDust(photos) => Some(photos),
                _ => None,
            });
            if let Some(copied) = copied {
                copied.push((path.clone(), new));
            }
            self.replace_edits(path, edits);
        }
    }

    /// Changes the edits of any photo, without a step for `undo`.
    fn replace_edits(&mut self, path: PathBuf, edits: Edits) {
        if self.current.as_ref() == Some(&path) {
            self.settled = edits.clone();
            self.use_edits(edits.clone());
        }
        self.edits.insert(path.clone(), edits.clone());
        self.saver.save(path, edits);
    }

    fn show_dust_status(&mut self, ui: &mut Ui) {
        let Some(copier) = &self.dust_copier else {
            return;
        };
        let margin = Margin {
            top: 8,
            ..Margin::ZERO
        };
        let close = TopBottomPanel::bottom("dust status")
            .frame(Frame::new().inner_margin(margin))
            .show_separator_line(false)
            .show_inside(ui, |ui| retouch::copy_status(ui, copier))
            .inner;
        if close {
            self.dust_copier = None;
        }
    }

    fn show_smart_dialog(&mut self, ctx: &egui::Context) {
        let Some(smart) = self.confirm_smart else {
            return;
        };
        if let Err(error) = network::check_processor() {
            self.warning = Some(error);
            self.confirm_smart = None;
            return;
        }
        let network = smart.network();
        let mut text = format!(
            "{} needs the network {}. It is downloaded once from huggingface.co ({} MB). After \
            that, everything happens on your computer; your photos are never uploaded.",
            network.task, network.name, network.megabytes
        );
        let title = match smart {
            Smart::Remove => {
                text += " Its license forbids some uses, such as misleading or harming others.";
                "Download the network for removing objects?"
            }
            _ => "Download the network for masks?",
        };
        let (license, page) = (network.license, network.page);
        match download_dialog(ctx, title, &text, license, page) {
            None => return,
            Some(false) => {}
            Some(true) => {
                if let (Some(finder), Some(path)) = (&self.mask_finder, &self.current) {
                    finder.start_download(smart);
                    if smart != Smart::Remove && !self.retouch_tool.is_open {
                        self.wanted_smart = Some((path.clone(), smart));
                    }
                }
            }
        }
        self.confirm_smart = None;
    }

    /// Uses it for this photo, and for the next ones that are denoised.
    fn choose_denoise_method(&mut self, method: Method) {
        self.values.set_denoise_method(method);
        let is_classic = method == Method::Classic;
        if let Err(error) = self.settings.set_denoise_classic(is_classic) {
            self.warning = Some(error);
        }
    }

    fn show_download_dialog(&mut self, ctx: &egui::Context) {
        if !self.confirm_download {
            return;
        }
        if let Err(error) = network::check_processor() {
            self.warning = Some(error);
            self.confirm_download = false;
            return;
        }
        let text = "Removing noise with AI needs the model Okeinla 1.2. It is downloaded once from \
            huggingface.co (117 MB). After that, everything happens on your computer; your \
            photos are never uploaded.";
        let title = "Download the denoise model?";
        let page = "https://github.com/AyedaOk/okeinla";
        let Some(confirmed) = download_dialog(ctx, title, text, "GPL-3.0", page) else {
            return;
        };
        if confirmed {
            if let Some(denoiser) = &self.denoiser {
                denoiser.download();
            }
            self.change_selected(|values| {
                if values[DENOISE] == 0.0 {
                    values[DENOISE] = DENOISE_FULLY;
                }
            });
            self.choose_denoise_method(Method::Ai);
        }
        self.confirm_download = false;
    }

    /// The edits the photo is shown with at the moment.
    fn shown_stack(&self) -> Stack {
        if self.compare && self.pointed_style.is_none() {
            return self.unedited().into();
        }
        let mut stack = self.hidden.apply(&self.stack());
        if let Some(style) = self.pointed_style {
            style.apply(&mut stack.background);
        }
        if let Some(lut) = self.tools.pointed_lut {
            stack.background.set_lut(lut);
        }
        stack
    }

    fn stack(&self) -> Stack {
        Stack {
            background: self.values,
            layers: self.layers.clone(),
        }
    }

    /// The values that the tools change.
    fn selected_values(&self) -> &Values {
        let layer = self.layers.find(self.selected);
        layer.map_or(&self.values, |layer| &layer.values)
    }

    fn change_selected(&mut self, change: impl FnOnce(&mut Values)) {
        if self.layers.find(self.selected).is_some() {
            self.layers
                .change(self.selected, |layer| change(&mut layer.values));
        } else {
            change(&mut self.values);
        }
    }

    fn update_histogram(&mut self, ctx: &egui::Context, shown_curve: Option<usize>) {
        let stack = self.shown_stack();
        let (Some(histogram), Some(curve_histogram)) =
            (&mut self.histogram, &mut self.curve_histogram)
        else {
            return;
        };
        let photo = self.current.as_ref().and_then(|path| {
            let photo = self.loader.as_ref()?.get(path)?.ok()?;
            Some((photo, cropped_corners(self.crop, photo), &stack))
        });
        histogram.update(ctx, photo);
        let before = shown_curve.map(|color| stack.before_curve(self.selected, color));
        let photo = photo.zip(before.as_ref());
        curve_histogram.update(
            ctx,
            photo.map(|((photo, corners, _), before)| (photo, corners, before)),
        );
    }

    /// Notes what has changed since the last call, for `undo`.
    fn record_changes(&mut self) {
        // On its own, it would only make the photo look edited.
        if !tools::has_denoise(&self.values, &self.layers) {
            self.values[DENOISE_CLASSIC] = 0.0;
        }
        let edits = self.current_edits();
        if edits != self.settled {
            if let Some(path) = &self.current {
                self.undo
                    .push(Undo::Edits(path.clone(), Box::new(self.settled.clone())));
                self.clear_redo();
            }
            self.settled = edits;
        }
        let ratings = |undo: &[Undo]| undo.iter().filter(|u| matches!(u, Undo::Rating)).count();
        let [count, redo_count] = self.library.undo_counts();
        // The library forgets those of photos that are gone.
        for (steps, count) in [(&mut self.undo, count), (&mut self.redo, redo_count)] {
            let mut known = ratings(steps);
            steps.retain(|undo| {
                let forgotten = matches!(undo, Undo::Rating) && known > count;
                known -= usize::from(forgotten);
                !forgotten
            });
        }
        for _ in ratings(&self.undo)..count {
            self.undo.push(Undo::Rating);
            self.clear_redo();
        }
    }

    fn clear_redo(&mut self) {
        self.redo.clear();
        self.library.clear_redo();
    }

    fn copy_edits(&mut self, ctx: &egui::Context) {
        let Some(path) = &self.current else {
            return;
        };
        let name = file_name(path);
        // Without any text in the clipboard, egui would not report Ctrl+V.
        ctx.copy_text(format!("Edits of {name}"));
        self.copied = Some((path.clone(), self.values));
        self.library.can_paste = true;
    }

    /// Replaces the edits of the current photo, except for its crop, layers and spots.
    fn paste_edits(&mut self) {
        if let Some((_, values)) = &self.copied
            && self.current.is_some()
        {
            let values = *values;
            // Keeps earlier changes a separate step for `undo`.
            self.record_changes();
            self.values = values;
            // Otherwise, nothing would seem to happen.
            self.compare = false;
            self.hidden.clear();
        }
    }

    /// Asks which photos to paste to, and which tools.
    fn open_paste(&mut self) {
        if let Some((source, values)) = &self.copied
            && self.current.is_some()
        {
            let scopes = self.library.paste_scopes(source);
            if !scopes.is_empty() {
                self.paste_dialog = Some(PasteDialog::new(source, values, scopes));
            }
        }
    }

    fn show_paste_dialog(&mut self, ctx: &egui::Context) {
        let answer = self.paste_dialog.as_mut().and_then(|d| d.show(ctx));
        let Some(answer) = answer else {
            return;
        };
        self.paste_dialog = None;
        if let (Some(order), Some((_, values))) = (answer, &self.copied) {
            self.start_paste(ctx, order, *values);
        }
    }

    fn start_paste(&mut self, ctx: &egui::Context, order: Order, values: Values) {
        // One that is still reading would be lost.
        self.receive_paste(true);
        self.paste_status = None;
        self.paster = Some(Paster::start(ctx, order, values));
    }

    /// Changes the photos once their other edits are known.
    fn receive_paste(&mut self, wait: bool) {
        let result = self.paster.as_ref().and_then(|paster| paster.result(wait));
        let Some(photos) = result else {
            return;
        };
        let Some(Paster { values, tools, .. }) = self.paster.take() else {
            return;
        };
        // Keeps earlier changes a separate step for `undo`.
        self.record_changes();
        let (mut old, mut failed) = (Vec::new(), 0);
        for (path, loaded) in photos {
            // What was read may be older.
            let Some(mut edits) = self.known_edits(&path).or(loaded.ok()) else {
                failed += 1;
                continue;
            };
            let new = tools::with_tools(&edits.values, &values, &tools);
            if new != edits.values {
                old.push((path.clone(), edits.values));
                edits.values = new;
                self.replace_edits(path, edits);
            }
        }
        // Otherwise, nothing would seem to happen.
        self.compare = false;
        self.hidden.clear();
        let mut status = format!("Edits pasted to {}", count_photos(old.len()));
        if failed > 0 {
            status += &format!(
                ". {} could not be changed, as the saved edits cannot be read",
                count_photos(failed)
            );
        }
        self.paste_status = Some(status);
        if !old.is_empty() {
            self.clear_redo();
            self.undo.push(Undo::Pasted(old));
        }
    }

    /// Adds a copy of the current photo to the list that can be edited on its own, and opens it.
    fn create_variant(&mut self, ctx: &egui::Context) {
        let Some(current) = self.current.clone() else {
            return;
        };
        self.finish_crop(Some(Action::Done));
        self.record_changes();
        self.save();
        let Some((path, mark)) = self.library.new_variant(&current) else {
            return;
        };
        self.replace_edits(path.clone(), self.current_edits());
        self.library.insert(&path, mark);
        self.library.select_path(&path);
        self.update_current(ctx);
        ctx.request_repaint();
    }

    /// Asks how to merge the selected photos, or to change a merged one.
    fn open_merge(&mut self, ctx: &egui::Context) {
        let selected = self.library.selected_paths();
        if let [photo] = selected.as_slice()
            && merged::is_merged(photo)
            && variants::number(photo).is_some()
        {
            self.merge_status = Some(
                "To change a merged photo, select the photo itself, not a variant.".to_owned(),
            );
            return;
        }
        // Variants have the same pixels, and are next to their photo.
        let originals = selected.iter().map(|photo| variants::original(photo));
        let mut photos: Vec<PathBuf> = originals.map(Cow::into_owned).collect();
        photos.dedup();
        let task = match photos.as_slice() {
            // The list shows the progress of the others.
            _ if self.merging.is_some() => return,
            [photo] if merged::is_merged(photo) => Task::Change(photo.clone()),
            [] | [_] => {
                self.merge_status = Some(
                    "To merge photos, select them first: hold Ctrl or Shift, and click on them."
                        .to_owned(),
                );
                return;
            }
            _ => Task::New(photos),
        };
        self.finish_crop(Some(Action::Done));
        self.retouch_tool.close();
        self.merge_dialog = Some(MergeDialog::new(ctx, task));
    }

    fn show_merge_dialog(&mut self, ctx: &egui::Context) {
        let answer = self.merge_dialog.as_mut().and_then(|d| d.show(ctx));
        let Some(answer) = answer else {
            return;
        };
        self.merge_dialog = None;
        if let Some(order) = answer {
            self.merge_status = None;
            self.merging = Some((Merging::start(ctx, order), self.current.clone()));
        }
    }

    fn receive_merged(&mut self, ctx: &egui::Context) {
        let Some(outcome) = self.merging.as_ref().and_then(|(m, _)| m.outcome()) else {
            return;
        };
        let open = self.merging.take().and_then(|(_, open)| open);
        self.merge_status = match outcome {
            Merged::Created(created) => {
                let path = created.path.clone();
                let mut edits = Edits::new(&path);
                if matches!(created.kind, Kind::Hdr(_)) {
                    // Otherwise, it would look like its main photo.
                    edits.values[TONE_MAPPING] = NEW_HDR;
                }
                self.replace_edits(path.clone(), edits);
                self.library.insert(&path, Mark::default());
                // Unless the user has gone on with another photo.
                if self.current == open {
                    self.library.select_path(&path);
                    self.update_current(ctx);
                }
                Some(merge_dialog::created_text(&created))
            }
            Merged::Changed(path) => {
                // Its variants have the same pixels.
                for photo in self.library.with_variants(&path) {
                    if let Some(loader) = &mut self.loader {
                        loader.forget(&photo);
                    }
                    self.library.refresh(&photo);
                }
                Some(format!("{} merged again", file_name(&path)))
            }
            Merged::Cancelled => None,
            Merged::Failed(error) => Some(format!("The photos could not be merged. {error}")),
        };
        ctx.request_repaint();
    }

    fn show_merge_status(&mut self, ui: &mut Ui) {
        if self.merging.is_none() && self.merge_status.is_none() {
            return;
        }
        let margin = Margin {
            top: 8,
            ..Margin::ZERO
        };
        let close = TopBottomPanel::bottom("merge status")
            .frame(Frame::new().inner_margin(margin))
            .show_separator_line(false)
            .show_inside(ui, |ui| match (&self.merging, &self.merge_status) {
                (Some((merging, _)), _) => {
                    merging.ui(ui);
                    false
                }
                (None, Some(status)) => paste::status(ui, status),
                (None, None) => false,
            })
            .inner;
        if close {
            self.merge_status = None;
        }
    }

    /// The edits of a photo that was open or changed since the start.
    fn known_edits(&self, path: &Path) -> Option<Edits> {
        match self.current.as_deref() == Some(path) {
            true => Some(self.current_edits()),
            false => self.edits.get(path).cloned(),
        }
    }

    fn show_paste_status(&mut self, ui: &mut Ui) {
        let Some(status) = &self.paste_status else {
            return;
        };
        let margin = Margin {
            top: 8,
            ..Margin::ZERO
        };
        let close = TopBottomPanel::bottom("paste status")
            .frame(Frame::new().inner_margin(margin))
            .show_separator_line(false)
            .show_inside(ui, |ui| paste::status(ui, status))
            .inner;
        if close {
            self.paste_status = None;
        }
    }

    /// What the current photo starts with.
    fn unedited(&self) -> Values {
        self.current.as_deref().map_or(UNEDITED, tools::unedited)
    }

    fn reset_edits(&mut self) {
        self.values = self.unedited();
        self.crop = None;
        self.layers = Layers::default();
        self.retouch = Spots::default();
        self.retouch_tool.deselect();
        self.view.fit();
    }

    /// Takes back the last change, and returns to its photo.
    fn undo(&mut self, ctx: &egui::Context) {
        self.record_changes();
        while let Some(step) = self.undo.pop() {
            if let Some(back) = self.take_step(ctx, step, false) {
                self.redo.push(back);
                return;
            }
        }
    }

    /// Does again what was taken back last, unless something else has changed since.
    fn redo(&mut self, ctx: &egui::Context) {
        self.record_changes();
        while let Some(step) = self.redo.pop() {
            if let Some(back) = self.take_step(ctx, step, true) {
                self.undo.push(back);
                return;
            }
        }
    }

    /// Returns the step for the opposite direction, or `None` if there was nothing to change.
    fn take_step(&mut self, ctx: &egui::Context, step: Undo, again: bool) -> Option<Undo> {
        match step {
            Undo::Rating => {
                match again {
                    true => self.library.redo(),
                    false => self.library.undo(),
                }
                Some(Undo::Rating)
            }
            Undo::Edits(path, edits) => {
                if !self.library.select_path(&path) {
                    return None;
                }
                self.update_current(ctx);
                if self.crop != edits.crop {
                    self.view.fit();
                }
                let old = std::mem::replace(&mut self.settled, *edits);
                self.use_edits(self.settled.clone());
                Some(Undo::Edits(path, Box::new(old)))
            }
            Undo::CopiedDust(photos) => {
                // Also ends it, if it is still going on.
                self.dust_copier = None;
                if photos.is_empty() {
                    return None;
                }
                for (path, spots) in &photos {
                    // It may be in the trash by now.
                    if let Some(mut edits) = self.known_edits(path) {
                        edits.retouch = match again {
                            true => {
                                let all = edits.retouch.get().iter().chain(spots.get());
                                all.cloned().collect()
                            }
                            false => edits.retouch.without(spots),
                        };
                        self.replace_edits(path.clone(), edits);
                    }
                }
                Some(Undo::CopiedDust(photos))
            }
            Undo::Pasted(photos) => {
                let mut old = Vec::new();
                for (path, values) in photos {
                    // It may be in the trash by now.
                    if let Some(mut edits) = self.known_edits(&path) {
                        old.push((path.clone(), edits.values));
                        edits.values = values;
                        self.replace_edits(path, edits);
                    }
                }
                if old.is_empty() {
                    return None;
                }
                let photos = count_photos(old.len());
                // Most of them are not on the screen.
                self.paste_status = Some(match again {
                    true => format!("Edits pasted to {photos}"),
                    false => format!("Pasted edits taken back from {photos}"),
                });
                Some(Undo::Pasted(old))
            }
        }
    }

    fn ask_for_trash(&mut self, ctx: &egui::Context) {
        let (rejected, kept) = self.library.paths_to_trash();
        let (sender, receiver) = mpsc::channel();
        let (photos, removed) = (self.library.all_paths(), rejected.iter().cloned().collect());
        let ctx = ctx.clone();
        thread::spawn(move || {
            // Fails only if the dialog was closed.
            let _ = sender.send(merged::still_needed(&photos, &removed));
            ctx.request_repaint();
        });
        self.needed = Some(receiver);
        self.needed_text = None;
        self.confirm_trash = Some(rejected);
        self.kept_for_variants = kept;
    }

    fn show_trash_dialog(&mut self, ctx: &egui::Context) {
        if let Some(needed) = self
            .needed
            .as_ref()
            .and_then(|needed| needed.try_recv().ok())
        {
            self.needed_text = merge_dialog::needed_text(&needed);
        }
        let Some(photos) = &self.confirm_trash else {
            return;
        };
        let (mut confirmed, mut cancelled) = (false, false);
        let modal = egui::Modal::new("trash".into()).show(ctx, |ui| {
            ui.set_width(360.0);
            let title = match photos.len() {
                0 => "No photo can be moved to the trash".to_owned(),
                1 => "Move 1 rejected photo to the trash?".to_owned(),
                count => format!("Move {count} rejected photos to the trash?"),
            };
            ui.label(RichText::new(title).size(16.0));
            ui.add_space(4.0);
            let text = "This includes their edits and ratings. JPEG copies of RAW photos stay. \
                You can restore the photos from the trash of your system.";
            if !photos.is_empty() {
                ui.label(RichText::new(text).color(theme::text_dim()));
            }
            let is_variant = |photo: &PathBuf| variants::number(photo).is_some();
            if photos.iter().any(is_variant) {
                ui.add_space(4.0);
                let text = "Of a variant, only its edits and rating are moved.";
                ui.label(RichText::new(text).color(theme::text_dim()));
            }
            if self.kept_for_variants > 0 {
                ui.add_space(4.0);
                let text = match self.kept_for_variants {
                    1 => "1 rejected photo stays, as you keep a variant of it.".to_owned(),
                    count => format!("{count} rejected photos stay, as you keep variants of them."),
                };
                ui.label(RichText::new(text).color(theme::accent()));
            }
            if let Some(text) = &self.needed_text {
                ui.add_space(4.0);
                ui.label(RichText::new(text).color(theme::accent()));
            }
            ui.add_space(8.0);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let button = Button::new("Move to trash");
                confirmed = ui.add_enabled(!photos.is_empty(), button).clicked();
                cancelled = ui.button("Cancel").clicked();
            });
        });
        if confirmed {
            self.trash_rejected();
        } else if cancelled || modal.should_close() {
            self.confirm_trash = None;
        }
    }

    fn trash_rejected(&mut self) {
        // Saving something later would create the files with the edits again.
        self.finish_crop(Some(Action::Done));
        self.save();
        self.save_ratings();
        for photo in self.confirm_trash.take().unwrap_or_default() {
            self.saver.trash(photo);
        }
    }

    fn remove_trashed(&mut self, ctx: &egui::Context, trashed: &HashSet<PathBuf>) {
        if let Some(path) = self.current.clone()
            && trashed.contains(&path)
        {
            // Nothing is left to save, or the file with the edits would return.
            self.crop_tool = None;
            self.edits.insert(path, self.current_edits());
        }
        self.library.remove(trashed);
        self.update_current(ctx);
        self.edits.retain(|path, _| !trashed.contains(path));
        self.forget_steps(|path| trashed.contains(path));
        ctx.request_repaint();
    }

    /// A new photo or variant can get the path of one that is gone, but not its history.
    fn forget_steps(&mut self, is_gone: impl Fn(&PathBuf) -> bool) {
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            match step {
                Undo::CopiedDust(photos) => photos.retain(|(path, _)| !is_gone(path)),
                Undo::Pasted(photos) => photos.retain(|(path, _)| !is_gone(path)),
                Undo::Rating | Undo::Edits(..) => {}
            }
        }
        for steps in [&mut self.undo, &mut self.redo] {
            steps.retain(|step| !matches!(step, Undo::Edits(path, _) if is_gone(path)));
        }
    }

    fn save_ratings(&mut self) {
        for (path, mark) in self.library.take_unsaved() {
            self.saver.save_mark(path, mark);
        }
    }

    /// Returns true if the user wants to open a folder.
    fn shortcuts(&mut self, ctx: &egui::Context) -> bool {
        // Also in dialogs and while typing. Holding the key must not open it many times.
        let is_help = |event: &egui::Event| {
            matches!(
                event,
                egui::Event::Key {
                    key: SHOW_HELP,
                    pressed: true,
                    repeat: false,
                    ..
                }
            )
        };
        if ctx.input(|i| i.events.iter().any(is_help)) {
            ctx.open_url(egui::OpenUrl::new_tab(HELP));
        }
        if self.confirm_trash.is_some()
            || self.confirm_download
            || self.confirm_smart.is_some()
            || self.confirm_dust
            || self.paste_dialog.is_some()
            || self.merge_dialog.is_some()
            || self.confirm_close
            || self.settings.is_open()
            || self.export_dialog.is_open()
            || self.import_dialog.is_open()
            || self.archive.is_open()
        {
            return false;
        }
        let pressed = |shortcut| ctx.input_mut(|i| i.consume_shortcut(shortcut));
        if pressed(&SETTINGS) {
            self.settings.open(ctx);
            return false;
        }
        if pressed(&IMPORT) {
            self.import_dialog.open(ctx);
            return false;
        }
        if pressed(&EXPORT) {
            self.open_export();
            return false;
        }
        if pressed(&MERGE) {
            self.open_merge(ctx);
            return false;
        }
        if pressed(&FIT) {
            self.view.fit();
        }
        if pressed(&ACTUAL_SIZE) {
            self.view.set_zoom(1.0);
        }
        if ZOOM_IN.iter().any(pressed) {
            self.view.zoom_in();
        }
        if pressed(&ZOOM_OUT) {
            self.view.zoom_out();
        }

        let focused = ctx.memory(|m| m.focused());
        // Esc has already removed the focus from a text field at this point.
        let typing = is_typing(ctx) || self.was_typing;
        let key = |key| !typing && ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if key(PLACES) {
            Library::toggle_places(ctx);
        }
        if key(COMPARE) {
            self.compare = !self.compare;
        }
        if key(CROP) {
            self.toggle_crop();
        }
        if key(RETOUCH) {
            self.toggle_retouch();
        }
        if self.retouch_tool.is_open && self.chooser.is_some() && key(Key::Escape) {
            self.chooser = None;
        } else if self.retouch_tool.is_open {
            let is_popup = egui::Popup::is_any_open(ctx);
            if self
                .retouch_tool
                .keys(&mut self.retouch, |wanted| !is_popup && key(wanted))
            {
                self.retouch_tool.close();
            }
        } else if self.crop_tool.is_none() {
            if (self.picking.is_some() || self.chooser.is_some()) && key(Key::Escape) {
                self.picking = None;
                self.chooser = None;
            }
            if key(CLIPPING) {
                self.clipping.toggle();
            }
            if key(MASK) {
                self.set_show_mask(!self.shows_mask() && self.selected != BACKGROUND);
            }
            if self.can_paint() {
                let brush = &mut self.painting.brush;
                if key(ERASE) {
                    // While selecting objects, it goes back to the brush.
                    brush.erase = !brush.erase || brush.click;
                    brush.click = false;
                }
                for (wanted, change) in [(SMALLER, -WHEEL_STEP), (LARGER, WHEEL_STEP)] {
                    if key(wanted) {
                        brush.resize(change);
                    }
                }
            }
            if key(AUTO) && self.auto_problem().is_none() {
                egui::Popup::toggle_id(ctx, STYLE_MENU.into());
                self.focus_styles = egui::Popup::is_id_open(ctx, STYLE_MENU.into());
            }
            for (wanted, picking) in [(PICK, Picking::Color), (PICK_GRAY, Picking::Gray)] {
                if key(wanted) {
                    self.toggle_picking(picking);
                    if self.picking.is_some() {
                        self.tools.open_for(picking);
                    }
                }
            }
        }
        if let Some(tool) = &mut self.crop_tool {
            if key(SWAP) {
                tool.swap();
            }
            let shift = ctx.input(|i| i.modifiers.shift);
            if key(GUIDES) {
                match shift {
                    true => tool.find_lines(),
                    false => tool.toggle_guiding(),
                }
            }
            if [Key::Delete, Key::Backspace].into_iter().any(key) {
                tool.delete_guide();
            }
            if tool.guiding && key(Key::Escape) {
                tool.toggle_guiding();
            } else if key(Key::Enter) {
                self.finish_crop(Some(Action::Done));
            } else if key(Key::Escape) {
                self.finish_crop(Some(Action::Cancel));
            }
        } else if !typing && !egui::Popup::is_any_open(ctx) {
            self.photo_keys(ctx);
            if !self.retouch_tool.is_open && key(Key::Escape) {
                self.library.select_one();
            }
        }
        if self.crop_tool.is_none() && focused.is_none() {
            // A focused slider uses the arrow keys itself.
            for (key, photos, rows) in [
                (Key::ArrowLeft, -1, 0),
                (Key::ArrowRight, 1, 0),
                (Key::ArrowUp, 0, -1),
                (Key::ArrowDown, 0, 1),
            ] {
                if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                    self.library.move_selection(photos, rows);
                }
            }
        }
        pressed(&OPEN)
    }

    fn photo_keys(&mut self, ctx: &egui::Context) {
        let stars = RATINGS.iter().position(|key| pressed_once(ctx, *key));
        let mut reject = pressed_once(ctx, REJECT);
        // These remove points of the tone curve while it is in use.
        if !curve::has_focus(ctx) {
            // Both, as laptops do not always have the first one.
            reject |= pressed_once(ctx, Key::Delete) | pressed_once(ctx, Key::Backspace);
        }
        let pressed = |shortcut: &KeyboardShortcut| {
            ctx.input_mut(|i| i.consume_shortcut(shortcut) && !i.pointer.any_down())
        };
        // First, as egui ignores that Shift is held for the other one.
        let redo = REDO.iter().any(pressed);
        let undo = pressed(&UNDO);
        // Text selected in the info tab is copied by egui.
        let copy = !has_selected_text(ctx) && take_event(ctx, |event| matches!(event, Event::Copy));
        let paste = !ctx.input(|i| i.pointer.any_down())
            && take_event(ctx, |event| matches!(event, Event::Paste(_)));
        if copy {
            self.copy_edits(ctx);
        }
        if paste {
            // Shift and Insert alone also paste on Windows.
            match ctx.input(|i| i.modifiers.command && i.modifiers.shift) {
                true => self.open_paste(),
                false => self.paste_edits(),
            }
        }
        if let Some(stars) = stars {
            self.library.rate(stars as u8);
        } else if reject {
            self.library.toggle_rejected();
        } else if undo {
            self.undo(ctx);
        } else if redo {
            self.redo(ctx);
        } else if !copy && !paste {
            return;
        }
        // The arrow keys should move through the photos now, not change the
        // slider that was used last.
        ctx.memory_mut(|m| {
            if let Some(id) = m.focused() {
                m.surrender_focus(id);
            }
        });
    }

    /// Size of the current photo, once it is loaded.
    fn photo_size(&self) -> Option<egui::Vec2> {
        let photo = self.loader.as_ref()?.get(self.current.as_ref()?)?;
        photo.ok().map(GpuPhoto::size)
    }

    fn toggle_crop(&mut self) {
        if self.crop_tool.is_some() {
            self.finish_crop(Some(Action::Done));
        } else if let Some(size) = self.photo_size() {
            self.retouch_tool.close();
            self.crop_tool = Some(match self.crop {
                Some(crop) => CropTool::new(size, Some(crop)),
                None => CropTool::with_aspect(size, self.settings.settings.crop_aspect),
            });
            self.picking = None;
            self.chooser = None;
        }
    }

    fn finish_crop(&mut self, action: Option<Action>) {
        if action.is_none() {
            return;
        }
        if let Some(tool) = self.crop_tool.take() {
            if action == Some(Action::Done) {
                self.crop = tool.crop();
                if let Some(aspect) = tool.chosen
                    && let Err(error) = self.settings.set_crop_aspect(aspect)
                {
                    self.warning = Some(error);
                }
            }
            self.view.fit();
        }
    }

    fn current_edits(&self) -> Edits {
        Edits {
            values: self.values,
            crop: self.crop,
            layers: self.layers.clone(),
            retouch: self.retouch.clone(),
        }
    }

    fn use_edits(&mut self, edits: Edits) {
        Edits {
            values: self.values,
            crop: self.crop,
            layers: self.layers,
            retouch: self.retouch,
        } = edits;
        self.retouch_tool.deselect();
    }

    /// Switches to the photo selected in the library.
    fn update_current(&mut self, ctx: &egui::Context) {
        let selected = self.library.selected_path();
        if selected == self.current.as_deref() {
            return;
        }
        let selected = selected.map(Path::to_owned);
        let title = match &selected {
            Some(path) => format!("{} – {TITLE}", file_name(path)),
            None => TITLE.to_owned(),
        };
        ctx.send_viewport_cmd(ViewportCommand::Title(title));

        self.finish_crop(Some(Action::Done));
        self.record_changes();
        self.save();
        self.warning = None;
        self.keep_warning = false;
        let mut edits = selected.as_deref().map_or_else(Edits::default, Edits::new);
        if let Some(path) = &selected {
            if let Some(known) = self.edits.get(path) {
                edits = known.clone();
            } else {
                match self.saver.load(path) {
                    Ok(saved) => edits = saved,
                    Err(error) => self.warning = Some(error),
                }
                self.edits.insert(path.clone(), edits.clone());
            }
        }
        self.last_edits = edits.clone();
        self.settled = edits.clone();
        self.use_edits(edits);
        self.retouch_tool.leave_photo();
        self.painting.click = None;
        self.painting.leave_layer();
        self.wanted_smart = None;
        self.chooser = None;
        self.wanted_skin = None;
        self.skin_to_pick = None;
        self.picks_skin = false;
        self.picked_end = None;
        self.confirm_smart = None;
        if let Some(finder) = &mut self.mask_finder {
            finder.leave_photo();
        }
        self.selected = BACKGROUND;
        self.show_mask = false;
        self.hidden_mask = None;
        // The view stays, to compare the same place in similar photos.
        self.current = selected;
        self.picking = None;
        self.tools.reset_selection();
        if let Some(picker) = &mut self.picker {
            picker.clear();
        }
        if let Some(probe) = &mut self.probe {
            probe.clear();
        }
        self.compare = false;
        self.hidden.clear();
    }

    /// Saves the edits of the current photo, if there are new ones.
    fn save(&mut self) {
        let edits = self.current_edits();
        if let Some(path) = &self.current
            && self.edits.get(path) != Some(&edits)
        {
            self.edits.insert(path.clone(), edits.clone());
            self.saver.save(path.clone(), edits);
        }
    }

    /// Saves shortly after the last change, not on every step of a drag.
    fn autosave(&mut self, ctx: &egui::Context) {
        self.save_ratings();
        let mut trashed = HashSet::new();
        let mut results = Vec::new();
        while let Some(done) = self.saver.result() {
            match done {
                Done::Trashed(path, Ok(())) => {
                    trashed.insert(path);
                }
                Done::Saved(path, result) => {
                    if result.is_ok() {
                        self.library.edited(&path);
                    }
                    results.push((path, result));
                }
                Done::Conflict {
                    photo,
                    variant,
                    theirs,
                } => self.use_variant(ctx, photo, variant, *theirs),
                Done::Changed {
                    photo,
                    theirs,
                    text,
                } => self.use_theirs(photo, *theirs, text),
                Done::Marked(path, result) | Done::Trashed(path, result) => {
                    results.push((path, result));
                }
            }
        }
        if !trashed.is_empty() {
            self.remove_trashed(ctx, &trashed);
        }
        for (path, result) in results {
            if result.is_ok() && self.keep_warning {
                continue;
            }
            if self.current.as_ref() == Some(&path) {
                self.warning = result.err();
            } else if let Err(error) = result {
                self.warning = Some(format!("{}: {error}", file_name(&path)));
            }
        }
        let now = ctx.input(|i| i.time);
        let edits = self.current_edits();
        if edits != self.last_edits {
            self.last_edits = edits.clone();
            self.last_change = now;
        }
        let unsaved = self
            .current
            .as_ref()
            .is_some_and(|path| self.edits.get(path) != Some(&edits));
        if unsaved {
            let remaining = self.last_change + SAVE_DELAY - now;
            if remaining <= 0.0 {
                self.save();
            } else {
                ctx.request_repaint_after(Duration::from_secs_f64(remaining));
            }
        }
    }

    /// Goes on with a variant, as somebody else has changed the edits of this photo.
    fn use_variant(
        &mut self,
        ctx: &egui::Context,
        photo: PathBuf,
        variant: PathBuf,
        theirs: Edits,
    ) {
        self.saver.accept(photo.clone());
        let is_current = self.current.as_ref() == Some(&photo);
        if is_current {
            self.finish_crop(Some(Action::Done));
            self.record_changes();
            // So that switching to the variant does not save them for the photo.
            self.edits.insert(photo.clone(), self.current_edits());
        }
        let ours = self.edits.get(&photo).cloned().unwrap_or_default();
        self.edits.insert(variant.clone(), ours.clone());
        // There may be later changes than those in the file.
        self.saver.save(variant.clone(), ours);
        for step in self.undo.iter_mut().chain(&mut self.redo) {
            if let Undo::Edits(path, _) = step
                && *path == photo
            {
                path.clone_from(&variant);
            }
        }
        let mark = self.library.mark_of(&photo);
        self.library.insert(&variant, mark);
        let is_shown = is_current && self.library.select_path(&variant);
        if is_shown {
            self.update_current(ctx);
        }
        self.edits.insert(photo.clone(), theirs.clone());
        if is_current && !is_shown {
            self.settled = theirs.clone();
            self.last_edits = theirs.clone();
            self.use_edits(theirs);
        }
        self.library.edited(&photo);
        let name = file_name(&variants::original(&photo));
        let label = variants::label(variants::number(&variant).unwrap_or(1));
        self.warning = Some(format!(
            "{name} was also changed somewhere else. Your edits are in “{label}” now."
        ));
        self.keep_warning = true;
        ctx.request_repaint();
    }

    /// Shows edits that somebody else has made, unless there are own ones. Then, saving those
    /// makes a variant.
    fn use_theirs(&mut self, photo: PathBuf, theirs: Edits, text: serde_json::Value) {
        let is_current = self.current.as_ref() == Some(&photo);
        let is_busy = self.crop_tool.is_some() || self.retouch_tool.is_open;
        let is_unsaved = is_current && self.edits.get(&photo) != Some(&self.current_edits());
        if !self.saver.is_idle() || is_unsaved || is_current && is_busy {
            return;
        }
        self.saver.use_theirs(photo.clone(), text);
        self.edits.insert(photo.clone(), theirs.clone());
        self.library.edited(&photo);
        if is_current {
            self.settled = theirs.clone();
            self.last_edits = theirs.clone();
            self.use_edits(theirs);
        }
    }

    /// Saves the sizes and brushes shortly after the last change.
    fn keep_workspace(&mut self, ctx: &egui::Context) {
        let mut workspace = self.settings.settings.workspace;
        workspace.measure(ctx);
        workspace.brush = Brush {
            erase: false,
            click: false,
            ..self.painting.brush
        };
        workspace.retouch = self.retouch_tool.brush;
        workspace.sensitivity = self.retouch_tool.sensitivity;
        workspace.blemishes = self.retouch_tool.blemish_sensitivity;
        let now = ctx.input(|i| i.time);
        match self.settings.set_workspace(workspace, now, SAVE_DELAY) {
            Ok(None) => {}
            Ok(Some(remaining)) => {
                ctx.request_repaint_after(Duration::from_secs_f64(remaining));
            }
            Err(error) => self.warning = Some(error),
        }
    }

    /// Zoom at the left, editing in the middle and the export at the right.
    fn toolbar(&mut self, ui: &mut Ui) {
        const GAP: f32 = 12.0;
        /// Below this width, the zoom and the export need the space of their icons.
        const ROOM_FOR_ICONS: f32 = 400.0;
        let full = ui.available_rect_before_wrap();
        let has_icons = full.width() >= ROOM_FOR_ICONS;
        let cropping = self.crop_tool.is_some();
        let zoom = ui
            .horizontal(|ui| self.zoom_buttons(ui, has_icons))
            .response
            .rect;
        let row = full.with_max_y(zoom.bottom());

        let layout = Layout::right_to_left(Align::Center);
        let mut right = ui.new_child(UiBuilder::new().max_rect(row).layout(layout));
        let can_export = self.current.is_some() && !cropping;
        let export = match has_icons {
            true => right.add_enabled(
                can_export,
                SymbolButton::with_text(Symbol::Export, EXPORT_NAME),
            ),
            false => right.add_enabled(can_export, text_button(EXPORT_NAME)),
        };
        if export
            .on_hover_text(format!(
                "Save this photo or all of them as new files ({})",
                ui.ctx().format_shortcut(&EXPORT)
            ))
            .clicked()
        {
            self.open_export();
        }

        let free = (zoom.right() + GAP)..=(right.min_rect().left() - GAP);
        let (buttons, width) = EditButton::fitting(ui, free.end() - free.start());
        // In the middle, unless the other buttons are in the way.
        let left = (row.center().x - width / 2.0)
            .min(free.end() - width)
            .max(*free.start());
        let middle = row.with_min_x(left);
        let layout = Layout::left_to_right(Align::Center);
        let mut middle = ui.new_child(UiBuilder::new().max_rect(middle).layout(layout));
        let mut previous = None;
        for button in buttons {
            middle.add_space(button.space_after(previous));
            self.edit_button(&mut middle, button);
            previous = Some(button);
        }
    }

    fn zoom_buttons(&mut self, ui: &mut Ui, has_icons: bool) {
        let shortcut = |shortcut| ui.ctx().format_shortcut(shortcut);
        let (fit, actual) = (shortcut(&FIT), shortcut(&ACTUAL_SIZE));
        let (zoom_in, zoom_out) = (shortcut(&ZOOM_IN[0]), shortcut(&ZOOM_OUT));
        let enabled = self.current.is_some() && self.crop_tool.is_none();
        ui.add_enabled_ui(enabled, |ui| {
            let is_fit = self.view.is_fit();
            let button = match has_icons {
                true => ui.add(SymbolButton::with_text(Symbol::Fit, "Fit").selected(is_fit)),
                false => ui.add(text_button("Fit").selected(is_fit)),
            };
            if button.on_hover_text(fit).clicked() {
                self.view.fit();
            }
            if ui.add(text_button("100%")).on_hover_text(actual).clicked() {
                self.view.set_zoom(1.0);
            }
            if ui.add(text_button("−")).on_hover_text(zoom_out).clicked() {
                self.view.zoom_out();
            }
            let zoom = format!("{:.0}%", self.view.zoom() * 100.0);
            ui.add_sized(
                [42.0, 20.0],
                egui::Label::new(RichText::new(zoom).color(theme::text_dim())),
            );
            if ui.add(text_button("+")).on_hover_text(zoom_in).clicked() {
                self.view.zoom_in();
            }
        });
    }

    fn edit_button(&mut self, ui: &mut Ui, button: EditButton) {
        let shortcut = |shortcut| ui.ctx().format_shortcut(shortcut);
        let is_open = self.current.is_some();
        let can_edit = is_open && self.crop_tool.is_none();
        let (enabled, hint) = match button {
            EditButton::Crop => (
                self.photo_size().is_some(),
                format!("Crop & straighten ({})", CROP.name()),
            ),
            EditButton::Retouch => (
                self.photo_size().is_some(),
                format!(
                    "Retouch: remove dust, pimples, scratches and more ({})",
                    RETOUCH.name()
                ),
            ),
            EditButton::Compare => (
                is_open,
                format!(
                    "Compare: show the photo without edits, except for the crop ({})",
                    COMPARE.name()
                ),
            ),
            EditButton::AutoAdjust => {
                let problem = self.auto_problem();
                let hint = format!(
                    "Auto: choose one of five styles for the tone and color of this photo ({})",
                    AUTO.name()
                );
                (
                    can_edit && problem.is_none(),
                    problem.map_or(hint, |problem| format!("Auto: {problem}")),
                )
            }
            EditButton::Copy => (
                can_edit,
                format!(
                    "Copy the edits of this photo, except for the crop, layers and removed \
                     spots ({})",
                    shortcut(&COPY)
                ),
            ),
            EditButton::Paste => {
                let paste = shortcut(&PASTE);
                let hint = match &self.copied {
                    Some((source, _)) => {
                        format!(
                            "Paste the edits of {}, except for the crop, layers and removed \
                             spots ({paste}). For several photos at once, press {}",
                            file_name(source),
                            shortcut(&PASTE_MORE)
                        )
                    }
                    None => format!("Paste: copy the edits of a photo first ({paste})"),
                };
                (can_edit && self.copied.is_some(), hint)
            }
            EditButton::ResetAll => (
                can_edit && self.current.as_deref().map(Edits::new) != Some(self.current_edits()),
                "Reset all: remove all edits of this photo".to_owned(),
            ),
        };
        let selected = match button {
            EditButton::Crop => self.crop_tool.is_some(),
            EditButton::Retouch => self.retouch_tool.is_open,
            EditButton::Compare => self.compare,
            EditButton::AutoAdjust => egui::Popup::is_id_open(ui.ctx(), STYLE_MENU.into()),
            _ => false,
        };
        let response = ui
            .add_enabled(
                enabled,
                SymbolButton::new(button.symbol(), button.name()).selected(selected),
            )
            .on_hover_text(&hint)
            .on_disabled_hover_text(&hint);
        if button == EditButton::AutoAdjust {
            self.style_menu(&response);
        }
        if !response.clicked() {
            return;
        }
        match button {
            EditButton::Crop => self.toggle_crop(),
            EditButton::Retouch => self.toggle_retouch(),
            EditButton::Compare => self.compare = !self.compare,
            // The menu has noticed it.
            EditButton::AutoAdjust => {}
            EditButton::Copy => self.copy_edits(ui.ctx()),
            EditButton::Paste => self.paste_edits(),
            EditButton::ResetAll => self.reset_edits(),
        }
    }

    /// Whether dragging in the photo paints the mask of the selected layer.
    fn can_paint(&self) -> bool {
        let layer = self.layers.find(self.selected);
        let is_painted = layer.is_some_and(|layer| self.painting.can_paint(&layer.mask.shape));
        let is_free = self.crop_tool.is_none() && !self.retouch_tool.is_open;
        let is_choosing = self.picking.is_some() || self.chooser.is_some();
        is_painted && !is_choosing && !self.compare && is_free
    }

    /// Whether the photo shows the mask of the selected layer, unless it is compared or retouched.
    fn shows_mask(&self) -> bool {
        let Some(layer) = self.layers.find(self.selected) else {
            return false;
        };
        // Without any edits, nobody could see what they are painting or choosing.
        let is_neutral = layer.values == UNEDITED
            && (self.can_paint() || !layer.mask.shape.colors().is_empty())
            && self.hidden_mask != Some(layer.id);
        // The colors to pick would be hidden.
        (self.show_mask || is_neutral) && self.picking != Some(Picking::Mask)
    }

    fn set_show_mask(&mut self, show: bool) {
        self.show_mask = show;
        self.hidden_mask = (!show).then_some(self.selected);
        if show {
            // Otherwise, nothing would happen.
            self.picking.take_if(|picking| *picking == Picking::Mask);
        }
    }

    /// Shown instead of a photo. Returns true if the user wants to open a folder.
    fn start_hint(&mut self, ui: &mut Ui, area: Rect, can_open: bool) -> bool {
        if self.library.is_reading() {
            // A photo is about to appear.
            return false;
        }
        if self.library.all_hidden() {
            let message = "All photos are hidden by the filter";
            show_message(ui, area, message, theme::text_dim(), false);
            return false;
        }
        let heading = match self.library.is_empty() {
            true => "No photos in this folder",
            false => "Where are your photos?",
        };
        let gap = 16.0;
        let is_wide = area.width() >= 2.0 * START_BUTTON.x + 3.0 * gap;
        let step = match is_wide {
            true => vec2(START_BUTTON.x + gap, 0.0),
            false => vec2(0.0, START_BUTTON.y + gap),
        };
        let buttons = Align2::CENTER_CENTER.anchor_size(area.center(), START_BUTTON + step);
        ui.painter().with_clip_rect(area).text(
            buttons.center_top() - vec2(0.0, 24.0),
            Align2::CENTER_BOTTOM,
            heading,
            FontId::proportional(24.0),
            theme::text(),
        );
        let below = Rect::from_center_size(
            buttons.center_bottom() + vec2(0.0, 32.0),
            vec2(START_BUTTON.x, 20.0),
        );
        let address = format!("{HELP}{FIRST_STEPS}");
        let link = egui::Hyperlink::from_label_and_url("New here? Read the first steps", &address);
        ui.put(below, link).on_hover_text(&address);
        let first = Rect::from_min_size(buttons.min, START_BUTTON);
        let [open, import] = [&OPEN, &IMPORT].map(|shortcut| ui.ctx().format_shortcut(shortcut));
        ui.add_enabled_ui(can_open, |ui| {
            let texts = ["Import", "From a memory card or camera", &import];
            if start_button(ui, first.translate(step), Symbol::MemoryCard, texts, false) {
                self.import_dialog.open(ui.ctx());
                // The dialog is drawn before this.
                ui.ctx().request_repaint();
            }
            let texts = ["Open folder", "Photos on this computer", &open];
            start_button(ui, first, Symbol::Folder, texts, true)
        })
        .inner
    }

    fn canvas(&mut self, ui: &mut Ui, clipping: Clipping) {
        let area = ui.available_rect_before_wrap();
        // Leaves the edges to the splitters, which could not be grabbed otherwise.
        let grab = ui.style().interaction.resize_grab_radius_side;
        let inner = area.shrink2(vec2(grab, 0.0));
        let response = ui.interact(inner, ui.id().with("canvas"), Sense::click_and_drag());
        let Some(current) = &self.current else {
            return;
        };
        let all = self.stack();
        let mut action = None;
        let mut picked = None;
        let stack = self.shown_stack();
        let shown = stack.values(self.selected);
        let selection = shown
            .filter(|_| !self.retouch_tool.is_open)
            .and_then(|values| self.tools.shown_color_edit(values));
        let can_paint = self.can_paint();
        let retouching = self.retouch_tool.is_open;
        let show_mask = self.shows_mask() && !self.compare && !retouching;
        let time = ui.input(|i| i.time);
        match self.loader.as_ref().and_then(|loader| loader.get(current)) {
            Some(Ok(photo)) => {
                if let Some(tool) = &mut self.crop_tool {
                    action = tool.interact(ui, &response, area);
                    let corners = [area.left_top(), area.right_top(), area.left_bottom()]
                        .map(|corner| tool.to_shader(corner, area));
                    let frame = tool.frame(area);
                    let output = Output::Photo;
                    ui.painter()
                        .add(photo.paint(area, corners, frame, &stack, output));
                    tool.paint(ui, area);
                    if let Some((rect, part, frame)) = tool.loupe(ui, area) {
                        let corners = [part.left_top(), part.right_top(), part.left_bottom()]
                            .map(|corner| tool.to_shader(corner, area));
                        ui.painter()
                            .add(photo.paint_small(rect, corners, frame, &stack));
                        tool.paint_loupe(ui, area);
                    }
                } else {
                    let crop = self.crop.unwrap_or(Crop::WHOLE);
                    let size = crop.size(photo.size());
                    let chooser = self.chooser.as_mut().filter(|_| !self.compare);
                    let controls = match can_paint {
                        true => self.painting.controls(ui),
                        false if chooser.is_some() => Controls {
                            click: false,
                            ..chooser.as_ref().map_or(Controls::ALL, |c| c.controls(ui))
                        },
                        false if retouching => self.retouch_tool.controls(ui),
                        false => Controls {
                            click: self.picking.is_none() && time - self.last_pick > AFTER_PICKING,
                            ..Controls::ALL
                        },
                    };
                    let rect = self.view.update(ui, &response, area, size, controls);
                    let (visible, uv) = viewer::visible_part(rect, area);
                    if visible.is_positive() {
                        let corners = [uv.left_top(), uv.right_top(), uv.left_bottom()]
                            .map(|corner| crop.to_shader(corner.to_vec2(), photo.size()));
                        let output = match selection {
                            Some(edit) => Output::Selection(self.selected, edit),
                            None if show_mask => Output::Mask(self.selected),
                            None if self.retouch_tool.show_spots => Output::Spots,
                            None if clipping.is_any() && !retouching => Output::Clipping(clipping),
                            None => Output::Photo,
                        };
                        ui.painter()
                            .add(photo.paint(visible, corners, rect, &stack, output));
                    }
                    let is_complete = |loader: &Loader| loader.is_complete(current);
                    if retouching && chooser.is_none() {
                        if !self.compare && self.loader.as_ref().is_some_and(is_complete) {
                            let screen = Screen {
                                place: Place::new(rect, photo.size(), crop),
                                photo,
                                bend: photo.bend(&stack.background),
                            };
                            let spots = &mut self.retouch;
                            (self.retouch_tool).interact(ui, &response, area, &screen, spots);
                        }
                    } else if let Some(chooser) = chooser {
                        let place = Place::new(rect, photo.size(), crop);
                        if let Some(who) = chooser.interact(ui, &response, &place) {
                            if chooser.for_blemishes {
                                self.retouch_tool.search_blemishes = Search::Skin;
                            }
                            self.wanted_skin = Some(who);
                            self.chooser = None;
                            self.last_pick = time;
                            ui.ctx().request_repaint();
                        }
                    } else if self.picking.is_none() && !self.compare {
                        let place = Place::new(rect, photo.size(), crop);
                        let visible = ui.rect_contains_pointer(area) || show_mask;
                        self.layers.change(self.selected, |layer| {
                            let is_new = layer.values == UNEDITED;
                            layers::edit_mask(ui, area, &place, layer, visible || is_new);
                            self.painting.paint(ui, &response, &place, layer);
                        });
                        // Until they are found.
                        let clicks = self.mask_finder.as_ref().map(MaskFinder::clicks);
                        for click in clicks.into_iter().flatten() {
                            let [from, to] = click.corners;
                            let middle = [0, 1].map(|i| (from[i] + to[i]) / 2.0);
                            let at = place.to_screen(middle);
                            if area.contains(at) {
                                show_spinner(ui, at, 10.0);
                            }
                        }
                        if self.painting.click.is_some() {
                            ui.ctx().request_repaint();
                        }
                    }
                    let pointer = response.hover_pos().filter(|at| rect.contains(*at));
                    // Of a small area around the pointer.
                    let area_at = |at: egui::Pos2| {
                        let around =
                            Rect::from_center_size(at, egui::Vec2::splat(2.0 * PICK_REACH));
                        let in_frame = Rect::from_min_size(
                            ((around.min - rect.min) / rect.size()).to_pos2(),
                            around.size() / rect.size(),
                        );
                        let corners = [
                            in_frame.left_top(),
                            in_frame.right_top(),
                            in_frame.left_bottom(),
                        ];
                        let to_photo = |at: egui::Pos2| crop.to_shader(at.to_vec2(), photo.size());
                        (corners.map(to_photo), in_frame)
                    };
                    if let Some(probe) = &mut self.probe {
                        let before = probe.color;
                        // The histogram is hidden while removing spots.
                        match pointer.filter(|_| !retouching) {
                            Some(at) => {
                                let (corners, in_frame) = area_at(at);
                                let area = Area {
                                    photo,
                                    corners,
                                    in_frame,
                                    stack: &stack,
                                    output: Output::Photo,
                                };
                                probe.update(ui.ctx(), Some(area), false);
                            }
                            None => probe.clear(),
                        }
                        // The histogram was drawn before.
                        if probe.color != before {
                            ui.ctx().request_repaint();
                        }
                    }
                    if let Some(picker) = &mut self.picker {
                        let picking = pointer.zip(self.picking);
                        // Also while comparing, and as it is before what it is for.
                        let mut stack = self.hidden.apply(&all);
                        let curve = self.tools.selected_curve();
                        if let Some((_, Picking::End(_))) = picking {
                            stack = stack.before_curve(self.selected, curve);
                        }
                        let place = picking.map(|(at, picking)| {
                            let at = match picking {
                                // Without the background next to the photo.
                                Picking::End(_) => rect.shrink(PICK_REACH).clamp(at),
                                _ => at,
                            };
                            let (corners, in_frame) = area_at(at);
                            Area {
                                photo,
                                corners,
                                in_frame,
                                stack: &stack,
                                output: match picking {
                                    Picking::Color => Output::Picked(self.selected),
                                    Picking::Gray => Output::Unbalanced(self.selected),
                                    Picking::Mask => Output::MaskColors,
                                    Picking::End(_) => Output::Photo,
                                },
                            }
                        });
                        let clicked = picking.is_some() && response.clicked();
                        if clicked {
                            self.last_pick = time;
                            if let Some(Picking::End(end)) = self.picking {
                                self.picked_end = Some((end, curve));
                            }
                            self.picking = self.picking.filter(|_| ui.input(|i| i.modifiers.shift));
                        }
                        if let Some((corners, cells)) = self.skin_to_pick.take() {
                            let area = Area {
                                photo,
                                corners,
                                in_frame: Rect::from_min_max(egui::Pos2::ZERO, pos2(1.0, 1.0)),
                                stack: &stack,
                                output: Output::Picked(self.selected),
                            };
                            self.picks_skin = true;
                            picker.pick_typical(ui.ctx(), &area, cells);
                        } else {
                            self.picks_skin &= !clicked;
                            picked = picker.update(ui.ctx(), place, clicked);
                        }
                        if let Some((at, picking)) = picking {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
                            let color = picker.color.map(|color| match picking {
                                // As it is on the screen.
                                Picking::End(_) => {
                                    let [r, g, b] = color.map(|v| (v * 255.0).round() as u8);
                                    Color32::from_rgb(r, g, b)
                                }
                                _ => color_editor::swatch(color),
                            });
                            color_editor::paint_picker(ui, at, color);
                        }
                    }
                    // After the tools, which set their own. A click may still pick a color.
                    let held = match self.picking {
                        Some(_) => response.dragged(),
                        None => response.is_pointer_button_down_on(),
                    };
                    if held && controls.drag && !self.view.shows_all() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
                    }
                }
                if self.crop_tool.is_none() && !retouching {
                    let is_open = self.tools.shows_navigator();
                    let view = &mut self.view;
                    if navigator::show(ui, area, view, photo, self.crop, &stack, is_open)
                        && let Err(error) = self.tools.toggle_navigator()
                    {
                        self.warning = Some(error);
                    }
                }
                let message = if self.compare {
                    Some("Original".to_owned())
                } else if selection.is_some() && self.crop_tool.is_none() {
                    Some("Selected colors".to_owned())
                } else {
                    self.hidden.message(&all)
                };
                if let Some(message) = message {
                    let badge = area.with_max_y(area.top() + 56.0);
                    show_message(ui, badge, &message, theme::text(), true);
                }
                let complete = |loader: &Loader| loader.is_complete(current);
                if !self.loader.as_ref().is_some_and(complete) {
                    // So far, this is only the preview.
                    let corner = area.right_bottom() - vec2(28.0, 28.0);
                    show_spinner(ui, corner, 14.0);
                }
            }
            Some(Err(error)) => {
                let message = format!("Could not open {}\n{error}", file_name(current));
                show_message(ui, area, &message, theme::accent(), false);
            }
            None => {
                // The thumbnail stands in until the photo is ready.
                if let Some(thumbnail) = self.library.selected_thumbnail() {
                    let size = thumbnail.size_vec2();
                    let rect = View::default().update(ui, &response, area, size, Controls::ALL);
                    let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
                    ui.painter()
                        .image(thumbnail.id(), rect, uv, Color32::from_gray(200));
                }
                show_spinner(ui, area.center(), 24.0);
            }
        }
        self.finish_crop(action);
        match picked {
            Some((color, Output::Unbalanced(_))) => self.balance(color),
            Some((color, Output::MaskColors)) => self.add_mask_color(color),
            Some((color, Output::Photo)) => self.pick_end(color),
            Some((color, _)) => self.add_color_edit(color),
            None => {}
        }
    }
}

/// As `GpuPhoto::paint` needs them.
fn cropped_corners(crop: Option<Crop>, photo: &GpuPhoto) -> Corners {
    let crop = crop.unwrap_or(Crop::WHOLE);
    [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)]
        .map(|corner| crop.to_shader(corner, photo.size()))
}

/// Asks before something is downloaded. Returns the answer, once there is one.
fn download_dialog(
    ctx: &egui::Context,
    title: &str,
    text: &str,
    license: &str,
    page: &str,
) -> Option<bool> {
    let (mut confirmed, mut cancelled) = (false, false);
    let modal = egui::Modal::new("download".into()).show(ctx, |ui| {
        ui.set_width(360.0);
        ui.label(RichText::new(title).size(16.0));
        ui.add_space(4.0);
        ui.label(RichText::new(text).color(theme::text_dim()));
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("License: {license}")).color(theme::text_dim()));
            ui.hyperlink_to("About the model", page);
        });
        ui.add_space(8.0);
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            confirmed = ui.button("Download").clicked();
            cancelled = ui.button("Cancel").clicked();
        });
    });
    (confirmed || cancelled || modal.should_close()).then_some(confirmed)
}

fn show_spinner(ui: &Ui, center: egui::Pos2, radius: f32) {
    ui.painter().circle_filled(center, radius, theme::panel());
    let spinner = Spinner::new().color(theme::accent());
    spinner.paint_at(ui, Rect::from_center_size(center, vec2(radius, radius)));
}

/// Size of the buttons that are shown without a folder.
const START_BUTTON: Vec2 = vec2(220.0, 150.0);

/// A large button with an icon, a title, a description and a shortcut. Returns true if
/// it was clicked.
fn start_button(ui: &mut Ui, rect: Rect, symbol: Symbol, texts: [&str; 3], is_main: bool) -> bool {
    let button = Button::new("");
    let (button, color, dim) = match is_main {
        true => {
            let color = theme::on_accent();
            (button.fill(theme::accent()), color, color)
        }
        false => (button, theme::text(), theme::text_dim()),
    };
    let response = ui.put(rect, button.corner_radius(8.0));
    let [title, description, shortcut] = texts;
    let is_enabled = ui.is_enabled();
    response.widget_info(|| {
        let label = format!("{title}: {description}");
        WidgetInfo::labeled(WidgetType::Button, is_enabled, label)
    });
    let icon = Rect::from_center_size(rect.center() - vec2(0.0, 40.0), Vec2::splat(40.0));
    symbol.paint(ui.painter(), icon, color);
    for (text, size, color, y) in [
        (title, 18.0, color, 5.0),
        (description, 13.0, dim, 31.0),
        (shortcut, 12.0, dim, 53.0),
    ] {
        let pos = rect.center() + vec2(0.0, y);
        let font = FontId::proportional(size);
        ui.painter()
            .text(pos, Align2::CENTER_CENTER, text, font, color);
    }
    response.clicked()
}

fn show_message(ui: &Ui, area: Rect, message: &str, color: Color32, card: bool) {
    let font = FontId::proportional(14.0);
    let width = (area.width() - 80.0).max(100.0);
    let painter = ui.painter().with_clip_rect(area);
    let galley = painter.layout(message.to_owned(), font, color, width);
    let rect = Align2::CENTER_CENTER.anchor_size(area.center(), galley.size());
    if card {
        painter.rect_filled(rect.expand2(vec2(12.0, 6.0)), 8.0, theme::panel());
    }
    painter.galley(rect.min, galley, color);
}

/// Ignores the repeated events of a key that is held down, which would
/// otherwise rate one photo after the other.
fn pressed_once(ctx: &egui::Context, wanted: Key) -> bool {
    ctx.input_mut(|i| {
        let mut pressed = false;
        i.events.retain(|event| match event {
            egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } if *key == wanted && modifiers.is_none() => {
                pressed |= !repeat;
                false
            }
            _ => true,
        });
        pressed
    })
}

/// Removes matching events, and returns whether there were any.
fn take_event(ctx: &egui::Context, wanted: impl Fn(&Event) -> bool) -> bool {
    ctx.input_mut(|i| {
        let count = i.events.len();
        i.events.retain(|event| !wanted(event));
        i.events.len() != count
    })
}

/// Whether text of a label is selected, which works without the focus.
fn has_selected_text(ctx: &egui::Context) -> bool {
    ctx.with_plugin(|state: &mut LabelSelectionState| state.has_selection()) == Some(true)
}

fn count_photos(count: usize) -> String {
    match count {
        1 => "1 photo".to_owned(),
        _ => format!("{count} photos"),
    }
}

fn is_typing(ctx: &egui::Context) -> bool {
    let focused = ctx.memory(|m| m.focused());
    focused.is_some_and(|id| TextEdit::load_state(ctx, id).is_some())
}

/// As the user should see it.
fn file_name(path: &Path) -> String {
    let file = variants::original(path);
    let name = file.file_name().unwrap_or(file.as_os_str());
    let name = name.to_string_lossy().into_owned();
    match variants::number(path) {
        Some(number) => format!("{name} ({})", variants::label(number)),
        None => name,
    }
}

const EXPORT_NAME: &str = "Export…";

/// A button of the toolbar without an icon.
fn text_button(text: &str) -> Button<'_> {
    Button::new(text).min_size(vec2(0.0, symbols::BUTTON_HEIGHT))
}

/// In the middle of the toolbar.
#[derive(Clone, Copy, PartialEq)]
enum EditButton {
    Compare,
    Crop,
    Retouch,
    AutoAdjust,
    Copy,
    Paste,
    ResetAll,
}

impl EditButton {
    const ALL: [Self; 7] = [
        Self::Compare,
        Self::Crop,
        Self::Retouch,
        Self::AutoAdjust,
        Self::Copy,
        Self::Paste,
        Self::ResetAll,
    ];
    /// What narrow windows leave out first. The shortcuts and the menu of the photo remain.
    const LEAST_IMPORTANT: [&[Self]; 6] = [
        &[Self::Copy, Self::Paste],
        &[Self::ResetAll],
        &[Self::AutoAdjust],
        &[Self::Compare],
        &[Self::Retouch],
        &[Self::Crop],
    ];

    fn symbol(self) -> Symbol {
        match self {
            Self::Crop => Symbol::Crop,
            Self::Retouch => Symbol::Retouch,
            Self::Compare => Symbol::Compare,
            Self::AutoAdjust => Symbol::Auto,
            Self::Copy => Symbol::Copy,
            Self::Paste => Symbol::Paste,
            Self::ResetAll => Symbol::Reset,
        }
    }

    /// For screen readers, and in the hints.
    fn name(self) -> &'static str {
        match self {
            Self::Crop => "Crop",
            Self::Retouch => "Retouch",
            Self::Compare => "Compare",
            Self::AutoAdjust => "Auto",
            Self::Copy => "Copy",
            Self::Paste => "Paste",
            Self::ResetAll => "Reset all",
        }
    }

    /// Buttons that belong together are next to each other.
    fn group(self) -> u8 {
        match self {
            Self::Compare => 0,
            Self::Crop | Self::Retouch => 1,
            Self::AutoAdjust | Self::Copy | Self::Paste | Self::ResetAll => 2,
        }
    }

    /// Additional space between this button and the one before it.
    fn space_after(self, previous: Option<Self>) -> f32 {
        const BETWEEN_GROUPS: f32 = 14.0;
        match previous {
            Some(previous) if previous.group() != self.group() => BETWEEN_GROUPS,
            _ => 0.0,
        }
    }

    /// The buttons there is room for, and how wide they are together.
    fn fitting(ui: &Ui, room: f32) -> (Vec<Self>, f32) {
        let gap = ui.spacing().item_spacing.x;
        let mut buttons = Self::ALL.to_vec();
        let mut less = Self::LEAST_IMPORTANT.iter();
        loop {
            let spaces = buttons
                .windows(2)
                .map(|pair| pair[1].space_after(Some(pair[0])))
                .sum::<f32>();
            let widths = buttons.len() as f32 * (symbols::BUTTON_WIDTH + gap) - gap;
            let total = (widths + spaces).max(0.0);
            if total <= room {
                return (buttons, total);
            }
            match less.next() {
                Some(less) => buttons.retain(|button| !less.contains(button)),
                None => return (buttons, total),
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        if let Some(pick) = self.show(ctx) {
            self.open_dialog(ctx, frame, pick);
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        // Dropping `saver` afterwards waits until everything is written.
        self.finish_crop(Some(Action::Done));
        self.receive_paste(true);
        self.save();
        for result in [self.settings.save_workspace(), self.settings.save_immich()] {
            if let Err(error) = result {
                eprintln!("{error}");
            }
        }
    }
}

fn wgpu_options() -> WgpuConfiguration {
    let default = WgpuSetupCreateNew::default();
    let descriptor = default.device_descriptor.clone();
    let mut instance_descriptor = default.instance_descriptor.clone();
    // Direct3D 12 uses an old compiler by default, which rejects `develop.wgsl`. This one is the
    // `dxcompiler.dll` that `build.rs` puts next to the app.
    instance_descriptor.backend_options.dx12.shader_compiler =
        Dx12Compiler::from_env().unwrap_or_else(Dx12Compiler::default_dynamic_dxc);
    WgpuConfiguration {
        // Queue a single frame, so the thumb closely follows the pointer.
        desired_maximum_frame_latency: Some(1),
        wgpu_setup: WgpuSetup::CreateNew(WgpuSetupCreateNew {
            instance_descriptor,
            // Allow photos as large as the graphics card supports.
            device_descriptor: Arc::new(move |adapter| {
                let mut descriptor = descriptor(adapter);
                descriptor.required_limits.max_texture_dimension_2d =
                    adapter.limits().max_texture_dimension_2d;
                descriptor
            }),
            ..default
        }),
        ..Default::default()
    }
}

/// Files that the app and the server for AI agents share.
fn shared_files() -> agent::Files {
    let cache = |name| Some(dirs::cache_dir()?.join("raw-power").join(name));
    let in_app = |folder: Option<PathBuf>| folder.unwrap_or_default().join("raw-power");
    agent::Files {
        lock: in_app(dirs::config_dir()).join("app.lock"),
        thumbnails: cache("thumbnails"),
        denoised: cache("denoised"),
        merged: cache("merged"),
        originals: cache("originals"),
        model: in_app(dirs::data_dir())
            .join("models")
            .join(denoise::MODEL_FILE),
        luts: in_app(dirs::data_dir()).join("luts"),
    }
}

/// Lets an AI agent work in a folder, until it closes the input.
fn serve_agent(folder: Option<PathBuf>) -> Result<(), String> {
    let folder = folder.ok_or("Name the folder with the photos: raw-power --mcp [folder]")?;
    let start_gpu = || Renderer::headless(&wgpu_options());
    let files = shared_files();
    merged::set_cache(files.merged.clone());
    copies::set_cache(files.originals.clone());
    let agent = agent::Agent::new(&folder, files, start_gpu)?;
    mcp::serve(io::stdin().lock(), io::stdout(), agent);
    Ok(())
}

/// Windows shows nothing that the app prints, so it would just disappear.
fn show_crash(error: &str) {
    if !cfg!(windows) {
        return;
    }
    let dialog = rfd::MessageDialog::new()
        .set_level(rfd::MessageLevel::Error)
        .set_title(TITLE)
        .set_description(format!(
            "Raw Power has to close because of an error.\n\n{error}"
        ));
    // On its own thread, as the window may be in the middle of something.
    let _ = thread::spawn(move || dialog.show()).join();
}

/// Errors on other threads do not close the app.
fn show_panics() {
    let main = thread::current().id();
    let print = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |panic| {
        print(panic);
        if thread::current().id() == main {
            show_crash(&panic.to_string());
        }
    }));
}

/// Usage: raw-power [folder or photo], or raw-power --mcp [folder] for AI agents
fn main() -> eframe::Result {
    let argument = |index| std::env::args_os().nth(index).map(PathBuf::from);
    if argument(1).is_some_and(|argument| argument.as_os_str() == "--mcp") {
        if let Err(error) = serve_agent(argument(2)) {
            eprintln!("{error}");
            std::process::exit(2);
        }
        return Ok(());
    }
    show_panics();
    let files = shared_files();
    // Until the app is closed, and everything is saved.
    let _lock = lock::hold(&files.lock);
    let (thumbnails, denoised) = (files.thumbnails, files.denoised);
    let file = dirs::config_dir().map(|dir| dir.join("raw-power/settings.json"));
    let caches = [
        thumbnails.clone(),
        denoised.clone(),
        files.merged.clone(),
        files.originals.clone(),
    ];
    let mut settings = SettingsDialog::new(file, caches);
    if let Some(folder) = dirs::config_dir() {
        settings.load_immich(folder.join("raw-power/immich.json"));
    }
    merged::set_cache(files.merged);
    copies::set_cache(files.originals);
    let workspace = settings.settings.workspace;
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_icon(icon::for_window())
            // Wayland takes the icon from `raw-power.desktop` instead.
            .with_app_id("raw-power")
            .with_inner_size(workspace.window)
            .with_maximized(workspace.maximized)
            .with_min_inner_size(workspace::MIN_WINDOW),
        renderer: eframe::Renderer::Wgpu,
        wgpu_options: wgpu_options(),
        ..Default::default()
    };
    eframe::run_native(
        TITLE,
        options,
        Box::new(|cc| {
            theme::apply(&cc.egui_ctx, settings.settings.look);
            let mut app = App::new(&cc.egui_ctx, cc.wgpu_render_state.as_ref(), thumbnails);
            app.use_settings(settings);
            if dirs::data_dir().is_some() {
                app.luts.start(&cc.egui_ctx, files.luts);
                if let Some(folder) = files.model.parent() {
                    app.enable_smart_masks(&cc.egui_ctx, folder);
                }
                app.enable_denoise(&cc.egui_ctx, files.model, denoised);
            }
            if let Some(folder) = dirs::config_dir() {
                app.tools = ToolsPanel::load(folder.join("raw-power/tools.json"));
                let options = folder.join("raw-power/export.json");
                app.export_dialog = ExportDialog::new(Some(options));
                app.import_dialog = ImportDialog::new(Some(folder.join("raw-power/import.json")));
                app.load_last_folder(folder.join("raw-power/last-folder.txt"));
                app.library.places = Places::new(Some(folder.join("raw-power/places.json")));
            }
            app.open_at_start(&cc.egui_ctx, argument(1));
            Ok(Box::new(app))
        }),
    )
    .inspect_err(|error| show_crash(&error.to_string()))
}
