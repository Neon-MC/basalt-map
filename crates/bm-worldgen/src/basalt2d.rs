//! Adaptador 2D do gerador Bedrock real do Basalt para o contrato [`WorldGenerator`].

use crate::{PlaceholderWorldGenerator, SurfaceSample, WorldGenerator};
use basalt_worldgen::generator::{Generator, load_biome_ids};
use basalt_worldgen::vfs;
use bm_core::{Dimension, Seed};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Mutex;

type BiomeIds = HashMap<&'static str, u16>;

struct Cached {
    seed: i64,
    generator: Generator,
    biome_ids: BiomeIds,
}

/// Gerador Overworld apoiado no motor Bedrock do Basalt, com dados embutidos no binário.
///
/// O `Generator` upstream depende de um seed fixo, então ele é mantido em cache e
/// recriado apenas quando o seed solicitado muda. Nether e End continuam delegando ao
/// [`PlaceholderWorldGenerator`].
pub struct Basalt2dGenerator {
    cached: Mutex<Option<Cached>>,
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

    fn with_generator<R>(
        &self,
        seed: i64,
        sample: impl FnOnce(&Generator, &BiomeIds) -> R,
    ) -> Option<R> {
        let mut guard = match self.cached.lock() {
            Ok(guard) => guard,
            Err(poisoned) => poisoned.into_inner(),
        };
        let stale = guard.as_ref().is_none_or(|cached| cached.seed != seed);
        if stale {
            let data = Path::new(vfs::ROOT);
            let generator = Generator::new(seed, data).ok()?;
            let biome_ids = load_biome_ids(data).ok()?;
            *guard = Some(Cached {
                seed,
                generator,
                biome_ids,
            });
        }
        guard.as_ref().map(|cached| sample(&cached.generator, &cached.biome_ids))
    }

    fn sample_overworld(&self, seed: Seed, x: i32, z: i32) -> Option<SurfaceSample> {
        self.with_generator(seed.as_i64(), |generator, biome_ids| {
            let raw_height = generator.surface_at(x, z);
            let height = raw_height.clamp(-64, 320) as i16;
            let biome_name = generator.biome_at(x, raw_height, z);
            let biome_id = biome_ids.get(biome_name).copied().unwrap_or(0);
            SurfaceSample {
                biome_id,
                height,
                base_color_rgba: biome_color(biome_name),
            }
        })
    }
}

impl WorldGenerator for Basalt2dGenerator {
    fn sample_surface(&self, seed: Seed, dimension: Dimension, x: i32, z: i32) -> SurfaceSample {
        if dimension == Dimension::Overworld {
            if let Some(sample) = self.sample_overworld(seed, x, z) {
                return sample;
            }
        }
        PlaceholderWorldGenerator.sample_surface(seed, dimension, x, z)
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
    use basalt_worldgen::generator::load_biome_ids;

    #[test]
    fn matches_upstream_reference_on_reference_points() {
        let seed = 123_456_789_i64;
        let data = Path::new(vfs::ROOT);
        let reference = Generator::new(seed, data).expect("reference generator");
        let biome_ids = load_biome_ids(data).expect("biome ids");
        let adapter = Basalt2dGenerator::new();
        let points = [
            (0, 0),
            (16, 0),
            (0, 16),
            (-16, -16),
            (100, 100),
            (-250, 375),
            (512, -512),
        ];

        for (x, z) in points {
            let sample = adapter.sample_surface(Seed(seed), Dimension::Overworld, x, z);
            let height = reference.surface_at(x, z);
            assert_eq!(i32::from(sample.height), height, "altura em ({x}, {z})");
            let biome_name = reference.biome_at(x, height, z);
            assert_eq!(
                sample.biome_id,
                biome_ids.get(biome_name).copied().unwrap_or(0),
                "bioma em ({x}, {z})"
            );
            assert_ne!(sample.base_color_rgba >> 8, 0);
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
