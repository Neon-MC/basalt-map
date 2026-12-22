//! Nether fossils (NetherFossilFeature, sub_49BD240) and the dried ghast that may sit by one
//! (sub_49BDFF0).

use serde_json::Value;

use super::decorate::Region;
use super::{HEIGHT, Nether, look};
use crate::blocks::Registry;
use crate::rand::Mt;
use crate::structure::Templates;

/// nether_fossils/fossil_1 to fossil_14, in BDS's order.
const COUNT: usize = 14;

struct Template {
    size: [i32; 3],
    /// Each bone block's position and axis, 0 x to 2 z.
    bones: Vec<([i32; 3], usize)>,
}

pub(super) struct Fossils {
    templates: Vec<Template>,
    /// The bone block by axis.
    bone: [u16; 3],
    /// The dried ghast facing south, west, north, east.
    ghast: [u16; 4],
}

impl Fossils {
    /// The templates hold only bone blocks and air, and BDS leaves out the air.
    pub fn load(registry: &Registry, templates: &Templates) -> Result<Self, String> {
        let mut out = Vec::new();
        for i in 1..=COUNT {
            let path = format!("nether_fossils/fossil_{i}");
            let prepared = templates.get(&path).ok_or_else(|| format!("no template {path}"))?;
            let t = &prepared.template;
            let mut bones = Vec::new();
            for b in &t.blocks {
                let state = &t.palette[b.state];
                match state.name.as_str() {
                    "minecraft:air" => continue,
                    "minecraft:bone_block" => {}
                    other => return Err(format!("{path}: block {other} isn't supported")),
                }
                let axis = match state.props.get("axis").map(String::as_str) {
                    Some("x") => 0,
                    Some("y") => 1,
                    Some("z") => 2,
                    other => return Err(format!("{path}: bone axis {other:?}")),
                };
                bones.push((b.pos, axis));
            }
            out.push(Template { size: t.size, bones });
        }
        let bone = ["x", "y", "z"]
            .map(|a| look(registry, "minecraft:bone_block", &[("pillar_axis", Value::from(a))]));
        let ghast = ["south", "west", "north", "east"].map(|d| {
            look(
                registry,
                "minecraft:dried_ghast",
                &[("minecraft:cardinal_direction", Value::from(d))],
            )
        });
        let [b0, b1, b2] = bone;
        let [g0, g1, g2, g3] = ghast;
        Ok(Self { templates: out, bone: [b0?, b1?, b2?], ghast: [g0?, g1?, g2?, g3?] })
    }
}

/// A template offset turned `rotation` quarter turns, as BDS's placement settings do.
fn rotate(x: i32, z: i32, rotation: i32) -> (i32, i32) {
    match rotation & 3 {
        1 => (-z, x),
        2 => (-x, -z),
        3 => (z, -x),
        _ => (x, z),
    }
}

impl Nether {
    /// From the position it searches down for a spot where the template's four corners stand
    /// on a sturdy top or soul sand with air at the template's second-highest layer, giving up
    /// at lava, and places the template there, clipped to the position's chunk. Half the time a
    /// dried ghast then sits on soul soil above the bones.
    pub(super) fn fossil(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        let f = &self.fossils;
        let rotation = random.int_n(4);
        let t = &f.templates[random.int_n(COUNT as i32) as usize];
        let [sx, sy, sz] = t.size;
        // The origin, then the template's far z, far x and far corner, turned.
        let corners = [[0, 0], [0, sz - 1], [sx - 1, 0], [sx - 1, sz - 1]].map(|[cx, cz]| {
            let (dx, dz) = rotate(cx, cz, rotation);
            [x + dx, z + dz]
        });
        let air = self.ids.air;
        let mut y = y;
        loop {
            y -= 1;
            if y <= 0 || y + sy + 1 >= HEIGHT {
                return;
            }
            if corners.iter().any(|&[cx, cz]| self.is_lava(r.at(cx, y, cz))) {
                return;
            }
            let fits = corners.iter().all(|&[cx, cz]| {
                let ground = r.at(cx, y, cz);
                r.at(cx, y + sy - 1, cz) == air
                    && (self.top_support[usize::from(ground)] || ground == self.ids.soul_sand)
            });
            if fits {
                break;
            }
        }
        let (chunk_x, chunk_z) = (x >> 4, z >> 4);
        for &(pos, axis) in &t.bones {
            let (dx, dz) = rotate(pos[0], pos[2], rotation);
            let (px, py, pz) = (x + dx, y + 1 + pos[1], z + dz);
            if px >> 4 != chunk_x || pz >> 4 != chunk_z || !(0..HEIGHT).contains(&py) {
                continue;
            }
            let axis = if rotation & 1 == 1 && axis != 1 { 2 - axis } else { axis };
            r.set(px, py, pz, f.bone[axis]);
        }
        self.dried_ghast(r, corners[0], corners[3], y, sy, random);
    }

    /// Half the time, at a random column between the corners, it climbs from above the
    /// fossil's floor past everything but bone to the first air, and puts a dried ghast there
    /// when soul soil is below.
    fn dried_ghast(
        &self,
        r: &mut Region,
        c0: [i32; 2],
        c3: [i32; 2],
        y: i32,
        height: i32,
        random: &mut Mt,
    ) {
        let f = &self.fossils;
        if random.float() > 0.5 {
            return;
        }
        let ghast = f.ghast[random.int_n(4) as usize];
        let [mut x, mut z] = c0;
        if c3[0] > c0[0] {
            x += random.int_n(c3[0] - c0[0]);
        }
        if c3[1] > c0[1] {
            z += random.int_n(c3[1] - c0[1]);
        }
        let mut gy = y + 1;
        let mut found = false;
        for _ in 0..height {
            let b = r.at(x, gy, z);
            if b == self.ids.air {
                found = true;
                break;
            }
            if f.bone.contains(&b) {
                return;
            }
            gy += 1;
        }
        if found && r.at(x, gy - 1, z) == self.ids.soul_soil {
            r.set(x, gy, z, ghast);
        }
    }
}
