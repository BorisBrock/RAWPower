//! The panel with the opened folder and its grid of thumbnails.

use std::{
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    thread,
};

use eframe::egui::{
    Align2, Color32, Context, FontId, Rect, RichText, ScrollArea, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, WidgetInfo, WidgetType, pos2, vec2,
};

use crate::{
    file_name, theme,
    thumbnails::{Thumbnail, Thumbnails},
};

/// Columns are added or removed to keep cells near this width.
const CELL_WIDTH: f32 = 130.0;
const GAP: f32 = 8.0;
const NAME_HEIGHT: f32 = 20.0;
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

type Scan = Result<Vec<PathBuf>, String>;

pub struct Library {
    folder: Option<PathBuf>,
    folder_id: u64,
    photos: Arc<Vec<PathBuf>>,
    cells: Vec<Cell>,
    /// Range of cells that may hold a texture.
    kept: std::ops::Range<usize>,
    scan: Option<mpsc::Receiver<Scan>>,
    error: Option<String>,
    thumbnails: Thumbnails,
    pub selected: Option<usize>,
    /// Photo to select once the folder is read.
    select_after_scan: Option<PathBuf>,
    scroll_to_selected: bool,
    columns: usize,
}

impl Library {
    pub fn new(ctx: &Context, cache: Option<PathBuf>) -> Self {
        Self {
            folder: None,
            folder_id: 0,
            photos: Arc::default(),
            cells: Vec::new(),
            kept: 0..0,
            scan: None,
            error: None,
            thumbnails: Thumbnails::new(ctx, cache),
            selected: None,
            select_after_scan: None,
            scroll_to_selected: false,
            columns: 1,
        }
    }

    pub fn folder(&self) -> Option<&Path> {
        self.folder.as_deref()
    }

    pub fn selected_path(&self) -> Option<&Path> {
        self.photos.get(self.selected?).map(PathBuf::as_path)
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

    fn set_photos(&mut self, photos: Vec<PathBuf>) {
        self.folder_id += 1;
        self.photos = Arc::new(photos);
        self.cells = self.photos.iter().map(|_| Cell::Empty).collect();
        self.kept = 0..0;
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
                    self.selected = wanted
                        .and_then(|path| self.photos.iter().position(|p| *p == path))
                        .or((!self.photos.is_empty()).then_some(0));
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
            if !self.kept.contains(&index) {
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
        let Some(selected) = self.selected else {
            return;
        };
        let target = selected.checked_add_signed(photos + rows * self.columns as isize);
        if let Some(target) = target.filter(|target| *target < self.photos.len()) {
            self.selected = Some(target);
            self.scroll_to_selected = true;
        }
    }

    /// Shows the panel; returns true if the user wants to open a folder.
    pub fn ui(&mut self, ui: &mut Ui, can_open: bool, shortcut: &str) -> bool {
        self.receive(ui.ctx());
        ui.spacing_mut().item_spacing.y = 8.0;
        let open = ui
            .add_enabled_ui(can_open, |ui| {
                let button = eframe::egui::Button::new(RichText::new("Open folder…").size(14.0));
                ui.add_sized([ui.available_width(), 32.0], button)
                    .on_hover_text(shortcut)
                    .clicked()
            })
            .inner;

        if let Some(folder) = &self.folder {
            ui.horizontal(|ui| {
                let count = RichText::new(self.photos.len().to_string()).color(theme::TEXT_DIM);
                ui.with_layout(
                    eframe::egui::Layout::right_to_left(eframe::egui::Align::Center),
                    |ui| {
                        ui.label(count)
                            .on_hover_text("Number of RAW photos in this folder");
                        let name = RichText::new(file_name(folder)).size(14.0);
                        ui.with_layout(
                            eframe::egui::Layout::left_to_right(eframe::egui::Align::Center),
                            |ui| {
                                ui.add(eframe::egui::Label::new(name).truncate())
                                    .on_hover_text(folder.display().to_string());
                            },
                        );
                    },
                );
            });
        }

        let message = if self.scan.is_some() {
            Some("Reading folder…")
        } else if let Some(error) = &self.error {
            Some(error.as_str())
        } else if self.folder.is_none() {
            Some("Open a folder to see its RAW photos")
        } else if self.photos.is_empty() {
            Some("No RAW photos in this folder")
        } else {
            None
        };
        if let Some(message) = message {
            ui.add_space(12.0);
            ui.vertical_centered(|ui| {
                ui.label(RichText::new(message).color(theme::TEXT_DIM));
            });
            // Fill the panel, or it would shrink to its contents.
            ui.allocate_space(ui.available_size());
        } else {
            self.grid(ui);
        }
        open
    }

    fn grid(&mut self, ui: &mut Ui) {
        // Room for the scroll bar.
        let width = ui.available_width() - 10.0;
        self.columns = (((width + GAP) / (CELL_WIDTH + GAP)) as usize).max(1);
        let cell_width = (width + GAP) / self.columns as f32 - GAP;
        let image_height = (cell_width * 0.75).round();
        let row_height = image_height + NAME_HEIGHT + GAP;
        let columns = self.columns;
        let rows = self.photos.len().div_ceil(columns);

        ScrollArea::vertical()
            .auto_shrink(false)
            .show_viewport(ui, |ui, viewport| {
                ui.set_height(rows as f32 * row_height);
                ui.set_width(width);
                let origin = ui.min_rect().min;
                let cell_rect = |index: usize| {
                    let column = (index % columns) as f32;
                    let row = (index / columns) as f32;
                    Rect::from_min_size(
                        origin + vec2(column * (cell_width + GAP), row * row_height),
                        vec2(cell_width, image_height + NAME_HEIGHT),
                    )
                };

                if std::mem::take(&mut self.scroll_to_selected)
                    && let Some(selected) = self.selected
                {
                    ui.scroll_to_rect(cell_rect(selected).expand(GAP), None);
                }

                // Only what is on screen is drawn, however large the folder is.
                let first = (viewport.top().max(0.0) / row_height) as usize * columns;
                let last = (viewport.bottom().max(0.0) / row_height).ceil() as usize * columns;
                let visible = first.min(self.photos.len())..last.min(self.photos.len());
                self.update_requests(visible.clone());

                let mut clicked = None;
                for index in visible {
                    if self.cell(ui, index, cell_rect(index), image_height) {
                        clicked = Some(index);
                    }
                }
                if clicked.is_some() {
                    self.selected = clicked;
                    // So that the arrow keys move through the photos.
                    ui.memory_mut(|m| {
                        if let Some(id) = m.focused() {
                            m.surrender_focus(id);
                        }
                    });
                }
            });
    }

    /// Requests thumbnails around the visible ones, and drops distant ones.
    fn update_requests(&mut self, visible: std::ops::Range<usize>) {
        let around = |screens: usize| {
            let margin = visible.len() * screens;
            visible.start.saturating_sub(margin)..(visible.end + margin).min(self.photos.len())
        };
        let (nearby, kept) = (around(LOAD_SCREENS), around(KEEP_SCREENS));
        for index in std::mem::replace(&mut self.kept, kept.clone()) {
            if !kept.contains(&index) && !matches!(self.cells[index], Cell::Empty) {
                self.cells[index] = Cell::Empty;
                self.thumbnails.forget(index);
            }
        }
        self.thumbnails.request(visible, nearby);
    }

    /// Draws one photo; returns true if it was clicked.
    fn cell(&self, ui: &Ui, index: usize, rect: Rect, image_height: f32) -> bool {
        let name = file_name(&self.photos[index]);
        let selected = self.selected == Some(index);
        let response = ui.interact(rect, ui.id().with(index), Sense::click());
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, name.as_str())
        });

        let frame = Rect::from_min_size(rect.min, vec2(rect.width(), image_height));
        let fill = if response.hovered() {
            theme::OUTLINE
        } else {
            theme::PANEL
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
                painter.image(texture.id(), image, uv, Color32::WHITE);
            }
            Cell::Failed => {
                painter.text(
                    frame.center(),
                    Align2::CENTER_CENTER,
                    "No preview",
                    FontId::proportional(11.0),
                    theme::TEXT_DIM,
                );
            }
            Cell::Empty => {}
        }
        if selected {
            let stroke = Stroke::new(2.0, theme::ACCENT);
            painter.rect_stroke(frame, 6.0, stroke, StrokeKind::Inside);
        }

        let color = if selected {
            theme::TEXT
        } else {
            theme::TEXT_DIM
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
        response.clicked()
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

fn scan(folder: &Path) -> Scan {
    let entries = std::fs::read_dir(folder).map_err(|e| format!("Could not open folder: {e}"))?;
    let supported = rawler::decoders::supported_extensions();
    let mut photos: Vec<PathBuf> = entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            let extension = path.extension().and_then(|ext| ext.to_str());
            extension.is_some_and(|ext| supported.iter().any(|s| s.eq_ignore_ascii_case(ext)))
                // Hidden files, such as the ones macOS leaves on memory cards.
                && !file_name(path).starts_with('.')
        })
        .collect();
    photos.sort_by_cached_key(|path| file_name(path).to_lowercase());
    Ok(photos)
}
