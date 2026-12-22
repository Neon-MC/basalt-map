//! The fortress pieces' blocks (their vtables' slot 5).

use serde_json::Value;

use super::fortress::{Kind, Piece};
use super::{HEIGHT, Nether, NetherChunk, default, fence, look};
use crate::blocks::Registry;
use crate::overworld::feature::{BlockEntity, EntityKind, population_seed};
use crate::rand::Mt;
use crate::structure::BlockBox;

/// The blocks fortress pieces place.
pub(super) struct Blocks {
    bricks: u16,
    fence: u16,
    wart: u16,
    soul_sand: u16,
    lava: u16,
    spawner: u16,
    chest: u16,
    /// By weirdo_direction.
    stairs: [u16; 4],
    /// The fence by joined sides.
    pub fences: [u16; 16],
}

impl Blocks {
    pub fn load(registry: &Registry) -> Result<Self, String> {
        let get = |name: &str| default(registry, &format!("minecraft:{name}"));
        let stairs = [0, 1, 2, 3].map(|d| {
            look(registry, "minecraft:nether_brick_stairs", &[("weirdo_direction", Value::from(d))])
        });
        let [s0, s1, s2, s3] = stairs;
        Ok(Self {
            bricks: get("nether_brick")?,
            fence: get("nether_brick_fence")?,
            wart: get("nether_wart")?,
            soul_sand: get("soul_sand")?,
            lava: get("lava")?,
            spawner: get("mob_spawner")?,
            chest: look(
                registry,
                "minecraft:chest",
                &[("minecraft:cardinal_direction", Value::from("west"))],
            )?,
            stairs: [s0?, s1?, s2?, s3?],
            fences: fence::fences(registry)?,
        })
    }
}

/// A stairs' weirdo_direction turned by the piece's orientation (sub_D254F10's table, as for
/// strongholds).
const WEIRDO: [[usize; 4]; 4] = [[0, 1, 3, 2], [2, 3, 0, 1], [0, 1, 2, 3], [2, 3, 1, 0]];

const LOOT: &str = "loot_tables/chests/nether_bridge.json";

impl Nether {
    /// Builds the pieces of the fortresses that reach a chunk.
    pub(super) fn place_fortresses(&self, cx: i32, cz: i32, chunk: &mut NetherChunk) {
        let bounds =
            BlockBox { min: [cx * 16, 0, cz * 16], max: [cx * 16 + 15, HEIGHT - 1, cz * 16 + 15] };
        let mut random = None;
        self.fortresses_near(cx, cz, &bounds, |f| {
            let random = random.get_or_insert_with(|| Mt::new(population_seed(self.seed, cx, cz)));
            for p in f.pieces.iter().filter(|p| p.bounds.intersects(&bounds)) {
                let mut b =
                    Build { n: self, b: &self.fortress_blocks, c: chunk, bounds, random, p };
                b.build();
            }
        });
    }
}

struct Build<'a> {
    n: &'a Nether,
    b: &'a Blocks,
    c: &'a mut NetherChunk,
    bounds: BlockBox,
    random: &'a mut Mt,
    p: &'a Piece,
}

impl Build<'_> {
    /// placeBlock: a piece position, inside the chunk only.
    fn put(&mut self, block: u16, x: i32, y: i32, z: i32) {
        let w = self.p.world(x, y, z);
        if self.bounds.contains(w) {
            self.c.set((w[0] & 15) as usize, w[1], (w[2] & 15) as usize, block);
            self.c.drop_entity(w);
        }
    }

    /// generateBox (sub_D260890): `edge` on the box's faces, `inner` inside, y, x, z order.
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

    fn solid(&mut self, from: [i32; 3], to: [i32; 3], block: u16) {
        self.fill(from, to, block, block);
    }

    /// fillColumnDown (sub_D255920) with nether bricks: down through air and liquid to the
    /// first other block, no lower than y 2.
    fn down(&mut self, x: i32, y: i32, z: i32) {
        let [wx, mut wy, wz] = self.p.world(x, y, z);
        if !self.bounds.contains([wx, wy, wz]) {
            return;
        }
        let ids = self.n.ids;
        let (lx, lz) = ((wx & 15) as usize, (wz & 15) as usize);
        while wy > 1 {
            let block = self.c.block(lx, wy, lz);
            if ![ids.air, ids.lava, ids.flowing_lava, ids.water, ids.flowing_water].contains(&block)
            {
                return;
            }
            self.c.set(lx, wy, lz, self.b.bricks);
            wy -= 1;
        }
    }

    /// Columns down at y -1 under x0..=x1 and z0..=z1.
    fn down_area(&mut self, x0: i32, z0: i32, x1: i32, z1: i32) {
        for x in x0..=x1 {
            for z in z0..=z1 {
                self.down(x, -1, z);
            }
        }
    }

    /// Nether brick stairs facing weirdo_direction `d` in the piece.
    fn stairs(&self, d: usize) -> u16 {
        self.b.stairs[WEIRDO[(self.p.orient & 3) as usize][d & 3]]
    }

    /// createChest (sub_D254CA0): a chest facing west (BDS leaves chests unturned) with the
    /// fortress loot and a seed from the chunk's random, unless a chest is there already.
    fn chest(&mut self, x: i32, y: i32, z: i32) {
        let w = self.p.world(x, y, z);
        let (lx, lz) = ((w[0] & 15) as usize, (w[2] & 15) as usize);
        if !self.bounds.contains(w) || self.c.block(lx, w[1], lz) == self.b.chest {
            return;
        }
        self.c.set(lx, w[1], lz, self.b.chest);
        self.c.drop_entity(w);
        let loot_seed = (self.random.next_u32() >> 1) as i32;
        self.c.entities.push(BlockEntity {
            position: w,
            kind: EntityKind::Chest { loot_table: LOOT, loot_seed },
        });
    }

    fn build(&mut self) {
        use Kind::*;
        match self.p.kind {
            Start | BridgeCrossing => self.bridge_crossing(),
            BridgeStraight => self.bridge_straight(),
            EndFiller => self.end_filler(),
            RoomCrossing => self.room_crossing(),
            StairsRoom => self.stairs_room(),
            MonsterThrone => self.monster_throne(),
            CastleEntrance => {
                self.castle_top();
                self.entrance();
            }
            StalkRoom => {
                self.castle_top();
                self.stalk_room();
            }
            Corridor => self.corridor(),
            CorridorCrossing => self.corridor_crossing(),
            RightTurn => self.turn(false),
            LeftTurn => self.turn(true),
            CorridorStairs => self.corridor_stairs(),
            TBalcony => self.t_balcony(),
        }
    }

    fn bridge_straight(&mut self) {
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        self.solid([0, 3, 0], [4, 4, 18], nb);
        self.solid([1, 5, 0], [3, 7, 18], air);
        self.solid([0, 5, 0], [0, 5, 18], nb);
        self.solid([4, 5, 0], [4, 5, 18], nb);
        self.solid([0, 2, 0], [4, 2, 5], nb);
        self.solid([0, 2, 13], [4, 2, 18], nb);
        self.solid([0, 0, 0], [4, 1, 3], nb);
        self.solid([0, 0, 15], [4, 1, 18], nb);
        for x in 0..=4 {
            for j in 0..=2 {
                self.down(x, -1, j);
                self.down(x, -1, 18 - j);
            }
        }
        for (from, to) in [
            ([0, 1, 1], [0, 4, 1]),
            ([0, 3, 4], [0, 4, 4]),
            ([0, 3, 14], [0, 4, 14]),
            ([0, 1, 17], [0, 4, 17]),
            ([4, 1, 1], [4, 4, 1]),
            ([4, 3, 4], [4, 4, 4]),
            ([4, 3, 14], [4, 4, 14]),
            ([4, 1, 17], [4, 4, 17]),
        ] {
            self.solid(from, to, f);
        }
    }

    fn bridge_crossing(&mut self) {
        let (nb, air) = (self.b.bricks, self.n.ids.air);
        self.solid([7, 3, 0], [11, 4, 18], nb);
        self.solid([0, 3, 7], [18, 4, 11], nb);
        self.solid([8, 5, 0], [10, 7, 18], air);
        self.solid([0, 5, 8], [18, 7, 10], air);
        for (from, to) in [
            ([7, 5, 0], [7, 5, 7]),
            ([7, 5, 11], [7, 5, 18]),
            ([11, 5, 0], [11, 5, 7]),
            ([11, 5, 11], [11, 5, 18]),
            ([0, 5, 7], [7, 5, 7]),
            ([11, 5, 7], [18, 5, 7]),
            ([0, 5, 11], [7, 5, 11]),
            ([11, 5, 11], [18, 5, 11]),
            ([7, 2, 0], [11, 2, 5]),
            ([7, 2, 13], [11, 2, 18]),
            ([7, 0, 0], [11, 1, 3]),
            ([7, 0, 15], [11, 1, 18]),
        ] {
            self.solid(from, to, nb);
        }
        for x in 7..=11 {
            for j in 0..=2 {
                self.down(x, -1, j);
                self.down(x, -1, 18 - j);
            }
        }
        self.solid([0, 2, 7], [5, 2, 11], nb);
        self.solid([13, 2, 7], [18, 2, 11], nb);
        self.solid([0, 0, 7], [3, 1, 11], nb);
        self.solid([15, 0, 7], [18, 1, 11], nb);
        for j in 0..=2 {
            for z in 7..=11 {
                self.down(j, -1, z);
                self.down(18 - j, -1, z);
            }
        }
    }

    /// The filler's ragged end from its own random: raw values, the top rows' lengths mod 8,
    /// the ledge's mod 5 and the base's mod 3.
    fn end_filler(&mut self) {
        let mut r = Mt::new(self.p.seed);
        let row = |b: &mut Self, r: &mut Mt, x: i32, y: i32, m: u32| {
            let nb = b.b.bricks;
            b.solid([x, y, 0], [x, y, (r.next_u32() % m) as i32], nb);
        };
        for x in 0..=4 {
            row(self, &mut r, x, 3, 8);
            row(self, &mut r, x, 4, 8);
        }
        row(self, &mut r, 0, 5, 8);
        row(self, &mut r, 4, 5, 8);
        for x in 0..=4 {
            row(self, &mut r, x, 2, 5);
        }
        for x in 0..=4 {
            row(self, &mut r, x, 0, 3);
            row(self, &mut r, x, 1, 3);
        }
    }

    fn room_crossing(&mut self) {
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        self.solid([0, 0, 0], [6, 1, 6], nb);
        self.solid([0, 2, 0], [6, 7, 6], air);
        for (from, to, block) in [
            ([0, 2, 0], [1, 6, 0], nb),
            ([0, 2, 6], [1, 6, 6], nb),
            ([5, 2, 0], [6, 6, 0], nb),
            ([5, 2, 6], [6, 6, 6], nb),
            ([0, 2, 0], [0, 6, 1], nb),
            ([0, 2, 5], [0, 6, 6], nb),
            ([6, 2, 0], [6, 6, 1], nb),
            ([6, 2, 5], [6, 6, 6], nb),
            ([2, 6, 0], [4, 6, 0], nb),
            ([2, 5, 0], [4, 5, 0], f),
            ([2, 6, 6], [4, 6, 6], nb),
            ([2, 5, 6], [4, 5, 6], f),
            ([0, 6, 2], [0, 6, 4], nb),
            ([0, 5, 2], [0, 5, 4], f),
            ([6, 6, 2], [6, 6, 4], nb),
            ([6, 5, 2], [6, 5, 4], f),
        ] {
            self.solid(from, to, block);
        }
        self.down_area(0, 0, 6, 6);
    }

    fn stairs_room(&mut self) {
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        self.solid([0, 0, 0], [6, 1, 6], nb);
        self.solid([0, 2, 0], [6, 10, 6], air);
        for (from, to, block) in [
            ([0, 2, 0], [1, 8, 0], nb),
            ([5, 2, 0], [6, 8, 0], nb),
            ([0, 2, 1], [0, 8, 6], nb),
            ([6, 2, 1], [6, 8, 6], nb),
            ([1, 2, 6], [5, 8, 6], nb),
            ([0, 3, 2], [0, 5, 4], f),
            ([6, 3, 2], [6, 5, 2], f),
            ([6, 3, 4], [6, 5, 4], f),
        ] {
            self.solid(from, to, block);
        }
        self.put(nb, 5, 2, 5);
        for (from, to, block) in [
            ([4, 2, 5], [4, 3, 5], nb),
            ([3, 2, 5], [3, 4, 5], nb),
            ([2, 2, 5], [2, 5, 5], nb),
            ([1, 2, 5], [1, 6, 5], nb),
            ([1, 7, 1], [5, 7, 4], nb),
            ([6, 8, 2], [6, 8, 4], air),
            ([2, 6, 0], [4, 8, 0], nb),
            ([2, 5, 0], [4, 5, 0], f),
        ] {
            self.solid(from, to, block);
        }
        self.down_area(0, 0, 6, 6);
    }

    /// The blaze spawner at (3, 5, 5).
    fn monster_throne(&mut self) {
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        self.solid([0, 2, 0], [6, 7, 7], air);
        for (from, to) in [
            ([1, 0, 0], [5, 1, 7]),
            ([1, 2, 1], [5, 2, 7]),
            ([1, 3, 2], [5, 3, 7]),
            ([1, 4, 3], [5, 4, 7]),
            ([1, 2, 0], [1, 4, 2]),
            ([5, 2, 0], [5, 4, 2]),
            ([1, 5, 2], [1, 5, 3]),
            ([5, 5, 2], [5, 5, 3]),
            ([0, 5, 3], [0, 5, 8]),
            ([6, 5, 3], [6, 5, 8]),
            ([1, 5, 8], [5, 5, 8]),
        ] {
            self.solid(from, to, nb);
        }
        self.put(f, 1, 6, 3);
        self.put(f, 5, 6, 3);
        self.solid([0, 6, 3], [0, 6, 8], f);
        self.solid([6, 6, 3], [6, 6, 8], f);
        self.solid([1, 6, 8], [5, 7, 8], f);
        self.solid([2, 8, 8], [4, 8, 8], f);
        let w = self.p.world(3, 5, 5);
        if self.bounds.contains(w) {
            self.c.set((w[0] & 15) as usize, w[1], (w[2] & 15) as usize, self.b.spawner);
            let kind = EntityKind::Spawner { mob: "minecraft:blaze" };
            self.c.entities.push(BlockEntity { position: w, kind });
        }
        self.down_area(0, 0, 6, 6);
    }

    /// The shell the castle entrance and the stalk room share.
    fn castle_top(&mut self) {
        let (nb, air) = (self.b.bricks, self.n.ids.air);
        self.solid([0, 3, 0], [12, 4, 12], nb);
        self.solid([0, 5, 0], [12, 13, 12], air);
        for (from, to) in [
            ([0, 5, 0], [1, 12, 12]),
            ([11, 5, 0], [12, 12, 12]),
            ([2, 5, 11], [4, 12, 12]),
            ([8, 5, 11], [10, 12, 12]),
            ([5, 9, 11], [7, 12, 12]),
            ([2, 5, 0], [4, 12, 1]),
            ([8, 5, 0], [10, 12, 1]),
            ([5, 9, 0], [7, 12, 1]),
            ([2, 11, 2], [10, 12, 10]),
        ] {
            self.solid(from, to, nb);
        }
    }

    /// The top ring's fences and the side windows.
    fn castle_sides(&mut self) {
        let (nb, f) = (self.b.bricks, self.b.fence);
        for i in (1..=11).step_by(2) {
            self.solid([i, 10, 0], [i, 11, 0], f);
            self.solid([i, 10, 12], [i, 11, 12], f);
            self.solid([0, 10, i], [0, 11, i], f);
            self.solid([12, 10, i], [12, 11, i], f);
            self.put(nb, i, 13, 0);
            self.put(nb, i, 13, 12);
            self.put(nb, 0, 13, i);
            self.put(nb, 12, 13, i);
            self.put(f, i + 1, 13, 0);
            self.put(f, i + 1, 13, 12);
            self.put(f, 0, 13, i + 1);
            self.put(f, 12, 13, i + 1);
        }
        self.put(f, 0, 13, 0);
        self.put(f, 0, 13, 12);
        self.put(f, 0, 13, 0);
        self.put(f, 12, 13, 0);
        for z in [3, 5, 7, 9] {
            self.solid([1, 7, z], [1, 8, z], f);
            self.solid([11, 7, z], [11, 8, z], f);
        }
    }

    /// The cross of floor under both castle rooms and its columns down.
    fn castle_base(&mut self) {
        let nb = self.b.bricks;
        for (from, to) in [
            ([4, 2, 0], [8, 2, 12]),
            ([0, 2, 4], [12, 2, 8]),
            ([4, 0, 0], [8, 1, 3]),
            ([4, 0, 9], [8, 1, 12]),
            ([0, 0, 4], [3, 1, 8]),
            ([9, 0, 4], [12, 1, 8]),
        ] {
            self.solid(from, to, nb);
        }
        for x in 4..=8 {
            for j in 0..=2 {
                self.down(x, -1, j);
                self.down(x, -1, 12 - j);
            }
        }
        for j in 0..=2 {
            for z in 4..=8 {
                self.down(j, -1, z);
                self.down(12 - j, -1, z);
            }
        }
    }

    /// The castle entrance, with its lava well in the middle.
    fn entrance(&mut self) {
        let (nb, air) = (self.b.bricks, self.n.ids.air);
        self.solid([5, 8, 0], [7, 8, 0], self.b.fence);
        self.castle_sides();
        self.castle_base();
        self.solid([5, 5, 5], [7, 5, 7], nb);
        self.solid([6, 1, 6], [6, 4, 6], air);
        self.put(nb, 6, 0, 6);
        self.put(self.b.lava, 6, 5, 6);
    }

    /// The castle room with nether wart on soul sand.
    fn stalk_room(&mut self) {
        self.castle_sides();
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        let north = self.stairs(3);
        for i in 0..=6 {
            let j = i + 4;
            for x in 5..=7 {
                self.put(north, x, i + 5, j);
            }
            if (1..=4).contains(&i) {
                self.solid([5, 5, j], [7, i + 4, j], nb);
                self.solid([5, i + 6, j], [7, i + 9, j], air);
            } else if i >= 5 {
                self.solid([5, 8, j], [7, i + 4, j], nb);
                self.solid([5, i + 6, j], [7, i + 9, j], air);
            }
        }
        for x in 5..=7 {
            self.put(north, x, 12, 11);
        }
        self.solid([5, 6, 7], [5, 7, 7], f);
        self.solid([7, 6, 7], [7, 7, 7], f);
        self.solid([5, 13, 12], [7, 13, 12], air);
        for (from, to) in [
            ([2, 5, 2], [3, 5, 3]),
            ([2, 5, 9], [3, 5, 10]),
            ([2, 5, 4], [2, 5, 8]),
            ([9, 5, 2], [10, 5, 3]),
            ([9, 5, 9], [10, 5, 10]),
            ([10, 5, 4], [10, 5, 8]),
        ] {
            self.solid(from, to, nb);
        }
        let (west, east) = (self.stairs(1), self.stairs(0));
        for z in [2, 3, 9, 10] {
            self.put(west, 4, 5, z);
        }
        for z in [2, 3, 9, 10] {
            self.put(east, 8, 5, z);
        }
        let (soul, wart) = (self.b.soul_sand, self.b.wart);
        self.solid([3, 4, 4], [4, 4, 8], soul);
        self.solid([8, 4, 4], [9, 4, 8], soul);
        self.solid([3, 5, 4], [4, 5, 8], wart);
        self.solid([8, 5, 4], [9, 5, 8], wart);
        self.castle_base();
    }

    fn corridor(&mut self) {
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        self.solid([0, 0, 0], [4, 1, 4], nb);
        self.solid([0, 2, 0], [4, 5, 4], air);
        self.solid([0, 2, 0], [0, 5, 4], nb);
        self.solid([4, 2, 0], [4, 5, 4], nb);
        self.solid([0, 3, 1], [0, 4, 1], f);
        self.solid([0, 3, 3], [0, 4, 3], f);
        self.solid([4, 3, 1], [4, 4, 1], f);
        self.solid([4, 3, 3], [4, 4, 3], f);
        self.solid([0, 6, 0], [4, 6, 4], nb);
        self.down_area(0, 0, 4, 4);
    }

    fn corridor_crossing(&mut self) {
        let (nb, air) = (self.b.bricks, self.n.ids.air);
        self.solid([0, 0, 0], [4, 1, 4], nb);
        self.solid([0, 2, 0], [4, 5, 4], air);
        self.solid([0, 2, 0], [0, 5, 0], nb);
        self.solid([4, 2, 0], [4, 5, 0], nb);
        self.solid([0, 2, 4], [0, 5, 4], nb);
        self.solid([4, 2, 4], [4, 5, 4], nb);
        self.solid([0, 6, 0], [4, 6, 4], nb);
        self.down_area(0, 0, 4, 4);
    }

    /// The right turn, or the left: the wall it turns away from, and a chest by the far wall.
    fn turn(&mut self, left: bool) {
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        self.solid([0, 0, 0], [4, 1, 4], nb);
        self.solid([0, 2, 0], [4, 5, 4], air);
        if left {
            self.solid([4, 2, 0], [4, 5, 4], nb);
            self.solid([4, 3, 1], [4, 4, 1], f);
            self.solid([4, 3, 3], [4, 4, 3], f);
            self.solid([0, 2, 0], [0, 5, 0], nb);
            self.solid([0, 2, 4], [3, 5, 4], nb);
        } else {
            self.solid([0, 2, 0], [0, 5, 4], nb);
            self.solid([0, 3, 1], [0, 4, 1], f);
            self.solid([0, 3, 3], [0, 4, 3], f);
            self.solid([4, 2, 0], [4, 5, 0], nb);
            self.solid([1, 2, 4], [4, 5, 4], nb);
        }
        self.fill([1, 3, 4], [1, 4, 4], f, nb);
        self.fill([3, 3, 4], [3, 4, 4], f, nb);
        if self.p.chest {
            if left {
                self.chest(3, 2, 3);
            } else {
                self.chest(1, 2, 3);
            }
        }
        self.solid([0, 6, 0], [4, 6, 4], nb);
        self.down_area(0, 0, 4, 4);
    }

    fn corridor_stairs(&mut self) {
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        let south = self.stairs(2);
        for i in 0..=9 {
            let j = (7 - i).max(1);
            let k = (j + 5).max(14 - i).min(13);
            self.solid([0, 0, i], [4, j, i], nb);
            self.solid([1, j + 1, i], [3, k - 1, i], air);
            if i <= 6 {
                for x in 1..=3 {
                    self.put(south, x, j + 1, i);
                }
            }
            self.solid([0, k, i], [4, k, i], nb);
            self.solid([0, j + 1, i], [0, k - 1, i], nb);
            self.solid([4, j + 1, i], [4, k - 1, i], nb);
            if i & 1 == 0 {
                self.solid([0, j + 2, i], [0, j + 3, i], f);
                self.solid([4, j + 2, i], [4, j + 3, i], f);
            }
            for x in 0..=4 {
                self.down(x, -1, i);
            }
        }
    }

    fn t_balcony(&mut self) {
        let (nb, air, f) = (self.b.bricks, self.n.ids.air, self.b.fence);
        for (from, to, block) in [
            ([0, 0, 0], [8, 1, 8], nb),
            ([0, 2, 0], [8, 5, 8], air),
            ([0, 6, 0], [8, 6, 5], nb),
            ([0, 2, 0], [2, 5, 0], nb),
            ([6, 2, 0], [8, 5, 0], nb),
            ([1, 3, 0], [1, 4, 0], f),
            ([7, 3, 0], [7, 4, 0], f),
            ([0, 2, 4], [8, 2, 8], nb),
            ([1, 1, 4], [2, 2, 4], air),
            ([6, 1, 4], [7, 2, 4], air),
            ([0, 3, 8], [8, 3, 8], f),
            ([0, 3, 6], [0, 3, 7], f),
            ([8, 3, 6], [8, 3, 7], f),
            ([0, 3, 4], [0, 5, 5], nb),
            ([8, 3, 4], [8, 5, 5], nb),
            ([1, 3, 5], [2, 5, 5], nb),
            ([6, 3, 5], [7, 5, 5], nb),
            ([1, 4, 5], [1, 5, 5], f),
            ([7, 4, 5], [7, 5, 5], f),
        ] {
            self.solid(from, to, block);
        }
        for z in 0..=5 {
            for x in 0..=8 {
                self.down(x, -1, z);
            }
        }
    }
}
