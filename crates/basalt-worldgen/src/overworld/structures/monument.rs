//! Ocean monuments, written from Helix's overworld/monument.go (BDS 1.26.52: the start
//! sub_4E5EAA0 and sub_4E5EC70, MonumentBuilding sub_4E5FB80 with postProcess sub_4E63B10 and
//! wing sub_4E6B560, and its rooms sub_4E6C260 to sub_4E7B8B0). The layout is Java's
//! OceanMonumentPieces; Bedrock differs in:
//!
//! - the start's random is reseeded from the world seed and two floats scaled by the chunk;
//! - the room list is shuffled by a fresh random seeded like the start's;
//! - water boxes set water below sea level and air above, whatever was there;
//! - the double Y room's floor takes its opening from the south side.
//!
//! Its three elder guardians are recorded as BDS spawns them; the other guardians are BDS's
//! natural spawns, not the structure's.

use std::sync::Arc;

use super::ocean::MONUMENT_GRID;
use super::{Build, Structures, Target, Terrain};
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::rand::Mt;
use crate::structure::{BlockBox, MobSpawn, population_seed};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Building,
    Entry,
    Core,
    Simple,
    SimpleTop,
    DoubleX,
    DoubleY,
    DoubleZ,
    DoubleXY,
    DoubleYZ,
    Wing,
    Penthouse,
}

/// Room directions, as Bedrock's 3D data values.
const DOWN: usize = 0;
const UP: usize = 1;
const NORTH: usize = 2;
const SOUTH: usize = 3;
const WEST: usize = 4;
const EAST: usize = 5;
const OPPOSITE: [usize; 6] = [UP, DOWN, SOUTH, NORTH, EAST, WEST];

/// A room of the monument's grid; rooms link to each other by index into the monument's list.
#[derive(Debug, Clone, Default)]
struct Room {
    index: i32,
    conn: [Option<usize>; 6],
    open: u8,
    claimed: bool,
    source: bool,
    scan: i32,
}

impl Room {
    fn has(&self, d: usize) -> bool {
        self.open >> d & 1 != 0
    }
}

#[derive(Debug, Clone)]
struct Piece {
    kind: Kind,
    bounds: BlockBox,
    room: Option<usize>,
    design: i32,
}

pub(super) struct Monument {
    orient: i32,
    rooms: Vec<Room>,
    /// The building first, then its children in order.
    pieces: Vec<Piece>,
}

fn connect(rooms: &mut [Room], a: usize, d: usize, b: usize) {
    rooms[a].conn[d] = Some(b);
    rooms[b].conn[OPPOSITE[d]] = Some(a);
}

fn find_source(rooms: &mut [Room], i: usize, scan: i32) -> bool {
    if rooms[i].source {
        return true;
    }
    rooms[i].scan = scan;
    for d in 0..6 {
        let Some(c) = rooms[i].conn[d] else { continue };
        if rooms[i].has(d) && rooms[c].scan != scan && find_source(rooms, c, scan) {
            return true;
        }
    }
    false
}

/// The piece position to world turns of a monument (OceanMonumentPiece getWorldX/Z).
#[derive(Clone, Copy)]
struct Frame {
    bounds: BlockBox,
    orient: i32,
}

impl Frame {
    fn wx(&self, x: i32, z: i32) -> i32 {
        match self.orient {
            2 | 3 => self.bounds.min[0] + x,
            4 => self.bounds.max[0] - z,
            5 => self.bounds.min[0] + z,
            _ => x,
        }
    }

    fn wz(&self, x: i32, z: i32) -> i32 {
        match self.orient {
            4 | 5 => self.bounds.min[2] + x,
            3 => self.bounds.min[2] + z,
            2 => self.bounds.max[2] - z,
            _ => z,
        }
    }

    fn wy(&self, y: i32) -> i32 {
        self.bounds.min[1] + y
    }

    /// The world box between two corners of the piece.
    fn corners(&self, a: [i32; 3], b: [i32; 3]) -> BlockBox {
        let (x0, z0, x1, z1) =
            (self.wx(a[0], a[2]), self.wz(a[0], a[2]), self.wx(b[0], b[2]), self.wz(b[0], b[2]));
        BlockBox::new([x0, self.wy(a[1]), z0], [x1, self.wy(b[1]), z1])
    }
}

impl Monument {
    /// A room piece's box from its grid index (sub_4E5F3D0), before the building moves it.
    fn room_box(&self, room: &Room, sx: i32, sy: i32, sz: i32) -> BlockBox {
        let i = room.index;
        let (gx, gz, gy) = (i % 5, i / 5 % 5, i / 25);
        let (w, d) = if self.orient != 2 && self.orient != 3 { (sz, sx) } else { (sx, sz) };
        let (x, z) = match self.orient {
            4 => (1 - 8 * (sz + gz), 8 * gx),
            3 => (8 * gx, 8 * gz),
            2 => (8 * gx, 1 - 8 * (sz + gz)),
            _ => (8 * gz, 8 * gx),
        };
        BlockBox { min: [x, 4 * gy, z], max: [x + 8 * w - 1, 4 * gy + 4 * sy - 1, z + 8 * d - 1] }
    }

    fn room_piece(&self, kind: Kind, room: usize, sx: i32, sy: i32, sz: i32) -> Piece {
        Piece {
            kind,
            bounds: self.room_box(&self.rooms[room], sx, sy, sz),
            room: Some(room),
            design: 0,
        }
    }
}

impl Structures {
    /// The seed of the start's random (sub_4E5EC70).
    fn monument_start_seed(&self, chunk_x: i32, chunk_z: i32) -> u32 {
        let mut random = Mt::new(self.seed as u32);
        let f1 = random.float();
        let f2 = random.float();
        (self.seed as u32)
            ^ (f2 * chunk_z as f32) as i64 as u32
            ^ (f1 * chunk_x as f32) as i64 as u32
    }

    /// The monument starting in a chunk, laid out once.
    fn monument_at(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Arc<Option<Monument>> {
        self.monuments.get((chunk_x, chunk_z), super::START_CACHE, || {
            self.is_monument_chunk(t, chunk_x, chunk_z).then(|| self.lay_monument(chunk_x, chunk_z))
        })
    }

    fn lay_monument(&self, chunk_x: i32, chunk_z: i32) -> Monument {
        let seed = self.monument_start_seed(chunk_x, chunk_z);
        let mut random = Mt::new(seed);
        let orient = random.int_n(4) + 2;
        let (x, z) = (chunk_x * 16 - 21, chunk_z * 16 - 21);
        let building =
            BlockBox { min: [x, SEA_LEVEL - 24, z], max: [x + 57, SEA_LEVEL - 2, z + 57] };

        // The room grid: two 5 x 4 floors and a 3 x 2 top floor.
        let mut rooms: Vec<Room> = Vec::new();
        let mut grid: [Option<usize>; 75] = [None; 75];
        let add = |rooms: &mut Vec<Room>, index: i32| {
            rooms.push(Room { index, ..Room::default() });
            rooms.len() - 1
        };
        for i in 0..5 {
            for z in 0..4 {
                grid[i + 5 * z] = Some(add(&mut rooms, (i + 5 * z) as i32));
            }
        }
        for i in 0..5 {
            for z in 0..4 {
                grid[25 + i + 5 * z] = Some(add(&mut rooms, (25 + i + 5 * z) as i32));
            }
        }
        for i in 1..4 {
            for z in 0..2 {
                grid[50 + i + 5 * z] = Some(add(&mut rooms, (50 + i + 5 * z) as i32));
            }
        }
        // BDS swaps the direction of a link along z, so north is z + 1 in the grid.
        let step: [[i32; 3]; 6] =
            [[0, -1, 0], [0, 1, 0], [0, 0, 1], [0, 0, -1], [-1, 0, 0], [1, 0, 0]];
        for xi in 0..5i32 {
            for zi in 0..5i32 {
                for yi in 0..3i32 {
                    let Some(room) = grid[(xi + 5 * zi + 25 * yi) as usize] else { continue };
                    for d in [1, 0, 2, 3, 4, 5] {
                        let (nx, ny, nz) = (xi + step[d][0], yi + step[d][1], zi + step[d][2]);
                        if !(0..5).contains(&nx) || !(0..5).contains(&nz) || !(0..3).contains(&ny) {
                            continue;
                        }
                        if let Some(other) = grid[(nx + 5 * nz + 25 * ny) as usize] {
                            connect(&mut rooms, room, d, other);
                        }
                    }
                }
            }
        }
        let top = add(&mut rooms, 1003);
        let left = add(&mut rooms, 1001);
        let right = add(&mut rooms, 1002);
        let g = |i: usize| grid[i].expect("a grid room");
        connect(&mut rooms, g(52), UP, top);
        connect(&mut rooms, g(25), SOUTH, left);
        connect(&mut rooms, g(29), SOUTH, right);
        for r in [top, left, right] {
            rooms[r].claimed = true;
        }
        let source = g(2);
        rooms[source].source = true;
        let core = g(10 + random.int_n(4) as usize);
        let link = |rooms: &[Room], r: usize, d: usize| rooms[r].conn[d].expect("a linked room");
        let e = link(&rooms, core, EAST);
        let n = link(&rooms, core, NORTH);
        let en = link(&rooms, e, NORTH);
        for r in [
            core,
            e,
            n,
            en,
            link(&rooms, core, UP),
            link(&rooms, e, UP),
            link(&rooms, n, UP),
            link(&rooms, en, UP),
        ] {
            rooms[r].claimed = true;
        }

        let mut list: Vec<usize> = grid.iter().flatten().copied().collect();
        for &r in &list {
            let open = (0..6).filter(|&d| rooms[r].conn[d].is_some()).fold(0u8, |o, d| o | 1 << d);
            rooms[r].open = open;
        }
        rooms[top].open =
            (0..6).filter(|&d| rooms[top].conn[d].is_some()).fold(0u8, |o, d| o | 1 << d);
        let mut shuffle = Mt::new(seed);
        for i in (1..list.len()).rev() {
            let j = shuffle.int_n(i as i32) as usize;
            list.swap(i, j);
        }
        let mut scan = 1;
        for &r in &list {
            let mut removed = 0;
            let mut tries = 0;
            while tries < 5 && removed < 2 {
                tries += 1;
                let k = random.int_n(6) as usize;
                if !rooms[r].has(k) {
                    continue;
                }
                let opp = OPPOSITE[k];
                let other = rooms[r].conn[k].expect("an open side links a room");
                rooms[r].open &= !(1 << k);
                rooms[other].open &= !(1 << opp);
                let a = scan;
                scan += 1;
                if find_source(&mut rooms, r, a) {
                    let b = scan;
                    scan += 1;
                    if find_source(&mut rooms, other, b) {
                        removed += 1;
                        continue;
                    }
                }
                rooms[r].open |= 1 << k;
                rooms[other].open |= 1 << opp;
            }
        }
        list.extend([top, left, right]);
        rooms[source].claimed = true;

        let mut m = Monument { orient, rooms, pieces: Vec::new() };
        // Children in BDS's order: entry, core, the fitted rooms, then the wings and penthouse.
        let mut children = vec![
            m.room_piece(Kind::Entry, source, 1, 1, 1),
            m.room_piece(Kind::Core, core, 2, 2, 2),
        ];
        for &r in &list {
            if m.rooms[r].claimed || m.rooms[r].index > 74 {
                continue;
            }
            let rooms = &m.rooms;
            let free = |d: usize| rooms[r].has(d) && !rooms[rooms[r].conn[d].unwrap_or(r)].claimed;
            let then = |a: usize, d: usize| rooms[a].conn[d];
            let up_of = |d: usize| {
                let side = then(r, d)?;
                (rooms[side].has(UP) && !rooms[then(side, UP)?].claimed)
                    .then_some((side, then(side, UP)?))
            };
            let (kind, claim, size): (Kind, Vec<usize>, [i32; 3]) =
                if free(EAST) && free(UP) && up_of(EAST).is_some() {
                    let (e, eu) = up_of(EAST).expect("checked");
                    (Kind::DoubleXY, vec![r, e, then(r, UP).expect("free"), eu], [2, 2, 1])
                } else if free(NORTH) && free(UP) && up_of(NORTH).is_some() {
                    let (n, nu) = up_of(NORTH).expect("checked");
                    (Kind::DoubleYZ, vec![r, n, then(r, UP).expect("free"), nu], [1, 2, 2])
                } else if free(NORTH) {
                    (Kind::DoubleZ, vec![r, then(r, NORTH).expect("free")], [1, 1, 2])
                } else if free(EAST) {
                    (Kind::DoubleX, vec![r, then(r, EAST).expect("free")], [2, 1, 1])
                } else if free(UP) {
                    (Kind::DoubleY, vec![r, then(r, UP).expect("free")], [1, 2, 1])
                } else if rooms[r].open & 0x3E == 0 {
                    (Kind::SimpleTop, vec![r], [1, 1, 1])
                } else {
                    (Kind::Simple, vec![r], [1, 1, 1])
                };
            for c in claim {
                m.rooms[c].claimed = true;
            }
            let mut piece = m.room_piece(kind, r, size[0], size[1], size[2]);
            if kind == Kind::Simple {
                piece.design = random.int_n(3);
            }
            children.push(piece);
        }
        let frame = Frame { bounds: building, orient };
        let (dx, dz) = (frame.wx(9, 22), frame.wz(9, 22));
        for c in &mut children {
            let b = &mut c.bounds;
            b.min = [b.min[0] + dx, b.min[1] + building.min[1], b.min[2] + dz];
            b.max = [b.max[0] + dx, b.max[1] + building.min[1], b.max[2] + dz];
        }
        let design = (random.next_u32() >> 1) as i32 & 1;
        let piece = |kind, bounds, design| Piece { kind, bounds, room: None, design };
        children.push(piece(Kind::Wing, frame.corners([1, 1, 1], [23, 8, 21]), design));
        children.push(piece(Kind::Wing, frame.corners([34, 1, 1], [56, 8, 21]), design ^ 1));
        children.push(piece(Kind::Penthouse, frame.corners([22, 13, 22], [35, 17, 35]), 0));
        m.pieces = std::iter::once(piece(Kind::Building, building, 0)).chain(children).collect();
        m
    }

    /// Writes the monuments whose building reaches a chunk; a building spans chunks two either
    /// side of its start.
    pub(super) fn place_monuments(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let (rx0, rz0) = MONUMENT_GRID.region(chunk_x - 2, chunk_z - 2);
        let (rx1, rz1) = MONUMENT_GRID.region(chunk_x + 2, chunk_z + 2);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = self.monument_pick(rx, rz);
                if (sx - chunk_x).abs() > 2 || (sz - chunk_z).abs() > 2 {
                    continue;
                }
                let m = self.monument_at(t, sx, sz);
                let Some(m) = m.as_ref().as_ref().filter(|m| m.pieces[0].bounds.intersects(&chunk))
                else {
                    continue;
                };
                let mut b = MonBuild::new(self.build(target, chunk_x, chunk_z), m);
                // The pieces draw from the chunk's random.
                b.b.random.reseed(population_seed(self.seed, chunk_x, chunk_z));
                b.frame.bounds = m.pieces[0].bounds;
                b.building();
                for p in &m.pieces[1..] {
                    if !p.bounds.intersects(&b.b.bounds) {
                        continue;
                    }
                    b.frame.bounds = p.bounds;
                    let room = p.room;
                    match p.kind {
                        Kind::Entry => b.entry(room.expect("a room")),
                        Kind::Core => b.core(),
                        Kind::Simple => b.simple(room.expect("a room"), p.design),
                        Kind::SimpleTop => b.simple_top(room.expect("a room")),
                        Kind::DoubleX => b.double_x(room.expect("a room")),
                        Kind::DoubleY => b.double_y(room.expect("a room")),
                        Kind::DoubleZ => b.double_z(room.expect("a room")),
                        Kind::DoubleXY => b.double_xy(room.expect("a room")),
                        Kind::DoubleYZ => b.double_yz(room.expect("a room")),
                        Kind::Wing => b.wing(p.design),
                        Kind::Penthouse => b.penthouse(),
                        Kind::Building => {}
                    }
                }
            }
        }
    }
}

/// Building monument pieces into one chunk, turning piece positions by the orientation.
struct MonBuild<'a> {
    b: Build<'a>,
    m: &'a Monument,
    frame: Frame,
    gray: u16,
    light: u16,
    black: u16,
    lamp: u16,
}

impl<'a> MonBuild<'a> {
    fn new(b: Build<'a>, m: &'a Monument) -> Self {
        let id = |name: &str| b.s.id(name);
        Self {
            gray: id("prismarine"),
            light: id("prismarine_bricks"),
            black: id("dark_prismarine"),
            lamp: id("sea_lantern"),
            frame: Frame { bounds: m.pieces[0].bounds, orient: m.orient },
            m,
            b,
        }
    }

    fn room(&self, i: usize) -> &'a Room {
        &self.m.rooms[i]
    }

    fn link(&self, i: usize, d: usize) -> Option<usize> {
        self.m.rooms[i].conn[d]
    }

    fn world(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        [self.frame.wx(x, z), self.frame.wy(y), self.frame.wz(x, z)]
    }

    /// An elder guardian in the middle of the block at piece position (x, 1, z), recorded by
    /// the chunk holding the piece's middle: the wings' and penthouse's postProcessMobsAt
    /// (sub_5367300, sub_5367E70, spawning through sub_534D8F0).
    fn elder(&mut self, x: i32, z: i32) {
        let b = self.frame.bounds;
        let middle = |axis: usize| b.min[axis] + (b.max[axis] - b.min[axis] + 1) / 2;
        if !self.b.bounds.contains([middle(0), middle(1), middle(2)]) {
            return;
        }
        let p = self.world(x, 1, z);
        let mut elder = MobSpawn::at(p, "minecraft:elder_guardian", "", "structure");
        elder.pos = [f64::from(p[0]) + 0.5, f64::from(p[1]), f64::from(p[2]) + 0.5];
        self.b.base.mobs.push(elder);
    }

    /// The block at a piece position, air outside the chunk.
    fn at(&self, x: i32, y: i32, z: i32) -> u16 {
        let p = self.world(x, y, z);
        if self.b.bounds.contains(p) { self.b.at(p) } else { self.b.s.world.air }
    }

    /// placeBlock (sub_D2604A0).
    fn set(&mut self, block: u16, x: i32, y: i32, z: i32) {
        let p = self.world(x, y, z);
        if self.b.set_world(p, block) {
            self.b.drop_entity(p);
        }
    }

    /// generateBox with one block for edge and inside.
    fn fill(&mut self, from: [i32; 3], to: [i32; 3], block: u16) {
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    self.set(block, x, y, z);
                }
            }
        }
    }

    /// Water below sea level, air above.
    fn wa(&mut self, x: i32, y: i32, z: i32) {
        let block =
            if self.frame.wy(y) < SEA_LEVEL { self.b.s.world.water } else { self.b.s.world.air };
        self.set(block, x, y, z);
    }

    fn wa_fill(&mut self, from: [i32; 3], to: [i32; 3]) {
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    self.wa(x, y, z);
                }
            }
        }
    }

    /// generateBoxOnFillOnly: `block` where the block is water.
    fn if_water(&mut self, block: u16, x0: i32, y: i32, z0: i32, x1: i32, z1: i32) {
        for x in x0..=x1 {
            for z in z0..=z1 {
                if self.b.s.is_water(self.at(x, y, z)) {
                    self.set(block, x, y, z);
                }
            }
        }
    }

    /// Whether the piece area between two corners reaches the chunk (chunkIntersects).
    fn hits(&self, x0: i32, z0: i32, x1: i32, z1: i32) -> bool {
        let (ax, az, bx, bz) = (
            self.frame.wx(x0, z0),
            self.frame.wz(x0, z0),
            self.frame.wx(x1, z1),
            self.frame.wz(x1, z1),
        );
        let c = self.b.bounds;
        c.max[0] >= ax.min(bx)
            && c.min[0] <= ax.max(bx)
            && c.max[2] >= az.min(bz)
            && c.min[2] <= az.max(bz)
    }

    /// generateDefaultFloor (sub_4E5F680).
    fn floor(&mut self, x: i32, z: i32, open: bool) {
        let (gray, light) = (self.gray, self.light);
        if !open {
            self.fill([x, 0, z], [x + 7, 0, z + 7], gray);
            return;
        }
        self.fill([x, 0, z], [x + 2, 0, z + 7], gray);
        self.fill([x + 5, 0, z], [x + 7, 0, z + 7], gray);
        self.fill([x + 3, 0, z], [x + 4, 0, z + 2], gray);
        self.fill([x + 3, 0, z + 5], [x + 4, 0, z + 7], gray);
        self.fill([x + 3, 0, z + 2], [x + 4, 0, z + 2], light);
        self.fill([x + 3, 0, z + 5], [x + 4, 0, z + 5], light);
        self.fill([x + 2, 0, z + 3], [x + 2, 0, z + 4], light);
        self.fill([x + 5, 0, z + 3], [x + 5, 0, z + 4], light);
    }

    /// MonumentBuilding's own blocks (sub_4E63B10).
    fn building(&mut self) {
        let (gray, light, black, lamp) = (self.gray, self.light, self.black, self.lamp);
        self.wing_shell(false, 0);
        self.wing_shell(true, 33);
        if self.hits(22, 5, 35, 17) {
            self.wa_fill([25, 0, 0], [32, 8, 20]);
            let mut z = 5;
            while z != 21 {
                self.fill([24, 2, z], [24, 4, z], light);
                self.fill([22, 4, z], [23, 4, z], light);
                self.set(light, 25, 5, z);
                self.set(light, 26, 6, z);
                self.set(lamp, 26, 5, z);
                self.fill([33, 2, z], [33, 4, z], light);
                self.fill([34, 4, z], [35, 4, z], light);
                self.set(light, 32, 5, z);
                self.set(light, 31, 6, z);
                self.set(lamp, 31, 5, z);
                self.fill([27, 6, z], [30, 6, z], gray);
                z += 4;
            }
        }
        if self.hits(15, 20, 42, 21) {
            self.fill([15, 0, 21], [42, 0, 21], gray);
            self.wa_fill([26, 1, 21], [31, 3, 21]);
            self.fill([21, 12, 21], [36, 12, 21], gray);
            self.fill([17, 11, 21], [40, 11, 21], gray);
            self.fill([16, 10, 21], [41, 10, 21], gray);
            self.fill([15, 7, 21], [42, 9, 21], gray);
            self.fill([16, 6, 21], [41, 6, 21], gray);
            self.fill([17, 5, 21], [40, 5, 21], gray);
            self.fill([21, 4, 21], [36, 4, 21], gray);
            self.fill([22, 3, 21], [26, 3, 21], gray);
            self.fill([31, 3, 21], [35, 3, 21], gray);
            self.fill([23, 2, 21], [25, 2, 21], gray);
            self.fill([32, 2, 21], [34, 2, 21], gray);
            self.fill([28, 4, 20], [29, 4, 21], light);
            for [x, y] in [[27, 3], [30, 3], [26, 2], [31, 2], [25, 1], [32, 1]] {
                self.set(light, x, y, 21);
            }
            for [x, y] in [
                [28, 6],
                [29, 6],
                [27, 7],
                [30, 7],
                [26, 8],
                [31, 8],
                [25, 9],
                [32, 9],
                [24, 10],
                [33, 10],
                [23, 11],
                [34, 11],
                [22, 12],
                [35, 12],
                [28, 9],
                [29, 9],
                [27, 10],
                [30, 10],
                [26, 11],
                [31, 11],
                [25, 12],
                [32, 12],
                [28, 12],
                [29, 12],
                [22, 8],
                [22, 9],
                [35, 8],
                [35, 9],
                [20, 8],
                [20, 9],
                [37, 8],
                [37, 9],
                [18, 8],
                [18, 9],
                [39, 8],
                [39, 9],
            ] {
                self.set(black, x, y, 21);
            }
            self.wa_fill([15, 13, 21], [42, 15, 21]);
            self.wa_fill([15, 1, 21], [15, 6, 21]);
            self.wa_fill([16, 1, 21], [16, 5, 21]);
            self.wa_fill([17, 1, 21], [20, 4, 21]);
            self.wa_fill([21, 1, 21], [21, 3, 21]);
            self.wa_fill([22, 1, 21], [22, 2, 21]);
            self.wa(23, 1, 21);
            self.wa(24, 1, 21);
            self.wa_fill([42, 1, 21], [42, 6, 21]);
            self.wa_fill([41, 1, 21], [41, 5, 21]);
            self.wa_fill([37, 1, 21], [40, 4, 21]);
            self.wa_fill([36, 1, 21], [36, 3, 21]);
            self.wa(33, 1, 21);
            self.wa(34, 1, 21);
            self.wa(35, 1, 21);
            self.wa(35, 2, 21);
        }
        if self.hits(21, 21, 36, 36) {
            self.fill([21, 0, 22], [36, 0, 36], gray);
            self.wa_fill([21, 1, 22], [36, 23, 36]);
            for i in 0..4 {
                let (l, h) = (21 + i, 36 - i);
                self.fill([l, 13 + i, l], [h, 13 + i, l], light);
                self.fill([l, 13 + i, h], [h, 13 + i, h], light);
                self.fill([l, 13 + i, l + 1], [l, 13 + i, h - 1], light);
                self.fill([h, 13 + i, l + 1], [h, 13 + i, h - 1], light);
            }
            self.fill([25, 16, 25], [32, 16, 32], gray);
            self.fill([25, 17, 25], [25, 19, 25], light);
            self.fill([32, 17, 25], [32, 19, 25], light);
            self.fill([25, 17, 32], [25, 19, 32], light);
            self.fill([32, 17, 32], [32, 19, 32], light);
            for [a, b, c, d] in
                [[26, 26, 27, 27], [26, 31, 27, 30], [31, 31, 30, 30], [31, 26, 30, 27]]
            {
                self.set(light, a, 20, b);
                self.set(light, c, 21, d);
                self.set(lamp, c, 20, d);
            }
            self.fill([28, 21, 27], [29, 21, 27], gray);
            self.fill([27, 21, 28], [27, 21, 29], gray);
            self.fill([28, 21, 30], [29, 21, 30], gray);
            self.fill([30, 21, 28], [30, 21, 29], gray);
        }
        const STEPS: [i32; 11] = [23, 26, 29, 32, 35, 38, 41, 44, 47, 50, 52];
        if self.hits(0, 21, 6, 58) {
            self.fill([0, 0, 21], [6, 0, 57], gray);
            self.wa_fill([0, 1, 21], [6, 7, 57]);
            self.fill([4, 4, 21], [6, 4, 53], gray);
            self.side_steps(0, 1);
            for z in STEPS {
                self.set(light, 5, 5, z);
            }
            self.side_steps(0, 1);
            self.fill([4, 1, 52], [6, 3, 52], gray);
            self.fill([5, 1, 51], [5, 3, 53], gray);
        }
        if self.hits(51, 21, 58, 58) {
            self.fill([51, 0, 21], [57, 0, 57], gray);
            self.wa_fill([51, 1, 21], [57, 7, 57]);
            self.fill([51, 4, 21], [53, 4, 53], gray);
            self.side_steps(57, -1);
            for z in STEPS {
                self.set(light, 52, 5, z);
            }
            self.fill([51, 1, 52], [53, 3, 52], gray);
            self.fill([52, 1, 51], [52, 3, 53], gray);
        }
        if self.hits(0, 51, 57, 57) {
            self.fill([7, 0, 51], [50, 0, 57], gray);
            self.wa_fill([7, 1, 51], [50, 10, 57]);
            for i in 0..4 {
                self.fill([1 + i, 1 + i, 57 - i], [56 - i, 1 + i, 57 - i], light);
            }
        }
        if self.hits(7, 21, 13, 54) {
            self.fill([7, 0, 21], [13, 0, 50], gray);
            self.wa_fill([7, 1, 21], [13, 10, 50]);
            self.fill([11, 8, 21], [13, 8, 53], gray);
            for i in 0..4 {
                self.fill([7 + i, 5 + i, 21], [7 + i, 5 + i, 54], light);
            }
            for z in (21..=45).step_by(3) {
                self.set(light, 12, 9, z);
            }
        }
        if self.hits(44, 21, 50, 54) {
            self.fill([44, 0, 21], [50, 0, 50], gray);
            self.wa_fill([44, 1, 21], [50, 10, 50]);
            self.fill([44, 8, 21], [46, 8, 53], gray);
            for i in 0..4 {
                self.fill([50 - i, 5 + i, 21], [50 - i, 5 + i, 54], light);
            }
            for z in (21..=45).step_by(3) {
                self.set(light, 45, 9, z);
            }
        }
        if self.hits(8, 44, 49, 54) {
            self.fill([14, 0, 44], [43, 0, 50], gray);
            self.wa_fill([14, 1, 44], [43, 10, 50]);
            for x in (12..=45).step_by(3) {
                self.set(light, x, 9, 45);
                self.set(light, x, 9, 52);
                if matches!(x, 12 | 18 | 24 | 33 | 39 | 45) {
                    for (y, z) in [
                        (9, 47),
                        (9, 50),
                        (10, 45),
                        (10, 46),
                        (10, 51),
                        (10, 52),
                        (11, 47),
                        (11, 50),
                        (12, 48),
                        (12, 49),
                    ] {
                        self.set(light, x, y, z);
                    }
                }
            }
            self.fill([8, 5, 54], [49, 5, 54], gray);
            self.fill([9, 6, 54], [48, 6, 54], gray);
            self.fill([10, 7, 54], [47, 7, 54], gray);
            self.fill([11, 8, 54], [46, 8, 54], light);
            self.fill([14, 8, 44], [43, 8, 53], gray);
        }
        if self.hits(14, 21, 20, 43) {
            self.fill([14, 0, 21], [20, 0, 43], gray);
            self.wa_fill([14, 1, 22], [20, 14, 43]);
            self.fill([18, 12, 22], [20, 12, 39], gray);
            self.fill([18, 12, 21], [20, 12, 21], light);
            for i in 0..4 {
                self.fill([14 + i, 9 + i, 21], [14 + i, 9 + i, 43 - i], light);
            }
            for z in (23..=38).step_by(3) {
                self.set(light, 19, 13, z);
            }
        }
        if self.hits(37, 21, 43, 43) {
            self.fill([37, 0, 21], [43, 0, 43], gray);
            self.wa_fill([37, 1, 22], [43, 14, 43]);
            self.fill([37, 12, 22], [39, 12, 39], gray);
            self.fill([37, 12, 21], [39, 12, 21], light);
            for i in 0..4 {
                self.fill([43 - i, 9 + i, 21], [43 - i, 9 + i, 43 - i], light);
            }
            for z in (23..=38).step_by(3) {
                self.set(light, 38, 13, z);
            }
        }
        if self.hits(15, 37, 42, 43) {
            self.fill([21, 0, 37], [36, 0, 43], gray);
            self.wa_fill([21, 1, 37], [36, 14, 43]);
            self.fill([21, 12, 37], [36, 12, 39], gray);
            for i in 0..4 {
                self.fill([15 + i, 9 + i, 43 - i], [42 - i, 9 + i, 43 - i], light);
            }
            for x in (21..=36).step_by(3) {
                self.set(light, x, 13, 38);
            }
        }
        // Pillars under the building, each column filled down to the floor.
        for j in 0..7 {
            let x = 9 * j;
            let mut k = 0;
            loop {
                if k == 0 && j == 3 {
                    k = 6;
                }
                let l = 9 * k;
                for i in 0..4 {
                    for dz in 0..4 {
                        self.set(light, x + i, 0, l + dz);
                        let w = self.world(x + i, -1, l + dz);
                        self.b.fill_down_world(light, w);
                    }
                }
                if j != 0 && j != 6 {
                    if k > 0 {
                        break;
                    }
                    k += 6;
                } else {
                    if k >= 6 {
                        break;
                    }
                    k += 1;
                }
            }
        }
        // The water ring around the building.
        for j in 0..5 {
            self.wa_fill([-1 - j, 2 * j, -1 - j], [-1 - j, 23, 58 + j]);
            self.wa_fill([58 + j, 2 * j, -1 - j], [58 + j, 23, 58 + j]);
            self.wa_fill([-j, 2 * j, -1 - j], [57 + j, 23, -1 - j]);
            self.wa_fill([-j, 2 * j, 58 + j], [57 + j, 23, 58 + j]);
        }
    }

    /// The stepped edge of a side wing, rising inward from `x0`.
    fn side_steps(&mut self, x0: i32, dir: i32) {
        for i in 0..4 {
            let x = x0 + dir * i;
            self.fill([x, 1 + i, 21], [x, 1 + i, 57 - i], self.light);
        }
    }

    /// generateWing (sub_4E6B560).
    fn wing_shell(&mut self, flip: bool, xo: i32) {
        if !self.hits(xo, 0, xo + 23, 20) {
            return;
        }
        let (gray, light) = (self.gray, self.light);
        self.fill([xo, 0, 0], [xo + 24, 0, 20], gray);
        self.wa_fill([xo, 1, 0], [xo + 24, 10, 20]);
        for i in 0..4 {
            let v = xo + 16 - i;
            self.fill([xo + i, i + 1, i], [xo + i, i + 1, 20], light);
            self.fill([xo + i + 7, i + 5, i + 7], [xo + i + 7, i + 5, 20], light);
            self.fill([v + 1, i + 5, i + 7], [v + 1, i + 5, 20], light);
            self.fill([v + 8, i + 1, i], [v + 8, i + 1, 20], light);
            self.fill([xo + i + 1, i + 1, i], [v + 7, i + 1, i], light);
            self.fill([xo + i + 8, i + 5, i + 7], [v, i + 5, i + 7], light);
        }
        self.fill([xo + 4, 4, 4], [xo + 6, 4, 20], gray);
        self.fill([xo + 7, 4, 4], [xo + 17, 4, 6], gray);
        self.fill([xo + 18, 4, 4], [xo + 20, 4, 20], gray);
        self.fill([xo + 11, 8, 11], [xo + 13, 8, 20], gray);
        self.set(light, xo + 12, 9, 12);
        self.set(light, xo + 12, 9, 15);
        self.set(light, xo + 12, 9, 18);
        let (a, c) = if flip { (xo + 19, xo + 5) } else { (xo + 5, xo + 19) };
        for z in [20, 17, 14, 11, 8, 5] {
            self.set(light, a, 5, z);
        }
        for z in [19, 16, 13, 10, 7] {
            self.set(light, c, 5, z);
        }
        let xs = if flip { [7, 10, 13, 16] } else { [17, 14, 11, 8] };
        for x in xs {
            self.set(light, xo + x, 5, 5);
        }
        self.set(light, c, 5, 5);
        self.fill([xo + 11, 1, 12], [xo + 13, 7, 12], gray);
        self.fill([xo + 12, 1, 11], [xo + 12, 7, 13], gray);
    }

    /// OceanMonumentEntryRoom (sub_4E6C260).
    fn entry(&mut self, room: usize) {
        let light = self.light;
        for (a, b) in [
            ([0, 3, 0], [2, 3, 7]),
            ([5, 3, 0], [7, 3, 7]),
            ([0, 2, 0], [1, 2, 7]),
            ([6, 2, 0], [7, 2, 7]),
            ([0, 1, 0], [0, 1, 7]),
            ([7, 1, 0], [7, 1, 7]),
            ([0, 1, 7], [7, 3, 7]),
            ([1, 1, 0], [2, 3, 0]),
            ([5, 1, 0], [6, 3, 0]),
        ] {
            self.fill(a, b, light);
        }
        let r = self.room(room);
        if r.has(NORTH) {
            self.wa_fill([3, 1, 7], [4, 2, 7]);
        }
        if r.has(WEST) {
            self.wa_fill([0, 1, 3], [1, 2, 4]);
        }
        if r.has(EAST) {
            self.wa_fill([6, 1, 3], [7, 2, 4]);
        }
    }

    /// OceanMonumentCoreRoom (sub_4E79C40).
    fn core(&mut self) {
        let (gray, light, black, lamp) = (self.gray, self.light, self.black, self.lamp);
        self.if_water(gray, 1, 8, 0, 14, 14);
        self.fill([0, 7, 0], [0, 7, 15], light);
        self.fill([15, 7, 0], [15, 7, 15], light);
        self.fill([1, 7, 0], [15, 7, 0], light);
        self.fill([1, 7, 15], [14, 7, 15], light);
        for y in 1..7 {
            let s = if y & 3 == 2 { gray } else { light };
            for (a, b) in [
                ([0, y, 0], [0, y, 1]),
                ([0, y, 6], [0, y, 9]),
                ([0, y, 14], [0, y, 15]),
                ([15, y, 0], [15, y, 1]),
                ([15, y, 6], [15, y, 9]),
                ([15, y, 14], [15, y, 15]),
                ([1, y, 0], [1, y, 0]),
                ([6, y, 0], [9, y, 0]),
                ([14, y, 0], [14, y, 0]),
                ([1, y, 15], [14, y, 15]),
            ] {
                self.fill(a, b, s);
            }
        }
        self.fill([6, 3, 6], [9, 6, 9], black);
        let gold = self.b.s.id("gold_block");
        self.fill([7, 4, 7], [8, 5, 8], gold);
        for [x, y, z] in
            [[6, 3, 6], [6, 3, 9], [9, 3, 6], [9, 3, 9], [6, 6, 6], [6, 6, 9], [9, 6, 6], [9, 6, 9]]
        {
            self.set(lamp, x, y, z);
        }
        for [x0, y0, z0, x1, y1, z1] in [
            [5, 1, 6, 5, 2, 6],
            [5, 1, 9, 5, 2, 9],
            [10, 1, 6, 10, 2, 6],
            [10, 1, 9, 10, 2, 9],
            [6, 1, 5, 6, 2, 5],
            [9, 1, 5, 9, 2, 5],
            [6, 1, 10, 6, 2, 10],
            [9, 1, 10, 9, 2, 10],
            [5, 2, 5, 5, 6, 5],
            [5, 2, 10, 5, 6, 10],
            [10, 2, 5, 10, 6, 5],
            [10, 2, 10, 10, 6, 10],
            [5, 7, 1, 5, 7, 6],
            [10, 7, 1, 10, 7, 6],
            [5, 7, 9, 5, 7, 14],
            [10, 7, 9, 10, 7, 14],
            [1, 7, 5, 6, 7, 5],
            [1, 7, 10, 6, 7, 10],
            [9, 7, 5, 14, 7, 5],
            [9, 7, 10, 14, 7, 10],
            [2, 1, 2, 2, 1, 3],
            [3, 1, 2, 3, 1, 2],
            [13, 1, 2, 13, 1, 3],
            [12, 1, 2, 12, 1, 2],
            [2, 1, 12, 2, 1, 13],
            [3, 1, 13, 3, 1, 13],
            [13, 1, 12, 13, 1, 13],
            [12, 1, 13, 12, 1, 13],
        ] {
            self.fill([x0, y0, z0], [x1, y1, z1], light);
        }
    }

    /// A 2 x 2 water opening in a wall from `y`: across x from `x0` on the south and north sides,
    /// across z from `z0` on the west and east.
    fn hole(&mut self, d: usize, y: i32, x0: i32, z0: i32) {
        if d == SOUTH || d == NORTH {
            self.wa_fill([x0, y, z0], [x0 + 1, y + 1, z0]);
        } else {
            self.wa_fill([x0, y, z0], [x0, y + 1, z0 + 1]);
        }
    }

    /// OceanMonumentSimpleRoom (sub_4E6CC20).
    fn simple(&mut self, room: usize, design: i32) {
        let (gray, light, lamp) = (self.gray, self.light, self.lamp);
        let r = self.room(room);
        if r.index >= 25 {
            self.floor(0, 0, r.has(DOWN));
        }
        if r.conn[UP].is_none() {
            self.if_water(gray, 1, 4, 1, 6, 6);
        }
        let mut pillar = false;
        if design != 0 && self.b.random.next_u32() & 0x800_0000 != 0 && r.open & 3 == 0 {
            pillar = [NORTH, SOUTH, EAST, WEST].iter().filter(|&&d| r.has(d)).count() >= 2;
        }
        match design {
            0 => {
                for (sx, sz, lx, lz) in [(0, 0, 1, 1), (5, 0, 6, 1), (0, 5, 1, 6), (5, 5, 6, 6)] {
                    self.fill([sx, 1, sz], [sx + 2, 1, sz + 2], light);
                    self.fill([sx, 3, sz], [sx + 2, 3, sz + 2], light);
                    let (wall_x, row_x) = if sx == 0 { (0, [1, 2]) } else { (7, [5, 6]) };
                    let row_z = if sz == 0 { 0 } else { 7 };
                    self.fill([wall_x, 2, sz], [wall_x, 2, sz + 2], gray);
                    self.fill([row_x[0], 2, row_z], [row_x[1], 2, row_z], gray);
                    self.set(lamp, lx, 2, lz);
                }
                if r.has(SOUTH) {
                    self.fill([3, 3, 0], [4, 3, 0], light);
                } else {
                    self.fill([3, 3, 0], [4, 3, 1], light);
                    self.fill([3, 2, 0], [4, 2, 0], gray);
                    self.fill([3, 1, 0], [4, 1, 1], light);
                }
                if r.has(NORTH) {
                    self.fill([3, 3, 7], [4, 3, 7], light);
                } else {
                    self.fill([3, 3, 6], [4, 3, 7], light);
                    self.fill([3, 2, 7], [4, 2, 7], gray);
                    self.fill([3, 1, 6], [4, 1, 7], light);
                }
                if r.has(WEST) {
                    self.fill([0, 3, 3], [0, 3, 4], light);
                } else {
                    self.fill([0, 3, 3], [1, 3, 4], light);
                    self.fill([0, 2, 3], [0, 2, 4], gray);
                    self.fill([0, 1, 3], [1, 1, 4], light);
                }
                if r.has(EAST) {
                    self.fill([7, 3, 3], [7, 3, 4], light);
                } else {
                    self.fill([6, 3, 3], [7, 3, 4], light);
                    self.fill([7, 2, 3], [7, 2, 4], gray);
                    self.fill([6, 1, 3], [7, 1, 4], light);
                }
            }
            1 => {
                for [x, z] in [[2, 2], [2, 5], [5, 5], [5, 2]] {
                    self.fill([x, 1, z], [x, 3, z], light);
                }
                for [x, z] in [[2, 2], [2, 5], [5, 5], [5, 2]] {
                    self.set(lamp, x, 2, z);
                }
                for (a, b) in [
                    ([0, 1, 0], [1, 3, 0]),
                    ([0, 1, 1], [0, 3, 1]),
                    ([0, 1, 7], [1, 3, 7]),
                    ([0, 1, 6], [0, 3, 6]),
                    ([6, 1, 7], [7, 3, 7]),
                    ([7, 1, 6], [7, 3, 6]),
                    ([6, 1, 0], [7, 3, 0]),
                    ([7, 1, 1], [7, 3, 1]),
                ] {
                    self.fill(a, b, light);
                }
                for [x, z] in [[1, 0], [0, 1], [1, 7], [0, 6], [6, 7], [7, 6], [6, 0], [7, 1]] {
                    self.set(gray, x, 2, z);
                }
                let walls = [
                    (SOUTH, [1, 0], [6, 0]),
                    (NORTH, [1, 7], [6, 7]),
                    (WEST, [0, 1], [0, 6]),
                    (EAST, [7, 1], [7, 6]),
                ];
                for (d, [ax, az], [bx, bz]) in walls {
                    if !r.has(d) {
                        self.fill([ax, 3, az], [bx, 3, bz], light);
                        self.fill([ax, 2, az], [bx, 2, bz], gray);
                        self.fill([ax, 1, az], [bx, 1, bz], light);
                    }
                }
            }
            2 => {
                self.ring();
                for (d, x, z) in [(SOUTH, 3, 0), (NORTH, 3, 7), (WEST, 0, 3), (EAST, 7, 3)] {
                    if r.has(d) {
                        self.hole(d, 1, x, z);
                    }
                }
            }
            _ => {}
        }
        if pillar {
            self.fill([3, 1, 3], [4, 1, 4], light);
            self.fill([3, 2, 3], [4, 2, 4], gray);
            self.fill([3, 3, 3], [4, 3, 4], light);
        }
    }

    /// The dark-striped wall of the simple room's third design and the simple top room.
    fn ring(&mut self) {
        let (light, black) = (self.light, self.black);
        for y in [1, 2, 3] {
            let s = if y == 2 { black } else { light };
            self.fill([0, y, 0], [0, y, 7], s);
            self.fill([7, y, 0], [7, y, 7], s);
            self.fill([1, y, 0], [6, y, 0], s);
            self.fill([1, y, 7], [6, y, 7], s);
        }
        self.fill([0, 1, 3], [0, 2, 4], black);
        self.fill([7, 1, 3], [7, 2, 4], black);
        self.fill([3, 1, 0], [4, 2, 0], black);
        self.fill([3, 1, 7], [4, 2, 7], black);
    }

    /// OceanMonumentSimpleTopRoom, the sponge room (sub_4E6EC20).
    fn simple_top(&mut self, room: usize) {
        let r = self.room(room);
        if r.index >= 25 {
            self.floor(0, 0, r.has(DOWN));
        }
        if r.conn[UP].is_none() {
            self.if_water(self.gray, 1, 4, 1, 6, 6);
        }
        let sponge = self.b.s.id("wet_sponge");
        for x in 1..=6 {
            for z in 1..=6 {
                if self.b.random.int_n(3) != 0 {
                    let y = if self.b.random.int_n(4) == 0 { 2 } else { 3 };
                    self.fill([x, y, z], [x, 3, z], sponge);
                }
            }
        }
        self.ring();
        if r.has(SOUTH) {
            self.hole(SOUTH, 1, 3, 0);
        }
    }

    /// OceanMonumentDoubleYRoom (sub_4E6F990).
    fn double_y(&mut self, room: usize) {
        let light = self.light;
        let r = self.room(room);
        if r.index >= 25 {
            self.floor(0, 0, r.has(SOUTH));
        }
        if let Some(up) = r.conn[UP]
            && self.room(up).conn[UP].is_none()
        {
            self.if_water(self.gray, 1, 8, 1, 6, 6);
        }
        for (a, b) in [
            ([0, 4, 0], [0, 4, 7]),
            ([7, 4, 0], [7, 4, 7]),
            ([1, 4, 0], [6, 4, 0]),
            ([1, 4, 7], [6, 4, 7]),
            ([2, 4, 1], [2, 4, 2]),
            ([1, 4, 2], [1, 4, 2]),
            ([5, 4, 1], [5, 4, 2]),
            ([6, 4, 2], [6, 4, 2]),
            ([2, 4, 5], [2, 4, 6]),
            ([1, 4, 5], [1, 4, 5]),
            ([5, 4, 5], [5, 4, 6]),
            ([6, 4, 5], [6, 4, 5]),
        ] {
            self.fill(a, b, light);
        }
        let mut current = Some(room);
        for i in [1, 5] {
            if let Some(c) = current {
                let r = self.room(c);
                let (gray, light) = (self.gray, self.light);
                let side = |b: &mut Self,
                            open: bool,
                            posts: [([i32; 3], [i32; 3]); 3],
                            wall: ([i32; 3], [i32; 3])| {
                    if open {
                        for (from, to) in posts {
                            b.fill(from, to, light);
                        }
                    } else {
                        b.fill(wall.0, wall.1, light);
                        b.fill([wall.0[0], i + 1, wall.0[2]], [wall.1[0], i + 1, wall.1[2]], gray);
                    }
                };
                side(
                    self,
                    r.has(SOUTH),
                    [
                        ([2, i, 0], [2, i + 2, 0]),
                        ([5, i, 0], [5, i + 2, 0]),
                        ([3, i + 2, 0], [4, i + 2, 0]),
                    ],
                    ([0, i, 0], [7, i + 2, 0]),
                );
                side(
                    self,
                    r.has(NORTH),
                    [
                        ([2, i, 7], [2, i + 2, 7]),
                        ([5, i, 7], [5, i + 2, 7]),
                        ([3, i + 2, 7], [4, i + 2, 7]),
                    ],
                    ([0, i, 7], [7, i + 2, 7]),
                );
                side(
                    self,
                    r.has(WEST),
                    [
                        ([0, i, 2], [0, i + 2, 2]),
                        ([0, i, 5], [0, i + 2, 5]),
                        ([0, i + 2, 3], [0, i + 2, 4]),
                    ],
                    ([0, i, 0], [0, i + 2, 7]),
                );
                side(
                    self,
                    r.has(EAST),
                    [
                        ([7, i, 2], [7, i + 2, 2]),
                        ([7, i, 5], [7, i + 2, 5]),
                        ([7, i + 2, 3], [7, i + 2, 4]),
                    ],
                    ([7, i, 0], [7, i + 2, 7]),
                );
                current = self.link(c, UP);
            }
        }
    }

    /// OceanMonumentDoubleXRoom (sub_4E70800).
    fn double_x(&mut self, room: usize) {
        let (gray, light, lamp) = (self.gray, self.light, self.lamp);
        let r = self.room(room);
        let e = self.room(self.link(room, EAST).expect("a double room"));
        if r.index >= 25 {
            self.floor(8, 0, e.has(DOWN));
            self.floor(0, 0, r.has(DOWN));
        }
        if r.conn[UP].is_none() {
            self.if_water(gray, 1, 4, 1, 7, 6);
        }
        if e.conn[UP].is_none() {
            self.if_water(gray, 8, 4, 1, 14, 6);
        }
        for y in [3, 2, 1] {
            let s = if y == 2 { gray } else { light };
            self.fill([0, y, 0], [0, y, 7], s);
            self.fill([15, y, 0], [15, y, 7], s);
            self.fill([1, y, 0], [15, y, 0], s);
            self.fill([1, y, 7], [14, y, 7], s);
        }
        self.fill([5, 1, 0], [10, 1, 4], light);
        self.fill([6, 2, 0], [9, 2, 3], gray);
        self.fill([5, 3, 0], [10, 3, 4], light);
        self.set(lamp, 6, 2, 3);
        self.set(lamp, 9, 2, 3);
        for (owner, d, x, z) in [
            (r, SOUTH, 3, 0),
            (r, NORTH, 3, 7),
            (r, WEST, 0, 3),
            (e, SOUTH, 11, 0),
            (e, NORTH, 11, 7),
            (e, EAST, 15, 3),
        ] {
            if owner.has(d) {
                self.hole(d, 1, x, z);
            }
        }
    }

    /// OceanMonumentDoubleZRoom (sub_4E72500).
    fn double_z(&mut self, room: usize) {
        let (gray, light, lamp) = (self.gray, self.light, self.lamp);
        let r = self.room(room);
        let n = self.room(self.link(room, NORTH).expect("a double room"));
        if r.index >= 25 {
            self.floor(0, 8, n.has(DOWN));
            self.floor(0, 0, r.has(DOWN));
        }
        if r.conn[UP].is_none() {
            self.if_water(gray, 1, 4, 1, 6, 7);
        }
        if n.conn[UP].is_none() {
            self.if_water(gray, 1, 4, 8, 6, 14);
        }
        for y in [3, 2, 1] {
            let s = if y == 2 { gray } else { light };
            self.fill([0, y, 0], [0, y, 15], s);
            self.fill([7, y, 0], [7, y, 15], s);
            self.fill([1, y, 0], [7, y, 0], s);
            self.fill([1, y, 15], [6, y, 15], s);
        }
        for [x0, y0, z0, x1, y1, z1] in [
            [1, 1, 1, 1, 1, 2],
            [6, 1, 1, 6, 1, 2],
            [1, 3, 1, 1, 3, 2],
            [6, 3, 1, 6, 3, 2],
            [1, 1, 13, 1, 1, 14],
            [6, 1, 13, 6, 1, 14],
            [1, 3, 13, 1, 3, 14],
            [6, 3, 13, 6, 3, 14],
            [2, 1, 6, 2, 3, 6],
            [5, 1, 6, 5, 3, 6],
            [2, 1, 9, 2, 3, 9],
            [5, 1, 9, 5, 3, 9],
            [3, 2, 6, 4, 2, 6],
            [3, 2, 9, 4, 2, 9],
            [2, 2, 7, 2, 2, 8],
            [5, 2, 7, 5, 2, 8],
        ] {
            self.fill([x0, y0, z0], [x1, y1, z1], light);
        }
        for [x, z] in [[2, 5], [5, 5], [2, 10], [5, 10]] {
            self.set(lamp, x, 2, z);
        }
        for [x, z] in [[2, 5], [5, 5], [2, 10], [5, 10]] {
            self.set(light, x, 3, z);
        }
        for (owner, d, x, z) in [
            (r, SOUTH, 3, 0),
            (r, EAST, 7, 3),
            (r, WEST, 0, 3),
            (n, NORTH, 3, 15),
            (n, WEST, 0, 11),
            (n, EAST, 7, 11),
        ] {
            if owner.has(d) {
                self.hole(d, 1, x, z);
            }
        }
    }

    /// OceanMonumentDoubleXYRoom (sub_4E74600).
    fn double_xy(&mut self, room: usize) {
        let (gray, light, lamp) = (self.gray, self.light, self.lamp);
        let r = self.room(room);
        let e_index = self.link(room, EAST).expect("a double room");
        let e = self.room(e_index);
        let u = self.room(self.link(room, UP).expect("a double room"));
        let eu = self.room(self.link(e_index, UP).expect("a double room"));
        if r.index >= 25 {
            self.floor(8, 0, e.has(DOWN));
            self.floor(0, 0, r.has(DOWN));
        }
        if u.conn[UP].is_none() {
            self.if_water(gray, 1, 8, 1, 7, 6);
        }
        if eu.conn[UP].is_none() {
            self.if_water(gray, 8, 8, 1, 14, 6);
        }
        for y in 1..=7 {
            let s = if y & 3 == 2 { gray } else { light };
            self.fill([0, y, 0], [0, y, 7], s);
            self.fill([15, y, 0], [15, y, 7], s);
            self.fill([1, y, 0], [15, y, 0], s);
            self.fill([1, y, 7], [14, y, 7], s);
        }
        for [x0, y0, z0, x1, y1, z1] in [
            [2, 1, 3, 2, 7, 4],
            [3, 1, 2, 4, 7, 2],
            [3, 1, 5, 4, 7, 5],
            [13, 1, 3, 13, 7, 4],
            [11, 1, 2, 12, 7, 2],
            [11, 1, 5, 12, 7, 5],
            [5, 1, 3, 5, 3, 4],
            [10, 1, 3, 10, 3, 4],
            [5, 7, 2, 10, 7, 5],
            [5, 5, 2, 5, 7, 2],
            [10, 5, 2, 10, 7, 2],
            [5, 5, 5, 5, 7, 5],
            [10, 5, 5, 10, 7, 5],
        ] {
            self.fill([x0, y0, z0], [x1, y1, z1], light);
        }
        for [x, z] in [[6, 2], [9, 2], [6, 5], [9, 5]] {
            self.set(light, x, 6, z);
        }
        self.fill([5, 4, 3], [6, 4, 4], light);
        self.fill([9, 4, 3], [10, 4, 4], light);
        for [x, z] in [[5, 2], [5, 5], [10, 2], [10, 5]] {
            self.set(lamp, x, 4, z);
        }
        for (owner, d, y, x, z) in [
            (r, SOUTH, 1, 3, 0),
            (r, NORTH, 1, 3, 7),
            (r, WEST, 1, 0, 3),
            (e, SOUTH, 1, 11, 0),
            (e, NORTH, 1, 11, 7),
            (e, EAST, 1, 15, 3),
            (u, SOUTH, 5, 3, 0),
            (u, NORTH, 5, 3, 7),
            (u, WEST, 5, 0, 3),
            (eu, SOUTH, 5, 11, 0),
            (eu, NORTH, 5, 11, 7),
            (eu, EAST, 5, 15, 3),
        ] {
            if owner.has(d) {
                self.hole(d, y, x, z);
            }
        }
    }

    /// OceanMonumentDoubleYZRoom (sub_4E77080).
    fn double_yz(&mut self, room: usize) {
        let (gray, light, black, lamp) = (self.gray, self.light, self.black, self.lamp);
        let r = self.room(room);
        let n_index = self.link(room, NORTH).expect("a double room");
        let n = self.room(n_index);
        let u = self.room(self.link(room, UP).expect("a double room"));
        let nu = self.room(self.link(n_index, UP).expect("a double room"));
        if r.index >= 25 {
            self.floor(0, 8, n.has(DOWN));
            self.floor(0, 0, r.has(DOWN));
        }
        if u.conn[UP].is_none() {
            self.if_water(gray, 1, 8, 1, 6, 7);
        }
        if nu.conn[UP].is_none() {
            self.if_water(gray, 1, 8, 8, 6, 14);
        }
        for y in 1..=7 {
            let s = if y & 3 == 2 { gray } else { light };
            self.fill([0, y, 0], [0, y, 15], s);
            self.fill([7, y, 0], [7, y, 15], s);
            self.fill([1, y, 0], [6, y, 0], s);
            self.fill([1, y, 15], [6, y, 15], s);
        }
        for y in 1..=7 {
            let s = if y == 2 || y == 6 { lamp } else { black };
            self.fill([3, y, 7], [4, y, 8], s);
        }
        for (owner, d, x, z) in [
            (r, SOUTH, 3, 0),
            (r, EAST, 7, 3),
            (r, WEST, 0, 3),
            (n, NORTH, 3, 15),
            (n, WEST, 0, 11),
            (n, EAST, 7, 11),
        ] {
            if owner.has(d) {
                self.hole(d, 1, x, z);
            }
        }
        if u.has(SOUTH) {
            self.hole(SOUTH, 5, 3, 0);
        }
        if u.has(EAST) {
            self.hole(EAST, 5, 7, 3);
            self.fill([5, 4, 2], [6, 4, 5], light);
            self.fill([6, 1, 2], [6, 3, 2], light);
            self.fill([6, 1, 5], [6, 3, 5], light);
        }
        if u.has(WEST) {
            self.hole(WEST, 5, 0, 3);
            self.fill([1, 4, 2], [2, 4, 5], light);
            self.fill([1, 1, 2], [1, 3, 2], light);
            self.fill([1, 1, 5], [1, 3, 5], light);
        }
        if nu.has(NORTH) {
            self.hole(NORTH, 5, 3, 15);
        }
        if nu.has(WEST) {
            self.hole(WEST, 5, 0, 11);
            self.fill([1, 4, 10], [2, 4, 13], light);
            self.fill([1, 1, 10], [1, 3, 10], light);
            self.fill([1, 1, 13], [1, 3, 13], light);
        }
        if nu.has(EAST) {
            self.hole(EAST, 5, 7, 11);
            self.fill([5, 4, 10], [6, 4, 13], light);
            self.fill([6, 1, 10], [6, 3, 10], light);
            self.fill([6, 1, 13], [6, 3, 13], light);
        }
    }

    /// OceanMonumentWingRoom (sub_4E7A850).
    fn wing(&mut self, design: i32) {
        self.elder(if design == 1 { 16 } else { 6 }, 6);
        let (light, black, lamp) = (self.light, self.black, self.lamp);
        if design == 1 {
            self.fill([9, 3, 18], [13, 3, 20], light);
            self.fill([9, 0, 18], [9, 2, 18], light);
            self.fill([13, 0, 18], [13, 2, 18], light);
            for x in [9, 13] {
                self.set(light, x, 6, 20);
                self.set(lamp, x, 5, 20);
                self.set(light, x, 4, 20);
            }
            self.fill([7, 3, 7], [15, 3, 14], light);
            for x in [10, 12] {
                self.fill([x, 0, 10], [x, 6, 10], light);
                self.fill([x, 0, 12], [x, 6, 12], light);
                self.set(lamp, x, 0, 10);
                self.set(lamp, x, 0, 12);
                self.set(lamp, x, 4, 10);
                self.set(lamp, x, 4, 12);
            }
            self.fill([8, 0, 7], [8, 2, 7], light);
            self.fill([8, 0, 14], [8, 2, 14], light);
            self.fill([14, 0, 7], [14, 2, 7], light);
            self.fill([14, 0, 14], [14, 2, 14], light);
            self.fill([8, 3, 8], [8, 3, 13], black);
            self.fill([14, 3, 8], [14, 3, 13], black);
            return;
        }
        if design != 0 {
            return;
        }
        for [x0, y0, z0, x1, y1, z1] in [
            [10, 3, 20, 12, 3, 20],
            [9, 2, 19, 13, 2, 20],
            [8, 1, 18, 14, 1, 20],
            [7, 0, 17, 15, 0, 20],
            [7, 0, 6, 15, 0, 16],
            [6, 0, 6, 6, 3, 20],
            [16, 0, 6, 16, 3, 20],
            [7, 1, 7, 7, 1, 20],
            [15, 1, 7, 15, 1, 20],
            [7, 1, 6, 9, 3, 6],
            [13, 1, 6, 15, 3, 6],
            [8, 1, 7, 9, 1, 7],
            [13, 1, 7, 14, 1, 7],
            [9, 0, 5, 13, 0, 5],
        ] {
            self.fill([x0, y0, z0], [x1, y1, z1], light);
        }
        self.fill([10, 0, 7], [12, 0, 7], black);
        self.fill([8, 0, 10], [8, 0, 12], black);
        self.fill([14, 0, 10], [14, 0, 12], black);
        for z in [18, 15, 12, 9] {
            self.set(lamp, 6, 3, z);
            self.set(lamp, 16, 3, z);
        }
        for [x, z] in [[10, 10], [12, 10], [10, 12], [12, 12]] {
            self.set(lamp, x, 0, z);
        }
        self.set(lamp, 8, 3, 6);
        self.set(lamp, 14, 3, 6);
        for [x, z] in [[4, 4], [18, 4], [4, 18], [18, 18]] {
            self.set(light, x, 2, z);
            self.set(lamp, x, 1, z);
            self.set(light, x, 0, z);
        }
        self.set(light, 9, 7, 20);
        self.set(light, 13, 7, 20);
        self.fill([6, 0, 21], [7, 4, 21], light);
        self.fill([15, 0, 21], [16, 4, 21], light);
    }

    /// OceanMonumentPenthouse (sub_4E7B8B0).
    fn penthouse(&mut self) {
        self.elder(6, 3);
        let (gray, light, black, lamp) = (self.gray, self.light, self.black, self.lamp);
        self.fill([2, -1, 2], [11, -1, 11], light);
        self.fill([0, -1, 0], [1, -1, 11], gray);
        self.fill([12, -1, 0], [13, -1, 11], gray);
        self.fill([2, -1, 0], [11, -1, 1], gray);
        self.fill([2, -1, 12], [11, -1, 13], gray);
        self.fill([0, 0, 0], [0, 0, 13], light);
        self.fill([13, 0, 0], [13, 0, 13], light);
        self.fill([1, 0, 0], [12, 0, 0], light);
        self.fill([1, 0, 13], [12, 0, 13], light);
        for v in [2, 5, 8, 11] {
            self.set(lamp, 0, 0, v);
            self.set(lamp, 13, 0, v);
            self.set(lamp, v, 0, 0);
        }
        self.fill([2, 0, 3], [4, 0, 9], light);
        self.fill([9, 0, 3], [11, 0, 9], light);
        self.fill([4, 0, 9], [9, 0, 11], light);
        self.set(light, 5, 0, 8);
        self.set(light, 8, 0, 8);
        self.set(light, 10, 0, 10);
        self.set(light, 3, 0, 10);
        self.fill([3, 0, 3], [3, 0, 7], black);
        self.fill([10, 0, 3], [10, 0, 7], black);
        self.fill([6, 0, 10], [7, 0, 10], black);
        for [x, z] in [[3, 2], [3, 5], [3, 8], [10, 2], [10, 5], [10, 8]] {
            self.fill([x, 0, z], [x, 2, z], light);
        }
        self.fill([5, 0, 10], [5, 2, 10], light);
        self.fill([8, 0, 10], [8, 2, 10], light);
        self.fill([6, -1, 7], [7, -1, 8], black);
        self.wa_fill([6, -1, 3], [7, -1, 4]);
    }
}

impl Structures {
    /// The boxes of the ocean monuments reaching a chunk.
    pub(super) fn monument_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let (rx0, rz0) = MONUMENT_GRID.region(chunk_x - 2, chunk_z - 2);
        let (rx1, rz1) = MONUMENT_GRID.region(chunk_x + 2, chunk_z + 2);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = self.monument_pick(rx, rz);
                if let Some(m) = self.monument_at(t, sx, sz).as_ref() {
                    let first = m.pieces[0].bounds;
                    f(&m.pieces.iter().fold(first, |b, p| b.union(&p.bounds)));
                }
            }
        }
    }

    /// Every piece's box of the monuments near a chunk: BDS gives each its own spawn area.
    pub(super) fn monument_pieces(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32, f: &mut dyn FnMut(&BlockBox)) {
        let (rx0, rz0) = MONUMENT_GRID.region(chunk_x - 2, chunk_z - 2);
        let (rx1, rz1) = MONUMENT_GRID.region(chunk_x + 2, chunk_z + 2);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = self.monument_pick(rx, rz);
                if let Some(m) = self.monument_at(t, sx, sz).as_ref() {
                    m.pieces.iter().for_each(|p| f(&p.bounds));
                }
            }
        }
    }
}
