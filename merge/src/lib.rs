//! Aligns photos of the same scene, and merges them: different exposures into one with all of the
//! light, a different focus into one that is sharp, and stars into one with less noise.
//!
//! A crate of its own, so that it is optimized while developing the app, too.

mod align;
mod focus;
mod hdr;
mod sky;
mod stars;

pub use align::{Alignment, Matrix, Outline, align, apply, inverse, multiply};
pub use focus::{FocusMerger, HotPixels, Sharpness, prepare, repair, sharpest};
pub use hdr::{Exposure, Merger, Summary, ghosts, stops_between};
pub use sky::{Sky, Small, StarMerger, faults};
pub use stars::{Movement, Place, find_stars, follow_stars};

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
