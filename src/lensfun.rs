//! Reads the lens database of the lensfun project: the one that is installed, and
//! the one that is part of this app.
//!
//! Its data is licensed under CC BY-SA 3.0, see
//! licenses/lensfun-database-CC-BY-SA-3.0.txt. The formulas are described at <https://lensfun.github.io/manual/latest/>.
//!
//! Matching of names and interpolation are based on LightCraft,
//! see licenses/LightCraft-MIT.txt.

use std::{
    fs,
    io::Read,
    iter,
    path::{Path, PathBuf},
    sync::LazyLock,
};

use flate2::read::GzDecoder;
use roxmltree::{Document, Node, ParsingOptions};

use crate::lens::{Lens, fill, knots};

/// Corners are never made brighter than this.
const MAX_GAIN: f64 = 16.0;

/// The installed one, if there is one, and then our own, which may know more lenses.
/// Each is loaded when it is needed for the first time.
pub fn databases() -> impl Iterator<Item = &'static Database> {
    static INSTALLED: LazyLock<Option<Database>> = LazyLock::new(|| {
        let mut databases = folders().into_iter().map(|folder| Database::load(&folder));
        databases.find(|database| !database.lenses.is_empty())
    });
    static OWN: LazyLock<Database> = LazyLock::new(Database::own);
    let installed = iter::once_with(|| INSTALLED.as_ref()).flatten();
    installed.chain(iter::once_with(|| &*OWN))
}

/// Where it may be, the best one first.
fn folders() -> Vec<PathBuf> {
    let own = dirs::config_dir().map(|folder| folder.join("raw-power/lensfun"));
    let user = dirs::data_dir().map(|folder| folder.join("lensfun"));
    // `lensfun-update-data` puts newer versions there.
    let updates = user.as_ref().map(|folder| folder.join("updates"));
    let system = [
        "/var/lib/lensfun-updates",
        "/usr/local/share/lensfun",
        "/usr/share/lensfun",
        "/opt/homebrew/share/lensfun",
    ];
    let roots = [own, updates, user].into_iter().flatten();
    let roots = roots.chain(system.map(PathBuf::from));
    roots
        .flat_map(|root| {
            // For example `version_1`.
            let entries = fs::read_dir(&root).into_iter().flatten().flatten();
            let names = entries.map(|entry| entry.path());
            let mut versions: Vec<(u32, PathBuf)> = names
                .filter_map(|path| {
                    let name = path.file_name()?.to_str()?;
                    Some((name.strip_prefix("version_")?.parse().ok()?, path))
                })
                .collect();
            versions.sort();
            let versions = versions.into_iter().rev().map(|(_, path)| path);
            versions.chain([root]).collect::<Vec<_>>()
        })
        .collect()
}

#[derive(Default)]
pub struct Database {
    cameras: Vec<Camera>,
    lenses: Vec<Profile>,
}

pub struct Camera {
    maker: Vec<String>,
    models: Vec<Vec<String>>,
    mount: String,
    /// How much smaller than 36 × 24 mm the sensor is.
    crop_factor: f64,
}

impl Camera {
    /// Those with a fixed lens have a mount of their own, in lower case.
    fn has_fixed_lens(&self) -> bool {
        self.mount.starts_with(char::is_lowercase)
    }
}

pub struct Profile {
    name: String,
    maker: Vec<String>,
    models: Vec<Vec<String>>,
    mounts: Vec<String>,
    /// Not a fisheye.
    is_rectilinear: bool,
    calibrations: Vec<Calibration>,
}

/// Measurements with one camera.
#[derive(Default)]
struct Calibration {
    crop_factor: f64,
    aspect: f64,
    /// Each sorted by focal length.
    distortion: Vec<(f64, Distortion)>,
    fringes: Vec<(f64, Fringes)>,
    corners: Vec<Corners>,
}

/// Distances are 1 at the middle of the longer edge.
#[derive(Clone, Copy)]
enum Distortion {
    Poly3(f64),
    Poly5(f64, f64),
    PtLens(f64, f64, f64),
}

impl Distortion {
    /// The distance in the original for one in the corrected photo, divided by it.
    fn scale(self, r: f64) -> f64 {
        match self {
            Self::Poly3(k1) => 1.0 - k1 + k1 * r * r,
            Self::Poly5(k1, k2) => 1.0 + k1 * r * r + k2 * r.powi(4),
            Self::PtLens(a, b, c) => ((a * r + b) * r + c) * r + 1.0 - a - b - c,
        }
    }
}

/// For red and blue: constant, linear and square part.
#[derive(Clone, Copy)]
struct Fringes([[f64; 3]; 2]);

impl Fringes {
    fn scale(self, r: f64) -> [f64; 2] {
        self.0.map(|[v, c, b]| v + r * (c + r * b))
    }
}

/// Distances are 1 in the corners.
#[derive(Clone, Copy)]
struct Corners {
    focal: f64,
    aperture: f64,
    /// Focus distance in metres.
    distance: f64,
    k: [f64; 3],
}

/// The photo to correct.
pub struct Shot {
    pub focal: f64,
    pub aperture: Option<f64>,
    /// Focus distance in metres.
    pub distance: Option<f64>,
    /// From the focal length for 35 mm film, which is rounded.
    pub crop_factor: Option<f64>,
    pub size: (f64, f64),
}

impl Database {
    /// Skips files that cannot be read.
    fn load(folder: &Path) -> Self {
        let entries = fs::read_dir(folder).into_iter().flatten().flatten();
        let files = entries.map(|entry| entry.path());
        let mut files: Vec<_> = files
            .filter(|file| file.extension().is_some_and(|extension| extension == "xml"))
            .collect();
        files.sort();
        let mut database = Self::default();
        for file in files {
            if let Ok(text) = fs::read_to_string(file) {
                database.add(&text);
            }
        }
        database
    }

    /// The one that `tools/update-lensfun.sh` has made.
    fn own() -> Self {
        let mut text = String::new();
        GzDecoder::new(&include_bytes!("../assets/lensfun.gz")[..])
            .read_to_string(&mut text)
            .expect("our own database is valid");
        let mut database = Self::default();
        for file in text.split_terminator('\0') {
            database.add(file);
        }
        database
    }

    fn add(&mut self, text: &str) {
        let options = ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        };
        if let Ok(document) = Document::parse_with_options(text, options) {
            for node in document.root_element().children() {
                match node.tag_name().name() {
                    "camera" => self.cameras.extend(parse_camera(node)),
                    "lens" => self.lenses.extend(parse_lens(node)),
                    _ => {}
                }
            }
        }
    }

    /// `names` are those the lens may have. The camera is `None` if unknown.
    pub fn find(
        &self,
        (make, model): (&str, &str),
        lens_make: Option<&str>,
        names: &[Option<&str>],
    ) -> Option<(Option<&Camera>, &Profile)> {
        let camera = self.find_camera(make, model);
        let make = words(lens_make.unwrap_or_default());
        let mut names = names.iter().flatten().map(|name| words(name));
        let lens = names.find_map(|name| self.find_lens(&make, &name, camera));
        // The lens cannot be another one, even if the photo does not name it.
        let fixed = || {
            let camera = camera.filter(|camera| camera.has_fixed_lens())?;
            let fits = |lens: &&Profile| lens.mounts.contains(&camera.mount);
            let mut lenses = self.lenses.iter().filter(fits);
            lenses.next().filter(|_| lenses.next().is_none())
        };
        Some((camera, lens.or_else(fixed)?))
    }

    /// How much smaller than 36 × 24 mm the sensor of a camera is.
    pub fn crop_factor(&self, make: &str, model: &str) -> Option<f64> {
        let factor = self.find_camera(make, model)?.crop_factor;
        (factor > 0.0).then_some(factor)
    }

    fn find_camera(&self, make: &str, model: &str) -> Option<&Camera> {
        let make = words(make);
        let model = without(&words(model), &make);
        self.cameras.iter().find(|camera| {
            let mut models = camera.models.iter();
            same_maker(&camera.maker, &make)
                && models.any(|name| !model.is_empty() && without(name, &camera.maker) == model)
        })
    }

    fn find_lens(
        &self,
        make: &[String],
        name: &[String],
        camera: Option<&Camera>,
    ) -> Option<&Profile> {
        let mut best = None;
        for lens in &self.lenses {
            if !same_maker(&lens.maker, make) {
                continue;
            }
            let scores = lens.models.iter().map(|m| similarity(m, name, &lens.maker));
            let mut score = scores.fold(0.0, f64::max);
            if let Some(camera) = camera
                && !lens.mounts.contains(&camera.mount)
            {
                if camera.has_fixed_lens() {
                    continue;
                }
                // It may be used with an adapter.
                score *= 0.8;
            }
            if score >= 0.6 && best.is_none_or(|(other, _)| score > other) {
                best = Some((score, lens));
            }
        }
        best.map(|(_, lens)| lens)
    }
}

impl Profile {
    /// Adds everything that is known.
    pub fn correct(&self, camera: Option<&Camera>, shot: &Shot, lens: &mut Lens) {
        let own = camera.map(|camera| camera.crop_factor);
        // The one from the photo is only better if a part of the sensor is used.
        let crop_factor = match (own, shot.crop_factor) {
            (Some(own), Some(shot)) if shot < own * 1.2 => Some(own),
            (own, shot) => shot.or(own),
        };
        // Measurements with a smaller sensor tell nothing about the corners.
        // Otherwise, the closest size is best.
        let choose = |has_data: fn(&Calibration) -> bool| {
            let usable = |calibration: &&Calibration| {
                let covers = |factor| calibration.crop_factor <= factor * 1.04;
                has_data(calibration) && crop_factor.is_none_or(covers)
            };
            let calibrations = self.calibrations.iter().filter(usable);
            let best = calibrations.max_by(|a, b| a.crop_factor.total_cmp(&b.crop_factor))?;
            // The distance of the corners of this photo, if 1 is that of the
            // corners of the measured one.
            let corner = best.crop_factor / crop_factor.unwrap_or(best.crop_factor);
            // Then the same, if 1 is the middle of the longer edge there.
            let edge = corner * best.aspect.hypot(1.0);
            Some((best, corner, edge))
        };

        lens.name = Some(self.name.clone());
        if self.is_rectilinear
            && let Some((data, _, edge)) = choose(|c| !c.distortion.is_empty())
        {
            let scale = |r: f64| by_focal(&data.distortion, shot.focal, |d| d.scale(r * edge));
            lens.distortion = fill(scale, shot.size);
        }
        if let Some((data, _, edge)) = choose(|c| !c.fringes.is_empty()) {
            let scale = |r: f64, color: usize| {
                by_focal(&data.fringes, shot.focal, |f| f.scale(r * edge)[color]) as f32
            };
            lens.fringes = Some(knots(|r| [scale(r, 0), scale(r, 1)]));
        }
        if let Some((data, corner, _)) = choose(|c| !c.corners.is_empty()) {
            let [k1, k2, k3] = data.corners_for(shot);
            lens.corners = Some(knots(|r| {
                let square = (r * corner).powi(2);
                let left = 1.0 + square * (k1 + square * (k2 + square * k3));
                (1.0 / left.max(1.0 / MAX_GAIN)) as f32
            }));
        }
    }
}

impl Calibration {
    fn corners_for(&self, shot: &Shot) -> [f64; 3] {
        let mix = |a: [f64; 3], b: [f64; 3], t: f64| -> [f64; 3] {
            std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
        };
        let at_focal = |focal: f64| {
            let points = self.corners.iter().filter(|point| point.focal == focal);
            // Without a known distance, the farthest.
            let nearness = |distance: f64| 1.0 / distance.max(0.01);
            let wanted = shot.distance.map_or(0.0, nearness);
            let error = |point: &Corners| (nearness(point.distance) - wanted).abs();
            let best = points.clone().map(error).fold(f64::MAX, f64::min);
            // In stops, or almost.
            let points = points.filter(|point| error(point) == best);
            let mut points: Vec<_> = points.map(|p| (p.aperture.log2(), p.k)).collect();
            points.sort_by(|a, b| a.0.total_cmp(&b.0));
            // Without a known aperture, the smallest: too little is better.
            let aperture = shot.aperture.map_or(f64::MAX, f64::log2);
            let (a, b, t) = neighbours(&points, aperture);
            mix(points[a].1, points[b].1, t)
        };
        let mut focals: Vec<_> = self.corners.iter().map(|point| (point.focal, ())).collect();
        focals.sort_by(|a, b| a.0.total_cmp(&b.0));
        focals.dedup();
        let (a, b, t) = neighbours(&focals, shot.focal);
        mix(at_focal(focals[a].0), at_focal(focals[b].0), t)
    }
}

/// `points` must not be empty.
fn by_focal<T: Copy>(points: &[(f64, T)], focal: f64, value: impl Fn(T) -> f64) -> f64 {
    let (a, b, t) = neighbours(points, focal);
    let (a, b) = (value(points[a].1), value(points[b].1));
    a + (b - a) * t
}

/// The sorted points before and after `at`, and how far it is between them.
fn neighbours<T>(points: &[(f64, T)], at: f64) -> (usize, usize, f64) {
    let after = points.partition_point(|point| point.0 < at);
    if after == 0 {
        return (0, 0, 0.0);
    }
    if after == points.len() {
        return (after - 1, after - 1, 0.0);
    }
    let (low, high) = (points[after - 1].0, points[after].0);
    (after - 1, after, (at - low) / (high - low))
}

/// Lower-case words. Numbers are words of their own: "24-105mm F4.0" has
/// 24, 105, mm, f and 4.
fn words(text: &str) -> Vec<String> {
    let mut words: Vec<String> = Vec::new();
    // Whether the last word is a number, if it may go on.
    let mut last = None;
    for c in text.chars().flat_map(char::to_lowercase) {
        let is_number = c.is_ascii_digit() || (c == '.' && last == Some(true));
        if !is_number && !c.is_alphanumeric() {
            last = None;
            continue;
        }
        match words.last_mut() {
            Some(word) if last == Some(is_number) => word.push(c),
            _ => words.push(c.to_string()),
        }
        last = Some(is_number);
    }
    for word in &mut words {
        if word.contains('.') {
            *word = word.trim_end_matches('0').trim_end_matches('.').to_owned();
        }
    }
    words
}

/// Leaves out the manufacturer, unless there is nothing else.
fn without(name: &[String], maker: &[String]) -> Vec<String> {
    let other = |word: &&String| !maker.contains(word);
    let rest: Vec<_> = name.iter().filter(other).cloned().collect();
    if rest.is_empty() { name.to_vec() } else { rest }
}

/// Also if one of them is unknown. "Nikon" is the same as "NIKON CORPORATION".
fn same_maker(a: &[String], b: &[String]) -> bool {
    match (a.first(), b.first()) {
        (Some(first_a), Some(first_b)) => b.contains(first_a) || a.contains(first_b),
        _ => true,
    }
}

/// From 0 to 1. Numbers and what stands for another version must be the same.
fn similarity(a: &[String], b: &[String], maker: &[String]) -> f64 {
    const VERSIONS: [&str; 5] = ["ii", "iii", "iv", "tc", "teleconverter"];
    let (a, b) = (without(a, maker), without(b, maker));
    let important = |word: &&String| {
        word.starts_with(|c: char| c.is_ascii_digit()) || VERSIONS.contains(&word.as_str())
    };
    if a.iter().filter(important).any(|word| !b.contains(word))
        || b.iter().filter(important).any(|word| !a.contains(word))
    {
        return 0.0;
    }
    let common = a.iter().filter(|word| b.contains(word)).count();
    common as f64 / a.len().max(b.len()).max(1) as f64
}

fn texts<'a>(node: Node<'a, '_>, name: &'static str) -> impl Iterator<Item = &'a str> {
    node.children()
        .filter(move |child| child.has_tag_name(name))
        .filter_map(|child| child.text().map(str::trim))
        .filter(|text| !text.is_empty())
}

fn number(text: &str) -> Option<f64> {
    text.trim()
        .parse()
        .ok()
        .filter(|value: &f64| value.is_finite())
}

fn parse_crop(text: &str) -> Option<f64> {
    number(text).filter(|factor| (0.05..=20.0).contains(factor))
}

/// For example "3:2" or "1.5".
fn parse_aspect(text: &str) -> Option<f64> {
    let aspect = match text.split_once(':') {
        Some((a, b)) => number(a)? / number(b)?,
        None => number(text)?,
    };
    (1.0..=10.0).contains(&aspect).then_some(aspect)
}

fn parse_camera(node: Node) -> Option<Camera> {
    Some(Camera {
        maker: words(texts(node, "maker").next()?),
        models: texts(node, "model").map(words).collect(),
        mount: texts(node, "mount").next()?.to_owned(),
        crop_factor: parse_crop(texts(node, "cropfactor").next()?)?,
    })
}

fn parse_lens(node: Node) -> Option<Profile> {
    let crop_factor = texts(node, "cropfactor").next().and_then(parse_crop);
    let aspect = texts(node, "aspect-ratio").next().and_then(parse_aspect);
    let calibrations = node
        .children()
        .filter(|child| child.has_tag_name("calibration"))
        .filter_map(|child| {
            // Newer files have them there.
            let own_crop = child.attribute("cropfactor").and_then(parse_crop);
            let own_aspect = child.attribute("aspect-ratio").and_then(parse_aspect);
            let mut calibration = Calibration {
                crop_factor: own_crop.or(crop_factor)?,
                aspect: own_aspect.or(aspect).unwrap_or(1.5),
                ..Default::default()
            };
            for point in child.children() {
                calibration.add(point);
            }
            calibration.distortion.sort_by(|a, b| a.0.total_cmp(&b.0));
            calibration.fringes.sort_by(|a, b| a.0.total_cmp(&b.0));
            Some(calibration)
        })
        .collect();
    Some(Profile {
        name: texts(node, "model").next()?.to_owned(),
        maker: words(texts(node, "maker").next()?),
        models: texts(node, "model").map(words).collect(),
        mounts: texts(node, "mount").map(str::to_owned).collect(),
        is_rectilinear: texts(node, "type").all(|kind| kind == "rectilinear"),
        calibrations,
    })
}

impl Calibration {
    /// Ignores what is unknown or incomplete.
    fn add(&mut self, point: Node) {
        let value = |name: &str| point.attribute(name).and_then(number);
        let positive = |name: &str| value(name).filter(|value| *value > 0.0);
        let (or_0, or_1) = (
            |name: &str| value(name).unwrap_or(0.0),
            |name: &str| value(name).unwrap_or(1.0),
        );
        let Some(focal) = positive("focal") else {
            return;
        };
        let model = point.attribute("model").unwrap_or_default();
        match (point.tag_name().name(), model) {
            ("distortion", "poly3") => {
                self.distortion.push((focal, Distortion::Poly3(or_0("k1"))));
            }
            ("distortion", "poly5") => {
                let distortion = Distortion::Poly5(or_0("k1"), or_0("k2"));
                self.distortion.push((focal, distortion));
            }
            ("distortion", "ptlens") => {
                let distortion = Distortion::PtLens(or_0("a"), or_0("b"), or_0("c"));
                self.distortion.push((focal, distortion));
            }
            ("tca", "linear") => {
                let fringes = Fringes([[or_1("kr"), 0.0, 0.0], [or_1("kb"), 0.0, 0.0]]);
                self.fringes.push((focal, fringes));
            }
            ("tca", "poly3") => {
                let red = [or_1("vr"), or_0("cr"), or_0("br")];
                let blue = [or_1("vb"), or_0("cb"), or_0("bb")];
                self.fringes.push((focal, Fringes([red, blue])));
            }
            ("vignetting", "pa") => {
                if let Some(aperture) = positive("aperture") {
                    self.corners.push(Corners {
                        focal,
                        aperture,
                        distance: positive("distance").unwrap_or(1000.0),
                        k: [or_0("k1"), or_0("k2"), or_0("k3")],
                    });
                }
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::lens::{IDENTITY, KNOTS, Source};

    const XML: &str = r#"<!DOCTYPE lensdatabase SYSTEM "lensfun-database.dtd">
        <lensdatabase version="1">
        <camera><maker>Sony</maker><model>ILCE-7M3</model>
            <mount>Sony E</mount><cropfactor>1</cropfactor></camera>
        <camera><maker>Nikon Corporation</maker><maker lang="en">Nikon</maker>
            <model>Nikon D7000</model><mount>Nikon F AF</mount><cropfactor>1.5</cropfactor></camera>
        <camera><maker>Sony</maker><model>DSC-RX100</model>
            <mount>sonyRX100</mount><cropfactor>2.7</cropfactor></camera>
        <lens><maker>Sony</maker><model>FE 24-70mm f/2.8 GM</model>
            <mount>Sony E</mount><cropfactor>1</cropfactor><calibration>
            <distortion model="poly3" focal="70" k1="0.02"/>
            <distortion model="poly3" focal="24" k1="-0.02"/>
            <tca model="poly3" focal="24" vr="1.0002" br="0.0001" vb="0.9999"/>
            <vignetting model="pa" focal="24" aperture="2.8" distance="1000" k1="-0.5" k2="0" k3="0"/>
            <vignetting model="pa" focal="24" aperture="11.2" distance="1000" k1="-0.1" k2="0" k3="0"/>
            <vignetting model="pa" focal="24" aperture="2.8" distance="0.5" k1="-0.3" k2="0" k3="0"/>
            </calibration></lens>
        <lens><maker>Sony</maker><model>E 16-50mm f/3.5-5.6 OSS</model>
            <mount>Sony E</mount><cropfactor>1.5</cropfactor><calibration>
            <distortion model="poly3" focal="16" k1="-0.05"/></calibration></lens>
        <lens><maker>Sigma</maker><model>Fisheye 15mm f/2.8</model>
            <mount>Sony E</mount><cropfactor>1</cropfactor><type>fisheye</type><calibration>
            <distortion model="poly3" focal="15" k1="-0.05"/></calibration></lens>
        <lens><maker>Sony</maker><model>DSC-RX100 &amp; compatibles</model>
            <mount>sonyRX100</mount><cropfactor>2.7</cropfactor><calibration>
            <tca model="linear" focal="10" kr="1.001"/></calibration></lens>
        </lensdatabase>"#;

    fn database() -> Database {
        let mut database = Database::default();
        database.add("<lensdatabase><camera>");
        database.add(XML);
        database
    }

    fn found(camera: (&str, &str), make: Option<&str>, name: &str) -> Option<String> {
        let database = database();
        let found = database.find(camera, make, &[None, Some(name)])?;
        Some(found.1.name.clone())
    }

    #[test]
    fn lenses_are_found_by_similar_names() {
        const A7: (&str, &str) = ("Sony", "ILCE-7M3");
        let name = Some("FE 24-70mm f/2.8 GM".to_owned());
        assert_eq!(found(A7, None, "FE 24-70mm F2.8 GM"), name);
        assert_eq!(found(A7, Some("Sony"), "Sony FE 24-70mm F2.80 GM"), name);
        // Other lenses.
        assert_eq!(found(A7, None, "FE 24-70mm F2.8 GM II"), None);
        assert_eq!(found(A7, None, "FE 24-70mm F4 GM"), None);
        assert_eq!(found(A7, Some("Tamron"), "FE 24-70mm F2.8 GM"), None);
        assert_eq!(found(A7, None, ""), None);
        // A fixed lens needs no name.
        let fixed = Some("DSC-RX100 & compatibles".to_owned());
        assert_eq!(found(("SONY", "DSC-RX100"), None, ""), fixed);
        let database = database();
        assert!(
            database
                .find_camera("NIKON CORPORATION", "NIKON D7000")
                .is_some()
        );
        assert!(database.find_camera("Nikon", "D700").is_none());
    }

    #[test]
    fn own_database_knows_common_lenses() {
        let database = Database::own();
        // Every file can be read.
        assert!(database.lenses.len() > 1500, "{}", database.lenses.len());
        assert!(database.cameras.len() > 1000, "{}", database.cameras.len());
        for (camera, name) in [
            (("SONY", "ILCE-7M3"), "FE 24-70mm F2.8 GM"),
            (("Canon", "Canon EOS R6"), "RF24-105mm F4 L IS USM"),
            (("NIKON CORPORATION", "NIKON Z 6"), "NIKKOR Z 24-70mm f/4 S"),
        ] {
            let (camera, profile) = database.find(camera, None, &[Some(name)]).expect(name);
            assert!(camera.is_some(), "{name}");
            let mut data = profile.calibrations.iter();
            assert!(data.any(|data| !data.distortion.is_empty()), "{name}");
        }
    }

    fn correct(name: &str, shot: Shot) -> Lens {
        let database = database();
        let camera = ("Sony", "ILCE-7M3");
        let (camera, profile) = database.find(camera, None, &[Some(name)]).unwrap();
        let mut lens = Lens {
            name: None,
            distortion: None,
            distortion_source: Source::Database,
            fringes: None,
            corners: None,
            has_bright_corners: false,
            to_camera: IDENTITY,
        };
        profile.correct(camera, &shot, &mut lens);
        lens
    }

    const SHOT: Shot = Shot {
        focal: 24.0,
        aperture: Some(2.8),
        distance: None,
        crop_factor: Some(1.0),
        size: (6000.0, 4000.0),
    };

    #[test]
    fn corrections_fit_to_the_shot() {
        const ZOOM: &str = "FE 24-70mm f/2.8 GM";
        const CORNER: usize = KNOTS - 1;
        let corner = |shot| correct(ZOOM, shot).corners.unwrap()[CORNER];
        assert!((corner(SHOT) - 2.0).abs() < 1e-5);
        // Halfway in stops, close, and with an unknown aperture.
        let shot = |aperture, distance| Shot {
            aperture,
            distance,
            ..SHOT
        };
        assert!((corner(shot(Some(5.6), None)) - 1.0 / 0.7).abs() < 1e-5);
        assert!((corner(shot(Some(2.8), Some(0.4))) - 1.0 / 0.7).abs() < 1e-5);
        assert!((corner(shot(None, None)) - 1.0 / 0.9).abs() < 1e-5);
        // Only the middle of the sensor is used.
        let cropped = Shot {
            crop_factor: Some(1.5),
            ..SHOT
        };
        assert!((corner(cropped) - 1.0 / (1.0 - 0.5 / 2.25)).abs() < 1e-5);

        let lens = correct(ZOOM, SHOT);
        assert_eq!(lens.name.as_deref(), Some(ZOOM));
        // Barrel: the corners have moved inwards. The middle of the longer edge
        // is √3.25 times closer than the corner.
        let distortion = lens.distortion.unwrap();
        assert!(distortion[0] > distortion[CORNER]);
        let fringes = lens.fringes.unwrap()[CORNER];
        assert!((fringes[0] - (1.0002 + 0.0001 * 3.25)).abs() < 1e-6);
        // Between both focal lengths, they cancel out.
        let middle = Shot {
            focal: 47.0,
            ..SHOT
        };
        let distortion = correct(ZOOM, middle).distortion.unwrap();
        assert!(distortion.iter().all(|scale| (scale - 1.0).abs() < 1e-5));
    }

    #[test]
    fn unsuitable_measurements_are_not_used() {
        // Made for smaller sensors.
        const SMALL: &str = "E 16-50mm f/3.5-5.6 OSS";
        assert!(correct(SMALL, SHOT).distortion.is_none());
        let cropped = Shot {
            crop_factor: Some(1.5),
            ..SHOT
        };
        assert!(correct(SMALL, cropped).distortion.is_some());
        assert!(correct("Fisheye 15mm f/2.8", SHOT).distortion.is_none());
    }
}
