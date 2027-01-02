//! Stores the edits and the rating of a photo in a small JSON file next to it.
//!
//! `photo.ARW` gets `photo.ARW.rawpower.json`. The photo is never changed. What replaces removed
//! objects is large, so it is in `photo.ARW.rawpower.objects.json`, and only written when it
//! changes.

use std::{
    collections::{BTreeSet, HashMap},
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
};

use eframe::egui::{Context, Rect, pos2};
use serde_json::{Map, Value, json};

use crate::{
    brush::{self, Found, Stroke},
    color_editor::{ColorEdit, ColorEdits},
    crop::{ASPECTS, Crop, MAX_ANGLE},
    curve::Curve,
    fill::Fill,
    heal::{Finding, Method, Spot, Spots},
    layers::{BACKGROUND, Layer, Layers, Mask, Shape, Stack},
    lut::LutName,
    perspective::{FOCALS, Guide, MAX_ASPECT, MAX_TILT, Perspective},
    tools::{SETTINGS, UNEDITED, Values, unedited},
    variants,
};

/// Everything the user changed on a photo.
#[derive(Clone, Debug, PartialEq)]
pub struct Edits {
    /// Those of the background.
    pub values: Values,
    pub crop: Option<Crop>,
    pub layers: Layers,
    pub retouch: Spots,
}

impl Edits {
    /// Those of a photo that the user has not changed.
    pub fn new(photo: &Path) -> Self {
        Self {
            values: unedited(photo),
            ..Self::default()
        }
    }

    pub fn stack(&self) -> Stack {
        Stack {
            background: self.values,
            layers: self.layers.clone(),
        }
    }
}

/// Without any photo. `new` is for one.
impl Default for Edits {
    fn default() -> Self {
        Self {
            values: UNEDITED,
            crop: None,
            layers: Layers::default(),
            retouch: Spots::default(),
        }
    }
}

/// What the user thinks of a photo.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Mark {
    /// 0 without a rating.
    pub stars: u8,
    pub rejected: bool,
}

pub const MAX_STARS: u8 = 5;

/// Increase when saved values change their meaning, and convert old ones.
const VERSION: u64 = 1;

/// Names of the tone curves, in the order of `Curves`.
pub const CURVES: [&str; 4] = ["curve", "red_curve", "green_curve", "blue_curve"];

pub fn sidecar(photo: &Path) -> PathBuf {
    let mut name = photo.as_os_str().to_owned();
    name.push(".rawpower.json");
    name.into()
}

/// Where the pictures are that replace removed objects.
pub fn objects_file(photo: &Path) -> PathBuf {
    let mut name = photo.as_os_str().to_owned();
    name.push(".rawpower.objects.json");
    name.into()
}

enum Existing {
    Missing,
    Broken,
    Newer,
    Valid(Map<String, Value>),
}

fn read(file: &Path) -> io::Result<Existing> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Existing::Missing),
        Err(error) => return Err(error),
    };
    let Ok(Value::Object(content)) = serde_json::from_slice(&bytes) else {
        return Ok(Existing::Broken);
    };
    Ok(match content.get("version").and_then(Value::as_u64) {
        None => Existing::Broken,
        Some(version) if version > VERSION => Existing::Newer,
        Some(_) => Existing::Valid(content),
    })
}

const NEWER: &str = "The edits were made with a newer version of Raw Power";

pub fn load(photo: &Path) -> Result<Edits, String> {
    parse(photo, read(&sidecar(photo)))
}

fn parse(photo: &Path, existing: io::Result<Existing>) -> Result<Edits, String> {
    match existing {
        Ok(Existing::Valid(content)) => Ok(parse_edits(photo, content.get("edits"))),
        Ok(Existing::Missing) => Ok(Edits::new(photo)),
        Ok(Existing::Broken) => Err("The file with the saved edits is damaged".to_owned()),
        Ok(Existing::Newer) => Err(NEWER.to_owned()),
        Err(error) => Err(format!("Could not load the edits: {error}")),
    }
}

/// The saved edits without the retouched spots, as they are in the file.
pub struct Look(Value);

impl Look {
    /// `None` without any. Quick, as nothing is parsed further.
    pub fn read(photo: &Path) -> Option<Self> {
        let Ok(Existing::Valid(mut content)) = read(&sidecar(photo)) else {
            return None;
        };
        let mut edits = content.remove("edits")?;
        let entries = edits.as_object_mut()?;
        entries.remove("retouch");
        (!entries.is_empty()).then_some(Self(edits))
    }

    /// Another one for other edits.
    pub fn text(&self) -> String {
        self.0.to_string()
    }

    pub fn edits(&self, photo: &Path) -> Edits {
        parse_edits(photo, Some(&self.0))
    }
}

fn parse_edits(photo: &Path, edits: Option<&Value>) -> Edits {
    let spots = edits.and_then(|edits| edits.get("retouch")?.as_array());
    let has_objects = spots.is_some_and(|spots| spots.iter().any(|spot| fill_id(spot).is_some()));
    let objects = match has_objects {
        true => read_objects(photo),
        false => Map::new(),
    };
    Edits {
        values: parse_values(edits, &unedited(photo)),
        crop: edits.and_then(|edits| parse_crop(edits.get("crop")?)),
        layers: edits
            .and_then(|edits| edits.get("layers"))
            .map_or_else(Layers::default, parse_layers),
        retouch: spots.map_or_else(Spots::default, |spots| {
            let spots = spots.iter().filter_map(|spot| parse_spot(spot, &objects));
            spots.map(Arc::new).collect()
        }),
    }
}

/// The name of the LUT.
const LUT: &str = "lut";

/// Without a value, or with one that makes no sense, a setting is as in `start`.
fn parse_values(edits: Option<&Value>, start: &Values) -> Values {
    Values {
        settings: std::array::from_fn(|i| {
            edits
                .and_then(|edits| edits.get(SETTINGS[i].key)?.as_f64())
                .map_or(start[i], |value| SETTINGS[i].clamp(value))
        }),
        curves: CURVES.map(|name| {
            edits
                .and_then(|edits| parse_curve(edits.get(name)?))
                .unwrap_or(Curve::NEUTRAL)
        }),
        color_edits: edits
            .and_then(|edits| edits.get("color_edits"))
            .map_or(ColorEdits::NONE, parse_color_edits),
        lut: edits.and_then(|edits| LutName::new(edits.get(LUT)?.as_str()?)),
    }
}

/// Replaces the values in `edits`, and keeps everything else. Leaves out those as in `start`.
fn insert_values(edits: &mut Map<String, Value>, values: &Values, start: &Values) {
    for (i, (setting, value)) in SETTINGS.iter().zip(&values.settings).enumerate() {
        if *value == start[i] {
            edits.remove(setting.key);
        } else {
            edits.insert(setting.key.to_owned(), json!(value));
        }
    }
    for (name, curve) in CURVES.into_iter().zip(&values.curves) {
        if *curve == Curve::NEUTRAL {
            edits.remove(name);
        } else {
            edits.insert(name.to_owned(), json!(curve.points()));
        }
    }
    let color_edits = values.color_edits.get();
    if color_edits.is_empty() {
        edits.remove("color_edits");
    } else {
        let list = color_edits.iter().map(color_edit_to_json).collect();
        edits.insert("color_edits".to_owned(), Value::Array(list));
    }
    match values.lut {
        Some(lut) => edits.insert(LUT.to_owned(), json!(lut.as_str())),
        None => edits.remove(LUT),
    };
}

/// Leaves out what makes no sense.
fn parse_layers(value: &Value) -> Layers {
    let mut layers = Layers::default();
    for value in value.as_array().into_iter().flatten() {
        let Some(shape) = value.get("mask").and_then(parse_shape) else {
            continue;
        };
        let switch = |value: Option<&Value>| value.and_then(Value::as_bool);
        let layer = Layer {
            id: BACKGROUND,
            name: value
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or("Layer")
                .to_owned(),
            visible: switch(value.get("visible")).unwrap_or(true),
            opacity: value
                .get("opacity")
                .and_then(Value::as_f64)
                .map_or(100.0, |opacity| opacity.clamp(0.0, 100.0)),
            mask: Mask {
                shape,
                inverted: switch(value["mask"].get("inverted")).unwrap_or(false),
            },
            values: parse_values(value.get("edits"), &UNEDITED),
        };
        if layers.push(layer).is_none() {
            break;
        }
    }
    layers
}

/// A list, as there may be more than one shape in the future.
fn parse_shape(mask: &Value) -> Option<Shape> {
    let [shape] = mask.get("shapes")?.as_array()?.as_slice() else {
        return None;
    };
    let number = |name: &str| shape.get(name)?.as_f64();
    let pair = |name: &str| match shape.get(name)?.as_array()?.as_slice() {
        [a, b] => Some([a.as_f64()?, b.as_f64()?]),
        _ => None,
    };
    let shape = match shape.get("type")?.as_str()? {
        "linear" => Shape::Linear {
            from: pair("from")?,
            to: pair("to")?,
        },
        "radial" => Shape::Radial {
            center: pair("center")?,
            radii: pair("radii")?,
            angle: number("angle").unwrap_or(0.0),
            feather: number("feather").unwrap_or(0.0),
        },
        "brush" => Shape::Brush(
            (shape.get("strokes")?.as_array()?.iter())
                .filter_map(parse_stroke)
                .collect(),
        ),
        "color" => Shape::Color {
            colors: (shape.get("colors")?.as_array()?.iter())
                .filter_map(parse_color_edit)
                .collect(),
            strokes: (shape.get("strokes").and_then(Value::as_array).into_iter())
                .flatten()
                .filter_map(parse_stroke)
                .collect(),
        },
        _ => return None,
    };
    shape.limited()
}

fn parse_stroke(stroke: &Value) -> Option<Stroke> {
    let number = |name: &str| stroke.get(name)?.as_f64();
    if let Some(found) = stroke.get("found") {
        let pair = |name: &str| match found.get(name)?.as_array()?.as_slice() {
            [x, y] => Some([x.as_u64()? as usize, y.as_u64()? as usize]),
            _ => None,
        };
        let place = [pair("from")?, pair("size")?];
        let found = Found::parse(found.get("png")?.as_str()?, place)?;
        let erase = stroke.get("erase").and_then(Value::as_bool) == Some(true);
        let part = stroke.get("part").and_then(Value::as_str);
        let mut parts = brush::Part::ALL.into_iter();
        let part = parts.find(|known| part == Some(part_name(*known)));
        let hidden = stroke.get("hidden").and_then(Value::as_bool) == Some(true);
        return Some(Stroke::from_part(Arc::new(found), erase, part, hidden));
    }
    Stroke::parse(
        stroke.get("points")?.as_str()?,
        number("radius")?,
        number("softness").unwrap_or(0.0),
        number("strength").unwrap_or(100.0),
        stroke.get("erase").and_then(Value::as_bool) == Some(true),
    )
}

fn part_name(part: brush::Part) -> &'static str {
    match part {
        brush::Part::Face => "face",
        brush::Part::Body => "body",
        brush::Part::BelowEyes => "below-eyes",
    }
}

fn stroke_to_json(stroke: &Stroke) -> Value {
    if let Some(found) = &stroke.found {
        let [from, size] = found.place();
        let mut json = json!({
            "found": {"png": found.text(), "from": from, "size": size},
            "erase": stroke.erase,
        });
        if let Some(part) = stroke.part {
            json["part"] = part_name(part).into();
            json["hidden"] = stroke.hidden.into();
        }
        return json;
    }
    json!({
        "points": stroke.points_text(),
        "radius": stroke.radius,
        "softness": stroke.softness,
        "strength": stroke.strength,
        "erase": stroke.erase,
    })
}

/// The entry in the file with the objects.
fn fill_id(spot: &Value) -> Option<&str> {
    spot.get("object")?.as_str()
}

/// Empty if there are none, or the file is damaged.
fn read_objects(photo: &Path) -> Map<String, Value> {
    match read(&objects_file(photo)) {
        Ok(Existing::Valid(mut content)) => match content.remove("objects") {
            Some(Value::Object(objects)) => objects,
            _ => Map::new(),
        },
        _ => Map::new(),
    }
}

fn write_objects(photo: &Path, objects: Map<String, Value>) -> Result<(), String> {
    let file = objects_file(photo);
    let result = match objects.is_empty() {
        true => fs::remove_file(&file),
        false => {
            let content = json!({"version": VERSION, "objects": objects});
            write(&file, &format!("{content}\n"))
        }
    };
    match result {
        Err(error) if error.kind() != io::ErrorKind::NotFound => {
            Err(format!("Could not save the removed objects: {error}"))
        }
        _ => Ok(()),
    }
}

/// Before the edits that need them are saved.
fn add_objects(photo: &Path, spots: &Spots) -> Result<(), String> {
    let fills: Vec<&Arc<Fill>> = (spots.get().iter())
        .filter_map(|spot| spot.fill.as_ref())
        .collect();
    if fills.is_empty() {
        return Ok(());
    }
    if let Ok(Existing::Newer) = read(&objects_file(photo)) {
        return Err(format!("{NEWER}, so they are not overwritten"));
    }
    let mut objects = read_objects(photo);
    let mut has_changed = false;
    for fill in fills {
        if let Some(json) = fill.json()
            && objects.get(&fill.id) != Some(json)
        {
            objects.insert(fill.id.clone(), json.clone());
            has_changed = true;
        }
    }
    match has_changed {
        true => write_objects(photo, objects),
        false => Ok(()),
    }
}

/// Removes those that the edits do not need any more, also not the ones from before an agent.
fn remove_unused_objects(photo: &Path, content: &Map<String, Value>) -> Result<(), String> {
    fn collect<'a>(value: &'a Value, used: &mut BTreeSet<&'a str>) {
        match value {
            Value::Object(map) => {
                used.extend(fill_id(value));
                map.values().for_each(|value| collect(value, used));
            }
            Value::Array(list) => list.iter().for_each(|value| collect(value, used)),
            _ => {}
        }
    }
    if !matches!(read(&objects_file(photo)), Ok(Existing::Valid(_))) {
        return Ok(());
    }
    let mut used = BTreeSet::new();
    content.values().for_each(|value| collect(value, &mut used));
    let mut objects = read_objects(photo);
    let before = objects.len();
    objects.retain(|id, _| used.contains(id.as_str()));
    match objects.len() == before && before > 0 {
        true => Ok(()),
        false => write_objects(photo, objects),
    }
}

fn parse_spot(spot: &Value, objects: &Map<String, Value>) -> Option<Spot> {
    let number = |name: &str| spot.get(name)?.as_f64();
    let points = |name: &str| brush::points_from_text(spot.get(name)?.as_str()?, i32::MAX / 2);
    let [source] = points("source")?.try_into().ok()?;
    let fill = fill_id(spot).map(|id| Arc::new(Fill::load(id.to_owned(), objects.get(id))));
    Spot {
        points: points("points")?,
        source,
        radius: number("radius")?,
        softness: number("softness").unwrap_or(0.0),
        strength: number("strength").unwrap_or(100.0),
        method: match spot.get("method").and_then(Value::as_str) {
            _ if fill.is_some() => Method::Remove,
            Some("copy") => Method::Copy,
            _ => Method::Heal,
        },
        found: match spot.get("found") {
            Some(Value::Bool(true)) => Some(Finding::Dust),
            Some(Value::String(name)) if name == "blemish" => Some(Finding::Blemish),
            _ => None,
        },
        fill,
    }
    .limited()
}

fn spot_to_json(spot: &Spot) -> Value {
    let mut json = json!({
        "points": brush::points_to_text(&spot.points),
        "source": brush::points_to_text(&[spot.source]),
        "radius": spot.radius,
        "softness": spot.softness,
        "strength": spot.strength,
        "method": match spot.method {
            Method::Heal => "heal",
            Method::Copy => "copy",
            Method::Remove => "remove",
        },
        "found": match spot.found {
            None => json!(false),
            Some(Finding::Dust) => json!(true),
            Some(Finding::Blemish) => json!("blemish"),
        },
    });
    if let Some(fill) = &spot.fill {
        json["object"] = fill.id.clone().into();
    }
    json
}

fn layer_to_json(layer: &Layer) -> Value {
    let shape = match &layer.mask.shape {
        Shape::Brush(strokes) => {
            let strokes: Vec<Value> = strokes.iter().map(stroke_to_json).collect();
            json!({"type": "brush", "strokes": strokes})
        }
        Shape::Color { colors, strokes } => {
            let colors: Vec<Value> = colors.iter().map(color_range_to_json).collect();
            let strokes: Vec<Value> = strokes.iter().map(stroke_to_json).collect();
            json!({"type": "color", "colors": colors, "strokes": strokes})
        }
        Shape::Linear { from, to } => json!({"type": "linear", "from": from, "to": to}),
        Shape::Radial {
            center,
            radii,
            angle,
            feather,
        } => json!({
            "type": "radial",
            "center": center,
            "radii": radii,
            "angle": angle,
            "feather": feather,
        }),
    };
    let mut edits = Map::new();
    insert_values(&mut edits, &layer.values, &UNEDITED);
    json!({
        "name": layer.name,
        "visible": layer.visible,
        "opacity": layer.opacity,
        "mask": {"inverted": layer.mask.inverted, "shapes": [shape]},
        "edits": edits,
    })
}

/// Problems with the file are reported by `load`, once the photo is opened.
pub fn load_mark(photo: &Path) -> Mark {
    let Ok(Existing::Valid(content)) = read(&sidecar(photo)) else {
        return Mark::default();
    };
    let stars = content.get("rating").and_then(Value::as_u64).unwrap_or(0);
    Mark {
        stars: stars.min(MAX_STARS.into()) as u8,
        rejected: content.get("rejected").and_then(Value::as_bool) == Some(true),
    }
}

/// Returns `None` if it makes no sense.
pub fn parse_curve(value: &Value) -> Option<Curve> {
    let point = |point: &Value| match point.as_array()?.as_slice() {
        [x, y] => Some([x.as_f64()?, y.as_f64()?]),
        _ => None,
    };
    let points: Option<Vec<_>> = value.as_array()?.iter().map(point).collect();
    Curve::from_points(&points?)
}

/// Leaves out what makes no sense.
fn parse_color_edits(value: &Value) -> ColorEdits {
    let mut edits = ColorEdits::NONE;
    let list = value.as_array().into_iter().flatten();
    for edit in list.filter_map(parse_color_edit) {
        if edits.add(edit).is_none() {
            break;
        }
    }
    edits
}

/// Also for the colors of masks, which only have a range.
fn parse_color_edit(value: &Value) -> Option<ColorEdit> {
    let number = |name: &str| value.get(name)?.as_f64();
    let usual = ColorEdit::WHOLE;
    let switch = |name: &str| value.get(name)?.as_bool();
    let edit = ColorEdit {
        hue: number("hue")?,
        saturation: number("saturation")?,
        before: number("before").unwrap_or(usual.before),
        after: number("after").unwrap_or(usual.after),
        low: number("low").unwrap_or(usual.low),
        high: number("high").unwrap_or(usual.high),
        smoothness: number("smoothness").unwrap_or(usual.smoothness),
        inverted: switch("inverted").unwrap_or(usual.inverted),
        enabled: switch("enabled").unwrap_or(usual.enabled),
        hue_shift: number("hue_shift").unwrap_or(0.0),
        saturation_shift: number("saturation_shift").unwrap_or(0.0),
        lightness: number("lightness").unwrap_or(0.0),
        even_hue: number("even_hue").unwrap_or(0.0),
        even_saturation: number("even_saturation").unwrap_or(0.0),
        even_lightness: number("even_lightness").unwrap_or(0.0),
        light: number("light").unwrap_or(0.0),
    };
    Some(edit.limited())
}

fn color_range_to_json(edit: &ColorEdit) -> Value {
    json!({
        "hue": edit.hue,
        "saturation": edit.saturation,
        "before": edit.before,
        "after": edit.after,
        "low": edit.low,
        "high": edit.high,
        "smoothness": edit.smoothness,
    })
}

fn color_edit_to_json(edit: &ColorEdit) -> Value {
    let mut json = color_range_to_json(edit);
    json["inverted"] = edit.inverted.into();
    json["enabled"] = edit.enabled.into();
    json["hue_shift"] = edit.hue_shift.into();
    json["saturation_shift"] = edit.saturation_shift.into();
    json["lightness"] = edit.lightness.into();
    json["even_hue"] = edit.even_hue.into();
    json["even_saturation"] = edit.even_saturation.into();
    json["even_lightness"] = edit.even_lightness.into();
    json["light"] = edit.light.into();
    json
}

/// Returns `None` if it makes no sense.
fn parse_crop(value: &Value) -> Option<Crop> {
    let number = |name: &str| value.get(name)?.as_f64();
    let (left, top) = (number("left")? as f32, number("top")? as f32);
    let (right, bottom) = (number("right")? as f32, number("bottom")? as f32);
    // Rotated photos reach beyond their unrotated frame, panoramas even far.
    let valid = |min: f32, max: f32| min >= -10.0 && max <= 10.0 && max - min > 1e-3;
    let aspect = value.get("aspect").and_then(Value::as_str);
    (valid(left, right) && valid(top, bottom)).then(|| Crop {
        rect: Rect::from_min_max(pos2(left, top), pos2(right, bottom)),
        angle: number("angle").unwrap_or(0.0).clamp(-MAX_ANGLE, MAX_ANGLE),
        aspect: aspect.and_then(|name| ASPECTS.iter().position(|aspect| aspect.0 == name)),
        perspective: (value.get("perspective").and_then(parse_perspective))
            .unwrap_or(Perspective::NONE),
    })
}

/// Returns `None` if it makes no sense.
fn parse_perspective(value: &Value) -> Option<Perspective> {
    let number = |name: &str| value.get(name).and_then(Value::as_f64);
    let limited = |name: &str, limit: f64| number(name).unwrap_or(0.0).clamp(-limit, limit);
    let focal = number("focal_length")?;
    let mut perspective = Perspective {
        vertical: limited("vertical", MAX_TILT),
        horizontal: limited("horizontal", MAX_TILT),
        amount: number("amount").unwrap_or(100.0).clamp(0.0, 100.0),
        aspect: limited("aspect", MAX_ASPECT),
        focal: focal.clamp(FOCALS[0], FOCALS[1]),
        ..Perspective::NONE
    };
    let guides = value.get("guides").and_then(Value::as_array);
    perspective.set_guides(guides.into_iter().flatten().filter_map(parse_guide));
    Some(perspective)
}

fn parse_guide(value: &Value) -> Option<Guide> {
    let place = |name: &str| {
        let place = value.get(name)?.as_array()?;
        let [x, y] = place.as_slice() else {
            return None;
        };
        let place = [x.as_f64()?, y.as_f64()?];
        place
            .iter()
            .all(|v| (-1.0..=2.0).contains(v))
            .then_some(place)
    };
    let ends = [place("from")?, place("to")?];
    let upright = value.get("upright")?.as_bool()?;
    (ends[0] != ends[1]).then_some(Guide { ends, upright })
}

fn perspective_to_json(perspective: &Perspective) -> Value {
    let guide = |guide: &Guide| {
        let [from, to] = guide.ends;
        json!({"from": from, "to": to, "upright": guide.upright})
    };
    let mut json = json!({
        "vertical": perspective.vertical,
        "horizontal": perspective.horizontal,
        "amount": perspective.amount,
        "aspect": perspective.aspect,
        "focal_length": perspective.focal,
    });
    let guides: Vec<Value> = perspective.guides().map(guide).collect();
    if !guides.is_empty() {
        json["guides"] = guides.into();
    }
    json
}

pub fn crop_to_json(crop: &Crop) -> Value {
    let round = |value: f32| (f64::from(value) * 1e5).round() / 1e5;
    let mut json = json!({
        "left": round(crop.rect.left()),
        "top": round(crop.rect.top()),
        "right": round(crop.rect.right()),
        "bottom": round(crop.rect.bottom()),
        "angle": crop.angle,
    });
    if let Some(index) = crop.aspect {
        json["aspect"] = ASPECTS[index].0.into();
    }
    if !crop.perspective.is_unused() {
        json["perspective"] = perspective_to_json(&crop.perspective);
    }
    json
}

/// Returns the edits as they are in the file.
fn save(photo: &Path, new: &Edits) -> Result<Value, String> {
    add_objects(photo, &new.retouch)?;
    let mut text = Value::Null;
    update(photo, |content| {
        insert_edits(photo, content, new);
        text = content.get("edits").cloned().unwrap_or(Value::Null);
    })?;
    Ok(text)
}

fn insert_edits(photo: &Path, content: &mut Map<String, Value>, new: &Edits) {
    let mut edits = match content.remove("edits") {
        Some(Value::Object(edits)) => edits,
        _ => Map::new(),
    };
    insert_values(&mut edits, &new.values, &unedited(photo));
    if new.layers.is_empty() {
        edits.remove("layers");
    } else {
        let list = new.layers.get().iter().map(layer_to_json).collect();
        edits.insert("layers".to_owned(), Value::Array(list));
    }
    if new.retouch.is_empty() {
        edits.remove("retouch");
    } else {
        let list = new.retouch.get().iter().map(|spot| spot_to_json(spot));
        edits.insert("retouch".to_owned(), Value::Array(list.collect()));
    }
    match &new.crop {
        Some(crop) => edits.insert("crop".to_owned(), crop_to_json(crop)),
        None => edits.remove("crop"),
    };
    if !edits.is_empty() {
        content.insert("edits".to_owned(), Value::Object(edits));
    }
}

fn save_mark(photo: &Path, mark: Mark) -> Result<(), String> {
    update(photo, |content| insert_mark(content, mark))
}

fn insert_mark(content: &mut Map<String, Value>, mark: Mark) {
    match mark.stars {
        0 => content.remove("rating"),
        stars => content.insert("rating".to_owned(), json!(stars)),
    };
    match mark.rejected {
        false => content.remove("rejected"),
        true => content.insert("rejected".to_owned(), json!(true)),
    };
}

/// Who made the edits or the rating of a photo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Author {
    Nobody,
    User,
    /// An AI agent, and the user has not changed them since.
    Agent,
}

/// What an AI agent can change, each with its entries in the file. The entry `agent` keeps what
/// was there before the agent, and what the agent has made of it.
#[derive(Clone, Copy)]
enum Part {
    Edits,
    Mark,
}

impl Part {
    fn name(self) -> &'static str {
        match self {
            Self::Edits => "edits",
            Self::Mark => "mark",
        }
    }

    fn keys(self) -> &'static [&'static str] {
        match self {
            Self::Edits => &["edits"],
            Self::Mark => &["rating", "rejected"],
        }
    }

    fn get(self, content: &Map<String, Value>) -> Value {
        let entry = |key: &&str| Some(((*key).to_owned(), content.get(*key)?.clone()));
        Value::Object(self.keys().iter().filter_map(entry).collect())
    }

    fn author(self, content: &Map<String, Value>) -> Author {
        let now = self.get(content);
        if now == json!({}) {
            return Author::Nobody;
        }
        let agent = content
            .get("agent")
            .and_then(|agent| agent.get(self.name()));
        match agent.and_then(|agent| agent.get("after")) {
            Some(after) if *after == now => Author::Agent,
            _ => Author::User,
        }
    }

    /// Changes the entries, and remembers how they were before the agent.
    fn change(
        self,
        content: &mut Map<String, Value>,
        change: impl FnOnce(&mut Map<String, Value>),
    ) {
        let now = self.get(content);
        change(content);
        let after = self.get(content);
        let mut agent = match content.remove("agent") {
            Some(Value::Object(agent)) => agent,
            _ => Map::new(),
        };
        let before = match agent.remove(self.name()) {
            // Nobody else has changed anything in between.
            Some(old) if old.get("after") == Some(&now) => old["before"].clone(),
            _ => now,
        };
        if before != after {
            let entry = json!({"before": before, "after": after});
            agent.insert(self.name().to_owned(), entry);
        }
        if !agent.is_empty() {
            content.insert("agent".to_owned(), Value::Object(agent));
        }
    }

    /// Returns whether there was something to restore. What the user has changed since then stays.
    fn restore(self, content: &mut Map<String, Value>) -> bool {
        let now = self.get(content);
        let Some(Value::Object(agent)) = content.get_mut("agent") else {
            return false;
        };
        if agent.get(self.name()).and_then(|entry| entry.get("after")) != Some(&now) {
            return false;
        }
        let Some(entry) = agent.remove(self.name()) else {
            return false;
        };
        if agent.is_empty() {
            content.remove("agent");
        }
        for key in self.keys() {
            content.remove(*key);
        }
        if let Some(before) = entry.get("before").and_then(Value::as_object) {
            content.extend(before.clone());
        }
        true
    }
}

/// Who made the edits, and who the rating. Damaged files are reported by `load`.
pub fn authors(photo: &Path) -> [Author; 2] {
    match read(&sidecar(photo)) {
        Ok(Existing::Valid(content)) => [Part::Edits, Part::Mark].map(|part| part.author(&content)),
        _ => [Author::Nobody; 2],
    }
}

/// Saves edits of an AI agent at once.
pub fn save_from_agent(photo: &Path, new: &Edits) -> Result<(), String> {
    add_objects(photo, &new.retouch)?;
    update(photo, |content| {
        Part::Edits.change(content, |content| insert_edits(photo, content, new));
    })
}

pub fn save_mark_from_agent(photo: &Path, mark: Mark) -> Result<(), String> {
    update(photo, |content| {
        Part::Mark.change(content, |content| insert_mark(content, mark));
    })
}

/// Brings back the edits and the rating from before the agent. Returns whether there were any
/// changes of the agent.
pub fn restore(photo: &Path) -> Result<bool, String> {
    // Reports files that are damaged, and does not create one.
    load(photo)?;
    let mut restored = false;
    update(photo, |content| {
        for part in [Part::Edits, Part::Mark] {
            restored |= part.restore(content);
        }
    })?;
    Ok(restored)
}

/// Changes only a part of the file, and removes it if nothing is left.
fn update(photo: &Path, change: impl FnOnce(&mut Map<String, Value>)) -> Result<(), String> {
    let file = sidecar(photo);
    let failed = |error: io::Error| format!("Could not save the edits: {error}");

    let mut is_damaged = false;
    // Keep entries this version does not know.
    let mut content = match read(&file).map_err(failed)? {
        Existing::Valid(content) => content,
        Existing::Missing => Map::new(),
        Existing::Newer => return Err(format!("{NEWER}, so they are not overwritten")),
        Existing::Broken => {
            // Somebody may still want to rescue it.
            let mut backup = file.clone().into_os_string();
            backup.push(".damaged");
            fs::rename(&file, backup).map_err(failed)?;
            is_damaged = true;
            Map::new()
        }
    };
    content.remove("version");
    change(&mut content);
    if variants::number(photo).is_some() {
        // Without the file, there would be no variant.
        content.insert("variant".to_owned(), json!(true));
    }
    if content.is_empty() {
        match fs::remove_file(&file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(failed(error)),
            _ => {}
        }
    } else {
        content.insert("version".to_owned(), json!(VERSION));
        let text = format!("{:#}\n", Value::Object(content.clone()));
        write(&file, &text).map_err(failed)?;
    }
    match is_damaged {
        // The backup may need them.
        true => Ok(()),
        false => remove_unused_objects(photo, &content),
    }
}

/// Waits until a file is on the disk. Some network shares cannot tell, which is no reason to fail.
pub fn sync(file: &File) -> io::Result<()> {
    match file.sync_all() {
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
            ) =>
        {
            Ok(())
        }
        result => result,
    }
}

/// Replaces the file in one step, so that a crash cannot leave half of it.
fn write(file: &Path, text: &str) -> io::Result<()> {
    let mut temporary = file.as_os_str().to_owned();
    temporary.push(".tmp");
    let result = File::create(&temporary)
        .and_then(|mut output| {
            output.write_all(text.as_bytes())?;
            sync(&output)
        })
        .and_then(|()| fs::rename(&temporary, file));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

enum Change {
    Edits(Box<Edits>),
    Mark(Mark),
    Trash,
    /// The app knows that its version of a photo is a variant now.
    Accept,
}

pub enum Done {
    Saved(PathBuf, Result<(), String>),
    /// Somebody else has changed the edits of this photo, such as the same app on another
    /// computer. Ours are in a new variant.
    Conflict {
        photo: PathBuf,
        variant: PathBuf,
        theirs: Box<Edits>,
    },
    /// The same, but we have not changed them. Found by `check`.
    Changed {
        photo: PathBuf,
        theirs: Box<Edits>,
        /// For `Saver::use_theirs`.
        text: Value,
    },
    Marked(PathBuf, Result<(), String>),
    Trashed(PathBuf, Result<(), String>),
}

/// Moves a photo and the files with its edits to the trash of the system. Of a variant, there are
/// only the edits.
fn trash(photo: &Path) -> Result<(), String> {
    let failed = |error: String| format!("Could not move it to the trash: {error}");
    let edits = sidecar(photo);
    if variants::number(photo).is_none() {
        move_to_trash(photo).map_err(failed)?;
    } else if edits.exists() {
        move_to_trash(&edits).map_err(failed)?;
    }
    for file in [edits, objects_file(photo)] {
        if file.exists() {
            // Harmless, and the photo is gone already.
            let _ = move_to_trash(&file);
        }
    }
    Ok(())
}

#[cfg(not(test))]
pub fn move_to_trash(file: &Path) -> Result<(), String> {
    trash::delete(file).map_err(|error| error.to_string())
}

/// Tests use a folder next to the file instead.
#[cfg(test)]
pub fn move_to_trash(file: &Path) -> Result<(), String> {
    let folder = file.with_file_name("trash");
    let target = folder.join(file.file_name().unwrap());
    fs::rename(file, target).map_err(|error| error.to_string())
}

/// The edits in a file, as they are there. `None` if it is damaged or cannot be read.
fn text_of(existing: &io::Result<Existing>) -> Option<Value> {
    match existing {
        Ok(Existing::Missing) => Some(Value::Null),
        Ok(Existing::Valid(content)) => Some(content.get("edits").cloned().unwrap_or(Value::Null)),
        Ok(Existing::Broken | Existing::Newer) | Err(_) => None,
    }
}

/// What the app knows about the files, to notice when somebody else changes them.
#[derive(Default)]
struct Known {
    /// The edits when they were last loaded or saved, by photo.
    texts: HashMap<PathBuf, Value>,
    /// Photos whose edits were changed by somebody else, with the variant that has ours, until the
    /// app knows it.
    moved: HashMap<PathBuf, PathBuf>,
}

fn lock(known: &Mutex<Known>) -> MutexGuard<'_, Known> {
    known.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Saves edits, but never over those of somebody else.
fn save_known(photo: PathBuf, edits: &Edits, known: &Mutex<Known>) -> Done {
    let mut known = lock(known);
    if let Some(variant) = known.moved.get(&photo).cloned() {
        let result = save_into(&variant, edits, &mut known.texts);
        return Done::Saved(variant, result);
    }
    let existing = read(&sidecar(&photo));
    let now = text_of(&existing);
    let is_changed = match (known.texts.get(&photo), &now) {
        (Some(known), Some(now)) => known != now,
        _ => false,
    };
    if !is_changed {
        let result = save_into(&photo, edits, &mut known.texts);
        return Done::Saved(photo, result);
    }
    let theirs = match parse(&photo, existing) {
        Ok(theirs) => Box::new(theirs),
        Err(error) => return Done::Saved(photo, Err(error)),
    };
    let original = variants::original(&photo).into_owned();
    let variant = (1..)
        .map(|number| variants::path(&original, number))
        .find(|variant| !sidecar(variant).exists());
    let Some(variant) = variant else {
        return Done::Saved(photo, Err("There are too many variants".to_owned()));
    };
    let mark = Mark {
        rejected: false,
        ..load_mark(&photo)
    };
    let result = save_into(&variant, edits, &mut known.texts);
    if let Err(error) = result.and_then(|()| save_mark(&variant, mark)) {
        return Done::Saved(photo, Err(error));
    }
    known.texts.extend(now.map(|now| (photo.clone(), now)));
    known.moved.insert(photo.clone(), variant.clone());
    Done::Conflict {
        photo,
        variant,
        theirs,
    }
}

fn save_into(
    photo: &Path,
    edits: &Edits,
    texts: &mut HashMap<PathBuf, Value>,
) -> Result<(), String> {
    let text = save(photo, edits)?;
    texts.insert(photo.to_owned(), text);
    Ok(())
}

/// Saves on a background thread, in order. Dropping it waits for the rest.
pub struct Saver {
    jobs: Option<mpsc::Sender<(PathBuf, Change)>>,
    results: mpsc::Receiver<Done>,
    sender: mpsc::Sender<Done>,
    thread: Option<JoinHandle<()>>,
    known: Arc<Mutex<Known>>,
    /// How many jobs are not done yet, or the app was not told.
    waiting: AtomicUsize,
    is_checking: Arc<AtomicBool>,
    ctx: Context,
}

impl Saver {
    pub fn new(ctx: &Context) -> Self {
        let (jobs, receiver) = mpsc::channel::<(PathBuf, Change)>();
        let (sender, results) = mpsc::channel();
        let known = Arc::<Mutex<Known>>::default();
        let (thread_ctx, thread_known, for_checks) = (ctx.clone(), known.clone(), sender.clone());
        let thread = thread::spawn(move || {
            let (ctx, known) = (thread_ctx, thread_known);
            for (photo, change) in receiver {
                let done = match change {
                    Change::Edits(edits) => save_known(photo, &edits, &known),
                    Change::Accept => {
                        lock(&known).moved.remove(&photo);
                        continue;
                    }
                    Change::Mark(mark) => {
                        let result = save_mark(&photo, mark);
                        Done::Marked(photo, result)
                    }
                    Change::Trash => {
                        let result = trash(&photo);
                        Done::Trashed(photo, result)
                    }
                };
                // Nobody listens any more while the app is closing.
                let _ = sender.send(done);
                ctx.request_repaint();
            }
        });
        Self {
            jobs: Some(jobs),
            results,
            sender: for_checks,
            thread: Some(thread),
            known,
            waiting: AtomicUsize::new(0),
            is_checking: Arc::default(),
            ctx: ctx.clone(),
        }
    }

    /// Like the function `load`, but remembers what was in the file.
    pub fn load(&self, photo: &Path) -> Result<Edits, String> {
        let mut known = lock(&self.known);
        let existing = read(&sidecar(photo));
        if let Some(text) = text_of(&existing) {
            known.texts.insert(photo.to_owned(), text);
        }
        parse(photo, existing)
    }

    /// Looks in the background whether somebody else has changed the edits of loaded photos.
    pub fn check(&self) {
        if self.is_checking.swap(true, Ordering::AcqRel) {
            return;
        }
        let (known, sender) = (self.known.clone(), self.sender.clone());
        let (is_checking, ctx) = (self.is_checking.clone(), self.ctx.clone());
        thread::spawn(move || {
            let photos: Vec<PathBuf> = lock(&known).texts.keys().cloned().collect();
            for photo in photos {
                // Held while reading, so that nothing is saved in between.
                let known = lock(&known);
                let existing = read(&sidecar(&photo));
                let Some(text) = text_of(&existing) else {
                    continue;
                };
                // A share that is not connected looks as if all edits were gone.
                let is_gone = text.is_null() && !variants::original(&photo).exists();
                if is_gone || known.texts.get(&photo).is_none_or(|known| *known == text) {
                    continue;
                }
                drop(known);
                if let Ok(theirs) = parse(&photo, existing) {
                    let theirs = Box::new(theirs);
                    // Fails only when the app is closing.
                    let _ = sender.send(Done::Changed {
                        photo,
                        theirs,
                        text,
                    });
                    ctx.request_repaint();
                }
            }
            is_checking.store(false, Ordering::Release);
        });
    }

    /// The photos in this folder are gone. Others with the same paths may follow.
    pub fn forget(&self, folder: &Path) {
        let mut known = lock(&self.known);
        known.texts.retain(|photo, _| !photo.starts_with(folder));
        known.moved.retain(|photo, _| !photo.starts_with(folder));
    }

    /// The app shows the edits of somebody else from now on.
    pub fn use_theirs(&self, photo: PathBuf, text: Value) {
        lock(&self.known).texts.insert(photo, text);
    }

    /// Whether everything is saved.
    pub fn is_idle(&self) -> bool {
        self.waiting.load(Ordering::Acquire) == 0
    }

    /// The app knows about the conflict. What was passed on before still goes to the variant.
    pub fn accept(&self, photo: PathBuf) {
        if let Some(jobs) = &self.jobs {
            let _ = jobs.send((photo, Change::Accept));
        }
    }

    pub fn save(&self, photo: PathBuf, edits: Edits) {
        self.send(photo, Change::Edits(Box::new(edits)));
    }

    pub fn save_mark(&self, photo: PathBuf, mark: Mark) {
        self.send(photo, Change::Mark(mark));
    }

    /// Everything passed on before is saved first, so that no file with edits
    /// is left behind.
    pub fn trash(&self, photo: PathBuf) {
        self.send(photo, Change::Trash);
    }

    fn send(&self, photo: PathBuf, change: Change) {
        if let Some(jobs) = &self.jobs {
            self.waiting.fetch_add(1, Ordering::AcqRel);
            // Cannot fail: the thread runs until `jobs` is dropped.
            let _ = jobs.send((photo, change));
        }
    }

    pub fn result(&self) -> Option<Done> {
        let done = self.results.try_recv().ok()?;
        if !matches!(done, Done::Changed { .. }) {
            self.waiting.fetch_sub(1, Ordering::AcqRel);
        }
        Some(done)
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{BLACK_WHITE, FILTER};

    /// Runs a test with the path of a photo in an empty temporary folder.
    fn with_photo(name: &str, test: impl FnOnce(&Path)) {
        let id = std::process::id();
        let folder = std::env::temp_dir().join(format!("raw-power-sidecar-{name}-{id}"));
        fs::create_dir_all(&folder).unwrap();
        test(&folder.join("a.ARW"));
        fs::remove_dir_all(&folder).unwrap();
    }

    fn values(exposure: f64, contrast: f64) -> Edits {
        let mut values = unedited(Path::new("a.ARW"));
        values[0] = exposure;
        values[2] = contrast;
        Edits {
            values,
            ..Default::default()
        }
    }

    #[test]
    fn saves_only_edits_and_removes_the_file_without_any() {
        with_photo("save", |photo| {
            save(photo, &values(0.4, -25.0)).unwrap();
            let text = fs::read_to_string(sidecar(photo)).unwrap();
            let expected = json!({"version": 1, "edits": {"exposure": 0.4, "contrast": -25.0}});
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), expected);
            assert_eq!(load(photo).unwrap(), values(0.4, -25.0));
            save(photo, &Edits::new(photo)).unwrap();
            assert_eq!(fs::read_dir(photo.parent().unwrap()).unwrap().count(), 0);
            assert_eq!(load(photo).unwrap(), Edits::new(photo));
        });
    }

    #[test]
    fn nothing_is_lost_if_somebody_else_changes_the_edits() {
        with_photo("conflict", |photo| {
            let saver = Saver::new(&Context::default());
            let next = |saver: &Saver| loop {
                if let Some(done) = saver.result() {
                    return done;
                }
                thread::yield_now();
            };
            // Without having loaded it, nothing is known.
            assert_eq!(saver.load(photo).unwrap(), Edits::new(photo));
            saver.save(photo.to_owned(), values(0.1, 0.0));
            assert!(matches!(next(&saver), Done::Saved(path, Ok(())) if path == photo));
            // A rating is no reason for a conflict.
            save_mark(
                photo,
                Mark {
                    stars: 2,
                    rejected: true,
                },
            )
            .unwrap();
            saver.save(photo.to_owned(), values(0.2, 0.0));
            assert!(matches!(next(&saver), Done::Saved(path, Ok(())) if path == photo));

            save(photo, &values(3.0, 0.0)).unwrap();
            saver.save(photo.to_owned(), values(0.3, 0.0));
            // Sent before the app knows about it.
            saver.save(photo.to_owned(), values(0.4, 0.0));
            let first = variants::path(photo, 1);
            let Done::Conflict {
                variant, theirs, ..
            } = next(&saver)
            else {
                panic!("no conflict");
            };
            assert_eq!((&variant, *theirs), (&first, values(3.0, 0.0)));
            assert!(matches!(next(&saver), Done::Saved(path, Ok(())) if path == first));
            assert!(saver.is_idle());
            assert_eq!(load(&first).unwrap(), values(0.4, 0.0));
            assert_eq!(
                load_mark(&first),
                Mark {
                    stars: 2,
                    rejected: false
                }
            );
            saver.accept(photo.to_owned());
            saver.save(photo.to_owned(), values(3.5, 0.0));
            assert!(matches!(next(&saver), Done::Saved(path, Ok(())) if path == photo));
            assert_eq!(load(photo).unwrap(), values(3.5, 0.0));
        });
    }

    #[test]
    fn switches_and_choices_are_always_valid() {
        with_photo("choices", |photo| {
            for (saved, expected) in [("3", 3.0), ("2.6", 3.0), ("-4", 0.0), ("99", 5.0)] {
                let text = format!(
                    r#"{{"version": 1, "edits": {{"black_white": 1, "black_white_filter": {saved}}}}}"#
                );
                fs::write(sidecar(photo), text).unwrap();
                let values = load(photo).unwrap().values;
                assert_eq!(values[BLACK_WHITE], 1.0);
                assert_eq!(values[FILTER], expected, "{saved}");
            }
        });
    }

    #[test]
    fn rating_and_edits_do_not_overwrite_each_other() {
        with_photo("mark", |photo| {
            let mark = Mark {
                stars: 3,
                rejected: true,
            };
            save_mark(photo, mark).unwrap();
            let text = fs::read_to_string(sidecar(photo)).unwrap();
            let expected = json!({"version": 1, "rating": 3, "rejected": true});
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), expected);
            save(photo, &values(1.0, 0.0)).unwrap();
            assert_eq!(load_mark(photo), mark);
            save_mark(photo, Mark::default()).unwrap();
            assert_eq!(load(photo).unwrap(), values(1.0, 0.0));
            assert_eq!(load_mark(photo), Mark::default());
            save_mark(photo, mark).unwrap();
            save(photo, &Edits::new(photo)).unwrap();
            assert_eq!(load_mark(photo), mark);
            save_mark(photo, Mark::default()).unwrap();
            assert!(!sidecar(photo).exists());

            fs::write(
                sidecar(photo),
                r#"{"version": 1, "rating": 99, "rejected": 1}"#,
            )
            .unwrap();
            assert_eq!(load_mark(photo).stars, MAX_STARS);
            assert!(!load_mark(photo).rejected);
        });
    }

    #[test]
    fn crop_is_saved_and_nonsense_ignored() {
        with_photo("crop", |photo| {
            let crop = Crop {
                rect: Rect::from_min_max(pos2(0.1, 0.2), pos2(0.75, 0.9)),
                angle: -2.35,
                aspect: Some(4),
                perspective: Perspective::NONE,
            };
            let edits = Edits {
                crop: Some(crop),
                ..Default::default()
            };
            save(photo, &edits).unwrap();
            assert_eq!(load(photo).unwrap(), edits);
            for bad in [
                r#"[1]"#,
                r#"{"left": 0.5, "top": 0, "right": 0.5, "bottom": 1}"#,
                r#"{"left": 0, "top": 0, "right": 1e99, "bottom": 1}"#,
            ] {
                let text = format!(r#"{{"version": 1, "edits": {{"crop": {bad}}}}}"#);
                fs::write(sidecar(photo), text).unwrap();
                assert_eq!(load(photo).unwrap(), Edits::new(photo));
            }
        });
    }

    #[test]
    fn perspective_is_saved_and_nonsense_ignored() {
        with_photo("perspective", |photo| {
            let mut perspective = Perspective {
                vertical: 12.345,
                horizontal: -3.5,
                amount: 80.0,
                aspect: 7.0,
                focal: 0.66667,
                ..Perspective::NONE
            };
            perspective.set_guides([Guide {
                ends: [[0.1, 0.25], [0.123_456, 0.9]],
                upright: true,
            }]);
            let crop = Crop {
                perspective,
                ..Crop::WHOLE
            };
            let edits = Edits {
                crop: Some(crop),
                ..Default::default()
            };
            save(photo, &edits).unwrap();
            assert_eq!(load(photo).unwrap(), edits);
            let frame = r#""left": 0, "top": 0, "right": 1, "bottom": 1"#;
            for (bad, vertical) in [
                ("7", 0.0),
                (r#"{"vertical": 10}"#, 0.0),
                (r#"{"focal_length": 1, "vertical": 1e99}"#, MAX_TILT),
                (
                    r#"{"focal_length": 1, "guides": [1, {"from": [0, 0], "to": [0]}]}"#,
                    0.0,
                ),
            ] {
                let crop = format!(r#"{{{frame}, "perspective": {bad}}}"#);
                let text = format!(r#"{{"version": 1, "edits": {{"crop": {crop}}}}}"#);
                fs::write(sidecar(photo), text).unwrap();
                let perspective = load(photo).unwrap().crop.unwrap().perspective;
                assert_eq!(perspective.vertical, vertical);
                assert_eq!(perspective.guides().count(), 0);
            }
        });
    }

    #[test]
    fn curves_are_saved_and_nonsense_ignored() {
        with_photo("curve", |photo| {
            let mut edits = Edits::new(photo);
            let points = [[0.0, 0.0], [30.5, 20.1], [100.0, 90.0]];
            edits.values.curves[0] = Curve::from_points(&points).unwrap();
            edits.values.curves[3] = Curve::from_points(&points[1..]).unwrap();
            save(photo, &edits).unwrap();
            let text = fs::read_to_string(sidecar(photo)).unwrap();
            let expected = json!({"curve": points, "blue_curve": points[1..]});
            let saved = serde_json::from_str::<Value>(&text).unwrap();
            assert_eq!(saved["edits"], expected);
            assert_eq!(load(photo).unwrap(), edits);
            for bad in ["7", "[]", "[[0, 0], [1]]", r#"[[0, 0], ["1", 1]]"#] {
                let text = format!(r#"{{"version": 1, "edits": {{"curve": {bad}}}}}"#);
                fs::write(sidecar(photo), text).unwrap();
                assert_eq!(load(photo).unwrap(), Edits::new(photo));
            }
        });
    }

    #[test]
    fn color_edits_are_saved_and_nonsense_ignored() {
        with_photo("color-edits", |photo| {
            let mut edits = Edits::new(photo);
            let edit = ColorEdit {
                hue_shift: -12.0,
                inverted: true,
                enabled: false,
                even_hue: 60.0,
                even_lightness: 5.0,
                ..ColorEdit::around([0.6, 0.25, 0.08])
            };
            edits.values.color_edits.add(edit);
            edits.values.color_edits.add(ColorEdit::WHOLE);
            save(photo, &edits).unwrap();
            assert_eq!(load(photo).unwrap(), edits);

            let text = r#"{"version": 1, "edits": {"color_edits": [
                7, {"hue": 20}, {"hue": 380, "saturation": 60, "low": 90, "lightness": -999}]}}"#;
            fs::write(sidecar(photo), text).unwrap();
            let loaded = load(photo).unwrap().values.color_edits;
            let expected = ColorEdit {
                hue: 20.0,
                saturation: 60.0,
                low: 60.0,
                lightness: -100.0,
                ..ColorEdit::WHOLE
            };
            assert_eq!(loaded.get(), [expected]);
            for bad in ["7", "{}", "[[]]"] {
                let text = format!(r#"{{"version": 1, "edits": {{"color_edits": {bad}}}}}"#);
                fs::write(sidecar(photo), text).unwrap();
                assert_eq!(load(photo).unwrap(), Edits::new(photo));
            }
            save(photo, &Edits::new(photo)).unwrap();
            assert!(!sidecar(photo).exists());
        });
    }

    #[test]
    fn color_masks_are_saved() {
        with_photo("color-masks", |photo| {
            let mut edits = Edits::default();
            let stroke = Stroke::parse("50000 50000", 0.1, 20.0, 80.0, true);
            let shape = Shape::Color {
                colors: vec![
                    ColorEdit::around([0.6, 0.25, 0.08]).only_range(),
                    ColorEdit::around([0.1, 0.2, 0.6]).only_range(),
                ],
                strokes: stroke.into_iter().collect(),
            };
            edits.layers.add(shape.clone()).unwrap();
            save(photo, &edits).unwrap();
            let loaded = load(photo).unwrap().layers;
            assert_eq!(loaded.get()[0].mask.shape, shape);

            // Only the ranges matter, and not more than there is space for.
            let color = r#"{"hue": 400, "saturation": 50, "inverted": true, "lightness": 9}"#;
            let many = vec![color; 20].join(", ");
            let text = format!(
                r#"{{"version": 1, "edits": {{"layers": [{{"mask": {{"shapes": [
                {{"type": "color", "colors": [7, {many}]}}]}}}}]}}}}"#
            );
            fs::write(sidecar(photo), text).unwrap();
            let loaded = load(photo).unwrap().layers;
            let Shape::Color { colors, strokes } = &loaded.get()[0].mask.shape else {
                panic!("{loaded:?}");
            };
            let expected = ColorEdit {
                hue: 40.0,
                ..ColorEdit::WHOLE
            };
            assert_eq!(colors[..], [expected; 8]);
            assert!(strokes.is_empty());
        });
    }

    #[test]
    fn layers_are_saved_and_nonsense_ignored() {
        with_photo("layers", |photo| {
            let mut edits = values(0.5, 0.0);
            let linear = Shape::Linear {
                from: [0.5, -0.2],
                to: [0.25, 0.75],
            };
            let radial = Shape::Radial {
                center: [0.3, 0.6],
                radii: [0.2, 0.1],
                angle: 30.0,
                feather: 40.0,
            };
            edits.layers.add(linear).unwrap();
            let strokes = [
                Stroke::parse("50000 25000 1000 -500", 0.05, 50.0, 80.0, false),
                Stroke::parse("-100 0", 0.2, 0.0, 100.0, true),
                Found::new(&[0, 0, 9, 0, 255, 0], [3, 2])
                    .map(|found| Stroke::from_found(Arc::new(found), true)),
                Found::new(&[255, 0, 0, 0, 0, 0], [3, 2]).map(|found| {
                    Stroke::from_part(Arc::new(found), false, Some(brush::Part::Body), true)
                }),
            ];
            let brush = Shape::Brush(strokes.into_iter().flatten().collect());
            edits.layers.add(brush).unwrap();
            let id = edits.layers.add(radial).unwrap();
            edits.layers.change(id, |layer| {
                layer.name = "House".to_owned();
                layer.visible = false;
                layer.opacity = 70.0;
                layer.mask.inverted = true;
                layer.values[0] = 1.5;
                let points = [[0.0, 0.0], [40.0, 50.0], [100.0, 100.0]];
                layer.values.curves[1] = Curve::from_points(&points).unwrap();
                layer.values.color_edits.add(ColorEdit::WHOLE);
            });
            save(photo, &edits).unwrap();
            assert_eq!(load(photo).unwrap(), edits);
            // The ones of the background stay where older versions look for them.
            let text = fs::read_to_string(sidecar(photo)).unwrap();
            let saved = serde_json::from_str::<Value>(&text).unwrap();
            assert_eq!(saved["edits"]["exposure"], json!(0.5));

            let text = r#"{"version": 1, "edits": {"layers": [7, {"name": "x"},
                {"mask": {"shapes": []}}, {"mask": {"shapes": [{"type": "star"}]}},
                {"mask": {"shapes": [{"type": "linear", "from": [0, 0]}]}},
                {"opacity": 900, "edits": {"exposure": 99}, "mask": {"shapes": [
                    {"type": "radial", "center": [0, 99], "radii": [0, 1]}]}}]}}"#;
            fs::write(sidecar(photo), text).unwrap();
            let loaded = load(photo).unwrap().layers;
            let [layer] = loaded.get() else {
                panic!("{loaded:?}")
            };
            assert_eq!((layer.opacity, layer.values[0]), (100.0, 5.0));
            let expected = Shape::Radial {
                center: [0.0, 10.0],
                radii: [0.005, 1.0],
                angle: 0.0,
                feather: 0.0,
            };
            assert_eq!(layer.mask.shape, expected);
            // Only the broken strokes are lost.
            let text = r#"{"version": 1, "edits": {"layers": [{"mask": {"shapes": [
                {"type": "brush", "strokes": [7, {}, {"found": 1},
                    {"found": {"png": "x", "from": [0, 0], "size": [9, 9]}},
                    {"points": "1 2 3", "radius": 0.1},
                    {"points": "1 2"}, {"points": "10 20", "radius": 99}]}]}}]}}"#;
            fs::write(sidecar(photo), text).unwrap();
            let loaded = load(photo).unwrap().layers;
            let Shape::Brush(strokes) = &loaded.get()[0].mask.shape else {
                panic!("{loaded:?}")
            };
            let expected = Stroke::parse("10 20", 0.3, 0.0, 100.0, false).unwrap();
            assert_eq!(strokes.iter().collect::<Vec<_>>(), [&expected]);
            save(photo, &Edits::new(photo)).unwrap();
            assert!(!sidecar(photo).exists());
        });
    }

    #[test]
    fn spots_are_saved_and_nonsense_ignored() {
        with_photo("spots", |photo| {
            let spot = Spot {
                points: vec![[12_345, 67_890], [12_400, 67_000]],
                source: [-300, 25],
                radius: 0.0123,
                softness: 20.0,
                strength: 55.0,
                method: Method::Copy,
                found: None,
                fill: None,
            };
            let mut edits = Edits::new(photo);
            edits.retouch.push(spot.clone());
            edits.retouch.push(Spot {
                found: Some(Finding::Blemish),
                ..spot.clone()
            });
            edits.retouch.push(Spot {
                points: vec![[5, 6]],
                method: Method::Heal,
                found: Some(Finding::Dust),
                ..spot
            });
            save(photo, &edits).unwrap();
            assert_eq!(load(photo).unwrap(), edits);
            let text = r#"{"version": 1, "edits": {"retouch": [7, {}, {"points": "1 2"},
                {"points": "1 2 3", "source": "1 1", "radius": 0.01},
                {"points": "", "source": "1 1", "radius": 0.01},
                {"points": "1 2", "source": "1 1 1 1", "radius": 0.01},
                {"points": "1 2 2147483647 0 2147483647 0", "source": "9 9", "radius": 99}]}}"#;
            fs::write(sidecar(photo), text).unwrap();
            let loaded = load(photo).unwrap().retouch;
            assert_eq!(loaded.len(), 1);
            assert_eq!(loaded.get()[0].points, [[1, 2], [200_000, 2], [200_000, 2]]);
            assert_eq!(loaded.get()[0].radius, crate::heal::RADII[1]);
            save(photo, &Edits::new(photo)).unwrap();
            assert!(!sidecar(photo).exists());
        });
    }

    #[test]
    fn removed_objects_are_saved_in_a_file_of_their_own() {
        with_photo("objects", |photo| {
            let (_, fill) = crate::fill::tests::example();
            let mut edits = values(1.0, 0.0);
            edits.retouch.push(Spot::from_fill(Arc::new(fill)));
            save(photo, &edits).unwrap();
            let file = objects_file(photo);
            let is_lost = |edits: &Edits| edits.retouch.get()[0].fill.as_ref().unwrap().is_lost();
            let loaded = load(photo).unwrap();
            assert!(loaded == edits && !is_lost(&loaded));
            assert!(fs::metadata(sidecar(photo)).unwrap().len() < 1000);

            // An agent removes it, which can be taken back.
            save_from_agent(photo, &values(2.0, 0.0)).unwrap();
            assert!(file.exists() && load(photo).unwrap().retouch.is_empty());
            assert!(restore(photo).unwrap());
            assert!(!is_lost(&load(photo).unwrap()));

            // Without the file, saving other edits does not forget it.
            let other = file.with_extension("moved");
            fs::rename(&file, &other).unwrap();
            let mut lost = load(photo).unwrap();
            assert!(is_lost(&lost));
            lost.values = values(3.0, 0.0).values;
            save(photo, &lost).unwrap();
            assert!(!file.exists());
            fs::rename(&other, &file).unwrap();
            assert!(!is_lost(&load(photo).unwrap()));

            // Not needed any more.
            save(photo, &values(1.0, 0.0)).unwrap();
            assert!(!file.exists() && sidecar(photo).exists());
        });
    }

    #[test]
    fn unknown_entries_survive_and_bad_values_are_limited() {
        with_photo("unknown", |photo| {
            let text = r#"{"version": 1, "note": "x",
                "edits": {"exposure": 99, "contrast": "?", "mask": [1, 2]}}"#;
            fs::write(sidecar(photo), text).unwrap();
            assert_eq!(load(photo).unwrap(), values(5.0, 0.0));
            save(photo, &Edits::new(photo)).unwrap();
            let text = fs::read_to_string(sidecar(photo)).unwrap();
            let expected = json!({"version": 1, "note": "x", "edits": {"mask": [1, 2]}});
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), expected);
        });
    }

    #[test]
    fn newer_files_are_kept_and_damaged_ones_backed_up() {
        with_photo("newer", |photo| {
            let file = sidecar(photo);
            let newer = r#"{"version": 2, "edits": {}}"#;
            fs::write(&file, newer).unwrap();
            assert!(load(photo).is_err());
            assert!(save(photo, &values(1.0, 0.0)).is_err());
            assert_eq!(fs::read_to_string(&file).unwrap(), newer);

            fs::write(&file, "{ half").unwrap();
            assert!(load(photo).is_err());
            save(photo, &values(1.0, 0.0)).unwrap();
            assert_eq!(load(photo).unwrap(), values(1.0, 0.0));
            let backup = photo.with_file_name("a.ARW.rawpower.json.damaged");
            assert_eq!(fs::read_to_string(backup).unwrap(), "{ half");
        });
    }
}
