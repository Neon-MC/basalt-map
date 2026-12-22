//! Turns density into blocks: stone, deepslate, ore veins, aquifer fluids and air, then draws
//! the bedrock floor.

use super::aquifer::Aquifer;
use super::density::{
    AUX_NOODLE, AUX_NOODLE_THICKNESS, AUX_RIDGE_A, AUX_RIDGE_B, AUX_VEIN_A, AUX_VEIN_B,
    AUX_VEININESS, DensityGrid, Grids, squeeze,
};
use super::structures::adjust::Adjustments;
use super::{HEIGHT, MIN_Y};
use crate::noise::{GRID_XZ, GRID_Y};
use crate::rand::{Mt, Positional};

const CELL_XZ: usize = 4;
const CELL_Y: usize = 8;
const BEDROCK_RANGE: i32 = 4;
/// Where the density grid ends. Everything above is air.
const FILL_HEIGHT: usize = 320;

/// One row of the ore vein table.
#[derive(Debug, Clone, Copy)]
pub struct Vein {
    pub ore: u16,
    pub raw: u16,
    pub filler: u16,
    pub min_y: i32,
    pub max_y: i32,
}

/// The block states the fill places.
#[derive(Debug, Clone, Copy)]
pub struct FillBlocks {
    pub air: u16,
    pub stone: u16,
    pub deepslate: u16,
    pub water: u16,
    pub lava: u16,
    pub bedrock: u16,
    /// Copper first, then iron.
    pub veins: [Vein; 2],
}

/// Blocks at index `(y - MIN_Y) << 8 | z << 4 | x`.
#[derive(Clone)]
pub struct Chunk {
    pub blocks: Vec<u16>,
    /// The aquifer water and lava the fill and the carvers placed that BDS gives a block tick
    /// a tick after generation (Helix c7e981c), by world position.
    pub ticks: Vec<[i32; 3]>,
}

impl Default for Chunk {
    fn default() -> Self {
        Self { blocks: vec![0; 16 * 16 * HEIGHT], ticks: Vec::new() }
    }
}

impl Chunk {
    pub fn set(&mut self, x: usize, y: i32, z: usize, block: u16) {
        self.blocks[((y - MIN_Y) as usize) << 8 | z << 4 | x] = block;
    }

    pub fn block(&self, x: usize, y: i32, z: usize) -> u16 {
        self.blocks[((y - MIN_Y) as usize) << 8 | z << 4 | x]
    }

    /// Reads by local height, `y - MIN_Y`.
    pub fn local(&self, x: usize, y: i32, z: usize) -> u16 {
        self.blocks[(y as usize) << 8 | z << 4 | x]
    }

    /// Writes by local height, `y - MIN_Y`.
    pub fn put(&mut self, x: usize, y: i32, z: usize, block: u16) {
        self.blocks[(y as usize) << 8 | z << 4 | x] = block;
    }
}

/// What the fill reads besides the density grids.
pub struct Fill<'a> {
    pub blocks: &'a FillBlocks,
    pub deep: &'a Positional,
    pub ore: &'a Positional,
    pub gap: &'a crate::noise::Normal,
    /// The structure pieces' terrain adjustments registered in the chunk, if any.
    pub adjust: Option<&'a Adjustments>,
}

impl Fill<'_> {
    #[inline(always)]
    pub fn run(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        grids: &Grids,
        aquifer: &mut Aquifer<'_>,
        out: &mut Chunk,
    ) {
        out.blocks[FILL_HEIGHT << 8..].fill(self.blocks.air);
        let grids: [&DensityGrid; GRIDS] = std::array::from_fn(|g| match g {
            0 => &*grids.density,
            g => &grids.aux[g - 1],
        });
        let mut near = Adjustments::default();
        for i in 0..GRID_XZ - 1 {
            for k in 0..GRID_XZ - 1 {
                let (wx, wz) = (chunk_x * 16 + (i * CELL_XZ) as i32, chunk_z * 16 + (k * CELL_XZ) as i32);
                for j in 0..GRID_Y - 1 {
                    let low = MIN_Y + (j * CELL_Y) as i32;
                    // Most cells of a chunk structures reshape are out of every piece's reach.
                    let adjust = self.adjust.and_then(|all| {
                        let high = [wx + CELL_XZ as i32 - 1, low + CELL_Y as i32 - 1, wz + CELL_XZ as i32 - 1];
                        all.near([wx, low, wz], high, &mut near);
                        (!near.is_empty()).then_some(&near)
                    });
                    if adjust.is_none() && self.open_air(chunk_x, chunk_z, grids[0], [i, j, k], aquifer) {
                        self.fill_cell(out, [i, j, k], |_, _, _| self.blocks.air);
                        continue;
                    }
                    let needs = match adjust {
                        Some(_) => [true; 3],
                        None => self.needs(&grids, [i, j, k], low),
                    };
                    if !needs.contains(&true) {
                        self.fill_cell(out, [i, j, k], |dx, y, dz| self.stone_at(wx + dx as i32, y, wz + dz as i32));
                        continue;
                    }
                    let wanted: [bool; GRIDS] = std::array::from_fn(|g| needs[GROUP[g]]);
                    // The same lerps as `interpolate`, each done once for the cell, for the grids
                    // its blocks read.
                    let mut along_z = [[0.0f32; 4]; GRIDS];
                    let mut ends = [(0.0f32, 0.0f32); GRIDS];
                    for dz in 0..CELL_XZ {
                        let tz = 0.25 * dz as f32;
                        for (g, grid) in grids.iter().enumerate() {
                            if !wanted[g] {
                                continue;
                            }
                            let at = |di, dj| {
                                let a = grid[((i + di) * GRID_XZ + k) * GRID_Y + j + dj];
                                let b = grid[((i + di) * GRID_XZ + k + 1) * GRID_Y + j + dj];
                                lerp(tz, a, b)
                            };
                            along_z[g] = [at(0, 0), at(1, 0), at(0, 1), at(1, 1)];
                        }
                        for dx in 0..CELL_XZ {
                            let tx = 0.25 * dx as f32;
                            for g in 0..GRIDS {
                                if wanted[g] {
                                    let [z00, z10, z01, z11] = along_z[g];
                                    ends[g] = (lerp(tx, z00, z10), lerp(tx, z01, z11));
                                }
                            }
                            let (x, z) = (i * CELL_XZ + dx, k * CELL_XZ + dz);
                            for dy in 0..CELL_Y {
                                let y = low + dy as i32;
                                let world = [chunk_x * 16 + x as i32, y, chunk_z * 16 + z as i32];
                                let at = Cell { ends: &ends, ty: 0.125 * dy as f32 };
                                let block = match adjust {
                                    Some(adjust) => self.block(&at, adjust, aquifer, world, &mut out.ticks),
                                    None => self.plain_block(&at, needs, aquifer, world, &mut out.ticks),
                                };
                                out.set(x, y, z, block);
                            }
                        }
                    }
                }
            }
        }
    }

    /// Sets every block of a cell, by its x and z in the cell and its height.
    #[inline(always)]
    fn fill_cell(&self, out: &mut Chunk, [i, j, k]: [usize; 3], block: impl Fn(usize, i32, usize) -> u16) {
        for dy in 0..CELL_Y {
            let y = MIN_Y + (j * CELL_Y + dy) as i32;
            for dz in 0..CELL_XZ {
                let row = (j * CELL_Y + dy) << 8 | (k * CELL_XZ + dz) << 4 | i * CELL_XZ;
                for (dx, slot) in out.blocks[row..row + CELL_XZ].iter_mut().enumerate() {
                    *slot = block(dx, y, dz);
                }
            }
        }
    }

    /// Which grids a cell's blocks can come to read, by `DENSITY`, `NOODLE` and `VEIN`: a grid's
    /// value inside a cell lies between its corners', so corners all well on one side of a
    /// test settle it for every block. Density well above zero at every corner is rock all
    /// through, whatever its value; noodle below zero cuts no cave; and veininess under what a
    /// vein takes, or a cell above every vein, has no ore.
    #[inline(always)]
    fn needs(&self, grids: &[&DensityGrid; GRIDS], [i, j, k]: [usize; 3], low: i32) -> [bool; 3] {
        let all = |grid: &DensityGrid, test: fn(f32) -> bool| {
            (0..8).all(|n| test(grid[((i + (n >> 2)) * GRID_XZ + k + (n >> 1 & 1)) * GRID_Y + j + (n & 1)]))
        };
        let top_vein = self.blocks.veins[0].max_y.max(self.blocks.veins[1].max_y);
        [
            !all(grids[0], |density| density >= 0.001),
            !all(grids[1 + AUX_NOODLE], |noodle| noodle <= -0.000_001),
            low <= top_vein && !all(grids[1 + AUX_VEININESS], |veininess| veininess.abs() < 0.39),
        ]
    }

    /// Whether a whole cell is sure to be air, so its blocks needn't be worked out one by one:
    /// every corner's density below zero, which every block between interpolates to, and the
    /// aquifers it reaches holding no fluid this high.
    #[inline(always)]
    fn open_air(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        density: &DensityGrid,
        [i, j, k]: [usize; 3],
        aquifer: &mut Aquifer<'_>,
    ) -> bool {
        for (di, dk, dj) in [(0, 0, 0), (0, 0, 1), (0, 1, 0), (0, 1, 1), (1, 0, 0), (1, 0, 1), (1, 1, 0), (1, 1, 1)] {
            if !(density[((i + di) * GRID_XZ + k + dk) * GRID_Y + j + dj] < 0.0) {
                return false;
            }
        }
        let low = [chunk_x * 16 + (i * CELL_XZ) as i32, MIN_Y + (j * CELL_Y) as i32, chunk_z * 16 + (k * CELL_XZ) as i32];
        let high = [low[0] + CELL_XZ as i32 - 1, low[1] + CELL_Y as i32 - 1, low[2] + CELL_XZ as i32 - 1];
        aquifer.air_above(low, high)
    }

    #[inline(always)]
    fn block(
        &self,
        at: &Cell<'_>,
        adjust: &Adjustments,
        aquifer: &mut Aquifer<'_>,
        world: [i32; 3],
        ticks: &mut Vec<[i32; 3]>,
    ) -> u16 {
        let [x, y, z] = world;
        let mut d = squeeze(at.density());
        if y >= MIN_Y + 4 && d > 0.0 && at.aux(AUX_NOODLE) >= 0.0 {
            let t = (at.aux(AUX_NOODLE_THICKNESS) + 1.0) * 0.5;
            let thickness = if t < 0.0 {
                0.05
            } else if t <= 1.0 {
                t * 0.05 + 0.05
            } else {
                0.1
            };
            let a = (at.aux(AUX_RIDGE_A) * 1.5).abs() - thickness;
            let b = (at.aux(AUX_RIDGE_B) * 1.5).abs() - thickness;
            d = b.max(a).min(d);
        }
        d = adjust.density(world, d);
        if !(d > 0.0) {
            let sample = aquifer.sample(x, y, z);
            if !(d + sample.density > 0.0) {
                if y >= sample.level {
                    return self.blocks.air;
                }
                if aquifer.needs_tick(x, y, z, &sample) {
                    ticks.push(world);
                }
                return if sample.lava { self.blocks.lava } else { self.blocks.water };
            }
        }
        self.ore_vein(at, world, self.stone_at(x, y, z))
    }

    /// `block` where no structure reshapes the terrain, reading only the grids the cell
    /// `needs`. The squeezed density is positive exactly when the density is, and a block of
    /// rock never reads how positive, so its division is left to the few blocks between two
    /// aquifers, which add their pressure to it.
    #[inline(always)]
    fn plain_block(
        &self,
        at: &Cell<'_>,
        needs: [bool; 3],
        aquifer: &mut Aquifer<'_>,
        world: [i32; 3],
        ticks: &mut Vec<[i32; 3]>,
    ) -> u16 {
        let [x, y, z] = world;
        let density = if needs[DENSITY] { at.density() } else { 1.0 };
        // Under this the squeeze could round a positive density down to zero.
        let mut rock = density * 0.005 > 1.0e-30 || squeeze(density) > 0.0;
        let mut noodle = None;
        if needs[NOODLE] && rock && y >= MIN_Y + 4 && at.aux(AUX_NOODLE) >= 0.0 {
            let t = (at.aux(AUX_NOODLE_THICKNESS) + 1.0) * 0.5;
            let thickness = if t < 0.0 {
                0.05
            } else if t <= 1.0 {
                t * 0.05 + 0.05
            } else {
                0.1
            };
            let a = (at.aux(AUX_RIDGE_A) * 1.5).abs() - thickness;
            let b = (at.aux(AUX_RIDGE_B) * 1.5).abs() - thickness;
            let cut = b.max(a);
            if !(cut > 0.0) {
                rock = false;
                noodle = Some(cut);
            }
        }
        if !rock {
            let sample = aquifer.sample(x, y, z);
            let pushed = sample.density != 0.0
                && noodle.unwrap_or_else(|| squeeze(density)) + sample.density > 0.0;
            if !pushed {
                if y >= sample.level {
                    return self.blocks.air;
                }
                if aquifer.needs_tick(x, y, z, &sample) {
                    ticks.push(world);
                }
                return if sample.lava { self.blocks.lava } else { self.blocks.water };
            }
        }
        let stone = self.stone_at(x, y, z);
        if needs[VEIN] { self.ore_vein(at, world, stone) } else { stone }
    }

    #[inline(always)]
    fn ore_vein(&self, at: &Cell<'_>, world: [i32; 3], block: u16) -> u16 {
        let [x, y, z] = world;
        let veininess = at.aux(AUX_VEININESS);
        let vein = &self.blocks.veins[usize::from(veininess <= 0.0)];
        let height = y as f32;
        let low = height - vein.min_y as f32;
        if low < 0.0 {
            return block;
        }
        let high = vein.max_y as f32 - height;
        if high < 0.0 {
            return block;
        }
        let edge_distance = high.min(low) / 20.0;
        let edge = if 1.0 < edge_distance { 0.0 } else { edge_distance * 0.2 + -0.2 };
        let strength = veininess.abs();
        if !(edge + strength >= 0.4) {
            return block;
        }

        let mut random = self.ore.at(x, y, z);
        if !(random.float() <= 0.7) {
            return block;
        }
        let a = at.aux(AUX_VEIN_A).abs() + -0.08;
        let b = at.aux(AUX_VEIN_B).abs() + -0.08;
        if !(a.max(b) < 0.0) {
            return block;
        }

        let roll = random.float();
        let rich = (strength + -0.4) / 0.200_000_02;
        let richness = if rich < 0.0 {
            0.1
        } else if rich <= 1.0 {
            rich * 0.200_000_02 + 0.1
        } else {
            0.3
        };
        let gap = self.gap.sample(x as f32, height, z as f32);
        if richness > roll && gap >= -1.0 && gap.min(1.0) > -0.3 {
            return if random.float() < 0.02 { vein.raw } else { vein.ore };
        }
        vein.filler
    }

    /// Deepslate below y 0, stone from y 8, and a random mix between.
    #[inline(always)]
    fn stone_at(&self, x: i32, y: i32, z: i32) -> u16 {
        if y < 0 {
            return self.blocks.deepslate;
        }
        if y > 8 {
            return self.blocks.stone;
        }
        let mut random = self.deep.at(x, y, z);
        if 1.0 - y as f32 * 0.125 <= random.float() {
            self.blocks.stone
        } else {
            self.blocks.deepslate
        }
    }
}

/// Density and the auxiliary grids.
const GRIDS: usize = 8;

/// The groups of grids a block reads together: the density, the noodle caves' four and the ore
/// veins' three.
const DENSITY: usize = 0;
const NOODLE: usize = 1;
const VEIN: usize = 2;
/// Each grid's group, the density first and the auxiliary grids in their order.
const GROUP: [usize; GRIDS] = [DENSITY, NOODLE, NOODLE, NOODLE, NOODLE, VEIN, VEIN, VEIN];

#[inline(always)]
fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

/// A block's column in a cell: each grid already interpolated along z and x at the block's
/// bottom and top corners, and how far up between them it is.
struct Cell<'a> {
    ends: &'a [(f32, f32); GRIDS],
    ty: f32,
}

impl Cell<'_> {
    #[inline(always)]
    fn density(&self) -> f32 {
        let (low, high) = self.ends[0];
        lerp(self.ty, low, high)
    }

    #[inline(always)]
    fn aux(&self, index: usize) -> f32 {
        let (low, high) = self.ends[index + 1];
        lerp(self.ty, low, high)
    }
}

/// Draws 2 to 5 bedrock blocks per column, x outer and z inner. Surfaces continue from the same
/// generator, so the draws have to happen in this order.
pub fn bedrock_floor(random: &mut Mt, bedrock: u16, chunk: &mut Chunk) {
    for x in 0..16 {
        for z in 0..16 {
            let depth = random.int_n(BEDROCK_RANGE) + 2;
            for y in MIN_Y..MIN_Y + depth {
                chunk.set(x, y, z, bedrock);
            }
        }
    }
}
