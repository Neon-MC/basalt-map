//! Mangroves: roots that lift the trunk, branches, and propagules under the leaves.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::Value;

use super::acacia::SpreadCanopy;
use super::{ALL_SIDES, Chance, Decoration, Matcher, Placed, Range, Tree, draw_inclusive, is_free};
use crate::biome::Block;
use crate::blocks::Registry;
use crate::overworld::feature::FeatureWorld;
use crate::overworld::ore::lookup_block;
use crate::rand::Mt;

/// North, east, south, west.
const ROOT_SIDES: [(i32, i32); 4] = [(0, -1), (1, 0), (0, 1), (-1, 0)];
/// North, south, west, east.
const BRANCH_SIDES: [(i32, i32); 4] = [(0, -1), (0, 1), (-1, 0), (1, 0)];

struct Roots {
    width: i32,
    length: i32,
    offset: Range,
    root: u16,
    muddy: u16,
    mud: u16,
    above: Option<(u16, Chance)>,
    through: Matcher,
}

struct MangroveCanopy {
    spread: SpreadCanopy,
    decoration: Option<Decoration>,
    hanging: Option<(u16, Chance)>,
}

pub(super) struct Mangrove {
    base: i32,
    rand_a: i32,
    rand_b: i32,
    branch_length: Range,
    branch_steps: Range,
    roots: Option<Roots>,
    canopy: Option<MangroveCanopy>,
}

impl Mangrove {
    pub(super) fn parse(trunk: &Value, tree: &Value, registry: &Registry) -> Option<Self> {
        let block = |raw: &Value, key: &str| {
            lookup_block(registry, &Block::deserialize(raw.get(key)?).ok()?)
        };
        let int = |raw: &Value, key: &str| raw.get(key).and_then(Value::as_i64).map(|v| v as i32);
        let height = trunk.get("trunk_height")?;
        let branches = trunk.get("branches")?;

        let roots = tree.get("mangrove_roots").and_then(|raw| {
            let above = raw.get("above_root").and_then(|above| {
                let block = block(above, "above_root_block")?;
                Some((block, Chance::parse(above.get("above_root_chance")?)?))
            });
            let through = raw.get("roots_may_grow_through").and_then(Value::as_array);
            Some(Roots {
                width: int(raw, "max_root_width")?,
                length: int(raw, "max_root_length")?,
                offset: Range::parse(raw.get("y_offset"))?,
                root: block(raw, "root_block")?,
                muddy: block(raw, "muddy_root_block")?,
                mud: block(raw, "mud_block")?,
                above,
                through: Matcher::parse(through.map_or(&[][..], Vec::as_slice)),
            })
        });
        let canopy = match tree.get("mangrove_canopy") {
            Some(raw) => {
                let hanging = raw.get("hanging_block_placement_chance").and_then(|chance| {
                    Some((block(raw, "hanging_block")?, Chance::parse(chance)?))
                });
                Some(MangroveCanopy {
                    spread: SpreadCanopy::parse(raw, registry)?,
                    decoration: Decoration::parse(raw.get("canopy_decoration"), registry)?,
                    hanging,
                })
            }
            None => None,
        };
        Some(Self {
            base: int(height, "base")?,
            rand_a: int(height, "height_rand_a")?,
            rand_b: int(height, "height_rand_b")?,
            branch_length: Range::parse(branches.get("branch_length"))?,
            branch_steps: Range::parse(branches.get("branch_steps"))?,
            roots,
            canopy,
        })
    }
}

impl Tree {
    fn root_free(&self, roots: &Roots, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3]) -> bool {
        let registry = w.registry();
        let Some(block) = w.block(x, y, z) else { return false };
        roots.through.is_empty()
            || roots.through.matches(registry, block)
            || is_free(w, block)
            || registry.has_tag(block, "leaves")
    }

    pub(super) fn mangrove(
        &self,
        m: &Mangrove,
        w: &mut FeatureWorld<'_>,
        at: [i32; 3],
        r: &mut Mt,
    ) -> Placed {
        let height = m.base + r.int_n(m.rand_a + 1) + r.int_n(m.rand_b + 1);
        let start = match &m.roots {
            Some(roots) => self.mangrove_roots(roots, w, at, height, r)?,
            None => at,
        };
        self.mangrove_trunk(m, w, start, height, r);
        Some(start)
    }

    fn mangrove_roots(
        &self,
        roots: &Roots,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        h: i32,
        r: &mut Mt,
    ) -> Option<[i32; 3]> {
        let offset = roots.offset.draw(r);
        let top = y + offset;
        if !self.has_room(w, x, y, z, offset + h) {
            return None;
        }
        for cy in y..top {
            if !self.root_free(roots, w, [x, cy, z]) {
                return None;
            }
        }

        let mut all = vec![[x, top - 1, z]];
        for side in ROOT_SIDES {
            let start = [x + side.0, top, z + side.1];
            let mut list = Vec::new();
            self.root_walk(roots, w, start, side, [x, top, z], &mut list, 0, r);
            if list.is_empty() || list.len() > roots.length as usize {
                return None;
            }
            all.append(&mut list);
            all.push(start);
        }
        for p in all {
            if !self.root_free(roots, w, p) {
                continue;
            }
            let [px, py, pz] = p;
            if w.block(px, py, pz) == Some(roots.mud) {
                w.set(px, py, pz, roots.muddy);
                continue;
            }
            w.set(px, py, pz, roots.root);
            if let Some((block, chance)) = roots.above
                && chance.roll(r)
                && w.block(px, py + 1, pz) == Some(w.blocks.air)
            {
                w.set(px, py + 1, pz, block);
            }
        }
        Some([x, top, z])
    }

    /// Goes down, or out and down near the width limit. Past the length limit the list empties.
    #[allow(clippy::too_many_arguments)]
    fn root_walk(
        &self,
        roots: &Roots,
        w: &mut FeatureWorld<'_>,
        p: [i32; 3],
        (dx, dz): (i32, i32),
        origin: [i32; 3],
        list: &mut Vec<[i32; 3]>,
        layer: i32,
        r: &mut Mt,
    ) -> bool {
        if layer == roots.length || list.len() > roots.length as usize {
            list.clear();
            return false;
        }
        let below = [p[0], p[1] - 1, p[2]];
        let side = [p[0] + dx, p[1], p[2] + dz];
        let distance = (0..3).map(|axis| (origin[axis] - p[axis]).abs()).sum::<i32>();
        let mut next = vec![];
        if roots.width - 3 >= distance || roots.width < distance {
            let turn =
                roots.width >= distance && r.float() >= 0.2 && r.next_u32() & 0x800_0000 != 0;
            next.push(if turn { side } else { below });
        } else {
            next.push(below);
            if r.float() < 0.2 {
                next.push([side[0], side[1] - 1, side[2]]);
            }
        }
        for candidate in next {
            if !self.root_free(roots, w, candidate) {
                continue;
            }
            list.push(candidate);
            if !self.root_walk(roots, w, candidate, (dx, dz), origin, list, layer + 1, r) {
                return false;
            }
        }
        true
    }

    /// A trunk with a chance of a branch at each log, then leaves around the top and the branches.
    fn mangrove_trunk(
        &self,
        m: &Mangrove,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        h: i32,
        r: &mut Mt,
    ) {
        let mut spots = Vec::new();
        for i in 0..h {
            let ly = y + i;
            if self.acacia_free(w, x, ly, z) {
                w.set(x, ly, z, self.log);
                if i < h - 1 && r.next_u32() & 0x800_0000 != 0 {
                    self.mangrove_branch(m, w, [x, ly, z], h, &mut spots, r);
                }
            }
            if i == h - 1 {
                spots.push([x, ly + 1, z]);
            }
        }
        if let Some(canopy) = m.canopy.as_ref().filter(|c| !c.spread.leaves.is_empty()) {
            self.mangrove_canopy(canopy, w, &spots, r);
        }
    }

    fn mangrove_branch(
        &self,
        m: &Mangrove,
        w: &mut FeatureWorld<'_>,
        [x, ly, z]: [i32; 3],
        h: i32,
        spots: &mut Vec<[i32; 3]>,
        r: &mut Mt,
    ) {
        let (dx, dz) = BRANCH_SIDES[r.int_n(4) as usize];
        let length = draw_inclusive(m.branch_length, r);
        let offset = length - draw_inclusive(m.branch_length, r) - 1;
        let mut steps = draw_inclusive(m.branch_steps, r);
        let mut j = offset.max(0);
        let mut end = j + ly;
        let (mut bx, mut bz) = (x, z);
        if offset < h && steps > 0 {
            loop {
                if j != 0 {
                    bx += dx;
                    bz += dz;
                    end = j + ly;
                    if self.acacia_free(w, bx, j + ly, bz) {
                        w.set(bx, j + ly, bz, self.log);
                        end += 1;
                    }
                    spots.push([bx, j + ly, bz]);
                }
                j += 1;
                if j >= h {
                    break;
                }
                steps -= 1;
                if steps <= 0 {
                    break;
                }
            }
        }
        if end - ly > 1 {
            spots.push([bx, end, bz]);
            spots.push([bx, end - 2, bz]);
        }
    }

    fn mangrove_canopy(
        &self,
        c: &MangroveCanopy,
        w: &mut FeatureWorld<'_>,
        spots: &[[i32; 3]],
        r: &mut Mt,
    ) {
        let height = SpreadCanopy::draw(c.spread.height, r);
        let radius = SpreadCanopy::draw(c.spread.radius, r);
        let mut placed = Vec::new();
        for &[x, y, z] in spots {
            for _ in 0..c.spread.attempts {
                let leaf = c.spread.pick(r);
                let a = r.int_n(radius);
                let px = x + a - r.int_n(radius);
                let e = r.int_n(height);
                let py = y + e - r.int_n(height);
                let g = r.int_n(radius);
                let pz = z + g - r.int_n(radius);
                // A spot that already holds the leaf doesn't change, and only the changed ones
                // are shuffled and decorated below.
                let held = w.block(px, py, pz);
                if held.is_some_and(|held| held != leaf) && self.acacia_free(w, px, py, pz) {
                    w.set(px, py, pz, leaf);
                    placed.push([px, py, pz]);
                }
            }
        }
        if placed.is_empty() {
            return;
        }
        for i in 1..placed.len() {
            let j = (r.next_u32() % (i as u32 + 1)) as usize;
            placed.swap(i, j);
        }
        if let Some(decoration) = &c.decoration {
            for &[x, y, z] in &placed {
                decoration.apply(w, x, y, z, r, ALL_SIDES);
            }
        }
        let Some((hanging, chance)) = c.hanging else { return };

        // Propagules want two air blocks below a leaf, and none within a block of another, the
        // level above and below included.
        let air = w.blocks.air;
        let mut taken = HashSet::new();
        for [x, y, z] in placed {
            let below = [x, y - 1, z];
            if taken.contains(&below) || !chance.roll(r) {
                continue;
            }
            if (1..=2).any(|k| w.block(x, y - k, z) != Some(air)) {
                continue;
            }
            for dx in -1..=1 {
                for dy in -2..=0 {
                    for dz in -1..=1 {
                        taken.insert([x + dx, y + dy, z + dz]);
                    }
                }
            }
            w.set(x, y - 1, z, hanging);
        }
    }
}
