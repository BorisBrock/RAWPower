//! The editing tools and the panel that lists them.
//!
//! A tool is a group of settings that belong together. To add a slider: add an
//! entry to `SETTINGS`, use its value in `develop.wgsl`, and list it in `TOOLS`.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs, io,
    ops::{Index, IndexMut},
    path::{Path, PathBuf},
    slice::SliceIndex,
};

use eframe::egui::{
    Align, Align2, Button, Color32, CursorIcon, FontId, Frame, Grid, Id, Key, KeyboardShortcut,
    Label, Layout, Margin, Modifiers, Pos2, ProgressBar, Rect, Response, RichText, ScrollArea,
    Sense, Shape, Stroke, TextEdit, Ui, UiBuilder, Vec2, WidgetInfo, WidgetType, pos2, vec2,
};
use serde_json::{Value, json};

use crate::{
    color_editor::{self, ColorEdits, Pick},
    crop::{Crop, CropTool},
    curve::{self, Curve, Curves, End},
    denoise::{Method, Status},
    glide::Glide,
    gpu::GpuPhoto,
    grading,
    heal::Spots,
    histogram::{self, Clipping, Counts},
    info::{Info, Row},
    jpeg,
    layers::{
        self, Added, BACKGROUND, Choice, Clicks, LayerId, Layers, List, Painting, Picks, Stack,
    },
    lens::Source,
    lut::{LutName, Luts},
    picker::Picking,
    slider::SettingSlider,
    smart::{self, Smart},
    symbols::Symbol,
    theme,
};

const SEARCH: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::F);
const HEADER_HEIGHT: f32 = 24.0;
/// Of the whole panel, with the rail.
pub const WIDTH: f32 = 380.0;
pub const MIN_WIDTH: f32 = 326.0;
/// Between the contents and the edges of the panel.
pub const MARGIN: f32 = 12.0;
/// Of the tabs at the edge of the window.
pub const RAIL_WIDTH: f32 = 56.0;
const TAB_HEIGHT: f32 = 52.0;
/// How much faster than the fingers on a touchpad the tools move. Less than for the photos, as
/// it would be easy to miss a slider.
const SCROLL_SPEED: f32 = 2.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Tab {
    Favorites,
    Light,
    Color,
    Detail,
    Effects,
    Shape,
    Info,
}

impl Tab {
    const ALL: [Self; 7] = [
        Self::Favorites,
        Self::Light,
        Self::Color,
        Self::Detail,
        Self::Effects,
        Self::Shape,
        Self::Info,
    ];

    fn name(self) -> &'static str {
        match self {
            Self::Favorites => "Favorites",
            Self::Light => "Light",
            Self::Color => "Color",
            Self::Detail => "Detail",
            Self::Effects => "Effects",
            Self::Shape => "Shape",
            Self::Info => "Info",
        }
    }

    fn symbol(self) -> Symbol {
        match self {
            Self::Favorites => Symbol::Star,
            Self::Light => Symbol::Light,
            Self::Color => Symbol::Color,
            Self::Detail => Symbol::Detail,
            Self::Effects => Symbol::Effects,
            Self::Shape => Symbol::Shape,
            Self::Info => Symbol::Info,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Slider,
    /// A checkbox that is on at 0 and off at 1.
    Correction,
    /// A checkbox that is off at 0 and on at 1.
    Effect,
    /// One of several, by its number.
    Choice,
    /// Hue or strength of a color, which are chosen together on a wheel.
    Wheel,
}

/// Something the user can change, whose value is saved with the photo.
pub struct Setting {
    /// Name in sidecar files; changing it loses saved edits.
    pub key: &'static str,
    pub name: &'static str,
    /// Further words the search finds it by, in lower case.
    keywords: &'static str,
    unit: &'static str,
    /// The slider ranges from `lowest` to `limit`; 0 is neutral.
    lowest: f64,
    limit: f64,
    step: f64,
    decimals: usize,
    /// Converts the slider value to the shader value.
    scale: f64,
    pub kind: Kind,
    /// Colors along the slider, which show what it does.
    track: Option<Track>,
}

enum Track {
    /// For its left end, middle and right end.
    Three([Color32; 3]),
    /// Any number, evenly spaced.
    Many(&'static [Color32]),
}

impl Setting {
    /// A slider from -100 to 100, which the shader sees as -1 to 1.
    const fn percent(key: &'static str, name: &'static str, keywords: &'static str) -> Self {
        Self {
            key,
            name,
            keywords,
            unit: "",
            lowest: -100.0,
            limit: 100.0,
            step: 1.0,
            decimals: 0,
            scale: 0.01,
            kind: Kind::Slider,
            track: None,
        }
    }

    const fn track(self, colors: &'static [Color32]) -> Self {
        Self {
            track: Some(Track::Many(colors)),
            ..self
        }
    }

    /// The color mixer's sliders for one of the `MIXER_COLORS`.
    const fn hue(
        key: &'static str,
        name: &'static str,
        keywords: &'static str,
        color: usize,
    ) -> Self {
        const COUNT: usize = MIXER_COLORS.len();
        let next = MIXER_COLORS[(color + 1) % COUNT].1;
        let previous = MIXER_COLORS[(color + COUNT - 1) % COUNT].1;
        let own = MIXER_COLORS[color].1;
        Self {
            // The ends are halfway to the neighbors.
            track: Some(Track::Three([blend(own, previous), own, blend(own, next)])),
            ..Self::percent(key, name, keywords)
        }
    }

    const fn chroma(
        key: &'static str,
        name: &'static str,
        keywords: &'static str,
        color: usize,
    ) -> Self {
        Self {
            track: Some(Track::Three(paler_to_stronger(MIXER_COLORS[color].1))),
            ..Self::percent(key, name, keywords)
        }
    }

    const fn lightness(
        key: &'static str,
        name: &'static str,
        keywords: &'static str,
        color: usize,
    ) -> Self {
        Self {
            track: Some(Track::Three(darker_to_brighter(MIXER_COLORS[color].1))),
            ..Self::percent(key, name, keywords)
        }
    }

    /// A slider from 0 to 100, which the shader sees as 0 to 1.
    const fn amount(key: &'static str, name: &'static str, keywords: &'static str) -> Self {
        Self {
            lowest: 0.0,
            ..Self::percent(key, name, keywords)
        }
    }

    /// Something that is on until the user turns it off.
    const fn switch(key: &'static str, name: &'static str, keywords: &'static str) -> Self {
        Self {
            lowest: 0.0,
            limit: 1.0,
            scale: 1.0,
            kind: Kind::Correction,
            ..Self::percent(key, name, keywords)
        }
    }

    /// Something that is off until the user turns it on.
    const fn effect(key: &'static str, name: &'static str, keywords: &'static str) -> Self {
        Self {
            kind: Kind::Effect,
            ..Self::switch(key, name, keywords)
        }
    }

    /// One of `count` possibilities, of which the first one is neutral.
    const fn choice(key: &'static str, name: &'static str, count: usize) -> Self {
        Self {
            limit: (count - 1) as f64,
            kind: Kind::Choice,
            ..Self::switch(key, name, "")
        }
    }

    /// How bright one of the `MIXER_COLORS` is in black and white.
    const fn brightness(key: &'static str, keywords: &'static str, color: usize) -> Self {
        let (name, own) = MIXER_COLORS[color];
        Self {
            track: Some(Track::Three([Color32::BLACK, own, Color32::WHITE])),
            ..Self::percent(key, name, keywords)
        }
    }

    /// The direction of a color on a wheel, in degrees.
    const fn wheel_hue(key: &'static str, name: &'static str) -> Self {
        Self {
            limit: 360.0,
            scale: 1.0,
            ..Self::wheel_strength(key, name)
        }
    }

    /// How far it is from the middle of the wheel.
    const fn wheel_strength(key: &'static str, name: &'static str) -> Self {
        Self {
            kind: Kind::Wheel,
            ..Self::amount(key, name, "")
        }
    }

    /// Turns a value from a file into one that is possible here.
    pub fn clamp(&self, value: f64) -> f64 {
        let value = value.clamp(self.lowest, self.limit);
        match self.kind {
            Kind::Slider | Kind::Wheel => value,
            _ => value.round(),
        }
    }

    /// What is wrong with a value, for AI agents.
    pub fn problem(&self, value: f64) -> Option<String> {
        let Self {
            key, lowest, limit, ..
        } = self;
        if !(*lowest..=*limit).contains(&value) {
            return Some(format!("“{key}” must be from {lowest} to {limit}"));
        }
        (self.clamp(value) != value).then(|| format!("“{key}” must be a whole number"))
    }

    /// One line for AI agents.
    fn describe(&self) -> String {
        let Self {
            key,
            name,
            lowest,
            limit,
            unit,
            ..
        } = self;
        let choices = || FILTERS.iter().enumerate();
        let range = match self.kind {
            Kind::Correction => "0 = corrected (default), 1 = not corrected".to_owned(),
            Kind::Effect => "0 = off, 1 = on".to_owned(),
            Kind::Choice => {
                let choices: Vec<_> = choices().map(|(i, f)| format!("{i} = {}", f.0)).collect();
                choices.join(", ")
            }
            Kind::Wheel if *limit == 360.0 => "0 to 360 degrees, 0 = red, 120 = green".to_owned(),
            _ => format!("{lowest} to {limit} {unit}").trim_end().to_owned(),
        };
        let note = AGENT_NOTES.iter().find(|(other, _)| other == key);
        let note = note.map_or(String::new(), |(_, note)| format!(". {note}"));
        format!("- {key}: {name}, {range}{note}")
    }

    fn show(&self, ui: &mut Ui, value: &mut f64) {
        self.show_with(ui, value, self.unit);
    }

    /// `unit` is what to show next to the name.
    fn show_with(&self, ui: &mut Ui, value: &mut f64, unit: &str) {
        let colors = match &self.track {
            Some(Track::Three(colors)) => Some(&colors[..]),
            Some(Track::Many(colors)) => Some(*colors),
            None => None,
        };
        self.show_colored(ui, value, unit, colors, 0.0);
    }

    /// `colors` are those of the track, and `start` is what resetting it returns to.
    fn show_colored(
        &self,
        ui: &mut Ui,
        value: &mut f64,
        unit: &str,
        colors: Option<&[Color32]>,
        start: f64,
    ) {
        if matches!(self.kind, Kind::Correction | Kind::Effect) {
            let on_at_zero = self.kind == Kind::Correction;
            let mut on = (*value == 0.0) == on_at_zero;
            if ui.checkbox(&mut on, self.name).changed() {
                *value = if on == on_at_zero { 0.0 } else { 1.0 };
            }
            return;
        }
        // Keeps the slider's state when others are filtered out.
        ui.push_id(self.key, |ui| {
            let mut slider = SettingSlider::new(value, self.lowest..=self.limit, self.name)
                .unit(unit)
                .step(self.step)
                .decimals(self.decimals)
                .default(start);
            if let Some(colors) = colors {
                slider = slider.colors(colors);
            }
            ui.add(slider);
        });
    }
}

const fn blend(a: Color32, b: Color32) -> Color32 {
    const fn middle(a: u8, b: u8) -> u8 {
        ((a as u16 + b as u16) / 2) as u8
    }
    Color32::from_rgb(
        middle(a.r(), b.r()),
        middle(a.g(), b.g()),
        middle(a.b(), b.b()),
    )
}

/// Tracks for the saturation and the lightness of a color.
const fn paler_to_stronger(color: Color32) -> [Color32; 3] {
    let gray = Color32::from_gray(128);
    [gray, blend(gray, color), color]
}

const fn darker_to_brighter(color: Color32) -> [Color32; 3] {
    [
        blend(color, Color32::BLACK),
        color,
        blend(color, Color32::WHITE),
    ]
}

/// The colors of the mixer. Their hues are also in `develop.wgsl`.
const MIXER_COLORS: [(&str, Color32); 8] = [
    ("Red", Color32::from_rgb(224, 72, 72)),
    ("Orange", Color32::from_rgb(236, 142, 56)),
    ("Yellow", Color32::from_rgb(232, 210, 70)),
    ("Green", Color32::from_rgb(92, 184, 92)),
    ("Aqua", Color32::from_rgb(80, 196, 200)),
    ("Blue", Color32::from_rgb(76, 122, 224)),
    ("Purple", Color32::from_rgb(146, 92, 214)),
    ("Magenta", Color32::from_rgb(214, 84, 176)),
];
/// What the white balance does to gray, but stronger, as it would be hard to see.
const COLDER_TO_WARMER: [Color32; 3] = [
    Color32::from_rgb(51, 119, 210),
    Color32::from_gray(128),
    Color32::from_rgb(222, 146, 48),
];
const GREEN_TO_MAGENTA: [Color32; 3] = [
    Color32::from_rgb(72, 170, 84),
    Color32::from_gray(128),
    Color32::from_rgb(200, 76, 168),
];
/// All colors, as the slider changes all of them, and stronger to the right.
const GRAY_TO_COLORFUL: [Color32; 7] = [
    Color32::from_gray(128),
    Color32::from_rgb(142, 122, 122),
    Color32::from_rgb(158, 150, 104),
    Color32::from_rgb(100, 164, 104),
    Color32::from_rgb(78, 168, 180),
    Color32::from_rgb(92, 106, 222),
    Color32::from_rgb(224, 60, 130),
];
/// Colored glass in front of black and white film. How much each one lets through
/// is in `develop.wgsl`.
const FILTERS: [(&str, &str, Color32); 6] = [
    ("None", "No filter", Color32::from_gray(138)),
    ("Yellow", "Yellow filter", MIXER_COLORS[2].1),
    ("Orange", "Orange filter", MIXER_COLORS[1].1),
    ("Red", "Red filter", MIXER_COLORS[0].1),
    ("Green", "Green filter", MIXER_COLORS[3].1),
    ("Blue", "Blue filter", MIXER_COLORS[5].1),
];
/// What the tone curves are for, in the order of `Curves`.
const CURVE_COLORS: [(&str, Color32); 4] = [
    ("All colors", Color32::from_gray(160)),
    MIXER_COLORS[0],
    MIXER_COLORS[3],
    MIXER_COLORS[5],
];
/// Hue, saturation and lightness.
const SLIDERS_PER_COLOR: usize = 3;

pub const EXPOSURE: usize = 0;
pub const BRIGHTNESS: usize = 1;
pub const CONTRAST: usize = 2;
pub const HIGHLIGHTS: usize = 3;
pub const SHADOWS: usize = 4;
pub const TEMPERATURE: usize = 5;
pub const TINT: usize = 6;
pub const VIBRANCE: usize = 7;
pub const SATURATION: usize = 8;
pub const WHITES: usize = 9;
pub const BLACKS: usize = 10;
pub const VIGNETTE: usize = 11;
pub const DISTORTION_OFF: usize = 12;
const CORNERS_OFF: usize = 13;
pub const FRINGES_OFF: usize = 14;
pub const DENOISE: usize = 15;
/// The first of the color mixer, which has three for each of its colors.
pub const MIXER: usize = 16;
pub const SHARPENING: usize = 40;
pub const CLARITY: usize = 41;
pub const DEHAZE: usize = 42;
pub const BLACK_WHITE: usize = 43;
pub const FILTER: usize = 44;
/// The first of the brightness in black and white, one for each color of the mixer.
pub const BRIGHTNESSES: usize = 45;
/// The first of the color grading, which has three for each of its wheels.
pub const GRADING: usize = 53;
const GRADING_BLENDING: usize = 65;
const GRADING_BALANCE: usize = 66;
const VIGNETTE_SIZE: usize = 67;
const VIGNETTE_SOFTNESS: usize = 68;
pub const GRAIN: usize = 69;
pub const GRAIN_SIZE: usize = 70;
pub const LUT_STRENGTH: usize = 71;
pub const TEXTURE: usize = 72;
pub const GLOW: usize = 73;
pub const TONE_MAPPING: usize = 74;
pub const TONE_DETAIL: usize = 75;
pub const SMOOTHNESS: usize = 76;
pub const SMOOTH_SIZE: usize = 77;
pub const WRINKLES: usize = 78;
pub const DEFRINGE: usize = 79;
pub const REDNESS: usize = 80;
/// Without the network. Only the one of the background counts.
pub const DENOISE_CLASSIC: usize = 81;
/// Only in layers for dark circles.
pub const DARK_CIRCLES: usize = 82;
/// The user's own correction of the lens, on top of the automatic one.
pub const MANUAL_DISTORTION: usize = 83;
const MANUAL_CORNERS: usize = 84;
const MANUAL_CORNERS_SIZE: usize = 85;
pub const MANUAL_RED: usize = 86;
pub const MANUAL_BLUE: usize = 87;
const MANUAL_LENS: [usize; 5] = [
    MANUAL_DISTORTION,
    MANUAL_CORNERS,
    MANUAL_CORNERS_SIZE,
    MANUAL_RED,
    MANUAL_BLUE,
];
/// What `SHARPENING` starts with for RAW photos, which are soft, as the sensor has a filter
/// against moiré.
pub const RAW_SHARPENING: f64 = 50.0;
/// The size of a face without `SMOOTH_SIZE`, as a part of the long edge of the photo, and how many
/// times larger it is at the end of the slider. Also in the shader.
const FACE: f64 = 0.25;
const FACE_RANGE: f64 = 8.0;
const GRADING_SETTINGS: [usize; 14] = [
    53,
    54,
    55,
    56,
    57,
    58,
    59,
    60,
    61,
    62,
    63,
    64,
    GRADING_BLENDING,
    GRADING_BALANCE,
];
const BLACK_WHITE_SETTINGS: [usize; 2 + MIXER_COLORS.len()] =
    [BLACK_WHITE, FILTER, 45, 46, 47, 48, 49, 50, 51, 52];
const MIXER_SETTINGS: [usize; MIXER_COLORS.len() * SLIDERS_PER_COLOR] = {
    let mut settings = [MIXER; MIXER_COLORS.len() * SLIDERS_PER_COLOR];
    let mut i = 0;
    while i < settings.len() {
        settings[i] += i;
        i += 1;
    }
    settings
};
/// The tone mapping of new HDR photos.
pub const NEW_HDR: f64 = 75.0;
/// What the button sets it to.
pub const DENOISE_FULLY: f64 = 100.0;

/// The order must match the constants above and in `develop.wgsl`.
pub const SETTINGS: [Setting; 88] = [
    Setting {
        key: "exposure",
        name: "Exposure",
        keywords: "brightness ev stops too dark too bright underexposed overexposed",
        unit: "EV",
        lowest: -5.0,
        limit: 5.0,
        step: 0.1,
        decimals: 2,
        scale: 1.0,
        kind: Kind::Slider,
        track: None,
    },
    Setting::percent("brightness", "Brightness", "midtones gamma too dark"),
    Setting::percent("contrast", "Contrast", "flat dull"),
    Setting::percent("highlights", "Highlights", "bright recovery sky"),
    Setting::percent("shadows", "Shadows", "too dark fill"),
    Setting::percent("temperature", "Temperature", "warm cold yellow orange blue")
        .track(&COLDER_TO_WARMER),
    Setting::percent("tint", "Tint", "green magenta pink").track(&GREEN_TO_MAGENTA),
    Setting::percent("vibrance", "Vibrance", "saturation dull pale").track(&GRAY_TO_COLORFUL),
    Setting::percent("saturation", "Saturation", "vibrance").track(&GRAY_TO_COLORFUL),
    Setting::percent("whites", "Whites", "white point bright"),
    Setting::percent("blacks", "Blacks", "black point dark"),
    Setting::percent("vignette", "Amount", "strength"),
    Setting::switch("distortion_off", "Distortion", "barrel pincushion bent"),
    Setting::switch("corners_off", "Dark corners", "vignetting vignette"),
    Setting::switch(
        "fringes_off",
        "Color fringes",
        "colour purple green edges ca",
    ),
    Setting::amount("denoise", "Amount", "strength"),
    Setting::hue("red_hue", "Red hue", "lips", 0),
    Setting::chroma("red_saturation", "Red saturation", "lips", 0),
    Setting::lightness("red_lightness", "Red lightness", "lips", 0),
    Setting::hue("orange_hue", "Orange hue", "skin faces", 1),
    Setting::chroma("orange_saturation", "Orange saturation", "skin faces", 1),
    Setting::lightness("orange_lightness", "Orange lightness", "skin faces", 1),
    Setting::hue("yellow_hue", "Yellow hue", "leaves sun", 2),
    Setting::chroma("yellow_saturation", "Yellow saturation", "leaves sun", 2),
    Setting::lightness("yellow_lightness", "Yellow lightness", "leaves sun", 2),
    Setting::hue("green_hue", "Green hue", "grass trees leaves plants", 3),
    Setting::chroma(
        "green_saturation",
        "Green saturation",
        "grass trees leaves plants",
        3,
    ),
    Setting::lightness(
        "green_lightness",
        "Green lightness",
        "grass trees leaves plants",
        3,
    ),
    Setting::hue("aqua_hue", "Aqua hue", "cyan turquoise sea water", 4),
    Setting::chroma(
        "aqua_saturation",
        "Aqua saturation",
        "cyan turquoise sea water",
        4,
    ),
    Setting::lightness(
        "aqua_lightness",
        "Aqua lightness",
        "cyan turquoise sea water",
        4,
    ),
    Setting::hue("blue_hue", "Blue hue", "sky water", 5),
    Setting::chroma("blue_saturation", "Blue saturation", "sky water", 5),
    Setting::lightness("blue_lightness", "Blue lightness", "sky water", 5),
    Setting::hue("purple_hue", "Purple hue", "violet", 6),
    Setting::chroma("purple_saturation", "Purple saturation", "violet", 6),
    Setting::lightness("purple_lightness", "Purple lightness", "violet", 6),
    Setting::hue("magenta_hue", "Magenta hue", "pink flowers", 7),
    Setting::chroma(
        "magenta_saturation",
        "Magenta saturation",
        "pink flowers",
        7,
    ),
    Setting::lightness("magenta_lightness", "Magenta lightness", "pink flowers", 7),
    Setting::amount("sharpening", "Amount", "strength"),
    Setting::percent("clarity", "Clarity", "flat dull soft skin"),
    Setting::percent("dehaze", "Dehaze", "remove add flat dull"),
    Setting::effect("black_white", "Convert to black and white", ""),
    Setting::choice("black_white_filter", "Filter", FILTERS.len()),
    Setting::brightness("black_white_red", "lips", 0),
    Setting::brightness("black_white_orange", "skin faces", 1),
    Setting::brightness("black_white_yellow", "leaves sun", 2),
    Setting::brightness("black_white_green", "grass trees leaves plants", 3),
    Setting::brightness("black_white_aqua", "cyan turquoise sea water", 4),
    Setting::brightness("black_white_blue", "sky water", 5),
    Setting::brightness("black_white_purple", "violet", 6),
    Setting::brightness("black_white_magenta", "pink flowers", 7),
    Setting::wheel_hue("grading_shadows_hue", "Hue of the shadows"),
    Setting::wheel_strength("grading_shadows_strength", "Strength of the shadows"),
    Setting::percent("grading_shadows_lightness", "Lightness of the shadows", ""),
    Setting::wheel_hue("grading_midtones_hue", "Hue of the midtones"),
    Setting::wheel_strength("grading_midtones_strength", "Strength of the midtones"),
    Setting::percent(
        "grading_midtones_lightness",
        "Lightness of the midtones",
        "",
    ),
    Setting::wheel_hue("grading_highlights_hue", "Hue of the highlights"),
    Setting::wheel_strength("grading_highlights_strength", "Strength of the highlights"),
    Setting::percent(
        "grading_highlights_lightness",
        "Lightness of the highlights",
        "",
    ),
    Setting::wheel_hue("grading_photo_hue", "Hue of the whole photo"),
    Setting::wheel_strength("grading_photo_strength", "Strength of the whole photo"),
    Setting::percent(
        "grading_photo_lightness",
        "Lightness of the whole photo",
        "",
    ),
    Setting::percent("grading_blending", "Blending", "soft overlap"),
    Setting::percent("grading_balance", "Balance", ""),
    Setting::percent("vignette_size", "Size", "midpoint"),
    Setting::percent("vignette_softness", "Softness", "feather edge"),
    Setting::amount("grain", "Amount", "strength"),
    Setting::percent("grain_size", "Size", "coarseness fine"),
    Setting::amount("lut_strength", "Amount", "strength opacity intensity"),
    Setting::percent(
        "texture",
        "Texture",
        "skin smooth soft pores wrinkles fine details",
    ),
    Setting::amount("glow", "Amount", "strength intensity"),
    Setting::amount("tone_mapping", "Amount", "strength compress range"),
    Setting::percent("tone_mapping_detail", "Details", "local contrast structure"),
    Setting::amount(
        "smoothness",
        "Smoothness",
        "face portrait blotches even natural soft",
    ),
    Setting::percent("smoothness_size", "Face size", "scale"),
    Setting::amount(
        "wrinkles",
        "Soften wrinkles",
        "face portrait lines folds age younger forehead eyes",
    ),
    Setting::amount(
        "defringe",
        "Purple",
        "remove fringing chromatic aberration ca violet halo edges branches",
    ),
    Setting::amount(
        "redness",
        "Reduce redness",
        "face portrait red skin pimples acne rosacea couperose blotches spots cheeks nose",
    ),
    Setting::effect("denoise_classic", "Noise reduction without AI", ""),
    Setting::amount(
        "dark_circles",
        "Brighten dark circles",
        "face portrait eyes bags rings shadows below under tired",
    ),
    Setting::percent(
        "manual_distortion",
        "Distortion",
        "manual barrel pincushion bent",
    ),
    Setting::percent(
        "manual_corners",
        "Corner brightness",
        "manual dark vignetting vignette",
    ),
    Setting::percent(
        "manual_corners_size",
        "Corner size",
        "manual dark vignetting vignette midpoint",
    ),
    Setting::percent(
        "manual_red_fringes",
        "Red / cyan fringes",
        "manual color colour green edges ca",
    ),
    Setting::percent(
        "manual_blue_fringes",
        "Blue / yellow fringes",
        "manual color colour purple edges ca",
    ),
];

/// What the tools do to a photo, except for its crop. The settings can be accessed
/// by their index.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Values {
    /// One value per setting; zero changes nothing.
    pub settings: [f64; SETTINGS.len()],
    pub curves: Curves,
    pub color_edits: ColorEdits,
    /// Only for the whole photo.
    pub lut: Option<LutName>,
}

impl Values {
    /// With its full effect, unless the user has already chosen how strong it is.
    pub fn set_lut(&mut self, lut: Option<LutName>) {
        self.lut = lut;
        match lut {
            None => self[LUT_STRENGTH] = 0.0,
            Some(_) if self[LUT_STRENGTH] == 0.0 => self[LUT_STRENGTH] = 100.0,
            Some(_) => {}
        }
    }

    /// For looking at the unedited photo, with everything in the same place.
    pub fn only_distortion(&self) -> Self {
        let mut values = UNEDITED;
        for setting in [DISTORTION_OFF, MANUAL_DISTORTION] {
            values[setting] = self[setting];
        }
        values
    }

    pub fn denoise_method(&self) -> Method {
        match self[DENOISE_CLASSIC] == 0.0 {
            true => Method::Ai,
            false => Method::Classic,
        }
    }

    pub fn set_denoise_method(&mut self, method: Method) {
        self[DENOISE_CLASSIC] = f64::from(u8::from(method == Method::Classic));
    }
}

pub const UNEDITED: Values = Values {
    settings: [0.0; SETTINGS.len()],
    curves: curve::UNEDITED,
    color_edits: ColorEdits::NONE,
    lut: None,
};

/// What a photo starts with. Layers and JPEGs start with `UNEDITED`.
pub fn unedited(photo: &Path) -> Values {
    let mut values = UNEDITED;
    if !jpeg::is_jpeg(photo) {
        values[SHARPENING] = RAW_SHARPENING;
    }
    values
}

impl<I: SliceIndex<[f64]>> Index<I> for Values {
    type Output = I::Output;

    fn index(&self, index: I) -> &I::Output {
        &self.settings[index]
    }
}

impl<I: SliceIndex<[f64]>> IndexMut<I> for Values {
    fn index_mut(&mut self, index: I) -> &mut I::Output {
        &mut self.settings[index]
    }
}

/// `SMOOTH_SIZE` for a face, which only the app sets. The size is a part of the long edge of the photo.
pub fn smooth_size(face: f32) -> f64 {
    let size = 100.0 * (f64::from(face.max(1e-6)) / FACE).log(FACE_RANGE);
    size.round().clamp(-100.0, 100.0)
}

pub fn shader_values(values: &Values) -> [f32; SETTINGS.len()] {
    std::array::from_fn(|i| (values[i] * SETTINGS[i].scale) as f32)
}

/// Tools the photo is shown without, to see their effect. Their edits stay.
#[derive(Clone, Default, PartialEq, Debug)]
pub struct Hidden {
    /// By layer and name, with the values from when it was hidden: changing them
    /// shows the tool again.
    tools: BTreeMap<(LayerId, &'static str), Values>,
}

impl Hidden {
    /// In the order of the panel.
    fn tools(&self, layer: LayerId, values: &Values) -> impl Iterator<Item = &'static Tool> {
        TOOLS
            .iter()
            .filter(move |tool| self.contains(layer, tool, values))
    }

    fn contains(&self, layer: LayerId, tool: &Tool, values: &Values) -> bool {
        let hidden = self.tools.get(&(layer, tool.name));
        hidden.is_some_and(|old| tool.is_same(old, values))
    }

    fn toggle(&mut self, layer: LayerId, tool: &Tool, values: &Values) {
        if self.contains(layer, tool, values) {
            self.tools.remove(&(layer, tool.name));
        } else {
            self.tools.insert((layer, tool.name), *values);
        }
    }

    /// Forgets tools that have changed, so that undo does not hide them again.
    pub fn update(&mut self, stack: &Stack) {
        self.tools.retain(|(layer, name), old| {
            let tool = TOOLS.iter().find(|tool| tool.name == *name);
            let values = stack.values(*layer);
            tool.zip(values)
                .is_some_and(|(tool, values)| tool.is_same(old, values))
        });
    }

    pub fn clear(&mut self) {
        self.tools.clear();
    }

    /// The values to show the photo with.
    pub fn apply(&self, stack: &Stack) -> Stack {
        let mut shown = stack.clone();
        for tool in self.tools(BACKGROUND, &stack.background) {
            tool.clear(&mut shown.background);
        }
        for layer in stack.layers.get() {
            for tool in self.tools(layer.id, &layer.values) {
                shown
                    .layers
                    .change(layer.id, |layer| tool.clear(&mut layer.values));
            }
        }
        shown
    }

    /// Tells what is missing in the photo; `None` if nothing is.
    pub fn message(&self, stack: &Stack) -> Option<String> {
        let background = self
            .tools(BACKGROUND, &stack.background)
            .map(|tool| tool.name.to_owned());
        let layers = stack.layers.get().iter().flat_map(|layer| {
            let name = |tool: &Tool| format!("{} of “{}”", tool.name, layer.name);
            self.tools(layer.id, &layer.values).map(name)
        });
        let names: Vec<String> = background.chain(layers).collect();
        match &names[..] {
            [] => None,
            [name] => Some(format!("Without {name}")),
            [first, second] => Some(format!("Without {first} and {second}")),
            _ => Some(format!("Without {} tools", names.len())),
        }
    }
}

/// What a tool shows below its name.
enum Content {
    /// Indices in `SETTINGS`.
    Settings(&'static [usize]),
    WhiteBalance(&'static [usize]),
    Lens(&'static [usize]),
    Denoise(&'static [usize]),
    Mixer(&'static [usize]),
    BlackWhite(&'static [usize]),
    Grading(&'static [usize]),
    Lut(&'static [usize]),
    Skin(&'static [usize]),
    Curve,
    ColorEditor,
    Crop,
    Retouch,
    Camera,
    File,
    Location,
    Perspective,
}

struct Tool {
    /// Also used in the file with the layout of the panel.
    name: &'static str,
    /// Further words the search finds all of it by, in lower case.
    keywords: &'static str,
    tab: Tab,
    /// Whether it is expanded until the user changes that. Only if most photos need it,
    /// or if it is just a short text and a button.
    open: bool,
    content: Content,
    /// What it is for, if the name does not say it all. Shown when pointing at it.
    hint: &'static str,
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
            hint: "",
        }
    }

    const fn hint(self, hint: &'static str) -> Self {
        Self { hint, ..self }
    }

    fn settings(&self) -> &'static [usize] {
        match self.content {
            Content::Settings(settings)
            | Content::Skin(settings)
            | Content::WhiteBalance(settings)
            | Content::Lens(settings)
            | Content::Denoise(settings)
            | Content::Mixer(settings)
            | Content::BlackWhite(settings)
            | Content::Grading(settings)
            | Content::Lut(settings) => settings,
            _ => &[],
        }
    }

    /// Whether it only works for the whole photo, and not for a layer.
    fn is_for_whole_photo(&self) -> bool {
        matches!(
            self.content,
            Content::Lens(_)
                | Content::Lut(_)
                | Content::Crop
                | Content::Perspective
                | Content::Retouch
        ) || self.settings().contains(&VIGNETTE)
            || self.settings().contains(&GLOW)
            || self.settings().contains(&GRAIN)
    }

    /// Whether both have the same edits of this tool.
    fn is_same(&self, a: &Values, b: &Values) -> bool {
        match self.content {
            Content::Curve => a.curves == b.curves,
            Content::ColorEditor => a.color_edits == b.color_edits,
            Content::Lut(_) if a.lut != b.lut => false,
            // The method changes nothing on its own.
            Content::Denoise(_) if a[DENOISE] == 0.0 && b[DENOISE] == 0.0 => true,
            _ => self.settings().iter().all(|i| a[*i] == b[*i]),
        }
    }

    /// Removes the edits of this tool.
    fn clear(&self, values: &mut Values) {
        match self.content {
            Content::Curve => values.curves = curve::UNEDITED,
            Content::ColorEditor => values.color_edits = ColorEdits::NONE,
            Content::Lut(_) => values.lut = None,
            _ => {}
        }
        for i in self.settings() {
            values[*i] = 0.0;
        }
    }

    /// Replaces the edits of this tool with those of other values.
    fn copy(&self, from: &Values, to: &mut Values) {
        match self.content {
            Content::Curve => to.curves = from.curves,
            Content::ColorEditor => to.color_edits = from.color_edits,
            Content::Lut(_) => to.lut = from.lut,
            _ => {}
        }
        for i in self.settings() {
            to[*i] = from[*i];
        }
    }

    fn is_edited(&self, photo: &PanelPhoto) -> bool {
        match self.content {
            Content::Crop => photo.crop.is_some(),
            Content::Perspective => {
                (photo.crop.as_ref()).is_some_and(|crop| !crop.perspective.is_unused())
            }
            Content::Retouch => !photo.retouch.is_empty(),
            // The other values are kept for when it is turned on again.
            Content::BlackWhite(_) => photo.values[BLACK_WHITE] != 0.0,
            _ => !self.is_same(photo.values, &photo.start()),
        }
    }

    fn reset(&self, photo: &mut PanelPhoto) {
        if matches!(self.content, Content::Crop) {
            *photo.crop = None;
        }
        if matches!(self.content, Content::Perspective) {
            *photo.crop = photo.size.and_then(|size| {
                // The frame may have to change.
                let mut tool = CropTool::new(size, *photo.crop);
                tool.clear_perspective();
                tool.crop()
            });
        }
        if matches!(self.content, Content::Retouch) {
            *photo.retouch = Spots::default();
        }
        let method = photo.values[DENOISE_CLASSIC];
        self.copy(&photo.start(), photo.values);
        if matches!(self.content, Content::Denoise(_)) {
            // Layers may still need it.
            photo.values[DENOISE_CLASSIC] = method;
        }
    }

    /// What a search shows of it; `None` if nothing.
    fn search(&self, search: &str) -> Option<Shown> {
        let own = format!("{} {} {}", self.name, self.tab.name(), self.keywords);
        if matches(&own, search) {
            return Some(Shown::All);
        }
        let found = self.settings().iter().copied().filter(|i| {
            let setting = &SETTINGS[*i];
            let text = format!("{own} {} {}", setting.name, setting.keywords);
            matches(&text, search)
        });
        let found: Vec<usize> = found.collect();
        match self.content {
            _ if found.is_empty() => None,
            // Its sliders do nothing without the checkbox.
            Content::BlackWhite(_) => Some(Shown::All),
            // Hue and strength have no sliders.
            Content::Grading(_) => Some(Shown::All),
            // Its slider only appears with a LUT.
            Content::Lut(_) => Some(Shown::All),
            // Its slider needs the method.
            Content::Denoise(_) => Some(Shown::All),
            _ => Some(Shown::Only(found)),
        }
    }
}

enum Shown {
    All,
    /// Indices in `SETTINGS`.
    Only(Vec<usize>),
}

const WHITE_BALANCE: &str = "White balance";
const COLOR_EDITOR: &str = "Color editor";
const VIBRANCE_AND_SATURATION: &str = "Vibrance & saturation";
/// Tools that had another name in earlier versions, which may be in the file with the
/// layout of the panel.
const RENAMED: [(&str, &str); 5] = [
    ("Color", VIBRANCE_AND_SATURATION),
    ("Black and white", "Black & white"),
    ("Clarity & haze", "Texture, clarity & haze"),
    ("Smooth skin", "Skin smoothing"),
    ("Purple fringes", "Defringe"),
];

const TOOLS: [Tool; 25] = [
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
        // Not the names of the colors, as for the mixer.
        "gradation contrast s-curve points channels matte faded levels",
        Content::Curve,
    ),
    Tool::new(
        "Tone mapping",
        Tab::Light,
        false,
        "hdr dynamic range compress contrast bright dark merge",
        Content::Settings(&[TONE_MAPPING, TONE_DETAIL]),
    )
    .hint("Makes very bright and very dark areas visible at the same time"),
    // First what is wrong with all colors, then with some of them, and then the look.
    Tool::new(
        WHITE_BALANCE,
        Tab::Color,
        true,
        "wb colour cast neutral grey pick picker eyedropper pipette",
        Content::WhiteBalance(&[TEMPERATURE, TINT]),
    )
    .hint("Corrects the color of the light, so that white is white"),
    Tool::new(
        VIBRANCE_AND_SATURATION,
        Tab::Color,
        true,
        "colour",
        Content::Settings(&[VIBRANCE, SATURATION]),
    )
    .hint("Makes all colors stronger or paler"),
    Tool::new(
        "Color mixer",
        Tab::Color,
        false,
        // Not the names of the colors, to find just their sliders.
        "colour hsl hue saturation lightness luminance",
        Content::Mixer(&MIXER_SETTINGS),
    )
    .hint("Quickly changes one of eight basic colors, such as all blues"),
    Tool::new(
        COLOR_EDITOR,
        Tab::Color,
        false,
        "colour range pick picker eyedropper pipette wheel replace selective advanced",
        Content::ColorEditor,
    )
    .hint("Changes exactly the colors that you pick in the photo"),
    Tool::new(
        "Black & white",
        Tab::Color,
        false,
        "and b&w bw monochrome grayscale greyscale gray grey film",
        Content::BlackWhite(&BLACK_WHITE_SETTINGS),
    )
    .hint("Removes the colors, and controls how bright each one becomes"),
    Tool::new(
        "Color grading",
        Tab::Color,
        false,
        "colour wheel look mood cinematic teal orange split toning tint sepia",
        Content::Grading(&GRADING_SETTINGS),
    )
    .hint("Gives the photo a look, by tinting its shadows, midtones and highlights"),
    Tool::new(
        "Texture, clarity & haze",
        Tab::Detail,
        true,
        "dehaze fog mist local contrast structure",
        Content::Settings(&[TEXTURE, CLARITY, DEHAZE]),
    ),
    Tool::new(
        "Noise reduction",
        Tab::Detail,
        true,
        "denoise noisy grainy iso classic ai method",
        Content::Denoise(&[DENOISE, DENOISE_CLASSIC]),
    ),
    Tool::new(
        "Sharpening",
        Tab::Detail,
        true,
        "sharpness blurry soft",
        Content::Settings(&[SHARPENING]),
    ),
    Tool::new(
        "Defringe",
        Tab::Detail,
        false,
        "purple fringes fringing chromatic aberration ca violet color halo edges lens",
        Content::Settings(&[DEFRINGE]),
    )
    .hint(
        "Removes purple seams next to something very bright, such as branches in front of the sky",
    ),
    Tool::new(
        "Retouch",
        Tab::Detail,
        true,
        "dust spots pimple freckle blemish skin scratch hair remove delete erase object stamp \
         heal healing clone copy sensor dirt",
        Content::Retouch,
    ),
    Tool::new(
        "Skin smoothing",
        Tab::Detail,
        false,
        "face portrait retouch beauty blemish pimple redness complexion",
        Content::Skin(&[DARK_CIRCLES, SMOOTHNESS, REDNESS, WRINKLES]),
    )
    .hint("Makes blotches, redness and wrinkles weaker, but keeps pores. Needs a layer for skin"),
    Tool::new(
        "Vignette",
        Tab::Effects,
        true,
        "dark corners edges",
        Content::Settings(&[VIGNETTE, VIGNETTE_SIZE, VIGNETTE_SOFTNESS]),
    ),
    Tool::new(
        "Glow",
        Tab::Effects,
        false,
        "bloom mist diffusion dreamy soft halo lights lamps night neon orton",
        Content::Settings(&[GLOW]),
    )
    .hint("Lets lamps and other bright areas shine onto what is around them"),
    Tool::new(
        "LUT",
        Tab::Effects,
        false,
        "look film preset profile cube lookup table color colour grading",
        Content::Lut(&[LUT_STRENGTH]),
    )
    .hint("Gives the photo a look, such as that of a film"),
    Tool::new(
        "Grain",
        Tab::Effects,
        false,
        "film analog texture",
        Content::Settings(&[GRAIN, GRAIN_SIZE]),
    )
    .hint("Makes the photo look like film"),
    Tool::new(
        "Crop & straighten",
        Tab::Shape,
        true,
        "cut rotate horizon crooked level aspect ratio",
        Content::Crop,
    ),
    Tool::new(
        "Perspective",
        Tab::Shape,
        false,
        "keystone transform falling leaning lines buildings upright guides horizontal vertical",
        Content::Perspective,
    ),
    Tool::new(
        "Lens correction",
        Tab::Shape,
        true,
        "optics chromatic aberration profile lensfun manual",
        Content::Lens(&[
            DISTORTION_OFF,
            CORNERS_OFF,
            FRINGES_OFF,
            MANUAL_DISTORTION,
            MANUAL_CORNERS,
            MANUAL_CORNERS_SIZE,
            MANUAL_RED,
            MANUAL_BLUE,
        ]),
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

/// The names of all tools whose edits can be copied, and whether these values have any. `start` are
/// those without edits.
pub fn copied_tools(values: &Values, start: &Values) -> Vec<(&'static str, bool)> {
    let has_values = |tool: &&Tool| {
        matches!(tool.content, Content::Curve | Content::ColorEditor) || !tool.settings().is_empty()
    };
    let tools = TOOLS.iter().filter(has_values);
    tools
        .map(|tool| (tool.name, !tool.is_same(values, start)))
        .collect()
}

/// `to` with the edits of these tools from `from`.
pub fn with_tools(to: &Values, from: &Values, names: &[&str]) -> Values {
    let mut result = *to;
    for tool in TOOLS.iter().filter(|tool| names.contains(&tool.name)) {
        tool.copy(from, &mut result);
    }
    result
}

/// What the names of the settings do not tell an AI agent.
const AGENT_NOTES: [(&str, &str); 35] = [
    (
        "manual_distortion",
        "Added to the automatic correction. Positive if lines bend outwards, like a barrel",
    ),
    (
        "manual_corners",
        "Added to the automatic correction. Positive brightens the corners",
    ),
    (
        "manual_corners_size",
        "How far “manual_corners” reaches to the middle; does nothing on its own",
    ),
    (
        "manual_red_fringes",
        "Positive makes red smaller, as “manual_blue_fringes” does with blue, to remove colored \
         edges near the corners",
    ),
    ("exposure", "One step is twice as much light"),
    ("brightness", "Midtones only; black and white stay"),
    (
        "highlights",
        "Bright areas only; negative brings back skies",
    ),
    ("shadows", "Dark areas only; positive brightens them"),
    ("whites", "The brightest areas"),
    ("blacks", "The darkest areas; negative makes them deeper"),
    (
        "temperature",
        "Positive is warmer, negative is colder. Small steps are enough: 100 turns daylight into \
         the light of a bulb",
    ),
    ("tint", "Positive is more magenta, negative is greener"),
    ("vibrance", "Mostly pale colors, so safer for people"),
    ("vignette", "Negative makes the corners darker"),
    (
        "texture",
        "Only fine details; negative smooths skin, best in a layer",
    ),
    ("clarity", "Local contrast; negative is softer"),
    (
        "smoothness",
        "Evens out blotches of skin, but keeps pores and wrinkles. Only in a layer for skin",
    ),
    (
        "wrinkles",
        "Makes wrinkles less deep. 50 looks natural. Only in a layer for skin",
    ),
    (
        "redness",
        "Makes red areas and pimples like the skin around them. Only in a layer for skin",
    ),
    (
        "dark_circles",
        "Makes the skin below the eyes as bright as the cheek at 100. Only in a layer for dark circles",
    ),
    ("dehaze", "Positive removes haze"),
    (
        "defringe",
        "Removes purple seams next to something very bright. What is purple itself mostly stays",
    ),
    (
        "denoise",
        "For RAW photos. 100 is usual. Slow, and only done during the export",
    ),
    (
        "denoise_classic",
        "0 uses a neural network, which keeps more details, but the user has to download it first. \
         Left out, the best available method is used",
    ),
    ("black_white_filter", "Only with black_white"),
    ("grading_blending", "How much the three ranges overlap"),
    (
        "vignette_size",
        "Positive reaches further into the middle. Only with vignette",
    ),
    ("vignette_softness", "Only with vignette"),
    (
        "glow",
        "Like a mist filter on the lens, for lamps at night and dreamy light. 30 is subtle",
    ),
    ("grain", "Like film. 25 is subtle"),
    ("grain_size", "Positive is coarser. Only with grain"),
    ("lut_strength", "Only with a LUT"),
    (
        "tone_mapping",
        "Brings very bright and very dark areas together. For merged HDR photos, 75 is usual",
    ),
    ("tone_mapping_detail", "Only with tone_mapping"),
    ("sharpening", "RAW photos start with 50, all others with 0"),
];

/// All settings by tool, for AI agents.
pub fn describe() -> String {
    let mut text = String::new();
    for tool in TOOLS.iter().filter(|tool| !tool.settings().is_empty()) {
        text += &format!("## {}", tool.name);
        if !tool.hint.is_empty() {
            text += &format!(": {}", tool.hint);
        }
        text.push('\n');
        for setting in tool.settings() {
            text += &SETTINGS[*setting].describe();
            text.push('\n');
        }
    }
    text
}

/// The photo itself.
pub enum Picture<'a> {
    Photo(&'a GpuPhoto),
    Loading,
    Nothing,
}

/// The current photo, as far as the panel needs it.
pub struct PanelPhoto<'a> {
    /// Those of the selected layer.
    pub values: &'a mut Values,
    /// The ones of the background, unless that is selected.
    pub background: Option<&'a mut Values>,
    pub layers: &'a mut Layers,
    pub selected: &'a mut LayerId,
    /// The layer that `values` belong to. The user may have just selected another one.
    pub layer: LayerId,
    /// Whether the photo is shown with the mask of the selected layer.
    pub show_mask: &'a mut bool,
    pub painting: &'a mut Painting,
    /// What the background has without edits, see `unedited`.
    pub unedited: Values,
    /// All values the photo is shown with.
    pub shown: Stack,
    pub crop: &'a mut Option<Crop>,
    pub retouch: &'a mut Spots,
    /// In pixels, once it is loaded.
    pub size: Option<Vec2>,
    /// `None` until it is loaded.
    pub info: Option<&'a Info>,
    pub histogram: Option<&'a Counts>,
    /// The tones before the curve that is shown.
    pub curve_histogram: Option<&'a Counts>,
    /// The one below the pointer, from 0 to 1.
    pub color: Option<[f32; 3]>,
    pub clipping: &'a mut Clipping,
    /// The same, and what the user points at. Set by the panel.
    pub shown_clipping: &'a mut Clipping,
    pub picture: Picture<'a>,
    /// Whether the photo is shown without edits.
    pub compare: &'a mut bool,
    pub hidden: &'a mut Hidden,
    /// Whether there is a photo at all.
    pub is_open: bool,
    pub denoise: Status,
    /// How to remove noise if the user has not chosen it for this photo.
    pub usual_method: Method,
    /// Whether the network for it is there and works.
    pub can_use_ai: bool,
    pub smart: smart::Status,
    pub luts: &'a Luts,
    /// Why there can be no smart masks at the moment.
    pub smart_problem: Option<&'static str>,
    /// While the user has to choose a person in the photo: how many faces there are.
    pub choosing: Option<usize>,
    /// What the user is picking in the photo.
    pub picking: Option<Picking>,
    /// Why no color can be picked at the moment.
    pub pick_problem: Option<&'static str>,
    /// Why no gray area can be picked at the moment.
    pub gray_problem: Option<&'static str>,
    /// The same for the ends of the tone curve.
    pub end_problem: Option<&'static str>,
    pub mask_problem: Option<&'static str>,
}

impl PanelPhoto<'_> {
    /// Tools for the whole photo change the background, whichever layer is selected.
    fn with_tool<R>(&mut self, tool: &Tool, act: impl FnOnce(&mut Self) -> R) -> R {
        if self.background.is_none() || !tool.is_for_whole_photo() {
            return act(self);
        }
        let layer = std::mem::replace(&mut self.layer, BACKGROUND);
        self.swap_background();
        let result = act(self);
        self.swap_background();
        self.layer = layer;
        result
    }

    /// What `values` are without edits.
    fn start(&self) -> Values {
        match self.layer == BACKGROUND {
            true => self.unedited,
            false => UNEDITED,
        }
    }

    /// Those of the whole photo, whichever layer is selected.
    fn background(&mut self) -> &mut Values {
        self.background.as_deref_mut().unwrap_or(self.values)
    }

    /// Whether the background or any layer removes noise, even if it is hidden.
    fn is_denoised(&self) -> bool {
        let background = self.background.as_deref().unwrap_or(self.values);
        self.values[DENOISE] > 0.0 || has_denoise(background, self.layers)
    }

    fn swap_background(&mut self) {
        if let Some(background) = self.background.as_deref_mut() {
            std::mem::swap(self.values, background);
        }
    }
}

/// Whether the background or any layer removes noise, even if it is hidden.
pub fn has_denoise(background: &Values, layers: &Layers) -> bool {
    let mut layers = layers.get().iter();
    background[DENOISE] > 0.0 || layers.any(|layer| layer.values[DENOISE] > 0.0)
}

/// The white balance that makes a color gray.
#[derive(Clone, Copy, Debug)]
pub struct Balance {
    temperature: f64,
    tint: f64,
}

impl Balance {
    pub fn apply(self, values: &mut Values) {
        values[TEMPERATURE] = self.temperature;
        values[TINT] = self.tint;
    }
}

/// From linear sRGB to the cones of the eye, and what the sliders do to them at 100, in stops.
/// The same as in `develop.wgsl`, which tells more.
const TO_CONES: [[f64; 3]; 3] = [
    [0.4490254, 0.5219146, 0.0290600],
    [0.0535360, 0.9241808, 0.0222832],
    [0.0196255, 0.0804399, 0.8999346],
];
const WARMER: [f64; 3] = [0.347009, -0.208994, -1.708345];
const MORE_MAGENTA: f64 = -0.5;
/// How much the temperature slider changes one million divided by the Kelvin, at 100. That is
/// the distance between a light bulb and daylight.
const MAX_MIRED: f64 = 200.0;

/// For a color in linear light, before the white balance. `None` if it is too dark to tell.
pub fn balance(color: [f32; 3]) -> Option<Balance> {
    let highest = color.into_iter().fold(0.0, f32::max);
    if highest < 1e-4 {
        return None;
    }
    let color = color.map(|value| f64::from(value.max(1e-3 * highest)));
    let slider = |value: f64| {
        // Round numbers are easier to read. Not -0, which would be shown as such.
        (value * 100.0).round().clamp(-100.0, 100.0) + 0.0
    };
    // The inverse of `balance_light` in `develop.wgsl`.
    let [l, m, s] = TO_CONES.map(|row| {
        let cone: f64 = row.iter().zip(color).map(|(a, b)| a * b).sum();
        cone.log2()
    });
    let temperature = (s - l) / (WARMER[0] - WARMER[2]);
    // What the first and the second kind have to change by, apart from the brightness.
    let tint = (l - m + temperature * (WARMER[0] - WARMER[1])) / MORE_MAGENTA;
    Some(Balance {
        temperature: slider(temperature),
        tint: slider(tint),
    })
}

/// The temperature of the light that the slider stands for, if the camera has assumed this one.
fn kelvin(camera: f32, slider: f64) -> String {
    let mired = 1e6 / f64::from(camera) - slider / 100.0 * MAX_MIRED;
    if mired < 20.0 {
        return "> 50000 K".to_owned();
    }
    format!("{} K", (1e6 / mired / 50.0).round() * 50.0)
}

/// Something the user wants, which the panel cannot do itself.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Request {
    Crop,
    Retouch,
    /// Start or stop picking something in the photo.
    Pick(Picking),
    /// Needs a download first, which the user has to agree to.
    DownloadModel,
    /// The user has chosen how to remove noise.
    DenoiseMethod(Method),
    CancelDownload,
    RetryDenoise,
    /// Needs a neural network, and maybe a download.
    Smart(Smart),
    /// Find the eyes, and select the layer for dark circles.
    DarkCircles,
    CancelSmart,
    /// A layer for the skin of all people.
    Everyone,
    /// Pick the typical color of the skin in the selected layer.
    PickSkin,
    /// Choose files first.
    ImportLuts,
}

pub struct ToolsPanel {
    pub tab: Tab,
    pub search: String,
    /// Selected in the color mixer, as an index in `MIXER_COLORS`.
    mixer_color: usize,
    /// Selected in the tone curve, as an index in `CURVE_COLORS`.
    curve_color: usize,
    /// Selected in the color editor.
    color_edit: usize,
    /// Whether the photo should show the colors of that edit.
    show_selection: bool,
    /// What the user points at in the list of LUTs, to see it in the photo: one of them, or
    /// none. The app has to clear it before each frame.
    pub pointed_lut: Option<Option<LutName>>,
    /// The tone curve that is on the screen, as an index in `CURVE_COLORS`. The app has to clear
    /// it before each frame.
    pub shown_curve: Option<usize>,
    /// Name of the tool to scroll to.
    reveal: Option<&'static str>,
    glide: Glide,
    layers: List,
    /// Whether the list of layers and the settings of the mask are shown.
    pub layers_open: bool,
    /// Whether the sliders for the lens are shown.
    manual_lens_open: bool,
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
    /// Whether to show the small picture of the photo when zoomed in.
    navigator: bool,
}

impl Default for PanelLayout {
    fn default() -> Self {
        Self {
            open: BTreeMap::new(),
            favorites: BTreeSet::new(),
            navigator: true,
        }
    }
}

impl PanelLayout {
    fn from_json(json: &Value) -> Self {
        let current = |name: &str| {
            let renamed = RENAMED.iter().find(|(old, _)| *old == name);
            renamed.map_or(name, |(_, new)| new).to_owned()
        };
        let open = json.get("open").and_then(Value::as_object);
        let favorites = json.get("favorites").and_then(Value::as_array);
        Self {
            open: open
                .into_iter()
                .flatten()
                .filter_map(|(name, open)| Some((current(name), open.as_bool()?)))
                .collect(),
            favorites: favorites
                .into_iter()
                .flatten()
                .filter_map(|name| Some(current(name.as_str()?)))
                .collect(),
            navigator: json.get("navigator").and_then(Value::as_bool) != Some(false),
        }
    }

    fn to_json(&self) -> Value {
        json!({
            "open": self.open,
            "favorites": self.favorites,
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
            mixer_color: 0,
            curve_color: 0,
            color_edit: 0,
            show_selection: false,
            pointed_lut: None,
            shown_curve: None,
            reveal: None,
            glide: Glide::default(),
            layers: List::default(),
            layers_open: false,
            manual_lens_open: false,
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

    /// Shows the color editor, wherever the user is.
    pub fn open_for(&mut self, picking: Picking) {
        let name = match picking {
            Picking::Color => COLOR_EDITOR,
            Picking::Gray => WHITE_BALANCE,
            // The colors of masks are not in a tool.
            Picking::Mask => return,
            // Only its buttons start that.
            Picking::End(_) => return,
        };
        self.reveal = Some(name);
        self.search.clear();
        self.tab = Tab::Color;
        self.layout.open.insert(name.to_owned(), true);
    }

    /// Which of the tone curves the user changes, as an index in `Curves`.
    pub fn selected_curve(&self) -> usize {
        self.curve_color
    }

    pub fn select_color_edit(&mut self, index: usize) {
        self.color_edit = index;
    }

    /// For another photo or layer.
    pub fn reset_selection(&mut self) {
        self.color_edit = 0;
        self.show_selection = false;
    }

    /// The color edit whose colors the photo should show.
    pub fn shown_color_edit(&self, values: &Values) -> Option<usize> {
        let exists = self.color_edit < values.color_edits.get().len();
        (self.show_selection && exists).then_some(self.color_edit)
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

    /// What the user wants, or why the layout could not be saved.
    pub fn ui(&mut self, ui: &mut Ui, photo: &mut PanelPhoto) -> Result<Option<Request>, String> {
        let before = self.layout.clone();
        let whole = ui.max_rect();
        let inner = whole.with_max_x(whole.right() - RAIL_WIDTH);
        let request = ui
            .scope_builder(UiBuilder::new().max_rect(inner), |ui| {
                self.contents(ui, photo)
            })
            .inner;
        // Up to the edges of the window.
        let edge = whole.expand(MARGIN);
        self.rail(ui, edge.with_min_x(edge.right() - RAIL_WIDTH), photo);
        ui.expand_to_include_rect(whole);
        if self.layout != before {
            self.try_save()?;
        }
        Ok(request)
    }

    fn try_save(&self) -> Result<(), String> {
        let failed = |error| format!("Could not save the layout of the tools: {error}");
        self.save().map_err(failed)
    }

    pub fn shows_navigator(&self) -> bool {
        self.layout.navigator
    }

    pub fn toggle_navigator(&mut self) -> Result<(), String> {
        self.layout.navigator ^= true;
        self.try_save()
    }

    fn contents(&mut self, ui: &mut Ui, photo: &mut PanelPhoto) -> Option<Request> {
        ui.spacing_mut().item_spacing.y = 10.0;
        search_field(ui, &mut self.search, Id::new("tool search"), "Search tools");
        *photo.shown_clipping =
            histogram::show(ui, photo.histogram, photo.info, photo.color, photo.clipping);
        let mut request = self.layers_section(ui, photo);
        let searching = !self.search.trim().is_empty();

        // Only while there is a button to turn it off.
        let show_selection = std::mem::take(&mut self.show_selection);
        if self.reveal.is_some() {
            self.glide.stop();
        }
        let area = ScrollArea::vertical()
            .auto_shrink(false)
            .wheel_scroll_multiplier(vec2(1.0, SCROLL_SPEED));
        let output = area.show(ui, |ui| {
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
                            if matches!(tool.content, Content::ColorEditor)
                                && (searching || self.layout.is_open(tool))
                            {
                                self.show_selection = show_selection;
                            }
                            let wanted = photo.with_tool(tool, |photo| {
                                self.tool(ui, tool, &shown, searching, photo)
                            });
                            request = request.or(wanted);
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
                    ui.label(RichText::new(text).color(theme::text_dim()))
                });
            }
            if self.tab != Tab::Info || searching {
                ui.vertical_centered(|ui| {
                    let hint = "Shift-drag for fine control  ·  Double-click to reset";
                    ui.label(RichText::new(hint).size(11.0).color(theme::text_dim()));
                });
            }
            // A list inside, such as the one of LUTs, has used up the movement if it scrolled.
            ui.input(|i| i.raw_scroll_delta.y != 0.0 && i.smooth_scroll_delta.y == 0.0)
        });
        if output.inner {
            self.glide.stop();
        } else {
            self.glide.scroll(ui, output, SCROLL_SPEED);
        }
        request
    }

    /// Shows what the tools change, and expands to the list of layers.
    fn layers_section(&mut self, ui: &mut Ui, photo: &mut PanelPhoto) -> Option<Request> {
        let mut request = None;
        let is_layer = photo.layers.find(photo.layer).is_some();
        // It must always be clear that the tools do not change the whole photo.
        let outline = match is_layer {
            true => theme::accent(),
            false => theme::outline(),
        };
        outlined_card(ui, outline, |ui| {
            // Without layers, there is nothing to expand.
            let can_open = !photo.layers.is_empty();
            let open = can_open.then_some(self.layers_open);
            let (rect, response) = header(ui, ui.available_width(), "Layers", open);
            if response.clicked() {
                self.layers_open ^= true;
            }

            let layout = Layout::right_to_left(Align::Center);
            let mut right = ui.new_child(UiBuilder::new().max_rect(rect).layout(layout));
            let crop = photo.crop.unwrap_or(Crop::WHOLE);
            let problem = photo.smart_problem;
            let (layers, size) = (&mut *photo.layers, photo.size);
            let added = layers::add_button(&mut right, layers, size, crop, problem, can_open);
            if added.is_some() {
                self.layers_open = true;
            }
            match added {
                Some(Added::Layer(id)) => {
                    *photo.selected = id;
                    photo.painting.brush.click = false;
                }
                Some(Added::Color(id)) => {
                    *photo.selected = id;
                    photo.painting.brush.click = false;
                    request = Some(Request::Pick(Picking::Mask));
                }
                Some(Added::Smart(smart)) => request = Some(Request::Smart(smart)),
                None => {}
            }

            let mut left = rect.left_center();
            if can_open {
                left.x += 18.0;
                let picture = Align2::LEFT_CENTER.anchor_size(left, layers::PICTURE);
                (self.layers).picture(ui, picture, photo.layers, photo.layer, photo.size);
                left.x = picture.right() + 10.0;
            }
            if ui.available_width() >= 250.0 {
                let font = FontId::proportional(14.0);
                let text = "Editing";
                let text =
                    ui.painter()
                        .text(left, Align2::LEFT_CENTER, text, font, theme::text_dim());
                left.x = text.right() + 6.0;
            }
            let layer = photo.layers.find(photo.layer);
            let (name, color) = match layer {
                Some(layer) => (layer.name.as_str(), theme::accent()),
                None => ("Whole photo", theme::text()),
            };
            let room = right.min_rect().left() - 8.0 - left.x;
            let name = layers::egui_label(ui, name, 14.0, color, room);
            let corner = left - vec2(0.0, name.size().y / 2.0);
            ui.painter().galley(corner, name, color);

            // Also while there is no layer yet.
            if layers::smart_status(ui, photo.smart) {
                request = Some(Request::CancelSmart);
            }
            if let Some(faces) = photo.choosing {
                let everyone = "The same layers for all people";
                match layers::choose_person(ui, faces, everyone) {
                    Some(Choice::Everyone) => request = Some(Request::Everyone),
                    Some(Choice::Cancel) => request = Some(Request::CancelSmart),
                    None => {}
                }
            }
            if !self.layers_open {
                return;
            }
            self.layers.ui(ui, photo.layers, photo.selected, photo.size);
            // Not yet those of a layer that was just selected, as a value may still
            // be typed for this one.
            if photo.layers.find(photo.layer).is_some() {
                // Without the state of the sliders of another layer.
                ui.push_id(("layer", photo.layer), |ui| {
                    let picks = Picks {
                        is_active: photo.picking == Some(Picking::Mask),
                        problem: photo.mask_problem,
                        smart_problem: problem,
                    };
                    let wanted = layers::settings(
                        ui,
                        photo.layers,
                        photo.layer,
                        photo.size.map(|size| (size, crop)),
                        photo.show_mask,
                        photo.painting,
                        &picks,
                    );
                    match wanted {
                        Some(Clicks::SelectObjects) => {
                            request = Some(Request::Smart(Smart::Click));
                        }
                        Some(Clicks::PickColors) => request = Some(Request::Pick(Picking::Mask)),
                        None => {}
                    }
                });
            }
        });
        request
    }

    /// The tabs, one below the other at the edge of the window.
    fn rail(&mut self, ui: &mut Ui, area: Rect, photo: &mut PanelPhoto) {
        ui.painter().rect_filled(area, 0.0, theme::canvas());
        let searching = !self.search.trim().is_empty();
        let mut top = area.top() + 8.0;
        for tab in Tab::ALL {
            // It has no tools, and is apart from them if there is enough space.
            if tab == Tab::Info {
                top = top.max(area.bottom() - 8.0 - TAB_HEIGHT);
            }
            let size = vec2(area.width() - 8.0, TAB_HEIGHT);
            let rect = Rect::from_min_size(pos2(area.left() + 4.0, top), size);
            top = rect.bottom() + 4.0;
            let response = ui.interact(rect, ui.id().with(("tab", tab.name())), Sense::click());
            // The search finds tools of all tabs.
            let selected = self.tab == tab && !searching;
            response.widget_info(|| {
                WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, tab.name())
            });
            let fill = if selected {
                ui.visuals().selection.bg_fill
            } else if response.hovered() || response.has_focus() {
                theme::outline()
            } else {
                Color32::TRANSPARENT
            };
            let painter = ui.painter();
            painter.rect_filled(rect, 6.0, fill);
            let icon = rect.center_top() + vec2(0.0, 20.0);
            let icon = Rect::from_center_size(icon, Vec2::splat(20.0));
            tab.symbol().paint(painter, icon, theme::text());
            painter.text(
                rect.center_bottom() - vec2(0.0, 10.0),
                Align2::CENTER_CENTER,
                tab.name(),
                FontId::proportional(10.5),
                theme::text(),
            );
            let mut edited = |tool: &Tool| {
                tool.tab == tab && photo.with_tool(tool, |photo| tool.is_edited(photo))
            };
            if TOOLS.iter().any(&mut edited) {
                let dot = rect.right_top() + vec2(-7.0, 7.0);
                painter.circle_filled(dot, 2.5, theme::accent());
            }
            if response.clicked() {
                self.tab = tab;
                self.search.clear();
            }
        }
    }

    fn tool(
        &mut self,
        ui: &mut Ui,
        tool: &Tool,
        shown: &Shown,
        searching: bool,
        photo: &mut PanelPhoto,
    ) -> Option<Request> {
        // What was found is always visible, without changing the layout.
        let open = searching || self.layout.is_open(tool);
        self.tool_header(ui, tool, open, searching, photo);
        if !open {
            return None;
        }
        if *photo.selected != BACKGROUND && tool.is_for_whole_photo() {
            let text = RichText::new("For the whole photo").size(11.0);
            ui.label(text.color(theme::text_dim()));
        }
        match (&tool.content, shown) {
            (Content::Skin(_), Shown::Only(settings)) => return skin_content(ui, settings, photo),
            (_, Shown::Only(settings)) => show_settings(ui, settings, photo),
            (Content::Settings(settings), Shown::All) => show_settings(ui, settings, photo),
            (Content::Skin(settings), Shown::All) => return skin_content(ui, settings, photo),
            (Content::BlackWhite(_), Shown::All) => black_white_content(ui, photo.values),
            (Content::Grading(_), Shown::All) => {
                grading::show(ui, &mut photo.values[GRADING..GRADING_BLENDING]);
                for i in [GRADING_BLENDING, GRADING_BALANCE] {
                    SETTINGS[i].show(ui, &mut photo.values[i]);
                }
            }
            (Content::WhiteBalance(settings), Shown::All) => {
                show_settings(ui, settings, photo);
                let picking = photo.picking == Some(Picking::Gray);
                let button = Button::new("Pick a gray area").selected(picking);
                let clicked = ui
                    .add_enabled(photo.gray_problem.is_none(), button)
                    .on_hover_text("Click something that should be gray or white (W)")
                    .on_disabled_hover_text(photo.gray_problem.unwrap_or_default())
                    .clicked();
                let hint = match picking {
                    true => "Click something that should be gray or white",
                    false => "Finds the right values with one click",
                };
                ui.label(RichText::new(hint).color(theme::text_dim()).size(11.0));
                if clicked {
                    return Some(Request::Pick(Picking::Gray));
                }
            }
            (Content::Mixer(_), Shown::All) => {
                mixer_content(ui, photo.values, &mut self.mixer_color);
            }
            (Content::Curve, Shown::All) => {
                let curves = &mut photo.values.curves;
                let counts = photo.curve_histogram;
                curve_content(ui, curves, &mut self.curve_color, counts);
                self.shown_curve = Some(self.curve_color);
                // The histogram is the one of the original then.
                let counts = counts.filter(|_| !*photo.compare);
                let (problem, picking) = (photo.end_problem, photo.picking);
                if let Some(end) =
                    curve_buttons(ui, curves, self.curve_color, counts, problem, picking)
                {
                    return Some(Request::Pick(Picking::End(end)));
                }
            }
            (Content::ColorEditor, Shown::All) => {
                let layer = photo.layers.find(photo.layer);
                let has_skin = layer.is_some_and(layers::Layer::has_skin);
                let editor = color_editor::Tool {
                    edits: &mut photo.values.color_edits,
                    selected: &mut self.color_edit,
                    show_selection: &mut self.show_selection,
                    picking: photo.picking == Some(Picking::Color),
                    problem: photo.pick_problem,
                    names: &MIXER_COLORS,
                    has_skin,
                };
                match editor.ui(ui) {
                    Some(Pick::Click) => return Some(Request::Pick(Picking::Color)),
                    Some(Pick::Skin) => return Some(Request::PickSkin),
                    None => {}
                }
            }
            (Content::Lut(_), Shown::All) => {
                if lut_content(ui, photo, &mut self.pointed_lut) {
                    return Some(Request::ImportLuts);
                }
            }
            (Content::Lens(_), Shown::All) => {
                lens_content(ui, photo);
                manual_lens(ui, photo, &mut self.manual_lens_open);
            }
            (Content::Denoise(_), Shown::All) => return denoise_content(ui, photo),
            (Content::Crop, Shown::All) => {
                return crop_content(ui, photo).then_some(Request::Crop);
            }
            (Content::Retouch, Shown::All) => {
                return retouch_content(ui, photo).then_some(Request::Retouch);
            }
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
            (Content::Perspective, Shown::All) => {
                return perspective_content(ui, photo).then_some(Request::Crop);
            }
        }
        None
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
        let (rect, mut response) = header(ui, ui.available_width(), tool.name, arrow);
        if !tool.hint.is_empty() {
            response = response.on_hover_text(tool.hint);
        }
        if self.reveal == Some(tool.name) {
            self.reveal = None;
            response.scroll_to_me(Some(Align::TOP));
        }
        if response.clicked() && !searching {
            self.layout.open.insert(tool.name.to_owned(), !open);
        }

        let left = rect.left_center() + vec2(if searching { 0.0 } else { 18.0 }, 0.0);
        let color = theme::text();
        let font = FontId::proportional(14.0);
        let painter = ui.painter();
        let mut text = painter.text(left, Align2::LEFT_CENTER, tool.name, font, color);
        if searching {
            // Shows where to find it next time.
            let at = pos2(text.right() + 6.0, left.y);
            let (tab, font) = (tool.tab.name(), FontId::proportional(11.0));
            text = painter.text(at, Align2::LEFT_CENTER, tab, font, theme::text_dim());
        }
        let edited = tool.is_edited(photo);
        let hidden = photo.hidden.contains(photo.layer, tool, photo.values);
        if edited {
            let dot = pos2(text.right() + 8.0, left.y);
            if hidden {
                painter.circle_stroke(dot, 2.5, Stroke::new(1.0_f32, theme::accent()));
            } else {
                painter.circle_filled(dot, 2.5, theme::accent());
            }
        }

        let center = rect.right_center() - vec2(10.0, 0.0);
        let favorite = self.layout.favorites.contains(tool.name);
        let (icon, hint) = match favorite {
            true => ("★", "Remove from favorites"),
            false => ("☆", "Add to favorites"),
        };
        let name = format!("{hint}: {}", tool.name);
        if icon_button(ui, center, icon, 15.0, &name, hint, favorite).clicked() {
            if favorite {
                self.layout.favorites.remove(tool.name);
            } else {
                self.layout.favorites.insert(tool.name.to_owned());
            }
        }
        let center = center - vec2(26.0, 0.0);
        if edited {
            let name = format!("Reset all of {}", tool.name);
            // Smaller, as this symbol fills more of its font size than the star.
            if icon_button(ui, center, "⟲", 13.0, &name, &name, false).clicked() {
                tool.reset(photo);
            }
            // The crop always stays, like when comparing, and spots have no values.
            if !matches!(
                tool.content,
                Content::Crop | Content::Perspective | Content::Retouch
            ) {
                Self::hide_button(ui, center - vec2(26.0, 0.0), tool, hidden, photo);
            }
        }
    }

    fn hide_button(ui: &Ui, center: Pos2, tool: &Tool, hidden: bool, photo: &mut PanelPhoto) {
        let name = match hidden {
            true => format!("Show the effect of {}", tool.name),
            false => format!("Hide the effect of {}", tool.name),
        };
        let (response, color) = icon_area(ui, center, &name, &name, hidden);
        paint_eye(ui, center, color, hidden);
        if response.clicked() {
            photo.hidden.toggle(photo.layer, tool, photo.values);
            // Otherwise, nothing would seem to happen.
            *photo.compare = false;
        }
    }
}

/// The sliders, and how to get a layer for skin if this is none.
fn skin_content(ui: &mut Ui, settings: &[usize], photo: &mut PanelPhoto) -> Option<Request> {
    let mut request = None;
    let layer = photo.layers.find(photo.layer);
    if !layer.is_some_and(layers::Layer::has_skin) {
        let skins: Vec<_> = (photo.layers.get().iter())
            .filter(|layer| layer.has_skin())
            .map(|layer| (layer.id, layer.name.clone()))
            .collect();
        let text = match (layer.is_some(), skins.is_empty()) {
            (false, true) => "This only works on skin, and needs a layer for it.",
            (false, false) => "This only works on skin. Choose a layer for it:",
            (true, _) => "This layer was not made for skin. All that its mask covers will change.",
        };
        ui.label(RichText::new(text).color(theme::text_dim()).size(11.0));
        ui.horizontal_wrapped(|ui| {
            for (id, name) in &skins {
                let button = Button::new(format!("Edit “{name}”")).truncate();
                if ui.add(button).on_hover_text("Select this layer").clicked() {
                    *photo.selected = *id;
                }
            }
            let text = match skins.is_empty() {
                true => "Find skin",
                false => "Find more skin",
            };
            let problem = photo.smart_problem.or_else(|| {
                let is_full = photo.layers.is_full();
                is_full.then_some("There cannot be more layers")
            });
            let clicked = ui
                .add_enabled(problem.is_none(), Button::new(text))
                .on_hover_text("Add a layer with the skin of a person, found by the app")
                .on_disabled_hover_text(problem.unwrap_or_default())
                .clicked();
            if clicked {
                request = Some(Request::Smart(Smart::Skin));
            }
            request = request.take().or(find_dark_circles(ui, settings, photo));
        });
        // Sliders would change the whole photo. But what is already set can be changed.
        let is_used = settings.iter().any(|i| photo.values[*i] != 0.0);
        if photo.layer == BACKGROUND && !is_used {
            return request;
        }
    } else if !layer.is_some_and(layers::Layer::has_dark_circles) {
        let circles = photo
            .layers
            .get()
            .iter()
            .find(|layer| layer.has_dark_circles());
        if let Some((id, name)) = circles.map(|layer| (layer.id, layer.name.clone())) {
            if settings.contains(&DARK_CIRCLES) {
                let button = Button::new(format!("Edit “{name}”")).truncate();
                if ui.add(button).on_hover_text("Select this layer").clicked() {
                    *photo.selected = id;
                }
            }
        } else {
            request = find_dark_circles(ui, settings, photo);
        }
    }
    let has_circles = (photo.layers.find(photo.layer)).is_some_and(layers::Layer::has_dark_circles);
    let settings: Vec<usize> = (settings.iter().copied())
        .filter(|i| *i != DARK_CIRCLES || has_circles || photo.values[*i] != 0.0)
        .collect();
    show_settings(ui, &settings, photo);
    request
}

/// A button for their layer, unless there is one.
fn find_dark_circles(ui: &mut Ui, settings: &[usize], photo: &PanelPhoto) -> Option<Request> {
    let mut layers = photo.layers.get().iter();
    if !settings.contains(&DARK_CIRCLES) || layers.any(layers::Layer::has_dark_circles) {
        return None;
    }
    let problem = photo.smart_problem.or_else(|| {
        let is_full = photo.layers.is_full();
        is_full.then_some("There cannot be more layers")
    });
    ui.add_enabled(problem.is_none(), Button::new("Find dark circles"))
        .on_hover_text("Add layers for the eyes of a person, and dark circles below them")
        .on_disabled_hover_text(problem.unwrap_or_default())
        .clicked()
        .then_some(Request::DarkCircles)
}

/// Returns whether the user wants to import some. `pointed` becomes the one below the pointer.
fn lut_content(ui: &mut Ui, photo: &mut PanelPhoto, pointed: &mut Option<Option<LutName>>) -> bool {
    const MAX_LIST_HEIGHT: f32 = 340.0;
    let names = photo.luts.names();
    let names = names.as_deref().unwrap_or_default();
    let mut chosen = photo.values.lut;
    if let Some(lut) = chosen
        && photo.luts.names().is_some()
        && !names.contains(&lut)
        && !lut.is_built_in()
    {
        let text = format!("“{}” is missing. Import it to see its look.", lut.as_str());
        ui.label(RichText::new(text).color(theme::accent()));
    }
    ScrollArea::vertical()
        .id_salt("LUTs")
        .max_height(MAX_LIST_HEIGHT)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 1.0;
            lut_row(ui, None, &mut chosen, pointed, photo.luts);
            for lut in LutName::built_in() {
                lut_row(ui, Some(lut), &mut chosen, pointed, photo.luts);
            }
            if !names.is_empty() {
                ui.add_space(6.0);
                ui.label(
                    RichText::new("Imported")
                        .size(11.0)
                        .color(theme::text_dim()),
                );
            }
            for lut in names {
                lut_row(ui, Some(*lut), &mut chosen, pointed, photo.luts);
            }
        });
    if chosen != photo.values.lut {
        photo.values.set_lut(chosen);
    }
    if chosen.is_some() {
        SETTINGS[LUT_STRENGTH].show(ui, &mut photo.values[LUT_STRENGTH]);
    }
    let text = match photo.luts.is_importing() {
        true => "Importing…",
        false => "Import LUTs…",
    };
    ui.add_enabled(!photo.luts.is_importing(), Button::new(text))
        .on_hover_text(
            "Files with the ending .cube, or HaldCLUT pictures (.png), for normal photos (sRGB)",
        )
        .clicked()
}

/// `lut` is `None` for no LUT at all.
fn lut_row(
    ui: &mut Ui,
    lut: Option<LutName>,
    chosen: &mut Option<LutName>,
    pointed: &mut Option<Option<LutName>>,
    luts: &Luts,
) {
    let name = lut.map_or("None", LutName::as_str);
    ui.push_id(lut.map(LutName::as_str), |ui| {
        let size = vec2(ui.available_width(), 24.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click());
        let selected = *chosen == lut;
        response.widget_info(|| {
            WidgetInfo::selected(WidgetType::SelectableLabel, true, selected, name)
        });
        // Also above the button to remove it.
        let is_pointed = ui.rect_contains_pointer(rect);
        if is_pointed {
            *pointed = Some(lut);
        }
        let fill = match selected {
            true => ui.visuals().selection.bg_fill,
            false if is_pointed || response.has_focus() => theme::outline(),
            false => Color32::TRANSPARENT,
        };
        ui.painter().rect_filled(rect, 4.0, fill);
        let text = layers::egui_label(ui, name, 13.0, theme::text(), rect.width() - 40.0);
        let corner = rect.left_center() + vec2(8.0, -text.size().y / 2.0);
        ui.painter().galley(corner, text, theme::text());
        if response.clicked() {
            *chosen = lut;
        }
        if let Some(lut) = lut.filter(|lut| !lut.is_built_in())
            && is_pointed
        {
            let center = rect.right_center() - vec2(20.0, 0.0);
            let label = format!("Remove LUT: {name}");
            let hint = "Move this LUT to the trash. Photos that use it lose its look";
            if icon_button(ui, center, "✖", 11.0, &label, hint, false).clicked() {
                luts.remove(lut);
            }
        }
    });
}

/// Ctrl+F moves to it, and Esc clears it.
pub fn search_field(ui: &mut Ui, search: &mut String, id: Id, hint: &str) {
    Frame::new()
        .fill(theme::field())
        .stroke(Stroke::new(1.0_f32, theme::outline()))
        .corner_radius(6)
        .inner_margin(Margin::symmetric(8, 5))
        .show(ui, |ui| {
            let size = vec2(ui.available_width(), 18.0);
            let layout = Layout::right_to_left(Align::Center);
            ui.allocate_ui_with_layout(size, layout, |ui| {
                if !search.is_empty()
                    && ui.small_button("✖").on_hover_text("Clear search").clicked()
                {
                    search.clear();
                }
                let field = ui.add(
                    TextEdit::singleline(search)
                        // Fixed, as the clear button would change it.
                        .id(id)
                        .hint_text(RichText::new(hint).color(theme::text_dim()))
                        .frame(false)
                        .desired_width(f32::INFINITY),
                );
                if ui.input_mut(|i| i.consume_shortcut(&SEARCH)) {
                    field.request_focus();
                }
                if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                    search.clear();
                }
            });
        });
}

/// Whether a text contains all words of a search.
pub fn matches(text: &str, search: &str) -> bool {
    let (text, search) = (text.to_lowercase(), search.to_lowercase());
    search.split_whitespace().all(|word| text.contains(word))
}

pub fn card<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) {
    outlined_card(ui, theme::outline(), add);
}

fn outlined_card<R>(ui: &mut Ui, outline: Color32, add: impl FnOnce(&mut Ui) -> R) {
    Frame::new()
        .fill(theme::panel())
        .stroke(Stroke::new(1.0_f32, outline))
        .corner_radius(10)
        .inner_margin(Margin::symmetric(14, 8))
        .show(ui, |ui| {
            ui.set_min_width(ui.available_width());
            add(ui);
        });
}

/// A row that expands or collapses what is below it. `open` is `None` if it
/// always stays open.
fn header(ui: &mut Ui, width: f32, name: &str, open: Option<bool>) -> (Rect, Response) {
    let size = vec2(width, HEADER_HEIGHT);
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
            theme::accent()
        } else {
            theme::text_dim()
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
    size: f32,
    name: &str,
    hint: &str,
    active: bool,
) -> Response {
    let (response, color) = icon_area(ui, center, name, hint, active);
    let font = FontId::proportional(size);
    ui.painter()
        .text(center, Align2::CENTER_CENTER, icon, font, color);
    response
}

/// An icon button without its icon, and the color to paint it with.
pub fn icon_area(
    ui: &Ui,
    center: Pos2,
    name: &str,
    hint: &str,
    active: bool,
) -> (Response, Color32) {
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
        theme::accent()
    } else {
        theme::text_dim()
    };
    (response, color)
}

/// Painted, because the eye of the font is much smaller than the other icons.
/// As wide as the star of the favorites.
pub fn paint_eye(ui: &Ui, center: Pos2, color: Color32, crossed: bool) {
    const HALF: Vec2 = vec2(6.0, 4.0);
    const STEPS: i32 = 12;
    let lid = |step: i32, side: f32| {
        let x = step as f32 / STEPS as f32;
        center + vec2(x * HALF.x, side * (1.0 - x * x) * HALF.y)
    };
    let upper = (-STEPS..STEPS).map(|step| lid(step, -1.0));
    let lower = (-STEPS..STEPS).map(|step| lid(-step, 1.0));
    let outline = upper.chain(lower).collect();
    let painter = ui.painter();
    painter.add(Shape::closed_line(outline, Stroke::new(1.2_f32, color)));
    if crossed {
        let line = [center + vec2(-5.0, 5.0), center + vec2(5.0, -5.0)];
        // A gap in the outline keeps it apart from the line.
        painter.line_segment(line, Stroke::new(3.8_f32, theme::panel()));
        painter.line_segment(line, Stroke::new(1.3_f32, color));
    }
    painter.circle_filled(center, 1.9, color);
}

fn lens_content(ui: &mut Ui, photo: &mut PanelPhoto) {
    let dim = |text: &str| RichText::new(text).color(theme::text_dim());
    let lens = match &photo.picture {
        Picture::Photo(photo) => photo.lens(),
        Picture::Loading => Err("Loading…"),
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

/// For lenses that are not in the database, or do not fit.
fn manual_lens(ui: &mut Ui, photo: &mut PanelPhoto, open: &mut bool) {
    let in_use = MANUAL_LENS.iter().any(|i| photo.values[*i] != 0.0);
    // Stays open when a slider returns to zero.
    *open |= in_use;
    let (rect, response) = header(ui, ui.available_width(), "Manual", Some(*open));
    ui.painter().text(
        rect.left_center() + vec2(16.0, 0.0),
        Align2::LEFT_CENTER,
        "Manual",
        FontId::proportional(13.0),
        theme::text(),
    );
    let response = response.on_hover_text("If the lens is unknown, or its data does not fit");
    if response.clicked() && !in_use {
        *open ^= true;
    }
    if *open {
        show_settings(ui, &MANUAL_LENS, photo);
    }
}

fn denoise_content(ui: &mut Ui, photo: &mut PanelPhoto) -> Option<Request> {
    let dim = |text: &str| RichText::new(text).color(theme::text_dim());
    let is_loaded = match &photo.picture {
        Picture::Photo(photo) => {
            if let Err(reason) = photo.can_denoise() {
                ui.label(dim(reason));
                return None;
            }
            true
        }
        _ => false,
    };
    let was_used = photo.is_denoised();
    SETTINGS[DENOISE].show(ui, &mut photo.values[DENOISE]);
    // Below the slider, so that it does not move while dragging it.
    if photo.values[DENOISE] == 0.0 {
        let button = Button::new("Denoise");
        if ui.add_enabled(is_loaded, button).clicked() {
            photo.values[DENOISE] = DENOISE_FULLY;
        }
    }
    if !was_used && photo.values[DENOISE] > 0.0 {
        let usual = photo.usual_method;
        photo.background().set_denoise_method(usual);
    }
    // Here or in another layer.
    if !photo.is_denoised() {
        return None;
    }
    if let Some(method) = choose_method(ui, photo.background().denoise_method()) {
        // The network has to be there first. Until then, the other method stays.
        if method == Method::Ai && !photo.can_use_ai {
            return Some(Request::DownloadModel);
        }
        return Some(Request::DenoiseMethod(method));
    }
    match &photo.denoise {
        Status::Downloading(progress) => {
            let text = format!("Downloading… {:.0}%", progress * 100.0);
            if progress_row(ui, *progress, text) {
                return Some(Request::CancelDownload);
            }
        }
        Status::NoModel(reason) => {
            if let Some(reason) = reason {
                ui.label(RichText::new(reason).color(theme::accent()));
            }
            ui.label(dim("Needs a model that has to be downloaded once"));
            let button = Button::new("Download…");
            if ui.add_enabled(is_loaded, button).clicked() {
                return Some(Request::DownloadModel);
            }
        }
        Status::Working { progress, slow } => {
            let text = format!("Denoising… {:.0}%", progress * 100.0);
            if progress_row(ui, *progress, text) {
                photo.values[DENOISE] = 0.0;
            }
            if *slow {
                ui.label(dim(
                    "Takes longer, as the graphics card does not support it. “Classic” is faster",
                ));
            }
        }
        Status::Failed(error) => {
            ui.label(RichText::new(error).color(theme::accent()));
            if ui.button("Try again").clicked() {
                return Some(Request::RetryDenoise);
            }
        }
        Status::Idle => {}
    }
    None
}

/// Returns what the user clicks.
fn choose_method(ui: &mut Ui, method: Method) -> Option<Method> {
    let methods = [
        (
            Method::Classic,
            "Classic",
            "Fast on any computer, without AI",
        ),
        (
            Method::Ai,
            "AI",
            "Keeps more details. A neural network, which has to be downloaded once",
        ),
    ];
    // With a fixed height, the label is in line with the buttons.
    let size = vec2(ui.available_width(), 24.0);
    let layout = Layout::left_to_right(Align::Center);
    let row = ui.allocate_ui_with_layout(size, layout, |ui| {
        ui.label("Method");
        let clicked = methods.map(|(choice, name, hint)| {
            let button = Button::new(name).selected(method == choice);
            let clicked = ui.add(button).on_hover_text(hint).clicked();
            (clicked && method != choice).then_some(choice)
        });
        clicked.into_iter().flatten().next()
    });
    row.inner
}

/// Returns true if the user wants to cancel.
pub fn progress_row(ui: &mut Ui, progress: f32, text: String) -> bool {
    let size = vec2(ui.available_width(), 20.0);
    let layout = Layout::right_to_left(Align::Center);
    let row = ui.allocate_ui_with_layout(size, layout, |ui| {
        let cancel = ui.button("Cancel").clicked();
        ui.add(ProgressBar::new(progress).text(RichText::new(text).size(12.0)));
        cancel
    });
    row.inner
}

fn crop_content(ui: &mut Ui, photo: &PanelPhoto) -> bool {
    if let Some(size) = photo.size {
        let text = match &*photo.crop {
            Some(crop) => crop.summary(size),
            None => Crop::WHOLE.summary(size),
        };
        ui.label(RichText::new(text).color(theme::text_dim()));
    }
    let button = Button::new("Crop & straighten…");
    ui.add_enabled(photo.size.is_some(), button)
        .on_hover_text("R")
        .clicked()
}

fn perspective_content(ui: &mut Ui, photo: &PanelPhoto) -> bool {
    let perspective = photo.crop.map(|crop| crop.perspective);
    let text = match perspective.filter(|perspective| !perspective.is_flat()) {
        Some(perspective) => {
            let [vertical, horizontal] = perspective.tilt();
            format!("Vertical {vertical:+.1}°  ·  Horizontal {horizontal:+.1}°")
        }
        None => "Not corrected".to_owned(),
    };
    ui.label(RichText::new(text).color(theme::text_dim()));
    ui.add_enabled(photo.size.is_some(), Button::new("Correct perspective…"))
        .on_hover_text("R")
        .clicked()
}

fn retouch_content(ui: &mut Ui, photo: &PanelPhoto) -> bool {
    let text = match photo.retouch.len() {
        0 => "Healing, cloning, spot removal and AI object removal".to_owned(),
        1 => "1 place retouched".to_owned(),
        count => format!("{count} places retouched"),
    };
    ui.label(RichText::new(text).color(theme::text_dim()));
    ui.add_enabled(photo.size.is_some(), Button::new("Retouch…"))
        .on_hover_text("H")
        .clicked()
}

fn rows(ui: &mut Ui, photo: &PanelPhoto, choose: fn(&Info) -> &Vec<Row>, missing: &str) {
    let dim = |text: &str| RichText::new(text).color(theme::text_dim());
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

fn show_settings(ui: &mut Ui, settings: &[usize], photo: &mut PanelPhoto) {
    // Layers only change what the background has left over.
    let light = match photo.picture {
        Picture::Photo(loaded) if photo.layer == BACKGROUND => loaded.kelvin(),
        _ => None,
    };
    // Nothing brings the colors back above a background without any.
    let shown = [
        Some(&photo.shown.background),
        photo.shown.values(photo.layer),
    ];
    let gray = shown
        .into_iter()
        .flatten()
        .any(|values| values[BLACK_WHITE] != 0.0);
    let unused = |i: usize| gray && matches!(i, VIBRANCE | SATURATION);
    let start = photo.start();
    for &i in settings {
        if MIXER_SETTINGS.contains(&i) {
            show_mixer_slider(ui, photo.values, i);
            continue;
        }
        ui.add_enabled_ui(!unused(i), |ui| {
            let value = &mut photo.values[i];
            match light {
                Some(light) if i == TEMPERATURE => {
                    let unit = kelvin(light, *value);
                    SETTINGS[i].show_with(ui, value, &unit);
                }
                _ if i == SHARPENING => {
                    SETTINGS[i].show_colored(ui, value, "", None, start[i]);
                }
                _ => SETTINGS[i].show(ui, value),
            }
        });
    }
    if settings.iter().any(|i| unused(*i)) {
        let text = "No effect in black and white";
        ui.label(RichText::new(text).size(11.0).color(theme::text_dim()));
    }
}

fn black_white_content(ui: &mut Ui, values: &mut Values) {
    SETTINGS[BLACK_WHITE].show(ui, &mut values[BLACK_WHITE]);
    if values[BLACK_WHITE] == 0.0 {
        return;
    }
    let heading = |ui: &mut Ui, text: &str| {
        ui.label(RichText::new(text).size(12.0).color(theme::text_dim()));
    };
    heading(ui, SETTINGS[FILTER].name);
    let size = vec2(ui.available_width() / FILTERS.len() as f32, 42.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, (short, name, color)) in FILTERS.into_iter().enumerate() {
            let selected = values[FILTER] == i as f64;
            let (center, response) = color_dot(ui, size, name, color, selected);
            if response.clicked() {
                values[FILTER] = i as f64;
            }
            let color = match selected {
                true => theme::text(),
                false => theme::text_dim(),
            };
            let (at, font) = (center + vec2(0.0, 22.0), FontId::proportional(11.0));
            ui.painter()
                .text(at, Align2::CENTER_CENTER, short, font, color);
        }
    });
    heading(ui, "Brightness of each color");
    for i in BRIGHTNESSES..BRIGHTNESSES + MIXER_COLORS.len() {
        SETTINGS[i].show(ui, &mut values[i]);
    }
}

/// One curve at a time, as in the color mixer.
fn curve_content(ui: &mut Ui, curves: &mut Curves, selected: &mut usize, counts: Option<&Counts>) {
    let edited = curves.map(|curve| curve != Curve::NEUTRAL);
    color_dots(ui, &CURVE_COLORS, &edited, selected);
    let mut colors = CURVE_COLORS.map(|(_, color)| color);
    // Visible in both themes.
    colors[0] = theme::accent();
    let name = CURVE_COLORS[*selected].0;
    curve::show(ui, curves, *selected, name, colors, counts);
}

/// Moves the ends of a curve. Returns the one that the user wants to pick in the photo.
fn curve_buttons(
    ui: &mut Ui,
    curves: &mut Curves,
    selected: usize,
    counts: Option<&Counts>,
    problem: Option<&'static str>,
    picking: Option<Picking>,
) -> Option<End> {
    let mut wanted = None;
    ui.horizontal(|ui| {
        // The preview has other colors.
        let counts = counts.filter(|_| problem.is_none());
        let fitted = counts.and_then(|counts| curve::fitted(curves, selected, counts));
        let button = ui
            .add_enabled(fitted.is_some(), Button::new("Auto levels"))
            .on_hover_text("Move the ends of the curve to the darkest and brightest tones")
            .on_disabled_hover_text(problem.unwrap_or("There is nothing to stretch"));
        if button.clicked()
            && let Some(fitted) = fitted
        {
            curves[selected] = fitted;
        }
        for (end, name, hint) in [
            (
                End::Black,
                "Pick black",
                "Click something that should be black",
            ),
            (
                End::White,
                "Pick white",
                "Click something that should be white",
            ),
        ] {
            let button = Button::new(name).selected(picking == Some(Picking::End(end)));
            let button = ui
                .add_enabled(problem.is_none(), button)
                .on_hover_text(hint)
                .on_disabled_hover_text(problem.unwrap_or_default());
            if button.clicked() {
                wanted = Some(end);
            }
        }
    });
    wanted
}

/// A row to choose one of several colors. Those with edits get a small mark.
fn color_dots(ui: &mut Ui, colors: &[(&str, Color32)], edited: &[bool], selected: &mut usize) {
    // As in the color mixer, which fills the whole row.
    let size = vec2(ui.available_width() / MIXER_COLORS.len() as f32, 34.0);
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        for (i, (name, color)) in colors.iter().enumerate() {
            let (center, response) = color_dot(ui, size, name, *color, *selected == i);
            if response.clicked() {
                *selected = i;
            }
            if edited[i] {
                let mark = center + vec2(0.0, 17.0);
                ui.painter().circle_filled(mark, 2.0, theme::accent());
            }
        }
    });
}

/// One of several colors to choose from. Also returns the middle of its dot.
fn color_dot(
    ui: &mut Ui,
    size: Vec2,
    name: &str,
    color: Color32,
    selected: bool,
) -> (Pos2, Response) {
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| WidgetInfo::selected(WidgetType::RadioButton, true, selected, name));
    let painter = ui.painter();
    let center = rect.center_top() + vec2(0.0, 14.0);
    painter.circle_filled(center, 9.0, color);
    let ring = if selected {
        Some(theme::text())
    } else if response.hovered() || response.has_focus() {
        Some(theme::text_dim())
    } else {
        None
    };
    if let Some(ring) = ring {
        painter.circle_stroke(center, 12.0, Stroke::new(1.5_f32, ring));
    }
    let response = response
        .on_hover_cursor(CursorIcon::PointingHand)
        .on_hover_text(name);
    (center, response)
}

/// One color at a time, as all sliders together would be too many.
fn mixer_content(ui: &mut Ui, values: &mut Values, selected: &mut usize) {
    let settings = |color: usize| {
        let first = MIXER + color * SLIDERS_PER_COLOR;
        first..first + SLIDERS_PER_COLOR
    };
    let edited: [bool; MIXER_COLORS.len()] =
        std::array::from_fn(|i| values[settings(i)].iter().any(|value| *value != 0.0));
    color_dots(ui, &MIXER_COLORS, &edited, selected);
    for i in settings(*selected) {
        show_mixer_slider(ui, values, i);
    }
}

/// `i` is one of the `MIXER_SETTINGS`.
fn show_mixer_slider(ui: &mut Ui, values: &mut Values, i: usize) {
    let setting = &SETTINGS[i];
    match mixer_track(values, i) {
        Some(colors) => setting.show_colored(ui, &mut values[i], setting.unit, Some(&colors), 0.0),
        None => setting.show(ui, &mut values[i]),
    }
}

/// The saturation and the lightness show the color that the hue slider has made. `None`
/// for the hue itself.
fn mixer_track(values: &Values, i: usize) -> Option<[Color32; 3]> {
    let part = (i - MIXER) % SLIDERS_PER_COLOR;
    let hue = i - part;
    let Some(Track::Three([left, own, right])) = SETTINGS[hue].track else {
        return None;
    };
    let shift = (values[hue] / SETTINGS[hue].limit) as f32;
    let color = own.lerp_to_gamma(if shift < 0.0 { left } else { right }, shift.abs());
    match part {
        0 => None,
        1 => Some(paler_to_stronger(color)),
        _ => Some(darker_to_brighter(color)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixer_tracks_follow_the_hue() {
        for hue in MIXER_SETTINGS.into_iter().step_by(SLIDERS_PER_COLOR) {
            let Some(Track::Three(hues)) = SETTINGS[hue].track else {
                panic!("no colors");
            };
            for (value, color) in [-100.0, 0.0, 100.0].into_iter().zip(hues) {
                let mut values = UNEDITED;
                values[hue] = value;
                assert_eq!(mixer_track(&values, hue), None);
                assert_eq!(mixer_track(&values, hue + 1).unwrap()[2], color);
                assert_eq!(mixer_track(&values, hue + 2).unwrap()[1], color);
            }
        }
    }
}
