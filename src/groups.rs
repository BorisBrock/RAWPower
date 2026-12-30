//! Finds out which photos of a folder belong together.
//!
//! Only neighbours in the list are compared, so groups never change the order of the photos.
//! `concepts/photo-groups.md` tells where the numbers come from.

use std::path::Path;

use image::RgbImage;
use rawler::decoders::RawMetadata;

use crate::info;

/// Neighbours that differ less than this are similar.
const MAX_DIFFERENCE: f32 = 0.2;
/// Within so many seconds, photos may differ a bit more, as people and animals move.
const BURST_SECONDS: i64 = 5;
const BURST_TOLERANCE: f32 = 1.3;
/// Photos further apart are never similar: the light has changed.
const MAX_SIMILAR_SECONDS: i64 = 10 * 60;
/// A break this long starts a new group when grouping by time.
const BREAK_SECONDS: i64 = 30 * 60;
/// Photos further away than this from the first one of their group are at another place.
const MAX_METERS: f64 = 500.0;

/// Cells per side of the grids that photos are reduced to.
const COLORS: usize = 32;
const EDGES: usize = 64;
const LAYOUT: usize = 8;
/// Steps of brightness, and of both color differences.
const LEVELS: [usize; 3] = [6, 8, 8];
/// Edges are counted in 4 × 4 areas and 8 directions.
const AREAS: usize = 4;
const DIRECTIONS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Grouping {
    /// Titles for time, location and lens, with boxes for similar photos below them.
    #[default]
    Smart,
    Time,
    Location,
    Lens,
    Similar,
    Off,
}

impl Grouping {
    pub const ALL: [Self; 6] = [
        Self::Smart,
        Self::Time,
        Self::Location,
        Self::Lens,
        Self::Similar,
        Self::Off,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Smart => "Smart",
            Self::Time => "By time",
            Self::Location => "By location",
            Self::Lens => "By lens",
            Self::Similar => "By similarity",
            Self::Off => "No grouping",
        }
    }

    pub fn hint(self) -> &'static str {
        match self {
            Self::Off => "One list without groups",
            Self::Smart => "By time, location and lens, with boxes around similar photos",
            Self::Similar => "Puts a box around neighbours that show nearly the same",
            Self::Time => "Starts a new group after a break of 30 minutes",
            Self::Location => "Starts a new group after about 500 meters",
            Self::Lens => "Starts a new group when the lens was changed",
        }
    }
}

/// What the camera has saved about a photo. Unknown values are left out.
#[derive(Clone, Default)]
pub struct About {
    /// Seconds in the local time of the camera.
    taken: Option<i64>,
    /// Latitude and longitude in degrees.
    position: Option<(f64, f64)>,
    lens: Option<String>,
}

/// What is compared about a photo.
#[derive(Default)]
pub struct Traits {
    about: About,
    look: Option<Look>,
}

impl Traits {
    pub fn new(path: &Path, thumbnail: Option<&RgbImage>) -> Self {
        Self::from_metadata(info::metadata(path).as_ref(), thumbnail)
    }

    pub fn from_metadata(data: Option<&RawMetadata>, thumbnail: Option<&RgbImage>) -> Self {
        let about = data.map(|data| {
            let exif = &data.exif;
            let date = exif
                .date_time_original
                .as_ref()
                .or(exif.create_date.as_ref());
            About {
                taken: date.and_then(|date| seconds(date)),
                position: exif.gps.as_ref().and_then(info::position),
                lens: info::text(exif.lens_model.as_deref()),
            }
        });
        Self {
            about: about.unwrap_or_default(),
            look: thumbnail.map(Look::new),
        }
    }
}

/// What a photo looks like, in a few hundred numbers.
pub struct Look {
    /// How much there is of each color.
    colors: Vec<f32>,
    /// How strong the edges are, by area and direction.
    edges: Vec<f32>,
    /// A tiny copy of the photo, as brightness and color differences.
    layout: Vec<[f32; 3]>,
}

impl Look {
    fn new(image: &RgbImage) -> Self {
        let small: Vec<[f32; 3]> = reduce(image, COLORS)
            .into_iter()
            .map(|[r, g, b]| {
                let light = luma([r, g, b]);
                [light, b - light, r - light]
            })
            .collect();

        let mut colors = vec![0.0; LEVELS.iter().product()];
        let mut layout = vec![[0.0; 3]; LAYOUT * LAYOUT];
        let block = COLORS / LAYOUT;
        for (i, [light, blue, red]) in small.iter().copied().enumerate() {
            // Shared by the two nearest levels, or a slightly different light could move an
            // even photo from one level to the next.
            let level = |value: f32, count: usize| {
                let place = (value * count as f32 - 0.5).clamp(0.0, (count - 1) as f32);
                let low = (place as usize).min(count - 2);
                let share = place - low as f32;
                [(low, 1.0 - share), (low + 1, share)]
            };
            let difference = |value: f32| (value + 0.6) / 1.2;
            for (l, light_share) in level(light, LEVELS[0]) {
                for (b, blue_share) in level(difference(blue), LEVELS[1]) {
                    for (r, red_share) in level(difference(red), LEVELS[2]) {
                        colors[(l * LEVELS[1] + b) * LEVELS[2] + r] +=
                            light_share * blue_share * red_share / small.len() as f32;
                    }
                }
            }
            let cell = &mut layout[i / COLORS / block * LAYOUT + i % COLORS / block];
            for (sum, value) in cell.iter_mut().zip([light, blue * 2.0, red * 2.0]) {
                *sum += value / (block * block) as f32;
            }
        }
        colors.iter_mut().for_each(|v| *v = v.sqrt());

        let gray: Vec<f32> = reduce(image, EDGES).into_iter().map(luma).collect();
        let mut edges = vec![0.0; AREAS * AREAS * DIRECTIONS];
        for y in 0..EDGES {
            for x in 0..EDGES {
                let slope = |at: usize, value: &dyn Fn(usize) -> f32| {
                    let (from, to) = (at.saturating_sub(1), (at + 1).min(EDGES - 1));
                    (value(to) - value(from)) / (to - from) as f32
                };
                let across = slope(x, &|x| gray[y * EDGES + x]);
                let down = slope(y, &|y| gray[y * EDGES + x]);
                let turn = down.atan2(across).rem_euclid(std::f32::consts::PI);
                let direction = (turn / std::f32::consts::PI * DIRECTIONS as f32) as usize;
                let area = y * AREAS / EDGES * AREAS + x * AREAS / EDGES;
                edges[area * DIRECTIONS + direction.min(DIRECTIONS - 1)] += across.hypot(down);
            }
        }
        edges.iter_mut().for_each(|v| *v = v.sqrt());
        // Not quite to a length of 1, so that noise in even areas counts less.
        let length = edges.iter().map(|v| v * v).sum::<f32>().sqrt() + 0.15;
        edges.iter_mut().for_each(|v| *v /= length);
        // How even the photo is. Without this, even photos would have nothing in common.
        let rest = 1.0 - edges.iter().map(|v| v * v).sum::<f32>();
        edges.push(rest.max(0.0).sqrt());

        Self {
            colors,
            edges,
            layout,
        }
    }

    /// 0 for the same photo. Different scenes are mostly above 0.25.
    fn difference(&self, other: &Self) -> f32 {
        let unlike = |a: &[f32], b: &[f32]| 1.0 - a.iter().zip(b).map(|(a, b)| a * b).sum::<f32>();
        0.5 * unlike(&self.colors, &other.colors)
            + unlike(&self.edges, &other.edges)
            + self.layout_difference(other)
    }

    /// The smallest one after moving one photo by up to one cell, as cameras move, too.
    fn layout_difference(&self, other: &Self) -> f32 {
        let shifts = (0..9).map(|i| (i / 3, i % 3));
        let differences = shifts.map(|(down, right)| {
            let (mut sum, mut count) = (0.0, 0);
            // A shift of 1 leaves the cell where it is.
            for y in 1_usize.saturating_sub(down)..LAYOUT.min(LAYOUT + 1 - down) {
                for x in 1_usize.saturating_sub(right)..LAYOUT.min(LAYOUT + 1 - right) {
                    let a = self.layout[y * LAYOUT + x];
                    let b = other.layout[(y + down - 1) * LAYOUT + x + right - 1];
                    sum += a.iter().zip(b).map(|(a, b)| (a - b).powi(2)).sum::<f32>();
                    count += 3;
                }
            }
            (sum / count as f32).sqrt()
        });
        differences.fold(f32::MAX, f32::min)
    }
}

/// The mean colors, from 0 to 1, of a grid over the whole photo.
fn reduce(image: &RgbImage, cells: usize) -> Vec<[f32; 3]> {
    let (width, height) = (image.width() as usize, image.height() as usize);
    // At least one pixel, also in tiny images.
    let range = |cell: usize, size: usize| {
        let start = cell * size / cells;
        start..((cell + 1) * size / cells).max(start + 1)
    };
    let mut means = Vec::with_capacity(cells * cells);
    for cell in 0..cells * cells {
        let (rows, columns) = (range(cell / cells, height), range(cell % cells, width));
        let count = (rows.len() * columns.len()) as f32 * 255.0;
        let mut sum = [0_u32; 3];
        for y in rows {
            for x in columns.clone() {
                let pixel = image.get_pixel(x as u32, y as u32).0;
                sum.iter_mut()
                    .zip(pixel)
                    .for_each(|(s, p)| *s += u32::from(p));
            }
        }
        means.push(sum.map(|sum| sum as f32 / count));
    }
    means
}

fn luma([r, g, b]: [f32; 3]) -> f32 {
    0.299 * r + 0.587 * g + 0.114 * b
}

/// The groups of all photos in a folder. Neighbours with the same number belong together.
pub struct Groups {
    similar: Vec<usize>,
    time: Vec<usize>,
    location: Vec<usize>,
    lens: Vec<usize>,
    /// These three at once.
    all: Vec<usize>,
    about: Vec<About>,
}

impl Groups {
    pub fn new(photos: &[Traits]) -> Self {
        let about: Vec<About> = photos.iter().map(|photo| photo.about.clone()).collect();
        let mut similar = Numbers::default();
        for (i, photo) in photos.iter().enumerate() {
            similar.add(i > 0 && !are_similar(&photos[i - 1], photo));
        }
        Self {
            similar: similar.0,
            time: number(&about, |last, _, photo| match (last.taken, photo.taken) {
                (Some(a), Some(b)) => is_break(a, b),
                (a, b) => a != b,
            }),
            location: number(&about, |_, first, photo| {
                match (first.position, photo.position) {
                    (Some(a), Some(b)) => meters(a, b) > MAX_METERS,
                    (a, b) => a != b,
                }
            }),
            lens: number(&about, |last, _, photo| last.lens != photo.lens),
            all: number_all(&about),
            about,
        }
    }

    /// Keeps only these photos. One that is there twice gets a copy in the same groups.
    pub fn keep(&mut self, left: &[usize]) {
        for groups in [
            &mut self.similar,
            &mut self.time,
            &mut self.location,
            &mut self.lens,
            &mut self.all,
        ] {
            *groups = left.iter().map(|index| groups[*index]).collect();
        }
        self.about = left.iter().map(|i| self.about[*i].clone()).collect();
    }

    /// The groups that get a title, and those that get a box.
    pub fn of(&self, grouping: Grouping) -> (Option<&[usize]>, Option<&[usize]>) {
        match grouping {
            Grouping::Off => (None, None),
            Grouping::Smart => {
                // Titles without anything to tell would only take space.
                let is_known = |about: &About| {
                    about.taken.is_some() || about.position.is_some() || about.lens.is_some()
                };
                let titles = self.about.iter().any(is_known);
                (titles.then_some(&self.all[..]), Some(&self.similar))
            }
            Grouping::Similar => (None, Some(&self.similar)),
            Grouping::Time => (Some(&self.time), None),
            Grouping::Location => (Some(&self.location), None),
            Grouping::Lens => (Some(&self.lens), None),
        }
    }

    /// The title of these photos, and a second line, which is empty if nothing is known.
    pub fn title(&self, grouping: Grouping, photos: &[usize]) -> (String, String) {
        let photos = || photos.iter().map(|index| &self.about[*index]);
        let time = || {
            let mut times = photos().filter_map(|about| about.taken);
            let first = times.next();
            period(first, times.next_back().or(first))
        };
        let place = photos().find_map(|about| about.position).map(place);
        let lens = photos().find_map(|about| about.lens.clone());
        match grouping {
            Grouping::Location => (
                place.unwrap_or("Unknown location".to_owned()),
                String::new(),
            ),
            Grouping::Lens => (lens.unwrap_or("Unknown lens".to_owned()), String::new()),
            Grouping::Smart => {
                let details: Vec<_> = lens.into_iter().chain(place).collect();
                (time(), details.join(" · "))
            }
            _ => (time(), String::new()),
        }
    }
}

/// The number of the group of each photo.
#[derive(Default)]
struct Numbers(Vec<usize>);

impl Numbers {
    fn add(&mut self, is_new: bool) {
        let last = self.0.last().copied().unwrap_or(0);
        self.0.push(last + usize::from(is_new));
    }
}

/// `is_new` gets the photo before, the first one of the group, and the photo itself.
fn number(photos: &[About], is_new: fn(&About, &About, &About) -> bool) -> Vec<usize> {
    let mut numbers = Numbers::default();
    let mut first = 0;
    for (i, photo) in photos.iter().enumerate() {
        let new = i > 0 && is_new(&photos[i - 1], &photos[first], photo);
        if new {
            first = i;
        }
        numbers.add(new);
    }
    numbers.0
}

/// Unknown values never start a group here, as a phone may lose its signal for one photo.
fn number_all(photos: &[About]) -> Vec<usize> {
    let mut numbers = Numbers::default();
    // The last known values, but the first position of the group.
    let mut known = About::default();
    for photo in photos {
        let taken = known.taken.zip(photo.taken);
        let position = known.position.zip(photo.position);
        let lens = known.lens.as_ref().zip(photo.lens.as_ref());
        let new = taken.is_some_and(|(a, b)| is_break(a, b))
            || position.is_some_and(|(a, b)| meters(a, b) > MAX_METERS)
            || lens.is_some_and(|(a, b)| a != b);
        numbers.add(new);
        if new {
            known = photo.clone();
        } else {
            known.taken = photo.taken.or(known.taken);
            known.position = known.position.or(photo.position);
            known.lens = known.lens.or_else(|| photo.lens.clone());
        }
    }
    numbers.0
}

fn is_break(a: i64, b: i64) -> bool {
    a.abs_diff(b) > BREAK_SECONDS as u64
}

/// The distance, which only has to be right for places close to each other.
fn meters(a: (f64, f64), b: (f64, f64)) -> f64 {
    const PER_DEGREE: f64 = 111_200.0;
    let east = (a.1 - b.1 + 180.0).rem_euclid(360.0) - 180.0;
    PER_DEGREE * (a.0 - b.0).hypot(east * a.0.to_radians().cos())
}

/// Such as "48.123° N, 8.346° E". The last digit is about 100 meters.
fn place((latitude, longitude): (f64, f64)) -> String {
    let north = if latitude < 0.0 { "S" } else { "N" };
    let east = if longitude < 0.0 { "W" } else { "E" };
    let (latitude, longitude) = (latitude.abs(), longitude.abs());
    format!("{latitude:.3}° {north}, {longitude:.3}° {east}")
}

fn are_similar(a: &Traits, b: &Traits) -> bool {
    let (Some(look), Some(other)) = (&a.look, &b.look) else {
        return false;
    };
    let seconds = a.about.taken.zip(b.about.taken).map(|(a, b)| (b - a).abs());
    let limit = match seconds {
        Some(seconds) if seconds > MAX_SIMILAR_SECONDS => return false,
        Some(seconds) if seconds <= BURST_SECONDS => MAX_DIFFERENCE * BURST_TOLERANCE,
        _ => MAX_DIFFERENCE,
    };
    look.difference(other) < limit
}

/// Reads "2026:08:12 09:55:16". The result counts from 1970.
fn seconds(date: &str) -> Option<i64> {
    let mut parts = date
        .split(|c: char| !c.is_ascii_digit())
        .map(|part| part.parse::<i64>().ok());
    let mut next = || parts.next().flatten();
    let (year, month, day) = (next()?, next()?, next()?);
    let (hour, minute, second) = (next()?, next()?, next()?);
    // Cameras without a clock write zeros.
    if year < 1900 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // Years start in March here, so that the leap day comes last.
    let (y, m) = (year - i64::from(month < 3), (month + 9) % 12);
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 306 + 5) / 10 + day - 1 - 719_468;
    Some(((days * 24 + hour) * 60 + minute) * 60 + second)
}

/// Such as "12 Aug 2026" and "09:55".
fn date_and_time(seconds: i64) -> (String, String) {
    const MONTHS: [&str; 12] = [
        "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec", "Jan", "Feb",
    ];
    let days = seconds.div_euclid(86_400) + 719_468;
    let mut year = (days * 400 + 591).div_euclid(146_097);
    let start = |y: i64| y * 365 + y / 4 - y / 100 + y / 400;
    if start(year) > days {
        year -= 1;
    }
    let day = days - start(year);
    let month = (day * 5 + 2) / 153;
    let date = format!(
        "{} {} {}",
        day - (month * 306 + 5) / 10 + 1,
        MONTHS[month as usize],
        year + i64::from(month > 9)
    );
    let minutes = seconds.rem_euclid(86_400) / 60;
    (date, format!("{:02}:{:02}", minutes / 60, minutes % 60))
}

/// When the first and the last photo were taken.
fn period(first: Option<i64>, last: Option<i64>) -> String {
    let (Some(first), Some(last)) = (first, last) else {
        return "Unknown time".to_owned();
    };
    let ((date, from), (_, to)) = (date_and_time(first), date_and_time(last));
    if from == to {
        format!("{date}, {from}")
    } else {
        format!("{date}, {from} – {to}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A bright spot on a colored background.
    fn photo(color: [u8; 3], spot: u32, taken: Option<i64>) -> Traits {
        let image = RgbImage::from_fn(320, 214, |x, y| {
            let inside = x.abs_diff(spot) < 40 && y.abs_diff(100) < 40;
            image::Rgb(if inside { [240; 3] } else { color })
        });
        Traits {
            about: About {
                taken,
                ..Default::default()
            },
            look: Some(Look::new(&image)),
        }
    }

    #[test]
    fn similar_neighbours_are_grouped() {
        const GREEN: [u8; 3] = [40, 110, 40];
        const BLUE: [u8; 3] = [40, 60, 190];
        let photos = [
            photo(GREEN, 100, Some(0)),
            photo(GREEN, 110, Some(3)),
            photo(BLUE, 110, Some(6)),
            photo(BLUE, 112, None),
            // The same again, but much later.
            photo(GREEN, 100, Some(10_000)),
            photo(GREEN, 100, Some(20_000)),
            Traits::default(),
            Traits::default(),
        ];
        let mut groups = Groups::new(&photos);
        assert_eq!(groups.similar, [0, 0, 1, 1, 2, 3, 4, 5]);
        assert_eq!(groups.time, [0, 0, 0, 1, 2, 3, 4, 4]);
        groups.keep(&[0, 3, 5]);
        assert_eq!(groups.similar, [0, 1, 3]);
        assert_eq!(groups.about[2].taken, Some(20_000));
    }

    #[test]
    fn places_and_lenses_are_grouped() {
        let photo = |minutes: i64, position, lens: &str| Traits {
            about: About {
                taken: Some(minutes * 60),
                position,
                lens: info::text(Some(lens)),
            },
            look: None,
        };
        // 0.001 degrees to the north are 111 meters.
        let at = |thousandths: i32| Some((48.0 + f64::from(thousandths) / 1000.0, -8.0));
        let photos = [
            photo(0, at(0), "Wide"),
            // Without a signal.
            photo(1, None, "Wide"),
            photo(2, at(3), "Wide"),
            // Counts from where the group started, also when walking slowly.
            photo(3, at(6), "Wide"),
            photo(4, at(6), "Macro"),
            photo(5, at(6), ""),
            photo(50, at(6), "Macro"),
        ];
        let groups = Groups::new(&photos);
        assert_eq!(groups.location, [0, 1, 2, 2, 2, 2, 2]);
        assert_eq!(groups.lens, [0, 0, 0, 0, 1, 2, 3]);
        assert_eq!(groups.time, [0, 0, 0, 0, 0, 0, 1]);
        assert_eq!(groups.all, [0, 0, 0, 1, 2, 2, 3]);
        let title = |grouping, photos: &[usize]| groups.title(grouping, photos);
        let smart = title(Grouping::Smart, &[0, 1, 2]);
        assert_eq!(smart.0, "1 Jan 1970, 00:00 – 00:02");
        assert_eq!(smart.1, "Wide · 48.000° N, 8.000° W");
        assert_eq!(title(Grouping::Location, &[1]).0, "Unknown location");
        assert_eq!(title(Grouping::Lens, &[4]).0, "Macro");
        // On both sides of the date line.
        assert!(meters((0.0, 179.999), (0.0, -179.999)) < 300.0);
    }

    #[test]
    fn dates_are_read_and_written() {
        assert_eq!(seconds("1970:01:01 00:00:00"), Some(0));
        assert_eq!(seconds("2026:08:12 09:55:16\0"), Some(1_786_528_516));
        assert_eq!(seconds("2026-08-12T09:55:16.25"), Some(1_786_528_516));
        for bad in [
            "",
            "0000:00:00 00:00:00",
            "    :  :     :  :  ",
            "2026:08:12",
        ] {
            assert_eq!(seconds(bad), None, "{bad}");
        }
        for date in [
            "2024:02:29",
            "2024:12:31",
            "2025:01:01",
            "2025:03:01",
            "2000:02:29",
        ] {
            let (written, time) = date_and_time(seconds(&format!("{date} 23:59:59")).unwrap());
            let year = &date[..4];
            let day = date[8..].trim_start_matches('0');
            assert!(
                written.starts_with(day) && written.ends_with(year),
                "{date} {written}"
            );
            assert_eq!(time, "23:59");
        }
        let at = |date| seconds(date);
        let (first, last) = (at("2026:08:12 09:53:44"), at("2026:08:12 10:12:28"));
        assert_eq!(period(first, last), "12 Aug 2026, 09:53 – 10:12");
        assert_eq!(period(first, first), "12 Aug 2026, 09:53");
        assert_eq!(period(None, None), "Unknown time");
    }
}
