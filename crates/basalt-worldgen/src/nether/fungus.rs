//! Huge crimson and warped fungi (HugeFungusFeature, place sub_D2E7040) and the weeping vines
//! the crimson one hangs from its hat.

use serde_json::Value;

use super::decorate::Region;
use super::{HEIGHT, Nether, default, look};
use crate::blocks::{Flag, Registry};
use crate::rand::Mt;

/// One HugeFungusFeature registration.
pub(super) struct FungusKind {
    stem: u16,
    hat: u16,
    decor: u16,
    /// The crimson fungus hangs weeping vines from its hat.
    vines: bool,
}

/// The blocks the fungi, vines and plants look for or place.
pub(super) struct FungusBlocks {
    pub crimson_nylium: u16,
    pub warped_nylium: u16,
    crimson_fungus: u16,
    warped_fungus: u16,
    /// The vines by age.
    pub weeping_vines: [u16; 26],
    pub twisting_vines: [u16; 26],
    pub nether_wart: u16,
    pub warped_wart: u16,
    /// The other blocks a fungus may grow on (BDS's list at xmmword_F60E180).
    dirt: Vec<u16>,
    /// Block::isSolid (Block+113) and canBeBuiltOver (BlockType vtable +672), by state.
    pub solid: Vec<bool>,
    replaceable: Vec<bool>,
}

fn kind(registry: &Registry, stem: &str, hat: &str, vines: bool) -> Result<FungusKind, String> {
    Ok(FungusKind {
        stem: look(registry, stem, &[("pillar_axis", Value::from("y"))])?,
        hat: default(registry, hat)?,
        decor: default(registry, "minecraft:shroomlight")?,
        vines,
    })
}

pub(super) fn load(registry: &Registry) -> Result<(FungusKind, FungusKind, FungusBlocks), String> {
    let crimson = kind(registry, "minecraft:crimson_stem", "minecraft:nether_wart_block", true)?;
    let warped = kind(registry, "minecraft:warped_stem", "minecraft:warped_wart_block", false)?;
    let mut weeping_vines = [0; 26];
    let mut twisting_vines = [0; 26];
    for age in 0..26 {
        let a = Value::from(age as i32);
        weeping_vines[age] =
            look(registry, "minecraft:weeping_vines", &[("weeping_vines_age", a.clone())])?;
        twisting_vines[age] =
            look(registry, "minecraft:twisting_vines", &[("twisting_vines_age", a)])?;
    }
    let dirt = [
        "dirt",
        "grass_block",
        "podzol",
        "coarse_dirt",
        "mycelium",
        "dirt_with_roots",
        "moss_block",
        "pale_moss_block",
        "mud",
        "muddy_mangrove_roots",
        "farmland",
    ]
    .iter()
    .filter_map(|name| registry.default_state(&format!("minecraft:{name}")))
    .collect();
    let states = 0..registry.len() as u16;
    let replaceable = states.clone().map(|s| registry.has(s, Flag::BuiltOver)).collect();
    let solid = states.map(|s| registry.has(s, Flag::Solid)).collect();
    let get = |n: &str| default(registry, n);
    let blocks = FungusBlocks {
        crimson_nylium: get("minecraft:crimson_nylium")?,
        warped_nylium: get("minecraft:warped_nylium")?,
        crimson_fungus: get("minecraft:crimson_fungus")?,
        warped_fungus: get("minecraft:warped_fungus")?,
        weeping_vines,
        twisting_vines,
        nether_wart: get("minecraft:nether_wart_block")?,
        warped_wart: get("minecraft:warped_wart_block")?,
        dirt,
        solid,
        replaceable,
    };
    Ok((crimson, warped, blocks))
}

impl Nether {
    /// Whether a huge fungus may stand on a block.
    pub(super) fn grows_fungus(&self, block: u16) -> bool {
        let f = &self.fungi;
        block == self.ids.soul_soil
            || block == f.warped_nylium
            || block == f.crimson_nylium
            || f.dirt.contains(&block)
    }

    /// From the rule's position it walks down (up to 100 blocks) to a block it can grow on,
    /// then builds a stem, one block or (6%) three wide, and a hat whose lower three layers
    /// only fill the rim.
    pub(super) fn huge_fungus(
        &self,
        r: &mut Region,
        x: i32,
        y: i32,
        z: i32,
        random: &mut Mt,
        k: &FungusKind,
    ) {
        let f = &self.fungi;
        let mut height = random.int_n(10) + 4;
        if random.int_n(12) == 0 {
            height <<= 1;
        }
        let mut y = y;
        if y <= 0 || height + y + 1 >= HEIGHT {
            return;
        }
        let mut tries = 0;
        loop {
            if self.is_lava(r.at(x, y, z)) || self.is_lava(r.at(x, y - 1, z)) {
                return;
            }
            if self.grows_fungus(r.at(x, y - 1, z)) {
                break;
            }
            if tries == 100 {
                return;
            }
            y -= 1;
            if y <= 0 || height + y + 1 >= HEIGHT {
                return;
            }
            tries += 1;
        }
        let thick = random.float() < 0.06;
        let t = i32::from(thick);
        for dx in -t..=t {
            for dz in -t..=t {
                let corner = thick && dx.abs() == t && dz.abs() == t;
                for i in 0..height {
                    let (px, py, pz) = (x + dx, y + i, z + dz);
                    let b = r.at(px, py, pz);
                    if !f.replaceable[usize::from(b)]
                        && b != f.crimson_fungus
                        && b != f.warped_fungus
                    {
                        continue;
                    }
                    if !corner || random.float() < 0.1 {
                        r.set(px, py, pz, k.stem);
                    }
                }
            }
        }
        let hat_height = (random.int_n(height / 3 + 1) + 5).min(height);
        let start = height - hat_height;
        for yy in start..=height {
            let mut rad = 1;
            if yy < height - random.int_n(3) {
                rad = 2;
            }
            if hat_height >= 9 && yy < start + 4 {
                rad = 3;
            }
            let reach = rad + t;
            let lower = yy < start + 3;
            for dx in -reach..=reach {
                for dz in -reach..=reach {
                    let (px, py, pz) = (x + dx, y + yy, z + dz);
                    let b = usize::from(r.at(px, py, pz));
                    if f.solid[b] || !f.replaceable[b] {
                        continue;
                    }
                    let (edge_x, edge_z, top) =
                        (dx.abs() == reach, dz.abs() == reach, yy == height);
                    if lower {
                        if !edge_x && !edge_z && !top {
                            continue;
                        }
                        if r.at(px, py - 1, pz) == k.hat {
                            r.set(px, py, pz, k.hat);
                        } else if random.float() < 0.15 {
                            self.hat(r, [px, py, pz], k, 11, random);
                        }
                        continue;
                    }
                    let v = random.float();
                    if !edge_x && !edge_z && !top {
                        if v < 0.1 {
                            r.set(px, py, pz, k.decor);
                        } else if random.float() < 0.2 {
                            self.hat(r, [px, py, pz], k, 10, random);
                        }
                    } else if edge_x && edge_z {
                        if v < 0.7 {
                            self.hat(r, [px, py, pz], k, 12, random);
                        } else if random.float() < 0.02 {
                            r.set(px, py, pz, k.decor);
                        }
                    } else if v < 0.98 {
                        self.hat(r, [px, py, pz], k, 14, random);
                    } else if random.float() < 0.02 {
                        r.set(px, py, pz, k.decor);
                    }
                }
            }
        }
    }

    /// A hat block, from which the crimson fungus hangs vines one time in `vine_chance`.
    fn hat(
        &self,
        r: &mut Region,
        [x, y, z]: [i32; 3],
        k: &FungusKind,
        vine_chance: i32,
        random: &mut Mt,
    ) {
        r.set(x, y, z, k.hat);
        if k.vines && random.int_n(vine_chance) == 0 {
            self.hang_vines(r, x, y - 1, z, random);
        }
    }

    /// Weeping vines under a hat block, if it's air: usually up to four more below, now and
    /// then twice that, a fifth of the time just one.
    fn hang_vines(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        if r.at(x, y, z) != self.ids.air {
            return;
        }
        let mut length = random.int_n(5);
        if random.int_n(6) == 0 {
            length <<= 1;
        }
        if random.int_n(5) == 0 {
            length = 1;
        }
        self.weeping_column(r, x, y, z, length, 23, 25, random);
    }

    /// A weeping vine column (sub_CE61DF0) down from a position: length + 1 blocks at most,
    /// each of an age in [min, max), stopping above the first block that isn't air.
    pub(super) fn weeping_column(
        &self,
        r: &mut Region,
        x: i32,
        y: i32,
        z: i32,
        length: i32,
        min: i32,
        max: i32,
        random: &mut Mt,
    ) {
        let mut y = y;
        for i in 0..=length {
            if r.at(x, y, z) == self.ids.air {
                let mut age = min;
                if max > min {
                    age += random.int_n(max - min);
                }
                r.set(x, y, z, self.fungi.weeping_vines[age as usize]);
                if i == length || r.at(x, y - 1, z) != self.ids.air {
                    return;
                }
            }
            y -= 1;
        }
    }
}
