//! The sizes of the window and its panels, and how the brushes are set.
//!
//! They change on every step of a drag, so `SettingsDialog` saves them a moment later.

use eframe::egui::{Context, Id, containers::panel::PanelState};
use serde_json::{Value, json};

use crate::{
    brush,
    retouch::{self, Section},
    tools::{self, RAIL_WIDTH},
};

/// Names of the panels, which egui also knows them by.
pub const LIBRARY: &str = "library";
pub const TOOLS: &str = "tools";
pub const MIN_WINDOW: [f32; 2] = [900.0, 500.0];
/// Larger sizes in the file are a mistake.
const MAX_SIZE: f32 = 20_000.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Workspace {
    /// Size of the window while it is not maximized.
    pub window: [f32; 2],
    pub maximized: bool,
    /// Widths of the panels.
    pub library: f32,
    pub tools: f32,
    /// For masks. Always starts with painting.
    pub brush: brush::Brush,
    pub retouch: retouch::Brush,
    /// Of the search for dust.
    pub sensitivity: f64,
    /// Of the search for blemishes.
    pub blemishes: f64,
}

impl Default for Workspace {
    fn default() -> Self {
        Self {
            window: [1440.0, 900.0],
            maximized: false,
            library: 310.0,
            tools: tools::WIDTH,
            brush: brush::Brush::default(),
            retouch: retouch::USUAL,
            sensitivity: retouch::USUAL_SENSITIVITY,
            blemishes: retouch::USUAL_SENSITIVITY,
        }
    }
}

impl Workspace {
    /// Takes the sizes from the window as it is now.
    pub fn measure(&mut self, ctx: &Context) {
        let (maximized, fullscreen, minimized) = ctx.input(|i| {
            let window = i.viewport();
            // On macOS, egui only knows this for the start.
            let maximized = window.maximized == Some(true) && !cfg!(target_os = "macos");
            let fullscreen = window.fullscreen == Some(true);
            (maximized, fullscreen, window.minimized == Some(true))
        });
        if minimized {
            return;
        }
        if !fullscreen {
            self.maximized = maximized;
            if !maximized {
                self.window = ctx.content_rect().size().into();
            }
        }
        let width = |name| PanelState::load(ctx, Id::new(name)).map(|panel| panel.size().x);
        self.library = width(LIBRARY).unwrap_or(self.library);
        self.tools = width(TOOLS).unwrap_or(self.tools);
    }

    /// Unknown values are replaced by the default.
    pub fn from_json(json: &Value) -> Self {
        let usual = Self::default();
        let size = |path: &str, min: f32, usual: f32| {
            let value = json.pointer(path).and_then(Value::as_f64);
            value.map_or(usual, |value| (value as f32).clamp(min, MAX_SIZE))
        };
        let percent = |path: &str, usual: f64| {
            let value = json.pointer(path).and_then(Value::as_f64);
            value.map_or(usual, |value| value.clamp(0.0, 100.0))
        };
        let maximized = json.pointer("/window/maximized").and_then(Value::as_bool);
        // Named like this before there were sections.
        let section = json.pointer("/retouch/method").and_then(Value::as_str);
        Self {
            window: [
                size("/window/width", MIN_WINDOW[0], usual.window[0]),
                size("/window/height", MIN_WINDOW[1], usual.window[1]),
            ],
            maximized: maximized.unwrap_or(usual.maximized),
            library: size("/window/library", 0.0, usual.library),
            tools: size("/window/tools", 0.0, usual.tools - RAIL_WIDTH) + RAIL_WIDTH,
            brush: brush::Brush {
                size: percent("/brush/size", usual.brush.size),
                softness: percent("/brush/softness", usual.brush.softness),
                strength: percent("/brush/strength", usual.brush.strength),
                ..usual.brush
            },
            retouch: retouch::Brush {
                section: match section {
                    Some("Heal") => Section::Heal,
                    Some("Copy") => Section::Clone,
                    Some("Spots") => Section::Spots,
                    Some("Blemishes") => Section::Blemishes,
                    Some("Remove") => Section::Objects,
                    _ => usual.retouch.section,
                },
                size: percent("/retouch/size", usual.retouch.size),
                softness: percent("/retouch/softness", usual.retouch.softness),
            },
            sensitivity: percent("/retouch/sensitivity", usual.sensitivity),
            blemishes: percent("/retouch/blemishes", usual.blemishes),
        }
    }

    pub fn to_json(self) -> Value {
        json!({
            "window": {
                "width": self.window[0],
                "height": self.window[1],
                "maximized": self.maximized,
                "library": self.library,
                // Without the tabs, as they were not next to the tools in older versions.
                "tools": self.tools - RAIL_WIDTH,
            },
            "brush": {
                "size": self.brush.size,
                "softness": self.brush.softness,
                "strength": self.brush.strength,
            },
            "retouch": {
                "method": match self.retouch.section {
                    Section::Heal => "Heal",
                    Section::Clone => "Copy",
                    Section::Spots => "Spots",
                    Section::Blemishes => "Blemishes",
                    Section::Objects => "Remove",
                },
                "size": self.retouch.size,
                "softness": self.retouch.softness,
                "sensitivity": self.sensitivity,
                "blemishes": self.blemishes,
            },
        })
    }
}
