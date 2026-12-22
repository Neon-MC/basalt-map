//! The decoration, NetherGenerator postProcess (sub_51650F0): a fixed run of features from each
//! origin chunk over the 3 by 3 chunks around it. Springs, fire, glowstone and mushrooms sit
//! at the origin's corner plus 8, Java's old offset, so they reach into the chunks east and
//! south; the ores sit inside the origin and reach a few blocks further.

use crate::timing::{Stage as Timer, time};
use std::sync::Arc;

use super::{HEIGHT, Nether, NetherChunk, WRITE_CACHE};
use crate::blocks::Flag;
use crate::overworld::feature::population_seed;
use crate::overworld::ore::vein;
use crate::rand::Mt;

/// The width of the 3 by 3 chunks an origin decorates.
const SIZE: i32 = 48;
const CELLS: usize = (SIZE * SIZE * HEIGHT) as usize;

/// What one origin's features read and write: the undecorated terrain of the 3 by 3 chunks
/// around it, and its placements.
pub(super) struct Region {
    x0: i32,
    z0: i32,
    /// The origin's biome for its feature rules: BDS takes the one at the chunk's stored
    /// maximum corner, the south-east column.
    pub biome: Option<u16>,
    blocks: Vec<u16>,
    air: u16,
    /// The placements in each of the 3 by 3 chunks, in order: the chunk index and the state.
    slots: [Vec<(u16, u16)>; 9],
}

impl Region {
    fn new(air: u16) -> Self {
        Self { x0: 0, z0: 0, biome: None, blocks: vec![air; CELLS], air, slots: Default::default() }
    }

    fn index(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let (lx, lz) = (x - self.x0, z - self.z0);
        if !(0..SIZE).contains(&lx) || !(0..SIZE).contains(&lz) || !(0..HEIGHT).contains(&y) {
            return None;
        }
        Some(((y * SIZE + lz) * SIZE + lx) as usize)
    }

    /// The block at a world position; outside the region and the height it's air, as BDS's
    /// generation block source reads it.
    pub fn at(&self, x: i32, y: i32, z: i32) -> u16 {
        self.index(x, y, z).map_or(self.air, |i| self.blocks[i])
    }

    /// Places a block; dropped outside the region and the height.
    pub fn set(&mut self, x: i32, y: i32, z: i32, block: u16) {
        let Some(i) = self.index(x, y, z) else { return };
        self.blocks[i] = block;
        let (lx, lz) = (x - self.x0, z - self.z0);
        let slot = ((lx >> 4) * 3 + (lz >> 4)) as usize;
        self.slots[slot]
            .push(((y as u16) << 8 | ((lz & 15) as u16) << 4 | (lx & 15) as u16, block));
    }

    /// Loads the region around an origin from the undecorated terrain.
    fn load(&mut self, ox: i32, oz: i32, terrain: &impl Fn(i32, i32) -> Arc<NetherChunk>) {
        self.x0 = (ox - 1) * 16;
        self.z0 = (oz - 1) * 16;
        for slot in &mut self.slots {
            slot.clear();
        }
        for cx in 0..3 {
            for cz in 0..3 {
                let c = terrain(ox - 1 + cx, oz - 1 + cz);
                if (cx, cz) == (1, 1) {
                    self.biome = Some(c.biome(15, 15));
                }
                for y in 0..HEIGHT as usize {
                    for z in 0..16 {
                        let row = (y * SIZE as usize + cz as usize * 16 + z) * SIZE as usize
                            + cx as usize * 16;
                        let from = y << 8 | z << 4;
                        self.blocks[row..row + 16].copy_from_slice(&c.blocks[from..from + 16]);
                    }
                }
            }
        }
    }
}

/// Everything one origin places, for the 3 by 3 chunks around it.
pub(super) struct Writes {
    slots: [Vec<(u16, u16)>; 9],
}

impl Writes {
    /// Writes the placements in one of the nine chunks.
    fn apply(&self, slot: usize, chunk: &mut NetherChunk) {
        for &(i, block) in &self.slots[slot] {
            chunk.blocks[usize::from(i)] = block;
        }
    }
}

/// Draws feature positions in an origin chunk.
struct Draw<'a> {
    random: &'a mut Mt,
    bx: i32,
    bz: i32,
}

impl Draw<'_> {
    /// A position: x and z in the chunk plus `off`, y one of `yn` values from `y0`.
    fn pos(&mut self, off: i32, yn: i32, y0: i32) -> (i32, i32, i32) {
        let x = self.bx + off + self.random.int_n(16);
        let y = self.random.int_n(yn) + y0;
        let z = self.bz + off + self.random.int_n(16);
        (x, y, z)
    }
}

/// The difference of the low bits of two raw draws: BDS's triangular scatter.
pub(super) fn pair_offset(random: &mut Mt, mask: u32) -> i32 {
    let a = (random.next_u32() & mask) as i32;
    a - (random.next_u32() & mask) as i32
}

const SIDES: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

impl Nether {
    /// Applies the placements of the nine origins around a chunk.
    pub(super) fn decorate_with(&self, chunk_x: i32, chunk_z: i32, chunk: &mut NetherChunk) {
        for ox in chunk_x - 1..=chunk_x + 1 {
            for oz in chunk_z - 1..=chunk_z + 1 {
                let slot = ((chunk_x - ox + 1) * 3 + (chunk_z - oz + 1)) as usize;
                self.origin_writes(ox, oz).apply(slot, chunk);
            }
        }
    }

    /// A decorated chunk without its fences joined, for joining a neighbour's.
    pub(super) fn decorated(&self, chunk_x: i32, chunk_z: i32) -> Arc<NetherChunk> {
        let mut chunk = (*self.terrain(chunk_x, chunk_z)).clone();
        self.decorate_with(chunk_x, chunk_z, &mut chunk);
        Arc::new(chunk)
    }

    fn origin_writes(&self, ox: i32, oz: i32) -> Arc<Writes> {
        self.writes.get((ox, oz), WRITE_CACHE, || {
            let pooled = self.regions.lock().unwrap_or_else(|p| p.into_inner()).pop();
            let mut r = pooled.unwrap_or_else(|| Region::new(self.ids.air));
            r.load(ox, oz, &|x, z| self.terrain(x, z));
            let _timed = time(Timer::Features);
            self.decorate(&mut r, ox, oz);
            let writes = Writes { slots: std::mem::take(&mut r.slots) };
            self.regions.lock().unwrap_or_else(|p| p.into_inner()).push(r);
            writes
        })
    }

    /// Ore veins at positions `draw` gives, each turning the `replace` blocks into `place`.
    fn ore(
        &self,
        r: &mut Region,
        d: &mut Draw<'_>,
        count: i32,
        place: u16,
        replace: &[u16],
        times: usize,
        yn: i32,
        y0: i32,
    ) {
        for _ in 0..times {
            let (x, y, z) = d.pos(0, yn, y0);
            vein(count, x, y, z, d.random, |_, [bx, by, bz]| {
                let current = r.at(bx, by, bz);
                if current != place && replace.contains(&current) {
                    r.set(bx, by, bz, place);
                }
            });
        }
    }

    /// An origin's features, in BDS's order.
    fn decorate(&self, r: &mut Region, ox: i32, oz: i32) {
        let ids = self.ids;
        let mut random = Mt::new(population_seed(self.seed, ox, oz));
        let mut d = Draw { random: &mut random, bx: ox * 16, bz: oz * 16 };
        for _ in 0..8 {
            let (x, y, z) = d.pos(8, 120, 4);
            self.spring(r, x, y, z, false);
        }
        let n = d.random.int_n(10) + 1;
        for _ in 0..d.random.int_n(n) + 1 {
            let (x, y, z) = d.pos(8, 120, 4);
            self.fire_patch(r, x, y, z, d.random);
        }
        let n = d.random.int_n(10) + 1;
        for _ in 0..d.random.int_n(n) {
            let (x, y, z) = d.pos(8, 120, 4);
            self.glowstone(r, x, y, z, d.random);
        }
        for _ in 0..10 {
            let (x, y, z) = d.pos(8, 128, 0);
            self.glowstone(r, x, y, z, d.random);
        }
        for block in [ids.brown_mushroom, ids.red_mushroom] {
            if d.random.int_n(1) == 0 {
                let (x, y, z) = d.pos(8, 128, 0);
                self.mushrooms(r, x, y, z, block, d.random);
            }
        }
        // VanillaFeatures' registrations (sub_4E2BB50); BDS gates gold ore, blackstone and
        // ancient debris on the world's base game version, which every new world passes.
        let rack = [ids.netherrack];
        self.ore(r, &mut d, 10, ids.gold_ore, &rack, 10, 108, 10);
        self.ore(r, &mut d, 14, ids.quartz_ore, &rack, 16, 108, 10);
        for _ in 0..16 {
            let (x, y, z) = d.pos(0, 108, 10);
            self.spring(r, x, y, z, true);
        }
        self.ore(r, &mut d, 28, ids.magma, &[ids.netherrack, ids.blackstone], 9, 14, 23);
        self.ore(r, &mut d, 33, ids.gravel, &rack, 2, 32, 5);
        self.ore(r, &mut d, 33, ids.blackstone, &rack, 2, 32, 5);
        // The random starts over for the biomes' feature rules and the ancient debris.
        d.random.reseed(population_seed(self.seed, ox, oz));
        // One draw comes between the reseed and the debris: with it every ancient debris block of
        // 310 BDS chunks of seed 12345 is where Basalt puts one.
        d.random.next_u32();
        if let Some(biome) = r.biome {
            self.run_rules(r, ox, oz, biome, d.random);
        }
        for _ in 0..2 {
            let (x, y, z) = d.pos(0, 16, 8);
            self.debris(r, x, y, z, 0, 4, d.random);
        }
        for _ in 0..3 {
            let (x, y, z) = d.pos(0, 112, 8);
            self.debris(r, x, y, z, 0, 3, d.random);
        }
    }

    /// NetherSpringFeature (sub_49BE520): lava where netherrack is above and, of the four
    /// sides and below, four are netherrack and one air, or all five netherrack. A hidden
    /// spring needs all five.
    fn spring(&self, r: &mut Region, x: i32, y: i32, z: i32, hidden: bool) {
        let (rack, air) = (self.ids.netherrack, self.ids.air);
        if r.at(x, y + 1, z) != rack {
            return;
        }
        let current = r.at(x, y, z);
        if current != air && current != rack {
            return;
        }
        let (mut rocks, mut airs) = (0, 0);
        for [dx, dy, dz] in [[-1, 0, 0], [1, 0, 0], [0, 0, -1], [0, 0, 1], [0, -1, 0]] {
            let block = r.at(x + dx, y + dy, z + dz);
            if block == rack {
                rocks += 1;
            } else if block == air {
                airs += 1;
            }
        }
        if (airs == 1 && !hidden && rocks == 4) || rocks == 5 {
            r.set(x, y, z, self.ids.lava);
        }
    }

    /// A fire patch (sub_49BC4C0): 64 tries around the position, z, then y, then x; fire on
    /// netherrack, soul fire on soul soil.
    fn fire_patch(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        for _ in 0..64 {
            let dz = pair_offset(random, 7);
            let dy = pair_offset(random, 3);
            let dx = pair_offset(random, 7);
            let (px, py, pz) = (x + dx, y + dy, z + dz);
            if r.at(px, py, pz) != self.ids.air {
                continue;
            }
            let below = r.at(px, py - 1, pz);
            if below == self.ids.netherrack {
                r.set(px, py, pz, self.ids.fire);
            } else if below == self.ids.soul_soil {
                r.set(px, py, pz, self.ids.soul_fire);
            }
        }
    }

    /// The glowstone feature (sub_51C9160): glowstone in air under netherrack, basalt or
    /// blackstone, then 1500 tries below it, each kept where exactly one of the six neighbours
    /// is glowstone.
    fn glowstone(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        let ids = self.ids;
        if r.at(x, y, z) != ids.air {
            return;
        }
        let above = r.at(x, y + 1, z);
        if above != ids.netherrack
            && above != ids.blackstone
            && !self.basalt_states[usize::from(above)]
        {
            return;
        }
        let g = ids.glowstone;
        r.set(x, y, z, g);
        for _ in 0..1500 {
            let dz = pair_offset(random, 7);
            let dy = random.int_n(12);
            let dx = pair_offset(random, 7);
            let (px, py, pz) = (x + dx, y - dy, z + dz);
            if r.at(px, py, pz) != ids.air {
                continue;
            }
            let count = SIDES.iter().filter(|[a, b, c]| r.at(px + a, py + b, pz + c) == g).count();
            if count == 1 {
                r.set(px, py, pz, g);
            }
        }
    }

    /// The 64-try plant patch (sub_49B9020): the first try at the position itself, each later
    /// one around it, z, then y, then x. A mushroom goes in air on a block that holds it.
    fn mushrooms(&self, r: &mut Region, x: i32, y: i32, z: i32, block: u16, random: &mut Mt) {
        let (mut px, mut py, mut pz) = (x, y, z);
        for _ in 0..64 {
            if r.at(px, py, pz) == self.ids.air {
                let below = r.at(px, py - 1, pz);
                if below != self.ids.air && self.holds_mushroom(below) {
                    r.set(px, py, pz, block);
                }
            }
            let dz = pair_offset(random, 7);
            let dy = pair_offset(random, 3);
            let dx = pair_offset(random, 7);
            (px, py, pz) = (x + dx, y + dy, z + dz);
        }
    }

    /// The mushroom's support rule for the block below: Block::isSolid (Block+113). The cover
    /// test BDS makes first (sub_49EC660) always passes under the bedrock roof.
    fn holds_mushroom(&self, block: u16) -> bool {
        self.registry.has(block, Flag::Solid)
    }

    /// NoSurfaceOreFeature (sub_49BEAD0) with ancient debris: lo + nextInt(hi - lo) tries, try i
    /// a walk of 2i random steps from the position; within 6 blocks of it, debris replaces
    /// netherrack touching no air.
    fn debris(&self, r: &mut Region, x: i32, y: i32, z: i32, lo: i32, hi: i32, random: &mut Mt) {
        let mut count = lo;
        if lo < hi - 1 {
            count += random.int_n(hi - lo);
        }
        for i in 0..count {
            let (mut px, mut py, mut pz) = (x, y, z);
            for _ in 0..2 * i {
                let [dx, dy, dz] = SIDES[random.int_n(6) as usize];
                (px, py, pz) = (px + dx, py + dy, pz + dz);
            }
            let (dx, dy, dz) = (i64::from(px - x), i64::from(py - y), i64::from(pz - z));
            if dx * dx + dy * dy + dz * dz > 36 || r.at(px, py, pz) != self.ids.netherrack {
                continue;
            }
            let exposed =
                SIDES.iter().any(|[a, b, c]| r.at(px + a, py + b, pz + c) == self.ids.air);
            if !exposed {
                r.set(px, py, pz, self.ids.ancient_debris);
            }
        }
    }
}
