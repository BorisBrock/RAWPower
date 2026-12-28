//! Stores the edits of a photo in a small JSON file next to it.
//!
//! `photo.ARW` gets `photo.ARW.rawpower.json`. The photo is never changed.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    thread::{self, JoinHandle},
};

use eframe::egui::Context;
use serde_json::{Map, Value, json};

use crate::tools::{TOOLS, Values};

/// Increase when saved values change their meaning, and convert old ones.
const VERSION: u64 = 1;

fn sidecar(photo: &Path) -> PathBuf {
    let mut name = photo.as_os_str().to_owned();
    name.push(".rawpower.json");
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

pub fn load(photo: &Path) -> Result<Values, String> {
    let content = match read(&sidecar(photo)) {
        Ok(Existing::Valid(content)) => content,
        Ok(Existing::Missing) => return Ok(Values::default()),
        Ok(Existing::Broken) => return Err("The file with the saved edits is damaged".to_owned()),
        Ok(Existing::Newer) => return Err(NEWER.to_owned()),
        Err(error) => return Err(format!("Could not load the edits: {error}")),
    };
    let edits = content.get("edits");
    Ok(std::array::from_fn(|i| {
        edits
            .and_then(|edits| edits.get(TOOLS[i].key())?.as_f64())
            .map_or(0.0, |value| TOOLS[i].clamp(value))
    }))
}

fn save(photo: &Path, values: &Values) -> Result<(), String> {
    let file = sidecar(photo);
    let failed = |error: io::Error| format!("Could not save the edits: {error}");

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
            Map::new()
        }
    };
    let mut edits = match content.remove("edits") {
        Some(Value::Object(edits)) => edits,
        _ => Map::new(),
    };
    for (tool, value) in TOOLS.iter().zip(values) {
        if *value == 0.0 {
            edits.remove(&tool.key());
        } else {
            edits.insert(tool.key(), json!(value));
        }
    }
    content.remove("version");
    if edits.is_empty() && content.is_empty() {
        return match fs::remove_file(&file) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(failed(error)),
            _ => Ok(()),
        };
    }
    content.insert("version".to_owned(), json!(VERSION));
    content.insert("edits".to_owned(), Value::Object(edits));
    write(&file, &format!("{:#}\n", Value::Object(content))).map_err(failed)
}

/// Replaces the file in one step, so that a crash cannot leave half of it.
fn write(file: &Path, text: &str) -> io::Result<()> {
    let mut temporary = file.as_os_str().to_owned();
    temporary.push(".tmp");
    let result = File::create(&temporary)
        .and_then(|mut output| {
            output.write_all(text.as_bytes())?;
            output.sync_all()
        })
        .and_then(|()| fs::rename(&temporary, file));
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}

type SaveResult = (PathBuf, Result<(), String>);

/// Saves on a background thread, in order. Dropping it waits for the rest.
pub struct Saver {
    jobs: Option<mpsc::Sender<(PathBuf, Values)>>,
    results: mpsc::Receiver<SaveResult>,
    thread: Option<JoinHandle<()>>,
}

impl Saver {
    pub fn new(ctx: &Context) -> Self {
        let (jobs, receiver) = mpsc::channel::<(PathBuf, Values)>();
        let (sender, results) = mpsc::channel();
        let ctx = ctx.clone();
        let thread = thread::spawn(move || {
            for (photo, values) in receiver {
                let result = save(&photo, &values);
                // Nobody listens any more while the app is closing.
                let _ = sender.send((photo, result));
                ctx.request_repaint();
            }
        });
        Self {
            jobs: Some(jobs),
            results,
            thread: Some(thread),
        }
    }

    pub fn save(&self, photo: PathBuf, values: Values) {
        if let Some(jobs) = &self.jobs {
            // Cannot fail: the thread runs until `jobs` is dropped.
            let _ = jobs.send((photo, values));
        }
    }

    pub fn result(&self) -> Option<SaveResult> {
        self.results.try_recv().ok()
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

    /// Runs a test with the path of a photo in an empty temporary folder.
    fn with_photo(name: &str, test: impl FnOnce(&Path)) {
        let id = std::process::id();
        let folder = std::env::temp_dir().join(format!("raw-power-{name}-{id}"));
        fs::create_dir_all(&folder).unwrap();
        test(&folder.join("a.ARW"));
        fs::remove_dir_all(&folder).unwrap();
    }

    fn values(exposure: f64, contrast: f64) -> Values {
        let mut values = Values::default();
        values[0] = exposure;
        values[2] = contrast;
        values
    }

    #[test]
    fn saves_only_edits_and_removes_the_file_without_any() {
        with_photo("save", |photo| {
            save(photo, &values(0.4, -25.0)).unwrap();
            let text = fs::read_to_string(sidecar(photo)).unwrap();
            let expected = json!({"version": 1, "edits": {"exposure": 0.4, "contrast": -25.0}});
            assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), expected);
            assert_eq!(load(photo).unwrap(), values(0.4, -25.0));
            save(photo, &Values::default()).unwrap();
            assert_eq!(fs::read_dir(photo.parent().unwrap()).unwrap().count(), 0);
            assert_eq!(load(photo).unwrap(), Values::default());
        });
    }

    #[test]
    fn unknown_entries_survive_and_bad_values_are_limited() {
        with_photo("unknown", |photo| {
            let text = r#"{"version": 1, "note": "x",
                "edits": {"exposure": 99, "contrast": "?", "crop": [1, 2]}}"#;
            fs::write(sidecar(photo), text).unwrap();
            assert_eq!(load(photo).unwrap(), values(5.0, 0.0));
            save(photo, &Values::default()).unwrap();
            let text = fs::read_to_string(sidecar(photo)).unwrap();
            let expected = json!({"version": 1, "note": "x", "edits": {"crop": [1, 2]}});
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
