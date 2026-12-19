//! Conversões matemáticas seguras entre blocos, chunks e tiles (inclusive coordenadas negativas).

use serde::{Deserialize, Serialize};

/// Tamanho de um lado de chunk em blocos (`16`).
pub const CHUNK_SIZE: i32 = 16;

/// Quantidade de chunks por lado de tile no zoom base (`16` -> `256` blocos).
pub const TILE_CHUNKS: i32 = 16;

/// Tamanho de um lado de tile em blocos no zoom base (`256`).
pub const TILE_BLOCKS: i32 = CHUNK_SIZE * TILE_CHUNKS;

/// Posição discreta de um bloco no espaço do mundo.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BlockPos {
    /// Coordenada X do bloco.
    pub x: i32,
    /// Coordenada Y (altura) do bloco.
    pub y: i32,
    /// Coordenada Z do bloco.
    pub z: i32,
}

impl BlockPos {
    /// Cria uma nova posição de bloco.
    pub const fn new(x: i32, y: i32, z: i32) -> Self {
        Self { x, y, z }
    }

    /// Converte para a coordenada do chunk que contém este bloco.
    pub const fn chunk(self) -> ChunkPos {
        ChunkPos {
            x: self.x.div_euclid(CHUNK_SIZE),
            z: self.z.div_euclid(CHUNK_SIZE),
        }
    }

    /// Deslocamento local `(0..16, 0..16)` dentro do chunk.
    pub const fn chunk_local(self) -> (usize, usize) {
        (
            self.x.rem_euclid(CHUNK_SIZE) as usize,
            self.z.rem_euclid(CHUNK_SIZE) as usize,
        )
    }

    /// Converte para a coordenada do tile base que contém este bloco.
    pub const fn tile(self) -> TilePos {
        TilePos {
            x: self.x.div_euclid(TILE_BLOCKS),
            z: self.z.div_euclid(TILE_BLOCKS),
        }
    }

    /// Deslocamento local `(0..256, 0..256)` dentro do tile base.
    pub const fn tile_local(self) -> (usize, usize) {
        (
            self.x.rem_euclid(TILE_BLOCKS) as usize,
            self.z.rem_euclid(TILE_BLOCKS) as usize,
        )
    }
}

/// Coordenada discreta de um chunk (`16×16` blocos).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct ChunkPos {
    /// Índice X do chunk.
    pub x: i32,
    /// Índice Z do chunk.
    pub z: i32,
}

impl ChunkPos {
    /// Cria uma nova coordenada de chunk.
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// Converte para o tile base que contém este chunk.
    pub const fn tile(self) -> TilePos {
        TilePos {
            x: self.x.div_euclid(TILE_CHUNKS),
            z: self.z.div_euclid(TILE_CHUNKS),
        }
    }
}

/// Coordenada discreta de um tile de mapa (`256×256` blocos no zoom base).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct TilePos {
    /// Índice X do tile.
    pub x: i32,
    /// Índice Z do tile.
    pub z: i32,
}

impl TilePos {
    /// Cria uma nova coordenada de tile.
    pub const fn new(x: i32, z: i32) -> Self {
        Self { x, z }
    }

    /// Bloco mínimo `(x, z)` (canto noroeste) coberto por este tile.
    pub const fn origin_block(self) -> (i32, i32) {
        (self.x * TILE_BLOCKS, self.z * TILE_BLOCKS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn negative_block_coordinates_use_euclidean_division() {
        let p = BlockPos::new(-1, 64, -17);
        assert_eq!(p.chunk(), ChunkPos::new(-1, -2));
        assert_eq!(p.chunk_local(), (15, 15));
        assert_eq!(p.tile(), TilePos::new(-1, -1));
        assert_eq!(p.tile_local(), (255, 239));
    }

    #[test]
    fn tile_origin_matches_zero_local_offset() {
        let tile = TilePos::new(3, -2);
        let (x, z) = tile.origin_block();
        let origin = BlockPos::new(x, 0, z);
        assert_eq!(origin.tile(), tile);
        assert_eq!(origin.tile_local(), (0, 0));
    }
}
