//! Amethyst geodes: distance fields around a few random points, shelled into layers.

use std::collections::BTreeMap;

use serde_json::Value;

use super::feature::{Feature, FeatureWorld};
use super::features::FACE_STEPS;
use crate::blocks::Registry;
use crate::noise::Normal;
use crate::rand::Mt;

type Placed = Option<[i32; 3]>;

const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
/// The order a bud tries the faces.
const BUD_FACES: [usize; 6] = [1, 0, 2, 3, 4, 5];
const NOT_REPLACEABLE: &str = "minecraft:not_feature_replaceable";

/// The bit-trick inverse square root, which the distance sums rely on.
fn fast_inverse_sqrt(x: f32) -> f32 {
    let y = f32::from_bits(0x5F37_59DFu32.wrapping_sub(x.to_bits() >> 1));
    (x * -0.5 * y * y + 1.5) * y
}

fn inverse_sqrt(value: f32) -> f32 {
    1.0 / f64::from(value).sqrt() as f32
}

/// `lo + nextInt(hi - lo)`, so `hi` is never drawn.
fn draw(r: &mut Mt, lo: i32, hi: i32) -> i32 {
    if hi > lo { lo + r.int_n(hi - lo) } else { lo }
}

pub struct Geode {
    filler: u16,
    inner: u16,
    alternate: u16,
    middle: u16,
    outer: u16,
    placements: Vec<[u16; 6]>,
    outer_range: (i32, i32),
    points_range: (i32, i32),
    offset_range: (i32, i32),
    radius: i32,
    crack_offset: i32,
    noise_multiplier: f32,
    potential_chance: f32,
    alternate_chance: f32,
    require_alternate: bool,
}

impl Geode {
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let block = |key| registry.default_state(raw.get(key)?.as_str()?);
        let int = |key| raw.get(key).and_then(Value::as_f64).unwrap_or(0.0) as i32;
        let float = |key| raw.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let mut placements = Vec::new();
        for entry in raw.get("inner_placements")?.as_array()? {
            let Some(name) = entry.get("name").and_then(Value::as_str) else { continue };
            let Some(default) = registry.default_state(name) else { continue };
            placements.push(FACES.map(|face| {
                let states =
                    BTreeMap::from([("minecraft:block_face".to_string(), Value::from(face))]);
                registry.lookup(name, &states).unwrap_or(default)
            }));
        }
        Some(Self {
            filler: block("filler")?,
            inner: block("inner_layer")?,
            alternate: block("alternate_inner_layer")?,
            middle: block("middle_layer")?,
            outer: block("outer_layer")?,
            placements,
            outer_range: (int("min_outer_wall_distance"), int("max_outer_wall_distance")),
            points_range: (int("min_distribution_points"), int("max_distribution_points")),
            offset_range: (int("min_point_offset"), int("max_point_offset")),
            radius: int("max_radius"),
            crack_offset: int("crack_point_offset"),
            noise_multiplier: float("noise_multiplier"),
            potential_chance: float("use_potential_placements_chance"),
            alternate_chance: float("use_alternate_layer0_chance"),
            require_alternate: raw
                .get("placements_require_layer0_alternate")
                .and_then(Value::as_bool)
                .unwrap_or(false),
        })
    }

    fn invalid(w: &FeatureWorld<'_>, block: u16) -> bool {
        let name = w.registry().state(block).map_or("", |state| state.name.as_str());
        matches!(
            name,
            "minecraft:bedrock"
                | "minecraft:packed_ice"
                | "minecraft:blue_ice"
                | "minecraft:air"
                | "minecraft:water"
                | "minecraft:flowing_water"
                | "minecraft:lava"
                | "minecraft:flowing_lava"
                | "minecraft:ice"
                | "minecraft:frosted_ice"
        )
    }
}

struct Point {
    x: i32,
    y: i32,
    z: i32,
    weight: i32,
}

/// The value of a field of points at a block.
fn field(points: &[Point], x: i32, y: i32, z: i32, offset: f32, weighted: bool) -> f32 {
    points.iter().fold(0.0, |sum, p| {
        let (dx, dy, dz) = (i64::from(x - p.x), i64::from(y - p.y), i64::from(z - p.z));
        let distance = (dx * dx + dy * dy + dz * dz) as f32;
        let value = if weighted { p.weight as f32 + distance } else { distance + offset };
        sum + fast_inverse_sqrt(value)
    })
}

struct Run<'g, 'w, 'a> {
    geode: &'g Geode,
    w: &'w mut FeatureWorld<'a>,
    r: &'w mut Mt,
    noise: Normal,
    points: Vec<Point>,
    cracks: Vec<Point>,
    crack: bool,
    fill: f32,
    inner: f32,
    middle: f32,
    outer: f32,
    crack_threshold: f32,
    ops: Vec<([i32; 3], u16)>,
    spots: Vec<[i32; 3]>,
    /// Set by a crack block, and never cleared.
    cracked: bool,
    origin_z: i32,
    found: bool,
}

impl Run<'_, '_, '_> {
    /// x up from the origin, then down from one below it, ending once a crack was placed and a
    /// column holds nothing.
    fn sweep(&mut self, ox: i32, oy: i32) {
        let radius = self.geode.radius;
        if radius >= 0 {
            for x in ox..=ox + radius {
                if self.column(x, oy) {
                    break;
                }
            }
        }
        for x in (ox - radius..ox).rev() {
            if self.column(x, oy) {
                break;
            }
        }
    }

    fn column(&mut self, x: i32, oy: i32) -> bool {
        let radius = self.geode.radius;
        let mut hit = false;
        let (mut crack_up, mut crack_down) = (false, false);
        let mut y = oy;
        loop {
            if self.row(x, y, &mut hit, &mut crack_up) || y >= oy + radius {
                break;
            }
            y += 1;
        }
        for y in (oy - radius..oy).rev() {
            if self.row(x, y, &mut hit, &mut crack_down) {
                break;
            }
        }
        self.found |= crack_up || crack_down;
        !hit && self.found
    }

    /// One row over z. Returns whether the walk should stop here.
    fn row(&mut self, x: i32, y: i32, hit: &mut bool, crack_seen: &mut bool) -> bool {
        let geode = self.geode;
        let radius = geode.radius;
        let mut seen = false;
        let (fx, fy) = (x as f32, y as f32);
        for z in self.origin_z - radius..=self.origin_z + radius {
            let noise = self.noise.sample(fx, fy, z as f32) * geode.noise_multiplier;
            let sum = field(&self.points, x, y, z, 0.0, true);
            let value = self.points.len() as f32 * noise + sum;
            let last = z == self.origin_z + radius;
            if value >= self.outer {
                self.cell(x, y, z, value, noise);
                if self.cracked {
                    *crack_seen = true;
                    seen = true;
                }
            }
            if last {
                if !seen {
                    if *crack_seen {
                        *hit = true;
                        return true;
                    }
                    return false;
                }
                *hit = true;
                return false;
            }
        }
        false
    }

    fn cell(&mut self, x: i32, y: i32, z: i32, value: f32, noise: f32) {
        let geode = self.geode;
        if self.crack {
            let offset = geode.crack_offset as f32;
            let crack =
                self.cracks.len() as f32 * noise + field(&self.cracks, x, y, z, offset, false);
            if crack >= self.crack_threshold && self.fill > value {
                let registry = self.w.registry();
                let fixed =
                    self.w.block(x, y, z).is_some_and(|b| registry.has_tag(b, NOT_REPLACEABLE));
                if !fixed {
                    self.w.set(x, y, z, self.w.blocks.air);
                    self.cracked = true;
                }
                return;
            }
        }
        let at = [x, y, z];
        if value >= self.fill {
            self.ops.push((at, geode.filler));
        } else if value >= self.inner {
            if geode.alternate_chance > self.r.float() {
                self.ops.push((at, geode.alternate));
            } else {
                self.ops.push((at, geode.inner));
                if geode.require_alternate {
                    return;
                }
            }
            if geode.potential_chance > self.r.float() {
                self.spots.push(at);
            }
        } else if value >= self.middle {
            self.ops.push((at, geode.middle));
        } else {
            self.ops.push((at, geode.outer));
        }
    }
}

impl Feature for Geode {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        if w.inside_structure(x, y, z) {
            return None;
        }
        let registry = w.registry();
        let count = draw(r, self.points_range.0, self.points_range.1);
        let noise = Normal::from_mt(r, -4, &[1.0]);
        let d = count as f32 / self.outer_range.1 as f32;
        let crack_base = r.float() * 0.5 + 2.0;
        let crack_d = if count < 4 { 0.0 } else { d };
        let crack_threshold = inverse_sqrt(crack_d + crack_base);
        let crack = r.float() < 0.95;

        let mut points = Vec::new();
        for _ in 0..count {
            let px = x + draw(r, self.outer_range.0, self.outer_range.1);
            let py = y + draw(r, self.outer_range.0, self.outer_range.1);
            let pz = z + draw(r, self.outer_range.0, self.outer_range.1);
            if w.block(px, py, pz).is_some_and(|block| Self::invalid(w, block)) {
                return None;
            }
            let weight = draw(r, self.offset_range.0, self.offset_range.1);
            points.push(Point { x: px, y: py, z: pz, weight });
        }
        let mut cracks = Vec::new();
        if crack {
            let m = 2 * count + 1;
            let (ox, oz) = match r.int_n(4) {
                0 => (m, 0),
                1 => (0, m),
                2 => (m, m),
                _ => (0, 0),
            };
            for dy in [7, 5, 1] {
                cracks.push(Point { x: x + ox, y: y + dy, z: z + oz, weight: 0 });
            }
        }

        let mut run = Run {
            geode: self,
            w,
            r,
            noise,
            points,
            cracks,
            crack,
            fill: f32::from_bits(1_061_443_537),
            inner: inverse_sqrt(d + 2.2),
            middle: inverse_sqrt(d + 3.2),
            outer: inverse_sqrt(d + 4.2),
            crack_threshold,
            ops: Vec::new(),
            spots: Vec::new(),
            cracked: false,
            origin_z: z,
            found: false,
        };
        run.sweep(x, y);
        let (ops, spots) = (std::mem::take(&mut run.ops), std::mem::take(&mut run.spots));
        let (w, r) = (run.w, run.r);

        let fixed =
            |block: Option<u16>| block.is_some_and(|b| registry.has_tag(b, NOT_REPLACEABLE));
        for ([px, py, pz], block) in ops {
            if !fixed(w.block(px, py, pz)) {
                w.set(px, py, pz, block);
            }
        }
        if self.placements.is_empty() {
            return Some([x, y, z]);
        }
        for [sx, sy, sz] in spots {
            let placement = self.placements[r.int_n(self.placements.len() as i32) as usize];
            for face in BUD_FACES {
                let step = FACE_STEPS[face];
                let (bx, by, bz) = (sx + step[0], sy + step[1], sz + step[2]);
                let Some(neighbour) = w.block(bx, by, bz) else { continue };
                if neighbour != w.blocks.air && !w.water_material(neighbour) {
                    continue;
                }
                if !w.block(sx, sy, sz).is_some_and(|hold| w.sturdy(hold)) {
                    continue;
                }
                if !fixed(Some(neighbour)) {
                    w.set(bx, by, bz, placement[face]);
                }
                break;
            }
        }
        Some([x, y, z])
    }
}
