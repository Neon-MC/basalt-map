//! Vanilla Bedrock world generation.
//!
//! A Rust port of [helix-bedrock/worldgen](https://github.com/helix-bedrock/worldgen),
//! licensed GPL-3.0 as the original is. Output depends on exact arithmetic: maths stays in
//! `f32`, integer overflow wraps, and random draws happen in the original order.
//!
//! So some lints stay off: `!(a < b)` keeps the original's NaN behaviour, literals are the
//! original's exact constants, signatures follow the original's functions, and a manual
//! `max`/`min` on floats lets NaN through where `clamp` would not.
#![allow(
    clippy::neg_cmp_op_on_partial_ord,
    clippy::approx_constant,
    clippy::too_many_arguments,
    clippy::manual_clamp
)]

pub mod biome;
pub mod blocks;
mod cache;
mod cpu;
pub mod end;
pub mod generator;
pub mod nether;
pub mod noise;
pub mod overworld;
mod packed;
pub mod rand;
pub mod structure;
pub mod timing;
pub mod vfs;

pub use cache::on_wait;
pub use cpu::{Simd, simd};
