//! Shipwrecks, written from Helix's overworld/shipwreck.go (BDS 1.26.52 ShipwreckFeature:
//! sub_4E9C480, chunk test sub_4E9D1F0, start sub_4E9D4A0; ShipwreckPiece: postProcess
//! sub_4E9D850). The start chunk builds the whole ship into its neighbours as well; here every
//! chunk the ship reaches lays out the same ship from the start chunk's random and writes its
//! own part.
//!
//! Bedrock differs from Java here, and the differences are kept: the biome all around the start
//! (10 blocks on beaches, 20 elsewhere) must be the start's own, and no ship starts within 5
//! chunks of an ocean monument; each ship draws a pair of woods its oak and dark oak parts turn
//! into (qword_1523D20); the ship sits at the average floor over the middle half of its
//! footprint, 2 lower (4 upside down), and a beached ship never below sea level; and a supply
//! or treasure chest stays only half the time.

use std::sync::Arc;

use super::{Build, Structures, Target, Terrain, biomes_only, legacy_block};
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::rand::Mt;
use crate::structure::convert::Converted;
use crate::structure::{BlockBox, Grid, Mirror, intern, population_seed, rotate_pos};

/// The linear spread (sub_4E9D1F0). Worlds with the legacy flag use 10 and 5.
pub(super) const GRID: Grid = Grid { spacing: 24, separation: 4, salt: 165_745_295 };

/// The biomes a shipwreck starts in (sub_4E9C480).
pub(super) const BIOMES: [&str; 12] = [
    "beach",
    "cold_beach",
    "mushroom_island_shore",
    "ocean",
    "deep_ocean",
    "cold_ocean",
    "deep_cold_ocean",
    "lukewarm_ocean",
    "deep_lukewarm_ocean",
    "frozen_ocean",
    "deep_frozen_ocean",
    "warm_ocean",
];
/// The biomes that make a beached ship (mask 0x4018000).
pub(super) const BEACHES: [&str; 3] = ["beach", "cold_beach", "mushroom_island_shore"];

/// The templates in BDS's order (sub_4E9B6C0). Beached ships draw from the first 14, which
/// leaves out the upside-down ones.
const TEMPLATES: [&str; 20] = [
    "swwithmast",
    "swwithmastdegraded",
    "swsidewaysfull",
    "swsidewaysfronthalf",
    "swsidewaysbackhalf",
    "swsidewaysfulldegraded",
    "swsidewaysfronthalfdegraded",
    "swsidewaysbackhalfdegraded",
    "swrightsideupfull",
    "swrightsideupfronthalf",
    "swrightsideupbackhalf",
    "swrightsideupfulldegraded",
    "swrightsideupfronthalfdegraded",
    "swrightsideupbackhalfdegraded",
    "swupsidedownfull",
    "swupsidedownfronthalf",
    "swupsidedownbackhalf",
    "swupsidedownfulldegraded",
    "swupsidedownfronthalfdegraded",
    "swupsidedownbackhalfdegraded",
];
const UPRIGHT: i32 = 14;

/// Bedrock's legacy wood types by index.
const WOODS: [&str; 6] = ["oak", "spruce", "birch", "jungle", "acacia", "dark_oak"];
/// What a ship's oak and dark oak become, by index into `WOODS` (qword_1523D20).
const WOOD_PAIRS: [[usize; 2]; 9] =
    [[0, 1], [3, 1], [5, 3], [5, 1], [1, 0], [1, 3], [1, 5], [0, 2], [1, 4]];

/// A laid-out ship. The height isn't part of it (`ship_y`).
#[derive(Debug, Clone)]
pub(super) struct Ship {
    path: String,
    x: i32,
    z: i32,
    rotation: u8,
    beached: bool,
    woods: [usize; 2],
    /// Per chest marker in template order, whether its chest stays, and the kept chests' loot
    /// seeds.
    keep: Vec<bool>,
    seeds: Vec<i32>,
    /// The footprint at every height, the part of it whose floor sets the height, and the
    /// extra drop.
    area: BlockBox,
    middle: BlockBox,
    deep: i32,
}

impl Structures {
    /// Whether a shipwreck starts in a chunk.
    pub(super) fn is_ship_chunk(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> bool {
        let (rx, rz) = GRID.region(chunk_x, chunk_z);
        if GRID.linear(self.seed, rx, rz) != (chunk_x, chunk_z) {
            return false;
        }
        let y = t.structure_y(chunk_x, chunk_z, 1);
        let middle = [chunk_x * 16 + 8, y, chunk_z * 16 + 8];
        let biome = usize::from(t.biome_at(middle[0], y, middle[2]));
        if !self.ship_biomes.get(biome).copied().unwrap_or(false) {
            return false;
        }
        let reach = if self.ship_beaches[biome] { 10 } else { 20 };
        let mut same = vec![false; self.ship_biomes.len()];
        same[biome] = true;
        biomes_only(t, middle, reach, &same)
            && !self.monument_near(t, [chunk_x - 5, chunk_z - 5], [chunk_x + 4, chunk_z + 4])
    }

    /// The shipwreck starting in a chunk, laid out once per start from the start chunk's
    /// random (sub_4E9D850).
    fn ship_at(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Arc<Option<Ship>> {
        self.ships
            .get((chunk_x, chunk_z), super::START_CACHE, || self.lay_ship(t, chunk_x, chunk_z))
    }

    fn lay_ship(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Option<Ship> {
        if !self.is_ship_chunk(t, chunk_x, chunk_z) {
            return None;
        }
        let (x0, z0) = (chunk_x * 16, chunk_z * 16);
        let beach =
            |biome: u16| self.ship_beaches.get(usize::from(biome)).copied().unwrap_or(false);
        // The start puts the piece box at sea level - 33 (sea level - 1 when the middle is a
        // beach); the piece reads the biome at its corner one above that.
        let box_y = if beach(t.biome_at(x0 + 8, SEA_LEVEL, z0 + 8)) {
            SEA_LEVEL - 1
        } else {
            SEA_LEVEL - 33
        };
        let beached = beach(t.biome_at(x0, box_y + 1, z0));
        let mut random = Mt::new(population_seed(self.seed, chunk_x, chunk_z));
        let rotation = random.int_n(4) as u8;
        let mut index = random.int_n(TEMPLATES.len() as i32);
        if beached {
            index = random.int_n(UPRIGHT);
        }
        let path = format!("shipwreck/{}", TEMPLATES[index as usize]);
        let woods = WOOD_PAIRS[random.int_n(WOOD_PAIRS.len() as i32) as usize];
        let prepared = self.templates.get(&path)?;
        let [sx, _, sz] = prepared.template.size;
        // The middle half of the turned footprint, from the corner the template turns about,
        // with C division as BDS's.
        let (w, d) = if rotation & 1 == 1 { (sz, sx) } else { (sx, sz) };
        let (mut ox, mut oz) = (0, 0);
        let (mut xa, mut xb, mut za, mut zb) = (w / 4, 3 * w / 4, d / 4, 3 * d / 4);
        if rotation == 1 || rotation == 2 {
            (ox, xa, xb) = (15, -3 * w / 4, w / -4);
        }
        if rotation == 2 || rotation == 3 {
            (oz, za, zb) = (15, -3 * d / 4, d / -4);
        }
        let (x, z) = (x0 + ox, z0 + oz);
        let middle = BlockBox::new([x + xa, 0, z + za], [x + xb, 0, z + zb]);
        let deep = if index >= UPRIGHT { 4 } else { 2 };
        let far = rotate_pos([sx - 1, 0, sz - 1], rotation);
        let area = BlockBox::new([x, MIN_Y, z], [x + far[0], MAX_Y - 1, z + far[2]]);
        // The chest rolls and loot seeds follow the layout.
        let (mut keep, mut seeds) = (Vec::new(), Vec::new());
        for block in &prepared.template.blocks {
            match block.text("metadata") {
                Some("treasureChest" | "supplyChest") => {
                    let kept = random.int_n(10) >= 5;
                    keep.push(kept);
                    if kept {
                        seeds.push((random.next_u32() >> 1) as i32);
                    }
                }
                Some("mapChest") => {
                    keep.push(true);
                    seeds.push((random.next_u32() >> 1) as i32);
                }
                _ => {}
            }
        }
        Some(Ship { path, x, z, rotation, beached, woods, keep, seeds, area, middle, deep })
    }

    /// A ship's bottom: the average top solid block over the middle of its footprint, less 2
    /// (4 upside down); a beached ship stays at sea level or above.
    fn ship_y(&self, t: &Terrain<'_>, ship: &Ship) -> i32 {
        let (mut sum, mut n) = (0, 0);
        for x in ship.middle.min[0]..=ship.middle.max[0] {
            for z in ship.middle.min[2]..=ship.middle.max[2] {
                sum += self.top_solid(&(t.raw)(x >> 4, z >> 4), x, z, false);
                n += 1;
            }
        }
        let y = sum / n - ship.deep;
        if ship.beached && y < SEA_LEVEL { SEA_LEVEL } else { y }
    }

    /// Writes the shipwrecks with a block in a chunk. Ships reach at most 2 chunks from their
    /// start.
    pub(super) fn place_ships(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let (rx0, rz0) = GRID.region(chunk_x - 2, chunk_z - 2);
        let (rx1, rz1) = GRID.region(chunk_x + 2, chunk_z + 2);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.linear(self.seed, rx, rz);
                if (sx - chunk_x).abs() > 2 || (sz - chunk_z).abs() > 2 {
                    continue;
                }
                let ship = self.ship_at(t, sx, sz);
                let Some(ship) = ship.as_ref().as_ref().filter(|ship| ship.area.intersects(&chunk))
                else {
                    continue;
                };
                let y = self.ship_y(t, ship);
                self.build(target, chunk_x, chunk_z).ship(ship, y);
            }
        }
    }

    /// Turns an oak or dark oak stair, door, trapdoor, stripped log, plank or fence into the
    /// ship's woods, keeping its states. The planks and fences change too, as a BDS 1.26.60
    /// shipwreck's do (seed 12345, chunks -14 -7 and -14 -6: jungle and spruce for oak and
    /// dark oak).
    fn ship_wood(&self, id: u16, woods: [usize; 2]) -> u16 {
        let Some(state) = self.registry.state(id) else { return id };
        let name = state.name.strip_prefix("minecraft:").unwrap_or(&state.name);
        let family = match name {
            "oak_stairs" | "dark_oak_stairs" => "stairs",
            "wooden_door" | "dark_oak_door" => "door",
            "trapdoor" | "dark_oak_trapdoor" => "trapdoor",
            "stripped_oak_log" | "stripped_dark_oak_log" => "stripped",
            "oak_planks" | "dark_oak_planks" => "planks",
            "oak_fence" | "dark_oak_fence" => "fence",
            _ => return id,
        };
        let wood = if name.contains("dark_oak") { woods[1] } else { woods[0] };
        let w = WOODS[wood];
        let to = match family {
            "stairs" => format!("{w}_stairs"),
            "door" if wood == 0 => "wooden_door".to_string(),
            "door" => format!("{w}_door"),
            "trapdoor" if wood == 0 => "trapdoor".to_string(),
            "trapdoor" => format!("{w}_trapdoor"),
            "planks" => format!("{w}_planks"),
            "fence" => format!("{w}_fence"),
            _ => format!("stripped_{w}_log"),
        };
        let full = format!("minecraft:{to}");
        let hash = crate::blocks::block_hash(full.as_bytes(), &state.states);
        self.registry.by_hash(hash).unwrap_or(id)
    }
}

impl Build<'_> {
    /// A shipwreck's template (sub_D2B7A10: integrity 1; below sea level air turns to water and
    /// blocks that can hold it are waterlogged, unless the ship is beached), then its chest
    /// markers.
    fn ship(&mut self, ship: &Ship, y: i32) {
        let s = self.s;
        let Some(prepared) = s.templates.get(&ship.path) else { return };
        let states = s.templates.states(&prepared, ship.rotation, Mirror::None);
        let mut markers = Vec::new();
        for block in &prepared.template.blocks {
            let name = prepared.template.palette[block.state].name.as_str();
            let r = rotate_pos(block.pos, ship.rotation);
            let pos = [ship.x + r[0], y + r[1], ship.z + r[2]];
            match name {
                "minecraft:structure_block" => {
                    if let Some(marker @ ("treasureChest" | "supplyChest" | "mapChest")) =
                        block.text("metadata")
                    {
                        markers.push((pos, marker));
                    }
                    continue;
                }
                "minecraft:jigsaw" | "minecraft:structure_void" => continue,
                _ => {}
            }
            let Some(converted) = states[block.state] else { continue };
            if !self.bounds.contains(pos) {
                continue;
            }
            let converted =
                Converted { id: s.ship_wood(converted.id, ship.woods), water: converted.water };
            let below = !ship.beached && pos[1] < SEA_LEVEL;
            legacy_block(self, &prepared, converted, block.state, pos, below);
        }
        let mut seeds = ship.seeds.iter();
        for (i, (pos, marker)) in markers.into_iter().enumerate() {
            let keep = ship.keep.get(i).copied().unwrap_or(false);
            let seed = if keep { seeds.next().copied().unwrap_or(0) } else { 0 };
            self.ship_chest(pos, marker, keep, seed);
        }
    }

    /// A chest marker: the marker turns to water below sea level and air above; the chest under
    /// it gets its loot, or goes when its roll failed.
    fn ship_chest(&mut self, pos: [i32; 3], marker: &str, keep: bool, loot_seed: i32) {
        let w = self.s.world;
        let fill = if pos[1] < SEA_LEVEL { w.water } else { w.air };
        if self.bounds.contains(pos) && self.set_world(pos, fill) {
            self.drop_entity(pos);
        }
        let chest = [pos[0], pos[1] - 1, pos[2]];
        if !self.bounds.contains(chest) {
            return;
        }
        if !keep {
            let fill = if pos[1] <= SEA_LEVEL { w.water } else { w.air };
            if self.set_world(chest, fill) {
                self.drop_entity(chest);
            }
            return;
        }
        let table = match marker {
            "treasureChest" => "shipwrecktreasure",
            "supplyChest" => "shipwrecksupply",
            _ => "shipwreck",
        };
        let loot_table = intern(&format!("loot_tables/chests/{table}.json"));
        if self.s.name(self.at(chest)) != "minecraft:chest" {
            return;
        }
        for entity in self.base.entities.iter_mut().filter(|e| e.position == chest) {
            entity.kind = entity.kind.with_loot(loot_table, loot_seed);
        }
    }
}

impl Structures {
    /// The boxes of the shipwrecks reaching a chunk: the ship as BDS's legacy templates box it
    /// (a block wider and deeper than the template), at its height.
    pub(super) fn ship_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let (rx0, rz0) = GRID.region(chunk_x - 2, chunk_z - 2);
        let (rx1, rz1) = GRID.region(chunk_x + 2, chunk_z + 2);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.linear(self.seed, rx, rz);
                // As `place_ships`: a start further can't reach the chunk.
                if (sx - chunk_x).abs() > 2 || (sz - chunk_z).abs() > 2 {
                    continue;
                }
                let ship = self.ship_at(t, sx, sz);
                let Some(ship) = ship.as_ref() else { continue };
                let Some(prepared) = self.templates.get(&ship.path) else { continue };
                let size = prepared.template.size;
                let y = self.ship_y(t, ship);
                let far = rotate_pos([size[0], size[1] - 1, size[2]], ship.rotation);
                f(&BlockBox::new(
                    [ship.x, y, ship.z],
                    [ship.x + far[0], y + far[1], ship.z + far[2]],
                ));
            }
        }
    }
}
