//! The icons of the toolbar, the tabs and the start screen. They are painted, as the font has only a few of
//! them, in different sizes and styles.

use std::f32::consts::{FRAC_PI_2, PI};

use eframe::egui::{
    Atom, Button, Color32, Id, IntoAtoms, Painter, Pos2, Rect, Response, Shape, Stroke, Ui, Vec2,
    Widget, WidgetInfo, WidgetType, pos2, vec2,
};

use crate::theme;

/// All buttons of the toolbar have the same height.
pub const BUTTON_HEIGHT: f32 = 32.0;
/// Of buttons without a text.
pub const BUTTON_WIDTH: f32 = 38.0;
/// Of an icon without a text next to it.
const LARGE: f32 = 22.0;
const SMALL: f32 = 17.0;
/// The icons are drawn on a grid with this many units in both directions.
const GRID: f32 = 24.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Symbol {
    Fit,
    Export,
    Crop,
    /// A plaster, as it heals the photo.
    Retouch,
    /// A picture whose halves differ.
    Compare,
    /// A magic wand.
    Auto,
    /// An arrow up: takes the edits from the photo.
    Copy,
    /// The same arrow down: puts them onto the photo.
    Paste,
    Reset,
    Folder,
    /// A closed box with a lid.
    Archive,
    /// The photo is not on this computer yet.
    Cloud,
    MemoryCard,
    Star,
    /// The sun.
    Light,
    /// Three circles that overlap, like when mixing colors.
    Color,
    /// A triangle, as other apps use it for sharpness.
    Detail,
    /// A square seen from below.
    Shape,
    /// A square with grain.
    Effects,
    Info,
    /// A frame inside of a photo.
    Navigator,
    /// Two halves of a circle, one of them filled.
    Hdr,
    /// Sheets on top of each other.
    Focus,
    /// Stars with four points.
    Stars,
    /// A wide picture that is bent.
    Panorama,
    /// A person who is hardly there.
    Empty,
    /// Fireworks.
    Lights,
}

/// A button of the toolbar with an icon.
pub struct SymbolButton {
    symbol: Symbol,
    name: &'static str,
    has_text: bool,
    selected: bool,
}

impl SymbolButton {
    /// Only shows the icon. The name is for screen readers.
    pub fn new(symbol: Symbol, name: &'static str) -> Self {
        Self {
            symbol,
            name,
            has_text: false,
            selected: false,
        }
    }

    /// Shows the icon and the name.
    pub fn with_text(symbol: Symbol, name: &'static str) -> Self {
        Self {
            has_text: true,
            ..Self::new(symbol, name)
        }
    }

    pub fn selected(self, selected: bool) -> Self {
        Self { selected, ..self }
    }
}

impl Widget for SymbolButton {
    fn ui(self, ui: &mut Ui) -> Response {
        let Self {
            symbol,
            name,
            has_text,
            selected,
        } = self;
        let id = Id::new("symbol");
        let icon = |size: f32| Atom::custom(id, Vec2::splat(size));
        let (atoms, width) = match has_text {
            true => ((icon(SMALL), name).into_atoms(), 0.0),
            false => (icon(LARGE).into_atoms(), BUTTON_WIDTH),
        };
        let padding = ui.spacing().button_padding;
        if !has_text {
            // Whole points, as buttons round it.
            ui.spacing_mut().button_padding.x = (BUTTON_WIDTH - LARGE) / 2.0;
        }
        let shown = Button::new(atoms)
            .selected(selected)
            .min_size(vec2(width, BUTTON_HEIGHT))
            .atom_ui(ui);
        ui.spacing_mut().button_padding = padding;
        if let Some(rect) = shown.rect(id) {
            symbol.paint(ui.painter(), rect, theme::text());
        }
        let enabled = ui.is_enabled();
        shown
            .response
            .widget_info(|| WidgetInfo::selected(WidgetType::Button, enabled, selected, name));
        shown.response
    }
}

impl Symbol {
    pub fn paint(self, painter: &Painter, rect: Rect, color: Color32) {
        let pen = Pen {
            painter,
            rect,
            stroke: Stroke::new(rect.width() * 1.8 / GRID, color),
        };
        match self {
            Self::Hdr => {
                pen.closed(arc((12.0, 12.0), 8.5, 0.0, 2.0 * PI));
                // Lines, as only convex shapes can be filled.
                for y in 0..7 {
                    let y = 6.0 + 2.0 * y as f32;
                    let half = (8.0_f32.powi(2) - (y - 12.0).powi(2)).sqrt();
                    pen.line(&[(12.0, y), (12.0 + half, y)]);
                }
            }
            Self::Focus => {
                pen.closed([(12.0, 3.0), (21.5, 8.0), (12.0, 13.0), (2.5, 8.0)]);
                pen.line(&[(2.5, 12.3), (12.0, 17.3), (21.5, 12.3)]);
                pen.line(&[(2.5, 16.5), (12.0, 21.5), (21.5, 16.5)]);
            }
            Self::Stars => {
                pen.sparkle((9.5, 13.5), 8.5);
                pen.sparkle((19.0, 5.5), 4.5);
            }
            Self::Panorama => {
                let bent = |x: f32, y: f32| (x, y - (x - 12.0).powi(2) * (y - 12.0) / -260.0);
                let across = || (0..=10).map(|i| 1.5 + 2.1 * i as f32);
                let top = across().map(|x| bent(x, 7.5));
                pen.closed(top.chain(across().rev().map(|x| bent(x, 16.5))));
            }
            Self::Empty => {
                // Dashes.
                for i in 0..5 {
                    let from = 2.0 * PI * i as f32 / 5.0;
                    pen.line(&arc((12.0, 7.0), 4.3, from, from + 0.8));
                }
                for i in 0..4 {
                    let from = PI + PI * i as f32 / 4.0;
                    pen.line(&arc((12.0, 22.0), 8.0, from + 0.08, from + 0.58));
                }
            }
            Self::Lights => {
                for i in 0..8 {
                    let (sin, cos) = (PI * i as f32 / 4.0).sin_cos();
                    let at = |far: f32| (12.0 + far * cos, 10.5 + far * sin);
                    // The one below is where it came from.
                    let end = if i == 2 { 12.0 } else { 8.5 };
                    pen.line(&[at(3.5), at(end)]);
                }
            }
            Self::Fit => {
                // The corners of a frame.
                for (x, y) in [(3.0, 3.0), (21.0, 3.0), (21.0, 21.0), (3.0, 21.0)] {
                    let inwards = |from: f32, by: f32| from + by * (12.0 - from).signum();
                    pen.line(&[(x, inwards(y, 6.0)), (x, y), (inwards(x, 6.0), y)]);
                }
            }
            Self::Cloud => {
                // Three arcs above a flat base.
                let mut points = Vec::new();
                for (x, y, radius, from, to) in [
                    (7.0, 14.5, 4.5, 90.0, 255.0),
                    (12.5, 10.5, 5.8, 195.0, 345.0),
                    (18.0, 15.0, 4.0, 285.0, 450.0),
                ] {
                    points.extend((0..=8).map(|i| {
                        let angle: f32 = from + (to - from) * i as f32 / 8.0;
                        let (sin, cos) = angle.to_radians().sin_cos();
                        (x + radius * cos, y + radius * sin)
                    }));
                }
                points.push(points[0]);
                pen.line(&points);
            }
            Self::Export => {
                pen.line(&[(12.0, 15.5), (12.0, 3.0)]);
                pen.line(&[(7.0, 8.0), (12.0, 3.0), (17.0, 8.0)]);
                pen.line(&[(3.0, 14.5), (3.0, 21.0), (21.0, 21.0), (21.0, 14.5)]);
            }
            Self::Crop => {
                pen.line(&[(6.0, 1.5), (6.0, 18.0), (22.5, 18.0)]);
                pen.line(&[(1.5, 6.0), (18.0, 6.0), (18.0, 22.5)]);
            }
            Self::Retouch => {
                let turned = |x: f32, y: f32| {
                    let (sin, cos) = (-PI / 4.0).sin_cos();
                    (12.0 + x * cos - y * sin, 12.0 + x * sin + y * cos)
                };
                let outline = rounded((-11.5, -5.0), (11.5, 5.0), 4.5);
                pen.closed(outline.into_iter().map(|(x, y)| turned(x, y)));
                for x in [-4.6, 4.6] {
                    pen.line(&[turned(x, -5.0), turned(x, 5.0)]);
                }
                for (x, y) in [(-1.6, -1.6), (1.6, -1.6), (-1.6, 1.6), (1.6, 1.6)] {
                    pen.dot(turned(x, y), 0.95);
                }
            }
            Self::Compare => {
                pen.closed(rounded((2.0, 4.5), (22.0, 19.5), 2.0));
                let half = Rect::from_min_max(pen.at((12.0, 4.5)), pen.at((22.0, 19.5)));
                painter.rect_filled(half, 0.0, color);
                pen.line(&[(12.0, 1.5), (12.0, 22.5)]);
            }
            Self::Auto => {
                pen.line(&[(2.5, 21.5), (14.5, 9.5)]);
                pen.sparkle((17.0, 6.5), 5.5);
                pen.sparkle((6.0, 6.0), 3.5);
                pen.sparkle((18.5, 18.0), 3.5);
            }
            Self::Copy => pen.closed(BLOCK_ARROW),
            Self::Paste => pen.closed(BLOCK_ARROW.map(|(x, y)| (x, GRID - y))),
            Self::Reset => {
                // Counterclockwise, like the arrows of the sliders.
                pen.line(&arc((12.0, 12.5), 8.5, 1.12 * PI, 2.8 * PI));
                pen.line(&[(3.5, 3.5), (3.9, 9.6), (10.0, 9.2)]);
            }
            Self::Folder => {
                // With a tab at the top left.
                let mut outline = rounded((2.0, 6.5), (22.0, 20.0), 2.0);
                let right = outline.split_off(outline.len() / 4 * 3);
                outline.truncate(outline.len() / 3 * 2);
                outline.extend(arc((4.0, 6.0), 2.0, PI, 1.5 * PI));
                outline.extend([(9.0, 4.0), (11.5, 6.5)]);
                outline.extend(right);
                pen.closed(outline);
                pen.line(&[(2.0, 10.5), (22.0, 10.5)]);
            }
            Self::Archive => {
                pen.closed(rounded((2.0, 3.5), (22.0, 9.0), 1.0));
                pen.line(&[(4.0, 9.0), (4.0, 20.5), (20.0, 20.5), (20.0, 9.0)]);
                pen.line(&[(9.5, 13.5), (14.5, 13.5)]);
            }
            Self::MemoryCard => {
                // An SD card: one corner is cut off, and it has contacts.
                let mut outline = rounded((4.5, 2.0), (19.5, 22.0), 2.0);
                outline.truncate(outline.len() / 2);
                outline.extend([(4.5, 8.0), (10.5, 2.0)]);
                outline.extend(arc((17.5, 4.0), 2.0, 1.5 * PI, 2.0 * PI));
                pen.closed(outline);
                for x in [11.0, 13.75, 16.5] {
                    pen.line(&[(x, 5.5), (x, 9.0)]);
                }
            }
            Self::Star => pen.closed((0..10).map(|i| {
                let radius = if i % 2 == 0 { 10.5 } else { 4.6 };
                let (sin, cos) = (i as f32 * PI / 5.0 - FRAC_PI_2).sin_cos();
                (12.0 + radius * cos, 12.8 + radius * sin)
            })),
            Self::Light => {
                pen.closed(circle((12.0, 12.0), 4.5));
                for i in 0..8 {
                    let (sin, cos) = (i as f32 * PI / 4.0).sin_cos();
                    let at = |radius: f32| (12.0 + radius * cos, 12.0 + radius * sin);
                    pen.line(&[at(7.8), at(10.8)]);
                }
            }
            Self::Color => {
                for center in [(12.0, 8.2), (7.8, 15.4), (16.2, 15.4)] {
                    pen.closed(circle(center, 6.2));
                }
            }
            Self::Detail => {
                pen.closed([(12.0, 3.0), (22.0, 20.5), (2.0, 20.5)]);
                let half = [(12.0, 3.0), (22.0, 20.5), (12.0, 20.5)].map(|point| pen.at(point));
                let half = Shape::convex_polygon(half.to_vec(), color, Stroke::NONE);
                painter.add(half);
            }
            Self::Shape => {
                pen.closed([(7.0, 4.0), (17.0, 4.0), (22.0, 20.0), (2.0, 20.0)]);
                pen.line(&[(12.0, 4.0), (12.0, 20.0)]);
                pen.line(&[(5.0, 10.5), (19.0, 10.5)]);
            }
            Self::Effects => {
                pen.closed(rounded((2.5, 2.5), (21.5, 21.5), 3.0));
                for (x, y, radius) in [
                    (7.5, 7.5, 1.0),
                    (12.5, 6.5, 0.7),
                    (16.5, 9.0, 1.2),
                    (8.0, 12.5, 1.3),
                    (12.5, 11.5, 1.6),
                    (16.5, 14.0, 1.7),
                    (7.5, 17.0, 1.7),
                    (12.3, 16.8, 1.9),
                    (17.2, 18.2, 1.3),
                ] {
                    pen.dot((x, y), radius);
                }
            }
            Self::Info => {
                pen.closed(circle((12.0, 12.0), 9.8));
                pen.dot((12.0, 7.4), 1.4);
                pen.line(&[(12.0, 11.0), (12.0, 17.2)]);
            }
            Self::Navigator => {
                pen.closed(rounded((2.0, 4.0), (22.0, 20.0), 2.0));
                pen.closed(rounded((10.5, 10.5), (18.5, 16.5), 0.5));
            }
        }
    }
}

type Point = (f32, f32);

/// Points up. Wide, to look different from the arrow of the export.
const BLOCK_ARROW: [Point; 7] = [
    (12.0, 3.0),
    (21.0, 12.0),
    (16.0, 12.0),
    (16.0, 21.0),
    (8.0, 21.0),
    (8.0, 12.0),
    (3.0, 12.0),
];

/// Clockwise if `to` is larger, starting at the right.
fn arc((x, y): Point, radius: f32, from: f32, to: f32) -> Vec<Point> {
    let steps = ((to - from).abs() / 0.2).ceil().max(1.0) as usize;
    (0..=steps)
        .map(|step| {
            let (sin, cos) = (from + (to - from) * step as f32 / steps as f32).sin_cos();
            (x + radius * cos, y + radius * sin)
        })
        .collect()
}

fn circle(center: Point, radius: f32) -> Vec<Point> {
    let mut points = arc(center, radius, 0.0, 2.0 * PI);
    // The same as the first one.
    points.pop();
    points
}

fn rounded((left, top): Point, (right, bottom): Point, radius: f32) -> Vec<Point> {
    let corners = [
        (right - radius, bottom - radius),
        (left + radius, bottom - radius),
        (left + radius, top + radius),
        (right - radius, top + radius),
    ];
    let quarter = |(i, center)| {
        let from = i as f32 * FRAC_PI_2;
        arc(center, radius, from, from + FRAC_PI_2)
    };
    corners.into_iter().enumerate().flat_map(quarter).collect()
}

struct Pen<'a> {
    painter: &'a Painter,
    rect: Rect,
    stroke: Stroke,
}

impl Pen<'_> {
    fn at(&self, (x, y): Point) -> Pos2 {
        self.rect.lerp_inside(pos2(x, y).to_vec2() / GRID)
    }

    fn line(&self, points: &[Point]) {
        let points = points.iter().map(|point| self.at(*point)).collect();
        self.painter.add(Shape::line(points, self.stroke));
    }

    fn closed(&self, points: impl IntoIterator<Item = Point>) {
        let points = points.into_iter().map(|point| self.at(point)).collect();
        self.painter.add(Shape::closed_line(points, self.stroke));
    }

    fn dot(&self, center: Point, radius: f32) {
        let radius = radius * self.rect.width() / GRID;
        self.painter
            .circle_filled(self.at(center), radius, self.stroke.color);
    }

    /// A star with four points.
    fn sparkle(&self, (x, y): Point, size: f32) {
        let center = self.at((x, y));
        let inner = 0.24 * size;
        let tips = [(0.0, -size), (size, 0.0), (0.0, size), (-size, 0.0)];
        let dents = [
            (inner, -inner),
            (inner, inner),
            (-inner, inner),
            (-inner, -inner),
        ];
        for ((tip, dent), before) in tips.into_iter().zip(dents).zip([3, 0, 1, 2]) {
            // Only convex shapes can be filled.
            let corner = |(dx, dy): Point| self.at((x + dx, y + dy));
            let points = vec![center, corner(dents[before]), corner(tip), corner(dent)];
            let shape = Shape::convex_polygon(points, self.stroke.color, Stroke::NONE);
            self.painter.add(shape);
        }
    }
}
