//! Weeping and twisting vine clusters.

use super::Nether;
use super::decorate::Region;
use crate::rand::Mt;

const FACES: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

/// A cluster column's length: one to seven, now and then doubled, a fifth of the time one.
fn vine_length(random: &mut Mt) -> i32 {
    let mut length = random.int_n(7) + 1;
    if random.int_n(6) == 0 {
        length <<= 1;
    }
    if random.int_n(5) == 0 {
        length = 1;
    }
    length
}

impl Nether {
    /// Whether a block holds up weeping vines: netherrack or nether wart.
    fn vine_ceiling(&self, block: u16) -> bool {
        block == self.ids.netherrack || block == self.fungi.nether_wart
    }

    /// WeepingVinesClusterFeature (sub_4DE7B20): nether wart under netherrack or wart, 200
    /// tries to grow the wart along the ceiling (air next to exactly one of them), then 100
    /// tries to hang vines from netherrack or wart.
    pub(super) fn weeping_vines(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        let wart = self.fungi.nether_wart;
        if r.at(x, y, z) != self.ids.air || !self.vine_ceiling(r.at(x, y + 1, z)) {
            return;
        }
        r.set(x, y, z, wart);
        for _ in 0..200 {
            let px = x + random.int_n(12) - 6;
            let py = y + random.int_n(7) - 5;
            let pz = z + random.int_n(12) - 6;
            if r.at(px, py, pz) != self.ids.air {
                continue;
            }
            let count = FACES
                .iter()
                .filter(|[a, b, c]| self.vine_ceiling(r.at(px + a, py + b, pz + c)))
                .count();
            if count == 1 {
                r.set(px, py, pz, wart);
            }
        }
        for _ in 0..100 {
            let px = x - 8 + random.int_n(16);
            let py = y - 8 + random.int_n(9);
            let pz = z - 8 + random.int_n(16);
            if r.at(px, py, pz) != self.ids.air || !self.vine_ceiling(r.at(px, py + 1, pz)) {
                continue;
            }
            let length = vine_length(random);
            self.weeping_column(r, px, py, pz, length, 17, 25, random);
        }
    }

    /// TwistingVinesClusterFeature (sub_49C6C50): 100 tries around the position, each growing
    /// a column of twisting vines up from netherrack, warped nylium or warped wart.
    pub(super) fn twisting_vines(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        let f = &self.fungi;
        for _ in 0..100 {
            // Each horizontal offset is the difference of two raw draws mod 10, less 5, x then
            // z, then y.
            let a = (random.next_u32() % 10) as i32;
            let dx = a - (random.next_u32() % 10) as i32;
            let a = (random.next_u32() % 10) as i32;
            let dz = a - (random.next_u32() % 10) as i32;
            let dy = random.int_n(5);
            let (px, mut py, pz) = (x + dx - 5, y + dy - 4, z + dz - 5);
            if r.at(px, py, pz) != self.ids.air {
                continue;
            }
            let below = r.at(px, py - 1, pz);
            if below != self.ids.netherrack && below != f.warped_nylium && below != f.warped_wart {
                continue;
            }
            let length = vine_length(random);
            for i in 0..=length {
                if r.at(px, py, pz) == self.ids.air {
                    r.set(px, py, pz, f.twisting_vines[random.int_n(25) as usize]);
                    if i == length || r.at(px, py + 1, pz) != self.ids.air {
                        break;
                    }
                }
                py += 1;
            }
        }
    }
}
