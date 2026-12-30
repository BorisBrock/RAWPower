//! Aligns photos of the same scene, and merges different exposures into one with all of the
//! light.
//!
//! A crate of its own, so that it is optimized while developing the app, too.

mod align;
mod hdr;

pub use align::{Alignment, Matrix, Outline, align, apply, multiply};
pub use hdr::{Exposure, Merger, Summary, ghosts, stops_between};

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
