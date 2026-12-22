//! End cities, written from Helix's end city files (BDS 1.26.52: EndCityFeature, the chunk
//! test sub_4E400E0, the height sub_4E402F0 and the start sub_4E40A30, and EndCityPieces, the
//! recursion sub_4E41EA0, the tower, fat tower, bridge and house tower generators sub_4E42570,
//! sub_4E43EF0, sub_4E45340 and sub_4E46930, the piece sub_4E48460 with its markers
//! sub_4E492D0). The layout is Java's EndCityPieces with Bedrock's template names; Bedrock never
//! refuses a generator's pieces for overlapping older ones.

use std::sync::{Arc, Mutex, OnceLock};

use serde_json::Value;

use super::{End, EndChunk, HEIGHT, START_CACHE, look};
use crate::overworld::feature::{BlockEntity, EntityKind, population_seed};
use crate::rand::Mt;
use crate::structure::convert::entity_for;
use crate::structure::{BlockBox, Grid, Mirror, MobSpawn, intern, rotate_facing, rotate_pos};

/// The placement: a triangular spread.
const GRID: Grid = Grid { spacing: 20, separation: 11, salt: 10_387_313 };
/// A city lies more than 64 chunks from the origin, on ground at least 60 high.
const MIN_CHUNKS2: i64 = 64 * 64;
const MIN_Y: i32 = 60;
/// How many chunks from its start a city's pieces are looked for.
const REACH: i32 = 12;

const MAX_DEPTH: i32 = 9;
/// The depth at which an unbridged tower gets a top instead of a fat tower.
const TOWER_TOP_DEPTH: i32 = 7;
const LOOT: &str = "loot_tables/chests/end_city_treasure.json";
/// The item frame's facing_direction by the piece's turn: south, west, north, east.
const ELYTRA_FACING: [usize; 4] = [3, 4, 2, 5];
/// The heads of the 1.12 templates' SkullType values.
const SKULLS: [&str; 7] = [
    "skeleton_skull",
    "wither_skeleton_skull",
    "zombie_head",
    "player_head",
    "creeper_head",
    "dragon_head",
    "piglin_head",
];

/// One template of a city.
#[derive(Debug, Clone)]
struct Piece {
    name: &'static str,
    pos: [i32; 3],
    rotation: u8,
    /// Places the template's air too.
    overwrite: bool,
    bounds: BlockBox,
}

pub(super) struct City {
    pieces: Vec<Piece>,
    bounds: BlockBox,
}

#[derive(Clone, Copy)]
enum Generator {
    Tower,
    FatTower,
    Bridge,
    HouseTower,
}

/// Where a bridge leaves a tower, and its turn.
const TOWER_BRIDGES: [(u8, [i32; 3]); 4] =
    [(0, [1, -1, 0]), (1, [6, -1, 1]), (3, [0, -1, 5]), (2, [5, -1, 6])];
const FAT_TOWER_BRIDGES: [(u8, [i32; 3]); 4] =
    [(0, [4, -1, 0]), (1, [12, -1, 4]), (3, [0, -1, 8]), (2, [8, -1, 12])];

struct Layout<'a> {
    e: &'a End,
    random: Mt,
    pieces: Vec<Piece>,
    /// One ship per city.
    ship_built: bool,
}

impl Layout<'_> {
    /// nextBoolean: bit 27 of a draw (sub_ED4A020).
    fn next_bool(&mut self) -> bool {
        self.random.next_u32() & 1 << 27 != 0
    }

    fn piece(&mut self, name: &'static str, pos: [i32; 3], rotation: u8, overwrite: bool) -> Piece {
        let mut bounds = BlockBox::default();
        if let Some(t) = self.e.templates.get(&format!("endcity/{name}")) {
            let s = t.template.size;
            let a = rotate_pos([s[0] - 1, s[1] - 1, s[2] - 1], rotation);
            bounds = BlockBox::new(
                [pos[0] + a[0].min(0), pos[1], pos[2] + a[2].min(0)],
                [pos[0] + a[0].max(0), pos[1] + a[1], pos[2] + a[2].max(0)],
            );
        }
        let p = Piece { name, pos, rotation, overwrite, bounds };
        self.pieces.push(p.clone());
        p
    }

    /// A template joined to its parent at an offset turned by the parent's turn
    /// (StructureTemplate's connected position, sub_D2B50C0).
    fn add(
        &mut self,
        parent: &Piece,
        offset: [i32; 3],
        name: &'static str,
        rotation: u8,
        overwrite: bool,
    ) -> Piece {
        let o = rotate_pos(offset, parent.rotation);
        let pos = [parent.pos[0] + o[0], parent.pos[1] + o[1], parent.pos[2] + o[2]];
        self.piece(name, pos, rotation, overwrite)
    }

    /// Runs a generator below the depth limit: when it fails its pieces are dropped, when it
    /// succeeds one more draw follows (Java's depth tag).
    fn children(&mut self, g: Generator, depth: i32, parent: &Piece, offset: [i32; 3]) -> bool {
        if depth >= MAX_DEPTH {
            return false;
        }
        let n = self.pieces.len();
        let ok = match g {
            Generator::Tower => self.tower(depth, parent),
            Generator::FatTower => self.fat_tower(depth, parent),
            Generator::Bridge => self.bridge(depth, parent),
            Generator::HouseTower => self.house_tower(depth, parent, offset),
        };
        if !ok {
            self.pieces.truncate(n);
            return false;
        }
        self.random.next_u32();
        true
    }

    /// A base, two to four pieces, then bridges from one of them, or a fat tower on top.
    fn tower(&mut self, depth: i32, parent: &Piece) -> bool {
        let rot = parent.rotation;
        let dx = self.random.int_n(2);
        let dz = self.random.int_n(2);
        let mut p = self.add(parent, [3 + dx, -3, 3 + dz], "tower_base", rot, true);
        p = self.add(&p, [0, 7, 0], "tower_piece", rot, true);
        let mut from = None;
        if self.random.int_n(3) == 0 {
            from = Some(p.clone());
        }
        let n = self.random.int_n(3);
        for i in 0..=n {
            p = self.add(&p, [0, 4, 0], "tower_piece", rot, true);
            if i < n && self.next_bool() {
                from = Some(p.clone());
            }
        }
        let Some(from) = from else {
            if depth != TOWER_TOP_DEPTH {
                return self.children(Generator::FatTower, depth + 1, &p, [0; 3]);
            }
            self.add(&p, [-1, 4, -1], "tower_top", rot, true);
            return true;
        };
        for (turn, offset) in TOWER_BRIDGES {
            if !self.next_bool() {
                continue;
            }
            let end = self.add(&from, offset, "bridge_end", (rot + turn) % 4, true);
            self.children(Generator::Bridge, depth + 1, &end, [0; 3]);
        }
        self.add(&p, [-1, 4, -1], "tower_top", rot, true);
        true
    }

    /// A base, a middle, up to two more middles with bridges, and a top.
    fn fat_tower(&mut self, depth: i32, parent: &Piece) -> bool {
        let rot = parent.rotation;
        let mut p = self.add(parent, [-3, 4, -3], "fat_tower_base", rot, true);
        p = self.add(&p, [0, 4, 0], "fat_tower_middle", rot, true);
        let mut i = 0;
        while i < 2 && self.random.int_n(3) != 0 {
            p = self.add(&p, [0, 8, 0], "fat_tower_middle", rot, true);
            for (turn, offset) in FAT_TOWER_BRIDGES {
                if !self.next_bool() {
                    continue;
                }
                let end = self.add(&p, offset, "bridge_end", (rot + turn) % 4, true);
                self.children(Generator::Bridge, depth + 1, &end, [0; 3]);
            }
            i += 1;
        }
        self.add(&p, [-2, 8, -2], "fat_tower_top", rot, true);
        true
    }

    /// One to four bridge parts, then the city's one ship or a house tower, and a bridge end
    /// facing back.
    fn bridge(&mut self, depth: i32, parent: &Piece) -> bool {
        let rot = parent.rotation;
        let n = self.random.int_n(4) + 1;
        let mut p = self.add(parent, [0, 0, -4], "bridge_piece", rot, true);
        let mut y = 0;
        for _ in 0..n {
            // Each test draws: a flat piece, else steep stairs, else gentle.
            if self.next_bool() {
                p = self.add(&p, [0, y, -4], "bridge_piece", rot, true);
                y = 0;
                continue;
            }
            p = if self.next_bool() {
                self.add(&p, [0, y, -4], "bridge_steep_stairs", rot, true)
            } else {
                self.add(&p, [0, y, -8], "bridge_gentle_stairs", rot, true)
            };
            y = 4;
        }
        if !self.ship_built && self.random.int_n(10 - depth) == 0 {
            let sx = self.random.int_n(8);
            let sz = self.random.int_n(10);
            self.add(&p, [sx - 8, y, sz - 70], "ship", rot, true);
            self.ship_built = true;
        } else if !self.children(Generator::HouseTower, depth + 1, &p, [-3, y + 1, -11]) {
            return false;
        }
        self.add(&p, [4, y, 0], "bridge_end", (rot + 2) % 4, true);
        true
    }

    /// A house of one to three floors, the taller ones with a tower on top.
    fn house_tower(&mut self, depth: i32, parent: &Piece, offset: [i32; 3]) -> bool {
        let rot = parent.rotation;
        let mut p = self.add(parent, offset, "base_floor", rot, true);
        match self.random.int_n(3) {
            0 => {
                self.add(&p, [-1, 4, -1], "base_roof", rot, true);
            }
            1 => {
                p = self.add(&p, [-1, 0, -1], "second_floor_2", rot, false);
                p = self.add(&p, [-1, 8, -1], "second_roof", rot, false);
                self.children(Generator::Tower, depth + 1, &p, [0; 3]);
            }
            _ => {
                p = self.add(&p, [-1, 0, -1], "second_floor_2", rot, false);
                p = self.add(&p, [-1, 4, -1], "third_floor_c", rot, false);
                p = self.add(&p, [-1, 8, -1], "third_roof", rot, true);
                self.children(Generator::Tower, depth + 1, &p, [0; 3]);
            }
        }
        true
    }
}

type Patterns = &'static [(i32, &'static str)];

/// The interned pattern lists of the templates' banners.
fn patterns(list: Vec<(i32, &'static str)>) -> Patterns {
    static KEPT: OnceLock<Mutex<Vec<Patterns>>> = OnceLock::new();
    let mut kept = KEPT.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    if let Some(&same) = kept.iter().find(|k| ***k == list[..]) {
        return same;
    }
    let leaked: Patterns = Box::leak(list.into_boxed_slice());
    kept.push(leaked);
    leaked
}

impl End {
    /// The start's turn (sub_4E402F0 and sub_4E40A30 both draw it).
    fn city_rotation(cx: i32, cz: i32) -> u8 {
        (Mt::new(cx.wrapping_add(10_387_313i32.wrapping_mul(cz)) as u32).next_u32() & 3) as u8
    }

    /// The lowest of the terrain heights at four columns of the chunk, picked by the turn: one
    /// above the top end stone, 0 for none.
    fn city_height(&self, cx: i32, cz: i32, rotation: u8) -> i32 {
        let chunk = self.terrain(cx, cz);
        let r = usize::from(rotation);
        let fz = [12, 12, 2, 2][r];
        let fx = [12, 2, 2, 12][r];
        [(7, 7), (7, fz), (fx, 7), (fx, fz)]
            .iter()
            .map(|&(x, z)| {
                (0..HEIGHT).rev().find(|&y| chunk.block(x, y, z) != self.air).map_or(0, |y| y + 1)
            })
            .min()
            .unwrap_or(HEIGHT)
    }

    /// The city starting in a chunk, laid out once: the chunk is its region's pick, more than
    /// 64 chunks from the origin, on ground at least 60 high.
    fn city_at(&self, cx: i32, cz: i32) -> Arc<Option<City>> {
        self.cities.get((cx, cz), START_CACHE, || {
            let (rx, rz) = GRID.region(cx, cz);
            if GRID.triangular(self.seed, rx, rz) != (cx, cz) {
                return None;
            }
            if i64::from(cx) * i64::from(cx) + i64::from(cz) * i64::from(cz) <= MIN_CHUNKS2 {
                return None;
            }
            let rotation = Self::city_rotation(cx, cz);
            let y = self.city_height(cx, cz, rotation);
            (y >= MIN_Y).then(|| self.lay_city(cx, cz, rotation, y))
        })
    }

    /// Lays out a city. The generators draw from the placement random after the four draws
    /// that picked the chunk.
    fn lay_city(&self, cx: i32, cz: i32, rotation: u8, y: i32) -> City {
        let (rx, rz) = GRID.region(cx, cz);
        let mut random = Mt::new(crate::structure::region_seed(self.seed, GRID.salt, rx, rz));
        for _ in 0..4 {
            random.int_n(GRID.spacing - GRID.separation);
        }
        let mut l = Layout { e: self, random, pieces: Vec::new(), ship_built: false };
        let mut p = l.piece("base_floor", [(cx * 16) | 8, y, (cz * 16) | 8], rotation, true);
        p = l.add(&p, [-1, 0, -1], "second_floor", rotation, false);
        p = l.add(&p, [-1, 4, -1], "third_floor", rotation, false);
        p = l.add(&p, [-1, 8, -1], "third_roof", rotation, true);
        l.children(Generator::Tower, 1, &p, [0; 3]);
        let bounds = l.pieces.iter().fold(l.pieces[0].bounds, |b, p| b.union(&p.bounds));
        City { pieces: l.pieces, bounds }
    }

    /// Where `/locate` points for the nearest city start, from a block column out to `radius`
    /// rings of the cities' placement regions: the start each region picks, if it holds a city
    /// by the same test generation lays one out with, at the middle of its chunk.
    pub(super) fn locate_city_start(&self, x: i32, z: i32, radius: i32) -> Option<[i32; 3]> {
        crate::overworld::structures::locate::first_start(GRID.spacing, x >> 4, z >> 4, radius, &|rx, rz| {
            let (cx, cz) = GRID.triangular(self.seed, rx, rz);
            self.city_at(cx, cz).is_some().then_some([cx * 16 + 8, 0, cz * 16 + 8])
        })
    }

    /// Writes the pieces of the cities that reach a chunk, each city's in order.
    pub(super) fn place_cities(&self, cx: i32, cz: i32, chunk: &mut EndChunk) {
        // Chest loot seeds draw from the chunk's random shared by every piece, as BDS's do.
        let bounds = BlockBox::new([cx * 16, 0, cz * 16], [cx * 16 + 15, HEIGHT - 1, cz * 16 + 15]);
        let mut random = None;
        let (rx0, rz0) = GRID.region(cx - REACH, cz - REACH);
        let (rx1, rz1) = GRID.region(cx + REACH, cz + REACH);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.triangular(self.seed, rx, rz);
                if (sx - cx).abs() > REACH || (sz - cz).abs() > REACH {
                    continue;
                }
                let city = self.city_at(sx, sz);
                let Some(city) = city.as_ref().as_ref().filter(|c| c.bounds.intersects(&bounds))
                else {
                    continue;
                };
                let random =
                    random.get_or_insert_with(|| Mt::new(population_seed(self.seed, cx, cz)));
                for p in city.pieces.iter().filter(|p| p.bounds.intersects(&bounds)) {
                    self.place_piece(chunk, bounds, p, random);
                }
            }
        }
    }

    /// The part of one piece inside the chunk, then its markers: a chest below a Chest marker
    /// gets the End city loot, an Elytra marker becomes an item frame holding an elytra, and a
    /// Sentry marker holds a shulker.
    fn place_piece(&self, chunk: &mut EndChunk, bounds: BlockBox, p: &Piece, random: &mut Mt) {
        let Some(prepared) = self.templates.get(&format!("endcity/{}", p.name)) else { return };
        let states = self.templates.states(&prepared, p.rotation, Mirror::None);
        let t = &prepared.template;
        let mut markers = Vec::new();
        for block in &t.blocks {
            let state = &t.palette[block.state];
            let r = rotate_pos(block.pos, p.rotation);
            let pos = [p.pos[0] + r[0], p.pos[1] + r[1], p.pos[2] + r[2]];
            match state.name.as_str() {
                "minecraft:structure_block" => {
                    if let Some(m) = block.text("metadata").filter(|m| !m.is_empty()) {
                        markers.push((pos, m.to_string()));
                    }
                    continue;
                }
                "minecraft:jigsaw" | "minecraft:structure_void" => continue,
                "minecraft:skull" => {
                    // The 1.12 templates' skull is a head of its block entity's type.
                    if bounds.contains(pos) {
                        self.skull(
                            chunk,
                            pos,
                            state.props.get("facing").map_or("", String::as_str),
                            block,
                            p.rotation,
                        );
                    }
                    continue;
                }
                _ => {}
            }
            let Some(converted) = states[block.state] else { continue };
            if (!p.overwrite && converted.id == self.air) || !bounds.contains(pos) {
                continue;
            }
            let kind =
                entity_for(&self.registry, converted.id, &state.name).map(|kind| match kind {
                    // Like every legacy template placement, a chest without a loot seed draws one.
                    EntityKind::Plain { id: "Chest" } => EntityKind::Chest {
                        loot_table: "",
                        loot_seed: (random.next_u32() >> 1) as i32,
                    },
                    EntityKind::Banner { .. } => banner(block.nbt.as_ref()),
                    EntityKind::Plain { id: "BrewingStand" } => brewing_stand(block.nbt.as_ref()),
                    kind => kind,
                });
            set_block(chunk, pos, converted.id, kind);
        }
        // BDS handles a piece's markers last first: a BDS 1.26.60 ship's two chests take their
        // loot seeds in that order (tools/bds-compare, seed 12345, chunk -112 -58).
        for (pos, marker) in markers.into_iter().rev() {
            match marker.as_str() {
                "Chest" => {
                    let below = [pos[0], pos[1] - 1, pos[2]];
                    if !bounds.contains(below) {
                        continue;
                    }
                    for e in chunk.entities.iter_mut().filter(|e| e.position == below) {
                        if let EntityKind::Chest { .. } = e.kind {
                            let loot_seed = (random.next_u32() >> 1) as i32;
                            e.kind = EntityKind::Chest { loot_table: LOOT, loot_seed };
                        }
                    }
                }
                // BDS spawns the shulker in the middle of the marker's block, unturned (seed
                // 12345's city at chunk -112 -58 on BDS 1.26.60).
                "Sentry" if bounds.contains(pos) => {
                    let [x, y, z] = pos;
                    let mut shulker = MobSpawn::at(pos, "minecraft:shulker", "", "structure");
                    shulker.pos = [f64::from(x) + 0.5, f64::from(y), f64::from(z) + 0.5];
                    chunk.mobs.push(shulker);
                }
                "Elytra" if bounds.contains(pos) => {
                    let frame = self.blocks.frames[ELYTRA_FACING[usize::from(p.rotation & 3)]];
                    set_block(
                        chunk,
                        pos,
                        frame,
                        Some(EntityKind::ItemFrame { item: "minecraft:elytra" }),
                    );
                }
                _ => {}
            }
        }
    }

    /// A 1.12 template skull: the head its SkullType names, on the side its facing names,
    /// turned with the piece.
    fn skull(
        &self,
        chunk: &mut EndChunk,
        pos: [i32; 3],
        facing: &str,
        block: &crate::structure::template::TemplateBlock,
        rotation: u8,
    ) {
        let skull_type = block
            .nbt
            .as_ref()
            .and_then(|n| n.get("SkullType"))
            .and_then(|t| t.as_int())
            .unwrap_or(0);
        let Some(name) = SKULLS.get(skull_type as usize) else { return };
        let facing = rotate_facing(facing, rotation);
        let direction = ["down", "up", "north", "south", "west", "east"]
            .iter()
            .position(|f| *f == facing)
            .unwrap_or(0);
        let props = [("facing_direction", Value::from(direction as i32))];
        let Ok(id) = look(&self.registry, &format!("minecraft:{name}"), &props) else { return };
        set_block(chunk, pos, id, Some(EntityKind::Skull { skull_type: skull_type as u8 }));
    }
}

/// A banner with the template's base colour and patterns.
fn banner(nbt: Option<&basalt_protocol::Tag>) -> EntityKind {
    let base = nbt.and_then(|n| n.get("Base")).and_then(|b| b.as_int()).unwrap_or(0) as i32;
    let mut list = Vec::new();
    if let Some(basalt_protocol::Tag::List(_, items)) = nbt.and_then(|n| n.get("Patterns")) {
        for item in items {
            let colour = item.get("Color").and_then(|c| c.as_int()).unwrap_or(0) as i32;
            let pattern = item
                .get("Pattern")
                .and_then(|p| p.as_bytes())
                .map_or("", |p| std::str::from_utf8(p).unwrap_or(""));
            list.push((colour, intern(pattern)));
        }
    }
    EntityKind::PatternBanner { base, patterns: patterns(list) }
}

/// A 1.12 template brewing stand's potions: Java's bottle slots 0 to 2 are Bedrock's 1 to 3,
/// and a potion's kind is its damage value.
fn brewing_stand(nbt: Option<&basalt_protocol::Tag>) -> EntityKind {
    let mut potions = [None; 3];
    if let Some(basalt_protocol::Tag::List(_, items)) = nbt.and_then(|n| n.get("Items")) {
        for item in items {
            let slot = item.get("Slot").and_then(|s| s.as_int()).unwrap_or(0) as usize;
            let potion = item.get("tag").and_then(|t| t.get("Potion")).and_then(|p| p.as_bytes());
            let potion = potion.map_or("", |p| std::str::from_utf8(p).unwrap_or(""));
            let damage = if potion == "minecraft:strong_healing" { 22 } else { 0 };
            if let Some(entry) = potions.get_mut(slot) {
                *entry = Some((damage, intern(potion)));
            }
        }
    }
    EntityKind::BrewingStand { potions }
}

/// Places a structure's block, replacing the block entity there.
fn set_block(chunk: &mut EndChunk, pos: [i32; 3], id: u16, kind: Option<EntityKind>) {
    chunk.set((pos[0] & 15) as usize, pos[1], (pos[2] & 15) as usize, id);
    chunk.entities.retain(|e| e.position != pos);
    if let Some(kind) = kind {
        chunk.entities.push(BlockEntity { position: pos, kind });
    }
}
