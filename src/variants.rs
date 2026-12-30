//! Variants of a photo: the same pixels with other edits.
//!
//! A variant has no file with pixels, only one with edits. The first variant of `photo.ARW` has the
//! path `photo.ARW.variant-1`, so its edits are in `photo.ARW.variant-1.rawpower.json`. What reads
//! the pixels has to open `original` instead.

use std::{
    borrow::Cow,
    path::{Path, PathBuf},
};

const ENDING: &str = "variant-";

/// The number of a variant, from 1 on. `None` for the photo itself.
pub fn number(photo: &Path) -> Option<u32> {
    let digits = photo.extension()?.to_str()?.strip_prefix(ENDING)?;
    // No other spelling, or there would be two paths for the same file.
    let number: u32 = digits.parse().ok()?;
    (number > 0 && number.to_string() == digits).then_some(number)
}

/// The file with the pixels, which is the photo itself if it is not a variant.
pub fn original(photo: &Path) -> Cow<'_, Path> {
    match number(photo) {
        Some(_) => photo.with_extension("").into(),
        None => photo.into(),
    }
}

/// The path of a variant. `original` is the photo itself.
pub fn path(original: &Path, number: u32) -> PathBuf {
    let mut path = original.as_os_str().to_owned();
    path.push(format!(".{ENDING}{number}"));
    path.into()
}

/// The variant that a file has the edits of, if it is one.
pub fn from_sidecar(file: &Path) -> Option<PathBuf> {
    if file.extension()? != "json" {
        return None;
    }
    let file = file.with_extension("");
    if file.extension()? != "rawpower" {
        return None;
    }
    let photo = file.with_extension("");
    number(&photo).map(|_| photo)
}

pub fn label(number: u32) -> String {
    format!("Variant {number}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sidecar::{objects_file, sidecar};

    #[test]
    fn variants_know_their_photo() {
        for photo in ["/photos/a.b.ARW", "a-HDR.rawpower", "a"] {
            let photo = Path::new(photo);
            assert_eq!((number(photo), original(photo)), (None, photo.into()));
            assert_eq!(from_sidecar(&sidecar(photo)), None);
            let variant = path(photo, 12);
            assert_eq!(number(&variant), Some(12));
            assert_eq!(original(&variant), photo);
            assert_eq!(from_sidecar(&sidecar(&variant)), Some(variant.clone()));
            assert_eq!(from_sidecar(&objects_file(&variant)), None);
        }
        for other in ["a.ARW.variant-0", "a.ARW.variant-01", "a.ARW.variant-+1"] {
            assert_eq!(number(Path::new(other)), None, "{other}");
        }
    }
}
