//! The panel with the opened folder and its grid of thumbnails.

use std::{
    collections::{HashMap, HashSet},
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

use eframe::egui::{
    Align, Align2, Button, Color32, Context, FontId, Layout, Popup, PopupCloseBehavior, Rect,
    RichText, ScrollArea, Sense, Stroke, StrokeKind, TextureHandle, TextureOptions, Ui, WidgetInfo,
    WidgetType, pos2, vec2,
};

use crate::{
    COPY, EXPORT, PASTE, file_name,
    glide::Glide,
    jpeg,
    sidecar::{self, MAX_STARS, Mark},
    theme,
    thumbnails::{Thumbnail, Thumbnails},
};

/// Columns are added or removed to keep cells near this width.
const CELL_WIDTH: f32 = 130.0;
const GAP: f32 = 8.0;
const NAME_HEIGHT: f32 = 20.0;
/// How much faster than the fingers on a touchpad the photos move. A notch of the mouse
/// wheel is then about one row.
const SCROLL_SPEED: f32 = 3.0;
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

type Scan = Result<Vec<(PathBuf, Mark)>, String>;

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

/// What the user did with a photo in the grid.
enum Clicked {
    Select,
    Mark(Mark),
    Edits(EditsRequest),
    Export,
}

/// What to do with the edits of the selected photo.
#[derive(Clone, Copy, PartialEq)]
pub enum EditsRequest {
    Copy,
    Paste,
    Reset,
}

pub struct Library {
    folder: Option<PathBuf>,
    folder_id: u64,
    photos: Arc<Vec<PathBuf>>,
    /// Ratings of all photos.
    marks: Vec<Mark>,
    /// The photos that pass the filter, in ascending order.
    shown: Vec<usize>,
    filter: Filter,
    /// Whether rating a photo with the keyboard moves on to the next one.
    advance: bool,
    /// Photos with their previous ratings, the latest change last.
    undo: Vec<(usize, Mark)>,
    /// Ratings changed since the start. Files may not be up to date yet.
    changed: HashMap<PathBuf, Mark>,
    /// Set when the user wants to move the rejected photos to the trash.
    trash_requested: bool,
    /// Set when the user wants to open the settings.
    settings_requested: bool,
    /// Set when the user chose this in the menu of a photo.
    edits_request: Option<EditsRequest>,
    /// Set when the user wants to export the selected photo.
    export_requested: bool,
    /// Whether there are copied edits.
    pub can_paste: bool,
    /// Changed ratings that were not passed on for saving yet.
    unsaved: Vec<(PathBuf, Mark)>,
    cells: Vec<Cell>,
    /// Cells that may hold a texture, in ascending order.
    kept: Vec<usize>,
    scan: Option<mpsc::Receiver<Scan>>,
    error: Option<String>,
    thumbnails: Thumbnails,
    selected: Option<usize>,
    /// Photo to select once the folder is read.
    select_after_scan: Option<PathBuf>,
    scroll_to_selected: bool,
    glide: Glide,
    columns: usize,
}

impl Library {
    pub fn new(ctx: &Context, cache: Option<PathBuf>) -> Self {
        Self {
            folder: None,
            folder_id: 0,
            photos: Arc::default(),
            marks: Vec::new(),
            shown: Vec::new(),
            filter: Filter::default(),
            advance: true,
            undo: Vec::new(),
            changed: HashMap::new(),
            trash_requested: false,
            settings_requested: false,
            edits_request: None,
            export_requested: false,
            can_paste: false,
            unsaved: Vec::new(),
            cells: Vec::new(),
            kept: Vec::new(),
            scan: None,
            error: None,
            thumbnails: Thumbnails::new(ctx, cache),
            selected: None,
            select_after_scan: None,
            scroll_to_selected: false,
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

    pub fn open(&mut self, ctx: &Context, folder: PathBuf, select: Option<PathBuf>) {
        self.set_photos(Vec::new());
        self.error = None;
        self.select_after_scan = select;
        self.folder = Some(folder.clone());
        let (sender, receiver) = mpsc::channel();
        self.scan = Some(receiver);
        let ctx = ctx.clone();
        thread::spawn(move || {
            // Fails only if another folder was opened in the meantime.
            let _ = sender.send(scan(&folder));
            ctx.request_repaint();
        });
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
        self.filter = Filter::default();
        self.cells = self.photos.iter().map(|_| Cell::Empty).collect();
        self.kept.clear();
        self.selected = None;
        self.thumbnails.open(self.folder_id, self.photos.clone());
    }

    fn receive(&mut self, ctx: &Context) {
        if let Some(result) = self.scan.as_ref().and_then(|scan| scan.try_recv().ok()) {
            self.scan = None;
            match result {
                Ok(photos) => {
                    self.set_photos(photos);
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
                Err(error) => self.error = Some(error),
            }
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

    /// Moves the selection, in photos and rows.
    pub fn move_selection(&mut self, photos: isize, rows: isize) {
        if let Some(target) = self.neighbour(photos + rows * self.columns as isize) {
            self.select(target);
        }
    }

    fn select(&mut self, index: usize) {
        self.selected = Some(index);
        self.scroll_to_selected = true;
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

    pub fn all_hidden(&self) -> bool {
        self.shown.is_empty() && !self.photos.is_empty()
    }

    /// Rates the selected photo, and moves on to the next one.
    pub fn rate(&mut self, stars: u8) {
        if let Some(selected) = self.selected {
            let mark = Mark {
                stars,
                ..self.marks[selected]
            };
            self.mark_and_advance(selected, mark);
        }
    }

    /// Rejects the selected photo and moves on, or takes the rejection back.
    pub fn toggle_rejected(&mut self) {
        if let Some(selected) = self.selected {
            let mut mark = self.marks[selected];
            mark.rejected = !mark.rejected;
            if mark.rejected {
                self.mark_and_advance(selected, mark);
            } else {
                // The user may want to rate it now.
                self.mark(selected, mark);
            }
        }
    }

    fn mark_and_advance(&mut self, index: usize, mark: Mark) {
        let next = self.neighbour(1).filter(|_| self.advance);
        self.mark(index, mark);
        if let Some(next) = next {
            self.select(next);
        }
    }

    fn mark(&mut self, index: usize, mark: Mark) {
        let old = self.marks[index];
        if mark != old {
            self.undo.push((index, old));
            self.set_mark(index, mark);
        }
    }

    /// Takes back the last rating or rejection, and returns to its photo.
    pub fn undo(&mut self) {
        if let Some((index, mark)) = self.undo.pop() {
            self.select(index);
            self.set_mark(index, mark);
        }
    }

    /// How many times `undo` has something to take back.
    pub fn undo_count(&self) -> usize {
        self.undo.len()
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

    fn set_mark(&mut self, index: usize, mark: Mark) {
        self.marks[index] = mark;
        let path = &self.photos[index];
        self.changed.insert(path.clone(), mark);
        self.unsaved.push((path.clone(), mark));
        self.apply_filter();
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

    /// What the user just chose to do with the edits of the selected photo.
    pub fn take_edits_request(&mut self) -> Option<EditsRequest> {
        self.edits_request.take()
    }

    /// Whether the user just chose to export the selected photo.
    pub fn take_export_request(&mut self) -> bool {
        std::mem::take(&mut self.export_requested)
    }

    /// All photos that pass the filter.
    pub fn shown_paths(&self) -> Vec<PathBuf> {
        let shown = self.shown.iter();
        shown.map(|index| self.photos[*index].clone()).collect()
    }

    /// How many photos `shown_paths` has, and whether these are all.
    pub fn shown_count(&self) -> (usize, bool) {
        (self.shown.len(), self.shown.len() == self.photos.len())
    }

    /// All rejected photos, including hidden ones.
    pub fn rejected_paths(&self) -> Vec<PathBuf> {
        let photos = self.photos.iter().zip(&self.marks);
        photos
            .filter(|(_, mark)| mark.rejected)
            .map(|(path, _)| path.clone())
            .collect()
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
        self.undo = std::mem::take(&mut self.undo)
            .into_iter()
            .filter_map(|(index, mark)| Some((new_index(index)?, mark)))
            .collect();
        // Without the selected photo, this is the one after it.
        self.selected = self
            .selected
            .map(|selected| left.partition_point(|index| *index < selected));
        self.changed.retain(|path, _| !gone.contains(path));
        self.folder_id += 1;
        self.thumbnails.open(self.folder_id, self.photos.clone());
        self.apply_filter();
        self.scroll_to_selected = true;
    }

    /// If this hides the selected photo, the one after it is selected.
    fn apply_filter(&mut self) {
        self.shown = (0..self.photos.len())
            .filter(|index| self.filter.shows(self.marks[*index]))
            .collect();
        let wanted = self.selected.unwrap_or(0);
        let position = self.shown.partition_point(|index| *index < wanted);
        let nearest = self.shown.get(position).or(self.shown.last()).copied();
        if nearest != self.selected {
            self.selected = nearest;
            self.scroll_to_selected = true;
        }
    }

    /// Shows the panel; returns true if the user wants to open a folder. The
    /// shortcuts are for that, and for the settings.
    pub fn ui(&mut self, ui: &mut Ui, can_open: bool, shortcuts: [&str; 2]) -> bool {
        self.receive(ui.ctx());
        ui.spacing_mut().item_spacing.y = 8.0;
        let size = vec2(ui.available_width(), 32.0);
        // From the right, so that the first button gets exactly what is left.
        let layout = Layout::right_to_left(Align::Center);
        let row = ui.allocate_ui_with_layout(size, layout, |ui| {
            let [open, settings] = shortcuts;
            let gear = Button::new(RichText::new("⚙").size(16.0)).min_size(vec2(32.0, 32.0));
            let gear = ui.add(gear).on_hover_text(format!("Settings ({settings})"));
            gear.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, "Settings"));
            self.settings_requested |= gear.clicked();
            ui.add_enabled_ui(can_open, |ui| {
                let button = Button::new(RichText::new("Open folder…").size(14.0));
                ui.add_sized(ui.available_size(), button)
                    .on_hover_text(open)
                    .clicked()
            })
            .inner
        });
        let open = row.inner;

        if let Some(folder) = self.folder.clone() {
            ui.horizontal(|ui| {
                // The height of the button, which the count is centred on.
                ui.set_min_height(26.0);
                let (shown, all) = (self.shown.len(), self.photos.len());
                let count = if shown == all {
                    all.to_string()
                } else {
                    format!("{shown} of {all}")
                };
                let count = RichText::new(count).color(theme::text_dim());
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.label(count)
                        .on_hover_text("Number of photos in this folder");
                    if all > 0 {
                        self.filter_button(ui);
                    }
                    let name = RichText::new(file_name(&folder)).size(14.0);
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(eframe::egui::Label::new(name).truncate())
                            .on_hover_text(folder.display().to_string());
                    });
                });
            });
        }

        let message = if self.scan.is_some() {
            Some("Reading folder…")
        } else if let Some(error) = &self.error {
            Some(error.as_str())
        } else if self.folder.is_none() {
            Some("Open a folder to see its photos")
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
        open
    }

    fn filter_button(&mut self, ui: &mut Ui) {
        let active = self.filter != Filter::default();
        let button = ui
            .add(Button::new(self.filter.name()).selected(active))
            .on_hover_text("Choose which photos are shown");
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
        let width = ui.available_width() - 10.0;
        self.columns = (((width + GAP) / (CELL_WIDTH + GAP)) as usize).max(1);
        let cell_width = (width + GAP) / self.columns as f32 - GAP;
        let image_height = (cell_width * 0.75).round();
        let row_height = image_height + NAME_HEIGHT + GAP;
        let columns = self.columns;
        let rows = self.shown.len().div_ceil(columns);

        if self.scroll_to_selected {
            self.glide.stop();
        }
        let mut output = ScrollArea::vertical()
            .auto_shrink(false)
            .wheel_scroll_multiplier(vec2(1.0, SCROLL_SPEED))
            .show_viewport(ui, |ui, viewport| {
                ui.set_height(rows as f32 * row_height);
                ui.set_width(width);
                let origin = ui.min_rect().min;
                let cell_rect = |position: usize| {
                    let column = (position % columns) as f32;
                    let row = (position / columns) as f32;
                    Rect::from_min_size(
                        origin + vec2(column * (cell_width + GAP), row * row_height),
                        vec2(cell_width, image_height + NAME_HEIGHT),
                    )
                };

                if std::mem::take(&mut self.scroll_to_selected)
                    && let Some(selected) = self.selected
                    && let Ok(position) = self.shown.binary_search(&selected)
                {
                    ui.scroll_to_rect(cell_rect(position).expand(GAP), None);
                }

                // Only what is on screen is drawn, however large the folder is.
                let first = (viewport.top().max(0.0) / row_height) as usize * columns;
                let last = (viewport.bottom().max(0.0) / row_height).ceil() as usize * columns;
                let visible = first.min(self.shown.len())..last.min(self.shown.len());
                self.update_requests(visible.clone());

                let mut clicked = None;
                for position in visible {
                    let index = self.shown[position];
                    if let Some(action) = self.cell(ui, index, cell_rect(position), image_height) {
                        clicked = Some((index, action));
                    }
                }
                if let Some((index, action)) = clicked {
                    self.selected = Some(index);
                    match action {
                        Clicked::Select => {}
                        Clicked::Mark(mark) => self.mark(index, mark),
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

        let distance = self.glide.update(ui, output.inner_rect) * SCROLL_SPEED;
        if distance != 0.0 {
            let end = (output.content_size.y - output.inner_rect.height()).max(0.0);
            let wanted = output.state.offset.y - distance;
            output.state.offset.y = wanted.clamp(0.0, end);
            if output.state.offset.y != wanted {
                self.glide.stop();
            }
            // Shown in the next frame.
            output.state.store(ui.ctx(), output.id);
            ui.ctx().request_repaint();
        }
    }

    /// Requests thumbnails around the visible ones, and drops distant ones.
    /// The range is one of positions in `shown`.
    fn update_requests(&mut self, visible: std::ops::Range<usize>) {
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
        let name = file_name(&self.photos[index]);
        let selected = self.selected == Some(index);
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
        // On a dark background, to be readable on any photo.
        let badge = |text: String, align: Align2, color: Color32| {
            let font = FontId::proportional(12.0);
            let galley = painter.layout_no_wrap(text, font, color);
            let space =
                align.align_size_within_rect(galley.size() + vec2(8.0, 2.0), frame.shrink(5.0));
            painter.rect_filled(space, 4.0, Color32::from_black_alpha(190));
            painter.galley(space.min + vec2(4.0, 1.0), galley, color);
        };
        if mark.stars > 0 {
            badge(
                star_text(mark.stars),
                Align2::LEFT_BOTTOM,
                theme::accent_on_photo(),
            );
        }
        if mark.rejected {
            badge("Rejected".to_owned(), Align2::LEFT_TOP, theme::ON_PHOTO);
        }
        if selected {
            let stroke = Stroke::new(2.0_f32, theme::accent());
            painter.rect_stroke(frame, 6.0, stroke, StrokeKind::Inside);
        }

        let color = if selected {
            theme::text()
        } else {
            theme::text_dim()
        };
        let mut job = eframe::egui::text::LayoutJob::simple_singleline(
            name,
            FontId::proportional(11.0),
            color,
        );
        job.wrap = eframe::egui::text::TextWrapping::truncate_at_width(rect.width());
        let galley = painter.layout_job(job);
        let position = pos2(
            rect.center().x - galley.size().x / 2.0,
            frame.bottom() + 3.0,
        );
        painter.galley(position, galley, color);

        let mut action =
            (response.clicked() || response.secondary_clicked()).then_some(Clicked::Select);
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
                    action = Some(Clicked::Mark(Mark { stars, ..mark }));
                }
            }
            ui.separator();
            let text = if mark.rejected { "Take back" } else { "Reject" };
            if ui.add(Button::new(text).shortcut_text("X")).clicked() {
                let rejected = !mark.rejected;
                action = Some(Clicked::Mark(Mark { rejected, ..mark }));
            }
            ui.separator();
            for (text, shortcut, request, enabled) in [
                ("Copy edits", COPY, EditsRequest::Copy, true),
                ("Paste edits", PASTE, EditsRequest::Paste, self.can_paste),
            ] {
                let button = Button::new(text).shortcut_text(ui.ctx().format_shortcut(&shortcut));
                if ui.add_enabled(enabled, button).clicked() {
                    action = Some(Clicked::Edits(request));
                }
            }
            if ui.button("Reset all edits").clicked() {
                action = Some(Clicked::Edits(EditsRequest::Reset));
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

    #[cfg(test)]
    pub fn is_scanning(&self) -> bool {
        self.scan.is_some()
    }

    #[cfg(test)]
    pub fn photo_count(&self) -> usize {
        self.photos.len()
    }

    /// Number of thumbnails on the GPU.
    #[cfg(test)]
    pub fn loaded_count(&self) -> usize {
        let ready = |cell: &&Cell| matches!(cell, Cell::Ready(_));
        self.cells.iter().filter(ready).count()
    }
}

fn star_text(stars: u8) -> String {
    "★".repeat(stars.into())
}

fn scan(folder: &Path) -> Scan {
    let entries = std::fs::read_dir(folder).map_err(|e| format!("Could not open folder: {e}"))?;
    let supported = rawler::decoders::supported_extensions();
    let files: HashSet<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    // Without hidden files, such as the ones macOS leaves on memory cards.
    let visible = || {
        files
            .iter()
            .filter(|path| !file_name(path).starts_with('.'))
    };
    let is_raw = |path: &Path| {
        let extension = path.extension().and_then(|ext| ext.to_str());
        extension.is_some_and(|ext| supported.iter().any(|s| s.eq_ignore_ascii_case(ext)))
    };
    let raws = visible().filter(|path| is_raw(path));
    let raw_stems: HashSet<PathBuf> = raws.map(|path| path.with_extension("")).collect();
    let mut photos: Vec<PathBuf> = visible()
        .filter(|path| {
            // Cameras can save a JPEG copy next to each RAW file.
            is_raw(path) || jpeg::is_jpeg(path) && !raw_stems.contains(&path.with_extension(""))
        })
        .cloned()
        .collect();
    // The names themselves decide between those that differ only in case.
    photos.sort_by_cached_key(|path| (file_name(path).to_lowercase(), path.clone()));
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
