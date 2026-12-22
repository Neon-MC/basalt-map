//! Joining fences, panes and iron bars, written from Helix's overworld/connect.go. BDS sets
//! their connections when a structure template is placed: it recomputes them over the
//! template's box and the ring around it (sub_D262990), so blocks of later pieces join earlier
//! ones. Features never trigger it, so a fence doesn't join a tree grown beside it; neighbours
//! are read from the terrain with its structures and without features.

use std::sync::Arc;

use super::Structures;
use crate::overworld::feature::{Base, is_thin};
use crate::overworld::fill::Chunk;
use crate::overworld::{HEIGHT, MIN_Y};
use crate::structure::convert::{Prop, with_prop};
use crate::structure::stairs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Join {
    None,
    Fence,
    Pane,
}

/// Each state's joining kind.
pub(super) fn join_kinds(registry: &crate::blocks::Registry) -> Vec<Join> {
    (0..registry.len())
        .map(|state| {
            let name = registry.state(state as u16).map_or("", |s| s.name.as_str());
            if name.ends_with("_fence") {
                Join::Fence
            } else if name.ends_with("glass_pane") || name == "minecraft:iron_bars" {
                Join::Pane
            } else {
                Join::None
            }
        })
        .collect()
}

/// The sides a block joins on, with the stairs' weirdo_direction whose full back faces it.
const SIDES: [(&str, i32, i32, i32); 4] =
    [("north", 0, -1, 2), ("east", 1, 0, 1), ("south", 0, 1, 3), ("west", -1, 0, 0)];

impl Structures {
    /// Whether the face of `block` touching a fence or pane is full. A stair has one, its back,
    /// on the side its weirdo_direction names (0 east, 1 west, 2 south, 3 north); a bell none.
    fn face_sturdy(&self, block: u16, facing: i32) -> bool {
        let Some(state) = self.registry.state(block) else { return false };
        let name = state.name.as_str();
        if name.ends_with("_stairs") {
            let direction = state.states.iter().find(|(k, _)| k.as_ref() == b"weirdo_direction");
            return direction.and_then(|(_, tag)| tag.as_int()) == Some(i64::from(facing));
        }
        if name == "minecraft:bell"
            || block == self.world.air
            || !self.solid(block)
            || self.is_water(block)
        {
            return false;
        }
        !is_thin(name.strip_prefix("minecraft:").unwrap_or(name))
    }

    /// Whether a fence gate joins a fence beside it: only along its wall, east and west of a
    /// gate facing north or south (BDS's gate rule, sub_C566C20).
    fn gate_accepts(&self, gate: u16, east_west: bool) -> bool {
        let Some(state) = self.registry.state(gate) else { return false };
        if !state.name.ends_with("fence_gate") {
            return false;
        }
        let facing =
            state.states.iter().find(|(k, _)| k.as_ref() == b"minecraft:cardinal_direction");
        let facing = facing.and_then(|(_, tag)| tag.as_bytes()).map(|b| b.as_ref());
        east_west == matches!(facing, Some(b"north" | b"south"))
    }

    /// Sets the connections of every fence, pane and iron bar in a chunk. `near` gives the
    /// chunks around it with their structures; fences join fences of their kind (the nether
    /// brick fence only its own), gates along their wall and full faces; panes and bars join
    /// panes, bars and full faces.
    pub fn connect(
        &self,
        chunk: &mut Chunk,
        chunk_x: i32,
        chunk_z: i32,
        near: &dyn Fn(i32, i32) -> Arc<Base>,
    ) {
        let mut around: [[Option<Arc<Base>>; 3]; 3] = Default::default();
        let mut at = |x: i32, y: i32, z: i32| {
            let (dx, dz) = (((x >> 4) - chunk_x + 1) as usize, ((z >> 4) - chunk_z + 1) as usize);
            let base = around[dx][dz].get_or_insert_with(|| near(x >> 4, z >> 4));
            base.chunk.block((x & 15) as usize, y, (z & 15) as usize)
        };
        let nether = |block: u16| self.name(block) == "minecraft:nether_brick_fence";
        for i in 0..16 * 16 * HEIGHT {
            let block = chunk.blocks[i];
            let kind = self.join.get(usize::from(block)).copied().unwrap_or(Join::None);
            if kind == Join::None {
                continue;
            }
            let (x, y, z) = (
                chunk_x * 16 + (i & 15) as i32,
                (i >> 8) as i32 + MIN_Y,
                chunk_z * 16 + (i >> 4 & 15) as i32,
            );
            let mut joined = block;
            for (side, dx, dz, facing) in SIDES {
                let neighbour = at(x + dx, y, z + dz);
                let other = self.join.get(usize::from(neighbour)).copied().unwrap_or(Join::None);
                let join = self.face_sturdy(neighbour, facing)
                    || match kind {
                        Join::Fence => {
                            self.gate_accepts(neighbour, dx != 0)
                                || (other == Join::Fence && nether(neighbour) == nether(block))
                        }
                        _ => other == Join::Pane,
                    };
                joined = with_prop(
                    &self.registry,
                    joined,
                    &format!("minecraft:connection_{side}"),
                    Prop::Bool(join),
                );
            }
            chunk.blocks[i] = joined;
        }
        // Stairs take the corners their neighbours make.
        if !chunk.blocks.iter().any(|&b| self.stairs[usize::from(b)]) {
            return;
        }
        let before = chunk.blocks.clone();
        for i in 0..16 * 16 * HEIGHT {
            let block = before[i];
            if !self.stairs[usize::from(block)] {
                continue;
            }
            let (lx, y, lz) = ((i & 15) as i32, (i >> 8) as i32 + MIN_Y, (i >> 4 & 15) as i32);
            let side = |dx: i32, dz: i32| {
                let (x, z) = (lx + dx, lz + dz);
                if (0..16).contains(&x) && (0..16).contains(&z) {
                    return before[((y - MIN_Y) as usize) << 8 | (z as usize) << 4 | x as usize];
                }
                at(chunk_x * 16 + x, y, chunk_z * 16 + z)
            };
            let side = std::cell::RefCell::new(side);
            chunk.blocks[i] = stairs::corner(&self.registry, block, &|dx, dz| side.borrow_mut()(dx, dz));
        }
    }
}
