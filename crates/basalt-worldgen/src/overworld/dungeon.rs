//! What every chunk tries before its feature rules, with the population random: a chance of a lava
//! lake, then the dungeons, 4 below y 0 and 10 anywhere.

use std::sync::Arc;

use super::feature::{BlockEntity, EntityKind, Feature, FeatureWorld};
use super::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::blocks::Registry;
use crate::rand::Mt;

const LOOT_TABLE: &str = "loot_tables/chests/simple_dungeon.json";
const MOBS: [&str; 4] =
    ["minecraft:skeleton", "minecraft:zombie", "minecraft:zombie", "minecraft:spider"];

pub fn lakes_and_dungeons(w: &mut FeatureWorld<'_>, ox: i32, oz: i32, r: &mut Mt) {
    let (x0, z0) = (ox * 16, oz * 16);
    if r.int_n(8) == 0 {
        let x = r.int_n(9);
        let bound = r.int_n(120) + 8;
        let y = r.int_n(bound);
        let z = r.int_n(9);
        // Only from three below sea level, and above it on one try in ten.
        if y >= SEA_LEVEL - 3 && (y <= SEA_LEVEL || r.int_n(10) == 0) {
            lake(w, [x0 + x + 3, y, z0 + z + 3], r, w.blocks.lava, w.blocks.stone, &[]);
        }
    }
    for _ in 0..4 {
        let x = r.int_n(16);
        let y = r.int_n(-(MIN_Y + 6)) + MIN_Y + 6;
        let z = r.int_n(16);
        monster_room(w, x0 + 8 + x, y, z0 + 8 + z, r);
    }
    for _ in 0..10 {
        let x = r.int_n(16);
        let y = r.int_n(MAX_Y);
        let z = r.int_n(16);
        monster_room(w, x0 + 8 + x, y, z0 + 8 + z, r);
    }
}

/// The blocks of a lake's 16 x 8 x 16 box that it fills.
struct Cells(Box<[bool; 16 * 16 * 8]>);

impl Cells {
    fn index(i: i32, j: i32, k: i32) -> usize {
        ((i * 16 + k) * 8 + j) as usize
    }

    fn at(&self, i: i32, j: i32, k: i32) -> bool {
        self.0[Self::index(i, j, k)]
    }

    /// Empty, with a filled cell beside, above or below it.
    fn edge(&self, i: i32, j: i32, k: i32) -> bool {
        !self.at(i, j, k)
            && (i < 15 && self.at(i + 1, j, k)
                || i > 0 && self.at(i - 1, j, k)
                || k < 15 && self.at(i, j, k + 1)
                || k > 0 && self.at(i, j, k - 1)
                || j < 7 && self.at(i, j + 1, k)
                || j > 0 && self.at(i, j - 1, k))
    }

    fn fill(r: &mut Mt) -> Self {
        let mut cells = Self(Box::new([false; 16 * 16 * 8]));
        for _ in 0..r.int_n(4) + 4 {
            let sx = r.float() * 6.0 + 3.0;
            let sy = r.float() * 4.0 + 2.0;
            let sz = r.float() * 6.0 + 3.0;
            let hx = sx * 0.5;
            let cx = (16.0 - sx - 2.0) * r.float() + 1.0 + hx;
            let hy = sy * 0.5;
            let cy = (8.0 - sy - 4.0) * r.float() + 2.0 + hy;
            let hz = sz * 0.5;
            let cz = (16.0 - sz - 2.0) * r.float() + 1.0 + hz;
            for i in 1..15 {
                let dx = (i as f32 - cx) / hx;
                for k in 1..15 {
                    let dz = (k as f32 - cz) / hz;
                    for j in 1..7 {
                        let dy = (j as f32 - cy) / hy;
                        if dz * dz + (dx * dx + dy * dy) < 1.0 {
                            cells.0[Self::index(i, j, k)] = true;
                        }
                    }
                }
            }
        }
        cells
    }

    fn all(&self) -> impl Iterator<Item = (i32, i32, i32)> {
        (0..16).flat_map(|i| (0..16).flat_map(move |k| (0..8).map(move |j| (i, j, k))))
    }
}

/// Up to 7 ellipsoids, the bottom 4 layers liquid and the rest air, ringed with the border block.
/// It fails when the edge would let the liquid out, touch liquid above its line or hold a block
/// to avoid.
fn lake(
    w: &mut FeatureWorld<'_>,
    [x, y, z]: [i32; 3],
    r: &mut Mt,
    liquid: u16,
    border: u16,
    avoid: &[u16],
) -> bool {
    if y <= MIN_Y + 4 {
        return false;
    }
    let (x, z) = (x - 8, z - 8);
    let mut y = y;
    while w.block(x, y, z) == Some(w.blocks.air) && y > 0 {
        y -= 1;
        if y <= MIN_Y {
            break;
        }
    }
    y -= 4;

    let blocks = w.blocks;
    let registry = w.registry();
    let name = |block: u16| registry.state(block).map(|state| state.name.as_str());
    let cells = Cells::fill(r);
    for (i, j, k) in cells.all() {
        if !cells.edge(i, j, k) {
            continue;
        }
        let Some(block) = w.block(x + i, y + j, z + k) else { return false };
        let flows =
            [blocks.water, blocks.flowing_water, blocks.lava, blocks.flowing_lava].contains(&block);
        if j >= 4 && flows {
            return false;
        }
        if j < 4 && !w.solid_material(block) && name(block) != name(liquid) {
            return false;
        }
        if avoid.iter().any(|&other| name(other) == name(block)) {
            return false;
        }
    }
    for (i, j, k) in cells.all() {
        if cells.at(i, j, k) {
            w.set(x + i, y + j, z + k, if j < 4 { liquid } else { blocks.air });
        }
    }
    for (i, j, k) in cells.all() {
        if j < 4 || !cells.at(i, j, k) {
            continue;
        }
        let below = w.block(x + i, y + j - 1, z + k);
        let dirt = below == Some(blocks.dirt) || below == Some(blocks.coarse_dirt);
        if dirt && sees_sky(w, x + i, y + j, z + k) {
            w.set(x + i, y + j - 1, z + k, blocks.grass);
        }
    }
    for (i, j, k) in cells.all() {
        if !cells.edge(i, j, k) || (j >= 4 && r.int_n(2) == 0) {
            continue;
        }
        if w.block(x + i, y + j, z + k).is_some_and(|block| w.solid_material(block)) {
            w.set(x + i, y + j, z + k, border);
        }
    }
    true
}

/// The sulfur caves' pool: water ringed by sulfur, which fails beside sulfur spikes.
struct SulfurPool {
    sulfur: u16,
    spike: u16,
}

impl Feature for SulfurPool {
    fn place(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        r: &mut Mt,
    ) -> Option<[i32; 3]> {
        lake(w, [x, y, z], r, w.blocks.water, self.sulfur, &[self.spike]).then_some([x, y, z])
    }
}

pub fn sulfur_pool(registry: &Registry) -> Option<Arc<dyn Feature>> {
    let sulfur = registry.default_state("minecraft:sulfur")?;
    let spike = registry.default_state("minecraft:sulfur_spike")?;
    Some(Arc::new(SulfurPool { sulfur, spike }))
}

fn sees_sky(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    let registry = w.registry();
    let air = w.blocks.air;
    (y..MAX_Y).rev().all(|yy| {
        w.block(x, yy, z).is_none_or(|block| block == air || registry.light_dampening(block) < 15)
    })
}

fn solid_at(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    w.block(x, y, z).is_some_and(|block| w.solid_material(block))
}

fn air_at(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    w.block(x, y, z) == Some(w.blocks.air)
}

/// A cobblestone room with a mossy floor, up to two chests and a spawner in the middle. It needs a
/// solid floor and ceiling, and 1 to 5 doorways in its walls.
fn monster_room(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) {
    let rx = r.int_n(2) + 2;
    let rz = r.int_n(2) + 2;
    let (x0, x1, z0, z1) = (x - rx - 1, x + rx + 1, z - rz - 1, z + rz + 1);
    let mut doors = 0;
    for px in x0..=x1 {
        for py in y - 1..=y + 4 {
            for pz in z0..=z1 {
                if (py == y - 1 || py == y + 4) && !solid_at(w, px, py, pz) {
                    return;
                }
                let wall = px == x0 || px == x1 || pz == z0 || pz == z1;
                if wall && py == y && air_at(w, px, py, pz) && air_at(w, px, py + 1, pz) {
                    doors += 1;
                }
            }
        }
    }
    if !(1..=5).contains(&doors) {
        return;
    }

    let blocks = w.blocks;
    for px in x0..=x1 {
        for py in (y - 1..=y + 3).rev() {
            for pz in z0..=z1 {
                let wall = px == x0 || px == x1 || pz == z0 || pz == z1 || py == y - 1;
                if !wall || (py >= MIN_Y && !solid_at(w, px, py - 1, pz)) {
                    w.set(px, py, pz, blocks.air);
                } else if solid_at(w, px, py, pz) {
                    let mossy = py == y - 1 && r.int_n(4) != 0;
                    w.set(
                        px,
                        py,
                        pz,
                        if mossy { blocks.mossy_cobblestone } else { blocks.cobblestone },
                    );
                }
            }
        }
    }

    for _ in 0..2 {
        for _ in 0..3 {
            let dz = r.int_n(2 * rz + 1) - rz;
            let dx = r.int_n(2 * rx + 1) - rx;
            let (cx, cz) = (x + dx, z + dz);
            if !air_at(w, cx, y, cz) {
                continue;
            }
            let walls = [(-1, 0), (1, 0), (0, -1), (0, 1)]
                .into_iter()
                .filter(|&(sx, sz)| solid_at(w, cx + sx, y, cz + sz))
                .count();
            if walls != 1 {
                continue;
            }
            let facing = chest_facing(w, cx, y, cz, dx, dz);
            w.set(cx, y, cz, blocks.chests[facing]);
            let loot_seed = (r.next_u32() >> 1) as i32;
            w.set_entity(BlockEntity {
                position: [cx, y, cz],
                kind: EntityKind::Chest { loot_table: LOOT_TABLE, loot_seed },
            });
            break;
        }
    }

    w.set(x, y, z, blocks.spawner);
    let mob = MOBS[r.int_n(4) as usize];
    w.set_entity(BlockEntity { position: [x, y, z], kind: EntityKind::Spawner { mob } });
}

/// An index into south, west, north, east: away from a wall beside it, else from the room's middle.
fn chest_facing(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, dx: i32, dz: i32) -> usize {
    let air = Some(w.blocks.air);
    let mut filled = |px: i32, pz: i32| w.block(px, y, pz).is_some_and(|block| Some(block) != air);
    if dz > 0 && filled(x, z + 1) {
        2
    } else if dz < 0 && filled(x, z - 1) {
        0
    } else if dx < 0 && filled(x - 1, z) {
        3
    } else if dx > 0 && filled(x + 1, z) {
        1
    } else if dz != 0 {
        if dz > 0 { 2 } else { 0 }
    } else if dx < 0 {
        3
    } else if dx > 0 {
        1
    } else {
        2
    }
}
