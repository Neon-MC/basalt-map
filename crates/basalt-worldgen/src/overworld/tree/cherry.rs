//! Cherry trees: one or two arching branches, each with a wide flat canopy.

use serde::Deserialize;
use serde_json::Value;

use super::{Chance, Placed, Range, Tree, draw_inclusive};
use crate::biome::Block;
use crate::blocks::Registry;
use crate::overworld::MAX_Y;
use crate::overworld::feature::FeatureWorld;
use crate::overworld::ore::lookup_block;
use crate::rand::Mt;

/// +z, -x, -z, +x.
const SIDES: [(i32, i32); 4] = [(0, 1), (-1, 0), (0, -1), (1, 0)];
/// The side square to each of [`SIDES`].
const SQUARE: [usize; 4] = [3, 0, 1, 2];

struct CherryCanopy {
    leaf: u16,
    height: Range,
    radius: Range,
    wide_hole: Chance,
    corner_hole: Chance,
    hanging: Chance,
    hanging_extension: Chance,
}

impl CherryCanopy {
    fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let chance = |key| raw.get(key).and_then(Chance::parse).unwrap_or(Chance::Percent(0.0));
        Some(Self {
            leaf: lookup_block(registry, &Block::deserialize(raw.get("leaf_block")?).ok()?)?,
            height: Range::parse(raw.get("height"))?,
            radius: Range::parse(raw.get("radius"))?,
            wide_hole: chance("wide_bottom_layer_hole_chance"),
            corner_hole: chance("corner_hole_chance"),
            hanging: chance("hanging_leaves_chance"),
            hanging_extension: chance("hanging_leaves_extension_chance"),
        })
    }
}

pub(super) struct Cherry {
    base: i32,
    intervals: Vec<i32>,
    weights: [i32; 3],
    length: Range,
    start: Range,
    end: Range,
    canopy: Option<CherryCanopy>,
}

impl Cherry {
    pub(super) fn parse(trunk: &Value, tree: &Value, registry: &Registry) -> Option<Self> {
        let height = trunk.get("trunk_height")?;
        let list = height.get("intervals").and_then(Value::as_array);
        let branches = trunk.get("branches")?;
        let weights = branches.get("tree_type_weights")?;
        let weight = |key| weights.get(key).and_then(Value::as_i64).unwrap_or(0) as i32;
        let nested = branches.get("branch_canopy").and_then(|c| c.get("cherry_canopy"));
        let canopy = tree.get("cherry_canopy").or(nested);
        Some(Self {
            base: height.get("base")?.as_i64()? as i32,
            intervals: list
                .into_iter()
                .flatten()
                .filter_map(Value::as_i64)
                .map(|v| v as i32)
                .collect(),
            weights: [
                weight("one_branch"),
                weight("two_branches"),
                weight("two_branches_and_trunk"),
            ],
            length: Range::parse(branches.get("branch_horizontal_length"))?,
            start: Range::parse(branches.get("branch_start_offset_from_top"))?,
            end: Range::parse(branches.get("branch_end_offset_from_top"))?,
            canopy: canopy.and_then(|canopy| CherryCanopy::parse(canopy, registry)),
        })
    }

    pub(super) fn height(&self, random: &mut Mt) -> i32 {
        self.intervals
            .iter()
            .fold(self.base, |height, &interval| height + random.int_n(interval + 1))
    }

    /// One branch, two, or two and the trunk carrying on above them.
    fn kind(&self, r: &mut Mt) -> Option<usize> {
        let total: i32 = self.weights.iter().sum();
        if total <= 0 {
            return None;
        }
        let mut value = r.int_n(total);
        self.weights.iter().position(|&weight| {
            value -= weight;
            value < 0
        })
    }
}

impl Tree {
    fn cherry_log(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, log: u16) {
        if self.acacia_free(w, x, y, z) {
            w.set(x, y, z, log);
        }
    }

    pub(super) fn cherry_trunk(
        &self,
        c: &Cherry,
        w: &mut FeatureWorld<'_>,
        at: [i32; 3],
        h: i32,
        r: &mut Mt,
    ) -> Placed {
        let [x, y, z] = at;
        if !self.has_room(w, x, y, z, h) || y >= MAX_Y - h - 1 {
            return None;
        }
        self.place_base(w, x, y - 1, z);
        let kind = c.kind(r);
        let two = matches!(kind, Some(1 | 2));
        let tall = kind == Some(2);

        let first_raw = h - 1 + draw_inclusive(c.start, r);
        let first = first_raw.max(0);
        // The second branch's range leaves its top out, and it's pushed above a first it meets.
        let mut second = (h - 1 + c.start.draw(r)).max(0);
        if first_raw <= second {
            second += 1;
        }

        let direction = r.int_n(4) as usize;
        let side_log = if direction & !2 == 0 { self.log_z } else { self.log_x };
        let trunk = match (tall, two) {
            (true, _) => h,
            (_, true) => first.max(second) + 1,
            _ => first + 1,
        };
        for i in 0..trunk {
            self.cherry_log(w, x, y + i, z, self.log);
        }

        let mut tops = Vec::new();
        if tall {
            tops.push([x, y + trunk, z]);
        }
        let (dx, dz) = SIDES[direction];
        tops.push(self.cherry_branch(c, w, at, h, (dx, dz), first, first < trunk - 1, side_log, r));
        if two {
            tops.push(self.cherry_branch(
                c,
                w,
                at,
                h,
                (-dx, -dz),
                second,
                second < trunk - 1,
                side_log,
                r,
            ));
        }
        if let Some(canopy) = &c.canopy {
            for top in tops {
                self.cherry_leaves(canopy, w, top, r);
            }
        }
        Some(at)
    }

    /// Grows out from the trunk, then steps toward the end point, going up or down with a chance
    /// that grows with the height still to climb.
    #[allow(clippy::too_many_arguments)]
    fn cherry_branch(
        &self,
        c: &Cherry,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        h: i32,
        (dx, dz): (i32, i32),
        start: i32,
        mut extends: bool,
        side_log: u16,
        r: &mut Mt,
    ) -> [i32; 3] {
        let end = h - 1 + draw_inclusive(c.end, r);
        if end < start {
            extends = true;
        }
        let length = draw_inclusive(c.length, r) + i32::from(extends);
        let target = [x + length * dx, y + end, z + length * dz];
        let [tx, ty, tz] = target;
        let (mut mx, mut my, mut mz) = (x + dx, y + start, z + dz);
        if extends {
            self.cherry_log(w, mx, my, mz, side_log);
            mx += dx;
            mz += dz;
        }
        self.cherry_log(w, mx, my, mz, side_log);
        let step = if ty > my { 1 } else { -1 };
        while [mx, my, mz] != target {
            let distance = (tx - mx).abs() + (ty - my).abs() + (tz - mz).abs();
            if (ty - my).abs() as f32 / distance as f32 <= r.float() {
                mx += dx;
                mz += dz;
                self.cherry_log(w, mx, my, mz, side_log);
            } else {
                my += step;
                self.cherry_log(w, mx, my, mz, self.log);
            }
        }
        [tx, ty + 1, tz]
    }

    fn cherry_leaves(&self, c: &CherryCanopy, w: &mut FeatureWorld<'_>, p: [i32; 3], r: &mut Mt) {
        let radius = draw_inclusive(c.radius, r);
        let height = draw_inclusive(c.height, r);
        let inner = radius - 1;
        self.cherry_row(c, w, p, height - 3, inner - 2, r);
        self.cherry_row(c, w, p, height - 4, inner - 1, r);
        for layer in (0..=height - 5).rev() {
            self.cherry_row(c, w, p, layer, inner, r);
        }
        self.cherry_hanging(c, w, p, -1, inner, r);
        self.cherry_hanging(c, w, p, -2, inner - 1, r);
    }

    fn cherry_put(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, leaf: u16) -> bool {
        let fits = w.block(x, y, z).is_some() && Self::fits(&self.above, w, x, y, z);
        if fits {
            w.set(x, y, z, leaf);
        }
        fits
    }

    /// One square layer of leaves with its edge and corners thinned.
    fn cherry_row(
        &self,
        c: &CherryCanopy,
        w: &mut FeatureWorld<'_>,
        p: [i32; 3],
        layer: i32,
        range: i32,
        r: &mut Mt,
    ) {
        for dx in -range..=range {
            for dz in -range..=range {
                let (ax, az) = (dx.abs(), dz.abs());
                if layer == -1 && (ax == range || az == range) && c.wide_hole.roll(r) {
                    continue;
                }
                let corner = ax == range && az == range;
                if range < 3 {
                    if corner && c.corner_hole.roll(r) {
                        continue;
                    }
                } else if corner || (ax + az > 2 * range - 2 && c.corner_hole.roll(r)) {
                    continue;
                }
                self.cherry_put(w, p[0] + dx, p[1] + layer, p[2] + dz, c.leaf);
            }
        }
    }

    /// A row plus leaves hanging one or two blocks below its edge.
    fn cherry_hanging(
        &self,
        c: &CherryCanopy,
        w: &mut FeatureWorld<'_>,
        p: [i32; 3],
        layer: i32,
        range: i32,
        r: &mut Mt,
    ) {
        self.cherry_row(c, w, p, layer, range, r);
        let y = p[1] + layer;
        for direction in 0..4 {
            let (sx, sz) = SIDES[SQUARE[direction]];
            let (ox, oz) = (p[0] + range * sx, p[2] + range * sz);
            let (dx, dz) = SIDES[direction];
            for k in -range..range {
                let (x, z) = (ox + dx * k, oz + dz * k);
                if w.block(x, y, z) != Some(c.leaf) || !c.hanging.roll(r) {
                    continue;
                }
                if self.cherry_put(w, x, y - 1, z, c.leaf) && c.hanging_extension.roll(r) {
                    self.cherry_put(w, x, y - 2, z, c.leaf);
                }
            }
        }
    }
}
