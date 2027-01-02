//! Drives the real UI with simulated mouse and keyboard input.

use std::{
    f32::consts::TAU,
    fs,
    io::Write,
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

use eframe::egui::{
    CursorIcon, Event, Id, Key, Modifiers, MouseWheelUnit, PointerButton, Pos2, Rect, Vec2,
    ViewportId, accesskit::Role, containers::panel::PanelState, pos2, vec2,
};
use egui_kittest::{
    Harness,
    kittest::{NodeT, Queryable},
};
use rawler::Orientation;
use rayon::prelude::*;

use crate::{
    App,
    auto::STYLES,
    brush::{Brush, Strokes},
    color_editor::{ColorEdit, MAX_EDITS},
    crop::Crop,
    curve::{Curve, End},
    denoise::{self, Image},
    encode::Format,
    export::{Existing, Metadata, Options, Sharpening},
    export_dialog::ExportDialog,
    gpu::{GpuPhoto, Output, Renderer},
    groups::Grouping,
    heal::{Method, Spot, Spots, to_units},
    histogram::Histogram,
    immich,
    import_dialog::ImportDialog,
    info::Info,
    layers::{BACKGROUND, LayerId, Shape, Stack},
    lens::{IDENTITY, KNOTS, Lens, Source, knots},
    library::NO_FOLDER,
    lut::{self, LutName},
    merged::{self, Ghosts, Recipe},
    picker::{Area, Picking},
    places::Places,
    profile::DEFAULT_CURVE,
    raw::{self, Photo},
    settings::{HELP, SettingsDialog},
    sidecar,
    theme::{self, Accent, Look, Theme},
    tools::{
        BLACK_WHITE, BRIGHTNESSES, CLARITY, DARK_CIRCLES, DEFRINGE, DEHAZE, DENOISE,
        DENOISE_CLASSIC, DISTORTION_OFF, FILTER, GLOW, GRADING, GRAIN, GRAIN_SIZE, Kind,
        LUT_STRENGTH, MANUAL_BLUE, MANUAL_DISTORTION, MANUAL_RED, MIXER, RAIL_WIDTH,
        RAW_SHARPENING, REDNESS, SETTINGS, SHARPENING, SMOOTH_SIZE, SMOOTHNESS, TEXTURE,
        TONE_DETAIL, TONE_MAPPING, Tab, ToolsPanel, UNEDITED, Values, WIDTH, WRINKLES,
    },
    variants,
    workspace::{LIBRARY, MIN_WINDOW, TOOLS},
};

const SIZE: Vec2 = vec2(1280.0, 800.0);

fn app(exposure: f64) -> Harness<'static, App> {
    let mut harness = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .build_eframe(|cc| {
            theme::apply(&cc.egui_ctx, Look::default());
            App::new(&cc.egui_ctx, None, None)
        });
    harness.state_mut().values[0] = exposure;
    harness.run();
    harness
}

/// For exporting the whole photo.
fn uncropped(at: Vec2) -> [f32; 3] {
    [at.x, at.y, 1.0]
}

/// Track of the slider with this name.
fn track(h: &Harness<'_, App>, name: &str) -> Rect {
    h.get_by_role_and_label(Role::Slider, name).rect()
}

fn center(h: &Harness<'_, App>, name: &str) -> Pos2 {
    track(h, name).center()
}

/// A quarter of the range above the centre.
fn right(h: &Harness<'_, App>, name: &str) -> Pos2 {
    let track = track(h, name);
    track.center() + vec2((track.width() - 16.0) / 4.0, 0.0)
}

/// The number field, reset icon and label are in the 24 px row above the track.
fn field(h: &Harness<'_, App>, name: &str) -> Pos2 {
    track(h, name).right_top() + vec2(-32.0, -12.0)
}

fn reset(h: &Harness<'_, App>, name: &str) -> Pos2 {
    track(h, name).right_top() + vec2(-80.0, -12.0)
}

fn label(h: &Harness<'_, App>, name: &str) -> Pos2 {
    track(h, name).left_top() + vec2(18.0, -12.0)
}

fn button(h: &mut Harness<'_, App>, pos: Pos2, pressed: bool, modifiers: Modifiers) {
    h.event(Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers,
    });
    h.step();
}

fn click(h: &mut Harness<'_, App>, pos: Pos2) {
    h.hover_at(pos);
    h.step();
    button(h, pos, true, Modifiers::NONE);
    button(h, pos, false, Modifiers::NONE);
}

fn drag(h: &mut Harness<'_, App>, from: Pos2, to: Pos2, modifiers: Modifiers) {
    h.input_mut().modifiers = modifiers;
    h.hover_at(from);
    h.step();
    button(h, from, true, modifiers);
    h.hover_at(to);
    h.step();
    h.step();
    button(h, to, false, modifiers);
    h.input_mut().modifiers = Modifiers::NONE;
    // Not `run`, which waits forever for a loading spinner.
    h.run_steps(20);
}

fn type_value(h: &mut Harness<'_, App>, text: &str, end: Key) {
    let field = field(h, "Exposure");
    click(h, field);
    h.run();
    h.event(Event::Text(text.to_owned()));
    h.step();
    h.key_press(end);
    h.run();
}

#[test]
fn drag_moves_value_and_clamps() {
    let mut h = app(0.0);
    let (center, right) = (center(&h, "Exposure"), right(&h, "Exposure"));
    drag(&mut h, center, right, Modifiers::NONE);
    assert!((h.state().values[0] - 2.5).abs() < 0.05);
    drag(&mut h, right, pos2(SIZE.x - 1.0, right.y), Modifiers::NONE);
    assert_eq!(h.state().values[0], 5.0);
}

#[test]
fn shift_drag_is_ten_times_finer() {
    let mut h = app(0.0);
    let (center, right) = (center(&h, "Exposure"), right(&h, "Exposure"));
    drag(&mut h, center, right, Modifiers::SHIFT);
    assert!((h.state().values[0] - 0.25).abs() < 0.02);
}

#[test]
fn clicking_track_jumps_and_double_click_resets() {
    let mut h = app(0.0);
    let right = right(&h, "Exposure");
    click(&mut h, right);
    assert!(h.state().values[0] > 2.0);
    click(&mut h, right);
    assert_eq!(h.state().values[0], 0.0);
}

#[test]
fn double_clicking_label_and_reset_icon_reset() {
    let mut h = app(2.0);
    let label = label(&h, "Exposure");
    click(&mut h, label);
    assert_eq!(h.state().values[0], 2.0);
    click(&mut h, label);
    assert_eq!(h.state().values[0], 0.0);

    let mut h = app(2.0);
    let reset = reset(&h, "Exposure");
    click(&mut h, reset);
    assert_eq!(h.state().values[0], 0.0);
}

#[test]
fn typing_replaces_value() {
    let mut h = app(1.0);
    type_value(&mut h, "-1.25", Key::Enter);
    assert_eq!(h.state().values[0], -1.25);
    type_value(&mut h, "2,5", Key::Tab);
    assert_eq!(h.state().values[0], 2.5);
    type_value(&mut h, "99", Key::Enter);
    assert_eq!(h.state().values[0], 5.0);
}

#[test]
fn escape_and_invalid_input_keep_value() {
    let mut h = app(1.0);
    type_value(&mut h, "3", Key::Escape);
    assert_eq!(h.state().values[0], 1.0);
    type_value(&mut h, "abc", Key::Enter);
    assert_eq!(h.state().values[0], 1.0);
}

#[test]
fn arrow_keys_nudge_track_and_field() {
    let mut h = app(0.0);
    let (center_point, field) = (center(&h, "Exposure"), field(&h, "Exposure"));
    click(&mut h, center_point);
    h.key_press(Key::ArrowRight);
    h.run();
    assert_eq!(h.state().values[0], 0.1);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowLeft);
    h.run();
    assert_eq!(h.state().values[0], 0.09);

    click(&mut h, field);
    h.key_press(Key::ArrowUp);
    h.run();
    assert_eq!(h.state().values[0], 0.19);

    // On whole-number sliders the fine step is 1.
    let contrast = center(&h, "Contrast");
    click(&mut h, contrast);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowRight);
    h.run();
    assert_eq!(h.state().values[2], 1.0);
}

/// What RAW photos start with.
fn raw_start() -> Values {
    let mut values = UNEDITED;
    values[SHARPENING] = RAW_SHARPENING;
    values
}

#[test]
fn only_raw_photos_start_sharpened() {
    let folder = Folder::new("start");
    let (raw, jpeg) = (folder.0.join("a.ARW"), folder.0.join("b.jpg"));
    fs::write(&raw, fake_raw([0; 3], 1)).unwrap();
    image::RgbImage::new(60, 40).save(&jpeg).unwrap();
    let load = |photo: &Path| crate::sidecar::load(photo).unwrap().values;
    assert_eq!((load(&raw), load(&jpeg)), (raw_start(), UNEDITED));

    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    assert_eq!(h.state().values, raw_start());
    h.get_by_label("Detail").click();
    h.run_steps(5);
    // That is no edit, but turning it off is one.
    assert!(h.query_by_label("Reset all of Sharpening").is_none());
    h.state_mut().values[SHARPENING] = 0.0;
    h.run_steps(5);
    h.get_by_label("b.jpg").click();
    h.run_steps(5);
    assert_eq!(h.state().values, UNEDITED);
    wait_until(&mut h, |_| load(&raw) == UNEDITED);
    h.get_by_label("a.ARW").click();
    h.run_steps(5);
    assert_eq!(h.state().values, UNEDITED);
    h.get_by_label("Reset all of Sharpening").click();
    h.run_steps(5);
    assert_eq!(h.state().values, raw_start());
}

#[test]
fn each_slider_changes_only_its_own_value() {
    for (i, setting) in SETTINGS.iter().enumerate() {
        // The app sets the size of the face.
        if setting.kind != Kind::Slider || i == SMOOTH_SIZE {
            continue;
        }
        let name = setting.name;
        let mut h = app(0.0);
        // High enough to reach all sliders without scrolling.
        h.set_size(vec2(SIZE.x, 1700.0));
        h.run();
        let tab = match i {
            TEXTURE | SMOOTHNESS | WRINKLES | REDNESS | DEFRINGE | DARK_CIRCLES => "Detail",
            MANUAL_DISTORTION.. => "Shape",
            TONE_MAPPING.. => "Light",
            11 | 67.. => "Effects",
            5..=8 | MIXER..SHARPENING | BRIGHTNESSES.. => "Color",
            15 | SHARPENING..=DEHAZE => "Detail",
            _ => "Light",
        };
        h.get_by_label(tab).click();
        h.run();
        if [SMOOTHNESS, WRINKLES, REDNESS, DARK_CIRCLES].contains(&i) {
            // Without a layer for skin, they are only shown if they are used.
            h.state_mut().values[i] = 1.0;
            expand(&mut h, &["Skin smoothing"]);
        }
        if i == DEFRINGE {
            expand(&mut h, &["Defringe"]);
        }
        if i == LUT_STRENGTH {
            h.state_mut().values.lut = LutName::new("Film");
            h.run();
        }
        if (TONE_MAPPING..=TONE_DETAIL).contains(&i) {
            h.get_by_label("Tone mapping").click();
            h.run();
        }
        if i >= MANUAL_DISTORTION {
            h.get_by_label("Manual").click();
            h.run();
        }
        if (MIXER..SHARPENING).contains(&i) {
            h.get_by_label("Color mixer").click();
            h.run();
            h.get_by_label(name.split(' ').next().unwrap()).click();
            h.run();
        }
        if (GRADING..67).contains(&i) {
            h.get_by_label("Color grading").click();
            h.run();
        } else if (BRIGHTNESSES..GRADING).contains(&i) {
            h.get_by_label("Black & white").click();
            h.run();
            h.get_by_label("Convert to black and white").click();
            h.run();
        }
        // Several tools of a tab have sliders with these names.
        let search = match i {
            DENOISE => "noisy",
            SHARPENING => "blurry",
            11 | 67 => "vignette",
            GRAIN..=GRAIN_SIZE => "analog",
            LUT_STRENGTH => "cube",
            GLOW => "bloom",
            _ => "",
        };
        h.state_mut().tools.search = search.to_owned();
        h.run();
        let (center, right) = (center(&h, name), right(&h, name));
        drag(&mut h, center, right, Modifiers::NONE);
        h.state_mut().values[BLACK_WHITE] = 0.0;
        for (j, value) in h.state().values.settings.into_iter().enumerate() {
            assert_eq!(value > 0.0, i == j, "{name}: {:?}", h.state().values);
        }
    }
}

#[test]
fn skin_smoothing_asks_for_a_layer_with_skin() {
    use crate::{
        brush::{Found, Part, Stroke},
        smart::Smart,
    };
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 1700.0));
    h.get_by_label("Detail").click();
    h.run();
    expand(&mut h, &["Skin smoothing"]);
    let has_slider = |h: &Harness<'_, App>| {
        h.query_by_role_and_label(Role::Slider, "Smoothness")
            .is_some()
    };
    assert!(!has_slider(&h));
    assert!(h.query_by_label("Find skin").is_some());

    let found = std::sync::Arc::new(Found::new(&[255; 60 * 40], [60, 40]).unwrap());
    let stroke = Stroke::from_part(found, false, Some(Part::Face), false);
    h.state_mut()
        .add_smart_layer(Smart::Skin, [stroke].into_iter().collect());
    h.state_mut()
        .change_selected(|values| values[SMOOTH_SIZE] = 20.0);
    let skin = h.state().selected;
    h.run();
    assert!(has_slider(&h) && h.query_by_label("Find more skin").is_none());
    // The size of the face is no edit, and stays.
    assert!(h.query_by_label("Reset all of Skin smoothing").is_none());
    h.state_mut()
        .change_selected(|values| values[REDNESS] = 50.0);
    h.run();
    h.get_by_label("Reset all of Skin smoothing").click();
    h.run();
    let values = *h.state().selected_values();
    assert_eq!((values[REDNESS], values[SMOOTH_SIZE]), (0.0, 20.0));

    h.state_mut().selected = BACKGROUND;
    h.run();
    assert!(!has_slider(&h));
    h.get_by_label("Edit “Skin”").click();
    h.run();
    assert_eq!(h.state().selected, skin);
    assert!(has_slider(&h));

    // Only a layer for dark circles can brighten them.
    let brightens = |h: &Harness<'_, App>| {
        h.query_by_role_and_label(Role::Slider, "Brighten dark circles")
            .is_some()
    };
    assert!(!brightens(&h) && h.query_by_label("Find dark circles").is_some());
    let found = std::sync::Arc::new(Found::new(&[255; 60 * 40], [60, 40]).unwrap());
    h.state_mut().add_eyes(vec![crate::smart::EyeLayer {
        name: "Dark circles",
        found,
        part: Some(Part::BelowEyes),
        values: UNEDITED,
        opacity: 100.0,
    }]);
    h.run();
    assert!(brightens(&h) && has_slider(&h));
    assert!(h.query_by_label_contains("not made for skin").is_none());
    h.state_mut().selected = skin;
    h.run();
    assert!(!brightens(&h) && h.query_by_label("Find dark circles").is_none());
    h.get_by_label("Edit “Dark circles”").click();
    h.run();
    assert!(brightens(&h));
}

#[test]
fn tabs_and_search_filter_the_tools() {
    let mut h = app(0.0);
    assert!(
        h.query_by_role_and_label(Role::Slider, "Vibrance")
            .is_none()
    );
    h.get_by_label("Color").click();
    h.run();
    assert_eq!(h.state().tools.tab, Tab::Color);
    assert!(
        h.query_by_role_and_label(Role::Slider, "Vibrance")
            .is_some()
    );
    assert!(
        h.query_by_role_and_label(Role::Slider, "Exposure")
            .is_none()
    );

    // The search covers all tabs, and also finds related words.
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run();
    for letter in ["b", "r", "i", "g", "h", "t"] {
        h.event(Event::Text(letter.to_owned()));
        h.step();
    }
    h.run();
    assert_eq!(h.state().tools.search, "bright");
    for name in ["Exposure", "Brightness", "Highlights"] {
        assert!(h.query_by_role_and_label(Role::Slider, name).is_some());
    }
    assert!(
        h.query_by_role_and_label(Role::Slider, "Vibrance")
            .is_none()
    );
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(h.state().tools.search, "");
    assert!(
        h.query_by_role_and_label(Role::Slider, "Vibrance")
            .is_some()
    );
}

fn has_slider(h: &Harness<'_, App>, name: &str) -> bool {
    h.query_by_role_and_label(Role::Slider, name).is_some()
}

fn open_tab(h: &mut Harness<'_, App>, name: &str) {
    h.get_by_label(name).click();
    h.run();
}

/// Expands tools that are collapsed by default.
fn expand(h: &mut Harness<'_, App>, tools: &[&str]) {
    for tool in tools {
        h.get_by_label(tool).click();
        h.run_steps(5);
    }
}

#[test]
fn search_understands_problems_and_opens_collapsed_tools() {
    let mut h = app(0.0);
    for (search, found, hidden) in [
        ("too dark", "Shadows", "Contrast"),
        ("yellow", "Temperature", "Tint"),
        // Only the sliders of this color.
        ("yellow", "Yellow hue", "Green hue"),
        ("skin", "Orange lightness", "Red lightness"),
        ("noisy", "Amount", "Exposure"),
        ("blurry", "Amount", "Clarity"),
        // Collapsed by default.
        ("corners", "Softness", "Exposure"),
        // Its sliders only appear when it is turned on.
        ("black and white", "Red", "Saturation"),
    ] {
        let is_on = search == "black and white";
        h.state_mut().values[BLACK_WHITE] = f64::from(u8::from(is_on));
        h.state_mut().tools.search = search.to_owned();
        h.run();
        assert!(has_slider(&h, found), "{search}");
        assert!(!has_slider(&h, hidden), "{search}");
    }
    h.state_mut().tools.search = "leaning".to_owned();
    h.run();
    assert!(h.query_by_label("Correct perspective…").is_some());
    h.state_mut().tools.search.clear();
    h.state_mut().tools.tab = Tab::Detail;
    h.run();
    assert!(!has_slider(&h, "Softness"), "still collapsed");
}

#[test]
fn black_and_white_keeps_its_values_while_it_is_off() {
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 1600.0));
    h.run();
    open_tab(&mut h, "Color");
    h.get_by_label("Black & white").click();
    h.run();
    assert!(!has_slider(&h, "Blue"));
    let note = "No effect in black and white";
    assert!(h.query_by_label(note).is_none());
    let switch = |h: &mut Harness<'_, App>| {
        h.get_by_label("Convert to black and white").click();
        h.run();
    };
    switch(&mut h);
    assert_eq!(h.state().values[BLACK_WHITE], 1.0);
    assert!(h.query_by_label(note).is_some());
    h.get_by_label("Red filter").click();
    h.run();
    assert_eq!(h.state().values[FILTER], 3.0);
    let (from, to) = (center(&h, "Blue"), track(&h, "Blue").left_center());
    drag(&mut h, from, to, Modifiers::NONE);
    let blue = h.state().values[BRIGHTNESSES + 5];
    assert!(blue < -90.0, "{blue}");

    // Without the effect, the photo is in color, and these sliders work again.
    h.get_by_label("Hide the effect of Black & white").click();
    h.run();
    assert!(h.query_by_label(note).is_none());
    h.get_by_label("Show the effect of Black & white").click();
    h.run();

    switch(&mut h);
    assert!(!has_slider(&h, "Blue"));
    assert!(h.query_by_label("Reset all of Black & white").is_none());
    switch(&mut h);
    assert_eq!(h.state().values[FILTER], 3.0);
    assert_eq!(h.state().values[BRIGHTNESSES + 5], blue);
    h.get_by_label("Reset all of Black & white").click();
    h.run();
    assert!(h.state().values == UNEDITED);
}

#[test]
fn layout_of_the_tools_is_kept() {
    let folder = Folder::new("layout");
    let file = folder.0.join("new/tools.json");
    let start = || {
        let mut h = app(0.0);
        h.state_mut().tools = ToolsPanel::load(file.clone());
        h.run();
        h
    };
    let mut h = start();
    assert!(!file.exists(), "nothing changed yet");
    open_tab(&mut h, "Favorites");
    assert!(h.query_by_label_contains("to your favorites").is_some());
    open_tab(&mut h, "Color");
    h.get_by_label("Add to favorites: White balance").click();
    h.run();
    open_tab(&mut h, "Light");
    h.get_by_label("Tone").click();
    h.run();
    assert!(!has_slider(&h, "Exposure"));
    drop(h);

    let mut h = start();
    assert!(!has_slider(&h, "Exposure"));
    open_tab(&mut h, "Favorites");
    assert!(has_slider(&h, "Temperature") && !has_slider(&h, "Vibrance"));
    h.get_by_label("Remove from favorites: White balance")
        .click();
    h.run();
    assert!(!has_slider(&h, "Temperature"));
    open_tab(&mut h, "Color");
    assert!(has_slider(&h, "Temperature"));
    drop(h);

    // Tools that had another name.
    fs::write(
        &file,
        r#"{"open": {"Color": false}, "favorites": ["Color", "Purple fringes"]}"#,
    )
    .unwrap();
    let mut h = start();
    open_tab(&mut h, "Color");
    assert!(has_slider(&h, "Temperature") && !has_slider(&h, "Vibrance"));
    let name = "Remove from favorites: Vibrance & saturation";
    assert!(h.query_by_label(name).is_some());
    open_tab(&mut h, "Detail");
    let name = "Remove from favorites: Defringe";
    assert!(h.query_by_label(name).is_some());
    drop(h);

    // Damaged files are ignored.
    fs::write(&file, "{ half").unwrap();
    assert!(has_slider(&start(), "Exposure"));
    fs::write(&file, r#"{"open": {"Tone": 3}, "favorites": "x"}"#).unwrap();
    assert!(has_slider(&start(), "Exposure"));
}

#[test]
fn last_folder_is_kept() {
    let folder = Folder::new("last-folder");
    let file = folder.0.join("new/last-folder.txt");
    let photos = folder.0.join("Fotos März");
    fs::create_dir(&photos).unwrap();
    fs::write(photos.join("a.ARW"), "").unwrap();
    let start = || {
        let mut h = app(0.0);
        h.state_mut().load_last_folder(file.clone());
        h
    };
    let open = |path: PathBuf| {
        let mut h = start();
        let ctx = h.ctx.clone();
        h.state_mut().open(&ctx, path);
        wait_until(&mut h, |app| !app.library.is_scanning());
        assert_eq!(h.state().warning, None);
    };

    assert_eq!(start().state().start_folder(), None);
    open(photos.clone());
    assert_eq!(start().state().start_folder(), Some(&*photos));
    open(folder.0.clone());
    assert_eq!(start().state().start_folder(), Some(&*folder.0));
    // The folder of a photo counts, too.
    open(photos.join("a.ARW"));
    assert_eq!(start().state().start_folder(), Some(&*photos));
    // Folders that do not exist are not remembered, nor used.
    open(folder.0.join("missing"));
    assert_eq!(start().state().start_folder(), Some(&*photos));
    fs::remove_dir_all(&photos).unwrap();
    assert_eq!(start().state().start_folder(), None);
}

#[test]
fn last_folder_is_opened_at_start() {
    let folder = Folder::new("reopen-folder");
    let [last, other] = ["last", "other"].map(|name| folder.0.join(name));
    fs::create_dir(&last).unwrap();
    fs::create_dir(&other).unwrap();
    let file = folder.0.join("last-folder.txt");
    fs::write(&file, last.to_str().unwrap()).unwrap();
    let settings = folder.0.join("settings.json");
    // Whether the name of the folder is shown.
    let shows = |path: Option<&PathBuf>, name: &str| {
        let mut h = app(0.0);
        h.state_mut().settings = SettingsDialog::new(Some(settings.clone()), Default::default());
        h.state_mut().load_last_folder(file.clone());
        let ctx = h.ctx.clone();
        h.state_mut().open_at_start(&ctx, path.cloned());
        wait_until(&mut h, |app| !app.library.is_scanning());
        h.run_steps(3);
        assert_eq!(h.state().warning, None);
        h.query_by_label(name).is_some()
    };

    assert!(shows(None, "last"), "on by default");
    assert!(shows(Some(&other), "other"));
    // That was remembered, too.
    assert!(shows(None, "other"));
    fs::remove_dir(&other).unwrap();
    assert!(!shows(None, "other"), "it is gone");

    fs::write(&file, last.to_str().unwrap()).unwrap();
    let mut h = app(0.0);
    h.state_mut().settings = SettingsDialog::new(Some(settings.clone()), Default::default());
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run();
    h.get_by_label("Open the last folder").click();
    h.run();
    assert!(!shows(None, "last"), "switched off");
}

#[test]
fn start_screen_opens_a_folder_or_imports() {
    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    h.state_mut().import_dialog.devices = Vec::new;
    let open = h
        .get_by_label("Open folder: Photos on this computer")
        .rect();
    let import = h
        .get_by_label("Import: From a memory card or camera")
        .rect();
    assert!(!open.intersects(import), "{open} {import}");
    let mut click_at = |pos: Pos2| {
        h.hover_at(pos);
        h.step();
        // Not `step`, which would show the dialog of the system.
        let mut pick = None;
        for pressed in [true, false] {
            let mut input = h.input_mut().clone();
            input.events = vec![Event::PointerButton {
                pos,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }];
            let _ = ctx.run(input, |ctx| pick = pick.or(h.state_mut().show(ctx)));
        }
        pick
    };
    assert!(click_at(open.center_bottom() + vec2(0.0, 40.0)).is_none());
    assert!(matches!(click_at(open.center()), Some(crate::Pick::Open)));
    assert!(click_at(import.center()).is_none());
    assert!(h.state().import_dialog.is_open());
}

fn type_text(h: &mut Harness<'_, App>, text: &str) {
    h.event(Event::Text(text.to_owned()));
    h.run();
}

/// There is also a tab with the name "Light", at the right of the dialog.
fn choose_theme(h: &Harness<'_, App>, theme: Theme) {
    let buttons = h.get_all_by_role_and_label(Role::Button, theme.name());
    let left = |node: &egui_kittest::Node<'_>| node.rect().left() as i32;
    buttons.min_by_key(left).unwrap().click();
}

#[test]
fn settings_are_applied_and_kept() {
    let folder = Folder::new("settings");
    let file = folder.0.join("new/settings.json");
    let start = || {
        let mut h = app(0.0);
        h.state_mut().settings = SettingsDialog::new(Some(file.clone()), Default::default());
        h.run();
        h
    };
    let mut h = start();
    let gear = |h: &Harness<'_, App>| h.get_by_role_and_label(Role::Button, "Settings").rect();
    let before = gear(&h);
    h.run_steps(20);
    assert_eq!(gear(&h), before, "the panel must not grow");
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run();
    assert!(h.state().settings.is_open());
    assert!(!file.exists(), "nothing changed yet");
    // Keys must not reach the photo behind the dialog.
    press(&mut h, Key::B);
    assert!(!h.state().compare);
    choose_theme(&h, Theme::Light);
    h.run();
    h.get_by_label("Blue").click();
    h.run();
    let look = Look {
        theme: Theme::Light,
        accent: Accent::Blue,
    };
    assert_eq!(theme::accent(), Accent::Blue.color(Theme::Light));
    assert_eq!(h.ctx.style().visuals.panel_fill, theme::background());
    assert_eq!(h.state().warning, None);
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().settings.is_open());
    drop(h);
    assert_eq!(start().state().settings.settings.look, look);
    fs::write(&file, "{ half").unwrap();
    assert_eq!(start().state().settings.settings.look, Look::default());
}

#[test]
fn sizes_and_brushes_are_kept() {
    let folder = Folder::new("workspace");
    let file = folder.0.join("settings.json");
    let load = || SettingsDialog::new(Some(file.clone()), Default::default());
    let start = || {
        let load = load();
        let mut h = Harness::builder()
            .with_size(SIZE)
            .with_step_dt(1.0 / 60.0)
            .build_eframe(|cc| {
                let mut app = App::new(&cc.egui_ctx, None, None);
                app.use_settings(load);
                app
            });
        h.run_steps(60);
        h
    };
    let width = |h: &Harness<'_, App>, name: &str| {
        let panel = PanelState::load(&h.ctx, Id::new(name));
        panel.unwrap().size().x
    };
    let mut h = start();
    assert!(!file.exists(), "nothing changed yet");
    let (library, tools) = (width(&h, LIBRARY), width(&h, TOOLS));
    assert_eq!((library, tools), (310.0, WIDTH));

    let edge = pos2(library, 400.0);
    h.drag_at(edge);
    h.run_steps(2);
    h.hover_at(edge + vec2(50.0, 0.0));
    h.run_steps(2);
    h.drop_at(edge + vec2(50.0, 0.0));
    h.state_mut().painting.brush.size = 12.0;
    h.state_mut().painting.brush.erase = true;
    h.state_mut().retouch_tool.brush.section = crate::retouch::Section::Clone;
    h.state_mut().retouch_tool.sensitivity = 80.0;
    h.run_steps(5);
    assert!(!file.exists(), "not on every step");
    h.set_size(vec2(1200.0, 700.0));
    h.run_steps(60);
    let wider = width(&h, LIBRARY);
    assert!((wider - 360.0).abs() < 5.0, "{wider}");
    assert_eq!(load().settings.workspace.window, [1200.0, 700.0]);

    // The normal size is kept for later.
    let window = |h: &mut Harness<'_, App>, maximized| {
        let viewports = &mut h.input_mut().viewports;
        viewports.entry(ViewportId::ROOT).or_default().maximized = Some(maximized);
    };
    window(&mut h, true);
    h.set_size(vec2(1900.0, 1000.0));
    h.run_steps(60);
    let kept = load().settings.workspace;
    assert_eq!((kept.window, kept.maximized), ([1200.0, 700.0], true));

    // The last changes are saved when the app closes.
    h.state_mut().library.advance = false;
    h.state_mut().painting.brush.size = 13.0;
    h.run_steps(2);
    eframe::App::on_exit(h.state_mut(), None);
    drop(h);

    let h = start();
    assert_eq!(width(&h, LIBRARY), wider);
    assert_eq!(width(&h, TOOLS), tools);
    let app = h.state();
    assert!(!app.library.advance);
    assert_eq!(app.painting.brush.size, 13.0);
    assert!(!app.painting.brush.erase);
    assert_eq!(
        app.retouch_tool.brush.section,
        crate::retouch::Section::Clone
    );
    assert_eq!(app.retouch_tool.sensitivity, 80.0);
}

#[test]
fn settings_can_be_searched() {
    let mut h = app(0.0);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run();
    assert!(h.query_by_label("Theme").is_some() && h.query_by_label("Links").is_none());
    h.get_by_role_and_label(Role::Button, "About").click();
    h.run();
    assert!(h.query_by_label("Theme").is_none() && h.query_by_label("Links").is_some());
    let version = format!("Version {}", env!("CARGO_PKG_VERSION"));
    assert!(h.query_by_label(&version).is_some());

    // The search covers all groups, and is not the one of the tools.
    h.key_press_modifiers(Modifiers::COMMAND, Key::F);
    h.run();
    type_text(&mut h, "Cache clean");
    assert_eq!(h.state().tools.search, "");
    assert!(h.query_by_label("Thumbnails").is_some());
    assert!(h.query_by_label("Links").is_none() && h.query_by_label("Theme").is_none());
    type_text(&mut h, "x");
    assert!(h.query_by_label("No matching settings").is_some());
    // The first Esc only clears the search.
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().settings.is_open());
    assert!(h.query_by_label("Links").is_some());
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().settings.is_open());
}

#[test]
fn help_opens_in_the_browser() {
    fn opened(h: &Harness<'_, App>) -> Vec<String> {
        let commands = h.output().platform_output.commands.iter();
        let urls = commands.filter_map(|command| match command {
            eframe::egui::OutputCommand::OpenUrl(open) => Some(open.url.clone()),
            _ => None,
        });
        urls.collect()
    }
    let [f1, released] = [true, false].map(|pressed| Event::Key {
        key: Key::F1,
        physical_key: None,
        pressed,
        repeat: false,
        modifiers: Modifiers::NONE,
    });
    let mut h = app(0.0);
    assert!(h.query_by_label("New here? Read the first steps").is_some());
    h.event(f1.clone());
    h.step();
    assert_eq!(opened(&h), [HELP]);
    // Still held down.
    h.event(f1.clone());
    h.step();
    assert!(opened(&h).is_empty());
    h.event(released);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
    h.run();
    h.get_by_role_and_label(Role::Button, "Help").click();
    h.run();
    assert!(h.query_by_label("Keyboard and mouse").is_some());
    // The dialog does not get in the way.
    h.event(f1);
    h.step();
    assert_eq!(opened(&h), [HELP]);
}

#[test]
fn caches_are_cleaned_separately() {
    let folder = Folder::new("caches");
    let [thumbnails, denoised] = ["thumbnails", "denoised"].map(|name| folder.0.join(name));
    fs::create_dir(&thumbnails).unwrap();
    fs::create_dir(&denoised).unwrap();
    for name in ["a.jpg", "b.jpg", "c.1.tmp", "other.txt"] {
        fs::write(thumbnails.join(name), vec![0; 1_000_000]).unwrap();
    }
    fs::create_dir(thumbnails.join("folder.jpg")).unwrap();
    fs::write(denoised.join("a.bin"), vec![0; 1_500_000]).unwrap();
    let mut h = app(0.0);
    h.state_mut().settings = SettingsDialog::new(
        None,
        [Some(thumbnails.clone()), Some(denoised.clone()), None, None],
    );
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run();
    h.get_by_role_and_label(Role::Button, "Storage").click();
    let wait_for = |h: &mut Harness<'_, App>, text: &str| {
        let start = Instant::now();
        while h.query_by_label(text).is_none() {
            assert!(start.elapsed() < Duration::from_secs(10), "no {text}");
            h.step();
        }
    };
    wait_for(&mut h, "3.0 MB");
    wait_for(&mut h, "1.5 MB");
    assert!(
        h.query_by_label(&thumbnails.display().to_string())
            .is_some()
    );
    h.get_by_label("Clean: Thumbnails").click();
    h.step();
    wait_for(&mut h, "Empty");
    let left = fs::read_dir(&thumbnails).unwrap().count();
    assert_eq!(left, 2, "other files and folders stay");
    assert!(thumbnails.join("other.txt").exists() && denoised.join("a.bin").exists());
}

#[test]
fn resetting_a_tool_leaves_the_others() {
    let mut h = app(1.0);
    h.state_mut().values[9] = 20.0;
    h.state_mut().values[5] = 30.0;
    h.run();
    h.get_by_label("Reset all of Tone").click();
    h.run();
    let mut expected = UNEDITED;
    expected[5] = 30.0;
    assert_eq!(h.state().values, expected);
    assert!(h.query_by_label("Reset all of Tone").is_none());
}

#[test]
fn hiding_a_tool_keeps_its_edits() {
    let mut h = app(1.0);
    h.state_mut().values[5] = 30.0;
    h.run();
    let edits = h.state().values;
    let mut without_tone = edits;
    without_tone[0] = 0.0;
    let hide = |h: &mut Harness<'_, App>| {
        h.get_by_label("Hide the effect of Tone").click();
        h.run();
    };

    // Clicking again shows it, and also ends comparing.
    h.state_mut().compare = true;
    hide(&mut h);
    assert!(!h.state().compare);
    assert_eq!(h.state().shown_stack().background, without_tone);
    assert_eq!(h.state().values, edits, "exports and copies include it");
    h.get_by_label("Show the effect of Tone").click();
    h.run();
    assert_eq!(h.state().shown_stack().background, edits);

    // Changing another tool leaves it hidden, changing itself does not.
    hide(&mut h);
    h.state_mut().values[5] = 40.0;
    h.run();
    assert_eq!(h.state().shown_stack().background[0], 0.0);
    h.state_mut().values[2] = 10.0;
    h.run();
    assert_eq!(h.state().shown_stack().background, h.state().values);
    // Not even when the change is taken back.
    h.state_mut().values[2] = 0.0;
    h.run();
    assert_eq!(h.state().shown_stack().background, h.state().values);

    hide(&mut h);
    h.get_by_label("Reset all of Tone").click();
    h.run();
    assert!(h.query_by_label_contains("the effect of Tone").is_none());
}

#[test]
fn hidden_tools_return_with_the_next_photo() {
    let folder = Folder::new("hidden");
    for name in ["a.ARW", "b.ARW"] {
        fs::write(folder.0.join(name), fake_raw([90, 90, 90], 1)).unwrap();
    }
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    h.state_mut().values[0] = 1.0;
    h.run_steps(3);
    h.get_by_label("Hide the effect of Tone").click();
    h.run_steps(3);
    assert_eq!(h.state().shown_stack().background[0], 0.0);
    press(&mut h, Key::ArrowRight);
    press(&mut h, Key::ArrowLeft);
    assert_eq!(h.state().shown_stack().background[0], 1.0);
}

/// A place in the graph of the tone curve, both from 0 to 100.
fn in_curve(h: &Harness<'_, App>, color: &str, x: f32, y: f32) -> Pos2 {
    let graph = h.get_by_label(&format!("Curve: {color}")).rect();
    graph
        .shrink(8.0)
        .lerp_inside(vec2(x / 100.0, 1.0 - y / 100.0))
}

fn curve_app() -> Harness<'static, App> {
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 1300.0));
    h.run();
    h.get_by_label("Tone curve").click();
    h.run();
    h
}

#[test]
fn tone_curve_is_changed_with_the_mouse() {
    let mut h = curve_app();
    let points = |h: &Harness<'_, App>, i: usize| h.state().values.curves[i].points().to_vec();
    let near = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).abs() < 0.5 && (a[1] - b[1]).abs() < 0.5;
    let at = |h: &Harness<'_, App>, x, y| in_curve(h, "All colors", x, y);

    // A click adds a point, which can be moved in the same drag.
    let (from, to) = (at(&h, 50.0, 50.0), at(&h, 40.0, 60.0));
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(points(&h, 0).len(), 3);
    assert!(near(points(&h, 0)[1], [40.0, 60.0]), "{:?}", points(&h, 0));
    // Ten times slower with Shift.
    let to = at(&h, 50.0, 60.0);
    let from = at(&h, 40.0, 60.0);
    drag(&mut h, from, to, Modifiers::SHIFT);
    assert!(near(points(&h, 0)[1], [41.0, 60.0]), "{:?}", points(&h, 0));
    // Never past the next point, or out of the graph.
    let from = at(&h, 0.0, 0.0);
    let to = at(&h, 90.0, -20.0);
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(points(&h, 0)[0][1], 0.0);
    assert!(points(&h, 0)[0][0] <= points(&h, 0)[1][0] - 0.999);

    // Double-clicks remove points, but the ends return to their corners. Quick
    // clicks on different places do not.
    h.get_by_label("Reset all of Tone curve").click();
    h.run_steps(60);
    assert_eq!(h.state().values, UNEDITED);
    for x in [30.0, 60.0] {
        let place = at(&h, x, 50.0);
        click(&mut h, place);
    }
    h.run_steps(60);
    assert_eq!(points(&h, 0).len(), 4);
    for (x, left) in [(30.0, 3), (60.0, 2)] {
        let place = at(&h, x, 50.0);
        click(&mut h, place);
        click(&mut h, place);
        h.run_steps(60);
        assert_eq!(points(&h, 0).len(), left);
    }
    assert_eq!(h.state().values, UNEDITED);

    // Each color has its own.
    h.get_by_label("Blue").click();
    h.run();
    let place = in_curve(&h, "Blue", 50.0, 70.0);
    click(&mut h, place);
    h.run();
    assert_eq!(points(&h, 0), Curve::NEUTRAL.points());
    assert!(near(points(&h, 3)[1], [50.0, 70.0]));
    h.get_by_label("Hide the effect of Tone curve").click();
    h.run();
    assert_eq!(h.state().shown_stack().background, UNEDITED);
    assert_eq!(points(&h, 3).len(), 3);
}

#[test]
fn tone_curve_is_changed_with_the_keyboard() {
    let mut h = curve_app();
    let place = in_curve(&h, "All colors", 50.0, 50.0);
    click(&mut h, place);
    h.run();
    let start = h.state().values.curves[0].points()[1];
    h.key_press(Key::ArrowRight);
    h.key_press(Key::ArrowUp);
    h.key_press_modifiers(Modifiers::SHIFT, Key::ArrowUp);
    h.run();
    let moved = h.state().values.curves[0].points()[1];
    assert!((moved[0] - start[0] - 1.0).abs() < 1e-6, "{moved:?}");
    assert!((moved[1] - start[1] - 1.1).abs() < 1e-6, "{moved:?}");
    h.key_press(Key::Delete);
    h.run();
    assert_eq!(h.state().values, UNEDITED);
    // Nothing is selected any more.
    h.key_press(Key::Delete);
    h.run();
    assert_eq!(h.state().values, UNEDITED);
}

#[test]
fn delete_and_backspace_reject_photos() {
    let folder = rating_folder("delete");
    let mut h = curve_app();
    open_photos(&mut h, &folder);
    let shown = |h: &Harness<'_, App>| h.state().library.shown_count().0;

    press(&mut h, Key::Delete);
    assert_eq!((current(&h).as_str(), shown(&h)), ("b.ARW", 3));
    press(&mut h, Key::Backspace);
    assert_eq!((current(&h).as_str(), shown(&h)), ("c.ARW", 2));

    // While the tone curve is used, they only remove its points.
    let place = in_curve(&h, "All colors", 50.0, 50.0);
    click(&mut h, place);
    h.run_steps(3);
    assert_eq!(h.state().values.curves[0].points().len(), 3);
    for _ in 0..2 {
        press(&mut h, Key::Delete);
        assert_eq!(h.state().values.curves[0].points().len(), 2);
        assert_eq!((current(&h).as_str(), shown(&h)), ("c.ARW", 2));
    }
    // Until a photo is clicked.
    h.get_by_label("d.ARW").click();
    h.run_steps(3);
    press(&mut h, Key::Delete);
    assert_eq!((current(&h).as_str(), shown(&h)), ("c.ARW", 1));
}

/// With one edit for all colors, and everything visible.
fn color_editor_app() -> Harness<'static, App> {
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 1800.0));
    h.run();
    open_tab(&mut h, "Color");
    h.get_by_label("Color editor").click();
    h.run();
    h.get_by_label("Add all colors").click();
    h.run();
    h
}

/// A place on the color wheel, for a hue in degrees and a saturation up to 100.
fn on_wheel(h: &Harness<'_, App>, hue: f32, saturation: f32) -> Pos2 {
    let wheel = h.get_by_label("Color wheel").rect();
    let radius = (wheel.height() / 2.0 - 6.0) * saturation / 100.0;
    let (sin, cos) = hue.to_radians().sin_cos();
    wheel.center() + vec2(cos, -sin) * radius
}

#[test]
fn color_range_is_changed_on_the_wheel() {
    let mut h = color_editor_app();
    let edit = |h: &Harness<'_, App>| h.state().values.color_edits.get()[0];
    assert_eq!(edit(&h), ColorEdit::WHOLE);
    // Both borders of the hues start opposite of the color, which is at 0 degrees.
    let (from, to) = (on_wheel(&h, 180.0, 50.0), on_wheel(&h, 90.0, 50.0));
    drag(&mut h, from, to, Modifiers::NONE);
    assert!((edit(&h).after - 90.0).abs() < 1.0, "{:?}", edit(&h));
    assert_eq!(edit(&h).before, 180.0);
    let (from, to) = (on_wheel(&h, 180.0, 50.0), on_wheel(&h, 300.0, 50.0));
    drag(&mut h, from, to, Modifiers::NONE);
    assert!((edit(&h).before - 60.0).abs() < 1.0, "{:?}", edit(&h));
    // The middle of the outer border, with a tenth of the way, and the inner one.
    let (from, to) = (on_wheel(&h, 15.0, 100.0), on_wheel(&h, 15.0, 50.0));
    drag(&mut h, from, to, Modifiers::SHIFT);
    assert!((edit(&h).high - 95.0).abs() < 1.0, "{:?}", edit(&h));
    let (from, to) = (on_wheel(&h, 15.0, 0.0), on_wheel(&h, 15.0, 30.0));
    drag(&mut h, from, to, Modifiers::NONE);
    assert!((edit(&h).low - 30.0).abs() < 1.0, "{:?}", edit(&h));
    // The color takes the range with it.
    let before = edit(&h);
    let (from, to) = (on_wheel(&h, 0.0, 50.0), on_wheel(&h, 200.0, 50.0));
    drag(&mut h, from, to, Modifiers::NONE);
    assert!((edit(&h).hue - 200.0).abs() < 1.0, "{:?}", edit(&h));
    assert_eq!(edit(&h).before, before.before);
    // Nothing is there.
    let (from, to) = (on_wheel(&h, 60.0, 80.0), on_wheel(&h, 90.0, 80.0));
    let before = edit(&h);
    drag(&mut h, from, to, Modifiers::NONE);
    assert_eq!(edit(&h), before);
    h.get_by_label("All saturations").click();
    h.run();
    assert_eq!((edit(&h).low, edit(&h).high), (0.0, 100.0));
}

#[test]
fn color_edits_are_listed_and_can_be_undone() {
    let folder = rating_folder("color-edit-list");
    let mut h = color_editor_app();
    open_photos(&mut h, &folder);
    h.get_by_label("Add all colors").click();
    h.run_steps(5);
    let count = |h: &Harness<'_, App>| h.state().values.color_edits.get().len();
    h.state_mut()
        .values
        .color_edits
        .add(ColorEdit::around([0.02, 0.1, 0.8]));
    h.run_steps(5);
    h.get_by_label("Color edit: Blue").click();
    h.run_steps(5);
    let (from, to) = (center(&h, "Lightness"), right(&h, "Lightness"));
    drag(&mut h, from, to, Modifiers::NONE);
    let edits = h.state().values.color_edits;
    assert!(edits.get()[1].lightness > 40.0, "{:?}", &edits.get()[..2]);
    assert_eq!(edits.get()[0], ColorEdit::WHOLE);
    h.get_by_label("Invert").click();
    h.run_steps(5);
    assert!(h.state().values.color_edits.get()[1].inverted);
    h.get_by_label("Remove color edit: All colors").click();
    h.run_steps(5);
    assert_eq!(h.state().values.color_edits.get().len(), 1);
    assert!(h.query_by_label("Color edit: Not blue").is_some());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(5);
    assert_eq!(count(&h), 2);

    // The other buttons for tools work, too.
    h.get_by_label("Hide the effect of Color editor").click();
    h.run_steps(5);
    let shown = h.state().shown_stack().background;
    assert!(shown.color_edits.get().is_empty() && count(&h) == 2);
    h.get_by_label("Reset all of Color editor").click();
    h.run_steps(5);
    assert_eq!(h.state().values, raw_start());
    for _ in 0..MAX_EDITS + 2 {
        h.get_by_label("Add all colors").click();
        h.run_steps(5);
    }
    assert_eq!(count(&h), MAX_EDITS);
}

/// With the wheels visible.
fn grading_app() -> Harness<'static, App> {
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 1800.0));
    h.run();
    open_tab(&mut h, "Color");
    h.get_by_label("Color grading").click();
    h.run();
    h
}

#[test]
fn colors_are_graded_with_the_wheels() {
    let mut h = grading_app();
    // A place on the wheel for the highlights.
    let at = |h: &Harness<'_, App>, hue: f32, strength: f32| {
        let wheel = h.get_by_label("Color of the highlights").rect();
        let (sin, cos) = hue.to_radians().sin_cos();
        wheel.center() + vec2(cos, -sin) * (wheel.width() / 2.0 - 6.0) * strength / 100.0
    };
    let first = GRADING + 6;
    let is = |h: &Harness<'_, App>, hue: f64, strength: f64| {
        let values = &h.state().values;
        let close = (values[first] - hue).abs() < 2.0 && (values[first + 1] - strength).abs() < 2.0;
        assert!(close, "{:?}", &values[GRADING..]);
        let others = (0..SETTINGS.len()).filter(|i| ![first, first + 1].contains(i));
        assert!(others.into_iter().all(|i| values[i] == 0.0));
    };
    // The color can be dragged from anywhere, and stops at the edge.
    let (from, to) = (at(&h, 0.0, 0.0), at(&h, 60.0, 50.0));
    drag(&mut h, from, to, Modifiers::NONE);
    is(&h, 60.0, 50.0);
    let (from, to) = (at(&h, 60.0, 50.0), at(&h, 60.0, 140.0));
    drag(&mut h, from, to, Modifiers::NONE);
    is(&h, 60.0, 100.0);
    let place = at(&h, 240.0, 40.0);
    click(&mut h, place);
    h.run();
    is(&h, 240.0, 40.0);
    // A tenth of the way.
    let (from, to) = (at(&h, 240.0, 40.0), at(&h, 240.0, 90.0));
    drag(&mut h, from, to, Modifiers::SHIFT);
    is(&h, 240.0, 45.0);
    // Nothing happens in the corners around the wheel.
    let corner = h.get_by_label("Color of the highlights").rect().min + vec2(2.0, 2.0);
    drag(&mut h, corner, corner + vec2(30.0, 30.0), Modifiers::NONE);
    is(&h, 240.0, 45.0);

    // Wait, so that it is not a triple click.
    h.run_steps(60);
    let place = at(&h, 240.0, 45.0);
    click(&mut h, place);
    click(&mut h, place);
    h.run();
    assert_eq!(h.state().values, UNEDITED);

    for _ in 0..3 {
        h.key_press(Key::ArrowUp);
        h.run();
    }
    is(&h, 90.0, 3.0);
    h.get_by_label("Hide the effect of Color grading").click();
    h.run();
    assert_eq!(h.state().shown_stack().background, UNEDITED);
    h.get_by_label("Reset all of Color grading").click();
    h.run();
    assert_eq!(h.state().values, UNEDITED);
}

#[test]
fn undo_takes_back_edits_and_ratings_in_order() {
    let folder = rating_folder("undo");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    let undo = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run_steps(3);
    };

    // A drag is one step, however many frames it takes.
    let (from, to) = (center(&h, "Contrast"), right(&h, "Contrast"));
    drag(&mut h, from, to, Modifiers::NONE);
    let contrast = h.state().values[2];
    assert!(contrast > 40.0);
    h.get_by_label("Reset all of Tone").click();
    h.run_steps(3);
    press(&mut h, Key::Num3);
    assert_eq!(current(&h), "b.ARW");
    h.state_mut().values[0] = 1.0;
    h.run_steps(3);
    // Switching photos is not a change.
    press(&mut h, Key::ArrowRight);
    assert_eq!(current(&h), "c.ARW");

    undo(&mut h);
    assert_eq!(current(&h), "b.ARW");
    assert_eq!(h.state().values, raw_start());
    undo(&mut h);
    assert_eq!(current(&h), "a.ARW");
    assert_eq!(h.state().values, raw_start());
    undo(&mut h);
    assert_eq!(h.state().values[2], contrast);
    undo(&mut h);
    assert_eq!(h.state().values, raw_start());
    undo(&mut h);
    assert_eq!(current(&h), "a.ARW");

    eframe::App::on_exit(h.state_mut(), None);
    drop(h);
    for name in ["a.ARW", "b.ARW"] {
        let file = folder.0.join(name);
        assert_eq!(crate::sidecar::load(&file).unwrap().values, raw_start());
        assert_eq!(crate::sidecar::load_mark(&file).stars, 0);
    }
}

#[test]
fn redo_does_again_what_was_taken_back() {
    let folder = rating_folder("redo");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    let keys = |h: &mut Harness<'_, App>, modifiers: Modifiers, key: Key| {
        h.key_press_modifiers(modifiers, key);
        h.run_steps(3);
    };
    let undo = |h: &mut Harness<'_, App>| keys(h, Modifiers::COMMAND, Key::Z);
    let redo = |h: &mut Harness<'_, App>| keys(h, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
    // Of the first photo.
    let stars = |h: &Harness<'_, App>| h.state().library.marks()[0].stars;

    h.state_mut().values[0] = 1.0;
    h.run_steps(3);
    press(&mut h, Key::Num3);
    assert_eq!(current(&h), "b.ARW");
    h.state_mut().values[2] = 20.0;
    h.run_steps(3);
    for _ in 0..3 {
        undo(&mut h);
    }
    assert_eq!(current(&h), "a.ARW");
    assert_eq!(h.state().values, raw_start());
    assert_eq!(stars(&h), 0);

    redo(&mut h);
    assert_eq!(h.state().values[0], 1.0);
    redo(&mut h);
    assert_eq!(stars(&h), 3);
    keys(&mut h, Modifiers::COMMAND, Key::Y);
    assert_eq!(current(&h), "b.ARW");
    assert_eq!(h.state().values[2], 20.0);
    // Nothing is left, and all of it can be taken back again.
    redo(&mut h);
    assert_eq!(h.state().values[2], 20.0);
    undo(&mut h);
    undo(&mut h);
    assert_eq!(stars(&h), 0);

    // After a new edit or rating, there is nothing to do again.
    h.state_mut().values[3] = 5.0;
    h.run_steps(3);
    redo(&mut h);
    assert_eq!(stars(&h), 0);
    undo(&mut h);
    assert_eq!(h.state().values[3], 0.0);
    press(&mut h, Key::Num1);
    redo(&mut h);
    assert_eq!(stars(&h), 1);
    assert_eq!(h.state().edits[&folder.0.join("a.ARW")].values[3], 0.0);
}

#[test]
fn edits_are_pasted_to_several_photos() {
    let folder = rating_folder("paste-more");
    let path = |name: &str| folder.0.join(name);
    // One with other edits, and one that must not be overwritten.
    let mut edits = crate::sidecar::Edits {
        crop: Some(Crop {
            angle: 3.0,
            ..Crop::WHOLE
        }),
        ..Default::default()
    };
    edits.values[2] = 30.0;
    edits.values[SHARPENING] = 40.0;
    let saver = crate::sidecar::Saver::new(&eframe::egui::Context::default());
    saver.save(path("b.ARW"), edits.clone());
    drop(saver);
    let damaged = path("d.ARW.rawpower.json");
    fs::write(&damaged, "{").unwrap();

    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    // All of them look the same.
    wait_until(&mut h, |app| !app.library.is_grouping());
    let names = |h: &Harness<'_, App>, source: &str| -> Vec<String> {
        let scopes = h.state().library.paste_scopes(&path(source));
        scopes.into_iter().map(|(name, _)| name).collect()
    };
    assert_eq!(names(&h, "a.ARW"), ["This photo", "Similar photos (3)"]);
    h.state_mut().library.set_grouping(Grouping::Off);
    assert_eq!(names(&h, "a.ARW"), ["This photo", "All other photos (3)"]);
    assert_eq!(names(&h, "x.ARW"), ["This photo", "All photos (4)"]);
    let modifiers = Modifiers::COMMAND | Modifiers::SHIFT;
    let open = |h: &mut Harness<'_, App>| {
        h.event_modifiers(Event::Paste("anything".to_owned()), modifiers);
        h.run_steps(3);
    };
    open(&mut h);
    assert!(h.state().paste_dialog.is_none());

    h.state_mut().values[0] = 1.0;
    h.state_mut().values[SHARPENING] = 10.0;
    h.run_steps(3);
    h.event(Event::Copy);
    h.run_steps(3);
    open(&mut h);
    // The dialog moves to the middle once its size is known.
    h.run_steps(5);
    // Only the tools with edits are chosen. Without the sharpening, that of b stays.
    h.get_by_role_and_label(Role::CheckBox, "Sharpening")
        .click();
    h.run_steps(3);
    h.get_by_label("All other photos (3)");
    h.get_by_label("Paste to 3 photos").click();
    h.run_steps(3);
    wait_until(&mut h, |app| app.paste_status.is_some());
    let edits_of = |h: &Harness<'_, App>, name: &str| h.state().edits.get(&path(name)).cloned();
    let b = edits_of(&h, "b.ARW").unwrap();
    // Exposure and contrast are the same tool.
    assert_eq!((b.values[0], b.values[2]), (1.0, 0.0));
    assert_eq!(b.values[SHARPENING], 40.0);
    assert_eq!(b.crop, edits.crop);
    let c = edits_of(&h, "c.ARW").unwrap();
    assert_eq!((c.values[0], c.values[SHARPENING]), (1.0, RAW_SHARPENING));
    assert!(edits_of(&h, "d.ARW").is_none());
    let status = h.state().paste_status.clone().unwrap();
    assert!(status.starts_with("Edits pasted to 2 photos. 1 photo could"));

    // One step for all of them.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(edits_of(&h, "b.ARW").unwrap(), edits);
    assert_eq!(edits_of(&h, "c.ARW").unwrap().values, raw_start());
    assert_eq!(h.state().values[0], 1.0);
    h.key_press_modifiers(modifiers, Key::Z);
    h.run_steps(3);
    assert_eq!(edits_of(&h, "b.ARW").unwrap(), b);

    eframe::App::on_exit(h.state_mut(), None);
    drop(h);
    assert_eq!(crate::sidecar::load(&path("b.ARW")).unwrap(), b);
    assert_eq!(crate::sidecar::load(&path("c.ARW")).unwrap(), c);
    assert_eq!(fs::read_to_string(damaged).unwrap(), "{");
}

#[test]
fn info_shows_the_file() {
    let folder = rating_folder("info");
    let mut h = app(0.0);
    open_tab(&mut h, "Info");
    assert!(h.query_all_by_label("No photo").next().is_some());
    open_photos(&mut h, &folder);
    wait_until(&mut h, |app| app.info.get().is_some());
    h.run_steps(3);
    assert!(h.query_by_label("Name").is_some());
    press(&mut h, Key::ArrowRight);
    wait_until(&mut h, |app| {
        let info = app.info.get();
        info.is_some_and(|info| info.file[0].1 == "b.ARW")
    });
}

#[test]
fn splitters_resize_the_side_panels() {
    let mut h = app(0.0);
    let button = |h: &Harness<'_, App>| h.get_by_label(NO_FOLDER).rect().width();
    let (left, right) = (button(&h), track(&h, "Exposure").width());
    drag(
        &mut h,
        pos2(310.0, 500.0),
        pos2(410.0, 500.0),
        Modifiers::NONE,
    );
    assert!(
        (button(&h) - left - 100.0).abs() < 3.0,
        "{left} {}",
        button(&h)
    );
    let splitter = SIZE.x - WIDTH;
    drag(
        &mut h,
        pos2(splitter, 500.0),
        pos2(splitter - 100.0, 500.0),
        Modifiers::NONE,
    );
    let wider = track(&h, "Exposure").width();
    assert!((wider - right - 100.0).abs() < 3.0, "{right} {wider}");
}

/// A temporary folder that is deleted afterwards.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("raw-power-{name}-{}", std::process::id()));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn wait_until(h: &mut Harness<'_, App>, done: impl Fn(&App) -> bool) {
    let start = Instant::now();
    while !done(h.state()) {
        assert!(start.elapsed() < Duration::from_secs(60), "timeout");
        h.step();
        std::thread::sleep(Duration::from_millis(1));
    }
    h.step();
}

/// A minimal TIFF-based RAW file with only an embedded JPEG preview.
fn fake_raw(color: [u8; 3], orientation: u16) -> Vec<u8> {
    let preview = image::RgbImage::from_pixel(1200, 800, image::Rgb(color));
    fake_raw_with(&preview, orientation)
}

fn fake_raw_with(preview: &image::RgbImage, orientation: u16) -> Vec<u8> {
    let mut jpeg = Vec::new();
    preview
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new(&mut jpeg))
        .unwrap();
    let entries = [
        (0x0112_u16, 3_u16, u32::from(orientation)),
        (0x0201, 4, 8 + 2 + 3 * 12 + 4),
        (0x0202, 4, jpeg.len() as u32),
    ];
    let mut file = b"II*\0\x08\0\0\0\x03\0".to_vec();
    for (tag, kind, value) in entries {
        file.extend(tag.to_le_bytes());
        file.extend(kind.to_le_bytes());
        file.extend(1_u32.to_le_bytes());
        file.extend(value.to_le_bytes());
    }
    file.extend([0; 4]);
    file.extend(jpeg);
    file
}

#[test]
fn embedded_previews_become_upright_thumbnails() {
    let folder = Folder::new("preview");
    let file = folder.0.join("a.arw");
    fs::write(&file, fake_raw([200, 40, 40], 1)).unwrap();
    let image = crate::preview::thumbnail(&file).unwrap();
    assert_eq!(image.dimensions(), (320, 213));
    assert!(image.get_pixel(100, 100).0[0].abs_diff(200) < 5);
    fs::write(&file, fake_raw([200, 40, 40], 8)).unwrap();
    let image = crate::preview::thumbnail(&file).unwrap();
    assert_eq!(image.dimensions(), (213, 320));
    fs::write(&file, "nonsense").unwrap();
    assert!(crate::preview::thumbnail(&file).is_none());

    // Large previews are limited, upright, and know the size of the photo.
    let image = image::RgbImage::new(3000, 2000);
    let with_size = |width: u32, height: u32| {
        let mut raw = fake_raw_with(&image, 8);
        // The EXIF data goes to the end, linked in place of the next directory.
        let exif = raw.len() as u32;
        raw[8 + 2 + 3 * 12..][..4].copy_from_slice(&exif.to_le_bytes());
        raw.extend(2_u16.to_le_bytes());
        for (tag, value) in [(0xa002_u16, width), (0xa003, height)] {
            raw.extend(tag.to_le_bytes());
            raw.extend(4_u16.to_le_bytes());
            raw.extend(1_u32.to_le_bytes());
            raw.extend(value.to_le_bytes());
        }
        raw.extend([0; 4]);
        raw
    };
    fs::write(&file, with_size(6000, 4000)).unwrap();
    let large = crate::preview::large(&file).unwrap();
    assert_eq!(
        (large.image.dimensions(), large.size),
        ((1707, 2560), [4000, 6000])
    );
    // Part of the photo is missing in the preview.
    fs::write(&file, with_size(6000, 5000)).unwrap();
    assert!(crate::preview::large(&file).is_none());
}

/// EXIF data of a camera set to Adobe RGB.
fn adobe_rgb_exif(orientation: u8) -> Vec<u8> {
    let entry = |tag: u16, kind: u16, count: u32, value: [u8; 4]| {
        let [tag, kind] = [tag.to_le_bytes(), kind.to_le_bytes()];
        [&tag[..], &kind, &count.to_le_bytes(), &value].concat()
    };
    let directory = |entries: &[Vec<u8>]| {
        let count = (entries.len() as u16).to_le_bytes();
        [&count[..], &entries.concat(), &[0; 4]].concat()
    };
    // The directories start at 8, 62 and 92, and the lens is at 110.
    let main = directory(&[
        entry(0x010f, 2, 4, *b"Abc\0"),
        entry(0x0110, 2, 3, *b"X1\0\0"),
        entry(0x0112, 3, 1, [orientation, 0, 0, 0]),
        entry(0x8769, 4, 1, [62, 0, 0, 0]),
    ]);
    let details = directory(&[
        entry(0xa005, 4, 1, [92, 0, 0, 0]),
        entry(0xa434, 2, 8, [110, 0, 0, 0]),
    ]);
    let name = directory(&[entry(1, 2, 4, *b"R03\0")]);
    [b"II*\0\x08\0\0\0", &main[..], &details, &name, b"50mm F2\0"].concat()
}

fn write_jpeg(file: &std::path::Path, image: &image::RgbImage, exif: Vec<u8>) {
    let mut jpeg = Vec::new();
    let mut encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut jpeg, 95);
    image::ImageEncoder::set_exif_metadata(&mut encoder, exif).unwrap();
    image.write_with_encoder(encoder).unwrap();
    fs::write(file, jpeg).unwrap();
}

#[test]
fn jpegs_are_loaded_with_their_color_space_and_info() {
    let folder = Folder::new("jpeg");
    let file = folder.0.join("a.JPG");
    let image = image::RgbImage::from_pixel(600, 400, image::Rgb([144, 200, 78]));
    write_jpeg(&file, &image, adobe_rgb_exif(8));

    let photo = raw::load(&file).unwrap();
    assert_eq!((photo.width, photo.height), (600, 400));
    assert_eq!(photo.orientation, Orientation::Rotate270);
    assert!(photo.has_curve);
    let [red, green, _] = photo.pixels[0];
    assert!((green - (200.0_f32 / 255.0).powf(2.2)).abs() < 0.02);
    // Without the conversion, this would be 0.28.
    assert!(red < 0.18, "{red}");

    let thumbnail = crate::preview::thumbnail(&file).unwrap();
    assert_eq!(thumbnail.dimensions(), (213, 320));
    assert!(thumbnail.get_pixel(100, 100).0[0] < 120);
    let large = crate::preview::large(&file).unwrap();
    assert_eq!(
        (large.image.dimensions(), large.size),
        ((400, 600), [400, 600])
    );

    let info = crate::info::read(&file);
    let row = |rows: &[crate::info::Row], name| {
        let row = rows.iter().find(|row| row.0 == name);
        row.map(|row| row.1.clone()).unwrap_or_default()
    };
    assert_eq!(row(&info.camera, "Camera"), "Abc X1");
    assert_eq!(row(&info.camera, "Lens"), "50mm F2");
    assert_eq!(row(&info.file, "Name"), "a.JPG");
    assert_eq!(row(&info.file, "Resolution"), "400 × 600 (0.2 MP)");

    // Without any metadata, and broken.
    image.save(&file).unwrap();
    let red = raw::load(&file).unwrap().pixels[0][0];
    assert!((red - 0.28).abs() < 0.02, "{red}");
    fs::write(&file, "nonsense").unwrap();
    assert!(raw::load(&file).is_err() && crate::preview::thumbnail(&file).is_none());
    assert_eq!(crate::info::read(&file).file.len(), 2);
}

#[test]
fn jpeg_copies_of_raw_photos_are_not_listed() {
    let folder = Folder::new("pairs");
    for name in ["a.ARW", "b.ARW"] {
        fs::write(folder.0.join(name), fake_raw([40, 40, 200], 1)).unwrap();
    }
    let image = image::RgbImage::new(60, 40);
    for name in ["b.JPG", "c.jpeg", "d.JPG", "._d.JPG"] {
        write_jpeg(&folder.0.join(name), &image, adobe_rgb_exif(1));
    }
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    assert_eq!(h.state().library.photo_count(), 4);
    for name in ["a.ARW", "b.ARW", "c.jpeg", "d.JPG"] {
        assert!(h.query_by_label(name).is_some(), "{name}");
    }
    // Opening the copy selects the RAW photo.
    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.0.join("b.JPG"));
    wait_until(&mut h, |app| app.current.is_some());
    assert_eq!(current(&h), "b.ARW");
}

#[test]
fn folder_is_listed_and_only_nearby_thumbnails_are_loaded() {
    let folder = Folder::new("folder");
    let raw = fake_raw([40, 200, 40], 1);
    for i in 0..500 {
        fs::write(folder.0.join(format!("photo{i:03}.ARW")), &raw).unwrap();
    }
    fs::write(folder.0.join("notes.txt"), "").unwrap();
    fs::write(folder.0.join("._photo000.ARW"), "").unwrap();

    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.0.clone());
    wait_until(&mut h, |app| {
        !app.library.is_scanning() && app.library.loaded_count() >= 24
    });
    assert_eq!(h.state().library.photo_count(), 500);
    assert!(h.state().library.loaded_count() < 100);
    assert!(h.query_by_label("photo000.ARW").is_some());
    assert!(h.query_by_label("photo499.ARW").is_none());

    // Each photo has its own edits.
    assert!(
        h.state()
            .current
            .as_ref()
            .unwrap()
            .ends_with("photo000.ARW")
    );
    h.state_mut().values[0] = 1.0;
    h.get_by_label("photo001.ARW").click();
    h.run_steps(3);
    assert!(
        h.state()
            .current
            .as_ref()
            .unwrap()
            .ends_with("photo001.ARW")
    );
    assert_eq!(h.state().values, raw_start());
    h.key_press(Key::ArrowLeft);
    h.run_steps(3);
    assert_eq!(h.state().values[0], 1.0);

    // Moving down scrolls the grid, and drops thumbnails left behind.
    for _ in 0..260 {
        h.key_press(Key::ArrowDown);
        h.step();
    }
    h.run_steps(60);
    wait_until(&mut h, |app| app.library.loaded_count() >= 24);
    assert!(h.query_by_label("photo000.ARW").is_none());
    assert!(h.query_by_label("photo498.ARW").is_some());
    assert!(h.state().library.loaded_count() < 200);
}

#[test]
#[ignore]
fn thumbnails_follow_the_edits() {
    let folder = Folder::new("edited-thumbnails");
    for name in ["a.ARW", "b.ARW"] {
        fs::write(folder.0.join(name), fake_raw([40, 90, 40], 1)).unwrap();
    }
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    wait_until(&mut h, |app| app.library.loaded_count() == 2);
    let size = |app: &App| app.library.selected_thumbnail().unwrap().size();
    assert_eq!(size(h.state()), [320, 213]);

    let rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(0.5, 1.0));
    h.state_mut().crop = Some(Crop {
        rect,
        ..Crop::WHOLE
    });
    wait_until(&mut h, |app| {
        // The old one is shown until then.
        assert_eq!(app.library.loaded_count(), 2);
        size(app)[0] < size(app)[1]
    });
    h.state_mut().crop = None;
    wait_until(&mut h, |app| size(app) == [320, 213]);
}

/// Moves two fingers on a touchpad by three times `delta`, and lifts them.
fn swipe(h: &mut Harness<'_, App>, delta: f32) {
    for delta in [delta, delta, delta, 0.0] {
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, delta),
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
}

#[test]
fn swiping_scrolls_the_photos_quickly() {
    let folder = Folder::new("scroll");
    for i in 0..60 {
        fs::write(folder.0.join(format!("photo{i:03}.ARW")), "").unwrap();
    }
    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.0.clone());
    wait_until(&mut h, |app| {
        !app.library.is_scanning() && app.library.photo_count() == 60
    });
    h.run_steps(30);
    let top = |h: &Harness<'_, App>| h.get_by_label("photo006.ARW").rect().top();
    let pointer = h.get_by_label("photo004.ARW").rect().center();
    h.hover_at(pointer);
    h.step();
    let before = top(&h);
    for _ in 0..10 {
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Point,
            delta: vec2(0.0, -5.0),
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(10);
    let moved = before - top(&h);
    assert!((moved - 150.0).abs() < 2.0, "{moved}");

    // Swipes back up and lifts the fingers: the photos glide on to the start and stop.
    swipe(&mut h, 7.0);
    let lifted = top(&h);
    h.run_steps(120);
    if cfg!(target_os = "linux") {
        assert!(top(&h) > lifted + 50.0);
        assert!((top(&h) - before).abs() < 1.0);
    }

    // A click stops it.
    swipe(&mut h, -3.0);
    h.run_steps(3);
    h.drag_at(pointer);
    h.run_steps(2);
    let stopped = top(&h);
    h.run_steps(20);
    assert_eq!(top(&h), stopped);
    h.drop_at(pointer);
}

#[test]
fn swiping_scrolls_the_tools_and_glides_on() {
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 690.0));
    h.state_mut().tools.tab = Tab::Effects;
    h.run_steps(5);
    // From the last one, as they push those below them out of view.
    expand(&mut h, &["Grain", "LUT", "Glow"]);
    let top = |h: &Harness<'_, App>, name| h.get_by_label(name).rect().top();

    // The list of LUTs scrolls by itself, and the tools stay.
    let list = h.get_by_label("None").rect().center();
    h.hover_at(list);
    h.step();
    let (tool, row) = (top(&h, "LUT"), top(&h, "None"));
    // It has only a few points to go.
    swipe(&mut h, -2.0);
    h.run_steps(60);
    assert_eq!(top(&h, "LUT"), tool);
    let moved = row - top(&h, "None");
    assert!((moved - 6.0).abs() < 1.0, "{moved}");

    let header = h.get_by_label("LUT").rect().center();
    h.hover_at(header);
    h.step();
    swipe(&mut h, -5.0);
    let lifted = tool - top(&h, "LUT");
    assert!(lifted >= 29.0, "{lifted}");
    h.run_steps(120);
    let moved = tool - top(&h, "LUT");
    if cfg!(target_os = "linux") {
        assert!(moved > lifted + 50.0, "{moved}");
    }
    h.run_steps(20);
    assert_eq!(tool - top(&h, "LUT"), moved);
}

#[test]
fn edits_are_saved_next_to_the_photo_and_restored() {
    let folder = Folder::new("sidecar");
    for name in ["a.ARW", "b.ARW"] {
        fs::write(folder.0.join(name), fake_raw([40, 40, 200], 1)).unwrap();
    }
    let file = folder.0.join("a.ARW.rawpower.json");
    let open = |h: &mut Harness<'_, App>| {
        let ctx = h.ctx.clone();
        h.state_mut().open(&ctx, folder.0.clone());
        wait_until(h, |app| app.current.is_some());
    };

    let mut h = app(0.0);
    open(&mut h);
    let (from, to) = (center(&h, "Contrast"), right(&h, "Contrast"));
    drag(&mut h, from, to, Modifiers::NONE);
    let contrast = h.state().values[2];
    assert!(contrast > 40.0);
    // Saved by itself after a short time.
    wait_until(&mut h, |_| file.exists());

    // Saved at once when switching photos, and when closing.
    h.state_mut().values[0] = 1.5;
    h.get_by_label("b.ARW").click();
    h.run_steps(3);
    assert_eq!(h.state().values, raw_start());
    h.state_mut().values[7] = -20.0;
    eframe::App::on_exit(h.state_mut(), None);
    drop(h);

    let mut h = app(0.0);
    open(&mut h);
    assert_eq!(h.state().values[0], 1.5);
    assert_eq!(h.state().values[2], contrast);
    h.get_by_label("b.ARW").click();
    h.run_steps(3);
    assert_eq!(h.state().values[7], -20.0);

    // Without edits there is no file.
    h.set_size(vec2(1440.0, SIZE.y));
    h.run_steps(3);
    h.get_by_label("Reset all").click();
    wait_until(&mut h, |_| !folder.0.join("b.ARW.rawpower.json").exists());
    assert!(file.exists() && h.state().warning.is_none());
}

#[test]
fn failing_to_save_shows_a_warning() {
    let folder = Folder::new("unsaved");
    fs::write(folder.0.join("a.ARW"), fake_raw([40, 40, 200], 1)).unwrap();
    // A folder in place of the sidecar file cannot be replaced.
    fs::create_dir_all(folder.0.join("a.ARW.rawpower.json/x")).unwrap();
    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.0.clone());
    wait_until(&mut h, |app| app.current.is_some());
    h.state_mut().warning = None;
    h.state_mut().values[0] = 1.0;
    wait_until(&mut h, |app| app.warning.is_some());
    assert_eq!(h.state().values[0], 1.0);
}

fn open_photos(h: &mut Harness<'_, App>, folder: &Folder) {
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.0.clone());
    wait_until(h, |app| !app.library.is_scanning() && app.current.is_some());
}

fn press(h: &mut Harness<'_, App>, key: Key) {
    h.key_press(key);
    h.run_steps(3);
}

fn current(h: &Harness<'_, App>) -> String {
    let current = h.state().current.as_ref();
    current.map_or_else(String::new, |path| crate::file_name(path))
}

fn rating_folder(name: &str) -> Folder {
    let folder = Folder::new(name);
    for name in ["a.ARW", "b.ARW", "c.ARW", "d.ARW"] {
        fs::write(folder.0.join(name), fake_raw([40, 40, 200], 1)).unwrap();
    }
    folder
}

#[test]
fn keys_rate_reject_advance_and_undo() {
    let folder = rating_folder("rating");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);

    // A slider that was used before must not keep the arrow keys.
    let slider = center(&h, "Exposure");
    click(&mut h, slider);
    press(&mut h, Key::Num4);
    assert_eq!(current(&h), "b.ARW");
    press(&mut h, Key::ArrowLeft);
    assert_eq!(current(&h), "a.ARW");
    press(&mut h, Key::ArrowRight);

    // Rejected photos disappear, and undo brings them back.
    press(&mut h, Key::X);
    assert_eq!(current(&h), "c.ARW");
    assert_eq!(h.state().library.shown_count().0, 3);
    assert!(h.query_by_label("3 of 4").is_some());
    assert!(h.query_by_label("b.ARW").is_none());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(current(&h), "b.ARW");
    assert_eq!(h.state().library.shown_count().0, 4);

    // A key that is held down counts once.
    for pressed in [true, true, true, false] {
        // egui itself finds out which events are repeated.
        h.event(Event::Key {
            key: Key::X,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    assert_eq!(h.state().library.shown_count().0, 3);

    // The last photo has no next one.
    h.get_by_label("d.ARW").click();
    h.run_steps(3);
    press(&mut h, Key::Num2);
    assert_eq!(current(&h), "d.ARW");
    press(&mut h, Key::X);
    assert_eq!(current(&h), "c.ARW");
    eframe::App::on_exit(h.state_mut(), None);
    drop(h);

    let mark = |name: &str| crate::sidecar::load_mark(&folder.0.join(name));
    assert_eq!((mark("a.ARW").stars, mark("a.ARW").rejected), (4, false));
    assert_eq!((mark("b.ARW").stars, mark("b.ARW").rejected), (0, true));
    assert_eq!((mark("d.ARW").stars, mark("d.ARW").rejected), (2, true));

    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    assert_eq!(h.state().library.shown_count().0, 2);
    // Asking for a rejected photo shows it.
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.0.join("b.ARW"));
    wait_until(&mut h, |app| {
        !app.library.is_scanning() && app.current.is_some()
    });
    assert_eq!(current(&h), "b.ARW");
}

#[test]
fn digits_typed_into_a_field_do_not_rate() {
    let folder = rating_folder("digits");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    let field = field(&h, "Exposure");
    click(&mut h, field);
    h.run_steps(3);
    h.event(Event::Text("3".to_owned()));
    press(&mut h, Key::Num3);
    press(&mut h, Key::Enter);
    assert_eq!(current(&h), "a.ARW");
    assert_eq!(h.state().values[0], 3.0);
    eframe::App::on_exit(h.state_mut(), None);
    drop(h);
    assert_eq!(crate::sidecar::load_mark(&folder.0.join("a.ARW")).stars, 0);
}

#[test]
fn edits_are_copied_to_other_photos() {
    let folder = rating_folder("copy");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    let send = |h: &mut Harness<'_, App>, event: Event| {
        h.event(event);
        h.run_steps(3);
    };
    let paste = || Event::Paste("anything".to_owned());
    let crop = Some(Crop {
        angle: 3.0,
        ..Crop::WHOLE
    });

    // Nothing was copied yet.
    h.state_mut().values[2] = 10.0;
    h.run_steps(3);
    send(&mut h, paste());
    assert_eq!(h.state().values[2], 10.0);

    // The slider used last must not keep the arrow keys.
    let slider = right(&h, "Exposure");
    click(&mut h, slider);
    h.state_mut().crop = crop;
    h.run_steps(3);
    let copied = h.state().values;
    assert!(copied[0] > 2.0);
    send(&mut h, Event::Copy);
    press(&mut h, Key::ArrowRight);
    assert_eq!(current(&h), "b.ARW");
    h.state_mut().values[3] = 20.0;
    h.run_steps(3);

    // All values are replaced, but not the crop.
    send(&mut h, paste());
    assert_eq!(h.state().values, copied);
    assert_eq!(h.state().crop, None);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(h.state().values[3], 20.0);
    assert_eq!(h.state().values[0], 0.0);

    // The toolbar, which leaves out some buttons in narrow windows.
    h.set_size(vec2(1440.0, SIZE.y));
    h.run_steps(3);
    h.get_by_label("Copy").click();
    h.run_steps(3);
    press(&mut h, Key::ArrowLeft);
    h.get_by_label("Paste").click();
    h.run_steps(3);
    assert_eq!(h.state().values[3], 20.0);
    assert_eq!(h.state().values[0], 0.0);
    assert_eq!(h.state().crop, crop);

    // The menu of a photo that was not open before.
    h.get_by_label("d.ARW").click_secondary();
    h.run_steps(3);
    let entries = h.get_all_by_label_contains("Paste edits");
    let left = |rect: Rect| rect.left();
    let entry = entries
        .map(|entry| entry.rect())
        .min_by(|a, b| left(*a).total_cmp(&left(*b)))
        .unwrap();
    click(&mut h, entry.center());
    h.run_steps(3);
    assert_eq!(current(&h), "d.ARW");
    assert_eq!(h.state().values[3], 20.0);

    // A text field keeps the clipboard for itself.
    let field = field(&h, "Exposure");
    click(&mut h, field);
    h.run_steps(3);
    send(&mut h, Event::Paste("1.5".to_owned()));
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().values[0], 1.5);
    assert_eq!(h.state().values[3], 20.0);

    eframe::App::on_exit(h.state_mut(), None);
    drop(h);
    let saved = |name: &str| crate::sidecar::load(&folder.0.join(name)).unwrap();
    assert_eq!(saved("a.ARW").values[3], 20.0);
    assert_eq!(saved("a.ARW").crop.unwrap().angle, 3.0);
    assert_eq!(saved("d.ARW").values[0], 1.5);
}

#[test]
fn toolbar_buttons_never_overlap() {
    let folder = rating_folder("toolbar");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    // In even narrower windows, not even the zoom and the export have enough room.
    for width in (960..=1800).step_by(10) {
        h.set_size(vec2(width as f32, 800.0));
        h.run_steps(3);
        let zoom = h.get_by_label("+").rect();
        let export = h.get_by_label("Export…").rect();
        let names = [
            "Compare",
            "Crop",
            "Retouch",
            "Auto",
            "Copy",
            "Paste",
            "Reset all",
        ];
        let buttons: Vec<Rect> = names
            .iter()
            .filter_map(|name| h.query_by_role_and_label(Role::Button, name))
            .map(|node| node.rect())
            .collect();
        let row: Vec<Rect> = [&[zoom], &buttons[..], &[export]].concat();
        for pair in row.windows(2) {
            let [left, right] = [pair[0].right(), pair[1].left()];
            assert!(left < right, "{left} and {right} at a width of {width}");
        }
        for button in &row {
            assert_eq!(button.height(), 32.0, "at a width of {width}");
        }
        // Nothing is missing, even if the window is a bit smaller than by default.
        assert!(buttons.len() == 7 || width < 1410, "at a width of {width}");
        if width >= 1700 {
            let middle = (buttons[0].left() + buttons[6].right()) / 2.0;
            let toolbar = (310.0 + width as f32 - WIDTH) / 2.0;
            assert!((middle - toolbar).abs() < 1.5, "{middle} and {toolbar}");
        }
    }
}

#[test]
fn filter_and_context_menu() {
    let folder = rating_folder("filter");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    for key in [Key::Num1, Key::Num3, Key::Num5] {
        press(&mut h, key);
    }
    assert_eq!(current(&h), "d.ARW");

    let choose = |h: &mut Harness<'_, App>, name: &str| {
        h.get_by_label(name).click();
        h.run_steps(3);
    };
    choose(&mut h, "Filter");
    choose(&mut h, "★★★");
    assert_eq!(h.state().library.shown_count().0, 2);
    assert_eq!(current(&h), "c.ARW");
    choose(&mut h, "Or more stars");
    assert_eq!(h.state().library.shown_count().0, 1);
    assert_eq!(current(&h), "b.ARW");
    choose(&mut h, "★★");
    assert_eq!(h.state().library.shown_count().0, 0);
    assert_eq!(current(&h), "");
    choose(&mut h, "Unrated");
    assert_eq!(current(&h), "d.ARW");
    choose(&mut h, "All photos");
    let file = folder.0.join("settings.json");
    let load = || SettingsDialog::new(Some(file.clone()), Default::default());
    h.state_mut().settings = load();
    choose(&mut h, "Next photo after rating");
    press(&mut h, Key::Escape);
    assert!(!load().settings.advance, "must be kept for the next start");

    // Without automatic advance, the photo stays selected.
    choose(&mut h, "a.ARW");
    press(&mut h, Key::Num2);
    assert_eq!(current(&h), "a.ARW");

    h.state_mut().values[0] = 1.0;
    h.get_by_label("a.ARW").click_secondary();
    h.run_steps(3);
    h.get_by_label("Reset all edits").click();
    h.run_steps(3);
    assert_eq!(h.state().values, raw_start());

    h.get_by_label("c.ARW").click_secondary();
    h.run_steps(3);
    assert_eq!(current(&h), "c.ARW");
    h.get_by_label_contains("Reject").click();
    h.run_steps(3);
    assert_eq!(h.state().library.shown_count().0, 3);
    assert_eq!(current(&h), "d.ARW");
    choose(&mut h, "Filter");
    choose(&mut h, "Show rejected (1)");
    assert_eq!(h.state().library.shown_count().0, 4);
}

#[test]
fn similar_photos_get_a_box_and_rows_are_followed() {
    let folder = Folder::new("groups");
    // One alone, three of the same, and one alone.
    for (i, color) in [
        [200, 40, 40],
        [40, 160, 40],
        [40, 162, 40],
        [42, 160, 40],
        [40, 40, 200],
    ]
    .into_iter()
    .enumerate()
    {
        let raw = fake_raw(color, 1);
        fs::write(folder.0.join(format!("{i}.ARW")), raw).unwrap();
    }
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    assert!(h.query_by_label("5 photos").is_some());
    assert!(h.state().settings.settings.grouping == Grouping::Smart);
    let top = |h: &Harness<'_, App>, name: &str| h.get_by_label(name).rect().top();
    let choose = |h: &mut Harness<'_, App>, name: &str| {
        h.get_by_label("Group").click();
        h.run_steps(3);
        h.get_by_label(name).click();
        h.run_steps(3);
        wait_until(h, |app| !app.library.is_grouping());
        h.run_steps(3);
    };

    choose(&mut h, "No grouping");
    assert_eq!(top(&h, "0.ARW"), top(&h, "1.ARW"));
    choose(&mut h, "By similarity");
    assert!(h.state().settings.settings.grouping == Grouping::Similar);
    assert!(top(&h, "0.ARW") < top(&h, "1.ARW"));
    assert_eq!(top(&h, "1.ARW"), top(&h, "2.ARW"));
    assert!(top(&h, "3.ARW") < top(&h, "4.ARW"));
    // Down goes to the row below, also if that is shorter.
    h.get_by_label("2.ARW").click();
    for name in ["3.ARW", "4.ARW", "4.ARW"] {
        press(&mut h, Key::ArrowDown);
        assert_eq!(current(&h), name);
    }
    for name in ["3.ARW", "1.ARW", "0.ARW", "0.ARW"] {
        press(&mut h, Key::ArrowUp);
        assert_eq!(current(&h), name);
    }
    // What is left of a group is a single photo.
    for name in ["1.ARW", "2.ARW"] {
        h.get_by_label(name).click();
        press(&mut h, Key::X);
    }
    assert!(h.query_by_label("3 of 5").is_some());
    assert_eq!(top(&h, "0.ARW"), top(&h, "3.ARW"));

    // These have no date.
    choose(&mut h, "By time");
    assert_eq!(top(&h, "0.ARW"), top(&h, "3.ARW"));
    // Nothing is known about them, and those left are not similar.
    choose(&mut h, "Smart");
    assert_eq!(h.state().library.group_sizes(), [3]);
    choose(&mut h, "No grouping");
    assert!(h.state().settings.settings.grouping == Grouping::Off);
}

/// Writes pictures of what is above the photos to target.
#[test]
#[ignore]
fn library_header() {
    let long = "2026 - A long name of a folder with photos";
    for (folder, name) in [("Landscapes", "short"), (long, "long")] {
        // The panel gets at most 40 % of the window.
        for width in [440.0, 1440.0] {
            // A new one each time, as the rejected photo is remembered.
            let photos = rating_folder(&format!("header-{name}-{width}"));
            let folder = photos.0.join(folder);
            fs::create_dir(&folder).unwrap();
            for photo in ["a.ARW", "b.ARW", "c.ARW", "d.ARW"] {
                fs::rename(photos.0.join(photo), folder.join(photo)).unwrap();
            }
            let mut h = gpu_harness(None);
            h.state_mut().loader = None;
            h.set_size(vec2(width, 500.0));
            let ctx = h.ctx.clone();
            h.state_mut().open(&ctx, folder);
            wait_until(&mut h, |app| {
                app.library.loaded_count() >= 4 && !app.library.is_grouping()
            });
            h.run_steps(5);
            let count = h.get_by_label("4 photos").rect();
            let filter = h.get_by_label("Filter").rect();
            // Next to each other if there is room, or else below each other.
            let group = h.get_by_label("Group").rect();
            assert!(!count.intersects(filter) && !count.intersects(group));
            assert_eq!(count.bottom() <= filter.top(), width < 1000.0);
            let file = format!("target/header-{name}-{width}.png");
            h.render().unwrap().save(file).unwrap();

            press(&mut h, Key::X);
            assert!(h.query_by_label("3 of 4").is_some());
            let file = format!("target/header-{name}-{width}-filtered.png");
            h.render().unwrap().save(file).unwrap();
        }
    }
}

/// Writes pictures of the groups in a folder to target.
/// `RAW_FOLDER=photos cargo test folder_groups -- --ignored --nocapture`
#[test]
#[ignore]
fn folder_groups() {
    let Some(folder) = std::env::var_os("RAW_FOLDER") else {
        println!("RAW_FOLDER not set, skipped");
        return;
    };
    let cache = Folder::new("groups-cache");
    let mut h = gpu_harness(Some(cache.0.clone()));
    // Only the list matters here, not the main photo.
    h.state_mut().loader = None;
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.into());
    wait_until(&mut h, |app| app.library.loaded_count() >= 4);
    // The start of a folder often has only a few groups.
    h.state_mut().library.move_selection(33, 0);
    for grouping in Grouping::ALL {
        let start = Instant::now();
        h.state_mut().library.set_grouping(grouping);
        wait_until(&mut h, |app| !app.library.is_grouping());
        println!("{} after {:?}", grouping.name(), start.elapsed());
        println!("{:?}", h.state().library.group_sizes());
        // Later thumbnails may still be on their way.
        for _ in 0..60 {
            h.step();
            std::thread::sleep(Duration::from_millis(5));
        }
        let file = format!("target/groups-{grouping:?}.png").to_lowercase();
        h.render().unwrap().save(file).unwrap();
    }
}

#[test]
fn rejected_photos_are_moved_to_the_trash() {
    let folder = rating_folder("trash");
    // Stands in for the trash of the system.
    let trash = folder.0.join("trash");
    fs::create_dir(&trash).unwrap();
    fs::write(folder.0.join("b.JPG"), "").unwrap();
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    let choose = |h: &mut Harness<'_, App>, name: &str| {
        h.get_by_label(name).click();
        h.run_steps(3);
    };
    let names = |folder: &PathBuf| {
        let files = fs::read_dir(folder).unwrap().flatten();
        let mut names: Vec<_> = files.map(|file| crate::file_name(&file.path())).collect();
        names.sort();
        names
    };

    press(&mut h, Key::Num4);
    press(&mut h, Key::X);
    choose(&mut h, "d.ARW");
    press(&mut h, Key::X);
    choose(&mut h, "Filter");
    choose(&mut h, "Show rejected (2)");
    press(&mut h, Key::Escape);
    // The open photo is among them, and has edits that are not saved yet.
    choose(&mut h, "b.ARW");
    h.state_mut().values[0] = 1.0;

    choose(&mut h, "Filter");
    choose(&mut h, "Move rejected to trash…");
    // Nothing happens without a confirmation, and keys do nothing meanwhile.
    press(&mut h, Key::Num1);
    assert_eq!(crate::sidecar::load_mark(&folder.0.join("b.ARW")).stars, 0);
    choose(&mut h, "Cancel");
    assert_eq!(names(&trash).len(), 0);
    assert_eq!(h.state().library.photo_count(), 4);

    choose(&mut h, "Filter");
    choose(&mut h, "Move rejected to trash…");
    choose(&mut h, "Move to trash");
    wait_until(&mut h, |app| app.library.photo_count() == 2);
    assert_eq!(current(&h), "c.ARW");
    assert_eq!(h.state().values, raw_start());
    // Undo skips what is gone, and finds the right photo.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(current(&h), "a.ARW");
    eframe::App::on_exit(h.state_mut(), None);
    drop(h);
    assert_eq!(names(&folder.0), ["a.ARW", "b.JPG", "c.ARW", "trash"]);
    let moved = [
        "b.ARW",
        "b.ARW.rawpower.json",
        "d.ARW",
        "d.ARW.rawpower.json",
    ];
    assert_eq!(names(&trash), moved);
    assert_eq!(
        crate::sidecar::load(&trash.join("b.ARW")).unwrap().values[0],
        1.0
    );
}

#[test]
fn variants_are_edited_rated_and_trashed_on_their_own() {
    let folder = rating_folder("variants");
    let trash = folder.0.join("trash");
    fs::create_dir(&trash).unwrap();
    let path = |name: &str| folder.0.join(name);
    let choose = |h: &mut Harness<'_, App>, name: &str| {
        h.get_by_label(name).click();
        h.run_steps(3);
    };
    let create = |h: &mut Harness<'_, App>, name: &str| {
        h.get_by_label(name).click_secondary();
        h.run_steps(3);
        h.get_by_label("Create variant").click();
        h.run_steps(3);
    };
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    wait_until(&mut h, |app| !app.library.is_grouping());
    choose(&mut h, "b.ARW");
    h.state_mut().library.rate(4);
    choose(&mut h, "b.ARW");
    h.state_mut().values[0] = 1.0;

    // It starts with the same edits and stars, and is opened.
    create(&mut h, "b.ARW");
    assert_eq!(current(&h), "b.ARW (Variant 1)");
    assert_eq!(h.state().values[0], 1.0);
    // Nothing has to be compared again.
    assert!(!h.state().library.is_grouping());
    assert_eq!(h.state().library.group_sizes(), [5]);
    h.state_mut().values[0] = 2.0;
    // Variants of variants are not different from others.
    create(&mut h, "b.ARW (Variant 1)");
    assert_eq!(current(&h), "b.ARW (Variant 2)");
    assert_eq!(h.state().values[0], 2.0);
    let shown = h.state().library.shown_paths();
    let shown: Vec<_> = shown.iter().map(|path| crate::file_name(path)).collect();
    let expected = [
        "a.ARW",
        "b.ARW",
        "b.ARW (Variant 1)",
        "b.ARW (Variant 2)",
        "c.ARW",
        "d.ARW",
    ];
    assert_eq!(shown, expected);
    // Pasting to all does not make the variants the same.
    let scopes = h.state().library.paste_scopes(&path("b.ARW"));
    assert_eq!(scopes.last().unwrap().1.len(), 3);
    // Without any edits and stars, it is still there after a restart.
    h.state_mut().reset_edits();
    h.state_mut().library.rate(0);
    h.run_steps(3);
    eframe::App::on_exit(h.state_mut(), None);
    drop(h);
    // This one has lost its photo.
    fs::write(path("x.ARW.variant-1.rawpower.json"), "{}").unwrap();

    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    assert_eq!(h.state().library.photo_count(), 6);
    let first = path("b.ARW.variant-1");
    let second = path("b.ARW.variant-2");
    assert_eq!(crate::sidecar::load(&path("b.ARW")).unwrap().values[0], 1.0);
    assert_eq!(crate::sidecar::load(&first).unwrap().values[0], 2.0);
    assert_eq!(crate::sidecar::load_mark(&first).stars, 4);
    assert_eq!(
        crate::sidecar::load(&second).unwrap(),
        crate::sidecar::Edits::new(&second)
    );
    assert_eq!(crate::sidecar::load_mark(&second).stars, 0);

    // The photo stays as long as one of its variants does.
    let reject = |h: &mut Harness<'_, App>, name: &str| {
        choose(h, name);
        h.state_mut().library.toggle_rejected();
        h.run_steps(3);
    };
    let empty_trash = |h: &mut Harness<'_, App>| {
        choose(h, "Filter");
        choose(h, "Move rejected to trash…");
        h.run_steps(3);
    };
    reject(&mut h, "b.ARW");
    empty_trash(&mut h);
    h.get_by_label("No photo can be moved to the trash");
    choose(&mut h, "Cancel");
    reject(&mut h, "b.ARW (Variant 2)");
    empty_trash(&mut h);
    h.get_by_label("Move 1 rejected photo to the trash?");
    h.get_by_label("1 rejected photo stays, as you keep a variant of it.");
    choose(&mut h, "Move to trash");
    wait_until(&mut h, |app| app.library.photo_count() == 5);
    assert!(path("b.ARW").exists() && !crate::sidecar::sidecar(&second).exists());
    assert!(trash.join("b.ARW.variant-2.rawpower.json").exists());

    reject(&mut h, "b.ARW (Variant 1)");
    empty_trash(&mut h);
    choose(&mut h, "Move to trash");
    wait_until(&mut h, |app| app.library.photo_count() == 3);
    assert!(h.state().warning.is_none());
    assert!(!path("b.ARW").exists() && !crate::sidecar::sidecar(&first).exists());
    assert!(trash.join("b.ARW").exists());
}

/// Also writes a picture of the list to target.
#[test]
#[ignore]
fn variants_have_the_pixels_of_their_photo() {
    let folder = Folder::new("variant-pixels");
    let image = image::RgbImage::from_pixel(600, 400, image::Rgb([100, 60, 60]));
    image.save(folder.0.join("a.jpg")).unwrap();
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    h.state_mut().library.rate(5);
    h.get_by_label("a.jpg").click_secondary();
    h.run_steps(3);
    h.get_by_label("Create variant").click();
    h.run_steps(3);
    assert_eq!(current(&h), "a.jpg (Variant 1)");
    h.state_mut().values[0] = 1.0;
    let file = export(&mut h, Options::default(), "a-variant-1.jpg");
    assert_eq!((file.width(), file.height()), (600, 400));
    assert!(file.to_rgb8().get_pixel(300, 200)[0] > 110);
    wait_until(&mut h, |app| {
        let loader = app.loader.as_ref().unwrap();
        loader.is_complete(app.current.as_ref().unwrap()) && app.library.loaded_count() == 2
    });
    h.state_mut().library.toggle_rejected();
    h.get_by_label("Filter").click();
    h.run_steps(3);
    h.get_by_label("Show rejected (1)").click();
    h.run_steps(3);
    h.key_press(Key::Escape);
    wait_until(&mut h, |app| app.library.loaded_count() == 2);
    h.run_steps(20);
    h.render().unwrap().save("target/variants.png").unwrap();
}

#[test]
fn photos_that_cannot_be_trashed_stay() {
    // Without the folder that stands in for the trash.
    let folder = rating_folder("no-trash");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    press(&mut h, Key::X);
    h.get_by_label("Filter").click();
    h.run_steps(3);
    h.get_by_label("Move rejected to trash…").click();
    h.run_steps(3);
    h.get_by_label("Move to trash").click();
    wait_until(&mut h, |app| app.warning.is_some());
    assert_eq!(h.state().library.photo_count(), 4);
    assert!(folder.0.join("a.ARW").exists());
}

/// A photo with a differently coloured quarter in each corner:
/// red, green / blue, 18 % grey.
fn test_photo(orientation: Orientation) -> Photo {
    let (width, height) = (600, 400);
    let pixels = (0..width * height)
        .map(|i| match (i % width < width / 2, i / width < height / 2) {
            (true, true) => [0.5, 0.0, 0.0],
            (false, true) => [0.0, 0.5, 0.0],
            (true, false) => [0.0, 0.0, 0.5],
            (false, false) => [0.18; 3],
        })
        .collect();
    Photo {
        width,
        height,
        pixels,
        orientation,
        curve: DEFAULT_CURVE,
        has_curve: false,
        is_raw: false,
        kelvin: None,
        can_denoise: Ok(()),
        lens: Err(""),
        to_camera: IDENTITY,
    }
}

fn gpu_harness(cache: Option<PathBuf>) -> Harness<'static, App> {
    Harness::builder()
        .with_size(SIZE)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .wgpu()
        .build_eframe(|cc| {
            theme::apply(&cc.egui_ctx, Look::default());
            App::new(&cc.egui_ctx, cc.wgpu_render_state.as_ref(), cache)
        })
}

/// Opens a folder with one file, and replaces the photo in it.
fn gpu_app(photo: &Photo) -> Harness<'static, App> {
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let id = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let folder = Folder::new(&format!("gpu{id}"));
    let file = folder.0.join("test.arw");
    fs::write(&file, fake_raw([90, 90, 90], 1)).unwrap();

    let mut h = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .wgpu()
        .build_eframe(|cc| {
            theme::apply(&cc.egui_ctx, Look::default());
            App::new(&cc.egui_ctx, cc.wgpu_render_state.as_ref(), None)
        });
    // Not with another renderer, which would have its own LUTs.
    let renderer = h.state().renderer.clone().unwrap();
    let photo = renderer.upload(photo).unwrap();
    let ctx = h.ctx.clone();
    let loader = h.state_mut().loader.as_mut().unwrap();
    loader.insert(file, photo);
    h.state_mut().open(&ctx, folder.0.clone());
    wait_until(&mut h, |app| app.library.loaded_count() == 1);
    h.run();
    h
}

/// The main view, below the toolbar.
fn canvas(h: &Harness<'_, App>) -> Rect {
    let top = h.get_by_label("Compare").rect().bottom() + 9.0;
    let right = track(h, "Exposure").right() + 14.0 + 12.0 + 1.0 + RAIL_WIDTH - WIDTH;
    Rect::from_min_max(pos2(312.0, top), pos2(right - 2.0, SIZE.y))
}

/// Colour at a position given as a fraction of the main view.
fn pixel(h: &mut Harness<'_, App>, x: f32, y: f32) -> [u8; 3] {
    let image = h.render().unwrap();
    let at = canvas(h).lerp_inside(vec2(x, y));
    let at = image.get_pixel(at.x as u32, at.y as u32).0;
    [at[0], at[1], at[2]]
}

/// The grey of `test_photo` on the screen: only the tone curve is applied.
fn shown_grey() -> u8 {
    let grey = 1.055 * DEFAULT_CURVE.apply(0.18).powf(1.0 / 2.4) - 0.055;
    (grey * 255.0).round() as u8
}

/// Needs a GPU, like the tests below: `cargo test -- --ignored`
#[test]
#[ignore]
fn neutral_photo_is_shown_unchanged_and_upright() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let [r, g, b] = pixel(&mut h, 0.6, 0.6);
    let grey = shown_grey();
    assert!((160..190).contains(&grey));
    assert!(
        [r, g, b].iter().all(|c| c.abs_diff(grey) <= 1),
        "{r} {g} {b}"
    );
    assert!(pixel(&mut h, 0.4, 0.4)[0] > 150);
    assert!(pixel(&mut h, 0.6, 0.4)[1] > 150);
    assert!(pixel(&mut h, 0.4, 0.6)[2] > 150);
}

#[test]
#[ignore]
fn previews_keep_the_look_of_the_camera() {
    let mut renderer = None;
    let mut h = Harness::builder()
        .with_size(SIZE)
        .with_step_dt(1.0 / 60.0)
        .with_max_steps(120)
        .wgpu()
        .build_eframe(|cc| {
            theme::apply(&cc.egui_ctx, Look::default());
            renderer = cc.wgpu_render_state.as_ref().map(Renderer::new);
            App::new(&cc.egui_ctx, cc.wgpu_render_state.as_ref(), None)
        });
    let folder = Folder::new("preview-look");
    let file = folder.0.join("a.ARW");
    fs::write(&file, fake_raw([0; 3], 1)).unwrap();
    let colors = [[0, 0, 0], [30, 90, 200], [240, 130, 10], [255, 255, 255]];
    let image = image::RgbaImage::from_fn(600, 400, |x, y| {
        let [r, g, b] = colors[(x / 300 + y / 200 * 2) as usize];
        image::Rgba([r, g, b, 255])
    });
    let photo = renderer.unwrap().upload_preview(&preview(image));
    h.state_mut().loader.as_mut().unwrap().insert(file, photo);
    open_photos(&mut h, &folder);
    h.run();
    for (i, color) in colors.into_iter().enumerate() {
        let (x, y) = ([0.4, 0.6][i % 2], [0.4, 0.6][i / 2]);
        let shown = pixel(&mut h, x, y);
        let same = shown.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 1);
        assert!(same, "{shown:?} {color:?}");
    }
}

#[test]
#[ignore]
fn jpegs_look_like_in_other_apps() {
    let folder = Folder::new("jpeg-look");
    let colors = [[0, 0, 0], [30, 90, 200], [240, 130, 10], [255, 255, 255]];
    let image = image::RgbImage::from_fn(600, 400, |x, y| {
        image::Rgb(colors[(x / 300 + y / 200 * 2) as usize])
    });
    image.save(folder.0.join("a.jpg")).unwrap();
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    let file = folder.0.join("a.jpg");
    wait_until(&mut h, |app| {
        app.loader.as_ref().unwrap().is_complete(&file)
    });
    h.run();
    for (i, color) in colors.into_iter().enumerate() {
        let (x, y) = ([0.4, 0.6][i % 2], [0.4, 0.6][i / 2]);
        let shown = pixel(&mut h, x, y);
        // JPEGs are not exact.
        let same = shown.iter().zip(color).all(|(a, b)| a.abs_diff(b) <= 4);
        assert!(same, "{shown:?} {color:?}");
    }
}

/// Compares the preview in a RAW file, which the camera made, with the photo:
/// `RAW_FILE=photo.arw cargo test preview_colors -- --ignored --nocapture`
#[test]
#[ignore]
fn preview_colors() {
    let Some(path) = std::env::var_os("RAW_FILE") else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let saturation = |pixels: &mut dyn Iterator<Item = [f32; 3]>| {
        let (mut sum, mut count) = (0.0, 0);
        for pixel in pixels {
            let high = pixel.into_iter().fold(0.0, f32::max);
            let low = pixel.into_iter().fold(1.0, f32::min);
            sum += f64::from(high - low);
            count += 1;
        }
        sum / f64::from(count)
    };
    let photo = raw::load(path.as_ref()).unwrap();
    let shown = |v: f32| photo.curve.apply(v).min(1.0).powf(1.0 / 2.2);
    let mut pixels = photo.pixels.iter().step_by(97).map(|p| p.map(shown));
    let preview = crate::preview::thumbnail(path.as_ref()).unwrap();
    let mut preview = preview.pixels().map(|p| p.0.map(|v| f32::from(v) / 255.0));
    println!(
        "mean saturation: photo {:.4}, preview {:.4}",
        saturation(&mut pixels),
        saturation(&mut preview)
    );
}

#[test]
#[ignore]
fn portrait_photos_are_rotated() {
    // Turned counter-clockwise: the green top right corner becomes top left.
    let mut h = gpu_app(&test_photo(Orientation::Rotate270));
    assert!(pixel(&mut h, 0.4, 0.4)[1] > 150);
    assert!(pixel(&mut h, 0.4, 0.6)[0] > 150);
    // Turned clockwise: the blue bottom left corner becomes top left.
    let mut h = gpu_app(&test_photo(Orientation::Rotate90));
    assert!(pixel(&mut h, 0.4, 0.4)[2] > 150);
    assert!(pixel(&mut h, 0.6, 0.4)[0] > 150);
}

/// Grey ramp from black to white; returns the shown brightness along it.
fn ramp(edit: impl Fn(&mut App)) -> Vec<u8> {
    let exact = exact_ramp(edit).into_iter();
    exact.map(|value| value.round() as u8).collect()
}

/// The average of many rows, as there is fine noise.
fn exact_ramp(edit: impl Fn(&mut App)) -> Vec<f32> {
    let photo = Photo {
        width: 1024,
        height: 64,
        pixels: (0..1024 * 64)
            .map(|i| [((i % 1024) as f32 / 1023.0).powf(2.2); 3])
            .collect(),
        orientation: Orientation::Normal,
        curve: DEFAULT_CURVE,
        has_curve: false,
        is_raw: false,
        kelvin: None,
        can_denoise: Ok(()),
        lens: Err(""),
        to_camera: IDENTITY,
    };
    let mut h = gpu_app(&photo);
    edit(h.state_mut());
    h.run();
    let image = h.render().unwrap();
    let canvas = canvas(&h).shrink(20.0);
    let y = canvas.center().y as u32;
    (canvas.left() as u32..canvas.right() as u32)
        .map(|x| {
            let rows = (y - 15..y + 15).map(|y| f32::from(image.get_pixel(x, y).0[0]));
            rows.sum::<f32>() / 30.0
        })
        .collect()
}

#[test]
#[ignore]
fn sliders_affect_the_right_tones() {
    let base = ramp(|_| {});
    // The same tones, however wide the photo is.
    let at = |part: usize| base.len() * part / 6;
    let (dark, middle, bright) = (at(1), at(3), at(5));

    let exposed = ramp(|a| a.values[0] = 1.0);
    assert!(exposed[dark] > base[dark] && exposed[middle] > base[middle]);

    let contrast = ramp(|a| a.values[2] = 60.0);
    assert!(contrast[dark] < base[dark] && contrast[bright] > base[bright]);

    let brightness = ramp(|a| a.values[1] = 60.0);
    assert!(brightness[middle] > base[middle] + 20);
    assert!(brightness.last().unwrap().abs_diff(*base.last().unwrap()) <= 2);

    let highlights = ramp(|a| a.values[3] = -80.0);
    assert_eq!(highlights[dark], base[dark]);
    assert!(highlights[bright] < base[bright]);

    let shadows = ramp(|a| a.values[4] = 80.0);
    assert!(shadows[dark] > base[dark]);
    assert_eq!(shadows[bright], base[bright]);

    let whites = ramp(|a| a.values[9] = -80.0);
    assert_eq!(whites[dark], base[dark]);
    assert!(whites[bright] < base[bright]);

    let blacks = ramp(|a| a.values[10] = 80.0);
    assert!(blacks[dark] > base[dark]);
    assert_eq!(blacks[bright], base[bright]);
}

#[test]
#[ignore]
fn extreme_settings_never_invert_tones() {
    for (contrast, highlights, shadows) in [
        (0.0, -100.0, 100.0),
        (0.0, 100.0, -100.0),
        (-100.0, -100.0, 100.0),
        (100.0, 100.0, -100.0),
    ] {
        let tones = exact_ramp(|a| {
            // The opposite directions, where they squeeze the tones most.
            a.values[9] = highlights;
            a.values[10] = shadows;
            a.values[2] = contrast;
            a.values[3] = highlights;
            a.values[4] = shadows;
        });
        assert!(
            tones.is_sorted_by(|a, b| b - a > -0.4),
            "{contrast} {highlights} {shadows}: {tones:?}"
        );
    }
}

#[test]
#[ignore]
fn color_tools_change_colors_but_not_brightness_of_grey() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    // Red has no green or blue; removing the saturation adds them.
    h.state_mut().values[8] = -100.0;
    h.run();
    let [r, g, b] = pixel(&mut h, 0.4, 0.4);
    assert!(r.abs_diff(g) <= 1 && r.abs_diff(b) <= 1, "{r} {g} {b}");
    let [r, g, b] = pixel(&mut h, 0.6, 0.6);
    assert!([r, g, b].iter().all(|c| c.abs_diff(shown_grey()) <= 1));

    h.state_mut().values = UNEDITED;
    h.state_mut().values[5] = 50.0;
    h.run();
    let [r, _, b] = pixel(&mut h, 0.6, 0.6);
    assert!(r > shown_grey() && b < shown_grey(), "warmer: {r} {b}");
}

#[test]
#[ignore]
fn tone_curves_change_the_tones_on_the_screen() {
    let renderer = renderer();
    let curve = |points: &[[f64; 2]]| Curve::from_points(points).unwrap();
    // Shows red, green, blue and grey.
    let photo = renderer.upload(&test_photo(Orientation::Normal)).unwrap();
    let parts = |values: &Values| {
        let picture = renderer
            .export(&photo, FULL, uncropped, &(*values).into())
            .unwrap();
        [(150, 100), (450, 100), (150, 300), (450, 300)]
            .map(|(x, y): (usize, usize)| picture.pixels[y * picture.width + x])
    };
    let close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.004);
    let before = parts(&UNEDITED);
    let grey = f64::from(before[3][0]) * 100.0;

    // The grey becomes exactly what the graph says.
    let mut values = UNEDITED;
    values.curves[0] = curve(&[[0.0, 0.0], [grey, 40.0], [100.0, 100.0]]);
    assert!(close(parts(&values)[3], [0.4; 3]), "{:?}", parts(&values));
    // Black and white can be moved, too; pure colors keep their hue.
    values.curves[0] = curve(&[[0.0, 20.0], [100.0, 20.0]]);
    assert!(parts(&values).iter().all(|part| close(*part, [0.2; 3])));
    values.curves[0] = curve(&[[0.0, 100.0], [100.0, 0.0]]);
    let inverted = before[3].map(|value| 1.0 - value);
    assert!(close(parts(&values)[3], inverted));

    // Only the blue part of all colors.
    values = UNEDITED;
    values.curves[3] = curve(&[[0.0, 50.0], [100.0, 50.0]]);
    for (after, [r, g, _]) in parts(&values).into_iter().zip(before) {
        assert!(close(after, [r, g, 0.5]), "{after:?}");
    }

    // An almost straight line changes almost nothing.
    values = UNEDITED;
    values.curves[1] = curve(&[[0.0, 0.0], [100.0, 99.9]]);
    for (after, before) in parts(&values).into_iter().zip(before) {
        assert!(close(after, before), "{after:?} {before:?}");
    }
}

#[test]
#[ignore]
fn color_mixer_changes_only_its_color() {
    const BLUE: usize = MIXER + 5 * 3;
    // The red, green, blue and grey part of the photo.
    let parts = |h: &mut Harness<'_, App>| {
        [(0.4, 0.4), (0.6, 0.4), (0.4, 0.6), (0.6, 0.6)].map(|(x, y)| pixel(h, x, y))
    };
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let before = parts(&mut h);
    let sum = |color: [u8; 3]| color.into_iter().map(u32::from).sum::<u32>();
    for (setting, value) in [
        (0, -100.0),
        (0, 100.0),
        (1, -100.0),
        (2, -100.0),
        (2, 100.0),
    ] {
        h.state_mut().values = UNEDITED;
        h.state_mut().values[BLUE + setting] = value;
        h.run();
        let after = parts(&mut h);
        for i in [0, 1, 3] {
            assert_eq!(after[i], before[i], "{setting} {value}");
        }
        let [r, g, b] = after[2];
        match (setting, value > 0.0) {
            (0, false) => assert!(g > before[2][1] + 20, "towards aqua: {after:?}"),
            (0, true) => assert!(r > before[2][0] + 20, "towards purple: {after:?}"),
            (1, _) => assert!(r.abs_diff(g) <= 1 && g.abs_diff(b) <= 1, "{after:?}"),
            (_, false) => assert!(sum(after[2]) + 20 < sum(before[2]), "{after:?}"),
            (_, true) => assert!(sum(after[2]) > sum(before[2]) + 10, "{after:?}"),
        }
    }

    // Grey stays, whatever happens to the colors.
    h.state_mut().values[MIXER..SHARPENING].fill(100.0);
    h.run();
    assert_eq!(parts(&mut h)[3], before[3]);

    // The lightness also works in black and white.
    let mut gray = |lightness: f64| {
        h.state_mut().values = UNEDITED;
        h.state_mut().values[8] = -100.0;
        h.state_mut().values[BLUE + 2] = lightness;
        h.run();
        parts(&mut h)[2]
    };
    let (dark, bright) = (gray(-100.0), gray(100.0));
    assert!(bright[0] > dark[0] + 20, "{dark:?} {bright:?}");
    assert!(bright[0].abs_diff(bright[2]) <= 1, "{bright:?}");
}

/// All hues side by side, with the opposite changes for neighboring colors.
#[test]
#[ignore]
fn color_mixer_has_no_visible_edges() {
    let photo = Photo {
        width: 1024,
        height: 64,
        pixels: (0..1024 * 64)
            .map(|i| {
                let turn = (i % 1024) as f32 / 1024.0;
                [0.0, 2.0, 1.0].map(|shift| {
                    let wave = (std::f32::consts::TAU * (turn + shift / 3.0)).cos();
                    0.2 + 0.07 * wave
                })
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let mut h = gpu_app(&photo);
    for setting in 0..3 {
        for sign in [-100.0, 100.0] {
            h.state_mut().values = UNEDITED;
            for color in 0..8 {
                let sign = if color % 2 == 0 { sign } else { -sign };
                h.state_mut().values[MIXER + 3 * color + setting] = sign;
            }
            h.run();
            let image = h.render().unwrap();
            let canvas = canvas(&h).shrink(20.0);
            let y = canvas.center().y as u32;
            for x in canvas.left() as u32..canvas.right() as u32 {
                let (a, b) = (image.get_pixel(x, y).0, image.get_pixel(x + 1, y).0);
                let step = a.iter().zip(b).map(|(a, b)| a.abs_diff(b)).max().unwrap();
                assert!(step <= 8, "{setting} {sign} at {x}: {a:?} {b:?}");
            }
        }
    }
}

#[test]
#[ignore]
fn black_and_white_is_controlled_by_filter_and_sliders() {
    let renderer = renderer();
    let photo = test_photo(Orientation::Normal);
    let parts = |edits: &[(usize, f64)]| {
        let pixels = developed(&renderer, &photo, FULL, edits);
        PARTS.map(|(x, y)| pixels(x, y))
    };
    let gray = |edits: &[(usize, f64)]| {
        let edits = [&[(BLACK_WHITE, 1.0)], edits].concat();
        parts(&edits).map(|[r, g, b]| {
            assert!((r - g).abs() < 1e-3 && (g - b).abs() < 1e-3, "{r} {g} {b}");
            g
        })
    };
    let color = parts(&[]);
    let close = |a: f32, b: f32| (a - b).abs() < 2e-3;
    // Without a filter, it is the same as without saturation.
    let plain = gray(&[]);
    let pale = parts(&[(8, -100.0)]);
    assert!((0..4).all(|i| close(plain[i], pale[i][1])), "{plain:?}");
    // Vibrance and saturation do not matter.
    assert_eq!(gray(&[(7, 80.0), (8, -100.0)]), plain);

    for filter in 0..6 {
        let filtered = gray(&[(FILTER, f64::from(filter))]);
        assert!(close(filtered[3], color[3][1]), "{filter}: {filtered:?}");
        // Red, green and blue become brightest behind their own filter.
        if let Some(own) = [3, 4, 5].iter().position(|f| *f == filter) {
            let brighter = (0..3).all(|i| i == own || filtered[i] < filtered[own]);
            assert!(brighter && filtered[own] > plain[own], "{filtered:?}");
        }
    }

    // Red, green and blue in the mixer.
    for (part, slider) in [0, 3, 5].into_iter().enumerate() {
        let changed = |value: f64| gray(&[(BRIGHTNESSES + slider, value)]);
        let (dark, bright) = (changed(-100.0), changed(100.0));
        assert!(dark[part] < plain[part] - 0.05, "{dark:?} {plain:?}");
        assert!(bright[part] > plain[part] + 0.05, "{bright:?} {plain:?}");
        for other in (0..4).filter(|other| *other != part) {
            assert!(close(dark[other], plain[other]), "{slider}: {dark:?}");
            assert!(close(bright[other], plain[other]), "{slider}: {bright:?}");
        }
    }

    // While it is off, the rest does nothing.
    let mut off = vec![(FILTER, 3.0)];
    off.extend((0..8).map(|i| (BRIGHTNESSES + i, 100.0)));
    assert_eq!(parts(&off), color);
}

/// All hues side by side, with the opposite changes for neighboring colors.
#[test]
#[ignore]
fn black_and_white_has_no_visible_edges() {
    let renderer = renderer();
    let photo = Photo {
        pixels: (0..600 * 400)
            .map(|i| {
                let turn = (i % 600) as f32 / 600.0;
                [0.0, 2.0, 1.0].map(|shift| {
                    let wave = (std::f32::consts::TAU * (turn + shift / 3.0)).cos();
                    0.2 + 0.07 * wave
                })
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    for sign in [-100.0, 100.0] {
        let mut edits = vec![(BLACK_WHITE, 1.0)];
        edits.extend((0..8).map(|i| (BRIGHTNESSES + i, if i % 2 == 0 { sign } else { -sign })));
        let pixels = developed(&renderer, &photo, FULL, &edits);
        for x in 1..600 {
            let step = (pixels(x, 200)[0] - pixels(x - 1, 200)[0]).abs();
            assert!(step < 0.04, "{sign} at {x}: {step}");
        }
    }
}

/// Settings of the color grading: hue, strength and lightness of a wheel.
fn graded(wheel: usize, [hue, strength, lightness]: [f64; 3]) -> [(usize, f64); 3] {
    let first = GRADING + 3 * wheel;
    [(first, hue), (first + 1, strength), (first + 2, lightness)]
}

const BLENDING: usize = GRADING + 12;
const BALANCE: usize = GRADING + 13;

/// Dark at the left, bright at the right, with the same steps for the eye.
fn gray_ramp() -> Photo {
    // The tones on the screen, without the curve of the camera.
    grey_photo(|x, _| DEFAULT_CURVE.invert((x as f32 / 599.0).powf(2.2)))
}

#[test]
#[ignore]
fn color_grading_tints_its_tones() {
    let renderer = renderer();
    let photo = gray_ramp();
    let row = |edits: &[(usize, f64)]| {
        let pixels = developed(&renderer, &photo, FULL, edits);
        [60, 180, 300, 420, 540].map(|x| pixels(x, 200))
    };
    // How much more red than blue there is.
    let warmth = |edits: &[(usize, f64)]| row(edits).map(|[r, _, b]| r - b);
    let orange = [60.0, 80.0, 0.0];
    assert!(warmth(&[]).iter().all(|warmth| warmth.abs() < 1e-3));

    let shadows = warmth(&graded(0, orange));
    assert!(shadows[0] > 0.02 && shadows[1] > 0.05, "{shadows:?}");
    assert!(shadows[3].abs() < 1e-3 && shadows[4].abs() < 1e-3);
    let midtones = warmth(&graded(1, orange));
    assert!(midtones[2] > 0.1, "{midtones:?}");
    // Nearly nothing at both ends.
    for end in [midtones[0], midtones[4]] {
        assert!((-1e-3..0.1 * midtones[2]).contains(&end), "{midtones:?}");
    }
    let highlights = warmth(&graded(2, orange));
    assert!(highlights[0].abs() < 1e-3 && highlights[1].abs() < 1e-3);
    assert!(highlights[3] > 0.05 && highlights[4] > 0.05);

    // The same color for all ranges is the one for the whole photo.
    let blue = [230.0, 60.0, 30.0];
    let whole = row(&graded(3, blue));
    let ranges = row(&[graded(0, blue), graded(1, blue), graded(2, blue)].concat());
    for (a, b) in whole.as_flattened().iter().zip(ranges.as_flattened()) {
        assert!((a - b).abs() < 2e-3, "{whole:?} {ranges:?}");
    }

    // Blending and balance change how far the shadows reach.
    let reach = |setting: usize, value: f64| {
        let edits = [&graded(0, orange)[..], &[(setting, value)]].concat();
        warmth(&edits)[2]
    };
    let usual = shadows[2];
    assert!(reach(BLENDING, -100.0) < usual && reach(BLENDING, 100.0) > usual);
    assert!(reach(BALANCE, 100.0) < usual && reach(BALANCE, -100.0) > usual);
    // Alone, they do nothing.
    assert_eq!(row(&[(BLENDING, 50.0), (BALANCE, 50.0)]), row(&[]));

    // Black and white photos are tinted as well.
    let edits = [&graded(3, orange)[..], &[(BLACK_WHITE, 1.0)]].concat();
    assert!(warmth(&edits)[2] > 0.1);
}

#[test]
#[ignore]
fn color_grading_never_inverts_tones() {
    let renderer = renderer();
    let photo = renderer.upload(&gray_ramp()).unwrap();
    for lights in 0..27 {
        // All combinations of darker, unchanged and brighter.
        let light = |wheel: u32| f64::from(lights / 3_i32.pow(wheel) % 3 - 1) * 100.0;
        for blending in [-100.0, 0.0, 100.0] {
            for balance in [-100.0, 0.0, 100.0] {
                let mut values = UNEDITED;
                (values[BLENDING], values[BALANCE]) = (blending, balance);
                for (wheel, hue) in [(0, 230.0), (1, 140.0), (2, 60.0)] {
                    for (i, value) in graded(wheel, [hue, 50.0, light(wheel as u32)]) {
                        values[i] = value;
                    }
                }
                let row = &develop(&renderer, &photo, &values.into())[..600];
                let tones: Vec<f32> = row
                    .iter()
                    .map(|[r, g, b]| {
                        let linear = [r, g, b].map(|value| value.powf(2.2));
                        0.2126 * linear[0] + 0.7152 * linear[1] + 0.0722 * linear[2]
                    })
                    .collect();
                for (x, pair) in tones.windows(2).enumerate() {
                    let step = pair[1] - pair[0];
                    // Very bright colors are cut off at the end, one after the other.
                    let least = if x > 480 { -0.002 } else { -1e-4 };
                    assert!(
                        step > least && step < 0.03,
                        "{lights} {blending} {balance} at {x}: {step}"
                    );
                }
            }
        }
    }
}

/// Noise in a pale sky must not turn into bright and dark spots.
#[test]
#[ignore]
fn black_and_white_keeps_pale_areas_smooth() {
    let renderer = renderer();
    let mut state = 1_u32;
    let mut noise = || {
        state = state.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (state >> 16) as f32 / 65_535.0 - 0.5
    };
    let photo = Photo {
        pixels: (0..600 * 400)
            .map(|_| [0.40, 0.55, 0.75].map(|light| light * (1.0 + 0.1 * noise())))
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let spread = |edits: &[(usize, f64)]| {
        let edits = [&[(BLACK_WHITE, 1.0)], edits].concat();
        let pixels = developed(&renderer, &photo, FULL, &edits);
        let tones: Vec<f32> = (0..20_000)
            .map(|i| pixels(200 + i % 200, 100 + i / 200)[0])
            .collect();
        let mean = tones.iter().sum::<f32>() / tones.len() as f32;
        let squares = tones.iter().map(|tone| (tone - mean).powi(2));
        (squares.sum::<f32>() / tones.len() as f32).sqrt() / mean
    };
    let plain = spread(&[]);
    let red = spread(&[(FILTER, 3.0)]);
    let dark = spread(&[(BRIGHTNESSES + 4, -100.0), (BRIGHTNESSES + 5, -100.0)]);
    println!("no filter {plain}, red filter {red}, dark blue {dark}");
    assert!(red < 2.5 * plain, "{red} {plain}");
    assert!(dark < 4.0 * plain, "{dark} {plain}");
}

/// Exports with these color edits, and returns a function for its pixels.
fn with_color_edits(
    renderer: &Renderer,
    photo: &Photo,
    exposure: f64,
    edits: &[ColorEdit],
) -> impl Fn(usize, usize) -> [f32; 3] + use<> {
    let mut values = UNEDITED;
    values[0] = exposure;
    for edit in edits {
        values.color_edits.add(*edit).unwrap();
    }
    let photo = renderer.upload(photo).unwrap();
    let picture = renderer
        .export(&photo, FULL, uncropped, &values.into())
        .unwrap();
    move |x, y| picture.pixels[y * picture.width + x]
}

/// Places in the red, green, blue and grey part of `test_photo`.
const PARTS: [(usize, usize); 4] = [(150, 100), (450, 100), (150, 300), (450, 300)];

#[test]
#[ignore]
fn color_edits_change_only_their_colors() {
    let renderer = renderer();
    let photo = test_photo(Orientation::Normal);
    let parts = |exposure: f64, edits: &[ColorEdit]| {
        let pixels = with_color_edits(&renderer, &photo, exposure, edits);
        PARTS.map(|(x, y)| pixels(x, y))
    };
    let same = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 2e-3);
    let blue = ColorEdit::around([0.0, 0.0, 0.5]);
    let edits = [
        ColorEdit {
            hue_shift: -30.0,
            ..blue
        },
        ColorEdit {
            saturation_shift: -100.0,
            ..blue
        },
        ColorEdit {
            lightness: -100.0,
            ..blue
        },
    ];
    for exposure in [-3.0, 0.0, 2.0] {
        let before = parts(exposure, &[]);
        for edit in &edits {
            let after = parts(exposure, &[*edit]);
            for i in [0, 1, 3] {
                assert!(same(after[i], before[i]), "{exposure} {edit:?}: {after:?}");
            }
            assert!(!same(after[2], before[2]), "{exposure} {edit:?}: {after:?}");
            // The opposite.
            let inverted = ColorEdit {
                inverted: true,
                ..*edit
            };
            let after = parts(exposure, &[inverted]);
            assert!(same(after[2], before[2]), "{inverted:?}: {after:?}");
            assert!(!same(after[0], before[0]), "{inverted:?}: {after:?}");
            let off = ColorEdit {
                enabled: false,
                ..*edit
            };
            assert_eq!(parts(exposure, &[off]), before);
        }
    }

    let before = parts(0.0, &[]);
    let [r, g, b] = parts(0.0, &edits[..1])[2];
    assert!(g > before[2][1] + 0.1, "towards aqua: {:?}", [r, g, b]);
    let [r, g, b] = parts(0.0, &edits[1..2])[2];
    assert!((r - g).abs() < 2e-3 && (g - b).abs() < 2e-3, "gray");
    // Blue can become red.
    let red = ColorEdit {
        hue_shift: 125.0,
        ..blue
    };
    let after = parts(0.0, &[red]);
    let [r, g, b] = after[2];
    assert!(r > 0.4 && g < 0.5 * r && b < 0.5 * r, "red: {:?}", after[2]);
    assert!([0, 1, 3].iter().all(|i| same(after[*i], before[*i])));
    // Only an edit for all hues changes the brightness of gray.
    let whole = ColorEdit {
        lightness: 50.0,
        ..ColorEdit::WHOLE
    };
    let after = parts(0.0, &[whole]);
    assert!((0..4).all(|i| !same(after[i], before[i])), "{after:?}");

    // They add up, in any order.
    let red = ColorEdit {
        hue_shift: 30.0,
        after: 180.0,
        ..ColorEdit::around([0.5, 0.0, 0.0])
    };
    let wide = ColorEdit {
        lightness: -40.0,
        saturation_shift: -20.0,
        before: 180.0,
        ..blue
    };
    let (a, b) = (
        parts(0.0, &[red, wide, edits[0]]),
        parts(0.0, &[edits[0], wide, red]),
    );
    assert!((0..4).all(|i| same(a[i], b[i])), "{a:?} {b:?}");
    let halves = [ColorEdit {
        lightness: -50.0,
        ..blue
    }; 2];
    assert!(same(parts(0.0, &halves)[2], parts(0.0, &edits[2..])[2]));
}

#[test]
#[ignore]
fn color_edits_even_out_colors() {
    use crate::color_editor::to_oklab;
    let renderer = renderer();
    // Skin with red, pale and dark places.
    let colors = [
        [0.40, 0.22, 0.15],
        [0.42, 0.17, 0.13],
        [0.36, 0.25, 0.20],
        [0.20, 0.11, 0.075],
    ];
    let photo = grey_photo(|_, _| 0.0);
    let photo = Photo {
        pixels: (0..photo.pixels.len())
            .map(|i| colors[(i % photo.width) * 4 / photo.width])
            .collect(),
        ..photo
    };
    let (width, height) = (photo.width, photo.pixels.len() / photo.width);
    let look = |edits: &[ColorEdit]| {
        let pixels = with_color_edits(&renderer, &photo, 0.0, edits);
        [1, 3, 5, 7].map(|i| {
            // Exports have the curve of sRGB.
            let linear = pixels(i * width / 8, height / 2).map(|v| v.powf(2.2));
            let [l, a, b] = to_oklab(linear);
            [l, b.atan2(a).to_degrees(), a.hypot(b) / l]
        })
    };
    let before = look(&[]);
    let skin = ColorEdit::around_skin(colors[0]);
    let even = |hue: f64, saturation: f64, lightness: f64| {
        look(&[ColorEdit {
            even_hue: hue,
            even_saturation: saturation,
            even_lightness: lightness,
            ..skin
        }])
    };
    // Each of these places differs from the first one, most of all in this. The tone curve comes
    // later and changes colors a bit, so very different ones cannot be compared.
    let away = |colors: [[f32; 3]; 4], place: usize, i: usize| {
        (colors[place][i] - colors[0][i]).abs() / (before[place][i] - before[0][i]).abs()
    };
    let hue = even(100.0, 0.0, 0.0);
    for (after, place, i, most) in [
        (hue, 1, 1, 0.15),
        (even(0.0, 100.0, 0.0), 1, 2, 0.15),
        // Nearly gray, so its color is less reliable.
        (even(0.0, 100.0, 0.0), 2, 2, 0.5),
        (even(0.0, 0.0, 100.0), 3, 0, 0.15),
    ] {
        let left = away(after, place, i);
        assert!(left < most, "{place} {i}: {left} {before:?} {after:?}");
        // The picked color stays.
        for i in 0..3 {
            assert!((after[0][i] / before[0][i] - 1.0).abs() < 0.02, "{after:?}");
        }
    }
    let half = away(even(50.0, 0.0, 0.0), 1, 1);
    assert!((0.4..0.6).contains(&half), "{half}");
    assert!((hue[1][0] - before[1][0]).abs() < 0.02, "{hue:?}");
    // Other colors stay.
    let blue = ColorEdit {
        even_hue: 100.0,
        even_saturation: 100.0,
        ..ColorEdit::around([0.1, 0.2, 0.6])
    };
    assert_eq!(look(&[blue]), before);
}

/// All hues side by side, from pale to strong, with a strong edit in the middle.
#[test]
#[ignore]
fn color_edits_have_no_visible_edges() {
    let photo = Photo {
        pixels: (0..600 * 400)
            .map(|i| {
                let (turn, depth) = ((i % 600) as f32 / 600.0, (i / 600) as f32 / 400.0);
                [0.0, 2.0, 1.0].map(|shift| {
                    let wave = (std::f32::consts::TAU * (turn + shift / 3.0)).cos();
                    0.2 + 0.19 * depth * wave
                })
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let renderer = renderer();
    let usual = ColorEdit::around([0.4, 0.2, 0.1]);
    // The biggest difference between places that are so many pixels apart.
    let step = |edits: &[ColorEdit], apart: usize| {
        let pixels = with_color_edits(&renderer, &photo, 0.0, edits);
        let difference = |a: [f32; 3], b: [f32; 3]| {
            let pairs = a.into_iter().zip(b);
            pairs.map(|(a, b)| (a - b).abs()).fold(0.0, f32::max)
        };
        (1..598)
            .flat_map(|x| (1..398).map(move |y| (x, y)))
            .map(|(x, y)| {
                let own = pixels(x, y);
                difference(own, pixels(x + apart, y)).max(difference(own, pixels(x, y + apart)))
            })
            .fold(0.0, f32::max)
    };
    let before = step(&[], 1);
    for (hue_shift, saturation_shift, lightness) in [
        (30.0, 0.0, 0.0),
        (-30.0, 0.0, 0.0),
        (125.0, 0.0, 0.0),
        (180.0, 0.0, 0.0),
        (0.0, -100.0, 0.0),
        (0.0, 0.0, -100.0),
        (0.0, 0.0, 100.0),
    ] {
        for inverted in [false, true] {
            let edit = ColorEdit {
                hue_shift,
                saturation_shift,
                lightness,
                inverted,
                ..usual
            };
            let after = step(&[edit], 1);
            if hue_shift.abs() > 100.0 {
                // Goes through many colors on a short way, but still smoothly: an edge
                // would be as big from one pixel to the next as over two.
                let double = step(&[edit], 2);
                assert!(after < 0.7 * double, "{after} {double} {edit:?}");
            } else {
                assert!(after < before + 0.04, "{before} {after} {edit:?}");
            }
        }
    }
}

#[test]
#[ignore]
fn colors_are_picked_in_the_photo() {
    // Turned by the camera, so that red is at the top right and blue at the top left.
    let mut h = gpu_app(&test_photo(Orientation::Rotate90));
    let edits = |app: &App| app.values.color_edits.get().to_vec();
    // An edit that would change the picked color must not matter.
    h.state_mut().values[MIXER + 5 * 3] = 100.0;
    let area = canvas(&h);
    press(&mut h, Key::P);
    assert!(h.state().picking.is_some() && h.state().tools.tab == Tab::Color);
    let (blue, red) = (
        area.lerp_inside(vec2(0.45, 0.4)),
        area.lerp_inside(vec2(0.55, 0.4)),
    );
    click(&mut h, blue);
    wait_until(&mut h, |app| edits(app).len() == 1);
    assert!(h.state().picking.is_none());
    let picked = edits(h.state())[0];
    assert!((picked.hue - 264.0).abs() < 1.0, "{picked:?}");
    assert!(picked.saturation > 99.0, "{picked:?}");
    // The second click of a double-click does nothing.
    click(&mut h, blue);
    h.run();
    assert!(h.state().view.is_fit() && edits(h.state()).len() == 1);

    // Picking again finds the color as it was before the edit.
    h.state_mut().values.color_edits.get_mut()[0].hue_shift = 30.0;
    h.key_press(Key::P);
    h.run_steps(3);
    click(&mut h, blue);
    wait_until(&mut h, |app| edits(app).len() == 2);
    assert!((edits(h.state())[1].hue - picked.hue).abs() < 0.2);

    // With Shift, it goes on until Escape.
    h.key_press(Key::P);
    h.run_steps(3);
    for (place, count) in [(red, 3), (blue, 4)] {
        h.input_mut().modifiers = Modifiers::SHIFT;
        h.hover_at(place);
        h.step();
        button(&mut h, place, true, Modifiers::SHIFT);
        button(&mut h, place, false, Modifiers::SHIFT);
        wait_until(&mut h, |app| edits(app).len() == count);
    }
    h.input_mut().modifiers = Modifiers::NONE;
    assert!(h.state().picking.is_some());
    assert!((edits(h.state())[2].hue - 29.0).abs() < 1.0, "red");
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().picking.is_none());

    // Finds the right place in a crop: only the red part.
    h.state_mut().crop = Some(Crop {
        rect: Rect::from_min_max(pos2(0.55, 0.05), pos2(0.95, 0.45)),
        ..Crop::WHOLE
    });
    h.run();
    h.key_press(Key::P);
    h.run_steps(3);
    click(&mut h, area.center());
    wait_until(&mut h, |app| edits(app).len() == 5);
    assert!((edits(h.state())[4].hue - 29.0).abs() < 1.0, "red");
}

#[test]
#[ignore]
fn only_the_selected_colors_can_be_shown() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    h.set_size(vec2(SIZE.x, 1800.0));
    h.run();
    let area = canvas(&h).with_max_y(1800.0);
    let part = |h: &mut Harness<'_, App>, x: f32, y: f32| {
        let image = h.render().unwrap();
        let at = area.lerp_inside(vec2(x, y));
        let [r, g, b, _] = image.get_pixel(at.x as u32, at.y as u32).0;
        [r, g, b]
    };
    let blue = part(&mut h, 0.4, 0.6);
    // Neither changes nor being turned off matter for that.
    h.state_mut().values.color_edits.add(ColorEdit {
        enabled: false,
        ..ColorEdit::around([0.0, 0.0, 0.5])
    });
    h.state_mut().tools.open_for(Picking::Color);
    h.run();
    h.get_by_label("Show selection").click();
    h.run();
    assert_eq!(part(&mut h, 0.4, 0.6), blue);
    // Black and white would hide it.
    h.state_mut().values[BLACK_WHITE] = 1.0;
    h.run();
    assert_eq!(part(&mut h, 0.4, 0.6), blue);
    h.state_mut().values[BLACK_WHITE] = 0.0;
    h.run();
    let [r, g, b] = part(&mut h, 0.4, 0.4);
    assert!(r == g && g == b && r > 0, "red is gray: {:?}", [r, g, b]);
    // It ends when its button is no longer visible.
    open_tab(&mut h, "Light");
    let [r, g, _] = part(&mut h, 0.4, 0.4);
    assert!(r > g + 50);
    open_tab(&mut h, "Color");
    let [r, g, _] = part(&mut h, 0.4, 0.4);
    assert!(r > g + 50);
}

/// Run with --release and --nocapture. Prints how long it takes to develop a photo
/// with the most color edits, compared to none.
#[test]
#[ignore]
fn color_edits_speed() {
    let renderer = renderer();
    let (width, height) = (3840, 2160);
    let photo = Photo {
        width,
        height,
        pixels: landscape(width, height, 0.0),
        ..test_photo(Orientation::Normal)
    };
    let photo = renderer.upload(&photo).unwrap();
    let speed = |values: Values| {
        let time = |_| {
            let start = Instant::now();
            let picture = renderer.export(&photo, [3840, 2160], uncropped, &values.into());
            assert!(picture.is_ok());
            start.elapsed()
        };
        (0..5).map(time).min().unwrap()
    };
    let mut values = UNEDITED;
    for (i, value) in graded(0, [215.0, 50.0, 10.0]) {
        values[i] = value;
    }
    println!("color grading: {:?}", speed(values));
    for count in [0, 1, 5, MAX_EDITS] {
        let mut values = UNEDITED;
        for i in 0..count {
            values.color_edits.add(ColorEdit {
                hue: 12.0 * i as f64,
                lightness: 10.0,
                ..ColorEdit::WHOLE
            });
        }
        println!("{count} edits: {:?}", speed(values));
    }
}

/// Prints how long it takes to develop a photo with smooth skin everywhere, which is the worst
/// case, in up to three layers. Needs --nocapture.
#[test]
#[ignore]
fn smoothness_speed() {
    use crate::{
        brush::{Found, Stroke},
        layers::Stack,
        smart::Smart,
    };
    let renderer = renderer();
    let size = [3840, 2160];
    let photo = Photo {
        width: size[0],
        height: size[1],
        pixels: landscape(size[0], size[1], 0.0),
        ..test_photo(Orientation::Normal)
    };
    let photo = renderer.upload(&photo).unwrap();
    let found = std::sync::Arc::new(Found::new(&[255; 96 * 54], [96, 54]).unwrap());
    for (count, smoothness, wrinkles) in [
        (3, 0.0, 0.0),
        (1, 50.0, 0.0),
        (1, 0.0, 50.0),
        (3, 50.0, 0.0),
        (3, 50.0, 50.0),
    ] {
        let mut stack = Stack::from(UNEDITED);
        for _ in 0..count {
            let strokes = [Stroke::from_found(found.clone(), false)];
            let strokes = strokes.into_iter().collect();
            let id = stack.layers.add_smart(Smart::Skin, strokes).unwrap();
            stack.layers.change(id, |layer| {
                layer.opacity = 30.0;
                layer.values[0] = 0.1;
                layer.values[SMOOTHNESS] = smoothness;
                layer.values[WRINKLES] = wrinkles;
            });
        }
        let time = |_| {
            let start = Instant::now();
            let picture = renderer.export(&photo, [3840, 2160], uncropped, &stack);
            assert!(picture.is_ok());
            start.elapsed()
        };
        let time = (0..3).map(time).min().unwrap();
        println!("{count} layers, smoothness {smoothness}, wrinkles {wrinkles}: {time:?}");
    }
}

/// How much more red and blue than green there is.
fn purple([red, green, blue]: [f32; 3]) -> f32 {
    (red + blue) / 2.0 - green
}

#[test]
#[ignore]
fn purple_fringes_disappear_but_purple_things_stay() {
    let renderer = renderer();
    let (sky, dark, violet) = ([0.9; 3], [0.04, 0.035, 0.03], [0.12, 0.05, 0.2]);
    // From left to right: something dark with a fringe, the sky, and something purple.
    let photo = Photo {
        pixels: (0..600 * 400)
            .map(|i| match i % 600 {
                0..200 => dark,
                200..203 => violet,
                203..400 => sky,
                _ => violet,
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let shown =
        |amount: f64, size: [u32; 2]| developed(&renderer, &photo, size, &[(DEFRINGE, amount)]);
    let (before, half, after) = (shown(0.0, FULL), shown(50.0, FULL), shown(100.0, FULL));
    let fringe = |pixel: &dyn Fn(usize, usize) -> [f32; 3]| purple(pixel(201, 200));
    assert!(fringe(&before) > 0.1);
    assert!(fringe(&half) < 0.7 * fringe(&before));
    assert!(
        fringe(&after) < 0.25 * fringe(&before),
        "{}",
        fringe(&after)
    );
    // All others keep their colors, and the fringe its brightness.
    for x in (0..198).chain(205..598) {
        for (a, b) in after(x, 200).iter().zip(before(x, 200)) {
            assert!((a - b).abs() < 0.03, "{x}: {a} {b}");
        }
    }
    let light = |color: [f32; 3]| {
        let [red, green, blue] = color.map(|value| value.powf(2.2));
        0.2126 * red + 0.7152 * green + 0.0722 * blue
    };
    let (a, b) = (light(after(201, 200)), light(before(201, 200)));
    assert!((a / b - 1.0).abs() < 0.1, "{a} {b}");

    // Also when the photo is zoomed out.
    let small = [300, 200];
    assert!(purple(shown(100.0, small)(100, 100)) < 0.4 * purple(shown(0.0, small)(100, 100)));
}

/// Shows where the removal of purple fringes changes real photos the most, and writes these places
/// without and with it to target/fringes.
/// `RAW_FOLDER=photos cargo test fringes_of_real_photos -- --ignored --nocapture`
#[test]
#[ignore]
fn fringes_of_real_photos() {
    let Some(folder) = std::env::var_os("RAW_FOLDER") else {
        println!("RAW_FOLDER not set, skipped");
        return;
    };
    let renderer = renderer();
    fs::create_dir_all("target/fringes").unwrap();
    let mut files: Vec<_> = (fs::read_dir(folder).unwrap().flatten())
        .map(|file| file.path())
        .collect();
    files.sort();
    for path in files {
        let photo = renderer.upload(&raw::load(&path).unwrap()).unwrap();
        let size = photo.size();
        let develop = |amount: f64, size: Vec2, from: Vec2, part: Vec2| {
            let mut values = crate::tools::unedited(&path);
            values[DEFRINGE] = amount;
            let to_photo = |at: Vec2| uncropped(from + at * part);
            let size = [size.x as u32, size.y as u32];
            renderer
                .export(&photo, size, to_photo, &values.into())
                .unwrap()
        };
        let pair = |size: Vec2, from: Vec2, part: Vec2| {
            [0.0, 100.0].map(|amount| develop(amount, size, from, part))
        };
        let small = (size * (1600.0 / size.max_elem())).floor();
        let whole = pair(small, Vec2::ZERO, Vec2::splat(1.0));
        let changes: Vec<f32> = (whole[0].pixels.iter().zip(&whole[1].pixels))
            .map(|(a, b)| a.iter().zip(b).map(|(a, b)| (a - b).abs()).sum())
            .collect();
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let changed = changes.iter().filter(|change| **change > 0.06).count();
        let part = 100.0 * changed as f32 / changes.len() as f32;
        println!("{name}: {part:.2}% of the pixels changed");
        let save = |[a, b]: [crate::resize::Picture; 2], what: &str| {
            let (width, height) = (a.width as u32, a.height as u32);
            image::RgbImage::from_fn(2 * width, height, |x, y| {
                let picture = if x < width { &a } else { &b };
                let pixel = picture.pixels[(y * width + x % width) as usize];
                image::Rgb(pixel.map(|value| (value * 255.0).round() as u8))
            })
            .save(format!("target/fringes/{name}-{what}.png"))
            .unwrap();
        };
        // The square tile with the most changes, at 100%.
        let width = small.x as usize;
        let tile = (500.0 * small.x / size.x) as usize;
        let sum = |x: usize, y: usize| -> f32 {
            (y..y + tile)
                .map(|y| changes[y * width + x..][..tile].iter().sum::<f32>())
                .sum()
        };
        let places = (0..small.y as usize - tile).step_by(tile / 2);
        let (x, y) = places
            .flat_map(|y| (0..width - tile).step_by(tile / 2).map(move |x| (x, y)))
            .max_by(|a, b| sum(a.0, a.1).total_cmp(&sum(b.0, b.1)))
            .unwrap();
        let from = vec2(x as f32, y as f32) / small;
        save(whole, "whole");
        save(
            pair(Vec2::splat(500.0), from, Vec2::splat(500.0) / size),
            "near",
        );
    }
}

/// A soft edge between two tones of the same color. The left one has a pattern
/// from pixel to pixel, like at edges in converted RAW photos.
fn soft_edge() -> Photo {
    Photo {
        pixels: (0..600 * 400)
            .map(|i| {
                let (x, y) = (i % 600, i / 600);
                let light = 0.1 + 0.2 * ((x as f32 - 298.0) / 4.0).clamp(0.0, 1.0);
                let pattern = if x < 200 && (x + y) % 2 == 0 {
                    1.2
                } else {
                    1.0
                };
                [1.0, 0.7, 0.5].map(|v| v * light * pattern)
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    }
}

#[test]
#[ignore]
fn sharpening_changes_only_edges() {
    let mut renderer = None;
    let _harness = Harness::builder().wgpu().build_eframe(|cc| {
        renderer = cc.wgpu_render_state.as_ref().map(Renderer::new);
        App::new(&cc.egui_ctx, None, None)
    });
    let renderer = renderer.unwrap();
    let photo = renderer.upload(&soft_edge()).unwrap();
    let row = |photo: &crate::gpu::GpuPhoto, size: [u32; 2], amount: f64| {
        let mut values = UNEDITED;
        values[SHARPENING] = amount;
        let picture = renderer
            .export(photo, size, uncropped, &values.into())
            .unwrap();
        let start = picture.pixels.len() / 2;
        picture.pixels[start..start + size[0] as usize].to_vec()
    };
    let full = [600, 400];
    let (before, half, after) = (
        row(&photo, full, 0.0),
        row(&photo, full, 50.0),
        row(&photo, full, 100.0),
    );
    let contrast = |row: &[[f32; 3]]| {
        let edge = row[290..310].iter().map(|pixel| pixel[1]);
        edge.clone().fold(0.0, f32::max) - edge.fold(1.0, f32::min)
    };
    assert!(contrast(&half) > contrast(&before) + 0.01);
    assert!(contrast(&after) > contrast(&half) + 0.01);
    assert!(
        contrast(&after) < contrast(&before) + 0.3,
        "no bright seams"
    );
    for x in (10..190).chain(210..290).chain(310..590) {
        for (a, b) in after[x].iter().zip(before[x]) {
            assert!((a - b).abs() < 0.004, "{x}: {a} {b}");
        }
    }

    // Zoomed out, less and less of it is left, like in an export that is scaled down.
    let most = |size: [u32; 2]| {
        let (before, after) = (row(&photo, size, 0.0), row(&photo, size, 100.0));
        let changes = after.iter().zip(&before).map(|(a, b)| (a[1] - b[1]).abs());
        changes.fold(0.0, f32::max)
    };
    let (near, far) = (most([300, 200]), most([60, 40]));
    // The limit in the shader is for a slightly different curve than sRGB.
    assert!((0.01..0.17).contains(&near), "{near}");
    assert!(far < 0.2 * near, "{far} {near}");

    // The preview of the camera is sharp already.
    let image = image::RgbaImage::from_fn(600, 400, |x, _| {
        image::Rgba([if x < 300 { 90 } else { 150 }, 90, 90, 255])
    });
    let preview = renderer.upload_preview(&preview(image));
    assert_eq!(row(&preview, full, 100.0), row(&preview, full, 0.0));
}

#[test]
#[ignore]
fn raw_photos_start_with_more_contrast_than_the_camera_gives_them() {
    let renderer = renderer();
    let dark = |is_raw| Photo {
        is_raw,
        curve: crate::profile::tone_curve("Sony", "ILCE-7M3"),
        ..grey_photo(|_, _| 0.05)
    };
    let shown = |photo: &Photo| {
        let photo = renderer.upload(photo).unwrap();
        let picture = renderer.export(&photo, [60, 40], uncropped, &UNEDITED.into());
        picture.unwrap().pixels[60 * 20 + 30][1]
    };
    assert!(shown(&dark(true)) < shown(&dark(false)) - 0.01);
}

/// The preview of the camera and the RAW photo are shown in turns, so they have to match.
#[test]
#[ignore]
fn previews_of_raw_photos_have_the_natural_look() {
    let renderer = renderer();
    let light = 0.1;
    let raw = Photo {
        is_raw: true,
        ..grey_photo(|_, _| 0.1)
    };
    let value = (crate::resize::to_srgb(raw.curve.apply(light)) * 255.0).round() as u8;
    let image = image::RgbaImage::from_pixel(600, 400, image::Rgba([value, value, value, 255]));
    let shown = crate::preview::Large {
        is_raw: true,
        ..preview(image)
    };
    let center = |photo: &crate::gpu::GpuPhoto| {
        let picture = renderer.export(photo, [60, 40], uncropped, &UNEDITED.into());
        picture.unwrap().pixels[60 * 20 + 30][1]
    };
    let raw = center(&renderer.upload(&raw).unwrap());
    let shown = center(&renderer.upload_preview(&shown));
    assert!((raw - shown).abs() < 0.01, "{raw} {shown}");
}

/// Compared with the filter of the export, which is too slow for the screen.
#[test]
#[ignore]
fn photos_stay_sharp_when_zoomed_out() {
    let renderer = renderer();
    // Lines that are 1.5 to 4 pixels wide on the screen.
    let photo = grey_photo(|x, _| 0.2 + 0.15 * (x as f32 * (0.3 + x as f32 * 0.0008)).sin());
    let loaded = renderer.upload(&photo).unwrap();
    let draw = |size| renderer.export(&loaded, size, uncropped, &UNEDITED.into());
    // Not exactly half of it, which would be easy.
    let size = [250, 167];
    let (best, shown) = (
        draw([600, 400]).unwrap().shrink(250, 167),
        draw(size).unwrap(),
    );
    let spread = |pixels: &[[f32; 3]]| {
        let row = &pixels[250 * 80 + 120..][..100];
        let mean = row.iter().map(|pixel| pixel[1]).sum::<f32>() / 100.0;
        row.iter()
            .map(|pixel| (pixel[1] - mean).powi(2))
            .sum::<f32>()
    };
    let part = (spread(&shown.pixels) / spread(&best.pixels)).sqrt();
    assert!((0.85..1.1).contains(&part), "{part}");
}

fn preview(image: image::RgbaImage) -> crate::preview::Large {
    crate::preview::Large {
        image,
        size: [6000, 4000],
        curve: DEFAULT_CURVE,
        is_raw: false,
    }
}

fn renderer() -> Renderer {
    let mut renderer = None;
    // Like in the app, for photos as large as the graphics card supports.
    let setup = crate::wgpu_options().wgpu_setup;
    let _harness = Harness::builder().wgpu_setup(setup).build_eframe(|cc| {
        renderer = cc.wgpu_render_state.as_ref().map(Renderer::new);
        App::new(&cc.egui_ctx, None, None)
    });
    renderer.unwrap()
}

fn grey_photo(light: impl Fn(usize, usize) -> f32) -> Photo {
    Photo {
        pixels: (0..600 * 400)
            .map(|i| [light(i % 600, i / 600); 3])
            .collect(),
        ..test_photo(Orientation::Normal)
    }
}

/// Exports with these settings, and returns a function for its pixels.
fn developed(
    renderer: &Renderer,
    photo: &Photo,
    size: [u32; 2],
    edits: &[(usize, f64)],
) -> impl Fn(usize, usize) -> [f32; 3] + use<> {
    let mut values = UNEDITED;
    for (setting, value) in edits {
        values[*setting] = *value;
    }
    let photo = renderer.upload(photo).unwrap();
    let picture = renderer
        .export(&photo, size, uncropped, &values.into())
        .unwrap();
    move |x, y| picture.pixels[y * picture.width + x]
}

const FULL: [u32; 2] = [600, 400];

#[test]
#[ignore]
fn clarity_changes_local_contrast_but_not_flat_areas_or_edges() {
    let renderer = renderer();
    // Flat on the left, soft spots on the right, and an edge of four stops between.
    let photo = grey_photo(|x, y| {
        let spots = (x as f32 / 4.0).sin() * (y as f32 / 4.0).sin();
        if x < 300 {
            0.03
        } else if x < 450 {
            0.48
        } else {
            0.18 * (0.4 * spots).exp2()
        }
    });
    let contrast = |value: f64, size: [u32; 2]| {
        let pixel = developed(&renderer, &photo, size, &[(CLARITY, value)]);
        let (width, height) = (size[0] as usize, size[1] as usize);
        let spots = (width * 5 / 6..width * 9 / 10)
            .flat_map(|x| (height / 4..height * 3 / 4).map(move |y| (x, y)))
            .map(|(x, y)| pixel(x, y)[0]);
        spots.clone().fold(0.0, f32::max) - spots.fold(1.0, f32::min)
    };
    let before = contrast(0.0, FULL);
    assert!(contrast(100.0, FULL) > 1.3 * before);
    assert!(contrast(50.0, FULL) > 1.15 * before);
    assert!(contrast(-100.0, FULL) < 0.7 * before);
    // Also when the photo is zoomed out.
    let small = [300, 200];
    assert!(contrast(100.0, small) > 1.3 * contrast(0.0, small));

    let before = developed(&renderer, &photo, FULL, &[]);
    for value in [-100.0, 100.0] {
        let after = developed(&renderer, &photo, FULL, &[(CLARITY, value)]);
        for x in 10..430 {
            let change = (after(x, 200)[0] - before(x, 200)[0]).abs();
            let limit = if (270..330).contains(&x) { 0.06 } else { 0.01 };
            assert!(change < limit, "{value} at {x}: {change}");
        }
    }
}

#[test]
#[ignore]
fn texture_changes_only_fine_details() {
    let renderer = renderer();
    // Fine waves at the top and wide ones below, and an edge of four stops on the right.
    let photo = grey_photo(|x, y| {
        let length = if y < 200 { 6.0 } else { 80.0 };
        let wave = (x as f32 * std::f32::consts::TAU / length).sin();
        match x {
            0..400 => 0.18 * (0.3 * wave).exp2(),
            400..500 => 0.03,
            _ => 0.48,
        }
    });
    let contrast = |edits: &[(usize, f64)], y: usize| {
        let pixel = developed(&renderer, &photo, FULL, edits);
        let row = (100..300).map(|x| pixel(x, y)[0]);
        row.clone().fold(0.0, f32::max) - row.fold(1.0, f32::min)
    };
    let [fine, wide] = [100, 300].map(|y| contrast(&[], y));
    for (value, least, most) in [(100.0, 1.3, 2.0), (50.0, 1.15, 1.5), (-100.0, 0.0, 0.6)] {
        let change = contrast(&[(TEXTURE, value)], 100) / fine;
        assert!((least..most).contains(&change), "{value}: {change}");
        let change = contrast(&[(TEXTURE, value)], 300) / wide;
        assert!((change - 1.0).abs() < 0.1, "{value}, wide: {change}");
    }

    let before = developed(&renderer, &photo, FULL, &[]);
    for value in [-100.0, 100.0] {
        let after = developed(&renderer, &photo, FULL, &[(TEXTURE, value)]);
        for x in 410..590 {
            let change = (after(x, 100)[0] - before(x, 100)[0]).abs();
            let limit = if (490..510).contains(&x) { 0.06 } else { 0.01 };
            assert!(change < limit, "{value} at {x}: {change}");
        }
    }

    // Together with clarity, bright waves must not become dark ones.
    let after = developed(
        &renderer,
        &photo,
        FULL,
        &[(TEXTURE, -100.0), (CLARITY, -100.0)],
    );
    for x in (103..300).step_by(6) {
        assert!(after(x - 1, 100)[0] > after(x + 2, 100)[0] - 0.002, "{x}");
    }
}

/// Waves of this strength in stops, as how much of them is left: with the length of pores and of
/// blotches, and those of a deep fold. Then how much is left of a blotch of color.
fn left_by_smoothness(renderer: &Renderer, edits: &[(usize, f64)]) -> [f32; 4] {
    let photo = |strength: f32, length: f32, color: f32| {
        let wave = move |x: usize, y: usize| {
            let turn = std::f32::consts::TAU / length;
            (x as f32 * turn).sin() * (y as f32 * turn).sin()
        };
        let mut photo = grey_photo(|x, y| 0.18 * (strength * wave(x, y)).exp2());
        let width = photo.width;
        for (i, pixel) in photo.pixels.iter_mut().enumerate() {
            pixel[0] *= (color * wave(i % width, i / width)).exp2();
        }
        photo
    };
    // How much the values of the middle differ from each other.
    let spread = |photo: &Photo, edits: &[(usize, f64)], value: fn([f32; 3]) -> f32| {
        let pixel = developed(renderer, photo, FULL, edits);
        let values: Vec<f32> = (150..450)
            .flat_map(|x| (100..300).map(move |y| (x, y)))
            .map(|(x, y)| value(pixel(x, y)))
            .collect();
        let mean = values.iter().sum::<f32>() / values.len() as f32;
        let square = values.iter().map(|v| (v - mean).powi(2)).sum::<f32>();
        (square / values.len() as f32).sqrt()
    };
    let left = |photo: &Photo, value| spread(photo, edits, value) / spread(photo, &[], value);
    let light = |pixel: [f32; 3]| pixel[1];
    let colored = photo(0.0, 40.0, 0.3);
    [
        left(&photo(0.2, 4.0, 0.0), light),
        left(&photo(0.2, 40.0, 0.0), light),
        left(&photo(1.8, 40.0, 0.0), light),
        left(&colored, |pixel| pixel[0] - pixel[1]),
    ]
}

#[test]
#[ignore]
fn smoothness_removes_blotches_but_keeps_pores_and_folds() {
    let renderer = renderer();
    // The face is twice as long as the photo.
    let size = (SMOOTH_SIZE, 100.0);
    let left = left_by_smoothness(&renderer, &[size, (SMOOTHNESS, 100.0)]);
    println!("{left:?}");
    let [pores, blotches, folds, colors] = left;
    // Some blotches stay as well, or skin would look like plastic.
    assert!((0.85..0.97).contains(&pores), "{left:?}");
    assert!((0.5..0.75).contains(&blotches), "{left:?}");
    assert!(folds > 0.8, "{left:?}");
    assert!(colors < 0.75, "{left:?}");
    let half = left_by_smoothness(&renderer, &[size, (SMOOTHNESS, 50.0)]);
    println!("{half:?}");
    assert!(half[0] > 0.9 && half[1] > blotches + 0.1, "{half:?}");
    let none = left_by_smoothness(&renderer, &[size]);
    assert_eq!(none, [1.0; 4]);
}

#[test]
#[ignore]
fn only_wrinkles_get_softer() {
    let renderer = renderer();
    // The face is twice as long as the photo, so these are 6 to 13 pixels wide.
    let stops = |x: usize, y: usize| {
        let bump = |away: f32, width: f32| (-(away / width).powi(2)).exp();
        let (x, y) = (x as f32, y as f32);
        let fine = 0.1 * (x * std::f32::consts::TAU / 4.0).sin();
        match y as usize {
            // Two wrinkles, one of them slanted, and hair.
            0..130 => {
                -0.4 * bump(x - 100.0, 8.0)
                    - 0.4 * bump(x - 300.0 - 0.5 * y, 8.0)
                    - 3.0 * bump(x - 500.0, 8.0)
            }
            // A mole, and an edge.
            130..270 => {
                let mole = (x - 100.0).hypot(y - 200.0);
                -0.6 * bump(mole, 9.0) - if x > 450.0 { 0.4 } else { 0.0 }
            }
            _ => fine,
        }
    };
    let photo = grey_photo(|x, y| 0.18 * stops(x, y).exp2());
    let size = (SMOOTH_SIZE, 100.0);
    let before = developed(&renderer, &photo, FULL, &[size]);
    let after = |value: f64| developed(&renderer, &photo, FULL, &[size, (WRINKLES, value)]);
    let (half, full) = (after(50.0), after(100.0));
    // How much of the dark line is left.
    let left = |pixel: &dyn Fn(usize, usize) -> [f32; 3], x: usize| {
        let depth =
            |pixel: &dyn Fn(usize, usize) -> [f32; 3]| pixel(x - 40, 60)[1] - pixel(x, 60)[1];
        depth(pixel) / depth(&before)
    };
    for x in [100, 330] {
        let (half, full) = (left(&half, x), left(&full, x));
        println!("{x}: {half} {full}");
        assert!((-0.05..0.3).contains(&full), "{full}");
        assert!(half > full + 0.1 && half < 0.9, "{half}");
    }
    for (x, y) in [
        (500, 60),
        (100, 200),
        (110, 200),
        (300, 200),
        (440, 200),
        (455, 200),
        (200, 330),
        (202, 340),
        (30, 60),
    ] {
        let change = (full(x, y)[1] - before(x, y)[1]).abs();
        println!("{x}, {y}: {change}");
        // The edge of a mole is a bit like a line.
        let limit = if (x, y) == (110, 200) { 0.035 } else { 0.02 };
        assert!(change < limit, "{x}, {y}: {change}");
    }
}

#[test]
#[ignore]
fn redness_becomes_like_the_skin_around_it() {
    let renderer = renderer();
    // Skin with a wide red area and a pimple.
    let photo = Photo {
        pixels: (0..600 * 400)
            .map(|i| {
                let (x, y) = ((i % 600) as f32, (i / 600) as f32);
                let is_red = (x - 300.0).hypot(y - 200.0) < 50.0;
                let is_pimple = (x - 450.0).hypot(y - 100.0) < 6.0;
                let green = if is_red || is_pimple { 0.75 } else { 1.0 };
                [0.4, 0.25 * green, 0.18 * green]
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    // The face is half as long as the photo.
    let edits = |value: f64| [(SMOOTH_SIZE, 33.0), (REDNESS, value)];
    let before = developed(&renderer, &photo, FULL, &edits(0.0));
    let half = developed(&renderer, &photo, FULL, &edits(50.0));
    let full = developed(&renderer, &photo, FULL, &edits(100.0));
    let excess = |pixel: &dyn Fn(usize, usize) -> [f32; 3], x: usize, y: usize| {
        let green = |x: usize, y: usize| pixel(x, y)[1];
        green(100, 200) - green(x, y)
    };
    for (x, y) in [(300, 200), (330, 200), (450, 100)] {
        let left = [&half as &dyn Fn(usize, usize) -> [f32; 3], &full]
            .map(|after| excess(after, x, y) / excess(&before, x, y));
        println!("{x}, {y}: {left:?}");
        assert!((0.4..0.8).contains(&left[0]), "{left:?}");
        assert!((0.0..0.4).contains(&left[1]), "{left:?}");
    }
    for (x, y) in [(100, 200), (240, 200), (500, 300)] {
        for c in 0..3 {
            let change = (full(x, y)[c] - before(x, y)[c]).abs();
            assert!(change < 0.01, "{x}, {y}: {change}");
        }
    }
}

/// A layer for skin may also have a neck and hands.
#[test]
#[ignore]
fn wrinkles_only_get_softer_in_the_face() {
    use crate::brush::{Found, Part, Stroke};
    let renderer = renderer();
    let line = |x: usize, middle: f32| -0.4 * (-((x as f32 - middle) / 8.0).powi(2)).exp();
    let photo = grey_photo(|x, _| 0.18 * (line(x, 150.0) + line(x, 450.0)).exp2());
    let photo = renderer.upload(&photo).unwrap();
    let part = |part: Part, columns: std::ops::Range<usize>, hidden: bool| {
        let mask: Vec<u8> = (0..600 * 400)
            .map(|i| if columns.contains(&(i % 600)) { 255 } else { 0 })
            .collect();
        let found = std::sync::Arc::new(Found::new(&mask, [600, 400]).unwrap());
        Stroke::from_part(found, false, Some(part), hidden)
    };
    let brighter = |hidden: bool| {
        let mut stack = crate::layers::Stack::from(UNEDITED);
        let strokes = [
            part(Part::Face, 0..300, hidden),
            part(Part::Body, 300..600, false),
        ];
        let strokes = strokes.into_iter().collect();
        let id = (stack.layers).add_smart(crate::smart::Smart::Skin, strokes);
        let mut row = |value: f64| {
            stack.layers.change(id.unwrap(), |layer| {
                layer.values[WRINKLES] = value;
                layer.values[SMOOTH_SIZE] = 100.0;
            });
            let picture = renderer.export(&photo, FULL, uncropped, &stack).unwrap();
            [150, 450].map(|x| picture.pixels[200 * 600 + x][1])
        };
        let (before, after) = (row(0.0), row(100.0));
        [0, 1].map(|i| after[i] - before[i] > 0.02)
    };
    assert_eq!(brighter(false), [true, false]);
    // Without the face, the user wants it for the rest.
    assert_eq!(brighter(true), [false, true]);
}

/// In a layer for dark circles, the mask tells how dark they are. The tools for skin also work where it
/// is as bright as the cheek.
#[test]
#[ignore]
fn dark_circles_become_like_the_cheek() {
    use crate::brush::{BELOW_EYES, Found, Part, Stroke};
    let renderer = renderer();
    // The left half is darker by 0.4 stops, and both have a wrinkle.
    let line = |x: usize, middle: f32| -0.4 * (-((x as f32 - middle) / 8.0).powi(2)).exp();
    let dark = |x: usize| if x < 300 { -0.4 } else { 0.0 };
    let photo = |x, _| 0.18 * (line(x, 150.0) + line(x, 450.0) + dark(x)).exp2();
    let photo = renderer.upload(&grey_photo(photo)).unwrap();
    let darker = BELOW_EYES + (1.0 - BELOW_EYES) * 0.5;
    let mask: Vec<u8> = (0..600 * 400)
        .map(|i| if i % 600 < 300 { darker } else { BELOW_EYES })
        .map(|value| (value * 255.0).round() as u8)
        .collect();
    let found = std::sync::Arc::new(Found::new(&mask, [600, 400]).unwrap());
    let pixels = |part: Option<Part>, light: f64, wrinkles: f64| {
        let mut stack = crate::layers::Stack::from(UNEDITED);
        let strokes = [Stroke::from_part(found.clone(), false, part, false)];
        let id = (stack.layers).add_found("Dark circles", strokes.into_iter().collect());
        stack.layers.change(id.unwrap(), |layer| {
            layer.values[DARK_CIRCLES] = light;
            layer.values[WRINKLES] = wrinkles;
            layer.values[SMOOTH_SIZE] = 100.0;
        });
        let picture = renderer.export(&photo, FULL, uncropped, &stack).unwrap();
        [60, 150, 450, 540].map(|x| picture.pixels[200 * 600 + x][1])
    };
    let part = Some(Part::BelowEyes);
    let before = pixels(part, 0.0, 0.0);
    assert!(before[3] - before[0] > 0.03, "{before:?}");
    let bright = pixels(part, 100.0, 0.0);
    assert!((bright[0] - before[3]).abs() < 0.01, "{bright:?}");
    assert!((bright[3] - before[3]).abs() < 0.005, "{bright:?}");
    // Other layers do not know where it is dark.
    assert_eq!(pixels(None, 100.0, 0.0), before);
    let [_, a, b, _] = pixels(part, 0.0, 100.0);
    let [_, c, d, _] = pixels(None, 0.0, 100.0);
    assert!(a > c + 0.005 && b > d + 0.01, "{a} {b}, {c} {d}");
}

/// Hair next to the skin must not darken it, and nothing changes outside of the mask.
#[test]
#[ignore]
fn smoothness_stays_inside_the_mask() {
    use crate::brush::{Found, Stroke};
    let renderer = renderer();
    let photo = grey_photo(|x, _| if x < 300 { 0.2 } else { 0.12 });
    let photo = renderer.upload(&photo).unwrap();
    let mask: Vec<u8> = (0..600 * 400)
        .map(|i| if i % 600 < 300 { 255 } else { 0 })
        .collect();
    let found = std::sync::Arc::new(Found::new(&mask, [600, 400]).unwrap());
    let mut stack = crate::layers::Stack::from(UNEDITED);
    let strokes = [Stroke::from_found(found, false)].into_iter().collect();
    let id = stack
        .layers
        .add_smart(crate::smart::Smart::Skin, strokes)
        .unwrap();
    let pixels = |stack: &crate::layers::Stack| {
        let picture = renderer.export(&photo, FULL, uncropped, stack).unwrap();
        picture.pixels[200 * 600..][..600].to_vec()
    };
    let before = pixels(&stack);
    stack.layers.change(id, |layer| {
        layer.values[SMOOTHNESS] = 100.0;
        layer.values[WRINKLES] = 100.0;
        layer.values[SMOOTH_SIZE] = 100.0;
    });
    let after = pixels(&stack);
    for (x, (before, after)) in before.iter().zip(&after).enumerate() {
        // One step of 255, and a few more close to the edge.
        let limit = if (270..304).contains(&x) {
            0.015
        } else {
            0.005
        };
        let change = (before[1] - after[1]).abs();
        assert!(change < limit, "{x}: {change}");
    }
}

#[test]
#[ignore]
fn smoothness_stays_inside_a_mask_of_colors() {
    let renderer = renderer();
    let (skin, wall) = ([0.3, 0.15, 0.08], [0.02, 0.05, 0.2]);
    let photo = Photo {
        pixels: (0..600 * 400)
            .map(|i| if i % 600 < 300 { skin } else { wall })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let photo = renderer.upload(&photo).unwrap();
    let mut stack = crate::layers::Stack::from(UNEDITED);
    let shape = color_mask(&[skin], Strokes::default());
    let id = stack.layers.add(shape).unwrap();
    let pixels = |stack: &crate::layers::Stack| {
        let picture = renderer.export(&photo, FULL, uncropped, stack).unwrap();
        picture.pixels[200 * 600..][..600].to_vec()
    };
    let before = pixels(&stack);
    stack.layers.change(id, |layer| {
        layer.values[SMOOTHNESS] = 100.0;
        layer.values[WRINKLES] = 100.0;
        layer.values[SMOOTH_SIZE] = 100.0;
    });
    let after = pixels(&stack);
    for (x, (before, after)) in before.iter().zip(&after).enumerate() {
        // Only a little of the wall shines in, where both colors are mixed in the smaller copies.
        let limit = if x < 300 { 0.02 } else { 0.002 };
        let change = (0..3).map(|i| (before[i] - after[i]).abs());
        let change = change.fold(0.0, f32::max);
        assert!(change < limit, "{x}: {change}");
    }
}

#[test]
fn the_face_sets_the_size_of_smoothness() {
    use crate::tools::smooth_size;
    let sizes = [0.25, 2.0, 0.03125, 0.0, 9.0].map(smooth_size);
    assert_eq!(sizes, [0.0, 100.0, -100.0, -100.0, 100.0]);
}

#[test]
#[ignore]
fn clarity_and_texture_do_not_add_noise() {
    let renderer = renderer();
    let photo = grey_photo(|x, y| {
        let noise = ((x as f32 * 12.9898 + y as f32 * 78.233).sin() * 43758.547).fract();
        0.18 * (0.03 * noise).exp2()
    });
    let noise = |edits: &[(usize, f64)]| {
        let pixel = developed(&renderer, &photo, FULL, edits);
        let area = (200..400).flat_map(|x| (100..300).map(move |y| (x, y)));
        let light: Vec<f32> = area.map(|(x, y)| pixel(x, y)[0]).collect();
        let mean = light.iter().sum::<f32>() / light.len() as f32;
        (light.iter().map(|v| (v - mean).powi(2)).sum::<f32>() / light.len() as f32).sqrt()
    };
    let before = noise(&[]);
    for setting in [CLARITY, TEXTURE] {
        let stronger = noise(&[(setting, 100.0)]) / before;
        assert!(stronger < 1.35, "{setting}: {stronger}");
        assert!(noise(&[(setting, -100.0)]) < 0.7 * before);
    }
}

/// Dark and bright squares in colored haze, which gets denser to the right.
fn hazy_photo() -> Photo {
    Photo {
        pixels: (0..600 * 400)
            .map(|i| {
                let (x, y) = (i % 600, i / 600);
                let scene: [f32; 3] = match (x / 5 + y / 5) % 3 {
                    0 => [0.01; 3],
                    1 => [0.3, 0.15, 0.05],
                    _ => [0.1, 0.2, 0.08],
                };
                let haze = match y < 80 {
                    true => 1.0,
                    false => 0.2 + 0.6 * x as f32 / 600.0,
                };
                let color = [0.6, 0.62, 0.65];
                [0, 1, 2].map(|c| scene[c] * (1.0 - haze) + color[c] * haze)
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    }
}

#[test]
#[ignore]
fn haze_can_be_removed_and_added() {
    let renderer = renderer();
    let photo = hazy_photo();
    // Between the darkest and brightest pixels, and of the colors.
    let contrast = |value: f64| {
        let pixel = developed(&renderer, &photo, FULL, &[(DEHAZE, value)]);
        let area = (400..500).flat_map(|x| (200..300).map(move |y| (x, y)));
        let pixels: Vec<_> = area.map(|(x, y)| pixel(x, y)).collect();
        let green = pixels.iter().map(|pixel| pixel[1]);
        let colorful = pixels.iter().map(|[r, _, b]| (r - b).abs());
        let range = green.clone().fold(0.0, f32::max) - green.fold(1.0, f32::min);
        (range, colorful.fold(0.0, f32::max))
    };
    let [added, before, half, removed] = [-100.0, 0.0, 50.0, 100.0].map(contrast);
    assert!(added.0 < 0.9 * before.0, "{added:?} {before:?}");
    assert!(half.0 > 1.1 * before.0, "{half:?} {before:?}");
    assert!(removed.0 > 1.5 * before.0, "{removed:?} {before:?}");
    assert!(removed.1 > 1.2 * before.1, "{removed:?} {before:?}");
}

#[test]
#[ignore]
fn haze_tool_spares_clear_photos() {
    let renderer = renderer();
    // Nothing but the color of the haze.
    let flat = grey_photo(|_, _| 0.18);
    let after = developed(&renderer, &flat, FULL, &[(DEHAZE, 100.0)]);
    let before = developed(&renderer, &flat, FULL, &[]);
    assert!((after(300, 200)[0] - before(300, 200)[0]).abs() < 0.01);

    // A dark area next to a bright one keeps its details, and the order of tones.
    let steps = grey_photo(|x, _| if x < 300 { 0.005 + x as f32 / 6e4 } else { 0.7 });
    let before = developed(&renderer, &steps, FULL, &[]);
    for (value, kept) in [(-100.0, 0.9), (50.0, 0.5), (100.0, 0.2)] {
        let after = developed(&renderer, &steps, FULL, &[(DEHAZE, value)]);
        for x in [100, 200, 280, 296] {
            let (old, new) = (before(x, 200)[0], after(x, 200)[0]);
            assert!(new > kept * old, "{value} at {x}: {old} {new}");
            assert!(new < old + 0.15, "{value} at {x}: {old} {new}");
        }
        assert!(after(280, 200)[0] > after(20, 200)[0], "{value}");
    }

    // The sky stays even next to trees with small gaps.
    let sky = Photo {
        pixels: (0..600 * 400)
            .map(|i| {
                let (x, y) = (i % 600, i / 600);
                match x < 250 && (x % 12 > 2 || y % 12 > 2) {
                    true => [0.02, 0.03, 0.01],
                    false => [0.35, 0.42, 0.5],
                }
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let after = developed(&renderer, &sky, FULL, &[(DEHAZE, 100.0)]);
    let (near, far) = (after(260, 200), after(550, 200));
    for (near, far) in near.iter().zip(far) {
        assert!((near - far).abs() < 0.08, "{near} {far}");
    }

    // Vivid colors neither turn grey nor get another hue.
    let vivid = test_photo(Orientation::Normal);
    let after = developed(&renderer, &vivid, FULL, &[(DEHAZE, 100.0)]);
    let [r, g, b] = after(150, 100);
    assert!(r > 0.5 && g < 0.15 && b < 0.15, "{r} {g} {b}");
}

#[test]
#[ignore]
fn clarity_and_haze_look_the_same_at_all_sizes_and_for_jpegs() {
    let renderer = renderer();
    let photo = hazy_photo();
    let edits = [(TEXTURE, 60.0), (CLARITY, 60.0), (DEHAZE, 60.0)];
    let average = |pixel: &dyn Fn(usize, usize) -> [f32; 3], [w, h]: [u32; 2]| {
        let (w, h) = (w as usize, h as usize);
        let area = (w / 2..w * 3 / 4).flat_map(|x| (h / 2..h * 3 / 4).map(move |y| (x, y)));
        let sum: f32 = area.map(|(x, y)| pixel(x, y)[1]).sum();
        sum / ((w * 3 / 4 - w / 2) * (h * 3 / 4 - h / 2)) as f32
    };
    let full = average(&developed(&renderer, &photo, FULL, &edits), FULL);
    let small = [150, 100];
    let small = average(&developed(&renderer, &photo, small, &edits), small);
    assert!((full - small).abs() < 0.03, "{full} {small}");

    // A photo to which the camera has already applied the curve.
    let jpeg = Photo {
        pixels: (photo.pixels.iter())
            .map(|pixel| pixel.map(|v| DEFAULT_CURVE.apply(v)))
            .collect(),
        has_curve: true,
        is_raw: false,
        kelvin: None,
        ..hazy_photo()
    };
    let raw = developed(&renderer, &photo, FULL, &edits);
    let jpeg = developed(&renderer, &jpeg, FULL, &edits);
    for (x, y) in [(50, 40), (103, 203), (402, 297), (590, 390)] {
        for (a, b) in raw(x, y).iter().zip(jpeg(x, y)) {
            assert!((a - b).abs() < 0.02, "{x} {y}: {a} {b}");
        }
    }
}

#[test]
#[ignore]
fn corrected_corners_have_no_haze_or_detail() {
    let renderer = renderer();
    let corners = knots(|distance| 1.0 + distance as f32);
    let photo = Photo {
        lens: Ok(Lens {
            name: None,
            distortion: None,
            distortion_source: Source::Database,
            fringes: None,
            corners: Some(corners),
            has_bright_corners: false,
        }),
        ..grey_photo(|x, y| {
            let from = (x as f32 - 299.5).hypot(y as f32 - 199.5);
            0.18 / (1.0 + from / 300_f32.hypot(200.0))
        })
    };
    // Also if the user wants dark corners.
    for corners_off in [0.0, 1.0] {
        let off = (13, corners_off);
        let before = developed(&renderer, &photo, FULL, &[off]);
        let after = developed(
            &renderer,
            &photo,
            FULL,
            &[off, (TEXTURE, 100.0), (CLARITY, 100.0), (DEHAZE, 100.0)],
        );
        for (x, y) in [(0, 0), (30, 380), (300, 200), (450, 100)] {
            let (a, b) = (before(x, y)[0], after(x, y)[0]);
            assert!((a - b).abs() < 0.015, "{corners_off} {x} {y}: {a} {b}");
        }
    }
}

#[test]
#[ignore]
fn glow_shines_from_bright_areas_onto_dark_ones() {
    let renderer = renderer();
    // A red lamp with soft edges, in front of a dark wall.
    let lamp = |x: usize, y: usize| {
        let away = (x as f32 - 300.0).hypot(y as f32 - 200.0);
        0.4 * (1.0 - (away - 20.0) / 20.0).clamp(0.0, 1.0)
    };
    let photo = Photo {
        pixels: (0..600 * 400)
            .map(|i| {
                let light = lamp(i % 600, i / 600);
                [0.02 + light, 0.02 + 0.2 * light, 0.02 + 0.2 * light]
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let before = developed(&renderer, &photo, FULL, &[]);
    let after = developed(&renderer, &photo, FULL, &[(GLOW, 100.0)]);
    let change = |x: usize| [0, 1].map(|c| after(x, 200)[c] - before(x, 200)[c]);
    let [red, green] = change(345);
    assert!(red > 0.05 && red > 2.0 * green, "{red} {green}");
    assert!(change(345)[0] > change(380)[0] && change(380)[0] > change(450)[0]);
    assert!(change(590)[0] < 0.02);
    // No rings: it only gets darker from the middle to the outside.
    for x in 300..599 {
        assert!(after(x + 1, 200)[0] < after(x, 200)[0] + 2e-3, "{x}");
    }
    let half = developed(&renderer, &photo, FULL, &[(GLOW, 50.0)]);
    assert!((before(345, 200)[0]..after(345, 200)[0]).contains(&half(345, 200)[0]));

    // The same in a small size, and nothing in even areas.
    let small = developed(&renderer, &photo, [300, 200], &[(GLOW, 100.0)]);
    let (a, b) = (after(361, 200)[0], small(180, 100)[0]);
    assert!((a - b).abs() < 0.02, "{a} {b}");
    let even = grey_photo(|_, _| 0.4);
    let before = developed(&renderer, &even, FULL, &[])(20, 200)[0];
    let after = developed(&renderer, &even, FULL, &[(GLOW, 100.0)])(20, 200)[0];
    assert!((before - after).abs() < 2e-3, "{before} {after}");
}

/// Writes a real photo with more and more glow to target.
/// `RAW_FILE=photo.arw EXPOSURE=1.5 cargo test glow_of_a_real_photo -- --ignored`
#[test]
#[ignore]
fn glow_of_a_real_photo() {
    let Some(raw) = std::env::var_os("RAW_FILE") else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let exposure = std::env::var("EXPOSURE").map_or(0.0, |value| value.parse().unwrap());
    let path = PathBuf::from(raw);
    let renderer = renderer();
    let photo = renderer.upload(&raw::load(&path).unwrap()).unwrap();
    let size = photo.size() * (1600.0 / photo.size().max_elem());
    let size = [size.x as u32, size.y as u32];
    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
    let corners = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]];
    for glow in [0.0, 30.0, 60.0, 100.0] {
        let mut values = UNEDITED;
        values[0] = exposure;
        values[GLOW] = glow;
        let picture = renderer
            .picture(&photo, corners, &values.into(), size)
            .unwrap();
        image::RgbaImage::from_raw(size[0], size[1], picture)
            .unwrap()
            .save(format!("target/glow-{name}-{glow}.png"))
            .unwrap();
    }
}

/// Writes a real photo with different settings to target, and tells the time.
/// `RAW_FILE=photo.arw cargo test --release
/// clarity_and_haze_of_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn clarity_and_haze_of_a_real_photo() {
    let Some(raw) = std::env::var_os("RAW_FILE") else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let path = PathBuf::from(raw);
    let photo = raw::load(&path).unwrap();
    let average = |[x, y]: [usize; 2], [right, bottom]: [usize; 2]| {
        let mut sum = [0.0; 3];
        for pixel in (y..bottom).flat_map(|y| &photo.pixels[y * photo.width..][x..right]) {
            sum = [0, 1, 2].map(|c| sum[c] + pixel[c]);
        }
        sum.map(|sum| sum / ((right - x) * (bottom - y)) as f32)
    };
    let start = Instant::now();
    let measured = crate::local::measure([photo.width, photo.height], average, None);
    println!("measured in {:.1?}: {:?}", start.elapsed(), measured.haze);

    let renderer = renderer();
    let loaded = renderer.upload(&photo).unwrap();
    let height = (1200 * photo.height / photo.width) as u32;
    let settings = [
        ("original", CLARITY, 0.0),
        ("texture", TEXTURE, 60.0),
        ("texture-full", TEXTURE, 100.0),
        ("texture-less", TEXTURE, -60.0),
        ("clarity", CLARITY, 60.0),
        ("clarity-full", CLARITY, 100.0),
        ("clarity-less", CLARITY, -100.0),
        ("dehaze", DEHAZE, 50.0),
        ("dehaze-full", DEHAZE, 100.0),
        ("dehaze-less", DEHAZE, -100.0),
    ];
    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
    for (name_of_edit, setting, value) in settings {
        let mut values = UNEDITED;
        values[setting] = value;
        let size = [1200, height];
        // All of it, and the middle at 100%.
        let part = vec2(1200.0, height as f32) / vec2(photo.width as f32, photo.height as f32);
        for (view, part) in [("", vec2(1.0, 1.0)), ("-middle", part)] {
            let to_photo = |at: Vec2| {
                let at = vec2(0.5, 0.5) + (at - vec2(0.5, 0.5)) * part;
                [at.x, at.y, 1.0]
            };
            let picture = renderer
                .export(&loaded, size, to_photo, &values.into())
                .unwrap();
            let image = image::RgbImage::from_fn(1200, height, |x, y| {
                let pixel = picture.pixels[(y * 1200 + x) as usize];
                image::Rgb(pixel.map(|v| (v * 255.0).round() as u8))
            });
            let file = format!("target/local-{name}-{name_of_edit}{view}.png");
            image.save(file).unwrap();
        }
    }
}

#[test]
#[ignore]
fn vignette_follows_the_crop() {
    let grey = Photo {
        pixels: vec![[0.18; 3]; 600 * 400],
        ..test_photo(Orientation::Normal)
    };
    let mut h = gpu_app(&grey);
    h.state_mut().values[11] = -100.0;
    h.run();
    // Close to the left edge, halfway up, and in the middle.
    let side = pixel(&mut h, 0.05, 0.5)[0];
    assert!(side < shown_grey() - 20);
    assert!(pixel(&mut h, 0.5, 0.5)[0].abs_diff(shown_grey()) <= 1);
    // The same half of the photo, cut out: its edge is as dark as the one of
    // the whole photo, although it is in the middle of it.
    h.state_mut().crop = Some(Crop {
        rect: Rect::from_min_max(pos2(0.5, 0.25), pos2(1.0, 0.75)),
        ..Crop::WHOLE
    });
    h.run();
    assert!(pixel(&mut h, 0.05, 0.5)[0].abs_diff(side) <= 2);
}

#[test]
#[ignore]
fn histogram_follows_the_edits() {
    let grey = Photo {
        pixels: vec![[0.18; 3]; 600 * 400],
        ..test_photo(Orientation::Normal)
    };
    let mut h = gpu_app(&grey);
    let peak = |app: &App| {
        let counts = app.histogram.as_ref()?.counts()?;
        counts.bins[0].iter().position(|count| *count > 600_000)
    };
    let expected = usize::from(shown_grey()) / 2;
    wait_until(&mut h, |app| {
        peak(app).is_some_and(|peak| peak.abs_diff(expected) <= 1)
    });
    h.state_mut().values[0] = 1.0;
    wait_until(&mut h, |app| {
        peak(app).is_some_and(|peak| peak > expected + 10)
    });
    h.state_mut().compare = true;
    wait_until(&mut h, |app| {
        peak(app).is_some_and(|peak| peak.abs_diff(expected) <= 1)
    });
}

#[test]
#[ignore]
fn tone_curve_shows_the_tones_it_changes() {
    let grey = Photo {
        pixels: vec![[0.18; 3]; 600 * 400],
        ..test_photo(Orientation::Normal)
    };
    let mut h = gpu_app(&grey);
    let peak = |histogram: &Option<Histogram>| {
        let counts = histogram.as_ref()?.counts()?;
        counts.bins[0].iter().position(|count| *count > 600_000)
    };
    let expected = usize::from(shown_grey()) / 2;
    let is_near = |peak: Option<usize>, x: usize| peak.is_some_and(|peak| peak.abs_diff(x) <= 1);
    h.run();
    assert_eq!(peak(&h.state().curve_histogram), None, "not shown");

    // It stays in place when the curve changes, unlike the one of the result.
    let flat = Curve::from_points(&[[0.0, 90.0], [100.0, 90.0]]).unwrap();
    h.state_mut().values.curves[0] = flat;
    h.state_mut().tools.search = "tone curve".to_owned();
    wait_until(&mut h, |app| {
        is_near(peak(&app.histogram), 115) && is_near(peak(&app.curve_histogram), expected)
    });
    // The curve for red gets what the one for all colors has made.
    h.get_by_label("Red").click();
    wait_until(&mut h, |app| is_near(peak(&app.curve_histogram), 115));
}

#[test]
#[ignore]
fn ends_of_the_tone_curve_are_found_and_picked() {
    // From 20 % to 70 % on the screen, without plain black or white.
    let photo = grey_photo(|x, _| DEFAULT_CURVE.invert((0.2 + 0.5 * x as f32 / 599.0).powf(2.2)));
    let mut h = gpu_app(&photo);
    let area = canvas(&h);
    h.state_mut().tools.search = "tone curve".to_owned();
    wait_until(&mut h, |app| {
        let histogram = app.curve_histogram.as_ref();
        histogram.is_some_and(|histogram| histogram.counts().is_some())
    });
    h.run();
    let ends = |app: &App, curve: usize| {
        let points = app.values.curves[curve].points();
        [points[0], points[points.len() - 1]]
    };
    let is_near = |[low, high]: [[f64; 2]; 2], x: [f64; 2]| {
        let near = (low[0] - x[0]).abs() < 2.5 && (high[0] - x[1]).abs() < 2.5;
        near && low[1] == 0.0 && high[1] == 100.0
    };

    h.get_by_label("Auto levels").click();
    h.run();
    let found = ends(h.state(), 0);
    assert!(is_near(found, [20.0, 70.0]), "{found:?}");
    // There is nothing left to do.
    h.get_by_label("Auto levels").click();
    h.run();
    assert_eq!(ends(h.state(), 0), found);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(h.state().values.curves, UNEDITED.curves);

    // The old curve does not matter for what is picked.
    h.state_mut().values.curves[0] = Curve::from_points(&[[0.0, 50.0], [100.0, 60.0]]).unwrap();
    for (button, end, x) in [
        ("Pick black", End::Black, 0.2),
        ("Pick white", End::White, 0.8),
    ] {
        h.get_by_label(button).click();
        h.run();
        assert_eq!(h.state().picking, Some(Picking::End(end)));
        let before = h.state().values;
        click(&mut h, area.lerp_inside(vec2(x, 0.5)));
        wait_until(&mut h, |app| app.values != before);
        assert_eq!(h.state().picking, None);
    }
    let picked = ends(h.state(), 0);
    assert!(is_near(picked, [30.0, 60.0]), "{picked:?}");

    // For a single color, in a layer.
    let id = add_layer(&mut h, EVERYWHERE);
    h.state_mut().selected = id;
    // It would push the buttons out of the window.
    h.state_mut().tools.layers_open = false;
    h.run_steps(30);
    h.state_mut().values = UNEDITED;
    h.get_by_label("Red").click();
    h.run_steps(3);
    h.get_by_label("Pick black").click();
    h.run_steps(3);
    assert_eq!(h.state().picking, Some(Picking::End(End::Black)));
    click(&mut h, area.lerp_inside(vec2(0.5, 0.5)));
    wait_until(&mut h, |app| *app.selected_values() != UNEDITED);
    let curves = h.state().selected_values().curves;
    assert_eq!(h.state().values, UNEDITED);
    assert_eq!(curves[0], Curve::NEUTRAL);
    let [x, y] = curves[1].points()[0];
    assert!((x - 45.0).abs() < 2.5 && y == 0.0, "{x} {y}");
}

/// Gray, with a white area of this size in the middle and black at the left edge.
fn photo_with_lost_areas(white: usize) -> Photo {
    let (width, height) = (3000_usize, 2000_usize);
    let pixels = (0..width * height)
        .map(|i| {
            let (x, y) = (i % width, i / width);
            let is_white = x.abs_diff(width / 2) < white / 2 && y.abs_diff(height / 2) < white / 2;
            match (is_white, x < width / 10) {
                (true, _) => [1.0; 3],
                (_, true) => [0.0; 3],
                _ => [0.18; 3],
            }
        })
        .collect();
    Photo {
        width,
        height,
        pixels,
        ..test_photo(Orientation::Normal)
    }
}

#[test]
#[ignore]
fn lost_areas_are_marked() {
    let mut h = gpu_app(&photo_with_lost_areas(300));
    let look = |h: &mut Harness<'_, App>| {
        h.run();
        // In the black, white and gray part.
        [0.05, 0.5, 0.75].map(|x| pixel(h, x, 0.5))
    };
    let is_red = |[r, g, b]: [u8; 3]| r > 200 && g < 60 && b < 60;
    let is_blue = |[r, g, b]: [u8; 3]| b > 200 && r < 80 && g < 120;
    let normal = look(&mut h);
    assert!(normal[0] == [0; 3] && normal[1] == [255; 3], "{normal:?}");

    press(&mut h, Key::J);
    let [black, white, gray] = look(&mut h);
    assert!(is_blue(black) && is_red(white), "{black:?} {white:?}");
    assert_eq!(gray, normal[2]);
    press(&mut h, Key::J);
    assert_eq!(look(&mut h), normal);

    // Pointing at a corner is enough, and a click keeps it.
    let corner = h.get_by_label("Show lost highlights").rect().center();
    h.hover_at(corner);
    let marked = look(&mut h);
    assert!(is_red(marked[1]) && marked[0] == [0; 3], "{marked:?}");
    click(&mut h, corner);
    h.hover_at(pos2(5.0, 5.0));
    let marked = look(&mut h);
    assert!(is_red(marked[1]) && marked[0] == [0; 3], "{marked:?}");
    // They are gone with the highlights.
    h.state_mut().values[0] = -1.0;
    assert!(!is_red(look(&mut h)[1]));
}

#[test]
#[ignore]
fn small_lost_areas_are_found() {
    for (white, expected) in [(24, true), (0, false)] {
        let mut h = gpu_app(&photo_with_lost_areas(white));
        wait_until(&mut h, |app| {
            app.histogram.as_ref().unwrap().counts().is_some()
        });
        let counts = h.state().histogram.as_ref().unwrap().counts().unwrap();
        assert_eq!(counts.lost_highlights(), [expected; 3]);
        assert!(counts.has_lost_shadows());
    }
}

#[test]
#[ignore]
fn histogram_shows_the_color_below_the_pointer() {
    let mut h = gpu_app(&test_photo(Orientation::Rotate90));
    // Depends on the place in the cropped photo.
    h.state_mut().values[11] = -100.0;
    h.state_mut().crop = Some(Crop {
        rect: Rect::from_min_max(pos2(0.1, 0.2), pos2(0.9, 0.9)),
        ..Crop::WHOLE
    });
    h.run();
    for (x, y) in [(0.4, 0.3), (0.6, 0.3), (0.4, 0.7), (0.35, 0.9)] {
        let at = canvas(&h).lerp_inside(vec2(x, y));
        h.hover_at(at);
        h.step();
        wait_until(&mut h, |app| app.probe.as_ref().unwrap().color.is_some());
        h.run_steps(20);
        let expected = pixel(&mut h, x, y);
        let color = h.state().probe.as_ref().unwrap().color.unwrap();
        let color = color.map(|value| (value * 255.0).round() as u8);
        assert!(far(color, expected) <= 2, "{color:?} {expected:?}");
        let [r, g, b] = color;
        h.get_by_label(&format!("R {r} G {g} B {b}"));
    }
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    assert!(h.state().probe.as_ref().unwrap().color.is_none());
    h.get_by_label("No camera data");
}

/// Prints how long it takes: `cargo test --release -- --ignored --nocapture histogram_speed`
#[test]
#[ignore]
fn histogram_speed() {
    let photo = Photo {
        width: 6000,
        height: 4000,
        pixels: (0..6000 * 4000)
            .map(|i| [(i % 6000) as f32 / 6000.0; 3])
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let renderer = renderer();
    let photo = renderer.upload(&photo).unwrap();
    let corners = [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)];
    let ctx = eframe::egui::Context::default();
    let mut histogram = Histogram::new(renderer);
    let mut times = Vec::new();
    for i in 0..60 {
        let mut values = UNEDITED;
        values[0] = f64::from(i) / 100.0;
        let stack = values.into();
        let before = histogram.counts().cloned();
        let start = Instant::now();
        while histogram.counts() == before.as_ref() {
            histogram.update(&ctx, Some((&photo, corners.map(uncropped), &stack)));
        }
        times.push(start.elapsed());
    }
    times.sort();
    println!("median {:?}, slowest {:?}", times[30], times[59]);
}

#[test]
#[ignore]
fn compare_shows_the_original() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    h.state_mut().values[0] = 1.0;
    h.run();
    assert!(pixel(&mut h, 0.6, 0.6)[0] > shown_grey() + 20);
    // Works by key even though the slider has the focus.
    let center = center(&h, "Contrast");
    click(&mut h, center);
    h.key_press(Key::B);
    h.run();
    assert!(pixel(&mut h, 0.6, 0.6)[0].abs_diff(shown_grey()) <= 1);
    h.get_by_label("Compare").click();
    h.run();
    assert!(pixel(&mut h, 0.6, 0.6)[0] > shown_grey() + 20);
    // There is no space for the button in this window.
    h.state_mut().reset_edits();
    h.run();
    assert_eq!(h.state().values, raw_start());
}

/// As if the photo had been denoised to a single colour.
fn add_denoised(h: &mut Harness<'_, App>, pixel: [f32; 3]) {
    let app = h.state_mut();
    let renderer = app.renderer.clone().unwrap();
    let image = Image {
        width: 600,
        pixels: vec![pixel; 600 * 400],
    };
    let denoised = renderer.upload_denoised(&image);
    let photo = app.current.clone().unwrap();
    let photo = app.loader.as_mut().unwrap().get_full(&photo).unwrap();
    renderer.add_denoised(photo, denoised, denoise::Method::Ai);
}

#[test]
#[ignore]
fn denoise_strength_mixes_with_the_original() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let grey = pixel(&mut h, 0.7, 0.7);
    // Not denoised yet, so nothing may change.
    h.state_mut().values[DENOISE] = 100.0;
    h.run();
    assert_eq!(pixel(&mut h, 0.7, 0.7), grey);
    add_denoised(&mut h, [0.5; 3]);
    h.run();
    let clean = pixel(&mut h, 0.7, 0.7);
    assert!(clean[0] > grey[0] + 30);
    assert_eq!(pixel(&mut h, 0.3, 0.3), clean);
    h.state_mut().values[DENOISE] = 50.0;
    h.run();
    let half = pixel(&mut h, 0.7, 0.7);
    assert!(half[0] > grey[0] + 10 && half[0] < clean[0] - 10);
    h.state_mut().compare = true;
    h.run();
    assert_eq!(pixel(&mut h, 0.7, 0.7), grey);
    h.state_mut().compare = false;
    h.run();
    assert_eq!(pixel(&mut h, 0.7, 0.7), half);
    // Otherwise, it would be too far down.
    h.state_mut().tools.search = "noise".to_owned();
    h.run();
    h.get_by_label("Hide the effect of Noise reduction").click();
    h.run();
    h.render().unwrap().save("target/hidden.png").unwrap();
    h.state_mut().tools.search.clear();
    // `pixel` needs the slider "Exposure".
    h.state_mut().tools.tab = Tab::Light;
    h.run();
    assert_eq!(pixel(&mut h, 0.7, 0.7), grey);
}

#[test]
#[ignore]
fn denoising_asks_before_downloading() {
    let folder = Folder::new("denoise");
    let model = folder.0.join("models/model.onnx");
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let ctx = h.ctx.clone();
    h.state_mut().enable_denoise(&ctx, model.clone(), None);
    // High enough to reach the tool without scrolling.
    h.set_size(vec2(SIZE.x, 1100.0));
    h.state_mut().tools.tab = Tab::Detail;
    h.run();
    // Works at once, without the network.
    h.get_by_label("Denoise").click();
    h.run();
    let mut classic = raw_start();
    (classic[DENOISE], classic[DENOISE_CLASSIC]) = (100.0, 1.0);
    assert_eq!(h.state().values, classic);
    assert!(h.query_by_label("Download the denoise model?").is_none());
    h.render()
        .unwrap()
        .save("target/denoise-method.png")
        .unwrap();
    h.get_by_label("AI").click();
    h.run();
    h.get_by_label("Download the denoise model?");
    h.render()
        .unwrap()
        .save("target/denoise-dialog.png")
        .unwrap();
    h.get_by_label("Cancel").click();
    h.run();
    assert!(h.query_by_label("Download the denoise model?").is_none());
    assert_eq!(h.state().values, classic);

    // A layer keeps the method, which is the one of the whole photo.
    let id = add_layer(&mut h, linear([0.5, 0.4], [0.5, 0.6]));
    h.state_mut().selected = id;
    h.state_mut()
        .change_selected(|values| values[DENOISE] = 50.0);
    h.state_mut().values[DENOISE] = 0.0;
    h.run();
    h.get_by_label("Classic");
    assert_eq!(h.state().values, {
        let mut values = classic;
        values[DENOISE] = 0.0;
        values
    });
    // Without any noise reduction, the photo is not edited.
    h.state_mut()
        .change_selected(|values| values[DENOISE] = 0.0);
    h.run();
    assert!(h.query_by_label("Classic").is_none());
    assert_eq!(h.state().values, raw_start());
    h.state_mut().selected = BACKGROUND;

    // Pasted edits can ask for it as well, but do not download on their own.
    h.state_mut().values[DENOISE] = 60.0;
    h.run();
    h.get_by_label("Needs a model that has to be downloaded once");
    h.get_by_label("Download…").click();
    h.run();
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().confirm_download);
    assert!(!model.exists() && !model.parent().unwrap().exists());
}

#[test]
#[ignore]
fn denoising_starts_with_the_method_chosen_last() {
    let folder = Folder::new("denoise-method");
    let file = folder.0.join("settings.json");
    let load = || SettingsDialog::new(Some(file.clone()), Default::default());
    // Denoises a photo after a start of the app. Returns the method at first.
    let denoise = |choice: &str| {
        let mut h = gpu_app(&test_photo(Orientation::Normal));
        h.state_mut().use_settings(load());
        h.set_size(vec2(SIZE.x, 1100.0));
        h.state_mut().tools.tab = Tab::Detail;
        h.run();
        h.get_by_label("Denoise").click();
        h.run();
        let method = h.state().values.denoise_method();
        h.get_by_label(choice).click();
        h.run();
        method
    };
    // Without a denoiser, the app assumes that the network is there.
    assert_eq!(denoise("Classic"), denoise::Method::Ai);
    assert_eq!(denoise("AI"), denoise::Method::Classic);
    assert_eq!(denoise("AI"), denoise::Method::Ai);
}

#[test]
#[ignore]
fn photos_that_cannot_be_denoised_say_why() {
    let mut h = gpu_app(&Photo {
        can_denoise: Err("Only works with RAW photos"),
        ..test_photo(Orientation::Normal)
    });
    h.state_mut().tools.tab = Tab::Detail;
    h.state_mut().values[DENOISE] = 100.0;
    h.run();
    h.get_by_label("Only works with RAW photos");
    // Only the one of the sharpening.
    assert_eq!(
        h.get_all_by_role_and_label(Role::Slider, "Amount").count(),
        1
    );
    assert!(!h.state().needs_denoise());
}

/// The whole way, from the button to the main view and the cache. Without `MODEL`, it uses the
/// classic method.
/// `RAW_FILE=photo.arw MODEL=okeinla.onnx cargo test --release
/// denoising_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn denoising_a_real_photo() {
    let Some(raw) = std::env::var_os("RAW_FILE") else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let folder = Folder::new("denoise-main");
    let (method, model) = match std::env::var_os("MODEL") {
        Some(model) => (denoise::Method::Ai, PathBuf::from(model)),
        None => (denoise::Method::Classic, folder.0.join("missing.onnx")),
    };
    let photo = folder.0.join("a.ARW");
    fs::copy(raw, &photo).unwrap();
    let cache = folder.0.join("cache");
    let start = |value: f64| {
        let mut h = gpu_harness(None);
        let ctx = h.ctx.clone();
        let (model, cache) = (model.clone(), Some(cache.clone()));
        h.state_mut().enable_denoise(&ctx, model, cache);
        h.set_size(vec2(SIZE.x, 1100.0));
        h.state_mut().tools.tab = Tab::Detail;
        h.state_mut().open(&ctx, photo.clone());
        wait_until(&mut h, |app| {
            let loader = app.loader.as_ref().unwrap();
            loader.is_complete(&photo)
        });
        h.run_steps(5);
        assert_eq!(h.state().values[DENOISE], value);
        h
    };
    let is_denoised = |app: &App| {
        let photo = app.loader.as_ref().unwrap().get(&photo);
        photo.is_some_and(|photo| photo.unwrap().is_denoised(method))
    };
    let wait = |h: &mut Harness<'_, App>, done: &dyn Fn(&App) -> bool| {
        let start = Instant::now();
        while !done(h.state()) {
            assert!(start.elapsed() < Duration::from_secs(50), "timeout");
            std::thread::sleep(Duration::from_millis(20));
            h.step();
        }
        start.elapsed()
    };
    let progress = |app: &App| match app.denoiser.as_ref().unwrap().status(&photo, method, true) {
        denoise::Status::Working { progress, slow } => {
            assert!(!slow, "the graphics card failed");
            progress
        }
        status => panic!("{status:?}"),
    };

    let mut h = start(0.0);
    h.get_by_label("Denoise").click();
    wait(&mut h, &|app| progress(app) > 0.0);
    h.render().unwrap().save("target/denoising.png").unwrap();
    // Turning it off stops it.
    h.get_by_label("Cancel").click();
    h.run_steps(5);
    assert_eq!(h.state().values[DENOISE], 0.0);
    std::thread::sleep(Duration::from_secs(1));
    h.run_steps(5);
    assert!(!is_denoised(h.state()));

    h.get_by_label("Denoise").click();
    h.run_steps(2);
    println!("denoised in {:?}", wait(&mut h, &is_denoised));
    h.state_mut().view.set_zoom(1.0);
    h.run_steps(20);
    h.render().unwrap().save("target/denoised.png").unwrap();
    // Waits until the result and the edits are stored.
    wait(&mut h, &|_| {
        fs::read_dir(&cache).unwrap().flatten().any(|file| {
            file.path()
                .extension()
                .is_some_and(|extension| extension == "bin")
        })
    });
    h.run_steps(60);
    drop(h);

    let mut h = start(100.0);
    let time = wait(&mut h, &is_denoised);
    println!("restored in {time:?}");
    assert!(time < Duration::from_secs(5));
}

#[test]
#[ignore]
fn wheel_zooms_and_dragging_pans() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let area = canvas(&h);
    // Zoom into the red corner: it then covers the middle too.
    let corner = area.lerp_inside(vec2(0.25, 0.35));
    h.hover_at(corner);
    h.step();
    for _ in 0..10 {
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, 1.0),
            modifiers: Modifiers::NONE,
        });
    }
    h.run();
    assert!(!h.state().view.is_fit());
    let [r, g, _] = pixel(&mut h, 0.6, 0.6);
    assert!(r > 150 && g < 50);
    // Drag to the left until the green corner is there.
    for _ in 0..8 {
        let (from, to) = (
            area.lerp_inside(vec2(0.9, 0.5)),
            area.lerp_inside(vec2(0.1, 0.5)),
        );
        drag(&mut h, from, to, Modifiers::NONE);
    }
    let [r, g, _] = pixel(&mut h, 0.6, 0.6);
    assert!(g > 150 && r < 50, "{r} {g}");
    h.get_by_label("Fit").click();
    h.run();
    assert!(h.state().view.is_fit());
}

#[test]
#[ignore]
fn two_fingers_zoom_at_the_pointer() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let corner = canvas(&h).lerp_inside(vec2(0.25, 0.35));
    let swipe = |h: &mut Harness<'static, App>, distance: f32| {
        for _ in 0..20 {
            h.event(Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, distance / 20.0),
                modifiers: Modifiers::NONE,
            });
            h.step();
        }
        h.run();
    };
    h.hover_at(corner);
    h.step();
    swipe(&mut h, 400.0);
    assert!(!h.state().view.is_fit());
    // The red corner was under the pointer, and now covers the middle too.
    let [r, g, _] = pixel(&mut h, 0.6, 0.6);
    assert!(r > 150 && g < 50, "{r} {g}");
    swipe(&mut h, -500.0);
    assert!(h.state().view.is_fit());
}

#[test]
#[ignore]
fn navigator_moves_and_zooms_the_view() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    // The whole photo is visible, so there is nothing to move.
    assert!(h.query_by_label("Visible part of the photo").is_none());
    h.state_mut().view.set_zoom(4.0);
    h.run();
    let area = h.get_by_label("Visible part of the photo").rect();
    let image = area.shrink(6.0);
    let at = |x, y| image.lerp_inside(vec2(x, y));
    let color = |h: &mut Harness<'_, App>, pos: Pos2| {
        let image = h.render().unwrap();
        image.get_pixel(pos.x as u32, pos.y as u32).0
    };
    // The main view and the navigator do not disturb each other.
    let [r, g, b, _] = color(&mut h, at(0.03, 0.03));
    assert!(r > 50 && r < 150 && g < 50 && b < 50, "shaded: {r} {g} {b}");
    // Click a place: green.
    click(&mut h, at(0.75, 0.25));
    h.run();
    let center = |h: &Harness<'_, App>| h.state().view.visible().center().to_vec2();
    assert!((center(&h) - vec2(0.75, 0.25)).length() < 0.02);
    let [r, g, _] = pixel(&mut h, 0.5, 0.5);
    assert!(g > 150 && r < 50, "{r} {g}");
    // Drag the frame by a corner of it: it does not jump to the pointer.
    let grab = at(0.75, 0.25) + vec2(8.0, 5.0);
    drag(
        &mut h,
        grab,
        grab + at(0.25, 0.75).to_vec2() - at(0.75, 0.25).to_vec2(),
        Modifiers::NONE,
    );
    assert!((center(&h) - vec2(0.25, 0.75)).length() < 0.02);
    assert!(pixel(&mut h, 0.5, 0.5)[2] > 150);
    // Far outside, it stops at the edges.
    drag(&mut h, at(0.25, 0.75), at(3.0, 3.0), Modifiers::NONE);
    let max = h.state().view.visible().max;
    assert!((max - pos2(1.0, 1.0)).length() < 1e-3);

    // The wheel zooms towards the pointer.
    h.state_mut().view.set_zoom(2.0);
    h.run();
    h.hover_at(at(0.25, 0.25));
    h.step();
    for _ in 0..12 {
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, 1.0),
            modifiers: Modifiers::NONE,
        });
    }
    h.run();
    assert_eq!(h.state().view.zoom(), 8.0);

    // Double-click for the whole photo, which needs no navigator.
    click(&mut h, at(0.9, 0.9));
    click(&mut h, at(0.9, 0.9));
    h.run_steps(30);
    assert!(h.state().view.is_fit());
    assert!(h.query_by_label("Visible part of the photo").is_none());
}

#[test]
#[ignore]
fn navigator_can_be_hidden() {
    let folder = Folder::new("navigator");
    let file = folder.0.join("tools.json");
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    h.state_mut().tools = ToolsPanel::load(file.clone());
    h.state_mut().view.set_zoom(4.0);
    h.run();
    let is_shown = |h: &Harness<'_, App>| h.query_by_label("Visible part of the photo").is_some();
    assert!(is_shown(&h));
    let card = h.get_by_label("Visible part of the photo").rect();
    h.hover_at(card.center());
    h.run();
    h.get_by_label("Hide the navigator").click();
    h.run();
    assert!(!is_shown(&h));
    h.state_mut().tools = ToolsPanel::load(file);
    h.run();
    assert!(!is_shown(&h));
    h.get_by_label("Show the navigator").click();
    h.run();
    assert!(is_shown(&h));
}

#[test]
fn layers_expand_below_what_is_edited() {
    let mut h = app(0.0);
    let top = |h: &Harness<'_, App>, name| h.get_by_label(name).rect().top();
    let before = top(&h, "Tone");
    // There is nothing to expand yet.
    h.get_by_label("Layers").click();
    h.run();
    assert_eq!(top(&h, "Tone"), before);

    add_layer(&mut h, EVERYWHERE);
    assert!(h.query_by_label("Layer: Layer 1").is_some());
    assert!(top(&h, "Tone") > before);
    let at = h.get_by_label("Layers").rect().left_center() + vec2(30.0, 0.0);
    click(&mut h, at);
    h.run();
    assert!(h.query_by_label("Layer: Layer 1").is_none());
    assert_eq!(top(&h, "Tone"), before);
}

#[test]
fn tabs_end_the_search() {
    let mut h = app(0.0);
    h.state_mut().tools.search = "yellow".to_owned();
    h.run();
    assert!(!has_slider(&h, "Exposure"));
    open_tab(&mut h, "Light");
    assert!(h.state().tools.search.is_empty() && has_slider(&h, "Exposure"));
}

/// The frame on the screen. The crop tool must be active.
fn frame(h: &Harness<'_, App>) -> Rect {
    let area = canvas_while_cropping(h);
    h.state().crop_tool.as_ref().unwrap().frame(area)
}

fn canvas_while_cropping(h: &Harness<'_, App>) -> Rect {
    let top = h.get_by_role_and_label(Role::Button, "Compare").rect();
    // Panels are 310 and `WIDTH` wide, and the toolbar has a margin of 8.
    Rect::from_min_max(
        pos2(310.0, top.bottom() + 8.0),
        pos2(SIZE.x - WIDTH, SIZE.y),
    )
}

#[test]
#[ignore]
fn cropping_with_the_mouse() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    h.key_press(Key::R);
    h.run();
    let start = frame(&h);
    // Leave only the green corner.
    drag(&mut h, start.left_bottom(), start.center(), Modifiers::NONE);
    let cropped = frame(&h);
    assert!((cropped.min.x - start.center().x).abs() < 1.5);
    assert!((cropped.max.y - start.center().y).abs() < 1.5);
    h.key_press(Key::Enter);
    h.run();
    assert!(h.state().crop_tool.is_none());
    let crop = h.state().crop.unwrap();
    assert!((crop.rect.width() - 0.5).abs() < 0.01, "{crop:?}");
    for (x, y) in [(0.3, 0.45), (0.7, 0.45), (0.3, 0.55), (0.7, 0.55)] {
        let [r, g, b] = pixel(&mut h, x, y);
        assert!(g > 150 && r < 50 && b < 50, "{r} {g} {b}");
    }

    // Move the frame down to the grey corner, but cancel.
    h.get_by_role_and_label(Role::Button, "Crop").click();
    h.run();
    let before = frame(&h);
    let (from, down) = (before.center(), vec2(0.0, 900.0));
    drag(&mut h, from, from + down, Modifiers::NONE);
    assert!((frame(&h).max.y - start.max.y).abs() < 1.5);
    h.key_press(Key::Escape);
    h.run();
    assert_eq!(h.state().crop, Some(crop));

    // Reset all also removes the crop.
    // There is no space for the button in this window.
    h.state_mut().reset_edits();
    h.run();
    assert_eq!(h.state().crop, None);
    assert!(pixel(&mut h, 0.4, 0.4)[0] > 150);
}

#[test]
#[ignore]
fn crop_starts_with_the_last_shape() {
    let folder = Folder::new("crop-shape");
    let file = folder.0.join("settings.json");
    let load = || SettingsDialog::new(Some(file.clone()), Default::default());
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    h.state_mut().settings = load();
    let ratio = |h: &Harness<'_, App>| frame(h).aspect_ratio();
    let mut crop = |shape: Option<&str>, end: Key| {
        h.state_mut().crop = None;
        // As after a restart.
        h.state_mut().settings = load();
        h.key_press(Key::R);
        h.run();
        let start = ratio(&h);
        if let Some(shape) = shape {
            h.get_by_label(shape).click();
            h.run();
        }
        h.key_press(end);
        h.run();
        assert!(h.state().crop_tool.is_none());
        start
    };
    let is_square = |ratio: f32| (ratio - 1.0).abs() < 0.01;
    assert!(!is_square(crop(Some("1:1"), Key::Escape)));
    assert!(!is_square(crop(Some("1:1"), Key::Enter)), "was cancelled");
    assert!(is_square(crop(Some("Free"), Key::Enter)));
    assert!(!is_square(crop(None, Key::Enter)));

    // A photo with a crop keeps its own shape.
    let own = Crop {
        rect: Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 0.5)),
        ..Crop::WHOLE
    };
    h.state_mut().settings.set_crop_aspect(Some(1)).unwrap();
    h.state_mut().crop = Some(own);
    for _ in 0..2 {
        h.key_press(Key::R);
        h.run();
    }
    assert_eq!(h.state().crop, Some(own));
    assert_eq!(h.state().settings.settings.crop_aspect, Some(1));
}

/// A wall with dark windows, by a camera that was pointed upwards by this angle.
fn leaning_house(vertical: f64) -> image::RgbImage {
    let (sin, cos) = vertical.to_radians().sin_cos();
    // Without EXIF data, the app assumes 28 mm.
    let focal = 1200.0 * 28.0 / 36.0;
    image::RgbImage::from_fn(1200, 800, |x, y| {
        let mut sum = 0.0;
        for (dx, dy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
            let x = (f64::from(x) + dx - 600.0) / focal;
            let y = (f64::from(y) + dy - 400.0) / focal;
            let depth = y * sin + cos;
            let place = [x / depth / 0.2, (y * cos - sin) / depth / 0.25];
            let is_window = (place.map(|v| v - v.floor()).iter()).all(|v| (0.3..0.7).contains(v));
            sum += if is_window { 60.0 } else { 180.0 };
        }
        image::Rgb([(sum / 4.0) as u8; 3])
    })
}

#[test]
#[ignore]
fn perspective_is_corrected_with_guides_and_automatically() {
    let folder = Folder::new("perspective");
    let file = folder.0.join("a.jpg");
    write_jpeg(&file, &leaning_house(15.0), Vec::new());
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    let photo = vec2(1200.0, 800.0);
    let perspective = |h: &Harness<'_, App>| {
        let crop = h.state().crop_tool.as_ref().unwrap().crop();
        crop.map_or(crate::perspective::Perspective::NONE, |crop| {
            crop.perspective
        })
    };
    wait_until(&mut h, |app| {
        app.info.get().is_some() && app.loader.as_ref().unwrap().is_complete(&file)
    });
    h.key_press(Key::R);
    h.run();
    assert!(has_slider(&h, "Aspect"));

    // Along the edges of two windows.
    h.key_press(Key::G);
    h.run();
    // For a place on the wall; the photo is still as it was taken.
    let on_screen = |frame: Rect, wall: [f64; 2]| {
        let (sin, cos) = 15_f64.to_radians().sin_cos();
        let depth = cos - wall[1] * sin;
        let focal = 28.0 / 36.0 * 1200.0;
        let x = wall[0] / depth * focal / 1200.0 + 0.5;
        let y = (wall[1] * cos + sin) / depth * focal / 800.0 + 0.5;
        frame.lerp_inside(vec2(x as f32, y as f32))
    };
    for x in [-0.34, 0.46] {
        let ends = [[x, -0.6], [x, 0.0]].map(|wall| on_screen(frame(&h), wall));
        drag(&mut h, ends[0], ends[1], Modifiers::NONE);
    }
    let guided = perspective(&h);
    assert!((guided.vertical - 15.0).abs() < 0.7, "{guided:?}");
    assert_eq!((guided.horizontal, guided.guides().count()), (0.0, 2));
    h.render().unwrap().save("target/perspective.png").unwrap();

    // One of them tells nothing about the perspective. Esc only ends drawing.
    h.key_press(Key::Delete);
    h.run();
    assert_eq!(perspective(&h).vertical, 0.0);
    assert_eq!(perspective(&h).guides().count(), 1);
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().crop_tool.as_ref().unwrap().guiding);

    h.key_press_modifiers(Modifiers::SHIFT, Key::G);
    h.run_steps(3);
    wait_until(&mut h, |app| !app.crop_tool.as_ref().unwrap().is_searching);
    h.run();
    let found = perspective(&h);
    assert!((found.vertical - 15.0).abs() < 0.3, "{found:?}");
    h.key_press(Key::Enter);
    h.run();
    let crop = h.state().crop.unwrap();

    // The exported file has upright windows, and no empty corners.
    let options = Options {
        format: Format::Png,
        deep: false,
        sharpening: Sharpening::Off,
        ..Default::default()
    };
    let file = export(&mut h, options, "a.png").into_rgb8();
    file.save("target/perspective-export.png").unwrap();
    let size = crop.to_pixels(photo).1;
    assert_eq!([file.width(), file.height()], size);
    assert!(file.pixels().all(|pixel| pixel.0[0] > 45));
    // In each column, there is either only wall, or as much window as in the others.
    let dark = |x: u32| {
        let column = (0..size[1]).filter(|y| file.get_pixel(x, *y).0[0] < 120);
        column.count()
    };
    let columns: Vec<usize> = (0..size[0]).map(dark).collect();
    let most = *columns.iter().max().unwrap();
    let is_between = |count: &&usize| (most / 10..most * 9 / 10).contains(*count);
    let slanted = columns.iter().filter(is_between).count();
    assert!(
        slanted < columns.len() / 25,
        "{slanted} of {}",
        columns.len()
    );

    // The tool in the list tells it, and can remove it.
    open_tab(&mut h, "Shape");
    h.get_by_label("Perspective").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("Vertical +1").is_some());
    h.get_by_label("Reset all of Perspective").click();
    h.run();
    assert_eq!(h.state().crop, None);
}

#[test]
#[ignore]
fn straightening_with_mouse_line_and_slider() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let angle = |h: &Harness<'_, App>| {
        let crop = h.state().crop_tool.as_ref().unwrap().crop();
        crop.map_or(0.0, |crop| crop.angle)
    };
    h.key_press(Key::R);
    h.run();
    // Draw a line that falls by 10 %.
    let middle = frame(&h).center();
    let line = vec2(100.0, 10.0);
    drag(&mut h, middle - line, middle + line, Modifiers::COMMAND);
    assert!((angle(&h) + 5.71).abs() < 0.1, "{}", angle(&h));

    h.get_by_label("Reset").click();
    h.run();
    assert_eq!(angle(&h), 0.0);
    // Turn clockwise outside of the frame, by 10 degrees.
    let frame = frame(&h);
    let radius = vec2(0.0, -frame.height() / 2.0 - 60.0);
    let turned = eframe::egui::emath::Rot2::from_angle(10_f32.to_radians()) * radius;
    drag(&mut h, middle + radius, middle + turned, Modifiers::NONE);
    assert!((angle(&h) - 10.0).abs() < 0.2, "{}", angle(&h));

    let to = right(&h, "Straighten");
    click(&mut h, to);
    h.run_steps(5);
    assert!(angle(&h) > 15.0);
    // Typing a number: Enter must not finish cropping, nor Esc cancel it.
    let field = field(&h, "Straighten");
    click(&mut h, field);
    h.event(Event::Text("3".to_owned()));
    h.step();
    h.key_press(Key::Enter);
    h.run();
    assert_eq!(angle(&h), 3.0);
    click(&mut h, field);
    h.key_press(Key::Escape);
    h.run();
    assert!(h.state().crop_tool.is_some());

    // No background may show in the corners of the finished crop.
    h.get_by_label("Done").click();
    h.run();
    let image = h.render().unwrap();
    let area = canvas(&h).shrink(16.0);
    let size = h.state().crop.unwrap().size(vec2(600.0, 400.0));
    let shown = size * (area.width() / size.x).min(area.height() / size.y);
    let photo = Rect::from_center_size(area.center(), shown).shrink(3.0);
    for corner in [photo.left_top(), photo.right_top(), photo.left_bottom()] {
        let color = image.get_pixel(corner.x as u32, corner.y as u32).0;
        assert!(color[..3].iter().any(|c| *c > 100), "{color:?}");
    }
}

#[test]
#[ignore]
fn crop_is_kept_when_switching_photos_and_restarting() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let folder = Folder::new("crop-switch");
    for name in ["a.ARW", "b.ARW"] {
        fs::write(folder.0.join(name), fake_raw([40, 40, 200], 1)).unwrap();
    }
    let path = h.state().current.clone().unwrap();
    let loader = h.state_mut().loader.as_mut().unwrap();
    let photo = loader.get(&path).unwrap().unwrap().clone();
    loader.insert(folder.0.join("a.ARW"), photo);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.0.clone());
    let a = folder.0.join("a.ARW");
    wait_until(&mut h, |app| app.current.as_ref() == Some(&a));
    h.key_press(Key::R);
    h.run_steps(5);
    h.get_by_label("1:1").click();
    h.run_steps(5);
    // Switching photos finishes the crop.
    h.get_by_label("b.ARW").click();
    h.run_steps(5);
    assert!(h.state().crop_tool.is_none());
    assert_eq!(h.state().crop, None);
    drop(h);

    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.0.clone());
    wait_until(&mut h, |app| app.current.as_ref() == Some(&a));
    let size = h.state().crop.unwrap().size(vec2(600.0, 400.0));
    assert!((size - vec2(400.0, 400.0)).length() < 0.1);
}

#[test]
#[ignore]
fn zoom_is_kept_when_switching_photos() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let folder = Folder::new("zoom-switch");
    let path = h.state().current.clone().unwrap();
    let loader = h.state_mut().loader.as_mut().unwrap();
    let photo = loader.get(&path).unwrap().unwrap().clone();
    for name in ["a.ARW", "b.ARW"] {
        let file = folder.0.join(name);
        fs::write(&file, fake_raw([40, 40, 200], 1)).unwrap();
        loader.insert(file, photo.clone());
    }
    open_photos(&mut h, &folder);
    h.run();
    let area = canvas(&h);
    // Into the green corner.
    h.hover_at(area.lerp_inside(vec2(0.75, 0.35)));
    h.step();
    for _ in 0..10 {
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, 1.0),
            modifiers: Modifiers::NONE,
        });
    }
    h.run();
    let view = h.state().view;
    assert!(!view.is_fit());
    h.key_press(Key::ArrowRight);
    h.run();
    assert_eq!(current(&h), "b.ARW");
    assert_eq!(h.state().view, view);
    let [r, g, _] = pixel(&mut h, 0.4, 0.6);
    assert!(g > 150 && r < 50, "{r} {g}");
    // Another folder starts with the whole photo.
    open_photos(&mut h, &folder);
    assert!(h.state().view.is_fit());
}

/// `RAW_FOLDER=photos cargo test --release browsing -- --ignored --nocapture`
///
/// Needs at least 8 photos.
#[test]
#[ignore]
fn browsing_real_photos() {
    let Some(folder) = std::env::var_os("RAW_FOLDER") else {
        println!("RAW_FOLDER not set, skipped");
        return;
    };
    let mut h = gpu_harness(None);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder.into());
    let visible = |app: &App| app.photo_size().is_some();
    let complete = |app: &App| {
        let path = app.current.as_ref();
        path.is_some_and(|path| app.loader.as_ref().unwrap().is_complete(path))
    };
    let start = Instant::now();
    wait_until(&mut h, visible);
    let preview = start.elapsed();
    let size = h.state().photo_size();
    let was_preview = !complete(h.state());
    wait_until(&mut h, complete);
    println!(
        "first photo: visible {preview:?}, complete {:?}",
        start.elapsed()
    );
    // Otherwise the photo would jump when it replaces the preview.
    assert!(was_preview);
    assert_eq!(h.state().photo_size(), size);

    for _ in 0..3 {
        std::thread::sleep(Duration::from_secs(1));
        h.step();
        let start = Instant::now();
        h.key_press(Key::ArrowRight);
        h.step();
        wait_until(&mut h, complete);
        println!("next photo: complete {:?}", start.elapsed());
    }

    // Holding the arrow key down.
    let (mut count, mut on_time) = (0, 0);
    while h.state().library.nearby_paths().len() > 2 {
        h.key_press(Key::ArrowRight);
        h.step();
        std::thread::sleep(Duration::from_millis(33));
        h.step();
        count += 1;
        on_time += usize::from(visible(h.state()));
    }
    println!("holding the key: {on_time} of {count} visible within 33 ms");
    let start = Instant::now();
    wait_until(&mut h, complete);
    println!("  complete {:?} after stopping", start.elapsed());
    let loader = h.state().loader.as_ref().unwrap();
    println!("kept: {:?}", loader.counts());
    assert!(loader.counts().0 <= 3 && loader.counts().1 <= 6);
}

/// `RAW_FILE=photo.arw cargo test real_raw -- --ignored --nocapture`
#[test]
#[ignore]
fn real_raw_file_loads() {
    let Some(path) = std::env::var_os("RAW_FILE") else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let start = Instant::now();
    let photo = raw::load(path.as_ref()).unwrap();
    println!(
        "{}x{} {:?}, loaded in {:?}",
        photo.width,
        photo.height,
        photo.orientation,
        start.elapsed()
    );
    let start = Instant::now();
    let image = crate::preview::thumbnail(path.as_ref()).unwrap();
    println!(
        "thumbnail {:?} in {:?}",
        image.dimensions(),
        start.elapsed()
    );
    let start = Instant::now();
    let info = crate::info::read(path.as_ref());
    println!("{info:#?} in {:?}", start.elapsed());
    assert!(!info.camera.is_empty() && info.file.len() == 4);
}

/// `RAW_FOLDER=photos cargo test --release folder_speed -- --ignored --nocapture`
#[test]
#[ignore]
fn folder_speed() {
    let Some(folder) = std::env::var_os("RAW_FOLDER") else {
        println!("RAW_FOLDER not set, skipped");
        return;
    };
    let cache = Folder::new("speed-cache");
    for run in ["empty cache", "filled cache"] {
        let mut h = gpu_harness(Some(cache.0.clone()));
        // Measure the thumbnails only, not the main photo.
        h.state_mut().loader = None;
        h.run();
        let ctx = h.ctx.clone();
        let start = Instant::now();
        h.state_mut().open(&ctx, folder.clone().into());
        wait_until(&mut h, |app| !app.library.is_scanning());
        println!("{run}: {} photos", h.state().library.photo_count());
        println!("  listed after {:?}", start.elapsed());
        wait_until(&mut h, |app| app.library.loaded_count() >= 30);
        println!("  30 thumbnails after {:?}", start.elapsed());

        // Scroll quickly while thumbnails are being made.
        h.hover_at(pos2(150.0, 400.0));
        let mut frames = Vec::new();
        for _ in 0..300 {
            h.event(Event::MouseWheel {
                unit: MouseWheelUnit::Point,
                delta: vec2(0.0, -120.0),
                modifiers: Modifiers::NONE,
            });
            let frame = Instant::now();
            h.step();
            frames.push(frame.elapsed());
            std::thread::sleep(Duration::from_millis(8).saturating_sub(frame.elapsed()));
        }
        frames.sort();
        println!(
            "  scrolling: frame median {:?}, 99% {:?}, max {:?}",
            frames[150], frames[297], frames[299]
        );
        println!("  on the GPU: {}", h.state().library.loaded_count());
        let total = h.state().library.photo_count();
        let count = || fs::read_dir(&cache.0).unwrap().count();
        while count() < total && start.elapsed() < Duration::from_secs(50) {
            std::thread::sleep(Duration::from_millis(5));
        }
        println!(
            "  {} of {total} cached after {:?}",
            count(),
            start.elapsed()
        );
    }
}

#[test]
fn broken_and_missing_files_give_an_error() {
    assert!(raw::load("Cargo.toml".as_ref()).is_err());
    assert!(raw::load("does-not-exist.arw".as_ref()).is_err());
}

/// A drawn landscape in linear light: sky, sun and rows of hills.
fn landscape(width: usize, height: usize, seed: f32) -> Vec<[f32; 3]> {
    let mix = |a: [f32; 3], b: [f32; 3], t: f32| {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t.clamp(0.0, 1.0))
    };
    let warmth = (seed * 1.7).sin() * 0.5 + 0.5;
    let horizon = mix([0.45, 0.6, 0.75], [0.95, 0.42, 0.16], warmth);
    let zenith = mix([0.05, 0.17, 0.5], [0.08, 0.07, 0.25], warmth);
    let near = mix([0.02, 0.06, 0.02], [0.03, 0.02, 0.05], warmth);
    let sun = (0.5 + 0.3 * (seed * 2.3).sin(), 0.36);
    let aspect = width as f32 / height as f32;
    (0..width * height)
        .into_par_iter()
        .map(|i| {
            let x = (i % width) as f32 / width as f32;
            let y = (i / width) as f32 / height as f32;
            let distance = ((x - sun.0) * aspect).hypot(y - sun.1);
            let mut color = mix(zenith, horizon, y / 0.6);
            color = mix(color, [1.0, 0.85, 0.6], 0.6 * (-distance * 5.0).exp());
            color = mix(color, [1.0, 0.97, 0.88], (0.052 - distance) * 300.0);
            for layer in 0..5 {
                let l = layer as f32;
                let phase = seed * 3.1 + l * 2.4;
                let ridge = 0.5
                    + 0.1 * l
                    + 0.05 * (x * (5.0 + l) + phase).sin()
                    + 0.02 * (x * (13.0 + 3.0 * l) + phase * 2.0).sin()
                    + 0.004 * (x * 70.0 + phase * 5.0).sin();
                let hill = mix(horizon, near, 0.35 + 0.16 * l);
                color = mix(color, hill, (y - ridge) * height as f32);
            }
            color
        })
        .collect()
}

/// Writes target/app.png and pictures of the tools.
#[test]
#[ignore]
fn screenshot() {
    let parent = Folder::new("screenshot");
    let folder = parent.0.join("Landscapes");
    fs::create_dir(&folder).unwrap();
    for i in 0..60_u32 {
        let pixels = landscape(600, 400, i as f32);
        let preview = image::RgbImage::from_fn(600, 400, |x, y| {
            let pixel = pixels[(y * 600 + x) as usize];
            image::Rgb(pixel.map(|v| (v.powf(1.0 / 2.2) * 255.0) as u8))
        });
        let file = folder.join(format!("DSC{:05}.ARW", 412 + i));
        fs::write(file, fake_raw_with(&preview, 1)).unwrap();
    }
    let mut h = gpu_app(&Photo {
        width: 2400,
        height: 1600,
        pixels: landscape(2400, 1600, 0.0),
        orientation: Orientation::Normal,
        curve: DEFAULT_CURVE,
        has_curve: false,
        is_raw: false,
        kelvin: None,
        to_camera: IDENTITY,
        can_denoise: Ok(()),
        lens: Ok(Lens {
            distortion: Some([1.0; KNOTS]),
            has_bright_corners: true,
            fringes: Some([[1.0; 2]; KNOTS]),
            ..test_lens()
        }),
    });
    let path = h.state().current.clone().unwrap();
    let loader = h.state_mut().loader.as_mut().unwrap();
    let photo = loader.get(&path).unwrap().unwrap().clone();
    loader.insert(folder.join("DSC00412.ARW"), photo);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, folder);
    wait_until(&mut h, |app| {
        app.library.loaded_count() >= 24 && app.info.get().is_some()
    });
    h.state_mut().info.insert(Info {
        camera: vec![
            ("Shutter", "1/250 s".to_owned()),
            ("Aperture", "f/8".to_owned()),
            ("ISO", "100".to_owned()),
            ("Focal length", "35 mm".to_owned()),
        ],
        ..Default::default()
    });
    h.state_mut().values[..8].copy_from_slice(&[0.4, 0.0, 25.0, -30.0, 40.0, 0.0, 0.0, 20.0]);
    h.run_steps(30);
    h.render().unwrap().save("target/app.png").unwrap();
    h.state_mut().view.set_zoom(1.0);
    h.run_steps(30);
    h.render().unwrap().save("target/zoomed.png").unwrap();
    h.state_mut().view.fit();
    for (tab, name) in [
        (Tab::Favorites, "favorites"),
        (Tab::Color, "color"),
        (Tab::Detail, "detail"),
        (Tab::Effects, "effects"),
        (Tab::Shape, "shape"),
        (Tab::Info, "info"),
    ] {
        h.state_mut().tools.tab = tab;
        h.run_steps(30);
        let image = h.render().unwrap();
        image.save(format!("target/{name}.png")).unwrap();
    }
    h.state_mut().tools.search = "mixer".to_owned();
    h.run_steps(3);
    h.get_by_label("Blue").click();
    h.state_mut().values[MIXER + 5 * 3 + 2] = -60.0;
    h.run_steps(30);
    h.render().unwrap().save("target/mixer.png").unwrap();
    h.state_mut().values[MIXER + 5 * 3 + 2] = 0.0;
    h.state_mut().tools.search = "black and white".to_owned();
    h.state_mut().values[BLACK_WHITE] = 1.0;
    h.state_mut().values[FILTER] = 3.0;
    h.state_mut().values[BRIGHTNESSES + 3] = 40.0;
    h.set_size(vec2(SIZE.x, 1300.0));
    h.run_steps(30);
    h.render().unwrap().save("target/black-white.png").unwrap();
    h.state_mut().tools.search.clear();
    h.state_mut().tools.tab = Tab::Color;
    h.run_steps(30);
    h.render()
        .unwrap()
        .save("target/black-white-tab.png")
        .unwrap();
    h.set_size(SIZE);
    h.state_mut().values = UNEDITED;
    for (wheel, values) in [[215.0, 55.0, -30.0], [60.0, 10.0, 0.0], [65.0, 55.0, 20.0]]
        .into_iter()
        .enumerate()
    {
        for (i, value) in graded(wheel, values) {
            h.state_mut().values[i] = value;
        }
    }
    h.set_size(vec2(SIZE.x, 1900.0));
    h.state_mut().tools.search.clear();
    h.state_mut().tools.tab = Tab::Color;
    h.run_steps(5);
    h.get_by_label("Color grading").click();
    h.run_steps(30);
    h.render().unwrap().save("target/grading.png").unwrap();
    h.get_by_label("Color grading").click();
    h.set_size(SIZE);
    h.state_mut().values = UNEDITED;
    h.state_mut().tools.search = "tone curve".to_owned();
    let unedited = h.state().values.curves;
    h.state_mut().values.curves[0] =
        Curve::from_points(&[[0.0, 6.0], [25.0, 20.0], [70.0, 78.0], [100.0, 100.0]]).unwrap();
    h.state_mut().values.curves[3] = Curve::from_points(&[[0.0, 12.0], [100.0, 90.0]]).unwrap();
    h.run_steps(30);
    let point = in_curve(&h, "All colors", 70.0, 78.0);
    click(&mut h, point);
    h.run_steps(30);
    h.render().unwrap().save("target/curve.png").unwrap();
    h.state_mut().values.curves = unedited;
    h.state_mut().tools.search.clear();
    for (color, hue_shift, lightness) in [
        ([0.5, 0.25, 0.1], 0.0, 12.0),
        ([0.1, 0.2, 0.5], -14.0, -25.0),
    ] {
        h.state_mut().values.color_edits.add(ColorEdit {
            hue_shift,
            lightness,
            ..ColorEdit::around(color)
        });
    }
    h.state_mut().tools.select_color_edit(1);
    h.state_mut().tools.open_for(Picking::Color);
    h.run_steps(30);
    h.render().unwrap().save("target/color-editor.png").unwrap();
    h.set_size(vec2(SIZE.x, 1500.0));
    h.run_steps(30);
    h.get_by_label("Show selection").click();
    h.key_press(Key::P);
    h.run_steps(3);
    let sky = pos2(420.0, 590.0);
    h.hover_at(sky);
    h.run_steps(60);
    h.render()
        .unwrap()
        .save("target/color-selection.png")
        .unwrap();
    h.key_press(Key::Escape);
    h.set_size(SIZE);
    h.state_mut().values.color_edits = UNEDITED.color_edits;
    h.state_mut().tools.search = "color".to_owned();
    h.run_steps(30);
    h.render().unwrap().save("target/search.png").unwrap();
    h.state_mut().tools.search.clear();
    h.key_press(Key::R);
    h.run_steps(5);
    let start = frame(&h);
    drag(
        &mut h,
        start.right_top(),
        start.right_top() + vec2(-90.0, 60.0),
        Modifiers::NONE,
    );
    let from = start.center_top() - vec2(0.0, 40.0);
    drag(&mut h, from, from + vec2(20.0, 0.0), Modifiers::NONE);
    h.run_steps(30);
    h.render().unwrap().save("target/crop.png").unwrap();
}

/// Writes pictures of the settings and of the light theme to target.
#[test]
#[ignore]
fn settings_screenshot() {
    let folder = Folder::new("settings-pictures");
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let cache = |name: &str| Some(folder.0.join(name));
    h.state_mut().settings = SettingsDialog::new(
        None,
        ["thumbnails", "denoised", "merged", "originals"].map(cache),
    );
    h.state_mut().library.rate(3);
    let save = |h: &mut Harness<'_, App>, name: &str| {
        h.run_steps(30);
        let image = h.render().unwrap();
        image.save(format!("target/settings-{name}.png")).unwrap();
    };
    for theme in Theme::ALL {
        h.get_by_role_and_label(Role::Button, "Settings").click();
        h.run_steps(5);
        choose_theme(&h, theme);
        h.run_steps(5);
        for group in ["General", "Storage", "Help", "About"] {
            h.get_by_role_and_label(Role::Button, group).click();
            save(&mut h, &format!("{}-{group}", theme.name()).to_lowercase());
        }
        h.key_press_modifiers(Modifiers::COMMAND, Key::F);
        h.run_steps(5);
        h.event(Event::Text("color".to_owned()));
        save(&mut h, &format!("{}-search", theme.name()).to_lowercase());
        h.key_press(Key::Escape);
        h.run_steps(5);
        h.key_press(Key::Escape);
        save(&mut h, &format!("{}-app", theme.name()).to_lowercase());
        h.key_press(Key::R);
        save(&mut h, &format!("{}-crop", theme.name()).to_lowercase());
        h.key_press(Key::Escape);
        h.run_steps(5);
        // Every group starts from the first one.
        h.state_mut().settings = SettingsDialog::new(
            None,
            ["thumbnails", "denoised", "merged", "originals"].map(cache),
        );
    }
}

/// Shifts nothing, until parts of it are changed.
fn test_lens() -> Lens {
    Lens {
        name: Some("Test 50mm".to_owned()),
        distortion: None,
        distortion_source: Source::Camera,
        fringes: None,
        corners: None,
        has_bright_corners: false,
    }
}

#[test]
#[ignore]
fn lens_corrections_are_applied_and_can_be_turned_off() {
    // White inside of a circle, with a radius of half the diagonal.
    let (width, height) = (600, 400);
    let radius = vec2(300.0, 200.0).length();
    let circle = |edge: f32| -> Vec<[f32; 3]> {
        let inside = |i: usize| {
            let at = vec2((i % width) as f32 - 299.5, (i / width) as f32 - 199.5);
            [f32::from(u8::from(at.length() < edge * radius)); 3]
        };
        (0..width * height).map(inside).collect()
    };
    let shown = |photo: &Photo, off: Option<usize>, x: f32| {
        let mut h = gpu_app(photo);
        if let Some(off) = off {
            h.state_mut().values[off] = 1.0;
        }
        h.run();
        // `x` is the distance from the middle to the right, 1 is the edge.
        let x = 0.5 + x / 2.0 * photo_width(&h);
        pixel(&mut h, x, 0.5)
    };
    // The edge is at 0.6 of 300 pixels.
    let edge = 0.6 * 300.0 / radius;
    let photo = |lens: Lens| Photo {
        pixels: circle(edge),
        lens: Ok(lens),
        ..test_photo(Orientation::Normal)
    };

    // Shows at 0.55 what is at 0.66, and at 0.45 what is at 0.54.
    let distortion = photo(Lens {
        distortion: Some([1.2; KNOTS]),
        ..test_lens()
    });
    assert!(shown(&distortion, None, 0.55)[1] < 5);
    assert!(shown(&distortion, None, 0.45)[1] > 250);
    assert!(shown(&distortion, Some(12), 0.55)[1] > 250);

    // Red is farther outside than it should be, and blue not far enough.
    let fringes = photo(Lens {
        fringes: Some([[1.1, 0.9]; KNOTS]),
        ..test_lens()
    });
    let [red, green, blue] = shown(&fringes, None, 0.57);
    assert!(red < 5 && green > 250 && blue > 250);
    let [red, green, blue] = shown(&fringes, None, 0.63);
    assert!(red < 5 && green < 5 && blue > 250);
    let off = shown(&fringes, Some(14), 0.57);
    assert!(off.iter().all(|c| *c > 250));

    let grey = Photo {
        pixels: vec![[0.09; 3]; width * height],
        lens: Ok(Lens {
            corners: Some(knots(|distance| if distance > 0.5 { 2.0 } else { 1.0 })),
            ..test_lens()
        }),
        // Must not matter for grey.
        to_camera: [[0.7, 0.2, 0.1], [0.1, 0.8, 0.1], [0.0, 0.3, 0.7]],
        ..test_photo(Orientation::Normal)
    };
    let bright = shown(&grey, None, 0.8);
    assert!(bright.iter().all(|c| c.abs_diff(shown_grey()) <= 1));
    let middle = shown(&grey, None, 0.1);
    assert!(middle[0] < bright[0] - 20);
    assert_eq!(shown(&grey, Some(13), 0.8), middle);
}

/// Width of the photo, as part of the main view.
fn photo_width(h: &Harness<'_, App>) -> f32 {
    let canvas = canvas(h).size();
    let size = vec2(600.0, 400.0);
    let zoom = h.state().view.zoom() / h.ctx.pixels_per_point();
    (size.x * zoom / canvas.x).min(1.0)
}

#[test]
#[ignore]
fn lens_tool_tells_what_it_does() {
    let photo = Photo {
        lens: Ok(Lens {
            distortion: Some([1.0; KNOTS]),
            has_bright_corners: true,
            ..test_lens()
        }),
        ..test_photo(Orientation::Normal)
    };
    let mut h = gpu_app(&photo);
    h.state_mut().tools.tab = Tab::Shape;
    h.run();
    h.get_by_label("Test 50mm");
    h.get_by_label("from the camera");
    h.get_by_label("already done by the camera");
    h.get_by_label("no data");
    h.get_by_role_and_label(Role::CheckBox, "Distortion")
        .click();
    h.run();
    assert_eq!(h.state().values[12], 1.0);
    h.get_by_label("Reset all of Lens correction").click();
    h.run();
    assert_eq!(h.state().values, raw_start());
    // Others explain why there is nothing.
    let photo = Photo {
        lens: Err("Unknown lens"),
        ..photo
    };
    let mut h = gpu_app(&photo);
    h.state_mut().tools.tab = Tab::Shape;
    h.run();
    h.get_by_label("Unknown lens");
    // The sliders are there anyway, but out of the way.
    assert!(h.query_by_label("Corner size").is_none());
    h.get_by_label("Manual").click();
    h.run();
    h.get_by_label("Corner size");
    h.get_by_label("Manual").click();
    h.run();
    assert!(h.query_by_label("Corner size").is_none());
    h.state_mut().values[MANUAL_RED] = 10.0;
    h.run();
    h.get_by_label("Corner size");
    h.state_mut().values[MANUAL_RED] = 0.0;
    h.run();
    h.get_by_label("Corner size");
}

#[test]
#[ignore]
fn lenses_can_be_corrected_by_hand() {
    let renderer = renderer();
    let (corners, size) = (MANUAL_DISTORTION + 1, MANUAL_DISTORTION + 2);
    let grey = |has_curve: bool| Photo {
        has_curve,
        ..grey_photo(|_, _| 0.1)
    };
    // Also JPEGs, whose lens is never known.
    for photo in [grey(false), grey(true)] {
        let plain = developed(&renderer, &photo, FULL, &[]);
        let bright = developed(&renderer, &photo, FULL, &[(corners, 50.0)]);
        let dark = developed(&renderer, &photo, FULL, &[(corners, -50.0)]);
        let large = developed(&renderer, &photo, FULL, &[(corners, 50.0), (size, 100.0)]);
        let (corner, middle, between) = ((2, 2), (300, 200), (150, 100));
        let at = |image: &dyn Fn(usize, usize) -> [f32; 3], (x, y)| image(x, y)[1];
        assert!((at(&bright, middle) - at(&plain, middle)).abs() < 0.01);
        assert!(at(&bright, corner) > at(&plain, corner) + 0.1);
        assert!(at(&dark, corner) < at(&plain, corner) - 0.05);
        assert!(at(&large, between) > at(&bright, between) + 0.03);
        assert!((at(&large, corner) - at(&bright, corner)).abs() < 0.02);
    }

    // Left of this line is black. Red shrinks towards the middle, and blue grows.
    let line = Photo {
        to_camera: IDENTITY,
        ..grey_photo(|x, _| if x < 60 { 0.0 } else { 0.5 })
    };
    let fringes = [(MANUAL_RED, 100.0), (MANUAL_BLUE, -100.0)];
    let image = developed(&renderer, &line, FULL, &fringes);
    let sum = |color: usize| (50..70).map(|x| image(x, 200)[color]).sum::<f32>();
    assert!(sum(0) < sum(1) - 0.2 && sum(1) < sum(2) - 0.2);
}

/// Compares the corrected photo with the preview, which the camera has
/// corrected itself. Prints how far details are from their place there, in
/// thousandths of the way from the middle to a corner, and how the brightness
/// of the corners differs in stops, first without and then with the correction:
/// `RAW_FILE=photo.arw cargo test --release lens_matches -- --ignored --nocapture`
#[test]
#[ignore]
fn lens_matches_the_camera() {
    let Some(path) = std::env::var_os("RAW_FILE") else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let photo = raw::load(path.as_ref()).unwrap();
    let lens = photo.lens.as_ref().unwrap();
    let preview = crate::preview::large(path.as_ref()).unwrap().image;
    let (width, height) = (preview.width() as usize, preview.height() as usize);
    let (transpose, flip_x, flip_y) = photo.orientation.to_flips();
    let half = vec2(photo.width as f32, photo.height as f32) / 2.0;
    let distance = |x: usize, y: usize| {
        let at = vec2(x as f32 / width as f32, y as f32 / height as f32) * 2.0 - Vec2::splat(1.0);
        let at = if transpose { at.yx() } else { at };
        (at * half).length() / half.length()
    };
    let table = |table: &[f32], distance: f32| {
        let at = distance.clamp(0.0, 1.0) * (table.len() - 1) as f32;
        let i = (at as usize).min(table.len() - 2);
        table[i] + (table[i + 1] - table[i]) * (at - i as f32)
    };

    // Brightness in stops, in the size of the preview.
    let grey = |[r, g, b]: [f32; 3]| (0.2126 * r + 0.7152 * g + 0.0722 * b).max(1e-3);
    let camera: Vec<f32> = preview
        .pixels()
        .map(|p| grey([0, 1, 2].map(|i| (f32::from(p.0[i]) / 255.0).powf(2.2))))
        .collect();
    let develop = |correct: bool| -> Vec<f32> {
        let step = half.max_elem() * 2.0 / width.max(height) as f32;
        let pixel = |i: usize| {
            let (x, y) = (i % width, i / width);
            let mut at = vec2(
                (x as f32 + 0.5) / width as f32,
                (y as f32 + 0.5) / height as f32,
            );
            if transpose {
                at = at.yx();
            }
            at.x = if flip_x { 1.0 - at.x } else { at.x };
            at.y = if flip_y { 1.0 - at.y } else { at.y };
            let mut from_middle = (at * 2.0 - Vec2::splat(1.0)) * half;
            let mut gain = 1.0;
            if correct {
                if let Some(distortion) = &lens.distortion {
                    from_middle *= table(distortion, from_middle.length() / half.length());
                }
                if let Some(corners) = &lens.corners {
                    gain = table(corners, from_middle.length() / half.length());
                }
            }
            let mut sum = 0.0;
            for i in 0..16 {
                let offset = vec2((i % 4) as f32 - 1.5, (i / 4) as f32 - 1.5) * step / 4.0;
                let at = half + from_middle + offset;
                let x = (at.x.max(0.0) as usize).min(photo.width - 1);
                let y = (at.y.max(0.0) as usize).min(photo.height - 1);
                sum += grey(photo.pixels[y * photo.width + x]);
            }
            photo.curve.apply(sum / 16.0 * gain).clamp(1e-3, 1.0)
        };
        (0..width * height).into_par_iter().map(pixel).collect()
    };

    let half_diagonal = vec2(width as f32, height as f32).length() / 2.0;
    for (name, developed) in [("without", develop(false)), ("with", develop(true))] {
        const RADIUS: usize = 20;
        const REACH: isize = 24;
        let margin = RADIUS + REACH as usize;
        let columns = (margin..width - margin).step_by(80);
        let places =
            columns.flat_map(|x| (margin..height - margin).step_by(80).map(move |y| (x, y)));
        let places: Vec<_> = places.collect();
        let patch = |image: &[f32], x: usize, y: usize| -> Vec<f32> {
            let rows = y - RADIUS..=y + RADIUS;
            let row = |y| &image[y * width + x - RADIUS..=y * width + x + RADIUS];
            let mut values: Vec<f32> = rows.flat_map(row).map(|v| v.powf(1.0 / 2.2)).collect();
            let mean = values.iter().sum::<f32>() / values.len() as f32;
            values.iter_mut().for_each(|v| *v -= mean);
            values
        };
        let length = |a: &[f32]| a.iter().map(|v| v * v).sum::<f32>().sqrt();
        let error = |&(x, y): &(usize, usize)| {
            let wanted = patch(&camera, x, y);
            // Nothing to see here.
            if length(&wanted) < 0.03 * RADIUS as f32 * 2.0 {
                return None;
            }
            let mut best = (0.9, Vec2::ZERO);
            for dy in -REACH..=REACH {
                for dx in -REACH..=REACH {
                    let (x, y) = (x.wrapping_add_signed(dx), y.wrapping_add_signed(dy));
                    let found = patch(&developed, x, y);
                    let product = wanted.iter().zip(&found).map(|(a, b)| a * b).sum::<f32>();
                    let same = product / (length(&wanted) * length(&found)).max(1e-9);
                    if same > best.0 {
                        best = (same, vec2(dx as f32, dy as f32));
                    }
                }
            }
            (best.0 > 0.9).then_some((distance(x, y), best.1.length()))
        };
        let errors: Vec<(f32, f32)> = places.par_iter().filter_map(error).collect();
        let quantile = |from: f32, to: f32, quantile: f32| {
            let errors = errors.iter().filter(|e| (from..to).contains(&e.0));
            let mut errors: Vec<f32> = errors.map(|e| e.1).collect();
            errors.sort_by(f32::total_cmp);
            let at = (errors.len().max(1) - 1) as f32 * quantile;
            errors
                .get(at as usize)
                .map_or(f32::NAN, |e| e / half_diagonal * 1000.0)
        };
        let brightness = |from: f32, to: f32| {
            let differences = (0..width * height).filter_map(|i| {
                let (a, b) = (camera[i], developed[i]);
                let usable = (from..to).contains(&distance(i % width, i / width))
                    && (0.03..0.7).contains(&a)
                    && (0.01..0.8).contains(&b);
                usable.then(|| (b / a).log2())
            });
            let mut differences: Vec<f32> = differences.collect();
            differences.sort_by(f32::total_cmp);
            differences
                .get(differences.len() / 2)
                .copied()
                .unwrap_or(f32::NAN)
        };
        println!(
            "{name:8} {} details: median {:.1}, 90 % {:.1}, outside median {:.1}; brightness {:+.2} {:+.2} {:+.2}",
            errors.len(),
            quantile(0.0, 2.0, 0.5),
            quantile(0.0, 2.0, 0.9),
            quantile(0.7, 2.0, 0.5),
            brightness(0.0, 0.4),
            brightness(0.6, 0.8),
            brightness(0.85, 1.0),
        );
    }
}

#[test]
fn export_options_are_kept_unless_cancelled() {
    let folder = rating_folder("export");
    let file = folder.0.join("config/export.json");
    let start = || {
        let mut h = app(0.0);
        h.state_mut().export_dialog = ExportDialog::new(Some(file.clone()));
        h
    };
    let mut h = start();
    // There is nothing to export yet.
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run();
    assert!(!h.state().export_dialog.is_open());

    open_photos(&mut h, &folder);
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(5);
    assert!(h.state().export_dialog.is_open());
    // Keys must not reach the photo behind the dialog.
    press(&mut h, Key::B);
    assert!(!h.state().compare);
    for name in ["Format: TIFF", "8 bit", "Long edge", "Sharpening: High"] {
        h.get_by_label(name).click();
        h.run_steps(3);
    }
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(!h.state().export_dialog.is_open());
    assert_eq!(h.state().export_dialog.options, Options::default());
    assert!(!file.exists());

    h.get_by_label("Export…").click();
    h.run_steps(5);
    for name in [
        "Format: TIFF",
        "8 bit",
        "Long edge",
        "Sharpening: High",
        "Existing files: Skip",
        "Camera data: Without location",
    ] {
        h.get_by_label(name).click();
        h.run_steps(3);
    }
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(!h.state().export_dialog.is_open());
    let expected = Options {
        format: Format::Tiff,
        deep: false,
        limit_size: true,
        sharpening: Sharpening::High,
        existing: Existing::Skip,
        metadata: Metadata::NoLocation,
        ..Default::default()
    };
    assert_eq!(h.state().export_dialog.options, expected);
    drop(h);
    assert_eq!(start().state().export_dialog.options, expected);
}

#[test]
fn all_shown_photos_can_be_exported_and_problems_are_listed() {
    let folder = rating_folder("export-all");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    let count = h.state().library.photo_count();
    h.state_mut().library.toggle_rejected();
    h.run_steps(3);
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(5);
    h.get_by_label("Export 1 photo");
    let shown = count - 1;
    h.get_by_label(&format!("All shown by the filter ({shown})"))
        .click();
    h.run_steps(3);
    h.get_by_label(&format!("Export {shown} photos")).click();
    h.run_steps(3);
    // The tests run without a graphics card.
    wait_until(&mut h, |app| !app.exporter.is_running());
    h.run_steps(3);
    let status = h.state().exporter.status();
    assert_eq!((status.total, status.failed.len()), (shown, shown));
    h.get_by_label("0 photos exported");
    assert!(h.query_all_by_label_contains("cannot be used").count() > 0);
    assert!(!folder.0.join("Exported").exists());
    h.get_by_label("OK").click();
    h.run_steps(3);
    assert!(h.query_by_label("0 photos exported").is_none());
}

#[test]
fn selected_photos_can_be_exported() {
    let folder = rating_folder("export-selected");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    // Hides the first one.
    h.state_mut().library.toggle_rejected();
    h.run_steps(3);
    // A single one is the same as "This photo".
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(5);
    h.get_by_label("All selected photos (1)").click();
    h.run_steps(3);
    h.get_by_label("Export 1 photo");
    h.get_by_label("Cancel").click();
    h.run_steps(3);

    click_with(&mut h, "c.ARW", Modifiers::COMMAND);
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(5);
    // Starts with a single photo, as before.
    h.get_by_label("Export 1 photo");
    h.get_by_label("All selected photos (2)").click();
    h.run_steps(3);
    // All choices are in one line.
    let shown = h.get_by_label_contains("All shown by the filter").rect();
    assert_eq!(shown.top(), h.get_by_label("This photo").rect().top());
    h.get_by_label("Export 2 photos").click();
    h.run_steps(3);
    // The tests run without a graphics card, so all of them fail.
    wait_until(&mut h, |app| !app.exporter.is_running());
    let status = h.state().exporter.status();
    let mut names: Vec<_> = status.failed.iter().map(|(name, _)| name).collect();
    names.sort();
    assert_eq!(names, ["b.ARW", "c.ARW"]);
    assert_eq!(status.total, 2);
}

#[test]
fn immich_is_set_up_from_the_export() {
    let folder = rating_folder("export-immich");
    let file = folder.0.join("config/immich.json");
    let server = immich::fake::Server::start();
    server.state().albums = vec![("Trip".to_owned(), vec!["a".to_owned(), "b".to_owned()])];
    let mut h = app(0.0);
    h.state_mut().settings.load_immich(file.clone());
    open_photos(&mut h, &folder);
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(5);
    h.get_by_label("Immich").click();
    h.run_steps(3);
    // Nothing can be sent yet.
    h.get_by_label("Set up Immich first");
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert!(h.state().export_dialog.is_open());
    h.get_by_label("Set up…").click();
    h.run_steps(5);
    assert!(h.state().settings.is_open());

    h.state_mut().settings.immich = server.connection.clone();
    h.run_steps(3);
    h.get_by_label("Test").click();
    h.run_steps(3);
    let start = Instant::now();
    while h.query_by_label("Connected to Immich 4.1.2").is_none() {
        assert!(start.elapsed() < Duration::from_secs(30), "timeout");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    h.key_press(Key::Escape);
    h.run_steps(5);
    assert!(!h.state().settings.is_open());
    assert_eq!(immich::Connection::load(&file), server.connection);

    // The export is still there, and knows the albums.
    assert!(h.state().export_dialog.is_open());
    let start = Instant::now();
    while h.query_by_label("Will be created").is_none() {
        assert!(start.elapsed() < Duration::from_secs(30), "timeout");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    h.key_press(Key::Enter);
    h.run_steps(3);
    let options = h.state().export_dialog.options.clone();
    assert!(options.immich && options.use_album);
    assert_eq!(options.album, crate::file_name(&folder.0));
    assert_eq!(options.album_folder.as_ref(), Some(&folder.0));

    // The tests run without a graphics card.
    wait_until(&mut h, |app| !app.exporter.is_running());
    h.run_steps(3);
    assert_eq!(h.state().exporter.status().failed.len(), 1);
    assert_eq!(server.state().albums.len(), 1, "no empty album is left");

    // It fails at once if the key does not work any more, and then once more.
    h.state_mut().settings.immich.key = "wrong".to_owned();
    for _ in 0..2 {
        h.get_by_label("Try again").click();
        h.run_steps(3);
        wait_until(&mut h, |app| !app.exporter.is_running());
        h.run_steps(3);
        let status = h.state().exporter.status();
        assert_eq!((status.total, status.finished()), (1, 1));
        assert_eq!(status.offline.as_ref().unwrap().1, 1);
        h.get_by_label("Immich does not accept the API key");
    }

    // An existing album is found by its name.
    h.state_mut().settings.immich = server.connection.clone();
    h.state_mut().export_dialog.options.album = "Trip".to_owned();
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(3);
    let start = Instant::now();
    while h
        .query_by_label("Adds to your album with 2 photos")
        .is_none()
    {
        assert!(start.elapsed() < Duration::from_secs(30), "timeout");
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
#[ignore]
fn photos_are_exported_to_immich() {
    let folder = rating_folder("export-immich-gpu");
    let picture = image::RgbImage::from_pixel(60, 40, image::Rgb([90, 120, 150]));
    for name in ["a.jpg", "b.jpg"] {
        write_jpeg(&folder.0.join(name), &picture, Vec::new());
    }
    let photos = || {
        ["a.jpg", "b.jpg"]
            .map(|name| (folder.0.join(name), None))
            .to_vec()
    };
    let server = immich::fake::Server::start();
    let options = Options {
        immich: true,
        album: "Trip".to_owned(),
        ..Default::default()
    };
    let mut h = gpu_harness(None);
    let run = |options: &Options| {
        let exporter = &h.state().exporter;
        exporter.add(crate::export::Job {
            photos: photos(),
            options: options.clone(),
            denoiser: None,
            connection: Some(server.connection.clone()),
        });
        wait_for(exporter);
        exporter.status()
    };
    fn wait_for(exporter: &crate::export::Exporter) {
        while exporter.is_running() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    // The same picture twice is only one photo in Immich.
    let status = run(&options);
    assert_eq!((status.exported, status.known), (1, 1), "{status:?}");
    assert!(status.page.unwrap().ends_with("/albums/album-0"));
    assert_eq!(
        server.state().albums,
        [("Trip".to_owned(), vec!["photo-0".to_owned()])]
    );
    assert!(!folder.0.join("Exported").exists());
    let uploads = |server: &immich::fake::Server| {
        let state = server.state();
        let all = state
            .requests
            .iter()
            .filter(|(name, _)| name == "POST assets");
        all.map(|(_, body)| body.clone()).collect::<Vec<_>>()
    };
    let sent = uploads(&server);
    let sent = image::load_from_memory(immich::fake::file(&sent[0])).unwrap();
    assert_eq!((sent.width(), sent.height()), (60, 40));

    // Without a connection, the rest is not even tried, but can be later.
    let small = Options {
        limit_size: true,
        long_edge: 100,
        use_album: false,
        format: Format::Png,
        ..options
    };
    server.state().refuse = Some(403);
    let status = run(&small);
    assert_eq!(status.offline.as_ref().unwrap().1, 2, "{status:?}");
    assert_eq!((status.total, status.finished()), (2, 2));
    assert_eq!(uploads(&server).len(), 2);
    assert!(status.can_retry);
    server.state().refuse = None;
    let exporter = &h.state().exporter;
    exporter.retry(&server.connection);
    wait_for(exporter);
    let status = exporter.status();
    assert_eq!(
        (status.exported, status.known, status.can_retry),
        (1, 1, false)
    );
    assert_eq!(status.offline, None);

    // Pictures of the dialogs, in target/.
    open_photos(&mut h, &folder);
    h.state_mut().settings.immich = server.connection.clone();
    h.state_mut().export_dialog.options.immich = true;
    h.run_steps(5);
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    for _ in 0..40 {
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    (h.render().unwrap().save("target/immich-export.png")).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().settings.open_connections(&ctx);
    h.run_steps(5);
    h.get_by_label("Test").click();
    for _ in 0..40 {
        h.step();
        std::thread::sleep(Duration::from_millis(5));
    }
    (h.render().unwrap().save("target/immich-settings.png")).unwrap();
}

#[test]
fn photos_with_damaged_edits_are_not_exported_without_them() {
    let folder = rating_folder("export-damaged");
    let photo = folder.0.join("a.ARW");
    fs::write(folder.0.join("a.ARW.rawpower.json"), "{ half").unwrap();
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    assert_eq!(h.state().current.as_ref(), Some(&photo));
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    wait_until(&mut h, |app| !app.exporter.is_running());
    let status = h.state().exporter.status();
    assert!(status.failed[0].1.contains("damaged"), "{status:?}");
}

fn wait_for_export(h: &mut Harness<'_, App>) -> crate::export::Status {
    wait_until(h, |app| !app.exporter.is_running());
    let status = h.state().exporter.status();
    assert_eq!(status.failed, []);
    status
}

/// Exports the current photo, and returns the new file.
fn export(h: &mut Harness<'_, App>, options: Options, name: &str) -> image::DynamicImage {
    h.state_mut().export_dialog.options = options;
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    h.run_steps(3);
    h.key_press(Key::Enter);
    h.run_steps(3);
    let folder = wait_for_export(h).folder.unwrap();
    image::open(folder.join(name)).unwrap()
}

#[test]
#[ignore]
fn exported_files_have_the_edits_the_crop_and_the_right_size() {
    let folder = Folder::new("exported");
    let original = image::RgbImage::from_fn(600, 400, |x, y| {
        // Single pixels, to notice if anything is moved or blurred.
        let v = if (x / 3 + y / 3) % 2 == 0 { 90 } else { 170 };
        image::Rgb([v, (x / 3) as u8, (y / 2) as u8])
    });
    // Rotated by the camera, so it is 400 wide.
    write_jpeg(&folder.0.join("a.jpg"), &original, adobe_rgb_exif(6));
    write_jpeg(&folder.0.join("b.jpg"), &original, Vec::new());
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    let exact = Options {
        format: Format::Png,
        deep: false,
        sharpening: Sharpening::Off,
        ..Default::default()
    };
    let upright = export(&mut h, exact.clone(), "a.png");
    assert_eq!((upright.width(), upright.height()), (400, 600));

    // The second one is in sRGB. Without edits, nothing changes.
    press(&mut h, Key::ArrowRight);
    assert_eq!(current(&h), "b.jpg");
    let decoded = image::open(folder.0.join("b.jpg")).unwrap().into_rgb8();
    let same = export(&mut h, exact.clone(), "b.png").into_rgb8();
    let difference = |a: &image::RgbImage, b: &image::RgbImage| {
        assert_eq!(a.dimensions(), b.dimensions());
        let pairs = a.as_raw().iter().zip(b.as_raw());
        pairs.map(|(a, b)| a.abs_diff(*b)).max().unwrap()
    };
    let changed = difference(&decoded, &same);
    assert!(changed <= 1, "{changed}");

    // A crop that is not at whole pixels must not blur the photo.
    h.state_mut().crop = Some(Crop {
        rect: Rect::from_min_max(pos2(0.1004, 0.2004), pos2(0.6004, 0.7004)),
        ..Crop::WHOLE
    });
    let cropped = export(&mut h, exact.clone(), "b-2.png").into_rgb8();
    let part = image::imageops::crop_imm(&decoded, 60, 80, 300, 200).to_image();
    let changed = difference(&part, &cropped);
    assert!(changed <= 1, "{changed}");

    h.state_mut().values[0] = 1.0;
    let small = Options {
        limit_size: true,
        long_edge: 150,
        existing: Existing::Overwrite,
        ..exact.clone()
    };
    let edited = export(&mut h, small, "b.png").into_rgb8();
    assert_eq!(edited.dimensions(), (150, 100));
    let average = |image: &image::RgbImage| {
        let sum: u64 = image.pixels().map(|p| u64::from(p.0[0])).sum();
        sum / u64::from(image.width() * image.height())
    };
    assert!(average(&edited) > average(&part) + 25);

    let skip = Options {
        existing: Existing::Skip,
        ..exact
    };
    let before = fs::metadata(folder.0.join("Exported/b.png")).unwrap();
    export(&mut h, skip, "b.png");
    assert_eq!(h.state().exporter.status().skipped, 1);
    let after = fs::metadata(folder.0.join("Exported/b.png")).unwrap();
    assert_eq!(before.modified().unwrap(), after.modified().unwrap());
    // Neither temporary files nor changed originals.
    assert_eq!(fs::read_dir(folder.0.join("Exported")).unwrap().count(), 3);
    assert_eq!(
        image::open(folder.0.join("b.jpg")).unwrap().into_rgb8(),
        decoded
    );
}

#[test]
#[ignore]
fn an_export_can_be_cancelled_and_started_again() {
    let folder = Folder::new("cancel");
    let image = image::RgbImage::from_pixel(1500, 1000, image::Rgb([90, 120, 60]));
    for i in 0..40 {
        write_jpeg(&folder.0.join(format!("{i:02}.jpg")), &image, Vec::new());
    }
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    let start_all = |h: &mut Harness<'_, App>| {
        h.key_press_modifiers(Modifiers::COMMAND, Key::E);
        h.run_steps(3);
        h.get_by_label("All photos (40)").click();
        h.run_steps(2);
        h.key_press(Key::Enter);
        h.run_steps(2);
    };
    start_all(&mut h);
    wait_until(&mut h, |app| app.exporter.status().exported >= 1);
    h.get_by_label("Cancel export").click();
    h.run_steps(2);
    let status = wait_for_export(&mut h);
    assert!(status.is_cancelled && status.exported < 40, "{status:?}");
    let files = || fs::read_dir(folder.0.join("Exported")).unwrap().count();
    assert_eq!(files(), status.exported);

    // Closing the app waits for the current photo only.
    start_all(&mut h);
    wait_until(&mut h, |app| app.exporter.status().exported >= 1);
    drop(h);
    let names = fs::read_dir(folder.0.join("Exported")).unwrap().flatten();
    for file in names {
        image::open(file.path()).unwrap();
    }
    assert!(files() < 80);
}

/// Exports a real photo in all formats, and tells the time. With the network, it
/// also removes the noise.
/// `RAW_FILE=photo.arw MODEL=okeinla.onnx cargo test --release
/// exporting_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn exporting_a_real_photo() {
    let Some(raw) = std::env::var_os("RAW_FILE") else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let folder = Folder::new("export-real");
    fs::copy(raw, folder.0.join("a.ARW")).unwrap();
    let mut h = gpu_harness(None);
    let model = std::env::var_os("MODEL");
    if let Some(model) = &model {
        let ctx = h.ctx.clone();
        let cache = folder.0.join("cache");
        h.state_mut()
            .enable_denoise(&ctx, model.into(), Some(cache));
    }
    open_photos(&mut h, &folder);
    let run = |h: &mut Harness<'_, App>, format: Format, limit_size: bool| {
        h.state_mut().export_dialog.options = Options {
            format,
            limit_size,
            deep: false,
            ..Default::default()
        };
        h.key_press_modifiers(Modifiers::COMMAND, Key::E);
        h.run_steps(3);
        let start = Instant::now();
        h.key_press(Key::Enter);
        h.run_steps(2);
        wait_for_export(h);
        let name = format.name();
        println!("{name}, smaller: {limit_size}: {:.2?}", start.elapsed());
    };
    for format in Format::ALL {
        run(&mut h, format, false);
        run(&mut h, format, true);
    }
    if model.is_some() {
        h.state_mut().values[DENOISE] = 100.0;
        run(&mut h, Format::Png, true);
        let open = |name: &str| {
            let image = image::open(folder.0.join("Exported").join(name)).unwrap();
            image.into_rgb8()
        };
        let (noisy, clean) = (open("a-2.png"), open("a-3.png"));
        // How much neighbours differ.
        let roughness = |image: &image::RgbImage| {
            let rows = image.as_raw().chunks_exact(3 * image.width() as usize);
            rows.flat_map(|row| row.iter().zip(&row[3..]))
                .map(|(a, b)| u64::from(a.abs_diff(*b)))
                .sum::<u64>()
        };
        let (noisy, clean) = (roughness(&noisy), roughness(&clean));
        println!("roughness: {noisy}, denoised {clean}");
        assert!(clean < noisy);
    }
}

/// Opens the dialog for a card with six photos, of which `b` was imported before.
fn open_import(h: &mut Harness<'_, App>, folder: &Folder) {
    let card = folder.0.join("card/DCIM/100");
    fs::create_dir_all(&card).unwrap();
    for (i, name) in ["a", "b", "c", "d", "e", "f"].iter().enumerate() {
        let raw = fake_raw([40, 30 * i as u8, 200], 1);
        fs::write(card.join(format!("{name}.ARW")), raw).unwrap();
    }
    fs::write(card.join("g.MP4"), "").unwrap();
    let photos = folder.0.join("photos/before");
    fs::create_dir_all(&photos).unwrap();
    fs::copy(card.join("b.ARW"), photos.join("b.ARW")).unwrap();

    h.state_mut().import_dialog = ImportDialog::new(Some(folder.0.join("import.json")));
    // Not what is connected to this computer.
    h.state_mut().import_dialog.devices = Vec::new;
    h.key_press_modifiers(Modifiers::COMMAND, Key::I);
    h.run_steps(3);
    assert!(h.state().import_dialog.is_open());
    let ctx = h.ctx.clone();
    let dialog = &mut h.state_mut().import_dialog;
    dialog.set_target(&ctx, folder.0.join("photos"));
    dialog.set_source(&ctx, folder.0.join("card"));
    wait_until(h, |app| {
        app.import_dialog.is_ready() && app.import_dialog.loaded_count() == 6
    });
    h.run_steps(3);
}

#[test]
fn swiping_scrolls_the_photos_to_import() {
    let folder = Folder::new("import scroll");
    let mut h = app(0.0);
    open_import(&mut h, &folder);
    let card = folder.0.join("large card");
    fs::create_dir(&card).unwrap();
    for i in 0..100 {
        fs::write(card.join(format!("photo{i:03}.ARW")), "").unwrap();
    }
    let ctx = h.ctx.clone();
    h.state_mut().import_dialog.set_source(&ctx, card);
    wait_until(&mut h, |app| {
        app.import_dialog.is_ready() && app.import_dialog.selected().len() == 100
    });
    h.run_steps(30);

    let top = |h: &Harness<'_, App>| h.get_by_label("photo012.ARW").rect().top();
    let pointer = h.get_by_label("photo007.ARW").rect().center();
    h.hover_at(pointer);
    h.step();
    let before = top(&h);
    swipe(&mut h, -2.0);
    let lifted = before - top(&h);
    assert!(lifted >= 17.0, "{lifted}");
    h.run_steps(120);
    let moved = before - top(&h);
    if cfg!(target_os = "linux") {
        assert!(moved > lifted + 50.0, "{moved}");
    }
    h.run_steps(20);
    assert_eq!(before - top(&h), moved);
}

#[test]
fn chosen_photos_are_imported_and_opened() {
    let folder = Folder::new("import");
    let mut h = app(0.0);
    open_import(&mut h, &folder);
    // Those that were imported before are left out.
    let selected = |h: &Harness<'_, App>| h.state().import_dialog.selected();
    assert_eq!(selected(&h), [true, false, true, true, true, true]);
    assert!(h.query_by_label("Will not be copied: 1 video").is_some());

    // Shift changes all since the last click.
    h.get_by_label("c.ARW").click();
    h.run_steps(3);
    h.get_by_label("e.ARW").click_modifiers(Modifiers::SHIFT);
    h.run_steps(3);
    assert_eq!(selected(&h), [true, false, false, false, false, true]);
    h.get_by_label("Import 2 photos").click();
    h.run_steps(3);
    wait_until(&mut h, |app| {
        !app.import_dialog.is_open() && !app.library.is_scanning() && app.current.is_some()
    });
    assert_eq!(h.state().library.photo_count(), 2);
    assert_eq!(current(&h), "a.ARW");
    let opened = h.state().last_folder.clone().unwrap();
    assert_eq!(opened.parent().unwrap(), folder.0.join("photos"));
    let copy = fs::read(opened.join("f.ARW")).unwrap();
    assert_eq!(
        copy,
        fs::read(folder.0.join("card/DCIM/100/f.ARW")).unwrap()
    );

    // The next import knows the folder, and what was imported now.
    let dialog = ImportDialog::new(Some(folder.0.join("import.json")));
    assert_eq!(dialog.target(), Some(folder.0.join("photos").as_path()));
    open_import(&mut h, &folder);
    assert_eq!(selected(&h), [false, false, true, true, true, false]);
    h.get_by_label("Select none").click();
    h.run_steps(3);
    // There is nothing to do.
    press(&mut h, Key::Enter);
    assert!(h.state().import_dialog.is_open() && !h.state().import_dialog.is_importing());
    press(&mut h, Key::Escape);
    assert!(!h.state().import_dialog.is_open());
}

#[test]
fn import_button_fits_into_narrow_panels() {
    let mut h = app(0.0);
    let rect = |h: &Harness<'_, App>, name: &str| h.get_by_label(name).rect();
    let (import, open) = (rect(&h, "Import…"), rect(&h, NO_FOLDER));
    assert_eq!(import.top(), open.top());
    assert!(open.width() > import.width(), "{import} {open}");
    drag(
        &mut h,
        pos2(310.0, 500.0),
        pos2(100.0, 500.0),
        Modifiers::NONE,
    );
    let (import, open) = (rect(&h, "Import…"), rect(&h, NO_FOLDER));
    assert!(import.top() >= open.bottom(), "{import} {open}");
    assert!(import.right() < 175.0 && open.width() > 90.0, "{open}");
}

/// Folders with photos, some of them only inside of others.
fn library_folders(folder: &Folder) -> PathBuf {
    let root = folder.0.join("RAW");
    for name in ["2026 - Coast", "2025/Mosel", "2025/Zoo"] {
        let folder = root.join(name);
        fs::create_dir_all(&folder).unwrap();
        for photo in ["a.ARW", "b.ARW"] {
            fs::write(folder.join(photo), fake_raw([90, 120, 60], 1)).unwrap();
        }
    }
    root
}

fn wait_for_places(h: &mut Harness<'_, App>) {
    h.run_steps(3);
    wait_until(h, |app| app.library.places.is_idle());
    h.run_steps(3);
}

fn wait_for_folder(h: &mut Harness<'_, App>, folder: &std::path::Path) {
    wait_until(h, |app| {
        !app.library.is_scanning() && app.last_folder.as_deref() == Some(folder)
    });
    h.run_steps(3);
}

#[test]
fn the_list_of_places_switches_folders() {
    let folder = Folder::new("places");
    let root = library_folders(&folder);
    let file = folder.0.join("places.json");
    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    h.state_mut().library.places = Places::new(Some(file.clone()));
    h.state_mut().import_dialog.set_target(&ctx, root.clone());
    h.run_steps(3);

    h.get_by_label(NO_FOLDER).click();
    wait_for_places(&mut h);
    // The only folder of the library is unfolded.
    h.get_by_label("Fold: RAW");
    assert!(h.query_by_label("Mosel").is_none());
    // There are no photos directly in it, so it unfolds as well.
    h.get_by_label("2025").click();
    wait_for_places(&mut h);
    h.get_by_label("Mosel").click();
    wait_for_folder(&mut h, &root.join("2025/Mosel"));
    assert_eq!(h.state().library.photo_count(), 2);
    assert!(h.query_by_label("Zoo").is_none(), "the list is closed");

    // With the keyboard, by name.
    h.key_press(Key::L);
    wait_for_places(&mut h);
    h.event(Event::Text("zoo".to_owned()));
    wait_for_places(&mut h);
    assert!(h.query_by_label("Mosel").is_some(), "the current folder");
    h.get_by_label("Zoo");
    h.key_press(Key::Enter);
    wait_for_folder(&mut h, &root.join("2025/Zoo"));
    assert!(!file.exists(), "nothing outside of the library was opened");

    // Folders from outside are remembered, and can be added.
    let other = folder.0.join("Other");
    fs::create_dir(&other).unwrap();
    h.state_mut().open(&ctx, other.clone());
    wait_for_folder(&mut h, &other);
    h.key_press(Key::L);
    wait_for_places(&mut h);
    h.get_by_label("Recent");
    h.get_by_label("Add to library: Other").click();
    wait_for_places(&mut h);
    assert!(h.query_by_label("Recent").is_none());
    assert_eq!(Places::new(Some(file)).folders(), [other]);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.query_by_label("Folders").is_none());
}

#[test]
fn folders_are_added_in_the_settings() {
    let folder = Folder::new("places-settings");
    let root = library_folders(&folder);
    let mut h = app(0.0);
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Folders").click();
    h.run_steps(3);
    let add = |h: &mut Harness<'_, App>, text: &str| {
        h.ctx
            .memory_mut(|m| m.request_focus(Id::new("address of a folder")));
        h.run_steps(2);
        h.state_mut().library.places.address = text.to_owned();
        h.key_press(Key::Enter);
        h.run_steps(3);
    };
    add(&mut h, "photos");
    assert!(h.state().library.places.folders().is_empty());
    assert!(
        h.query_all_by_label_contains("This is no folder")
            .next()
            .is_some()
    );
    add(&mut h, root.to_str().unwrap());
    assert_eq!(
        h.state().library.places.folders(),
        std::slice::from_ref(&root)
    );
    assert!(
        h.query_all_by_label_contains("This is no folder")
            .next()
            .is_none()
    );
    h.get_by_label(&format!("Remove: {}", root.display()))
        .click();
    h.run_steps(3);
    assert!(h.state().library.places.folders().is_empty());
    assert!(root.join("2025/Zoo/a.ARW").exists());
    assert!(h.state().settings.is_open());
}

/// Changes the exposure in the file, as another computer would.
fn change_elsewhere(photo: &std::path::Path, exposure: f64) {
    let text = format!(r#"{{"version": 1, "edits": {{"exposure": {exposure}}}, "rating": 3}}"#);
    fs::write(sidecar::sidecar(photo), text).unwrap();
}

#[test]
fn edits_of_another_computer_are_shown() {
    let folder = rating_folder("changed-elsewhere");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    wait_until(&mut h, |app| app.current.is_some());
    let photo = h.state().current.clone().unwrap();
    change_elsewhere(&photo, 0.5);
    h.run_steps(3);
    assert_eq!(h.state().values[0], 0.0);
    h.event(Event::WindowFocused(false));
    h.input_mut().focused = false;
    h.run_steps(2);
    h.input_mut().focused = true;
    wait_until(&mut h, |app| app.values[0] == 0.5);
    h.run_steps(3);
    // This was no change of the user.
    assert!(h.state().undo.is_empty());
    assert_eq!(h.state().warning, None);
    // Changes are based on it.
    h.state_mut().values[0] = 0.75;
    wait_until(&mut h, |_| sidecar::load(&photo).unwrap().values[0] == 0.75);
    assert_eq!(h.state().warning, None);
    assert_eq!(sidecar::load_mark(&photo).stars, 3);
}

#[test]
fn own_edits_become_a_variant_if_another_computer_changed_the_photo() {
    let folder = rating_folder("conflict");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    wait_until(&mut h, |app| app.current.is_some());
    let photo = h.state().current.clone().unwrap();
    let count = h.state().library.photo_count();
    change_elsewhere(&photo, 0.5);
    h.state_mut().values[0] = -1.0;
    wait_until(&mut h, |app| app.current.as_ref() != Some(&photo));
    let variant = h.state().current.clone().unwrap();
    assert_eq!(variants::original(&variant), photo);
    assert_eq!(h.state().library.photo_count(), count + 1);
    assert_eq!(h.state().values[0], -1.0);
    assert!(h.state().warning.as_ref().unwrap().contains("Variant 1"));

    // Later changes go there as well, and so does undo.
    h.state_mut().values[0] = -2.0;
    wait_until(&mut h, |app| {
        app.saver.is_idle() && sidecar::load(&variant).unwrap().values[0] == -2.0
    });
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    wait_until(&mut h, |app| {
        app.saver.is_idle() && sidecar::load(&variant).unwrap().values[0] == -1.0
    });
    assert_eq!(sidecar::load(&photo).unwrap().values[0], 0.5);

    // The photo shows the other edits, and can be changed again.
    press(&mut h, Key::ArrowLeft);
    assert_eq!(h.state().current.as_ref(), Some(&photo));
    assert_eq!(h.state().values[0], 0.5);
    h.state_mut().values[0] = 1.0;
    wait_until(&mut h, |app| {
        app.saver.is_idle() && sidecar::load(&photo).unwrap().values[0] == 1.0
    });
    assert_eq!(h.state().library.photo_count(), count + 1);
}

/// Chooses to move a folder that the list of places shows.
fn ask_to_move(h: &mut Harness<'_, App>, button: &str) {
    h.key_press(Key::L);
    wait_for_places(h);
    h.get_by_label(button).click();
    h.run_steps(3);
    assert!(h.state().archive.is_open());
    assert!(h.query_by_label("Folders").is_none(), "the list is closed");
}

/// Waits until the dialog knows everything. It is centred, so what it shows moves until then, and
/// clicks could miss.
fn wait_for_dialog(h: &mut Harness<'_, App>) {
    let is_ready = |h: &Harness<'_, App>| {
        let button = h.query_by_role_and_label(Role::Button, "Move");
        button.is_some_and(|button| !button.accesskit_node().is_disabled())
    };
    for _ in 0..500 {
        if is_ready(h) {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    assert!(is_ready(h));
    h.run_steps(3);
}

/// Presses "Move" once the dialog knows everything, and waits until it is done.
fn move_folder(h: &mut Harness<'_, App>) {
    wait_for_dialog(h);
    h.get_by_role_and_label(Role::Button, "Move").click();
    h.run_steps(2);
    wait_until(h, |app| {
        !app.archive.is_moving() && app.library.places.moving.is_none()
    });
    h.run_steps(3);
}

#[test]
fn folders_move_to_the_archive_and_back_with_their_edits() {
    let folder = Folder::new("archive");
    let root = library_folders(&folder);
    let nas = folder.0.join("NAS");
    fs::create_dir(&nas).unwrap();
    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    let file = folder.0.join("places.json");
    h.state_mut().library.places = Places::new(Some(file.clone()));
    h.state_mut().import_dialog.set_target(&ctx, root.clone());
    let old = root.join("2025/Mosel");
    h.state_mut().open(&ctx, old.join("a.ARW"));
    wait_for_folder(&mut h, &old);
    // Not saved yet when the folder moves.
    h.state_mut().values[0] = 0.5;
    h.state_mut().library.rate(4);
    h.run_steps(2);

    ask_to_move(&mut h, "Move to archive…: Mosel");
    assert!(h.query_by_role_and_label(Role::Button, "Move").is_some());
    // Asks for the archive only once.
    h.state_mut().library.places.archive_address = nas.display().to_string();
    h.ctx
        .memory_mut(|m| m.request_focus(Id::new("address of the archive")));
    h.run_steps(2);
    h.key_press(Key::Enter);
    h.run_steps(3);
    assert_eq!(h.state().library.places.archive, Some(nas.clone()));
    move_folder(&mut h);
    let names = |folder: &std::path::Path| -> Vec<String> {
        let entries = fs::read_dir(folder).unwrap().flatten();
        entries
            .map(|entry| crate::file_name(&entry.path()))
            .collect()
    };
    // The year depends on when the test photos were made, which is now.
    let [name] = names(&nas).try_into().unwrap();
    assert!(
        name.ends_with(" - Mosel") && name.starts_with("20"),
        "{name}"
    );
    let new = nas.join(&name);
    assert!(!old.exists());
    wait_for_folder(&mut h, &new);
    assert_eq!(sidecar::load(&new.join("a.ARW")).unwrap().values[0], 0.5);
    assert_eq!(sidecar::load_mark(&new.join("a.ARW")).stars, 4);
    let kept = Places::new(Some(file));
    assert_eq!((kept.archive, kept.moving), (Some(nas.clone()), None));
    assert!(!h.state().edits.keys().any(|path| path.starts_with(&old)));

    // Another computer changes it, so what the app knew of the old path must not return.
    change_elsewhere(&new.join("a.ARW"), 1.5);
    h.get_by_role_and_label(Role::Button, "Close").click();
    h.run_steps(3);
    // The button and the search tell that it is archived.
    const TOOLTIP: usize = 45; // Longer than the delay of half a second.
    h.get_by_role_and_label(Role::Button, &name).hover();
    h.run_steps(TOOLTIP);
    h.get_by_label_contains("In the archive");
    h.key_press(Key::L);
    wait_for_places(&mut h);
    h.get_by_label("Folders").hover();
    h.run_steps(TOOLTIP);
    assert!(h.query_by_label_contains("In the archive").is_none());
    h.event(Event::Text("mosel".to_owned()));
    wait_for_places(&mut h);
    let rows = h.get_all_by_role_and_label(Role::Button, &name);
    // The button above has the same name.
    let row = rows.max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()));
    row.unwrap().hover();
    h.run_steps(TOOLTIP);
    h.get_by_label_contains("In the archive");
    h.key_press(Key::Escape);
    h.run_steps(3);
    ask_to_move(&mut h, &format!("Move back to this computer…: {name}"));
    move_folder(&mut h);
    let back = root.join(&name);
    wait_for_folder(&mut h, &back);
    assert!(back.join("b.ARW").exists() && !new.exists());
    h.state_mut().open(&ctx, back.join("a.ARW"));
    // It may be the current one already, until the folder is read again.
    h.step();
    wait_until(&mut h, |app| {
        !app.library.is_scanning() && app.current == Some(back.join("a.ARW"))
    });
    assert_eq!(h.state().values[0], 1.5);
}

#[test]
fn rejected_photos_only_move_to_the_archive_if_wanted() {
    for is_wanted in [false, true] {
        let folder = Folder::new(&format!("wanted-rejected-{is_wanted}"));
        let root = library_folders(&folder);
        let nas = folder.0.join("NAS");
        fs::create_dir(&nas).unwrap();
        let old = root.join("2026 - Coast");
        // Stands in for the trash of the system.
        fs::create_dir(old.join("trash")).unwrap();
        let rejected = r#"{"version": 1, "rejected": true}"#;
        fs::write(sidecar::sidecar(&old.join("b.ARW")), rejected).unwrap();
        let mut h = app(0.0);
        let ctx = h.ctx.clone();
        h.state_mut().import_dialog.set_target(&ctx, root);
        let places = &mut h.state_mut().library.places;
        places.set_archive(Some(nas.clone())).unwrap();
        h.state_mut().open(&ctx, old.join("a.ARW"));
        wait_for_folder(&mut h, &old);
        ask_to_move(&mut h, "Move to archive…: 2026 - Coast");
        wait_for_dialog(&mut h);
        let name = "Also move rejected photos (1)";
        h.get_by_label("Rejected photos go to the trash.");
        if is_wanted {
            h.get_by_label(name).click();
            h.run_steps(3);
            assert!(h.query_by_label_contains("go to the trash").is_none());
        }
        move_folder(&mut h);
        let new = nas.join("2026 - Coast");
        assert!(new.join("a.ARW").exists() && !old.exists());
        assert_eq!(new.join("b.ARW").exists(), is_wanted);
        assert_eq!(new.join("trash/b.ARW").exists(), !is_wanted);
    }
}

#[test]
fn a_move_goes_on_after_a_restart() {
    let folder = Folder::new("archive-restart");
    let root = library_folders(&folder);
    let nas = folder.0.join("NAS");
    fs::create_dir(&nas).unwrap();
    let job = crate::archive::Job {
        from: root.join("2026 - Coast"),
        to: nas.join("2026 - Coast"),
        root: nas.clone(),
        with_rejected: false,
        is_removing: false,
    };
    let file = folder.0.join("places.json");
    let mut places = Places::new(Some(file.clone()));
    places.moving = Some(job.clone());
    places.save().unwrap();
    for button in ["Do not move", "Continue"] {
        let mut h = app(0.0);
        h.state_mut().library.places = Places::new(Some(file.clone()));
        h.run_steps(3);
        assert_eq!(h.state().library.places.moving, Some(job.clone()));
        h.get_by_label("Moving \"2026 - Coast\" is not finished");
        h.get_by_role_and_label(Role::Button, button).click();
        h.run_steps(3);
        wait_until(&mut h, |app| {
            !app.archive.is_moving() && app.library.places.moving.is_none()
        });
        assert_eq!(job.to.join("a.ARW").exists(), button == "Continue");
        assert_eq!(job.from.exists(), button != "Continue");
        places.save().unwrap();
    }
}

#[test]
fn photos_from_the_network_are_copied_when_their_folder_is_open() {
    let cache = crate::copies::tests::use_cache();
    let folder = Folder::new("copies");
    let nas = folder.0.join("fake-nas");
    fs::create_dir(&nas).unwrap();
    let photos = ["a", "b", "c"].map(|name| nas.join(format!("{name}.ARW")));
    for photo in &photos {
        fs::write(photo, fake_raw([90, 120, 60], 1)).unwrap();
    }
    let edits = sidecar::sidecar(&photos[1]);
    fs::write(&edits, r#"{"version": 1, "edits": {"exposure": 1}}"#).unwrap();
    let mut h = app(0.0);
    let ctx = h.ctx.clone();
    h.state_mut().open(&ctx, photos[1].clone());
    let copies = || {
        photos
            .each_ref()
            .map(|photo| crate::copies::open(photo).to_owned())
    };
    wait_until(&mut h, |_| {
        copies().iter().all(|copy| copy.starts_with(cache))
    });
    assert!(!photos.iter().any(|photo| crate::copies::is_away(photo)));
    // Edits stay in the network, where other computers see them.
    wait_until(&mut h, |app| app.current.as_ref() == Some(&photos[1]));
    assert_eq!(h.state().values[0], 1.0);
    h.state_mut().values[0] = 2.0;
    wait_until(&mut h, |_| {
        sidecar::load(&photos[1]).unwrap().values[0] == 2.0
    });
    for copy in copies() {
        assert!(!sidecar::sidecar(&copy).exists());
        fs::remove_file(copy).unwrap();
    }
    let _ = fs::remove_dir(cache);
}

/// Writes pictures of the list of places and its settings to target.
#[test]
#[ignore]
fn places_screenshot() {
    let folder = Folder::new("places-screenshot");
    let root = library_folders(&folder);
    let archive = folder.0.join("Archive");
    fs::create_dir_all(archive.join("2024")).unwrap();
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let ctx = h.ctx.clone();
    let save = |h: &mut Harness<'_, App>, name: &str| {
        h.run_steps(10);
        let image = h.render().unwrap();
        image.save(format!("target/places-{name}.png")).unwrap();
    };
    h.state_mut().import_dialog.set_target(&ctx, root.clone());
    let places = &mut h.state_mut().library.places;
    places.set_archive(Some(archive)).unwrap();
    places.add("/run/media/me/USB disk".into()).unwrap();
    places.opened(&folder.0.join("Old scans")).unwrap();
    h.state_mut().open(&ctx, root.join("2025/Mosel"));
    wait_for_folder(&mut h, &root.join("2025/Mosel"));
    save(&mut h, "closed");
    h.key_press(Key::L);
    wait_for_places(&mut h);
    save(&mut h, "open");
    h.event(Event::Text("2025".to_owned()));
    wait_for_places(&mut h);
    save(&mut h, "search");
    h.key_press(Key::Escape);
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, "Folders").click();
    save(&mut h, "settings");
    h.set_size(MIN_WINDOW.into());
    save(&mut h, "settings-small");
    h.set_size(SIZE);
    press(&mut h, Key::Escape);
    let archive = h.state_mut().library.places.archive.take();
    ask_to_move(&mut h, "Move to archive…: Mosel");
    std::thread::sleep(Duration::from_millis(200));
    save(&mut h, "move-first");
    press(&mut h, Key::Escape);
    h.state_mut().library.places.archive = archive;
    ask_to_move(&mut h, "Move to archive…: Mosel");
    std::thread::sleep(Duration::from_millis(200));
    save(&mut h, "move");
    move_folder(&mut h);
    save(&mut h, "moved");
    h.key_press(Key::L);
    wait_for_places(&mut h);
    save(&mut h, "archived");
    h.event(Event::Text("mosel".to_owned()));
    wait_for_places(&mut h);
    save(&mut h, "archived-search");
    h.key_press(Key::Escape);
    h.run_steps(3);

    crate::copies::tests::use_cache();
    let nas = folder.0.join("fake-nas");
    fs::create_dir(&nas).unwrap();
    for name in ["a", "b", "c", "d", "e", "f", "g", "h"] {
        fs::write(nas.join(format!("{name}.ARW")), fake_raw([90, 120, 60], 1)).unwrap();
    }
    // While somebody else reads, nothing is copied in the background.
    fs::write(nas.join("other.ARW"), "").unwrap();
    let reading = crate::copies::open(&nas.join("other.ARW"));
    fs::remove_file(nas.join("other.ARW")).unwrap();
    h.state_mut().open(&ctx, nas.clone());
    wait_for_folder(&mut h, &nas);
    std::thread::sleep(Duration::from_millis(200));
    h.state_mut().library.rate(5);
    save(&mut h, "away");
    drop(reading);
    std::thread::sleep(Duration::from_millis(200));
    save(&mut h, "copied");
}

/// Writes pictures of the import to target.
#[test]
#[ignore]
fn import_screenshot() {
    let folder = Folder::new("import-screenshot");
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let save = |h: &mut Harness<'_, App>, name: &str| {
        h.run_steps(10);
        let image = h.render().unwrap();
        image.save(format!("target/import-{name}.png")).unwrap();
    };
    h.state_mut().import_dialog.devices = Vec::new;
    h.key_press_modifiers(Modifiers::COMMAND, Key::I);
    save(&mut h, "empty");
    press(&mut h, Key::Escape);
    open_import(&mut h, &folder);
    save(&mut h, "dialog");
    h.set_size(vec2(900.0, 500.0));
    save(&mut h, "small-window");
    h.set_size(SIZE);
    h.run_steps(3);
    fs::remove_file(folder.0.join("card/DCIM/100/d.ARW")).unwrap();
    press(&mut h, Key::Enter);
    wait_until(&mut h, |app| !app.import_dialog.is_importing());
    save(&mut h, "failed");
}

/// Writes pictures of the export to target.
#[test]
#[ignore]
fn export_screenshot() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let save = |h: &mut Harness<'_, App>, name: &str| {
        h.run_steps(10);
        let image = h.render().unwrap();
        image.save(format!("target/export-{name}.png")).unwrap();
    };
    save(&mut h, "toolbar");
    h.key_press_modifiers(Modifiers::COMMAND, Key::E);
    save(&mut h, "dialog");
    for name in ["Format: TIFF", "Long edge"] {
        h.get_by_label(name).click();
        h.run_steps(3);
    }
    save(&mut h, "tiff");
    h.set_size(vec2(900.0, 500.0));
    save(&mut h, "small-window");
    h.set_size(SIZE);
    h.run_steps(3);
    // The file is not a real photo, so this shows an error.
    h.key_press(Key::Enter);
    h.run_steps(3);
    wait_until(&mut h, |app| !app.exporter.is_running());
    save(&mut h, "failed");
}

/// Writes pictures of the toolbar to target, twice as large as on most screens.
#[test]
#[ignore]
fn toolbar_screenshot() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    h.ctx.set_pixels_per_point(2.0);
    h.run_steps(3);
    for theme in Theme::ALL {
        let look = Look {
            theme,
            ..Look::default()
        };
        theme::apply(&h.ctx, look);
        for (width, compare) in [(1440, false), (1440, true), (1100, false), (960, false)] {
            h.set_size(vec2(width as f32, 300.0));
            h.state_mut().compare = compare;
            h.run_steps(10);
            let image = h.render().unwrap();
            let bar = image::imageops::crop_imm(&image, 0, 0, image.width(), 110).to_image();
            let name = theme.name();
            bar.save(format!("target/toolbar-{name}-{width}-{compare}.png"))
                .unwrap();
        }
    }
}

/// Exports a drawn landscape to target/export-sample.jpg and .png.
#[test]
#[ignore]
fn export_sample() {
    let folder = Folder::new("export-sample");
    let pixels = landscape(2400, 1600, 3.0);
    let image = image::RgbImage::from_fn(2400, 1600, |x, y| {
        let pixel = pixels[(y * 2400 + x) as usize];
        image::Rgb(pixel.map(|v| (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0) as u8))
    });
    write_jpeg(&folder.0.join("a.jpg"), &image, Vec::new());
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    for format in [Format::Jpeg, Format::Png] {
        let options = Options {
            format,
            limit_size: true,
            long_edge: 900,
            sharpening: Sharpening::Standard,
            ..Default::default()
        };
        let name = format!("a.{}", format.extension());
        export(&mut h, options, &name);
        let target = format!("target/export-sample.{}", format.extension());
        fs::copy(folder.0.join("Exported").join(name), target).unwrap();
    }
}

/// Everything in front of `from` belongs to the layer.
fn linear(from: [f64; 2], to: [f64; 2]) -> Shape {
    Shape::Linear { from, to }
}

/// Covers the whole photo.
const EVERYWHERE: Shape = Shape::Linear {
    from: [0.5, 5.0],
    to: [0.5, 6.0],
};

fn add_layer(h: &mut Harness<'_, App>, shape: Shape) -> LayerId {
    let id = h.state_mut().layers.add(shape).unwrap();
    h.state_mut().tools.layers_open = true;
    // Not `run`, which waits forever for a loading spinner.
    h.run_steps(5);
    id
}

/// Adds a layer with the menu.
fn choose_layer(h: &mut Harness<'_, App>, name: &str) {
    h.get_by_label("+ Add layer").click();
    h.run_steps(5);
    let button = h.get_by_label(name).rect().center();
    click(h, button);
    h.run_steps(5);
}

/// Late enough not to be the second half of a double-click.
fn slow_click(h: &mut Harness<'_, App>, pos: Pos2) {
    h.run_steps(60);
    click(h, pos);
}

fn layer_values(h: &Harness<'_, App>, id: LayerId) -> Values {
    h.state().layers.find(id).unwrap().values
}

#[test]
fn tools_change_only_the_selected_layer() {
    let mut h = app(1.0);
    h.set_size(vec2(SIZE.x, 1450.0));
    let id = add_layer(&mut h, EVERYWHERE);
    let row = |h: &Harness<'_, App>, name: &str| h.get_by_label(name).rect().center();
    let at = row(&h, "Layer: Layer 1");
    slow_click(&mut h, at);
    h.run();
    assert_eq!(h.state().selected, id);
    let contrast = track(&h, "Contrast");
    slow_click(&mut h, contrast.lerp_inside(vec2(0.75, 0.5)));
    h.run();
    assert!(layer_values(&h, id)[2] > 40.0);
    assert_eq!((h.state().values[0], h.state().values[2]), (1.0, 0.0));
    assert_eq!(layer_values(&h, id)[0], 0.0);

    // Hiding a tool is also only for this layer.
    let hide = h.get_by_label("Hide the effect of Tone").rect().center();
    slow_click(&mut h, hide);
    h.run();
    let shown = h.state().shown_stack();
    assert_eq!(shown.values(id).unwrap()[2], 0.0);
    assert_eq!(shown.background[0], 1.0);
    let show = h.get_by_label("Show the effect of Tone").rect().center();
    slow_click(&mut h, show);
    h.run();
    assert!(h.state().shown_stack() == h.state().stack());

    // The vignette belongs to the photo.
    open_tab(&mut h, "Effects");
    expand(&mut h, &["Grain", "LUT", "Glow"]);
    assert_eq!(h.get_all_by_label("For the whole photo").count(), 4);
    h.state_mut().tools.search = "vignette".to_owned();
    h.run();
    let corners = track(&h, "Amount");
    slow_click(&mut h, corners.lerp_inside(vec2(0.25, 0.5)));
    h.run();
    assert!(h.state().values[11] < -40.0);
    assert_eq!(layer_values(&h, id)[11], 0.0);
    h.state_mut().tools.search.clear();
    h.run();

    let at = row(&h, "Background");
    slow_click(&mut h, at);
    h.run();
    assert_eq!(h.state().selected, BACKGROUND);
    let remove = row(&h, "Remove layer: Layer 1");
    slow_click(&mut h, remove);
    h.run();
    assert!(h.state().layers.is_empty());
    assert_eq!(h.state().values[0], 1.0);
}

#[test]
fn typed_values_stay_in_the_layer_they_were_typed_for() {
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 1300.0));
    let first = add_layer(&mut h, EVERYWHERE);
    let second = add_layer(&mut h, EVERYWHERE);
    h.state_mut().selected = first;
    h.run();
    let at = field(&h, "Exposure");
    slow_click(&mut h, at);
    h.run();
    type_text(&mut h, "2");
    let at = h.get_by_label("Layer: Layer 2").rect().center();
    slow_click(&mut h, at);
    h.run();
    assert_eq!(h.state().selected, second);
    assert_eq!(layer_values(&h, first)[0], 2.0);
    assert_eq!(layer_values(&h, second)[0], 0.0);
}

#[test]
fn layers_are_listed_hidden_moved_and_renamed() {
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 1300.0));
    let ids = [(); 2].map(|()| add_layer(&mut h, EVERYWHERE));
    let press_on = |h: &mut Harness<'_, App>, name: &str| {
        let at = h.get_by_label(name).rect().center();
        slow_click(h, at);
        h.run();
    };
    let top = |h: &Harness<'_, App>, name: &str| h.get_by_label(name).rect().top();
    // The topmost layer comes first.
    assert!(top(&h, "Layer: Layer 2") < top(&h, "Layer: Layer 1"));
    assert!(top(&h, "Layer: Layer 1") < top(&h, "Background"));
    press_on(&mut h, "Layer: Layer 1");
    press_on(&mut h, "Move up");
    assert!(top(&h, "Layer: Layer 1") < top(&h, "Layer: Layer 2"));
    assert_eq!(h.state().selected, ids[0]);
    press_on(&mut h, "Hide the layer: Layer 1");
    assert!(!h.state().layers.find(ids[0]).unwrap().visible);
    press_on(&mut h, "Invert mask");
    assert!(h.state().layers.find(ids[0]).unwrap().mask.inverted);
    // They are in the box with the list, and only for a layer.
    assert!(top(&h, "Background") < top(&h, "Opacity"));
    assert!(top(&h, "Opacity") < top(&h, "Tone"));
    press_on(&mut h, "Background");
    assert!(h.query_by_label("Opacity").is_none());

    let at = h.get_by_label("Layer: Layer 1").rect().center();
    slow_click(&mut h, at);
    click(&mut h, at);
    h.run();
    type_text(&mut h, "Sky");
    h.key_press(Key::Enter);
    h.run();
    h.get_by_label("Layer: Sky");
    assert_eq!(h.state().layers.find(ids[0]).unwrap().name, "Sky");
}

#[test]
#[ignore]
fn the_kind_of_a_mask_can_be_changed() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let shape = linear([0.5, 0.25], [0.5, 0.75]);
    let id = add_layer(&mut h, shape.clone());
    h.state_mut().selected = id;
    h.state_mut().change_selected(|values| values[0] = 1.0);
    h.run();
    let mask = |h: &Harness<'_, App>| h.state().layers.find(id).unwrap().mask.shape.clone();
    assert!(h.query_by_label("Feather").is_none());
    h.get_by_label("Radial").click();
    h.run();
    assert!(matches!(mask(&h), Shape::Radial { .. }));
    assert_eq!(layer_values(&h, id)[0], 1.0);
    h.get_by_label("Feather");
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(mask(&h), shape);
}

#[test]
fn layers_can_be_undone_and_are_not_copied() {
    let folder = Folder::new("layers");
    for name in ["a.ARW", "b.ARW"] {
        fs::write(folder.0.join(name), fake_raw([90, 90, 90], 1)).unwrap();
    }
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    let id = add_layer(&mut h, EVERYWHERE);
    h.state_mut().selected = id;
    h.state_mut().change_selected(|values| values[0] = 1.0);
    h.state_mut().values[2] = 20.0;
    h.run_steps(5);
    h.state_mut().change_selected(|values| values[0] = 2.0);
    h.run_steps(5);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(5);
    assert_eq!(layer_values(&h, id)[0], 1.0);
    assert_eq!(h.state().selected, id);

    let ctx = h.ctx.clone();
    h.state_mut().copy_edits(&ctx);
    press(&mut h, Key::ArrowRight);
    assert_eq!(current(&h), "b.ARW");
    assert!(h.state().layers.is_empty());
    assert_eq!(h.state().selected, BACKGROUND);
    h.state_mut().paste_edits();
    h.run_steps(5);
    assert_eq!(h.state().values[2], 20.0);
    assert!(h.state().layers.is_empty());

    press(&mut h, Key::ArrowLeft);
    assert_eq!(layer_values(&h, id)[0], 1.0);
    h.state_mut().paste_edits();
    h.run_steps(5);
    assert_eq!(layer_values(&h, id)[0], 1.0);
    h.state_mut().reset_edits();
    h.run_steps(5);
    assert!(h.state().layers.is_empty());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(5);
    // Undoing twice also takes back adding the layer.
    assert_eq!(layer_values(&h, id)[0], 1.0);
}

/// Colors, brightness and details of all kinds.
fn colorful_photo() -> Photo {
    Photo {
        pixels: (0..600 * 400)
            .map(|i| {
                let (x, y) = ((i % 600) as f32 / 600.0, (i / 600) as f32 / 400.0);
                let spots = 1.0 + 0.3 * (x * 150.0).sin() * (y * 100.0).sin();
                let stripes = if i % 40 < 20 { 1.0 } else { 1.4 };
                let light = 0.02 * 40.0_f32.powf(y) * spots * stripes;
                [0.0, 2.1, 4.2].map(|turn| light * (1.0 + 0.7 * (x * TAU + turn).cos()))
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    }
}

fn develop(renderer: &Renderer, photo: &GpuPhoto, stack: &Stack) -> Vec<[f32; 3]> {
    renderer
        .export(photo, FULL, uncropped, stack)
        .unwrap()
        .pixels
}

fn farthest(a: &[[f32; 3]], b: &[[f32; 3]]) -> f32 {
    let (a, b) = (a.as_flattened(), b.as_flattened());
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b).abs())
        .fold(0.0, f32::max)
}

fn layered(shape: Shape, values: Values) -> Stack {
    let mut stack = Stack::from(UNEDITED);
    let id = stack.layers.add(shape).unwrap();
    stack.layers.change(id, |layer| layer.values = values);
    stack
}

#[test]
#[ignore]
fn layers_have_all_tools_of_the_background() {
    let renderer = renderer();
    let mut photo = renderer.upload(&colorful_photo()).unwrap();
    let soft = Image {
        width: 600,
        pixels: vec![[0.2, 0.3, 0.1]; 600 * 400],
    };
    let denoised = renderer.upload_denoised(&soft);
    renderer.add_denoised(&mut photo, denoised, denoise::Method::Ai);
    let unedited = develop(&renderer, &photo, &UNEDITED.into());

    let mut edits: Vec<(String, Values)> = SETTINGS
        .iter()
        .enumerate()
        // Those of the lens and the effects are for the whole photo.
        .filter(|(i, _)| ![11, 12, 13, 14, FILTER].contains(i) && (*i < 67 || *i == TEXTURE))
        .map(|(i, setting)| {
            let mut values = UNEDITED;
            values[i] = setting.clamp(40.0);
            if i >= GRADING {
                // Hue, blending and balance need a color.
                values[GRADING + 1] = 40.0;
                values[GRADING + 7] = 40.0;
            } else if i >= BRIGHTNESSES {
                values[BLACK_WHITE] = 1.0;
                values[FILTER] = 3.0;
            }
            (setting.key.to_owned(), values)
        })
        .collect();
    let mut curves = UNEDITED;
    curves.curves[0] = Curve::from_points(&[[0.0, 10.0], [40.0, 60.0], [100.0, 90.0]]).unwrap();
    curves.curves[1] = Curve::from_points(&[[0.0, 0.0], [50.0, 30.0], [100.0, 100.0]]).unwrap();
    edits.push(("curves".to_owned(), curves));
    let mut colors = UNEDITED;
    for hue in [20.0, 140.0, 260.0] {
        colors.color_edits.add(ColorEdit {
            hue,
            before: 40.0,
            after: 40.0,
            hue_shift: 20.0,
            lightness: -30.0,
            ..ColorEdit::WHOLE
        });
    }
    edits.push(("color edits".to_owned(), colors));

    for (name, values) in edits {
        let below = develop(&renderer, &photo, &values.into());
        let above = develop(&renderer, &photo, &layered(EVERYWHERE, values));
        assert!(farthest(&below, &unedited) > 0.01, "{name} does something");
        let difference = farthest(&below, &above);
        assert!(difference < 0.002, "{name}: {difference}");
    }
}

#[test]
#[ignore]
fn layers_change_only_what_is_in_their_mask() {
    let renderer = renderer();
    let photo = renderer.upload(&grey_photo(|_, _| 0.05)).unwrap();
    let grey =
        |stack: &Stack, x: usize, y: usize| develop(&renderer, &photo, stack)[y * 600 + x][0];
    let with = |exposure: f64| {
        let mut values = UNEDITED;
        values[0] = exposure;
        values
    };
    let level = |exposure: f64| grey(&with(exposure).into(), 300, 200);
    let close = |a: f32, b: f32| assert!((a - b).abs() < 0.003, "{a} {b}");

    let gradient = linear([0.25, 0.5], [0.75, 0.5]);
    let stack = layered(gradient, with(2.0));
    close(grey(&stack, 100, 50), level(2.0));
    close(grey(&stack, 300, 50), level(1.0));
    close(grey(&stack, 500, 350), level(0.0));
    // No steps in between.
    let row = &develop(&renderer, &photo, &stack)[..600];
    for pair in row.windows(2) {
        let step = pair[0][0] - pair[1][0];
        assert!((-1e-4..0.006).contains(&step), "{step}");
    }

    let id = stack.layers.get()[0].id;
    let changed = |change: fn(&mut crate::layers::Layer)| {
        let mut stack = stack.clone();
        stack.layers.change(id, change);
        stack
    };
    let half = changed(|layer| layer.opacity = 50.0);
    close(grey(&half, 100, 50), level(1.0));
    let inverted = changed(|layer| layer.mask.inverted = true);
    close(grey(&inverted, 100, 50), level(0.0));
    close(grey(&inverted, 500, 50), level(2.0));
    let unedited = develop(&renderer, &photo, &UNEDITED.into());
    for same in [
        changed(|layer| layer.visible = false),
        changed(|layer| layer.opacity = 0.0),
        changed(|layer| layer.values = UNEDITED),
    ] {
        assert_eq!(develop(&renderer, &photo, &same), unedited);
    }

    // Layers build on each other, and on the background.
    let mut both = stack.clone();
    both.background = with(-1.0);
    let radial = Shape::Radial {
        center: [0.8, 0.5],
        radii: [0.1, 0.1],
        angle: 0.0,
        feather: 50.0,
    };
    let id = both.layers.add(radial).unwrap();
    both.layers.change(id, |layer| layer.values[0] = 1.5);
    close(grey(&both, 100, 200), level(1.0));
    close(grey(&both, 480, 200), level(0.5));
    close(grey(&both, 480, 380), level(-1.0));
}

#[test]
#[ignore]
fn denoising_and_sharpening_can_be_in_a_layer_only() {
    let renderer = renderer();
    let mut photo = renderer.upload(&soft_edge()).unwrap();
    let mut values = UNEDITED;
    values[SHARPENING] = 100.0;
    let everywhere = develop(&renderer, &photo, &values.into());
    let unedited = develop(&renderer, &photo, &UNEDITED.into());
    let top = linear([0.5, 0.4], [0.5, 0.6]);
    let half = develop(&renderer, &photo, &layered(top.clone(), values));
    let (upper, lower) = (..150 * 600, 250 * 600..);
    assert!(farthest(&half[upper], &everywhere[upper]) < 1e-3);
    assert!(farthest(&half[lower.clone()], &unedited[lower.clone()]) < 1e-3);
    assert!(farthest(&everywhere, &unedited) > 0.01);

    let image = Image {
        width: 600,
        pixels: vec![[0.5; 3]; 600 * 400],
    };
    let denoised = renderer.upload_denoised(&image);
    renderer.add_denoised(&mut photo, denoised, denoise::Method::Ai);
    let mut values = UNEDITED;
    values[DENOISE] = 100.0;
    let everywhere = develop(&renderer, &photo, &values.into());
    let half = develop(&renderer, &photo, &layered(top, values));
    assert!(farthest(&half[upper], &everywhere[upper]) < 1e-3);
    assert!(farthest(&half[lower.clone()], &unedited[lower]) < 1e-3);
}

/// Selects a new layer that makes everything above the middle brighter.
fn bright_layer(h: &mut Harness<'_, App>) -> LayerId {
    let id = add_layer(h, linear([0.5, 0.45], [0.5, 0.55]));
    h.state_mut().selected = id;
    h.state_mut().change_selected(|values| values[0] = 2.0);
    h.run();
    id
}

#[test]
#[ignore]
fn masks_stay_in_place_in_a_crop_and_can_be_dragged() {
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let id = bright_layer(&mut h);
    h.state_mut().selected = BACKGROUND;
    h.run();
    let [bright, dark] = [0.3, 0.7].map(|y| pixel(&mut h, 0.4, y)[0]);
    assert!(bright > dark + 60, "{bright} {dark}");
    // Only the lower part is left.
    h.state_mut().crop = Some(Crop {
        rect: Rect::from_min_max(pos2(0.1, 0.6), pos2(0.9, 1.0)),
        ..Crop::WHOLE
    });
    h.run();
    let after = pixel(&mut h, 0.4, 0.4)[0];
    assert!(after.abs_diff(dark) <= 1, "{after} {dark}");
    h.state_mut().crop = None;
    h.state_mut().selected = id;
    h.run();

    // The handle is dragged, and not the photo.
    h.state_mut().view.set_zoom(1.5);
    h.run();
    let view = h.state().view;
    let from = h.get_by_label("Move the mask").rect().center();
    drag(&mut h, from, from + vec2(0.0, -90.0), Modifiers::NONE);
    h.run();
    assert_eq!(h.state().view, view);
    let shape = h.state().layers.find(id).unwrap().mask.shape.clone();
    let Shape::Linear { from: start, to } = shape else {
        unreachable!()
    };
    assert!(
        (start[1] - 0.3).abs() < 0.01 && (to[1] - 0.4).abs() < 0.01,
        "{start:?}"
    );
    // Everywhere else, the photo still moves.
    let place = canvas(&h).lerp_inside(vec2(0.2, 0.8));
    drag(&mut h, place, place + vec2(40.0, -30.0), Modifiers::NONE);
    h.run();
    assert_ne!(h.state().view, view);
    // One step for the whole drag.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    let shape = &h.state().layers.find(id).unwrap().mask.shape;
    assert_eq!(*shape, linear([0.5, 0.45], [0.5, 0.55]));
}

#[test]
#[ignore]
fn the_mask_and_the_colors_of_a_layer_can_be_shown() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let id = add_layer(&mut h, linear([0.5, 0.45], [0.5, 0.55]));
    h.state_mut().selected = id;
    h.run();
    let before = pixel(&mut h, 0.4, 0.4);
    let below = pixel(&mut h, 0.6, 0.6);
    // Also for a hidden layer.
    h.state_mut()
        .layers
        .change(id, |layer| layer.visible = false);
    press(&mut h, Key::M);
    assert!(h.state().show_mask);
    let [r, g, b] = pixel(&mut h, 0.4, 0.4);
    assert!(r > g + 80 && r > b + 80, "{r} {g} {b}");
    assert_eq!(pixel(&mut h, 0.6, 0.6), below);
    press(&mut h, Key::M);
    assert_eq!(pixel(&mut h, 0.4, 0.4), before);
}

/// Writes the photo to `target/light-*.png`: with only the exposure of its saved edits, then also
/// with highlights and shadows.
/// `RAW_FILE=photo.arw cargo test light_on_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn light_on_a_real_photo() {
    let Some(path) = std::env::var_os("RAW_FILE").map(PathBuf::from) else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let photo = raw::load(&path).unwrap();
    let renderer = renderer();
    let loaded = renderer.upload(&photo).unwrap();
    let size = loaded.size();
    let (width, height) = match size.x > size.y {
        true => (1500, (1500.0 * size.y / size.x) as u32),
        false => ((1500.0 * size.x / size.y) as u32, 1500),
    };
    let name = path.file_stem().unwrap().to_string_lossy();
    let saved = crate::sidecar::load(&path).unwrap().values;
    let exposure = saved[crate::tools::EXPOSURE];
    println!("white: {}", loaded.white());
    for (edit, highlights, shadows) in [
        ("exposed", 0.0, 0.0),
        ("shadows", 0.0, 89.0),
        ("highlights", -100.0, 0.0),
        ("both", -100.0, 100.0),
    ] {
        let mut values = crate::tools::unedited(&path);
        values[crate::tools::EXPOSURE] = exposure;
        values[crate::tools::HIGHLIGHTS] = highlights;
        values[crate::tools::SHADOWS] = shadows;
        let picture = renderer.export(&loaded, [width, height], uncropped, &values.into());
        let pixels = picture.unwrap().pixels;
        let bytes = pixels.iter().flatten();
        let bytes = bytes.map(|v| (v * 255.0).round() as u8).collect();
        image::RgbImage::from_raw(width, height, bytes)
            .unwrap()
            .save(format!("target/light-{name}-{edit}.png"))
            .unwrap();
    }
}

/// The colors that the photo gets with these settings.
fn with_settings(
    renderer: &Renderer,
    photo: &GpuPhoto,
    edit: impl Fn(&mut Values),
) -> Vec<[f32; 3]> {
    let mut values = UNEDITED;
    edit(&mut values);
    develop(renderer, photo, &values.into())
}

#[test]
#[ignore]
fn highlights_and_shadows_keep_details() {
    let renderer = renderer();
    // Dark and bright halves with a fine pattern.
    let light = |x: usize| if x < 300 { 0.05 } else { 0.18 };
    let photo = grey_photo(|x, y| light(x) * if (x / 3 + y / 3) % 2 == 0 { 1.15 } else { 0.87 });
    let photo = renderer.upload(&photo).unwrap();
    // Contrast of the pattern in stops, far from the edge, and the average.
    let measure = |pixels: &[[f32; 3]], first: usize| {
        let row = &pixels[200 * 600 + first..][..100];
        let light: Vec<f32> = (row.iter())
            .map(|p| DEFAULT_CURVE.invert(crate::resize::to_linear(p[0])).log2())
            .collect();
        let average = light.iter().sum::<f32>() / 100.0;
        (
            light.iter().map(|v| (v - average).abs()).sum::<f32>() / 50.0,
            average,
        )
    };
    let before = with_settings(&renderer, &photo, |_| {});
    for (setting, value, first) in [(3, -100.0, 420), (4, 100.0, 80)] {
        let new = with_settings(&renderer, &photo, |values| values[setting] = value);
        let [before, new] = [&before, &new].map(|pixels| measure(pixels, first));
        assert!(new.0 > 0.9 * before.0, "{before:?} {new:?}");
        // The whole area changes as well.
        let change = (new.1 - before.1) * value.signum() as f32;
        assert!(change > 0.3, "{before:?} {new:?}");
    }
}

#[test]
#[ignore]
fn highlights_and_shadows_keep_the_order_of_tones() {
    let renderer = &renderer();
    // Wide steps, in stops from the brightest light.
    let steps = |brightest: f32| {
        let photo = grey_photo(|x, _| (brightest - (x / 60) as f32).exp2());
        let photo = renderer.upload(&photo).unwrap();
        move |highlights: f64, shadows: f64| {
            let pixels = with_settings(renderer, &photo, |values| {
                values[crate::tools::HIGHLIGHTS] = highlights;
                values[crate::tools::SHADOWS] = shadows;
            });
            let step = |i: usize| pixels[200 * 600 + 60 * i + 30][0] * 255.0;
            std::array::from_fn::<f32, 10, _>(step)
        }
    };
    let shown = steps(0.0);
    let (before, new) = (shown(0.0, 0.0), shown(-100.0, 100.0));
    // White becomes a very light gray with visible texture, and the darkest tone stays dark.
    assert!((215.0..245.0).contains(&new[0]), "{new:?}");
    assert!(new[9] < 25.0, "{before:?} {new:?}");
    // What is between still changes.
    assert!(new[2] < before[2] - 20.0 && new[5] > before[5] + 20.0);
    assert!(new.is_sorted_by(|a, b| a > b), "{new:?}");

    // All dark tones get the same light, also the darkest ones.
    let new = shown(0.0, 100.0);
    let light = |v: f32| DEFAULT_CURVE.invert(crate::resize::to_linear(v / 255.0));
    for i in 6..10 {
        let change = (light(new[i]) / light(before[i])).log2();
        assert!((1.8..2.05).contains(&change), "{i}: {change}");
    }

    // What was brighter than white becomes visible.
    let shown = steps(1.0);
    let (before, new) = (shown(0.0, 0.0), shown(-100.0, 0.0));
    assert!(before[1] > 254.0 && new[1] < 245.0, "{before:?} {new:?}");
}

#[test]
#[ignore]
fn white_balance_reaches_from_lamps_to_daylight() {
    let renderer = renderer();
    let plain = |color: [f32; 3]| {
        let photo = Photo {
            pixels: vec![color; 600 * 400],
            ..test_photo(Orientation::Normal)
        };
        renderer.upload(&photo).unwrap()
    };
    // White paper below a light bulb, in linear sRGB for daylight.
    let lamp = [0.3691, 0.1653, 0.0466];
    for (color, sign) in [
        (lamp, -1.0),
        ([0.17, 0.18, 0.24], 1.0),
        ([0.2, 0.25, 0.2], 0.0),
    ] {
        let mut values = UNEDITED;
        crate::tools::balance(color).unwrap().apply(&mut values);
        assert!(values[5] * sign >= 0.0, "{color:?}");
        let [r, g, b] = develop(&renderer, &plain(color), &values.into())[0];
        let is_gray = (r - g).abs().max((b - g).abs()) < 0.012;
        assert!(is_gray, "{color:?} {r} {g} {b}");
    }
    // Gray stays as bright.
    let gray = plain([0.18; 3]);
    let light = |pixel: [f32; 3]| {
        let [r, g, b] = pixel.map(|v| DEFAULT_CURVE.invert(crate::resize::to_linear(v)));
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    for (setting, value) in [(5, 60.0), (5, -60.0), (6, 100.0), (6, -100.0)] {
        let pixel = with_settings(&renderer, &gray, |values| values[setting] = value)[0];
        assert!(
            (light(pixel) - 0.18).abs() < 0.004,
            "{setting} {value}: {pixel:?}"
        );
    }
}

#[test]
#[ignore]
fn vibrance_is_gentle_with_skin() {
    let renderer = renderer();
    let spread = |color: [f32; 3], vibrance: f64| {
        let photo = Photo {
            pixels: vec![color; 600 * 400],
            ..test_photo(Orientation::Normal)
        };
        let photo = renderer.upload(&photo).unwrap();
        let [r, g, b] = with_settings(&renderer, &photo, |values| {
            values[7] = vibrance;
        })[0];
        r.max(g).max(b) - r.min(g).min(b)
    };
    let change = |color, vibrance| spread(color, vibrance) - spread(color, 0.0);
    let (skin, sky) = ([0.45, 0.27, 0.19], [0.19, 0.27, 0.45]);
    let part = change(skin, 80.0) / change(sky, 80.0);
    assert!((0.4..0.65).contains(&part), "{part}");
}

#[test]
#[ignore]
fn smooth_areas_have_no_steps_on_the_screen() {
    // From one value to the next but one, over the whole width.
    let mut h = gpu_app(&grey_photo(|x, _| 0.1 + 0.0008 * x as f32 / 600.0));
    let image = h.render().unwrap();
    let area = canvas(&h).shrink(30.0);
    let columns = |x: f32| {
        let x = (area.left() + x * area.width()) as u32;
        let pixels = (x..x + 12).flat_map(|x| {
            let rows = area.center().y as u32 - 40..area.center().y as u32 + 40;
            rows.map(move |y| (x, y))
        });
        let values: Vec<f32> = pixels
            .map(|(x, y)| f32::from(image.get_pixel(x, y).0[0]))
            .collect();
        values.iter().sum::<f32>() / values.len() as f32
    };
    let averages: Vec<f32> = (2..8).map(|i| columns(i as f32 / 10.0)).collect();
    assert!(
        averages
            .windows(2)
            .all(|pair| pair[1] > pair[0] && pair[1] < pair[0] + 0.5),
        "{averages:?}"
    );
}

#[test]
#[ignore]
fn gray_areas_are_picked_for_the_white_balance() {
    // Yellowish light, with black on the left.
    let photo = Photo {
        pixels: (0..600 * 400)
            .map(|i| match i % 600 < 200 {
                true => [0.0; 3],
                false => [0.2, 0.19, 0.15],
            })
            .collect(),
        ..test_photo(Orientation::Normal)
    };
    let mut h = gpu_app(&photo);
    let area = canvas(&h);
    let is_gray = |h: &mut Harness<'_, App>| {
        // `canvas` looks for a slider there.
        h.state_mut().tools.tab = Tab::Light;
        h.run_steps(3);
        let [r, g, b] = pixel(h, 0.6, 0.5);
        r.abs_diff(g) <= 1 && b.abs_diff(g) <= 1
    };
    let balance = |app: &App| (app.values[5], app.values[6]);
    assert!(!is_gray(&mut h));

    // Neither the old white balance nor other light tools matter.
    h.state_mut().values[5] = 60.0;
    h.state_mut().values[6] = -30.0;
    h.state_mut().values[0] = 0.5;
    h.run();
    press(&mut h, Key::W);
    assert_eq!(h.state().picking, Some(Picking::Gray));
    assert!(h.state().tools.tab == Tab::Color);
    click(&mut h, area.lerp_inside(vec2(0.6, 0.5)));
    wait_until(&mut h, |app| balance(app) != (60.0, -30.0));
    assert!(h.state().picking.is_none());
    let found = balance(h.state());
    assert!(found.0 < 0.0 && found.1 > 0.0, "{found:?}");
    assert!(is_gray(&mut h), "{found:?}");
    assert!(h.state().values.color_edits.get().is_empty());

    // Nothing to see in black, so it goes on.
    press(&mut h, Key::W);
    click(&mut h, area.lerp_inside(vec2(0.2, 0.5)));
    wait_until(&mut h, |app| app.picking.is_some());
    assert_eq!(balance(h.state()), found);
    press(&mut h, Key::Escape);
    assert!(h.state().picking.is_none());

    // One step to undo.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(balance(h.state()), (60.0, -30.0));

    // In a layer, it corrects what the background has left over.
    h.state_mut().values[5] = 20.0;
    let id = add_layer(&mut h, EVERYWHERE);
    h.state_mut().selected = id;
    h.run_steps(3);
    press(&mut h, Key::W);
    click(&mut h, area.lerp_inside(vec2(0.6, 0.5)));
    wait_until(&mut h, |app| *app.selected_values() != UNEDITED);
    assert_eq!(balance(h.state()), (20.0, -30.0));
    assert!(is_gray(&mut h));
}

#[test]
#[ignore]
fn colors_are_picked_as_they_arrive_at_the_layer() {
    let renderer = renderer();
    let photo = renderer.upload(&grey_photo(|_, _| 0.1)).unwrap();
    let mut stack = layered(EVERYWHERE, UNEDITED);
    let id = stack.layers.get()[0].id;
    let picked = |stack: &Stack, layer: LayerId| {
        let corners = [vec2(0.4, 0.4), vec2(0.6, 0.4), vec2(0.4, 0.6)];
        let (readback, done) = renderer.pick(&Area {
            photo: &photo,
            corners: corners.map(uncropped),
            in_frame: Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)),
            stack,
            output: Output::Picked(layer),
        });
        while done.try_recv().is_err() {
            renderer.poll();
        }
        let bytes = readback.pixels();
        f32::from_ne_bytes(bytes[4..8].try_into().unwrap())
    };
    stack.background[0] = 1.0;
    stack.background.color_edits.add(ColorEdit {
        lightness: 100.0,
        ..ColorEdit::WHOLE
    });
    stack.layers.change(id, |layer| {
        layer.values[0] = 1.0;
        layer.values.color_edits.add(ColorEdit {
            lightness: 100.0,
            ..ColorEdit::WHOLE
        });
    });
    // Before the color edits of the background, and after them for the layer.
    let lighter = 1.5_f32.exp2();
    for (layer, expected) in [(BACKGROUND, 0.2), (id, 0.4 * lighter)] {
        let color = picked(&stack, layer);
        assert!((color / expected - 1.0).abs() < 0.01, "{color} {expected}");
    }
}

#[test]
#[ignore]
fn layers_screenshot() {
    let mut h = gpu_app(&colorful_photo());
    for name in ["Linear gradient", "Radial gradient"] {
        choose_layer(&mut h, name);
    }
    assert_eq!(h.state().layers.get().len(), 2);
    h.state_mut().change_selected(|values| values[0] = 1.5);
    let at = h.get_by_label("Right edge of the mask").rect().center();
    drag(&mut h, at, at + vec2(40.0, 0.0), Modifiers::NONE);
    let at = h.get_by_label("Turn the mask").rect().center();
    drag(&mut h, at, at + vec2(30.0, 10.0), Modifiers::NONE);
    h.run();
    h.render().unwrap().save("target/layers.png").unwrap();
    h.state_mut().tools.layers_open = false;
    h.state_mut().view.set_zoom(3.0);
    h.run();
    let file = "target/layers-collapsed.png";
    h.render().unwrap().save(file).unwrap();
    let edge = pos2(SIZE.x - WIDTH, 600.0);
    drag(&mut h, edge, edge + vec2(100.0, 0.0), Modifiers::NONE);
    h.state_mut().tools.layers_open = true;
    h.run();
    let file = "target/layers-narrow.png";
    h.render().unwrap().save(file).unwrap();
}

/// A mask with one stroke through these places.
fn painted(brush: Brush, places: &[[f64; 2]]) -> Strokes {
    let mut strokes = Strokes::default();
    brush.start(&mut strokes, places[0], brush.erase);
    for place in &places[1..] {
        strokes.extend(*place, vec2(600.0, 400.0));
    }
    strokes
}

const HARD: Brush = Brush {
    size: 40.0,
    softness: 0.0,
    strength: 100.0,
    erase: false,
    click: false,
};

fn strokes(h: &Harness<'_, App>, id: LayerId) -> Strokes {
    match &h.state().layers.find(id).unwrap().mask.shape {
        Shape::Brush(strokes) => strokes.clone(),
        other => panic!("{other:?}"),
    }
}

/// Selects a new layer with an empty mask that makes the photo brighter.
fn brush_layer(h: &mut Harness<'_, App>) -> LayerId {
    let id = add_layer(h, Shape::Brush(Strokes::default()));
    h.state_mut().selected = id;
    h.state_mut().painting.brush = HARD;
    h.state_mut().change_selected(|values| values[0] = 2.0);
    h.run();
    id
}

/// Paints between two places in the canvas.
fn paint(h: &mut Harness<'_, App>, from: [f32; 2], to: [f32; 2], modifiers: Modifiers) {
    let [from, to] = [from, to].map(|at| canvas(h).lerp_inside(Vec2::from(at)));
    drag(h, from, to, modifiers);
    h.run();
}

#[test]
#[ignore]
fn masks_are_painted_erased_and_undone() {
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let id = brush_layer(&mut h);
    let dark = pixel(&mut h, 0.5, 0.5)[0];
    let view = h.state().view;
    paint(&mut h, [0.3, 0.5], [0.7, 0.5], Modifiers::NONE);
    assert_eq!(h.state().view, view);
    assert_eq!(strokes(&h, id).iter().count(), 1);
    // Without the circle of the brush.
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    let bright = pixel(&mut h, 0.5, 0.5)[0];
    assert!(bright > dark + 60, "{bright} {dark}");
    assert!(pixel(&mut h, 0.5, 0.68)[0].abs_diff(dark) <= 1);

    // Erasing with the key, or for as long as Ctrl is held.
    press(&mut h, Key::E);
    assert!(h.state().painting.brush.erase);
    paint(&mut h, [0.3, 0.5], [0.3, 0.52], Modifiers::NONE);
    press(&mut h, Key::E);
    paint(&mut h, [0.7, 0.5], [0.7, 0.52], Modifiers::COMMAND);
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    assert_eq!(strokes(&h, id).iter().filter(|s| s.erase).count(), 2);
    for (x, expected) in [(0.3, dark), (0.5, bright), (0.7, dark)] {
        // Dithering can change it by one.
        assert!(pixel(&mut h, x, 0.5)[0].abs_diff(expected) <= 1, "{x}");
    }
    // A single click is also a stroke, and two of them do not zoom.
    let at = canvas(&h).lerp_inside(vec2(0.5, 0.68));
    click(&mut h, at);
    click(&mut h, at);
    h.run();
    assert_eq!(h.state().view, view);
    assert_eq!(strokes(&h, id).iter().count(), 5);

    // Each stroke is one step.
    for (count, x, expected) in [
        (4, 0.7, dark),
        (3, 0.7, dark),
        (2, 0.7, bright),
        (1, 0.3, bright),
        (0, 0.5, dark),
    ] {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.hover_at(pos2(5.0, 5.0));
        h.run();
        assert_eq!(strokes(&h, id).iter().count(), count);
        assert!(pixel(&mut h, x, 0.5)[0].abs_diff(expected) <= 1, "{count}");
    }
}

#[test]
#[ignore]
fn the_photo_can_be_moved_and_the_brush_resized_while_painting() {
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let id = brush_layer(&mut h);
    h.state_mut().view.set_zoom(1.5);
    h.run();
    let view = h.state().view;
    h.key_down(Key::Space);
    h.step();
    paint(&mut h, [0.5, 0.5], [0.4, 0.4], Modifiers::NONE);
    h.key_up(Key::Space);
    h.run();
    assert_ne!(h.state().view, view);
    assert!(strokes(&h, id).is_empty());
    let view = h.state().view;
    let [from, to] = [0.5, 0.6].map(|at| canvas(&h).lerp_inside(Vec2::splat(at)));
    h.hover_at(from);
    h.step();
    for (pos, pressed) in [(from, true), (to, false)] {
        h.hover_at(pos);
        h.step();
        h.event(Event::PointerButton {
            pos,
            button: PointerButton::Middle,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run();
    assert_ne!(h.state().view, view);
    assert!(strokes(&h, id).is_empty());

    let view = h.state().view;
    press(&mut h, Key::CloseBracket);
    assert_eq!(h.state().painting.brush.size, 44.0);
    press(&mut h, Key::OpenBracket);
    assert_eq!(h.state().painting.brush.size, 40.0);
    let at = canvas(&h).center();
    h.hover_at(at);
    h.step();
    let wheel = |h: &mut Harness<'_, App>, modifiers: Modifiers| {
        h.input_mut().modifiers = modifiers;
        h.event(Event::MouseWheel {
            unit: MouseWheelUnit::Line,
            delta: vec2(0.0, 2.0),
            modifiers,
        });
        h.run_steps(30);
        h.input_mut().modifiers = Modifiers::NONE;
    };
    wheel(&mut h, Modifiers::SHIFT);
    assert_eq!(h.state().painting.brush.size, 48.0);
    assert_eq!(h.state().view, view);
    wheel(&mut h, Modifiers::NONE);
    assert_eq!(h.state().painting.brush.size, 48.0);
    assert_ne!(h.state().view, view);

    // Another layer does not get any strokes, and the photo moves again.
    h.state_mut().selected = BACKGROUND;
    h.run();
    let view = h.state().view;
    paint(&mut h, [0.5, 0.5], [0.4, 0.4], Modifiers::NONE);
    assert_ne!(h.state().view, view);
    assert!(strokes(&h, id).is_empty());
}

#[test]
#[ignore]
fn the_cursor_is_a_hand_while_the_photo_is_moved() {
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let at = canvas(&h).center();
    let cursors = |h: &mut Harness<'_, App>| {
        h.hover_at(at);
        h.step();
        [true, false].map(|pressed| {
            button(h, at, pressed, Modifiers::NONE);
            h.output().platform_output.cursor_icon
        })
    };
    // There is nothing to move while all of it is visible.
    assert_eq!(cursors(&mut h), [CursorIcon::Default; 2]);
    h.state_mut().view.set_zoom(1.5);
    h.run();
    let moving = [CursorIcon::Grabbing, CursorIcon::Default];
    assert_eq!(cursors(&mut h), moving);

    // A brush paints, unless the space bar is held.
    brush_layer(&mut h);
    h.state_mut().view.set_zoom(1.5);
    h.run();
    assert_eq!(cursors(&mut h), [CursorIcon::None; 2]);
    h.key_down(Key::Space);
    h.step();
    assert_eq!(cursors(&mut h), [CursorIcon::Grabbing, CursorIcon::Grab]);
}

#[test]
#[ignore]
fn an_empty_brush_layer_shows_its_mask_until_it_is_used() {
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    choose_layer(&mut h, "Custom brush");
    let id = h.state().selected;
    h.state_mut().painting.brush = HARD;
    paint(&mut h, [0.3, 0.5], [0.7, 0.5], Modifiers::NONE);
    let [r, g, _] = pixel(&mut h, 0.4, 0.5);
    assert!(r > g + 50, "{r} {g}");
    h.state_mut().change_selected(|values| values[0] = 1.0);
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    let [r, g, _] = pixel(&mut h, 0.4, 0.5);
    assert!(r.abs_diff(g) <= 1, "{r} {g}");

    // The settings are only there for a brush.
    for name in ["Size", "Softness", "Strength"] {
        assert!(h.query_by_label(name).is_some(), "{name}");
    }
    h.get_by_label("Clear mask").click();
    h.run();
    assert!(strokes(&h, id).is_empty());
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(!strokes(&h, id).is_empty());
    h.get_by_label("Linear").click();
    h.run();
    assert!(h.query_by_label("Clear mask").is_none());
}

#[test]
#[ignore]
fn smart_masks_ask_before_downloading() {
    let folder = Folder::new("smart");
    let models = folder.0.join("models");
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    // Without a place for the networks, they cannot be chosen.
    choose_layer(&mut h, "Subject auto-detection");
    assert!(h.state().confirm_smart.is_none() && h.state().layers.is_empty());
    h.key_press(Key::Escape);
    h.run();
    let ctx = h.ctx.clone();
    h.state_mut().enable_smart_masks(&ctx, &models);
    h.get_by_label("+ Add layer").click();
    h.run_steps(5);
    h.render().unwrap().save("target/smart-menu.png").unwrap();
    h.key_press(Key::Escape);
    h.run();
    let title = "Download the network for masks?";
    for (name, file) in [
        ("Subject auto-detection", "subject"),
        ("Sky auto-detection", "sky"),
        ("Skin auto-detection", "skin"),
        ("Eyes auto-detection", "eyes"),
        ("Assisted object selection", "object"),
    ] {
        choose_layer(&mut h, name);
        h.get_by_label(title);
        let file = format!("target/smart-dialog-{file}.png");
        h.render().unwrap().save(file).unwrap();
        h.get_by_label("Cancel").click();
        h.run();
        assert!(h.query_by_label(title).is_none());
        assert!(h.state().layers.is_empty() && h.state().wanted_smart.is_none());
    }
    // Clicking objects needs the same network.
    choose_layer(&mut h, "Custom brush");
    h.get_by_label("Select").click();
    h.run();
    h.get_by_label(title);
    h.key_press(Key::Escape);
    h.run();
    assert!(!h.state().painting.brush.click);
    assert!(!models.exists());
}

#[test]
#[ignore]
fn found_masks_are_layers_that_can_be_corrected() {
    use crate::{
        brush::{Found, Stroke},
        smart::Smart,
    };
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let left: Vec<u8> = (0..60 * 40)
        .map(|i| if i % 60 < 30 { 255 } else { 0 })
        .collect();
    let found = std::sync::Arc::new(Found::new(&left, [60, 40]).unwrap());
    let strokes: Strokes = [Stroke::from_found(found, false)].into_iter().collect();
    h.state_mut()
        .add_smart_layer(Smart::Subject, strokes.clone());
    h.state_mut().painting.brush = HARD;
    h.state_mut().change_selected(|values| values[0] = 2.0);
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    let level = |h: &mut Harness<'_, App>, x: f32| pixel(h, x, 0.5)[0];
    let (bright, dark) = (level(&mut h, 0.3), level(&mut h, 0.7));
    assert!(bright > dark + 60, "{bright} {dark}");
    paint(&mut h, [0.3, 0.5], [0.3, 0.5], Modifiers::COMMAND);
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    assert_eq!(level(&mut h, 0.3), dark);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(level(&mut h, 0.3), bright);

    h.state_mut()
        .add_smart_layer(Smart::Surroundings, strokes.clone());
    h.state_mut().add_smart_layer(Smart::Subject, strokes);
    let layers = h.state().layers.clone();
    let names: Vec<_> = layers
        .get()
        .iter()
        .map(|l| (&*l.name, l.mask.inverted))
        .collect();
    let expected = [
        ("Subject", false),
        ("Surroundings", true),
        ("Subject 2", false),
    ];
    assert_eq!(names, expected);

    // While selecting objects, nothing is painted, and the photo only moves with Space.
    let id = h.state().selected;
    h.state_mut().painting.brush.click = true;
    h.run_steps(60);
    let view = h.state().view;
    // The app takes the click on the next frame, so this looks at it before.
    let select = |h: &mut Harness<'_, App>, places: [[f32; 2]; 2], modifiers| {
        let [from, to] = places.map(|at| canvas(h).lerp_inside(Vec2::from(at)));
        h.hover_at(from);
        h.step();
        button(h, from, true, modifiers);
        h.step();
        for part in [0.3, 1.0] {
            h.hover_at(from.lerp(to, part));
            h.step();
        }
        h.render()
            .unwrap()
            .save("target/smart-rectangle.png")
            .unwrap();
        button(h, to, false, modifiers);
        let mut click = None;
        for _ in 0..3 {
            click = click.or(h.state().painting.click);
            h.step();
        }
        h.run_steps(60);
        click
    };
    let near = |a: [f64; 2], b: [f64; 2]| (0..2).all(|i| (a[i] - b[i]).abs() < 0.06);
    let click = select(&mut h, [[0.5, 0.5]; 2], Modifiers::COMMAND).unwrap();
    assert!(click.layer == id && click.erase, "{click:?}");
    assert!(click.corners[0] == click.corners[1] && near(click.corners[0], [0.5, 0.5]));
    // From the lower right to the upper left.
    let click = select(&mut h, [[0.7, 0.6], [0.3, 0.4]], Modifiers::NONE).unwrap();
    let [min, max] = click.corners;
    assert!(!click.erase && min[0] < max[0] && min[1] < max[1]);
    assert!(near(
        [(min[0] + max[0]) / 2.0, (min[1] + max[1]) / 2.0],
        [0.5, 0.5]
    ));
    assert!(near([max[0] - min[0], 0.0], [0.42, 0.0]), "{click:?}");
    assert_eq!(strokes_count(&h, id), 1);
    assert_eq!(h.state().view, view);
    press(&mut h, Key::E);
    assert!(!h.state().painting.brush.click);
}

fn strokes_count(h: &Harness<'_, App>, id: LayerId) -> usize {
    strokes(h, id).iter().count()
}

/// The whole way, with the real networks, which must be in the folder. `SELECT=x,y,x,y` are
/// two corners around an object in the photo, from 0 to 1. Writes target/smart-*.png.
/// `RAW_FILE=photo.arw NETWORKS=~/.local/share/raw-power/models cargo test
/// smart_masks_of_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn smart_masks_of_a_real_photo() {
    let (Some(raw), Some(networks)) = (std::env::var_os("RAW_FILE"), std::env::var_os("NETWORKS"))
    else {
        println!("RAW_FILE or NETWORKS not set, skipped");
        return;
    };
    let folder = Folder::new("smart-real");
    let photo = folder.0.join("a.ARW");
    fs::copy(raw, &photo).unwrap();
    let mut h = gpu_harness(None);
    let ctx = h.ctx.clone();
    h.state_mut()
        .enable_smart_masks(&ctx, &PathBuf::from(networks));
    h.state_mut().open(&ctx, photo.clone());
    wait_until(&mut h, |app| {
        app.loader.as_ref().unwrap().is_complete(&photo)
    });
    h.run_steps(5);
    let wait = |h: &mut Harness<'_, App>, what: &str, count: usize, strokes: usize| {
        let start = Instant::now();
        let mut was_busy = false;
        loop {
            let app = h.state();
            assert_eq!(app.warning, None);
            let status = app.mask_finder.as_ref().unwrap().status();
            if let crate::smart::Status::Working { slow, .. } = status {
                assert!(!slow, "the graphics card failed");
                if !std::mem::replace(&mut was_busy, true) {
                    h.render().unwrap().save("target/smart-busy.png").unwrap();
                }
            }
            let layers = h.state().layers.clone();
            let found = layers
                .find(h.state().selected)
                .map(|layer| match &layer.mask.shape {
                    Shape::Brush(strokes) => strokes.iter().count(),
                    _ => 0,
                });
            if layers.get().len() == count && found == Some(strokes) {
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(50), "timeout");
            std::thread::sleep(Duration::from_millis(5));
            h.step();
        }
        println!("{what}: {:.2?}", start.elapsed());
        h.run_steps(5);
    };
    let place = std::env::var("SELECT").unwrap_or("0.5,0.5,0.5,0.5".to_owned());
    let place: Vec<f32> = place.split(',').map(|v| v.parse().unwrap()).collect();
    let places = [[place[0], place[1]], [place[2], place[3]]].map(Vec2::from);
    let middle = (places[0] + places[1]) / 2.0;
    choose_layer(&mut h, "Subject auto-detection");
    wait(&mut h, "Subject", 1, 1);
    h.hover_at(pos2(5.0, 5.0));
    h.run_steps(5);
    h.render()
        .unwrap()
        .save("target/smart-subject.png")
        .unwrap();
    h.state_mut().change_selected(|values| values[0] = 2.0);
    h.state_mut().view.set_zoom(0.35);
    h.state_mut().view.move_to(middle);
    h.run_steps(5);
    h.render()
        .unwrap()
        .save("target/smart-subject-detail.png")
        .unwrap();
    h.state_mut().view.fit();
    choose_layer(&mut h, "Surroundings auto-detection");
    wait(&mut h, "Surroundings", 2, 1);
    choose_layer(&mut h, "Assisted object selection");
    wait(&mut h, "Object", 3, 0);
    for (i, modifiers) in [Modifiers::NONE, Modifiers::COMMAND]
        .into_iter()
        .enumerate()
    {
        h.run_steps(60);
        let size = h.state().photo_size().unwrap();
        let area = canvas(&h).shrink(16.0);
        let scale = (area.size() / size).min_elem();
        let photo = Rect::from_center_size(area.center(), size * scale);
        let [from, to] = places.map(|place| photo.lerp_inside(place));
        h.hover_at(from);
        h.step();
        button(&mut h, from, true, modifiers);
        h.step();
        h.hover_at(to);
        h.step();
        button(&mut h, to, false, modifiers);
        h.step();
        wait(&mut h, "Object", 3, i + 1);
        h.hover_at(pos2(5.0, 5.0));
        h.run_steps(5);
        let file = format!("target/smart-object-{i}.png");
        h.render().unwrap().save(file).unwrap();
    }
    h.state_mut().save();
    let app = h.state_mut();
    app.saver = crate::sidecar::Saver::new(&ctx);
    let bytes = fs::metadata(crate::sidecar::sidecar(&photo)).unwrap().len();
    println!("sidecar: {} KB", bytes / 1000);
    assert_eq!(crate::sidecar::load(&photo).unwrap().layers.get().len(), 3);
}

/// The same for skin. Writes target/skin-*.png. If there are several people, `SELECT=x,y,x,y` is a
/// rectangle around one of them, from 0 to 1. Without it, the largest face is clicked.
/// `RAW_FILE=photo.arw NETWORKS=~/.local/share/raw-power/models cargo test
/// the_skin_of_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn the_skin_of_a_real_photo() {
    let (Some(raw), Some(networks)) = (std::env::var_os("RAW_FILE"), std::env::var_os("NETWORKS"))
    else {
        println!("RAW_FILE or NETWORKS not set, skipped");
        return;
    };
    let raw = PathBuf::from(raw);
    let folder = Folder::new("skin-real");
    let photo = folder.0.join(raw.file_name().unwrap());
    fs::copy(&raw, &photo).unwrap();
    let name = raw.file_stem().unwrap().to_string_lossy().into_owned();
    let save = |h: &mut Harness<'_, App>, what: &str| {
        h.run_steps(5);
        let file = format!("target/skin-{name}-{what}.png");
        h.render().unwrap().save(file).unwrap();
    };
    let mut h = gpu_harness(None);
    let ctx = h.ctx.clone();
    h.state_mut()
        .enable_smart_masks(&ctx, &PathBuf::from(networks));
    h.state_mut().open(&ctx, photo.clone());
    wait_until(&mut h, |app| {
        app.loader.as_ref().unwrap().is_complete(&photo)
    });
    h.run_steps(60);
    let start = Instant::now();
    choose_layer(&mut h, "Skin auto-detection");
    let wait = |h: &mut Harness<'_, App>, is_done: &dyn Fn(&App) -> bool| {
        while !is_done(h.state()) {
            assert_eq!(h.state().warning, None);
            assert!(start.elapsed() < Duration::from_secs(50), "timeout");
            std::thread::sleep(Duration::from_millis(5));
            h.step();
        }
    };
    wait(&mut h, &|app| {
        app.chooser.is_some() || !app.layers.is_empty()
    });
    println!("Faces: {:.2?}", start.elapsed());
    if let Some(chooser) = &h.state().chooser {
        println!("{:?}", chooser.faces);
        let size = h.state().photo_size().unwrap();
        let area = canvas(&h).shrink(16.0);
        let scale = (area.size() / size).min_elem();
        let shown = Rect::from_center_size(area.center(), size * scale);
        let places = match std::env::var("SELECT") {
            Ok(places) => {
                let v: Vec<f32> = places.split(',').map(|v| v.parse().unwrap()).collect();
                [vec2(v[0], v[1]), vec2(v[2], v[3])]
            }
            Err(_) => {
                let [x, y] = chooser.faces[0].middle();
                [vec2(x / size.x, y / size.y); 2]
            }
        };
        let [from, to] = places.map(|place| shown.lerp_inside(place));
        h.hover_at(from);
        save(&mut h, "faces");
        button(&mut h, from, true, Modifiers::NONE);
        h.step();
        h.hover_at(to);
        h.step();
        button(&mut h, to, false, Modifiers::NONE);
        h.step();
        wait(&mut h, &|app| !app.layers.is_empty());
    }
    println!("Skin: {:.2?}", start.elapsed());
    h.hover_at(pos2(5.0, 5.0));
    save(&mut h, "mask");
    let id = h.state().selected;
    let (corners, _) = strokes(&h, id).cells_of_part([1, 1]).unwrap();
    let place = [0, 1].map(|i| (corners[0][i] + corners[1][i]) / 2.0);
    let detail = |h: &mut Harness<'_, App>, what: &str| {
        h.state_mut().view.set_zoom(0.35);
        h.state_mut()
            .view
            .move_to(vec2(place[0] as f32, place[1] as f32));
        save(h, what);
        h.state_mut().view.fit();
    };
    detail(&mut h, "mask-detail");
    h.state_mut().tools.open_for(Picking::Color);
    h.run_steps(5);
    h.get_by_label("Pick skin").click();
    let edits = |app: &App| app.selected_values().color_edits.get().to_vec();
    wait_until(&mut h, |app| edits(app).len() == 1);
    println!("{:?}", edits(h.state())[0]);
    detail(&mut h, "before");
    h.state_mut().change_selected(|values| {
        let edit = &mut values.color_edits.get_mut()[0];
        (edit.even_hue, edit.even_saturation) = (80.0, 80.0);
    });
    detail(&mut h, "even");

    let crate::layers::Shape::Brush(all) = &h.state().layers.get()[0].mask.shape else {
        panic!("no strokes");
    };
    let place = all.face().unwrap()[0];
    println!("{:?}", all.face());
    println!("Face size: {}", h.state().selected_values()[SMOOTH_SIZE]);
    for (what, zoom) in [("", 0.35), ("-near", 1.0)] {
        for (name, setting, value) in [
            ("original", SMOOTHNESS, 0.0),
            ("smooth-60", SMOOTHNESS, 60.0),
            ("smooth-100", SMOOTHNESS, 100.0),
            ("texture", TEXTURE, -100.0),
            ("wrinkles-50", WRINKLES, 50.0),
            ("wrinkles-100", WRINKLES, 100.0),
            ("redness-50", REDNESS, 50.0),
            ("redness-100", REDNESS, 100.0),
        ] {
            h.state_mut().change_selected(|values| {
                values.color_edits = UNEDITED.color_edits;
                for i in [SMOOTHNESS, TEXTURE, WRINKLES, REDNESS] {
                    values[i] = 0.0;
                }
                values[setting] = value;
            });
            h.state_mut().view.set_zoom(zoom);
            h.state_mut().view.move_to(vec2(place[0], place[1]));
            save(&mut h, &format!("{name}{what}"));
        }
    }
}

/// The same for the eyes of the largest face. Writes target/eyes-*.png.
/// `RAW_FILE=photo.arw NETWORKS=~/.local/share/raw-power/models cargo test
/// the_eyes_of_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn the_eyes_of_a_real_photo() {
    let (Some(raw), Some(networks)) = (std::env::var_os("RAW_FILE"), std::env::var_os("NETWORKS"))
    else {
        println!("RAW_FILE or NETWORKS not set, skipped");
        return;
    };
    let raw = PathBuf::from(raw);
    let folder = Folder::new("eyes-real");
    let photo = folder.0.join(raw.file_name().unwrap());
    fs::copy(&raw, &photo).unwrap();
    let name = raw.file_stem().unwrap().to_string_lossy().into_owned();
    let save = |h: &mut Harness<'_, App>, what: &str| {
        h.run_steps(5);
        let file = format!("target/eyes-{name}-{what}.png");
        h.render().unwrap().save(file).unwrap();
    };
    let mut h = gpu_harness(None);
    let ctx = h.ctx.clone();
    h.state_mut()
        .enable_smart_masks(&ctx, &PathBuf::from(networks));
    h.state_mut().open(&ctx, photo.clone());
    wait_until(&mut h, |app| {
        app.loader.as_ref().unwrap().is_complete(&photo)
    });
    h.run_steps(60);
    let start = Instant::now();
    choose_layer(&mut h, "Eyes auto-detection");
    while h.state().layers.is_empty() {
        assert_eq!(h.state().warning, None);
        assert!(start.elapsed() < Duration::from_secs(50), "timeout");
        if h.state().chooser.is_some() {
            h.state_mut().chooser = None;
            h.state_mut().wanted_skin = Some(crate::people::Who::Person(0));
        }
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    println!("{:.2?}", start.elapsed());
    let layers = h.state().layers.get().to_vec();
    let mut middle = [0.5; 2];
    for layer in &layers {
        let used = (SETTINGS.iter().zip(layer.values.settings)).filter(|(_, v)| *v != 0.0);
        let used: Vec<_> = used.map(|(s, v)| (s.name, v)).collect();
        println!("{}: {used:?}", layer.name);
        let crate::layers::Shape::Brush(strokes) = &layer.mask.shape else {
            panic!("{:?}", layer.mask);
        };
        let found = strokes.iter().next().unwrap().found.as_ref().unwrap();
        let [from, to] = found.corners();
        middle = [0, 1].map(|i| (from[i] + to[i]) / 2.0);
    }
    h.state_mut().view.set_zoom(1.0);
    (h.state_mut().view).move_to(vec2(middle[0] as f32, middle[1] as f32));
    h.hover_at(pos2(5.0, 5.0));
    save(&mut h, "after");
    for (i, layer) in layers.iter().enumerate() {
        h.state_mut().selected = layer.id;
        h.state_mut().show_mask = true;
        save(&mut h, &format!("mask-{i}"));
    }
    h.state_mut().show_mask = false;
    for layer in &layers {
        let strong = |layer: &mut crate::layers::Layer| layer.opacity = 100.0;
        h.state_mut().layers.change(layer.id, strong);
    }
    save(&mut h, "strong");
    if let Some(circles) = layers.iter().find(|layer| layer.has_dark_circles()) {
        h.state_mut().selected = circles.id;
        // One of the eyes.
        let crate::layers::Shape::Brush(strokes) = &circles.mask.shape else {
            panic!("{:?}", circles.mask);
        };
        let found = strokes.iter().next().unwrap().found.as_ref().unwrap();
        let [from, to] = found.corners();
        let place = [(0, 0.8), (1, 0.5)].map(|(i, part)| from[i] + part * (to[i] - from[i]));
        (h.state_mut().view).move_to(vec2(place[0] as f32, place[1] as f32));
        h.state_mut().tools.search = "skin smoothing".to_owned();
        for (what, light, wrinkles) in [
            ("circles-0", 0.0, 0.0),
            ("circles-50", 50.0, 0.0),
            ("circles-100", 100.0, 0.0),
            ("circles-wrinkles-100", 0.0, 100.0),
            ("circles-both-50", 50.0, 50.0),
            ("circles-both-100", 100.0, 100.0),
        ] {
            h.state_mut().change_selected(|values| {
                (values[DARK_CIRCLES], values[WRINKLES]) = (light, wrinkles);
            });
            h.run_steps(30);
            save(&mut h, what);
        }
    }
    h.state_mut().compare = true;
    save(&mut h, "before");
}

#[test]
#[ignore]
fn people_are_chosen_in_the_photo() {
    use crate::people::{Chooser, Face, Who};
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let size = h.state().photo_size().unwrap();
    let face = |x: f32, half: f32| {
        let middle = vec2(x, 0.4) * size;
        let half = half * size.y;
        Face::new(
            [middle.x - half, middle.y - half],
            [middle.x + half, middle.y + half],
        )
    };
    let choose = |h: &mut Harness<'_, App>| {
        h.state_mut().wanted_skin = None;
        h.state_mut().chooser = Some(Chooser::new(vec![face(0.3, 0.1), face(0.7, 0.1)]));
        h.run_steps(60);
    };
    // Keeps it, as there is no network here that would take it.
    let wanted = |h: &Harness<'_, App>| h.state().wanted_skin;
    let at = |h: &Harness<'_, App>, x: f32, y: f32| canvas(h).lerp_inside(vec2(x, y));
    choose(&mut h);
    let place = at(&h, 0.7, 0.4);
    h.hover_at(place);
    h.run_steps(3);
    h.render().unwrap().save("target/skin-chooser.png").unwrap();
    let view = h.state().view;
    click(&mut h, place);
    assert_eq!(wanted(&h), Some(Who::Person(1)));
    assert!(h.state().chooser.is_none());
    // Next to them, nobody is chosen.
    choose(&mut h);
    let place = at(&h, 0.5, 0.8);
    click(&mut h, place);
    assert!(wanted(&h).is_none() && h.state().chooser.is_some());
    // A rectangle around the left one, which moves nothing.
    let (from, to) = (at(&h, 0.15, 0.2), at(&h, 0.45, 0.9));
    drag(&mut h, from, to, Modifiers::NONE);
    let Some(Who::Inside([min, max])) = wanted(&h) else {
        panic!("{:?}", wanted(&h));
    };
    assert!(min[0] < 0.25 && min[1] < 0.3 && max[0] > 0.35 && max[0] < 0.5 && max[1] > 0.8);
    assert_eq!(h.state().view, view);
    choose(&mut h);
    h.get_by_label("Everyone").click();
    h.run();
    assert_eq!(wanted(&h), Some(Who::Everyone));
    for leave in [Key::Escape, Key::P, Key::R] {
        choose(&mut h);
        press(&mut h, leave);
        assert!(
            h.state().chooser.is_none() && wanted(&h).is_none(),
            "{leave:?}"
        );
        press(&mut h, Key::Escape);
    }
}

#[test]
#[ignore]
fn eyes_are_layers_with_a_strength() {
    use crate::{brush::Found, layers::MAX_LAYERS, smart::EyeLayer};
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let layer = |name: &'static str, columns: std::ops::Range<usize>| {
        let mask: Vec<u8> = (0..60 * 40)
            .map(|i| if columns.contains(&(i % 60)) { 255 } else { 0 })
            .collect();
        let mut values = UNEDITED;
        values[crate::tools::EXPOSURE] = 2.0;
        EyeLayer {
            name,
            found: std::sync::Arc::new(Found::new(&mask, [60, 40]).unwrap()),
            part: None,
            values,
            opacity: crate::smart::EYES_OPACITY,
        }
    };
    let layers = || vec![layer("Dark circles", 0..20), layer("Irises", 40..60)];
    let names = |h: &Harness<'_, App>| {
        let layers = h.state().layers.get();
        layers.iter().map(|l| l.name.clone()).collect::<Vec<_>>()
    };
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    let levels = |h: &mut Harness<'_, App>| [0.2, 0.5, 0.85].map(|x| pixel(h, x, 0.5)[0]);
    let before = levels(&mut h);
    h.state_mut().add_eyes(layers());
    h.run();
    assert_eq!(names(&h), ["Dark circles", "Irises"]);
    assert_eq!(h.state().selected, h.state().layers.get()[1].id);
    let usual = levels(&mut h);
    assert!(usual[0] > before[0] + 10 && usual[2] > before[2] + 10);
    assert_eq!(usual[1], before[1]);
    // Both ways are possible.
    let id = h.state().selected;
    (h.state_mut().layers).change(id, |layer| layer.opacity = 100.0);
    h.run();
    let strong = levels(&mut h);
    assert!(strong[2] > usual[2] + 10 && strong[0] == usual[0]);
    // One step for each of these.
    for count in [2, 0] {
        h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
        h.run();
        assert_eq!(h.state().layers.get().len(), count);
    }
    // The button for dark circles selects their layer, and not the last one.
    h.state_mut().wants_dark_circles = true;
    let mut found = layers();
    found[0].part = Some(crate::brush::Part::BelowEyes);
    h.state_mut().add_eyes(found);
    assert_eq!(h.state().selected, h.state().layers.get()[0].id);
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert!(h.state().layers.is_empty());
    // For several people, until there is no space.
    for _ in 0..=MAX_LAYERS / 2 {
        assert_eq!(h.state().warning, None);
        h.state_mut().add_eyes(layers());
    }
    assert_eq!(h.state().layers.get().len(), MAX_LAYERS);
    assert_eq!(names(&h)[2..4], ["Dark circles 2", "Irises 2"]);
    assert!(h.state().warning.is_some());
}

#[test]
#[ignore]
fn parts_of_skin_can_be_turned_off() {
    use crate::{
        brush::{Found, Part, Stroke},
        smart::Smart,
    };
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let part = |part: Part, columns: std::ops::Range<usize>, hidden: bool| {
        let mask: Vec<u8> = (0..60 * 40)
            .map(|i| if columns.contains(&(i % 60)) { 255 } else { 0 })
            .collect();
        let found = std::sync::Arc::new(Found::new(&mask, [60, 40]).unwrap());
        Stroke::from_part(found, false, Some(part), hidden)
    };
    let parts = [
        part(Part::Face, 0..20, false),
        part(Part::Body, 20..40, true),
    ];
    h.state_mut()
        .add_smart_layer(Smart::Skin, parts.into_iter().collect());
    let id = h.state().selected;
    assert_eq!(h.state().layers.get()[0].name, "Skin");
    h.run();
    h.get_by_label("Layers").click();
    h.run();
    h.state_mut().change_selected(|values| values[0] = 2.0);
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    let bright = |h: &mut Harness<'_, App>| [0.2, 0.5, 0.85].map(|x| pixel(h, x, 0.5)[0] > 100);
    assert_eq!(bright(&mut h), [true, false, false]);
    h.get_by_label("Body").click();
    h.run();
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    assert_eq!(bright(&mut h), [true, true, false]);
    h.get_by_label("Face").click();
    h.run();
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    assert_eq!(bright(&mut h), [false, true, false]);
    assert_eq!(strokes(&h, id).shows(Part::Face), Some(false));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!(strokes(&h, id).shows(Part::Face), Some(true));

    // The color of the skin starts a color edit, without a click in the photo.
    h.state_mut().tools.open_for(Picking::Color);
    h.run_steps(5);
    h.get_by_label("Pick skin").click();
    let edits = |app: &App| app.selected_values().color_edits.get().to_vec();
    wait_until(&mut h, |app| edits(app).len() == 1);
    let edit = edits(h.state())[0];
    // 2 stops brighter than 0.05.
    assert!(
        (edit.light - 0.2_f64.log2() + 0.18_f64.log2()).abs() < 0.2,
        "{edit:?}"
    );
    assert!(h.state().values.color_edits.get().is_empty());
    h.state_mut().selected = BACKGROUND;
    h.run_steps(5);
    assert!(h.query_by_label("Pick skin").is_none());
}

/// The same for the sky. Writes target/smart-sky.png, and smart-sky-detail.png around `AT=x,y`.
/// `RAW_FILE=photo.arw NETWORKS=~/.local/share/raw-power/models cargo test
/// the_sky_of_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn the_sky_of_a_real_photo() {
    let (Some(raw), Some(networks)) = (std::env::var_os("RAW_FILE"), std::env::var_os("NETWORKS"))
    else {
        println!("RAW_FILE or NETWORKS not set, skipped");
        return;
    };
    let photo = PathBuf::from(raw);
    let mut h = gpu_harness(None);
    let ctx = h.ctx.clone();
    h.state_mut()
        .enable_smart_masks(&ctx, &PathBuf::from(networks));
    h.state_mut().open(&ctx, photo.clone());
    wait_until(&mut h, |app| {
        app.loader.as_ref().unwrap().is_complete(&photo)
    });
    h.run_steps(5);
    let before = h.state().layers.get().len();
    choose_layer(&mut h, "Sky auto-detection");
    let start = Instant::now();
    while h.state().layers.get().len() == before {
        let app = h.state();
        assert_eq!(app.warning, None);
        let status = app.mask_finder.as_ref().unwrap().status();
        if let crate::smart::Status::Working { slow, .. } = status {
            assert!(!slow, "the graphics card failed");
        }
        assert!(start.elapsed() < Duration::from_secs(50), "timeout");
        std::thread::sleep(Duration::from_millis(5));
        h.step();
    }
    println!("Sky: {:.2?}", start.elapsed());
    h.hover_at(pos2(5.0, 5.0));
    h.run_steps(5);
    h.render().unwrap().save("target/smart-sky.png").unwrap();
    let at = std::env::var("AT").unwrap_or("0.5,0.3".to_owned());
    let at: Vec<f32> = at.split(',').map(|v| v.parse().unwrap()).collect();
    h.state_mut().view.set_zoom(0.35);
    h.state_mut().view.move_to(Vec2::new(at[0], at[1]));
    h.run_steps(5);
    h.render()
        .unwrap()
        .save("target/smart-sky-detail.png")
        .unwrap();
    assert_eq!(h.state().layers.get()[before].name, "Sky");
}

#[test]
#[ignore]
fn painted_masks_stay_in_place_in_a_rotated_crop() {
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let id = brush_layer(&mut h);
    let crop = Crop {
        rect: Rect::from_min_max(pos2(0.3, 0.2), pos2(0.8, 0.7)),
        angle: 15.0,
        ..Crop::WHOLE
    };
    h.state_mut().crop = Some(crop);
    h.state_mut().painting.brush.size = 20.0;
    h.run();
    let (at, beside) = ([0.6, 0.4], [0.75, 0.4]);
    let dark = pixel(&mut h, at[0], at[1])[0];
    paint(&mut h, at, at, Modifiers::NONE);
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    // It is where the pointer was.
    assert!(pixel(&mut h, at[0], at[1])[0] > dark + 60);
    // Dithering can change it by one.
    assert!(pixel(&mut h, beside[0], beside[1])[0].abs_diff(dark) <= 1);
    assert_eq!(strokes(&h, id).iter().count(), 1);
}

#[test]
#[ignore]
fn several_painted_masks_do_not_get_mixed_up() {
    let renderer = renderer();
    let photo = renderer.upload(&grey_photo(|_, _| 0.05)).unwrap();
    let mut values = UNEDITED;
    values[0] = 2.0;
    let level = |values: Values| develop(&renderer, &photo, &values.into())[0][0];
    let (dark, bright) = (level(UNEDITED), level(values));
    let mut stack = Stack::from(UNEDITED);
    let places = [[0.2, 0.3], [0.5, 0.6], [0.8, 0.3]];
    let mut ids = Vec::new();
    let check = |stack: &Stack, covered: &[bool]| {
        // Also with a new texture, as for the export.
        let fresh = renderer.upload(&grey_photo(|_, _| 0.05)).unwrap();
        for photo in [&photo, &fresh] {
            let pixels = develop(&renderer, photo, stack);
            for (place, covered) in places.iter().zip(covered) {
                let at = (place[1] * 400.0) as usize * 600 + (place[0] * 600.0) as usize;
                let expected = if *covered { bright } else { dark };
                assert!((pixels[at][0] - expected).abs() < 0.003, "{place:?}");
            }
        }
    };
    for (i, place) in places.iter().enumerate() {
        let shape = Shape::Brush(painted(HARD, &[*place]));
        let id = stack.layers.add(shape).unwrap();
        stack.layers.change(id, |layer| layer.values = values);
        ids.push(id);
        check(&stack, &[0, 1, 2].map(|place| place <= i));
    }
    stack.layers.shift(ids[0], true);
    check(&stack, &[true; 3]);
    let all = stack.clone();
    stack.layers.remove(ids[1]);
    check(&stack, &[true, false, true]);
    // Hidden, painted, and shown again.
    stack.layers.change(ids[0], |layer| layer.visible = false);
    check(&stack, &[false, false, true]);
    stack.layers.change(ids[0], |layer| {
        layer.visible = true;
        layer.mask.shape = Shape::Brush(painted(HARD, &[places[1]]));
    });
    check(&stack, &[false, true, true]);
    check(&all, &[true; 3]);
    let mut inverted = all;
    for id in &ids[1..] {
        inverted.layers.remove(*id);
    }
    (inverted.layers).change(ids[0], |layer| layer.mask.inverted = true);
    check(&inverted, &[false, true, true]);
}

/// A mask of these colors, which are linear sRGB.
fn color_mask(colors: &[[f32; 3]], strokes: Strokes) -> Shape {
    Shape::Color {
        colors: colors.iter().copied().map(ColorEdit::around).collect(),
        strokes,
    }
}

const RED: [f32; 3] = [0.5, 0.0, 0.0];
const BLUE: [f32; 3] = [0.0, 0.0, 0.5];

/// How much of a layer is in the middle of each quarter of `test_photo`: red, green, blue, gray.
fn coverage(renderer: &Renderer, photo: &GpuPhoto, stack: &Stack) -> [bool; 4] {
    let mut without = stack.clone();
    let id = stack.layers.get()[0].id;
    without.layers.change(id, |layer| layer.visible = false);
    let (with, without) = (
        develop(renderer, photo, stack),
        develop(renderer, photo, &without),
    );
    [[150, 100], [450, 100], [150, 300], [450, 300]].map(|[x, y]| {
        let at = y * 600 + x;
        farthest(&with[at..=at], &without[at..=at]) > 0.01
    })
}

#[test]
#[ignore]
fn color_masks_contain_only_their_colors() {
    let renderer = renderer();
    let photo = renderer.upload(&test_photo(Orientation::Normal)).unwrap();
    let mut brighter = UNEDITED;
    brighter[0] = 1.0;
    let covers = |stack: &Stack| coverage(&renderer, &photo, stack);
    let with = |colors: &[[f32; 3]]| layered(color_mask(colors, Strokes::default()), brighter);
    assert_eq!(covers(&with(&[])), [false; 4]);
    let red = with(&[RED]);
    assert_eq!(covers(&red), [true, false, false, false]);
    assert_eq!(covers(&with(&[RED, BLUE])), [true, false, true, false]);
    assert_eq!(covers(&with(&[[0.18; 3]])), [false, false, false, true]);

    // The edits of the background and of other layers do not move it.
    let mut edited = red.clone();
    edited.background[BLACK_WHITE] = 1.0;
    edited.background[5] = 80.0;
    edited.background[CLARITY] = 50.0;
    assert_eq!(covers(&edited), [true, false, false, false]);

    let id = red.layers.get()[0].id;
    let mut inverted = red.clone();
    inverted
        .layers
        .change(id, |layer| layer.mask.inverted = true);
    assert_eq!(covers(&inverted), [false, true, true, true]);

    // All layers have their own colors.
    let mut two = red;
    let id = two.layers.add(color_mask(&[BLUE], Strokes::default()));
    (two.layers).change(id.unwrap(), |layer| layer.values[BLACK_WHITE] = 1.0);
    let pixels = develop(&renderer, &photo, &two);
    let [red, green, blue] = [[150, 100], [450, 100], [150, 300]].map(|[x, y]| pixels[y * 600 + x]);
    assert!(red[0] > red[1] + 0.2 && green[1] > green[0] + 0.2);
    assert!((blue[2] - blue[0]).abs() < 0.01, "{blue:?}");
}

#[test]
#[ignore]
fn color_masks_can_be_corrected_with_the_brush() {
    let renderer = renderer();
    let photo = renderer.upload(&test_photo(Orientation::Normal)).unwrap();
    let mut brighter = UNEDITED;
    brighter[0] = 1.0;
    // In the middle of the red and of the gray quarter.
    let mut strokes = painted(HARD, &[[0.75, 0.75]]);
    let erase = Brush {
        erase: true,
        ..HARD
    };
    erase.start(&mut strokes, [0.25, 0.25], true);
    let stack = layered(color_mask(&[RED, BLUE], strokes.clone()), brighter);
    let covers = |stack: &Stack| coverage(&renderer, &photo, stack);
    assert_eq!(covers(&stack), [false, false, true, true]);

    // Together with a painted layer, and with other colors below the same strokes.
    let mut two = stack.clone();
    let shape = Shape::Brush(painted(HARD, &[[0.75, 0.25]]));
    let painted = two.layers.add(shape).unwrap();
    (two.layers).change(painted, |layer| layer.values[0] = -3.0);
    assert_eq!(covers(&two), [false, false, true, true]);
    let id = stack.layers.get()[0].id;
    two.layers.change(id, |layer| {
        layer.mask.shape = color_mask(&[[0.0, 0.5, 0.0]], strokes);
    });
    assert_eq!(covers(&two), [false, true, false, true]);
    two.layers.change(id, |layer| {
        layer.mask.shape = color_mask(&[RED], Strokes::default());
    });
    assert_eq!(covers(&two), [true, false, false, false]);
}

#[test]
#[ignore]
fn colors_are_picked_for_a_mask_and_corrected() {
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let colors = |app: &App| {
        let layer = app.layers.find(app.selected);
        layer.map_or(0, |layer| layer.mask.shape.colors().len())
    };
    let strokes = |app: &App| match &app.layers.find(app.selected).unwrap().mask.shape {
        Shape::Color { strokes, .. } => strokes.iter().count(),
        other => panic!("{other:?}"),
    };
    // Shown in black and white, which must not matter.
    h.state_mut().values[BLACK_WHITE] = 1.0;
    choose_layer(&mut h, "Color range");
    assert_eq!(h.state().picking, Some(Picking::Mask));
    let (red, green) = ([0.4, 0.45], [0.6, 0.45]);
    let at = |h: &Harness<'_, App>, place: [f32; 2]| canvas(h).lerp_inside(Vec2::from(place));
    let place = at(&h, red);
    click(&mut h, place);
    wait_until(&mut h, |app| colors(app) == 1);
    assert_eq!(h.state().picking, None);
    let hue = |h: &Harness<'_, App>, i: usize| {
        let app = h.state();
        app.layers.find(app.selected).unwrap().mask.shape.colors()[i].hue
    };
    assert!((hue(&h, 0) - 29.0).abs() < 1.0);

    // All else is darker until the layer is used, or the user turns that off.
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    let shown = pixel(&mut h, 0.6, 0.45)[1];
    assert!(h.state().shows_mask());
    h.get_by_label("Show mask").click();
    h.run();
    let hidden = pixel(&mut h, 0.6, 0.45)[1];
    assert!(shown < hidden / 2, "{shown} {hidden}");
    // Showing it again ends picking, which needs the colors.
    h.get_by_label("Pick mask color").click();
    h.run_steps(5);
    assert!(!h.state().shows_mask());
    h.get_by_label("Show mask").click();
    h.run_steps(5);
    assert_eq!(h.state().picking, None);
    h.hover_at(pos2(5.0, 5.0));
    h.run();
    assert_eq!(pixel(&mut h, 0.6, 0.45)[1], shown);
    h.state_mut().show_mask = false;
    h.state_mut().change_selected(|values| values[0] = 0.5);
    h.run();
    let usual = pixel(&mut h, 0.6, 0.45)[1];
    assert!(shown < usual / 2, "{shown} {usual}");
    h.render().unwrap().save("target/color-mask.png").unwrap();

    // Moves the photo until "Paint" is chosen.
    let drag_in = |h: &mut Harness<'_, App>, place: [f32; 2]| {
        let [from, to] = [at(h, place), at(h, [place[0], place[1] + 0.03])];
        drag(h, from, to, Modifiers::NONE);
        h.run();
    };
    drag_in(&mut h, green);
    assert_eq!(strokes(h.state()), 0);
    h.get_by_label("Paint").click();
    h.run();
    h.state_mut().painting.brush = HARD;
    drag_in(&mut h, green);
    assert_eq!(strokes(h.state()), 1);
    h.render()
        .unwrap()
        .save("target/color-mask-brush.png")
        .unwrap();
    // The colors can still change, which stops painting.
    h.get_by_label("Pick mask color").click();
    h.run_steps(5);
    assert!(h.state().picking == Some(Picking::Mask) && !h.state().can_paint());
    let place = at(&h, green);
    click(&mut h, place);
    wait_until(&mut h, |app| colors(app) == 2);
    assert_eq!(strokes(h.state()), 1);
    assert!((hue(&h, 1) - 142.0).abs() < 2.0);

    // Each of them is one step.
    h.run();
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!((colors(h.state()), strokes(h.state())), (1, 1));
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run();
    assert_eq!((colors(h.state()), strokes(h.state())), (1, 0));

    // Another kind of mask or another layer stops picking.
    h.get_by_label("Pick mask color").click();
    h.run_steps(5);
    assert_eq!(h.state().picking, Some(Picking::Mask));
    h.get_by_label("Brush").click();
    h.run_steps(5);
    assert_eq!(h.state().picking, None);
    // Not the tab, which is further to the right.
    let places = h.get_all_by_label("Color").map(|node| node.rect().center());
    let button = places.min_by(|a, b| a.x.total_cmp(&b.x)).unwrap();
    slow_click(&mut h, button);
    h.run_steps(5);
    h.run_steps(5);
    assert_eq!(h.state().picking, Some(Picking::Mask));
    h.get_by_label("Background").click();
    h.run_steps(5);
    assert_eq!(h.state().picking, None);
}

/// How long the GPU needs for a 4K screen, with all else that is needed to read it back.
/// `cargo test color_mask_speed -- --ignored --nocapture`
#[test]
#[ignore]
fn color_mask_speed() {
    let renderer = renderer();
    let photo = grey_photo(|x, y| (x + y) as f32 / 1000.0);
    let photo = renderer.upload(&photo).unwrap();
    let mut brighter = UNEDITED;
    brighter[0] = 0.1;
    let stack = |count: usize, shape: &Shape| {
        let mut stack = Stack::from(UNEDITED);
        for _ in 0..count {
            let id = stack.layers.add(shape.clone()).unwrap();
            (stack.layers).change(id, |layer| layer.values = brighter);
        }
        stack
    };
    let colors = color_mask(&[RED; 8], painted(HARD, &[[0.5, 0.5]]));
    let corners = [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)].map(uncropped);
    for (name, stack) in [
        ("no layer", stack(0, &EVERYWHERE)),
        ("1 gradient", stack(1, &EVERYWHERE)),
        ("1 mask of colors", stack(1, &colors)),
        ("15 gradients", stack(15, &EVERYWHERE)),
        ("15 masks of colors", stack(15, &colors)),
    ] {
        let mut times: Vec<Duration> = (0..5)
            .map(|_| {
                let start = Instant::now();
                let size = [3840, 2160];
                renderer.picture(&photo, corners, &stack, size).unwrap();
                start.elapsed()
            })
            .collect();
        times.sort();
        println!("{name}: {:.1?}", times[times.len() / 2]);
    }
}

/// Writes a photo to `target/color-mask-*.png`, as it is and with what is not in the mask of
/// one of its colors dark. `PLACE` is where to pick it, and `ZOOM` is for a part of the photo
/// around it.
/// `RAW_FILE=photo.arw PLACE=0.4,0.5 cargo test color_mask_of_a_real -- --ignored --nocapture`
#[test]
#[ignore]
fn color_mask_of_a_real_photo() {
    let Some(path) = std::env::var_os("RAW_FILE").map(PathBuf::from) else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let place = std::env::var("PLACE").unwrap_or("0.5,0.5".to_owned());
    let place: Vec<f32> = place.split(',').map(|v| v.parse().unwrap()).collect();
    let zoom: f32 = std::env::var("ZOOM").map_or(1.0, |zoom| zoom.parse().unwrap());
    let renderer = renderer();
    let photo = renderer.upload(&raw::load(&path).unwrap()).unwrap();
    let size = photo.size();
    let width = 1200;
    let height = (width as f32 * size.y / size.x) as u32;
    let mut stack = layered(color_mask(&[], Strokes::default()), UNEDITED);
    let id = stack.layers.get()[0].id;
    let look = |stack: &Stack, output: Output, reach: Vec2| {
        let middle = vec2(place[0], place[1]);
        let corner = (middle - reach / 2.0).clamp(Vec2::ZERO, vec2(1.0, 1.0) - reach);
        let corners = [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)];
        renderer
            .picture_of(
                &photo,
                corners.map(|at| uncropped(corner + at * reach)),
                stack,
                [width, height],
                output,
            )
            .unwrap()
    };
    let (readback, done) = renderer.pick(&Area {
        photo: &photo,
        corners: [[0.0, 0.0], [0.004, 0.0], [0.0, 0.004]]
            .map(|[x, y]| uncropped(vec2(place[0] + x, place[1] + y))),
        in_frame: Rect::from_min_size(Pos2::ZERO, vec2(1.0, 1.0)),
        stack: &stack,
        output: Output::MaskColors,
    });
    while done.try_recv().is_err() {
        renderer.poll();
    }
    let bytes = readback.pixels();
    let color = [0, 4, 8].map(|i| f32::from_ne_bytes(bytes[i..i + 4].try_into().unwrap()));
    stack.layers.change(id, |layer| {
        layer.mask.shape = color_mask(&[color], Strokes::default())
    });
    println!("{:?}", stack.layers.get()[0].mask.shape);
    for (name, output) in [("photo", Output::Photo), ("mask", Output::Mask(id))] {
        let bytes = look(&stack, output, Vec2::splat(1.0 / zoom));
        image::RgbaImage::from_raw(width, height, bytes)
            .unwrap()
            .save(format!("target/color-mask-{name}.png"))
            .unwrap();
    }
}

/// `cargo test --release brush_speed -- --ignored --nocapture`
#[test]
#[ignore]
fn brush_speed() {
    use crate::brush::Raster;
    // It would take very long without optimizations.
    let count = if cfg!(debug_assertions) { 10 } else { 100 };
    let photo = vec2(6000.0, 4000.0);
    for (name, size) in [("usual", 40.0), ("largest", 100.0)] {
        let brush = Brush {
            size,
            ..Default::default()
        };
        let mut raster = Raster::new(photo, 2048);
        let mut strokes = Strokes::default();
        brush.start(&mut strokes, [0.1, 0.5], false);
        raster.update(&strokes);
        let mut times = Vec::new();
        for step in 1..=60 {
            let step = f64::from(step) / 60.0;
            let at = [0.1 + 0.8 * step, 0.5 + 0.3 * (step * 12.0).sin()];
            strokes.extend(at, photo);
            let start = Instant::now();
            if let Some(area) = raster.update(&strokes) {
                raster.pixels(area);
            }
            times.push(start.elapsed());
        }
        times.sort();
        println!("{name}: {:.2?} usual, {:.2?} slowest", times[30], times[59]);
        // As when a photo is opened, or something in the middle was undone.
        for i in 0..count - 1 {
            let y = f64::from(i % 10) / 10.0;
            brush.start(&mut strokes, [0.1, y], i % 7 == 0);
            for step in 1..=60 {
                strokes.extend([0.1 + f64::from(step) / 75.0, y], photo);
            }
        }
        let start = Instant::now();
        Raster::new(photo, 2048).update(&strokes);
        println!("{name}: {:.2?} for {count} long strokes", start.elapsed());
    }
}

#[test]
#[ignore]
fn brush_screenshot() {
    let mut h = gpu_app(&colorful_photo());
    h.set_size(vec2(SIZE.x, 1000.0));
    h.run();
    choose_layer(&mut h, "Custom brush");
    for (from, to) in [([0.3, 0.4], [0.6, 0.45]), ([0.6, 0.45], [0.5, 0.65])] {
        paint(&mut h, from, to, Modifiers::NONE);
    }
    h.render().unwrap().save("target/brush.png").unwrap();
    // The panel is as narrow as possible.
    let at = pos2(SIZE.x - WIDTH, 500.0);
    drag(&mut h, at, at + vec2(300.0, 0.0), Modifiers::NONE);
    h.run();
    h.render().unwrap().save("target/brush-narrow.png").unwrap();
}

/// A gradient with tones as in a normal photo, and this many stops more light.
fn exposed_photo(stops: f32) -> Photo {
    let photo = test_photo(Orientation::Normal);
    let pixels = (0..photo.width * photo.height).map(|i| {
        let (x, y) = (i % photo.width, i / photo.width);
        let tone = 0.05 + 0.9 * x as f32 / photo.width as f32;
        let light = (tone.powf(2.6) * (stops - 1.25).exp2()).min(1.0);
        [
            light,
            light,
            light * (0.7 + 0.3 * y as f32 / photo.height as f32),
        ]
    });
    Photo {
        pixels: pixels.collect(),
        ..photo
    }
}

/// Opens the menu with the styles, and waits until they are known.
fn open_styles(h: &mut Harness<'_, App>) {
    h.key_press(Key::A);
    wait_until(h, |app| app.styles.is_some());
    h.run_steps(3);
}

fn auto_adjust(h: &mut Harness<'_, App>, style: usize) {
    open_styles(h);
    h.get_by_label(STYLES[style].name).click();
    h.run_steps(3);
}

#[test]
#[ignore]
fn auto_adjust_corrects_the_exposure_in_one_step() {
    for stops in [-2.5, 2.0] {
        let mut h = gpu_app(&exposed_photo(stops));
        let original = pixel(&mut h, 0.5, 0.5)[0];
        // These are replaced, and all others stay.
        h.state_mut().values[crate::tools::BRIGHTNESS] = 100.0;
        h.state_mut().values[CLARITY] = 10.0;
        h.run_steps(3);
        let before = h.state().values;
        for style in 0..STYLES.len() {
            auto_adjust(&mut h, style);
            let adjusted = h.state().values;
            let shown = pixel(&mut h, 0.5, 0.5)[0];
            match stops < 0.0 {
                true => assert!(shown > original + 20, "{shown}, {original}"),
                false => assert!(shown < original, "{shown}, {original}"),
            }
            assert!(adjusted[crate::tools::BRIGHTNESS] != 100.0);
            assert_eq!(adjusted[CLARITY], 10.0);

            // Always from the same start.
            auto_adjust(&mut h, style);
            assert_eq!(h.state().values, adjusted);
            h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
            h.run_steps(3);
            assert_eq!(h.state().values, before);
        }
    }
}

#[test]
#[ignore]
fn pointing_at_a_style_shows_it() {
    let mut h = gpu_app(&exposed_photo(-2.5));
    let original = pixel(&mut h, 0.5, 0.7);
    h.get_by_label("Auto").click();
    wait_until(&mut h, |app| app.styles.is_some());
    h.run_steps(3);
    assert_eq!(pixel(&mut h, 0.5, 0.7), original);

    let mut seen = vec![original];
    for style in &STYLES {
        let at = h.get_by_label(style.name).rect().center();
        h.hover_at(at);
        h.run_steps(3);
        let shown = pixel(&mut h, 0.5, 0.7);
        assert!(shown[0] > original[0] + 20, "{shown:?}, {original:?}");
        assert!(!seen.contains(&shown), "{shown:?}");
        seen.push(shown);
        assert_eq!(h.state().values, raw_start());
    }
    // Nothing stays when the pointer leaves, or after Esc.
    let corner = canvas(&h).right_bottom() - vec2(20.0, 20.0);
    h.hover_at(corner);
    h.run_steps(3);
    assert_eq!(pixel(&mut h, 0.5, 0.7), original);
    press(&mut h, Key::Escape);
    assert!(h.query_by_label(STYLES[0].name).is_none());
    assert_eq!(h.state().values, raw_start());

    // With the keyboard, and also while comparing.
    h.state_mut().compare = true;
    open_styles(&mut h);
    assert_eq!(pixel(&mut h, 0.5, 0.7), seen[1]);
    press(&mut h, Key::ArrowDown);
    assert_eq!(pixel(&mut h, 0.5, 0.7), seen[2]);
    press(&mut h, Key::Enter);
    assert_eq!(pixel(&mut h, 0.5, 0.7), seen[2]);
    assert!(h.state().values != UNEDITED && !h.state().compare);
    assert!(h.query_by_label(STYLES[0].name).is_none());
}

#[test]
#[ignore]
fn auto_adjust_uses_the_crop_and_only_the_background() {
    let mut h = gpu_app(&exposed_photo(0.0));
    auto_adjust(&mut h, 0);
    let whole = h.state().values;
    // Only the dark side.
    let dark = Rect::from_min_max(pos2(0.0, 0.0), pos2(0.3, 1.0));
    h.state_mut().crop = Some(Crop {
        rect: dark,
        ..Crop::WHOLE
    });
    h.run_steps(3);
    auto_adjust(&mut h, 0);
    let cropped = h.state().values;
    assert!(cropped[0] > whole[0] + 0.3, "{} {}", cropped[0], whole[0]);

    // It must not change something the user does not see.
    let shape = Shape::Linear {
        from: [0.2, 0.5],
        to: [0.8, 0.5],
    };
    let layer = h.state_mut().layers.add(shape).unwrap();
    h.state_mut().selected = layer;
    h.state_mut().values = UNEDITED;
    h.run_steps(3);
    press(&mut h, Key::A);
    assert!(h.query_by_label(STYLES[0].name).is_none());
    assert_eq!(h.state().values, UNEDITED);
    assert_eq!(h.state().layers.get()[0].values, UNEDITED);
}

/// `RAW_FILE=photo.arw cargo test --release auto_adjust_of -- --ignored --nocapture`
#[test]
#[ignore]
fn auto_adjust_of_a_real_photo() {
    let Some(path) = std::env::var_os("RAW_FILE") else {
        println!("RAW_FILE not set, skipped");
        return;
    };
    let mut h = gpu_app(&raw::load(path.as_ref()).unwrap());
    for (i, style) in STYLES.iter().enumerate() {
        auto_adjust(&mut h, i);
        println!("{}", style.name);
        for (i, setting) in SETTINGS.iter().enumerate() {
            if h.state().values[i] != 0.0 {
                println!("  {}: {}", setting.name, h.state().values[i]);
            }
        }
    }
    open_styles(&mut h);
    let at = h.get_by_label(STYLES[1].name).rect().center();
    h.hover_at(at);
    h.run_steps(3);
    h.render().unwrap().save("target/auto-adjust.png").unwrap();
}

/// Writes what Auto sees of many photos, to learn from it: for each one its name, the two numbers
/// of its curve, `white`, and the pixels. See concepts/auto-adjust-learned.md.
/// `PHOTOS=folder MEASURED=file cargo test --release auto_adjust_measures -- --ignored --nocapture`
#[test]
#[ignore]
fn auto_adjust_measures_photos() {
    let (Some(folder), Some(file)) = (std::env::var_os("PHOTOS"), std::env::var_os("MEASURED"))
    else {
        println!("PHOTOS or MEASURED not set, skipped");
        return;
    };
    let mut out = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
    for_each_photo(Path::new(&folder), |renderer, name, gpu| {
        let corners = [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)]
            .map(|corner| Crop::WHOLE.to_shader(corner, gpu.size()));
        let (readback, done) = renderer.measure(gpu, corners, &UNEDITED.into());
        assert!(renderer.wait(&done));
        let curve = gpu.curve();
        out.write_all(&(name.len() as u32).to_le_bytes()).unwrap();
        out.write_all(name.as_bytes()).unwrap();
        for value in [curve.power, curve.middle, gpu.white()] {
            out.write_all(&value.to_le_bytes()).unwrap();
        }
        out.write_all(&readback.pixels()).unwrap();
    });
}

/// Writes what the styles make of many photos, to compare it with what the experts did: for
/// each one its name, and for each style 128 × 96 pixels in sRGB.
/// `PHOTOS=folder STYLED=file cargo test --release auto_adjust_styles -- --ignored --nocapture`
#[test]
#[ignore]
fn auto_adjust_styles_photos() {
    let (Some(folder), Some(file)) = (std::env::var_os("PHOTOS"), std::env::var_os("STYLED"))
    else {
        println!("PHOTOS or STYLED not set, skipped");
        return;
    };
    let mut out = std::io::BufWriter::new(std::fs::File::create(file).unwrap());
    for_each_photo(Path::new(&folder), |renderer, name, gpu| {
        let to_photo = |place| Crop::WHOLE.to_shader(place, gpu.size());
        let corners = [vec2(0.0, 0.0), vec2(1.0, 0.0), vec2(0.0, 1.0)].map(to_photo);
        let styles = crate::auto::find(renderer, gpu, corners, &UNEDITED).unwrap();
        out.write_all(&(name.len() as u32).to_le_bytes()).unwrap();
        out.write_all(name.as_bytes()).unwrap();
        for style in styles {
            let mut values = UNEDITED;
            style.apply(&mut values);
            let picture = renderer.export(gpu, [128, 96], to_photo, &values.into());
            for value in picture.unwrap().pixels.as_flattened() {
                out.write_all(&value.to_le_bytes()).unwrap();
            }
        }
    });
}

/// Loads several photos at once, and hands them over one by one.
fn for_each_photo(
    folder: &Path,
    mut use_photo: impl FnMut(&Renderer, &str, &crate::gpu::GpuPhoto),
) {
    let renderer = renderer();
    let mut files: Vec<PathBuf> = std::fs::read_dir(folder)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    files.sort();
    let next = std::sync::atomic::AtomicUsize::new(0);
    let (sender, loaded) = std::sync::mpsc::sync_channel(2);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            let (sender, next, files) = (sender.clone(), &next, &files);
            scope.spawn(move || {
                while let Some(file) =
                    files.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
                {
                    sender.send((file, raw::load(file))).unwrap();
                }
            });
        }
        drop(sender);
        for (file, photo) in loaded {
            let name = file.file_stem().unwrap().to_string_lossy();
            match photo.and_then(|photo| renderer.upload(&photo)) {
                Ok(photo) => use_photo(&renderer, &name, &photo),
                Err(error) => println!("{name}: {error}"),
            }
        }
    });
}

/// Brighter towards the right and warmer towards the bottom, with some grain, and with dark
/// discs at these places, in pixels.
fn sky_with_dust(dust: &[[f32; 2]], radius: f32) -> Photo {
    let (width, height) = (1200, 800);
    let pixels = (0..width * height)
        .map(|i| {
            let (x, y) = ((i % width) as f32, (i / width) as f32);
            let grain = ((x * 12.9898 + y * 78.233).sin() * 43758.547).fract();
            let light = 0.15 + 0.1 * x / 1200.0 + 0.004 * grain;
            let distance = (dust.iter())
                .map(|[left, top]| (x - left).hypot(y - top))
                .fold(f32::INFINITY, f32::min);
            let shade = 1.0 - 0.3 * ((radius - distance) / 2.0 + 0.5).clamp(0.0, 1.0);
            [0.8 + 0.4 * y / 800.0, 1.0, 1.4].map(|color| light * color * shade)
        })
        .collect();
    Photo {
        width,
        height,
        pixels,
        ..test_photo(Orientation::Normal)
    }
}

/// Where a pixel of the sensor is on the screen, without a crop.
fn on_screen(h: &Harness<'_, App>, [x, y]: [f32; 2]) -> Pos2 {
    let app = h.state();
    let photo = app.loader.as_ref().unwrap();
    let photo = photo.get(app.current.as_ref().unwrap()).unwrap().unwrap();
    let bend = photo.bend(&app.values);
    let place = photo.on_photo([x, y].map(|v| f64::from(v) / 1200.0), &bend);
    let view = app.view;
    let size = photo.size() * view.zoom();
    let left = h
        .get_by_role_and_label(Role::Button, "Compare")
        .rect()
        .bottom()
        + 9.0;
    let area = Rect::from_min_max(pos2(311.0, left), pos2(SIZE.x - WIDTH - 1.0, SIZE.y));
    Rect::from_center_size(area.center(), size).lerp_inside(vec2(place[0] as f32, place[1] as f32))
}

fn color_at(h: &mut Harness<'_, App>, at: Pos2) -> [u8; 3] {
    // Circles are only visible while the pointer is on the photo.
    h.hover_at(pos2(5.0, 5.0));
    h.run_steps(3);
    let image = h.render().unwrap();
    let at = image.get_pixel(at.x.round() as u32, at.y.round() as u32).0;
    [at[0], at[1], at[2]]
}

fn far(a: [u8; 3], b: [u8; 3]) -> u8 {
    a.iter().zip(b).map(|(a, b)| a.abs_diff(b)).max().unwrap()
}

/// Until the pixels are those of the list.
fn wait_for_spots(h: &mut Harness<'_, App>) {
    h.run_steps(2);
    wait_until(h, |app| app.retoucher.as_ref().unwrap().is_idle());
    h.run_steps(3);
}

fn open_retouch(h: &mut Harness<'_, App>) {
    h.key_press(Key::H);
    h.run_steps(2);
    assert!(h.state().retouch_tool.is_open);
    wait_for_spots(h);
}

fn open_section(h: &mut Harness<'_, App>, name: &str) {
    h.get_by_label(name).click();
    h.run_steps(3);
}

#[test]
#[ignore]
fn the_open_section_decides_what_a_click_does() {
    let mut h = gpu_app(&sky_with_dust(&[[400.0, 300.0]], 7.0));
    h.state_mut().tools.tab = Tab::Detail;
    // High enough to reach the button without scrolling.
    h.set_size(vec2(SIZE.x, 1200.0));
    h.run_steps(3);
    h.get_by_label("Retouch…").click();
    h.run_steps(3);
    h.set_size(SIZE);
    h.run_steps(3);
    assert!(h.state().retouch_tool.is_open);
    wait_for_spots(&mut h);
    let sections = [
        ("Cloning", 300.0, Method::Copy),
        ("Spot removal", 500.0, Method::Heal),
        ("Healing", 700.0, Method::Heal),
    ];
    for (i, (name, x, method)) in sections.into_iter().enumerate() {
        open_section(&mut h, name);
        assert_eq!(
            h.query_by_label("Find dust").is_some(),
            name == "Spot removal"
        );
        let at = on_screen(&h, [x, 500.0]);
        click(&mut h, at);
        wait_for_spots(&mut h);
        assert_eq!(h.state().retouch.len(), i + 1);
        assert_eq!(h.state().retouch.get()[i].method, method);
    }
    // The photo does not stay in high contrast without its checkbox.
    open_section(&mut h, "Spot removal");
    h.get_by_label("Show spots").click();
    h.run_steps(3);
    assert!(h.state().retouch_tool.show_spots);
    open_section(&mut h, "AI object removal");
    assert!(!h.state().retouch_tool.show_spots);
}

#[test]
#[ignore]
fn a_click_removes_a_spot_and_undo_brings_it_back() {
    let dust = [[400.0, 300.0], [800.0, 500.0]];
    let mut h = gpu_app(&sky_with_dust(&dust, 7.0));
    let clean = on_screen(&h, [470.0, 300.0]);
    let at = on_screen(&h, dust[0]);
    let before = color_at(&mut h, at);
    let around = color_at(&mut h, clean);
    assert!(far(before, around) > 20, "{before:?} {around:?}");

    open_retouch(&mut h);
    click(&mut h, at);
    wait_for_spots(&mut h);
    assert_eq!(h.state().retouch.len(), 1);
    let healed = color_at(&mut h, at);
    assert!(far(healed, around) <= 6, "{healed:?} {around:?}");
    // The other one is still there.
    let other = on_screen(&h, dust[1]);
    let still = color_at(&mut h, other);
    let next = color_at(&mut h, other + vec2(0.0, 25.0));
    assert!(far(still, next) > 20);

    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    wait_for_spots(&mut h);
    assert!(h.state().retouch.is_empty());
    assert_eq!(color_at(&mut h, at), before);

    // Comparing shows the original for a while.
    click(&mut h, at);
    wait_for_spots(&mut h);
    h.key_press(Key::B);
    h.run_steps(2);
    wait_for_spots(&mut h);
    assert_eq!(color_at(&mut h, at), before);
    h.key_press(Key::B);
    h.run_steps(2);
    wait_for_spots(&mut h);
    assert_eq!(color_at(&mut h, at), healed);

    // Returning to a photo before another one was loaded.
    h.state_mut().retouch_tool.leave_photo();
    wait_for_spots(&mut h);
    assert!(!h.state().retouch_tool.needs_small());

    // It stays when the tool is closed.
    h.key_press(Key::Enter);
    h.run_steps(3);
    wait_for_spots(&mut h);
    assert!(!h.state().retouch_tool.is_open);
    assert_eq!(color_at(&mut h, at), healed);
}

#[test]
#[ignore]
fn spots_are_moved_painted_and_deleted_with_the_mouse() {
    let mut h = gpu_app(&sky_with_dust(&[[400.0, 300.0]], 7.0));
    open_retouch(&mut h);
    let (a, b) = (on_screen(&h, [300.0, 300.0]), on_screen(&h, [500.0, 300.0]));
    drag(&mut h, a, b, Modifiers::NONE);
    wait_for_spots(&mut h);
    let spots = h.state().retouch.clone();
    assert_eq!(spots.len(), 1);
    assert!(spots.get()[0].points.len() > 1);
    let at = on_screen(&h, [400.0, 300.0]);
    let clean = on_screen(&h, [400.0, 220.0]);
    let (healed, around) = (color_at(&mut h, at), color_at(&mut h, clean));
    assert!(far(healed, around) <= 6, "{healed:?} {around:?}");

    // Moving it keeps the place of the source.
    drag(&mut h, at, at + vec2(0.0, 60.0), Modifiers::NONE);
    let moved = h.state().retouch.get()[0].clone();
    let source = |spot: &Spot| spot.points[0][1] + spot.source[1];
    assert!(moved.points[0][1] > spots.get()[0].points[0][1] + 3000);
    assert_eq!(source(&moved), source(&spots.get()[0]));
    // One step for all of the drag.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert!(h.state().retouch == spots);

    // Shift draws a line from the end of the last one, and Ctrl works on top of others.
    let c = on_screen(&h, [500.0, 600.0]);
    h.hover_at(c);
    h.input_mut().modifiers = Modifiers::SHIFT;
    button(&mut h, c, true, Modifiers::SHIFT);
    button(&mut h, c, false, Modifiers::SHIFT);
    h.input_mut().modifiers = Modifiers::NONE;
    h.run_steps(3);
    assert_eq!(h.state().retouch.len(), 2);
    assert_eq!(h.state().retouch.get()[1].points.len(), 2);
    h.input_mut().modifiers = Modifiers::COMMAND;
    button(&mut h, c, true, Modifiers::COMMAND);
    button(&mut h, c, false, Modifiers::COMMAND);
    h.input_mut().modifiers = Modifiers::NONE;
    h.run_steps(3);
    assert_eq!(h.state().retouch.len(), 3);

    // N takes another source, Delete removes the selected one, and a right click any.
    let before = h.state().retouch.get()[2].source;
    h.key_press(Key::N);
    h.run_steps(3);
    assert_ne!(h.state().retouch.get()[2].source, before);
    h.key_press(Key::Delete);
    h.run_steps(3);
    assert_eq!(h.state().retouch.len(), 2);
    for pressed in [true, false] {
        h.hover_at(c);
        h.event(Event::PointerButton {
            pos: c,
            button: PointerButton::Secondary,
            pressed,
            modifiers: Modifiers::NONE,
        });
        h.step();
    }
    h.run_steps(3);
    assert_eq!(h.state().retouch.len(), 1);
    h.get_by_label("Reset").click();
    h.run_steps(3);
    assert!(h.state().retouch.is_empty());
}

/// Rotated by the camera, with a lens that needs a correction, and cropped.
#[test]
#[ignore]
fn clicks_hit_the_right_place_on_the_sensor() {
    let lens = Lens {
        distortion: Some(knots(|distance| 1.0 + 0.15 * distance * distance).map(|v| v as f32)),
        ..test_lens()
    };
    for orientation in [
        Orientation::Normal,
        Orientation::Rotate90,
        Orientation::Rotate270,
        Orientation::Rotate180,
    ] {
        for (off, manual) in [(0.0, 0.0), (1.0, 0.0), (0.0, 60.0), (1.0, -60.0)] {
            let place = [900.0, 250.0];
            let mut h = gpu_app(&Photo {
                orientation,
                lens: Ok(lens.clone()),
                ..sky_with_dust(&[place], 7.0)
            });
            h.state_mut().values[DISTORTION_OFF] = off;
            h.state_mut().values[MANUAL_DISTORTION] = manual;
            h.run();
            let at = on_screen(&h, place);
            // The shader has to agree.
            let dark = color_at(&mut h, at);
            let around = color_at(&mut h, at + vec2(0.0, 25.0));
            assert!(far(dark, around) > 20, "{orientation:?} {off}");
            open_retouch(&mut h);
            click(&mut h, at);
            wait_for_spots(&mut h);
            let point = h.state().retouch.get()[0].points[0];
            let wanted = to_units(place.map(|v| f64::from(v) / 1200.0));
            for (point, wanted) in point.into_iter().zip(wanted) {
                assert!(point.abs_diff(wanted) < 250, "{orientation:?} {off}");
            }
            let healed = color_at(&mut h, at);
            assert!(far(healed, around) <= 8, "{healed:?} {around:?}");
        }
    }
}

#[test]
#[ignore]
fn dust_is_found_and_follows_the_sensitivity() {
    let dust = [[200.0, 200.0], [500.0, 600.0], [900.0, 300.0]];
    let mut h = gpu_app(&sky_with_dust(&dust, 9.0));
    open_retouch(&mut h);
    open_section(&mut h, "Spot removal");
    h.get_by_label("Find dust").click();
    h.run_steps(2);
    wait_until(&mut h, |app| app.retouch_tool.search().is_none());
    wait_for_spots(&mut h);
    assert_eq!(h.state().retouch.len(), 3);
    h.get_by_label("3 spots found and removed");
    for place in dust {
        let at = on_screen(&h, place);
        let (healed, around) = (color_at(&mut h, at), color_at(&mut h, at + vec2(0.0, 25.0)));
        assert!(far(healed, around) <= 6, "{healed:?} {around:?}");
    }
    // All of them are a single step.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert!(h.state().retouch.is_empty());
}

#[test]
#[ignore]
fn spots_can_be_shown_with_more_contrast() {
    let faint = |photo: Photo| Photo {
        pixels: {
            let clean = sky_with_dust(&[], 1.0).pixels;
            let pairs = photo.pixels.iter().zip(clean);
            pairs
                .map(|(a, b)| [0, 1, 2].map(|i| 0.15 * a[i] + 0.85 * b[i]))
                .collect()
        },
        ..photo
    };
    let place = [600.0, 300.0];
    let mut h = gpu_app(&faint(sky_with_dust(&[place], 9.0)));
    let at = on_screen(&h, place);
    let next = at + vec2(0.0, 30.0);
    let normal = far(color_at(&mut h, at), color_at(&mut h, next));
    open_retouch(&mut h);
    h.key_press(Key::V);
    h.run_steps(3);
    let shown = far(color_at(&mut h, at), color_at(&mut h, next));
    assert!(shown > 25 && shown > 3 * normal, "{shown} {normal}");
    click(&mut h, at);
    wait_for_spots(&mut h);
    let healed = far(color_at(&mut h, at), color_at(&mut h, next));
    assert!(healed < 12, "{healed}");
}

#[test]
#[ignore]
fn the_version_without_noise_is_retouched_as_well() {
    let place = [400.0, 300.0];
    let mut h = gpu_app(&sky_with_dust(&[place], 7.0));
    open_retouch(&mut h);
    let at = on_screen(&h, place);
    click(&mut h, at);
    wait_for_spots(&mut h);
    let app = h.state_mut();
    let renderer = app.renderer.clone().unwrap();
    let photo = sky_with_dust(&[place], 7.0);
    let denoised = renderer.upload_denoised(&Image {
        width: photo.width,
        pixels: photo.pixels,
    });
    let path = app.current.clone().unwrap();
    let photo = app.loader.as_mut().unwrap().get_full(&path).unwrap();
    renderer.add_denoised(photo, denoised, denoise::Method::Ai);
    app.values[DENOISE] = 100.0;
    h.run_steps(3);
    wait_for_spots(&mut h);
    let around = color_at(&mut h, at + vec2(0.0, 40.0));
    let healed = color_at(&mut h, at);
    assert!(far(healed, around) <= 6, "{healed:?} {around:?}");
}

/// A photo as a file, so that it can be loaded again.
fn write_sky(file: &std::path::Path, dust: &[[f32; 2]], radius: f32) {
    let photo = sky_with_dust(dust, radius);
    let image = image::RgbImage::from_fn(1200, 800, |x, y| {
        let color = photo.pixels[(y * 1200 + x) as usize];
        image::Rgb(color.map(|v| (v.powf(1.0 / 2.2) * 255.0).round() as u8))
    });
    write_jpeg(file, &image, Vec::new());
}

#[test]
#[ignore]
fn dust_is_copied_only_where_it_is_visible() {
    let folder = Folder::new("copied-dust");
    let dust = [[300.0, 200.0], [800.0, 500.0]];
    write_sky(&folder.0.join("a.jpg"), &dust, 9.0);
    write_sky(&folder.0.join("b.jpg"), &dust[1..], 9.0);
    write_sky(&folder.0.join("c.jpg"), &[], 9.0);
    write_sky(&folder.0.join("d.jpg"), &dust, 9.0);
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    wait_until(&mut h, |app| {
        let path = app.current.as_ref().unwrap();
        app.loader.as_ref().unwrap().is_complete(path)
    });
    open_retouch(&mut h);
    open_section(&mut h, "Spot removal");
    h.get_by_label("Find dust").click();
    h.run_steps(2);
    wait_until(&mut h, |app| app.retouch.len() == 2);
    h.run_steps(3);
    h.get_by_label("Copy dust to other photos…").click();
    h.run_steps(3);
    h.get_by_label("Remove dust").click();
    h.run_steps(2);
    wait_until(&mut h, |app| {
        app.dust_copier
            .as_ref()
            .is_some_and(|copier| copier.done == 3)
    });
    h.run_steps(3);
    h.get_by_label("Dust removed from 2 photos");
    let count = |h: &Harness<'_, App>, name: &str| {
        let edits = h.state().edits.get(&folder.0.join(name));
        edits.map_or(0, |edits| edits.retouch.len())
    };
    assert_eq!(
        ["b.jpg", "c.jpg", "d.jpg"].map(|name| count(&h, name)),
        [1, 0, 2]
    );
    wait_until(&mut h, |_| folder.0.join("d.jpg.rawpower.json").exists());
    assert!(!folder.0.join("c.jpg.rawpower.json").exists());

    // The tool stays open for the next photo.
    press(&mut h, Key::ArrowRight);
    assert_eq!(current(&h), "b.jpg");
    assert!(h.state().retouch_tool.is_open);
    assert_eq!(h.state().retouch.len(), 1);

    // All photos are a single step.
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert!(h.state().retouch.is_empty());
    assert_eq!(["b.jpg", "d.jpg"].map(|name| count(&h, name)), [0, 0]);
    press(&mut h, Key::ArrowLeft);
    assert_eq!(h.state().retouch.len(), 2);
}

#[test]
#[ignore]
fn exported_files_have_no_spots() {
    let folder = Folder::new("exported-spots");
    let place = [400.0, 300.0];
    write_sky(&folder.0.join("a.jpg"), &[place], 7.0);
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    let exact = Options {
        format: Format::Png,
        deep: false,
        sharpening: Sharpening::Off,
        ..Default::default()
    };
    let before = export(&mut h, exact.clone(), "a.png").into_rgb8();
    let mut spots = Spots::default();
    spots.push(Spot {
        points: vec![to_units(place.map(|v| f64::from(v) / 1200.0))],
        source: to_units([0.05, 0.0]),
        radius: 0.02,
        softness: 20.0,
        strength: 100.0,
        method: Method::Heal,
        found: None,
        fill: None,
    });
    h.state_mut().retouch = spots;
    h.run_steps(3);
    let after = export(&mut h, exact, "a-2.png").into_rgb8();
    let around = after.get_pixel(400, 340).0;
    assert!(far(before.get_pixel(400, 300).0, around) > 20);
    assert!(far(after.get_pixel(400, 300).0, around) <= 6);
    // Nothing else has changed.
    for (x, y, pixel) in after.enumerate_pixels() {
        if (x as f32 - 400.0).hypot(y as f32 - 300.0) > 26.0 {
            assert_eq!(pixel, before.get_pixel(x, y), "{x} {y}");
        }
    }
}

/// Frames around the faces replace the spots until somebody is chosen, and Esc only ends that.
#[test]
#[ignore]
fn blemishes_are_searched_for_a_chosen_person() {
    use crate::{
        people::{Chooser, Face},
        retouch::{Removing, Search},
    };
    let mut h = gpu_app(&grey_photo(|_, _| 0.05));
    let place = canvas(&h).lerp_inside(vec2(0.7, 0.4));
    open_retouch(&mut h);
    open_section(&mut h, "Skin blemishes");
    // There is no network here.
    h.get_by_label("Not available on this computer");
    let size = h.state().photo_size().unwrap();
    let face = |x: f32| {
        let (middle, half) = (vec2(x, 0.4) * size, 0.1 * size.y);
        Face::new(
            [middle.x - half, middle.y - half],
            [middle.x + half, middle.y + half],
        )
    };
    let choose = |h: &mut Harness<'_, App>| {
        let state = h.state_mut();
        state.retouch_tool.people = Removing::Ready { slow: false };
        state.retouch_tool.search_blemishes = Search::Choosing(2);
        state.chooser = Some(Chooser::for_blemishes(vec![face(0.3), face(0.7)]));
        h.run_steps(5);
    };
    let search = |h: &Harness<'_, App>| h.state().retouch_tool.search_blemishes;
    choose(&mut h);
    click(&mut h, place);
    h.run_steps(3);
    assert!(h.state().chooser.is_none() && h.state().retouch.is_empty());
    assert_eq!(search(&h), Search::Skin);
    assert_eq!(h.state().wanted_skin, Some(crate::people::Who::Person(1)));

    choose(&mut h);
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert!(h.state().chooser.is_none() && h.state().retouch_tool.is_open);
    choose(&mut h);
    h.get_by_label("Cancel").click();
    h.run_steps(3);
    assert!(h.state().chooser.is_none());
    assert_eq!(search(&h), Search::Idle);
    // Without the tool, there is nothing to choose for.
    choose(&mut h);
    h.key_press(Key::H);
    h.run_steps(3);
    assert!(h.state().chooser.is_none() && !h.state().retouch_tool.is_open);
}

/// Writes target/blemishes-*.png. `RAW_FILE=photo.arw NETWORKS=~/.local/share/raw-power/models
/// cargo test the_blemishes_of_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn the_blemishes_of_a_real_photo() {
    use crate::retouch::Search;
    let (Some(raw), Some(networks)) = (std::env::var_os("RAW_FILE"), std::env::var_os("NETWORKS"))
    else {
        println!("RAW_FILE or NETWORKS not set, skipped");
        return;
    };
    let raw = PathBuf::from(raw);
    let folder = Folder::new("blemishes-real");
    let photo = folder.0.join(raw.file_name().unwrap());
    fs::copy(&raw, &photo).unwrap();
    let name = raw.file_stem().unwrap().to_string_lossy().into_owned();
    let mut h = gpu_harness(None);
    let ctx = h.ctx.clone();
    h.state_mut()
        .enable_smart_masks(&ctx, &PathBuf::from(networks));
    h.state_mut().open(&ctx, photo.clone());
    wait_until(&mut h, |app| {
        app.loader.as_ref().unwrap().is_complete(&photo)
    });
    h.run_steps(60);
    open_retouch(&mut h);
    open_section(&mut h, "Skin blemishes");
    let find = |h: &mut Harness<'_, App>| {
        let start = Instant::now();
        h.get_by_label("Find blemishes").click();
        h.run_steps(2);
        while h.state().retouch_tool.search_blemishes != Search::Idle {
            assert_eq!(h.state().warning, None);
            assert!(start.elapsed() < Duration::from_secs(50), "timeout");
            if h.state().chooser.is_some() {
                h.get_by_label("Everyone").click();
            }
            std::thread::sleep(Duration::from_millis(5));
            h.step();
        }
        let found = h.state().retouch.len();
        println!("{found} found in {:.2?}", start.elapsed());
        h.run_steps(2);
        wait_for_spots(h);
    };
    find(&mut h);
    let spots = h.state().retouch.clone();
    let middle = |i: usize| {
        let all = spots.get().iter().map(|spot| spot.path()[0][i]);
        (all.sum::<f64>() / spots.len().max(1) as f64) as f32
    };
    let size = h.state().photo_size().unwrap();
    let middle = vec2(middle(0), middle(1)) * size.max_elem() / size;
    h.state_mut().view.set_zoom(0.5);
    h.state_mut().view.move_to(middle);
    h.hover_at(pos2(5.0, 5.0));
    let save = |h: &mut Harness<'_, App>, what: &str| {
        h.run_steps(5);
        wait_for_spots(h);
        let file = format!("target/blemishes-{name}-{what}.png");
        h.render().unwrap().save(file).unwrap();
    };
    save(&mut h, "marks");
    // The same spots are not found again.
    find(&mut h);
    h.key_press(Key::H);
    save(&mut h, "after");
    h.state_mut().retouch = Default::default();
    save(&mut h, "before");
}

/// The same with a real photo: RAW_FILE=/path/photo.arw cargo test --release -- --ignored
/// retouching_a_real_photo --nocapture
#[test]
#[ignore]
fn retouching_a_real_photo() {
    let Some(raw) = std::env::var_os("RAW_FILE") else {
        return;
    };
    let folder = Folder::new("retouch-real");
    let raw = PathBuf::from(raw);
    let file = folder.0.join(raw.file_name().unwrap());
    fs::copy(&raw, &file).unwrap();
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    wait_until(&mut h, |app| {
        app.loader.as_ref().unwrap().is_complete(&file)
    });
    let time = |h: &mut Harness<'_, App>, name: &str| {
        let start = Instant::now();
        h.run_steps(2);
        wait_until(h, |app| !app.retoucher.as_ref().unwrap().is_replacing());
        println!("{name}: {:?}", start.elapsed());
        wait_for_spots(h);
    };
    h.key_press(Key::H);
    time(&mut h, "open");
    h.key_press(Key::V);
    h.run_steps(3);
    h.render().unwrap().save("target/real-spots.png").unwrap();
    h.key_press(Key::V);
    open_section(&mut h, "Spot removal");
    h.get_by_label("Find dust").click();
    time(&mut h, "find dust");
    h.hover_at(pos2(630.0, 420.0));
    h.run_steps(3);
    h.render().unwrap().save("target/real-dust.png").unwrap();
    click(&mut h, pos2(500.0, 330.0));
    time(&mut h, "click");
    let (from, to) = (pos2(560.0, 330.0), pos2(700.0, 400.0));
    drag(&mut h, from, to, Modifiers::NONE);
    time(&mut h, "line");
    h.key_press(Key::B);
    time(&mut h, "compare");
    h.key_press(Key::B);
    time(&mut h, "back");
    println!("{} spots", h.state().retouch.len());
}

#[test]
#[ignore]
fn removing_objects_asks_before_downloading() {
    let folder = Folder::new("no-networks");
    let mut h = gpu_app(&sky_with_dust(&[[400.0, 300.0]], 7.0));
    open_retouch(&mut h);
    open_section(&mut h, "AI object removal");
    h.run_steps(3);
    h.get_by_label("Not available on this computer");
    let ctx = h.ctx.clone();
    h.state_mut().enable_smart_masks(&ctx, &folder.0);
    h.run_steps(3);
    // Nothing happens without the network.
    let at = on_screen(&h, [400.0, 300.0]);
    click(&mut h, at);
    h.run_steps(3);
    assert!(h.state().retouch.is_empty() && !h.state().retouch_tool.is_removing());
    h.get_by_label("Download…").click();
    h.run_steps(3);
    h.get_by_label("Download the network for removing objects?");
    h.key_press(Key::Escape);
    h.run_steps(3);
    assert_eq!(h.state().confirm_smart, None);
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 0);
}

/// `SELECT=x,y,x,y` are two corners around an object in the photo, from 0 to 1. With `PAINT=1`,
/// a line is painted from one to the other instead. Writes target/remove-*.png.
/// `RAW_FILE=photo.arw NETWORKS=~/.local/share/raw-power/models cargo test
/// removing_an_object_from_a_real_photo -- --ignored --nocapture`
#[test]
#[ignore]
fn removing_an_object_from_a_real_photo() {
    let (Some(raw), Some(networks)) = (std::env::var_os("RAW_FILE"), std::env::var_os("NETWORKS"))
    else {
        println!("RAW_FILE or NETWORKS not set, skipped");
        return;
    };
    let folder = Folder::new("remove-real");
    let photo = folder.0.join("a.ARW");
    fs::copy(raw, &photo).unwrap();
    let mut h = gpu_harness(None);
    let ctx = h.ctx.clone();
    h.state_mut()
        .enable_smart_masks(&ctx, &PathBuf::from(networks));
    h.state_mut().open(&ctx, photo.clone());
    wait_until(&mut h, |app| {
        app.loader.as_ref().unwrap().is_complete(&photo)
    });
    open_retouch(&mut h);
    open_section(&mut h, "AI object removal");
    h.run_steps(3);
    let paints = std::env::var_os("PAINT").is_some();
    if paints {
        h.get_by_label("Paint").click();
        h.state_mut().retouch_tool.brush.size = 75.0;
        h.run_steps(3);
    }
    let place = std::env::var("SELECT").unwrap_or("0.4,0.4,0.6,0.6".to_owned());
    let place: Vec<f32> = place.split(',').map(|v| v.parse().unwrap()).collect();
    let places = [[place[0], place[1]], [place[2], place[3]]].map(Vec2::from);
    let save = |h: &mut Harness<'_, App>, name: &str| {
        h.run_steps(5);
        let file = format!("target/remove-{name}.png");
        h.render().unwrap().save(file).unwrap();
    };
    // Close enough to judge it, without anything on top.
    let show = |h: &mut Harness<'_, App>, name: &str| {
        h.hover_at(pos2(5.0, 5.0));
        h.state_mut().view.set_zoom(0.5);
        let middle = (places[0] + places[1]) / 2.0;
        h.state_mut().view.move_to(middle);
        save(h, name);
        h.state_mut().view.fit();
        h.run_steps(5);
    };
    let wait = |h: &mut Harness<'_, App>, name: &str| {
        let start = Instant::now();
        h.step();
        let mut slowest = Duration::ZERO;
        while h.state().retouch_tool.is_removing() {
            assert!(start.elapsed() < Duration::from_secs(100), "timeout");
            std::thread::sleep(Duration::from_millis(5));
            let frame = Instant::now();
            h.step();
            slowest = slowest.max(frame.elapsed());
        }
        assert_eq!(h.state().warning, None);
        println!(
            "{name}: {:.1?}, slowest frame {slowest:.1?}",
            start.elapsed()
        );
        wait_for_spots(h);
    };
    show(&mut h, "before");
    let size = h.state().photo_size().unwrap() * h.state().view.zoom();
    let button = h.get_by_role_and_label(Role::Button, "Compare").rect();
    let area = Rect::from_min_max(
        pos2(311.0, button.bottom() + 9.0),
        pos2(SIZE.x - WIDTH - 1.0, SIZE.y),
    );
    let rect = Rect::from_center_size(area.center(), size);
    let [from, to] = places.map(|place| rect.lerp_inside(place));
    drag(&mut h, from, to, Modifiers::NONE);
    assert!(h.state().retouch_tool.is_removing());
    save(&mut h, "busy");
    wait(&mut h, "remove");
    h.hover_at(area.center());
    save(&mut h, "done");
    show(&mut h, "after");
    h.key_press(Key::N);
    h.run_steps(2);
    wait(&mut h, "again");
    show(&mut h, "again");
    assert_eq!(h.state().retouch.len(), 1);

    let mut app_spots = h.state().retouch.clone();
    h.state_mut().save();
    let app = h.state_mut();
    app.saver = crate::sidecar::Saver::new(&ctx);
    let file = crate::sidecar::objects_file(&photo);
    println!("objects: {} KB", fs::metadata(&file).unwrap().len() / 1000);
    assert!(crate::sidecar::load(&photo).unwrap().retouch == app_spots);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert!(h.state().retouch != app_spots && h.state().retouch.len() == 1);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    app_spots = h.state().retouch.clone();
    assert!(app_spots.is_empty());
}

/// Writes target/retouch.png and target/retouch-spots.png.
#[test]
#[ignore]
fn retouch_screenshot() {
    let (width, height) = (2400, 1600);
    let mut pixels = landscape(width, height, 0.0);
    for i in 0..14_u32 {
        let random = |k: u32| {
            (((i * 7 + k) as f32 * 12.9898).sin() * 43758.547)
                .fract()
                .abs()
        };
        let (x, y) = (random(1) * 2400.0, 40.0 + random(2) * 560.0);
        let (radius, depth) = (8.0 + 10.0 * random(3), 0.1 + 0.15 * random(4));
        for (j, pixel) in pixels.iter_mut().enumerate() {
            let distance = ((j % width) as f32 - x).hypot((j / width) as f32 - y);
            let shade = 1.0 - depth * ((radius - distance) / 6.0 + 0.5).clamp(0.0, 1.0);
            *pixel = pixel.map(|v| v * shade);
        }
    }
    let mut h = gpu_app(&Photo {
        width,
        height,
        pixels,
        ..test_photo(Orientation::Normal)
    });
    open_retouch(&mut h);
    h.key_press(Key::V);
    h.run_steps(3);
    h.render()
        .unwrap()
        .save("target/retouch-spots.png")
        .unwrap();
    h.key_press(Key::V);
    open_section(&mut h, "Spot removal");
    h.get_by_label("Find dust").click();
    h.run_steps(2);
    wait_until(&mut h, |app| app.retouch_tool.search().is_none());
    wait_for_spots(&mut h);
    let (from, to) = (pos2(430.0, 560.0), pos2(560.0, 500.0));
    drag(&mut h, from, to, Modifiers::NONE);
    wait_for_spots(&mut h);
    h.hover_at(pos2(700.0, 420.0));
    h.run_steps(30);
    h.render().unwrap().save("target/retouch.png").unwrap();
}

/// Writes the pictures in the README and on the home page of the help to target/showcase.
/// The photos are those in docs/reference/credits.md, at most 8192 pixels wide.
/// `SAMPLES=~/Pictures/raw-power-samples NETWORKS=~/.local/share/raw-power/models cargo test
/// showcase -- --ignored`
#[test]
#[ignore]
fn showcase() {
    let (Some(samples), Some(networks)) =
        (std::env::var_os("SAMPLES"), std::env::var_os("NETWORKS"))
    else {
        println!("SAMPLES or NETWORKS not set, skipped");
        return;
    };
    let networks = PathBuf::from(networks);
    // Copies, as the edits are saved next to the photos.
    let parent = Folder::new("showcase");
    let folder = parent.0.join("Nature");
    fs::create_dir(&folder).unwrap();
    for file in fs::read_dir(samples).unwrap().flatten() {
        if file.path().is_file() {
            fs::copy(file.path(), folder.join(file.file_name())).unwrap();
        }
    }
    fs::create_dir_all("target/showcase").unwrap();
    let mut h = gpu_harness(None);
    h.set_pixels_per_point(2.0);
    h.step();
    h.set_size(SIZE);
    let ctx = h.ctx.clone();
    let app = h.state_mut();
    app.enable_smart_masks(&ctx, &networks);
    app.enable_denoise(&ctx, networks.join(denoise::MODEL_FILE), None);

    h.state_mut().library.set_grouping(Grouping::Off);
    h.state_mut().open(&ctx, folder.clone());
    wait_until(&mut h, |app| app.library.loaded_count() >= 12);
    let open = |h: &mut Harness<'_, App>, name: &str| {
        let photo = folder.join(name);
        assert!(h.state_mut().library.select_path(&photo));
        wait_until(h, |app| app.loader.as_ref().unwrap().is_complete(&photo));
        h.state_mut().tools.tab = Tab::Light;
        h.run_steps(30);
    };
    // Without the list of photos and the toolbar, which would be too small to read.
    let small = vec2(956.0, 486.0);
    let render = |h: &mut Harness<'_, App>| {
        h.run_steps(30);
        let image = h.render().unwrap();
        let is_small = image.width() == 2 * small.x as u32;
        let (x, y) = if is_small { (512, 98) } else { (0, 0) };
        let (width, height) = (image.width() - x, image.height() - y);
        let image = image::imageops::crop_imm(&image, x, y, width, height).to_image();
        image::DynamicImage::from(image).into_rgb8()
    };
    let save = |image: &image::RgbImage, name: &str| {
        let file = fs::File::create(format!("target/showcase/{name}.jpg")).unwrap();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(file, 88);
        image.write_with_encoder(encoder).unwrap();
    };
    let look_at = |h: &mut Harness<'_, App>, zoom: f32, place: [f32; 2]| {
        h.run_steps(5);
        h.state_mut().view.set_zoom(zoom);
        h.state_mut().view.move_to(place.into());
    };
    // The positions of labels are in pixels, but those of the mouse in points.
    let press = |h: &mut Harness<'_, App>, name: &str| {
        let at = h.get_by_label(name).rect().center() / 2.0;
        click(h, at);
        h.run_steps(20);
    };
    open(&mut h, "grand-canyon.jpg");
    h.state_mut().values[..8].copy_from_slice(&[0.2, 0.0, 15.0, -30.0, 35.0, 0.0, 0.0, 20.0]);
    save(&render(&mut h), "screenshot");

    open(&mut h, "san-juan-valley.jpg");
    let light = Look {
        theme: Theme::Light,
        ..Look::default()
    };
    theme::apply(&ctx, light);
    save(&render(&mut h), "interface");
    theme::apply(&ctx, Look::default());

    h.set_size(small);
    open(&mut h, "grand-canyon.jpg");
    h.state_mut().tools.search = "tone curve".to_owned();
    h.state_mut().values.curves[0] =
        Curve::from_points(&[[0.0, 0.0], [25.0, 19.0], [72.0, 80.0], [100.0, 100.0]]).unwrap();
    look_at(&mut h, 0.15, [0.65, 0.5]);
    save(&render(&mut h), "editing");

    open(&mut h, "beech-forest.jpg");
    for (wheel, values) in [[215.0, 40.0, -10.0], [40.0, 15.0, 0.0], [50.0, 45.0, 5.0]]
        .into_iter()
        .enumerate()
    {
        for (i, value) in graded(wheel, values) {
            h.state_mut().values[i] = value;
        }
    }
    h.state_mut().tools.search = "color grading".to_owned();
    look_at(&mut h, 0.23, [0.45, 0.5]);
    save(&render(&mut h), "color");

    // The original at the left, and the result at the right.
    open(&mut h, "egret.nef");
    h.state_mut().tools.search = "noise".to_owned();
    h.state_mut().values[0] = 1.0;
    look_at(&mut h, 2.0, [0.505, 0.195]);
    let mut denoised = render(&mut h);
    h.state_mut().values[DENOISE] = 100.0;
    let photo = folder.join("egret.nef");
    wait_until(&mut h, |app| {
        let photo = app.loader.as_ref().unwrap().get(&photo);
        photo.is_some_and(|photo| photo.unwrap().is_denoised(denoise::Method::Ai))
    });
    let after = render(&mut h);
    let middle = (after.width() - 2 * 256) / 2;
    for (x, y, pixel) in denoised.enumerate_pixels_mut() {
        if x.abs_diff(middle) < 2 {
            *pixel = image::Rgb([255; 3]);
        } else if x > middle {
            *pixel = *after.get_pixel(x, y);
        }
    }
    save(&denoised, "denoise");
    h.state_mut().tools.search.clear();
    h.run_steps(5);

    open(&mut h, "squirrel.jpg");
    press(&mut h, "+ Add layer");
    press(&mut h, "Subject auto-detection");
    wait_until(&mut h, |app| {
        assert_eq!(app.warning, None);
        app.layers
            .get()
            .iter()
            .any(|layer| match &layer.mask.shape {
                Shape::Brush(strokes) => strokes.iter().count() == 1,
                _ => false,
            })
    });
    look_at(&mut h, 0.21, [0.46, 0.5]);
    h.hover_at(pos2(5.0, 5.0));
    save(&render(&mut h), "selection");

    open(&mut h, "tufa.cr2");
    open_retouch(&mut h);
    open_section(&mut h, "Spot removal");
    press(&mut h, "Find dust");
    h.run_steps(2);
    wait_until(&mut h, |app| app.retouch_tool.search().is_none());
    wait_for_spots(&mut h);
    println!("{} spots", h.state().retouch.len());
    look_at(&mut h, 0.4, [0.78, 0.25]);
    h.hover_at(pos2(400.0, 470.0));
    save(&render(&mut h), "spots");
}

/// Imports a LUT that swaps red and blue, and waits until the list shows it.
fn import_lut(h: &mut Harness<'_, App>, folder: &Folder, name: &str) {
    let file = folder.0.join(format!("{name}.cube"));
    fs::write(&file, lut::tests::cube(9, |[r, g, b]| [b, g, r])).unwrap();
    let ctx = h.ctx.clone();
    h.state_mut().luts.start(&ctx, folder.0.join("luts"));
    h.state_mut().luts.import(vec![file]);
    wait_until(h, |app| {
        !app.luts.is_importing() && app.luts.names().is_some_and(|names| !names.is_empty())
    });
    h.state_mut().tools.tab = Tab::Effects;
    h.run_steps(5);
    expand(h, &["LUT"]);
}

#[test]
fn luts_are_chosen_saved_and_removed() {
    let folder = rating_folder("luts");
    let mut h = app(0.0);
    h.set_size(vec2(SIZE.x, 1300.0));
    open_photos(&mut h, &folder);
    import_lut(&mut h, &folder, "Film");
    let film = LutName::new("Film");

    // Pointing at it only shows it.
    let at = h.get_by_label("Film").rect().center();
    h.hover_at(at);
    h.run_steps(3);
    assert_eq!(h.state().shown_stack().background.lut, film);
    assert_eq!(h.state().values, raw_start());
    h.hover_at(pos2(500.0, 500.0));
    h.run_steps(3);
    assert_eq!(h.state().shown_stack().background.lut, None);

    h.get_by_label("Film").click();
    h.run_steps(5);
    assert_eq!(h.state().values.lut, film);
    assert_eq!(h.state().values[LUT_STRENGTH], 100.0);
    h.state_mut().save();
    let photo = h.state().current.clone().unwrap();
    wait_until(&mut h, |_| {
        sidecar::load(&photo).is_ok_and(|edits| edits.values.lut == film)
    });

    fs::create_dir(folder.0.join("luts/trash")).unwrap();
    h.state_mut().luts.remove(film.unwrap());
    wait_until(&mut h, |app| {
        app.luts.names().is_some_and(|names| names.is_empty())
    });
    h.run_steps(5);
    let missing = "“Film” is missing. Import it to see its look.";
    assert!(h.query_by_label(missing).is_some());
    h.get_by_label("None").click();
    h.run_steps(5);
    assert_eq!(h.state().values, raw_start());
}

#[test]
#[ignore]
fn luts_change_the_photo_and_the_export() {
    let folder = Folder::new("gpu-luts");
    let mut h = gpu_app(&test_photo(Orientation::Normal));
    let renderer = h.state().renderer.clone().unwrap();
    import_lut(&mut h, &folder, "Swap");
    let mut values = UNEDITED;
    values.set_lut(LutName::new("Swap"));
    let photo = renderer.upload(&test_photo(Orientation::Normal)).unwrap();
    let export = |values: Values| {
        let picture = renderer.export(&photo, FULL, uncropped, &values.into());
        picture.map(|picture| PARTS.map(|(x, y)| picture.pixels[y * 600 + x]))
    };
    let (before, after) = (export(UNEDITED).unwrap(), export(values).unwrap());
    let is_close = |a: [f32; 3], b: [f32; 3]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 0.004);
    for (before, after) in before.into_iter().zip(after) {
        let [r, g, b] = before;
        assert!(is_close(after, [b, g, r]), "{before:?} {after:?}");
    }
    values[LUT_STRENGTH] = 50.0;
    let half = export(values).unwrap()[0];
    assert!(is_close(
        half,
        [0, 1, 2].map(|i| (before[0][i] + after[0][i]) / 2.0)
    ));

    // On the screen, it appears once it is loaded.
    values[LUT_STRENGTH] = 100.0;
    let corners = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]];
    let red = |renderer: &Renderer| {
        let (readback, done) = renderer.read_back(&photo, corners, &values.into());
        assert!(renderer.wait(&done));
        readback.pixels()[0]
    };
    let changes = renderer.lut_changes();
    red(&renderer);
    wait_until(&mut h, |_| renderer.lut_changes() > changes);
    assert!(red(&renderer) < 20);

    // Also in the main view: the red quarter becomes blue.
    let image = |h: &mut Harness<'_, App>| {
        let image = h.render().unwrap();
        let [r, g, b, _] = image.get_pixel(450, 320).0;
        [r, g, b]
    };
    let [r, g, b] = image(&mut h);
    assert!(r > 100 && g < 20 && b < 20);
    // It is still loaded.
    h.state_mut().values = values;
    h.run_steps(3);
    assert_eq!(image(&mut h), [b, g, r]);

    values.set_lut(LutName::new("Gone"));
    assert!(export(values).unwrap_err().contains("Gone"));
}

#[test]
#[ignore]
fn grain_is_the_same_on_the_screen_and_in_files() {
    let renderer = renderer();
    let photo = renderer.upload(&grey_photo(|_, _| 0.18)).unwrap();
    let corners = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]];
    for (size, coarseness) in [
        ([600, 400], 100.0),
        ([600, 400], -50.0),
        ([3000, 2000], 0.0),
    ] {
        let mut values = UNEDITED;
        values[GRAIN] = 60.0;
        values[GRAIN_SIZE] = coarseness;
        let shown = renderer
            .picture(&photo, corners, &values.into(), size)
            .unwrap();
        let mut file = renderer
            .export(&photo, size, uncropped, &values.into())
            .unwrap();
        assert!(file.pixels.iter().all(|pixel| pixel == &file.pixels[0]));
        file.add_grain(0.6, coarseness as f32 / 100.0);
        let differences = shown.chunks_exact(4).zip(&file.pixels);
        let differences =
            differences.map(|(shown, file)| (f32::from(shown[0]) - file[0] * 255.0).abs());
        // Only by rounding.
        assert!(differences.fold(0.0, f32::max) < 1.0);
        let levels = file.pixels.iter().map(|pixel| pixel[0]);
        assert!(levels.clone().fold(0.0, f32::max) - levels.fold(1.0, f32::min) > 0.03);
    }
}

#[test]
#[ignore]
fn vignettes_have_a_size_and_softness() {
    let renderer = renderer();
    let photo = grey_photo(|_, _| 0.18);
    let at = |edits: &[(usize, f64)]| {
        let edits = [&[(11, -100.0)], edits].concat();
        let pixels = developed(&renderer, &photo, FULL, &edits);
        // From the middle to the corner.
        [0.0, 0.5, 0.9]
            .map(|part| pixels(300 + (299.0 * part) as usize, 200 + (199.0 * part) as usize)[0])
    };
    let [middle, halfway, corner] = at(&[]);
    assert!(middle > halfway && halfway > corner);
    let larger = at(&[(67, 60.0)]);
    assert!(larger[1] < halfway - 0.05 && larger[0] == middle);
    let harder = at(&[(68, -100.0)]);
    assert!(harder[1] == middle && harder[2] < corner);
}

fn click_with(h: &mut Harness<'_, App>, name: &str, modifiers: Modifiers) {
    let at = h.get_by_label(name).rect().center();
    h.input_mut().modifiers = modifiers;
    h.hover_at(at);
    h.step();
    button(h, at, true, modifiers);
    h.step();
    button(h, at, false, modifiers);
    h.input_mut().modifiers = Modifiers::NONE;
    h.run_steps(3);
}

fn selected_names(h: &Harness<'_, App>) -> Vec<String> {
    let selected = h.state().library.selected_paths();
    selected.iter().map(|path| crate::file_name(path)).collect()
}

#[test]
fn several_photos_are_selected_and_rated_together() {
    let folder = rating_folder("several");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);

    click_with(&mut h, "c.ARW", Modifiers::COMMAND);
    assert_eq!(selected_names(&h), ["a.ARW", "c.ARW"]);
    // The photo in the main view stays.
    assert_eq!(current(&h), "a.ARW");
    h.get_by_label("2 selected");
    press(&mut h, Key::Num3);
    let stars = |h: &Harness<'_, App>| -> Vec<u8> {
        let marks = h.state().library.marks().iter();
        marks.map(|mark| mark.stars).collect()
    };
    assert_eq!(stars(&h), [3, 0, 3, 0]);
    // They are still selected, for whatever comes next.
    assert_eq!(selected_names(&h).len(), 2);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(stars(&h), [0; 4]);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Y);
    h.run_steps(3);
    assert_eq!(stars(&h), [3, 0, 3, 0]);

    // Without the open one, another becomes that.
    click_with(&mut h, "b.ARW", Modifiers::COMMAND);
    click_with(&mut h, "a.ARW", Modifiers::COMMAND);
    assert_eq!(selected_names(&h), ["b.ARW", "c.ARW"]);
    assert_eq!(current(&h), "b.ARW");
    click_with(&mut h, "d.ARW", Modifiers::SHIFT);
    assert_eq!(selected_names(&h), ["b.ARW", "c.ARW", "d.ARW"]);
    // Rejected photos are hidden, and not selected any more.
    press(&mut h, Key::X);
    assert_eq!(selected_names(&h), ["a.ARW"]);

    click_with(&mut h, "a.ARW", Modifiers::NONE);
    h.key_press_modifiers(Modifiers::COMMAND, Key::Z);
    h.run_steps(3);
    assert_eq!(selected_names(&h).len(), 3);
    press(&mut h, Key::Escape);
    assert_eq!(selected_names(&h), ["b.ARW"]);
    click_with(&mut h, "c.ARW", Modifiers::COMMAND);
    press(&mut h, Key::ArrowRight);
    assert_eq!(selected_names(&h).len(), 1);
}

/// JPEGs of the same scene, with a second between them and exposures of these stops.
fn bracket_folder(name: &str, stops: &[i32]) -> Folder {
    let folder = Folder::new(name);
    for (i, stops) in stops.iter().enumerate() {
        let gain = 2.0_f32.powi(*stops);
        let pixels = (0..600 * 400).map(|i| {
            let (x, y) = ((i % 600) as f32, (i / 600) as f32);
            let waves = (x / 9.0).sin() * (y / 11.0).cos()
                + ((x + 2.0 * y) / 37.0).sin()
                + ((2.0 * x - y) / 61.0).cos();
            // Much brighter on the right.
            let light = 0.03 * (1.5 * waves + x / 100.0).exp2();
            let shown = DEFAULT_CURVE.apply((light * gain).min(1.0));
            [1.055 * shown.max(0.0031308).powf(1.0 / 2.4) - 0.055; 3]
        });
        let picture = crate::resize::Picture {
            width: 600,
            height: 400,
            pixels: pixels.collect(),
        };
        let ratio = |n, d| Some(rawler::formats::tiff::Rational { n, d });
        let metadata = rawler::decoders::RawMetadata {
            exif: rawler::exif::Exif {
                exposure_time: ratio((1000.0 * gain) as u32, 100_000),
                fnumber: ratio(8, 1),
                iso_speed_ratings: Some(100),
                ..Default::default()
            },
            make: "Test".to_owned(),
            model: "Test".to_owned(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let bytes = crate::encode::encode(&picture, Format::Jpeg, 98, false, Some(&metadata));
        let name = format!("{}.jpg", ["a", "b", "c", "d"][i]);
        fs::write(folder.0.join(name), bytes.unwrap()).unwrap();
    }
    folder
}

#[test]
fn exposures_are_merged_to_a_new_photo() {
    let folder = bracket_folder("merge", &[0, -2, 2]);
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    // Nothing to merge yet.
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    h.run_steps(3);
    assert!(h.state().merge_dialog.is_none() && h.state().merge_status.is_some());

    click_with(&mut h, "c.jpg", Modifiers::SHIFT);
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    h.run_steps(3);
    h.get_by_label("Merge 3 photos");
    // Keys are for the dialog.
    press(&mut h, Key::Num5);
    assert_eq!(h.state().library.marks()[0].stars, 0);
    let start = Instant::now();
    while h.query_by_label("1/25 s · f/8 · ISO 100").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    h.run_steps(3);
    h.get_by_label("High").click();
    h.run_steps(3);
    h.get_by_label("Create HDR photo").click();
    wait_until(&mut h, |app| app.library.photo_count() == 4);
    h.run_steps(3);
    assert_eq!(current(&h), "a-HDR.rawpower");
    assert_eq!(h.state().values[TONE_MAPPING], crate::tools::NEW_HDR);
    h.get_by_label("a-HDR.rawpower created");

    let path = folder.0.join("a-HDR.rawpower");
    let recipe = Recipe::read(&path).unwrap();
    assert_eq!(
        (recipe.photos.len(), recipe.kind),
        (3, merged::Kind::Hdr(Ghosts::High))
    );
    assert_eq!(recipe.main(&path), folder.0.join("a.jpg"));
    let photo = raw::load(&path).unwrap();
    assert_eq!(raw::size(&path), Some((600, 400)));
    // All of the light is there, also what the main photo has lost.
    for (x, y) in [(60, 100), (300, 200), (520, 300), (560, 90)] {
        let (u, v) = (x as f32, y as f32);
        let waves = (u / 9.0).sin() * (v / 11.0).cos()
            + ((u + 2.0 * v) / 37.0).sin()
            + ((2.0 * u - v) / 61.0).cos();
        let light = 0.03 * (1.5 * waves + u / 100.0).exp2();
        let wrong = (photo.pixels[y * 600 + x][1] / light).log2();
        if light < 3.0 {
            assert!(wrong.abs() < 0.12, "{x} {y}: {light} is {wrong} stops off");
        }
    }

    // Another setting, for the same file.
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    h.run_steps(3);
    let start = Instant::now();
    while h.query_by_label("1/25 s · f/8 · ISO 100").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    h.run_steps(3);
    h.get_by_label("Off").click();
    h.run_steps(3);
    h.get_by_label("Merge again").click();
    h.run_steps(3);
    wait_until(&mut h, |app| app.merging.is_none());
    assert_eq!(
        Recipe::read(&path).unwrap().kind,
        merged::Kind::Hdr(Ghosts::Off)
    );
    assert_eq!(h.state().library.photo_count(), 4);

    // Its photos are still needed.
    let photos = [folder.0.join("a.jpg"), folder.0.join("other.jpg"), path];
    let removed = photos[..2].iter().cloned().collect();
    assert_eq!(merged::still_needed(&photos, &removed), photos[..1]);
    fs::remove_file(&photos[0]).unwrap();
    assert!(raw::load(&photos[2]).err().unwrap().contains("a.jpg"));
}

/// JPEGs of the same scene, each of them sharp in another third.
fn focus_folder(name: &str) -> Folder {
    let folder = Folder::new(name);
    for (i, name) in ["a.jpg", "b.jpg", "c.jpg"].into_iter().enumerate() {
        let picture = image::RgbImage::from_fn(600, 400, |x, y| {
            // The other parts are blurred, which leaves only the large waves.
            let distance = (x as f32 / 200.0 - 0.5 - i as f32).abs();
            image::Rgb([focus_light(x, y, (2.0 - 2.0 * distance).clamp(0.0, 1.0)) as u8; 3])
        });
        picture.save(folder.0.join(name)).unwrap();
    }
    folder
}

/// Waves in many directions, so that the scene never repeats.
fn focus_light(x: u32, y: u32, sharp: f32) -> f32 {
    let waves = |count: usize, length: f32| -> f32 {
        let wave = |i: usize| {
            let (sin, cos) = (i as f32 * 2.4 + length).sin_cos();
            let along = x as f32 * cos + y as f32 * sin;
            (along * std::f32::consts::TAU / (length * 1.17_f32.powi(i as i32))).sin()
        };
        (0..count).map(wave).sum()
    };
    120.0 + 12.0 * waves(6, 50.0) + 12.0 * sharp * waves(6, 6.0)
}

#[test]
fn a_focus_stack_is_sharp_everywhere() {
    let folder = focus_folder("focus");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    click_with(&mut h, "c.jpg", Modifiers::SHIFT);
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    // The photos do not have different exposures, so this is suggested.
    let start = Instant::now();
    while h.query_by_label("Create focus stack").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    assert!(h.query_by_label("Remove ghosts").is_none());
    // The window gets its size.
    h.run_steps(3);
    h.get_by_label("Create focus stack").click();
    wait_until(&mut h, |app| app.library.photo_count() == 4);
    h.run_steps(3);
    assert_eq!(current(&h), "a-Focus.rawpower");
    assert_eq!(h.state().values, raw_start());

    let path = folder.0.join("a-Focus.rawpower");
    let recipe = Recipe::read(&path).unwrap();
    assert_eq!((recipe.photos.len(), recipe.kind), (3, merged::Kind::Focus));
    // Made again from the file, as the tests have no cache.
    let photo = raw::load(&path).unwrap();
    let error = |photo: &raw::Photo, column: usize| {
        let mut errors: Vec<f32> = (0..200 * 400)
            .map(|i| {
                let (x, y) = (200 * column + i % 200, i / 200);
                let light = photo.pixels[y * 600 + x][1];
                let light = match photo.has_curve {
                    true => light,
                    false => photo.curve.apply(light),
                };
                let shown = 1.055 * light.max(0.0031308).powf(1.0 / 2.4) - 0.055;
                (255.0 * shown - focus_light(x as u32, y as u32, 1.0)).abs()
            })
            .collect();
        *errors.select_nth_unstable_by(40_000, f32::total_cmp).1
    };
    let single = raw::load(&folder.0.join("b.jpg")).unwrap();
    let own = [error(&single, 0), error(&single, 1)];
    assert!(own[0] > 8.0 && own[1] < 4.0, "{own:?}");
    for column in 0..3 {
        let error = error(&photo, column);
        assert!(error < 4.0, "{column}: {error} {:?}", recipe.photos);
    }

    // Nothing to change, but the dialog shows the photos.
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    let start = Instant::now();
    let note = "Focus stacks have no settings to change.";
    while h.query_by_label(note).is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    press(&mut h, Key::Enter);
    assert!(h.state().merge_dialog.is_some() && h.state().merging.is_none());
    press(&mut h, Key::Escape);
    assert!(h.state().merge_dialog.is_none());
}

/// JPEGs of a night without a moon: stars that move over a ground with structures, and noise.
fn stars_folder(name: &str) -> Folder {
    let folder = Folder::new(name);
    for (i, name) in ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"]
        .into_iter()
        .enumerate()
    {
        let picture = crate::resize::Picture {
            width: 600,
            height: 400,
            pixels: (0..600 * 400)
                .map(|at| {
                    let (x, y) = (at % 600, at / 600);
                    let grain = (at * 5 + i).wrapping_mul(2_654_435_761) >> 9 & 0xff;
                    [(night_light(x, y, i) + 0.12 * (grain as f32 / 255.0 - 0.5)).max(0.0); 3]
                })
                .collect(),
        };
        let ratio = |n, d| Some(rawler::formats::tiff::Rational { n, d });
        let metadata = rawler::decoders::RawMetadata {
            exif: rawler::exif::Exif {
                exposure_time: ratio(10, 1),
                fnumber: ratio(2, 1),
                iso_speed_ratings: Some(1600),
                ..Default::default()
            },
            make: "Test".to_owned(),
            model: "Test".to_owned(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let bytes = crate::encode::encode(&picture, Format::Jpeg, 98, false, Some(&metadata));
        fs::write(folder.0.join(name), bytes.unwrap()).unwrap();
    }
    folder
}

/// As shown, without noise.
fn night_light(x: usize, y: usize, photo: usize) -> f32 {
    let (across, down) = (x as f32, y as f32);
    if down > 280.0 + 8.0 * (across / 13.0).sin() {
        let fine = (across / 1.9).sin() * (down / 2.3).sin();
        return 0.15 + 0.05 * fine + 0.04 * (across / 7.0 + (down / 9.0).sin()).sin();
    }
    // The stars move by 5 pixels to the right between the photos. One is in each square.
    let x = x as f32 + 100.0 - 5.0 * photo as f32;
    let (column, row) = ((x / 25.0) as usize, y / 25);
    let random = (column * 31 + row * 17 + 7).wrapping_mul(2_654_435_761) >> 11;
    let star = [random % 13, random / 13 % 13].map(|at| at as f32 + 6.0);
    let far = (x % 25.0 - star[0]).powi(2) + (y as f32 % 25.0 - star[1]).powi(2);
    0.3 + 0.6 * (-far / 3.0).exp()
}

#[test]
fn stars_are_merged_over_a_sharp_ground() {
    let folder = stars_folder("stars");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    click_with(&mut h, "e.jpg", Modifiers::SHIFT);
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    // Such long exposures are only possible at night.
    let start = Instant::now();
    while h.query_by_label("Create star photo").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    // The window gets its size.
    h.run_steps(3);
    h.get_by_label("Create star photo").click();
    h.run_steps(2);
    assert!(h.state().merge_dialog.is_none(), "not clicked");
    wait_until(&mut h, |app| app.library.photo_count() == 6);
    h.run_steps(3);
    assert_eq!(current(&h), "a-Stars.rawpower");
    assert_eq!(h.state().values, raw_start());

    let path = folder.0.join("a-Stars.rawpower");
    let recipe = Recipe::read(&path).unwrap();
    let kind = merged::Kind::Stars(merged::Stars::default());
    assert_eq!((recipe.photos.len(), recipe.kind), (5, kind));
    assert_eq!(recipe.main(&path), folder.0.join("c.jpg"));
    // The usual difference to the scene without noise.
    let error = |photo: &raw::Photo, rows: std::ops::Range<usize>| {
        let mut errors: Vec<f32> = (rows.start * 600..rows.end * 600)
            .filter(|i| (40..560).contains(&(i % 600)))
            .map(|i| {
                let light = photo.pixels[i][1];
                let light = match photo.has_curve {
                    true => light,
                    false => photo.curve.apply(light),
                };
                let shown = 1.055 * light.max(0.0031308).powf(1.0 / 2.4) - 0.055;
                (shown - night_light(i % 600, i / 600, 2)).abs()
            })
            .collect();
        let half = errors.len() / 2;
        *errors.select_nth_unstable_by(half, f32::total_cmp).1
    };
    let single = raw::load(&folder.0.join("c.jpg")).unwrap();
    let merged = raw::load(&path).unwrap();
    for rows in [10..260, 300..390] {
        let [before, after] = [&single, &merged].map(|photo| error(photo, rows.clone()));
        assert!(after < 0.6 * before, "{rows:?}: {before} {after}");
    }

    // Let the ground move with the stars.
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    let start = Instant::now();
    while h.query_by_label("Sharp ground").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    h.run_steps(3);
    h.get_by_label("Sharp ground").click();
    h.run_steps(3);
    h.get_by_label("Merge again").click();
    h.run_steps(3);
    wait_until(&mut h, |app| app.merging.is_none());
    let merged::Kind::Stars(stars) = Recipe::read(&path).unwrap().kind else {
        panic!("another kind");
    };
    assert!(!stars.sharp_ground && stars.remove_satellites);
    let blurred = raw::load(&path).unwrap();
    let errors = [&merged, &blurred].map(|photo| error(photo, 300..390));
    assert!(errors[1] > 1.5 * errors[0], "{errors:?}");
}

/// JPEGs of the same scene, each of them 220 pixels further to the right.
fn panorama_folder(name: &str) -> Folder {
    let folder = Folder::new(name);
    for (i, name) in ["a.jpg", "b.jpg", "c.jpg"].into_iter().enumerate() {
        let picture = image::RgbImage::from_fn(600, 400, |x, y| {
            image::Rgb([spotted_light(x + 220 * i as u32, y) as u8; 3])
        });
        picture.save(folder.0.join(name)).unwrap();
    }
    folder
}

/// Spots of several sizes at random places, which never repeat.
fn spotted_light(x: u32, y: u32) -> f32 {
    let spots = |size: u32| -> f32 {
        let corner = |x: u32, y: u32| {
            let n = (x.wrapping_mul(374_761_393) ^ y.wrapping_mul(668_265_263)).wrapping_add(size);
            let n = (n ^ (n >> 13)).wrapping_mul(1_274_126_177);
            ((n ^ (n >> 16)) & 0xff) as f32 / 255.0 - 0.5
        };
        let (left, top) = (x / size, y / size);
        let [u, v] = [x, y].map(|at| (at % size) as f32 / size as f32);
        let row = |y: u32| corner(left, y) * (1.0 - u) + corner(left + 1, y) * u;
        row(top) * (1.0 - v) + row(top + 1) * v
    };
    120.0 + 70.0 * spots(67) + 70.0 * spots(23) + 50.0 * spots(9)
}

#[test]
fn photos_side_by_side_become_a_panorama() {
    let folder = panorama_folder("panorama");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    click_with(&mut h, "c.jpg", Modifiers::SHIFT);
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    // Suggested, as the photos show different parts.
    let start = Instant::now();
    while h.query_by_label("Create panorama").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    // The window gets its size.
    h.run_steps(3);
    h.get_by_label("Create panorama").click();
    wait_until(&mut h, |app| app.library.photo_count() == 4);
    h.run_steps(3);
    assert_eq!(current(&h), "a-Panorama.rawpower");
    assert_eq!(h.state().values, raw_start());

    let path = folder.0.join("a-Panorama.rawpower");
    let recipe = Recipe::read(&path).unwrap();
    let kind = merged::Kind::Panorama(merged::Panorama::default());
    assert_eq!((recipe.photos.len(), recipe.kind), (3, kind));
    // The photos are flat, so their view may be a bit narrower at the ends.
    let photo = raw::load(&path).unwrap();
    assert_eq!(raw::size(&path), Some((photo.width, photo.height)));
    assert!((960..1060).contains(&photo.width), "{}", photo.width);
    assert!((370..=400).contains(&photo.height), "{}", photo.height);
    let row = &photo.pixels[photo.width * photo.height / 2..][..photo.width];
    assert!(row.iter().all(|pixel| pixel[1] > 0.0));
    let info = crate::info::read(&path);
    let resolution = format!("{} × {}", photo.width, photo.height);
    let shown = info.file.iter().find(|(name, _)| *name == "Resolution");
    assert!(shown.unwrap().1.starts_with(&resolution), "{shown:?}");

    // The shape that was chosen, but with everything that the photos show.
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    let start = Instant::now();
    while h.query_by_label("Crop the borders").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    h.run_steps(3);
    h.get_by_label("Crop the borders").click();
    h.run_steps(3);
    h.get_by_label("Flat").click();
    h.run_steps(3);
    h.get_by_label("Merge again").click();
    h.run_steps(3);
    wait_until(&mut h, |app| app.merging.is_none());
    let recipe = Recipe::read(&path).unwrap();
    let kind = merged::Kind::Panorama(merged::Panorama {
        projection: raw_power_merge::Projection::Flat,
        crop: false,
    });
    assert_eq!(recipe.kind, kind);
    let (width, height) = raw::size(&path).unwrap();
    assert!(width >= photo.width && height >= photo.height);
    assert!(width * height > photo.width * photo.height);
}

#[test]
fn photos_of_other_scenes_are_not_merged() {
    let folder = bracket_folder("no-merge", &[0]);
    let photo = |name: &str| folder.0.join(name);
    let create = |photos: &[PathBuf]| {
        merged::create(photos, merged::Kind::Hdr(Ghosts::Low), &|_| true)
            .unwrap_err()
            .to_lowercase()
    };
    assert!(create(&[photo("a.jpg")]).contains("at least two"));
    fs::write(photo("b.ARW"), fake_raw([40, 40, 200], 1)).unwrap();
    assert!(create(&[photo("a.jpg"), photo("b.ARW")]).contains("raw photos and jpegs"));
    let blue = image::RgbImage::from_pixel(600, 400, image::Rgb([40, 40, 200]));
    blue.save(photo("c.jpg")).unwrap();
    assert!(create(&[photo("a.jpg"), photo("c.jpg")]).contains("exposure"));
    let error = merged::create(
        &[photo("a.jpg"), photo("c.jpg")],
        merged::Kind::Focus,
        &|_| true,
    );
    assert!(error.unwrap_err().contains("not show the same"));
    let stars = merged::Kind::Stars(merged::Stars::default());
    let error = merged::create(&[photo("a.jpg"), photo("c.jpg")], stars, &|_| true);
    assert!(error.unwrap_err().contains("the same stars"));
    let panorama = merged::Kind::Panorama(merged::Panorama::default());
    let error = merged::create(&[photo("a.jpg"), photo("c.jpg")], panorama, &|_| true);
    assert!(error.unwrap_err().contains("do not overlap"));
    assert_eq!(fs::read_dir(&folder.0).unwrap().count(), 3);
}

#[test]
#[ignore]
fn tone_mapping_brings_bright_and_dark_areas_together() {
    let renderer = renderer();
    // From very dark on the left to four stops above white on the right, in steps.
    let light = |x: usize| 0.18 * ((x / 100) as f32 * 2.6 - 6.5).exp2();
    let photo = grey_photo(|x, _| light(x));
    let at = |edits: &[(usize, f64)]| {
        let picture = developed(&renderer, &photo, FULL, edits);
        [0, 1, 2, 3, 4, 5].map(|step| picture(step * 100 + 50, 200)[0])
    };
    let (before, half) = (at(&[]), at(&[(TONE_MAPPING, 50.0)]));
    let full = at(&[(TONE_MAPPING, 100.0)]);
    for step in 0..6 {
        if step < 2 {
            assert!(
                before[step] < half[step] && half[step] < full[step],
                "{before:?} {full:?}"
            );
        } else if step > 2 {
            assert!(full[step] < before[step], "{before:?} {full:?}");
        }
        assert!(step == 0 || full[step] > full[step - 1], "{full:?}");
    }
    assert!(
        before[5] > 0.99 && before[5] - before[4] < 0.03,
        "{before:?}"
    );
    assert!(full[5] - full[4] > 0.04, "{full:?}");
    // Without the strength, the details do nothing.
    assert_eq!(at(&[(TONE_DETAIL, 100.0)]), before);
}

/// JPEGs with the time of their exposure, named from a to e. `light` gets the column, the row and the
/// number of the photo.
fn series_folder(
    name: &str,
    seconds: [u32; 2],
    light: impl Fn(f32, f32, usize) -> [f32; 3],
) -> Folder {
    let folder = Folder::new(name);
    for (i, name) in ["a.jpg", "b.jpg", "c.jpg", "d.jpg", "e.jpg"]
        .into_iter()
        .enumerate()
    {
        let pixels = (0..600 * 400).map(|at| {
            light((at % 600) as f32, (at / 600) as f32, i).map(|v| {
                let shown = DEFAULT_CURVE.apply(v.min(1.0));
                1.055 * shown.max(0.0031308).powf(1.0 / 2.4) - 0.055
            })
        });
        let picture = crate::resize::Picture {
            width: 600,
            height: 400,
            pixels: pixels.collect(),
        };
        let ratio = |[n, d]: [u32; 2]| Some(rawler::formats::tiff::Rational { n, d });
        let metadata = rawler::decoders::RawMetadata {
            exif: rawler::exif::Exif {
                exposure_time: ratio(seconds),
                fnumber: ratio([8, 1]),
                iso_speed_ratings: Some(100),
                ..Default::default()
            },
            make: "Test".to_owned(),
            model: "Test".to_owned(),
            lens: None,
            unique_image_id: None,
            rating: None,
        };
        let bytes = crate::encode::encode(&picture, Format::Jpeg, 98, false, Some(&metadata));
        fs::write(folder.0.join(name), bytes.unwrap()).unwrap();
    }
    folder
}

/// A wall, and somebody in front of it who is somewhere else in each photo.
fn street_folder(name: &str) -> Folder {
    series_folder(name, [1, 100], |x, y, photo| {
        let left = 40.0 + 110.0 * photo as f32;
        match (left..left + 60.0).contains(&x) && (150.0..330.0).contains(&y) {
            true => [0.5, 0.02, 0.02],
            false => [street_light(x, y); 3],
        }
    })
}

fn street_light(x: f32, y: f32) -> f32 {
    0.12 + 0.03 * ((x / 9.0).sin() * (y / 11.0).cos() + ((x + 2.0 * y) / 37.0).sin())
}

/// A burst of light at night, somewhere else in each photo.
fn fireworks_folder(name: &str) -> Folder {
    series_folder(name, [4, 1], |x, y, photo| {
        let far = (x - firework(photo)).hypot(y - 120.0);
        let mut color = [0.004, 0.004, 0.006];
        color[photo % 3] += 0.6 * (1.0 - far / 45.0).max(0.0);
        color
    })
}

fn firework(photo: usize) -> f32 {
    80.0 + 110.0 * photo as f32
}

/// The linear light of a photo of `series_folder`.
fn light_at(photo: &raw::Photo, x: f32, y: f32) -> [f32; 3] {
    assert!(!photo.has_curve);
    photo.pixels[y as usize * photo.width + x as usize]
}

fn open_merge_dialog(h: &mut Harness<'_, App>, button: &str) {
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    let start = Instant::now();
    while h.query_by_label(button).is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "no {button}");
        h.step();
    }
    wait_until(h, |app| {
        let dialog = app.merge_dialog.as_ref().unwrap();
        dialog.is_preview_complete()
    });
    // The window gets its size.
    h.run_steps(3);
}

fn choose_photo(h: &mut Harness<'_, App>, name: &str) {
    h.get_by_role_and_label(eframe::egui::accesskit::Role::CheckBox, name)
        .click();
    h.run_steps(2);
}

#[test]
fn people_are_removed_from_a_scene() {
    let folder = street_folder("empty-scene");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    click_with(&mut h, "e.jpg", Modifiers::SHIFT);
    // This is suggested.
    open_merge_dialog(&mut h, "Create empty scene");
    h.get_by_label_contains("5 of 5 photos used");
    choose_photo(&mut h, "b.jpg");
    h.get_by_label_contains("4 of 5 photos used");
    h.get_by_label("Create empty scene").click();
    wait_until(&mut h, |app| app.library.photo_count() == 6);
    h.run_steps(3);
    assert_eq!(current(&h), "a-Empty.rawpower");

    let path = folder.0.join("a-Empty.rawpower");
    let recipe = Recipe::read(&path).unwrap();
    assert_eq!((recipe.count(), recipe.photos.len()), (4, 5));
    let is_empty = || {
        let photo = raw::load(&path).unwrap();
        for i in 0..5 {
            let (x, y) = (70.0 + 110.0 * i as f32, 240.0);
            let [r, g, _] = light_at(&photo, x, y);
            let wanted = street_light(x, y);
            assert!(
                (r - wanted).abs() < 0.01 && (g - wanted).abs() < 0.01,
                "{i}: {r} {g}"
            );
        }
    };
    is_empty();

    // Bring the photo back, and leave out others. Two are not enough.
    open_merge_dialog(&mut h, "Merge again");
    h.get_by_label_contains("4 of 5 photos used");
    for name in ["b.jpg", "a.jpg", "c.jpg", "d.jpg"] {
        choose_photo(&mut h, name);
    }
    h.get_by_label_contains("2 of 5 photos used");
    press(&mut h, Key::Enter);
    assert!(h.state().merge_dialog.is_some());
    choose_photo(&mut h, "a.jpg");
    h.get_by_label("Merge again").click();
    h.run_steps(3);
    wait_until(&mut h, |app| app.merging.is_none());
    let recipe = Recipe::read(&path).unwrap();
    let used = recipe.photos.iter().filter(|part| part.is_used);
    let mut used: Vec<_> = used.map(|part| part.name.as_str()).collect();
    used.sort();
    assert_eq!(used, ["a.jpg", "b.jpg", "e.jpg"]);
    is_empty();
    // All of them are needed to change it again.
    let removed = [folder.0.join("c.jpg")].into_iter().collect();
    assert_eq!(merged::still_needed(&[path], &removed).len(), 1);
}

#[test]
fn fireworks_are_brought_together() {
    let folder = fireworks_folder("fireworks");
    let mut h = app(0.0);
    open_photos(&mut h, &folder);
    click_with(&mut h, "e.jpg", Modifiers::SHIFT);
    open_merge_dialog(&mut h, "Create light trails");
    choose_photo(&mut h, "d.jpg");
    h.get_by_label("Add up").click();
    h.run_steps(2);
    h.get_by_label("Create light trails").click();
    wait_until(&mut h, |app| app.library.photo_count() == 6);
    h.run_steps(3);
    assert_eq!(current(&h), "a-Lights.rawpower");
    let path = folder.0.join("a-Lights.rawpower");
    let recipe = Recipe::read(&path).unwrap();
    let kind = merged::Kind::Lights(raw_power_merge::Overlap::Sum);
    assert_eq!((recipe.kind, recipe.count()), (kind, 4));
    let photo = raw::load(&path).unwrap();
    for i in 0..5 {
        let light = light_at(&photo, firework(i), 120.0)[i % 3];
        match i {
            3 => assert!(light < 0.02, "{light}"),
            _ => assert!((light - 0.6).abs() < 0.05, "{i}: {light}"),
        }
    }
    let [_, sky, _] = light_at(&photo, 300.0, 350.0);
    assert!((sky - 0.004).abs() < 0.002, "{sky}");
}

/// Writes pictures of the dialog with photos that change to target, and the merged photo.
/// `MERGE_FOLDER=photos cargo test merge_preview_screenshot -- --ignored`
#[test]
#[ignore]
fn merge_preview_screenshot() {
    merged::set_cache(Some("target/merged-cache".into()));
    let mut h = gpu_harness(None);
    let own = fireworks_folder("preview-screenshot");
    // Copies, as the new photo will be next to them.
    if let Some(folder) = std::env::var_os("MERGE_FOLDER") {
        for file in fs::read_dir(&own.0).unwrap().flatten() {
            fs::remove_file(file.path()).unwrap();
        }
        for file in fs::read_dir(folder).unwrap().flatten() {
            if crate::library::is_raw(&file.path()) {
                fs::copy(file.path(), own.0.join(file.file_name())).unwrap();
            }
        }
    }
    open_photos(&mut h, &own);
    let count = h.state().library.photo_count();
    let files = fs::read_dir(&own.0).unwrap().flatten();
    let last = files
        .map(|file| file.file_name().into_string().unwrap())
        .max();
    click_with(&mut h, &last.unwrap(), Modifiers::SHIFT);
    let start = Instant::now();
    open_merge_dialog(&mut h, "Create light trails");
    println!("preview after {:.1?}", start.elapsed());
    h.run_steps(20);
    h.render()
        .unwrap()
        .save("target/merge-preview-lights.png")
        .unwrap();
    h.get_by_label("Empty scene").click();
    h.run_steps(2);
    wait_until(&mut h, |app| {
        app.merge_dialog.as_ref().unwrap().is_preview_complete()
    });
    h.run_steps(20);
    h.render()
        .unwrap()
        .save("target/merge-preview-empty.png")
        .unwrap();
    h.get_by_label("Light trails").click();
    h.run_steps(5);
    let start = Instant::now();
    h.get_by_label("Create light trails").click();
    wait_until(&mut h, |app| app.library.photo_count() == count + 1);
    println!("merged after {:.1?}", start.elapsed());
    wait_until(&mut h, |app| {
        let loader = app.loader.as_ref().unwrap();
        loader.is_complete(app.current.as_ref().unwrap())
    });
    h.run_steps(20);
    h.render()
        .unwrap()
        .save("target/merged-lights.png")
        .unwrap();
}

/// Writes a merged photo with more and more tone mapping to target.
/// `MERGED_FILE=photo.rawpower cargo test tone_mapping_of_a_real_photo -- --ignored`
#[test]
#[ignore]
fn tone_mapping_of_a_real_photo() {
    let Some(path) = std::env::var_os("MERGED_FILE").map(PathBuf::from) else {
        println!("MERGED_FILE not set, skipped");
        return;
    };
    // Merging takes long without the optimizations of a release.
    merged::set_cache(Some("target/merged-cache".into()));
    let renderer = renderer();
    let photo = renderer.upload(&raw::load(&path).unwrap()).unwrap();
    let size = photo.size() * (1000.0 / photo.size().max_elem());
    let size = [size.x as u32, size.y as u32];
    let corners = [[0.0, 0.0, 1.0], [1.0, 0.0, 1.0], [0.0, 1.0, 1.0]];
    let mut sheet = image::RgbaImage::new(2 * size[0], 2 * size[1]);
    for (i, (strength, detail)) in [(0.0, 0.0), (50.0, 0.0), (75.0, 0.0), (100.0, 60.0)]
        .into_iter()
        .enumerate()
    {
        let mut values = UNEDITED;
        values[TONE_MAPPING] = strength;
        values[TONE_DETAIL] = detail;
        let picture = renderer
            .picture(&photo, corners, &values.into(), size)
            .unwrap();
        let picture = image::RgbaImage::from_raw(size[0], size[1], picture).unwrap();
        let (x, y) = (i as u32 % 2 * size[0], i as u32 / 2 * size[1]);
        image::imageops::replace(&mut sheet, &picture, x.into(), y.into());
    }
    let name = path.file_stem().unwrap().to_string_lossy().into_owned();
    sheet.save(format!("target/tones-{name}.png")).unwrap();
    // Two parts in full size, where moving leaves would show.
    let part = vec2(900.0, 700.0) / photo.size();
    let mut values = UNEDITED;
    values[TONE_MAPPING] = crate::tools::NEW_HDR;
    let mut sheet = image::RgbaImage::new(1800, 700);
    for (i, [x, y]) in [[0.45, 0.08], [0.55, 0.45]].into_iter().enumerate() {
        let corners = [[x, y, 1.0], [x + part.x, y, 1.0], [x, y + part.y, 1.0]];
        let picture = renderer.picture(&photo, corners, &values.into(), [900, 700]);
        let picture = image::RgbaImage::from_raw(900, 700, picture.unwrap()).unwrap();
        image::imageops::replace(&mut sheet, &picture, 900 * i as i64, 0);
    }
    sheet.save(format!("target/tones-{name}-full.png")).unwrap();
}

/// Writes pictures of the dialog and of a merged photo to target.
#[test]
#[ignore]
fn merge_screenshot() {
    let folder = bracket_folder("merge-screenshot", &[0, -2, 2]);
    let mut h = gpu_harness(None);
    open_photos(&mut h, &folder);
    click_with(&mut h, "c.jpg", Modifiers::SHIFT);
    h.key_press_modifiers(Modifiers::COMMAND, Key::M);
    let start = Instant::now();
    while h.query_by_label("1/25 s · f/8 · ISO 100").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20));
        h.step();
    }
    h.run_steps(20);
    h.render().unwrap().save("target/merge-dialog.png").unwrap();
    h.get_by_label("Stars").click();
    h.run_steps(20);
    let picture = h.render().unwrap();
    picture.save("target/merge-dialog-stars.png").unwrap();
    h.get_by_label("Panorama").click();
    h.run_steps(20);
    let picture = h.render().unwrap();
    picture.save("target/merge-dialog-panorama.png").unwrap();
    h.get_by_label("HDR").click();
    h.run_steps(5);
    h.get_by_label("Create HDR photo").click();
    wait_until(&mut h, |app| app.library.photo_count() == 4);
    wait_until(&mut h, |app| {
        let loader = app.loader.as_ref().unwrap();
        app.library.loaded_count() == 4 && loader.is_complete(app.current.as_ref().unwrap())
    });
    h.run_steps(20);
    h.render().unwrap().save("target/merged.png").unwrap();
}
