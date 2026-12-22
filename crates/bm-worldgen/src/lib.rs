//! Interface de geração de biomas e mapa de altura 2D a partir da seed.
//!
//! [`PlaceholderWorldGenerator`] é o gerador padrão leve. Com a feature
//! `basalt-2d`, [`Basalt2dGenerator`] usa o motor Bedrock do Basalt com dados
//! embutidos para o Overworld.

use bm_core::{Dimension, Seed};

/// Amostra simplificada de superfície usada para renderização 2D de tiles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SurfaceSample {
    /// Identificador numérico interno do bioma.
    pub biome_id: u16,
    /// Altura estimada da superfície (`y`).
    pub height: i16,
    /// Cor base RGBA empacotada (`0xRRGGBBAA`).
    pub base_color_rgba: u32,
}

/// Contrato que qualquer gerador pela seed deve implementar.
pub trait WorldGenerator: Send + Sync {
    /// Amostra um único ponto `(block_x, block_z)` na dimensão informada.
    fn sample_surface(&self, seed: Seed, dimension: Dimension, x: i32, z: i32) -> SurfaceSample;

    /// Amostra a célula 4×4 `(cell_x, cell_z)`, que cobre os blocos
    /// `4*cell_x..4*cell_x+3` por `4*cell_z..4*cell_z+3`.
    ///
    /// O mapa usa esta amostra para pintar blocos de 4×4; implementações
    /// aproximadas podem resolvê-la sem consultar cada bloco.
    fn sample_surface_cell(
        &self,
        seed: Seed,
        dimension: Dimension,
        cell_x: i32,
        cell_z: i32,
    ) -> SurfaceSample {
        self.sample_surface(seed, dimension, cell_x * 4, cell_z * 4)
    }
}

/// Gerador determinístico leve usado enquanto o gerador Bedrock real não é integrado.
///
/// Ele produz padrões de bioma e relevo consistentes para a mesma seed e dimensão,
/// permitindo desenvolver e testar todo o pipeline de renderização e cache desde já.
#[derive(Clone, Copy, Debug, Default)]
pub struct PlaceholderWorldGenerator;

impl PlaceholderWorldGenerator {
    fn hash_2d(seed: i64, x: i32, z: i32) -> u64 {
        let mut h = (seed as u64) ^ ((x as i64 as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15));
        h ^= (z as i64 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        h = (h ^ (h >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        h ^ (h >> 31)
    }
}

impl WorldGenerator for PlaceholderWorldGenerator {
    fn sample_surface(&self, seed: Seed, dimension: Dimension, x: i32, z: i32) -> SurfaceSample {
        // Agrupa em células de 16 blocos para visualizar regiões parecidas com biomas.
        let h = Self::hash_2d(seed.as_i64(), x.div_euclid(16), z.div_euclid(16));
        let (biome_id, base_color_rgba, height) = match dimension {
            Dimension::Overworld => match h % 4 {
                0 => (0, 0x3B73_C4FF, 62), // oceano
                1 => (1, 0x6CA9_4AFF, 68), // planície
                2 => (2, 0xD9C2_7EFF, 70), // deserto
                _ => (3, 0x3E7A_35FF, 82), // floresta
            },
            Dimension::Nether => match h % 2 {
                0 => (10, 0x6E27_27FF, 48), // nether wastes
                _ => (11, 0x9C40_22FF, 32), // lava/basalto
            },
            Dimension::TheEnd => (20, 0xC9C6_8BFF, 60),
        };

        SurfaceSample {
            biome_id,
            height,
            base_color_rgba,
        }
    }
}

#[cfg(feature = "basalt-2d")]
mod basalt2d;

#[cfg(feature = "basalt-2d")]
pub use basalt2d::Basalt2dGenerator;

/// Nome anterior do esqueleto; mantido como alias do adaptador real.
#[cfg(feature = "basalt-2d")]
pub type Basalt2dPrototype = Basalt2dGenerator;

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(feature = "basalt-2d")]
    #[test]
    fn basalt_2d_prototype_reference_mapping_is_sane() {
        let sample =
            Basalt2dGenerator::new().sample_surface(Seed(123456789), Dimension::Overworld, 0, 0);
        assert!((0..=u16::MAX).contains(&sample.biome_id));
        assert!((-64..=320).contains(&sample.height));
        assert_ne!(sample.base_color_rgba, 0);
    }

    #[test]
    fn placeholder_generator_is_deterministic() {
        let gen = PlaceholderWorldGenerator;
        let a = gen.sample_surface(Seed(42), Dimension::Overworld, 128, -64);
        let b = gen.sample_surface(Seed(42), Dimension::Overworld, 128, -64);
        assert_eq!(a, b);
    }
}
