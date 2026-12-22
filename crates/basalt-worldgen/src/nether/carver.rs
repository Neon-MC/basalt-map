//! The Nether's cave carver, as NetherCaveFeature runs it in loadChunk after the surface. It
//! seeds like the Overworld's CaveFeature (a random per source chunk within 8 chunks) but walks
//! its tunnels with the sine table, carves each step as it goes, refuses steps whose box
//! touches lava, and cuts only netherrack, dirt, coarse dirt and grass.

use crate::vfs as fs;
use std::path::Path;

use serde_json::Value;

use super::{HEIGHT, NetherChunk, default};
use crate::blocks::Registry;
use crate::overworld::ore::{TABLE_QUARTER, TABLE_RADIAN, table_sin};
use crate::rand::Mt;

/// CaveFeature's constructor values the carver uses, and NetherCaveFeature's start bound.
const START_BOUND: i32 = 10;
const ROOM_CHANCE: i32 = 4;
const ROOM_TUNNELS: i32 = 4;
const STEEP_CHANCE: u32 = 6;
const SKIP_STEP: u32 = 4;
const LEGACY_LENGTH: u32 = 112;
/// The vertical scale starts and rooms pass to a tunnel; branches pass 1.
const Y_SCALE: f32 = 0.5;
/// The highest y a step's box reaches.
const TOP: i32 = 119;
const DECAY: [f32; 2] = [0.9, 0.75];
const DAMP_STEEP: f32 = 0.92;
const DAMP: f32 = 0.7;

pub(super) struct Carver {
    fill: u16,
    width: f32,
    skip_chance: i32,
    floor: f32,
    /// The two odd multipliers of the source chunks' seeds.
    a: i32,
    b: i32,
    /// By state: any lava, and the blocks it may cut.
    lava: Vec<bool>,
    cuts: Vec<bool>,
}

/// A raw draw scaled to [0, 1) through a double, as BDS does.
fn unit(random: &mut Mt) -> f32 {
    (f64::from(random.next_u32()) * 2.3283064365386963e-10) as f32
}

fn floor(v: f32) -> i32 {
    v.floor() as i32
}

fn sin(a: f32) -> f32 {
    table_sin(a * TABLE_RADIAN)
}

fn cos(a: f32) -> f32 {
    table_sin(a * TABLE_RADIAN + TABLE_QUARTER)
}

/// Where one tunnel starts and how it's shaped.
#[derive(Clone, Copy)]
struct Tunnel {
    pos: [f32; 3],
    thickness: f32,
    yaw: f32,
    pitch: f32,
    y_scale: f32,
    /// -1 makes a room.
    start: i32,
    length: i32,
}

impl Carver {
    pub fn load(seed: i64, registry: &Registry, data: &Path) -> Result<Self, String> {
        let path = data.join("vanilla/features/nether_cave_carver_feature.json");
        let text = fs::read_to_string(path).map_err(|e| e.to_string())?;
        let file: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let f = &file["minecraft:nether_cave_carver_feature"];
        let floor = &f["floor_level"];
        let (lo, hi) = (floor[0].as_f64().unwrap_or(0.0), floor[1].as_f64().unwrap_or(0.0));
        let skip = f["skip_carve_chance"].as_i64().unwrap_or(0) as i32;
        // The carver draws a floor level only from a range; the vanilla one is a constant.
        if lo != hi || skip <= 0 {
            return Err(format!("nether carver floor {lo} {hi}, skip {skip} isn't supported"));
        }
        let fill = default(registry, f["fill_with"].as_str().unwrap_or(""))?;
        let mut random = Mt::new(seed as u32);
        let a = (random.next_u32() >> 1) as i32 | 1;
        let b = (random.next_u32() >> 1) as i32 | 1;
        let names = |state: u16| registry.state(state).map_or("", |s| s.name.as_str());
        let lava = (0..registry.len() as u16)
            .map(|s| matches!(names(s), "minecraft:lava" | "minecraft:flowing_lava"))
            .collect();
        let cuts = (0..registry.len() as u16)
            .map(|s| {
                matches!(
                    names(s),
                    "minecraft:netherrack"
                        | "minecraft:dirt"
                        | "minecraft:coarse_dirt"
                        | "minecraft:grass_block"
                )
            })
            .collect();
        Ok(Self {
            fill,
            width: f["width_modifier"].as_f64().unwrap_or(0.0) as f32,
            skip_chance: skip,
            floor: lo as f32,
            a,
            b,
            lava,
            cuts,
        })
    }

    /// The tunnels of every source chunk within 8 chunks, x outer.
    pub fn carve(&self, seed: i64, cx: i32, cz: i32, chunk: &mut NetherChunk) {
        let mut random = Mt::new(0);
        for sx in cx - 8..=cx + 8 {
            for sz in cz - 8..=cz + 8 {
                let mixed = self.a.wrapping_mul(sx).wrapping_add(self.b.wrapping_mul(sz));
                random.reseed(seed as u32 ^ mixed as u32);
                self.start(&mut random, sx, sz, cx, cz, chunk);
            }
        }
    }

    fn start(&self, r: &mut Mt, sx: i32, sz: i32, cx: i32, cz: i32, chunk: &mut NetherChunk) {
        let bound = r.int_n(START_BOUND) + 1;
        let bound = r.int_n(bound) + 1;
        let n = r.int_n(bound);
        let skip = r.int_n(self.skip_chance);
        if !(n > 0 && skip == 0) {
            return;
        }
        for _ in 0..n {
            let z = (16 * sz + r.int_n(16)) as f32;
            let y = r.int_n(128) as f32;
            let x = (16 * sx + r.int_n(16)) as f32;
            let mut tunnels = 1;
            if r.int_n(ROOM_CHANCE) == 0 {
                let thickness = r.float() * 6.0 + 1.0;
                let room = Tunnel {
                    pos: [x, y, z],
                    thickness,
                    yaw: 0.0,
                    pitch: 0.0,
                    y_scale: Y_SCALE,
                    start: -1,
                    length: -1,
                };
                self.tunnel(r, cx, cz, room, chunk);
                tunnels = r.int_n(ROOM_TUNNELS) + 1;
            }
            for _ in 0..tunnels {
                let f = r.float();
                let yaw = f * 3.1415927 + f * 3.1415927;
                let g = r.float();
                let pitch = ((g + -0.5) + (g + -0.5)) * 0.125;
                let a = r.float();
                let b = r.float();
                let thickness = (b + (a + a)) + (b + (a + a));
                let t = Tunnel {
                    pos: [x, y, z],
                    thickness,
                    yaw,
                    pitch,
                    y_scale: Y_SCALE,
                    start: 0,
                    length: 0,
                };
                self.tunnel(r, cx, cz, t, chunk);
            }
        }
    }

    /// Walks one tunnel, carving the chunk as it goes. A room starts halfway, never branches
    /// or skips, and ends after its first carve.
    fn tunnel(&self, parent: &mut Mt, cx: i32, cz: i32, t: Tunnel, chunk: &mut NetherChunk) {
        let mut m = Mt::new(parent.next_u32() >> 1);
        let room = t.start == -1;
        let mut start = t.start;
        let l = if t.length <= 0 { (LEGACY_LENGTH - m.next_u32() % 28) as i32 } else { t.length };
        if room {
            start = l >> 1;
        }
        let mut split = 0;
        if l != 1 || t.length <= 0 {
            split = (m.next_u32() % (l >> 1) as u32) as i32;
        }
        let damp = if m.next_u32().is_multiple_of(STEEP_CHANCE) { DAMP_STEEP } else { DAMP };
        if start >= l {
            return;
        }
        split += l >> 2;
        let fl = l as f32;
        let (centre_x, centre_z) = ((16 * cx + 8) as f32, (16 * cz + 8) as f32);
        let mut reach = (t.thickness + 2.0) + 16.0;
        reach *= reach;
        let [mut x, mut y, mut z] = t.pos;
        let (mut yaw, mut pitch) = (t.yaw, t.pitch);
        let (mut pitch_mod, mut yaw_mod) = (0.0f32, 0.0f32);
        for i in start..l {
            let radius = sin(i as f32 * 3.1415927 / fl) * (self.width + t.thickness) + 1.5;
            let (cp, sp) = (cos(pitch), sin(pitch));
            x += cos(yaw) * cp;
            y += sp;
            z += sin(yaw) * cp;
            pitch = pitch * damp + pitch_mod * 0.1;
            yaw += yaw_mod * 0.1;
            let (u1, u2, u3) = (unit(&mut m), unit(&mut m), unit(&mut m));
            let (u4, u5, u6) = (unit(&mut m), unit(&mut m), unit(&mut m));
            pitch_mod = (u3 * (u1 - u2)) * 2.0 + DECAY[0] * pitch_mod;
            yaw_mod = (u6 * (u4 - u5)) * 4.0 + DECAY[1] * yaw_mod;
            if !room {
                if t.thickness > 1.0 && i == split {
                    for turn in [-1.5707964f32, 1.5707964] {
                        let thickness =
                            (f64::from(m.next_u32()) * 2.3283064365386963e-10 * 0.5) as f32 + 0.5;
                        let branch = Tunnel {
                            pos: [x, y, z],
                            thickness,
                            yaw: yaw + turn,
                            pitch: pitch / 3.0,
                            y_scale: 1.0,
                            start: split,
                            length: l,
                        };
                        self.tunnel(&mut m, cx, cz, branch, chunk);
                    }
                    return;
                }
                if m.next_u32().is_multiple_of(SKIP_STEP) {
                    continue;
                }
            }
            let (dx, dz) = (x - centre_x, z - centre_z);
            let rem = (l - i) as f32;
            if (dx * dx + dz * dz) - rem * rem > reach {
                return;
            }
            let span = radius + radius;
            if x < centre_x - 16.0 - span
                || z < centre_z - 16.0 - span
                || x > centre_x + 16.0 + span
                || z > centre_z + 16.0 + span
            {
                continue;
            }
            if self.step(cx, cz, [x, y, z], radius, t.y_scale * radius, chunk) && room {
                return;
            }
        }
    }

    /// Carves one step's ellipsoid. False when lava in the box's shell stopped it.
    fn step(
        &self,
        cx: i32,
        cz: i32,
        [x, y, z]: [f32; 3],
        hr: f32,
        vr: f32,
        c: &mut NetherChunk,
    ) -> bool {
        let (bx, bz) = (16 * cx, 16 * cz);
        let min_x = (floor(x - hr) - bx - 1).max(0);
        let max_x = (floor(x + hr) - bx).min(15);
        let min_y = floor(y - vr).max(2);
        let max_y = floor(y + vr).min(TOP);
        let min_z = (floor(z - hr) - bz - 1).max(0);
        let max_z = (floor(z + hr) - bz).min(15);
        if min_x > max_x || min_z > max_z {
            return true;
        }
        if self.lava_shell([min_x, min_y - 2, min_z], [max_x, max_y + 2, max_z], c) {
            return false;
        }
        for lx in min_x..=max_x {
            let ex = (((lx + bx) as f32 + 0.5) - x) / hr;
            let ex2 = ex * ex;
            for lz in min_z..=max_z {
                let ez = (((lz + bz) as f32 + 0.5) - z) / hr;
                let ez2 = ez * ez;
                let mut ly = max_y;
                while ly >= min_y - 1 {
                    let ey = ((ly as f32 + 0.5) - y) / vr;
                    if self.floor < ey && (ey * ey + ex2) + ez2 < 1.0 {
                        let (px, pz) = (lx as usize, lz as usize);
                        if self.cuts[usize::from(c.block(px, ly + 1, pz))] {
                            c.set(px, ly + 1, pz, self.fill);
                        }
                    }
                    ly -= 1;
                }
            }
        }
        true
    }

    /// Whether lava lies on the box's shell: every height on its x and z faces, the top and
    /// bottom inside.
    fn lava_shell(&self, [x0, lo, z0]: [i32; 3], [x1, hi, z1]: [i32; 3], c: &NetherChunk) -> bool {
        if hi < lo {
            return false;
        }
        for x in x0..=x1 {
            for z in z0..=z1 {
                if x == x0 || x == x1 || z == z0 || z == z1 {
                    if (lo..=hi).rev().any(|y| self.lava_at(c, x, y, z)) {
                        return true;
                    }
                    continue;
                }
                if self.lava_at(c, x, hi, z) || self.lava_at(c, x, lo, z) {
                    return true;
                }
            }
        }
        false
    }

    fn lava_at(&self, c: &NetherChunk, x: i32, y: i32, z: i32) -> bool {
        (0..HEIGHT).contains(&y) && self.lava[usize::from(c.block(x as usize, y, z as usize))]
    }
}
