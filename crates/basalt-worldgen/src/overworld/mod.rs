//! The Overworld generator, stage by stage: terrain shape, climate, biomes, density, aquifers,
//! the block fill, biome surfaces, cave carvers, canyons, structures and features.

pub mod aquifer;
pub mod canyon;
pub mod carver;
pub mod cave;
pub mod caves;
pub mod climate;
pub mod coral;
pub mod crevasse;
pub mod density;
pub mod dripstone;
pub mod dungeon;
pub mod feature;
pub mod features;
pub mod fill;
pub mod fossil;
pub mod freeze;
pub mod geode;
pub mod iceberg;
pub mod mesa;
pub mod molang;
pub mod natural;
pub mod ore;
pub mod piles;
pub mod plants;
pub mod sculk;
pub mod structures;
pub mod spawn;
pub mod surface;
pub mod template;
pub mod terrain;
pub mod tree;

use crate::noise::Blended;
use crate::rand::{Positional, Xoroshiro, seed_128};

pub const MIN_Y: i32 = -64;
pub const MAX_Y: i32 = 320;
pub const HEIGHT: usize = (MAX_Y - MIN_Y) as usize;
pub const SEA_LEVEL: i32 = 63;

/// The noises a world seed produces, in the order they have to be created.
pub struct WorldNoises {
    pub world: Positional,
    pub climate: climate::Climate,
    pub caves: caves::CaveNoises,
    pub ores: density::OreNoises,
    pub aquifers: aquifer::AquiferNoises,
    pub blended: Blended,
    pub deep: Positional,
}

impl WorldNoises {
    pub fn new(seed: i64) -> Self {
        // Named noises hang off a fork of the seeded generator, not its state.
        let (lo, hi) = seed_128(seed);
        let world: Positional = Xoroshiro::new(lo, hi).fork();
        Self {
            world,
            climate: climate::Climate::new(&world),
            caves: caves::CaveNoises::new(&world),
            ores: density::OreNoises::new(&world),
            aquifers: aquifer::AquiferNoises::new(&world),
            blended: Blended::new(&mut world.from_name("minecraft:terrain")),
            deep: world.from_name("minecraft:depth_based_layer").fork(),
        }
    }
}
