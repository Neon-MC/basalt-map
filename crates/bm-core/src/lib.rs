//! Tipos de domínio puros do `basalt-map`.
//!
//! Esta crate não depende de I/O, rede, interface gráfica ou APIs de plataforma.
//! Ela define as coordenadas, dimensões, seeds, deltas de bloco, jogadores,
//! waypoints e erros compartilhados por todo o workspace.

pub mod coords;
pub mod dimension;
pub mod error;
pub mod model;

pub use coords::{BlockPos, ChunkPos, TilePos, CHUNK_SIZE, TILE_CHUNKS, TILE_BLOCKS};
pub use dimension::Dimension;
pub use error::{CoreError, Result};
pub use model::{BlockDelta, MapLayer, PlayerState, Seed, Waypoint};
