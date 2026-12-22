//! Stairs shapes: BDS gives each generated stairs the `minecraft:corner` its neighbours make,
//! inner where one meets it from behind and outer where one meets it in front, as Java's
//! StairBlock shapes do. Seen in a BDS 1.26.60 world's End city stairs (tools/bds-compare).

use super::convert::{Prop, with_prop};
use crate::blocks::Registry;

/// A stairs' `weirdo_direction` as the step its full back faces: 0 east, 1 west, 2 south,
/// 3 north.
const BACK: [[i32; 2]; 4] = [[1, 0], [-1, 0], [0, 1], [0, -1]];

/// A stairs' facing and half, `None` for other blocks.
fn stairs(registry: &Registry, block: u16) -> Option<(usize, bool)> {
    let state = registry.state(block)?;
    if !state.name.ends_with("_stairs") {
        return None;
    }
    let get = |key: &[u8]| {
        state.states.iter().find(|(k, _)| k.as_ref() == key).and_then(|(_, t)| t.as_int())
    };
    Some((get(b"weirdo_direction")? as usize & 3, get(b"upside_down_bit")? != 0))
}

/// The direction a quarter turn anticlockwise, seen from above.
fn left(d: usize) -> usize {
    match d {
        0 => 3,
        3 => 1,
        1 => 2,
        _ => 0,
    }
}

fn axis(d: usize) -> usize {
    d / 2
}

/// The corner a stairs at a position takes from the blocks beside it.
pub fn corner(registry: &Registry, block: u16, at: &impl Fn(i32, i32) -> u16) -> u16 {
    let Some((facing, half)) = stairs(registry, block) else { return block };
    let same_half = |b: u16| stairs(registry, b).filter(|&(_, h)| h == half);
    // Whether the block toward `d` doesn't hold the same stairs.
    let can_take = |d: usize| {
        let [dx, dz] = BACK[d];
        stairs(registry, at(dx, dz)).is_none_or(|(f, h)| f != facing || h != half)
    };
    let [bx, bz] = BACK[facing];
    let mut shape = "none";
    if let Some((behind, _)) = same_half(at(bx, bz))
        && axis(behind) != axis(facing)
        && can_take(behind ^ 1)
    {
        shape = if behind == left(facing) { "outer_left" } else { "outer_right" };
    } else if let Some((front, _)) = same_half(at(-bx, -bz))
        && axis(front) != axis(facing)
        && can_take(front)
    {
        shape = if front == left(facing) { "inner_left" } else { "inner_right" };
    }
    with_prop(registry, block, "minecraft:corner", Prop::Text(shape))
}
