//! The basalt deltas' and the soul sand valley's features: deltas, basalt columns and basalt
//! pillars.

use super::decorate::Region;
use super::{HEIGHT, Nether};
use crate::blocks::Flag;
use crate::rand::Mt;

/// The four sides: west, east, north, south.
const SIDES: [[i32; 2]; 4] = [[-1, 0], [1, 0], [0, -1], [0, 1]];

impl Nether {
    /// The solid flag of a block's material, which the basalt features use to pick a search
    /// direction; the block's own flag (Block+113) is `fungi.solid`.
    fn material_solid(&self, block: u16) -> bool {
        self.registry.has(block, Flag::MaterialSolid)
    }

    /// DeltaFeature (sub_499D080). From the position it searches up (inside solid blocks) or
    /// down (inside liquid) for air over solid ground; there, in a diamond of a random size,
    /// every enclosed air-topped block gets magma when the delta has a rim, and lava goes at
    /// the rim offset from it.
    pub(super) fn delta(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        let ids = self.ids;
        let step = if self.material_solid(r.at(x, y, z)) { 1 } else { -1 };
        let mut y = y;
        while (2..HEIGHT).contains(&y) {
            if r.at(x, y, z) == ids.air {
                break;
            }
            y += step;
            if y <= 1 {
                return;
            }
        }
        if !(2..HEIGHT).contains(&y) {
            return;
        }
        let below = r.at(x, y - 1, z);
        if below == ids.bedrock || below == ids.air || below == ids.lava {
            return;
        }
        let v = random.float();
        let (mut rim_x, mut rim_z) = (0, 0);
        if v < 0.9 {
            rim_x = random.int_n(3);
            rim_z = random.int_n(3);
        }
        let rim = v < 0.9 && rim_x != 0 && rim_z != 0;
        let size_x = random.int_n(4) + 3;
        let size_z = random.int_n(4) + 3;
        let reach = size_x.max(size_z);
        for dx in -size_x..=size_x {
            for dz in -size_z..=size_z {
                if dx.abs() + dz.abs() > reach {
                    continue;
                }
                let (px, pz) = (x + dx, z + dz);
                if !self.delta_clear(r, px, y, pz) {
                    continue;
                }
                if rim {
                    r.set(px, y, pz, ids.magma);
                }
                let (qx, qz) = (px + rim_x, pz + rim_z);
                if self.delta_clear(r, qx, y, qz) {
                    r.set(qx, y, qz, ids.lava);
                }
            }
        }
    }

    /// The delta's enclosure test: not lava, air above, and the five other neighbours not air.
    fn delta_clear(&self, r: &Region, x: i32, y: i32, z: i32) -> bool {
        let air = self.ids.air;
        if r.at(x, y, z) == self.ids.lava || r.at(x, y + 1, z) != air {
            return false;
        }
        [[0, -1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]]
            .iter()
            .all(|[dx, dy, dz]| r.at(x + dx, y + dy, z + dz) != air)
    }

    /// BasaltColumnsFeature (sub_4985E50). From the position it searches down to a non-solid
    /// block over a solid one, then makes 50 (or, a tenth of the time, 15 further apart) column
    /// clusters around it; each raises one basalt column from basalt or blackstone ground,
    /// shorter further from the cluster's centre.
    pub(super) fn basalt_columns(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        let mut y = y;
        loop {
            if y <= 0 || y >= HEIGHT {
                return;
            }
            if !self.material_solid(r.at(x, y, z))
                && self.fungi.solid[usize::from(r.at(x, y - 1, z))]
            {
                break;
            }
            y -= 1;
        }
        let tall = random.float() >= 0.3;
        // The short column's height is drawn either way.
        let (mut reach, mut height) = (1, random.int_n(4) + 1);
        if tall {
            (reach, height) = (2, random.int_n(6) + 5);
        }
        let (mut count, mut spread, mut off) = (15, 17, -8);
        if random.float() < 0.9 {
            (count, spread, off) = (50, 11, -5);
        }
        for _ in 0..count {
            let cx = x + off + random.int_n(spread);
            let cz = z + off + random.int_n(spread);
            let left = height - ((cx - x).abs() + (cz - z).abs());
            if left <= 0 {
                continue;
            }
            let rad = reach + random.int_n(reach);
            self.column_cluster(r, cx, y, cz, rad, left);
        }
    }

    /// Tries the columns within `rad` of a centre, each searching from `y0` toward a free spot
    /// over solid ground for at most its distance from the centre in steps, and raises basalt
    /// at the first one standing on basalt or blackstone.
    fn column_cluster(&self, r: &mut Region, cx: i32, y0: i32, cz: i32, rad: i32, left: i32) {
        for ddx in -rad..=rad {
            for ddz in -rad..=rad {
                let (px, pz) = (cx + ddx, cz + ddz);
                let k = ddx.abs() + ddz.abs();
                let step = if self.material_solid(r.at(px, y0, pz)) { 1 } else { -1 };
                if y0 <= 0 {
                    continue;
                }
                let (mut y, mut budget) = (y0, k);
                while y < HEIGHT && budget > 0 {
                    let below = r.at(px, y - 1, pz);
                    if !self.material_solid(r.at(px, y, pz)) && self.fungi.solid[usize::from(below)]
                    {
                        if below != self.ids.blackstone && !self.basalt_states[usize::from(below)] {
                            break;
                        }
                        let mut h = left - k / 2;
                        while h >= 0 && y < HEIGHT && r.at(px, y, pz) != self.ids.bedrock {
                            r.set(px, y, pz, self.ids.basalt);
                            h -= 1;
                            y += 1;
                        }
                        // BDS ends the cluster after its first column.
                        return;
                    }
                    if y + step <= 0 {
                        break;
                    }
                    y += step;
                    budget -= 1;
                }
            }
        }
    }

    /// BasaltPillarFeature (sub_49864B0). In air under soul sand, soul soil or netherrack it
    /// hangs a basalt column down to the ground, with side pieces wherever a side is air under
    /// something, then spreads a base of basalt over the ground around the column's foot.
    pub(super) fn basalt_pillar(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        let ids = self.ids;
        let air = ids.air;
        if r.at(x, y, z) != air {
            return;
        }
        let above = r.at(x, y + 1, z);
        if above != ids.soul_sand && above != ids.soul_soil && above != ids.netherrack {
            return;
        }
        let mut side = [0.0f32; 4];
        for s in &mut side {
            *s = random.float();
        }
        // BDS draws a float it compares with 100, always below, before the column and after
        // each step.
        random.float();
        for s in &mut side {
            *s = *s * 0.07999998 + 0.87;
        }
        let basalt = ids.basalt;
        let mut y = y;
        r.set(x, y, z, basalt);
        loop {
            for (i, [dx, dz]) in SIDES.iter().enumerate() {
                let (sx, sz) = (x + dx, z + dz);
                if side[i] > random.float() && r.at(sx, y, sz) == air && r.at(sx, y + 1, sz) != air
                {
                    r.set(sx, y, sz, basalt);
                }
            }
            y -= 1;
            random.float();
            if r.at(x, y, z) != air || r.at(x, y + 1, z) == air {
                break;
            }
            r.set(x, y, z, basalt);
        }
        // y is the ground under the column now: basalt on each side that stands on something.
        for [dx, dz] in SIDES {
            if r.at(x + dx, y, z + dz) != air {
                r.set(x + dx, y + 1, z + dz, basalt);
            }
        }
        for i in -3i32..=3 {
            for j in -3..=3 {
                if random.int_n(10) < (i * j).abs() {
                    continue;
                }
                let mut py = y;
                for _ in 0..3 {
                    if r.at(x + i, py - 1, z + j) != air {
                        r.set(x + i, py, z + j, basalt);
                        break;
                    }
                    py -= 1;
                }
            }
        }
    }
}
