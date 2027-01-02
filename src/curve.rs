//! The tone curve: its points, what it does to the tones, and the graph to
//! change it with.

use std::iter;

use eframe::egui::{
    Align2, Color32, Context, CursorIcon, EventFilter, FontId, Key, Mesh, Modifiers, Painter, Pos2,
    Rect, Sense, Shape, Stroke, Ui, WidgetInfo, WidgetType, pos2, vec2,
};

use crate::{
    histogram::Counts,
    slider::{FINE, take_steps},
    theme,
};

const MAX_POINTS: usize = 16;
/// How far points are apart at least, from left to right.
const MIN_GAP: f64 = 1.0;
/// Values in the table for the shader, which blends between them. Also in
/// `develop.wgsl`.
pub const STEPS: usize = 256;

/// One of the two ends of a curve.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum End {
    Black,
    White,
}

/// Goes through its points, from left to right. They have the brightness on the
/// screen before and after the curve, from 0 to 100. There are at least two.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Curve {
    /// The unused ones are zero, so that equal curves are the same.
    points: [[f64; 2]; MAX_POINTS],
    count: usize,
}

impl Curve {
    /// A straight line, which changes nothing.
    pub const NEUTRAL: Self = {
        let mut points = [[0.0; 2]; MAX_POINTS];
        points[1] = [100.0; 2];
        Self { points, count: 2 }
    };

    /// Returns `None` if they make no sense.
    pub fn from_points(points: &[[f64; 2]]) -> Option<Self> {
        if !(2..=MAX_POINTS).contains(&points.len()) || !points.as_flattened().iter().all(valid) {
            return None;
        }
        let mut curve = Self {
            points: [[0.0; 2]; MAX_POINTS],
            count: points.len(),
        };
        for (target, point) in curve.points.iter_mut().zip(points) {
            *target = point.map(round);
        }
        let far_enough = |pair: &[[f64; 2]]| pair[1][0] - pair[0][0] > MIN_GAP - 1e-6;
        curve.points().windows(2).all(far_enough).then_some(curve)
    }

    pub fn points(&self) -> &[[f64; 2]] {
        &self.points[..self.count]
    }

    /// Moves a point, but not past its neighbors.
    fn set(&mut self, index: usize, [x, y]: [f64; 2]) {
        let points = self.points();
        let low = index.checked_sub(1).map_or(0.0, |i| points[i][0] + MIN_GAP);
        let high = points.get(index + 1).map_or(100.0, |p| p[0] - MIN_GAP);
        // Not `clamp`, which panics if rounding has swapped the limits.
        let x = round(x).min(high).max(low);
        self.points[index] = [round(x), round(y.clamp(0.0, 100.0))];
    }

    /// Returns its index, or `None` if there is no space for it.
    fn add(&mut self, point: [f64; 2]) -> Option<usize> {
        let point = point.map(|value| round(value.clamp(0.0, 100.0)));
        let mut points = self.points().to_vec();
        let index = points.partition_point(|other| other[0] < point[0]);
        points.insert(index, point);
        *self = Self::from_points(&points)?;
        Some(index)
    }

    /// The ends return to their corners instead.
    fn remove(&mut self, index: usize) {
        if index == 0 {
            self.points[0] = [0.0; 2];
        } else if index == self.count - 1 {
            self.points[index] = [100.0; 2];
        } else {
            self.points[index..self.count].rotate_left(1);
            self.count -= 1;
            self.points[self.count] = [0.0; 2];
        }
    }

    /// With other points at the ends. Those that are no longer between them are removed.
    /// `None` if the ends are too close.
    fn with_ends(&self, first: [f64; 2], last: [f64; 2]) -> Option<Self> {
        let inner = self.points[1..self.count - 1].iter().copied();
        let fits = |point: &[f64; 2]| {
            let gap = (point[0] - first[0]).min(last[0] - point[0]);
            gap > MIN_GAP - 1e-6
        };
        let points: Vec<_> = iter::once(first)
            .chain(inner.filter(fits))
            .chain(iter::once(last))
            .collect();
        Self::from_points(&points)
    }

    /// Makes this tone, from 0 to 1, and all below it black, or all above it white.
    pub fn pick_end(&mut self, end: End, tone: f32) {
        let tone = round(100.0 * f64::from(tone.clamp(0.0, 1.0)));
        let (first, last) = (self.points[0], self.points[self.count - 1]);
        let changed = match end {
            End::Black => self.with_ends([tone.min(last[0] - MIN_GAP).max(0.0), 0.0], last),
            End::White => self.with_ends(first, [tone.max(first[0] + MIN_GAP).min(100.0), 100.0]),
        };
        if let Some(changed) = changed {
            *self = changed;
        }
    }

    /// Moves the ends sideways to these tones, from 0 to 1. How bright they become stays.
    fn fit(&self, [low, high]: [f32; 2]) -> Option<Self> {
        let [low, high] = [low, high].map(|tone| round(100.0 * f64::from(tone)));
        let (first, last) = (self.points[0], self.points[self.count - 1]);
        self.with_ends([low, first[1]], [high, last[1]])
    }

    /// The results for evenly spaced tones, all from 0 to 1. A smooth curve that
    /// never leaves the range between two neighboring points (Fritsch and Butland).
    pub fn table(&self) -> [f32; STEPS] {
        let points = self.points();
        let last = points.len() - 1;
        let gap = |i: usize| points[i + 1][0] - points[i][0];
        let slope = |i: usize| (points[i + 1][1] - points[i][1]) / gap(i);
        // At one of the ends, from the two sections next to it.
        let end = |near: usize, far: usize| {
            let (a, b) = (slope(near), slope(far));
            let wanted =
                ((2.0 * gap(near) + gap(far)) * a - gap(near) * b) / (gap(near) + gap(far));
            if wanted * a <= 0.0 {
                0.0
            } else if a * b <= 0.0 && wanted.abs() > 3.0 * a.abs() {
                3.0 * a
            } else {
                wanted
            }
        };
        let mut slopes = [0.0; MAX_POINTS];
        for (i, target) in slopes.iter_mut().enumerate().take(points.len()) {
            *target = if last == 1 {
                slope(0)
            } else if i == 0 {
                end(0, 1)
            } else if i == last {
                end(last - 1, last - 2)
            } else {
                let (a, b) = (slope(i - 1), slope(i));
                if a * b <= 0.0 {
                    0.0
                } else {
                    let before = 2.0 * gap(i) + gap(i - 1);
                    let after = gap(i) + 2.0 * gap(i - 1);
                    (before + after) / (before / a + after / b)
                }
            };
        }
        std::array::from_fn(|step| {
            let x = 100.0 * step as f64 / (STEPS - 1) as f64;
            let next = points.partition_point(|point| point[0] <= x);
            let y = if next == 0 {
                points[0][1]
            } else if next > last {
                points[last][1]
            } else {
                let i = next - 1;
                let (width, t) = (gap(i), (x - points[i][0]) / gap(i));
                let (a, b) = (points[i][1], points[next][1]);
                let smooth = t * t * (3.0 - 2.0 * t);
                a + (b - a) * smooth
                    + width * t * (1.0 - t) * ((1.0 - t) * slopes[i] - t * slopes[next])
            };
            (y / 100.0).clamp(0.0, 1.0) as f32
        })
    }
}

fn valid(value: &f64) -> bool {
    (0.0..=100.0).contains(value)
}

/// To what is shown.
fn round(value: f64) -> f64 {
    (value * 10.0).round() / 10.0
}

/// One for all colors together, and then for red, green and blue alone.
pub type Curves = [Curve; 4];

pub const UNEDITED: Curves = [Curve::NEUTRAL; 4];

/// Their tables next to each other: four values per tone.
pub fn shader_table(curves: &Curves) -> [f32; 4 * STEPS] {
    let tables = curves.each_ref().map(Curve::table);
    std::array::from_fn(|i| tables[i % 4][i / 4])
}

/// The curve for these tones with its ends where they begin and end. `None` if that would
/// change nothing, or if there is hardly any contrast that could be stretched.
pub fn fitted(curves: &Curves, selected: usize, counts: &Counts) -> Option<Curve> {
    let ends = counts.ends(selected.checked_sub(1))?;
    let curve = curves[selected];
    curve.fit(ends).filter(|fitted| *fitted != curve)
}

/// Which brightness of a color on the screen a curve has to change, so that the color becomes
/// plain black or white.
pub fn tone_to_pick(selected: usize, end: End, color: [f32; 3]) -> f32 {
    match (selected.checked_sub(1), end) {
        (Some(channel), _) => color[channel],
        (None, End::Black) => color.into_iter().fold(0.0, f32::max),
        (None, End::White) => color.into_iter().fold(1.0, f32::min),
    }
}

/// Between frames.
#[derive(Clone, Copy, Default)]
struct State {
    selected: Option<usize>,
    /// The selected point is being dragged.
    held: bool,
    /// Where it would be without rounding and limits, so that slow drags are not
    /// lost and the point stays under the pointer.
    raw: [f64; 2],
    /// It was already selected when it was clicked.
    again: bool,
}

/// Whether a curve was used last, and gets the keys.
pub fn has_focus(ctx: &Context) -> bool {
    let focused = ctx.memory(|m| m.focused());
    focused.is_some_and(|id| ctx.data(|d| d.get_temp::<State>(id)).is_some())
}

/// The graph of one of the curves. The others are visible behind it, and so are the tones that
/// it changes: `counts`.
pub fn show(
    ui: &mut Ui,
    curves: &mut Curves,
    selected: usize,
    name: &str,
    colors: [Color32; 4],
    counts: Option<&Counts>,
) {
    const RADIUS: f32 = 5.0;
    /// How far away the pointer can be to grab a point.
    const REACH: f32 = 12.0;

    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, width.min(300.0)), Sense::hover());
    let id = ui.id().with(("curve", selected));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    response.widget_info(|| WidgetInfo::labeled(WidgetType::Other, true, format!("Curve: {name}")));
    // Inset, so that the points stay inside.
    let graph = rect.shrink(RADIUS + 3.0);
    let to_screen = |x: f64, y: f64| -> Pos2 {
        let (x, y) = (x as f32 / 100.0, y as f32 / 100.0);
        graph.left_bottom() + vec2(x * graph.width(), -y * graph.height())
    };
    let per_pixel = [
        100.0 / f64::from(graph.width()),
        -100.0 / f64::from(graph.height()),
    ];
    let find = |curve: &Curve, pointer: Pos2| {
        let distance = |i: &usize| {
            let [x, y] = curve.points()[*i];
            to_screen(x, y).distance(pointer)
        };
        (0..curve.count)
            .filter(|i| distance(i) <= REACH)
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
    };

    let curve = &mut curves[selected];
    let mut state: State = ui.data(|d| d.get_temp(id)).unwrap_or_default();
    // Without the focus, undo or another photo may have changed the points.
    if !response.has_focus() || state.selected.is_some_and(|i| i >= curve.count) {
        state = State::default();
    }
    let (pressed, delta, fine) = ui.input(|i| {
        let pointer = &i.pointer;
        (
            pointer.primary_pressed(),
            pointer.delta(),
            i.modifiers.shift,
        )
    });
    if !response.is_pointer_button_down_on() {
        state.held = false;
    } else if pressed && let Some(pointer) = response.interact_pointer_pos() {
        response.request_focus();
        let found = find(curve, pointer);
        let again = found.is_some() && found == state.selected;
        let index = found.or_else(|| {
            let at = pointer - graph.left_bottom();
            curve.add([
                f64::from(at.x) * per_pixel[0],
                f64::from(at.y) * per_pixel[1],
            ])
        });
        state = State {
            selected: index,
            held: index.is_some(),
            raw: index.map_or([0.0; 2], |i| curve.points()[i]),
            again,
        };
    } else if let (true, Some(index)) = (state.held, state.selected)
        && delta != vec2(0.0, 0.0)
    {
        let speed = if fine { FINE } else { 1.0 };
        state.raw[0] += f64::from(delta.x) * per_pixel[0] * speed;
        state.raw[1] += f64::from(delta.y) * per_pixel[1] * speed;
        curve.set(index, state.raw);
    }

    if response.has_focus()
        && let Some(index) = state.selected
    {
        let filter = EventFilter {
            horizontal_arrows: true,
            vertical_arrows: true,
            ..Default::default()
        };
        ui.memory_mut(|m| m.set_focus_lock_filter(id, filter));
        let x = take_steps(ui, &[(Key::ArrowRight, 1.0), (Key::ArrowLeft, -1.0)]);
        let y = take_steps(ui, &[(Key::ArrowUp, 1.0), (Key::ArrowDown, -1.0)]);
        if x != 0.0 || y != 0.0 {
            let old = curve.points()[index];
            curve.set(index, [old[0] + x, old[1] + y]);
        }
        let delete = ui.input_mut(|i| {
            i.consume_key(Modifiers::NONE, Key::Delete)
                || i.consume_key(Modifiers::NONE, Key::Backspace)
        });
        // Two quick clicks on different points are no double-click.
        if delete || (response.double_clicked() && state.again) {
            curve.remove(index);
            state = State::default();
        }
    }
    ui.data_mut(|d| d.insert_temp(id, state));

    let hovered = response.hover_pos().and_then(|at| find(curve, at));
    response.on_hover_cursor(match (state.held, hovered) {
        (true, _) => CursorIcon::Grabbing,
        (false, Some(_)) => CursorIcon::Grab,
        (false, None) => CursorIcon::Crosshair,
    });

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, 5.0, theme::field());
    if let Some(counts) = counts {
        let color = selected.checked_sub(1);
        let fill = color.map_or(theme::text_dim(), |_| colors[selected]);
        paint_tones(&painter, graph, &counts.outline(color), fill);
    }
    for quarter in 0..=4 {
        let at = to_screen(25.0 * f64::from(quarter), 25.0 * f64::from(quarter));
        painter.vline(at.x, graph.y_range(), (1.0, theme::outline()));
        painter.hline(graph.x_range(), at.y, (1.0, theme::outline()));
    }
    let diagonal = [graph.left_bottom(), graph.right_top()];
    painter.line_segment(diagonal, Stroke::new(1.0_f32, theme::track()));
    let line = |curve: &Curve, stroke: Stroke| {
        let table = curve.table();
        let points = table.iter().enumerate().map(|(i, y)| {
            let x = i as f32 / (STEPS - 1) as f32;
            graph.left_bottom() + vec2(x * graph.width(), -y * graph.height())
        });
        painter.add(Shape::line(points.collect(), stroke));
    };
    for (i, curve) in curves.iter().enumerate() {
        if i != selected && *curve != Curve::NEUTRAL {
            line(curve, Stroke::new(1.0_f32, colors[i].gamma_multiply(0.6)));
        }
    }
    let curve = &curves[selected];
    line(curve, Stroke::new(2.0_f32, colors[selected]));
    for (i, [x, y]) in curve.points().iter().enumerate() {
        let is_selected = state.selected == Some(i);
        let radius = if hovered == Some(i) || is_selected {
            RADIUS + 1.0
        } else {
            RADIUS
        };
        let (fill, border) = if is_selected {
            (theme::accent(), theme::thumb())
        } else {
            (theme::thumb(), theme::panel())
        };
        let stroke = Stroke::new(1.5_f32, border);
        painter.circle(to_screen(*x, *y), radius, fill, stroke);
    }

    let (row, _) = ui.allocate_exact_size(vec2(width, 14.0), Sense::hover());
    let font = FontId::proportional(11.0);
    let (hint, numbers) = match state.selected {
        Some(index) => {
            let [x, y] = curve.points()[index];
            let hint = "Double-click the point to remove it";
            (hint, format!("{x:.1} → {y:.1}"))
        }
        None => ("Click to add a point, and drag it", String::new()),
    };
    let left = pos2(row.left(), row.center().y);
    let color = theme::text_dim();
    ui.painter()
        .text(left, Align2::LEFT_CENTER, hint, font.clone(), color);
    let right = pos2(row.right(), row.center().y);
    ui.painter()
        .text(right, Align2::RIGHT_CENTER, numbers, font, theme::text());
}

/// A quiet silhouette that fades out towards the bottom, so that the curve stays in front.
fn paint_tones(painter: &Painter, graph: Rect, heights: &[f32], color: Color32) {
    /// The highest part, so that it does not touch the top.
    const HEIGHT: f32 = 0.9;
    const TOP: f32 = 0.42;
    const BOTTOM: f32 = 0.12;

    let shade = |height: f32| color.gamma_multiply(BOTTOM + (TOP - BOTTOM) * height);
    let last = heights.len() - 1;
    let mut mesh = Mesh::default();
    let mut outline = Vec::with_capacity(heights.len());
    for (i, height) in heights.iter().enumerate() {
        let x = graph.left() + graph.width() * i as f32 / last as f32;
        let top = pos2(x, graph.bottom() - graph.height() * HEIGHT * height);
        mesh.colored_vertex(top, shade(*height));
        mesh.colored_vertex(pos2(x, graph.bottom()), shade(0.0));
        if i > 0 {
            let next = 2 * i as u32;
            mesh.add_triangle(next - 2, next - 1, next);
            mesh.add_triangle(next - 1, next, next + 1);
        }
        outline.push(top);
    }
    painter.add(mesh);
    // Also hides the jagged edge of the mesh.
    let stroke = Stroke::new(1.0_f32, color.gamma_multiply(0.5));
    painter.add(Shape::line(outline, stroke));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(curve: &Curve, x: f64) -> f64 {
        f64::from(curve.table()[(x / 100.0 * (STEPS - 1) as f64).round() as usize]) * 100.0
    }

    #[test]
    fn picked_ends_become_black_and_white() {
        let mut curve = Curve::from_points(&[[0.0, 20.0], [30.0, 40.0], [100.0, 90.0]]).unwrap();
        curve.pick_end(End::Black, 0.1);
        curve.pick_end(End::White, 0.8);
        assert_eq!(curve.points(), [[10.0, 0.0], [30.0, 40.0], [80.0, 100.0]]);
        // Points beyond the new end are gone.
        curve.pick_end(End::Black, 0.5);
        assert_eq!(curve.points(), [[50.0, 0.0], [80.0, 100.0]]);
        // Never past the other end.
        curve.pick_end(End::Black, 0.9);
        assert_eq!(curve.points(), [[79.0, 0.0], [80.0, 100.0]]);
        curve.pick_end(End::White, 0.0);
        assert_eq!(curve.points(), [[79.0, 0.0], [80.0, 100.0]]);

        // All parts of the color have to become black or white.
        let color = [0.2, 0.5, 0.3];
        assert_eq!(tone_to_pick(0, End::Black, color), 0.5);
        assert_eq!(tone_to_pick(0, End::White, color), 0.2);
        assert_eq!(tone_to_pick(3, End::White, color), 0.3);
    }

    #[test]
    fn fitted_ends_keep_their_brightness() {
        let curve = Curve::from_points(&[[0.0, 20.0], [50.0, 60.0], [100.0, 90.0]]).unwrap();
        let fitted = curve.fit([0.1, 0.7]).unwrap();
        assert_eq!(fitted.points(), [[10.0, 20.0], [50.0, 60.0], [70.0, 90.0]]);
        assert_eq!(fitted.fit([0.1, 0.7]), Some(fitted));
    }

    #[test]
    fn the_neutral_curve_changes_nothing() {
        for (i, y) in Curve::NEUTRAL.table().into_iter().enumerate() {
            assert!((y - i as f32 / 255.0).abs() < 1e-6, "{i}: {y}");
        }
    }

    #[test]
    fn curves_go_through_their_points_without_overshooting() {
        let points = [
            [10.0, 5.0],
            [20.0, 5.0],
            [40.0, 80.0],
            [60.0, 80.0],
            [90.0, 95.0],
        ];
        let curve = Curve::from_points(&points).unwrap();
        for [x, y] in points {
            assert!((at(&curve, x) - y).abs() < 1.5, "{x}: {}", at(&curve, x));
        }
        let table = curve.table();
        assert!(table.is_sorted(), "{table:?}");
        // Flat outside of the points, and between equal ones.
        assert!((table[0] - 0.05).abs() < 1e-6 && (table[255] - 0.95).abs() < 1e-6);
        assert!((at(&curve, 50.0) - 80.0).abs() < 1e-3);
        // A single point bends the whole line, also upside down.
        let curve = Curve::from_points(&[[0.0, 100.0], [50.0, 70.0], [100.0, 0.0]]).unwrap();
        assert!(curve.table().iter().rev().is_sorted());
        assert!((at(&curve, 50.0) - 70.0).abs() < 0.5);
    }

    #[test]
    fn points_keep_their_order_and_the_ends_stay() {
        let mut curve = Curve::NEUTRAL;
        assert_eq!(curve.add([50.0, 60.0]), Some(1));
        assert_eq!(curve.add([50.5, 10.0]), None, "too close");
        assert_eq!(curve.add([25.04, 20.0]), Some(1));
        assert_eq!(curve.points()[1], [25.0, 20.0]);
        curve.set(1, [90.0, 120.0]);
        assert_eq!(curve.points()[1], [49.0, 100.0]);
        curve.set(0, [-5.0, 10.0]);
        assert_eq!(curve.points()[0], [0.0, 10.0]);
        curve.remove(1);
        curve.remove(0);
        curve.remove(1);
        assert_eq!(curve, Curve::NEUTRAL);
        curve.remove(1);
        assert_eq!(curve, Curve::NEUTRAL);

        for i in 1..MAX_POINTS - 1 {
            assert!(curve.add([5.0 * i as f64, 50.0]).is_some());
        }
        assert_eq!(curve.add([97.0, 50.0]), None, "full");
    }

    #[test]
    fn nonsense_is_no_curve() {
        for points in [
            &[][..],
            &[[0.0, 0.0]],
            &[[0.0, 0.0], [0.0, 100.0]],
            &[[50.0, 0.0], [20.0, 100.0]],
            &[[0.0, 0.0], [100.0, 101.0]],
            &[[0.0, f64::NAN], [100.0, 100.0]],
        ] {
            assert_eq!(Curve::from_points(points), None, "{points:?}");
        }
    }
}
