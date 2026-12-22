//! Canyons. Unlike caves, each target chunk replays the canyons of every source chunk within 8
//! chunks from scratch.

use super::MIN_Y;
use super::aquifer::Aquifer;
use super::carver::{CarveBlocks, cos, floor, sin};
use super::fill::Chunk;
use crate::rand::Mt;

const PI: f32 = 3.141_592_7;
const BASE: i32 = 64;
const MAX_LOCAL_Y: i32 = 312;
const CHANCE: i32 = 100;
const TABLE: usize = 320;
const Y_SCALE: f32 = 4.0;

struct Target<'a, 'b> {
    blocks: &'a CarveBlocks,
    chunk: &'a mut Chunk,
    aquifer: &'a mut Aquifer<'b>,
    cx: i32,
    cz: i32,
    centre_x: f32,
    centre_z: f32,
}

/// Cuts every canyon that reaches chunk `(cx, cz)`.
pub fn canyons(
    seed: i64,
    blocks: &CarveBlocks,
    chunk: &mut Chunk,
    aquifer: &mut Aquifer<'_>,
    cx: i32,
    cz: i32,
) {
    let low = seed as u32;
    let mut r = Mt::new(low);
    let a = (r.next_u32() >> 1) as i32 | 1;
    let b = (r.next_u32() >> 1) as i32 | 1;
    let (centre_x, centre_z) = (((16 * cx) | 8) as f32, ((16 * cz) | 8) as f32);
    let mut target = Target { blocks, chunk, aquifer, cx, cz, centre_x, centre_z };

    for sx in cx - 8..=cx + 8 {
        for sz in cz - 8..=cz + 8 {
            let start = low ^ a.wrapping_mul(sx).wrapping_add(b.wrapping_mul(sz)) as u32;
            if !starts(low, sx, sz, start) {
                continue;
            }
            r.reseed(start);
            r.int_n(CHANCE);
            let x = (16 * sx + r.int_n(16)) as f32;
            let y = (r.int_n(58) + BASE + 10) as f32;
            r.next_u32();
            r.next_u32();
            let z = (16 * sz + r.int_n(16)) as f32;
            let yaw = r.float() * PI;
            let pitch = (r.float() + -0.5) * 0.25;
            let w1 = r.float();
            let width = w1 * 3.0 + r.float() * 3.0;
            r.float(); // the 40 times y scale option, which is off
            let walk_seed = r.next_u32() >> 1;
            canyon(&mut target, walk_seed, [x, y, z], yaw + yaw, pitch, width);
        }
    }
}

/// Whether a canyon starts in a chunk, which is the first draw of the chunk's own random. The
/// chunks around ask about the same 17 x 17 starts and few have one, so each thread keeps the
/// answers of the last 32 x 32 chunks it asked about.
fn starts(world: u32, sx: i32, sz: i32, seed: u32) -> bool {
    const SIDE: usize = 32;
    #[derive(Clone, Copy, Default)]
    struct Known {
        world: u32,
        at: (i32, i32),
        answer: Option<bool>,
    }
    thread_local! {
        static KNOWN: std::cell::RefCell<[Known; SIDE * SIDE]> =
            const { std::cell::RefCell::new([Known { world: 0, at: (0, 0), answer: None }; SIDE * SIDE]) };
    }
    KNOWN.with_borrow_mut(|known| {
        let slot = &mut known[(sx as usize % SIDE) * SIDE + sz as usize % SIDE];
        if let (Some(answer), true) = (slot.answer, slot.world == world && slot.at == (sx, sz)) {
            return answer;
        }
        let answer = Mt::new(seed).int_n(CHANCE) == 0;
        *slot = Known { world, at: (sx, sz), answer: Some(answer) };
        answer
    })
}

/// Precomputes the wall roughness by height.
fn roughness(t: &mut Mt, seed: u32) -> [f32; TABLE] {
    let mut table = [0.0; TABLE];
    let mut second = Mt::new(seed);
    let f = t.float();
    let mut g = t.float() * f + 1.0;
    table[0] = g * g;
    for slot in &mut table[1..128] {
        if t.int_n(3) == 0 {
            let f = t.float();
            g = t.float() * f + 1.0;
        }
        *slot = g * g;
    }
    for slot in &mut table[128..] {
        if second.int_n(3) == 0 {
            let f = second.float();
            g = second.float() * f + 1.0;
        }
        *slot = g * g;
    }
    table
}

fn canyon(
    target: &mut Target<'_, '_>,
    seed: u32,
    position: [f32; 3],
    mut yaw: f32,
    mut pitch: f32,
    width: f32,
) {
    let [mut x, mut y, mut z] = position;
    let mut t = Mt::new(seed);
    let length = 120 - (t.next_u32() % 30) as i32;
    let table = roughness(&mut t, seed);

    let reach = (width + 2.0) + 16.0;
    let reach_squared = reach * reach;
    let (centre_x, centre_z) = (target.centre_x, target.centre_z);
    let (mut yaw_turn, mut pitch_turn) = (0.0f32, 0.0f32);
    let mut remaining = length;
    let mut step = 1;
    loop {
        let radius = sin(((step - 1) as f32 * PI) / length as f32) * width + 1.5;
        let horizontal_draw = t.next_u32();
        let vertical_draw = t.next_u32();
        let (cos_pitch, sin_pitch) = (cos(pitch), sin(pitch));
        x += cos(yaw) * cos_pitch;
        y += sin_pitch;
        z += sin(yaw) * cos_pitch;
        pitch *= 0.7;
        let (decay_yaw, decay_pitch) = (yaw_turn * 0.5, pitch_turn * 0.8);
        let (u1, u2, u3) = (t.float(), t.float(), t.float());
        let (u4, u5, u6) = (t.float(), t.float(), t.float());
        let add_yaw = (u6 * (u4 - u5)) * 4.0;
        let add_pitch = (u3 * (u1 - u2)) * 2.0;

        if t.next_u32() & 3 != 0 {
            let (dx, dz) = (x - centre_x, z - centre_z);
            if (dx * dx + dz * dz) - remaining as f32 * remaining as f32 > reach_squared {
                return;
            }
            let scale = f64::from(horizontal_draw) * 2.328_306_436_538_696_3e-10;
            let horizontal = ((scale as f32) * 0.25 + 0.75) * radius;
            let scale = f64::from(vertical_draw) * 2.328_306_436_538_696_3e-10 * 0.25;
            let vertical = (scale as f32 + 0.75) * (radius * Y_SCALE);
            let wide = 2.0 * horizontal;
            if !(centre_x + 16.0 + wide < x
                || x < centre_x - 16.0 - wide
                || centre_z + 16.0 + wide < z
                || z < centre_z - 16.0 - wide)
            {
                carve(target, [x, y, z], horizontal, vertical, &table);
            }
        }
        if step >= length {
            return;
        }
        pitch += pitch_turn * 0.05;
        yaw += yaw_turn * 0.05;
        remaining -= 1;
        yaw_turn = add_yaw + decay_yaw;
        pitch_turn = add_pitch + decay_pitch;
        step += 1;
    }
}

fn carve(
    target: &mut Target<'_, '_>,
    position: [f32; 3],
    horizontal: f32,
    vertical: f32,
    table: &[f32; TABLE],
) {
    let [x, y, z] = position;
    let (bx, bz) = (16 * target.cx, 16 * target.cz);
    let edge = |low: f32, base: i32, offset: f32| (floor(low) as f32 - base as f32 + offset) as i32;
    let min_x = edge(x - horizontal, bx, -1.0).max(0);
    let max_x = edge(x + horizontal, bx, 1.0).min(16);
    let min_z = edge(z - horizontal, bz, -1.0).max(0);
    let max_z = edge(z + horizontal, bz, 1.0).min(16);

    let y_low = (floor(y - vertical) as f32 + -1.0) as i32;
    let y_high = (floor(y + vertical) as f32 + 1.0) as i32;
    let mut top = if y_high >= 2 { y_high } else { 1 };
    if MAX_LOCAL_Y < y_high {
        top = MAX_LOCAL_Y;
    }
    let mut bottom = if y_low >= 2 { y_low } else { 1 };
    if top < y_low {
        bottom = top;
    }
    if !(min_x < max_x && min_z < max_z && top > bottom) {
        return;
    }

    let blocks = target.blocks;
    for lx in min_x..max_x {
        let ex = (((lx + bx) as f32 + 0.5) - x) / horizontal;
        let ex2 = ex * ex;
        for lz in min_z..max_z {
            let ez = (((lz + bz) as f32 + 0.5) - z) / horizontal;
            let d2 = ez * ez + ex2;
            if !(d2 < 1.0) {
                continue;
            }
            let (cx, cz) = (lx as usize, lz as usize);
            let mut grass = false;
            let mut ly = top;
            while ly > bottom {
                let local = ly;
                ly -= 1;
                if local < 2 || local - 2 >= TABLE as i32 {
                    continue;
                }
                let ey = (((local - 1) as f32 + 0.5) - y) / vertical;
                if !(table[(local - 2) as usize] * d2 + (ey * ey) / 6.0 < 1.0) {
                    continue;
                }
                let block = target.chunk.local(cx, local, cz);
                grass = grass || block == blocks.grass;
                if !blocks.canyon_carvable.contains(&block) {
                    continue;
                }
                let world_y = local + MIN_Y;
                let (wx, wz) = (bx + lx, bz + lz);
                let sample = target.aquifer.sample(wx, world_y, wz);
                if !(sample.density > 0.0) {
                    let fill = match () {
                        () if sample.level <= world_y => blocks.air,
                        () if sample.lava => blocks.lava,
                        () => blocks.water,
                    };
                    if fill != blocks.air && target.aquifer.needs_tick(wx, world_y, wz, &sample) {
                        target.chunk.ticks.push([wx, world_y, wz]);
                    }
                    target.chunk.put(cx, local, cz, fill);
                }
                if grass && local > 0 {
                    let below = target.chunk.local(cx, local - 1, cz);
                    if below == blocks.dirt || below == blocks.coarse_dirt {
                        target.chunk.put(cx, local - 1, cz, blocks.grass);
                    }
                }
            }
        }
    }
}
