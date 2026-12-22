//! Small natural features the game registers in code: rocks, ice spikes, bamboo, vines, wells,
//! springs and the like.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;

use super::feature::{BlockEntity, EntityKind, Feature, FeatureWorld};
use super::features::FACE_STEPS;
use super::iceberg::{BlueIce, IceBlocks, Iceberg, LegacyIce};
use super::ore::lookup_block;
use super::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::biome::Block;
use crate::blocks::{BlockSet, Registry};
use crate::rand::Mt;

type Placed = Option<[i32; 3]>;
const WELL_LOOT: &str = "loot_tables/entities/desert_well_brushable_block.json";

fn draw_difference(r: &mut Mt, mask: u32) -> i32 {
    let first = (r.next_u32() & mask) as i32;
    first - (r.next_u32() & mask) as i32
}

fn tagged(w: &FeatureWorld<'_>, block: Option<u16>, tag: &str) -> bool {
    block.is_some_and(|block| w.registry().has_tag(block, tag))
}

/// Air, or a block a snow layer or plant can take the place of.
pub(super) fn built_over(w: &FeatureWorld<'_>, block: u16) -> bool {
    let name = w.registry().state(block).map_or("", |state| state.name.as_str());
    block == w.blocks.air
        || matches!(
            name,
            "minecraft:short_grass"
                | "minecraft:fern"
                | "minecraft:deadbush"
                | "minecraft:short_dry_grass"
        )
}

fn liquid(w: &FeatureWorld<'_>, block: u16) -> bool {
    let b = w.blocks;
    [b.water, b.flowing_water, b.lava, b.flowing_lava].contains(&block)
}

fn bush_fits(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    if !(MIN_Y..MAX_Y).contains(&y) {
        return false;
    }
    let Some(block) = w.block(x, y, z) else { return false };
    if liquid(w, block) || !built_over(w, block) {
        return false;
    }
    let below = w.block(x, y - 1, z);
    tagged(w, below, "dirt")
}

/// Three overlapping balls, each a little off the last, on the first ground below the origin:
/// grass, dirt, coarse dirt or stone. Podzol and the other dirts don't stop the walk down.
struct Blob {
    block: u16,
}

impl Feature for Blob {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let b = w.blocks;
        let ground = [b.grass, b.dirt, b.coarse_dirt, b.stone];
        let mut y = y;
        while y > MIN_Y + 3 {
            if w.block(x, y - 1, z).is_some_and(|below| ground.contains(&below)) {
                break;
            }
            y -= 1;
        }
        if y <= MIN_Y + 3 {
            return None;
        }
        let (mut cx, mut cy, mut cz) = (x, y, z);
        for _ in 0..3 {
            let rx = r.int_n(2);
            let ry = r.int_n(2);
            let rz = r.int_n(2);
            let d = (rx + ry + rz) as f32 * 0.333 + 0.5;
            let squared = d * d;
            for bx in cx - rx..=cx + rx {
                for by in cy - ry..=cy + ry {
                    for bz in cz - rz..=cz + rz {
                        let (dx, dy, dz) = (bx - cx, by - cy, bz - cz);
                        if squared >= (dx * dx + dy * dy + dz * dz) as f32 {
                            w.set(bx, by, bz, self.block);
                        }
                    }
                }
            }
            let ox = r.int_n(2);
            let oy = r.int_n(2);
            let oz = r.int_n(2);
            cx += ox - 1;
            cy -= oy;
            cz += oz - 1;
        }
        Some([x, y, z])
    }
}

/// Zero to two rocks at random spots of the chunk.
struct ForestRocks {
    rock: Blob,
}

impl Feature for ForestRocks {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        for _ in 0..r.int_n(3) {
            let dz = r.int_n(16);
            let dx = r.int_n(16);
            let (px, pz) = (x + dx, z + dz);
            let height = w.heightmap(px, pz);
            self.rock.place(w, px, height, pz, r);
        }
        Some([x, y, z])
    }
}

/// Walks down through air, returning the height it stopped at if that's snow.
fn on_snow(w: &mut FeatureWorld<'_>, x: i32, mut y: i32, z: i32, snow: u16) -> Option<i32> {
    loop {
        let block = w.block(x, y, z)?;
        if block != w.blocks.air || y <= MIN_Y + 2 {
            return (block == snow).then_some(y);
        }
        y -= 1;
    }
}

#[derive(Clone, Copy)]
struct IceSpike {
    blocks: IceBlocks,
}

impl IceSpike {
    fn may_replace(&self, w: &FeatureWorld<'_>, block: u16, packed: bool) -> bool {
        block == w.blocks.air
            || block == w.blocks.grass
            || block == self.blocks.snow
            || block == self.blocks.ice
            || (packed && block == self.blocks.packed_ice)
            || w.registry().has_tag(block, "dirt")
    }

    fn put(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) {
        if w.block(x, y, z).is_some_and(|block| self.may_replace(w, block, false)) {
            w.set(x, y, z, self.blocks.packed_ice);
        }
    }
}

impl Feature for IceSpike {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let mut y = on_snow(w, x, y, z, self.blocks.snow)?;
        y += r.int_n(4);
        let height = r.int_n(4) + 7;
        let width = height / 4 + r.int_n(2);
        if width >= 2 && r.int_n(60) == 0 {
            y += r.int_n(30) + 10;
        }
        for k in 0..height {
            let reach = (1.0 - k as f32 / height as f32) * width as f32;
            let l = f64::from(reach).ceil() as i32;
            let squared = reach * reach;
            let mirror = k != 0 && l >= 2;
            for i in -l..=l {
                let fi = i.abs() as f32 - 0.25;
                for j in -l..=l {
                    let fj = j.abs() as f32 - 0.25;
                    if (i != 0 || j != 0) && fi * fi + fj * fj > squared {
                        continue;
                    }
                    if (i == -l || i == l || j == -l || j == l) && r.float() > 0.75 {
                        continue;
                    }
                    self.put(w, x + i, y + k, z + j);
                    if mirror {
                        self.put(w, x + i, y - k, z + j);
                    }
                }
            }
        }

        // A column under the middle, broken into stretches under the corners.
        let k = (width - 1).clamp(0, 1);
        for dx in -k..=k {
            for dz in -k..=k {
                let mut cy = y - 1;
                let mut run = if dx.abs() == 1 && dz.abs() == 1 { r.int_n(5) } else { 50 };
                while cy > SEA_LEVEL - 13 {
                    let fits = w.block(x + dx, cy, z + dz);
                    if !fits.is_some_and(|block| self.may_replace(w, block, true)) {
                        break;
                    }
                    w.set(x + dx, cy, z + dz, self.blocks.packed_ice);
                    cy -= 1;
                    if run <= 1 {
                        cy -= r.int_n(5) + 1;
                        run = r.int_n(5);
                    } else {
                        run -= 1;
                    }
                }
            }
        }
        Some([x, y, z])
    }
}

/// A disc of packed ice through the dirt, snow and ice around the snow it starts on.
struct IcePatch {
    blocks: IceBlocks,
}

impl Feature for IcePatch {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let b = self.blocks;
        let y = on_snow(w, x, y, z, b.snow)?;
        let n = r.int_n(2) + 2;
        for bx in x - n..=x + n {
            for bz in z - n..=z + n {
                if (bx - x) * (bx - x) + (bz - z) * (bz - z) > n * n {
                    continue;
                }
                for by in y - 1..=y + 1 {
                    let block = w.block(bx, by, bz);
                    if block == Some(b.snow) || block == Some(b.ice) || tagged(w, block, "dirt") {
                        w.set(bx, by, bz, b.packed_ice);
                    }
                }
            }
        }
        Some([x, y, z])
    }
}

/// A disc of grass through the dirt, grass and mud around the origin, those three blocks and no
/// other dirt: muddy mangrove roots stay. Grass under something turns to dirt.
struct GrassDisc {
    mud: u16,
}

impl Feature for GrassDisc {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let b = w.blocks;
        let n = r.int_n(3) + 2;
        for bx in x - n..=x + n {
            for bz in z - n..=z + n {
                if (bx - x) * (bx - x) + (bz - z) * (bz - z) > n * n {
                    continue;
                }
                for by in y - 2..=y + 2 {
                    let block = w.block(bx, by, bz);
                    if ![b.grass, b.dirt, self.mud].map(Some).contains(&block) {
                        continue;
                    }
                    let open = w.block(bx, by + 1, bz) == Some(b.air);
                    w.set(bx, by, bz, if open { b.grass } else { b.dirt });
                }
            }
        }
        Some([x, y, z])
    }
}

/// A thick stalk on soil, with leaves on its top three blocks.
struct Bamboo {
    stalk: u16,
    large: u16,
    small: u16,
    soil: [u16; 4],
}

impl Feature for Bamboo {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let air = Some(w.blocks.air);
        if w.block(x, y, z) != air {
            return None;
        }
        if !w.block(x, y - 1, z).is_some_and(|block| self.soil.contains(&block)) {
            return None;
        }
        // The bound comes from a hash of the position.
        let hash = (x.wrapping_mul(3_129_871) as u32) ^ (z.wrapping_mul(116_129_781) as u32);
        let mixed = hash.wrapping_mul(hash.wrapping_mul(42_317_861).wrapping_add(11));
        let byte = (mixed >> 24) as u8;
        let count = r.int_n(i32::from((byte % 5) | 8)) + 5;
        let mut py = y;
        for _ in 0..count {
            if w.block(x, py, z) != air {
                break;
            }
            w.set(x, py, z, self.stalk);
            py += 1;
        }
        if py - y >= 3 {
            w.set(x, py, z, self.large);
            w.set(x, py - 1, z, self.large);
            w.set(x, py - 2, z, self.small);
        }
        Some([x, y, z])
    }
}

/// A disc turning dirt and grass into podzol, failing if it changed nothing.
struct PodzolArea {
    podzol: u16,
}

impl Feature for PodzolArea {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let (dirt, grass) = (Some(w.blocks.dirt), Some(w.blocks.grass));
        let n = r.int_n(4) + 1;
        let mut placed = false;
        for bx in x - n..=x + n {
            for bz in z - n..=z + n {
                if (bx - x) * (bx - x) + (bz - z) * (bz - z) > n * n {
                    continue;
                }
                let block = w.block(bx, y - 1, bz);
                if block == dirt || block == grass {
                    w.set(bx, y - 1, bz, self.podzol);
                    placed = true;
                }
            }
        }
        placed.then_some([x, y, z])
    }
}

/// A vine on the first solid side of an air block.
struct SingleVine {
    /// Each side to try, with the vine that faces it.
    sides: [(i32, i32, u16); 4],
    invisible_bedrock: u16,
}

impl SingleVine {
    /// The vine for the first side that holds one. `leaves` lets leaves hold it too, as the
    /// vine's own placement rule does.
    fn side(&self, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3], leaves: bool) -> Option<u16> {
        self.sides.into_iter().find_map(|(dx, dz, vine)| {
            let support = w.block(x + dx, y, z + dz)?;
            let holds = w.sturdy(support) || leaves && w.registry().has_tag(support, "leaves");
            (support != self.invisible_bedrock && holds).then_some(vine)
        })
    }
}

impl Feature for SingleVine {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, _: &mut Mt) -> Placed {
        if w.block(x, y, z) != Some(w.blocks.air) {
            return None;
        }
        let vine = self.side(w, [x, y, z], false)?;
        w.set(x, y, z, vine);
        Some([x, y, z])
    }
}

/// From y 64 to the highest chunk height of the chunks within three blocks, a vine in each air
/// block with a support beside it. A block in the way moves the column sideways.
struct Vines {
    single: SingleVine,
}

impl Feature for Vines {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let mut top = 0;
        for cx in (x - 3) >> 4..=(x + 3) >> 4 {
            for cz in (z - 3) >> 4..=(z + 3) >> 4 {
                top = top.max(w.chunk_height(cx << 4, cz << 4));
            }
        }
        if top == 0 {
            top = MAX_Y;
        }
        let (mut px, mut pz) = (x, z);
        for py in 64..top {
            if w.block(px, py, pz) != Some(w.blocks.air) {
                px = x + draw_difference(r, 3);
                pz = z + draw_difference(r, 3);
                continue;
            }
            if let Some(vine) = self.single.side(w, [px, py, pz], true) {
                w.set(px, py, pz, vine);
            }
        }
        Some([x, y, z])
    }
}

struct FireflyBush {
    bush: u16,
    water: bool,
}

impl Feature for FireflyBush {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, _: i32, z: i32, r: &mut Mt) -> Placed {
        let water = [w.blocks.water, w.blocks.flowing_water];
        let mut found = None;
        for _ in 0..20 {
            let px = x + r.int_n(9) - 4;
            let pz = z + r.int_n(9) - 4;
            let py = w.heightmap(px, pz);
            if !bush_fits(w, px, py, pz) {
                continue;
            }
            let wet = !self.water
                || [(0, -1), (0, 1), (1, 0), (-1, 0)].into_iter().any(|(dx, dz)| {
                    w.block(px + dx, py - 1, pz + dz).is_some_and(|block| water.contains(&block))
                });
            if wet {
                found = Some([px, py, pz]);
                break;
            }
        }
        let [fx, fy, fz] = found?;
        w.set(fx, fy, fz, self.bush);
        let mut left = r.int_n(3) + 1;
        for _ in 0..20 {
            if left <= 0 {
                break;
            }
            let px = fx + r.int_n(9) - 4;
            let pz = fz + r.int_n(9) - 4;
            let py = w.heightmap(px, pz);
            if bush_fits(w, px, py, pz) {
                w.set(px, py, pz, self.bush);
                left -= 1;
            }
        }
        found
    }
}

/// 64 tries around a spot for a two-tall plant in air.
fn double_plant(
    w: &mut FeatureWorld<'_>,
    x: i32,
    y: i32,
    z: i32,
    r: &mut Mt,
    [lower, upper]: [u16; 2],
) {
    let mut top = 0;
    for cx in (x - 7) >> 4..=(x + 7) >> 4 {
        for cz in (z - 7) >> 4..=(z + 7) >> 4 {
            let chunk = w.chunk_height(cx << 4, cz << 4);
            if chunk != MIN_Y {
                top = top.max(chunk);
            }
        }
    }
    if top == 0 {
        top = MAX_Y;
    }
    if y - 4 > top {
        return;
    }
    let air = Some(w.blocks.air);
    for _ in 0..64 {
        let dz = draw_difference(r, 7);
        let dy = draw_difference(r, 3);
        let dx = draw_difference(r, 7);
        let (px, py, pz) = (x + dx, y + dy, z + dz);
        if w.block(px, py, pz) != air || !bush_fits(w, px, py, pz) {
            continue;
        }
        let above = w.block(px, py + 1, pz);
        if above == air || above.is_some_and(|block| w.water_material(block)) {
            w.set(px, py, pz, lower);
            w.set(px, py + 1, pz, upper);
        }
    }
}

/// A few groups of lilac, rose bush or peony.
struct ForestFoliage {
    fewer: i32,
    plants: [[u16; 2]; 3],
}

impl Feature for ForestFoliage {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        for _ in 0..r.int_n(5) - self.fewer {
            let plant = self.plants[r.int_n(3) as usize];
            for _ in 0..5 {
                let px = x + r.int_n(16);
                let pz = z + r.int_n(16);
                let height = w.heightmap(px, pz) + 32;
                if height > 0 {
                    let py = r.int_n(i32::from(height as u16));
                    double_plant(w, px, py, pz, r, plant);
                }
            }
        }
        Some([x, y, z])
    }
}

/// One closed eyeblossom, as at a new world's start.
struct Eyeblossom {
    flower: u16,
}

impl Feature for Eyeblossom {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, _: &mut Mt) -> Placed {
        if w.block(x, y, z) != Some(w.blocks.air) {
            return None;
        }
        let below = w.block(x, y - 1, z);
        if !tagged(w, below, "dirt") {
            return None;
        }
        w.set(x, y, z, self.flower);
        Some([x, y, z])
    }
}

struct DesertWell {
    sand: u16,
    red_sand: u16,
    sandstone: u16,
    slab: u16,
    suspicious_sand: u16,
}

impl Feature for DesertWell {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let (air, water) = (Some(w.blocks.air), w.blocks.water);
        let mut y = y;
        while w.block(x, y, z) == air && y > MIN_Y + 2 {
            y -= 1;
        }
        let ground = w.block(x, y, z);
        if ground != Some(self.sand) && ground != Some(self.red_sand) {
            return None;
        }
        for dx in -2..=2 {
            for dz in -2..=2 {
                if w.block(x + dx, y - 1, z + dz) == air && w.block(x + dx, y - 2, z + dz) == air {
                    return None;
                }
            }
        }
        for dy in -2..=0 {
            for dx in -2..=2 {
                for dz in -2..=2 {
                    w.set(x + dx, y + dy, z + dz, self.sandstone);
                }
            }
        }
        const CROSS: [(i32, i32); 5] = [(0, 0), (-1, 0), (1, 0), (0, -1), (0, 1)];
        for (dx, dz) in CROSS {
            w.set(x + dx, y, z + dz, water);
        }
        for (dx, dz) in CROSS {
            w.set(x + dx, y - 1, z + dz, self.sand);
        }
        for dx in -2i32..=2 {
            for dz in -2i32..=2 {
                if dx.abs() == 2 || dz.abs() == 2 {
                    w.set(x + dx, y + 1, z + dz, self.sandstone);
                }
            }
        }
        for (dx, dz) in [(2, 0), (-2, 0), (0, 2), (0, -2)] {
            w.set(x + dx, y + 1, z + dz, self.slab);
        }
        for dx in -1..=1 {
            for dz in -1..=1 {
                let middle = dx == 0 && dz == 0;
                w.set(x + dx, y + 4, z + dz, if middle { self.sandstone } else { self.slab });
            }
        }
        for dy in 1..=3 {
            for (dx, dz) in [(-1, -1), (-1, 1), (1, -1), (1, 1)] {
                w.set(x + dx, y + dy, z + dz, self.sandstone);
            }
        }

        // Both spots are drawn before either is placed.
        let first = CROSS[r.int_n(5) as usize];
        let second = CROSS[r.int_n(5) as usize];
        for ((dx, dz), depth) in [(first, 1), (second, 2)] {
            let position = [x + dx, y - depth, z + dz];
            w.set(position[0], position[1], position[2], self.suspicious_sand);
            let loot_seed = (r.next_u32() >> 1) as i32;
            let kind = EntityKind::Brushable { loot_table: WELL_LOOT, loot_seed };
            w.set_entity(BlockEntity { position, kind });
        }
        Some([x, y, z])
    }
}

/// Replaces the blocks around a floor that are buried on every side but one, as undersea magma.
pub struct ExposedBlob {
    block: u16,
    radius: i32,
    chance: f32,
    exposed: usize,
}

impl ExposedBlob {
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let block = Block::deserialize(raw.get("places_block")?).ok()?;
        let exposed = match raw.get("exposed_face").and_then(Value::as_str) {
            Some("down") => 0,
            Some("north") => 2,
            Some("south") => 3,
            Some("west") => 4,
            Some("east") => 5,
            _ => 1,
        };
        let number = |key| raw.get(key).and_then(Value::as_f64).unwrap_or(0.0);
        Some(Self {
            block: lookup_block(registry, &block)?,
            radius: number("placement_radius_around_floor") as i32,
            chance: number("placement_probability_per_valid_position") as f32,
            exposed,
        })
    }

    fn buried(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
        let Some(block) = w.block(x, y, z) else { return false };
        let name = w.registry().state(block).map_or("", |state| state.name.as_str());
        block != w.blocks.air
            && !w.water_material(block)
            && !name.ends_with("_coral_fan")
            && !name.ends_with("_coral_wall_fan")
            && name != "minecraft:sea_pickle"
    }

    fn attempt(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> bool {
        if r.float() > self.chance || !Self::buried(w, x, y, z) {
            return false;
        }
        let open = FACE_STEPS.iter().enumerate().any(|(face, step)| {
            face != self.exposed && !Self::buried(w, x + step[0], y + step[1], z + step[2])
        });
        if !open {
            w.set(x, y, z, self.block);
        }
        !open
    }
}

impl Feature for ExposedBlob {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let cy = y - 1;
        let radius = self.radius;
        let mut placed = false;
        // Every block within the radius, nearest first, with one draw each.
        for depth in 0..=3 * radius {
            let mx = depth.min(radius);
            for dx in -mx..=mx {
                let my = (depth - dx.abs()).min(radius);
                for dy in -my..=my {
                    let dz = depth - dx.abs() - dy.abs();
                    if dz > radius {
                        continue;
                    }
                    placed |= self.attempt(w, x + dx, cy + dy, z + dz, r);
                    if dz != 0 {
                        placed |= self.attempt(w, x + dx, cy + dy, z - dz, r);
                    }
                }
            }
        }
        placed.then_some([x, cy, z])
    }
}

/// A liquid source set into a wall, with exactly one open side.
struct Spring {
    liquid: u16,
    rock: Arc<BlockSet>,
}

impl Spring {
    fn is_rock(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
        w.block(x, y, z).is_some_and(|block| self.rock.contains(&block))
    }

    fn try_place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) {
        let air = Some(w.blocks.air);
        if !self.is_rock(w, x, y + 1, z) || !self.is_rock(w, x, y - 1, z) {
            return;
        }
        if w.block(x, y, z) != air && !self.is_rock(w, x, y, z) {
            return;
        }
        let (mut rock, mut open) = (0, 0);
        for [dx, dy, dz] in [[-1, 0, 0], [1, 0, 0], [0, 0, -1], [0, 0, 1], [0, -1, 0]] {
            rock += i32::from(self.is_rock(w, x + dx, y + dy, z + dz));
            open += i32::from(w.block(x + dx, y + dy, z + dz) == air);
        }
        // BDS sets the source, then a block tick for it one tick later (sub_49C58B0, as Helix's
        // worldgen springs.go), so it flows once the world runs.
        if rock == 4 && open == 1 {
            w.set(x, y, z, self.liquid);
            w.set_entity(BlockEntity { position: [x, y, z], kind: EntityKind::Spring });
        }
    }
}

impl Feature for Spring {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, _: &mut Mt) -> Placed {
        self.try_place(w, x, y, z);
        Some([x, y, z])
    }
}

/// 25 water springs and 20 lava springs, the lava biased to the bottom of the world.
struct LegacySprings {
    water: Spring,
    lava: Spring,
}

impl Feature for LegacySprings {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        for _ in 0..25 {
            let dz = r.int_n(16);
            let dy = MIN_Y + r.int_n(256);
            let dx = r.int_n(16);
            self.water.try_place(w, x + dx, y + dy, z + dz);
        }
        for _ in 0..20 {
            let dz = r.int_n(16);
            let bound = r.int_n(240);
            let bound = r.int_n(bound);
            let dy = MIN_Y + 8 + r.int_n(bound);
            let dx = r.int_n(16);
            let (px, py, pz) = (x + dx, y + dy, z + dz);
            let tags = w.biome_tags(px, py, pz);
            let has = |tag: &str| tags.iter().any(|name| name == tag);
            let frozen = has("frozen") && has("ocean");
            if has("deep_dark") || frozen || (has("ice_plains") && has("mutated")) {
                continue;
            }
            self.lava.try_place(w, px, py, pz);
        }
        Some([x, y, z])
    }
}

/// The features this file provides, by identifier.
pub fn natural_features(registry: &Registry) -> Vec<(String, Arc<dyn Feature>)> {
    let id = |name: &str| registry.default_state(&format!("minecraft:{name}"));
    let mut out: Vec<(String, Arc<dyn Feature>)> = Vec::new();
    let mut add = |name: &str, feature: Option<Arc<dyn Feature>>| {
        if let Some(feature) = feature {
            out.push((format!("minecraft:{name}"), feature));
        }
    };

    if let Some(block) = id("mossy_cobblestone") {
        add("forest_rock_feature", Some(Arc::new(Blob { block })));
        add("legacy:forest_rock_feature", Some(Arc::new(ForestRocks { rock: Blob { block } })));
    }

    let ice = (|| {
        Some(IceBlocks {
            snow: id("snow")?,
            snow_layer: id("snow_layer")?,
            ice: id("ice")?,
            packed_ice: id("packed_ice")?,
            blue_ice: id("blue_ice")?,
        })
    })();
    if let Some(blocks) = ice {
        add("ice_spike_feature", Some(Arc::new(IceSpike { blocks })));
        add("ice_patch_feature", Some(Arc::new(IcePatch { blocks })));
        let iceberg = Arc::new(Iceberg { blocks });
        let blue_ice = Arc::new(BlueIce { blocks });
        add("iceberg_feature", Some(iceberg.clone()));
        add("blue_ice_feature", Some(blue_ice.clone()));
        add("legacy:ice_feature", Some(Arc::new(LegacyIce { iceberg, blue_ice })));
    }

    if let Some(mud) = id("mud") {
        add("grass_disc_feature", Some(Arc::new(GrassDisc { mud })));
    }

    let bamboo = (|| {
        let state = |leaves: &str| {
            let states = BTreeMap::from([
                ("bamboo_stalk_thickness".to_string(), Value::from("thick")),
                ("bamboo_leaf_size".to_string(), Value::from(leaves)),
            ]);
            registry.lookup("minecraft:bamboo", &states)
        };
        Some(Bamboo {
            stalk: state("no_leaves")?,
            large: state("large_leaves")?,
            small: state("small_leaves")?,
            soil: [id("grass_block")?, id("podzol")?, id("dirt")?, id("dirt_with_roots")?],
        })
    })();
    add("bamboo_feature", bamboo.map(|f| Arc::new(f) as Arc<dyn Feature>));

    if let Some(podzol) = id("podzol") {
        add("podzol_area_feature", Some(Arc::new(PodzolArea { podzol })));
    }

    let vine = |bits: i32| {
        let states = BTreeMap::from([("vine_direction_bits".to_string(), Value::from(bits))]);
        registry.lookup("minecraft:vine", &states)
    };
    let vines = |sides: [(i32, i32, i32); 4]| {
        let mut out = [(0, 0, 0); 4];
        for (slot, (dx, dz, bits)) in out.iter_mut().zip(sides) {
            *slot = (dx, dz, vine(bits)?);
        }
        Some(SingleVine { sides: out, invisible_bedrock: id("invisible_bedrock")? })
    };
    let single = vines([(0, -1, 4), (1, 0, 8), (0, 1, 1), (-1, 0, 2)]);
    add("vines_single_face_feature", single.map(|f| Arc::new(f) as Arc<dyn Feature>));
    let across = vines([(0, 1, 1), (0, -1, 4), (1, 0, 8), (-1, 0, 2)]);
    add("vines_feature", across.map(|single| Arc::new(Vines { single }) as Arc<dyn Feature>));

    if let Some(bush) = id("firefly_bush") {
        add("firefly_bush_cluster_feature", Some(Arc::new(FireflyBush { bush, water: false })));
        add(
            "firefly_bush_water_cluster_feature",
            Some(Arc::new(FireflyBush { bush, water: true })),
        );
    }

    let double = |name: &str| {
        let half = |upper: bool| {
            let states = BTreeMap::from([("upper_block_bit".to_string(), Value::from(upper))]);
            registry.lookup(&format!("minecraft:{name}"), &states)
        };
        Some([half(false)?, half(true)?])
    };
    let foliage = (|| Some([double("lilac")?, double("rose_bush")?, double("peony")?]))();
    if let Some(plants) = foliage {
        add(
            "legacy:flower_forest_foliage_feature",
            Some(Arc::new(ForestFoliage { fewer: 1, plants })),
        );
        add("legacy:forest_foliage_feature", Some(Arc::new(ForestFoliage { fewer: 3, plants })));
    }

    if let Some(flower) = id("closed_eyeblossom") {
        add("eyeblossom_feature", Some(Arc::new(Eyeblossom { flower })));
    }

    let well = (|| {
        Some(DesertWell {
            sand: id("sand")?,
            red_sand: id("red_sand")?,
            sandstone: id("sandstone")?,
            slab: id("sandstone_slab")?,
            suspicious_sand: id("suspicious_sand")?,
        })
    })();
    add("desert_well_feature", well.map(|f| Arc::new(f) as Arc<dyn Feature>));

    let rock: Option<BlockSet> = [
        "stone",
        "deepslate",
        "tuff",
        "calcite",
        "snow",
        "powder_snow",
        "packed_ice",
        "dirt",
        "coarse_dirt",
    ]
    .into_iter()
    .map(id)
    .collect();
    if let (Some(rock), Some(water), Some(lava)) = (rock, id("water"), id("lava")) {
        let rock = Arc::new(rock);
        let spring = |liquid| Spring { liquid, rock: rock.clone() };
        add("water_spring_feature", Some(Arc::new(spring(water))));
        add("lava_spring_feature", Some(Arc::new(spring(lava))));
        add(
            "legacy:springs_feature",
            Some(Arc::new(LegacySprings { water: spring(water), lava: spring(lava) })),
        );
    }
    out
}
