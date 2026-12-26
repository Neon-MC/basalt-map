//! Adaptador 2D do gerador Bedrock real do Basalt para o contrato [`WorldGenerator`].

use crate::{PlaceholderWorldGenerator, SurfaceSample, WorldGenerator};
use basalt_worldgen::generator::{load_biome_ids, Generator};
use basalt_worldgen::vfs;
use bm_core::{Dimension, Seed};
use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

type BiomeIds = HashMap<&'static str, u16>;

struct Cached {
    seed: i64,
    generator: Generator,
    biome_ids: BiomeIds,
    biome_colors: HashMap<&'static str, u32>,
}

// O pool de tiles amostra o mesmo gerador em várias threads; o `Generator`
// do Basalt foi feito para isso (caches internos com trava por chunk).
const _: fn() = || {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Cached>();
};

/// Gerador Overworld apoiado no motor Bedrock do Basalt, com dados embutidos no binário.
///
/// O `Generator` upstream depende de um seed fixo, então ele é mantido em cache e
/// recriado apenas quando o seed solicitado muda. A trava protege só a troca de
/// seed e a cópia do `Arc`; a amostragem roda fora dela, então vários
/// trabalhadores podem amostrar em paralelo. Nether e End continuam delegando ao
/// [`PlaceholderWorldGenerator`].
pub struct Basalt2dGenerator {
    cached: Mutex<Option<Arc<Cached>>>,
}

impl Default for Basalt2dGenerator {
    fn default() -> Self {
        Self {
            cached: Mutex::new(None),
        }
    }
}

impl Basalt2dGenerator {
    /// Cria um adaptador vazio; o motor é carregado na primeira amostra Overworld.
    pub fn new() -> Self {
        Self::default()
    }

    fn with_generator<R>(&self, seed: i64, sample: impl FnOnce(&Cached) -> R) -> Option<R> {
        let cached = {
            let mut guard = match self.cached.lock() {
                Ok(guard) => guard,
                Err(poisoned) => poisoned.into_inner(),
            };
            let stale = guard.as_ref().is_none_or(|cached| cached.seed != seed);
            if stale {
                let data = Path::new(vfs::ROOT);
                let generator = Generator::new(seed, data).ok()?;
                let biome_ids = load_biome_ids(data).ok()?;
                let biome_colors = biome_ids
                    .keys()
                    .map(|name| (*name, biome_color(name)))
                    .collect();
                *guard = Some(Arc::new(Cached {
                    seed,
                    generator,
                    biome_ids,
                    biome_colors,
                }));
            }
            Arc::clone(guard.as_ref()?)
        };
        Some(sample(&cached))
    }

    fn sample_overworld_cell(&self, seed: Seed, cell_x: i32, cell_z: i32) -> Option<SurfaceSample> {
        self.with_generator(seed.as_i64(), |cached| {
            let (biome_name, raw_height) = cached.generator.approx_surface_cell(cell_x, cell_z);
            let height = raw_height.clamp(-64, 320) as i16;
            let biome_id = cached.biome_ids.get(biome_name).copied().unwrap_or(0);
            let base_color_rgba = cached
                .biome_colors
                .get(biome_name)
                .copied()
                .unwrap_or_else(|| biome_color(biome_name));
            SurfaceSample {
                biome_id,
                height,
                base_color_rgba,
            }
        })
    }
}

impl WorldGenerator for Basalt2dGenerator {
    fn sample_surface(&self, seed: Seed, dimension: Dimension, x: i32, z: i32) -> SurfaceSample {
        self.sample_surface_cell(seed, dimension, x.div_euclid(4), z.div_euclid(4))
    }

    fn sample_surface_cell(
        &self,
        seed: Seed,
        dimension: Dimension,
        cell_x: i32,
        cell_z: i32,
    ) -> SurfaceSample {
        if dimension == Dimension::Overworld {
            if let Some(sample) = self.sample_overworld_cell(seed, cell_x, cell_z) {
                return sample;
            }
        }
        PlaceholderWorldGenerator.sample_surface_cell(seed, dimension, cell_x, cell_z)
    }
}

/// Cor base RGBA de um bioma do Overworld, agrupada por famílias de nomes do Bedrock.
fn biome_color(name: &str) -> u32 {
    if name.contains("mushroom") {
        0x9B6B_9EFF
    } else if name.contains("cherry") {
        0xE7A6_C8FF
    } else if name.contains("frozen")
        || name.contains("snow")
        || name.contains("ice")
        || name.contains("cold")
    {
        0xCFE8_F3FF
    } else if name.contains("ocean") || name.contains("river") {
        0x2E6F_B7FF
    } else if name.contains("beach") || name.contains("shore") {
        0xE3D9_A4FF
    } else if name.contains("desert") || name.contains("badlands") || name.contains("mesa") {
        0xD9B3_6CFF
    } else if name.contains("swamp") || name.contains("mangrove") {
        0x4E6B_3AFF
    } else if name.contains("jungle") {
        0x2F9E_44FF
    } else if name.contains("savanna") {
        0x9CAF_5BFF
    } else if name.contains("taiga") || name.contains("spruce") || name.contains("old_growth") {
        0x3560_3DFF
    } else if name.contains("forest") || name.contains("grove") {
        0x3F7F_3CFF
    } else if name.contains("mount")
        || name.contains("peak")
        || name.contains("hill")
        || name.contains("cliff")
    {
        0x8C8F_86FF
    } else if name.contains("plains") || name.contains("meadow") {
        0x78B1_59FF
    } else {
        0x5E9E_52FF
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn approx_cells_match_reference_biome_and_stay_near_real_surface() {
        let seed = 123_456_789_i64;
        let data = Path::new(vfs::ROOT);
        let reference = Generator::new(seed, data).expect("reference generator");
        let biome_ids = load_biome_ids(data).expect("biome ids");
        let adapter = Basalt2dGenerator::new();
        let cells = [
            (0, 0),
            (4, 0),
            (0, -4),
            (-4, -4),
            (25, 25),
            (-63, 94),
            (128, -128),
        ];

        for (cell_x, cell_z) in cells {
            let sample =
                adapter.sample_surface_cell(Seed(seed), Dimension::Overworld, cell_x, cell_z);
            let (biome_name, approx_y) = reference.approx_surface_cell(cell_x, cell_z);
            assert_eq!(
                i32::from(sample.height),
                approx_y,
                "altura em ({cell_x}, {cell_z})"
            );
            assert_eq!(
                sample.height % 8,
                0,
                "altura aproximada alinhada em ({cell_x}, {cell_z})"
            );
            assert!((-64..=320).contains(&sample.height));
            assert_eq!(
                sample.biome_id,
                biome_ids.get(biome_name).copied().unwrap_or(0),
                "bioma em ({cell_x}, {cell_z})"
            );
            let upstream_biome = reference.biome_at(cell_x * 4, approx_y, cell_z * 4);
            assert_eq!(
                biome_name, upstream_biome,
                "bioma upstream em ({cell_x}, {cell_z})"
            );
            assert_ne!(sample.base_color_rgba >> 8, 0);

            let true_y = reference.surface_at(cell_x * 4, cell_z * 4);
            assert!(
                (approx_y - true_y).abs() <= 128,
                "altura {approx_y} distante da superfície real {true_y} em ({cell_x}, {cell_z})"
            );
        }
    }

    #[test]
    fn approx_cell_is_shared_by_all_blocks_of_the_cell() {
        let adapter = Basalt2dGenerator::new();
        let seed = Seed(123_456_789);
        let cell = adapter.sample_surface_cell(seed, Dimension::Overworld, 25, -17);
        for (dx, dz) in [(0, 0), (3, 0), (0, 3), (3, 3)] {
            assert_eq!(
                adapter.sample_surface(seed, Dimension::Overworld, 25 * 4 + dx, -17 * 4 + dz),
                cell
            );
        }
    }

    #[test]
    fn keeps_overworld_deterministic_and_falls_back_for_other_dimensions() {
        let adapter = Basalt2dGenerator::new();
        let first = adapter.sample_surface(Seed(42), Dimension::Overworld, 8, -8);
        let second = adapter.sample_surface(Seed(42), Dimension::Overworld, 8, -8);
        assert_eq!(first, second);
        assert!((-64..=320).contains(&first.height));

        let nether = adapter.sample_surface(Seed(42), Dimension::Nether, 8, -8);
        assert_eq!(
            nether,
            PlaceholderWorldGenerator.sample_surface(Seed(42), Dimension::Nether, 8, -8)
        );
    }
}
