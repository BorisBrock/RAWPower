//! Aligns photos of the same scene, and merges different exposures into one with all of the
//! light.
//!
//! A crate of its own, so that it is optimized while developing the app, too.

mod align;
mod focus;
mod hdr;

pub use align::{Alignment, Matrix, Outline, align, apply, inverse, multiply};
pub use focus::{FocusMerger, HotPixels, Sharpness, prepare, repair, sharpest};
pub use hdr::{Exposure, Merger, Summary, ghosts, stops_between};

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
