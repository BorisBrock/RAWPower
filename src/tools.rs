//! The editing tools and the panel that lists them.
//!
//! A tool is a group of settings that belong together. To add a slider: add an
//! entry to `SETTINGS`, use its value in `develop.wgsl`, and list it in `TOOLS`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    path::PathBuf,
};

use eframe::egui::{
    Align, Align2, Button, Color32, CursorIcon, FontId, Frame, Grid, Id, Key, KeyboardShortcut,
    Label, Layout, Margin, Modifiers, Pos2, Rect, Response, RichText, ScrollArea, Sense, Shape,
    Stroke, TextEdit, Ui, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};
use serde_json::{Value, json};

use crate::{
    crop::Crop,
    histogram::{self, Bins},
    info::{Info, Row},
    lens::Source,
    navigator::{self, Picture},
    slider::SettingSlider,
    theme,
    viewer::View,
};

const SEARCH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const HEADER_HEIGHT: f32 = 24.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Favorites,
    Light,
    Color,
    Detail,
    Shape,
    Info,
}

impl Tab {
    const ALL: [Self; 6] = [
        Self::Favorites,
        Self::Light,
        Self::Color,
        Self::Detail,
        Self::Shape,
        Self::Info,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Favorites => "★",
            Self::Light => "Light",
            Self::Color => "Color",
            Self::Detail => "Detail",
            Self::Shape => "Shape",
            Self::Info => "Info",
        }
    }
}

/// A slider whose value is saved with the photo.
pub struct Setting {
    /// Name in sidecar files; changing it loses saved edits.
    pub key: &'static str,
    pub name: &'static str,
    /// Further words the search finds it by, in lower case.
    keywords: &'static str,
    unit: &'static str,
    /// The slider ranges from minus this to plus this; 0 is neutral.
    limit: f64,
    step: f64,
    decimals: usize,
    /// Converts the slider value to the shader value.
    scale: f64,
    /// A checkbox instead of a slider, which is on at 0 and off at 1.
    pub is_switch: bool,
}

impl Setting {
    /// A slider from -100 to 100, which the shader sees as -1 to 1.
    const fn percent(key: &'static str, name: &'static str, keywords: &'static str) -> Self {
        Self {
            key,
            name,
            keywords,
            unit: "",
            limit: 100.0,
            step: 1.0,
            decimals: 0,
            scale: 0.01,
            is_switch: false,
        }
    }

    /// Something that is on until the user turns it off.
    const fn switch(key: &'static str, name: &'static str, keywords: &'static str) -> Self {
        Self {
            limit: 1.0,
            scale: 1.0,
            is_switch: true,
            ..Self::percent(key, name, keywords)
        }
    }

    /// Brings a value from a file into the slider's range.
    pub fn clamp(&self, value: f64) -> f64 {
        value.clamp(-self.limit, self.limit)
    }

    fn show(&self, ui: &mut Ui, value: &mut f64) {
        if self.is_switch {
            let mut on = *value <= 0.5;
            if ui.checkbox(&mut on, self.name).changed() {
                *value = if on { 0.0 } else { 1.0 };
            }
            return;
        }
        // Keeps the slider's state when others are filtered out.
        ui.push_id(self.key, |ui| {
            ui.add(
                SettingSlider::new(value, -self.limit..=self.limit, self.name)
                    .unit(self.unit)
                    .step(self.step)
                    .decimals(self.decimals),
            );
        });
    }
}

const EXPOSURE: usize = 0;
const BRIGHTNESS: usize = 1;
const CONTRAST: usize = 2;
const HIGHLIGHTS: usize = 3;
const SHADOWS: usize = 4;
const TEMPERATURE: usize = 5;
const TINT: usize = 6;
const VIBRANCE: usize = 7;
const SATURATION: usize = 8;
const WHITES: usize = 9;
const BLACKS: usize = 10;
const VIGNETTE: usize = 11;
const DISTORTION_OFF: usize = 12;
const CORNERS_OFF: usize = 13;
const FRINGES_OFF: usize = 14;

/// The order must match the constants above and in `develop.wgsl`.
pub const SETTINGS: [Setting; 15] = [
    Setting {
        key: "exposure",
        name: "Exposure",
        keywords: "brightness ev stops too dark too bright underexposed overexposed",
        unit: "EV",
        limit: 5.0,
        step: 0.1,
        decimals: 2,
        scale: 1.0,
        is_switch: false,
    },
    Setting::percent("brightness", "Brightness", "midtones gamma too dark"),
    Setting::percent("contrast", "Contrast", "flat dull"),
    Setting::percent("highlights", "Highlights", "bright recovery sky"),
    Setting::percent("shadows", "Shadows", "too dark fill"),
    Setting::percent("temperature", "Temperature", "warm cold yellow orange blue"),
    Setting::percent("tint", "Tint", "green magenta pink"),
    Setting::percent("vibrance", "Vibrance", "saturation dull pale"),
    Setting::percent(
        "saturation",
        "Saturation",
        "vibrance black and white grey gray",
    ),
    Setting::percent("whites", "Whites", "white point bright"),
    Setting::percent("blacks", "Blacks", "black point dark"),
    Setting::percent("vignette", "Corners", ""),
    Setting::switch("distortion_off", "Distortion", "barrel pincushion bent"),
    Setting::switch("corners_off", "Dark corners", "vignetting vignette"),
    Setting::switch(
        "fringes_off",
        "Color fringes",
        "colour purple green edges ca",
    ),
];

/// One value per setting; all zero is the unedited photo.
pub type Values = [f64; SETTINGS.len()];

pub fn shader_values(values: &Values) -> [f32; SETTINGS.len()] {
    std::array::from_fn(|i| (values[i] * SETTINGS[i].scale) as f32)
}

/// What a tool shows below its name.
enum Content {
    /// Indices in `SETTINGS`.
    Settings(&'static [usize]),
    WhiteBalance(&'static [usize]),
    Lens(&'static [usize]),
    Crop,
    Camera,
    File,
    Location,
    /// Not working yet: names of its sliders, and whether they go below zero.
    Planned(&'static [(&'static str, bool)]),
    PlannedCurve,
    PlannedMixer,
}

struct Tool {
    /// Also used in the file with the layout of the panel.
    name: &'static str,
    /// Further words the search finds all of it by, in lower case.
    keywords: &'static str,
    tab: Tab,
    /// Whether it is expanded until the user changes that.
    open: bool,
    content: Content,
}

impl Tool {
    const fn new(
        name: &'static str,
        tab: Tab,
        open: bool,
        keywords: &'static str,
        content: Content,
    ) -> Self {
        Self {
            name,
            keywords,
            tab,
            open,
            content,
        }
    }

    fn settings(&self) -> &'static [usize] {
        match self.content {
            Content::Settings(settings)
            | Content::WhiteBalance(settings)
            | Content::Lens(settings) => settings,
            _ => &[],
        }
    }

    fn is_planned(&self) -> bool {
        matches!(
            self.content,
            Content::Planned(_) | Content::PlannedCurve | Content::PlannedMixer
        )
    }

    fn is_edited(&self, photo: &PanelPhoto) -> bool {
        match self.content {
            Content::Crop => photo.crop.is_some(),
            _ => self.settings().iter().any(|i| photo.values[*i] != 0.0),
        }
    }

    fn reset(&self, photo: &mut PanelPhoto) {
        if matches!(self.content, Content::Crop) {
            *photo.crop = None;
        }
        for i in self.settings() {
            photo.values[*i] = 0.0;
        }
    }

    /// What a search shows of it; `None` if nothing.
    fn search(&self, search: &str) -> Option<Shown> {
        let search = search.to_lowercase();
        let own = format!("{} {} {}", self.name, self.tab.name(), self.keywords).to_lowercase();
        let finds = |text: &str| search.split_whitespace().all(|word| text.contains(word));
        if finds(&own) {
            return Some(Shown::All);
        }
        let found = self.settings().iter().copied().filter(|i| {
            let setting = &SETTINGS[*i];
            finds(&format!("{own} {} {}", setting.name, setting.keywords).to_lowercase())
        });
        let found: Vec<usize> = found.collect();
        (!found.is_empty()).then_some(Shown::Only(found))
    }
}

enum Shown {
    All,
    /// Indices in `SETTINGS`.
    Only(Vec<usize>),
}

const TOOLS: [Tool; 16] = [
    Tool::new(
        "Tone",
        Tab::Light,
        true,
        "",
        Content::Settings(&[
            EXPOSURE, BRIGHTNESS, CONTRAST, HIGHLIGHTS, SHADOWS, WHITES, BLACKS,
        ]),
    ),
    Tool::new(
        "Tone curve",
        Tab::Light,
        false,
        "gradation contrast",
        Content::PlannedCurve,
    ),
    Tool::new(
        "White balance",
        Tab::Color,
        true,
        "wb colour cast",
        Content::WhiteBalance(&[TEMPERATURE, TINT]),
    ),
    Tool::new(
        "Color",
        Tab::Color,
        true,
        "colour",
        Content::Settings(&[VIBRANCE, SATURATION]),
    ),
    Tool::new(
        "Color mixer",
        Tab::Color,
        false,
        "colour hsl hue saturation lightness red orange yellow green blue purple magenta",
        Content::PlannedMixer,
    ),
    Tool::new(
        "Clarity & haze",
        Tab::Detail,
        true,
        "dehaze fog mist local contrast structure texture",
        Content::Planned(&[("Clarity", true), ("Remove haze", true)]),
    ),
    Tool::new(
        "Sharpening",
        Tab::Detail,
        true,
        "sharpness blurry soft",
        Content::Planned(&[("Amount", false)]),
    ),
    Tool::new(
        "Noise reduction",
        Tab::Detail,
        true,
        "denoise noisy grainy iso",
        Content::Planned(&[("Brightness noise", false), ("Color noise", false)]),
    ),
    Tool::new(
        "Vignette",
        Tab::Detail,
        false,
        "dark corners edges effect",
        Content::Settings(&[VIGNETTE]),
    ),
    Tool::new(
        "Grain",
        Tab::Detail,
        false,
        "film analog effect",
        Content::Planned(&[("Amount", false), ("Size", false)]),
    ),
    Tool::new(
        "Crop & straighten",
        Tab::Shape,
        true,
        "cut rotate horizon crooked level aspect ratio",
        Content::Crop,
    ),
    Tool::new(
        "Lens correction",
        Tab::Shape,
        true,
        "optics chromatic aberration profile lensfun",
        Content::Lens(&[DISTORTION_OFF, CORNERS_OFF, FRINGES_OFF]),
    ),
    Tool::new(
        "Perspective",
        Tab::Shape,
        false,
        "keystone transform falling lines buildings",
        Content::Planned(&[("Vertical", true), ("Horizontal", true)]),
    ),
    Tool::new(
        "Camera & exposure",
        Tab::Info,
        true,
        "metadata exif lens iso aperture shutter focal length date",
        Content::Camera,
    ),
    Tool::new(
        "File",
        Tab::Info,
        true,
        "metadata name size resolution megapixels bit depth",
        Content::File,
    ),
    Tool::new(
        "Location",
        Tab::Info,
        false,
        "metadata gps coordinates map altitude",
        Content::Location,
    ),
];

/// The current photo, as far as the panel needs it.
pub struct PanelPhoto<'a> {
    pub values: &'a mut Values,
    pub crop: &'a mut Option<Crop>,
    /// In pixels, once it is loaded.
    pub size: Option<Vec2>,
    /// `None` until it is loaded.
    pub info: Option<&'a Info>,
    pub histogram: Option<&'a Bins>,
    pub picture: Picture<'a>,
    pub view: &'a mut View,
    /// Whether the navigator shows the photo without edits.
    pub compare: bool,
    /// Whether there is a photo at all.
    pub is_open: bool,
}

pub struct ToolsPanel {
    pub tab: Tab,
    pub search: String,
    layout: PanelLayout,
    /// Where the layout is saved.
    file: Option<PathBuf>,
}

/// What the user has arranged; the same for all photos.
#[derive(Clone, PartialEq)]
struct PanelLayout {
    /// Tools the user has expanded or collapsed.
    open: BTreeMap<String, bool>,
    favorites: BTreeSet<String>,
    histogram: bool,
    navigator: bool,
}

impl Default for PanelLayout {
    fn default() -> Self {
        Self {
            open: BTreeMap::new(),
            favorites: BTreeSet::new(),
            histogram: true,
            navigator: true,
        }
    }
}

impl PanelLayout {
    fn from_json(json: &Value) -> Self {
        let open = json.get("open").and_then(Value::as_object);
        let favorites = json.get("favorites").and_then(Value::as_array);
        Self {
            open: open
                .into_iter()
                .flatten()
                .filter_map(|(name, open)| Some((name.clone(), open.as_bool()?)))
                .collect(),
            favorites: favorites
                .into_iter()
                .flatten()
                .filter_map(|name| Some(name.as_str()?.to_owned()))
                .collect(),
            histogram: json.get("histogram").and_then(Value::as_bool) != Some(false),
            navigator: json.get("navigator").and_then(Value::as_bool) != Some(false),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "open": self.open,
            "favorites": self.favorites,
            "histogram": self.histogram,
            "navigator": self.navigator,
        })
    }

    fn is_open(&self, tool: &Tool) -> bool {
        self.open.get(tool.name).copied().unwrap_or(tool.open)
    }
}

impl Default for ToolsPanel {
    fn default() -> Self {
        Self {
            tab: Tab::Light,
            search: String::new(),
            layout: PanelLayout::default(),
            file: None,
        }
    }
}

impl ToolsPanel {
    /// Uses the layout from `file`, and saves changes there. Without a valid
    /// file, it starts with the default layout.
    pub fn load(file: PathBuf) -> Self {
        let json = fs::read(&file).ok();
        let json = json.and_then(|bytes| serde_json::from_slice(&bytes).ok());
        Self {
            layout: json.map_or_else(PanelLayout::default, |json| PanelLayout::from_json(&json)),
            file: Some(file),
            ..Self::default()
        }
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
        fs::write(&temporary, format!("{:#}\n", self.layout.to_json()))?;
        fs::rename(&temporary, file)
    }

    /// Whether the user wants to crop, or why the layout could not be saved.
    pub fn ui(&mut self, ui: &mut Ui, photo: &mut PanelPhoto) -> Result<bool, String> {
        let before = self.layout.clone();
        let crop = self.contents(ui, photo);
        if self.layout != before {
            let failed = |error| format!("Could not save the layout of the tools: {error}");
            self.save().map_err(failed)?;
        }
        Ok(crop)
    }

    fn contents(&mut self, ui: &mut Ui, photo: &mut PanelPhoto) -> bool {
        ui.spacing_mut().item_spacing.y = 10.0;
        self.search_field(ui);
        section(ui, "Histogram", "", &mut self.layout.histogram, |ui| {
            histogram::show(ui, photo.histogram);
        });
        let zoom = match &photo.picture {
            Picture::Photo(_) if photo.view.is_fit() => "Fit".to_owned(),
            Picture::Photo(_) => format!("{:.0}%", photo.view.zoom() * 100.0),
            _ => String::new(),
        };
        section(ui, "Navigator", &zoom, &mut self.layout.navigator, |ui| {
            let original = Values::default();
            let values = if photo.compare {
                &original
            } else {
                &*photo.values
            };
            navigator::show(ui, photo.view, &photo.picture, *photo.crop, values);
        });
        let searching = !self.search.trim().is_empty();
        if !searching {
            self.tabs(ui, photo);
        }

        let mut crop = false;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut found = false;
            for tool in &TOOLS {
                let shown = if searching {
                    tool.search(&self.search)
                } else {
                    let shown = match self.tab {
                        Tab::Favorites => self.layout.favorites.contains(tool.name),
                        tab => tool.tab == tab,
                    };
                    shown.then_some(Shown::All)
                };
                if let Some(shown) = shown {
                    found = true;
                    card(ui, |ui| {
                        ui.push_id(tool.name, |ui| {
                            crop |= self.tool(ui, tool, &shown, searching, photo);
                        });
                    });
                }
            }
            if !found {
                let text = if searching {
                    "No matching tools"
                } else {
                    "Click the ☆ of a tool to add it to your favorites"
                };
                card(ui, |ui| {
                    ui.label(RichText::new(text).color(theme::TEXT_DIM))
                });
            }
            if self.tab != Tab::Info || searching {
                ui.vertical_centered(|ui| {
                    let hint = "Shift-drag for fine control  ·  Double-click to reset";
                    ui.label(RichText::new(hint).size(11.0).color(theme::TEXT_DIM));
                });
            }
        });
        crop
    }

    /// The tabs share the whole width of the panel.
    fn tabs(&mut self, ui: &mut Ui, photo: &PanelPhoto) {
        const GAP: f32 = 2.0;
        let font = FontId::proportional(13.5);
        let texts = Tab::ALL.map(|tab| {
            let text = tab.name().to_owned();
            ui.painter().layout_no_wrap(text, font.clone(), theme::TEXT)
        });
        let count = Tab::ALL.len() as f32;
        let used = texts.iter().map(|text| text.size().x).sum::<f32>() + (count - 1.0) * GAP;
        let padding = ((ui.available_width() - used) / count).clamp(6.0, 24.0);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for (tab, text) in Tab::ALL.into_iter().zip(texts) {
                let size = vec2(text.size().x + padding, 26.0);
                let (rect, response) = ui.allocate_exact_size(size, Sense::click());
                let name = match tab {
                    Tab::Favorites => "Favorites",
                    _ => tab.name(),
                };
                let selected = self.tab == tab;
                response.widget_info(|| {
                    WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, name)
                });
                let fill = if selected {
                    ui.visuals().selection.bg_fill
                } else if response.hovered() || response.has_focus() {
                    theme::OUTLINE
                } else {
                    Color32::TRANSPARENT
                };
                ui.painter().rect_filled(rect, 5.0, fill);
                let corner = rect.center() - text.size() / 2.0;
                ui.painter().galley(corner, text, theme::TEXT);
                let edited = |tool: &Tool| tool.tab == tab && tool.is_edited(photo);
                if TOOLS.iter().any(edited) {
                    let dot = rect.right_top() + vec2(-4.0, 5.0);
                    ui.painter().circle_filled(dot, 2.0, theme::ACCENT);
                }
                if response.clicked() {
                    self.tab = tab;
                }
                if tab == Tab::Favorites {
                    response.on_hover_text("Favorites");
                }
            }
        });
    }

    /// Returns true if the user wants to crop.
    fn tool(
        &mut self,
        ui: &mut Ui,
        tool: &Tool,
        shown: &Shown,
        searching: bool,
        photo: &mut PanelPhoto,
    ) -> bool {
        // What was found is always visible, without changing the layout.
        let open = searching || self.layout.is_open(tool);
        self.tool_header(ui, tool, open, searching, photo);
        if !open {
            return false;
        }
        match (&tool.content, shown) {
            (_, Shown::Only(settings)) => {
                for i in settings {
                    SETTINGS[*i].show(ui, &mut photo.values[*i]);
                }
            }
            (Content::Settings(settings), Shown::All) => {
                for i in *settings {
                    SETTINGS[*i].show(ui, &mut photo.values[*i]);
                }
            }
            (Content::WhiteBalance(settings), Shown::All) => {
                for i in *settings {
                    SETTINGS[*i].show(ui, &mut photo.values[*i]);
                }
                ui.horizontal(|ui| {
                    ui.add_enabled(false, Button::new("Pick a gray area"));
                    soon(ui);
                });
            }
            (Content::Lens(_), Shown::All) => lens_content(ui, photo),
            (Content::Crop, Shown::All) => return crop_content(ui, photo),
            (Content::Camera, Shown::All) => {
                rows(
                    ui,
                    photo,
                    |info| &info.camera,
                    "No camera data in this photo",
                );
            }
            (Content::File, Shown::All) => rows(ui, photo, |info| &info.file, ""),
            (Content::Location, Shown::All) => {
                let missing = "No location in this photo";
                rows(ui, photo, |info| &info.location, missing);
                let coordinates = photo.info.and_then(|info| info.coordinates.as_ref());
                if let Some(coordinates) = coordinates
                    && ui.button("Copy coordinates").clicked()
                {
                    ui.ctx().copy_text(coordinates.clone());
                }
            }
            (Content::Planned(sliders), Shown::All) => {
                ui.add_enabled_ui(false, |ui| planned_sliders(ui, sliders));
            }
            (Content::PlannedCurve, Shown::All) => planned_curve(ui),
            (Content::PlannedMixer, Shown::All) => planned_mixer(ui),
        }
        false
    }

    fn tool_header(
        &mut self,
        ui: &mut Ui,
        tool: &Tool,
        open: bool,
        searching: bool,
        photo: &mut PanelPhoto,
    ) {
        let arrow = (!searching).then_some(open);
        let (rect, response) = header(ui, tool.name, arrow);
        if response.clicked() && !searching {
            self.layout.open.insert(tool.name.to_owned(), !open);
        }

        let left = rect.left_center() + vec2(if searching { 0.0 } else { 18.0 }, 0.0);
        let color = if tool.is_planned() {
            theme::TEXT_DIM
        } else {
            theme::TEXT
        };
        let font = FontId::proportional(14.0);
        let painter = ui.painter();
        let mut text = painter.text(left, Align2::LEFT_CENTER, tool.name, font, color);
        if searching {
            // Shows where to find it next time.
            let at = pos2(text.right() + 6.0, left.y);
            let (tab, font) = (tool.tab.name(), FontId::proportional(11.0));
            text = painter.text(at, Align2::LEFT_CENTER, tab, font, theme::TEXT_DIM);
        }
        let edited = tool.is_edited(photo);
        if edited {
            let dot = pos2(text.right() + 8.0, left.y);
            painter.circle_filled(dot, 2.5, theme::ACCENT);
        }

        let center = rect.right_center() - vec2(10.0, 0.0);
        let favorite = self.layout.favorites.contains(tool.name);
        let (icon, hint) = match favorite {
            true => ("★", "Remove from favorites"),
            false => ("☆", "Add to favorites"),
        };
        let name = format!("{hint}: {}", tool.name);
        if icon_button(ui, center, icon, &name, hint, favorite).clicked() {
            if favorite {
                self.layout.favorites.remove(tool.name);
            } else {
                self.layout.favorites.insert(tool.name.to_owned());
            }
        }
        let center = center - vec2(26.0, 0.0);
        if tool.is_planned() {
            soon_at(ui, center - vec2(6.0, 0.0));
        } else if edited {
            let name = format!("Reset all of {}", tool.name);
            if icon_button(ui, center, "⟲", &name, &name, false).clicked() {
                tool.reset(photo);
            }
        }
    }

    fn search_field(&mut self, ui: &mut Ui) {
        Frame::new()
            .fill(theme::FIELD)
            .stroke(Stroke::new(1.0, theme::OUTLINE))
            .corner_radius(6)
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                let size = vec2(ui.available_width(), 18.0);
                let layout = Layout::right_to_left(Align::Center);
                ui.allocate_ui_with_layout(size, layout, |ui| {
                    if !self.search.is_empty()
                        && ui.small_button("✖").on_hover_text("Clear search").clicked()
                    {
                        self.search.clear();
                    }
                    let field = ui.add(
                        TextEdit::singleline(&mut self.search)
                            // Fixed, as the clear button would change it.
                            .id(Id::new("tool search"))
                            .hint_text(RichText::new("Search tools").color(theme::TEXT_DIM))
                            .frame(false)
                            .desired_width(f32::INFINITY),
                    );
                    if ui.input_mut(|i| i.consume_shortcut(&SEARCH)) {
                        field.request_focus();
                    }
                    if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                        self.search.clear();
                    }
                });
            });
    }
}

fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) {
    Frame::new()
        .fill(theme::PANEL)
        .stroke(Stroke::new(1.0, theme::OUTLINE))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui);
        });
}

/// A card above the tabs, which can be collapsed. `note` is at the right.
fn section(ui: &mut Ui, name: &str, note: &str, open: &mut bool, add: impl FnOnce(&mut Ui)) {
    card(ui, |ui| {
        let (rect, response) = header(ui, name, Some(*open));
        let left = rect.left_center() + vec2(18.0, 0.0);
        let font = FontId::proportional(14.0);
        ui.painter()
            .text(left, Align2::LEFT_CENTER, name, font, theme::TEXT);
        let (right, font) = (rect.right_center(), FontId::proportional(12.0));
        ui.painter()
            .text(right, Align2::RIGHT_CENTER, note, font, theme::TEXT_DIM);
        if response.clicked() {
            *open = !*open;
        }
        if *open {
            add(ui);
        }
    });
}

/// A row that expands or collapses what is below it. `open` is `None` if it
/// always stays open.
fn header(ui: &mut Ui, name: &str, open: Option<bool>) -> (Rect, Response) {
    let size = vec2(ui.available_width(), HEADER_HEIGHT);
    let sense = match open {
        Some(_) => Sense::click(),
        None => Sense::hover(),
    };
    let (rect, response) = ui.allocate_exact_size(size, sense);
    response.widget_info(|| match open {
        Some(open) => WidgetInfo::selected(WidgetType::CollapsingHeader, true, open, name),
        None => WidgetInfo::labeled(WidgetType::Label, true, name),
    });
    if let Some(open) = open {
        let color = if response.hovered() || response.has_focus() {
            theme::ACCENT
        } else {
            theme::TEXT_DIM
        };
        let center = rect.left_center() + vec2(5.0, 0.0);
        let points = match open {
            true => [vec2(-4.5, -2.5), vec2(4.5, -2.5), vec2(0.0, 3.0)],
            false => [vec2(-2.5, -4.5), vec2(3.0, 0.0), vec2(-2.5, 4.5)],
        };
        let points = points.map(|point| center + point).to_vec();
        let arrow = Shape::convex_polygon(points, color, Stroke::NONE);
        ui.painter().add(arrow);
    }
    (rect, response)
}

fn icon_button(
    ui: &Ui,
    center: Pos2,
    icon: &str,
    name: &str,
    hint: &str,
    active: bool,
) -> Response {
    let rect = Rect::from_center_size(center, vec2(22.0, 22.0));
    let response = ui
        .interact(
            rect,
            ui.id().with(("icon", center.x as i32)),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(hint);
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, name));
    let color = if active || response.hovered() || response.has_focus() {
        theme::ACCENT
    } else {
        theme::TEXT_DIM
    };
    let font = FontId::proportional(15.0);
    ui.painter()
        .text(center, Align2::CENTER_CENTER, icon, font, color);
    response
}

/// Marks what does not work yet.
fn soon(ui: &mut Ui) {
    let (rect, _) = ui.allocate_exact_size(vec2(36.0, 18.0), Sense::hover());
    soon_at(ui, rect.center());
}

fn soon_at(ui: &Ui, center: Pos2) {
    let rect = Rect::from_center_size(center, vec2(34.0, 16.0));
    ui.painter().rect_filled(rect, 8.0, theme::OUTLINE);
    let font = FontId::proportional(10.5);
    ui.painter()
        .text(center, Align2::CENTER_CENTER, "Soon", font, theme::TEXT_DIM);
}

fn lens_content(ui: &mut Ui, photo: &mut PanelPhoto) {
    let dim = |text: &str| RichText::new(text).color(theme::TEXT_DIM);
    let lens = match &photo.picture {
        Picture::Photo(photo) => photo.lens(),
        Picture::Thumbnail(_) => Err("Loading…"),
        Picture::Nothing => Err("No photo"),
    };
    let lens = match lens {
        Ok(lens) => lens,
        Err(reason) => {
            ui.label(dim(reason));
            return;
        }
    };
    if let Some(name) = &lens.name {
        ui.add(Label::new(dim(name)).truncate());
    }
    let distortion = lens.distortion.map(|_| lens.distortion_source);
    let database = |found: bool| found.then_some(Source::Database);
    for (setting, source) in [
        (DISTORTION_OFF, distortion),
        (CORNERS_OFF, database(lens.corners.is_some())),
        (FRINGES_OFF, database(lens.fringes.is_some())),
    ] {
        ui.horizontal(|ui| {
            ui.add_enabled_ui(source.is_some(), |ui| {
                SETTINGS[setting].show(ui, &mut photo.values[setting]);
            });
            let source = match source {
                Some(Source::Camera) => "from the camera",
                Some(Source::Database) => "from the lens database",
                None if setting == CORNERS_OFF && lens.has_bright_corners => {
                    "already done by the camera"
                }
                None => "no data",
            };
            ui.label(dim(source).size(11.0));
        });
    }
}

fn crop_content(ui: &mut Ui, photo: &PanelPhoto) -> bool {
    if let Some(size) = photo.size {
        let mut text = "Not cropped".to_owned();
        if let Some(crop) = &*photo.crop {
            let size = crop.size(size);
            text = format!("{:.0} × {:.0}", size.x, size.y);
            if crop.angle != 0.0 {
                text += &format!("  ·  {:+.2}°", crop.angle);
            }
        }
        ui.label(RichText::new(text).color(theme::TEXT_DIM));
    }
    let button = Button::new("Crop and straighten…");
    ui.add_enabled(photo.size.is_some(), button)
        .on_hover_text("R")
        .clicked()
}

fn rows(ui: &mut Ui, photo: &PanelPhoto, choose: fn(&Info) -> &Vec<Row>, missing: &str) {
    let dim = |text: &str| RichText::new(text).color(theme::TEXT_DIM);
    let Some(info) = photo.info else {
        let text = if photo.is_open {
            "Loading…"
        } else {
            "No photo"
        };
        ui.label(dim(text));
        return;
    };
    let rows = choose(info);
    if rows.is_empty() {
        ui.label(dim(missing));
        return;
    }
    Grid::new("rows")
        .num_columns(2)
        .spacing([12.0, 6.0])
        .show(ui, |ui| {
            for (name, value) in rows {
                ui.label(dim(name));
                ui.add(Label::new(value).truncate());
                ui.end_row();
            }
        });
}

fn planned_sliders(ui: &mut Ui, sliders: &[(&str, bool)]) {
    for (name, negative) in sliders {
        let start = if *negative { -100.0 } else { 0.0 };
        ui.push_id(name, |ui| {
            ui.add(SettingSlider::new(&mut 0.0, start..=100.0, name));
        });
    }
}

fn planned_curve(ui: &mut Ui) {
    ui.add_enabled_ui(false, |ui| {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, width * 0.7), Sense::hover());
        let painter = ui.painter_at(rect);
        painter.rect_filled(rect, 5.0, theme::FIELD);
        for i in 1..4 {
            let at = rect.min + rect.size() * (i as f32 / 4.0);
            painter.vline(at.x, rect.y_range(), (1.0, theme::OUTLINE));
            painter.hline(rect.x_range(), at.y, (1.0, theme::OUTLINE));
        }
        let ends = [rect.left_bottom(), rect.right_top()];
        painter.line_segment(ends, Stroke::new(2.0, theme::ACCENT));
        for t in [0.25, 0.5, 0.75] {
            painter.circle_filled(ends[0].lerp(ends[1], t), 4.0, theme::THUMB);
        }
    });
}

fn planned_mixer(ui: &mut Ui) {
    const COLORS: [Color32; 8] = [
        Color32::from_rgb(224, 72, 72),
        Color32::from_rgb(236, 142, 56),
        Color32::from_rgb(232, 210, 70),
        Color32::from_rgb(92, 184, 92),
        Color32::from_rgb(80, 196, 200),
        Color32::from_rgb(76, 122, 224),
        Color32::from_rgb(146, 92, 214),
        Color32::from_rgb(214, 84, 176),
    ];
    ui.add_enabled_ui(false, |ui| {
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
        for (i, color) in COLORS.into_iter().enumerate() {
            let x = rect.left() + width * (i as f32 + 0.5) / COLORS.len() as f32;
            let center = pos2(x, rect.center().y);
            ui.painter().circle_filled(center, 9.0, color);
            if i == 0 {
                let ring = Stroke::new(1.5, theme::THUMB);
                ui.painter().circle_stroke(center, 12.0, ring);
            }
        }
        planned_sliders(
            ui,
            &[("Hue", true), ("Saturation", true), ("Lightness", true)],
        );
    });
}
