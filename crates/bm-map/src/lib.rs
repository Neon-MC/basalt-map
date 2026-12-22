//! Motor 2D de renderização de tiles (`256×256` RGBA), composição de camadas
//! (seed + deltas ao vivo), câmera com pan/zoom, fila prioritária e cache LRU.

pub mod cache;
pub mod camera;
pub mod overlay;
pub mod prefetch;
pub mod queue;
pub mod tile;
pub mod viewport;

pub use cache::TileCache;
pub use camera::{Camera, PinchAnchor};
pub use overlay::{compose_overlay, OverlayFrame};
pub use prefetch::prefetch_ring;
pub use queue::TileRequestQueue;
pub use tile::{compose_tile, delta_color_rgba, TileBuffer, TileKey, TILE_SIDE};
pub use viewport::{compose_viewport, recommended_cache_capacity, visible_tiles, ViewportFrame};
