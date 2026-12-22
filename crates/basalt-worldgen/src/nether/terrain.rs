//! The old 3D-noise terrain (sub_5161D20): a selector noise blends two limit noises on a grid
//! of 5 by 17 by 5 corners, 4 blocks apart across and 8 tall, less a height falloff that closes
//! the floor and the roof.

use super::{Nether, NetherChunk, SEA_LEVEL};
use crate::noise::{GRID_XZ, blend, limits_wanted};

const GRID_Y: usize = 17;
/// The selector's and the limits' input scales, per octave amplitude 1.
const SELECTOR_XZ: f32 = 8.55515;
const SELECTOR_Y: f32 = 34.220596;
const LIMIT_XZ: f32 = 684.412;
const LIMIT_Y: f32 = 2053.2358;
/// Brings a limit noise to density units: 1 / 512.
const LIMIT_SCALE: f32 = 0.001953125;
const SIZE: usize = GRID_XZ * GRID_Y * GRID_XZ;
/// The sine table's steps per radian.
const SIN_TURN: f32 = 10430.378;

/// What each corner at grid height j loses: a cosine over the height, pulled down hard within
/// four corners of the floor and the roof.
fn falloff() -> [f32; GRID_Y] {
    std::array::from_fn(|j| {
        let d = if j >= 9 { 16.0 - j as f32 } else { j as f32 };
        // BDS's 65536-entry sine table read a quarter turn on: a cosine.
        let a = ((j as f32 * 3.1415927) * 6.0) / 17.0 * SIN_TURN;
        let index = (a + 16384.0) as i32 as u16;
        let cos = (f64::from(index) * (2.0 * std::f64::consts::PI / 65536.0)).sin() as f32;
        let mut v = cos + cos;
        if d < 4.0 {
            v += (4.0 - d) * (4.0 - d) * (4.0 - d) * -10.0;
        }
        v
    })
}

fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

fn at(d: &[f32; SIZE], i: usize, j: usize, k: usize) -> f32 {
    d[(i * GRID_XZ + k) * GRID_Y + j]
}

impl Nether {
    /// Netherrack where the density is positive, lava below the sea level and air above.
    #[inline(always)]
    pub(super) fn fill_terrain(&self, chunk_x: i32, chunk_z: i32, chunk: &mut NetherChunk) {
        let (mut sel, mut lo, mut hi) = ([0.0f32; SIZE], [0.0f32; SIZE], [0.0f32; SIZE]);
        let start = [(chunk_x * 4) as f32, 0.0, (chunk_z * 4) as f32];
        self.selector.add_grid(&mut sel, GRID_XZ, GRID_Y, start, SELECTOR_XZ, SELECTOR_Y);
        // Most corners take one limit noise alone, and the top corners neither.
        let (mut wants_lo, mut wants_hi) = ([false; SIZE], [false; SIZE]);
        limits_wanted(&sel, &mut wants_lo, &mut wants_hi);
        for top in (GRID_Y - 1..SIZE).step_by(GRID_Y) {
            (wants_lo[top], wants_hi[top]) = (false, false);
        }
        self.min_limit.add_grid_where(&mut lo, GRID_XZ, GRID_Y, start, LIMIT_XZ, LIMIT_Y, &wants_lo);
        self.max_limit.add_grid_where(&mut hi, GRID_XZ, GRID_Y, start, LIMIT_XZ, LIMIT_Y, &wants_hi);
        let fall = falloff();
        let mut d = [0.0f32; SIZE];
        for (i, out) in d.iter_mut().enumerate() {
            let j = i % GRID_Y;
            if j == GRID_Y - 1 {
                // The top corner is always -10: its value times 0, less 10.
                *out = -10.0;
                continue;
            }
            let mut v = lo[i] * LIMIT_SCALE;
            let t = blend(sel[i]);
            if t >= 0.0 {
                if t <= 1.0 {
                    v += (hi[i] * 0.001953125 - v) * t;
                } else {
                    v = hi[i] * LIMIT_SCALE;
                }
            }
            v -= fall[j];
            // The two corners below the top slide toward -10.
            if j == GRID_Y - 3 {
                v = v * 0.6666667 + -3.3333335;
            } else if j == GRID_Y - 2 {
                v = v * 0.33333334 + -6.666667;
            }
            *out = v;
        }
        let ids = self.ids;
        for i in 0..GRID_XZ - 1 {
            for k in 0..GRID_XZ - 1 {
                for j in 0..GRID_Y - 1 {
                    for dx in 0..4 {
                        let tx = 0.25 * dx as f32;
                        for dz in 0..4 {
                            let tz = 0.25 * dz as f32;
                            let z00 = lerp(tz, at(&d, i, j, k), at(&d, i, j, k + 1));
                            let z10 = lerp(tz, at(&d, i + 1, j, k), at(&d, i + 1, j, k + 1));
                            let z01 = lerp(tz, at(&d, i, j + 1, k), at(&d, i, j + 1, k + 1));
                            let z11 =
                                lerp(tz, at(&d, i + 1, j + 1, k), at(&d, i + 1, j + 1, k + 1));
                            let (low, high) = (lerp(tx, z00, z10), lerp(tx, z01, z11));
                            for dy in 0..8 {
                                let y = (j * 8 + dy) as i32;
                                let mut block = if y >= SEA_LEVEL { ids.air } else { ids.lava };
                                if lerp(0.125 * dy as f32, low, high) > 0.0 {
                                    block = ids.netherrack;
                                }
                                chunk.set(i * 4 + dx, y, k * 4 + dz, block);
                            }
                        }
                    }
                }
            }
        }
    }
}
