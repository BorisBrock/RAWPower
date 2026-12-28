//! Neutral themes, in the style of photo editing tools.

use std::cell::Cell;

use eframe::egui::{self, Color32, CornerRadius, Stroke};

/// For text and lines on photos, which look the same in all themes.
pub const ON_PHOTO: Color32 = Color32::from_rgb(232, 232, 235);

/// The histogram is always dark, as its colors add up like light.
pub const HISTOGRAM: Color32 = DARK.field;
pub const HISTOGRAM_LINE: Color32 = DARK.panel;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Theme {
    #[default]
    Dark,
    Light,
}

impl Theme {
    pub const ALL: [Self; 2] = [Self::Dark, Self::Light];

    pub fn name(self) -> &'static str {
        match self {
            Self::Dark => "Dark",
            Self::Light => "Light",
        }
    }
}

/// The color of everything that is active or should be noticed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Accent {
    #[default]
    Orange,
    Green,
    Blue,
    Purple,
    Pink,
    Gray,
}

impl Accent {
    pub const ALL: [Self; 6] = [
        Self::Orange,
        Self::Green,
        Self::Blue,
        Self::Purple,
        Self::Pink,
        Self::Gray,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Orange => "Orange",
            Self::Green => "Green",
            Self::Blue => "Blue",
            Self::Purple => "Purple",
            Self::Pink => "Pink",
            Self::Gray => "Gray",
        }
    }

    /// Darker in the light theme, as it is also used for text.
    pub fn color(self, theme: Theme) -> Color32 {
        let (dark, light) = match self {
            Self::Orange => ((255, 149, 56), (184, 84, 0)),
            Self::Green => ((112, 200, 120), (32, 122, 52)),
            Self::Blue => ((96, 170, 255), (22, 102, 204)),
            Self::Purple => ((184, 146, 255), (118, 72, 204)),
            Self::Pink => ((255, 128, 176), (190, 40, 104)),
            Self::Gray => ((190, 190, 196), (84, 84, 92)),
        };
        let (r, g, b) = match theme {
            Theme::Dark => dark,
            Theme::Light => light,
        };
        Color32::from_rgb(r, g, b)
    }
}

/// What the user can choose.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Look {
    pub theme: Theme,
    pub accent: Accent,
}

#[derive(Clone, Copy)]
struct Palette {
    background: Color32,
    canvas: Color32,
    panel: Color32,
    outline: Color32,
    field: Color32,
    track: Color32,
    thumb: Color32,
    text: Color32,
    text_dim: Color32,
}

const DARK: Palette = Palette {
    background: Color32::from_rgb(24, 24, 26),
    canvas: Color32::from_rgb(17, 17, 18),
    panel: Color32::from_rgb(35, 35, 38),
    outline: Color32::from_rgb(52, 52, 56),
    field: Color32::from_rgb(24, 24, 26),
    track: Color32::from_rgb(66, 66, 71),
    thumb: Color32::from_rgb(232, 232, 235),
    text: Color32::from_rgb(222, 222, 226),
    text_dim: Color32::from_rgb(146, 146, 153),
};

const LIGHT: Palette = Palette {
    background: Color32::from_rgb(232, 232, 234),
    canvas: Color32::from_rgb(208, 208, 210),
    panel: Color32::from_rgb(248, 248, 249),
    outline: Color32::from_rgb(208, 208, 212),
    field: Color32::from_rgb(234, 234, 236),
    track: Color32::from_rgb(190, 190, 195),
    thumb: Color32::from_rgb(72, 72, 78),
    text: Color32::from_rgb(32, 32, 36),
    text_dim: Color32::from_rgb(96, 96, 103),
};

thread_local! {
    /// Only the thread of the user interface draws something.
    static LOOK: Cell<Look> = const {
        Cell::new(Look {
            theme: Theme::Dark,
            accent: Accent::Orange,
        })
    };
}

fn palette() -> &'static Palette {
    match LOOK.get().theme {
        Theme::Dark => &DARK,
        Theme::Light => &LIGHT,
    }
}

pub fn background() -> Color32 {
    palette().background
}

pub fn canvas() -> Color32 {
    palette().canvas
}

pub fn panel() -> Color32 {
    palette().panel
}

pub fn outline() -> Color32 {
    palette().outline
}

pub fn field() -> Color32 {
    palette().field
}

pub fn track() -> Color32 {
    palette().track
}

pub fn thumb() -> Color32 {
    palette().thumb
}

pub fn text() -> Color32 {
    palette().text
}

pub fn text_dim() -> Color32 {
    palette().text_dim
}

pub fn accent() -> Color32 {
    let look = LOOK.get();
    look.accent.color(look.theme)
}

/// The accent color on a dark background, whatever the theme is.
pub fn accent_on_photo() -> Color32 {
    LOOK.get().accent.color(Theme::Dark)
}

/// For text on the accent color.
pub fn on_accent() -> Color32 {
    match LOOK.get().theme {
        Theme::Dark => DARK.background,
        Theme::Light => Color32::WHITE,
    }
}

/// Uses these colors from now on. Can be called at any time.
pub fn apply(ctx: &egui::Context, look: Look) {
    LOOK.set(look);
    ctx.set_theme(match look.theme {
        Theme::Dark => egui::Theme::Dark,
        Theme::Light => egui::Theme::Light,
    });
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.override_text_color = Some(text());
        v.panel_fill = background();
        v.window_fill = panel();
        v.window_stroke = Stroke::new(1.0_f32, outline());
        v.selection.bg_fill = accent().gamma_multiply(0.45);
        v.selection.stroke = Stroke::new(1.0_f32, text());
        v.text_cursor.stroke = Stroke::new(1.5_f32, accent());
        v.hyperlink_color = accent();
        for w in [
            &mut v.widgets.noninteractive,
            &mut v.widgets.inactive,
            &mut v.widgets.hovered,
            &mut v.widgets.active,
        ] {
            w.corner_radius = CornerRadius::same(5);
            w.expansion = 0.0;
        }
        // Buttons, and the splitters between the panels.
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, outline());
        v.widgets.inactive.weak_bg_fill = panel();
        v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, outline());
        v.widgets.hovered.weak_bg_fill = outline();
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, text_dim());
        v.widgets.hovered.fg_stroke = Stroke::new(2.0_f32, text_dim());
        v.widgets.active.weak_bg_fill = track();
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, accent());
        v.widgets.active.fg_stroke = Stroke::new(2.0_f32, accent());
        style.spacing.button_padding = egui::vec2(10.0, 5.0);
    });
}
