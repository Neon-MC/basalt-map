//! Ore veins: spheres along a short line through a position.

use std::sync::{Arc, OnceLock};

use serde::Deserialize;
use serde_json::Value;

use super::feature::{Feature, FeatureWorld};
use super::surface::flattened;
use crate::biome::Block;
use crate::blocks::{BlockSet, Registry};
use crate::noise::truncate;
use crate::rand::Mt;

pub(crate) const PI: f32 = 3.141_592_7;
pub(crate) const TABLE_RADIAN: f32 = 10430.378;
pub(crate) const TABLE_QUARTER: f32 = 16384.0;
const TABLE_SIZE: usize = 65536;
/// The six neighbours, in the order the game checks them.
const NEIGHBOURS: [[i32; 3]; 6] =
    [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];

/// The sine table the game uses for angles, one entry per 1/65536 of a turn.
fn sin_table() -> &'static [f32] {
    static TABLE: OnceLock<Vec<f32>> = OnceLock::new();
    TABLE.get_or_init(|| {
        (0..TABLE_SIZE)
            .map(|i| (i as f64 * std::f64::consts::PI * 2.0 / TABLE_SIZE as f64).sin() as f32)
            .collect()
    })
}

pub(crate) fn table_sin(value: f32) -> f32 {
    sin_table()[usize::from(truncate(value) as u16)]
}

/// Old block-with-state names, as the game upgrades them on load.
fn upgraded_block(block: &Block) -> Option<&'static str> {
    let state = block.states.values().find_map(Value::as_str)?;
    Some(match (block.name.as_str(), state) {
        ("minecraft:stone", "granite") => "minecraft:granite",
        ("minecraft:stone", "diorite") => "minecraft:diorite",
        ("minecraft:stone", "andesite") => "minecraft:andesite",
        ("minecraft:dirt", "coarse") => "minecraft:coarse_dirt",
        ("minecraft:tallgrass", "tall" | "default") => "minecraft:short_grass",
        ("minecraft:tallgrass", "fern") => "minecraft:fern",
        _ => return None,
    })
}

/// Resolves a block from a data file, upgrading old names.
pub(super) fn lookup_block(registry: &Registry, block: &Block) -> Option<u16> {
    if let Some(state) = registry.lookup(&block.name, &block.states) {
        return Some(state);
    }
    // Dripleaves still use the old integer direction.
    if let Some(direction) = block.states.get("direction").and_then(Value::as_u64)
        && let Some(name) = ["south", "west", "north", "east"].get(direction as usize)
    {
        let mut states = block.states.clone();
        states.remove("direction");
        states.insert("minecraft:cardinal_direction".to_string(), Value::from(*name));
        if let Some(state) = registry.lookup(&block.name, &states) {
            return Some(state);
        }
    }
    if let Some(name) = upgraded_block(block) {
        return registry.default_state(name);
    }
    registry.default_state(&flattened(block)?)
}

#[derive(Deserialize)]
struct RawRule {
    places_block: Block,
    #[serde(default)]
    may_replace: Vec<Block>,
}

#[derive(Deserialize)]
struct RawOre {
    description: RawDescription,
    #[serde(default)]
    count: i32,
    #[serde(default)]
    discard_chance_on_air_exposure: f32,
    #[serde(default)]
    replace_rules: Vec<RawRule>,
}

#[derive(Deserialize)]
struct RawDescription {
    identifier: String,
}

struct ReplaceRule {
    place: u16,
    may_replace: Arc<BlockSet>,
}

pub struct Ore {
    count: i32,
    discard: f32,
    rules: Vec<ReplaceRule>,
}

#[derive(Clone, Copy)]
struct Sphere {
    x: f32,
    y: f32,
    z: f32,
    r2: f32,
    r: f32,
}

impl Ore {
    pub fn parse(raw: &Value, registry: &Registry) -> Result<Option<(String, Self)>, String> {
        let parsed = RawOre::deserialize(raw).map_err(|e| e.to_string())?;
        let mut rules = Vec::new();
        for rule in &parsed.replace_rules {
            let place = lookup_block(registry, &rule.places_block)
                .ok_or_else(|| format!("ore block {} is missing", rule.places_block.name))?;
            let may_replace: BlockSet = rule
                .may_replace
                .iter()
                .flat_map(|block| {
                    registry.states_of(upgraded_block(block).unwrap_or(&block.name)).iter().copied()
                })
                .collect();
            rules.push(ReplaceRule { place, may_replace: Arc::new(may_replace) });
        }
        if parsed.count <= 0 || rules.is_empty() {
            return Ok(None);
        }
        let ore =
            Self { count: parsed.count, discard: parsed.discard_chance_on_air_exposure, rules };
        Ok(Some((parsed.description.identifier, ore)))
    }

    /// Replaces a block by the first rule that takes it.
    fn replace(
        &self,
        world: &mut FeatureWorld<'_>,
        current: u16,
        [x, y, z]: [i32; 3],
        random: &mut Mt,
    ) -> bool {
        for rule in &self.rules {
            if !rule.may_replace.contains(&current) || current == rule.place {
                continue;
            }
            if self.discard > 0.0 {
                let check = self.discard >= 1.0 || random.float() < self.discard;
                if check && air_next_to(world, x, y, z) {
                    continue;
                }
            }
            world.replace(x, y, z, rule.place, &rule.may_replace);
            return true;
        }
        false
    }
}

fn air_next_to(world: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
    let air = world.blocks.air;
    NEIGHBOURS.iter().any(|[dx, dy, dz]| world.block(x + dx, y + dy, z + dz) == Some(air))
}

/// Drops spheres fully inside a later sphere.
fn outermost(spheres: &[Sphere]) -> Vec<Sphere> {
    let mut kept = Vec::with_capacity(spheres.len());
    for (i, a) in spheres.iter().enumerate() {
        let inside = spheres[i + 1..].iter().any(|b| {
            let (dz, dx, dy) = (b.z - a.z, b.x - a.x, b.y - a.y);
            let distance = f64::from(dz * dz + (dx * dx + dy * dy)).sqrt() as f32;
            !(a.r > b.r) && b.r > distance + a.r
        });
        if !inside {
            kept.push(*a);
        }
    }
    kept
}

impl Feature for Ore {
    fn place(
        &self,
        world: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        random: &mut Mt,
    ) -> Option<[i32; 3]> {
        let mut placed = false;
        vein(self.count, x, y, z, random, |random, position| {
            if let Some(current) = world.block(position[0], position[1], position[2]) {
                placed |= self.replace(world, current, position, random);
            }
        });
        placed.then_some([x, y, z])
    }
}

/// The vein of an ore feature (OreFeature::place, sub_D2F38D0): `count` spheres along a short
/// line through (x + 8, y, z + 8). `visit` gets every block inside a sphere, x outer, then z,
/// then y, with the random, which it may draw from as BDS does while placing. Draws the angle,
/// the start and end heights, then a radius per sphere. False when every sphere was dropped.
pub(crate) fn vein(
    count: i32,
    x: i32,
    y: i32,
    z: i32,
    random: &mut Mt,
    mut visit: impl FnMut(&mut Mt, [i32; 3]),
) -> bool {
    let count_f = count as f32;
    let angle = random.float() * PI * TABLE_RADIAN;
    let (sin_a, cos_a) = (table_sin(angle), table_sin(angle + TABLE_QUARTER));
    let scale = count_f * 0.125;
    let (sx, cz) = (sin_a * scale, scale * cos_a);
    let (fx, fy, fz) = (x as f32, y as f32, z as f32);

    let start_z = (cz + 8.0) + fz;
    let start_x = (sx + 8.0) + fx;
    let start_y = (random.int_n(3) as f32 + -2.0) + fy;
    let end_z = fz + (8.0 - cz);
    let end_x = (8.0 - sx) + fx;
    let end_y = (random.int_n(3) as f32 + -2.0) + fy;
    let (dx, dy, dz) = (end_x - start_x, end_y - start_y, end_z - start_z);

    let inverse = 1.0 / count_f;
    let inverse_pi = inverse * PI;
    let spheres: Vec<Sphere> = (0..count)
        .map(|i| {
            let index = i as f32;
            let next = random.float();
            let wave = table_sin((index * inverse_pi) * TABLE_RADIAN);
            let radius = ((wave + 1.0) * ((next * count_f) * 0.0625) + 1.0) * 0.5;
            let r2 = radius * radius;
            Sphere {
                x: inverse * (index * dx) + start_x,
                y: inverse * (index * dy) + start_y,
                z: (dz * index) * inverse + start_z,
                r2,
                r: f64::from(r2).sqrt() as f32,
            }
        })
        .collect();

    let kept = outermost(&spheres);
    if kept.is_empty() {
        return false;
    }
    let bound = |pick: fn(&Sphere) -> f32| {
        let low = kept.iter().map(|s| (pick(s) - s.r).floor() as i32).min().unwrap_or(0);
        let high = kept.iter().map(|s| (pick(s) + s.r).floor() as i32).max().unwrap_or(0);
        (low, high)
    };
    let (min_x, max_x) = bound(|s| s.x);
    let (min_y, max_y) = bound(|s| s.y);
    let (min_z, max_z) = bound(|s| s.z);

    // Coordinates step by adding, as rounding at large positions depends on it. A sphere holds
    // no block of a column it's too far from sideways: the distance only grows with height, so
    // each column tests the few spheres near it.
    let mut near_x: Vec<(Sphere, f32)> = Vec::with_capacity(kept.len());
    let mut near: Vec<(Sphere, f32)> = Vec::with_capacity(kept.len());
    let mut px = min_x as f32 + 0.5;
    for block_x in min_x..=max_x {
        near_x.clear();
        near_x.extend(kept.iter().map(|s| (*s, px - s.x)).filter(|(s, ddx)| s.r2 > ddx * ddx));
        let mut pz = min_z as f32 + 0.5;
        for block_z in min_z..=max_z {
            near.clear();
            near.extend(near_x.iter().filter(|(s, ddx)| {
                let ddz = pz - s.z;
                s.r2 > ddz * ddz + ddx * ddx
            }));
            let mut py = min_y as f32 + 0.5;
            if !near.is_empty() {
                for block_y in min_y..=max_y {
                    let hit = near.iter().any(|(s, ddx)| {
                        let (ddz, ddy) = (pz - s.z, py - s.y);
                        s.r2 > ddz * ddz + (ddx * ddx + ddy * ddy)
                    });
                    if hit {
                        visit(random, [block_x, block_y, block_z]);
                    }
                    py += 1.0;
                }
            }
            pz += 1.0;
        }
        px += 1.0;
    }
    true
}
