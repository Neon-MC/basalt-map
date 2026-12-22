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

/// Applies a bounded northwest-facing relief shade while preserving alpha.
fn shade_terrain(rgba: u32, height: i16, northwest_height: i16) -> u32 {
    let [r, g, b, _] = rgba.to_be_bytes();
    let factor = match northwest_height.cmp(&height) {
        std::cmp::Ordering::Greater => 0.78,
        std::cmp::Ordering::Less => 1.18,
        std::cmp::Ordering::Equal => 1.0,
    };
    let shade = |channel: u8| ((channel as f32 * factor).round() as u8).clamp(1, 254);
    u32::from_be_bytes([shade(r), shade(g), shade(b), 255])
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
            let northwest = generator.sample_surface(key.seed, key.dimension, wx - 1, wz - 1);
            buffer.set_pixel(
                lx,
                lz,
                shade_terrain(sample.base_color_rgba, sample.height, northwest.height),
            );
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
    use bm_worldgen::{PlaceholderWorldGenerator, SurfaceSample};

    struct ControlledHeightGenerator {
        northwest_height: i16,
    }

    impl WorldGenerator for ControlledHeightGenerator {
        fn sample_surface(
            &self,
            _seed: Seed,
            _dimension: Dimension,
            x: i32,
            z: i32,
        ) -> SurfaceSample {
            SurfaceSample {
                biome_id: 0,
                height: if (x, z) == (9, 9) {
                    self.northwest_height
                } else {
                    64
                },
                base_color_rgba: 0x80_80_80_7F,
            }
        }
    }

    #[test]
    fn northwest_height_shades_base_color_and_preserves_opaque_alpha() {
        let key = TileKey::new(Seed(7), Dimension::Overworld, TilePos::new(0, 0));
        let shadowed = compose_tile(
            &ControlledHeightGenerator {
                northwest_height: 80,
            },
            key,
            &[],
        );
        let lit = compose_tile(
            &ControlledHeightGenerator {
                northwest_height: 48,
            },
            key,
            &[],
        );

        let shadowed_pixel = shadowed.get_pixel(10, 10).unwrap();
        let lit_pixel = lit.get_pixel(10, 10).unwrap();
        assert!(shadowed_pixel < lit_pixel);
        assert_eq!(shadowed_pixel & 0xFF, 255);
        assert_eq!(lit_pixel & 0xFF, 255);
        assert_ne!(shadowed_pixel >> 8, 0);
        assert_ne!(lit_pixel >> 8, 0xFF_FFFF);
    }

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
