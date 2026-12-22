//! Buried treasure, written from Helix's overworld/buriedtreasure.go (BDS 1.26.52
//! BuriedTreasureFeature: sub_4E3EFC0, chunk test sub_4E3F4A0, start sub_4E3F700; its piece's
//! postProcess sub_4E3FA50). The piece is one chest at the start chunk's local (8, 8), box
//! corner 3 plus offset 5 where Java uses 9, 9.
//!
//! The chest goes nextInt(2) + 4 below the column's top solid block (through water), moves down
//! until the block above it and its four neighbours are solid, then down again onto the first
//! solid block under it, never below y 6. Nothing is built around it.

use super::{Structures, Target, Terrain, biomes_only};
use crate::blocks::Flag;
use crate::overworld::feature::{Base, ChunkBlocks};
use crate::overworld::{MAX_Y, MIN_Y};
use crate::rand::Mt;
use crate::structure::{BlockBox, Grid, population_seed};

/// The triangular spread (sub_4E3F4A0).
pub(super) const GRID: Grid = Grid { spacing: 4, separation: 2, salt: 16_842_397 };

/// The biomes all around a buried treasure.
pub(super) const BIOMES: [&str; 4] =
    ["beach", "cold_beach", "stone_beach", "mushroom_island_shore"];

const LOOT: &str = "loot_tables/chests/buriedtreasure.json";

impl Structures {
    pub(super) fn is_treasure_chunk(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> bool {
        let (rx, rz) = GRID.region(chunk_x, chunk_z);
        if GRID.triangular(self.seed, rx, rz) != (chunk_x, chunk_z) {
            return false;
        }
        let middle = [chunk_x * 16 + 8, t.structure_y(chunk_x, chunk_z, 1), chunk_z * 16 + 8];
        biomes_only(t, middle, 3, &self.treasure_biomes)
    }

    /// Whether a block has a solid, non-liquid material and block type flag 0x40000, as
    /// sub_4C42E30 tests; blocks outside the world don't.
    fn treasure_solid(&self, base: &impl ChunkBlocks, x: i32, y: i32, z: i32) -> bool {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return false;
        }
        let block = base.local((x & 15) as usize, y - MIN_Y, (z & 15) as usize);
        self.registry.has(block, Flag::Ground)
    }

    /// Where the chest of a chunk goes, read from `base` (the chunk with the structures placed
    /// so far) and drawing from the random.
    fn treasure_spot(
        &self,
        raw: &Base,
        base: &impl ChunkBlocks,
        chunk_x: i32,
        chunk_z: i32,
        random: &mut Mt,
    ) -> [i32; 3] {
        let (x, z) = (chunk_x * 16 + 8, chunk_z * 16 + 8);
        let mut y = self.top_solid(raw, x, z, false) - random.int_n(2) - 4;
        let solid = |y: i32, dx: i32, dz: i32| self.treasure_solid(base, x + dx, y, z + dz);
        while !(solid(y + 1, 0, 0)
            && solid(y, 0, -1)
            && solid(y, 1, 0)
            && solid(y, 0, 1)
            && solid(y, -1, 0))
            && y >= 6
        {
            y -= 1;
        }
        while !solid(y - 1, 0, 0) && y >= 6 {
            y -= 1;
        }
        [x, y, z]
    }

    /// Writes the buried treasure of a chunk, if it has one.
    pub(super) fn place_treasure(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        if !self.is_treasure_chunk(t, chunk_x, chunk_z) {
            return;
        }
        let mut random = Mt::new(population_seed(self.seed, chunk_x, chunk_z));
        let raw = target.raw.clone();
        let p = match &target.out {
            Some(current) => self.treasure_spot(&raw, current, chunk_x, chunk_z, &mut random),
            None => self.treasure_spot(&raw, &*raw, chunk_x, chunk_z, &mut random),
        };
        let mut b = self.build(target, chunk_x, chunk_z);
        if !b.set_world(p, self.world.chests[2]) {
            return;
        }
        b.drop_entity(p);
        if let Some(kind) = b.entity_here(p) {
            let loot_seed = (random.next_u32() >> 1) as i32;
            b.push_entity(p, kind.with_loot(LOOT, loot_seed));
        }
    }
}

impl Structures {
    /// The box of a buried treasure reaching a chunk: its chunk's middle column, 5 around, at
    /// every height of the old world (y 0 to 255), as BDS 1.26.60's starts have it.
    pub(super) fn treasure_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        if self.is_treasure_chunk(t, chunk_x, chunk_z) {
            let (x, z) = (chunk_x * 16 + 8, chunk_z * 16 + 8);
            f(&BlockBox::new([x - 5, 0, z - 5], [x + 5, 255, z + 5]));
        }
    }
}
