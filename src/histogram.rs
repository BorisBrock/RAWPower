//! Shows how many dark and bright pixels the edited photo has, and below that how it was
//! taken, or the color below the pointer.

use std::{sync::mpsc, time::Duration};

use eframe::egui::{
    Align2, Color32, Context, FontId, Mesh, Rect, Response, Sense, Shape, Stroke, StrokeKind, Ui,
    WidgetInfo, WidgetType, pos2, vec2,
};

use crate::{
    gpu::{Corners, GpuPhoto, Readback, Renderer},
    info::{Info, Row},
    layers::Stack,
    theme,
};

const HEIGHT: f32 = 84.0;
const LINE_HEIGHT: f32 = 18.0;
const BINS: usize = 128;
/// While the GPU is still busy, look again after this time.
const POLL: Duration = Duration::from_millis(8);

/// This part of the bars may be cut off at the top. Otherwise, a single tall one would make
/// all others tiny.
const CUT_OFF: f32 = 0.015;
/// This part of the photo may be darker or brighter than its `ends`, such as single bright dots.
const BEYOND_ENDS: f32 = 1e-3;
/// Closer `ends` are no use: stretching them would only show noise.
const MIN_RANGE: f32 = 0.1;
/// Areas are only reported as lost from this part of the photo on.
const LOST: f32 = 1e-5;
const COLORS: [Color32; 3] = [
    Color32::from_rgb(232, 96, 90),
    Color32::from_rgb(92, 200, 96),
    Color32::from_rgb(106, 134, 240),
];
/// The rows of the info tab that are shown below the histogram, and those that appear when
/// pointing at them.
const SHORT: [&str; 4] = ["Shutter", "Aperture", "ISO", "Focal length"];
const MORE: [&str; 3] = ["Camera", "Lens", "Compensation"];

/// Pixels of the small copy of the photo.
#[derive(Clone, PartialEq, Debug)]
pub struct Counts {
    /// For each brightness of red, green and blue.
    pub bins: [[u32; BINS]; 3],
    /// Plain black.
    black: u32,
    /// Where red, green and blue are as bright as possible.
    full: [u32; 3],
    all: u32,
}

/// Which lost areas are marked in the photo.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct Clipping {
    pub shadows: bool,
    pub highlights: bool,
}

impl Clipping {
    pub fn toggle(&mut self) {
        let show = !(self.shadows && self.highlights);
        *self = Self {
            shadows: show,
            highlights: show,
        };
    }

    pub fn is_any(self) -> bool {
        self.shadows || self.highlights
    }
}

/// Photo, its visible part, settings, and `lut_changes`: all that changes the histogram.
type Key = (u64, Corners, Stack, u64);

pub struct Histogram {
    renderer: Renderer,
    /// What `counts`, or the pending ones, were made from.
    key: Option<Key>,
    pending: Option<(Readback, mpsc::Receiver<bool>)>,
    counts: Option<Box<Counts>>,
}

impl Histogram {
    pub fn new(renderer: Renderer) -> Self {
        Self {
            renderer,
            key: None,
            pending: None,
            counts: None,
        }
    }

    pub fn counts(&self) -> Option<&Counts> {
        self.counts.as_deref()
    }

    /// `corners` are those of the cropped photo, as in `GpuPhoto::paint`.
    pub fn update(&mut self, ctx: &Context, photo: Option<(&GpuPhoto, Corners, &Stack)>) {
        if let Some((readback, ready)) = &self.pending {
            self.renderer.poll();
            match ready.try_recv() {
                Ok(true) => {
                    self.counts = Some(count(&readback.pixels()));
                    self.pending = None;
                }
                Ok(false) | Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        let Some((photo, corners, stack)) = photo else {
            self.key = None;
            self.pending = None;
            self.counts = None;
            return;
        };
        let changes = self.renderer.lut_changes();
        let key = (photo.id(), corners, stack.clone(), changes);
        // One at a time, so that fast drags do not pile up work.
        if self.pending.is_none() && self.key.as_ref() != Some(&key) {
            self.key = Some(key);
            self.pending = Some(self.renderer.read_back(photo, corners, stack));
        }
        if self.pending.is_some() {
            ctx.request_repaint_after(POLL);
        }
    }
}

impl Counts {
    const NONE: Self = Self {
        bins: [[0; BINS]; 3],
        black: 0,
        full: [0; 3],
        all: 0,
    };

    fn is_lost(&self, count: u32) -> bool {
        count > 0 && count as f32 >= self.all as f32 * LOST
    }

    pub fn has_lost_shadows(&self) -> bool {
        self.is_lost(self.black)
    }

    /// For red, green and blue.
    pub fn lost_highlights(&self) -> [bool; 3] {
        self.full.map(|count| self.is_lost(count))
    }

    /// Where the tones begin and end, from 0 to 1, for one of the colors or all together. `None` if
    /// there are hardly any different ones.
    pub fn ends(&self, color: Option<usize>) -> Option<[f32; 2]> {
        let allowed = (self.all as f32 * BEYOND_ENDS) as u32;
        let (mut low, mut high) = (BINS - 1, 0);
        // Together, no color may be cut off.
        for bins in color.map_or(&self.bins[..], |color| &self.bins[color..=color]) {
            let exceeds = |sum: &mut u32, count: &u32| {
                *sum += count;
                Some(*sum > allowed)
            };
            low = low.min(bins.iter().scan(0, exceeds).position(|found| found)?);
            let from_top = bins.iter().rev().scan(0, exceeds).position(|found| found)?;
            high = high.max(BINS - 1 - from_top);
        }
        // A bar has several of the 256 values: from its first one to its last one.
        let width = 256 / BINS;
        let ends = [low * width, (high + 1) * width - 1].map(|value| value as f32 / 255.0);
        (ends[1] - ends[0] >= MIN_RANGE).then_some(ends)
    }

    /// A smooth outline for one of the colors, or all together: a height from 0 to 1 for each
    /// brightness.
    pub fn outline(&self, color: Option<usize>) -> [f32; BINS] {
        let bins = match color {
            Some(color) => self.bins[color],
            None => std::array::from_fn(|bin| self.bins.iter().map(|bins| bins[bin]).sum()),
        };
        smooth(&bins, highest(&[bins]))
    }
}

/// Heights from 0 to 1, without the steps between single bars.
fn smooth(bins: &[u32; BINS], highest: f32) -> [f32; BINS] {
    let height = |bin: usize| (bins[bin] as f32 / highest).min(1.0);
    std::array::from_fn(|bin| {
        let (before, after) = (bin.saturating_sub(1), (bin + 1).min(BINS - 1));
        (height(before) + 2.0 * height(bin) + height(after)) / 4.0
    })
}

/// How many pixels a bar of full height stands for.
fn highest(colors: &[[u32; BINS]]) -> f32 {
    // Black and white areas would make everything else tiny.
    let inner = colors.iter().flat_map(|bins| &bins[1..BINS - 1]);
    let mut inner: Vec<u32> = inner.copied().filter(|count| *count > 0).collect();
    inner.sort_unstable();
    let cut_off = (inner.len() as f32 * CUT_OFF) as usize;
    let highest = inner.iter().rev().nth(cut_off);
    highest.copied().unwrap_or(1) as f32
}

/// Not on several threads: those of rayon may be busy for seconds, such as with the search for
/// dust, and the user interface would have to wait for them.
fn count(pixels: &[u8]) -> Box<Counts> {
    // Most of it follows from this, which keeps the loop short.
    let mut values = [[0_u32; 256]; 3];
    let mut black = 0;
    let (pixels, _) = pixels.as_chunks::<4>();
    for &[r, g, b, _] in pixels {
        values[0][usize::from(r)] += 1;
        values[1][usize::from(g)] += 1;
        values[2][usize::from(b)] += 1;
        black += u32::from(r | g | b == 0);
    }
    let mut counts = Box::new(Counts {
        black,
        full: values.map(|values| values[255]),
        all: pixels.len() as u32,
        ..Counts::NONE
    });
    for (bins, values) in counts.bins.iter_mut().zip(&values) {
        for (value, count) in values.iter().enumerate() {
            bins[value * BINS / 256] += count;
        }
    }
    counts
}

/// `color` is the one below the pointer, from 0 to 1. Returns the lost areas that the photo
/// should show: those in `clipping`, and what the user points at.
pub fn show(
    ui: &mut Ui,
    counts: Option<&Counts>,
    info: Option<&Info>,
    color: Option<[f32; 3]>,
    clipping: &mut Clipping,
) -> Clipping {
    let size = vec2(ui.available_width(), HEIGHT);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let color = color.map(|color| color.map(|value| (value * 255.0).round() as u8));
    paint(ui, rect, counts);
    if let Some(color) = color {
        for (value, color) in color.into_iter().zip(COLORS) {
            let x = rect.left() + rect.width() * (f32::from(value) + 0.5) / 256.0;
            ui.painter_at(rect).vline(x, rect.y_range(), (1.5, color));
        }
    }
    let shown = corners(ui, rect, counts, clipping);
    let size = vec2(ui.available_width(), LINE_HEIGHT);
    let (line, response) = ui.allocate_exact_size(size, Sense::hover());
    match color {
        Some(color) => show_color(ui, line, &response, color),
        None => show_info(ui, line, response, info),
    }
    shown
}

fn paint(ui: &Ui, rect: Rect, counts: Option<&Counts>) {
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 5.0, theme::HISTOGRAM);
    for quarter in 1..4 {
        let x = rect.left() + rect.width() * quarter as f32 / 4.0;
        painter.vline(x, rect.y_range(), (1.0, theme::HISTOGRAM_LINE));
    }
    let Some(counts) = counts else {
        return;
    };
    let highest = highest(&counts.bins);
    let outlines = counts.bins.each_ref().map(|bins| smooth(bins, highest));
    // In the middle of the values that were counted, and flat up to the edges.
    let point = |i: usize| {
        let x = (i as f32 - 0.5).clamp(0.0, BINS as f32) / BINS as f32;
        let bin = i.saturating_sub(1).min(BINS - 1);
        let heights = outlines.map(|outline| outline[bin] * (HEIGHT - 4.0));
        (rect.left() + x * rect.width(), heights)
    };
    let mut mesh = Mesh::default();
    for i in 0..=BINS {
        paint_section(&mut mesh, rect.bottom(), point(i), point(i + 1));
    }
    painter.add(mesh);
    // Also hides the jagged edges of the mesh.
    for (channel, color) in COLORS.into_iter().enumerate() {
        let points = (0..BINS + 2).map(|i| {
            let (x, heights) = point(i);
            // Out of sight where there is nothing.
            let height = Some(heights[channel]).filter(|height| *height > 0.0);
            pos2(x, rect.bottom() - height.unwrap_or(-2.0))
        });
        let stroke = Stroke::new(1.0_f32, color.gamma_multiply(0.8));
        painter.add(Shape::line(points.collect(), stroke));
    }
}

/// The areas of the three colors between two places, each with the heights there.
fn paint_section(
    mesh: &mut Mesh,
    bottom: f32,
    (left, from): (f32, [f32; 3]),
    (right, to): (f32, [f32; 3]),
) {
    let at = |t: f32| [0, 1, 2].map(|c| from[c] + (to[c] - from[c]) * t);
    // Between the places where two of them cross, their order stays the same.
    let crossing = |(a, b): (usize, usize)| {
        let (before, after) = (from[a] - from[b], to[a] - to[b]);
        (before * after < 0.0).then(|| before / (before - after))
    };
    let mut stops = vec![0.0, 1.0];
    stops.extend([(0, 1), (0, 2), (1, 2)].into_iter().filter_map(crossing));
    stops.sort_by(f32::total_cmp);
    for stop in stops.windows(2) {
        let (start, end, middle) = (at(stop[0]), at(stop[1]), at((stop[0] + stop[1]) / 2.0));
        let [x0, x1] = [stop[0], stop[1]].map(|t| left + (right - left) * t);
        let mut order = [0, 1, 2];
        order.sort_by(|a, b| middle[*a].total_cmp(&middle[*b]));
        // Where the areas of several colors overlap, their light adds up.
        let mut color = [215_u8; 3];
        let mut below = [0.0; 2];
        for channel in order {
            let above = [start[channel], end[channel]];
            let [r, g, b] = color;
            let fill = Color32::from_rgb(r, g, b).gamma_multiply(0.75);
            let first = mesh.vertices.len() as u32;
            for (x, height) in [
                (x0, below[0]),
                (x1, below[1]),
                (x0, above[0]),
                (x1, above[1]),
            ] {
                mesh.colored_vertex(pos2(x, bottom - height), fill);
            }
            mesh.add_triangle(first, first + 1, first + 2);
            mesh.add_triangle(first + 1, first + 2, first + 3);
            below = above;
            color[channel] = 70;
        }
    }
}

/// The two triangles that tell whether anything is lost, and show where.
fn corners(ui: &Ui, rect: Rect, counts: Option<&Counts>, clipping: &mut Clipping) -> Clipping {
    let shadows = counts.is_some_and(Counts::has_lost_shadows);
    let highlights = counts.map_or([false; 3], Counts::lost_highlights);
    let mut shown = *clipping;
    for (name, lost, corner, on, shown) in [
        (
            "Show lost shadows",
            [shadows; 3],
            Align2::LEFT_TOP,
            &mut clipping.shadows,
            &mut shown.shadows,
        ),
        (
            "Show lost highlights",
            highlights,
            Align2::RIGHT_TOP,
            &mut clipping.highlights,
            &mut shown.highlights,
        ),
    ] {
        let button = corner.align_size_within_rect(vec2(22.0, 22.0), rect);
        let response = ui.interact(button, ui.id().with(name), Sense::click());
        if response.clicked() {
            *on = !*on;
        }
        let is_on = *on;
        response.widget_info(|| WidgetInfo::selected(WidgetType::Checkbox, true, is_on, name));
        *shown = is_on || response.hovered();

        let painter = ui.painter();
        let area = button.shrink(3.0);
        // Bars may be behind it.
        painter.rect_filled(area, 3.0, theme::HISTOGRAM);
        let color = match lost {
            [false, false, false] => Color32::TRANSPARENT,
            _ => {
                let [r, g, b] = lost.map(|lost| if lost { 235 } else { 70 });
                Color32::from_rgb(r, g, b)
            }
        };
        let outline = if *shown {
            theme::accent_on_photo()
        } else if color == Color32::TRANSPARENT {
            Color32::from_gray(110)
        } else {
            color
        };
        if is_on {
            painter.rect_stroke(area, 3.0, (1.0, outline), StrokeKind::Inside);
        }
        let area = area.shrink(4.0);
        let inner = match corner {
            Align2::LEFT_TOP => area.left_bottom(),
            _ => area.right_bottom(),
        };
        let points = vec![area.left_top(), area.right_top(), inner];
        painter.add(Shape::convex_polygon(points, color, (1.0, outline)));
        response.on_hover_text(format!("{name} (J)"));
    }
    shown
}

fn show_color(ui: &Ui, line: Rect, response: &Response, color: [u8; 3]) {
    let [r, g, b] = color;
    let text = format!("R {r} G {g} B {b}");
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &text));
    for (i, (name, value)) in ["R", "G", "B"].into_iter().zip(color).enumerate() {
        let left = line.left_center() + vec2(line.width() * i as f32 / 3.0, 0.0);
        ui.painter()
            .circle_filled(left + vec2(4.0, 0.0), 4.0, COLORS[i]);
        ui.painter().text(
            left + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            format!("{name} {value}"),
            FontId::proportional(12.0),
            theme::text(),
        );
    }
}

fn show_info(ui: &Ui, line: Rect, response: Response, info: Option<&Info>) {
    // Nothing while it is loading, which is usually over at once.
    let Some(info) = info else {
        return;
    };
    let mut texts = short(info);
    let mut color = theme::text();
    if texts.is_empty() {
        texts.push("No camera data".to_owned());
        color = theme::text_dim();
    }
    let all = texts.join(", ");
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Label, true, &all));

    let font = FontId::proportional(12.0);
    let painter = ui.painter_at(line);
    let layout = |text| painter.layout_no_wrap(text, font.clone(), color);
    let texts: Vec<_> = texts.into_iter().map(layout).collect();
    let width: f32 = texts.iter().map(|text| text.size().x).sum();
    let gap = (line.width() - width) / (texts.len() - 1).max(1) as f32;
    let mut left = line.left();
    for text in texts {
        let size = text.size();
        painter.galley(pos2(left, line.center().y - size.y / 2.0), text, color);
        left += size.x + gap;
    }

    let more = more(info);
    if !more.is_empty() {
        response.on_hover_text(more.join("\n"));
    }
}

fn find<'a>(info: &'a Info, names: &[&'static str]) -> Vec<&'a Row> {
    let find = |name: &&str| info.camera.iter().find(|row| row.0 == *name);
    names.iter().filter_map(find).collect()
}

pub fn short(info: &Info) -> Vec<String> {
    let text = |(name, value): &Row| match *name {
        "ISO" => format!("ISO {value}"),
        _ => value.clone(),
    };
    find(info, &SHORT).into_iter().map(text).collect()
}

pub fn more(info: &Info) -> Vec<String> {
    let text = |(name, value): &Row| format!("{name}: {value}");
    find(info, &MORE).into_iter().map(text).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixels_are_counted_by_brightness() {
        let counts = count(&[0, 128, 255, 255, 1, 254, 255, 255, 0, 0, 0, 255]);
        let bins = &counts.bins;
        assert_eq!(bins[0][0], 3);
        assert_eq!((bins[1][64], bins[1][BINS - 1]), (1, 1));
        assert_eq!(bins[2][BINS - 1], 2);
        assert_eq!((counts.black, counts.full, counts.all), (1, [0, 0, 2], 3));
    }

    #[test]
    fn tall_bars_do_not_flatten_the_others() {
        let mut counts = Counts::NONE;
        for bins in &mut counts.bins {
            bins.fill(100);
            bins[0] = 90_000;
            bins[40] = 50_000;
        }
        assert_eq!(highest(&counts.bins), 100.0);
        // Nothing but a few colors.
        let mut counts = Counts::NONE;
        assert_eq!(highest(&counts.bins), 1.0);
        counts.bins[0][30] = 700;
        assert_eq!(highest(&counts.bins), 700.0);
    }

    #[test]
    fn outlines_use_the_whole_height() {
        let mut counts = Counts::NONE;
        for (color, bins) in counts.bins.iter_mut().enumerate() {
            bins[20 + 30 * color..30 + 30 * color].fill(100 * (color as u32 + 1));
        }
        let blue = counts.outline(Some(2));
        assert_eq!((blue[25], blue[55], blue[85]), (0.0, 0.0, 1.0));
        let all = counts.outline(None);
        assert!(all[25] > 0.3 && all[25] < all[55] && all[85] == 1.0);
        assert_eq!(Counts::NONE.outline(None), [0.0; BINS]);
    }

    #[test]
    fn single_pixels_are_not_reported_as_lost() {
        let mut counts = Counts {
            all: 800_000,
            black: 7,
            full: [0, 7, 8],
            ..Counts::NONE
        };
        assert!(!counts.has_lost_shadows());
        assert_eq!(counts.lost_highlights(), [false, false, true]);
        counts.black = 8;
        assert!(counts.has_lost_shadows());
        assert!(!Counts::NONE.has_lost_shadows());
    }
}
