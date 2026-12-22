//! Leaning trunks and what grows on them: savanna acacias, azaleas, dark and pale oaks.

use serde::Deserialize;
use serde_json::Value;

use super::{ALL_SIDES, Canopy, Chance, Placed, Range, Tree, is_free};
use crate::biome::Block;
use crate::blocks::Registry;
use crate::overworld::MAX_Y;
use crate::overworld::feature::FeatureWorld;
use crate::overworld::ore::lookup_block;
use crate::rand::Mt;

/// South, west, north, east.
const LEAN: [(i32, i32); 4] = [(0, 1), (-1, 0), (0, -1), (1, 0)];

pub(super) struct Acacia {
    width: i32,
    base: i32,
    intervals: Vec<i32>,
    min_canopy: i32,
    lean_height: Range,
    lean_steps: Range,
    lean_length: Range,
    diagonal: bool,
    branch_length: Range,
    branch_position: Range,
    branch_chance: Chance,
    branch_canopy: Option<AcaciaCanopy>,
}

pub(super) struct AcaciaCanopy {
    size: i32,
    simplify: bool,
    leaf: u16,
}

impl AcaciaCanopy {
    pub(super) fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        Some(Self {
            size: raw.get("canopy_size")?.as_i64()? as i32,
            simplify: raw.get("simplify_canopy").and_then(Value::as_bool).unwrap_or(false),
            leaf: lookup_block(registry, &Block::deserialize(raw.get("leaf_block")?).ok()?)?,
        })
    }

    pub(super) fn leaf(&self) -> u16 {
        self.leaf
    }
}

pub(super) struct RoofedCanopy {
    height: i32,
    core: Option<i32>,
    outer: i32,
    inner: i32,
    leaf: u16,
}

/// The full layers of a roofed canopy. The feature files say canopy_height 4, but the dark and
/// pale oaks BDS generates have one, their flat roof (Helix f80e7a6).
const ROOFED_LAYERS: i32 = 1;

impl RoofedCanopy {
    pub(super) fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let int = |key| raw.get(key).and_then(Value::as_i64).map(|value| value as i32);
        Some(Self {
            height: ROOFED_LAYERS,
            core: int("core_width"),
            outer: int("outer_radius")?,
            inner: int("inner_radius")?,
            leaf: lookup_block(registry, &Block::deserialize(raw.get("leaf_block")?).ok()?)?,
        })
    }

    pub(super) fn leaf(&self) -> u16 {
        self.leaf
    }

    fn put(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) {
        if w.block(x, y, z) == Some(w.blocks.air) {
            w.set(x, y, z, self.leaf);
        }
    }

    /// Mirrored rings below and above, a core cap on half the trees, then a rounded square.
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, width: i32, r: &mut Mt) {
        let core = self.core.unwrap_or(width);
        let outer = self.outer;
        for dx in -outer..=0 {
            let mx = core - 1 - dx;
            for dz in -outer..=0 {
                let mz = core - 1 - dz;
                let corners = [(dx, dz), (mx, dz), (dx, mz), (mx, mz)];
                for (cx, cz) in corners {
                    self.put(w, x + cx, y - 1, z + cz);
                }
                if (dz > 1 - outer || dx > -outer) && (dx != 1 - outer || dz != -outer) {
                    for (cx, cz) in corners {
                        self.put(w, x + cx, y + self.height, z + cz);
                    }
                }
            }
        }
        if super::next_bool(r) {
            for i in 0..core {
                for j in 0..core {
                    self.put(w, x + i, y + self.height + 1, z + j);
                }
            }
        }
        let inner = self.inner;
        let far = inner + core - 1;
        for layer in 0..self.height {
            for dx in -inner..core + inner {
                for dz in -inner..core + inner {
                    let corner = (dx == -inner || dx == far) && (dz == -inner || dz == far);
                    if !(corner || dx.abs() >= inner && dz.abs() >= inner) {
                        self.put(w, x + dx, y + layer, z + dz);
                    }
                }
            }
        }
    }
}

pub(super) struct SpreadCanopy {
    pub(super) height: Range,
    pub(super) radius: Range,
    pub(super) attempts: i32,
    pub(super) leaves: Vec<(u16, f32)>,
}

impl SpreadCanopy {
    pub(super) fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let mut leaves = Vec::new();
        for entry in raw.get("leaf_blocks")?.as_array()? {
            let [block, weight] = entry.as_array()?.as_slice() else { return None };
            let block = lookup_block(registry, &Block::deserialize(block).ok()?)?;
            leaves.push((block, weight.as_f64()? as f32));
        }
        Some(Self {
            height: Range::parse(raw.get("canopy_height"))?,
            radius: Range::parse(raw.get("canopy_radius"))?,
            attempts: raw.get("leaf_placement_attempts")?.as_i64()? as i32,
            leaves,
        })
    }

    pub(super) fn leaf(&self) -> u16 {
        self.leaves.first().map_or(0, |&(leaf, _)| leaf)
    }

    /// A range draw that always draws, even for a single value.
    pub(super) fn draw(range: Range, random: &mut Mt) -> i32 {
        if range.max < range.min {
            range.min
        } else {
            range.min + random.int_n(range.max - range.min + 1)
        }
    }

    pub(super) fn pick(&self, r: &mut Mt) -> u16 {
        // Weights are added as floats, truncating at every step.
        let total = self.leaves.iter().fold(0, |sum, &(_, weight)| (sum as f32 + weight) as i32);
        let mut value = if total != 0 { r.int_n(total) } else { 0 };
        let mut index = 0;
        value = (value as f32 - self.leaves[0].1) as i32;
        while value >= 0 && index + 1 < self.leaves.len() {
            index += 1;
            value = (value as f32 - self.leaves[index].1) as i32;
        }
        self.leaves[index].0
    }
}

impl Acacia {
    pub(super) fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let mut acacia = Self {
            width: 1,
            base: 5,
            intervals: Vec::new(),
            min_canopy: 3,
            lean_height: Range { min: 1, max: 4 },
            lean_steps: Range { min: 1, max: 4 },
            lean_length: Range::default(),
            diagonal: true,
            branch_length: Range { min: 1, max: 5 },
            branch_position: Range { min: 1, max: 3 },
            branch_chance: Chance::Percent(0.0),
            branch_canopy: None,
        };
        if let Some(width) = raw.get("trunk_width").and_then(Value::as_i64) {
            acacia.width = width as i32;
        }
        if let Some(height) = raw.get("trunk_height") {
            let base = height.get("base").and_then(Value::as_i64).unwrap_or(0) as i32;
            let list = height.get("intervals").and_then(Value::as_array);
            let intervals: Vec<i32> =
                list.into_iter().flatten().filter_map(Value::as_i64).map(|v| v as i32).collect();
            if base != 0 || !intervals.is_empty() {
                acacia.base = base;
                acacia.intervals = intervals;
            }
            if let Some(minimum) = height.get("min_height_for_canopy").and_then(Value::as_i64) {
                acacia.min_canopy = minimum as i32;
            }
        }
        if let Some(lean) = raw.get("trunk_lean") {
            acacia.diagonal =
                lean.get("allow_diagonal_growth").and_then(Value::as_bool).unwrap_or(true);
            let range = |key, default| Range::parse(lean.get(key)).unwrap_or(default);
            acacia.lean_height = range("lean_height", acacia.lean_height);
            acacia.lean_steps = range("lean_steps", acacia.lean_steps);
            acacia.lean_length = range("lean_length", acacia.lean_length);
        }
        if let Some(branches) = raw.get("branches") {
            if let Some(chance) = branches.get("branch_chance") {
                acacia.branch_chance = Chance::parse(chance)?;
            }
            let range = |key, default| Range::parse(branches.get(key)).unwrap_or(default);
            acacia.branch_length = range("branch_length", acacia.branch_length);
            acacia.branch_position = range("branch_position", acacia.branch_position);
            let canopy = branches.get("branch_canopy").and_then(|c| c.get("acacia_canopy"));
            if let Some(canopy) = canopy {
                acacia.branch_canopy = Some(AcaciaCanopy::parse(canopy, registry)?);
            }
        }
        Some(acacia)
    }

    pub(super) fn height(&self, random: &mut Mt) -> i32 {
        self.intervals.iter().fold(self.base, |height, &interval| height + random.int_n(interval))
    }
}

impl Tree {
    /// A trunk or branch block goes where `may_replace` allows, or into air, liquids and plants.
    pub(super) fn acacia_free(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
        if self.above.is_empty() {
            return true;
        }
        let registry = w.registry();
        let Some(block) = w.block(x, y, z) else { return false };
        self.above.matches(registry, block) || is_free(w, block)
    }

    pub(super) fn acacia_trunk(
        &self,
        a: &Acacia,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        h: i32,
        r: &mut Mt,
    ) -> Placed {
        if !self.has_room(w, x, y, z, h) || y >= MAX_Y - h - 1 {
            return None;
        }
        for i in 0..a.width {
            for j in 0..a.width {
                self.place_base(w, x + i, y - 1, z + j);
            }
        }
        let direction = r.int_n(4) as usize;
        let lean_start = h - a.lean_height.draw(r);
        let mut steps = a.lean_steps.draw(r);
        let extra = a.lean_length.draw(r);
        let (mut cx, mut cy, mut cz) = (x, y, z);
        let mut trunk = Vec::new();
        for k in 0..h + extra {
            if k >= lean_start && steps > 0 {
                cx += LEAN[direction].0;
                cz += LEAN[direction].1;
                steps -= 1;
            }
            if k < h {
                cy = y + k;
            }
            if !self.acacia_free(w, cx, cy, cz) {
                continue;
            }
            for i in 0..a.width {
                for j in 0..a.width {
                    let [px, py, pz] =
                        if a.diagonal { [cx + i, cy, cz + j] } else { [x + i, y + k, z + j] };
                    if !self.acacia_free(w, px, py, pz) {
                        continue;
                    }
                    w.set(px, py, pz, self.log);
                    if let Some(decoration) = &self.decoration {
                        let last = a.width - 1;
                        let mask = [i == 0, i != 0 && i == last, j == 0, j != 0 && j == last];
                        decoration.apply(w, px, py, pz, r, mask);
                    }
                    if k >= a.min_canopy {
                        trunk.push([px, py, pz]);
                    }
                }
            }
        }
        let Some(&[lx, ly, lz]) = trunk.last() else { return Some([x, y, z]) };

        match &self.canopy {
            Canopy::Acacia(canopy) => self.acacia_canopy(canopy, w, lx, ly, lz),
            Canopy::Roofed(canopy) => canopy.place(w, lx, ly, lz, a.width, r),
            Canopy::Spread(canopy) => self.spread_canopy(canopy, w, &trunk, r),
            _ => {}
        }

        if !a.diagonal {
            for bx in -1..=a.width {
                for bz in -1..=a.width {
                    if bx >= 0 && bz >= 0 && bx < a.width && bz < a.width {
                        continue;
                    }
                    if !a.branch_chance.roll(r) {
                        continue;
                    }
                    let length = a.branch_length.draw(r);
                    let position = a.branch_position.draw(r);
                    for d in 0..length {
                        let py = ly - d - position;
                        if self.acacia_free(w, x + bx, py, z + bz) {
                            w.set(x + bx, py, z + bz, self.log);
                        }
                    }
                    if let Some(canopy) = &a.branch_canopy {
                        self.acacia_canopy(canopy, w, lx + bx, ly - position, lz + bz);
                    }
                }
            }
            return Some([x, y, z]);
        }

        // A second branch, in another direction than the lean.
        let second = r.int_n(4) as usize;
        if second == direction || !a.branch_chance.roll(r) {
            return Some([x, y, z]);
        }
        let position = a.branch_position.draw(r);
        let mut length = a.branch_length.draw(r);
        let mut k = lean_start - position;
        if k >= h || length <= 0 {
            return Some([x, y, z]);
        }
        let (mut bx, mut bz) = (x, z);
        let mut end = None;
        loop {
            if k > 0 {
                bx += LEAN[second].0;
                bz += LEAN[second].1;
                let py = y + k;
                if self.acacia_free(w, bx, py, bz) {
                    w.set(bx, py, bz, self.log);
                    if let Some(decoration) = &self.decoration {
                        decoration.apply(w, bx, py, bz, r, ALL_SIDES);
                    }
                    end = Some(py);
                    if k + 1 >= h || length <= 1 {
                        break;
                    }
                    k += 1;
                    length -= 1;
                    continue;
                }
            }
            k += 1;
            if k >= h {
                break;
            }
            length -= 1;
            if length <= 0 {
                break;
            }
        }
        if let (Some(py), Some(canopy)) = (end, &a.branch_canopy) {
            self.acacia_canopy(canopy, w, bx, py, bz);
        }
        Some([x, y, z])
    }

    fn acacia_leaf(&self, canopy: &AcaciaCanopy, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) {
        if Self::fits(&self.above, w, x, y, z) {
            w.set(x, y, z, canopy.leaf);
        }
    }

    /// A flat top layer above and a wider square below, its corners cut.
    fn acacia_canopy(
        &self,
        canopy: &AcaciaCanopy,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
    ) {
        let size = canopy.size;
        let big = if size < 3 { 2 } else { size };
        let top = size.max(1);
        if canopy.simplify {
            for dx in 1 - top..top {
                for dz in 1 - top..top {
                    self.acacia_leaf(canopy, w, x + dx, y + 1, z + dz);
                }
            }
        } else {
            for dx in 2 - big..big - 1 {
                for dz in 2 - big..big - 1 {
                    self.acacia_leaf(canopy, w, x + dx, y + 1, z + dz);
                }
            }
            for (dx, dz) in [(top - 1, 0), (1 - top, 0), (0, top - 1), (0, 1 - top)] {
                self.acacia_leaf(canopy, w, x + dx, y + 1, z + dz);
            }
        }
        for dx in -size..=size {
            for dz in -size..=size {
                if dx.abs() != size || dz.abs() != size {
                    self.acacia_leaf(canopy, w, x + dx, y, z + dz);
                }
            }
        }
    }

    /// Around every trunk block that feeds the canopy, tries at random nearby offsets.
    fn spread_canopy(
        &self,
        c: &SpreadCanopy,
        w: &mut FeatureWorld<'_>,
        trunk: &[[i32; 3]],
        r: &mut Mt,
    ) {
        let height = SpreadCanopy::draw(c.height, r);
        let radius = SpreadCanopy::draw(c.radius, r);
        if c.attempts == 0 || c.leaves.is_empty() {
            return;
        }
        for &[x, y, z] in trunk {
            for _ in 0..c.attempts {
                let leaf = c.pick(r);
                let (a, b) = (r.int_n(radius), r.int_n(radius));
                let (e, f) = (r.int_n(height), r.int_n(height));
                let (g, k) = (r.int_n(radius), r.int_n(radius));
                let [px, py, pz] =
                    [x + b + a - radius + 1, y + f + e - height + 1, z + k + g - radius + 1];
                if self.acacia_free(w, px, py, pz) {
                    w.set(px, py, pz, leaf);
                }
            }
        }
    }
}
