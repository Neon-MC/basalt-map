//! Mineshafts, written from Helix's overworld/mineshaft.go (BDS 1.26.52: placement test
//! sub_4E497D0, start sub_4E49990, piece factory sub_4E4A190, pieces sub_4E4AD40 to
//! sub_4E4F670). The layout is Java's MineshaftPieces with Bedrock's random and these
//! differences, all kept: the room's size draws z, y, x; a badlands room branches only half the
//! time; no piece is built in the deep dark; new worlds get no dirt room floor; the cobweb
//! spots, pillar reach (10 down, 20 up) and torch states are Bedrock's own.
//!
//! BDS builds a chunk's pieces with a Mersenne Twister seeded with the chunk's population seed,
//! and reads only that chunk's blocks except where noted.

use std::sync::Arc;

use super::{Structures, Target, Terrain, index};
use crate::blocks::Flag;
use crate::overworld::aquifer::preliminary_surface;
use crate::overworld::feature::{Building, BlockEntity, EntityKind};
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::rand::Mt;
use crate::structure::convert::Prop;
use crate::structure::{BlockBox, MobSpawn, population_seed};

/// How many chunks from its start a mineshaft reaches: a piece starts at most 80 blocks from
/// the start room's corner and runs up to 20 further.
pub(super) const REACH: i32 = 7;
const CHANCE: f32 = 0.004;
/// Areas of placement test answers kept.
const AREA_CACHE: usize = 1024;

/// The record of a spot a chest minecart may go: the server rolls it when the chunk's
/// structure mobs come in.
const CHEST_CART: &str = "minecraft:chest_minecart";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Room,
    Corridor,
    Crossing,
    Stairs,
}

/// Directions as the pieces take them: 0 south, 1 west, 2 north, 3 east.
const SOUTH: i32 = 0;
const WEST: i32 = 1;
const NORTH: i32 = 2;
const EAST: i32 = 3;
/// The orientation of pieces placed in world coordinates.
const NONE: i32 = -1;

#[derive(Debug, Clone)]
pub(super) struct MsPiece {
    kind: Kind,
    pub(super) bounds: BlockBox,
    orient: i32,
    /// A crossing's direction.
    dir: i32,
    depth: i32,
    rails: bool,
    spider: bool,
    /// A corridor's 5-block sections.
    sections: i32,
    two_floors: bool,
    /// A room's openings to its children.
    entrances: Vec<BlockBox>,
}

impl MsPiece {
    fn new(kind: Kind, bounds: BlockBox, orient: i32, depth: i32) -> Self {
        Self {
            kind,
            bounds,
            orient,
            dir: 0,
            depth,
            rails: false,
            spider: false,
            sections: 0,
            two_floors: false,
            entrances: Vec::new(),
        }
    }

    /// Piece coordinates in the world.
    fn world(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        let b = self.bounds;
        match self.orient {
            0 => [b.min[0] + x, b.min[1] + y, b.min[2] + z],
            1 => [b.max[0] - z, b.min[1] + y, b.min[2] + x],
            2 => [b.min[0] + x, b.min[1] + y, b.max[2] - z],
            3 => [b.min[0] + z, b.min[1] + y, b.min[2] + x],
            _ => [x, y, z],
        }
    }
}

pub(super) struct Mineshaft {
    pub(super) pieces: Vec<MsPiece>,
    pub(super) bounds: BlockBox,
    mesa: bool,
    start: (i32, i32),
}

/// A spider corridor: its mineshaft's start chunk and its piece index.
pub(super) type Corridor = ((i32, i32), usize);

fn boxed(a: [i32; 3], b: [i32; 3]) -> BlockBox {
    BlockBox::new(a, b)
}

/// nextBoolean: bit 27 of the output.
fn next_bool(random: &mut Mt) -> bool {
    random.next_u32() >> 27 & 1 != 0
}

struct Layout<'a> {
    pieces: &'a mut Vec<MsPiece>,
    mesa: bool,
}

impl Layout<'_> {
    fn collides(&self, b: &BlockBox) -> bool {
        self.pieces.iter().any(|p| p.bounds.intersects(b))
    }

    /// The factory: a crossing (20%), stairs (10%) or a corridor heading `dir`, if it fits; it
    /// is added and grown at once. Its index, if one went in.
    fn piece(
        &mut self,
        random: &mut Mt,
        x: i32,
        y: i32,
        z: i32,
        dir: i32,
        depth: i32,
    ) -> Option<usize> {
        if depth > 8 {
            return None;
        }
        let start = self.pieces[0].bounds;
        if (x - start.min[0]).abs() > 80 || (z - start.min[2]).abs() > 80 {
            return None;
        }
        let n = random.int_n(100);
        let piece = if n >= 80 {
            let t = random.int_n(4);
            let mut b = match dir {
                0 => boxed([x - 1, y, z], [x + 3, y, z + 4]),
                1 => boxed([x - 4, y, z - 1], [x, y, z + 3]),
                2 => boxed([x - 1, y, z - 4], [x + 3, y, z]),
                _ => boxed([x, y, z - 1], [x + 4, y, z + 3]),
            };
            b.max[1] = if t == 0 { y + 6 } else { y + 2 };
            if self.collides(&b) {
                return None;
            }
            let mut p = MsPiece::new(Kind::Crossing, b, NONE, depth + 1);
            p.dir = dir;
            p.two_floors = t == 0;
            p
        } else if n < 70 {
            let mut found = None;
            let mut k = random.int_n(3) + 2;
            while k > 0 {
                let l = 5 * k;
                let b = match dir {
                    0 => boxed([x, y, z], [x + 2, y + 2, z + l - 1]),
                    1 => boxed([x + 1 - l, y, z], [x, y + 2, z + 2]),
                    2 => boxed([x, y, z + 1 - l], [x + 2, y + 2, z]),
                    _ => boxed([x, y, z], [x - 1 + l, y + 2, z + 2]),
                };
                if !self.collides(&b) {
                    found = Some(b);
                    break;
                }
                k -= 1;
            }
            let b = found?;
            let mut p = MsPiece::new(Kind::Corridor, b, dir, depth + 1);
            p.rails = random.int_n(3) == 0;
            p.spider = !p.rails && random.int_n(23) == 0;
            p.sections = if dir & !2 == 0 {
                (b.max[2] - b.min[2] + 1) / 5
            } else {
                (b.max[0] - b.min[0] + 1) / 5
            };
            p
        } else {
            let b = match dir {
                0 => boxed([x, y - 5, z], [x + 2, y + 2, z + 8]),
                1 => boxed([x - 8, y - 5, z], [x, y + 2, z + 2]),
                2 => boxed([x, y - 5, z - 8], [x + 2, y + 2, z]),
                _ => boxed([x, y - 5, z], [x + 8, y + 2, z + 2]),
            };
            if self.collides(&b) {
                return None;
            }
            MsPiece::new(Kind::Stairs, b, dir, depth + 1)
        };
        self.pieces.push(piece);
        let index = self.pieces.len() - 1;
        self.children(index, random);
        Some(index)
    }

    /// A piece out of side `dir` of a crossing.
    fn crossing_exit(&mut self, random: &mut Mt, b: BlockBox, dir: i32, depth: i32) {
        match dir {
            NORTH => self.piece(random, b.min[0] + 1, b.min[1], b.min[2] - 1, NORTH, depth),
            SOUTH => self.piece(random, b.min[0] + 1, b.min[1], b.max[2] + 1, SOUTH, depth),
            WEST => self.piece(random, b.min[0] - 1, b.min[1], b.min[2] + 1, WEST, depth),
            _ => self.piece(random, b.max[0] + 1, b.min[1], b.min[2] + 1, EAST, depth),
        };
    }

    /// Walks one side of a room `span` blocks long, placing a child every few blocks and
    /// recording the openings to it.
    fn room_side(
        &mut self,
        room: usize,
        random: &mut Mt,
        span: i32,
        y0: i32,
        ys: i32,
        at: impl Fn(&mut Self, &mut Mt, i32, i32) -> Option<BlockBox>,
    ) {
        let mut j = 0;
        while j < span {
            let k = random.int_n(span);
            if j + k + 3 > span {
                break;
            }
            j += k;
            let y = y0 + random.int_n(ys) + 1;
            if let Some(entrance) = at(self, random, j, y) {
                self.pieces[room].entrances.push(entrance);
            }
            j += 4;
        }
    }

    fn children(&mut self, index: usize, random: &mut Mt) {
        let p = self.pieces[index].clone();
        let b = p.bounds;
        let d = p.depth;
        match p.kind {
            Kind::Room => {
                let chance = if self.mesa { 0.5 } else { 1.0 };
                if random.float() > chance {
                    return;
                }
                let height = b.max[1] - b.min[1] + 1;
                let ys = if height < 6 { 1 } else { height.max(6) - 4 };
                let (xs, zs) = (b.max[0] - b.min[0] + 1, b.max[2] - b.min[2] + 1);
                let y0 = b.min[1];
                self.room_side(index, random, xs, y0, ys, |l, r, j, y| {
                    let c = l.piece(r, b.min[0] + j, y, b.min[2] - 1, 2, d)?;
                    let c = l.pieces[c].bounds;
                    Some(boxed([c.min[0], c.min[1], b.min[2]], [c.max[0], c.max[1], b.min[2] + 1]))
                });
                self.room_side(index, random, xs, y0, ys, |l, r, j, y| {
                    let c = l.piece(r, b.min[0] + j, y, b.max[2] + 1, 0, d)?;
                    let c = l.pieces[c].bounds;
                    Some(boxed([c.min[0], c.min[1], b.max[2] - 1], [c.max[0], c.max[1], b.max[2]]))
                });
                self.room_side(index, random, zs, y0, ys, |l, r, j, y| {
                    let c = l.piece(r, b.min[0] - 1, y, b.min[2] + j, 1, d)?;
                    let c = l.pieces[c].bounds;
                    Some(boxed([b.min[0], c.min[1], c.min[2]], [b.min[0] + 1, c.max[1], c.max[2]]))
                });
                self.room_side(index, random, zs, y0, ys, |l, r, j, y| {
                    let c = l.piece(r, b.max[0] + 1, y, b.min[2] + j, 3, d)?;
                    let c = l.pieces[c].bounds;
                    Some(boxed([b.max[0] - 1, c.min[1], c.min[2]], [b.max[0], c.max[1], c.max[2]]))
                });
            }
            Kind::Corridor => {
                let j = random.int_n(4);
                let y = b.min[1] - 1 + random.int_n(3);
                let (x0, z0, x1, z1) = (b.min[0], b.min[2], b.max[0], b.max[2]);
                let next = match (p.orient, j) {
                    (0, 0 | 1) => (x0, z1 + 1, 0),
                    (0, 2) => (x0 - 1, z1 - 3, 1),
                    (0, _) => (x1 + 1, z1 - 3, 3),
                    (1, 0 | 1) => (x0 - 1, z0, 1),
                    (1, 2) => (x0, z0 - 1, 2),
                    (1, _) => (x0, z1 + 1, 0),
                    (2, 0 | 1) => (x0, z0 - 1, 2),
                    (2, 2) => (x0 - 1, z0, 1),
                    (2, _) => (x1 + 1, z0, 3),
                    (_, 0 | 1) => (x1 + 1, z0, 3),
                    (_, 2) => (x1 - 3, z0 - 1, 2),
                    (_, _) => (x1 - 3, z1 + 1, 0),
                };
                self.piece(random, next.0, y, next.1, next.2, d);
                if d > 7 {
                    return;
                }
                if p.orient & !2 != 0 {
                    let mut k = x0 + 6;
                    while k <= x1 {
                        match random.int_n(5) {
                            1 => _ = self.piece(random, k - 3, b.min[1], z1 + 1, 0, d + 1),
                            0 => _ = self.piece(random, k - 3, b.min[1], z0 - 1, 2, d + 1),
                            _ => {}
                        }
                        k += 5;
                    }
                } else {
                    let mut k = z0 + 6;
                    while k <= z1 {
                        match random.int_n(5) {
                            1 => _ = self.piece(random, x1 + 1, b.min[1], k - 3, 3, d + 1),
                            0 => _ = self.piece(random, x0 - 1, b.min[1], k - 3, 1, d + 1),
                            _ => {}
                        }
                        k += 5;
                    }
                }
            }
            Kind::Crossing => {
                let exits = match p.dir {
                    0 => [SOUTH, WEST, EAST],
                    1 => [NORTH, SOUTH, WEST],
                    2 => [NORTH, WEST, EAST],
                    _ => [NORTH, SOUTH, EAST],
                };
                for exit in exits {
                    self.crossing_exit(random, b, exit, d);
                }
                if p.two_floors {
                    if next_bool(random) {
                        self.piece(random, b.min[0] + 1, b.min[1] + 4, b.min[2] - 1, 2, d);
                    }
                    if next_bool(random) {
                        self.piece(random, b.min[0] - 1, b.min[1] + 4, b.min[2] + 1, 1, d);
                    }
                    if next_bool(random) {
                        self.piece(random, b.max[0] + 1, b.min[1] + 4, b.min[2] + 1, 3, d);
                    }
                    if next_bool(random) {
                        self.piece(random, b.min[0] + 1, b.min[1] + 4, b.max[2] + 1, 0, d);
                    }
                }
            }
            Kind::Stairs => {
                let (x, z) = match p.orient {
                    0 => (b.min[0], b.max[2] + 1),
                    1 => (b.min[0] - 1, b.min[2]),
                    2 => (b.min[0], b.min[2] - 1),
                    _ => (b.max[0] + 1, b.min[2]),
                };
                self.piece(random, x, b.min[1], z, p.orient, d);
            }
        }
    }
}

/// The two multipliers of the placement test, drawn from the world seed.
pub(super) fn mix(seed: i64) -> [u32; 2] {
    let mut random = Mt::new(seed as u32);
    [random.next_u32() >> 1, random.next_u32() >> 1]
}

impl Structures {
    /// The placement test: a chance of 0.004 in every chunk, fewer within 80 chunks of the
    /// origin. The seed mixes the chunk in with XOR and multipliers that aren't made odd. The
    /// random goes on into the start.
    pub(super) fn mineshaft_random(&self, chunk_x: i32, chunk_z: i32) -> Option<Mt> {
        let s = self.seed as u32;
        let [a, b] = self.mineshaft_mix;
        let mut random =
            Mt::new(s ^ (chunk_x as u32).wrapping_mul(a) ^ (chunk_z as u32).wrapping_mul(b));
        random.next_u32();
        let f = random.float();
        let n = random.int_n(80);
        (f < CHANCE && n < chunk_x.abs().max(chunk_z.abs())).then_some(random)
    }

    /// The chunks of a 16 by 16 chunk area that pass the placement test, a bit each by
    /// `x * 16 + z` within the area. Most chunks have none, and each test costs a seeded random.
    fn mineshaft_starts(&self, area_x: i32, area_z: i32) -> Arc<[u64; 4]> {
        self.mineshaft_areas.get((area_x, area_z), AREA_CACHE, || {
            let mut bits = [0u64; 4];
            for i in 0..256 {
                let (x, z) = (area_x * 16 + (i >> 4), area_z * 16 + (i & 15));
                if self.mineshaft_random(x, z).is_some() {
                    bits[(i >> 6) as usize] |= 1 << (i & 63);
                }
            }
            bits
        })
    }

    /// The mineshaft starting in a chunk that passed the test, assembled once.
    fn mineshaft_at(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Arc<Option<Mineshaft>> {
        self.mineshafts.get((chunk_x, chunk_z), super::START_CACHE, || {
            let random = self.mineshaft_random(chunk_x, chunk_z).expect("a start");
            Some(self.build_mineshaft(t, chunk_x, chunk_z, random))
        })
    }

    /// The start: a room at y 50 and the pieces grown from it, then moved to its height.
    fn build_mineshaft(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        mut random: Mt,
    ) -> Mineshaft {
        // BDS's start (sub_4C4ACC0) tests the biome at y 0 of the chunk corner for the mesa tag.
        let mesa = self.biome_has(t.biome_at(chunk_x * 16, 0, chunk_z * 16), "mesa");
        let dz = random.int_n(6);
        let dy = random.int_n(6);
        let dx = random.int_n(6);
        let (x, z) = (chunk_x * 16, chunk_z * 16);
        let room = MsPiece::new(
            Kind::Room,
            boxed([x + 2, 50, z + 2], [x + 9 + dx, 54 + dy, z + 9 + dz]),
            NONE,
            0,
        );
        let mut pieces = vec![room];
        Layout { pieces: &mut pieces, mesa }.children(0, &mut random);
        let mut bounds = pieces.iter().skip(1).fold(pieces[0].bounds, |b, p| b.union(&p.bounds));
        let shift = if mesa {
            // BDS queries the height at the box middle's quart (sub_4C4ACC0, generator vfunc
            // +16) and draws from sea level up to it.
            let mut y = SEA_LEVEL;
            let mid_x = bounds.min[0] + (bounds.max[0] - bounds.min[0] + 1) / 2;
            let mid_z = bounds.min[2] + (bounds.max[2] - bounds.min[2] + 1) / 2;
            let h = preliminary_surface(&t.column(mid_x >> 2, mid_z >> 2));
            if y < h {
                y += random.int_n(h - y + 1);
            }
            y - (bounds.min[1] + (bounds.max[1] - bounds.min[1] + 1) / 2)
        } else {
            let mut top = bounds.max[1] - bounds.min[1] + MIN_Y + 2;
            let limit = SEA_LEVEL - 10;
            if limit > top {
                top += random.int_n(limit - top);
            }
            top - bounds.max[1]
        };
        bounds = bounds.raise(shift);
        for p in &mut pieces {
            p.bounds = p.bounds.raise(shift);
            for e in &mut p.entrances {
                *e = e.raise(shift);
            }
        }
        Mineshaft { pieces, bounds, mesa, start: (chunk_x, chunk_z) }
    }

    /// Calls `f` with every mineshaft whose box reaches a chunk.
    pub(super) fn mineshafts_near(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        mut f: impl FnMut(&Mineshaft),
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let (x0, z0, x1, z1) = (chunk_x - REACH, chunk_z - REACH, chunk_x + REACH, chunk_z + REACH);
        let areas_z: Vec<_> = ((z0 >> 4)..=(z1 >> 4)).collect();
        for sx in x0..=x1 {
            for &az in &areas_z {
                let bits = self.mineshaft_starts(sx >> 4, az);
                for sz in (az * 16).max(z0)..=(az * 16 + 15).min(z1) {
                    let i = (sx & 15) * 16 + (sz & 15);
                    if bits[(i >> 6) as usize] & 1 << (i & 63) == 0 {
                        continue;
                    }
                    let ms = self.mineshaft_at(t, sx, sz);
                    if let Some(ms) = ms.as_ref().as_ref().filter(|m| m.bounds.intersects(&chunk)) {
                        f(ms);
                    }
                }
            }
        }
    }

    /// Writes the pieces of nearby mineshafts that reach a chunk, giving the spider corridors
    /// whose spawner it places.
    pub(super) fn place_mineshafts(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) -> Vec<Corridor> {
        let mut placed = Vec::new();
        let mut random = None;
        self.mineshafts_near(t, chunk_x, chunk_z, |ms| {
            let r =
                random.get_or_insert_with(|| Mt::new(population_seed(self.seed, chunk_x, chunk_z)));
            let mut b = MsBuild::new(
                self,
                t,
                target.get(),
                chunk_x,
                chunk_z,
                std::mem::replace(r, Mt::new(0)),
                ms,
            );
            b.build();
            *r = b.random;
            placed.append(&mut b.placed);
        });
        placed
    }

    /// The spots a chunk's structure mob pass tries for a chest minecart, as records for the
    /// server. BDS runs the pass once a player comes near (sub_D87AEE0): every corridor of a
    /// mineshaft whose box reaches the chunk's box, which takes in the next chunk's first row
    /// each way, tries one at 2 0 5n+1 and one at 0 0 5n+3 of each section, with a 1 in 100
    /// draw from the level's random, on air over a block inside that box (sub_4C4D080,
    /// sub_D87EC60).
    pub(super) fn chest_cart_spots(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let (x0, z0) = (chunk_x * 16, chunk_z * 16);
        let reach = BlockBox::new([x0, MIN_Y + 1, z0], [x0 + 16, MAX_Y, z0 + 16]);
        let mut starts = Vec::new();
        let mut spots = Vec::new();
        for (cx, cz) in [(0, 0), (1, 0), (0, 1), (1, 1)].map(|(a, b)| (chunk_x + a, chunk_z + b)) {
            self.mineshafts_near(t, cx, cz, |ms| {
                if starts.contains(&ms.start) || !ms.bounds.intersects(&reach) {
                    return;
                }
                starts.push(ms.start);
                for p in ms.pieces.iter().filter(|p| p.kind == Kind::Corridor) {
                    for n in 0..p.sections {
                        for [x, z] in [[2, 5 * n + 1], [0, 5 * n + 3]] {
                            let w = p.world(x, 0, z);
                            if reach.contains(w) {
                                spots.push(w);
                            }
                        }
                    }
                }
            });
        }
        if spots.is_empty() {
            return;
        }
        let mobs = &mut target.get().mobs;
        for w in spots {
            mobs.push(MobSpawn::at(w, CHEST_CART, "", "structure"));
        }
    }

    /// The spider corridors whose spawner a chunk places, from building it as far as its
    /// mineshafts.
    fn spawners_placed(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Arc<Vec<Corridor>> {
        self.spider_spawners.get((chunk_x, chunk_z), super::START_CACHE, || {
            let mut target = Target { raw: (t.raw)(chunk_x, chunk_z), out: None };
            self.place_data_jigsaws(t, chunk_x, chunk_z, &mut target);
            self.place_villages(t, chunk_x, chunk_z, &mut target);
            self.place_mineshafts(t, chunk_x, chunk_z, &mut target)
        })
    }

    /// Whether a spider corridor's spawner went into a chunk before this one. BDS remembers it
    /// on the piece, so a corridor gets one, in the first of its chunks to build that draws a
    /// spot inside itself; which that is follows the order chunks load, so chunks here go by x,
    /// then z, as one such order.
    fn spawner_before(
        &self,
        t: &Terrain<'_>,
        corridor: Corridor,
        b: &BlockBox,
        chunk: (i32, i32),
    ) -> bool {
        for cx in b.min[0] >> 4..=b.max[0] >> 4 {
            for cz in b.min[2] >> 4..=b.max[2] >> 4 {
                if (cx, cz) >= chunk {
                    return false;
                }
                if self.spawners_placed(t, cx, cz).contains(&corridor) {
                    return true;
                }
            }
        }
        false
    }
}

/// Building one mineshaft's pieces into one chunk.
struct MsBuild<'a> {
    s: &'a Structures,
    t: &'a Terrain<'a>,
    base: &'a mut Building,
    chunk: (i32, i32),
    bounds: BlockBox,
    random: Mt,
    ms: &'a Mineshaft,
    /// The spider corridors whose spawner this chunk placed.
    placed: Vec<Corridor>,
    /// The chunk's height map, built as it's read.
    heights: [Option<i32>; 256],
    log: u16,
    planks: u16,
    fence: u16,
    web: u16,
    rail: u16,
    chain: u16,
    spawner: u16,
}

/// The minecraft:torch_facing_direction BDS gives the two support torches, by orientation.
const TORCHES: [[&str; 2]; 4] =
    [["south", "north"], ["west", "east"], ["north", "south"], ["east", "west"]];

impl<'a> MsBuild<'a> {
    fn new(
        s: &'a Structures,
        t: &'a Terrain<'a>,
        base: &'a mut Building,
        chunk_x: i32,
        chunk_z: i32,
        random: Mt,
        ms: &'a Mineshaft,
    ) -> Self {
        let wood = if ms.mesa { "dark_oak" } else { "oak" };
        Self {
            s,
            t,
            base,
            chunk: (chunk_x, chunk_z),
            bounds: BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1),
            random,
            ms,
            placed: Vec::new(),
            heights: [None; 256],
            log: s.id(&format!("{wood}_log")),
            planks: s.id(&format!("{wood}_planks")),
            fence: s.id(&format!("{wood}_fence")),
            web: s.id("web"),
            rail: s.id("rail"),
            chain: s.id("iron_chain"),
            spawner: s.id("mob_spawner"),
        }
    }

    fn air(&self) -> u16 {
        self.s.world.air
    }

    /// A block; outside the chunk, the neighbour's terrain without structures.
    fn get(&self, [x, y, z]: [i32; 3]) -> u16 {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return self.air();
        }
        if (x >> 4, z >> 4) == self.chunk {
            return self.base.chunk.blocks[index([x, y, z])];
        }
        self.t.raw_block(x, y, z)
    }

    /// A piece's getBlock: air outside the chunk.
    fn box_get(&self, p: [i32; 3]) -> u16 {
        if self.bounds.contains(p) { self.base.chunk.blocks[index(p)] } else { self.air() }
    }

    fn set(&mut self, p: [i32; 3], block: u16) {
        if !self.bounds.contains(p) {
            return;
        }
        let i = index(p);
        if p[1] < MIN_Y + 5 && self.base.chunk.blocks[i] == self.s.world.bedrock {
            return;
        }
        self.base.chunk.blocks[i] = block;
        self.base.water[i] = false;
    }

    /// The height map: one above the highest fully opaque block. Columns outside the chunk use
    /// the neighbour's terrain.
    fn height(&mut self, x: i32, z: i32) -> i32 {
        let opaque = |b: u16| b != self.s.world.air && self.s.registry.light_dampening(b) >= 15;
        if (x >> 4, z >> 4) != self.chunk {
            let top = (MIN_Y..MAX_Y).rev().find(|&y| opaque(self.get([x, y, z])));
            return top.map_or(MIN_Y, |y| y + 1);
        }
        let i = ((z & 15) << 4 | (x & 15)) as usize;
        if let Some(h) = self.heights[i] {
            return h;
        }
        let top = (MIN_Y..MAX_Y).rev().find(|&y| opaque(self.base.chunk.blocks[index([x, y, z])]));
        let h = top.map_or(MIN_Y, |y| y + 1);
        self.heights[i] = Some(h);
        h
    }

    /// Whether a block is under the height map (Java's isInterior).
    fn below(&mut self, [x, y, z]: [i32; 3]) -> bool {
        if y >= MAX_Y {
            return false;
        }
        y < MIN_Y || y < self.height(x, z)
    }

    /// placeBlock: inside the chunk, and never over the mineshaft's own wood, chain or bedrock.
    fn place(&mut self, p: &MsPiece, block: u16, x: i32, y: i32, z: i32) {
        let w = p.world(x, y, z);
        if !self.bounds.contains(w) {
            return;
        }
        let current = self.base.chunk.blocks[index(w)];
        if [self.log, self.planks, self.fence, self.chain, self.s.world.bedrock].contains(&current)
        {
            return;
        }
        self.set(w, block);
    }

    /// generateBox: `edge` on the box's faces, `inner` inside.
    fn fill(&mut self, p: &MsPiece, from: [i32; 3], to: [i32; 3], edge: u16, inner: u16) {
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    let face = y == from[1]
                        || y == to[1]
                        || x == from[0]
                        || x == to[0]
                        || z == from[2]
                        || z == to[2];
                    self.place(p, if face { edge } else { inner }, x, y, z);
                }
            }
        }
    }

    fn air_box(&mut self, p: &MsPiece, from: [i32; 3], to: [i32; 3]) {
        let air = self.air();
        self.fill(p, from, to, air, air);
    }

    /// generateMaybeBox: a float for every block; at or under `chance` it's placed (with
    /// `interior`, only under the height map one block up).
    fn maybe_fill(
        &mut self,
        p: &MsPiece,
        chance: f32,
        from: [i32; 3],
        to: [i32; 3],
        edge: u16,
        inner: u16,
        interior: bool,
    ) {
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    if self.random.float() > chance {
                        continue;
                    }
                    if interior && !self.below(p.world(x, y + 1, z)) {
                        continue;
                    }
                    let face = y == from[1]
                        || y == to[1]
                        || x == from[0]
                        || x == to[0]
                        || z == from[2]
                        || z == to[2];
                    self.place(p, if face { edge } else { inner }, x, y, z);
                }
            }
        }
    }

    /// The skip test: liquid on the faces of the piece's box (grown by one, cut to the chunk),
    /// or the deep dark at its middle.
    fn touches_liquid(&self, p: &MsPiece) -> bool {
        let (b, c) = (p.bounds, self.bounds);
        let lo = [0, 1, 2].map(|i| (b.min[i] - 1).max(c.min[i]));
        let hi = [0, 1, 2].map(|i| (b.max[i] + 1).min(c.max[i]));
        let mid = [0, 1, 2].map(|i| (lo[i] + hi[i]) / 2);
        if (MIN_Y..MAX_Y).contains(&mid[1]) && (mid[0] >> 4, mid[2] >> 4) == self.chunk {
            let biome = self.base.biomes.at(index(mid));
            if Some(biome) == self.t.ids.get("deep_dark").copied() {
                return true;
            }
        }
        for x in lo[0]..=hi[0] {
            for y in lo[1]..=hi[1] {
                for z in lo[2]..=hi[2] {
                    let face = x == lo[0]
                        || x == hi[0]
                        || y == lo[1]
                        || y == hi[1]
                        || z == lo[2]
                        || z == hi[2];
                    if face && self.s.liquid(self.get([x, y, z])) {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn build(&mut self) {
        let ms = self.ms;
        for (i, p) in ms.pieces.iter().enumerate() {
            if !p.bounds.intersects(&self.bounds) || self.touches_liquid(p) {
                continue;
            }
            match p.kind {
                Kind::Room => self.room(p),
                Kind::Corridor => self.corridor(p, i),
                Kind::Crossing => self.crossing(p),
                Kind::Stairs => self.stairs(p),
            }
        }
    }

    fn room(&mut self, p: &MsPiece) {
        let air = self.air();
        let b = p.bounds;
        self.air_box(
            p,
            [b.min[0], b.min[1] + 1, b.min[2]],
            [b.max[0], (b.min[1] + 3).min(b.max[1]), b.max[2]],
        );
        for e in &p.entrances {
            self.air_box(p, [e.min[0], e.max[1] - 2, e.min[2]], e.max);
        }
        // The upper half sphere of air above the floor space.
        let y0 = b.min[1] + 4;
        if b.max[1] < y0 || b.max[0] < b.min[0] || b.max[2] < b.min[2] {
            return;
        }
        let fy = (b.max[1] - y0 + 1) as f32;
        let hx = (b.max[0] - b.min[0] + 1) as f32 * 0.5;
        let mx = b.min[0] as f32 + hx;
        let hz = (b.max[2] - b.min[2] + 1) as f32 * 0.5;
        let mz = b.min[2] as f32 + hz;
        for y in y0..=b.max[1] {
            let dy = (y - y0) as f32 / fy;
            for x in b.min[0]..=b.max[0] {
                let dx = (x as f32 - mx) / hx;
                let s = dx * dx + dy * dy;
                for z in b.min[2]..=b.max[2] {
                    let dz = (z as f32 - mz) / hz;
                    if dz * dz + s <= 1.05 {
                        self.place(p, air, x, y, z);
                    }
                }
            }
        }
    }

    fn stairs(&mut self, p: &MsPiece) {
        self.air_box(p, [0, 5, 0], [2, 7, 1]);
        self.air_box(p, [0, 0, 7], [2, 2, 8]);
        for i in 0..5 {
            let y0 = if i == 4 { 1 } else { 5 - i - 1 };
            self.air_box(p, [0, y0, 2 + i], [2, 7 - i, 2 + i]);
        }
    }

    /// Planks over air or chain under the floor at a block of the floor. BDS writes them under
    /// the whole piece into every neighbour already loaded (the crossing's sub_4C4F880), so
    /// what lands in a neighbour depends on the order chunks load; each chunk writes its own.
    fn floor_under(&mut self, w: [i32; 3]) {
        if !self.bounds.contains(w) || !self.below(w) {
            return;
        }
        let under = [w[0], w[1] - 1, w[2]];
        let s = self.get(under);
        if s == self.air() || s == self.chain {
            self.set(under, self.planks);
        }
    }

    fn crossing(&mut self, p: &MsPiece) {
        let air = self.air();
        let b = p.bounds;
        let ([x0, y0, z0], [x1, y1, z1]) = (b.min, b.max);
        if p.two_floors {
            self.air_box(p, [x0 + 1, y0, z0], [x1 - 1, y0 + 2, z1]);
            self.air_box(p, [x0, y0, z0 + 1], [x1, y0 + 2, z1 - 1]);
            self.air_box(p, [x0 + 1, y1 - 2, z0], [x1 - 1, y1, z1]);
            self.air_box(p, [x0, y1 - 2, z0 + 1], [x1, y1, z1 - 1]);
            self.air_box(p, [x0 + 1, y0 + 3, z0 + 1], [x1 - 1, y0 + 3, z1 - 1]);
        } else {
            self.air_box(p, [x0 + 1, y0, z0], [x1 - 1, y1, z1]);
            self.air_box(p, [x0, y0, z0 + 1], [x1, y1, z1 - 1]);
        }
        for [cx, cz] in [[x0 + 1, z0 + 1], [x0 + 1, z1 - 1], [x1 - 1, z0 + 1], [x1 - 1, z1 - 1]] {
            if self.box_get([cx, y1 + 1, cz]) != air {
                self.fill(p, [cx, y0, cz], [cx, y1, cz], self.planks, air);
            }
        }
        for x in x0..=x1 {
            for z in z0..=z1 {
                self.floor_under([x, y0, z]);
            }
        }
    }

    fn corridor(&mut self, p: &MsPiece, index: usize) {
        let air = self.air();
        let m = 5 * p.sections - 1;
        self.air_box(p, [0, 0, 0], [2, 1, m]);
        self.maybe_fill(p, 0.8, [0, 2, 0], [2, 2, m], air, air, false);
        if p.spider {
            self.maybe_fill(p, 0.6, [0, 0, 0], [2, 1, m], self.web, air, true);
        }
        let corridor = (self.ms.start, index);
        let mut spider_placed =
            p.spider && self.s.spawner_before(self.t, corridor, &p.bounds, self.chunk);
        // BDS's post-process draws nothing for chest minecarts: they come in the mob pass, from
        // the level's random (see chest_cart_spots).
        for n in 0..p.sections {
            let at = 5 * n + 2;
            self.support(p, at);
            // Bedrock's cobweb spots around the support.
            for (x, z, chance) in [
                (0, at, 0.1),
                (2, at - 1, 0.1),
                (0, at + 1, 0.1),
                (2, at + 1, 0.1),
                (0, at - 2, 0.05),
                (2, at - 2, 0.05),
                (0, at + 2, 0.05),
                (2, at + 2, 0.05),
            ] {
                self.cobweb(p, x, z, chance);
            }
            if !p.spider || spider_placed {
                continue;
            }
            let s = at - 1 + self.random.int_n(3);
            let w = p.world(1, 0, s);
            if !self.bounds.contains(w) || !self.below(w) {
                continue;
            }
            spider_placed = true;
            self.placed.push(corridor);
            self.set(w, self.spawner);
            let kind = EntityKind::Spawner { mob: "minecraft:cave_spider" };
            self.base.entities.push(BlockEntity { position: w, kind });
        }
        let length = (5 * p.sections).max(1);
        for x in 0..=2 {
            for z in 0..length {
                self.floor_under(p.world(x, 0, z));
            }
        }
        let mut pillars = vec![[0, 2], [2, 2]];
        if p.sections >= 2 {
            pillars.extend([[0, m - 2], [2, m - 2]]);
        }
        for [x, z] in pillars {
            let w = p.world(x, -1, z);
            if self.box_get(w) == self.planks {
                self.pillar(w);
            }
        }
        if !p.rails || p.sections <= 0 {
            return;
        }
        let direction = if p.orient & !2 != 0 { 1 } else { 0 };
        let rail = self.s.state("rail", &[("rail_direction", Prop::Int(direction))]);
        for z in 0..length {
            let w = p.world(1, -1, z);
            let s = self.box_get(w);
            // Block::isSolid (Block+113), as sub_4C4D420 tests it.
            if s == air || !self.s.registry.has(s, Flag::Solid) {
                continue;
            }
            let chance = if self.below([w[0], w[1] + 1, w[2]]) { 0.7 } else { 0.9 };
            if chance > self.random.float() {
                self.place(p, rail, 1, 0, z);
            }
        }
    }

    /// A beam at local `z` when the three blocks over it aren't air: two fence posts, and planks
    /// across (on three of four a full beam, with a chance of a torch each side).
    fn support(&mut self, p: &MsPiece, z: i32) {
        let air = self.air();
        let a = p.world(0, 3, z);
        let c = p.world(2, 3, z);
        for x in a[0].min(c[0])..=a[0].max(c[0]) {
            for zz in a[2].min(c[2])..=a[2].max(c[2]) {
                if self.get([x, a[1], zz]) == air {
                    return;
                }
            }
        }
        self.fill(p, [0, 0, z], [0, 1, z], self.fence, air);
        self.fill(p, [2, 0, z], [2, 1, z], self.fence, air);
        if self.random.int_n(4) == 0 {
            self.fill(p, [0, 2, z], [0, 2, z], self.planks, air);
            self.fill(p, [2, 2, z], [2, 2, z], self.planks, air);
            return;
        }
        self.fill(p, [0, 2, z], [2, 2, z], self.planks, air);
        let states = TORCHES[(p.orient & 3) as usize];
        let torch = |b: &Self, facing| {
            b.s.state("torch", &[("torch_facing_direction", Prop::Text(facing))])
        };
        let first = torch(self, states[0]);
        if self.random.float() < 0.05 {
            self.place(p, first, 1, 2, z - 1);
        }
        let second = torch(self, states[1]);
        if self.random.float() < 0.05 {
            self.place(p, second, 1, 2, z + 1);
        }
    }

    /// sub_4E4BB40: when local (x, 3, z) is under the height map, a web at (x, 2, z - 1) with the
    /// chance, if two of its six neighbours in the chunk aren't air.
    fn cobweb(&mut self, p: &MsPiece, x: i32, z: i32, chance: f32) {
        if !self.below(p.world(x, 3, z)) || self.random.float() >= chance {
            return;
        }
        let w = p.world(x, 2, z - 1);
        let mut n = 0;
        for d in crate::overworld::features::FACE_STEPS {
            if self.box_get([w[0] + d[0], w[1] + d[1], w[2] + d[2]]) != self.air() {
                n += 1;
                if n == 2 {
                    self.place(p, self.web, x, 2, z - 1);
                    return;
                }
            }
        }
    }

    /// sub_D261FF0: the blocks a pillar or chain passes through.
    fn passable(&self, block: u16) -> bool {
        if block == self.air() || self.s.liquid(block) {
            return true;
        }
        matches!(
            self.s.name(block),
            "minecraft:glow_lichen"
                | "minecraft:seagrass"
                | "minecraft:short_grass"
                | "minecraft:fern"
        )
    }

    /// sub_4E4E1F0: under a support end, a log column down to the first solid block within 10,
    /// or else a fence and chain up to a ceiling within 20.
    fn pillar(&mut self, [x, y, z]: [i32; 3]) {
        let w = self.s.world;
        let (mut down, mut up) = (true, true);
        let mut j = 1;
        while down || up {
            if down {
                let s = self.get([x, y - j, z]);
                let lava = s == w.lava || s == w.flowing_lava;
                if !self.passable(s) || lava {
                    if !lava && s != self.rail {
                        for yy in y - j + 1..y {
                            self.set([x, yy, z], self.log);
                        }
                        return;
                    }
                    down = false;
                } else {
                    down = j <= 10 && y - j > MIN_Y + 1;
                }
            }
            if up {
                let s = self.get([x, y + j, z]);
                // sub_4C4F0E0 passes through see-through blocks and hangs the chain from one
                // whose support holds it.
                let registry = &self.s.registry;
                if !self.passable(s)
                    && !registry.has(s, Flag::SeeThrough)
                    && registry.has(s, Flag::Hangs)
                {
                    self.set([x, y + 1, z], self.fence);
                    for yy in y + 2..y + j {
                        self.set([x, yy, z], self.chain);
                    }
                    return;
                }
                up = self.passable(s) && j < 21 && y + j < MAX_Y - 1;
            }
            j += 1;
        }
    }
}

impl Structures {
    /// The boxes of the mineshafts reaching a chunk.
    pub(super) fn mineshaft_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        self.mineshafts_near(t, chunk_x, chunk_z, |ms| f(&ms.bounds));
    }
}
