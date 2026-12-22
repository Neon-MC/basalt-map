//! Fortress fences joined to what's beside them, from the decorated chunks: BDS's fortress
//! fences join the glowstone the decoration grew beside them.

use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use super::{Nether, NetherChunk, look};
use crate::blocks::{Registry, State};
use crate::structure::stairs;

/// What a block beside a nether brick fence is to it: the faces it lets the fence join, a bit
/// per `SIDES` entry; whether it's stairs, which take corners after; whether it's a nether
/// brick fence itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Join {
    faces: u8,
    stairs: bool,
    fence: bool,
}

/// The sides a fence joins on, in the bit order of its states, with the face of the neighbour
/// there that touches the fence (down, up, north, south, west, east).
const SIDES: [(&str, i32, i32, u32); 4] = [
    ("minecraft:connection_north", 0, -1, 3),
    ("minecraft:connection_east", 1, 0, 4),
    ("minecraft:connection_south", 0, 1, 2),
    ("minecraft:connection_west", -1, 0, 5),
];

/// The connection group of nether brick fences in `connections.json`.
const NETHER_FENCE: i64 = 1;

/// Whether a state's values include every one a rule names.
fn matches(state: &State, wanted: &serde_json::Map<String, Value>) -> bool {
    wanted.iter().all(|(key, value)| {
        state.states.iter().any(|(name, tag)| {
            name.as_ref() == key.as_bytes()
                && match value {
                    Value::Number(n) => tag.as_int() == n.as_i64(),
                    Value::String(text) => tag.as_bytes().is_some_and(|b| b == text.as_bytes()),
                    _ => false,
                }
        })
    })
}

/// Each state's join, by BDS's connection rules (`connections.json`): a fence joins any block
/// but air whose rule lets a nether brick fence connect to the face touching it; a block
/// without a rule lets everything connect.
pub(super) fn joins(registry: &Registry, data: &Path) -> Result<Vec<Join>, String> {
    let text = crate::vfs::read_to_string(data.join("connections.json")).map_err(|e| e.to_string())?;
    let file: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let rules = file.get("blocks").and_then(Value::as_object).ok_or("no connection rules")?;
    let rule_faces = |faces: &Value, groups: &Value| {
        let (faces, groups) = (faces.as_i64().unwrap_or(0), groups.as_i64().unwrap_or(0));
        if groups < 0 || groups & 1 << NETHER_FENCE == 0 {
            return 0;
        }
        SIDES
            .iter()
            .enumerate()
            .fold(0, |bits, (i, side)| bits | if faces & 1 << side.3 != 0 { 1 << i } else { 0 })
    };
    Ok((0..registry.len())
        .map(|i| {
            let Some(state) = registry.state(i as u16) else {
                return Join { faces: 0, stairs: false, fence: false };
            };
            let stairs = state.name.ends_with("_stairs");
            let faces = match rules.get(&state.name) {
                _ if state.name == "minecraft:air" => 0,
                None => 15,
                Some(rule) => match rule.get("states").and_then(Value::as_array) {
                    Some(list) => {
                        let wanted = |s: &&Value| {
                            let states = s.get("states").and_then(Value::as_object);
                            states.is_some_and(|w| matches(state, w))
                        };
                        list.iter()
                            .find(wanted)
                            .map_or(15, |s| rule_faces(&s["faces"], &s["groups"]))
                    }
                    None => rule_faces(&rule["faces"], &rule["groups"]),
                },
            };
            Join { faces, stairs, fence: state.name == "minecraft:nether_brick_fence" }
        })
        .collect())
}

/// The nether brick fence by joined sides, bit i for `SIDES[i]`.
pub(super) fn fences(registry: &Registry) -> Result<[u16; 16], String> {
    let mut out = [0; 16];
    for (mask, fence) in out.iter_mut().enumerate() {
        let props: Vec<(&str, Value)> = SIDES
            .iter()
            .enumerate()
            .map(|(i, (key, ..))| (*key, Value::from(mask >> i & 1 == 1)))
            .collect();
        *fence = look(registry, "minecraft:nether_brick_fence", &props)?;
    }
    Ok(out)
}

impl Nether {
    /// Sets the connections of the chunk's nether brick fences. `near` gives a decorated
    /// neighbour.
    pub(super) fn connect_fences(
        &self,
        chunk: &mut NetherChunk,
        chunk_x: i32,
        chunk_z: i32,
        near: &dyn Fn(i32, i32) -> Arc<NetherChunk>,
    ) {
        let mut around: [[Option<Arc<NetherChunk>>; 3]; 3] = Default::default();
        for i in 0..chunk.blocks.len() {
            if !self.fence_join[usize::from(chunk.blocks[i])].fence {
                continue;
            }
            let (x, y, z) = (
                chunk_x * 16 + (i & 15) as i32,
                (i >> 8) as i32,
                chunk_z * 16 + (i >> 4 & 15) as i32,
            );
            let mut mask = 0;
            for (s, &(_, dx, dz, _)) in SIDES.iter().enumerate() {
                let (nx, nz) = (x + dx, z + dz);
                let neighbour = if nx >> 4 == chunk_x && nz >> 4 == chunk_z {
                    chunk.block((nx & 15) as usize, y, (nz & 15) as usize)
                } else {
                    let (ax, az) =
                        (((nx >> 4) - chunk_x + 1) as usize, ((nz >> 4) - chunk_z + 1) as usize);
                    let other = around[ax][az].get_or_insert_with(|| near(nx >> 4, nz >> 4));
                    other.block((nx & 15) as usize, y, (nz & 15) as usize)
                };
                if self.fence_join[usize::from(neighbour)].faces & 1 << s != 0 {
                    mask |= 1 << s;
                }
            }
            chunk.blocks[i] = self.fortress_blocks.fences[mask];
        }
        // Stairs take the corners their neighbours make.
        let stairs_at = |b: u16| self.fence_join[usize::from(b)].stairs;
        if !chunk.blocks.iter().any(|&b| stairs_at(b)) {
            return;
        }
        let before = chunk.blocks.clone();
        for i in 0..before.len() {
            if !stairs_at(before[i]) {
                continue;
            }
            let (lx, y, lz) = ((i & 15) as i32, (i >> 8) as i32, (i >> 4 & 15) as i32);
            let side = |dx: i32, dz: i32| {
                let (x, z) = (lx + dx, lz + dz);
                if (0..16).contains(&x) && (0..16).contains(&z) {
                    return before[(y as usize) << 8 | (z as usize) << 4 | x as usize];
                }
                let (ax, az) = ((x.div_euclid(16) + 1) as usize, (z.div_euclid(16) + 1) as usize);
                let other = around[ax][az].get_or_insert_with(|| {
                    near(chunk_x + x.div_euclid(16), chunk_z + z.div_euclid(16))
                });
                other.block(x.rem_euclid(16) as usize, y, z.rem_euclid(16) as usize)
            };
            let side = std::cell::RefCell::new(side);
            chunk.blocks[i] =
                stairs::corner(&self.registry, before[i], &|dx, dz| side.borrow_mut()(dx, dz));
        }
    }
}
