//! Motor 2D de renderização de tiles (`256×256` RGBA), composição de camadas
//! (seed + deltas ao vivo), câmera com pan/zoom e cache LRU em memória.

pub mod cache;
pub mod camera;
pub mod tile;

pub use cache::TileCache;
pub use camera::Camera;
pub use tile::{compose_tile, delta_color_rgba, TileBuffer, TileKey, TILE_SIDE};
