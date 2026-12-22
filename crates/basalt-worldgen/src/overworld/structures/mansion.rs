//! Woodland mansions, written from Helix's overworld/mansion.go (BDS 1.26.52:
//! WoodlandMansionFeature sub_4FBBDB0 to sub_4FBC760, the room grid sub_4FCDE80 to
//! sub_4FCE780, the piece placer sub_4FBFFB0 with outer walls sub_4FC7D20, wall pieces
//! sub_4FC82D0 and roofs sub_4FC85E0, WoodlandMansionPiece sub_D27F200 and sub_4FC6500, and
//! the start's post pass sub_4FBF5B0).
//!
//! The start chunk's random drives everything in order: the turn, the grid (corridors, room
//! shuffles and doors, the third floor), then the placer (door picks and room templates). The
//! layout follows Java's WoodlandMansionPieces; Bedrock differs in:
//!
//! - corridor directions are drawn as north, south, west, east;
//! - the room shuffle swaps from the end with nextInt(n - 1);
//! - corridor floor pieces sit one block further east;
//! - template names carry no `_1`;
//! - the start height is never refused: below sea level it's raised to sea level;
//! - the start biome test reaches 32 blocks and takes pale gardens and the caves under dark
//!   forests;
//! - after the cobblestone foundation two runs of cobblestone stairs step down beside the
//!   entrance.

use std::sync::Arc;

use super::{Build, Structures, Target, Terrain, biomes_only};
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::rand::Mt;
use crate::structure::convert::{Prop, entity_for};
use crate::structure::{
    BlockBox, Grid, Mirror, MobSpawn, marker_order, mirror_pos, population_seed, rotate_pos,
};

/// The triangular spread (sub_4FBC500).
pub(super) const GRID: Grid = Grid { spacing: 80, separation: 20, salt: 10_387_319 };
/// How many chunks a mansion's pieces reach from its start.
const REACH: i32 = 8;

/// The biomes a mansion starts in (sub_4FBBDB0).
pub(super) const BIOMES: [&str; 6] = [
    "pale_garden",
    "roofed_forest",
    "roofed_forest_mutated",
    "dripstone_caves",
    "lush_caves",
    "sulfur_caves",
];

/// Horizontal directions in Bedrock's numbering.
const UP: i32 = 1;
const NORTH: i32 = 2;
const SOUTH: i32 = 3;
const WEST: i32 = 4;
const EAST: i32 = 5;
const NONE: i32 = 6;

fn step(d: i32) -> (i32, i32) {
    match d {
        NORTH => (0, -1),
        SOUTH => (0, 1),
        WEST => (-1, 0),
        EAST => (1, 0),
        _ => (0, 0),
    }
}

fn cw(d: i32) -> i32 {
    [0, 0, EAST, WEST, NORTH, SOUTH][(d % 6) as usize]
}

fn ccw(d: i32) -> i32 {
    cw(cw(cw(d)))
}

/// Rotation.rotate: a direction turned `rotation` quarter turns clockwise.
fn turned(rotation: u8, mut d: i32) -> i32 {
    for _ in 0..rotation & 3 {
        d = cw(d);
    }
    d
}

/// A position moved `n` blocks along a direction.
fn rel(p: [i32; 3], d: i32, n: i32) -> [i32; 3] {
    let (dx, dz) = step(d);
    [p[0] + dx * n, p[1], p[2] + dz * n]
}

fn next_bool(random: &mut Mt) -> bool {
    random.next_u32() >> 27 & 1 != 0
}

const SIZE: i32 = 11;
const EMPTY: i32 = 0;
const CORRIDOR: i32 = 1;
const ROOM: i32 = 2;
const ENTRANCE: i32 = 3;
const OUTSIDE: i32 = 5;

const ROOM_1X1: i32 = 0x10000;
const ROOM_1X2: i32 = 0x20000;
const ROOM_2X2: i32 = 0x40000;
const ROOM_START: i32 = 0x10_0000;
const ROOM_DOOR: i32 = 0x20_0000;
const ROOM_STAIRS: i32 = 0x40_0000;
const ROOM_ENTRY: i32 = 0x80_0000;
const ID_MASK: i32 = 0xFFFF;
const TYPE_MASK: i32 = 0xF_0000;

/// The entrance cell, and the start cell of the outer wall walk.
const ENTRY: (i32, i32) = (7, 4);
const START: (i32, i32) = (8, 5);

/// BDS's square grid of cell values; outside it reads OUTSIDE.
#[derive(Clone)]
struct CellGrid([i32; (SIZE * SIZE) as usize]);

impl CellGrid {
    fn new() -> Self {
        Self([EMPTY; (SIZE * SIZE) as usize])
    }

    fn get(&self, x: i32, y: i32) -> i32 {
        if x < 0 || y < 0 || x >= SIZE || y >= SIZE {
            OUTSIDE
        } else {
            self.0[(x * SIZE + y) as usize]
        }
    }

    fn set(&mut self, x: i32, y: i32, v: i32) {
        if x >= 0 && y >= 0 && x < SIZE && y < SIZE {
            self.0[(x * SIZE + y) as usize] = v;
        }
    }

    fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, v: i32) {
        for y in y0..=y1 {
            for x in x0..=x1 {
                self.set(x, y, v);
            }
        }
    }

    fn set_if_empty(&mut self, x: i32, y: i32, v: i32) {
        if self.get(x, y) == EMPTY {
            self.set(x, y, v);
        }
    }

    /// Part of the building: corridor up to the house maximum, 4.
    fn house(&self, x: i32, y: i32) -> bool {
        (CORRIDOR..=4).contains(&self.get(x, y))
    }

    fn edges_to_corridor(&self, x: i32, y: i32) -> bool {
        [(x - 1, y), (x + 1, y), (x, y + 1), (x, y - 1)]
            .iter()
            .any(|&(a, b)| self.get(a, b) == CORRIDOR)
    }
}

fn house_at(g: Option<&CellGrid>, x: i32, y: i32) -> bool {
    g.is_some_and(|g| g.house(x, y))
}

/// Turns empty cells mostly surrounded by building into rooms (sub_4FCE3A0), reporting a change.
fn clean_edges(g: &mut CellGrid) -> bool {
    let mut touched = false;
    for y in 0..SIZE {
        for x in 0..SIZE {
            if g.get(x, y) != EMPTY {
                continue;
            }
            let sides = [(x + 1, y), (x - 1, y), (x, y + 1), (x, y - 1)]
                .iter()
                .filter(|&&(a, b)| g.house(a, b))
                .count();
            if sides >= 3 {
                g.set(x, y, ROOM);
                touched = true;
            } else if sides == 2 {
                let corners = [(x + 1, y + 1), (x - 1, y + 1), (x + 1, y - 1), (x - 1, y - 1)];
                if corners.iter().filter(|&&(a, b)| g.house(a, b)).count() <= 1 {
                    g.set(x, y, ROOM);
                    touched = true;
                }
            }
        }
    }
    touched
}

fn flip_end(v: i32, a: i32, b: i32) -> i32 {
    if v == a { b } else { a }
}

/// get1x2RoomDirection: the side of a cell where the rest of its room lies.
fn room_direction(rooms: &CellGrid, x: i32, y: i32, id: i32) -> i32 {
    for d in [NORTH, EAST, SOUTH, WEST] {
        let (dx, dz) = step(d);
        if rooms.get(x + dx, y + dz) & ID_MASK == id {
            return d;
        }
    }
    NONE
}

/// The grid of a mansion: the base, the third floor and each floor's rooms.
struct Layout<'a> {
    random: &'a mut Mt,
    base: CellGrid,
    third: CellGrid,
    rooms: [CellGrid; 3],
}

impl<'a> Layout<'a> {
    fn new(random: &'a mut Mt) -> Self {
        let mut l = Self {
            random,
            base: CellGrid::new(),
            third: CellGrid::new(),
            rooms: [CellGrid::new(), CellGrid::new(), CellGrid::new()],
        };
        let (ex, ey) = ENTRY;
        let g = &mut l.base;
        g.fill(ex, ey, ex + 1, ey + 1, ENTRANCE);
        g.fill(ex - 1, ey, ex - 1, ey + 1, ROOM);
        g.fill(ex + 2, ey - 2, ex + 3, ey + 3, OUTSIDE);
        g.fill(ex + 1, ey - 2, ex + 1, ey - 1, CORRIDOR);
        g.fill(ex + 1, ey + 2, ex + 1, ey + 3, CORRIDOR);
        g.set(ex - 1, ey - 1, CORRIDOR);
        g.set(ex - 1, ey + 2, CORRIDOR);
        // The two rows at each side edge stay outside the building.
        g.fill(0, 0, SIZE, 1, OUTSIDE);
        g.fill(0, SIZE - 2, SIZE, SIZE, OUTSIDE);
        let mut base = std::mem::replace(&mut l.base, CellGrid::new());
        l.corridor(&mut base, ex, ey - 2, WEST, 6);
        l.corridor(&mut base, ex, ey + 3, WEST, 6);
        l.corridor(&mut base, ex - 2, ey - 1, WEST, 3);
        l.corridor(&mut base, ex - 2, ey + 2, WEST, 3);
        while clean_edges(&mut base) {}
        l.base = base;
        let base = l.base.clone();
        let mut ground = CellGrid::new();
        let mut second = CellGrid::new();
        l.identify_rooms(&base, &mut ground);
        l.identify_rooms(&base, &mut second);
        ground.fill(ex + 1, ey, ex + 1, ey + 1, ROOM_ENTRY);
        second.fill(ex + 1, ey, ex + 1, ey + 1, ROOM_ENTRY);
        l.rooms[0] = ground;
        l.rooms[1] = second;
        l.setup_third_floor();
        let third = l.third.clone();
        let mut rooms = std::mem::replace(&mut l.rooms[2], CellGrid::new());
        l.identify_rooms(&third, &mut rooms);
        l.rooms[2] = rooms;
        l
    }

    /// recursiveCorridor (sub_4FCDE80).
    fn corridor(&mut self, g: &mut CellGrid, x: i32, y: i32, dir: i32, length: i32) {
        if length <= 0 {
            return;
        }
        g.set(x, y, CORRIDOR);
        let (dx, dz) = step(dir);
        let (nx, ny) = (x + dx, y + dz);
        g.set_if_empty(nx, ny, CORRIDOR);
        let opposite = cw(cw(dir));
        let dirs = [NORTH, SOUTH, WEST, EAST];
        for _ in 0..8 {
            let d = dirs[self.random.int_n(4) as usize];
            if d == opposite || d == EAST && next_bool(self.random) {
                continue;
            }
            let (sx, sz) = step(d);
            if g.get(nx + sx, ny + sz) == EMPTY && g.get(nx + 2 * sx, ny + 2 * sz) == EMPTY {
                self.corridor(g, nx + sx, ny + sz, d, length - 1);
                break;
            }
        }
        let (cx, cz) = step(cw(dir));
        let (ax, az) = step(ccw(dir));
        g.set_if_empty(x + cx, y + cz, ROOM);
        g.set_if_empty(x + ax, y + az, ROOM);
        g.set_if_empty(nx + cx, ny + cz, ROOM);
        g.set_if_empty(nx + ax, ny + az, ROOM);
        g.set_if_empty(x + 2 * dx, y + 2 * dz, ROOM);
        g.set_if_empty(x + 2 * cx, y + 2 * cz, ROOM);
        g.set_if_empty(x + 2 * ax, y + 2 * az, ROOM);
    }

    /// Groups a floor's room cells into 1 x 1, 1 x 2 and 2 x 2 rooms and picks their doors
    /// (sub_4FCE780).
    fn identify_rooms(&mut self, base: &CellGrid, rooms: &mut CellGrid) {
        let mut cells = Vec::new();
        for y in 0..SIZE {
            for x in 0..SIZE {
                if base.get(x, y) == ROOM {
                    cells.push((x, y));
                }
            }
        }
        for k in (1..cells.len()).rev() {
            let j = self.random.int_n(k as i32) as usize;
            cells.swap(j, k);
        }
        let mut id = 10;
        let free = |rooms: &CellGrid, x, y| rooms.get(x, y) == EMPTY;
        let is_room = |x, y| base.get(x, y) == ROOM;
        for (x, y) in cells {
            if !free(rooms, x, y) {
                continue;
            }
            let (mut x0, mut x1, mut y0, mut y1) = (x, x, y, y);
            let mut kind = ROOM_1X1;
            let quad = |dx: i32, dy: i32| {
                free(rooms, x + dx, y)
                    && free(rooms, x, y + dy)
                    && free(rooms, x + dx, y + dy)
                    && is_room(x + dx, y)
                    && is_room(x, y + dy)
                    && is_room(x + dx, y + dy)
            };
            if quad(1, 1) {
                (x1, y1, kind) = (x + 1, y + 1, ROOM_2X2);
            } else if quad(-1, 1) {
                (x0, y1, kind) = (x - 1, y + 1, ROOM_2X2);
            } else if quad(-1, -1) {
                (x0, y0, kind) = (x - 1, y - 1, ROOM_2X2);
            } else if free(rooms, x + 1, y) && is_room(x + 1, y) {
                (x1, kind) = (x + 1, ROOM_1X2);
            } else if free(rooms, x, y + 1) && is_room(x, y + 1) {
                (y1, kind) = (y + 1, ROOM_1X2);
            } else if free(rooms, x - 1, y) && is_room(x - 1, y) {
                (x0, kind) = (x - 1, ROOM_1X2);
            } else if free(rooms, x, y - 1) && is_room(x, y - 1) {
                (y0, kind) = (y - 1, ROOM_1X2);
            }
            let mut dx = if next_bool(self.random) { x0 } else { x1 };
            let mut dy = if next_bool(self.random) { y0 } else { y1 };
            let mut door = ROOM_START | ROOM_DOOR;
            if !base.edges_to_corridor(dx, dy) {
                (dx, dy) = (flip_end(dx, x0, x1), flip_end(dy, y0, y1));
                if !base.edges_to_corridor(dx, dy) {
                    dy = flip_end(dy, y0, y1);
                    if !base.edges_to_corridor(dx, dy) {
                        (dx, dy) = (flip_end(dx, x0, x1), flip_end(dy, y0, y1));
                        if !base.edges_to_corridor(dx, dy) {
                            (door, dx, dy) = (ROOM_START, x0, y0);
                        }
                    }
                }
            }
            for yy in y0..=y1 {
                for xx in x0..=x1 {
                    let v = if xx == dx && yy == dy { door | kind | id } else { kind | id };
                    rooms.set(xx, yy, v);
                }
            }
            id += 1;
        }
    }

    /// The third floor's grid over a 1 x 2 second floor room with a door, which gets the stairs.
    fn setup_third_floor(&mut self) {
        let mut spots = Vec::new();
        for y in 0..SIZE {
            for x in 0..SIZE {
                if self.rooms[1].get(x, y) & (TYPE_MASK | ROOM_DOOR) == ROOM_1X2 | ROOM_DOOR {
                    spots.push((x, y));
                }
            }
        }
        if spots.is_empty() {
            self.third.fill(0, 0, SIZE, SIZE, OUTSIDE);
            return;
        }
        let (sx, sy) = spots[self.random.int_n(spots.len() as i32) as usize];
        let v = self.rooms[1].get(sx, sy);
        self.rooms[1].set(sx, sy, v | ROOM_STAIRS);
        let d = room_direction(&self.rooms[1], sx, sy, v & ID_MASK);
        let (dx, dz) = step(d);
        let (x2, y2) = (sx + dx, sy + dz);
        for y in 0..SIZE {
            for x in 0..SIZE {
                if !self.base.house(x, y) {
                    self.third.set(x, y, OUTSIDE);
                } else if (x, y) == (sx, sy) {
                    self.third.set(x, y, ENTRANCE);
                } else if (x, y) == (x2, y2) {
                    self.third.set(x, y, ENTRANCE);
                    self.rooms[2].set(x, y, ROOM_ENTRY);
                }
            }
        }
        let dirs: Vec<i32> = [NORTH, EAST, SOUTH, WEST]
            .into_iter()
            .filter(|&d| {
                let (a, b) = step(d);
                self.third.get(x2 + a, y2 + b) == EMPTY
            })
            .collect();
        if dirs.is_empty() {
            self.third.fill(0, 0, SIZE, SIZE, OUTSIDE);
            self.rooms[1].set(sx, sy, v);
            return;
        }
        let d = dirs[self.random.int_n(dirs.len() as i32) as usize];
        let (a, b) = step(d);
        let mut third = std::mem::replace(&mut self.third, CellGrid::new());
        self.corridor(&mut third, x2 + a, y2 + b, d, 4);
        while clean_edges(&mut third) {}
        self.third = third;
    }
}

/// The finished grids: the base, the third floor and each floor's rooms.
struct Plan {
    base: CellGrid,
    third: CellGrid,
    rooms: [CellGrid; 3],
}

/// One template of a mansion.
#[derive(Debug, Clone)]
struct MansionPiece {
    name: String,
    pos: [i32; 3],
    rotation: u8,
    mirror: Mirror,
    bounds: BlockBox,
}

pub(super) struct Mansion {
    origin: [i32; 3],
    rotation: u8,
    pieces: Vec<MansionPiece>,
    bounds: BlockBox,
}

/// Where the outer wall walk stands (PlacementData).
struct Walk {
    rotation: u8,
    pos: [i32; 3],
    wall: &'static str,
}

/// MansionPiecePlacer (sub_4FBFFB0).
struct Placer<'a> {
    s: &'a Structures,
    random: &'a mut Mt,
    pieces: Vec<MansionPiece>,
}

fn cell(base: [i32; 3], rotation: u8, x: i32, y: i32, dx: i32) -> [i32; 3] {
    rel(
        rel(base, turned(rotation, SOUTH), 8 + (y - START.1) * 8),
        turned(rotation, EAST),
        dx + (x - START.0) * 8,
    )
}

fn one_up(q: [i32; 3]) -> [i32; 3] {
    [q[0], q[1] + 1, q[2]]
}

fn corridor_open(g: &CellGrid, rooms: &CellGrid, x: i32, y: i32) -> bool {
    g.get(x, y) == CORRIDOR || rooms.get(x, y) & ROOM_ENTRY != 0
}

fn wall_or_door(door: i32, d: i32, door_name: &'static str, wall: &'static str) -> &'static str {
    if door == d { door_name } else { wall }
}

/// A floor's room collection: the first floor's, or the second's, which the third shares.
#[derive(Clone, Copy)]
struct Collection {
    second: bool,
}

fn numbered(prefix: &str, random: &mut Mt, n: i32) -> String {
    format!("{prefix}{}", random.int_n(n) + 1)
}

impl Collection {
    fn room_1x1(self, r: &mut Mt) -> String {
        if self.second { numbered("1x1_b", r, 5) } else { numbered("1x1_a", r, 5) }
    }

    fn secret_1x1(self, r: &mut Mt) -> String {
        numbered("1x1_as", r, 4)
    }

    fn side_1x2(self, r: &mut Mt, stairs: bool) -> String {
        match (self.second, stairs) {
            (false, _) => numbered("1x2_a", r, 9),
            (true, true) => "1x2_c_stairs".into(),
            (true, false) => numbered("1x2_c", r, 4),
        }
    }

    fn front_1x2(self, r: &mut Mt, stairs: bool) -> String {
        match (self.second, stairs) {
            (false, _) => numbered("1x2_b", r, 5),
            (true, true) => "1x2_d_stairs".into(),
            (true, false) => numbered("1x2_d", r, 5),
        }
    }

    fn secret_1x2(self, r: &mut Mt) -> String {
        if self.second { numbered("1x2_se", r, 1) } else { numbered("1x2_s", r, 2) }
    }

    fn room_2x2(self, r: &mut Mt) -> String {
        if self.second { numbered("2x2_b", r, 5) } else { numbered("2x2_a", r, 4) }
    }
}

impl Placer<'_> {
    /// Adds a piece, its box from the template (sub_D27F200: reaching the template's size on x
    /// and z, one past its last block).
    fn add(&mut self, name: &str, pos: [i32; 3], rotation: u8, mirror: Mirror) {
        let rotation = rotation & 3;
        let mut bounds = BlockBox::default();
        if let Some(prepared) = self.s.templates.get(&format!("mansion/{name}")) {
            let s = prepared.template.size;
            let e = rotate_pos(mirror_pos([s[0], 0, s[2]], mirror), rotation);
            bounds = BlockBox {
                min: [pos[0].min(pos[0] + e[0]), pos[1], pos[2].min(pos[2] + e[2])],
                max: [pos[0].max(pos[0] + e[0]), pos[1] + s[1] - 1, pos[2].max(pos[2] + e[2])],
            };
        }
        self.pieces.push(MansionPiece { name: name.to_string(), pos, rotation, mirror, bounds });
    }

    fn create(&mut self, origin: [i32; 3], rotation: u8, l: &Plan) {
        let mut d = Walk { rotation, pos: origin, wall: "wall_flat" };
        self.add("entrance", rel(origin, turned(rotation, WEST), 9), rotation, Mirror::None);
        d.pos = rel(d.pos, turned(rotation, SOUTH), 16);
        let mut d2 =
            Walk { rotation, pos: [d.pos[0], d.pos[1] + 8, d.pos[2]], wall: "wall_window" };
        self.outer_walls(&mut d, &l.base, START.0, START.1, START.0, ENTRY.1);
        self.outer_walls(&mut d2, &l.base, START.0, START.1, START.0, ENTRY.1);
        let mut d3 =
            Walk { rotation, pos: [d.pos[0], d.pos[1] + 19, d.pos[2]], wall: "wall_window" };
        'third: for y in 0..SIZE {
            for x in (0..SIZE).rev() {
                if l.third.house(x, y) {
                    d3.pos = rel(d3.pos, turned(rotation, SOUTH), 8 + (y - START.1) * 8);
                    d3.pos = rel(d3.pos, turned(rotation, EAST), (x - START.0) * 8);
                    self.wall_piece(&mut d3);
                    self.outer_walls(&mut d3, &l.third, x, y, x, y);
                    break 'third;
                }
            }
        }
        self.roof([origin[0], origin[1] + 16, origin[2]], rotation, &l.base, Some(&l.third));
        self.roof([origin[0], origin[1] + 27, origin[2]], rotation, &l.third, None);
        for floor in 0..3 {
            self.floor(floor, origin, rotation, l);
        }
    }

    /// traverseOuterWalls (sub_4FC7D20): walks the building's edge from (x, y), heading south,
    /// until it's back at the end cell.
    fn outer_walls(
        &mut self,
        d: &mut Walk,
        g: &CellGrid,
        mut x: i32,
        mut y: i32,
        end_x: i32,
        end_y: i32,
    ) {
        let mut dir = SOUTH;
        loop {
            let (dx, dz) = step(dir);
            let (ax, az) = step(ccw(dir));
            if !g.house(x + dx, y + dz) {
                self.turn(d);
                dir = cw(dir);
                if x != end_x || y != end_y || dir != SOUTH {
                    self.wall_piece(d);
                }
            } else if g.house(x + dx + ax, y + dz + az) {
                d.pos = rel(rel(d.pos, turned(d.rotation, SOUTH), 6), turned(d.rotation, EAST), 8);
                d.rotation = (d.rotation + 3) & 3;
                (x, y) = (x + dx, y + dz);
                dir = ccw(dir);
            } else {
                (x, y) = (x + dx, y + dz);
                if x != end_x || y != end_y || dir != SOUTH {
                    self.wall_piece(d);
                }
            }
            if x == end_x && y == end_y && dir == SOUTH {
                return;
            }
        }
    }

    /// traverseTurn: a wall corner, then the walk turns clockwise.
    fn turn(&mut self, d: &mut Walk) {
        d.pos = rel(d.pos, turned(d.rotation, SOUTH), -1);
        self.add("wall_corner", d.pos, d.rotation, Mirror::None);
        d.pos = rel(rel(d.pos, turned(d.rotation, SOUTH), -7), turned(d.rotation, WEST), -6);
        d.rotation = (d.rotation + 1) & 3;
    }

    /// traverseWallPiece (sub_4FC82D0).
    fn wall_piece(&mut self, d: &mut Walk) {
        self.add(d.wall, rel(d.pos, turned(d.rotation, EAST), 7), d.rotation, Mirror::None);
        d.pos = rel(d.pos, turned(d.rotation, SOUTH), 8);
    }

    /// createRoof (sub_4FC85E0): roofs over `g` where `upper` has no building, the small walls
    /// where it has, then the roof corners.
    fn roof(&mut self, origin: [i32; 3], rot: u8, g: &CellGrid, upper: Option<&CellGrid>) {
        let (n, e, s, w) =
            (turned(rot, NORTH), turned(rot, EAST), turned(rot, SOUTH), turned(rot, WEST));
        let none = Mirror::None;
        for y in 0..SIZE {
            for x in 0..SIZE {
                if !g.house(x, y) || house_at(upper, x, y) {
                    continue;
                }
                let c = cell(origin, rot, x, y, 0);
                self.add("roof", [c[0], c[1] + 3, c[2]], rot, none);
                if !g.house(x + 1, y) {
                    self.add("roof_front", rel(c, e, 6), rot, none);
                }
                if !g.house(x - 1, y) {
                    self.add("roof_front", rel(c, s, 7), rot + 2, none);
                }
                if !g.house(x, y - 1) {
                    self.add("roof_front", rel(c, w, 1), rot + 3, none);
                }
                if !g.house(x, y + 1) {
                    self.add("roof_front", rel(rel(c, e, 6), s, 6), rot + 1, none);
                }
            }
        }
        if let Some(upper) = upper {
            for y in 0..SIZE {
                for x in 0..SIZE {
                    if !g.house(x, y) || !upper.house(x, y) {
                        continue;
                    }
                    let c = cell(origin, rot, x, y, 0);
                    if !g.house(x + 1, y) {
                        self.add("small_wall", rel(c, e, 7), rot, none);
                    }
                    if !g.house(x - 1, y) {
                        self.add("small_wall", rel(rel(c, w, 1), s, 6), rot + 2, none);
                    }
                    if !g.house(x, y - 1) {
                        self.add("small_wall", rel(c, n, 1), rot + 3, none);
                    }
                    if !g.house(x, y + 1) {
                        self.add("small_wall", rel(rel(c, e, 6), s, 7), rot + 1, none);
                    }
                    if !g.house(x + 1, y) {
                        if !g.house(x, y - 1) {
                            self.add("small_wall_corner", rel(rel(c, e, 7), n, 2), rot, none);
                        }
                        if !g.house(x, y + 1) {
                            self.add("small_wall_corner", rel(rel(c, e, 8), s, 7), rot + 1, none);
                        }
                    }
                    if !g.house(x - 1, y) {
                        if !g.house(x, y - 1) {
                            self.add("small_wall_corner", rel(rel(c, w, 2), n, 1), rot + 3, none);
                        }
                        if !g.house(x, y + 1) {
                            self.add("small_wall_corner", rel(rel(c, w, 1), s, 8), rot + 2, none);
                        }
                    }
                }
            }
        }
        for y in 0..SIZE {
            for x in 0..SIZE {
                if !g.house(x, y) || house_at(upper, x, y) {
                    continue;
                }
                let c = cell(origin, rot, x, y, 0);
                if !g.house(x + 1, y) {
                    let q = rel(c, e, 6);
                    if !g.house(x, y + 1) {
                        self.add("roof_corner", rel(q, s, 6), rot, none);
                    } else if g.house(x + 1, y + 1) {
                        self.add("roof_inner_corner", rel(q, s, 5), rot, none);
                    }
                    if !g.house(x, y - 1) {
                        self.add("roof_corner", q, rot + 3, none);
                    } else if g.house(x + 1, y - 1) {
                        self.add("roof_inner_corner", rel(rel(c, e, 9), n, 2), rot + 1, none);
                    }
                }
                if !g.house(x - 1, y) {
                    if !g.house(x, y + 1) {
                        self.add("roof_corner", rel(c, s, 6), rot + 1, none);
                    } else if g.house(x - 1, y + 1) {
                        self.add("roof_inner_corner", rel(rel(c, s, 8), w, 3), rot + 3, none);
                    }
                    if !g.house(x, y - 1) {
                        self.add("roof_corner", c, rot + 2, none);
                    } else if g.house(x - 1, y - 1) {
                        self.add("roof_inner_corner", rel(c, s, 1), rot + 2, none);
                    }
                }
            }
        }
    }

    /// A floor's corridors, carpets, room walls and rooms.
    fn floor(&mut self, floor: usize, origin: [i32; 3], rot: u8, l: &Plan) {
        let (n, e, s, w) =
            (turned(rot, NORTH), turned(rot, EAST), turned(rot, SOUTH), turned(rot, WEST));
        let none = Mirror::None;
        let fy = origin[1] + 8 * floor as i32 + if floor == 2 { 3 } else { 0 };
        let base = [origin[0], fy, origin[2]];
        let rooms = &l.rooms[floor];
        let g = if floor == 2 { &l.third } else { &l.base };
        let (corridor, carpet_s, carpet_w, wall, door_name) = if floor == 0 {
            ("corridor_floor", "carpet_south", "carpet_west", "indoors_wall", "indoors_door")
        } else {
            (
                "corridor_floor_2",
                "carpet_south_2",
                "carpet_west_2",
                "indoors_wall_2",
                "indoors_door_2",
            )
        };
        for y in 0..SIZE {
            for x in 0..SIZE {
                if g.get(x, y) != CORRIDOR {
                    continue;
                }
                let c = cell(base, rot, x, y, 0);
                self.add(corridor, c, rot, none);
                if corridor_open(g, rooms, x, y - 1) {
                    self.add("carpet_north", one_up(rel(c, e, 1)), rot, none);
                }
                if corridor_open(g, rooms, x + 1, y) {
                    self.add("carpet_east", one_up(rel(rel(c, s, 1), e, 5)), rot, none);
                }
                if corridor_open(g, rooms, x, y + 1) {
                    self.add(carpet_s, rel(rel(c, s, 5), w, 1), rot, none);
                }
                if corridor_open(g, rooms, x - 1, y) {
                    self.add(carpet_w, rel(rel(c, w, 1), n, 1), rot, none);
                }
            }
        }
        let coll = Collection { second: floor > 0 };
        for y in 0..SIZE {
            for x in 0..SIZE {
                let mut entry = floor == 2 && g.get(x, y) == ENTRANCE;
                if g.get(x, y) != ROOM && !entry {
                    continue;
                }
                let room = rooms.get(x, y);
                let (kind, id) = (room & TYPE_MASK, room & ID_MASK);
                entry = entry && room & ROOM_ENTRY != 0;
                let mut door = NONE;
                if room & ROOM_DOOR != 0 {
                    let dirs: Vec<i32> = [NORTH, EAST, SOUTH, WEST]
                        .into_iter()
                        .filter(|&d| {
                            let (a, b) = step(d);
                            g.get(x + a, y + b) == CORRIDOR
                        })
                        .collect();
                    if !dirs.is_empty() {
                        door = dirs[self.random.int_n(dirs.len() as i32) as usize];
                    }
                }
                if door == NONE && room & ROOM_START != 0 {
                    door = UP;
                }
                let c = cell(base, rot, x, y, -1);
                if g.house(x - 1, y) && rooms.get(x - 1, y) & ID_MASK != id {
                    self.add(wall_or_door(door, WEST, door_name, wall), c, rot, none);
                }
                if g.get(x + 1, y) == CORRIDOR && !entry {
                    self.add(wall_or_door(door, EAST, door_name, wall), rel(c, e, 8), rot, none);
                }
                if g.house(x, y + 1) && rooms.get(x, y + 1) & ID_MASK != id {
                    self.add(
                        wall_or_door(door, SOUTH, door_name, wall),
                        rel(rel(c, s, 7), e, 7),
                        rot + 1,
                        none,
                    );
                }
                if g.get(x, y - 1) == CORRIDOR && !entry {
                    self.add(
                        wall_or_door(door, NORTH, door_name, wall),
                        rel(rel(c, n, 1), e, 7),
                        rot + 1,
                        none,
                    );
                }
                if kind == ROOM_1X1 {
                    self.room_1x1(c, rot, door, coll);
                } else if kind == ROOM_1X2 && door != NONE {
                    let dir = room_direction(rooms, x, y, id);
                    self.room_1x2(c, rot, dir, door, coll, room & ROOM_STAIRS != 0);
                } else if kind == ROOM_2X2 && door == UP {
                    self.add("2x2_s1", rel(c, e, 1), rot, none);
                } else if kind == ROOM_2X2 && door != NONE {
                    let mut dir = cw(door);
                    let (a, b) = step(dir);
                    if rooms.get(x + a, y + b) & ID_MASK != id {
                        dir = cw(cw(dir));
                    }
                    self.room_2x2(c, rot, dir, door, coll);
                }
            }
        }
    }

    /// addRoom1x1: the room turned toward its door, a secret one with no door to the side.
    fn room_1x1(&mut self, c: [i32; 3], rot: u8, door: i32, coll: Collection) {
        let mut name = coll.room_1x1(self.random);
        let (turn, off) = match door {
            NORTH => (3, [1, 0, 6]),
            SOUTH => (1, [7, 0, 0]),
            WEST => (2, [7, 0, 6]),
            EAST => (0, [1, 0, 0]),
            _ => {
                name = coll.secret_1x1(self.random);
                (0, [1, 0, 0])
            }
        };
        let o = rotate_pos(off, rot);
        self.add(&name, [c[0] + o[0], c[1], c[2] + o[2]], rot + turn, Mirror::None);
    }

    /// addRoom1x2: the table of door side and room direction.
    fn room_1x2(
        &mut self,
        c: [i32; 3],
        rot: u8,
        dir: i32,
        door: i32,
        coll: Collection,
        stairs: bool,
    ) {
        let (n, e, s, w) =
            (turned(rot, NORTH), turned(rot, EAST), turned(rot, SOUTH), turned(rot, WEST));
        let (side, front, secret) = (0, 1, 2);
        let (which, pos, turn, mirror) = match (door, dir) {
            (EAST, SOUTH) => (side, rel(c, e, 1), 0, Mirror::None),
            (EAST, NORTH) => (side, rel(rel(c, e, 1), s, 6), 0, Mirror::Z),
            (WEST, NORTH) => (side, rel(rel(c, e, 7), s, 6), 2, Mirror::None),
            (WEST, SOUTH) => (side, rel(c, e, 7), 0, Mirror::X),
            (SOUTH, EAST) => (side, rel(c, e, 1), 1, Mirror::Z),
            (SOUTH, WEST) => (side, rel(c, e, 7), 1, Mirror::None),
            (NORTH, WEST) => (side, rel(rel(c, e, 7), s, 6), 1, Mirror::X),
            (NORTH, EAST) => (side, rel(rel(c, e, 1), s, 6), 3, Mirror::None),
            (SOUTH, NORTH) => (front, rel(rel(c, e, 1), n, 8), 0, Mirror::None),
            (NORTH, SOUTH) => (front, rel(rel(c, e, 7), s, 14), 2, Mirror::None),
            (WEST, EAST) => (front, rel(c, e, 15), 1, Mirror::None),
            (EAST, WEST) => (front, rel(rel(c, w, 7), s, 6), 3, Mirror::None),
            (UP, EAST) => (secret, rel(c, e, 15), 1, Mirror::None),
            (UP, SOUTH) => (secret, rel(c, e, 1), 0, Mirror::None),
            _ => return,
        };
        let name = match which {
            0 => coll.side_1x2(self.random, stairs),
            1 => coll.front_1x2(self.random, stairs),
            _ => coll.secret_1x2(self.random),
        };
        self.add(&name, pos, rot + turn, mirror);
    }

    /// addRoom2x2.
    fn room_2x2(&mut self, c: [i32; 3], rot: u8, dir: i32, door: i32, coll: Collection) {
        let (x, z, turn, mirror) = match (door, dir) {
            (EAST, SOUTH) => (-7, 0, 0, Mirror::None),
            (EAST, NORTH) => (-7, 6, 0, Mirror::Z),
            (NORTH, EAST) => (1, 14, 3, Mirror::None),
            (NORTH, WEST) => (7, 14, 3, Mirror::Z),
            (SOUTH, WEST) => (7, -8, 1, Mirror::None),
            (SOUTH, EAST) => (1, -8, 1, Mirror::Z),
            (WEST, NORTH) => (15, 6, 2, Mirror::None),
            (WEST, SOUTH) => (15, 0, 0, Mirror::X),
            _ => (0, 0, 0, Mirror::None),
        };
        let o = rotate_pos([x, 0, z], rot);
        let name = coll.room_2x2(self.random);
        self.add(&name, [c[0] + o[0], c[1], c[2] + o[2]], rot + turn, mirror);
    }
}

impl Structures {
    pub(super) fn is_mansion_chunk(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> bool {
        let (rx, rz) = GRID.region(chunk_x, chunk_z);
        if GRID.triangular(self.seed, rx, rz) != (chunk_x, chunk_z) {
            return false;
        }
        let middle = [chunk_x * 16 + 8, t.structure_y(chunk_x, chunk_z, 1), chunk_z * 16 + 8];
        biomes_only(t, middle, 32, &self.mansion_biomes)
    }

    /// The mansion starting in a chunk, laid out once.
    fn mansion_at(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Arc<Option<Mansion>> {
        self.mansions.get((chunk_x, chunk_z), super::START_CACHE, || {
            self.is_mansion_chunk(t, chunk_x, chunk_z)
                .then(|| self.lay_mansion(t, chunk_x, chunk_z))
        })
    }

    /// The start (sub_4FBC760): the turn, the height from the start chunk's terrain, the grid and
    /// the pieces.
    fn lay_mansion(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Mansion {
        // The height comes from the undecorated start chunk: seed 12345's mansions at chunks
        // 645 584 and 1229 -509 put their illagers where BDS 1.26.60 spawns them.
        // The region's random after the spread draws, as BDS hands it to the start
        // (sub_5398EA0).
        let (rx, rz) = GRID.region(chunk_x, chunk_z);
        let mut random = GRID.triangular_random(self.seed, rx, rz);
        let rotation = random.int_n(4) as u8;
        // The far corner columns by turn (qword_1541748, dword_1541754).
        let r = usize::from(rotation);
        let fx = [12, 2, 2, 12][r];
        let fz = [12, 12, 2, 2][r];
        let start = (t.raw)(chunk_x, chunk_z);
        let (x, z) = (chunk_x * 16, chunk_z * 16);
        let low = [(7, 7), (7, fz), (fx, 7), (fx, fz)]
            .iter()
            .map(|&(a, b)| self.top_solid(&start, x + a, z + b, false))
            .min()
            .unwrap_or(MAX_Y);
        let origin = [x + 8, low.max(SEA_LEVEL - 1) + 1, z + 8];
        let layout = Layout::new(&mut random);
        let plan = Plan { base: layout.base, third: layout.third, rooms: layout.rooms };
        let mut placer = Placer { s: self, random: &mut random, pieces: Vec::new() };
        placer.create(origin, rotation, &plan);
        let pieces = placer.pieces;
        let first = pieces.first().map_or(BlockBox::default(), |p| p.bounds);
        let bounds = pieces.iter().fold(first, |b, p| b.union(&p.bounds));
        Mansion { origin, rotation, pieces, bounds }
    }

    /// Writes the mansions with a piece in a chunk: the pieces, then the foundation and the
    /// entrance steps (WoodlandMansionStart's post pass).
    pub(super) fn place_mansions(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let (rx0, rz0) = GRID.region(chunk_x - REACH, chunk_z - REACH);
        let (rx1, rz1) = GRID.region(chunk_x + REACH, chunk_z + REACH);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.triangular(self.seed, rx, rz);
                if (sx - chunk_x).abs() > REACH || (sz - chunk_z).abs() > REACH {
                    continue;
                }
                let m = self.mansion_at(t, sx, sz);
                let Some(m) = m.as_ref().as_ref().filter(|m| m.bounds.intersects(&chunk)) else {
                    continue;
                };
                let mut b = self.build(target, chunk_x, chunk_z);
                // The chunk's random rolls the allays and the chest seeds.
                b.random.reseed(population_seed(self.seed, chunk_x, chunk_z));
                for p in m.pieces.iter().filter(|p| p.bounds.intersects(&chunk)) {
                    b.mansion_piece(p);
                }
                b.mansion_foundation(m);
                b.mansion_steps(m);
            }
        }
    }
}

impl Build<'_> {
    /// One template into the chunk, then its markers (sub_4FC6500).
    fn mansion_piece(&mut self, p: &MansionPiece) {
        let s = self.s;
        let Some(prepared) = s.templates.get(&format!("mansion/{}", p.name)) else { return };
        let states = s.templates.states(&prepared, p.rotation, p.mirror);
        let mut markers = Vec::new();
        for block in &prepared.template.blocks {
            let name = prepared.template.palette[block.state].name.as_str();
            let r = rotate_pos(mirror_pos(block.pos, p.mirror), p.rotation);
            let pos = [p.pos[0] + r[0], p.pos[1] + r[1], p.pos[2] + r[2]];
            match name {
                "minecraft:structure_block" => {
                    if let Some(marker) = block.text("metadata").filter(|m| !m.is_empty()) {
                        markers.push((block.pos, pos, marker.to_string()));
                    }
                    continue;
                }
                "minecraft:jigsaw" | "minecraft:structure_void" => continue,
                _ => {}
            }
            let Some(converted) = states[block.state] else { continue };
            if !self.set_world(pos, converted.id) {
                continue;
            }
            self.drop_entity(pos);
            if converted.water && s.registry.holds_liquid(converted.id) {
                self.set_water(pos);
            }
            if let Some(kind) = entity_for(&s.registry, converted.id, name) {
                self.push_entity(pos, kind);
            }
        }
        let order = marker_order(markers.iter().map(|m| m.0).collect());
        for (_, pos, marker) in order.into_iter().map(|i| markers[i].clone()) {
            // The chest's turn before the piece's: 0 north, 1 east, 2 south, 3 west; a mirror
            // swaps the sides it flips. Any other name starting with Chest faces north.
            let side = match marker.as_str() {
                "ChestEast" => Some(if p.mirror == Mirror::X { 3 } else { 1 }),
                "ChestSouth" => Some(if p.mirror == Mirror::Z { 0 } else { 2 }),
                "ChestWest" => Some(if p.mirror == Mirror::X { 1 } else { 3 }),
                m if m.starts_with("Chest") => Some(if p.mirror == Mirror::Z { 2 } else { 0 }),
                "Group of Allays" => {
                    if self.set_world(pos, s.world.air) {
                        self.drop_entity(pos);
                    }
                    // Only the chunk holding the marker draws its count.
                    if !self.bounds.contains(pos) {
                        continue;
                    }
                    for _ in 0..self.random.int_n(3) + 1 {
                        self.structure_mob(pos, "minecraft:allay");
                    }
                    None
                }
                "Warrior" => {
                    self.structure_mob(pos, "minecraft:vindicator");
                    None
                }
                "Mage" => {
                    self.structure_mob(pos, "minecraft:evocation_illager");
                    None
                }
                _ => None,
            };
            if let Some(side) = side {
                // Legacy chest directions: 2 north, 5 east, 3 south, 4 west.
                let facing = [2, 5, 3, 4][(usize::from(p.rotation) + side) & 3];
                self.origin = [0; 3];
                self.chest(
                    pos[0],
                    pos[1],
                    pos[2],
                    facing,
                    "loot_tables/chests/woodland_mansion.json",
                );
            }
        }
    }

    /// A mob a marker places, recorded by the chunk holding its block.
    fn structure_mob(&mut self, pos: [i32; 3], mob: &str) {
        if self.bounds.contains(pos) {
            self.base.mobs.push(MobSpawn::at(pos, mob, "minecraft:entity_spawned", "structure"));
        }
    }

    /// Cobblestone below a position through air and liquid, down to y 2.
    fn cobble_down(&mut self, x: i32, y: i32, z: i32) {
        if y <= 2 {
            return;
        }
        let cobblestone = self.s.world.cobblestone;
        for yy in (2..y).rev() {
            let block = self.get(x, yy, z);
            if block != self.s.world.air && !self.s.liquid(block) {
                return;
            }
            self.put(cobblestone, x, yy, z);
        }
    }

    /// Cobblestone under the mansion's floor where a piece's box stands over air or liquid.
    fn mansion_foundation(&mut self, m: &Mansion) {
        let y0 = m.bounds.min[1];
        let c = self.bounds;
        for x in c.min[0]..=c.max[0] {
            for z in c.min[2]..=c.max[2] {
                let p = [x, y0, z];
                if self.get(x, y0, z) == self.s.world.air || !m.bounds.contains(p) {
                    continue;
                }
                if m.pieces.iter().any(|q| q.bounds.contains(p)) {
                    self.cobble_down(x, y0, z);
                }
            }
        }
    }

    /// The two runs of cobblestone stairs beside the entrance (sub_4FBF5B0 with sub_4FBFD00):
    /// each starts 9 east of the start, 2 and 12 south, two columns wide, and steps down outward
    /// while it finds air.
    fn mansion_steps(&mut self, m: &Mansion) {
        let (e, s, n) =
            (turned(m.rotation, EAST), turned(m.rotation, SOUTH), turned(m.rotation, NORTH));
        let origin = [m.origin[0], m.origin[1] - 1, m.origin[2]];
        // The weirdo_direction of a stair rising toward the mansion, by the run's direction.
        let rise = |d: i32| match d {
            WEST => 0,
            EAST => 1,
            NORTH => 2,
            _ => 3,
        };
        for (south, dir) in [(2, n), (12, s)] {
            let props = [
                ("weirdo_direction", Prop::Int(rise(dir))),
                ("upside_down_bit", Prop::Bool(false)),
            ];
            let stair = self.s.state("stone_stairs", &props);
            let start = rel(rel(origin, e, 9), s, south);
            for col in 0..2 {
                let mut pos = rel(start, e, col);
                let (dx, dz) = step(dir);
                while self.bounds.contains(pos)
                    && self.get(pos[0], pos[1], pos[2]) == self.s.world.air
                {
                    self.put(stair, pos[0], pos[1], pos[2]);
                    self.cobble_down(pos[0], pos[1], pos[2]);
                    pos = [pos[0] + dx, pos[1] - 1, pos[2] + dz];
                }
            }
        }
    }
}

impl Structures {
    /// The boxes of the woodland mansions reaching a chunk.
    pub(super) fn mansion_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let (rx0, rz0) = GRID.region(chunk_x - REACH, chunk_z - REACH);
        let (rx1, rz1) = GRID.region(chunk_x + REACH, chunk_z + REACH);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.triangular(self.seed, rx, rz);
                if (sx - chunk_x).abs() > REACH || (sz - chunk_z).abs() > REACH {
                    continue;
                }
                if let Some(m) = self.mansion_at(t, sx, sz).as_ref() {
                    f(&m.bounds);
                }
            }
        }
    }
}
