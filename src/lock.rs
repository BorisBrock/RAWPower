//! Keeps the app and an AI agent from changing edits at the same time.
//!
//! The app has the edits in memory, so it would not notice those of an agent, and could overwrite
//! them. While it is open, it shares a lock on an empty file. The server for agents takes the same
//! lock for a moment whenever it saves something, and so cannot while the app is open. The system
//! removes locks when a process ends, even after a crash.

use std::{
    fs::{self, File, TryLockError},
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// Another server may be saving just now, but that never takes long.
const PATIENCE: Duration = Duration::from_millis(500);

fn open(file: &Path) -> Option<File> {
    fs::create_dir_all(file.parent()?).ok()?;
    let mut options = File::options();
    options.create(true).truncate(false).write(true).read(true);
    options.open(file).ok()
}

/// For the app: held until the result is dropped. Without a lock, only the protection is missing.
pub fn hold(file: &Path) -> Option<File> {
    let file = open(file)?;
    file.lock_shared().ok()?;
    Some(file)
}

/// For the server: runs `save` while the app cannot start.
pub fn while_closed<T>(file: &Path, save: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    let start = Instant::now();
    let lock = open(file);
    while let Some(lock) = &lock {
        match lock.try_lock() {
            Err(TryLockError::WouldBlock) if start.elapsed() < PATIENCE => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(TryLockError::WouldBlock) => {
                return Err(
                    "Raw Power is open, and does not notice changes from outside. \
                            Nothing was saved. Ask the user to close the window, then try again."
                        .to_owned(),
                );
            }
            // Some file systems have no locks.
            Ok(()) | Err(TryLockError::Error(_)) => break,
        }
    }
    save()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_cannot_save_while_the_app_is_open() {
        let folder = std::env::temp_dir().join(format!("raw-power-lock-{}", std::process::id()));
        let file = folder.join("app.lock");
        assert_eq!(while_closed(&file, || Ok(1)), Ok(1));
        // Two windows.
        let (first, second) = (hold(&file).unwrap(), hold(&file).unwrap());
        drop(first);
        assert!(while_closed(&file, || Ok(1)).is_err());
        drop(second);
        assert_eq!(while_closed(&file, || Ok(1)), Ok(1));
        fs::remove_dir_all(&folder).unwrap();
    }
}
