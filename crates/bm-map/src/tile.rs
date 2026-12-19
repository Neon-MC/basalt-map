//! Buffers de tile `256×256` RGBA e composição das camadas seed + deltas.

use bm_core::{BlockDelta, Dimension, Seed, TilePos, TILE_BLOCKS};
use bm_worldgen::WorldGenerator;

/// Largura e altura de um tile em pixels (`256`, 1 pixel por bloco no zoom base).
pub const TILE_SIDE: usize = TILE_BLOCKS as usize;

/// Chave única de identificação de um tile renderizado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    /// Seed do mundo.
    pub seed: Seed,
    /// Dimensão do tile.
    pub dimension: Dimension,
    /// Coordenada discreta do tile.
    pub pos: TilePos,
}

impl TileKey {
    /// Cria uma nova chave de tile.
    pub const fn new(seed: Seed, dimension: Dimension, pos: TilePos) -> Self {
        Self {
            seed,
            dimension,
            pos,
        }
    }
}

/// Buffer RGBA cru de `256×256` pixels (`262_144` bytes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TileBuffer {
    pixels: Vec<u8>,
}

impl TileBuffer {
    /// Cria um tile preenchido com uma cor RGBA empacotada (`0xRRGGBBAA`).
    pub fn filled(rgba: u32) -> Self {
        let [r, g, b, a] = rgba.to_be_bytes();
        let mut pixels = Vec::with_capacity(TILE_SIDE * TILE_SIDE * 4);
        for _ in 0..(TILE_SIDE * TILE_SIDE) {
            pixels.extend_from_slice(&[r, g, b, a]);
        }
        Self { pixels }
    }

    /// Define a cor de um pixel `(x, y)` dentro de `0..256`.
    pub fn set_pixel(&mut self, x: usize, y: usize, rgba: u32) {
        if x >= TILE_SIDE || y >= TILE_SIDE {
            return;
        }
        let offset = (y * TILE_SIDE + x) * 4;
        let bytes = rgba.to_be_bytes();
        self.pixels[offset..offset + 4].copy_from_slice(&bytes);
    }

    /// Lê a cor de um pixel `(x, y)` como `0xRRGGBBAA`.
    pub fn get_pixel(&self, x: usize, y: usize) -> Option<u32> {
        if x >= TILE_SIDE || y >= TILE_SIDE {
            return None;
        }
        let offset = (y * TILE_SIDE + x) * 4;
        Some(u32::from_be_bytes([
            self.pixels[offset],
            self.pixels[offset + 1],
            self.pixels[offset + 2],
            self.pixels[offset + 3],
        ]))
    }

    /// Constrói um `TileBuffer` a partir de bytes RGBA crus validando o tamanho.
    pub fn from_raw(pixels: Vec<u8>) -> Option<Self> {
        (pixels.len() == TILE_SIDE * TILE_SIDE * 4).then_some(Self { pixels })
    }

    /// Acesso somente-leitura aos bytes RGBA (pronto para envio a `slint::SharedPixelBuffer`).
    pub fn as_bytes(&self) -> &[u8] {
        &self.pixels
    }
}

/// Mapeamento inicial de cor para blocos recebidos em `BlockDelta`.
///
/// Nas próximas fases será substituído por uma paleta completa gerada das texturas Bedrock.
pub fn delta_color_rgba(block_id: &str) -> u32 {
    match block_id {
        "minecraft:water" | "minecraft:flowing_water" => 0x2F66_D6FF,
        "minecraft:lava" | "minecraft:flowing_lava" => 0xE05E_1BFF,
        "minecraft:stone_bricks" | "minecraft:cobblestone" => 0x8A8E_94FF,
        "minecraft:oak_planks" | "minecraft:spruce_planks" => 0xA87C_4BFF,
        "minecraft:glass" => 0xD8EE_FFFF,
        _ => 0xE8B9_48FF, // destaque temporário para construções desconhecidas
    }
}

/// Compõe um tile combinando a camada base da seed com os deltas pertencentes ao tile.
pub fn compose_tile(
    generator: &dyn WorldGenerator,
    key: TileKey,
    deltas: &[BlockDelta],
) -> TileBuffer {
    let (origin_x, origin_z) = key.pos.origin_block();
    let mut buffer = TileBuffer::filled(0x0000_00FF);

    for lz in 0..TILE_SIDE {
        let wz = origin_z + lz as i32;
        for lx in 0..TILE_SIDE {
            let wx = origin_x + lx as i32;
            let sample = generator.sample_surface(key.seed, key.dimension, wx, wz);
            buffer.set_pixel(lx, lz, sample.base_color_rgba);
        }
    }

    for delta in deltas {
        if delta.dimension == key.dimension && delta.pos.tile() == key.pos {
            let (lx, lz) = delta.pos.tile_local();
            buffer.set_pixel(lx, lz, delta_color_rgba(&delta.block_id));
        }
    }

    buffer
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::BlockPos;
    use bm_worldgen::PlaceholderWorldGenerator;

    #[test]
    fn delta_overrides_seed_terrain_pixel() {
        let key = TileKey::new(Seed(7), Dimension::Overworld, TilePos::new(0, 0));
        let delta = BlockDelta {
            dimension: Dimension::Overworld,
            pos: BlockPos::new(12, 70, 34),
            block_id: "minecraft:stone_bricks".to_string(),
            updated_at_ms: 100,
        };
        let tile = compose_tile(&PlaceholderWorldGenerator, key, &[delta]);
        assert_eq!(tile.get_pixel(12, 34), Some(0x8A8E_94FF));
    }
}
