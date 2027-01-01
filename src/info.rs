//! Reads what the camera has saved about a photo, for the info tab.

use std::{
    fs,
    io::Cursor,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};

use eframe::egui::Context;
use rawler::{
    Orientation,
    decoders::{RawDecodeParams, RawMetadata},
    exif::{Exif, ExifGPS},
    formats::tiff::{Entry, IFD, Rational, Value},
    rawimage::RawImage,
    rawsource::RawSource,
    tags::{ExifTag, TiffCommonTag},
};

use crate::{
    copies, jpeg, lens,
    merged::{self, Kind, Recipe},
    variants,
};

/// A name and its value.
pub type Row = (&'static str, String);

/// Unknown values are left out.
#[derive(Default, Debug)]
pub struct Info {
    pub camera: Vec<Row>,
    pub file: Vec<Row>,
    pub location: Vec<Row>,
    /// Latitude and longitude in degrees, in the form maps understand.
    pub coordinates: Option<String>,
    /// The focal length that shows the same on 35 mm film, in millimetres.
    pub focal: Option<f64>,
}

/// Reads on a background thread, as the files may be on a slow disk.
pub struct InfoLoader {
    jobs: mpsc::Sender<PathBuf>,
    results: mpsc::Receiver<(PathBuf, Info)>,
    path: Option<PathBuf>,
    info: Option<Info>,
}

impl InfoLoader {
    pub fn new(ctx: &Context) -> Self {
        let (jobs, receiver) = mpsc::channel::<PathBuf>();
        let (sender, results) = mpsc::channel();
        let ctx = ctx.clone();
        // Ends when `jobs` is dropped.
        thread::spawn(move || {
            while let Ok(mut path) = receiver.recv() {
                // Skip photos the user has already left.
                while let Ok(newer) = receiver.try_recv() {
                    path = newer;
                }
                let info = read(&path);
                if sender.send((path, info)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self {
            jobs,
            results,
            path: None,
            info: None,
        }
    }

    pub fn request(&mut self, path: Option<&Path>) {
        if self.path.as_deref() != path {
            self.path = path.map(Path::to_owned);
            self.info = None;
            if let Some(path) = path {
                // Fails only if the thread has crashed; then nothing is shown.
                let _ = self.jobs.send(path.to_owned());
            }
        }
        while let Ok((path, info)) = self.results.try_recv() {
            if self.path.as_ref() == Some(&path) {
                self.info = Some(info);
            }
        }
    }

    /// Replaces what was loaded.
    #[cfg(test)]
    pub fn insert(&mut self, info: Info) {
        self.info = Some(info);
    }

    /// `None` until it is loaded.
    pub fn get(&self) -> Option<&Info> {
        self.info.as_ref()
    }
}

pub fn read(path: &Path) -> Info {
    if let Some(number) = variants::number(path) {
        let mut info = read(&variants::original(path));
        let row = ("Variant", number.to_string());
        info.file.insert(info.file.len().min(1), row);
        return info;
    }
    if merged::is_merged(path) {
        return read_merged(path);
    }
    let mut info = Info::default();
    let name = path.file_name().unwrap_or(path.as_os_str());
    info.file
        .push(("Name", name.to_string_lossy().into_owned()));
    if let Ok(metadata) = fs::metadata(path) {
        let size = metadata.len() as f64 / 1e6;
        info.file.push(("Size", format!("{size:.1} MB")));
    }
    // Some unusual files make rawler panic; that must not end the thread.
    if jpeg::is_jpeg(path) {
        let added = catch_unwind(|| {
            let mut info = Info::default();
            add_jpeg(&mut info, path);
            info
        });
        if let Ok(added) = added {
            info.file.extend(added.file);
            return Info {
                file: info.file,
                ..added
            };
        }
        return info;
    }
    let decoded = catch_unwind(AssertUnwindSafe(|| {
        let source = RawSource::new(&copies::open(path)).ok()?;
        let decoder = rawler::get_decoder(&source).ok()?;
        let params = RawDecodeParams::default();
        let metadata = decoder.raw_metadata(&source, &params).ok();
        // Does not decode the pixels.
        let image = decoder.raw_image(&source, &params, true).ok();
        let focal = (metadata.as_ref()).and_then(|metadata| lens::film_focal(&source, metadata));
        Some((metadata, image, focal))
    }));
    if let Ok(Some((metadata, image, focal))) = decoded {
        info.focal = focal;
        let orientation = metadata.as_ref().and_then(|m| m.exif.orientation);
        if let Some(image) = &image {
            add_image(&mut info, image, orientation);
        }
        if let Some(metadata) = &metadata {
            let lens = metadata.lens.as_ref().map(|lens| lens.lens_name.as_str());
            let lens = text(metadata.exif.lens_model.as_deref()).or(text(lens));
            info.camera = camera(&metadata.make, &metadata.model, lens, &metadata.exif);
            if let Some(gps) = &metadata.exif.gps {
                add_location(&mut info, gps);
            }
        }
    }
    info
}

/// What it was made of, and the rest from its main photo.
fn read_merged(path: &Path) -> Info {
    let mut info = Info::default();
    let name = path.file_name().unwrap_or(path.as_os_str());
    let mut rows = vec![("Name", name.to_string_lossy().into_owned())];
    if let Ok(recipe) = Recipe::read(path) {
        let kind = match recipe.kind {
            Kind::Hdr(_) => "HDR",
            Kind::Focus => "Focus stack",
            Kind::Stars(_) => "Stars",
            Kind::Panorama(_) => "Panorama",
            Kind::Empty => "Empty scene",
            Kind::Lights(_) => "Light trails",
        };
        let text = format!("{kind} from {} photos", recipe.count());
        rows.push(("Merged", text));
        info = read(&recipe.main(path));
        let own = ["Name", "Size", "Bit depth"];
        info.file.retain(|(name, _)| !own.contains(name));
        if let Kind::Panorama(_) = recipe.kind {
            // Neither the size nor the focal length is that of a photo.
            info.file.retain(|(name, _)| *name != "Resolution");
            info.focal = None;
            if let Some(size) = merged::size(path) {
                add_size(&mut info, size, None);
            }
        }
    }
    rows.append(&mut info.file);
    info.file = rows;
    info
}

fn add_jpeg(info: &mut Info, path: &Path) {
    let Some((exif, (width, height))) = jpeg::header(path) else {
        return;
    };
    info.focal = jpeg_directories(exif.clone())
        .and_then(|root| lens::saved_film_focal(&root))
        .map(f64::from);
    let metadata = jpeg_metadata(exif);
    let orientation = metadata.as_ref().and_then(|m| m.exif.orientation);
    add_size(info, (width as usize, height as usize), orientation);
    info.file.push(("Bit depth", "8 bit".to_owned()));
    if let Some(metadata) = &metadata {
        let lens = text(metadata.exif.lens_model.as_deref());
        info.camera = camera(&metadata.make, &metadata.model, lens, &metadata.exif);
        if let Some(gps) = &metadata.exif.gps {
            add_location(info, gps);
        }
    }
}

fn jpeg_directories(exif: Vec<u8>) -> Option<IFD> {
    let directories = [ExifTag::ExifOffset.into(), ExifTag::GPSInfo.into()];
    IFD::new_root_with_correction(&mut Cursor::new(exif), 0, 0, 0, 10, &directories).ok()
}

fn jpeg_metadata(exif: Vec<u8>) -> Option<RawMetadata> {
    let root = jpeg_directories(exif)?;
    let mut exif = Exif::new(&root).ok()?;
    let details = root.get_sub_ifd(ExifTag::ExifOffset);
    let detail = |tag| ascii(details?.get_entry(tag)).map(str::to_owned);
    exif.lens_make = detail(ExifTag::LensMake);
    exif.lens_model = detail(ExifTag::LensModel);
    let name = |tag| ascii(root.get_entry(tag)).unwrap_or_default().to_owned();
    Some(RawMetadata {
        exif,
        make: name(TiffCommonTag::Make),
        model: name(TiffCommonTag::Model),
        lens: None,
        unique_image_id: None,
        rating: None,
    })
}

/// What the camera has saved, in the form for writing it to another file.
pub fn metadata(path: &Path) -> Option<RawMetadata> {
    let path = &*variants::original(path);
    // Some unusual files make rawler panic; that must not end the thread.
    let main = Recipe::read(path).ok().map(|recipe| recipe.main(path));
    let path = main.as_deref().unwrap_or(path);
    let read = || {
        if jpeg::is_jpeg(path) {
            return jpeg_metadata(jpeg::header(path)?.0);
        }
        let source = RawSource::new(&copies::open(path)).ok()?;
        let decoder = rawler::get_decoder(&source).ok()?;
        let params = RawDecodeParams::default();
        let mut metadata = decoder.raw_metadata(&source, &params).ok()?;
        if let (None, Some(lens)) = (&metadata.exif.lens_model, &metadata.lens) {
            metadata.exif.lens_model = Some(lens.lens_name.clone());
        }
        Some(metadata)
    };
    catch_unwind(AssertUnwindSafe(read)).ok().flatten()
}

fn ascii(entry: Option<&Entry>) -> Option<&str> {
    match &entry?.value {
        Value::Ascii(text) => text.strings().first().map(String::as_str),
        _ => None,
    }
}

/// `size` is the one before rotation.
fn add_size(info: &mut Info, size: (usize, usize), orientation: Option<u16>) {
    let (mut width, mut height) = size;
    if orientation.is_some_and(|o| Orientation::from_u16(o).to_flips().0) {
        (width, height) = (height, width);
    }
    let megapixels = (width * height) as f64 / 1e6;
    let resolution = format!("{width} × {height} ({megapixels:.1} MP)");
    info.file.push(("Resolution", resolution));
}

fn add_image(info: &mut Info, image: &RawImage, orientation: Option<u16>) {
    let area = image.crop_area.or(image.active_area).map(|area| area.d);
    let size = area.unwrap_or(image.dim());
    add_size(info, (size.w, size.h), orientation);
    if let Some(bits) = image.whitelevel.0.iter().max().and_then(|v| bit_depth(*v)) {
        info.file.push(("Bit depth", format!("{bits} bit")));
    }
}

/// From the brightest value of the sensor, as files often store 12 or 14 bits
/// in 16.
fn bit_depth(white: u32) -> Option<u32> {
    let bits = u32::BITS - white.leading_zeros();
    (8..=16).contains(&bits).then_some(bits)
}

pub fn camera(make: &str, model: &str, lens: Option<String>, exif: &Exif) -> Vec<Row> {
    let positive = |value: &Option<Rational>| ratio(value.as_ref()?).filter(|v| *v > 0.0);
    let bias = exif.exposure_bias.as_ref();
    let bias = bias
        .filter(|bias| bias.d != 0 && bias.n != 0)
        .map(|bias| f64::from(bias.n) / f64::from(bias.d));
    let date = exif
        .date_time_original
        .as_deref()
        .or(exif.create_date.as_deref());
    [
        ("Camera", text(Some(&format!("{make} {model}")))),
        ("Lens", lens),
        ("Shutter", positive(&exif.exposure_time).map(shutter)),
        (
            "Aperture",
            positive(&exif.fnumber).map(|v| format!("f/{}", number(v, 1))),
        ),
        ("ISO", iso(exif).map(|iso| iso.to_string())),
        (
            "Focal length",
            positive(&exif.focal_length).map(|v| format!("{} mm", number(v, 1))),
        ),
        ("Compensation", bias.map(|v| format!("{v:+.1} EV"))),
        // The date is written with colons, too.
        ("Taken", text(date).map(|date| date.replacen(':', "-", 2))),
    ]
    .into_iter()
    .filter_map(|(name, value)| Some((name, value?)))
    .collect()
}

pub fn iso(exif: &Exif) -> Option<u32> {
    // The oldest field is too small for high values, and then holds its limit.
    let old = exif.iso_speed_ratings.filter(|iso| *iso != u16::MAX);
    old.map(u32::from)
        .or(exif.recommended_exposure_index)
        .or(exif.iso_speed)
        .filter(|iso| *iso > 0)
}

/// Latitude and longitude in degrees.
pub fn position(gps: &ExifGPS) -> Option<(f64, f64)> {
    let degrees = |parts: &Option<[Rational; 3]>, direction: &Option<String>| {
        let [degrees, minutes, seconds] = parts.as_ref()?.each_ref().map(ratio);
        let value = degrees? + minutes? / 60.0 + seconds.unwrap_or(0.0) / 3600.0;
        let direction = direction.as_deref().unwrap_or_default().trim();
        let negative = direction.starts_with(['S', 'W', 's', 'w']);
        Some(if negative { -value } else { value })
    };
    let latitude = degrees(&gps.gps_latitude, &gps.gps_latitude_ref)?;
    let longitude = degrees(&gps.gps_longitude, &gps.gps_longitude_ref)?;
    // Cameras without a signal may write zeros.
    (latitude != 0.0 || longitude != 0.0).then_some((latitude, longitude))
}

fn add_location(info: &mut Info, gps: &ExifGPS) {
    let Some((latitude, longitude)) = position(gps) else {
        return;
    };
    let show = |value: f64, positive, negative| {
        let direction = if value < 0.0 { negative } else { positive };
        format!("{:.5}° {direction}", value.abs())
    };
    info.location.push(("Latitude", show(latitude, "N", "S")));
    info.location.push(("Longitude", show(longitude, "E", "W")));
    if let Some(altitude) = gps.gps_altitude.as_ref().and_then(ratio) {
        let sign = if gps.gps_altitude_ref == Some(1) {
            "-"
        } else {
            ""
        };
        info.location
            .push(("Altitude", format!("{sign}{altitude:.0} m")));
    }
    info.coordinates = Some(format!("{latitude:.5}, {longitude:.5}"));
}

pub fn ratio(value: &Rational) -> Option<f64> {
    (value.d != 0).then(|| f64::from(value.n) / f64::from(value.d))
}

pub fn text(value: Option<&str>) -> Option<String> {
    let value = value?.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!value.is_empty()).then(|| value.to_owned())
}

/// Without zeros at the end.
fn number(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    match text.contains('.') {
        true => text.trim_end_matches('0').trim_end_matches('.').to_owned(),
        false => text,
    }
}

fn shutter(seconds: f64) -> String {
    if seconds < 0.3 {
        format!("1/{:.0} s", 1.0 / seconds)
    } else {
        format!("{} s", number(seconds, 1))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::histogram::{more, short};

    #[test]
    fn values_look_like_on_a_camera() {
        assert_eq!(shutter(0.004), "1/250 s");
        assert_eq!(shutter(0.5), "0.5 s");
        assert_eq!(shutter(30.0), "30 s");
        assert_eq!(number(2.8, 1), "2.8");
        assert_eq!(number(100.0, 0), "100");
        assert_eq!(bit_depth(16383), Some(14));
        assert_eq!(bit_depth(15360), Some(14));
        assert_eq!(bit_depth(3880), Some(12));
        assert_eq!(bit_depth(1), None);
        assert_eq!(text(Some(" \0")), None);
    }

    #[test]
    fn coordinates_have_a_direction() {
        let parts = |d, m, s| Some([d, m, s].map(|n| Rational { n, d: 1 }));
        let mut gps = ExifGPS {
            gps_latitude: parts(33, 30, 0),
            gps_latitude_ref: Some("S".to_owned()),
            gps_longitude: parts(151, 0, 36),
            gps_longitude_ref: Some("E".to_owned()),
            ..Default::default()
        };
        let mut info = Info::default();
        add_location(&mut info, &gps);
        assert_eq!(info.location[0].1, "33.50000° S");
        assert_eq!(info.coordinates.unwrap(), "-33.50000, 151.01000");

        // No signal.
        for missing in [parts(0, 0, 0), None] {
            gps.gps_latitude = missing;
            gps.gps_longitude = missing;
            let mut info = Info::default();
            add_location(&mut info, &gps);
            assert!(info.location.is_empty() && info.coordinates.is_none());
        }
    }

    #[test]
    fn histogram_finds_its_rows() {
        let ratio = |n, d| Some(Rational { n, d });
        let exif = Exif {
            exposure_time: ratio(1, 250),
            fnumber: ratio(28, 10),
            iso_speed_ratings: Some(400),
            focal_length: ratio(50, 1),
            ..Default::default()
        };
        let mut info = Info {
            camera: camera("Abc", "X1", Some("50mm F2".to_owned()), &exif),
            ..Default::default()
        };
        assert_eq!(short(&info), ["1/250 s", "f/2.8", "ISO 400", "50 mm"]);
        assert_eq!(more(&info), ["Camera: Abc X1", "Lens: 50mm F2"]);
        // Unknown values are left out.
        info.camera = camera("", "", None, &Exif::default());
        assert!(short(&info).is_empty() && more(&info).is_empty());
    }
}
