//! The old 3D-noise terrain (sub_5195000, filled by sub_5195960): a selector noise blends two
//! limit noises on a grid of 3 by 33 by 3 corners, 8 blocks apart across and 4 tall, plus the
//! column's island height, slid down to nothing at the bottom and the top. Each product rounds
//! to f32 on its own, as BDS's does.

use super::{End, EndChunk};
use crate::noise::{blend, limits_wanted};

const GRID_XZ: usize = 3;
const GRID_Y: usize = 33;
const SIZE: usize = GRID_XZ * GRID_Y * GRID_XZ;
/// The selector's and the limits' input scales, per octave amplitude 1.
const SELECTOR_XZ: f32 = 17.1103;
const SELECTOR_Y: f32 = 4.277575;
const LIMIT_XZ: f32 = 1368.824;
const LIMIT_Y: f32 = 684.412;
/// Brings the limit noises to density units: 1 / 512.
const LIMIT_SCALE: f32 = 0.001953125;
/// Added to every corner before the island height.
const DENSITY_OFFSET: f32 = -8.0;
/// Blocks between grid corners.
const CELL_XZ: usize = 8;
const CELL_Y: usize = 4;

// The islands (sub_5196720): the main island is a cone around the origin; outer islands stand
// on chunks more than 64 chunks out where the island noise is below -0.9.
const ISLAND_MAX: f32 = 80.0;
const ISLAND_MIN: f32 = -100.0;
const ISLAND_PEAK: f32 = 100.0;
const MAIN_ISLAND_SLOPE: f32 = -8.0;
const OUTER_REACH: i32 = 12;
/// 64 chunks, squared.
pub(super) const OUTER_CHUNKS2: i64 = 64 * 64;
const OUTER_NOISE: f32 = -0.9;

/// The factor and offset BDS applies to a corner at each grid height, as the binary stores
/// them: the bottom eight slide toward -30, the top eighteen toward -3000.
fn slide(j: usize) -> Option<(f32, f32)> {
    let bits: (u32, u32) = match j {
        0 => (0xbe12_4928, 0xc209_2493),
        1 => (0, 0xc1f0_0000),
        2 => (0x3e12_4924, 0xc1cd_b6dc),
        3 => (0x3e92_4924, 0xc1ab_6db7),
        4 => (0x3edb_6db6, 0xc189_2493),
        5 => (0x3f12_4924, 0xc14d_b6dc),
        6 => (0x3f36_db6e, 0xc109_2493),
        7 => (0x3f5b_6db7, 0xc089_2493),
        15 => (0x3f7c_0000, 0xc23b_8000),
        16 => (0x3f78_0000, 0xc2bb_8000),
        17 => (0x3f74_0000, 0xc30c_a000),
        18 => (0x3f70_0000, 0xc33b_8000),
        19 => (0x3f6c_0000, 0xc36a_6000),
        20 => (0x3f68_0000, 0xc38c_a000),
        21 => (0x3f64_0000, 0xc3a4_1000),
        22 => (0x3f60_0000, 0xc3bb_8000),
        23 => (0x3f5c_0000, 0xc3d2_f000),
        24 => (0x3f58_0000, 0xc3ea_6000),
        25 => (0x3f54_0000, 0xc400_e800),
        26 => (0x3f50_0000, 0xc40c_a000),
        27 => (0x3f4c_0000, 0xc418_5800),
        28 => (0x3f48_0000, 0xc424_1000),
        29 => (0x3f44_0000, 0xc42f_c800),
        30 => (0x3f40_0000, 0xc43b_8000),
        31 => (0x3f3c_0000, 0xc447_3800),
        32 => (0x3f38_0000, 0xc452_f000),
        _ => return None,
    };
    Some((f32::from_bits(bits.0), f32::from_bits(bits.1)))
}

fn sqrt(v: f32) -> f32 {
    f64::from(v).sqrt() as f32
}

fn clamp_island(v: f32) -> f32 {
    if v > ISLAND_MAX { ISLAND_MAX } else { v.max(ISLAND_MIN) }
}

impl End {
    /// The height the islands add at a grid column of a chunk, in cells of 8 blocks: the main
    /// island's cone, or the highest of the outer islands within 12 chunks.
    fn island_height(&self, cx: i32, cz: i32, gx: i32, gz: i32) -> f32 {
        let (x, z) = ((gx + 2 * cx) as f32, (gz + 2 * cz) as f32);
        let mut h = clamp_island(sqrt(x * x + z * z) * MAIN_ISLAND_SLOPE + ISLAND_PEAK);
        for dx in -OUTER_REACH..=OUTER_REACH {
            let ix = cx + dx;
            let ddx = (gx - 2 * dx) as f32;
            for dz in -OUTER_REACH..=OUTER_REACH {
                let iz = cz + dz;
                if i64::from(ix) * i64::from(ix) + i64::from(iz) * i64::from(iz) <= OUTER_CHUNKS2 {
                    continue;
                }
                if self.island.sample_2(ix as f32, iz as f32) >= OUTER_NOISE {
                    continue;
                }
                let size = ((3439u32.wrapping_mul(ix.unsigned_abs()))
                    .wrapping_add(147u32.wrapping_mul(iz.unsigned_abs()))
                    % 13
                    + 9) as i32 as f32;
                let ddz = (gz - 2 * dz) as f32;
                h = clamp_island(ISLAND_PEAK - sqrt(ddz * ddz + ddx * ddx) * size).max(h);
            }
        }
        h
    }

    /// The island height at a chunk's middle, as the decoration reads it.
    pub(super) fn chunk_island_height(&self, cx: i32, cz: i32) -> f32 {
        self.island_height(cx, cz, 1, 1)
    }

    /// End stone where the density is positive.
    #[inline(always)]
    pub(super) fn fill_terrain(&self, cx: i32, cz: i32, chunk: &mut EndChunk) {
        let (mut sel, mut lo, mut hi) = ([0.0f32; SIZE], [0.0f32; SIZE], [0.0f32; SIZE]);
        let start = [(2 * cx) as f32, 0.0, (2 * cz) as f32];
        self.selector.add_grid(&mut sel, GRID_XZ, GRID_Y, start, SELECTOR_XZ, SELECTOR_Y);
        // Most corners take one limit noise alone.
        let (mut wants_lo, mut wants_hi) = ([false; SIZE], [false; SIZE]);
        limits_wanted(&sel, &mut wants_lo, &mut wants_hi);
        self.min_limit.add_grid_where(&mut lo, GRID_XZ, GRID_Y, start, LIMIT_XZ, LIMIT_Y, &wants_lo);
        self.max_limit.add_grid_where(&mut hi, GRID_XZ, GRID_Y, start, LIMIT_XZ, LIMIT_Y, &wants_hi);
        let mut d = [0.0f32; SIZE];
        for gx in 0..GRID_XZ {
            for gz in 0..GRID_XZ {
                let h = self.island_height(cx, cz, gx as i32, gz as i32);
                let base = (gx * GRID_XZ + gz) * GRID_Y;
                for j in 0..GRID_Y {
                    let i = base + j;
                    let (l, u) = (lo[i] * LIMIT_SCALE, hi[i] * LIMIT_SCALE);
                    let t = blend(sel[i]);
                    let mut v = l;
                    if t >= 0.0 {
                        v = if t <= 1.0 { (u - l) * t + l } else { u };
                    }
                    v = (v + DENSITY_OFFSET) + h;
                    if let Some((factor, offset)) = slide(j) {
                        v = v * factor + offset;
                    }
                    d[i] = v;
                }
            }
        }
        let corner = |gx: usize, gz: usize, j: usize| d[(gx * GRID_XZ + gz) * GRID_Y + j];
        for gx in 0..GRID_XZ - 1 {
            for gz in 0..GRID_XZ - 1 {
                for j in 0..GRID_Y - 1 {
                    let (c00, c01) = (corner(gx, gz, j), corner(gx, gz + 1, j));
                    let (c10, c11) = (corner(gx + 1, gz, j), corner(gx + 1, gz + 1, j));
                    let (u00, u01) = (corner(gx, gz, j + 1), corner(gx, gz + 1, j + 1));
                    let (u10, u11) = (corner(gx + 1, gz, j + 1), corner(gx + 1, gz + 1, j + 1));
                    let (dz0, dz1) = (c01 - c00, c11 - c10);
                    let (uz0, uz1) = (u01 - u00, u11 - u10);
                    for zi in 0..CELL_XZ {
                        let tz = zi as f32 / CELL_XZ as f32;
                        let a = dz0 * tz + c00;
                        let b = (dz1 * tz + c10) - a;
                        let au = uz0 * tz + u00;
                        let bu = (tz * uz1 + u10) - au;
                        for xi in 0..CELL_XZ {
                            let tx = xi as f32 / CELL_XZ as f32;
                            let low = b * tx + a;
                            let dy = (tx * bu + au) - low;
                            for yi in 0..CELL_Y {
                                if dy * (yi as f32 / CELL_Y as f32) + low > 0.0 {
                                    let y = (j * CELL_Y + yi) as i32;
                                    chunk.set(
                                        gx * CELL_XZ + xi,
                                        y,
                                        gz * CELL_XZ + zi,
                                        self.end_stone,
                                    );
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The End's terrain noises on their own, for asking whether the bare terrain has ground in a
/// chunk: TheEndGenerator's heights (its vtable +376, sub_541E610) before any feature, which
/// the end gateways' exit search reads (sub_4B7E520), so the small islands don't count.
pub struct EndGround {
    min_limit: crate::noise::LegacyOctaves,
    max_limit: crate::noise::LegacyOctaves,
    selector: crate::noise::LegacyOctaves,
    island: crate::noise::Simplex,
}

impl EndGround {
    /// The noises as `End::new` draws them from the seed.
    pub fn new(seed: i64) -> Self {
        let mut random = crate::rand::Mt::new(seed as u32);
        let min_limit = crate::noise::LegacyOctaves::new(&mut random, 16);
        let max_limit = crate::noise::LegacyOctaves::new(&mut random, 16);
        let selector = crate::noise::LegacyOctaves::new(&mut random, 8);
        let island = crate::noise::Simplex::new(&mut random);
        Self { min_limit, max_limit, selector, island }
    }

    /// Whether the terrain puts a block above y 0 in the chunk: the heights' highest, less
    /// one, isn't 0.
    pub fn has_ground(&self, cx: i32, cz: i32) -> bool {
        let (mut sel, mut lo, mut hi) = ([0.0f32; SIZE], [0.0f32; SIZE], [0.0f32; SIZE]);
        let start = [(2 * cx) as f32, 0.0, (2 * cz) as f32];
        self.selector.add_grid(&mut sel, GRID_XZ, GRID_Y, start, SELECTOR_XZ, SELECTOR_Y);
        // Most corners take one limit noise alone.
        let (mut wants_lo, mut wants_hi) = ([false; SIZE], [false; SIZE]);
        limits_wanted(&sel, &mut wants_lo, &mut wants_hi);
        self.min_limit.add_grid_where(&mut lo, GRID_XZ, GRID_Y, start, LIMIT_XZ, LIMIT_Y, &wants_lo);
        self.max_limit.add_grid_where(&mut hi, GRID_XZ, GRID_Y, start, LIMIT_XZ, LIMIT_Y, &wants_hi);
        let mut d = [0.0f32; SIZE];
        for gx in 0..GRID_XZ {
            for gz in 0..GRID_XZ {
                let h = self.island_height(cx, cz, gx as i32, gz as i32);
                let base = (gx * GRID_XZ + gz) * GRID_Y;
                for j in 0..GRID_Y {
                    let i = base + j;
                    let (l, u) = (lo[i] * LIMIT_SCALE, hi[i] * LIMIT_SCALE);
                    let t = blend(sel[i]);
                    let mut v = l;
                    if t >= 0.0 {
                        v = if t <= 1.0 { (u - l) * t + l } else { u };
                    }
                    v = (v + DENSITY_OFFSET) + h;
                    if let Some((factor, offset)) = slide(j) {
                        v = v * factor + offset;
                    }
                    d[i] = v;
                }
            }
        }
        let corner = |gx: usize, gz: usize, j: usize| d[(gx * GRID_XZ + gz) * GRID_Y + j];
        for gx in 0..GRID_XZ - 1 {
            for gz in 0..GRID_XZ - 1 {
                for j in 0..GRID_Y - 1 {
                    let (c00, c01) = (corner(gx, gz, j), corner(gx, gz + 1, j));
                    let (c10, c11) = (corner(gx + 1, gz, j), corner(gx + 1, gz + 1, j));
                    let (u00, u01) = (corner(gx, gz, j + 1), corner(gx, gz + 1, j + 1));
                    let (u10, u11) = (corner(gx + 1, gz, j + 1), corner(gx + 1, gz + 1, j + 1));
                    let (dz0, dz1) = (c01 - c00, c11 - c10);
                    let (uz0, uz1) = (u01 - u00, u11 - u10);
                    for zi in 0..CELL_XZ {
                        let tz = zi as f32 / CELL_XZ as f32;
                        let a = dz0 * tz + c00;
                        let b = (dz1 * tz + c10) - a;
                        let au = uz0 * tz + u00;
                        let bu = (tz * uz1 + u10) - au;
                        for xi in 0..CELL_XZ {
                            let tx = xi as f32 / CELL_XZ as f32;
                            let low = b * tx + a;
                            let dy = (tx * bu + au) - low;
                            for yi in 0..CELL_Y {
                                let y = j * CELL_Y + yi;
                                if y > 0 && dy * (yi as f32 / CELL_Y as f32) + low > 0.0 {
                                    return true;
                                }
                            }
                        }
                    }
                }
            }
        }
        false
    }

    fn island_height(&self, cx: i32, cz: i32, gx: i32, gz: i32) -> f32 {
        let (x, z) = ((gx + 2 * cx) as f32, (gz + 2 * cz) as f32);
        let mut h = clamp_island(sqrt(x * x + z * z) * MAIN_ISLAND_SLOPE + ISLAND_PEAK);
        for dx in -OUTER_REACH..=OUTER_REACH {
            let ix = cx + dx;
            let ddx = (gx - 2 * dx) as f32;
            for dz in -OUTER_REACH..=OUTER_REACH {
                let iz = cz + dz;
                if i64::from(ix) * i64::from(ix) + i64::from(iz) * i64::from(iz) <= OUTER_CHUNKS2 {
                    continue;
                }
                if self.island.sample_2(ix as f32, iz as f32) >= OUTER_NOISE {
                    continue;
                }
                let size = ((3439u32.wrapping_mul(ix.unsigned_abs()))
                    .wrapping_add(147u32.wrapping_mul(iz.unsigned_abs()))
                    % 13
                    + 9) as i32 as f32;
                let ddz = (gz - 2 * dz) as f32;
                h = clamp_island(ISLAND_PEAK - sqrt(ddz * ddz + ddx * ddx) * size).max(h);
            }
        }
        h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bare_ground_query_agrees_with_the_terrain() {
        let data = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
        let end = End::new(12345, &data).unwrap();
        let ground = EndGround::new(12345);
        let mut seen = [0; 2];
        let chunks = (-3..=3).map(|c| (c, c)).chain((60..140).step_by(4).map(|c| (c, -c / 2)));
        for (cx, cz) in chunks {
            let chunk = end.terrain(cx, cz);
            let air = chunk.block(0, 255, 0);
            let any = (1..128).any(|y| {
                (0..16).any(|x| (0..16).any(|z| chunk.block(x, y, z) != air))
            });
            assert_eq!(ground.has_ground(cx, cz), any, "chunk {cx} {cz}");
            seen[usize::from(any)] += 1;
        }
        assert!(seen[0] > 0 && seen[1] > 0, "both kinds of chunk were tried: {seen:?}");
    }
}
