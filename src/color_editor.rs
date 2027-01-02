//! The color editor: changes chosen ranges of colors. Contains the edits, the wheel
//! to choose the colors with, and the list of edits.

use std::sync::OnceLock;

use eframe::egui::{
    Align2, Button, Checkbox, Color32, CursorIcon, FontId, Id, Mesh, Painter, Pos2, Rect, Response,
    RichText, Sense, Shape, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};

use crate::{
    slider::{FINE, SettingSlider},
    theme,
};

/// Also in `develop.wgsl`.
pub const MAX_EDITS: usize = 30;
/// Values per edit in the shader.
pub const SHADER_VALUES: usize = 16;
/// All of them for the shader.
pub const SHADER_TABLE: usize = MAX_EDITS * SHADER_VALUES;
/// Those of them that are about the range.
pub const RANGE_VALUES: usize = 8;

/// Half a turn: borders that far away on both sides include all hues.
const ALL_HUES: f64 = 180.0;
const MIN_WIDTH: f64 = 1.0;
/// Any color can become any other one.
const MAX_HUE_SHIFT: f64 = 180.0;
const SMOOTHNESS: f64 = 50.0;
/// The range of a new edit, to both sides of the picked color.
const NEW_WIDTH: f64 = 20.0;
const NEW_DEPTH: f64 = 25.0;
/// The same for skin, in a layer that contains nothing else. Red spots belong to it, too.
const SKIN_RANGE: f64 = 45.0;
/// How bright a picked color can be, in stops from middle gray.
const MAX_LIGHT: f64 = 12.0;

/// A range of colors, and what happens to them.
///
/// Hues are angles in Oklab, in degrees. The saturation is
/// `1 - (lowest / highest)^(1 / 2.2)` of red, green and blue, from 0 to 100. Neither
/// changes when a color only gets brighter or darker, so the light tools do not move
/// colors out of the range.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorEdit {
    /// The picked color.
    pub hue: f64,
    pub saturation: f64,
    /// How far the range reaches to smaller and to greater hues.
    pub before: f64,
    pub after: f64,
    /// Range of the saturation.
    pub low: f64,
    pub high: f64,
    /// How softly the range ends, from 0 to 100.
    pub smoothness: f64,
    /// Changes all other colors instead.
    pub inverted: bool,
    pub enabled: bool,
    /// In degrees.
    pub hue_shift: f64,
    /// From -100 to 100, like the lightness.
    pub saturation_shift: f64,
    pub lightness: f64,
    /// How much all colors of the range become like the picked one, from 0 to 100.
    pub even_hue: f64,
    pub even_saturation: f64,
    pub even_lightness: f64,
    /// How bright the picked color was, in stops from middle gray.
    pub light: f64,
}

impl ColorEdit {
    /// Contains all colors, and does not change them.
    pub const WHOLE: Self = Self {
        hue: 0.0,
        saturation: 50.0,
        before: ALL_HUES,
        after: ALL_HUES,
        low: 0.0,
        high: 100.0,
        smoothness: SMOOTHNESS,
        inverted: false,
        enabled: true,
        hue_shift: 0.0,
        saturation_shift: 0.0,
        lightness: 0.0,
        even_hue: 0.0,
        even_saturation: 0.0,
        even_lightness: 0.0,
        light: 0.0,
    };

    /// A range around a color, which is linear sRGB.
    pub fn around(color: [f32; 3]) -> Self {
        let [hue, saturation] = position(color);
        let [r, g, b] = color;
        let light = (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-5) / 0.18;
        let mut edit = Self {
            hue: round(hue) % 360.0,
            saturation: round(saturation),
            light: round(f64::from(light.log2())).clamp(-MAX_LIGHT, MAX_LIGHT),
            ..Self::WHOLE
        };
        edit.reset_range();
        edit
    }

    /// The same for the typical color of skin, in a layer for it.
    pub fn around_skin(color: [f32; 3]) -> Self {
        let edit = Self::around(color);
        Self {
            before: SKIN_RANGE,
            after: SKIN_RANGE,
            low: round((edit.saturation - SKIN_RANGE).max(0.0)),
            high: round((edit.saturation + SKIN_RANGE).min(100.0)),
            ..edit
        }
    }

    /// The range a new edit has.
    fn reset_range(&mut self) {
        let width = if self.saturation < 2.0 {
            // Gray has no reliable hue.
            ALL_HUES
        } else {
            NEW_WIDTH
        };
        (self.before, self.after) = (width, width);
        self.low = round((self.saturation - NEW_DEPTH).max(0.0));
        self.high = round((self.saturation + NEW_DEPTH).min(100.0));
    }

    /// Brings values from a file into their ranges.
    pub fn limited(self) -> Self {
        let saturation = self.saturation.clamp(0.0, 100.0);
        Self {
            hue: self.hue.rem_euclid(360.0),
            saturation,
            before: self.before.clamp(MIN_WIDTH, ALL_HUES),
            after: self.after.clamp(MIN_WIDTH, ALL_HUES),
            low: self.low.clamp(0.0, saturation),
            high: self.high.clamp(saturation, 100.0),
            smoothness: self.smoothness.clamp(0.0, 100.0),
            hue_shift: self.hue_shift.clamp(-MAX_HUE_SHIFT, MAX_HUE_SHIFT),
            saturation_shift: self.saturation_shift.clamp(-100.0, 100.0),
            lightness: self.lightness.clamp(-100.0, 100.0),
            even_hue: self.even_hue.clamp(0.0, 100.0),
            even_saturation: self.even_saturation.clamp(0.0, 100.0),
            even_lightness: self.even_lightness.clamp(0.0, 100.0),
            light: self.light.clamp(-MAX_LIGHT, MAX_LIGHT),
            ..self
        }
    }

    /// For a mask, which only needs the range.
    pub fn only_range(self) -> Self {
        Self {
            inverted: false,
            enabled: true,
            hue_shift: 0.0,
            saturation_shift: 0.0,
            lightness: 0.0,
            even_hue: 0.0,
            even_saturation: 0.0,
            even_lightness: 0.0,
            light: 0.0,
            ..self.limited()
        }
    }

    /// The range for the shader.
    pub fn range_values(&self) -> [f32; RANGE_VALUES] {
        let values = self.shader_values();
        std::array::from_fn(|i| values[i])
    }

    /// How the picked color looks.
    pub fn swatch(&self) -> Color32 {
        self.swatches()[0]
    }

    fn changes_nothing(&self) -> bool {
        let shifts = [self.hue_shift, self.saturation_shift, self.lightness];
        !self.evens_out() && shifts == [0.0; 3]
    }

    fn evens_out(&self) -> bool {
        [self.even_hue, self.even_saturation, self.even_lightness] != [0.0; 3]
    }

    /// How far the range fades out: in degrees, and for the saturation. Never
    /// nothing, as hard edges would turn noise into dots.
    fn feather(&self) -> [f64; 2] {
        let degrees = 1.0 + 0.44 * self.smoothness;
        [degrees, 100.0 * 0.28 * degrees / 45.0]
    }

    /// Middle of the hues, and how far they reach from there.
    fn slice(&self) -> [f64; 2] {
        [
            self.hue + (self.after - self.before) / 2.0,
            (self.before + self.after) / 2.0,
        ]
    }

    /// How much a color belongs to the range, from 0 to 1. The same as in the shader,
    /// except for near-greys.
    fn weight(&self, [hue, saturation]: [f64; 2]) -> f64 {
        let fade = |distance: f64, feather: f64| {
            let t = (distance.max(0.0) / feather).min(1.0);
            1.0 - t * t * (3.0 - 2.0 * t)
        };
        let [middle, half] = self.slice();
        let [degrees, depth] = self.feather();
        let away = turn_between(middle, hue).abs() - half;
        let outside = (self.low - saturation).max(saturation - self.high);
        let weight = fade(away, degrees) * fade(outside, depth);
        if self.inverted { 1.0 - weight } else { weight }
    }

    /// What happens to the picked color, which is linear sRGB.
    fn apply(&self, color: [f32; 3]) -> [f32; 3] {
        let [l, a, b] = to_oklab(color);
        let (sin, cos) = (self.hue_shift.to_radians() as f32).sin_cos();
        let chroma = 1.0 + self.saturation_shift as f32 / 100.0;
        let turned = [
            l,
            (a * cos - b * sin) * chroma,
            (a * sin + b * cos) * chroma,
        ];
        let light = (1.5 * self.lightness as f32 / 100.0).exp2();
        from_oklab(turned).map(|value| value.max(0.0) * light)
    }

    /// The picked color before and after, for the screen.
    fn swatches(&self) -> [Color32; 2] {
        // Neither of them should be too bright to see the difference.
        let color = color_at(self.hue, self.saturation).map(|value| value * 0.5);
        [color, self.apply(color)].map(to_screen)
    }

    fn name(&self, names: &[(&str, Color32)]) -> String {
        let hue = |color: &Color32| {
            let linear = |value: u8| (f32::from(value) / 255.0).powf(2.2);
            position([linear(color.r()), linear(color.g()), linear(color.b())])[0]
        };
        let distance = |color: &Color32| turn_between(self.hue, hue(color)).abs();
        let closest = names
            .iter()
            .min_by(|a, b| distance(&a.1).total_cmp(&distance(&b.1)));
        let name = if self.before + self.after >= 2.0 * ALL_HUES {
            if self.high < 50.0 {
                "Pale colors"
            } else {
                "All colors"
            }
        } else {
            closest.map_or("", |(name, _)| name)
        };
        if self.inverted {
            format!("Not {}", name.to_lowercase())
        } else {
            name.to_owned()
        }
    }

    /// The changes, in short.
    fn summary(&self) -> String {
        let parts = [
            ("H", self.hue_shift),
            ("S", self.saturation_shift),
            ("L", self.lightness),
        ];
        let parts = parts.iter().filter(|(_, value)| *value != 0.0);
        let mut parts: Vec<_> = parts.map(|(n, value)| format!("{n} {value:+.0}")).collect();
        if self.evens_out() {
            parts.push("Even".to_owned());
        }
        parts.join("  ")
    }

    fn shader_values(&self) -> [f32; SHADER_VALUES] {
        let [middle, half] = self.slice();
        let [degrees, depth] = self.feather();
        // Visible as a selection even while it is turned off.
        let amount = if self.enabled { 0.01 } else { 0.0 };
        // How strong the picked color is, compared with its brightness.
        let [l, a, b] = to_oklab(color_at(self.hue, self.saturation));
        [
            middle,
            half,
            self.low / 100.0,
            self.high / 100.0,
            degrees,
            depth / 100.0,
            f64::from(u8::from(self.inverted)),
            self.hue,
            (self.hue_shift * 100.0 * amount).to_radians(),
            self.saturation_shift * amount,
            self.lightness * amount,
            f64::from(a.hypot(b) / l),
            self.even_hue * amount,
            self.even_saturation * amount,
            self.even_lightness * amount,
            self.light,
        ]
        .map(|value| value as f32)
    }
}

/// The color edits of a photo. They all start from the same colors and add up, so
/// their order does not matter.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColorEdits {
    /// The unused ones are `WHOLE`, so that equal edits are the same.
    edits: [ColorEdit; MAX_EDITS],
    count: usize,
}

impl ColorEdits {
    pub const NONE: Self = Self {
        edits: [ColorEdit::WHOLE; MAX_EDITS],
        count: 0,
    };

    pub fn get(&self) -> &[ColorEdit] {
        &self.edits[..self.count]
    }

    pub fn get_mut(&mut self) -> &mut [ColorEdit] {
        &mut self.edits[..self.count]
    }

    pub fn is_full(&self) -> bool {
        self.count == MAX_EDITS
    }

    /// Returns its index, or `None` if there are too many.
    pub fn add(&mut self, edit: ColorEdit) -> Option<usize> {
        let index = self.count;
        *self.edits.get_mut(index)? = edit;
        self.count += 1;
        Some(index)
    }

    fn remove(&mut self, index: usize) {
        self.edits[index..self.count].rotate_left(1);
        self.count -= 1;
        self.edits[self.count] = ColorEdit::WHOLE;
    }

    /// Those that matter, for the shader, and how many. `shown` is always among them;
    /// its new index is also returned.
    pub fn shader_table(
        &self,
        shown: Option<usize>,
    ) -> ([f32; SHADER_TABLE], usize, Option<usize>) {
        let mut table = [0.0; SHADER_TABLE];
        let (mut count, mut new_shown) = (0, None);
        for (i, edit) in self.get().iter().enumerate() {
            if shown == Some(i) {
                new_shown = Some(count);
            } else if !edit.enabled || edit.changes_nothing() {
                continue;
            }
            let start = count * SHADER_VALUES;
            table[start..start + SHADER_VALUES].copy_from_slice(&edit.shader_values());
            count += 1;
        }
        (table, count, new_shown)
    }
}

/// From one hue to another, between -180 and 180 degrees.
fn turn_between(from: f64, to: f64) -> f64 {
    (to - from + 180.0).rem_euclid(360.0) - 180.0
}

pub fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// The same as in `develop.wgsl`, like the next one.
pub fn to_oklab([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

pub fn from_oklab([l, a, b]: [f32; 3]) -> [f32; 3] {
    let cube = |value: f32| value * value * value;
    let long = cube(l + 0.396_337_78 * a + 0.215_803_76 * b);
    let middle = cube(l - 0.105_561_346 * a - 0.063_854_17 * b);
    let short = cube(l - 0.089_484_18 * a - 1.291_485_5 * b);
    [
        4.076_741_7 * long - 3.307_711_6 * middle + 0.230_969_94 * short,
        -1.268_438 * long + 2.609_757_4 * middle - 0.341_319_4 * short,
        -0.004_196_086_3 * long - 0.703_418_6 * middle + 1.707_614_7 * short,
    ]
}

/// Hue and saturation of a linear color, as in `ColorEdit`.
fn position(color: [f32; 3]) -> [f64; 2] {
    let [_, a, b] = to_oklab(color);
    let [low, high] = [
        color.into_iter().fold(f32::INFINITY, f32::min),
        color.into_iter().fold(0.0, f32::max),
    ];
    if high < 1e-6 || a.hypot(b) < 1e-5 {
        return [0.0; 2];
    }
    [
        f64::from(b.atan2(a).to_degrees()).rem_euclid(360.0),
        f64::from(100.0 * (1.0 - (low.max(0.0) / high).powf(1.0 / 2.2))),
    ]
}

/// The brightest color with this hue and saturation, as linear sRGB.
fn color_at(hue: f64, saturation: f64) -> [f32; 3] {
    let low = (1.0 - saturation.clamp(0.0, 100.0) as f32 / 100.0).powf(2.2);
    // All colors with this saturation, from red over green and blue back to red.
    let color = |at: f64| {
        let part = at.fract() as f32;
        let (up, down) = (low + (1.0 - low) * part, 1.0 - (1.0 - low) * part);
        match at as usize {
            0 => [1.0, up, low],
            1 => [down, 1.0, low],
            2 => [low, 1.0, up],
            3 => [low, down, 1.0],
            4 => [up, low, 1.0],
            _ => [1.0, low, down],
        }
    };
    let start = position(color(0.0))[0];
    let wanted = (hue - start).rem_euclid(360.0);
    // Their hues have the same order.
    let (mut before, mut after) = (0.0, 6.0);
    for _ in 0..20 {
        let middle = (before + after) / 2.0;
        if (position(color(middle))[0] - start).rem_euclid(360.0) < wanted {
            before = middle;
        } else {
            after = middle;
        }
    }
    color(before)
}

fn to_screen(color: [f32; 3]) -> Color32 {
    let [r, g, b] = color.map(|value| (value.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8);
    Color32::from_rgb(r, g, b)
}

/// How a picked color looks next to the pointer.
pub fn swatch(color: [f32; 3]) -> Color32 {
    let [hue, saturation] = position(color);
    let light = color.into_iter().fold(0.15, f32::max).min(1.0);
    to_screen(color_at(hue, saturation).map(|value| value * light))
}

/// What the tool needs to know, and what the user wants.
pub struct Tool<'a> {
    pub edits: &'a mut ColorEdits,
    /// Index of the edit the wheel and the sliders are for.
    pub selected: &'a mut usize,
    /// Whether the photo shows which colors that are.
    pub show_selection: &'a mut bool,
    pub picking: bool,
    /// Why no color can be picked at the moment.
    pub problem: Option<&'static str>,
    /// To name the edits after.
    pub names: &'a [(&'static str, Color32)],
    /// Whether the layer is for skin.
    pub has_skin: bool,
}

/// What the user wants to pick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Pick {
    /// Start or stop clicking a color in the photo.
    Click,
    /// The typical color of the skin in the layer.
    Skin,
}

impl Tool<'_> {
    pub fn ui(self, ui: &mut Ui) -> Option<Pick> {
        let dim = |text: &str| RichText::new(text).color(theme::text_dim()).size(11.0);
        let full = self.edits.is_full();
        let count = self.edits.count;
        *self.selected = (*self.selected).min(count.saturating_sub(1));

        let mut pick = None;
        ui.horizontal_wrapped(|ui| {
            let mut button = |ui: &mut Ui, button: Button, hint: &str, wanted: Pick| {
                let button = ui
                    .add_enabled(self.problem.is_none(), button)
                    .on_hover_text(hint)
                    .on_disabled_hover_text(self.problem.unwrap_or_default());
                if button.clicked() {
                    pick = Some(wanted);
                }
            };
            let click = Button::new("Pick color").selected(self.picking);
            button(ui, click, "Click a color in the photo (P)", Pick::Click);
            if self.has_skin {
                let hint = "Start with the typical color of the skin in this layer";
                button(ui, Button::new("Pick skin"), hint, Pick::Skin);
            }
            let add = Button::new("Add all colors");
            if ui
                .add_enabled(!full, add)
                .on_hover_text("Start with a range that contains everything")
                .clicked()
                && let Some(index) = self.edits.add(ColorEdit::WHOLE)
            {
                *self.selected = index;
            }
        });
        // Always one line, so that the wheel does not move.
        ui.label(dim(&if self.picking {
            "Click the photo. Shift-click picks several colors.".to_owned()
        } else if count == 0 {
            "Pick a color to change it and similar ones".to_owned()
        } else {
            format!("{count} of {MAX_EDITS} color edits")
        }));
        let Some(edit) = self.edits.get_mut().get_mut(*self.selected) else {
            return pick;
        };

        range_ui(ui, edit, |ui, edit| {
            let toggle = |ui: &mut Ui, on: &mut bool, name: &str, hint: &str| {
                let button = ui.add(Button::new(name).selected(*on)).on_hover_text(hint);
                if button.clicked() {
                    *on = !*on;
                }
            };
            let hint = "Change all other colors instead";
            toggle(ui, &mut edit.inverted, "Invert", hint);
            let hint = "Shows all other colors in gray";
            toggle(ui, self.show_selection, "Show selection", hint);
        });

        ui.separator();
        let hues: [_; 13] = std::array::from_fn(|i| {
            Self::track_color(edit, MAX_HUE_SHIFT * (i as f64 / 6.0 - 1.0))
        });
        let limits = -MAX_HUE_SHIFT..=MAX_HUE_SHIFT;
        let slider = SettingSlider::new(&mut edit.hue_shift, limits, "Hue");
        ui.add(slider.colors(hues));
        // The others start from the new hue.
        let own = Self::track_color(edit, edit.hue_shift);
        let gray = Color32::from_gray(128);
        let slider = SettingSlider::new(&mut edit.saturation_shift, -100.0..=100.0, "Saturation");
        ui.add(slider.colors([gray, gray.lerp_to_gamma(own, 0.5), own]));
        let slider = SettingSlider::new(&mut edit.lightness, -100.0..=100.0, "Lightness");
        ui.add(slider.colors([
            own.lerp_to_gamma(Color32::BLACK, 0.5),
            own,
            own.lerp_to_gamma(Color32::WHITE, 0.5),
        ]));

        ui.separator();
        ui.label(dim("Make all colors of the range more like the picked one"));
        for (value, name) in [
            (&mut edit.even_hue, "Even hue"),
            (&mut edit.even_saturation, "Even saturation"),
            (&mut edit.even_lightness, "Even lightness"),
        ] {
            ui.add(SettingSlider::new(value, 0.0..=100.0, name));
        }

        ui.separator();
        let mut removed = None;
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 2.0;
            for (i, edit) in self.edits.get_mut().iter_mut().enumerate() {
                let row = ui.push_id(i, |ui| row(ui, edit, self.names, *self.selected == i));
                match row.inner {
                    Some(Row::Select) => *self.selected = i,
                    Some(Row::Remove) => removed = Some(i),
                    None => {}
                }
            }
        });
        if let Some(index) = removed {
            self.edits.remove(index);
            if *self.selected > index {
                *self.selected -= 1;
            }
        }
        pick
    }

    fn track_color(edit: &ColorEdit, turn: f64) -> Color32 {
        // Also for pale colors, the tracks should show the direction.
        let color = color_at(edit.hue + turn, edit.saturation.max(40.0));
        to_screen(color.map(|value| value * 0.7))
    }
}

enum Row {
    Select,
    Remove,
}

/// One entry of the list.
fn row(
    ui: &mut Ui,
    edit: &mut ColorEdit,
    names: &[(&str, Color32)],
    is_selected: bool,
) -> Option<Row> {
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 28.0), Sense::click());
    let name = edit.name(names);
    response.widget_info(|| {
        let label = format!("Color edit: {name}");
        WidgetInfo::selected(WidgetType::SelectableLabel, true, is_selected, label)
    });
    if is_selected {
        ui.painter()
            .rect_filled(rect, 5.0, theme::accent().gamma_multiply(0.22));
    } else if response.hovered() || response.has_focus() {
        ui.painter().rect_filled(rect, 5.0, theme::outline());
    }

    let checkbox = Rect::from_center_size(rect.left_center() + vec2(14.0, 0.0), vec2(20.0, 20.0));
    ui.put(checkbox, Checkbox::without_text(&mut edit.enabled))
        .on_hover_text("Turn this edit on or off");
    let opacity = if edit.enabled { 1.0 } else { 0.4 };
    for (i, color) in edit.swatches().into_iter().enumerate() {
        let left_top = rect.left_top() + vec2(30.0 + 16.0 * i as f32, 6.0);
        let swatch = Rect::from_min_size(left_top, vec2(16.0, 16.0));
        ui.painter()
            .rect_filled(swatch, 0.0, color.gamma_multiply(opacity));
    }
    let text = |at: Pos2, align: Align2, text: String, size: f32, color: Color32| {
        let (font, color) = (FontId::proportional(size), color.gamma_multiply(opacity));
        ui.painter().text(at, align, text, font, color);
    };
    let left = rect.left_center() + vec2(70.0, 0.0);
    text(left, Align2::LEFT_CENTER, name.clone(), 13.0, theme::text());
    let right = rect.right_center() - vec2(28.0, 0.0);
    text(
        right,
        Align2::RIGHT_CENTER,
        edit.summary(),
        11.0,
        theme::text_dim(),
    );

    let center = rect.right_center() - vec2(13.0, 0.0);
    let remove = ui
        .interact(
            Rect::from_center_size(center, vec2(22.0, 22.0)),
            ui.id().with("remove"),
            Sense::click(),
        )
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text("Remove");
    let label = format!("Remove color edit: {name}");
    remove.widget_info(|| WidgetInfo::labeled(WidgetType::Button, true, &label));
    let color = if remove.hovered() || remove.has_focus() {
        theme::accent()
    } else {
        theme::text_dim()
    };
    for side in [-1.0, 1.0] {
        let reach = vec2(3.5, 3.5 * side);
        let line = [center - reach, center + reach];
        ui.painter().line_segment(line, Stroke::new(1.5_f32, color));
    }
    if remove.clicked() {
        Some(Row::Remove)
    } else {
        response.clicked().then_some(Row::Select)
    }
}

/// What can be dragged on the wheel.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Handle {
    Before,
    After,
    Low,
    High,
    /// The picked color, together with the whole range.
    Middle,
}

/// While something is being dragged.
#[derive(Clone, Copy)]
struct Drag {
    handle: Handle,
    /// Where it would be without limits, so that slow drags are not lost.
    raw: Pos2,
    start: ColorEdit,
}

impl Drag {
    /// Applies a new position of the handle.
    fn apply(&mut self, edit: &mut ColorEdit, [hue, saturation]: [f64; 2]) {
        let saturation = saturation.clamp(0.0, 100.0);
        // From the picked color to the pointer, up to a whole turn. Beyond the
        // opposite color, it is closer to one of the ends.
        let width = |turn: f64| {
            let turn = turn.rem_euclid(360.0);
            if turn > 270.0 { 0.0 } else { turn }
        };
        let is_whole = edit.before == ALL_HUES && edit.after == ALL_HUES;
        // Both borders are at the same place then, and the first move decides.
        self.handle = match self.handle {
            Handle::Before if is_whole && width(edit.hue - hue) > ALL_HUES => Handle::After,
            Handle::After if is_whole && width(hue - edit.hue) > ALL_HUES => Handle::Before,
            handle => handle,
        };
        let limit = |width: f64| round(width.clamp(MIN_WIDTH, ALL_HUES));
        match self.handle {
            Handle::Before => edit.before = limit(width(edit.hue - hue)),
            Handle::After => edit.after = limit(width(hue - edit.hue)),
            Handle::Low => edit.low = round(saturation).min(edit.saturation),
            Handle::High => edit.high = round(saturation).max(edit.saturation),
            Handle::Middle => {
                edit.hue = round(hue) % 360.0;
                edit.saturation = round(saturation);
                let by = edit.saturation - self.start.saturation;
                if self.start.low > 0.0 || self.start.high < 100.0 {
                    edit.low = round((self.start.low + by).clamp(0.0, 100.0));
                    edit.high = round((self.start.high + by).clamp(0.0, 100.0));
                }
            }
        }
    }
}

/// Where a color wheel is on the screen.
#[derive(Clone, Copy)]
pub struct Place {
    pub center: Pos2,
    pub radius: f32,
}

impl Place {
    pub fn at(self, hue: f64, saturation: f64) -> Pos2 {
        let (sin, cos) = (hue.to_radians() as f32).sin_cos();
        self.center + vec2(cos, -sin) * (saturation as f32 / 100.0 * self.radius)
    }

    pub fn position(self, at: Pos2) -> [f64; 2] {
        let from_center = at - self.center;
        [
            f64::from((-from_center.y).atan2(from_center.x).to_degrees()).rem_euclid(360.0),
            f64::from(100.0 * from_center.length() / self.radius),
        ]
    }

    fn handles(self, edit: &ColorEdit) -> [(Handle, Pos2); 5] {
        let depth = (edit.low + edit.high) / 2.0;
        let [middle, _] = edit.slice();
        [
            (Handle::Middle, self.at(edit.hue, edit.saturation)),
            (Handle::Before, self.at(edit.hue - edit.before, depth)),
            (Handle::After, self.at(edit.hue + edit.after, depth)),
            (Handle::Low, self.at(middle, edit.low)),
            (Handle::High, self.at(middle, edit.high)),
        ]
    }

    /// What is below the pointer: a handle, a border, or the range itself.
    fn find(self, edit: &ColorEdit, pointer: Pos2) -> Option<Handle> {
        const REACH: f32 = 11.0;
        const BORDER: f32 = 5.0;
        let handles = self.handles(edit);
        let distance = |(_, at): &(Handle, Pos2)| at.distance(pointer);
        let closest = handles
            .iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))?;
        if distance(closest) <= REACH {
            return Some(closest.0);
        }
        let [hue, saturation] = self.position(pointer);
        if saturation > 100.0 + f64::from(BORDER / self.radius) * 100.0 {
            return None;
        }
        let [middle, half] = edit.slice();
        let turn = turn_between(middle, hue);
        // Distances to the borders on the screen; positive ones are outside.
        let from_center = pointer.distance(self.center);
        let across = (turn.abs() - half).to_radians() as f32 * from_center;
        let pixels = |by: f64| by as f32 / 100.0 * self.radius;
        let inside = pixels(edit.low - saturation);
        let beyond = pixels(saturation - edit.high);
        if across.max(inside).max(beyond) > BORDER {
            None
        } else if half < ALL_HUES && across.abs() <= BORDER {
            Some(if turn < 0.0 {
                Handle::Before
            } else {
                Handle::After
            })
        } else if inside.abs() <= BORDER {
            Some(Handle::Low)
        } else if beyond.abs() <= BORDER {
            Some(Handle::High)
        } else {
            Some(Handle::Middle)
        }
    }

    /// A border around a range of hues and saturations.
    fn outline(self, [middle, half]: [f64; 2], low: f64, high: f64) -> Vec<Vec<Pos2>> {
        let half = half.min(ALL_HUES);
        let steps = (half / 1.5).ceil().max(2.0) as i32;
        let arc = |saturation: f64| {
            (-steps..=steps)
                .map(|i| self.at(middle + half * f64::from(i) / f64::from(steps), saturation))
                .collect::<Vec<_>>()
        };
        let (inner, mut outer) = (arc(low), arc(high));
        if half >= ALL_HUES {
            return vec![inner, outer];
        }
        outer.extend(inner.into_iter().rev());
        outer.push(outer[0]);
        vec![outer]
    }
}

const RINGS: usize = 20;
const SPOKES: usize = 120;

/// The colors of the wheel at the corners of its mesh, from the middle outwards.
fn wheel_colors() -> &'static [Color32] {
    static COLORS: OnceLock<Vec<Color32>> = OnceLock::new();
    COLORS.get_or_init(|| {
        let mut colors = Vec::with_capacity((RINGS + 1) * SPOKES);
        for ring in 0..=RINGS {
            for spoke in 0..SPOKES {
                let [hue, saturation] = on_wheel(ring, spoke);
                colors.push(to_screen(color_at(hue, saturation).map(|v| v * 0.8)));
            }
        }
        colors
    })
}

fn on_wheel(ring: usize, spoke: usize) -> [f64; 2] {
    [
        360.0 * spoke as f64 / SPOKES as f64,
        100.0 * ring as f64 / RINGS as f64,
    ]
}

/// Paints all colors. `change` gets the hue and saturation of each one, and how it looks.
pub fn paint_wheel(painter: &Painter, place: Place, change: impl Fn([f64; 2], Color32) -> Color32) {
    let mut mesh = Mesh::default();
    for (i, color) in wheel_colors().iter().enumerate() {
        let at = on_wheel(i / SPOKES, i % SPOKES);
        mesh.colored_vertex(place.at(at[0], at[1]), change(at, *color));
    }
    for ring in 0..RINGS {
        for spoke in 0..SPOKES {
            let corner = |ring: usize, spoke: usize| (ring * SPOKES + spoke % SPOKES) as u32;
            let (a, b) = (corner(ring, spoke), corner(ring, spoke + 1));
            let (c, d) = (corner(ring + 1, spoke), corner(ring + 1, spoke + 1));
            mesh.add_triangle(a, b, c);
            mesh.add_triangle(b, c, d);
        }
    }
    painter.add(mesh);
    let rim = Stroke::new(1.5_f32, theme::outline());
    painter.circle_stroke(place.center, place.radius, rim);
}

/// The wheel and what else there is to choose a range of colors, also for masks. `buttons`
/// adds more of them.
pub fn range_ui(ui: &mut Ui, edit: &mut ColorEdit, buttons: impl FnOnce(&mut Ui, &mut ColorEdit)) {
    wheel(ui, edit);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        let all = edit.low == 0.0 && edit.high == 100.0;
        if ui
            .add_enabled(!all, Button::new("All saturations"))
            .on_hover_text("Select from gray to the strongest colors")
            .clicked()
        {
            (edit.low, edit.high) = (0.0, 100.0);
        }
        buttons(ui, edit);
    });
    let slider = SettingSlider::new(&mut edit.smoothness, 0.0..=100.0, "Smoothness");
    ui.add(slider.default(SMOOTHNESS));
}

/// All colors, with those outside of the range dimmed.
fn wheel(ui: &mut Ui, edit: &mut ColorEdit) -> Response {
    const HANDLE: f32 = 4.5;
    let width = ui.available_width();
    let size = vec2(width, width.min(212.0));
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let place = Place {
        center: rect.center(),
        radius: size.y / 2.0 - 6.0,
    };
    let id = ui.id().with("color wheel");
    let square = Rect::from_center_size(rect.center(), Vec2::splat(size.y));
    let response = ui.interact(square, id, Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, "Color wheel"));
    drag(ui, &response, id, place, edit);

    let dragged: Option<Drag> = ui.data(|d| d.get_temp(id));
    let hot = match dragged {
        Some(drag) => Some(drag.handle),
        None => response.hover_pos().and_then(|at| place.find(edit, at)),
    };
    let response = match (dragged, hot) {
        (Some(_), _) => response.on_hover_cursor(CursorIcon::Grabbing),
        (None, Some(_)) => response.on_hover_cursor(CursorIcon::Grab),
        (None, None) => response,
    };

    let painter = ui.painter_at(rect);
    let dimmed = theme::panel();
    paint_wheel(&painter, place, |at, color| {
        dimmed.lerp_to_gamma(color, 0.2 + 0.8 * edit.weight(at) as f32)
    });

    let line = theme::thumb();
    let [middle, half] = edit.slice();
    let [degrees, depth] = edit.feather();
    let (low, high) = ((edit.low - depth).max(0.0), (edit.high + depth).min(100.0));
    let faint = Stroke::new(1.0_f32, line.gamma_multiply(0.6));
    for points in place.outline([middle, half + degrees], low, high) {
        painter.extend(Shape::dashed_line(&points, faint, 3.0, 3.0));
    }
    for points in place.outline([middle, half], edit.low, edit.high) {
        painter.add(Shape::line(points, Stroke::new(1.5_f32, line)));
    }

    // Where the picked color goes.
    let color = color_at(edit.hue, edit.saturation).map(|value| value * 0.5);
    let own = place.at(edit.hue, edit.saturation);
    if !edit.inverted && (edit.hue_shift != 0.0 || edit.saturation_shift != 0.0) {
        let result = edit.apply(color);
        let [hue, saturation] = position(result);
        let at = place.at(hue, saturation);
        painter.line_segment([own, at], Stroke::new(1.0_f32, line));
        painter.circle(at, 3.5, to_screen(result), Stroke::new(1.0_f32, line));
    }
    for (handle, at) in place.handles(edit).into_iter().rev() {
        let grown = if hot == Some(handle) { 1.5 } else { 0.0 };
        if handle == Handle::Middle {
            let stroke = Stroke::new(2.0_f32, line);
            painter.circle(at, HANDLE + 1.0 + grown, to_screen(color), stroke);
        } else {
            let stroke = Stroke::new(1.5_f32, theme::panel());
            painter.circle(at, HANDLE + grown, line, stroke);
        }
    }

    let text = format!(
        "Hue {:.0}° (-{:.0} +{:.0})  ·  Saturation {:.0} ({:.0} to {:.0})",
        edit.hue, edit.before, edit.after, edit.saturation, edit.low, edit.high
    );
    ui.vertical_centered(|ui| {
        ui.label(RichText::new(text).size(11.0).color(theme::text_dim()));
    });
    response
}

fn drag(ui: &Ui, response: &Response, id: Id, place: Place, edit: &mut ColorEdit) {
    if response.double_clicked()
        && let Some(pointer) = response.interact_pointer_pos()
        && place.find(edit, pointer).is_some()
    {
        edit.reset_range();
    }
    if !response.is_pointer_button_down_on() {
        ui.data_mut(|d| d.remove::<Drag>(id));
        return;
    }
    let (pressed, delta, fine) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.delta(),
            i.modifiers.shift,
        )
    });
    if pressed {
        let found = response.interact_pointer_pos().and_then(|pointer| {
            let handle = place.find(edit, pointer)?;
            let handles = place.handles(edit);
            let (_, at) = handles.into_iter().find(|(other, _)| *other == handle)?;
            // Borders jump to the pointer less when they are grabbed elsewhere.
            let raw = match handle {
                Handle::Middle => at,
                _ if at.distance(pointer) > 11.0 => pointer,
                _ => at,
            };
            Some(Drag {
                handle,
                raw,
                start: *edit,
            })
        });
        ui.data_mut(|d| match found {
            Some(drag) => d.insert_temp(id, drag),
            None => d.remove::<Drag>(id),
        });
    } else if delta != Vec2::ZERO
        && let Some(mut drag) = ui.data(|d| d.get_temp::<Drag>(id))
    {
        drag.raw += delta * if fine { FINE as f32 } else { 1.0 };
        drag.apply(edit, place.position(drag.raw));
        ui.data_mut(|d| d.insert_temp(id, drag));
    }
}

/// Next to the pointer while picking.
pub fn paint_picker(ui: &Ui, pointer: Pos2, color: Option<Color32>) {
    let Some(color) = color else {
        return;
    };
    let rect = Rect::from_min_size(pos2(pointer.x + 14.0, pointer.y - 42.0), vec2(28.0, 28.0));
    let painter = ui.painter();
    painter.rect_filled(rect.expand(2.0), 7.0, Color32::from_black_alpha(160));
    let stroke = Stroke::new(1.5_f32, Color32::WHITE);
    painter.rect(rect, 5.0, color, stroke, StrokeKind::Inside);
}

#[cfg(test)]
mod tests {
    use super::*;

    const ORANGE: [f32; 3] = [0.6, 0.25, 0.08];

    #[test]
    fn brightness_does_not_move_colors() {
        for color in [ORANGE, [0.01, 0.4, 0.3], [0.2, 0.19, 0.5]] {
            let [hue, saturation] = position(color);
            for light in [0.05, 0.5, 20.0] {
                let [other_hue, other_saturation] = position(color.map(|v| v * light));
                assert!(turn_between(hue, other_hue).abs() < 0.01);
                assert!((saturation - other_saturation).abs() < 0.01);
            }
        }
        assert_eq!(position([0.0; 3]), [0.0; 2]);
        assert!(position([0.3; 3])[1] < 0.1);
    }

    #[test]
    fn the_wheel_has_the_colors_it_says() {
        for hue in (0..360).step_by(7).map(f64::from) {
            for saturation in [5.0, 30.0, 75.0, 98.0] {
                let [found, depth] = position(color_at(hue, saturation));
                assert!(turn_between(hue, found).abs() < 0.3, "{hue}: {found}");
                assert!((depth - saturation).abs() < 0.1, "{saturation}: {depth}");
            }
        }
    }

    #[test]
    fn ranges_fade_out_and_work_across_the_first_hue() {
        let edit = ColorEdit {
            hue: 5.0,
            saturation: 50.0,
            before: 20.0,
            after: 10.0,
            low: 30.0,
            high: 70.0,
            ..ColorEdit::WHOLE
        };
        for inside in [346.0, 0.0, 14.0] {
            assert_eq!(edit.weight([inside, 50.0]), 1.0, "{inside}");
        }
        for outside in [300.0, 60.0, 180.0] {
            assert_eq!(edit.weight([outside, 50.0]), 0.0, "{outside}");
        }
        // Halfway through the feather, which is 23 degrees wide.
        assert!((edit.weight([15.0 + 11.5, 50.0]) - 0.5).abs() < 1e-6);
        assert!((edit.weight([345.0 - 11.5, 50.0]) - 0.5).abs() < 1e-6);
        assert_eq!(edit.weight([0.0, 10.0]), 0.0);
        let part = edit.weight([0.0, 25.0]);
        assert!(part > 0.0 && part < 1.0, "{part}");
        let inverted = ColorEdit {
            inverted: true,
            ..edit
        };
        assert_eq!(inverted.weight([0.0, 50.0]), 0.0);
        assert_eq!(inverted.weight([180.0, 50.0]), 1.0);
        for hue in [0.0, 90.0, 181.0] {
            assert_eq!(ColorEdit::WHOLE.weight([hue, 0.0]), 1.0);
        }
    }

    #[test]
    fn picked_colors_are_in_their_range() {
        for color in [ORANGE, [0.18; 3], [0.0; 3], [0.0, 0.0, 1.0]] {
            let edit = ColorEdit::around(color);
            assert_eq!(edit.weight([edit.hue, edit.saturation]), 1.0, "{edit:?}");
            assert_eq!(edit, edit.limited());
        }
        let gray = ColorEdit::around([0.18; 3]);
        assert_eq!(gray.weight([123.0, 0.0]), 1.0, "any hue: {gray:?}");
    }

    #[test]
    fn dragging_changes_the_range_within_its_limits() {
        let start = ColorEdit::around(ORANGE);
        let moved = |handle: Handle, to: [f64; 2]| {
            let mut edit = start;
            let mut drag = Drag {
                handle,
                raw: Pos2::ZERO,
                start,
            };
            drag.apply(&mut edit, to);
            assert_eq!(edit, edit.limited(), "{handle:?} {to:?}");
            edit
        };
        let (hue, saturation) = (start.hue, start.saturation);
        assert_eq!(moved(Handle::Before, [hue - 50.0, 9.0]).before, 50.0);
        assert_eq!(moved(Handle::After, [hue + 50.0, 9.0]).after, 50.0);
        // Not past the picked color, nor around to the other side.
        assert_eq!(moved(Handle::Before, [hue + 10.0, 9.0]).before, MIN_WIDTH);
        assert_eq!(moved(Handle::After, [hue + 200.0, 9.0]).after, ALL_HUES);
        assert_eq!(moved(Handle::Low, [0.0, 99.0]).low, saturation);
        assert_eq!(moved(Handle::High, [0.0, 150.0]).high, 100.0);
        let far = moved(Handle::Middle, [200.0, 100.0]);
        assert_eq!((far.hue, far.saturation, far.high), (200.0, 100.0, 100.0));
        assert_eq!(far.before, start.before);

        // With all hues, both borders are at the same place.
        for (handle, to) in [(Handle::Before, 190.0), (Handle::After, 170.0)] {
            let mut edit = ColorEdit::WHOLE;
            let mut drag = Drag {
                handle,
                raw: Pos2::ZERO,
                start: edit,
            };
            drag.apply(&mut edit, [to, 50.0]);
            assert_eq!(edit.before + edit.after, 350.0, "{handle:?}");
            drag.apply(&mut edit, [if to > 180.0 { 200.0 } else { 160.0 }, 50.0]);
            assert_eq!(edit.before + edit.after, 340.0, "{handle:?}");
        }
    }

    #[test]
    fn edits_are_added_and_removed() {
        let mut edits = ColorEdits::NONE;
        for i in 0..MAX_EDITS {
            let edit = ColorEdit {
                lightness: i as f64,
                ..ColorEdit::WHOLE
            };
            assert_eq!(edits.add(edit), Some(i));
        }
        assert_eq!(edits.add(ColorEdit::WHOLE), None);
        edits.get_mut()[2].enabled = false;
        // Neither the one without changes nor the one that is off.
        assert_eq!(edits.shader_table(None).1, MAX_EDITS - 2);
        let (_, count, shown) = edits.shader_table(Some(2));
        assert_eq!((count, shown), (MAX_EDITS - 1, Some(1)));
        for _ in 1..MAX_EDITS {
            edits.remove(0);
        }
        assert_eq!(edits.get()[0].lightness, (MAX_EDITS - 1) as f64);
        edits.remove(0);
        assert_eq!(edits, ColorEdits::NONE);
    }
}
