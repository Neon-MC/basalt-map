//! Nether fortresses, written from Helix's nether/fortress.go (BDS 1.26.52: the placement
//! bastions share, sub_4FD0B70, the start sub_4E4FFB0, the piece generator sub_4E513B0, the end
//! filler sub_4E51210). The layout is Java's NetherFortressPieces with Bedrock's random and
//! these differences:
//!
//! - a child more than 112 blocks from the start is an end filler that's kept (Java drops it);
//! - the T balcony fills six rows of columns down, not five;
//! - the castle entrance's and stalk room's top corner fences are placed as BDS lists them,
//!   (0, 13, 0) twice;
//! - the end filler draws its blocks from a random of its own, raw values modulo the size.
//!
//! A piece's blocks go into each chunk it reaches with a random on that chunk's population
//! seed, which only the chests' loot seeds draw from, on the terrain before decoration.

use std::sync::Arc;

use super::{Nether, SEA_LEVEL, START_CACHE};
use crate::rand::Mt;
use crate::structure::{BlockBox, region_seed};

/// The grid of fortress and bastion starts: one candidate chunk in each 30 by 30, 26 wide.
pub(super) const SPACING: i32 = 30;
const RANGE: i32 = 26;
/// A start is a fortress when a draw below `KINDS` is below `FORTRESS_KINDS`, else a bastion.
const KINDS: i32 = 6;
const FORTRESS_KINDS: i32 = 2;
const SALT: i32 = 30_084_232;
/// How many chunks a fortress reaches from its start chunk: a piece starts at most 112 blocks
/// from the start's corner and runs up to 18 further.
const REACH: i32 = 9;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Start,
    BridgeStraight,
    BridgeCrossing,
    RoomCrossing,
    StairsRoom,
    MonsterThrone,
    CastleEntrance,
    EndFiller,
    Corridor,
    CorridorCrossing,
    RightTurn,
    LeftTurn,
    CorridorStairs,
    TBalcony,
    StalkRoom,
}

/// A piece box at a position heading `o` (0 south, 1 west, 2 north, 3 east), with the side
/// and height offsets and the size of the piece seen facing south.
fn oriented(x: i32, y: i32, z: i32, ox: i32, oy: i32, w: i32, h: i32, d: i32, o: i32) -> BlockBox {
    let (y0, y1) = (y + oy, y + oy + h - 1);
    let (min, max) = match o {
        1 => ([x - d + 1, y0, z + ox], [x, y1, z + ox + w - 1]),
        2 => ([x + ox, y0, z - d + 1], [x + ox + w - 1, y1, z]),
        3 => ([x, y0, z + ox], [x + d - 1, y1, z + ox + w - 1]),
        _ => ([x + ox, y0, z], [x + ox + w - 1, y1, z + d - 1]),
    };
    BlockBox { min, max }
}

#[derive(Debug, Clone)]
pub(super) struct Piece {
    pub kind: Kind,
    pub bounds: BlockBox,
    /// 0 south, 1 west, 2 north, 3 east.
    pub orient: i32,
    depth: i32,
    /// A turn holding a chest.
    pub chest: bool,
    /// An end filler's random seed.
    pub seed: u32,
}

impl Piece {
    /// A piece position in the world.
    pub fn world(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        let b = self.bounds;
        match self.orient {
            1 => [b.max[0] - z, b.min[1] + y, b.min[2] + x],
            2 => [b.min[0] + x, b.min[1] + y, b.max[2] - z],
            3 => [b.min[0] + z, b.min[1] + y, b.min[2] + x],
            _ => [b.min[0] + x, b.min[1] + y, b.min[2] + z],
        }
    }
}

pub(super) struct Fortress {
    pub pieces: Vec<Piece>,
    pub bounds: BlockBox,
}

/// One entry of a piece list.
#[derive(Debug, Clone, Copy)]
struct Weight {
    kind: Kind,
    weight: i32,
    max: i32,
    /// May follow a piece of its own kind.
    row: bool,
    placed: i32,
}

const fn weight(kind: Kind, weight: i32, max: i32, row: bool) -> Weight {
    Weight { kind, weight, max, row, placed: 0 }
}

struct Layout {
    pieces: Vec<Piece>,
    /// Indices of pieces waiting for their children.
    pending: Vec<usize>,
    bridge: Vec<Weight>,
    castle: Vec<Weight>,
    prev: Option<Kind>,
    start: BlockBox,
}

impl Nether {
    /// The candidate chunk of a grid region, and the random it was drawn from, which the start
    /// goes on with.
    pub(super) fn complex_start(&self, rx: i32, rz: i32) -> (i32, i32, Mt) {
        let mut random = Mt::new(region_seed(self.seed, SALT, rx, rz));
        let x = SPACING * rx + random.int_n(RANGE);
        let z = SPACING * rz + random.int_n(RANGE);
        (x, z, random)
    }

    /// The biome test: the four columns 2 blocks either way of the chunk's corner all pass.
    pub(super) fn complex_biomes(&self, cx: i32, cz: i32, ok: impl Fn(u16) -> bool) -> bool {
        [cx * 16 - 2, cx * 16 + 2]
            .iter()
            .all(|&x| [cz * 16 - 2, cz * 16 + 2].iter().all(|&z| ok(self.biomes.column(x, z))))
    }

    /// The random a fortress starting in a chunk goes on with, if one does. A fortress may
    /// stand in every Nether biome; a third of the grid's starts are fortresses.
    pub(super) fn fortress_random(&self, cx: i32, cz: i32) -> Option<Mt> {
        let (sx, sz, mut random) =
            self.complex_start(cx.div_euclid(SPACING), cz.div_euclid(SPACING));
        if (sx, sz) != (cx, cz) || !self.complex_biomes(cx, cz, |_| true) {
            return None;
        }
        (random.int_n(KINDS) < FORTRESS_KINDS).then_some(random)
    }

    /// The fortress starting in a chunk, laid out once.
    fn fortress_at(&self, cx: i32, cz: i32) -> Arc<Option<Fortress>> {
        self.fortresses.get((cx, cz), START_CACHE, || {
            self.fortress_random(cx, cz).map(|mut random| lay(cx, cz, &mut random))
        })
    }

    /// Calls `f` with every fortress whose box reaches a chunk, in start chunk order, x first,
    /// as BDS walks the chunks around it.
    pub(super) fn fortresses_near(
        &self,
        cx: i32,
        cz: i32,
        chunk: &BlockBox,
        mut f: impl FnMut(&Fortress),
    ) {
        let (rx0, rz0) = ((cx - REACH).div_euclid(SPACING), (cz - REACH).div_euclid(SPACING));
        let (rx1, rz1) = ((cx + REACH).div_euclid(SPACING), (cz + REACH).div_euclid(SPACING));
        let mut starts = Vec::new();
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz, _) = self.complex_start(rx, rz);
                if (sx - cx).abs() <= REACH && (sz - cz).abs() <= REACH {
                    starts.push((sx, sz));
                }
            }
        }
        starts.sort_unstable();
        for (sx, sz) in starts {
            let fortress = self.fortress_at(sx, sz);
            if let Some(fortress) =
                fortress.as_ref().as_ref().filter(|f| f.bounds.intersects(chunk))
            {
                f(fortress);
            }
        }
    }
}

/// The start: a bridge crossing at y 64 and the pieces grown from it, then moved to a random
/// height between 48 and 70.
fn lay(cx: i32, cz: i32, random: &mut Mt) -> Fortress {
    use Kind::*;
    let start_box =
        BlockBox { min: [cx * 16 + 2, 64, cz * 16 + 2], max: [cx * 16 + 20, 73, cz * 16 + 20] };
    let start = Piece {
        kind: Start,
        bounds: start_box,
        orient: random.int_n(4),
        depth: 0,
        chest: false,
        seed: 0,
    };
    let mut l = Layout {
        pieces: vec![start],
        pending: Vec::new(),
        bridge: vec![
            weight(BridgeStraight, 30, 0, true),
            weight(BridgeCrossing, 10, 4, false),
            weight(RoomCrossing, 10, 4, false),
            weight(StairsRoom, 10, 3, false),
            weight(MonsterThrone, 5, 2, false),
            weight(CastleEntrance, 5, 1, false),
        ],
        castle: vec![
            weight(Corridor, 25, 0, true),
            weight(CorridorCrossing, 15, 5, false),
            weight(RightTurn, 5, 10, false),
            weight(LeftTurn, 5, 10, false),
            weight(CorridorStairs, 10, 3, true),
            weight(TBalcony, 7, 2, false),
            weight(StalkRoom, 5, 2, false),
        ],
        prev: None,
        start: start_box,
    };
    l.children(0, random);
    while !l.pending.is_empty() {
        let i = random.int_n(l.pending.len() as i32) as usize;
        let p = l.pending.remove(i);
        l.children(p, random);
    }
    let mut bounds = l.pieces[0].bounds;
    for p in &l.pieces[1..] {
        bounds = bounds.union(&p.bounds);
    }
    // The box's bottom goes between the sea level plus 16 and plus 38, less its height.
    let mut y = SEA_LEVEL + 16;
    let span = bounds.min[1] + SEA_LEVEL + 38 - bounds.max[1] - (SEA_LEVEL + 16);
    if span >= 2 {
        y += random.int_n(span);
    }
    let dy = y - bounds.min[1];
    for p in &mut l.pieces {
        p.bounds = p.bounds.raise(dy);
    }
    Fortress { pieces: l.pieces, bounds: bounds.raise(dy) }
}

impl Layout {
    fn collides(&self, b: &BlockBox) -> bool {
        self.pieces.iter().any(|p| p.bounds.intersects(b))
    }

    fn add(&mut self, p: Piece) {
        self.pieces.push(p);
        self.pending.push(self.pieces.len() - 1);
    }

    /// The end filler at a position, if its box is high enough and free.
    fn filler(&self, random: &mut Mt, [x, y, z]: [i32; 3], o: i32, depth: i32) -> Option<Piece> {
        let bounds = oriented(x, y, z, -1, -3, 5, 10, 8, o);
        if bounds.min[1] < 11 || self.collides(&bounds) {
            return None;
        }
        Some(Piece {
            kind: Kind::EndFiller,
            bounds,
            orient: o,
            depth,
            chest: false,
            seed: random.next_u32() >> 1,
        })
    }

    /// A piece of a kind at a position, if its box is high enough and free.
    fn create(
        &self,
        kind: Kind,
        random: &mut Mt,
        [x, y, z]: [i32; 3],
        o: i32,
        depth: i32,
    ) -> Option<Piece> {
        use Kind::*;
        let b = |ox, oy, w, h, d| oriented(x, y, z, ox, oy, w, h, d, o);
        let bounds = match kind {
            BridgeStraight => b(-1, -3, 5, 10, 19),
            BridgeCrossing => b(-8, -3, 19, 10, 19),
            RoomCrossing => b(-2, 0, 7, 9, 7),
            StairsRoom => b(-2, 0, 7, 11, 7),
            MonsterThrone => b(-2, 0, 7, 8, 9),
            CastleEntrance | StalkRoom => b(-5, -3, 13, 14, 13),
            Corridor | CorridorCrossing | RightTurn | LeftTurn => b(-1, 0, 5, 7, 5),
            CorridorStairs => b(-1, -7, 5, 14, 10),
            TBalcony => b(-3, 0, 9, 7, 9),
            Start | EndFiller => return None,
        };
        if bounds.min[1] < 11 || self.collides(&bounds) {
            return None;
        }
        let chest = matches!(kind, RightTurn | LeftTurn) && random.int_n(3) == 0;
        Some(Piece { kind, bounds, orient: o, depth, chest, seed: 0 })
    }

    /// Picks and adds the piece at a position heading `o`, from the castle list or the bridge
    /// list.
    fn next(&mut self, random: &mut Mt, pos: [i32; 3], o: i32, depth: i32, castle: bool) {
        if (pos[0] - self.start.min[0]).abs() > 112 || (pos[2] - self.start.min[2]).abs() > 112 {
            if let Some(p) = self.filler(random, pos, o, depth) {
                self.add(p);
            }
            return;
        }
        let list = if castle { &self.castle } else { &self.bridge };
        let open = list.iter().any(|w| w.max > 0 && w.placed < w.max);
        let total: i32 = list.iter().map(|w| w.weight).sum();
        if depth <= 29 && open && total > 0 {
            for _ in 0..5 {
                let mut left = random.int_n(total);
                let len = if castle { self.castle.len() } else { self.bridge.len() };
                for i in 0..len {
                    let w = if castle { self.castle[i] } else { self.bridge[i] };
                    left -= w.weight;
                    if left >= 0 {
                        continue;
                    }
                    if w.max != 0 && w.placed >= w.max || Some(w.kind) == self.prev && !w.row {
                        break;
                    }
                    let Some(p) = self.create(w.kind, random, pos, o, depth + 1) else { continue };
                    let list = if castle { &mut self.castle } else { &mut self.bridge };
                    list[i].placed += 1;
                    self.prev = Some(w.kind);
                    if list[i].max != 0 && list[i].placed >= list[i].max {
                        list.remove(i);
                    }
                    self.add(p);
                    return;
                }
            }
        }
        if let Some(p) = self.filler(random, pos, o, depth + 1) {
            self.add(p);
        }
    }

    /// A child beyond the piece's far end.
    fn forward(&mut self, p: usize, random: &mut Mt, x_off: i32, y_off: i32, castle: bool) {
        let (b, depth) = (self.pieces[p].bounds, self.pieces[p].depth);
        let (pos, o) = match self.pieces[p].orient {
            0 => ([b.min[0] + x_off, b.min[1] + y_off, b.max[2] + 1], 0),
            1 => ([b.min[0] - 1, b.min[1] + y_off, b.min[2] + x_off], 1),
            2 => ([b.min[0] + x_off, b.min[1] + y_off, b.min[2] - 1], 2),
            _ => ([b.max[0] + 1, b.min[1] + y_off, b.min[2] + x_off], 3),
        };
        self.next(random, pos, o, depth, castle);
    }

    fn left(&mut self, p: usize, random: &mut Mt, y_off: i32, z_off: i32, castle: bool) {
        let (b, depth) = (self.pieces[p].bounds, self.pieces[p].depth);
        let (pos, o) = match self.pieces[p].orient {
            0 | 2 => ([b.min[0] - 1, b.min[1] + y_off, b.min[2] + z_off], 1),
            _ => ([b.min[0] + z_off, b.min[1] + y_off, b.min[2] - 1], 2),
        };
        self.next(random, pos, o, depth, castle);
    }

    fn right(&mut self, p: usize, random: &mut Mt, y_off: i32, z_off: i32, castle: bool) {
        let (b, depth) = (self.pieces[p].bounds, self.pieces[p].depth);
        let (pos, o) = match self.pieces[p].orient {
            0 | 2 => ([b.max[0] + 1, b.min[1] + y_off, b.min[2] + z_off], 3),
            _ => ([b.min[0] + z_off, b.min[1] + y_off, b.max[2] + 1], 0),
        };
        self.next(random, pos, o, depth, castle);
    }

    /// A piece's children, in BDS's order.
    fn children(&mut self, p: usize, random: &mut Mt) {
        use Kind::*;
        match self.pieces[p].kind {
            Start | BridgeCrossing => {
                self.forward(p, random, 8, 3, false);
                self.left(p, random, 3, 8, false);
                self.right(p, random, 3, 8, false);
            }
            BridgeStraight => self.forward(p, random, 1, 3, false),
            RoomCrossing => {
                self.forward(p, random, 2, 0, false);
                self.left(p, random, 0, 2, false);
                self.right(p, random, 0, 2, false);
            }
            StairsRoom => self.right(p, random, 6, 2, false),
            CastleEntrance => self.forward(p, random, 5, 3, true),
            StalkRoom => {
                self.forward(p, random, 5, 3, true);
                self.forward(p, random, 5, 11, true);
            }
            Corridor | CorridorStairs => self.forward(p, random, 1, 0, true),
            CorridorCrossing => {
                self.forward(p, random, 1, 0, true);
                self.left(p, random, 0, 1, true);
                self.right(p, random, 0, 1, true);
            }
            RightTurn => self.right(p, random, 0, 1, true),
            LeftTurn => self.left(p, random, 0, 1, true),
            TBalcony => {
                let off = if matches!(self.pieces[p].orient, 1 | 2) { 5 } else { 1 };
                let castle = random.int_n(8) > 0;
                self.left(p, random, 0, off, castle);
                let castle = random.int_n(8) > 0;
                self.right(p, random, 0, off, castle);
            }
            MonsterThrone | EndFiller => {}
        }
    }
}
