//! Poplars, fallen logs, and the mushrooms that grow on the side of logs.

use std::collections::BTreeMap;

use basalt_protocol::Tag;
use serde::Deserialize;
use serde_json::Value;

use super::{
    ALL_SIDES, Canopy, Placed, Range, Tree, draw_inclusive, is_free, next_bool, with_axis,
};
use crate::biome::Block;
use crate::blocks::Registry;
use crate::overworld::feature::{Feature, FeatureWorld};
use crate::overworld::features::Reference;
use crate::overworld::ore::lookup_block;
use crate::overworld::{MAX_Y, MIN_Y};
use crate::rand::Mt;

const NORTH: u8 = 2;
const SOUTH: u8 = 3;
const WEST: u8 = 4;
const EAST: u8 = 5;

fn facing_step(facing: u8) -> (i32, i32) {
    match facing {
        NORTH => (0, -1),
        SOUTH => (0, 1),
        WEST => (-1, 0),
        _ => (1, 0),
    }
}

pub(super) struct PoplarCanopy {
    radii: Vec<(i32, i32)>,
    height: Range,
    hole_chance: f32,
    branch_x: u16,
    branch_z: u16,
}

impl PoplarCanopy {
    pub(super) fn parse(raw: &Value, registry: &Registry) -> Option<(Self, u16)> {
        let mut radii = Vec::new();
        for entry in raw.get("radius")?.as_array()? {
            let int = |key| entry.get(key).and_then(Value::as_i64).map(|value| value as i32);
            radii.push((int("value")?, int("weight")?));
        }
        let block = |key| lookup_block(registry, &Block::deserialize(raw.get(key)?).ok()?);
        let branch = block("branch_block")?;
        let canopy = Self {
            radii,
            height: Range::parse(raw.get("height")).unwrap_or(Range { min: 5, max: 6 }),
            hole_chance: raw.get("side_hole_chance").and_then(Value::as_f64).unwrap_or(0.0) as f32,
            branch_x: with_axis(registry, branch, "x"),
            branch_z: with_axis(registry, branch, "z"),
        };
        Some((canopy, block("leaf_block")?))
    }

    fn radius(&self, r: &mut Mt) -> i32 {
        if self.radii.is_empty() {
            return 0;
        }
        let total: i32 = self.radii.iter().map(|&(_, weight)| weight).sum();
        let mut value = if total != 0 { r.int_n(total) } else { 0 };
        let mut index = 0;
        value -= self.radii[0].1;
        while value >= 0 && index + 1 < self.radii.len() {
            index += 1;
            value -= self.radii[index].1;
        }
        self.radii[index].0 - 1
    }
}

/// The quadrants on one diagonal reach one block further. On the top two layers the others are
/// one shorter.
fn skew(dx: i32, dz: i32, flip: bool, top: bool) -> i32 {
    let long = if flip {
        (dx > 0 && dz > 0) || (dx < 0 && dz < 0)
    } else {
        (dx > 0 && dz < 0) || (dx < 0 && dz > 0)
    };
    match (long, top) {
        (true, _) => 1,
        (_, true) => -1,
        _ => 0,
    }
}

struct Layers {
    x: i32,
    y: i32,
    z: i32,
    height: i32,
    flip: bool,
    hole_chance: f32,
}

impl Tree {
    /// A straight trunk with side logs just below a canopy around its top.
    pub(super) fn poplar_trunk(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        h: i32,
        remaining: Range,
        branches: Range,
        log_decoration: Option<&Reference>,
        r: &mut Mt,
    ) -> Placed {
        if !self.has_room(w, x, y, z, h) || y >= MAX_Y - h - 1 {
            return None;
        }
        self.place_base(w, x, y - 1, z);
        let remaining = draw_inclusive(remaining, r);
        for k in 0..h {
            let ly = y + k;
            if Self::fits(&self.above, w, x, ly, z) {
                w.set(x, ly, z, self.log);
                if let Some(decoration) = &self.decoration {
                    decoration.apply(w, x, ly, z, r, ALL_SIDES);
                }
            }
            if let Some(feature) = log_decoration {
                feature.place(w, [x, ly, z], r);
            }
        }

        let mut facings = [NORTH, EAST, SOUTH, WEST];
        if r.next_u32() & 1 == 0 {
            facings.swap(0, 1);
        }
        let swap = (r.next_u32() % 3) as usize;
        facings.swap(2, swap);
        let swap = (r.next_u32() & 3) as usize;
        facings.swap(3, swap);

        let count = draw_inclusive(branches, r);
        let trunk = h - remaining;
        let branch_y = y + trunk - 1;
        for &facing in facings.iter().take(count.max(0) as usize) {
            let (dx, dz) = facing_step(facing);
            if Self::fits(&self.above, w, x + dx, branch_y, z + dz) {
                let log = if facing == NORTH || facing == SOUTH { self.log_z } else { self.log_x };
                w.set(x + dx, branch_y, z + dz, log);
                if let Some(decoration) = &self.decoration {
                    decoration.apply(w, x + dx, branch_y, z + dz, r, ALL_SIDES);
                }
            }
        }
        if let Canopy::Poplar(canopy) = &self.canopy {
            self.poplar_canopy(canopy, w, x, y + trunk, z, r);
        }
        Some([x, y, z])
    }

    fn poplar_canopy(
        &self,
        c: &PoplarCanopy,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        r: &mut Mt,
    ) {
        let radius = c.radius(r);
        let height = draw_inclusive(c.height, r);
        let flip = next_bool(r);
        let layers = Layers { x, y, z, height, flip, hole_chance: c.hole_chance };

        self.poplar_layer(&layers, w, r, radius - 2, height - 1);
        self.poplar_layer(&layers, w, r, radius - 1, height - 2);
        self.poplar_layer(&layers, w, r, radius - 1, height - 3);
        for offset in (1..=height - 4).rev() {
            self.poplar_layer(&layers, w, r, radius, offset);
        }
        // Straight log arms out from the trunk.
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                let along_z = dx == 0 && radius - dz.abs() >= 4;
                let along_x = dz == 0 && radius - dx.abs() >= 4;
                if !along_z && !along_x {
                    continue;
                }
                if dx.abs() + dz.abs() > radius + skew(dx, dz, flip, false) - 2 {
                    continue;
                }
                let (bx, ly, bz) = (x + dx, y + height - 4, z + dz);
                if Self::fits(&self.above, w, bx, ly, bz) {
                    w.set(bx, ly, bz, if dz == 0 { c.branch_x } else { c.branch_z });
                }
            }
        }
        self.poplar_layer(&layers, w, r, radius - 1, 0);
        let bottom = if radius >= 3 { (radius - 2).min(2) } else { 1 };
        self.poplar_layer(&layers, w, r, bottom, -1);
    }

    /// A diamond of leaves, a block wider where a float beats the hole chance.
    fn poplar_layer(
        &self,
        l: &Layers,
        w: &mut FeatureWorld<'_>,
        r: &mut Mt,
        radius: i32,
        offset: i32,
    ) {
        let top = offset == l.height - 1 || offset == l.height - 2;
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                if top && (dz.abs() == radius || dx.abs() == radius) {
                    continue;
                }
                let mut limit = radius + skew(dx, dz, l.flip, top) - 1;
                if l.hole_chance < r.float() {
                    limit += 1;
                }
                if dx.abs() + dz.abs() > limit {
                    continue;
                }
                let (bx, ly, bz) = (l.x + dx, l.y + offset, l.z + dz);
                if Self::fits(&self.above, w, bx, ly, bz) {
                    w.set(bx, ly, bz, self.leaf);
                }
            }
        }
    }

    /// A stump, and a log lying on the ground a little way off if it fits.
    pub(super) fn fallen_trunk(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        h: i32,
        modifier: Range,
        stump: Range,
        log_decoration: Option<&Reference>,
        r: &mut Mt,
    ) -> Placed {
        if !self.has_room(w, x, y, z, h) {
            return None;
        }
        let modifier = modifier.draw(r);
        let facing = (r.int_n(4) + 2) as u8;
        let distance = r.int_n(2) + 2;
        let stump = stump.draw(r);
        let (dx, dz) = facing_step(facing);
        let (sx, sz) = (x + dx * distance, z + dz * distance);
        let length = h + modifier - 2;

        let mut ly = y + stump;
        while ly > MIN_Y {
            match w.block(sx, ly - 1, sz) {
                Some(block) if !is_free(w, block) => break,
                _ => ly -= 1,
            }
        }

        let mut fits = true;
        let mut run = 0;
        for i in 0..length {
            let (px, pz) = (sx + dx * i, sz + dz * i);
            if w.block(px, ly, pz).is_some_and(|block| !is_free(w, block)) {
                fits = false;
            }
            let held = w.block(px, ly - 1, pz).is_some_and(|block| w.solid_material(block));
            if !held && run >= 2 {
                fits = false;
            }
            run = if held { 0 } else { run + 1 };
        }
        if fits {
            let log = if facing == NORTH || facing == SOUTH { self.log_z } else { self.log_x };
            for i in 0..length {
                let (px, pz) = (sx + dx * i, sz + dz * i);
                w.set(px, ly, pz, log);
                if let Some(feature) = log_decoration {
                    feature.place(w, [px, ly, pz], r);
                }
            }
        }

        let mut top = None;
        for k in 0..stump {
            if Self::fits(&self.above, w, x, y + k, z) && y + k < MAX_Y {
                w.set(x, y + k, z, self.log);
                if let Some(decoration) = &self.decoration {
                    decoration.apply(w, x, y + k, z, r, ALL_SIDES);
                }
                top = Some(y + k);
            }
        }
        self.place_base(w, x, y - 1, z);
        Some([x, top? + 1, z])
    }
}

/// A block such as a shelf mushroom on the side of a log.
pub struct HorizontalDecoration {
    name: String,
    /// North, south, west and east, each with its two growth stages.
    states: [[u16; 2]; 4],
    bark_side_only: bool,
    allow_adjacent: bool,
}

impl HorizontalDecoration {
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        const DIRECTION: &str = "minecraft:cardinal_direction";
        let block = Block::deserialize(raw.get("places_block")?).ok()?;
        let default = lookup_block(registry, &block)?;
        let name = registry.state(default)?.name.clone();
        if !registry.has_state(&name, DIRECTION) || !registry.has_state(&name, "growth") {
            return None;
        }
        let state = |direction: &str, growth: i32| {
            let properties = BTreeMap::from([
                (DIRECTION.to_string(), Value::from(direction)),
                ("growth".to_string(), Value::from(growth)),
            ]);
            registry.lookup(&name, &properties).unwrap_or(default)
        };
        let flag = |key| raw.get(key).and_then(Value::as_bool).unwrap_or(false);
        let states = ["north", "south", "west", "east"].map(|d| [state(d, 0), state(d, 1)]);
        Some(Self {
            states,
            bark_side_only: flag("bark_side_only"),
            allow_adjacent: flag("allow_adjacent"),
            name,
        })
    }

    fn is_this(&self, w: &FeatureWorld<'_>, block: Option<u16>) -> bool {
        block
            .and_then(|block| w.registry().state(block))
            .is_some_and(|state| state.name == self.name)
    }
}

impl Feature for HorizontalDecoration {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let face = (r.int_n(4) + 2) as u8;
        let (dx, dz) = facing_step(face);
        let (tx, tz) = (x + dx, z + dz);
        let empty = w.block(tx, y, tz) == Some(w.blocks.air);
        let mut alone = true;
        if !self.allow_adjacent {
            let around = [
                [x, y, z - 1],
                [x + 1, y, z],
                [x, y, z + 1],
                [x - 1, y, z],
                [tx, y + 1, tz],
                [tx, y - 1, tz],
                [tx, y, tz - 1],
                [tx, y, tz + 1],
                [tx - 1, y, tz],
                [tx + 1, y, tz],
            ];
            alone = !around.iter().any(|&[px, py, pz]| {
                let block = w.block(px, py, pz);
                self.is_this(w, block)
            });
        }
        if self.bark_side_only {
            let state = w.block(x, y, z).and_then(|block| w.registry().state(block))?;
            let axis = state.states.iter().find(|(key, _)| key.as_ref() == b"pillar_axis")?;
            let Tag::String(axis) = &axis.1 else { return None };
            let sideways = face == WEST || face == EAST;
            if (sideways && axis.as_ref() == b"x") || (!sideways && axis.as_ref() == b"z") {
                return None;
            }
        }
        if !alone || !empty {
            return None;
        }
        let growth = r.int_n(2) as usize;
        w.set(tx, y, tz, self.states[usize::from(face - 2)][growth]);
        Some([tx, y, tz])
    }
}
