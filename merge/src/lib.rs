//! Aligns photos of the same scene, and merges them: different exposures into one with all of the
//! light, a different focus into one that is sharp, stars into one with less noise, photos side by
//! side into a panorama, and photos from a tripod into one without what moves, or with all lights.
//!
//! A crate of its own, so that it is optimized while developing the app, too.

mod align;
mod focus;
mod hdr;
mod lens;
mod panorama;
mod points;
mod scene;
mod sky;
mod stars;
mod turn;

pub use align::{Alignment, Matrix, Outline, align, apply, inverse, multiply};
pub use focus::{FocusMerger, HotPixels, Sharpness, prepare, repair, sharpest};
pub use hdr::{Exposure, Merger, Summary, ghosts, stops_between};
pub use lens::{Glass, View};
pub use panorama::{Camera, Canvas, Projection, SmallCopy, Stitcher, find_seams};
pub use points::Points;
pub use scene::{Background, Overlap, Patches, SceneMerger, find_background, find_lights, stands_still};
pub use sky::{Sky, Small, StarMerger, faults};
pub use stars::{Movement, Place, find_stars, follow_stars};
pub use turn::{Turns, find_turns};

pub const IDENTITY: Matrix = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
