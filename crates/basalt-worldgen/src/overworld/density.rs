//! The density grid: 5 x 41 x 5 corners per chunk, in cells 4 blocks wide and 8 tall. It covers
//! y -64 to 255, and everything above is air.

use super::MIN_Y;
use super::caves::{CaveNoises, RUN, Run, clamp_unit, sample_runs};
use super::climate::{Column, named};
use crate::noise::{Blended, GRID_XZ, GRID_Y, GridValues, Normal};
use crate::rand::{Positional, Xoroshiro};

pub const CELL_XZ: f32 = 4.0;
pub const CELL_Y: f32 = 8.0;
const MIN_CELL_Y: i32 = MIN_Y / 8;
const GRID_LEN: usize = GRID_XZ * GRID_Y * GRID_XZ;

/// Values kept alongside density for noodle caves and ore veins.
pub const AUX_NOODLE: usize = 0;
pub const AUX_NOODLE_THICKNESS: usize = 1;
pub const AUX_RIDGE_A: usize = 2;
pub const AUX_RIDGE_B: usize = 3;
pub const AUX_VEININESS: usize = 4;
pub const AUX_VEIN_A: usize = 5;
pub const AUX_VEIN_B: usize = 6;
const AUX_COUNT: usize = 7;

pub type DensityGrid = [f32; GRID_LEN];

/// Everything the fill interpolates.
pub struct Grids {
    pub density: Box<DensityGrid>,
    pub aux: Box<[DensityGrid; AUX_COUNT]>,
}

/// The noodle cave and ore vein noises.
pub struct OreNoises {
    noodle: Normal,
    noodle_thickness: Normal,
    ridge_a: Normal,
    ridge_b: Normal,
    veininess: Normal,
    vein_a: Normal,
    vein_b: Normal,
    pub gap: Normal,
    pub positional: Positional,
}

impl OreNoises {
    pub fn new(world: &Positional) -> Self {
        let noise = |name: &str, first| named(world, &format!("minecraft:{name}"), first, &[1.0]);
        let mut random: Xoroshiro = world.from_name("minecraft:ore");
        Self {
            noodle: noise("noodle", -8),
            noodle_thickness: noise("noodle_thickness", -8),
            ridge_a: noise("noodle_ridge_a", -7),
            ridge_b: noise("noodle_ridge_b", -7),
            veininess: noise("ore_veininess", -8),
            vein_a: noise("ore_vein_a", -7),
            vein_b: noise("ore_vein_b", -7),
            gap: noise("ore_gap", -5),
            positional: random.fork(),
        }
    }
}

/// The noises the density grid reads.
pub struct DensityNoises<'a> {
    pub blended: &'a Blended,
    pub caves: &'a CaveNoises,
    pub ores: &'a OreNoises,
}

impl DensityNoises<'_> {
    /// Fills the grids for a chunk. Auxiliary values stay 1 where density is below -150.
    #[inline(always)]
    pub fn fill(&self, chunk_x: i32, chunk_z: i32, columns: &[Column; 25], out: &mut Grids) {
        let mut base: GridValues = [0.0; GRID_LEN];
        let start = [(chunk_x * 4) as f32, MIN_CELL_Y as f32, (chunk_z * 4) as f32];
        self.blended.grid(&mut base, start);
        out.aux.iter_mut().for_each(|grid| grid.fill(1.0));

        let n = self.ores;
        let heights: [f32; GRID_Y] = std::array::from_fn(|j| (j as i32 + MIN_CELL_Y) as f32);
        let ys = heights.map(|cy| cy * CELL_Y);
        for i in 0..GRID_XZ {
            let cx = (chunk_x * 4 + i as i32) as f32;
            let x = cx * CELL_XZ;
            for k in 0..GRID_XZ {
                let cz = (chunk_z * 4 + k as i32) as f32;
                let z = cz * CELL_XZ;
                let column = columns[i * GRID_XZ + k];
                let first = (i * GRID_XZ + k) * GRID_Y;
                let mut d: [f32; GRID_Y] =
                    std::array::from_fn(|j| shaped(heights[j], &column) + base[first + j]);
                self.caves.route_column(x, z, &ys, &mut d);
                // The corners the fill reads the noodle and vein noises at.
                let mut filled = [0usize; GRID_Y];
                let mut count = 0;
                for (j, d) in d.into_iter().enumerate() {
                    let density = faded(d, j);
                    out.density[first + j] = density;
                    if !(density < -150.0) {
                        filled[count] = j;
                        count += 1;
                    }
                }
                let filled = &filled[..count];
                let run = |at: f32, scale: f32| -> Run { [at * scale; RUN] };
                let rise = |scale: f32| -> Run {
                    let mut run = [0.0; RUN];
                    filled.iter().zip(&mut run).for_each(|(&j, at)| *at = ys[j] * scale);
                    run
                };
                let (xs, zs) = ([x; RUN], [z; RUN]);
                let mut here = [0.0; RUN];
                filled.iter().zip(&mut here).for_each(|(&j, at)| *at = ys[j]);
                let (veins, fours, ridges) = (
                    (run(x, 1.5), rise(1.5), run(z, 1.5)),
                    (run(x, 4.0), rise(4.0), run(z, 4.0)),
                    (run(x, 2.666_666_7), rise(2.666_666_7), run(z, 2.666_666_7)),
                );
                let sampled = sample_runs(
                    [
                        (&n.noodle, &xs, &here, &zs),
                        (&n.noodle_thickness, &xs, &here, &zs),
                        (&n.ridge_a, &ridges.0, &ridges.1, &ridges.2),
                        (&n.ridge_b, &ridges.0, &ridges.1, &ridges.2),
                        (&n.veininess, &veins.0, &veins.1, &veins.2),
                        (&n.vein_a, &fours.0, &fours.1, &fours.2),
                        (&n.vein_b, &fours.0, &fours.1, &fours.2),
                    ],
                    count,
                );
                for (aux, sampled) in out.aux.iter_mut().zip(&sampled) {
                    for (&j, value) in filled.iter().zip(sampled) {
                        aux[first + j] = clamp_unit(*value);
                    }
                }
            }
        }
    }
}

/// A corner's density before the noise and the caves, from its column's terrain shape.
#[inline(always)]
fn shaped(cy: f32, column: &Column) -> f32 {
    let term = ((cy * CELL_Y) * -0.007_812_5 + 1.0 + column.offset + column.jag) * column.factor;
    if term > 0.0 { term * 4.0 } else { term }
}

/// The top two cells fade to -10, and the bottom three to +15.
#[inline(always)]
fn faded(mut d: f32, j: usize) -> f32 {
    let top = (GRID_Y - 1 - j) as f32 * 0.5;
    if top <= 1.0 {
        d = (d + 10.0) * top - 10.0;
    }
    let bottom = j as f32 / 3.0;
    if bottom <= 1.0 {
        d = (d - 15.0) * bottom + 15.0;
    }
    d
}

fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

fn at(grid: &DensityGrid, i: usize, j: usize, k: usize) -> f32 {
    grid[(i * GRID_XZ + k) * GRID_Y + j]
}

/// Reads a grid inside cell `(i, j, k)` at a block offset, along z, then x, then y.
pub fn interpolate(grid: &DensityGrid, cell: [usize; 3], offset: [usize; 3]) -> f32 {
    let [i, j, k] = cell;
    let (tx, ty, tz) = (0.25 * offset[0] as f32, 0.125 * offset[1] as f32, 0.25 * offset[2] as f32);
    let z00 = lerp(tz, at(grid, i, j, k), at(grid, i, j, k + 1));
    let z10 = lerp(tz, at(grid, i + 1, j, k), at(grid, i + 1, j, k + 1));
    let z01 = lerp(tz, at(grid, i, j + 1, k), at(grid, i, j + 1, k + 1));
    let z11 = lerp(tz, at(grid, i + 1, j + 1, k), at(grid, i + 1, j + 1, k + 1));
    lerp(ty, lerp(tx, z00, z10), lerp(tx, z01, z11))
}

/// The final shaping of density. Only its sign decides whether a block is solid.
#[inline(always)]
pub fn squeeze(density: f32) -> f32 {
    let x = density * 0.005;
    let x = if 1.0 < x { 1.0 } else { x.max(-1.0) };
    x * 0.5 + ((x * x) * x) / -24.0
}
