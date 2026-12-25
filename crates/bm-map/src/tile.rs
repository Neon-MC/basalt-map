//! Buffers de tile `256×256` RGBA e composição das camadas seed + deltas.

use bm_core::{BlockDelta, Dimension, Seed, TilePos, TILE_BLOCKS};
use bm_worldgen::{SurfaceSample, WorldGenerator};

/// Largura e altura de um tile em pixels (`256`, 1 pixel por bloco no zoom base).
pub const TILE_SIDE: usize = TILE_BLOCKS as usize;

/// Nível de escala mais grosso suportado.
///
/// No nível `0` cada tile cobre `256` blocos (`1` bloco por pixel); cada nível
/// seguinte dobra a área coberta (`512`, `1024`, `2048` blocos por lado).
pub const MAX_TILE_LEVEL: u8 = 3;

/// Quantidade de blocos por lado de um tile no nível de escala informado
/// (`256 << level`, limitado a [`MAX_TILE_LEVEL`]).
pub const fn tile_span_blocks(level: u8) -> i32 {
    let level = if level > MAX_TILE_LEVEL {
        MAX_TILE_LEVEL
    } else {
        level
    };
    TILE_BLOCKS << level
}

/// Fator em relação à grade base no nível informado (`1 << level`): quantos
/// tiles de nível `0` cabem por lado de um tile desse nível.
pub const fn tile_base_factor(level: u8) -> i32 {
    let level = if level > MAX_TILE_LEVEL {
        MAX_TILE_LEVEL
    } else {
        level
    };
    1 << level
}

/// Chave única de identificação de um tile renderizado.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TileKey {
    /// Seed do mundo.
    pub seed: Seed,
    /// Dimensão do tile.
    pub dimension: Dimension,
    /// Coordenada discreta do tile na grade do nível `level`.
    pub pos: TilePos,
    /// Nível de escala (`0` = 256 blocos por tile; até [`MAX_TILE_LEVEL`]).
    pub level: u8,
}

impl TileKey {
    /// Cria uma nova chave de tile no nível base (`level = 0`).
    pub const fn new(seed: Seed, dimension: Dimension, pos: TilePos) -> Self {
        Self {
            seed,
            dimension,
            pos,
            level: 0,
        }
    }

    /// Cria uma chave de tile no nível de escala informado (limitado a
    /// [`MAX_TILE_LEVEL`]).
    pub const fn with_level(seed: Seed, dimension: Dimension, pos: TilePos, level: u8) -> Self {
        let level = if level > MAX_TILE_LEVEL {
            MAX_TILE_LEVEL
        } else {
            level
        };
        Self {
            seed,
            dimension,
            pos,
            level,
        }
    }

    /// Quantidade de blocos por lado do tile neste nível (`256 << level`).
    pub const fn blocks_per_side(&self) -> i32 {
        tile_span_blocks(self.level)
    }

    /// Fator em relação à grade base (`1 << level`).
    pub const fn base_factor(&self) -> i32 {
        tile_base_factor(self.level)
    }

    /// Bloco mínimo `(x, z)` (canto noroeste) coberto por este tile neste nível.
    pub const fn origin_block(&self) -> (i32, i32) {
        let span = self.blocks_per_side();
        (self.pos.x * span, self.pos.z * span)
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

/// Lado de uma célula de amostragem em blocos.
const CELL_BLOCKS: usize = 4;

/// Compõe um tile combinando a camada base da seed com os deltas pertencentes ao tile.
///
/// No nível `0` a base é amostrada numa grade de células 4×4 (com uma célula
/// extra a noroeste para o sombreamento) e cada célula pinta um bloco de 4×4
/// pixels. No nível `1` a mesma célula pinta 2×2 pixels e no nível `2` pinta um
/// pixel; acima disso cada pixel amostra uma célula espaçada por `2^(level-2)`
/// células. Os deltas continuam sendo aplicados na resolução de 1 bloco,
/// projetados para o pixel correspondente no nível do tile.
pub fn compose_tile(
    generator: &dyn WorldGenerator,
    key: TileKey,
    deltas: &[BlockDelta],
) -> TileBuffer {
    let level = usize::from(key.level.min(MAX_TILE_LEVEL));
    let pixel_blocks = 1usize << level;
    let (origin_x, origin_z) = key.origin_block();
    let origin_cell_x = origin_x.div_euclid(CELL_BLOCKS as i32);
    let origin_cell_z = origin_z.div_euclid(CELL_BLOCKS as i32);
    let mut buffer = TileBuffer::filled(0x0000_00FF);

    if level <= 2 {
        // Células de 4 blocos; cada célula pinta `pixels_per_cell` pixels por lado.
        let cells_per_side = (TILE_SIDE * pixel_blocks) / CELL_BLOCKS;
        let sample_side = cells_per_side + 1;
        let mut cells = Vec::with_capacity(sample_side * sample_side);
        for gz in 0..sample_side {
            let cell_z = origin_cell_z + gz as i32 - 1;
            for gx in 0..sample_side {
                let cell_x = origin_cell_x + gx as i32 - 1;
                cells.push(generator.sample_surface_cell(key.seed, key.dimension, cell_x, cell_z));
            }
        }

        let cell_at = |row: usize, col: usize| -> SurfaceSample { cells[row * sample_side + col] };
        let pixels_per_cell = CELL_BLOCKS / pixel_blocks;
        for lz in 0..TILE_SIDE {
            let cz = lz / pixels_per_cell;
            let nw_cz = if lz % pixels_per_cell == 0 {
                cz
            } else {
                cz + 1
            };
            for lx in 0..TILE_SIDE {
                let cx = lx / pixels_per_cell;
                let sample = cell_at(cz + 1, cx + 1);
                let nw_cx = if lx % pixels_per_cell == 0 {
                    cx
                } else {
                    cx + 1
                };
                let northwest = cell_at(nw_cz, nw_cx);
                buffer.set_pixel(
                    lx,
                    lz,
                    shade_terrain(sample.base_color_rgba, sample.height, northwest.height),
                );
            }
        }
    } else {
        // Níveis >= 3: uma amostra por pixel, saltando células conforme o pixel.
        let stride = pixel_blocks / CELL_BLOCKS;
        let sample_side = TILE_SIDE + 1;
        let mut cells = Vec::with_capacity(sample_side * sample_side);
        for gz in 0..sample_side {
            let cell_z = origin_cell_z + (gz as i32 - 1) * stride as i32;
            for gx in 0..sample_side {
                let cell_x = origin_cell_x + (gx as i32 - 1) * stride as i32;
                cells.push(generator.sample_surface_cell(key.seed, key.dimension, cell_x, cell_z));
            }
        }

        let cell_at = |row: usize, col: usize| -> SurfaceSample { cells[row * sample_side + col] };
        for lz in 0..TILE_SIDE {
            for lx in 0..TILE_SIDE {
                let sample = cell_at(lz + 1, lx + 1);
                let northwest = cell_at(lz, lx);
                buffer.set_pixel(
                    lx,
                    lz,
                    shade_terrain(sample.base_color_rgba, sample.height, northwest.height),
                );
            }
        }
    }

    let span = i64::from(key.blocks_per_side());
    let pixel_step = i64::from(key.base_factor());
    for delta in deltas {
        if delta.dimension != key.dimension {
            continue;
        }
        let dx = i64::from(delta.pos.x) - i64::from(origin_x);
        let dz = i64::from(delta.pos.z) - i64::from(origin_z);
        if !(0..span).contains(&dx) || !(0..span).contains(&dz) {
            continue;
        }
        let lx = (dx / pixel_step) as usize;
        let lz = (dz / pixel_step) as usize;
        buffer.set_pixel(lx, lz, delta_color_rgba(&delta.block_id));
    }

    buffer
}

#[cfg(test)]
mod tests {
    use super::*;
    use bm_core::BlockPos;
    use bm_worldgen::PlaceholderWorldGenerator;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
                height: if (x, z) == (4, 4) {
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

        let shadowed_pixel = shadowed.get_pixel(8, 8).unwrap();
        let lit_pixel = lit.get_pixel(8, 8).unwrap();
        assert!(shadowed_pixel < lit_pixel);
        assert_eq!(shadowed_pixel & 0xFF, 255);
        assert_eq!(lit_pixel & 0xFF, 255);
        assert_ne!(shadowed_pixel >> 8, 0);
        assert_ne!(lit_pixel >> 8, 0xFF_FFFF);
    }

    struct GridCountingGenerator {
        cells: AtomicUsize,
        blocks: AtomicUsize,
    }

    impl WorldGenerator for GridCountingGenerator {
        fn sample_surface(
            &self,
            _seed: Seed,
            _dimension: Dimension,
            _x: i32,
            _z: i32,
        ) -> SurfaceSample {
            self.blocks.fetch_add(1, Ordering::Relaxed);
            panic!("compose_tile não deve amostrar bloco a bloco no caminho do mapa");
        }

        fn sample_surface_cell(
            &self,
            _seed: Seed,
            _dimension: Dimension,
            _cell_x: i32,
            _cell_z: i32,
        ) -> SurfaceSample {
            self.cells.fetch_add(1, Ordering::Relaxed);
            SurfaceSample {
                biome_id: 1,
                height: 64,
                base_color_rgba: 0x4080_40FF,
            }
        }
    }

    #[test]
    fn compose_tile_samples_one_65_by_65_cell_grid() {
        let key = TileKey::new(Seed(7), Dimension::Overworld, TilePos::new(0, 0));
        let generator = GridCountingGenerator {
            cells: AtomicUsize::new(0),
            blocks: AtomicUsize::new(0),
        };
        let tile = compose_tile(&generator, key, &[]);
        assert_eq!(generator.cells.load(Ordering::Relaxed), 65 * 65);
        assert_eq!(generator.blocks.load(Ordering::Relaxed), 0);
        assert_eq!(tile.get_pixel(0, 0), Some(0x4080_40FF));
        assert_eq!(tile.get_pixel(255, 255), Some(0x4080_40FF));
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

    #[test]
    fn tile_key_level_scales_span_origin_and_factor() {
        let base = TileKey::new(Seed(7), Dimension::Overworld, TilePos::new(-1, 2));
        assert_eq!(base.blocks_per_side(), 256);
        assert_eq!(base.origin_block(), (-256, 512));

        let coarse = TileKey::with_level(Seed(7), Dimension::Overworld, TilePos::new(-1, 2), 2);
        assert_eq!(coarse.blocks_per_side(), 1024);
        assert_eq!(coarse.origin_block(), (-1024, 2048));
        assert_eq!(coarse.base_factor(), 4);
        assert_ne!(base, coarse);

        let clamped = TileKey::with_level(Seed(7), Dimension::Overworld, TilePos::new(0, 0), 99);
        assert_eq!(clamped.level, MAX_TILE_LEVEL);
        assert_eq!(clamped.blocks_per_side(), tile_span_blocks(MAX_TILE_LEVEL));
    }

    #[test]
    fn level_one_and_two_sample_full_4_block_grids() {
        for (level, side) in [(1u8, 129usize), (2u8, 257usize)] {
            let key = TileKey::with_level(Seed(7), Dimension::Overworld, TilePos::new(0, 0), level);
            let generator = GridCountingGenerator {
                cells: AtomicUsize::new(0),
                blocks: AtomicUsize::new(0),
            };
            let tile = compose_tile(&generator, key, &[]);
            assert_eq!(generator.cells.load(Ordering::Relaxed), side * side);
            assert_eq!(generator.blocks.load(Ordering::Relaxed), 0);
            assert_eq!(tile.get_pixel(0, 0), Some(0x4080_40FF));
            assert_eq!(tile.get_pixel(255, 255), Some(0x4080_40FF));
        }
    }

    #[test]
    fn coarse_levels_cap_sampling_at_257_cells() {
        let key = TileKey::with_level(Seed(7), Dimension::Overworld, TilePos::new(0, 0), 3);
        let generator = GridCountingGenerator {
            cells: AtomicUsize::new(0),
            blocks: AtomicUsize::new(0),
        };
        let tile = compose_tile(&generator, key, &[]);
        assert_eq!(generator.cells.load(Ordering::Relaxed), 257 * 257);
        assert_eq!(generator.blocks.load(Ordering::Relaxed), 0);
        assert_eq!(tile.get_pixel(255, 255), Some(0x4080_40FF));
    }

    #[test]
    fn delta_lands_in_scaled_pixel_at_coarse_level() {
        let key = TileKey::with_level(Seed(7), Dimension::Overworld, TilePos::new(0, 0), 1);
        let inside = BlockDelta {
            dimension: Dimension::Overworld,
            pos: BlockPos::new(300, 70, 260),
            block_id: "minecraft:stone_bricks".to_string(),
            updated_at_ms: 100,
        };
        let outside = BlockDelta {
            dimension: Dimension::Overworld,
            pos: BlockPos::new(512, 70, 0),
            block_id: "minecraft:stone_bricks".to_string(),
            updated_at_ms: 100,
        };
        let tile = compose_tile(&PlaceholderWorldGenerator, key, &[inside, outside]);
        assert_eq!(tile.get_pixel(150, 130), Some(0x8A8E_94FF));
        assert_ne!(tile.get_pixel(0, 0), Some(0x8A8E_94FF));
    }

    #[test]
    fn delta_at_negative_coarse_tile_maps_to_last_pixel() {
        let key = TileKey::with_level(Seed(7), Dimension::Overworld, TilePos::new(-1, 0), 1);
        let delta = BlockDelta {
            dimension: Dimension::Overworld,
            pos: BlockPos::new(-1, 70, 0),
            block_id: "minecraft:stone_bricks".to_string(),
            updated_at_ms: 100,
        };
        let tile = compose_tile(&PlaceholderWorldGenerator, key, &[delta]);
        assert_eq!(tile.get_pixel(255, 0), Some(0x8A8E_94FF));
    }
}
