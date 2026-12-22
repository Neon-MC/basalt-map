//! The last pass over a finished chunk: water freezes and snow falls where it's cold enough, and
//! bubble columns rise from magma.

use super::feature::WorldBlocks;
use super::fill::Chunk;
use super::surface::Surfaces;
use super::{HEIGHT, MAX_Y, MIN_Y};
use crate::blocks::Registry;
use crate::packed::{Packed, Patch};

const FREEZING: f32 = 0.15;
const COLUMN: usize = 16 * 16;

/// Block states the pass places or looks for.
#[derive(Debug, Clone, Copy)]
pub struct FinishBlocks {
    pub ice: u16,
    pub snow: u16,
    pub magma: u16,
    pub bubble_column: u16,
}

pub struct Finish<'a> {
    pub registry: &'a Registry,
    pub surfaces: &'a Surfaces,
    pub world: WorldBlocks,
    pub blocks: FinishBlocks,
}

impl Finish<'_> {
    /// Freezes the chunk's top water and lays its snow, at the end of the chunk's decoration.
    pub fn freeze_chunk(&self, chunk_x: i32, chunk_z: i32, biomes: &Packed, chunk: &mut Patch) {
        for x in 0..16 {
            for z in 0..16 {
                self.freeze(chunk_x, chunk_z, x, z, biomes, chunk);
            }
        }
    }

    fn freeze(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        x: usize,
        z: usize,
        biomes: &Packed,
        chunk: &mut Patch,
    ) {
        let (wx, wz) = (chunk_x * 16 + x as i32, chunk_z * 16 + z as i32);
        let cold = |y: i32| {
            let biome = biomes.at(((y - MIN_Y) as usize) << 8 | z << 4 | x);
            self.surfaces.temperature(biome, wx, y, wz) <= FREEZING
        };

        let top = self.rain_top(chunk, x, z);
        let below = top - 1;
        if below >= MIN_Y && chunk.block(x, below, z) == self.world.water && cold(below) {
            chunk.set_block(x, below, z, self.blocks.ice);
        }
        if top < MAX_Y
            && self.snow_replaces(chunk.block(x, top, z))
            && cold(top)
            && self.snow_stands(chunk, x, top, z)
        {
            chunk.set_block(x, top, z, self.blocks.snow);
        }
    }

    /// The height above the highest block that stops rain. Plants and snow let it through.
    fn rain_top(&self, chunk: &Patch, x: usize, z: usize) -> i32 {
        let w = self.world;
        (MIN_Y..MAX_Y)
            .rev()
            .find(|&y| {
                let block = chunk.block(x, y, z);
                block != w.air
                    && ([w.water, w.flowing_water, w.lava, w.flowing_lava].contains(&block)
                        || w.solid(self.registry, block)
                        || self.registry.has_tag(block, "leaves"))
            })
            .map_or(MIN_Y, |y| y + 1)
    }

    /// TopSnowBlock::mayPlace on the block below (sub_D4EA3C0): leaves take snow, ice and
    /// barriers (materials 13 and 19) don't, and the rest need a sturdy top (sub_CCCFAB0), which
    /// a banner on an outpost's wall hasn't. Packed and blue ice are of another material and take
    /// it: BDS's frozen peaks in seed 12345's chunk 34 8 are snowed over.
    fn snow_stands(&self, chunk: &Patch, x: usize, y: i32, z: usize) -> bool {
        if y <= MIN_Y {
            return false;
        }
        let block = chunk.block(x, y - 1, z);
        if self.registry.has_tag(block, "leaves") {
            return true;
        }
        let name = self.registry.state(block).map_or("", |state| state.name.as_str());
        !matches!(
            name,
            "minecraft:ice"
                | "minecraft:frosted_ice"
                | "minecraft:barrier"
                | "minecraft:campfire"
                | "minecraft:soul_campfire"
        ) && self.world.solid(self.registry, block)
            && self.registry.top_support(block)
    }

    fn snow_replaces(&self, block: u16) -> bool {
        let name = self.registry.state(block).map_or("", |state| state.name.as_str());
        block == self.world.air
            || matches!(
                name,
                "minecraft:short_grass"
                    | "minecraft:fern"
                    | "minecraft:deadbush"
                    | "minecraft:short_dry_grass"
            )
    }

    pub fn bubble_columns(&self, chunk: &mut Chunk) {
        for start in 0..(HEIGHT - 1) * COLUMN {
            if chunk.blocks[start] != self.blocks.magma {
                continue;
            }
            let above = (start + COLUMN..chunk.blocks.len()).step_by(COLUMN);
            for index in above {
                if chunk.blocks[index] != self.world.water {
                    break;
                }
                chunk.blocks[index] = self.blocks.bubble_column;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use crate::generator::Generator;

    #[test]
    fn bubble_columns_drag_down() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
        let generator = Generator::new(1, &data).unwrap();
        let state = generator.registry().state(generator.bubble_column()).unwrap();
        assert_eq!(state.name, "minecraft:bubble_column");
        assert_eq!(state.states[0].1.as_int(), Some(1));
    }
}
