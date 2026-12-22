//! Turns climate values into terrain shape.

mod shape;
mod spline;

pub use shape::{Shape, peaks_valleys};
pub use spline::Point;
