//! Folders on network shares.
//!
//! Windows opens `\\server\share` like any folder. On Linux, `smb://server/share` is only an
//! address. GNOME shows it as a folder in `gvfs`, but only while the share is connected. So shares
//! are saved by their address, and connected when they are needed.

use std::path::{Path, PathBuf};

/// Where GNOME shows shares, for this user.
fn mounts() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    Some(PathBuf::from(std::env::var_os("XDG_RUNTIME_DIR")?).join("gvfs"))
}

/// The folder for something the user has typed: a path, or the address of a share. `None` if it is
/// neither. The folder may not exist.
pub fn parse(text: &str) -> Option<PathBuf> {
    parse_in(text, mounts().as_deref())
}

fn parse_in(text: &str, mounts: Option<&Path>) -> Option<PathBuf> {
    let text = text.trim();
    let is_windows_path = text.starts_with(r"\\");
    let rest = match text.get(..6) {
        Some(start) if start.eq_ignore_ascii_case("smb://") => text[6..].to_owned(),
        _ if is_windows_path && !cfg!(windows) => text[2..].replace('\\', "/"),
        _ => {
            let path = PathBuf::from(text);
            return path.is_absolute().then_some(path);
        }
    };
    let parts: Option<Vec<String>> = (rest.split('/').filter(|part| !part.is_empty()))
        // The address of a web page may have spaces as "%20", a path of Windows does not.
        .map(|part| match is_windows_path {
            true => Some(part.to_owned()),
            false => decode(part),
        })
        .collect();
    let parts = parts?;
    let [server, share, folders @ ..] = parts.as_slice() else {
        return None;
    };
    if parts.iter().any(|part| part == ".." || part == ".") {
        return None;
    }
    let (user, server) = match server.split_once('@') {
        Some((user, server)) => (Some(user), server),
        None => (None, server.as_str()),
    };
    let is_bad = |part: &str| part.is_empty() || part.contains([',', '=', '/', '\\', ':']);
    if is_bad(server) || is_bad(share) || user.is_some_and(is_bad) {
        return None;
    }
    let root = if cfg!(windows) {
        PathBuf::from(format!(r"\\{server}\{share}\"))
    } else if cfg!(target_os = "macos") {
        Path::new("/Volumes").join(share)
    } else {
        // GNOME ignores upper and lower case here as well.
        let mut name = format!(
            "smb-share:server={},share={}",
            server.to_lowercase(),
            share.to_lowercase()
        );
        if let Some(user) = user {
            name += &format!(",user={user}");
        }
        mounts?.join(name)
    };
    Some(folders.iter().fold(root, |path, folder| path.join(folder)))
}

/// Replaces "%20" and the like.
fn decode(text: &str) -> Option<String> {
    let mut bytes = Vec::new();
    let mut rest = text.as_bytes();
    while let [first, after @ ..] = rest {
        rest = after;
        // A lone "%" stays as it is.
        let digits = (after.get(..2)).and_then(|digits| std::str::from_utf8(digits).ok());
        let byte = digits
            .filter(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit()))
            .and_then(|digits| u8::from_str_radix(digits, 16).ok());
        match byte {
            Some(byte) if *first == b'%' => {
                bytes.push(byte);
                rest = &after[2..];
            }
            _ => bytes.push(*first),
        }
    }
    String::from_utf8(bytes)
        .ok()
        .filter(|text| !text.contains(['/', '\0']))
}

/// A share that GNOME can connect.
struct Share {
    /// Of the share itself, without folders in it.
    address: String,
    server: String,
    name: String,
    /// The folder where it appears.
    root: PathBuf,
    /// The folders inside.
    inside: PathBuf,
}

fn share_in(path: &Path, mounts: Option<&Path>) -> Option<Share> {
    let mounts = mounts?;
    let mut parts = path.strip_prefix(mounts).ok()?.components();
    let mount = parts.next()?.as_os_str().to_str()?;
    let mut values = [None; 3];
    for entry in mount.strip_prefix("smb-share:")?.split(',') {
        let (key, value) = entry.split_once('=')?;
        // Anything else would be missing in the address.
        values[["server", "share", "user"].iter().position(|k| *k == key)?] = Some(value);
    }
    let [Some(server), Some(name), user] = values else {
        return None;
    };
    let user = user.map_or(String::new(), |user| format!("{user}@"));
    Some(Share {
        address: format!("smb://{user}{server}/{name}"),
        server: server.to_owned(),
        name: name.to_owned(),
        root: mounts.join(mount),
        inside: parts.as_path().to_owned(),
    })
}

fn share(path: &Path) -> Option<Share> {
    share_in(path, mounts().as_deref())
}

/// How the user knows this folder: the address if it is on a share, or else the path.
pub fn display(path: &Path) -> String {
    display_in(path, mounts().as_deref())
}

fn display_in(path: &Path, mounts: Option<&Path>) -> String {
    match share_in(path, mounts) {
        Some(share) if share.inside.as_os_str().is_empty() => share.address,
        Some(share) => {
            // Could be mistaken for the start of "%20" and the like.
            let inside = share.inside.display().to_string().replace('%', "%25");
            format!("{}/{inside}", share.address)
        }
        None => path.display().to_string(),
    }
}

/// A short name for a folder.
pub fn name(path: &Path) -> String {
    match share(path) {
        Some(share) if share.inside.as_os_str().is_empty() => {
            format!("{} on {}", share.name, share.server)
        }
        _ => crate::file_name(path),
    }
}

/// Whether looking at this folder can take long, as it is on another computer.
pub fn is_remote(path: &Path) -> bool {
    mounts().is_some_and(|mounts| path.starts_with(mounts))
        || cfg!(windows) && path.as_os_str().as_encoded_bytes().starts_with(br"\\")
}

/// Whether this folder comes and goes, with a share or a disk.
pub fn is_connected_on_demand(path: &Path) -> bool {
    let places = ["/run/media", "/media", "/mnt", "/Volumes"];
    is_remote(path) || cfg!(unix) && places.iter().any(|place| path.starts_with(place))
}

/// Connects the share of this folder if it is on one that is not connected. Can take long.
#[cfg(target_os = "linux")]
pub fn connect(path: &Path) -> Result<(), String> {
    use std::{
        collections::HashMap,
        process::{Command, Stdio},
        sync::{Mutex, PoisonError},
        thread,
        time::{Duration, Instant},
    };

    /// How long it may take.
    const PATIENCE: Duration = Duration::from_secs(20);
    /// Several folders of a share are often opened at once, and all would have to wait.
    const TRY_AGAIN: Duration = Duration::from_secs(5);
    static FAILED: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

    let Some(share) = share(path) else {
        return Ok(());
    };
    if share.root.is_dir() {
        return Ok(());
    }
    // Also lets only one thread connect at a time.
    let mut failed = FAILED.lock().unwrap_or_else(PoisonError::into_inner);
    let failed = failed.get_or_insert_default();
    if share.root.is_dir() {
        return Ok(());
    }
    let error = format!(
        "Could not connect to {}. Is it switched on? If it needs a password, open it once in \
         your file manager",
        share.address
    );
    if (failed.get(&share.address)).is_some_and(|time| time.elapsed() < TRY_AGAIN) {
        return Err(error);
    }
    // Without an input, it fails instead of asking for a password that nobody could enter.
    let command = Command::new("gio")
        .args(["mount", &share.address])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn();
    if let Ok(mut command) = command {
        let start = Instant::now();
        while matches!(command.try_wait(), Ok(None)) {
            if start.elapsed() > PATIENCE {
                let _ = command.kill();
                let _ = command.wait();
                break;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
    if share.root.is_dir() {
        failed.remove(&share.address);
        return Ok(());
    }
    failed.insert(share.address, Instant::now());
    Err(error)
}

/// The system does it.
#[cfg(not(target_os = "linux"))]
pub fn connect(_path: &Path) -> Result<(), String> {
    Ok(())
}

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    const MOUNTS: &str = "/run/user/1000/gvfs";

    fn parse(text: &str) -> Option<String> {
        let path = parse_in(text, Some(Path::new(MOUNTS)))?;
        Some(path.to_str().unwrap().to_owned())
    }

    #[test]
    fn addresses_become_folders_and_back() {
        let display = |path: &str| display_in(Path::new(path), Some(Path::new(MOUNTS)));
        let root = format!("{MOUNTS}/smb-share:server=nas.local,share=photos");
        for (typed, path, shown) in [
            (
                "smb://nas.local/photos",
                root.clone(),
                "smb://nas.local/photos",
            ),
            (
                " SMB://NAS.local/Photos/RAW/ ",
                format!("{root}/RAW"),
                "smb://nas.local/photos/RAW",
            ),
            (
                "smb://nas.local/photos/My%20trip/100% März",
                format!("{root}/My trip/100% März"),
                "smb://nas.local/photos/My trip/100%25 März",
            ),
            (
                r"\\nas.local\photos\RAW",
                format!("{root}/RAW"),
                "smb://nas.local/photos/RAW",
            ),
            (
                "smb://me@nas.local/photos",
                format!("{root},user=me"),
                "smb://me@nas.local/photos",
            ),
            (
                "/home/me/Pictures",
                "/home/me/Pictures".to_owned(),
                "/home/me/Pictures",
            ),
        ] {
            assert_eq!(parse(typed).as_ref(), Some(&path), "{typed}");
            assert_eq!(display(&path), shown);
            assert_eq!(parse(shown).as_ref(), Some(&path), "{shown}");
        }
    }

    #[test]
    fn nonsense_is_no_folder() {
        for text in [
            "",
            "Pictures",
            "smb://",
            "smb://nas",
            "smb://nas/a/../b",
            "smb://nas/a%2Fb",
            "smb://nas,share=x/photos",
            "https://example.org/photos",
        ] {
            assert_eq!(parse(text), None, "{text}");
        }
        assert_eq!(parse_in("smb://nas/photos", None), None);
    }
}
