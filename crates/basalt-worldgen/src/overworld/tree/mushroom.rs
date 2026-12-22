//! Huge mushrooms, with flat brown caps and domed red ones.

use std::collections::BTreeMap;

use serde_json::Value;

use super::Placed;
use crate::blocks::Registry;
use crate::overworld::feature::{Feature, FeatureWorld};
use crate::overworld::{MAX_Y, MIN_Y};
use crate::rand::Mt;

/// `huge_mushroom_bits` runs like a numpad: 1 is the -x -z corner, 5 the top, 9 the +x +z corner.
const INSIDE: usize = 0;
const CORNER_NW: i32 = 1;
const CORNER_NE: i32 = 3;
const TOP: i32 = 5;
const CORNER_SW: i32 = 7;
const CORNER_SE: i32 = 9;
const STEM: usize = 10;
const ROW: i32 = 3;
const BITS: usize = 11;
const CAP_RADIUS: i32 = 3;
const SOILS: [&str; 9] = [
    "dirt",
    "coarse_dirt",
    "grass_block",
    "podzol",
    "mycelium",
    "dirt_with_roots",
    "moss_block",
    "mud",
    "muddy_mangrove_roots",
];

pub(super) struct HugeMushroom {
    brown: [u16; BITS],
    red: [u16; BITS],
    stem: u16,
    plants: [u16; 2],
    soil: Vec<u16>,
}

impl HugeMushroom {
    pub(super) fn new(registry: &Registry) -> Option<Self> {
        let by_bits = |name: &str, bits: usize| {
            let states = BTreeMap::from([("huge_mushroom_bits".to_string(), Value::from(bits))]);
            registry.lookup(name, &states)
        };
        let all = |name: &str| {
            let list: Option<Vec<u16>> = (0..BITS).map(|bits| by_bits(name, bits)).collect();
            <[u16; BITS]>::try_from(list?).ok()
        };
        let id = |name: &str| registry.default_state(&format!("minecraft:{name}"));
        Some(Self {
            brown: all("minecraft:brown_mushroom_block")?,
            red: all("minecraft:red_mushroom_block")?,
            stem: by_bits("minecraft:mushroom_stem", STEM)?,
            plants: [id("brown_mushroom")?, id("red_mushroom")?],
            soil: SOILS.iter().filter_map(|name| id(name)).collect(),
        })
    }

    fn has_room(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, height: i32) -> bool {
        let registry = w.registry();
        for cy in y..=y + height + 1 {
            let radius = if cy > y + CAP_RADIUS { CAP_RADIUS } else { 0 };
            for cx in x - radius..=x + radius {
                for cz in z - radius..=z + radius {
                    let Some(block) = w.block(cx, cy, cz) else { return false };
                    let origin = (cx, cy, cz) == (x, y, z) && self.plants.contains(&block);
                    if block != w.blocks.air && !registry.has_tag(block, "leaves") && !origin {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// How far the stem reaches down through water to find soil.
    fn sink(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> Option<i32> {
        let water = Some(w.blocks.water);
        let soil = |block: Option<u16>| block.is_some_and(|block| self.soil.contains(&block));
        let below = w.block(x, y - 1, z);
        if soil(below) {
            return Some(0);
        }
        if below != water {
            return None;
        }
        let second = w.block(x, y - 2, z);
        if soil(second) {
            return Some(1);
        }
        (second == water && soil(w.block(x, y - 3, z))).then_some(2)
    }
}

impl Feature for HugeMushroom {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let red = r.int_n(2) == 1;
        let mut height = r.int_n(3) + 4;
        if r.int_n(12) == 0 {
            height *= 2;
        }
        if y <= MIN_Y || y + height + 1 >= MAX_Y || !self.has_room(w, x, y, z, height) {
            return None;
        }
        let sink = self.sink(w, x, y, z)?;
        let base = y - sink;
        height += sink;

        let top = base + height;
        let cap = if red { &self.red } else { &self.brown };
        let start = if red { top - 3 } else { top };
        for cy in start..=top {
            let radius = match (red, cy < top) {
                (false, _) => CAP_RADIUS,
                (true, true) => 2,
                (true, false) => 1,
            };
            let (x0, x1, z0, z1) = (x - radius, x + radius, z - radius, z + radius);
            for cx in x0..=x1 {
                for cz in z0..=z1 {
                    let mut bits = TOP;
                    bits += i32::from(cx == x1) - i32::from(cx == x0);
                    bits += ROW * (i32::from(cz == z1) - i32::from(cz == z0));
                    if !red || cy < top {
                        if (cx == x0 || cx == x1) && (cz == z0 || cz == z1) {
                            continue;
                        }
                        let (near_w, near_e) = (cx == x - (radius - 1), cx == x + (radius - 1));
                        let (near_n, near_s) = (cz == z - (radius - 1), cz == z + (radius - 1));
                        if (near_w && cz == z0) || (cx == x0 && near_n) {
                            bits = CORNER_NW;
                        } else if (near_e && cz == z0) || (cx == x1 && near_n) {
                            bits = CORNER_NE;
                        } else if (near_w && cz == z1) || (cx == x0 && near_s) {
                            bits = CORNER_SW;
                        } else if (near_e && cz == z1) || (cx == x1 && near_s) {
                            bits = CORNER_SE;
                        }
                    }
                    if bits == TOP && cy < top {
                        bits = INSIDE as i32;
                    }
                    if bits == INSIDE as i32 && base < top - 1 {
                        continue;
                    }
                    if w.block(cx, cy, cz).is_some_and(|block| !w.solid_material(block)) {
                        w.set(cx, cy, cz, cap[bits as usize]);
                    }
                }
            }
        }
        for i in 0..height {
            if w.block(x, base + i, z).is_some_and(|block| !w.solid_material(block)) {
                w.set(x, base + i, z, self.stem);
            }
        }
        Some([x, y, z])
    }
}
