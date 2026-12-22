//! Strongholds, written from Helix's overworld/stronghold.go (BDS 1.26.52: the first three
//! sub_4E9F2D0 and the grid test sub_4E9EFC0, the start sub_4EA01A0, the child picker
//! sub_4FB07E0, the piece factory sub_4FAF3F0, the portal room fallback sub_4FB2150, the small
//! door sub_4FB1330 and the pieces' builds). The layout is Java's StrongholdPieces with
//! Bedrock's random and these differences, all kept:
//!
//! - the first three sit on village chunks found around a spiral, the rest come from a
//!   200-chunk grid, a quarter of the cells holding one;
//! - every child pick copies the parent random's state, so the start random only moves when a
//!   pending piece is chosen;
//! - with no portal room placed, the last piece is swapped for one;
//! - boxes replace air too, prison cells have no iron doors and the weights are Bedrock's.

use std::sync::{Arc, OnceLock};

use super::{Build, Structures, Target, Terrain};
use crate::overworld::ore::table_sin;
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::rand::Mt;
use crate::structure::convert::Prop;
use crate::structure::{BlockBox, population_seed};

/// How many chunks from its start a stronghold reaches: a piece starts at most 112 blocks from
/// the start's corner and runs up to 16 further.
const REACH: i32 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Straight,
    PrisonHall,
    LeftTurn,
    RightTurn,
    RoomCrossing,
    StraightStairsDown,
    StairsDown,
    FiveCrossing,
    ChestCorridor,
    Library,
    PortalRoom,
    Filler,
}

/// Small doors.
const OPENING: i32 = 0;
const WOOD_DOOR: i32 = 1;
const GRATES: i32 = 2;
const IRON_DOOR: i32 = 3;

#[derive(Debug, Clone)]
struct Piece {
    kind: Kind,
    bounds: BlockBox,
    /// 0 south, 1 west, 2 north, 3 east.
    orient: i32,
    depth: i32,
    door: i32,
    /// Straight: left, right. FiveCrossing: left high, left low, right high, right low.
    open: [bool; 4],
    room_type: i32,
    tall: bool,
    /// The start's StairsDown.
    source: bool,
    steps: i32,
}

impl Piece {
    fn new(kind: Kind, bounds: BlockBox, orient: i32, depth: i32) -> Self {
        Self {
            kind,
            bounds,
            orient,
            depth,
            door: OPENING,
            open: [false; 4],
            room_type: 0,
            tall: false,
            source: false,
            steps: 0,
        }
    }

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

pub(super) struct Stronghold {
    pieces: Vec<Piece>,
    bounds: BlockBox,
}

fn boxed(a: [i32; 3], b: [i32; 3]) -> BlockBox {
    BlockBox::new(a, b)
}

fn next_bool(random: &mut Mt) -> bool {
    random.next_u32() >> 27 & 1 != 0
}

/// A piece box at a position heading `o`, with the side and height offsets and the size seen
/// facing south.
fn oriented(x: i32, y: i32, z: i32, ox: i32, oy: i32, w: i32, h: i32, d: i32, o: i32) -> BlockBox {
    let (y0, y1) = (y + oy, y + oy + h - 1);
    match o {
        1 => boxed([x - d + 1, y0, z + ox], [x, y1, z + ox + w - 1]),
        2 => boxed([x + ox, y0, z - d + 1], [x + ox + w - 1, y1, z]),
        3 => boxed([x, y0, z + ox], [x + d - 1, y1, z + ox + w - 1]),
        _ => boxed([x + ox, y0, z], [x + ox + w - 1, y1, z + d - 1]),
    }
}

/// The flat test of a box against a column span, which can be empty, as in BDS.
fn flat_overlaps(h: &BlockBox, x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
    h.min[2] <= z1 && h.max[2] >= z0 && h.max[0] >= x0 && h.min[0] <= x1
}

struct Weight {
    kind: Kind,
    weight: i32,
    max: i32,
    min_depth: i32,
    placed: i32,
}

struct Layout {
    pieces: Vec<Piece>,
    pending: Vec<usize>,
    weights: Vec<Weight>,
    previous: Option<Kind>,
    imposed: Option<Kind>,
    start: BlockBox,
    portal: bool,
}

/// A piece's entry door.
fn door(random: &mut Mt) -> i32 {
    match random.int_n(5) {
        2 => WOOD_DOOR,
        3 => GRATES,
        4 => IRON_DOOR,
        _ => OPENING,
    }
}

impl Layout {
    fn fits(&self, b: &BlockBox) -> bool {
        b.min[1] > 10 && !self.pieces.iter().any(|p| p.bounds.intersects(b))
    }

    /// A piece of `kind` heading `o`, if its box is high enough and free.
    fn factory(
        &self,
        kind: Kind,
        random: &mut Mt,
        x: i32,
        y: i32,
        z: i32,
        o: i32,
        depth: i32,
    ) -> Option<Piece> {
        let b = match kind {
            Kind::Straight | Kind::ChestCorridor => oriented(x, y, z, -1, -1, 5, 5, 7, o),
            Kind::LeftTurn | Kind::RightTurn => oriented(x, y, z, -1, -1, 5, 5, 5, o),
            Kind::PrisonHall => oriented(x, y, z, -1, -1, 9, 5, 11, o),
            Kind::RoomCrossing => oriented(x, y, z, -4, -1, 11, 7, 11, o),
            Kind::StairsDown => oriented(x, y, z, -1, -7, 5, 11, 5, o),
            Kind::StraightStairsDown => oriented(x, y, z, -1, -7, 5, 11, 8, o),
            Kind::FiveCrossing => oriented(x, y, z, -4, -3, 10, 9, 11, o),
            Kind::PortalRoom => oriented(x, y, z, -4, -1, 11, 8, 16, o),
            Kind::Library => {
                let tall = oriented(x, y, z, -4, -1, 14, 11, 15, o);
                if self.fits(&tall) { tall } else { oriented(x, y, z, -4, -1, 14, 6, 15, o) }
            }
            Kind::Filler => return None,
        };
        if !self.fits(&b) {
            return None;
        }
        let mut p = Piece::new(kind, b, o, depth);
        if kind != Kind::PortalRoom {
            p.door = door(random);
        }
        match kind {
            Kind::Straight => {
                p.open[0] = random.int_n(2) == 0;
                p.open[1] = random.int_n(2) == 0;
            }
            Kind::RoomCrossing => p.room_type = random.int_n(5),
            Kind::FiveCrossing => {
                p.open[1] = next_bool(random);
                p.open[0] = next_bool(random);
                p.open[3] = next_bool(random);
                p.open[2] = random.int_n(3) > 0;
            }
            Kind::Library => p.tall = b.max[1] - b.min[1] + 1 >= 7,
            _ => {}
        }
        Some(p)
    }

    fn add(&mut self, p: Piece) {
        self.portal |= p.kind == Kind::PortalRoom;
        self.pieces.push(p);
        self.pending.push(self.pieces.len() - 1);
    }

    /// The child picker: the imposed piece, else up to five weighted tries, else a filler up to
    /// the piece in the way. It works on a copy of the random.
    fn next(&mut self, random: &Mt, x: i32, y: i32, z: i32, o: i32, depth: i32) {
        if depth > 50 || (x - self.start.min[0]).abs() > 112 || (z - self.start.min[2]).abs() > 112
        {
            return;
        }
        let mut copy = random.clone();
        let d = depth + 1;
        if let Some(kind) = self.imposed.take()
            && let Some(p) = self.factory(kind, &mut copy, x, y, z, o, d)
        {
            self.add(p);
            return;
        }
        let total: i32 = self.weights.iter().map(|w| w.weight).sum();
        let room = self.weights.iter().any(|w| w.max > 0 && w.placed < w.max);
        if total <= 0 || !room {
            return;
        }
        for _ in 0..5 {
            let mut n = (copy.next_u32() % total as u32) as i32;
            for i in 0..self.weights.len() {
                n -= self.weights[i].weight;
                if n >= 0 {
                    continue;
                }
                let w = &self.weights[i];
                if (w.max != 0 && w.placed >= w.max) || d < w.min_depth {
                    break;
                }
                if Some(w.kind) == self.previous && self.weights.len() > 1 {
                    break;
                }
                let kind = w.kind;
                let Some(p) = self.factory(kind, &mut copy, x, y, z, o, d) else { continue };
                let w = &mut self.weights[i];
                w.placed += 1;
                self.previous = Some(kind);
                if w.max != 0 && w.placed >= w.max {
                    self.weights.remove(i);
                }
                self.add(p);
                return;
            }
        }
        if let Some(p) = self.filler(x, y, z, o, d) {
            self.add(p);
        }
    }

    /// The corridor up to the piece in the way, three, two or one block long, when that
    /// piece's floor is level with it.
    fn filler(&self, x: i32, y: i32, z: i32, o: i32, depth: i32) -> Option<Piece> {
        let probe = match o {
            0 => boxed([x - 1, y - 1, z], [x + 3, y + 3, z + 3]),
            1 => boxed([x - 3, y - 1, z - 1], [x, y + 3, z + 3]),
            2 => boxed([x - 1, y - 1, z - 3], [x + 3, y + 3, z]),
            _ => boxed([x, y - 1, z - 1], [x + 3, y + 3, z + 3]),
        };
        let hit = self.pieces.iter().find(|p| p.bounds.intersects(&probe))?;
        if hit.bounds.min[1] != y - 1 {
            return None;
        }
        let h = hit.bounds;
        let mut length = 3;
        let (x0, z0, x1, z1) = match o {
            0 => (x - 1, z, x + 3, z + 1),
            1 => (x - 1, z - 1, x, z + 3),
            2 => (x - 1, z - 1, x + 3, z),
            _ => (x, z - 1, x + 1, z + 3),
        };
        if flat_overlaps(&h, x0, z0, x1, z1) {
            length = 2;
            let (x0, z0, x1, z1) =
                if o == 1 || o == 3 { (x, z - 1, x, z + 3) } else { (x - 1, z, x + 3, z) };
            if flat_overlaps(&h, x0, z0, x1, z1) {
                length = 1;
                let (x0, z0, x1, z1) = match o {
                    0 => (x - 1, z, x + 3, z - 1),
                    1 => (x + 1, z - 1, x, z + 3),
                    2 => (x - 1, z + 1, x + 3, z),
                    _ => (x, z - 1, x - 1, z + 3),
                };
                if flat_overlaps(&h, x0, z0, x1, z1) {
                    return None;
                }
            }
        }
        let (mut x0, mut x1, mut z0, mut z1) = (x - 1, x + 3, z - 1, z + 3);
        match o {
            0 => (z0, z1) = (z, z - 1 + length),
            1 => (x0, x1) = (x - length + 1, x),
            2 => (z0, z1) = (z - length + 1, z),
            _ => (x0, x1) = (x, x - 1 + length),
        }
        if x1 < x0 || y < 3 || z1 < z0 {
            return None;
        }
        let mut p = Piece::new(Kind::Filler, boxed([x0, y - 1, z0], [x1, y + 3, z1]), o, depth);
        p.steps = if o & 1 == 0 { z1 - z0 + 1 } else { x1 - x0 + 1 };
        Some(p)
    }

    fn forward(&mut self, p: &Piece, random: &Mt, x_off: i32) {
        let b = p.bounds;
        match p.orient {
            0 => self.next(random, b.min[0] + x_off, b.min[1] + 1, b.max[2] + 1, 0, p.depth),
            1 => self.next(random, b.min[0] - 1, b.min[1] + 1, b.min[2] + x_off, 1, p.depth),
            2 => self.next(random, b.min[0] + x_off, b.min[1] + 1, b.min[2] - 1, 2, p.depth),
            3 => self.next(random, b.max[0] + 1, b.min[1] + 1, b.min[2] + x_off, 3, p.depth),
            _ => {}
        }
    }

    fn left(&mut self, p: &Piece, random: &Mt, y_off: i32, h_off: i32) {
        let b = p.bounds;
        match p.orient {
            0 | 2 => {
                self.next(random, b.min[0] - 1, b.min[1] + y_off, b.min[2] + h_off, 1, p.depth)
            }
            1 | 3 => {
                self.next(random, b.min[0] + h_off, b.min[1] + y_off, b.min[2] - 1, 2, p.depth)
            }
            _ => {}
        }
    }

    fn right(&mut self, p: &Piece, random: &Mt, y_off: i32, h_off: i32) {
        let b = p.bounds;
        match p.orient {
            0 | 2 => {
                self.next(random, b.max[0] + 1, b.min[1] + y_off, b.min[2] + h_off, 3, p.depth)
            }
            1 | 3 => {
                self.next(random, b.min[0] + h_off, b.min[1] + y_off, b.max[2] + 1, 0, p.depth)
            }
            _ => {}
        }
    }

    /// addChildren.
    fn children(&mut self, index: usize, random: &Mt) {
        let p = self.pieces[index].clone();
        match p.kind {
            Kind::Straight => {
                self.forward(&p, random, 1);
                if p.open[0] {
                    self.left(&p, random, 1, 2);
                }
                if p.open[1] {
                    self.right(&p, random, 1, 2);
                }
            }
            Kind::LeftTurn | Kind::RightTurn => {
                let mut to_left = p.orient == 2 || p.orient == 3;
                if p.kind == Kind::RightTurn {
                    to_left = !to_left;
                }
                if to_left {
                    self.left(&p, random, 1, 1);
                } else {
                    self.right(&p, random, 1, 1);
                }
            }
            Kind::RoomCrossing => {
                self.forward(&p, random, 4);
                self.left(&p, random, 1, 4);
                self.right(&p, random, 1, 4);
            }
            Kind::FiveCrossing => {
                let (i, j) = if p.orient == 1 || p.orient == 2 { (5, 3) } else { (3, 5) };
                self.forward(&p, random, 5);
                if p.open[1] {
                    self.left(&p, random, i, 1);
                }
                if p.open[0] {
                    self.left(&p, random, j, 7);
                }
                if p.open[3] {
                    self.right(&p, random, i, 1);
                }
                if p.open[2] {
                    self.right(&p, random, j, 7);
                }
            }
            Kind::StairsDown => {
                if p.source {
                    self.imposed = Some(Kind::FiveCrossing);
                }
                self.forward(&p, random, 1);
            }
            Kind::PrisonHall | Kind::ChestCorridor | Kind::StraightStairsDown => {
                self.forward(&p, random, 1)
            }
            _ => {}
        }
    }

    /// Swaps the last piece for a portal room at the end of the one before it, when that is
    /// high enough.
    fn portal_fallback(&mut self) {
        if self.pieces.len() < 2 {
            return;
        }
        let last = self.pieces.pop().expect("two pieces");
        let previous = self.pieces.last().expect("one piece");
        let b = previous.bounds;
        let b = match last.orient {
            0 => {
                let mid = (b.min[0] + b.max[0]) / 2;
                boxed([mid - 3, b.min[1], b.max[2]], [mid + 7, b.min[1] + 7, b.max[2] + 15])
            }
            1 => {
                let mid = (b.min[2] + b.max[2]) / 2;
                boxed([b.min[0] - 15, b.min[1], mid - 5], [b.min[0], b.min[1] + 7, mid + 5])
            }
            2 => {
                let mid = (b.min[0] + b.max[0]) / 2;
                boxed([mid - 5, b.min[1], b.min[2] - 15], [mid + 5, b.min[1] + 7, b.min[2]])
            }
            3 => {
                let mid = (b.min[2] + b.max[2]) / 2;
                boxed([b.max[0], b.min[1], mid - 3], [b.max[0] + 15, b.min[1] + 7, mid + 7])
            }
            _ => boxed([-4, b.min[1], 0], [6, b.min[1] + 7, 15]),
        };
        if previous.bounds.min[1] < 11 {
            return;
        }
        let portal = Piece::new(Kind::PortalRoom, b, last.orient, previous.depth);
        self.portal = true;
        self.pieces.push(portal);
    }
}

impl Structures {
    /// The first three strongholds: a spiral from a random angle and distance, each stop
    /// searching 16 by 16 chunks for a village start.
    fn first_strongholds(&self, t: &Terrain<'_>) -> &[(i32, i32)] {
        self.first_strongholds.get_or_init(|| {
            let mut found = Vec::new();
            let mut random = Mt::new(self.seed as u32);
            let mut angle = random.float() * 6.283_185_5;
            let mut distance = random.int_n(16) + 40;
            let mut i = 0;
            while i < 1000 && found.len() < 3 {
                let a = angle * 10430.378;
                let fx = distance as f32 * table_sin(a + 16384.0);
                let fz = distance as f32 * table_sin(a);
                let (cx, cz) = (f64::from(fx).floor() as i32, f64::from(fz).floor() as i32);
                let mut hit = false;
                'search: for x in cx - 8..=cx + 7 {
                    for z in cz - 8..=cz + 7 {
                        if self.is_village_chunk(t, x, z) {
                            found.push((x, z));
                            hit = true;
                            break 'search;
                        }
                    }
                }
                if hit {
                    angle += 1.884_955_8;
                    distance += 8;
                } else {
                    angle += 0.785_398_2;
                    distance += 4;
                }
                i += 1;
            }
            found
        })
    }

    /// The grid start of the 200-chunk cell holding a chunk, if the cell has one.
    fn stronghold_cell(&self, chunk_x: i32, chunk_z: i32) -> Option<(i32, i32)> {
        let gx = f64::from(chunk_x as f32 / 200.0).floor() as i32;
        let gz = f64::from(chunk_z as f32 / 200.0).floor() as i32;
        let (mx, mz) = (gx * 200 + 100, gz * 200 + 100);
        if (mx.wrapping_mul(mx).wrapping_add(mz.wrapping_mul(mz)) as u32) < 100 {
            return None;
        }
        let seed = (self.seed as u32)
            .wrapping_add(97_858_791)
            .wrapping_add(mx.wrapping_mul(-1_683_231_919) as u32)
            .wrapping_add(mz.wrapping_mul(-1_100_435_783) as u32);
        let mut random = Mt::new(seed);
        let x = random.int_n(100) + 200 * gx + 50;
        let z = random.int_n(100) + 200 * gz + 50;
        (random.double() < 0.25).then_some((x, z))
    }

    /// Where an eye of ender thrown at a block column flies, BDS's StrongholdFeature nearest
    /// search (sub_53886D0, Helix worldgen f2ac474): the first three strongholds and the grid
    /// starts of the 200-chunk cells around, ring by ring until a ring holds any, skipping cells
    /// that hold a first stronghold. The nearest by chunk is returned 2 blocks into its start
    /// chunk at y 32. As the first three always count, the search ends at the first ring.
    pub(crate) fn ender_eye_target(
        &self,
        t: &Terrain<'_>,
        block_x: i32,
        block_z: i32,
    ) -> Option<[i32; 3]> {
        let (cx, cz) = (block_x >> 4, block_z >> 4);
        let cell = |c: i32| f64::from(c as f32 / 200.0).floor() as i32;
        let first = self.first_strongholds(t);
        let distance = |(x, z): (i32, i32)| {
            let (dx, dz) = (i64::from(x - cx), i64::from(z - cz));
            dx * dx + dz * dz
        };
        // The first of the nearest, as BDS keeps one only when it's strictly nearer.
        let nearest = |starts: &mut dyn Iterator<Item = (i32, i32)>| {
            starts.fold(None, |best: Option<(i32, i32)>, start| match best {
                Some(b) if distance(b) <= distance(start) => Some(b),
                _ => Some(start),
            })
        };
        let mut best = nearest(&mut first.iter().copied());
        let (gx, gz) = (cell(cx), cell(cz));
        for ring in 1..100 {
            let mut starts = Vec::new();
            for x in gx - ring..=gx + ring {
                for z in gz - ring..=gz + ring {
                    if ring >= 2 && (x - gx).abs() < ring && (z - gz).abs() < ring {
                        continue;
                    }
                    if first.iter().any(|&(fx, fz)| cell(fx) == x && cell(fz) == z) {
                        continue;
                    }
                    starts.extend(self.stronghold_cell(x * 200, z * 200));
                }
            }
            best = nearest(&mut best.into_iter().chain(starts));
            if let Some((x, z)) = best {
                return Some([(x << 4) + 2, 32, (z << 4) + 2]);
            }
        }
        None
    }

    /// Calls `f` with every stronghold start within `reach` chunks of a chunk. There's no biome
    /// check.
    fn strongholds_near(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        reach: i32,
        mut f: impl FnMut(i32, i32),
    ) {
        let first = self.first_strongholds(t);
        for &(x, z) in first {
            if (x - chunk_x).abs() <= reach && (z - chunk_z).abs() <= reach {
                f(x, z);
            }
        }
        let cell = |c: i32| f64::from(c).div_euclid(200.0) as i32;
        for gx in cell(chunk_x - reach)..=cell(chunk_x + reach) {
            for gz in cell(chunk_z - reach)..=cell(chunk_z + reach) {
                let Some((x, z)) = self.stronghold_cell(gx * 200, gz * 200) else { continue };
                let far = (x - chunk_x).abs() > reach || (z - chunk_z).abs() > reach;
                if far
                    || (x.wrapping_mul(x).wrapping_add(z.wrapping_mul(z)) as u32) < 100
                    || first.contains(&(x, z))
                {
                    continue;
                }
                f(x, z);
            }
        }
    }

    /// The stronghold starting in a chunk, laid out once.
    fn stronghold_at(&self, chunk_x: i32, chunk_z: i32) -> Arc<Stronghold> {
        self.strongholds
            .get((chunk_x, chunk_z), super::START_CACHE, || self.lay_stronghold(chunk_x, chunk_z))
    }

    /// The start: a StairsDown at y 64 and the pieces grown from it, then moved under sea level.
    fn lay_stronghold(&self, chunk_x: i32, chunk_z: i32) -> Stronghold {
        // BDS's start random (sub_5388FE0) is seeded with the start chunk's population seed
        // and has drawn once.
        let mut random = Mt::new(population_seed(self.seed, chunk_x, chunk_z));
        random.next_u32();
        let weight =
            |kind, weight, max, min_depth| Weight { kind, weight, max, min_depth, placed: 0 };
        let weights = vec![
            weight(Kind::Straight, 40, 0, 0),
            weight(Kind::PrisonHall, 5, 5, 0),
            weight(Kind::LeftTurn, 20, 0, 0),
            weight(Kind::RightTurn, 20, 0, 0),
            weight(Kind::RoomCrossing, 10, 6, 0),
            weight(Kind::StraightStairsDown, 5, 5, 0),
            weight(Kind::StairsDown, 5, 5, 0),
            weight(Kind::FiveCrossing, 5, 4, 0),
            weight(Kind::ChestCorridor, 5, 4, 0),
            weight(Kind::Library, 10, 2, 5),
            weight(Kind::PortalRoom, 10, 1, 6),
        ];
        let (x, z) = (chunk_x * 16, chunk_z * 16);
        let orient = random.int_n(4);
        let mut start =
            Piece::new(Kind::StairsDown, boxed([x + 2, 64, z + 2], [x + 6, 74, z + 6]), orient, 0);
        start.source = true;
        let mut l = Layout {
            start: start.bounds,
            pieces: vec![start],
            pending: Vec::new(),
            weights,
            previous: None,
            imposed: None,
            portal: false,
        };
        l.children(0, &random);
        while !l.pending.is_empty() {
            let i = random.int_n(l.pending.len() as i32) as usize;
            let p = l.pending.remove(i);
            l.children(p, &random);
        }
        if !l.portal {
            l.portal_fallback();
        }
        let mut pieces = l.pieces;
        let mut bounds = pieces.iter().skip(1).fold(pieces[0].bounds, |b, p| b.union(&p.bounds));
        let mut top = bounds.max[1] - bounds.min[1] + MIN_Y + 2;
        let limit = SEA_LEVEL - 10;
        if limit > top {
            top += random.int_n(limit - top);
        }
        let dy = top - bounds.max[1];
        bounds = bounds.raise(dy);
        for p in &mut pieces {
            p.bounds = p.bounds.raise(dy);
        }
        Stronghold { pieces, bounds }
    }

    /// Writes the pieces of nearby strongholds that reach a chunk.
    pub(super) fn place_strongholds(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let mut starts = Vec::new();
        self.strongholds_near(t, chunk_x, chunk_z, REACH, |x, z| starts.push((x, z)));
        for (sx, sz) in starts {
            let s = self.stronghold_at(sx, sz);
            if !s.bounds.intersects(&chunk) {
                continue;
            }
            let mut b = ShBuild::new(self.build(target, chunk_x, chunk_z));
            b.b.random.reseed(population_seed(self.seed, chunk_x, chunk_z));
            for p in s.pieces.iter().filter(|p| p.bounds.intersects(&chunk)) {
                b.p = Some(p.clone());
                b.build();
            }
        }
    }
}

/// Building stronghold pieces into one chunk.
struct ShBuild<'a> {
    b: Build<'a>,
    p: Option<Piece>,
    stone_bricks: u16,
    infested: u16,
    cracked: u16,
    mossy: u16,
    slab: u16,
    smooth_slab: u16,
    smooth_double: u16,
    bars: u16,
    planks: u16,
    fence: u16,
    shelf: u16,
    web: u16,
    water: u16,
    lava: u16,
    portal: u16,
}

/// The orientation tables of sub_D254F10 for orientations 0, 1, 2 and 3: facing_direction 2 to
/// 5, and weirdo_direction.
const FACING: [[i32; 4]; 4] = [[3, 2, 5, 4], [4, 5, 3, 2], [2, 3, 4, 5], [5, 4, 2, 3]];
const WEIRDO: [[i32; 4]; 4] = [[0, 1, 3, 2], [2, 3, 0, 1], [0, 1, 2, 3], [2, 3, 1, 0]];
const TORCH: [&str; 6] = ["unknown", "west", "east", "north", "south", "top"];
const CARDINAL: [&str; 4] = ["south", "west", "north", "east"];

fn table(t: [i32; 4], o: i32) -> i32 {
    if (0..=3).contains(&o) { t[o as usize] } else { 3 }
}

impl<'a> ShBuild<'a> {
    fn new(b: Build<'a>) -> Self {
        let id = |name: &str| b.s.id(name);
        Self {
            stone_bricks: id("stone_bricks"),
            infested: id("infested_stone_bricks"),
            cracked: id("cracked_stone_bricks"),
            mossy: id("mossy_stone_bricks"),
            slab: id("stone_brick_slab"),
            smooth_slab: id("smooth_stone_slab"),
            smooth_double: id("smooth_stone_double_slab"),
            bars: id("iron_bars"),
            planks: id("oak_planks"),
            fence: id("oak_fence"),
            shelf: id("bookshelf"),
            web: id("web"),
            water: id("water"),
            lava: id("lava"),
            portal: id("end_portal"),
            p: None,
            b,
        }
    }

    fn piece(&self) -> &Piece {
        self.p.as_ref().expect("a piece is being built")
    }

    fn air(&self) -> u16 {
        self.b.s.world.air
    }

    /// placeBlock: a piece position, inside the chunk only.
    fn put(&mut self, block: u16, x: i32, y: i32, z: i32) {
        let w = self.piece().world(x, y, z);
        if self.b.set_world(w, block) {
            self.b.drop_entity(w);
        }
    }

    /// getBlock: air outside the chunk.
    fn at(&self, x: i32, y: i32, z: i32) -> u16 {
        let w = self.piece().world(x, y, z);
        if self.b.bounds.contains(w) { self.b.at(w) } else { self.air() }
    }

    /// generateBox with one block for the faces and one inside, air replaced too.
    fn fill(&mut self, from: [i32; 3], to: [i32; 3], edge: u16, inner: u16) {
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    let face = y == from[1]
                        || y == to[1]
                        || x == from[0]
                        || x == to[0]
                        || z == from[2]
                        || z == to[2];
                    self.put(if face { edge } else { inner }, x, y, z);
                }
            }
        }
    }

    fn fill_with(&mut self, from: [i32; 3], to: [i32; 3], block: u16) {
        self.fill(from, to, block, block);
    }

    fn clear(&mut self, from: [i32; 3], to: [i32; 3]) {
        let air = self.air();
        self.fill_with(from, to, air);
    }

    /// generateBox with the stone brick selector: on the faces a float picks cracked, mossy,
    /// infested or plain stone bricks; inside is air. The float is drawn wherever the block is.
    fn stones(&mut self, from: [i32; 3], to: [i32; 3]) {
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    let face = y == from[1]
                        || y == to[1]
                        || x == from[0]
                        || x == to[0]
                        || z == from[2]
                        || z == to[2];
                    let block = if !face {
                        self.air()
                    } else {
                        match self.b.random.float() {
                            f if f < 0.2 => self.cracked,
                            f if f < 0.5 => self.mossy,
                            f if f < 0.55 => self.infested,
                            _ => self.stone_bricks,
                        }
                    };
                    self.put(block, x, y, z);
                }
            }
        }
    }

    /// generateMaybeBox: a float for every block, placed at or under `chance`.
    fn maybe(&mut self, chance: f32, from: [i32; 3], to: [i32; 3], block: u16) {
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    if self.b.random.float() <= chance {
                        self.put(block, x, y, z);
                    }
                }
            }
        }
    }

    fn orient(&self) -> usize {
        (self.piece().orient & 3) as usize
    }

    fn facing(&self, v: i32) -> i32 {
        if !(2..=5).contains(&v) { v } else { FACING[self.orient()][(v - 2) as usize] }
    }

    fn weirdo(&self, v: i32) -> i32 {
        WEIRDO[self.orient()][(v & 3) as usize]
    }

    /// A door's cardinal_direction index, turned as sub_D87E7C0 turns it: doors, and only
    /// doors, carry the block type flag (0x200) that sends sub_D87EB20 there.
    fn cardinal(&self, v: i32) -> i32 {
        match self.piece().orient {
            0 => [2, 3, 0, 1][(v & 3) as usize],
            1 => (v + 1) & 3,
            3 => (v - 1) & 3,
            _ => v,
        }
    }

    fn torch(&self, v: i32) -> u16 {
        self.b.s.state("torch", &[("torch_facing_direction", Prop::Text(TORCH[v as usize]))])
    }

    /// A west-wall torch: 1 for pieces running north to south, else 3.
    fn side_torch(&self) -> i32 {
        if self.piece().orient & !2 == 0 { 1 } else { 3 }
    }

    /// The door between pieces at a position, facing along z.
    fn small_door(&mut self, kind: i32, x: i32, y: i32, z: i32) {
        match kind {
            WOOD_DOOR => {
                self.door_frame(self.stone_bricks, x, y, z);
                self.door("wooden_door", x, y, z);
            }
            GRATES => {
                let air = self.air();
                self.put(air, x + 1, y, z);
                self.put(air, x + 1, y + 1, z);
                self.door_frame(self.bars, x, y, z);
            }
            IRON_DOOR => {
                self.door_frame(self.stone_bricks, x, y, z);
                self.door("iron_door", x, y, z);
                let button = |b: &Self, f| {
                    b.b.s.state("stone_button", &[("facing_direction", Prop::Int(b.facing(f)))])
                };
                let (front, back) = (button(self, 2), button(self, 3));
                self.put(front, x + 2, y + 1, z + 1);
                self.put(back, x + 2, y + 1, z - 1);
            }
            _ => self.clear([x, y, z], [x + 2, y + 2, z]),
        }
    }

    fn door_frame(&mut self, block: u16, x: i32, y: i32, z: i32) {
        for (dx, dy) in [(0, 0), (0, 1), (0, 2), (1, 2), (2, 2), (2, 1), (2, 0)] {
            self.put(block, x + dx, y + dy, z);
        }
    }

    fn door(&mut self, name: &str, x: i32, y: i32, z: i32) {
        let d = CARDINAL[self.cardinal(3) as usize];
        let lower = self.b.s.state(name, &[("minecraft:cardinal_direction", Prop::Text(d))]);
        let upper = self.b.s.state(
            name,
            &[
                ("minecraft:cardinal_direction", Prop::Text(d)),
                ("upper_block_bit", Prop::Bool(true)),
            ],
        );
        self.put(lower, x + 1, y, z);
        self.put(upper, x + 1, y + 1, z);
    }

    /// createChest: a chest facing a legacy direction (2 north, 4 west), unturned as BDS leaves
    /// chests, with a loot table, unless a chest is already there.
    fn chest(&mut self, x: i32, y: i32, z: i32, facing: i32, table: &'static str) {
        let w = self.piece().world(x, y, z);
        if !self.b.bounds.contains(w) || self.b.s.name(self.at(x, y, z)) == "minecraft:chest" {
            return;
        }
        let facing = if facing == 2 { "north" } else { "west" };
        let chest =
            self.b.s.state("chest", &[("minecraft:cardinal_direction", Prop::Text(facing))]);
        self.put(chest, x, y, z);
        let Some(kind) = self.b.entity_here(w) else { return };
        let loot_seed = (self.b.random.next_u32() >> 1) as i32;
        self.b.push_entity(w, kind.with_loot(table, loot_seed));
    }

    fn maybe_torch(&mut self, block: u16, x: i32, z: i32) {
        if self.b.random.float() < 0.1 {
            self.put(block, x, 2, z);
        }
    }

    fn build(&mut self) {
        match self.piece().kind {
            Kind::StairsDown => self.stairs_down(),
            Kind::Straight => self.straight(),
            Kind::LeftTurn | Kind::RightTurn => self.turn(),
            Kind::PrisonHall => self.prison(),
            Kind::ChestCorridor => self.chest_corridor(),
            Kind::StraightStairsDown => self.straight_stairs(),
            Kind::RoomCrossing => self.room_crossing(),
            Kind::FiveCrossing => self.five_crossing(),
            Kind::Library => self.library(),
            Kind::PortalRoom => self.portal_room(),
            Kind::Filler => self.filler(),
        }
    }

    fn stairs_down(&mut self) {
        self.stones([0, 0, 0], [4, 10, 4]);
        let door = self.piece().door;
        self.small_door(door, 1, 7, 0);
        self.small_door(OPENING, 1, 1, 4);
        let (sb, sl) = (self.stone_bricks, self.slab);
        for (block, x, y, z) in [
            (sb, 2, 6, 1),
            (sb, 1, 5, 1),
            (sl, 1, 6, 1),
            (sb, 1, 5, 2),
            (sb, 1, 4, 3),
            (sl, 1, 5, 3),
            (sb, 2, 4, 3),
            (sb, 3, 3, 3),
            (sl, 3, 4, 3),
            (sb, 3, 3, 2),
            (sb, 3, 2, 1),
            (sl, 3, 3, 1),
            (sb, 2, 2, 1),
            (sb, 1, 1, 1),
            (sl, 1, 2, 1),
            (sb, 1, 1, 2),
            (sl, 1, 1, 3),
        ] {
            self.put(block, x, y, z);
        }
    }

    fn straight(&mut self) {
        let p = self.piece().clone();
        self.stones([0, 0, 0], [4, 4, 6]);
        self.small_door(p.door, 1, 1, 0);
        self.small_door(OPENING, 1, 1, 6);
        let west = self.torch(self.side_torch());
        let east = self.torch(table([2, 4, 2, 4], p.orient));
        self.maybe_torch(west, 1, 1);
        self.maybe_torch(east, 3, 1);
        self.maybe_torch(west, 1, 5);
        self.maybe_torch(east, 3, 5);
        if p.open[0] {
            self.clear([0, 1, 2], [0, 3, 4]);
        }
        if p.open[1] {
            self.clear([4, 1, 2], [4, 3, 4]);
        }
    }

    fn turn(&mut self) {
        let p = self.piece().clone();
        self.stones([0, 0, 0], [4, 4, 4]);
        self.small_door(p.door, 1, 1, 0);
        let mut to_left = p.orient == 2 || p.orient == 3;
        if p.kind == Kind::RightTurn {
            to_left = !to_left;
        }
        if to_left {
            self.clear([0, 1, 1], [0, 3, 3]);
        } else {
            self.clear([4, 1, 1], [4, 3, 3]);
        }
    }

    fn prison(&mut self) {
        self.stones([0, 0, 0], [8, 4, 10]);
        let door = self.piece().door;
        self.small_door(door, 1, 1, 0);
        self.clear([1, 1, 10], [3, 3, 10]);
        for z in [1, 3, 7, 9] {
            self.stones([4, 1, z], [4, 3, z]);
        }
        self.fill_with([4, 1, 4], [4, 3, 6], self.bars);
        self.fill_with([5, 1, 5], [7, 3, 5], self.bars);
        self.put(self.bars, 4, 3, 2);
        self.put(self.bars, 4, 3, 8);
    }

    fn chest_corridor(&mut self) {
        self.stones([0, 0, 0], [4, 4, 6]);
        let door = self.piece().door;
        self.small_door(door, 1, 1, 0);
        self.small_door(OPENING, 1, 1, 6);
        let air = self.air();
        self.fill([3, 1, 2], [3, 1, 4], self.stone_bricks, air);
        for [x, y, z] in
            [[3, 1, 1], [3, 1, 5], [3, 2, 2], [3, 2, 4], [2, 1, 2], [2, 1, 3], [2, 1, 4]]
        {
            self.put(self.slab, x, y, z);
        }
        self.chest(3, 2, 3, 4, "loot_tables/chests/stronghold_corridor.json");
    }

    fn straight_stairs(&mut self) {
        let stair =
            self.b.s.state("stone_stairs", &[("weirdo_direction", Prop::Int(self.weirdo(2)))]);
        self.stones([0, 0, 0], [4, 10, 7]);
        let door = self.piece().door;
        self.small_door(door, 1, 7, 0);
        self.small_door(OPENING, 1, 1, 7);
        for i in 0..6 {
            for x in 1..=3 {
                self.put(stair, x, 6 - i, 1 + i);
            }
            if i < 5 {
                for x in 1..=3 {
                    self.put(self.stone_bricks, x, 5 - i, 1 + i);
                }
            }
        }
    }

    fn room_crossing(&mut self) {
        let p = self.piece().clone();
        self.stones([0, 0, 0], [10, 6, 10]);
        self.small_door(p.door, 4, 1, 0);
        self.clear([4, 1, 10], [6, 3, 10]);
        self.clear([0, 1, 4], [0, 3, 6]);
        self.clear([10, 1, 4], [10, 3, 6]);
        let sb = self.stone_bricks;
        match p.room_type {
            0 => {
                for y in 1..=3 {
                    self.put(sb, 5, y, 5);
                }
                let torches = [
                    (table([2, 4, 2, 4], p.orient), 4, 5),
                    (self.side_torch(), 6, 5),
                    (table([4, 1, 3, 2], p.orient), 5, 4),
                    (
                        if (1..=3).contains(&p.orient) {
                            [2, 4, 1][(p.orient - 1) as usize]
                        } else {
                            3
                        },
                        5,
                        6,
                    ),
                ];
                for (v, x, z) in torches {
                    let torch = self.torch(v);
                    self.put(torch, x, 3, z);
                }
                for [x, z] in [[4, 4], [4, 5], [4, 6], [6, 4], [6, 5], [6, 6], [5, 4], [5, 6]] {
                    self.put(self.smooth_slab, x, 1, z);
                }
            }
            1 => {
                for [x, z] in [
                    [3, 3],
                    [7, 3],
                    [3, 3],
                    [3, 7],
                    [3, 4],
                    [7, 4],
                    [4, 3],
                    [4, 7],
                    [3, 5],
                    [7, 5],
                    [5, 3],
                    [5, 7],
                    [3, 6],
                    [7, 6],
                    [6, 3],
                    [6, 7],
                    [3, 7],
                    [7, 7],
                    [7, 3],
                    [7, 7],
                ] {
                    self.put(sb, x, 1, z);
                }
                for y in 1..=3 {
                    self.put(sb, 5, y, 5);
                }
                self.put(self.water, 5, 4, 5);
            }
            2 => {
                let cobble = self.b.s.world.cobblestone;
                for z in 1..=9 {
                    self.put(cobble, 1, 3, z);
                    self.put(cobble, 9, 3, z);
                }
                for x in 1..=9 {
                    self.put(cobble, x, 3, 1);
                    self.put(cobble, x, 3, 9);
                }
                for [x, y, z] in [
                    [5, 1, 4],
                    [5, 1, 6],
                    [5, 3, 4],
                    [5, 3, 6],
                    [4, 1, 5],
                    [6, 1, 5],
                    [4, 3, 5],
                    [6, 3, 5],
                ] {
                    self.put(cobble, x, y, z);
                }
                for y in 1..=3 {
                    self.put(cobble, 4, y, 4);
                    self.put(cobble, 6, y, 4);
                    self.put(cobble, 4, y, 6);
                    self.put(cobble, 6, y, 6);
                }
                let torch = self.torch(0);
                self.put(torch, 5, 3, 5);
                for z in 2..=8 {
                    self.put(self.planks, 2, 3, z);
                    self.put(self.planks, 3, 3, z);
                    if z <= 3 || z >= 7 {
                        for x in 4..=6 {
                            self.put(self.planks, x, 3, z);
                        }
                    }
                    self.put(self.planks, 7, 3, z);
                    self.put(self.planks, 8, 3, z);
                }
                let ladder =
                    self.b.s.state("ladder", &[("facing_direction", Prop::Int(self.facing(4)))]);
                for y in 1..=3 {
                    self.put(ladder, 9, y, 3);
                }
                self.chest(3, 4, 8, 4, "loot_tables/chests/stronghold_crossing.json");
            }
            _ => {}
        }
    }

    fn five_crossing(&mut self) {
        let p = self.piece().clone();
        self.stones([0, 0, 0], [9, 8, 10]);
        self.small_door(p.door, 4, 3, 0);
        if p.open[1] {
            self.clear([0, 3, 1], [0, 5, 3]);
        }
        if p.open[3] {
            self.clear([9, 3, 1], [9, 5, 3]);
        }
        if p.open[0] {
            self.clear([0, 5, 7], [0, 7, 9]);
        }
        if p.open[2] {
            self.clear([9, 5, 7], [9, 7, 9]);
        }
        self.clear([5, 1, 10], [7, 3, 10]);
        self.stones([1, 2, 1], [8, 2, 6]);
        self.stones([4, 1, 5], [4, 4, 9]);
        self.stones([8, 1, 5], [8, 4, 9]);
        self.stones([1, 4, 7], [3, 4, 9]);
        self.stones([1, 3, 5], [3, 3, 6]);
        self.fill_with([1, 3, 4], [3, 3, 4], self.slab);
        self.fill_with([1, 4, 6], [3, 4, 6], self.slab);
        self.stones([5, 1, 7], [7, 1, 8]);
        self.fill_with([5, 1, 9], [7, 1, 9], self.slab);
        self.fill_with([5, 2, 7], [7, 2, 7], self.slab);
        self.fill_with([4, 5, 7], [4, 5, 9], self.slab);
        self.fill_with([8, 5, 7], [8, 5, 9], self.slab);
        self.fill_with([5, 5, 7], [7, 5, 9], self.smooth_double);
        let torch = self.torch(table([4, 1, 3, 2], p.orient));
        self.put(torch, 6, 5, 6);
    }

    fn library(&mut self) {
        let p = self.piece().clone();
        let h = if p.tall { 10 } else { 5 };
        self.stones([0, 0, 0], [13, h, 14]);
        self.small_door(p.door, 4, 1, 0);
        self.maybe(0.07, [2, 1, 1], [11, 4, 13], self.web);
        let west = self.torch(self.side_torch());
        let east = self.torch(table([2, 4, 2, 4], p.orient));
        for z in 1..=13 {
            let block = if (z - 1) % 4 == 0 { self.planks } else { self.shelf };
            self.fill_with([1, 1, z], [1, 4, z], block);
            self.fill_with([12, 1, z], [12, 4, z], block);
            if block == self.planks {
                self.put(west, 2, 3, z);
                self.put(east, 11, 3, z);
            }
            if p.tall {
                self.fill_with([1, 6, z], [1, 9, z], block);
                self.fill_with([12, 6, z], [12, 9, z], block);
            }
        }
        for z in (3..=11).step_by(2) {
            self.fill_with([3, 1, z], [4, 3, z], self.shelf);
            self.fill_with([6, 1, z], [7, 3, z], self.shelf);
            self.fill_with([9, 1, z], [10, 3, z], self.shelf);
        }
        if p.tall {
            let (pl, fe) = (self.planks, self.fence);
            self.fill_with([1, 5, 1], [3, 5, 13], pl);
            self.fill_with([10, 5, 1], [12, 5, 13], pl);
            self.fill_with([4, 5, 1], [9, 5, 2], pl);
            self.fill_with([4, 5, 12], [9, 5, 13], pl);
            self.put(pl, 9, 5, 11);
            self.put(pl, 8, 5, 11);
            self.put(pl, 9, 5, 10);
            self.fill_with([3, 6, 2], [3, 6, 12], fe);
            self.fill_with([10, 6, 2], [10, 6, 10], fe);
            self.fill_with([4, 6, 2], [9, 6, 2], fe);
            self.fill_with([4, 6, 12], [8, 6, 12], fe);
            self.put(fe, 9, 6, 11);
            self.put(fe, 8, 6, 11);
            self.put(fe, 9, 6, 10);
            let ladder =
                self.b.s.state("ladder", &[("facing_direction", Prop::Int(self.facing(3)))]);
            for y in 1..=7 {
                self.put(ladder, 10, y, 13);
            }
            for [x, y, z] in [
                [6, 9, 7],
                [7, 9, 7],
                [6, 8, 7],
                [7, 8, 7],
                [6, 7, 7],
                [7, 7, 7],
                [5, 7, 7],
                [8, 7, 7],
                [6, 7, 6],
                [6, 7, 8],
                [7, 7, 6],
                [7, 7, 8],
            ] {
                self.put(fe, x, y, z);
            }
            let top = self.torch(5);
            for [x, y, z] in [[5, 8, 7], [8, 8, 7], [6, 8, 6], [6, 8, 8], [7, 8, 6], [7, 8, 8]] {
                self.put(top, x, y, z);
            }
        }
        self.chest(3, 3, 5, 4, "loot_tables/chests/stronghold_library.json");
        if p.tall {
            self.chest(12, 8, 1, 2, "loot_tables/chests/stronghold_library.json");
        }
    }

    fn portal_room(&mut self) {
        let p = self.piece().clone();
        self.stones([0, 0, 0], [10, 7, 15]);
        self.small_door(GRATES, 4, 1, 0);
        self.stones([1, 6, 1], [1, 6, 14]);
        self.stones([9, 6, 1], [9, 6, 14]);
        self.stones([2, 6, 1], [8, 6, 2]);
        self.stones([2, 6, 14], [8, 6, 14]);
        self.stones([1, 1, 1], [2, 1, 4]);
        self.stones([8, 1, 1], [9, 1, 4]);
        self.fill_with([1, 1, 1], [1, 1, 3], self.lava);
        self.fill_with([9, 1, 1], [9, 1, 3], self.lava);
        self.stones([3, 1, 8], [7, 1, 12]);
        self.fill_with([4, 1, 9], [6, 1, 11], self.lava);
        for z in (3..=13).step_by(2) {
            self.fill_with([0, 3, z], [0, 4, z], self.bars);
            self.fill_with([10, 3, z], [10, 4, z], self.bars);
        }
        for x in (2..=8).step_by(2) {
            self.fill_with([x, 3, 15], [x, 4, 15], self.bars);
        }
        let stair = self
            .b
            .s
            .state("stone_brick_stairs", &[("weirdo_direction", Prop::Int(self.weirdo(3)))]);
        self.stones([4, 1, 5], [6, 1, 7]);
        self.stones([4, 2, 6], [6, 2, 7]);
        self.stones([4, 3, 7], [6, 3, 7]);
        for x in 4..=6 {
            self.put(stair, x, 1, 4);
            self.put(stair, x, 2, 5);
            self.put(stair, x, 3, 6);
        }
        let o = p.orient;
        let dirs = if (0..=3).contains(&o) {
            let i = o as usize;
            [o, [2, 3, 0, 1][i], [3, 0, 3, 0][i], [1, 2, 1, 2][i]]
        } else {
            [2, 0, 3, 1]
        };
        let frames = [
            (4, 8, dirs[0]),
            (5, 8, dirs[0]),
            (6, 8, dirs[0]),
            (4, 12, dirs[1]),
            (5, 12, dirs[1]),
            (6, 12, dirs[1]),
            (3, 9, dirs[2]),
            (3, 10, dirs[2]),
            (3, 11, dirs[2]),
            (7, 9, dirs[3]),
            (7, 10, dirs[3]),
            (7, 11, dirs[3]),
        ];
        let mut all = true;
        for (x, z, dir) in frames {
            let eye = self.b.random.float() > 0.9;
            all &= eye;
            let props = [
                ("minecraft:cardinal_direction", Prop::Text(CARDINAL[(dir & 3) as usize])),
                ("end_portal_eye_bit", Prop::Bool(eye)),
            ];
            let frame = self.b.s.state("end_portal_frame", &props);
            self.put(frame, x, 3, z);
        }
        if all {
            for x in 4..=6 {
                for z in 9..=11 {
                    self.put(self.portal, x, 3, z);
                }
            }
        }
        let w = p.world(5, 3, 6);
        if self.b.bounds.contains(w) {
            let spawner = self.b.s.world.spawner;
            if self.b.set_world(w, spawner) {
                self.b.drop_entity(w);
                let kind =
                    crate::overworld::feature::EntityKind::Spawner { mob: "minecraft:silverfish" };
                self.b.push_entity(w, kind);
            }
        }
    }

    fn filler(&mut self) {
        let (sb, air) = (self.stone_bricks, self.air());
        for i in 0..self.piece().steps {
            for x in 0..=4 {
                self.put(sb, x, 0, i);
                self.put(sb, x, 4, i);
            }
            for y in 1..=3 {
                self.put(sb, 0, y, i);
                for x in 1..=3 {
                    self.put(air, x, y, i);
                }
                self.put(sb, 4, y, i);
            }
        }
    }
}

/// The first three strongholds, found once.
pub(super) type FirstStrongholds = OnceLock<Vec<(i32, i32)>>;

impl Structures {
    /// The boxes of the strongholds reaching a chunk.
    pub(super) fn stronghold_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let mut starts = Vec::new();
        self.strongholds_near(t, chunk_x, chunk_z, REACH, |x, z| starts.push((x, z)));
        for (x, z) in starts {
            f(&self.stronghold_at(x, z).bounds);
        }
    }
}
