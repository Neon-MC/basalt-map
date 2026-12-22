//! Cave carvers. Each runs after the surface builders, laying tunnels out from every source
//! chunk within 8 chunks and cutting whatever reaches the target. A source chunk's tunnels are
//! worked out once, then cut into every chunk they touch.

use std::collections::HashMap;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use super::MIN_Y;
use super::aquifer::Aquifer;
use super::fill::Chunk;
use crate::blocks::BlockSet;
use crate::rand::Mt;

const PI: f32 = 3.141_592_7;
const FILL_HEIGHT: i32 = 320;
const START_BOUND: i32 = 40;
const ROOM_CHANCE: i32 = 4;
const ROOM_TUNNELS: i32 = 4;
const STEEP_CHANCE: u32 = 6;
const SKIP_STEP: u32 = 4;
const LEGACY_LENGTH: i32 = 112;
const PITCH_DECAY: f32 = 0.9;
const YAW_DECAY: f32 = 0.75;
const DAMP_STEEP: f32 = 0.92;
const DAMP: f32 = 0.7;
const Y_SCALE: [f32; 2] = [0.1, 0.9];
const H_MULTIPLIER: [f32; 2] = [0.7, 1.4];
const V_MULTIPLIER: [f32; 2] = [0.8, 1.3];
const FLOOR: [f32; 2] = [-1.0, -0.4];
const CACHE_LIMIT: usize = 65_536;

/// Skip chance and height limit of the two vanilla carver features, in order.
pub const CARVERS: [(i32, i32); 2] = [(33, 236), (66, 103)];

pub(super) fn sin(value: f32) -> f32 {
    f64::from(value).sin() as f32
}

pub(super) fn cos(value: f32) -> f32 {
    f64::from(value).cos() as f32
}

pub(super) fn floor(value: f32) -> i32 {
    value.floor() as i32
}

/// The blocks carving reads and places.
#[derive(Debug, Clone)]
pub struct CarveBlocks {
    pub air: u16,
    pub water: u16,
    pub lava: u16,
    pub grass: u16,
    pub mycelium: u16,
    pub dirt: u16,
    pub coarse_dirt: u16,
    pub sand: u16,
    pub red_sand: u16,
    pub suspicious_sand: u16,
    pub sandstone: u16,
    pub carvable: BlockSet,
    pub canyon_carvable: BlockSet,
}

impl CarveBlocks {
    fn sand_family(&self, block: u16) -> bool {
        [self.sand, self.red_sand, self.suspicious_sand].contains(&block)
    }
}

/// The blocks cave carvers may cut.
pub const CARVABLE: [&str; 46] = [
    "stone",
    "dirt",
    "coarse_dirt",
    "podzol",
    "grass_block",
    "white_glazed_terracotta",
    "orange_glazed_terracotta",
    "magenta_glazed_terracotta",
    "light_blue_glazed_terracotta",
    "yellow_glazed_terracotta",
    "lime_glazed_terracotta",
    "pink_glazed_terracotta",
    "gray_glazed_terracotta",
    "silver_glazed_terracotta",
    "cyan_glazed_terracotta",
    "purple_glazed_terracotta",
    "blue_glazed_terracotta",
    "brown_glazed_terracotta",
    "green_glazed_terracotta",
    "red_glazed_terracotta",
    "black_glazed_terracotta",
    "sandstone",
    "chiseled_sandstone",
    "cut_sandstone",
    "smooth_sandstone",
    "red_sandstone",
    "chiseled_red_sandstone",
    "cut_red_sandstone",
    "smooth_red_sandstone",
    "mycelium",
    "snow_layer",
    "packed_ice",
    "deepslate",
    "calcite",
    "sand",
    "red_sand",
    "suspicious_sand",
    "gravel",
    "dirt_with_roots",
    "tuff",
    "iron_ore",
    "deepslate_iron_ore",
    "raw_iron_block",
    "copper_ore",
    "deepslate_copper_ore",
    "raw_copper_block",
];

/// The blocks canyons may cut, which is a different list.
pub const CANYON_CARVABLE: [&str; 54] = [
    "stone",
    "granite",
    "diorite",
    "andesite",
    "tuff",
    "deepslate",
    "calcite",
    "dirt",
    "coarse_dirt",
    "mud",
    "podzol",
    "mycelium",
    "grass_block",
    "dirt_with_roots",
    "hardened_clay",
    "white_terracotta",
    "orange_terracotta",
    "magenta_terracotta",
    "light_blue_terracotta",
    "yellow_terracotta",
    "lime_terracotta",
    "pink_terracotta",
    "gray_terracotta",
    "light_gray_terracotta",
    "cyan_terracotta",
    "purple_terracotta",
    "blue_terracotta",
    "brown_terracotta",
    "green_terracotta",
    "red_terracotta",
    "black_terracotta",
    "sandstone",
    "chiseled_sandstone",
    "cut_sandstone",
    "smooth_sandstone",
    "red_sandstone",
    "chiseled_red_sandstone",
    "cut_red_sandstone",
    "smooth_red_sandstone",
    "sand",
    "red_sand",
    "suspicious_sand",
    "iron_ore",
    "deepslate_iron_ore",
    "raw_iron_block",
    "copper_ore",
    "deepslate_copper_ore",
    "raw_copper_block",
    "snow",
    "snow_layer",
    "packed_ice",
    "gravel",
    "sulfur",
    "cinnabar",
];

/// One ellipsoid of a tunnel or room.
#[derive(Debug, Clone, Copy)]
struct Node {
    x: f32,
    y: f32,
    z: f32,
    horizontal: f32,
    vertical: f32,
    floor: f32,
    step: i32,
    length: i32,
    thickness: f32,
}

/// Per-start multipliers shared by a tunnel's nodes.
#[derive(Debug, Clone, Copy)]
struct Start {
    floor: f32,
    h_multiplier: f32,
    v_multiplier: f32,
}

fn range_draw(random: &mut Mt, range: [f32; 2]) -> f32 {
    if range[0] == range[1] {
        return range[0];
    }
    range[0] + (range[1] - range[0]) * random.float()
}

fn thickness(random: &mut Mt) -> f32 {
    let a = random.float();
    let value = (a + a) + random.float();
    if random.int_n(10) != 0 {
        return value;
    }
    let b = random.float();
    let c = random.float();
    value * ((c * b) * 3.0 + 1.0)
}

/// A half-size value from a raw draw, as the original scales it through doubles.
fn branch_thickness(random: &mut Mt) -> f32 {
    let half = (f64::from(random.next_u32()) * 2.328_306_436_538_696_3e-10 * 0.5) as f32;
    (f64::from(half) + 0.5) as f32
}

pub struct Carver {
    skip_chance: i32,
    height_limit: i32,
    cache: Mutex<HashMap<(i32, i32), Nodes>>,
    /// Which carver this is among all made, for a thread's own starts.
    id: u64,
}

type Nodes = Arc<Vec<Node>>;

/// The starts a thread keeps for a carver, by their place in a square of this side.
const NEAR_SIDE: i32 = 32;
/// The carvers a thread keeps starts for: three to a world.
const NEAR_CARVERS: usize = 12;

thread_local! {
    static NEAR: RefCell<Vec<(u64, Vec<Option<(i32, i32, Nodes)>>)>> = const { RefCell::new(Vec::new()) };
}

impl Carver {
    /// Lets go of the starts no chunk near asks for, which are worked out again if one does.
    pub(crate) fn forget_far(&self, reaching: &dyn Fn((i32, i32)) -> bool) {
        self.cache.lock().unwrap_or_else(|poison| poison.into_inner()).retain(|&start, _| reaching(start));
    }

    pub fn new(skip_chance: i32, height_limit: i32) -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        let id = MADE.fetch_add(1, Ordering::Relaxed);
        Self { skip_chance, height_limit, cache: Mutex::new(HashMap::new()), id }
    }

    /// A start chunk's nodes, worked out outside the lock so threads carving at once don't wait
    /// on each other's starts; two that miss the same start both get the same nodes.
    fn nodes(&self, seed: u32, a: i32, b: i32, sx: i32, sz: i32) -> Arc<Vec<Node>> {
        // A chunk reads the 289 starts around it for each carver and its neighbours read nearly
        // the same ones, so a thread keeps those it read last and takes the lock for the rest.
        let slot = ((sx & (NEAR_SIDE - 1)) * NEAR_SIDE + (sz & (NEAR_SIDE - 1))) as usize;
        let near = NEAR.with(|near| {
            let mut near = near.borrow_mut();
            let at = match near.iter().position(|(id, _)| *id == self.id) {
                Some(at) => at,
                None => {
                    if near.len() >= NEAR_CARVERS {
                        near.clear();
                    }
                    near.push((self.id, vec![None; (NEAR_SIDE * NEAR_SIDE) as usize]));
                    near.len() - 1
                }
            };
            match &near[at].1[slot] {
                Some((x, z, nodes)) if (*x, *z) == (sx, sz) => Ok(nodes.clone()),
                _ => Err(at),
            }
        });
        let at = match near {
            Ok(nodes) => return nodes,
            Err(at) => at,
        };
        let nodes = self.shared_nodes(seed, a, b, sx, sz);
        NEAR.with(|near| {
            if let Some((_, starts)) = near.borrow_mut().get_mut(at).filter(|(id, _)| *id == self.id) {
                starts[slot] = Some((sx, sz, nodes.clone()));
            }
        });
        nodes
    }

    fn shared_nodes(&self, seed: u32, a: i32, b: i32, sx: i32, sz: i32) -> Arc<Vec<Node>> {
        let lock = || self.cache.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(nodes) = lock().get(&(sx, sz)) {
            return nodes.clone();
        }
        let mut random = Mt::new(seed ^ a.wrapping_mul(sx).wrapping_add(b.wrapping_mul(sz)) as u32);
        let mut nodes = Vec::new();
        self.start(&mut random, sx, sz, &mut nodes);
        let nodes = Arc::new(nodes);
        let mut cache = lock();
        if cache.len() >= CACHE_LIMIT {
            cache.clear();
        }
        cache.entry((sx, sz)).or_insert(nodes).clone()
    }

    fn start(&self, random: &mut Mt, sx: i32, sz: i32, out: &mut Vec<Node>) {
        let inner = random.int_n(START_BOUND) + 1;
        let middle = random.int_n(inner) + 1;
        let count = random.int_n(middle);
        let skip = random.int_n(self.skip_chance);
        if !(count > 0 && skip == 0) {
            return;
        }
        for _ in 0..count {
            let z = (16 * sz + random.int_n(16)) as f32;
            let y = (random.int_n(self.height_limit) + 8) as f32;
            let x = (16 * sx + random.int_n(16)) as f32;
            let h_multiplier = range_draw(random, H_MULTIPLIER);
            let v_multiplier = range_draw(random, V_MULTIPLIER);
            let floor = range_draw(random, FLOOR);
            let start = Start { floor, h_multiplier, v_multiplier };

            let mut tunnels = 1;
            if random.int_n(ROOM_CHANCE) == 0 {
                room(random, [x, y, z], start, out);
                tunnels = random.int_n(ROOM_TUNNELS) + 1;
            }
            for _ in 0..tunnels {
                let f = random.float();
                let yaw = f * PI + f * PI;
                let g = random.float();
                let pitch = ((g + -0.5) + (g + -0.5)) * 0.125;
                let width = thickness(random);
                let length = LEGACY_LENGTH - random.int_n(28);
                tunnel(random, [x, y, z], width, yaw, pitch, 0, length, start, out);
            }
        }
    }

    /// Cuts every node that can reach chunk `(cx, cz)`.
    pub fn carve(
        &self,
        seed: i64,
        blocks: &CarveBlocks,
        chunk: &mut Chunk,
        aquifer: &mut Aquifer<'_>,
        cx: i32,
        cz: i32,
    ) {
        let low = seed as u32;
        let mut random = Mt::new(low);
        let a = (random.next_u32() >> 1) as i32 | 1;
        let b = (random.next_u32() >> 1) as i32 | 1;
        let (centre_x, centre_z) = ((16 * cx + 8) as f32, (16 * cz + 8) as f32);

        for sx in cx - 8..=cx + 8 {
            for sz in cz - 8..=cz + 8 {
                let nodes = self.nodes(low, a, b, sx, sz);
                for node in nodes.iter() {
                    let reach = (node.thickness + 2.0) + 16.0;
                    let remaining = node.length - node.step;
                    let (dx, dz) = (node.x - centre_x, node.z - centre_z);
                    let distance = (dx * dx + dz * dz) - (remaining * remaining) as f32;
                    if !(reach * reach >= distance) {
                        continue;
                    }
                    let span = (node.horizontal + node.horizontal) + 16.0;
                    let fx = floor(node.x) as f32;
                    if !(centre_x - span <= fx && fx <= centre_x + span) {
                        continue;
                    }
                    let fz = floor(node.z) as f32;
                    if !(centre_z - span <= fz && fz <= centre_z + span) {
                        continue;
                    }
                    self.carve_node(blocks, chunk, aquifer, cx, cz, node);
                }
            }
        }
    }

    fn carve_node(
        &self,
        blocks: &CarveBlocks,
        chunk: &mut Chunk,
        aquifer: &mut Aquifer<'_>,
        cx: i32,
        cz: i32,
        n: &Node,
    ) {
        let (bx, bz) = (16 * cx, 16 * cz);
        let min_x = (floor(n.x - n.horizontal) - bx - 1).max(0);
        let max_x = (floor(n.x + n.horizontal) - bx).min(15) + 1;
        let min_z = (floor(n.z - n.horizontal) - bz - 1).max(0);
        let max_z = (floor(n.z + n.horizontal) - bz).min(15) + 1;

        let top = (FILL_HEIGHT - 2).min(self.height_limit);
        let y_high = floor(n.vertical + n.y);
        let max_y = if top <= y_high { top } else { y_high.max(0) + 1 };
        let y_low = floor(n.y - n.vertical) - 1;
        let mut min_y = if y_low >= 2 { y_low } else { 1 };
        if y_low > max_y {
            min_y = max_y;
        }

        for x in min_x..max_x {
            let ex = (((x + bx) as f32 + 0.5) - n.x) / n.horizontal;
            let ex2 = ex * ex;
            for z in min_z..max_z {
                let ez = (((z + bz) as f32 + 0.5) - n.z) / n.horizontal;
                let ez2 = ez * ez;
                if !(ex2 + ez2 < 1.0) {
                    continue;
                }
                let mut y = max_y;
                while y > min_y {
                    let ey = (((y - 1) as f32 + 0.5) - n.y) / n.vertical;
                    if !(n.floor >= ey || (ey * ey + ex2) + ez2 >= 1.0) {
                        carve_block(
                            blocks,
                            chunk,
                            aquifer,
                            [x as usize, y as usize, z as usize],
                            bx,
                            bz,
                        );
                    }
                    y -= 1;
                }
            }
        }
    }
}

/// The large round room some starts open with.
fn room(random: &mut Mt, position: [f32; 3], start: Start, out: &mut Vec<Node>) {
    let f = random.float();
    let mut own = Mt::new(random.next_u32() >> 1);
    let width = f * 6.0 + 1.0;
    let y_scale = Y_SCALE[0] + (Y_SCALE[1] - Y_SCALE[0]) * own.float();
    let length = LEGACY_LENGTH - (own.next_u32() % 28) as i32;
    let s = sin(((length >> 1) as f32 * PI) / length as f32);
    let radius = s * (0.0 + width) + 1.5;
    let vertical = y_scale * radius;
    out.push(Node {
        x: position[0],
        y: position[1],
        z: position[2],
        horizontal: radius * start.h_multiplier,
        vertical: vertical * start.v_multiplier,
        floor: start.floor,
        step: length >> 1,
        length,
        thickness: width,
    });
}

#[allow(clippy::too_many_arguments)]
fn tunnel(
    parent: &mut Mt,
    position: [f32; 3],
    width: f32,
    mut yaw: f32,
    mut pitch: f32,
    start_step: i32,
    length: i32,
    start: Start,
    out: &mut Vec<Node>,
) {
    let [mut x, mut y, mut z] = position;
    let mut random = Mt::new(parent.next_u32() >> 1);
    let m = &mut random;
    let total = if length <= 0 { LEGACY_LENGTH - (m.next_u32() % 28) as i32 } else { length };
    let mut split = 0;
    if length != 1 {
        split = (m.next_u32() % (total >> 1) as u32) as i32;
    }
    let damp = if m.next_u32().is_multiple_of(STEEP_CHANCE) { DAMP_STEEP } else { DAMP };
    if total <= start_step {
        return;
    }
    split += total >> 2;

    let (mut pitch_turn, mut yaw_turn) = (0.0f32, 0.0f32);
    for i in start_step..total {
        let s = sin(i as f32 * PI / total as f32);
        let (cos_pitch, sin_pitch) = (cos(pitch), sin(pitch));
        x += cos(yaw) * cos_pitch;
        y += sin_pitch;
        z += sin(yaw) * cos_pitch;
        pitch *= damp;

        let (u1, u2, u3) = (m.float(), m.float(), m.float());
        let (u4, u5, u6) = (m.float(), m.float(), m.float());
        let radius = s * (0.0 + width) + 1.5;
        pitch += pitch_turn * 0.1;
        yaw += yaw_turn * 0.1;
        let add_pitch = (u3 * (u1 - u2)) * 2.0;
        let add_yaw = (u6 * (u4 - u5)) * 4.0;

        if width > 1.0 && split == i {
            let here = [x, y, z];
            let t = branch_thickness(m);
            tunnel(m, here, t, yaw + -1.570_796_4, pitch / 3.0, split, total, start, out);
            let t = branch_thickness(m);
            tunnel(m, here, t, yaw + 1.570_796_4, pitch / 3.0, split, total, start, out);
            return;
        }
        if !m.next_u32().is_multiple_of(SKIP_STEP) {
            out.push(Node {
                x,
                y,
                z,
                horizontal: radius,
                vertical: 1.0 * radius,
                floor: start.floor,
                step: i,
                length: total,
                thickness: width,
            });
        }
        pitch_turn = pitch_turn * PITCH_DECAY + add_pitch;
        yaw_turn = yaw_turn * YAW_DECAY + add_yaw;
    }
}

fn carve_block(
    blocks: &CarveBlocks,
    chunk: &mut Chunk,
    aquifer: &mut Aquifer<'_>,
    position: [usize; 3],
    bx: i32,
    bz: i32,
) {
    let [x, local, z] = position;
    let y = local as i32;
    let block = chunk.local(x, y, z);
    if !blocks.carvable.contains(&block) {
        return;
    }
    let sand = |offset| blocks.sand_family(chunk.local(x, y + offset, z));
    if y <= FILL_HEIGHT - 3 && sand(1) && sand(2) && sand(3) {
        chunk.put(x, y + 1, z, blocks.sandstone);
    }

    let world_y = y + MIN_Y;
    let (wx, wz) = (bx + x as i32, bz + z as i32);
    let sample = aquifer.sample(wx, world_y, wz);
    if !(sample.density > 0.0) {
        let fill = match () {
            () if world_y >= sample.level => blocks.air,
            () if sample.lava => blocks.lava,
            () => blocks.water,
        };
        if fill != blocks.air && aquifer.needs_tick(wx, world_y, wz, &sample) {
            chunk.ticks.push([wx, world_y, wz]);
        }
        chunk.put(x, y, z, fill);
    }
    if (block == blocks.grass || block == blocks.mycelium) && y > 0 {
        let below = chunk.local(x, y - 1, z);
        if below == blocks.dirt || below == blocks.coarse_dirt {
            chunk.put(x, y - 1, z, block);
        }
    }
}
