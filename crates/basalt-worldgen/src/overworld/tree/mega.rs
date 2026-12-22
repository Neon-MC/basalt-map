//! Two-wide giants: jungle trees with side branches, and spruces ringed with podzol.

use serde::Deserialize;
use serde_json::Value;

use super::{Matcher, Placed, Range, Tree};
use crate::biome::Block;
use crate::blocks::Registry;
use crate::overworld::feature::FeatureWorld;
use crate::overworld::ore::{PI, TABLE_QUARTER, TABLE_RADIAN, lookup_block, table_sin};
use crate::overworld::{MAX_Y, MIN_Y};
use crate::rand::Mt;

/// Puts a branch at the middle of the 2x2 trunk, rounded to the nearest block.
const BRANCH_OFFSET: f32 = 1.5;
/// Extra podzol rings are drawn on the edge of this grid around the trunk.
const CLUSTER_GRID: i32 = 8;
const CLUSTER_CENTER: i32 = 3;

struct MegaCanopy {
    pine: bool,
    height: Range,
    base_radius: i32,
    core_width: Option<i32>,
    simplify: bool,
    step: f32,
    leaf: u16,
}

impl MegaCanopy {
    fn parse(raw: &Value, pine: bool, registry: &Registry) -> Option<Self> {
        Some(Self {
            pine,
            height: Range::parse(raw.get("canopy_height"))?,
            base_radius: raw.get("base_radius")?.as_i64()? as i32,
            core_width: raw.get("core_width").and_then(Value::as_i64).map(|width| width as i32),
            simplify: raw.get("simplify_canopy").and_then(Value::as_bool).unwrap_or(false),
            step: raw.get("radius_step_modifier").and_then(Value::as_f64).unwrap_or(0.0) as f32,
            leaf: lookup_block(registry, &Block::deserialize(raw.get("leaf_block")?).ok()?)?,
        })
    }
}

struct Branches {
    length: i32,
    slope: f32,
    interval: Range,
    lowest: f32,
    highest: f32,
    canopy: Option<MegaCanopy>,
}

struct Clusters {
    count: i32,
    radius: i32,
    replace: Matcher,
}

pub(super) struct Mega {
    width: i32,
    base: i32,
    intervals: Vec<i32>,
    branches: Option<Branches>,
    canopy: Option<MegaCanopy>,
    clusters: Option<Clusters>,
}

impl Mega {
    pub(super) fn parse(trunk: &Value, tree: &Value, registry: &Registry) -> Option<Self> {
        let height = trunk.get("trunk_height");
        let list = height.and_then(|height| height.get("intervals")).and_then(Value::as_array);
        let intervals: Vec<i32> =
            list.into_iter().flatten().filter_map(Value::as_i64).map(|v| v as i32).collect();
        let base = height.and_then(|height| height.get("base")).and_then(Value::as_i64);
        let base = base.unwrap_or(0) as i32;
        let uses_defaults = base == 0 && intervals.is_empty();

        let branches = match trunk.get("branches") {
            Some(raw) => {
                let altitude = raw.get("branch_altitude_factor")?;
                let float = |value: Option<&Value>| value.and_then(Value::as_f64).map(|v| v as f32);
                let canopy = raw.get("branch_canopy").and_then(|c| c.get("mega_canopy"));
                Some(Branches {
                    length: raw.get("branch_length")?.as_i64()? as i32,
                    slope: float(raw.get("branch_slope")).unwrap_or(0.5),
                    interval: Range::parse(raw.get("branch_interval")).unwrap_or_default(),
                    lowest: float(altitude.get("min"))?,
                    highest: float(altitude.get("max"))?,
                    canopy: match canopy {
                        Some(canopy) => Some(MegaCanopy::parse(canopy, false, registry)?),
                        None => None,
                    },
                })
            }
            None => None,
        };
        let canopy = match (tree.get("mega_canopy"), tree.get("mega_pine_canopy")) {
            (Some(canopy), _) => Some(MegaCanopy::parse(canopy, false, registry)?),
            (_, Some(canopy)) => Some(MegaCanopy::parse(canopy, true, registry)?),
            _ => None,
        };
        let clusters = tree.get("base_cluster").and_then(|raw| {
            Some(Clusters {
                count: raw.get("num_clusters")?.as_i64()? as i32,
                radius: raw.get("cluster_radius")?.as_i64()? as i32,
                replace: Matcher::parse(raw.get("may_replace")?.as_array()?),
            })
        });
        Some(Self {
            width: trunk.get("trunk_width").and_then(Value::as_i64).unwrap_or(2) as i32,
            base: if uses_defaults { 5 } else { base },
            intervals,
            branches,
            canopy,
            clusters,
        })
    }

    pub(super) fn height(&self, random: &mut Mt) -> i32 {
        self.intervals.iter().fold(self.base, |height, &interval| height + random.int_n(interval))
    }
}

/// Whether a spot is outside a circle around any of the four core corners.
fn outside(dx: i32, dz: i32, limit: i32) -> bool {
    [(0, 0), (1, 1), (0, 1), (1, 0)]
        .iter()
        .all(|&(ox, oz)| (dz - oz) * (dz - oz) + (dx - ox) * (dx - ox) > limit)
}

impl Tree {
    fn mega_layer(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        radius: i32,
        core: i32,
        simplify: bool,
        leaf: u16,
    ) {
        let limit = radius * radius;
        for dx in -radius..radius + core {
            for dz in -radius..radius + core {
                let skip =
                    if simplify { dx * dx + dz * dz > limit } else { outside(dx, dz, limit) };
                if !skip && Self::fits(&self.above, w, x + dx, y, z + dz) {
                    w.set(x + dx, y, z + dz, leaf);
                }
            }
        }
    }

    fn mega_canopy(
        &self,
        c: &MegaCanopy,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        width: i32,
        r: &mut Mt,
    ) {
        let height = c.height.draw(r);
        let core = c.core_width.unwrap_or(width);
        if c.pine {
            let full = height as f32;
            let mut previous = 0;
            for d in (0..=height).rev() {
                let ly = y - d;
                let radius = c.base_radius + f64::from(d as f32 / full * c.step).floor() as i32;
                let bonus = i32::from(d > 0 && radius == previous && ly & 1 == 0);
                previous = radius;
                self.mega_layer(w, [x, ly, z], radius + bonus, core, false, c.leaf);
            }
            return;
        }
        let half = c.core_width.unwrap_or(0) / 2;
        for k in (0..height).rev() {
            self.mega_layer(w, [x, y - k, z], k + c.base_radius + half, core, c.simplify, c.leaf);
        }
    }

    fn has_mega_room(
        &self,
        m: &Mega,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        h: i32,
    ) -> bool {
        if y <= MIN_Y || y + h >= MAX_Y || !Self::fits(&self.may_grow_on, w, x, y - 1, z) {
            return false;
        }
        for k in 0..h + 2 {
            let radius = if k == 0 { (m.width - 1).abs().max(1) } else { m.width };
            let ly = y + k;
            if !(MIN_Y..MAX_Y).contains(&ly) {
                return false;
            }
            for dx in -radius..=radius {
                for dz in -radius..=radius {
                    if !Self::fits(&self.below, w, x + dx, ly, z + dz) {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn mega_branches(
        &self,
        b: &Branches,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        h: i32,
        r: &mut Mt,
    ) {
        if b.length <= 0 {
            return;
        }
        let full = h as f32;
        let mut branch_y = (b.highest * full) as i32 + y - b.interval.draw(r);
        while branch_y > y + (b.lowest * full) as i32 {
            let f = r.float();
            let base = ((branch_y - 1) as f32 - (b.length - 1) as f32 * b.slope) as i32 as f32;
            let angle = (f * PI + f * PI) * TABLE_RADIAN;
            let (cos, sin) = (table_sin(angle + TABLE_QUARTER), table_sin(angle));
            let (mut bx, mut bz) = (x + 1, z + 1);
            for i in 0..b.length {
                let step = i as f32;
                bx = x + (cos * step + BRANCH_OFFSET) as i32;
                bz = z + (sin * step + BRANCH_OFFSET) as i32;
                w.set(bx, (step * b.slope + base) as i32, bz, self.log);
            }
            if let Some(canopy) = &b.canopy {
                self.mega_canopy(canopy, w, [bx, branch_y, bz], 1, r);
            }
            branch_y -= b.interval.draw(r);
        }
    }

    pub(super) fn mega_trunk(
        &self,
        m: &Mega,
        w: &mut FeatureWorld<'_>,
        at: [i32; 3],
        h: i32,
        r: &mut Mt,
    ) -> Placed {
        let [x, y, z] = at;
        if !self.has_mega_room(m, w, at, h) {
            return None;
        }
        if let Some(canopy) = &m.canopy {
            self.mega_canopy(canopy, w, [x, y + h, z], m.width, r);
        }
        if let Some(branches) = &m.branches {
            self.mega_branches(branches, w, at, h, r);
        }
        for dx in 0..m.width {
            for dz in 0..m.width {
                if Self::fits(&self.above, w, x + dx, y, z + dz) {
                    w.set(x + dx, y, z + dz, self.log);
                }
            }
        }
        // The middle goes up one x column at a time, and the decorations roll in that order.
        for dx in 0..m.width {
            for k in 1..h - 1 {
                for dz in 0..m.width {
                    let (px, py, pz) = (x + dx, y + k, z + dz);
                    if !Self::fits(&self.above, w, px, py, pz) {
                        continue;
                    }
                    w.set(px, py, pz, self.log);
                    if let Some(decoration) = &self.decoration {
                        let last = m.width - 1;
                        let sides =
                            [dx == 0, dx != 0 && dx == last, dz == 0, dz != 0 && dz == last];
                        decoration.apply(w, px, py, pz, r, sides);
                    }
                }
            }
        }
        if Self::fits(&self.above, w, x, y + h - 1, z) {
            w.set(x, y + h - 1, z, self.log);
        }
        for dx in 0..m.width {
            for dz in 0..m.width {
                self.place_base(w, x + dx, y - 1, z + dz);
            }
        }
        if let Some(clusters) = m.clusters.as_ref().filter(|c| c.count > 0) {
            self.base_clusters(clusters, w, [x, y - 1, z], m.width, r);
        }
        Some(at)
    }

    /// Podzol rings around the trunk's corners, then at random spots on a grid's edge.
    fn base_clusters(
        &self,
        c: &Clusters,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        width: i32,
        r: &mut Mt,
    ) {
        let Some(&podzol) = self.base_blocks.first() else { return };
        for (cx, cz) in
            [(x - 1, z - 1), (x + width, z - 1), (x - 1, z + width), (x + width, z + width)]
        {
            self.cluster_ring(c, w, cx, y, cz, podzol);
        }
        for _ in 0..c.count {
            let value = r.int_n(CLUSTER_GRID * CLUSTER_GRID);
            let column = value % CLUSTER_GRID;
            let last = CLUSTER_GRID - 1;
            if value >> 3 == last || value < CLUSTER_GRID || column == 0 || column == last {
                let (cx, cz) =
                    (x + column - CLUSTER_CENTER, z + value / CLUSTER_GRID - CLUSTER_CENTER);
                self.cluster_ring(c, w, cx, y, cz, podzol);
            }
        }
    }

    fn cluster_ring(
        &self,
        c: &Clusters,
        w: &mut FeatureWorld<'_>,
        cx: i32,
        y: i32,
        cz: i32,
        podzol: u16,
    ) {
        let registry = w.registry();
        let name = registry.state(podzol).map(|state| &state.name);
        for dx in -c.radius..=c.radius {
            for dz in -c.radius..=c.radius {
                if dx.abs() == c.radius && dz.abs() == c.radius {
                    continue;
                }
                for dy in (-3..=2).rev() {
                    let Some(block) = w.block(cx + dx, y + dy, cz + dz) else { break };
                    if registry.state(block).map(|state| &state.name) == name {
                        break;
                    }
                    if c.replace.is_empty() || c.replace.matches(registry, block) {
                        w.set(cx + dx, y + dy, cz + dz, podzol);
                        break;
                    }
                }
            }
        }
    }
}
