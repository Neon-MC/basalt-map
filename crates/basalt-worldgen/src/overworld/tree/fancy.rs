//! The classic big oak: foliage clusters around the upper part, and sloping branches feeding them.

use serde_json::Value;

use super::{Canopy, Placed, Tree};
use crate::overworld::feature::FeatureWorld;
use crate::overworld::ore::{PI, TABLE_QUARTER, TABLE_RADIAN, table_sin};
use crate::rand::Mt;

pub(super) struct Fancy {
    base: i32,
    variance: i32,
    width: i32,
    scale: f32,
    slope: f32,
    density: f32,
    min_altitude: f32,
    foliage_altitude: f32,
    width_scale: f32,
}

/// A foliage cluster and the height of the branch that feeds it.
#[derive(Clone, Copy)]
struct Node {
    x: i32,
    y: i32,
    z: i32,
    branch_y: i32,
}

impl Fancy {
    pub(super) fn parse(raw: &Value) -> Self {
        let mut fancy = Self {
            base: 5,
            variance: 12,
            width: 1,
            scale: 0.618,
            slope: 0.381,
            density: 1.0,
            min_altitude: 0.2,
            foliage_altitude: 0.3,
            width_scale: 1.0,
        };
        let int = |value: Option<&Value>| value.and_then(Value::as_i64).unwrap_or(0) as i32;
        let float = |value: Option<&Value>| value.and_then(Value::as_f64).map(|value| value as f32);

        let height = raw.get("trunk_height");
        let part = |key| height.and_then(|height| height.get(key));
        let (base, variance) = (int(part("base")), int(part("variance")));
        if base != 0 || variance != 0 {
            fancy.base = base;
            fancy.variance = variance;
            fancy.scale = float(part("scale")).unwrap_or(0.0);
        }

        let branches = raw.get("branches");
        let part = |key| branches.and_then(|branches| branches.get(key));
        let (slope, density) =
            (float(part("slope")).unwrap_or(0.0), float(part("density")).unwrap_or(0.0));
        if slope != 0.0 || density != 0.0 {
            fancy.slope = slope;
            fancy.density = density;
            fancy.min_altitude = float(part("min_altitude_factor")).unwrap_or(0.0);
        }

        fancy.width =
            raw.get("trunk_width").and_then(Value::as_i64).map_or(1, |width| width as i32);
        fancy.width_scale = float(raw.get("width_scale")).unwrap_or(1.0);
        fancy.foliage_altitude = float(raw.get("foliage_altitude_factor")).unwrap_or(0.3);
        fancy
    }

    pub(super) fn height(&self, random: &mut Mt) -> i32 {
        self.base + random.int_n(self.variance)
    }
}

/// The steps along a line: the longest axis in unit steps, the others rounded.
fn line(delta: [f32; 3]) -> Option<(i32, [f32; 3])> {
    let steps = delta[0].abs().max(delta[1].abs()).max(delta[2].abs());
    let count = steps as i32;
    (count != 0).then(|| (count, delta.map(|part| part / steps)))
}

impl Tree {
    fn line_is_clear(&self, w: &mut FeatureWorld<'_>, from: [i32; 3], to: [i32; 3]) -> bool {
        if self.below.is_empty() {
            return true;
        }
        let delta = [0, 1, 2].map(|axis| (to[axis] - from[axis]) as f32);
        let Some((count, [rx, ry, rz])) = line(delta) else { return true };
        (0..=count).all(|i| {
            let step = i as f32;
            let at = |rate: f32| (step * rate + 0.5) as i32;
            Self::fits(&self.below, w, from[0] + at(rx), from[1] + at(ry), from[2] + at(rz))
        })
    }

    pub(super) fn fancy_trunk(
        &self,
        f: &Fancy,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        drawn: i32,
        r: &mut Mt,
    ) -> Placed {
        if !Self::fits(&self.may_grow_on, w, x, y - 1, z) {
            return None;
        }
        let mut height = drawn;
        if !self.below.is_empty() {
            for i in 0..=(drawn - 1).max(0) {
                if !Self::fits(&self.below, w, x, y + i, z) {
                    if i <= f.base {
                        return None;
                    }
                    height = i;
                    break;
                }
            }
        }

        let full = height as f32;
        let scaled = (f.scale * full) as i32;
        let trunk = if height > scaled { scaled } else { height - 1 };
        let density = f.density * full / (f.variance + 1) as f32;
        let clusters = ((density * density + 1.382) as i32).max(1);
        let top = y + trunk;
        let leaf_span = (f.variance + 1) / 3;
        let start = height - leaf_span;
        let half = 0.5 * full;

        let mut nodes = vec![Node { x, y: y + start, z, branch_y: top }];
        for layer in (0..=start).rev() {
            if f.foliage_altitude * full > layer as f32 {
                continue;
            }
            let side = half - layer as f32;
            let distance = if side == 0.0 {
                half
            } else if half <= side.abs() {
                0.0
            } else {
                f64::from(half * half - side * side).sqrt() as f32
            };
            let radius = distance * 0.5;
            for _ in 0..clusters {
                let a = r.float();
                let b = r.float();
                let angle = (b + b) * PI * TABLE_RADIAN;
                let reach = (a + 0.328) * (f.width_scale * radius);
                let fx = x + (table_sin(angle) * reach + 0.5) as i32;
                let fy = y + layer - 1;
                let fz = z + (reach * table_sin(angle + TABLE_QUARTER) + 0.5) as i32;
                if !self.line_is_clear(w, [fx, fy, fz], [fx, fy + leaf_span, fz]) {
                    continue;
                }
                let (dx, dz) = (x - fx, z - fz);
                let distance = f64::from(dx * dx + dz * dz).sqrt() as i32;
                let branch = fy as f32 - distance as f32 * f.slope;
                let branch_y = if branch > top as f32 { top } else { branch as i32 };
                if !self.line_is_clear(w, [x, branch_y, z], [fx, fy, fz]) {
                    continue;
                }
                nodes.push(Node { x: fx, y: fy, z: fz, branch_y });
            }
        }

        if matches!(self.canopy, Canopy::Fancy { .. }) {
            for node in &nodes {
                self.fancy_canopy(w, node.x, node.y, node.z);
            }
        }
        for i in 0..f.width {
            for j in 0..f.width {
                for ly in y..=top {
                    w.set(x + i, ly, z + j, self.log);
                }
            }
        }
        for node in &nodes {
            let bx = if node.x > x { x + f.width - 1 } else { x };
            let bz = if node.z > z { z + f.width - 1 } else { z };
            if ((node.branch_y - y) as f32) < f.min_altitude * full {
                continue;
            }
            let delta =
                [(node.x - bx) as f32, (node.y - node.branch_y) as f32, (node.z - bz) as f32];
            let Some((count, [rx, ry, rz])) = line(delta) else { continue };
            for i in 0..=count {
                let step = i as f32;
                let (ox, oz) = ((step * rx + 0.5) as i32, (step * rz + 0.5) as i32);
                let log = match (ox.abs(), oz.abs()) {
                    (0, 0) => self.log,
                    (ax, az) if ax >= az => self.log_x,
                    _ => self.log_z,
                };
                w.set(bx + ox, node.branch_y + (step * ry + 0.5) as i32, bz + oz, log);
            }
        }
        Some([x, y, z])
    }

    /// Layers of round disks, one smaller at the bottom and the top.
    fn fancy_canopy(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) {
        let Canopy::Fancy { height, radius } = self.canopy else { return };
        if height == 0 {
            return;
        }
        self.fancy_disk(w, x, y, z, radius - 1);
        for i in 1..height {
            let size = if i == height - 1 { radius - 1 } else { radius };
            self.fancy_disk(w, x, y + i, z, size);
        }
    }

    fn fancy_disk(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, radius: i32) {
        let limit = f64::from(radius * radius);
        for dx in -radius..=radius {
            let fx = dx.abs() as f32 + 0.5;
            let ex = f64::from(fx * fx);
            for dz in -radius..=radius {
                let fz = dz.abs() as f32 + 0.5;
                if limit >= f64::from(fz * fz) + ex && Self::fits(&self.above, w, x + dx, y, z + dz)
                {
                    w.set(x + dx, y, z + dz, self.leaf);
                }
            }
        }
    }
}
