//! The editing tools and the panel that lists them.
//!
//! To add a slider: add an entry to `TOOLS`, and use its value in `develop.wgsl`.
//! Its name is also used in sidecar files, so renaming a tool loses saved edits.

use eframe::egui::{
    Align, Frame, Id, Key, KeyboardShortcut, Layout, Margin, Modifiers, RichText, ScrollArea,
    Stroke, TextEdit, Ui, vec2,
};

use crate::{slider::SettingSlider, theme};

const SEARCH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Light,
    Color,
}

impl Tab {
    const ALL: [Self; 2] = [Self::Light, Self::Color];

    fn name(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Color => "Color",
        }
    }
}

pub struct Tool {
    pub name: &'static str,
    /// Further words the search finds it by, in lower case.
    keywords: &'static str,
    tab: Tab,
    unit: &'static str,
    /// The slider ranges from minus this to plus this; 0 is neutral.
    limit: f64,
    step: f64,
    decimals: usize,
    /// Converts the slider value to the shader value.
    scale: f64,
}

impl Tool {
    /// A slider from -100 to 100, which the shader sees as -1 to 1.
    const fn percent(name: &'static str, tab: Tab, keywords: &'static str) -> Self {
        Self {
            name,
            keywords,
            tab,
            unit: "",
            limit: 100.0,
            step: 1.0,
            decimals: 0,
            scale: 0.01,
        }
    }

    /// Name in sidecar files.
    pub fn key(&self) -> String {
        self.name.to_lowercase()
    }

    /// Brings a value from a file into the slider's range.
    pub fn clamp(&self, value: f64) -> f64 {
        value.clamp(-self.limit, self.limit)
    }

    fn matches(&self, search: &str) -> bool {
        let text = format!("{} {} {}", self.name, self.tab.name(), self.keywords).to_lowercase();
        search
            .to_lowercase()
            .split_whitespace()
            .all(|word| text.contains(word))
    }
}

/// The order must match the constants in `develop.wgsl`.
pub const TOOLS: [Tool; 9] = [
    Tool {
        name: "Exposure",
        keywords: "brightness ev stops",
        tab: Tab::Light,
        unit: "EV",
        limit: 5.0,
        step: 0.1,
        decimals: 2,
        scale: 1.0,
    },
    Tool::percent("Brightness", Tab::Light, "midtones gamma"),
    Tool::percent("Contrast", Tab::Light, "tone"),
    Tool::percent("Highlights", Tab::Light, "bright recovery tone"),
    Tool::percent("Shadows", Tab::Light, "dark fill tone"),
    Tool::percent("Temperature", Tab::Color, "white balance warm cold wb"),
    Tool::percent("Tint", Tab::Color, "white balance green magenta wb"),
    Tool::percent("Vibrance", Tab::Color, "saturation colour"),
    Tool::percent("Saturation", Tab::Color, "vibrance colour"),
];

/// One slider value per tool; all zero is the unedited photo.
pub type Values = [f64; TOOLS.len()];

pub fn shader_values(values: &Values) -> [f32; TOOLS.len()] {
    std::array::from_fn(|i| (values[i] * TOOLS[i].scale) as f32)
}

pub struct ToolsPanel {
    pub tab: Tab,
    pub search: String,
}

impl Default for ToolsPanel {
    fn default() -> Self {
        Self {
            tab: Tab::Light,
            search: String::new(),
        }
    }
}

impl ToolsPanel {
    pub fn ui(&mut self, ui: &mut Ui, values: &mut Values) {
        ui.spacing_mut().item_spacing.y = 10.0;
        self.search_field(ui);

        let searching = !self.search.trim().is_empty();
        if !searching {
            ui.horizontal(|ui| {
                for tab in Tab::ALL {
                    let edited = TOOLS
                        .iter()
                        .zip(values.iter())
                        .any(|(tool, value)| tool.tab == tab && *value != 0.0);
                    let name = if edited {
                        format!("{} •", tab.name())
                    } else {
                        tab.name().to_owned()
                    };
                    if ui.selectable_label(self.tab == tab, name).clicked() {
                        self.tab = tab;
                    }
                }
            });
        }

        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let mut found = false;
            Frame::new()
                .fill(theme::PANEL)
                .stroke(Stroke::new(1.0, theme::OUTLINE))
                .corner_radius(10)
                .inner_margin(Margin::symmetric(14, 12))
                .show(ui, |ui| {
                    ui.set_min_width(ui.available_width());
                    for (tool, value) in TOOLS.iter().zip(values) {
                        let shown = if searching {
                            tool.matches(&self.search)
                        } else {
                            tool.tab == self.tab
                        };
                        if shown {
                            found = true;
                            // Keeps the slider's state when others are filtered out.
                            ui.push_id(tool.name, |ui| {
                                ui.add(
                                    SettingSlider::new(value, -tool.limit..=tool.limit, tool.name)
                                        .unit(tool.unit)
                                        .step(tool.step)
                                        .decimals(tool.decimals),
                                );
                            });
                        }
                    }
                    if !found {
                        ui.label(RichText::new("No matching tools").color(theme::TEXT_DIM));
                    }
                });
            ui.vertical_centered(|ui| {
                let hint = "Shift-drag for fine control  ·  Double-click to reset";
                ui.label(RichText::new(hint).size(11.0).color(theme::TEXT_DIM));
            });
        });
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
