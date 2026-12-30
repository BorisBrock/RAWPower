//! Looks from LUTs: tables that turn each color into another one.
//!
//! Some come with the app, see looks.rs. Others are files of the user: `.cube`, or HaldCLUT, which
//! are pictures with one pixel for each color of the table. The app keeps its own copies in a folder, so that a photo only has to remember a name. Reading
//! files always happens in other threads.

use std::{
    collections::BTreeSet,
    fs,
    io::Cursor,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, MutexGuard, PoisonError},
    thread,
};

use eframe::egui::Context;

use crate::{looks::LOOKS, sidecar};

const CUBE: &str = "cube";
const HALD: &str = "png";
/// Of the looks in the app.
const LOOK_SIZE: usize = 33;
/// HaldCLUT often have 144 colors per side, which would only waste memory.
const MAX_HALD_SIZE: usize = 65;
/// As 16 of these have more pixels than anybody needs.
const MAX_HALD_LEVEL: usize = 16;
/// Colors per side of the table. The usual ones have 17 to 65.
const SIZES: std::ops::RangeInclusive<usize> = 2..=129;
/// In bytes; larger than any file with these sizes.
const MAX_FILE: u64 = 150 << 20;
const MAX_NAME: usize = 120;

/// The name of a file without its extension. Never freed, as there are only a few, so that it is
/// as easy to copy as all other values of a photo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct LutName(&'static str);

impl LutName {
    /// `None` if it cannot be the name of a file in the folder.
    pub fn new(name: &str) -> Option<Self> {
        static NAMES: Mutex<BTreeSet<&'static str>> = Mutex::new(BTreeSet::new());
        let is_bad = |c: char| c.is_control() || r#"/\:*?"<>|"#.contains(c);
        let is_bad = name.is_empty()
            || name.len() > MAX_NAME
            || name.starts_with('.')
            || name.trim() != name
            || name.contains(is_bad);
        if is_bad {
            return None;
        }
        let mut names = NAMES.lock().unwrap_or_else(PoisonError::into_inner);
        let known = names.get(name).copied();
        Some(Self(known.unwrap_or_else(|| {
            let new: &'static str = Box::leak(name.into());
            names.insert(new);
            new
        })))
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }

    /// Those that come with the app.
    pub fn built_in() -> impl Iterator<Item = Self> {
        LOOKS.iter().map(|look| Self(look.name))
    }

    pub fn is_built_in(self) -> bool {
        Self::built_in().any(|name| name == self)
    }

    fn file(self, folder: &Path, extension: &str) -> PathBuf {
        folder.join(format!("{}.{extension}", self.0))
    }

    /// The one that exists.
    fn find(self, folder: &Path) -> Option<PathBuf> {
        let files = [CUBE, HALD].map(|extension| self.file(folder, extension));
        files.into_iter().find(|file| file.exists())
    }
}

/// The table itself, for colors from 0 to 1.
#[derive(Clone, Debug, PartialEq)]
pub struct Lut {
    /// Colors per side.
    pub size: usize,
    /// Red changes first, then green, then blue.
    pub colors: Vec<[f32; 3]>,
}

impl Lut {
    fn read(file: &Path) -> Result<Self, String> {
        let failed = |error| format!("The file cannot be read: {error}");
        if fs::metadata(file).map_err(failed)?.len() > MAX_FILE {
            return Err("The file is too large".to_owned());
        }
        let bytes = fs::read(file).map_err(failed)?;
        match kind(&bytes) {
            HALD => Self::parse_hald(&bytes),
            _ => Self::parse(&bytes),
        }
    }

    /// `size` colors per side, each made by `change`.
    fn from_colors(size: usize, change: impl Fn([f32; 3]) -> [f32; 3]) -> Self {
        let last = (size - 1) as f32;
        let color = |i: usize| {
            let place = [i, i / size, i / size.pow(2)];
            change(place.map(|place| (place % size) as f32 / last))
        };
        Self {
            size,
            colors: (0..size.pow(3)).map(color).collect(),
        }
    }

    /// A square picture, whose side is the third power of its level. The table has the second
    /// power per side, and its colors are in the same order as here.
    fn parse_hald(bytes: &[u8]) -> Result<Self, String> {
        let failed = |error| format!("The picture is damaged: {error}");
        let mut decoder = png::Decoder::new(Cursor::new(bytes));
        // Palettes and small numbers of bits become 8 bits per color.
        decoder.set_transformations(png::Transformations::EXPAND);
        let mut reader = decoder.read_info().map_err(failed)?;
        let (width, height) = (reader.info().width as usize, reader.info().height as usize);
        let level = (2..=MAX_HALD_LEVEL).find(|level| level.pow(3) == width);
        let level = level.filter(|_| width == height).ok_or(
            "This picture is not a LUT. Those are square, with a side of 512 or 1728 pixels, \
             for example",
        )?;
        let (color, depth) = reader.output_color_type();
        let count = color.samples();
        if count < 3 {
            return Err("This picture has no colors, so it is not a LUT".to_owned());
        }
        let size = reader
            .output_buffer_size()
            .ok_or("The picture is too large")?;
        let mut data = vec![0; size];
        reader.next_frame(&mut data).map_err(failed)?;
        let colors = match depth {
            png::BitDepth::Sixteen => (data.chunks_exact(2 * count))
                .map(|p| {
                    [0, 2, 4].map(|i| f32::from(u16::from_be_bytes([p[i], p[i + 1]])) / 65535.0)
                })
                .collect(),
            _ => (data.chunks_exact(count))
                .map(|p| [0, 1, 2].map(|i| f32::from(p[i]) / 255.0))
                .collect(),
        };
        let lut = Self {
            size: level.pow(2),
            colors,
        };
        Ok(match lut.size > MAX_HALD_SIZE {
            true => Self::from_colors(MAX_HALD_SIZE, |color| lut.apply(color)),
            false => lut,
        })
    }

    fn parse(bytes: &[u8]) -> Result<Self, String> {
        // Only titles and comments may have other characters.
        let text = String::from_utf8_lossy(bytes);
        let mut size = None;
        let (mut lowest, mut highest) = ([0.0; 3], [1.0; 3]);
        let mut colors = Vec::new();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
            let bad = || format!("This line makes no sense: {}", shortened(line));
            match word {
                "TITLE" => {}
                "LUT_3D_SIZE" => {
                    let value = rest.trim().parse().map_err(|_| bad())?;
                    if !SIZES.contains(&value) {
                        return Err(format!("Its size of {value} is not supported"));
                    }
                    size = Some(value);
                }
                "DOMAIN_MIN" => lowest = numbers(rest).ok_or_else(bad)?,
                "DOMAIN_MAX" => highest = numbers(rest).ok_or_else(bad)?,
                "LUT_3D_INPUT_RANGE" => {
                    let [from, to] = numbers(rest).ok_or_else(bad)?;
                    (lowest, highest) = ([from; 3], [to; 3]);
                }
                "LUT_1D_SIZE" | "LUT_1D_INPUT_RANGE" => {
                    return Err("Only 3D LUTs are supported, and this one is 1D".to_owned());
                }
                // Other apps may add more words.
                _ if word.starts_with(|c: char| c.is_ascii_alphabetic()) => {}
                _ => colors.push(numbers(line).ok_or_else(bad)?),
            }
        }
        let size = size.ok_or("This is not a .cube file with a 3D LUT")?;
        let wanted = size.pow(3);
        if colors.len() != wanted {
            return Err(format!(
                "The file is damaged: it has {} instead of {wanted} colors",
                colors.len()
            ));
        }
        if (0..3).any(|i| lowest[i] >= highest[i]) {
            return Err("The file is damaged: its range is empty".to_owned());
        }
        let lut = Self { size, colors };
        Ok(match (lowest, highest) == ([0.0; 3], [1.0; 3]) {
            true => lut,
            false => lut.for_range(lowest, highest),
        })
    }

    /// The same for colors from 0 to 1, if its first and last ones are for others.
    fn for_range(&self, lowest: [f32; 3], highest: [f32; 3]) -> Self {
        Self::from_colors(self.size, |color| {
            self.apply(std::array::from_fn(|axis| {
                (color[axis] - lowest[axis]) / (highest[axis] - lowest[axis])
            }))
        })
    }

    /// What becomes of a color. The graphics card does the same.
    pub fn apply(&self, color: [f32; 3]) -> [f32; 3] {
        let at = color.map(|value| value.clamp(0.0, 1.0) * (self.size - 1) as f32);
        let first = at.map(|at| (at as usize).min(self.size - 2));
        let mut sum = [0.0; 3];
        for corner in 0..8_usize {
            let (mut index, mut weight) = (0, 1.0);
            for axis in (0..3).rev() {
                let step = corner >> axis & 1;
                let part = at[axis] - first[axis] as f32;
                index = index * self.size + first[axis] + step;
                weight *= if step == 1 { part } else { 1.0 - part };
            }
            for (sum, value) in sum.iter_mut().zip(self.colors[index]) {
                *sum += weight * value;
            }
        }
        sum
    }
}

fn numbers<const N: usize>(text: &str) -> Option<[f32; N]> {
    let mut words = text.split_whitespace();
    let mut numbers = [0.0; N];
    for number in &mut numbers {
        *number = words.next()?.parse().ok().filter(|v: &f32| v.is_finite())?;
    }
    words.next().is_none().then_some(numbers)
}

/// The extension that fits the contents of a file.
fn kind(bytes: &[u8]) -> &'static str {
    match bytes.starts_with(b"\x89PNG") {
        true => HALD,
        false => CUBE,
    }
}

fn shortened(line: &str) -> String {
    line.chars().take(40).collect()
}

/// The LUTs that the user has imported. Clones share the same list.
#[derive(Clone, Default)]
pub struct Luts(Arc<Shared>);

#[derive(Default)]
struct Shared {
    /// Never held while reading files, as the user interface needs it.
    state: Mutex<State>,
    /// Held while reading the list, so that an older one cannot replace a newer one.
    reading: Mutex<()>,
}

#[derive(Default)]
struct State {
    /// Without it, there are none.
    folder: Option<PathBuf>,
    /// Sorted. `None` until the folder has been read.
    names: Option<Arc<[LutName]>>,
    /// Counts what was imported or removed.
    changes: u64,
    is_importing: bool,
    error: Option<String>,
    ctx: Option<Context>,
}

impl Luts {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Where they are kept.
    pub fn set_folder(&self, folder: PathBuf) {
        self.lock().folder = Some(folder);
    }

    /// Reads the list in the background, and keeps the window up to date from now on.
    pub fn start(&self, ctx: &Context, folder: PathBuf) {
        self.set_folder(folder);
        self.lock().ctx = Some(ctx.clone());
        self.in_background(|luts| luts.update_names());
    }

    fn in_background(&self, act: impl FnOnce(&Self) + Send + 'static) {
        let luts = self.clone();
        thread::spawn(move || {
            act(&luts);
            luts.repaint();
        });
    }

    pub fn repaint(&self) {
        let ctx = self.lock().ctx.clone();
        if let Some(ctx) = ctx {
            ctx.request_repaint();
        }
    }

    fn update_names(&self) {
        let reading = self.0.reading.lock();
        let _reading = reading.unwrap_or_else(PoisonError::into_inner);
        let names = self.read_names();
        self.lock().names = Some(names.into());
    }

    /// Reads the folder now. Without those that come with the app.
    pub fn read_names(&self) -> Vec<LutName> {
        let folder = self.lock().folder.clone();
        let files = folder.and_then(|folder| fs::read_dir(folder).ok());
        let files = files.into_iter().flatten().flatten();
        let mut names: Vec<LutName> = files
            .filter_map(|file| {
                let path = file.path();
                let is_lut = [CUBE, HALD].contains(&path.extension()?.to_str()?);
                LutName::new(path.file_stem()?.to_str()?).filter(|_| is_lut)
            })
            .collect();
        names.retain(|name| !name.is_built_in());
        names.sort_by_cached_key(|name| name.0.to_lowercase());
        names.dedup();
        names
    }

    /// Those of the user; `None` until they are known.
    pub fn names(&self) -> Option<Arc<[LutName]>> {
        self.lock().names.clone()
    }

    /// Another number once LUTs were imported or removed.
    pub fn changes(&self) -> u64 {
        self.lock().changes
    }

    pub fn is_importing(&self) -> bool {
        self.lock().is_importing
    }

    /// Why something did not work, but only once.
    pub fn take_error(&self) -> Option<String> {
        self.lock().error.take()
    }

    /// Whether it can be found.
    pub fn has(&self, name: LutName) -> bool {
        let folder = self.lock().folder.clone();
        name.is_built_in() || folder.is_some_and(|folder| name.find(&folder).is_some())
    }

    /// Reads it now.
    pub fn load(&self, name: LutName) -> Result<Lut, String> {
        if let Some(look) = LOOKS.iter().find(|look| look.name == name.0) {
            return Ok(Lut::from_colors(LOOK_SIZE, |color| look.apply(color)));
        }
        let folder = self.lock().folder.clone();
        match folder.and_then(|folder| name.find(&folder)) {
            Some(file) => Lut::read(&file).map_err(|e| format!("The LUT “{}”: {e}", name.0)),
            None => Err(format!(
                "The LUT “{}” is missing. Import it again, or choose another one",
                name.0
            )),
        }
    }

    /// Copies files into the folder, in the background.
    pub fn import(&self, files: Vec<PathBuf>) {
        self.lock().is_importing = true;
        self.in_background(move |luts| {
            let errors: Vec<String> = files
                .iter()
                .filter_map(|file| {
                    let error = luts.import_one(file).err()?;
                    Some(format!("Could not import {}: {error}", file_name(file)))
                })
                .collect();
            luts.update_names();
            let mut state = luts.lock();
            state.changes += 1;
            state.is_importing = false;
            state.error = match &errors[..] {
                [] => None,
                [error] => Some(error.clone()),
                [error, others @ ..] => Some(format!("{error} (and {} more)", others.len())),
            };
        });
    }

    fn import_one(&self, file: &Path) -> Result<(), String> {
        let folder = self.lock().folder.clone();
        let folder = folder.ok_or("There is no folder for LUTs")?;
        Lut::read(file)?;
        let failed = |error| format!("{error}");
        let bytes = fs::read(file).map_err(failed)?;
        fs::create_dir_all(&folder).map_err(failed)?;
        // The name must keep its meaning, as other photos may use it.
        let stem = file.file_stem().unwrap_or_default().to_string_lossy();
        for number in 1..1000 {
            let name = match number {
                1 => stem.trim().to_owned(),
                _ => format!("{} {number}", stem.trim()),
            };
            let name = LutName::new(&name).ok_or("Give the file another name first")?;
            if name.is_built_in() {
                continue;
            }
            if let Some(existing) = name.find(&folder) {
                match fs::read(existing).map_err(failed)? == bytes {
                    true => return Ok(()),
                    false => continue,
                }
            }
            let target = name.file(&folder, kind(&bytes));
            // Renamed at the end, so that there is never half of a file.
            let temporary = target.with_extension("tmp");
            return fs::write(&temporary, &bytes)
                .and_then(|()| fs::rename(&temporary, &target))
                .map_err(failed);
        }
        Err("There are too many with this name".to_owned())
    }

    /// Moves one to the trash, in the background.
    pub fn remove(&self, name: LutName) {
        self.in_background(move |luts| {
            let folder = luts.lock().folder.clone();
            let Some(folder) = folder else {
                return;
            };
            let result = name
                .find(&folder)
                .map_or(Ok(()), |file| sidecar::move_to_trash(&file));
            luts.update_names();
            let mut state = luts.lock();
            state.changes += 1;
            if let Err(error) = result {
                state.error = Some(format!("Could not remove the LUT: {error}"));
            }
        });
    }
}

fn file_name(file: &Path) -> String {
    file.file_name()
        .map_or_else(String::new, |name| name.to_string_lossy().into_owned())
}

#[cfg(test)]
pub mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    /// A file whose colors are made by `change`.
    pub fn cube(size: usize, change: impl Fn([f32; 3]) -> [f32; 3]) -> String {
        let mut text = format!("# Made for a test\nTITLE \"Test\"\n\nLUT_3D_SIZE {size}\n");
        for i in 0..size.pow(3) {
            let place = [i % size, i / size % size, i / size.pow(2)];
            let [r, g, b] = change(place.map(|v| v as f32 / (size - 1) as f32));
            text += &format!("{r:.6} {g:.6} {b:.6}\r\n");
        }
        text
    }

    fn assert_close(a: [f32; 3], b: [f32; 3]) {
        assert!(
            a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4),
            "{a:?} {b:?}"
        );
    }

    #[test]
    fn colors_are_looked_up() {
        let swap = |[r, g, b]: [f32; 3]| [0.5 * g, b, r];
        let lut = Lut::parse(cube(5, swap).as_bytes()).unwrap();
        for color in [[0.0; 3], [1.0; 3], [0.1, 0.55, 0.93], [0.25, 0.5, 1.0]] {
            assert_close(lut.apply(color), swap(color));
        }
        // Without an effect beyond the ends.
        assert_close(lut.apply([2.0, -1.0, 0.5]), [0.0, 0.5, 1.0]);
    }

    fn hald(level: usize, change: impl Fn([f32; 3]) -> [f32; 3]) -> Vec<u8> {
        let side = level.pow(3) as u32;
        let lut = Lut::from_colors(level.pow(2), change);
        let pixels = lut.colors.as_flattened().iter();
        let pixels: Vec<u8> = pixels.map(|v| (v * 255.0).round() as u8).collect();
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, side, side);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&pixels).unwrap();
        writer.finish().unwrap();
        bytes
    }

    #[test]
    fn hald_pictures_are_tables_as_well() {
        let swap = |[r, g, b]: [f32; 3]| [0.5 * g, b, r];
        // The second one is made smaller.
        for (level, size) in [(4, 16), (9, 65)] {
            let lut = Lut::parse_hald(&hald(level, swap)).unwrap();
            assert_eq!(lut.size, size);
            for color in [[0.0; 3], [1.0; 3], [0.1, 0.55, 0.93]] {
                let expected = swap(color);
                let close = lut
                    .apply(color)
                    .iter()
                    .zip(expected)
                    .all(|(a, b)| (a - b).abs() < 0.005);
                assert!(close, "{level} {color:?}");
            }
        }
        let mut other = Vec::new();
        let mut encoder = png::Encoder::new(&mut other, 30, 20);
        encoder.set_color(png::ColorType::Rgb);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(&[0; 1800]).unwrap();
        writer.finish().unwrap();
        assert!(Lut::parse_hald(&other).unwrap_err().contains("not a LUT"));
        assert!(Lut::parse_hald(&hald(4, swap)[..200]).is_err());
    }

    /// Shows all looks for each JPEG in a folder: `LOOK_PHOTOS=folder cargo test look_sheet --
    /// --ignored`
    #[test]
    #[ignore]
    fn look_sheet() {
        let Some(folder) = std::env::var_os("LOOK_PHOTOS") else {
            return;
        };
        let mut photos: Vec<PathBuf> = (fs::read_dir(folder).unwrap())
            .map(|file| file.unwrap().path())
            .filter(|file| file.extension().is_some_and(|extension| extension == "jpg"))
            .collect();
        photos.sort();
        const WIDTH: u32 = 320;
        const HEIGHT: u32 = 220;
        let columns = photos.len() as u32;
        let mut sheet = image::RgbImage::new(columns * WIDTH, 11 * HEIGHT);
        for (x, photo) in photos.iter().enumerate() {
            let photo = image::open(photo).unwrap();
            let filter = image::imageops::FilterType::Triangle;
            let photo = photo
                .resize_to_fill(WIDTH - 4, HEIGHT - 4, filter)
                .into_rgb8();
            for y in 0..11_usize {
                let name = y.checked_sub(1).and_then(|i| LutName::built_in().nth(i));
                let lut = name.map(|name| Luts::default().load(name).unwrap());
                let mut shown = photo.clone();
                if let Some(lut) = lut {
                    for pixel in shown.pixels_mut() {
                        let color = lut.apply(pixel.0.map(|v| f32::from(v) / 255.0));
                        pixel.0 = color.map(|v| (v * 255.0).round() as u8);
                    }
                }
                let at = [x as u32 * WIDTH, y as u32 * HEIGHT].map(i64::from);
                image::imageops::replace(&mut sheet, &shown, at[0], at[1]);
            }
        }
        sheet.save("target/looks.png").unwrap();
    }

    #[test]
    fn other_ranges_are_converted() {
        let text = cube(3, |color| color);
        let text = format!("DOMAIN_MIN 0 0 0\nDOMAIN_MAX 2 1 1\n{text}");
        let lut = Lut::parse(text.as_bytes()).unwrap();
        assert_close(lut.apply([1.0, 0.5, 0.2]), [0.5, 0.5, 0.2]);
    }

    #[test]
    fn bad_files_say_what_is_wrong() {
        let good = cube(2, |color| color);
        for (text, expected) in [
            ("hello world".to_owned(), "not a .cube file"),
            ("LUT_1D_SIZE 4\n".to_owned(), "1D"),
            ("LUT_3D_SIZE 100000\n".to_owned(), "100000"),
            ("LUT_3D_SIZE 2\n0 0 0\n".to_owned(), "1 instead of 8"),
            (format!("{good}0 0 0\n"), "9 instead of 8"),
            (format!("{good}0 nan 0\n"), "0 nan 0"),
            (format!("DOMAIN_MAX 0 1 1\n{good}"), "range"),
        ] {
            let error = Lut::parse(text.as_bytes()).unwrap_err();
            assert!(error.contains(expected), "{error}");
        }
    }

    #[test]
    fn names_cannot_leave_the_folder() {
        for name in ["", "..", "../a", "a/b", "a\\b", ".hidden", " a", "c:a"] {
            assert_eq!(LutName::new(name), None, "{name}");
        }
        assert_eq!(LutName::new("Über Film 1.2"), LutName::new("Über Film 1.2"));
    }

    #[test]
    fn imports_keep_what_is_there() {
        let folder =
            std::env::temp_dir().join(format!("raw-power-lut-import-{}", std::process::id()));
        fs::create_dir_all(folder.join("new")).unwrap();
        let luts = Luts::default();
        luts.set_folder(folder.join("kept"));
        let file = folder.join("new/Film.CUBE");
        let import = |text: String| {
            fs::write(&file, text).unwrap();
            let start = Instant::now();
            luts.import(vec![file.clone()]);
            while luts.is_importing() {
                assert!(start.elapsed() < Duration::from_secs(20));
                thread::sleep(Duration::from_millis(1));
            }
            let names = luts.names().unwrap();
            names.iter().map(|name| name.0).collect::<Vec<_>>()
        };
        assert_eq!(import(cube(2, |color| color)), ["Film"]);
        assert_eq!(import(cube(2, |color| color)), ["Film"]);
        assert_eq!(import(cube(2, |_| [0.5; 3])), ["Film", "Film 2"]);
        assert_eq!(luts.take_error(), None);
        // Those of the app keep their names.
        fs::rename(&file, folder.join("new/Warm film.cube")).unwrap();
        let start = Instant::now();
        luts.import(vec![folder.join("new/Warm film.cube")]);
        while luts.is_importing() {
            assert!(start.elapsed() < Duration::from_secs(20));
            thread::sleep(Duration::from_millis(1));
        }
        assert_eq!(luts.names().unwrap()[2].0, "Warm film 2");
        assert_eq!(import("nothing".to_owned()).len(), 3);
        assert!(luts.take_error().unwrap().contains("Film.CUBE"));

        let load = |name: &str| luts.load(LutName::new(name).unwrap());
        assert_close(load("Film").unwrap().apply([0.2; 3]), [0.2; 3]);
        assert_close(load("Film 2").unwrap().apply([0.2; 3]), [0.5; 3]);
        assert!(load("Gone").unwrap_err().contains("missing"));
        fs::remove_dir_all(&folder).unwrap();
    }
}
