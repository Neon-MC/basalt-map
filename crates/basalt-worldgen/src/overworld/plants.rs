//! Plants and discs the game registers in code rather than in feature files.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use super::cave::cave_features;
use super::coral::coral_features;
use super::dripstone::dripstone_features;
use super::feature::{Feature, FeatureWorld};
use super::natural::natural_features;
use super::piles::pile_features;
use super::tree::legacy_features;
use super::{MAX_Y, MIN_Y};
use crate::blocks::{Registry, WaterPlant};
use crate::rand::Mt;

type Placed = Option<[i32; 3]>;

const CARDINALS: [&str; 4] = ["south", "west", "north", "east"];
/// Spots around a mushroom that must be out of the sky.
const MUSHROOM_COVER: [(i32, i32); 13] = [
    (0, 0),
    (0, -1),
    (1, 0),
    (0, 1),
    (-1, 0),
    (1, -1),
    (-1, -1),
    (1, 1),
    (-1, 1),
    (0, -2),
    (2, 0),
    (0, 2),
    (-2, 0),
];
const SIDES: [(i32, i32); 4] = [(-1, 0), (1, 0), (0, -1), (0, 1)];

/// One value minus another, both masked, which is how the game offsets tries.
fn draw_difference(random: &mut Mt, mask: u32) -> i32 {
    let first = (random.next_u32() & mask) as i32;
    first - (random.next_u32() & mask) as i32
}

fn next_bool(random: &mut Mt) -> bool {
    (random.next_u32() >> 27) & 1 != 0
}

/// Maps a noise value of about -1 to 1 onto an index below `count`.
fn noise_index(value: f32, maximum: f32, count: usize) -> usize {
    let t = ((value + 1.0) * 0.5).min(maximum).max(0.0);
    (t * count as f32) as usize
}

/// Whether a block's top holds a thin plant.
fn holds_plant(w: &FeatureWorld<'_>, block: u16) -> bool {
    let registry = w.registry();
    (w.solid_material(block) && registry.light_dampening(block) >= 15)
        || registry.has_tag(block, "leaves")
}

/// Whether a plant that grows on dirt can stand here.
fn on_soil(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    w.block(x, y - 1, z).is_some_and(|below| w.registry().has_tag(below, "dirt"))
}

fn is_air(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    w.block(x, y, z) == Some(w.blocks.air)
}

/// A flower picked once per call, then tried around the origin.
#[derive(Clone, Copy)]
enum FlowerKind {
    FlowerForest,
    Forest,
    Overworld,
    Plains,
    Swamp,
}

struct LegacyFlower {
    kind: FlowerKind,
    forest: [u16; 11],
    poppy: u16,
    dandelion: u16,
    lily: u16,
    orchid: u16,
    bluet: u16,
    daisy: u16,
    cornflower: u16,
    tulips: [u16; 4],
}

impl LegacyFlower {
    fn new(kind: FlowerKind, id: &dyn Fn(&str) -> Option<u16>) -> Option<Self> {
        let tulips = [id("red_tulip")?, id("orange_tulip")?, id("white_tulip")?, id("pink_tulip")?];
        let (poppy, orchid, bluet) = (id("poppy")?, id("blue_orchid")?, id("azure_bluet")?);
        let (daisy, cornflower, lily) =
            (id("oxeye_daisy")?, id("cornflower")?, id("lily_of_the_valley")?);
        Some(Self {
            kind,
            forest: [
                poppy,
                orchid,
                id("allium")?,
                bluet,
                tulips[0],
                tulips[1],
                tulips[2],
                tulips[3],
                daisy,
                cornflower,
                lily,
            ],
            poppy,
            dandelion: id("dandelion")?,
            lily,
            orchid,
            bluet,
            daisy,
            cornflower,
            tulips,
        })
    }

    fn pick(&self, w: &FeatureWorld<'_>, x: i32, z: i32, r: &mut Mt) -> u16 {
        let (fx, fz) = (x as f32, z as f32);
        match self.kind {
            FlowerKind::FlowerForest => {
                let value = w.flower_noise(fx / 48.0, fz / 48.0);
                let maximum = f32::from_bits(0x3F7F_F972);
                let block = self.forest[noise_index(value, maximum, self.forest.len())];
                if block == self.orchid { self.poppy } else { block }
            }
            FlowerKind::Forest => {
                if next_bool(r) {
                    self.lily
                } else {
                    self.dandelion
                }
            }
            FlowerKind::Plains => {
                if w.flower_noise(fx / 200.0, fz / 200.0) < -0.8 {
                    return self.tulips[r.int_n(4) as usize];
                }
                if r.int_n(4) == 0 {
                    return self.dandelion;
                }
                match r.int_n(4) {
                    0 => self.poppy,
                    1 => self.bluet,
                    2 => self.daisy,
                    _ => self.cornflower,
                }
            }
            FlowerKind::Swamp => self.orchid,
            FlowerKind::Overworld => {
                if r.int_n(3) == 0 {
                    self.dandelion
                } else {
                    self.poppy
                }
            }
        }
    }
}

impl Feature for LegacyFlower {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        if !is_air(w, x, y, z) {
            return None;
        }
        let flower = self.pick(w, x, z, r);
        if is_air(w, x, y, z) && on_soil(w, x, y, z) {
            w.set(x, y, z, flower);
        }
        // The single try still draws the offset of the next one.
        for _ in 0..6 {
            r.next_u32();
        }
        Some([x, y, z])
    }
}

/// One flower bed block with a random amount and direction, on a block tagged dirt.
struct FlowerBed {
    states: [[u16; 4]; 4],
}

impl FlowerBed {
    fn new(registry: &Registry, name: &str) -> Option<Self> {
        let default = registry.default_state(name)?;
        let mut states = [[default; 4]; 4];
        for (growth, row) in states.iter_mut().enumerate() {
            for (slot, cardinal) in row.iter_mut().zip(CARDINALS) {
                let properties = BTreeMap::from([
                    ("growth".to_string(), Value::from(growth)),
                    ("minecraft:cardinal_direction".to_string(), Value::from(cardinal)),
                ]);
                *slot = registry.lookup(name, &properties).unwrap_or(default);
            }
        }
        Some(Self { states })
    }
}

impl Feature for FlowerBed {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let growth = r.int_n(4) as usize;
        let direction = r.int_n(4) as usize;
        if !is_air(w, x, y, z) || !on_soil(w, x, y, z) {
            return None;
        }
        w.set(x, y, z, self.states[growth][direction]);
        Some([x, y, z])
    }
}

/// One plant chosen by noise alone. It always reports failure, as the game does.
struct MeadowFlower {
    blocks: [u16; 8],
}

impl Feature for MeadowFlower {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, _: &mut Mt) -> Placed {
        const SCALE: f32 = 0.0005;
        let maximum = f32::from_bits(0x3F7F_FFFE);
        let (fx, fz) = (x as f32, z as f32);
        let value = (w.flower_noise(fx * SCALE, fz * SCALE) + 1.0) * 0.5;
        let count = if value > 1.0 {
            4
        } else if value >= 0.0 {
            (value * 3.0 + 1.0) as usize
        } else {
            1
        };

        let mut picks = [0; 4];
        for (i, pick) in picks.iter_mut().enumerate().take(count) {
            let offset = x.wrapping_add(234_349i32.wrapping_mul(i as i32)) as f32;
            let noise = w.flower_noise(offset * SCALE, fz * SCALE);
            *pick = self.blocks[noise_index(noise, maximum, 8)];
        }
        let chosen = if count == 1 {
            0
        } else {
            noise_index(w.flower_noise(fx * 0.1, fz * 0.1), maximum, count)
        };
        if on_soil(w, x, y, z) && is_air(w, x, y, z) {
            w.set(x, y, z, picks[chosen]);
        }
        None
    }
}

/// A sweet berry bush at a random growth, on grass.
struct SweetBerry {
    growth: [u16; 8],
    grass: u16,
}

impl Feature for SweetBerry {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        if is_air(w, x, y, z) && w.block(x, y - 1, z) == Some(self.grass) {
            w.set(x, y, z, self.growth[r.int_n(8) as usize]);
        }
        for mask in [7, 7, 3] {
            draw_difference(r, mask);
        }
        Some([x, y, z])
    }
}

struct Mushroom {
    block: u16,
    soil: [u16; 2],
}

/// The logs that hold a small mushroom as mycelium and podzol do, with no check of cover or
/// support: BDS's ten plain logs, on any axis.
const MUSHROOM_LOGS: [&str; 10] = [
    "minecraft:oak_log",
    "minecraft:spruce_log",
    "minecraft:birch_log",
    "minecraft:jungle_log",
    "minecraft:acacia_log",
    "minecraft:dark_oak_log",
    "minecraft:mangrove_log",
    "minecraft:cherry_log",
    "minecraft:pale_oak_log",
    "minecraft:poplar_log",
];

/// Out of the sky: below the height map, or under a block that isn't see-through.
fn covered(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    if y < w.heightmap(x, z) {
        return true;
    }
    (1..=10).any(|k| {
        let block = w.block(x, y + k, z);
        block.is_some_and(|block| w.registry().light_dampening(block) != 0)
    })
}

impl Feature for Mushroom {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        self.attempt(w, x, y, z);
        // The single try still draws the offset of the next one.
        for mask in [7, 3, 7] {
            draw_difference(r, mask);
        }
        Some([x, y, z])
    }
}

impl Mushroom {
    fn attempt(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) {
        if !is_air(w, x, y, z) {
            return;
        }
        let Some(below) = w.block(x, y - 1, z) else { return };
        if below == w.blocks.air {
            return;
        }
        let log = || {
            let name = w.registry().state(below).map_or("", |state| state.name.as_str());
            MUSHROOM_LOGS.contains(&name)
        };
        if !self.soil.contains(&below) && !log() {
            if !MUSHROOM_COVER.iter().all(|&(dx, dz)| covered(w, x + dx, y, z + dz)) {
                return;
            }
            if !holds_plant(w, below) {
                return;
            }
        }
        w.set(x, y, z, self.block);
    }
}

/// A disc under water, three blocks thick for clay and five for sand and gravel.
struct Disc {
    block: u16,
    replace: Vec<u16>,
    radius: i32,
    half_height: i32,
    clay: bool,
}

impl Feature for Disc {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let at = w.block(x, y, z)?;
        let water = at == w.blocks.water || at == w.blocks.flowing_water;
        if !(water || self.clay && at == self.block) {
            return None;
        }
        let size = r.int_n(self.radius - 2) + 2;
        for bx in x - size..=x + size {
            for bz in z - size..=z + size {
                if (bx - x).pow(2) + (bz - z).pow(2) > size * size {
                    continue;
                }
                for by in y - self.half_height..=y + self.half_height {
                    if w.block(bx, by, bz).is_some_and(|block| self.replace.contains(&block)) {
                        w.set(bx, by, bz, self.block);
                    }
                }
            }
        }
        Some([x, y, z])
    }
}

/// Sugar cane next to water.
struct Reeds {
    reeds: u16,
    farmland: u16,
    frosted_ice: u16,
}

impl Reeds {
    /// On sugar cane, or on dirt, sand or farmland with water or frosted ice beside it.
    fn may_place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
        let Some(below) = w.block(x, y - 1, z) else { return false };
        if below == self.reeds {
            return true;
        }
        let registry = w.registry();
        if !registry.has_tag(below, "dirt")
            && below != self.farmland
            && !registry.has_tag(below, "sand")
        {
            return false;
        }
        [(0, -1), (1, 0), (0, 1), (-1, 0)].iter().any(|&(dx, dz)| {
            w.block(x + dx, y - 1, z + dz)
                .is_some_and(|block| registry.has_tag(block, "water") || block == self.frosted_ice)
        })
    }
}

impl Feature for Reeds {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        for _ in 0..20 {
            let dx = draw_difference(r, 7);
            let dz = draw_difference(r, 7);
            let (px, pz) = (x + dx, z + dz);
            if !is_air(w, px, y, pz) {
                continue;
            }
            let wet = SIDES.iter().any(|&(sx, sz)| {
                let block = w.block(px + sx, y - 1, pz + sz);
                block == Some(w.blocks.water) || block == Some(w.blocks.flowing_water)
            });
            if !wet {
                continue;
            }
            let inner = r.int_n(3) + 1;
            let height = r.int_n(inner) + 2;
            for i in 0..height {
                let py = y + i;
                if !is_air(w, px, py, pz) || !self.may_place(w, px, py, pz) {
                    break;
                }
                w.set(px, py, pz, self.reeds);
            }
        }
        Some([x, y, z])
    }
}

/// 96 tries around a spot for pumpkins on grass, each one placed facing a drawn direction.
struct Pumpkin {
    /// By `minecraft:cardinal_direction`, in the state's own order.
    pumpkins: [u16; 4],
    grass: u16,
}

impl Feature for Pumpkin {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let (mut px, mut py, mut pz) = (x, y, z);
        for _ in 0..96 {
            if is_air(w, px, py, pz) && w.block(px, py - 1, pz) == Some(self.grass) {
                w.set(px, py, pz, self.pumpkins[r.int_n(4) as usize]);
            }
            let dx = draw_difference(r, 7);
            let dz = draw_difference(r, 7);
            let dy = draw_difference(r, 3);
            (px, py, pz) = (x + dx, y + dy, z + dz);
        }
        Some([x, y, z])
    }
}

/// Cactus columns of 1 to 3, with a flower on top one time in three.
struct Cactus {
    cactus: u16,
    flower: u16,
}

impl Cactus {
    fn survives(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
        let lava = [w.blocks.lava, w.blocks.flowing_lava];
        for (dx, dz) in [(0, -1), (0, 1), (-1, 0), (1, 0)] {
            let block = w.block(x + dx, y, z + dz);
            if block.is_some_and(|block| w.solid_material(block) || lava.contains(&block)) {
                return false;
            }
        }
        if w.block(x, y + 1, z).is_some_and(|block| lava.contains(&block)) {
            return false;
        }
        w.block(x, y - 1, z)
            .is_some_and(|below| below == self.cactus || w.registry().has_tag(below, "sand"))
    }
}

impl Feature for Cactus {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        for _ in 0..10 {
            let dz = draw_difference(r, 7);
            let dy = draw_difference(r, 3);
            let dx = draw_difference(r, 7);
            let (px, py, pz) = (x + dx, y + dy, z + dz);
            if !is_air(w, px, py, pz) {
                continue;
            }
            let inner = r.int_n(3) + 1;
            let height = r.int_n(inner) + 1;
            let mut built = 0;
            while built < height && self.survives(w, px, py + built, pz) {
                w.set(px, py + built, pz, self.cactus);
                built += 1;
            }
            if built != 0 && r.int_n(3) == 0 && is_air(w, px, py + built, pz) {
                w.set(px, py + built, pz, self.flower);
            }
        }
        Some([x, y, z])
    }
}

/// Walks down through air and leaves, then makes 4 tries for a dead bush.
struct DeadBush {
    bush: u16,
}

impl Feature for DeadBush {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        // It reads a block and then steps down, so it stops one below.
        let mut y = y;
        while y > MIN_Y {
            let block = w.block(x, y, z);
            y -= 1;
            let open = block.is_some_and(|block| {
                block == w.blocks.air || w.registry().has_tag(block, "leaves")
            });
            if !open {
                break;
            }
        }
        for _ in 0..4 {
            let dz = draw_difference(r, 7);
            let dy = draw_difference(r, 3);
            let dx = draw_difference(r, 7);
            let (px, py, pz) = (x + dx, y + dy, z + dz);
            if !(MIN_Y..MAX_Y).contains(&py) || !is_air(w, px, py, pz) {
                continue;
            }
            if w.block(px, py - 1, pz).is_some_and(|below| w.dead_bush_soil(below)) {
                w.set(px, py, pz, self.bush);
            }
        }
        Some([x, y, z])
    }
}

/// A lily pad in air above water, not under the height map. It draws nothing.
struct Waterlily {
    lily: u16,
}

impl Feature for Waterlily {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, _: &mut Mt) -> Placed {
        if !is_air(w, x, y, z) || w.block(x, y - 1, z) != Some(w.blocks.water) {
            return None;
        }
        if y >= MAX_Y || y < w.heightmap(x, z) {
            return None;
        }
        w.set(x, y, z, self.lily);
        Some([x, y, z])
    }
}

/// Whether a block is water, or an underwater plant made of it.
fn wet(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    w.block(x, y, z).is_some_and(|block| w.water_material(block))
}

/// Climbs from `y` to the first water or air in a column.
fn climb(w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> i32 {
    let mut y = y;
    while let Some(block) = w.block(x, y, z) {
        if w.water_material(block) || block == w.blocks.air {
            break;
        }
        y += 1;
    }
    y
}

struct Seagrass {
    short: u16,
    top: u16,
    bottom: u16,
    tall: f32,
}

impl Feature for Seagrass {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let mut y = y;
        while y > MIN_Y && !w.block(x, y, z).is_some_and(|block| w.solid_material(block)) {
            y -= 1;
        }
        if !w.block(x, y, z).is_some_and(|block| w.solid_material(block)) {
            return None;
        }
        let cold = w.temperature(x, y, z) < 0.15;
        let height = climb(w, x, y, z);
        let at = w.block(x, height, z);
        let below = w.block(x, height - 1, z).unwrap_or(0);
        // The climb stops at any water material, but seagrass only survives in real water.
        if (at == Some(w.blocks.water) || at == Some(w.blocks.flowing_water))
            && w.holds_plant(below, WaterPlant::Seagrass)
        {
            if self.tall > r.float() {
                if wet(w, x, height + 1, z) && (!cold || wet(w, x, height + 2, z)) {
                    w.set(x, height, z, self.bottom);
                    w.set(x, height + 1, z, self.top);
                }
            } else if !cold || wet(w, x, height + 1, z) {
                w.set(x, height, z, self.short);
            }
        }
        draw_difference(r, 7);
        draw_difference(r, 7);
        Some([x, y, z])
    }
}

/// A kelp column at least 3 tall, ending a few blocks under the surface.
struct Kelp {
    ages: Vec<u16>,
}

impl Kelp {
    fn is_kelp(&self, block: Option<u16>) -> bool {
        block.is_some_and(|block| self.ages.contains(&block))
    }
}

impl Feature for Kelp {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {

        let mut y = y;
        while y > MIN_Y {
            if w.block(x, y - 1, z).is_some_and(|block| w.solid_material(block)) {
                break;
            }
            if self.is_kelp(w.block(x, y, z)) {
                break;
            }
            y -= 1;
        }
        if !w.block(x, y - 1, z).is_some_and(|block| w.solid_material(block)) {
            return None;
        }

        let max_age = self.ages.len() as i32;
        let height = climb(w, x, y, z);
        let at = w.block(x, height, z);
        if at == Some(w.blocks.air) || self.is_kelp(at) || wet(w, x, height - 1, z) || max_age == 0
        {
            return Some([x, y, z]);
        }
        let mut depth = 0;
        while depth < max_age && wet(w, x, height + depth, z) {
            depth += 1;
        }
        if depth < 3 {
            return Some([x, y, z]);
        }

        let tall = if depth >= 4 { r.int_n(depth - 3) + 3 } else { 3 };
        let age = max_age - tall - 1;
        let below = w.block(x, height - 1, z);
        // Kelp's own placement test takes only water, so it never grows over seagrass.
        let open = at == Some(w.blocks.water);
        let holds = below.is_some_and(|block| w.holds_plant(block, WaterPlant::Kelp));
        if open && !self.is_kelp(below) && holds {
            w.set(x, height, z, self.ages[age.max(0) as usize]);
            for i in 1..tall {
                let block = w.block(x, height + i, z);
                if block != Some(w.blocks.water) && block != Some(w.blocks.flowing_water) {
                    break;
                }
                w.set(x, height + i, z, self.ages[(age + i).max(0).min(max_age - 1) as usize]);
            }
        }
        draw_difference(r, 7);
        draw_difference(r, 7);
        Some([x, y, z])
    }
}

/// Four tries for a cluster of 1 to 4 sea pickles.
struct Pickle {
    pickles: [u16; 4],
}

impl Feature for Pickle {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let mut y = y;
        while y > MIN_Y {
            match w.block(x, y, z) {
                Some(block) if !w.solid_material(block) && !self.pickles.contains(&block) => y -= 1,
                _ => break,
            }
        }
        if !w.block(x, y, z).is_some_and(|block| w.solid_material(block)) {
            return None;
        }
        for _ in 0..4 {
            let dz = r.int_n(6);
            let dx = r.int_n(6);
            let cluster = r.int_n(4) as usize;
            let (px, pz) = (x + dx, z + dz);
            let py = climb(w, px, y, pz);
            let at = w.block(px, py, pz);
            if at == Some(w.blocks.air) || at.is_some_and(|block| self.pickles.contains(&block)) {
                continue;
            }
            let below = w.block(px, py - 1, pz);
            if below.is_some_and(|below| w.holds_plant(below, WaterPlant::Pickle)) {
                w.set(px, py, pz, self.pickles[cluster]);
            }
        }
        Some([x, y, z])
    }
}

/// 64 tries for a melon on grass, where the block can be built over.
struct Melon {
    melon: u16,
    grass: u16,
    replaceable: [u16; 4],
}

impl Feature for Melon {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        for _ in 0..64 {
            let dz = draw_difference(r, 7);
            let dy = draw_difference(r, 3);
            let dx = draw_difference(r, 7);
            let (px, py, pz) = (x + dx, y + dy, z + dz);
            if !(MIN_Y..MAX_Y).contains(&py) {
                continue;
            }
            let open = w
                .block(px, py, pz)
                .is_some_and(|block| block == w.blocks.air || self.replaceable.contains(&block));
            if open && w.block(px, py - 1, pz) == Some(self.grass) {
                w.set(px, py, pz, self.melon);
            }
        }
        Some([x, y, z])
    }
}

/// The features this file provides, by identifier. A feature file with the same name wins.
pub fn builtin_features(registry: &Registry) -> Vec<(String, Arc<dyn Feature>)> {
    let id = |name: &str| registry.default_state(&format!("minecraft:{name}"));
    let mut out = legacy_features(registry);
    out.extend(natural_features(registry));
    out.extend(coral_features(registry));
    out.extend(pile_features(registry));
    out.extend(cave_features(registry));
    out.extend(dripstone_features(registry));
    let mut add = |name: &str, feature: Option<Arc<dyn Feature>>| {
        if let Some(feature) = feature {
            out.push((format!("minecraft:{name}"), feature));
        }
    };

    let flowers = [
        ("flower_forest", FlowerKind::FlowerForest),
        ("forest", FlowerKind::Forest),
        ("overworld", FlowerKind::Overworld),
        ("plains", FlowerKind::Plains),
        ("swamp", FlowerKind::Swamp),
    ];
    for (name, kind) in flowers {
        let flower = LegacyFlower::new(kind, &id).map(|f| Arc::new(f) as Arc<dyn Feature>);
        add(&format!("legacy:{name}_flower_feature"), flower);
    }
    for name in ["wildflowers", "leaf_litter", "pink_petals"] {
        let bed = FlowerBed::new(registry, &format!("minecraft:{name}"));
        add(&format!("{name}_feature"), bed.map(|f| Arc::new(f) as Arc<dyn Feature>));
    }

    let meadow = (|| {
        Some(MeadowFlower {
            blocks: [
                id("allium")?,
                id("poppy")?,
                id("cornflower")?,
                id("oxeye_daisy")?,
                id("azure_bluet")?,
                id("dandelion")?,
                id("short_grass")?,
                id("tall_grass")?,
            ],
        })
    })();
    add("meadow_flower_feature", meadow.map(|f| Arc::new(f) as Arc<dyn Feature>));
    add("sulfur_pool", super::dungeon::sulfur_pool(registry));

    let berry = (|| {
        let name = "minecraft:sweet_berry_bush";
        let default = registry.default_state(name)?;
        let mut growth = [default; 8];
        for (stage, slot) in growth.iter_mut().enumerate() {
            let properties = BTreeMap::from([("growth".to_string(), Value::from(stage))]);
            *slot = registry.lookup(name, &properties).unwrap_or(default);
        }
        Some(SweetBerry { growth, grass: id("grass_block")? })
    })();
    add("sweet_berry_bush_feature", berry.map(|f| Arc::new(f) as Arc<dyn Feature>));

    for name in ["brown_mushroom", "red_mushroom"] {
        let mushroom =
            (|| Some(Mushroom { block: id(name)?, soil: [id("mycelium")?, id("podzol")?] }))();
        add(&format!("{name}_feature"), mushroom.map(|f| Arc::new(f) as Arc<dyn Feature>));
    }

    let discs = (|| {
        let (dirt, coarse) = (id("dirt")?, id("coarse_dirt")?);
        let (grass, mud) = (id("grass_block")?, id("mud")?);
        Some([
            ("clay_feature", id("clay")?, vec![dirt, coarse, mud], 4, 1, true),
            ("sand_feature", id("sand")?, vec![dirt, coarse, grass], 7, 2, false),
            ("gravel_feature", id("gravel")?, vec![dirt, coarse, grass], 6, 2, false),
        ])
    })();
    for (name, block, replace, radius, half_height, clay) in discs.into_iter().flatten() {
        let disc = Disc { block, replace, radius, half_height, clay };
        add(name, Some(Arc::new(disc)));
    }

    let reeds = (|| {
        Some(Reeds {
            reeds: id("reeds")?,
            farmland: id("farmland")?,
            frosted_ice: id("frosted_ice")?,
        })
    })();
    add("reeds_feature", reeds.map(|f| Arc::new(f) as Arc<dyn Feature>));

    let pumpkin = (|| {
        let default = id("pumpkin")?;
        let facing = |cardinal: &str| {
            let states =
                BTreeMap::from([("minecraft:cardinal_direction".to_string(), Value::from(cardinal))]);
            registry.lookup("minecraft:pumpkin", &states).unwrap_or(default)
        };
        Some(Pumpkin { pumpkins: CARDINALS.map(facing), grass: id("grass_block")? })
    })();
    add("pumpkin_feature", pumpkin.map(|f| Arc::new(f) as Arc<dyn Feature>));

    let cactus = (|| Some(Cactus { cactus: id("cactus")?, flower: id("cactus_flower")? }))();
    add("cactus_feature", cactus.map(|f| Arc::new(f) as Arc<dyn Feature>));

    let seagrass_state = |kind: &str| {
        let properties = BTreeMap::from([("sea_grass_type".to_string(), Value::from(kind))]);
        registry.lookup("minecraft:seagrass", &properties)
    };
    let densities = [
        ("seagrass_feature", 0.6),
        ("taller_seagrass_feature", 0.8),
        ("shorter_seagrass_feature", 0.4),
        ("shortest_seagrass_feature", 0.3),
    ];
    for (name, tall) in densities {
        let seagrass = (|| {
            Some(Seagrass {
                short: seagrass_state("default")?,
                top: seagrass_state("double_top")?,
                bottom: seagrass_state("double_bot")?,
                tall,
            })
        })();
        add(name, seagrass.map(|f| Arc::new(f) as Arc<dyn Feature>));
    }

    let by_number = |name: &str, state: &str, count: usize| {
        (0..count)
            .map_while(|number| {
                let properties = BTreeMap::from([(state.to_string(), Value::from(number))]);
                registry.lookup(name, &properties)
            })
            .collect::<Vec<_>>()
    };
    let ages = by_number("minecraft:kelp", "kelp_age", 64);
    add("kelp_feature", Some(Arc::new(Kelp { ages })));
    if let Ok(pickles) = <[u16; 4]>::try_from(by_number("minecraft:sea_pickle", "cluster_count", 4))
    {
        add("pickle_feature", Some(Arc::new(Pickle { pickles })));
    }

    let melon = (|| {
        Some(Melon {
            melon: id("melon_block")?,
            grass: id("grass_block")?,
            replaceable: [id("short_grass")?, id("fern")?, id("deadbush")?, id("short_dry_grass")?],
        })
    })();
    add("melon_feature", melon.map(|f| Arc::new(f) as Arc<dyn Feature>));

    add(
        "dead_bush_feature",
        id("deadbush").map(|bush| Arc::new(DeadBush { bush }) as Arc<dyn Feature>),
    );
    add(
        "waterlily_feature",
        id("waterlily").map(|lily| Arc::new(Waterlily { lily }) as Arc<dyn Feature>),
    );
    out
}
