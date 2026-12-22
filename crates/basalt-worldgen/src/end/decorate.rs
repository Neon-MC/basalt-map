//! The decoration, TheEndGenerator postProcess (sub_5420370), run from each origin chunk over
//! the 3 by 3 chunks around it with the origin's population random: the obsidian pillars whose
//! square starts in the origin, then, more than 64 chunks out, small floating islands over the
//! void and, on high ground, chorus plants and, one origin in 700, an end gateway. The End has
//! no biome feature rules.

use crate::timing::{Stage as Timer, time};
use std::sync::Arc;

use serde_json::Value;

use super::terrain::OUTER_CHUNKS2;
use super::{End, EndChunk, HEIGHT, WRITE_CACHE, look};
use crate::blocks::Registry;
use crate::overworld::feature::{BlockEntity, EntityKind, population_seed};
use crate::rand::Mt;

const SIZE: i32 = 48;
const CELLS: usize = (SIZE * SIZE * HEIGHT) as usize;

/// The obsidian pillars, on a circle of radius 42.
pub(super) const SPIKES: usize = 10;
const SPIKE_RING: f32 = 42.0;
/// The lowest height cleared around a pillar, and how far above its top the clearing reaches.
const CLEAR_FROM: i32 = 66;
const CLEAR_ABOVE: i32 = 10;
/// The cage's half width around a guarded pillar's top, and its lid's layer above three of
/// ring.
const CAGE_REACH: i32 = 2;
const CAGE_LID: i32 = 3;

/// A small island grows, one origin in 14, where the island height is below -20, 55 to 70
/// high; one in four of those has a second.
const SMALL_ISLAND_BELOW: f32 = -20.0;
const SMALL_ISLAND_CHANCE: u32 = 14;
const SMALL_ISLAND_Y: i32 = 55;
/// The island height above which chorus and gateways grow.
const HIGH_GROUND: f32 = 40.0;
const CHORUS_TRIES: u32 = 5;
/// How far a chorus plant's branches reach from its root, and the deepest branch level that
/// branches again.
const CHORUS_SPREAD: i32 = 8;
const CHORUS_DEPTH: i32 = 3;
const GATEWAY_CHANCE: u32 = 700;
const GATEWAY_RISE: i32 = 3;
const GATEWAY_RISE_RANGE: u32 = 7;
/// The End's default exit, which BDS gives a new gateway before it first ticks.
const GATEWAY_EXIT: [i32; 3] = [100, 50, 0];

/// The four sides, north, east, south, west: BDS's order for chorus branches (byte_1ADA5C1).
const SIDES: [[i32; 2]; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];

/// One of the ten obsidian pillars around the main island.
#[derive(Debug, Clone, Copy)]
pub(super) struct Spike {
    pub x: i32,
    pub z: i32,
    radius: i32,
    pub height: i32,
    /// Guarded pillars have an iron-bar cage on top.
    guarded: bool,
}

/// The blocks the decoration and the exit portal place.
pub(super) struct Blocks {
    obsidian: u16,
    chorus_plant: u16,
    /// The chorus plant by the sides it joins: bit 0 down, 1 up, 2 north, 3 south, 4 west,
    /// 5 east.
    chorus_joins: [u16; 64],
    /// The dead flower that ends a branch.
    chorus_flower: u16,
    /// Bedrock that burns forever.
    pub bedrock: u16,
    gateway: u16,
    pub end_portal: u16,
    /// Iron bars by the sides they join, bit i for `SIDES[i]`.
    iron_bars: [u16; 16],
    /// Item frames by facing_direction.
    pub frames: [u16; 6],
    /// The exit portal's torches, north, east, south and west of its pillar.
    pub torches: [u16; 4],
}

impl Blocks {
    pub fn load(registry: &Registry) -> Result<Self, String> {
        let get = |name: &str| look(registry, name, &[]);
        let mut iron_bars = [0; 16];
        for (join, bars) in iron_bars.iter_mut().enumerate() {
            let props: Vec<(&str, Value)> = ["north", "east", "south", "west"]
                .iter()
                .enumerate()
                .map(|(i, side)| (connection(side), Value::from(join >> i & 1 == 1)))
                .collect();
            *bars = look(registry, "minecraft:iron_bars", &props)?;
        }
        let mut frames = [0; 6];
        for (facing, frame) in frames.iter_mut().enumerate() {
            *frame = look(
                registry,
                "minecraft:frame",
                &[("facing_direction", Value::from(facing as i32))],
            )?;
        }
        // A torch names the side it hangs from: the pillar's.
        let mut torches = [0; 4];
        for (torch, toward) in torches.iter_mut().zip(["south", "west", "north", "east"]) {
            *torch = look(
                registry,
                "minecraft:torch",
                &[("torch_facing_direction", Value::from(toward))],
            )?;
        }
        Ok(Self {
            obsidian: get("minecraft:obsidian")?,
            chorus_plant: get("minecraft:chorus_plant")?,
            chorus_joins: chorus_joins(registry)?,
            chorus_flower: look(registry, "minecraft:chorus_flower", &[("age", Value::from(5))])?,
            bedrock: look(registry, "minecraft:bedrock", &[("infiniburn_bit", Value::from(true))])?,
            gateway: get("minecraft:end_gateway")?,
            end_portal: get("minecraft:end_portal")?,
            iron_bars,
            frames,
            torches,
        })
    }
}

impl Blocks {
    /// Any chorus plant or the dead flower.
    fn chorus(&self, block: u16) -> bool {
        block == self.chorus_flower
            || block == self.chorus_plant
            || self.chorus_joins.contains(&block)
    }
}

fn chorus_joins(registry: &Registry) -> Result<[u16; 64], String> {
    let mut out = [0; 64];
    let sides = ["down", "up", "north", "south", "west", "east"];
    for (mask, plant) in out.iter_mut().enumerate() {
        let props: Vec<(String, Value)> = sides
            .iter()
            .enumerate()
            .map(|(i, side)| {
                (format!("minecraft:connection_{side}"), Value::from(mask >> i & 1 == 1))
            })
            .collect();
        let props: Vec<(&str, Value)> =
            props.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
        *plant = look(registry, "minecraft:chorus_plant", &props)?;
    }
    Ok(out)
}

fn connection(side: &str) -> &'static str {
    match side {
        "north" => "minecraft:connection_north",
        "east" => "minecraft:connection_east",
        "south" => "minecraft:connection_south",
        _ => "minecraft:connection_west",
    }
}

/// The pillars of a seed (sub_497D900): ten spots on the circle, each given a size from 0 to 9
/// in an order shuffled from the world seed. Size s has radius s / 3 + 2 and height 3s + 76;
/// sizes 1 and 2 are guarded.
pub(super) fn spikes(seed: i64) -> [Spike; SPIKES] {
    let mut random = Mt::new(seed as u32);
    let mut sizes: [i32; SPIKES] = std::array::from_fn(|i| i as i32);
    // BDS swaps forward: entry i trades with one of entries 0..=i.
    for i in 1..SPIKES as u32 {
        let j = random.next_u32() % (i + 1);
        sizes.swap(i as usize, j as usize);
    }
    std::array::from_fn(|i| {
        // The angle steps by 2pi / 10 from -pi, in BDS's f32 constants, through the sine table.
        let a = i as f32 * 0.31415927 + -3.1415927;
        let t = (a + a) * 10430.378;
        let sin = table(t as i32 as u16);
        let cos = table((t + 16384.0) as i32 as u16);
        let size = sizes[i];
        Spike {
            x: (cos * SPIKE_RING) as i32,
            z: (sin * SPIKE_RING) as i32,
            radius: size / 3 + 2,
            height: 3 * size + 76,
            guarded: size == 1 || size == 2,
        }
    })
}

/// Entry i of BDS's 65536-entry sine table.
fn table(i: u16) -> f32 {
    (f64::from(i) * (2.0 * std::f64::consts::PI / 65536.0)).sin() as f32
}

/// What one origin's features read and write: the undecorated terrain of the 3 by 3 chunks
/// around it, loaded the first time a feature asks, and its placements.
pub(super) struct Region {
    x0: i32,
    z0: i32,
    loaded: bool,
    blocks: Vec<u16>,
    air: u16,
    /// The placements in each of the 3 by 3 chunks, in order: the chunk index and the state.
    slots: [Vec<(u32, u16)>; 9],
    entities: Vec<BlockEntity>,
}

impl Region {
    fn new(air: u16) -> Self {
        let blocks = vec![air; CELLS];
        Self {
            x0: 0,
            z0: 0,
            loaded: false,
            blocks,
            air,
            slots: Default::default(),
            entities: Vec::new(),
        }
    }

    fn index(&self, x: i32, y: i32, z: i32) -> Option<usize> {
        let (lx, lz) = (x - self.x0, z - self.z0);
        if !(0..SIZE).contains(&lx) || !(0..SIZE).contains(&lz) || !(0..HEIGHT).contains(&y) {
            return None;
        }
        Some(((y * SIZE + lz) * SIZE + lx) as usize)
    }
}

/// A region and where its terrain comes from.
struct View<'a> {
    e: &'a End,
    r: &'a mut Region,
    ox: i32,
    oz: i32,
    /// The stems of the chorus plant growing, to join once it's done.
    chorus: Vec<[i32; 3]>,
}

impl View<'_> {
    fn load(&mut self) {
        if self.r.loaded {
            return;
        }
        self.r.loaded = true;
        for cx in 0..3 {
            for cz in 0..3 {
                let c = self.e.staged(self.ox - 1 + cx, self.oz - 1 + cz, phase(self.ox, self.oz));
                for y in 0..HEIGHT as usize {
                    for z in 0..16 {
                        let row = (y * SIZE as usize + cz as usize * 16 + z) * SIZE as usize
                            + cx as usize * 16;
                        let from = y << 8 | z << 4;
                        self.r.blocks[row..row + 16].copy_from_slice(&c[from..from + 16]);
                    }
                }
            }
        }
    }

    /// The block at a world position; air outside the region and the height.
    fn at(&mut self, x: i32, y: i32, z: i32) -> u16 {
        let Some(i) = self.r.index(x, y, z) else { return self.r.air };
        self.load();
        self.r.blocks[i]
    }

    /// Places a block; dropped outside the region and the height.
    fn set(&mut self, x: i32, y: i32, z: i32, block: u16) {
        let Some(i) = self.r.index(x, y, z) else { return };
        self.load();
        self.r.blocks[i] = block;
        let (lx, lz) = (x - self.r.x0, z - self.r.z0);
        let slot = ((lx >> 4) * 3 + (lz >> 4)) as usize;
        self.r.slots[slot]
            .push(((y as u32) << 8 | ((lz & 15) as u32) << 4 | (lx & 15) as u32, block));
    }

    /// The column's height map: one above its highest block that stops light, 0 for none.
    /// Chorus lets light through.
    fn height(&mut self, x: i32, z: i32) -> i32 {
        // As BDS's LevelChunk height map (+3144) reads at every chorus and gateway height a gdb
        // probe logged over seed 12345's chunks 115..119 24..28, with the earlier phases'
        // chorus in place.
        let b = &self.e.blocks;
        for y in (0..HEIGHT).rev() {
            let block = self.at(x, y, z);
            if block != self.r.air && !b.chorus(block) {
                return y + 1;
            }
        }
        0
    }
}

/// The origins of a phase whose 3 x 3 view holds a chunk, with the chunk's slot in each.
fn origins(chunk_x: i32, chunk_z: i32, p: usize) -> impl Iterator<Item = (i32, i32, usize)> {
    (chunk_x - 1..=chunk_x + 1)
        .flat_map(move |ox| (chunk_z - 1..=chunk_z + 1).map(move |oz| (ox, oz)))
        .filter(move |&(ox, oz)| phase(ox, oz) == p)
        .map(move |(ox, oz)| (ox, oz, ((chunk_x - ox + 1) * 3 + (chunk_z - oz + 1)) as usize))
}

/// Everything one origin places, for the 3 by 3 chunks around it.
pub(super) struct Writes {
    slots: [Vec<(u32, u16)>; 9],
    entities: Vec<BlockEntity>,
}

/// BDS decorates chunks in four phases by the parity of their coordinates, as in the
/// overworld: x even and z even first, then x odd and z even, both odd, and x even and z odd.
/// Each origin sees what the earlier phases placed: seed 12345's origin 117 25 grows its chorus
/// around the one origin 117 24 grew, as BDS's does whatever order chunks load in.
fn phase(x: i32, z: i32) -> usize {
    match (x & 1, z & 1) {
        (0, 0) => 0,
        (1, 0) => 1,
        (1, 1) => 2,
        _ => 3,
    }
}

impl Writes {
    fn apply_blocks(&self, slot: usize, blocks: &mut [u16]) {
        for &(i, block) in &self.slots[slot] {
            blocks[i as usize] = block;
        }
    }

    fn apply(&self, slot: usize, chunk: &mut EndChunk, cx: i32, cz: i32) {
        self.apply_blocks(slot, &mut chunk.blocks);
        for e in &self.entities {
            if e.position[0] >> 4 == cx && e.position[2] >> 4 == cz {
                chunk.entities.push(e.clone());
            }
        }
    }
}

impl End {
    /// Applies the placements of the nine origins around a chunk.
    pub(super) fn decorate_with(&self, chunk_x: i32, chunk_z: i32, chunk: &mut EndChunk) {
        for p in 0..4 {
            for (ox, oz, slot) in origins(chunk_x, chunk_z, p) {
                self.origin_writes(ox, oz).apply(slot, chunk, chunk_x, chunk_z);
            }
        }
    }

    /// A chunk's blocks once the origins of the phases below `phases` decorated it.
    fn staged(&self, chunk_x: i32, chunk_z: i32, phases: usize) -> Arc<Vec<u16>> {
        if phases == 0 {
            return Arc::new(self.terrain(chunk_x, chunk_z).blocks.clone());
        }
        self.stages[phases - 1].get((chunk_x, chunk_z), WRITE_CACHE, || {
            let mut blocks = Vec::clone(&self.staged(chunk_x, chunk_z, phases - 1));
            for (ox, oz, slot) in origins(chunk_x, chunk_z, phases - 1) {
                self.origin_writes(ox, oz).apply_blocks(slot, &mut blocks);
            }
            blocks
        })
    }

    fn origin_writes(&self, ox: i32, oz: i32) -> Arc<Writes> {
        self.writes.get((ox, oz), WRITE_CACHE, || {
            let pooled = self.regions.lock().unwrap_or_else(|p| p.into_inner()).pop();
            let mut r = pooled.unwrap_or_else(|| Region::new(self.air));
            r.x0 = (ox - 1) * 16;
            r.z0 = (oz - 1) * 16;
            r.loaded = false;
            for slot in &mut r.slots {
                slot.clear();
            }
            r.entities.clear();
            let mut view = View { e: self, r: &mut r, ox, oz, chorus: Vec::new() };
            let timed = time(Timer::Features);
            self.decorate(&mut view, ox, oz);
            drop(timed);
            let writes = Writes {
                slots: std::mem::take(&mut r.slots),
                entities: std::mem::take(&mut r.entities),
            };
            self.regions.lock().unwrap_or_else(|p| p.into_inner()).push(r);
            writes
        })
    }

    fn decorate(&self, v: &mut View<'_>, ox: i32, oz: i32) {
        let mut random = Mt::new(population_seed(self.seed, ox, oz));
        // One draw comes before the islands: BDS's postProcess (sub_5420370) runs the
        // generator's feature-rule passes (vtable slot 56, sub_541DCC0) with this random first.
        // Every outer origin compared with a BDS world matches with it and none without.
        random.next_u32();
        for s in &self.spikes {
            if (s.x - s.radius) & !15 == ox * 16 && (s.z - s.radius) & !15 == oz * 16 {
                self.spike(v, s);
            }
        }
        if i64::from(ox) * i64::from(ox) + i64::from(oz) * i64::from(oz) <= OUTER_CHUNKS2 {
            return;
        }
        let (x0, z0) = (ox * 16, oz * 16);
        let h = self.chunk_island_height(ox, oz);
        if h < SMALL_ISLAND_BELOW && random.next_u32().is_multiple_of(SMALL_ISLAND_CHANCE) {
            let x = (random.next_u32() & 15) as i32 + x0 + 8;
            let y = (random.next_u32() & 15) as i32 + SMALL_ISLAND_Y;
            let z = (random.next_u32() & 15) as i32 + z0 + 8;
            self.small_island(v, x, y, z, &mut random);
            if random.next_u32() & 3 == 0 {
                self.small_island(v, x, y, z, &mut random);
            }
        }
        if h <= HIGH_GROUND {
            return;
        }
        let b = &self.blocks;
        for _ in 0..random.next_u32() % CHORUS_TRIES {
            let x = (x0 | 8) + (random.next_u32() & 15) as i32;
            let z = (z0 | 8) + (random.next_u32() & 15) as i32;
            let y = v.height(x, z);
            if y <= 0 || v.at(x, y, z) != self.air || v.at(x, y - 1, z) != self.end_stone {
                continue;
            }
            v.set(x, y, z, b.chorus_plant);
            v.chorus.push([x, y, z]);
            self.grow_chorus(v, [x, y, z], [x, z], &mut random, 0);
            self.join_chorus(v);
        }
        if random.next_u32().is_multiple_of(GATEWAY_CHANCE) {
            let x = (random.next_u32() & 15) as i32 + x0 + 8;
            let z = (random.next_u32() & 15) as i32 + z0 + 8;
            let y = v.height(x, z);
            if y > 0 {
                // BDS skips a gateway when a chunk under its frame's corners is past state 10
                // (LevelChunk+184); those chunks are in this origin's view, so none has finished
                // decorating yet, and the states a gdb probe read there were 5 and 6.
                let y = y + GATEWAY_RISE + (random.next_u32() % GATEWAY_RISE_RANGE) as i32;
                self.gateway(v, x, y, z);
            }
        }
    }

    /// A pillar (sub_49C44B0): an obsidian disk from the bottom up to its height, the square
    /// around it cleared from y 66 to 10 above the top, and a guarded one's cage.
    fn spike(&self, v: &mut View<'_>, s: &Spike) {
        let top = s.height + CLEAR_ABOVE;
        for x in s.x - s.radius..=s.x + s.radius {
            for y in top.min(0)..=top.max(0) {
                for z in s.z - s.radius..=s.z + s.radius {
                    let (dx, dz) = (x - s.x, z - s.z);
                    if dx * dx + dz * dz <= s.radius * s.radius + 1 && y < s.height {
                        v.set(x, y, z, self.blocks.obsidian);
                    } else if y >= CLEAR_FROM {
                        v.set(x, y, z, self.air);
                    }
                }
            }
        }
        if !s.guarded {
            return;
        }
        // The ring around the top three layers, then a full lid. Each bar joins the bars beside
        // it: BDS sets the joins once the cage stands, with only air around it.
        for dx in -CAGE_REACH..=CAGE_REACH {
            for dz in -CAGE_REACH..=CAGE_REACH {
                for dy in 0..=CAGE_LID {
                    if !cage_bar(dx, dy, dz) {
                        continue;
                    }
                    let mut join = 0;
                    for (i, [sx, sz]) in SIDES.iter().enumerate() {
                        if cage_bar(dx + sx, dy, dz + sz) {
                            join |= 1 << i;
                        }
                    }
                    v.set(s.x + dx, s.height + dy, s.z + dz, self.blocks.iron_bars[join]);
                }
            }
        }
    }

    /// A small floating island (EndIslandFeature, sub_D40FBF0): end stone disks, each smaller
    /// than the one above.
    fn small_island(&self, v: &mut View<'_>, x: i32, y: i32, z: i32, random: &mut Mt) {
        let mut rad = random.int_n(3) as f32 + 4.0;
        let mut dy = 0;
        while rad > 0.5 {
            let (lo, hi) = ((-rad).floor() as i32, rad.ceil() as i32);
            let limit = (rad + 1.0) * (rad + 1.0);
            for dx in lo..=hi {
                for dz in lo..=hi {
                    if limit >= (dx * dx + dz * dz) as f32 {
                        v.set(x + dx, y + dy, z + dz, self.end_stone);
                    }
                }
            }
            rad -= random.int_n(2) as f32 + 0.5;
            dy -= 1;
        }
    }

    /// A chorus plant growing up from a block (sub_C5B70C0): a stem, then up to four side
    /// branches that grow the same way, within 8 blocks of the root and four levels deep; a
    /// stem that branches nowhere ends in a dead flower, one whose side is blocked stops
    /// without.
    fn grow_chorus(
        &self,
        v: &mut View<'_>,
        [x, y, z]: [i32; 3],
        root: [i32; 2],
        random: &mut Mt,
        depth: i32,
    ) {
        let plant = self.blocks.chorus_plant;
        let mut h = random.int_n(4) + 1;
        if depth == 0 {
            h += 1;
        }
        for i in 1..=h {
            if !self.sides_clear(v, x, y + i, z, None) {
                return;
            }
            v.set(x, y + i, z, plant);
            v.chorus.push([x, y + i, z]);
        }
        let mut placed = false;
        if depth <= CHORUS_DEPTH {
            let mut n = random.int_n(4);
            if depth == 0 {
                n += 1;
            }
            for _ in 0..n {
                let d = random.int_n(4) as usize;
                let [sx, sz] = SIDES[d];
                let (bx, by, bz) = (x + sx, y + h, z + sz);
                if (bx - root[0]).abs() >= CHORUS_SPREAD
                    || (bz - root[1]).abs() >= CHORUS_SPREAD
                    || v.at(bx, by, bz) != self.air
                    || v.at(bx, by - 1, bz) != self.air
                    || !self.sides_clear(v, bx, by, bz, Some((d + 2) & 3))
                {
                    continue;
                }
                v.set(bx, by, bz, plant);
                v.chorus.push([bx, by, bz]);
                self.grow_chorus(v, [bx, by, bz], root, random, depth + 1);
                placed = true;
            }
        }
        if !placed {
            v.set(x, y + h, z, self.blocks.chorus_flower);
        }
    }

    /// Joins a grown chorus plant's stems to the stems and flowers beside them, as BDS's
    /// connection states have them.
    fn join_chorus(&self, v: &mut View<'_>) {
        let b = &self.blocks;
        let stems = std::mem::take(&mut v.chorus);
        for &[x, y, z] in &stems {
            // A stem that ended in a flower is one now.
            if v.at(x, y, z) == b.chorus_flower {
                continue;
            }
            let mut mask = 0;
            for (i, [dx, dy, dz]) in
                [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]]
                    .into_iter()
                    .enumerate()
            {
                if b.chorus(v.at(x + dx, y + dy, z + dz)) {
                    mask |= 1 << i;
                }
            }
            v.set(x, y, z, b.chorus_joins[mask]);
        }
    }

    /// Whether a block's four sides are air, but the side toward `except`.
    fn sides_clear(&self, v: &mut View<'_>, x: i32, y: i32, z: i32, except: Option<usize>) -> bool {
        (0..4).all(|d| Some(d) == except || v.at(x + SIDES[d][0], y, z + SIDES[d][1]) == self.air)
    }

    /// An end gateway (EndGatewayFeature, sub_D40F3A0) in a bedrock frame: the gateway in the
    /// middle, bedrock above and below it and around the layers next to it, air elsewhere in
    /// the 3 by 5 by 3 box.
    fn gateway(&self, v: &mut View<'_>, x: i32, y: i32, z: i32) {
        let b = &self.blocks;
        for dx in -1..=1 {
            for dy in -2..=2i32 {
                for dz in -1..=1 {
                    let block = if dx == 0 && dz == 0 && dy == 0 {
                        b.gateway
                    } else if dy == 0 {
                        self.air
                    } else if dx == 0 && dz == 0 && dy.abs() == 2
                        || (dx == 0 || dz == 0) && dy.abs() != 2
                    {
                        b.bedrock
                    } else {
                        self.air
                    };
                    v.set(x + dx, y + dy, z + dz, block);
                }
            }
        }
        if v.r.index(x, y, z).is_some() {
            let kind = EntityKind::EndGateway { exit: GATEWAY_EXIT };
            v.r.entities.push(BlockEntity { position: [x, y, z], kind });
        }
    }
}

/// Whether a guarded pillar's cage has a bar at an offset from the middle of the pillar's top.
fn cage_bar(dx: i32, dy: i32, dz: i32) -> bool {
    if dx.abs() > CAGE_REACH || dz.abs() > CAGE_REACH || !(0..=CAGE_LID).contains(&dy) {
        return false;
    }
    dy == CAGE_LID || dx.abs() == CAGE_REACH || dz.abs() == CAGE_REACH
}
