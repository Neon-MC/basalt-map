//! Ocean ruins, written from Helix's overworld/oceanruin.go (BDS 1.26.52 OceanRuinFeature:
//! sub_4E7CB90, chunk test sub_4E7D710, start sub_4E7D890, piece choice sub_4E7ECF0;
//! OceanRuinPiece: postProcess sub_4E80060, chest marker sub_4E80ED0). The pieces are legacy
//! template placements (sub_D27F3A0 to sub_D2B7A10).
//!
//! Bedrock differs from Java here, and the differences are kept: no ruin starts within 5 chunks
//! of an ocean monument start; the chance of a large ruin and of a cluster comes from the start
//! biome (sub_4951300); cold groups have a plain "ruin4" first; a piece's height is the height
//! map at its corner, lowered to the lowest floor under it when most columns are more than 3
//! deeper; air turns to water below sea level, where blocks that can hold water are
//! waterlogged; and a chest marker puts the chest one block under it and fills the marker.

use super::{Build, Structures, Target, Terrain, biomes_only, legacy_block};
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::rand::{Mt, Xoroshiro, block_seed, seed_128};
use crate::structure::convert::Prop;
use crate::structure::{BlockBox, Grid, Mirror, population_seed, rotate_pos};

/// The linear spread (sub_4E7D710). Worlds with the legacy flag use 12 and 7.
pub(super) const GRID: Grid = Grid { spacing: 20, separation: 8, salt: 14_357_621 };
/// The ocean monument's triangular spread (sub_4E5E7B0).
pub(super) const MONUMENT_GRID: Grid = Grid { spacing: 32, separation: 5, salt: 10_387_313 };

/// The biomes a monument's middle must be in (sub_4E5D570).
pub(super) const MONUMENT_DEEP: [&str; 5] = [
    "deep_ocean",
    "deep_cold_ocean",
    "deep_lukewarm_ocean",
    "deep_warm_ocean",
    "deep_frozen_ocean",
];
/// The biomes all around a monument.
pub(super) const MONUMENT_WATER: [&str; 12] = [
    "ocean",
    "deep_ocean",
    "cold_ocean",
    "deep_cold_ocean",
    "frozen_ocean",
    "deep_frozen_ocean",
    "lukewarm_ocean",
    "deep_lukewarm_ocean",
    "warm_ocean",
    "deep_warm_ocean",
    "frozen_river",
    "river",
];

/// A biome's ocean ruin settings (Biome +0x44 to +0x4C).
#[derive(Debug, Clone, Copy)]
pub(super) struct RuinBiome {
    warm: bool,
    large: f32,
    cluster: f32,
}

/// The biomes ocean ruins start in (sub_4E7CB90) with their settings (sub_4951300): 0.3/0.25
/// for ocean, cold and frozen oceans, 0.5/0.4 for their deep forms, 0.3/0.5 for warm and
/// lukewarm ones.
pub(super) fn ruin_biomes() -> [(&'static str, RuinBiome); 10] {
    let shallow = RuinBiome { warm: false, large: 0.3, cluster: 0.25 };
    let deep = RuinBiome { warm: false, large: 0.5, cluster: 0.4 };
    let warm = RuinBiome { warm: true, large: 0.3, cluster: 0.5 };
    [
        ("ocean", shallow),
        ("deep_ocean", deep),
        ("cold_ocean", shallow),
        ("deep_cold_ocean", deep),
        ("frozen_ocean", shallow),
        ("deep_frozen_ocean", deep),
        ("warm_ocean", warm),
        ("deep_warm_ocean", warm),
        ("lukewarm_ocean", warm),
        ("deep_lukewarm_ocean", warm),
    ]
}

/// Which states end an ocean ruin start's height test (sub_5368F40): those whose material blocks
/// motion and isn't leaves (MaterialType 7), from the material each block type is made with.
pub(super) fn ruin_floor(data: &std::path::Path, registry: &crate::blocks::Registry) -> Result<Vec<bool>, String> {
    let text = crate::vfs::read_to_string(data.join("block_materials.json")).map_err(|e| e.to_string())?;
    let file: serde_json::Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let materials = file["materials"].as_array().ok_or("no materials in block_materials.json")?;
    let blocks_motion: Vec<(u64, bool)> = materials
        .iter()
        .filter_map(|m| Some((m["type"].as_u64()?, m["blocks_motion"].as_bool()?)))
        .collect();
    let floor = |name: &str| {
        let kind = file["blocks"][name].as_u64()?;
        let (_, motion) = blocks_motion.iter().find(|(t, _)| *t == kind)?;
        Some(*motion && kind != 7)
    };
    Ok((0..registry.len() as u16)
        .map(|i| registry.state(i).and_then(|state| floor(&state.name)).unwrap_or(false))
        .collect())
}

/// The ruin templates in BDS's table order (0xEE8E160).
const WARM_SMALL: [&str; 8] = [
    "ruin_warm1",
    "ruin_warm2",
    "ruin_warm3",
    "ruin_warm4",
    "ruin_warm5",
    "ruin_warm6",
    "ruin_warm7",
    "ruin_warm8",
];
const WARM_BIG: [&str; 4] =
    ["big_ruin_warm4", "big_ruin_warm5", "big_ruin_warm6", "big_ruin_warm7"];
const COLD_SMALL: [&str; 9] =
    ["ruin4", "ruin1", "ruin2", "ruin3", "ruin4", "ruin5", "ruin6", "ruin7", "ruin8"];
const COLD_BIG: [&str; 4] = ["big_ruin1", "big_ruin2", "big_ruin3", "big_ruin8"];

/// The main piece's corner inside the start chunk by turn (dword_13ED8BC, dword_15411CC), its
/// box (dword_15411FC, qword_15411F0) and a cluster piece's box (dword_15411E4, qword_15411D8).
const CORNER: [[i32; 2]; 4] = [[0, 0], [15, 0], [15, 15], [0, 15]];
pub(super) const MAIN_REACH: [[i32; 2]; 4] = [[15, 15], [-15, 15], [-15, -15], [15, -15]];
const CLUSTER_REACH: [[i32; 2]; 4] = [[5, 6], [-6, 5], [-5, -6], [6, -5]];
/// The cluster spots (Java's addClusterRuins): x range, x offset, z range and z offset from the
/// main piece's low corner.
const CLUSTER_SPOTS: [[i32; 4]; 8] = [
    [7, -15, 6, 17],
    [7, -15, 6, 1],
    [7, -15, 4, -12],
    [6, 1, 6, 17],
    [6, 1, 2, -12],
    [6, 17, 5, 19],
    [6, 17, 6, 1],
    [6, 17, 4, -12],
];

/// One template of a ruin.
#[derive(Debug, Clone)]
pub(super) struct RuinPiece {
    path: String,
    x: i32,
    z: i32,
    rotation: u8,
    integrity: f32,
    big: bool,
    warm: bool,
}

/// A ruin's pieces (sub_4E7ECF0): a warm template, or a cold one in three layers (brick,
/// cracked at 0.7, mossy at 0.5).
fn add_ruin(
    pieces: &mut Vec<RuinPiece>,
    random: &mut Mt,
    x: i32,
    z: i32,
    rotation: u8,
    integrity: f32,
    big: bool,
    warm: bool,
) {
    let piece = |path: String, integrity| RuinPiece {
        path: format!("ruin/{path}"),
        x,
        z,
        rotation,
        integrity,
        big,
        warm,
    };
    if warm {
        // One draw picks from the big or the small group: BDS's big warm ruin at chunk -313 -317
        // of seed 12345 is big_ruin_warm4 with no cluster, which a second draw would have given.
        let group: &[&str] = if big { &WARM_BIG } else { &WARM_SMALL };
        let path = group[random.int_n(group.len() as i32) as usize];
        pieces.push(piece(path.to_string(), integrity));
        return;
    }
    let group: &[&str] = if big { &COLD_BIG } else { &COLD_SMALL };
    let index = random.int_n(group.len() as i32) as usize;
    let name = group[index];
    for (kind, integrity) in [("brick", integrity), ("cracked", 0.7), ("mossy", 0.5)] {
        // The plain ruin4 that leads the small cold group has no layer of its own.
        let path = if !big && index == 0 { name.to_string() } else { format!("{name}_{kind}") };
        pieces.push(piece(path, integrity));
    }
}

impl Structures {
    pub(super) fn monument_pick(&self, rx: i32, rz: i32) -> (i32, i32) {
        MONUMENT_GRID.triangular(self.seed, rx, rz)
    }

    /// Whether an ocean monument starts in a chunk.
    pub(super) fn is_monument_chunk(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> bool {
        let (rx, rz) = MONUMENT_GRID.region(chunk_x, chunk_z);
        if self.monument_pick(rx, rz) != (chunk_x, chunk_z) {
            return false;
        }
        let y = t.structure_y(chunk_x, chunk_z, 1);
        let middle = [chunk_x * 16 + 8, y, chunk_z * 16 + 8];
        biomes_only(t, middle, 16, &self.monument_deep)
            && biomes_only(t, middle, 29, &self.monument_water)
    }

    /// Whether a monument starts in chunks x0..=x1, z0..=z1.
    pub(super) fn monument_near(
        &self,
        t: &Terrain<'_>,
        [x0, z0]: [i32; 2],
        [x1, z1]: [i32; 2],
    ) -> bool {
        let (rx0, rz0) = MONUMENT_GRID.region(x0, z0);
        let (rx1, rz1) = MONUMENT_GRID.region(x1, z1);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (x, z) = self.monument_pick(rx, rz);
                if (x0..=x1).contains(&x)
                    && (z0..=z1).contains(&z)
                    && self.is_monument_chunk(t, x, z)
                {
                    return true;
                }
            }
        }
        false
    }

    /// The settings of the ocean ruin starting in a chunk, if one does.
    pub(super) fn ruin_at(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Option<RuinBiome> {
        let (rx, rz) = GRID.region(chunk_x, chunk_z);
        if GRID.linear(self.seed, rx, rz) != (chunk_x, chunk_z) {
            return None;
        }
        let (x, z) = (chunk_x * 16 + 8, chunk_z * 16 + 8);
        let settings = |none| {
            let biome = t.biome_at(x, t.structure_y(chunk_x, chunk_z, none), z);
            self.ruin_biomes.get(usize::from(biome)).copied().flatten()
        };
        settings(1)?;
        if self.monument_near(t, [chunk_x - 5, chunk_z - 5], [chunk_x + 4, chunk_z + 4]) {
            return None;
        }
        // The start reads its settings at the same spot, at 0 when the column has no surface.
        settings(0)
    }

    /// Lays out the ruin starting in a chunk (sub_4E7D890): the main ruin and, for a large one,
    /// a cluster of small ones around it.
    fn ruin_pieces(&self, chunk_x: i32, chunk_z: i32, settings: RuinBiome) -> Vec<RuinPiece> {
        // BDS's placement test leaves its random on the monument spread of the last region it
        // checks, that of the chunk 4 east and south, and the start goes on with it: the random
        // OceanRuinFeature's start (sub_5368F40) gets is seeded with that region's seed and has
        // drawn four.
        let (rx, rz) = MONUMENT_GRID.region(chunk_x + 4, chunk_z + 4);
        let mut random = MONUMENT_GRID.triangular_random(self.seed, rx, rz);
        let rotation = random.int_n(4) as u8;
        let r = usize::from(rotation);
        let (x0, z0) = (chunk_x * 16 + CORNER[r][0], chunk_z * 16 + CORNER[r][1]);
        let big = settings.large >= random.float();
        let integrity = if big { 0.9 } else { 0.8 };
        let mut pieces = Vec::new();
        add_ruin(&mut pieces, &mut random, x0, z0, rotation, integrity, big, settings.warm);
        if !big || settings.cluster < random.float() {
            return pieces;
        }
        let (ex, ez) = (x0 + MAIN_REACH[r][0], z0 + MAIN_REACH[r][1]);
        let (min_x, max_x, min_z, max_z) = (x0.min(ex), x0.max(ex), z0.min(ez), z0.max(ez));
        let mut spots: Vec<[i32; 2]> = CLUSTER_SPOTS
            .iter()
            .map(|&[x_range, x_offset, z_range, z_offset]| {
                let dx = random.int_n(x_range);
                let dz = random.int_n(z_range);
                [min_x + x_offset + dx, min_z + z_offset + dz]
            })
            .collect();
        for _ in 0..random.int_n(4) + 4 {
            let i = random.int_n(spots.len() as i32) as usize;
            let [px, pz] = spots.remove(i);
            let turn = random.int_n(4) as u8;
            let (cx, cz) = (
                px + CLUSTER_REACH[usize::from(turn)][0],
                pz + CLUSTER_REACH[usize::from(turn)][1],
            );
            if pz.min(cz) > max_z || px.max(cx) < min_x || px.min(cx) > max_x || pz.max(cz) < min_z
            {
                add_ruin(&mut pieces, &mut random, px, pz, turn, 0.8, false, settings.warm);
            }
        }
        pieces
    }

    /// The pieces of the ruin starting in a chunk, worked out once per start.
    fn ruin_start(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
    ) -> std::sync::Arc<Vec<RuinPiece>> {
        self.ruins.get((chunk_x, chunk_z), super::START_CACHE, || {
            match self.ruin_at(t, chunk_x, chunk_z) {
                Some(settings) => self.ruin_pieces(chunk_x, chunk_z, settings),
                None => Vec::new(),
            }
        })
    }

    /// The columns a piece covers.
    fn ruin_area(&self, piece: &RuinPiece) -> Option<BlockBox> {
        let prepared = self.templates.get(&piece.path)?;
        let [sx, _, sz] = prepared.template.size;
        let far = rotate_pos([sx - 1, 0, sz - 1], piece.rotation);
        Some(BlockBox::new(
            [piece.x, MIN_Y, piece.z],
            [piece.x + far[0], MAX_Y - 1, piece.z + far[2]],
        ))
    }

    /// Writes the ocean ruins that reach a chunk. Pieces reach at most 3 chunks from the start.
    pub(super) fn place_ruins(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let mut random = None;
        let (rx0, rz0) = GRID.region(chunk_x - 3, chunk_z - 3);
        let (rx1, rz1) = GRID.region(chunk_x + 3, chunk_z + 3);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.linear(self.seed, rx, rz);
                if (sx - chunk_x).abs() > 3 || (sz - chunk_z).abs() > 3 {
                    continue;
                }
                let pieces = self.ruin_start(t, sx, sz);
                let reaches =
                    pieces.iter().any(|p| self.ruin_area(p).is_some_and(|a| a.intersects(&chunk)));
                if !reaches {
                    continue;
                }
                // The chunk's random gives the chests their loot seeds, across every ruin in it.
                let state = random
                    .get_or_insert_with(|| Mt::new(population_seed(self.seed, chunk_x, chunk_z)));
                let mut b = self.build(target, chunk_x, chunk_z);
                b.random = state.clone();
                for piece in pieces.iter() {
                    b.ruin_piece(t, piece);
                }
                *state = b.random.clone();
            }
        }
    }
}

impl Build<'_> {
    /// A piece's bottom (OceanRuinPiece::postProcess, sub_536B540): the height map at its
    /// corner, which counts water, moved down to the lowest floor under the piece when that
    /// floor is more than 3 below and most columns are that deep, then one lower. BDS looks for
    /// the floor again in every chunk the piece reaches, in that chunk's world, so a later layer
    /// or ruin sees the parts placed before it there (seed 12345's ruin2 at (36, 437): brick at 34,
    /// cracked and mossy at 35).
    fn ruin_y(&self, t: &Terrain<'_>, piece: &RuinPiece, area: BlockBox) -> i32 {
        let s = self.s;
        let air = s.world.air;
        let block = |x: i32, y: i32, z: i32| {
            if self.bounds.contains([x, y, z]) { self.at([x, y, z]) } else { t.raw_block(x, y, z) }
        };
        // The corner chunk's height map, as its terrain left it (see FeatureWorld::heightmap).
        let top = (MIN_Y..MAX_Y).rev().find(|&y| {
            let block = t.raw_block(piece.x, y, piece.z);
            block != air && s.registry.light_dampening(block) > 0
        });
        let mut h = top.map_or(MIN_Y, |y| y + 1);
        let (mut lowest, mut deep) = (512, 0);
        for x in area.min[0]..=area.max[0] {
            for z in area.min[2]..=area.max[2] {
                let mut y = h - 1;
                while y > MIN_Y + 1 {
                    let block = block(x, y, z);
                    if block != air && !s.is_water(block) {
                        break;
                    }
                    y -= 1;
                }
                lowest = lowest.min(y);
                if y < h - 3 {
                    deep += 1;
                }
            }
        }
        if lowest - h < -3 && deep > area.max[0] - area.min[0] - 2 {
            h = lowest + 1;
        }
        h - 1
    }

    /// One ruin template into the chunk (sub_D2B7A10 with the piece's settings), then its chest
    /// markers.
    fn ruin_piece(&mut self, t: &Terrain<'_>, piece: &RuinPiece) {
        let s = self.s;
        let Some(area) = s.ruin_area(piece) else { return };
        if !area.intersects(&self.bounds) {
            return;
        }
        let Some(prepared) = s.templates.get(&piece.path) else { return };
        let y0 = self.ruin_y(t, piece, area);
        let states = s.templates.states(&prepared, piece.rotation, Mirror::None);
        // Integrity draws one float per template block, inside the chunk or not, from a random
        // seeded with the chunk's population seed.
        let mut integrity =
            Mt::new(population_seed(s.seed, self.bounds.min[0] >> 4, self.bounds.min[2] >> 4));
        let (plain, suspicious) = if piece.warm {
            (s.id("sand"), s.id("suspicious_sand"))
        } else {
            (s.id("gravel"), s.id("suspicious_gravel"))
        };
        let mut markers = Vec::new();
        let mut found = Vec::new();
        for block in &prepared.template.blocks {
            let name = prepared.template.palette[block.state].name.as_str();
            let r = rotate_pos(block.pos, piece.rotation);
            let pos = [piece.x + r[0], y0 + r[1], piece.z + r[2]];
            match name {
                // Structure blocks, jigsaws and air are ignored before the draw; with air
                // ignored, BDS's big warm ruin at chunk -313 -317 of seed 12345 keeps its stone
                // and sand inside.
                "minecraft:structure_block" => {
                    if block.text("metadata") == Some("chest") {
                        markers.push(pos);
                    }
                    continue;
                }
                "minecraft:jigsaw" | "minecraft:structure_void" | "minecraft:air" => continue,
                _ => {}
            }
            if piece.integrity < 1.0
                && f64::from(piece.integrity)
                    < f64::from(integrity.next_u32()) * (1.0 / 4_294_967_296.0)
            {
                continue;
            }
            let Some(converted) = states[block.state] else { continue };
            if !self.bounds.contains(pos) {
                continue;
            }
            legacy_block(self, &prepared, converted, block.state, pos, pos[1] < SEA_LEVEL);
            if converted.id == plain {
                found.push(pos);
            }
        }
        for pos in markers {
            self.ruin_chest(piece, pos);
        }
        // Then the archaeology processor (capped_random_block_placement, sub_D850E50) finishes
        // on a Xoroshiro seeded from the piece's corner (sub_D841C00): the sand or gravel the
        // piece placed in this chunk, in template order, shuffled, and the first 5 still there
        // turn suspicious, each with a loot seed drawn from the same random.
        let seed = block_seed(piece.x, y0, piece.z) as i32;
        let (lo, hi) = seed_128(i64::from(seed));
        let mut random = Xoroshiro::new(lo, hi);
        for i in 1..found.len() {
            let j = random.int_n(i as i32 + 1) as usize;
            found.swap(i, j);
        }
        let table = if piece.warm {
            "loot_tables/entities/warm_ocean_ruins_brushable_block.json"
        } else {
            "loot_tables/entities/cold_ocean_ruins_brushable_block.json"
        };
        let mut turned = 0;
        for pos in found {
            if self.at(pos) != plain || !self.set_world(pos, suspicious) {
                continue;
            }
            self.drop_entity(pos);
            if let Some(kind) = self.entity_here(pos) {
                self.push_entity(pos, kind.with_loot(table, random.next_u64() as i32));
            }
            turned += 1;
            if turned == 5 {
                break;
            }
        }
    }

    /// A chest marker (sub_4E80ED0): the marker spot is filled, the chest goes one block under
    /// it, waterlogged at or below sea level, with the big or small ruin loot.
    fn ruin_chest(&mut self, piece: &RuinPiece, pos: [i32; 3]) {
        if !self.bounds.contains(pos) {
            return;
        }
        let fill = match piece.path.as_str() {
            "ruin/big_ruin1_brick" | "ruin/big_ruin8_brick" | "ruin/ruin2_brick" => "gravel",
            "ruin/ruin3_brick" => "stone_bricks",
            _ if piece.warm => "sandstone",
            _ => "water",
        };
        if self.set_world(pos, self.s.id(fill)) {
            self.drop_entity(pos);
        }
        let chest_pos = [pos[0], pos[1] - 1, pos[2]];
        let chest = self.s.state("chest", &[("minecraft:cardinal_direction", Prop::Text("east"))]);
        if !self.set_world(chest_pos, chest) {
            return;
        }
        self.drop_entity(chest_pos);
        if pos[1] <= SEA_LEVEL {
            self.set_water(chest_pos);
        }
        let table = if piece.big {
            "loot_tables/chests/underwater_ruin_big.json"
        } else {
            "loot_tables/chests/underwater_ruin_small.json"
        };
        if let Some(kind) = self.entity_here(chest_pos) {
            let loot_seed = (self.random.next_u32() >> 1) as i32;
            self.push_entity(chest_pos, kind.with_loot(table, loot_seed));
        }
    }
}

impl Structures {
    /// The height an ocean ruin start's test gives a column: a block over its highest block
    /// that blocks motion and isn't leaves, in the chunk's terrain.
    fn ruin_floor_height(&self, t: &Terrain<'_>, x: i32, z: i32) -> i32 {
        let floor = |y: i32| self.ruin_floor.get(usize::from(t.raw_block(x, y, z))).copied().unwrap_or(false);
        (MIN_Y..MAX_Y).rev().find(|&y| floor(y)).map_or(MIN_Y, |y| y + 1)
    }

    /// The box of the ocean ruin starting in a chunk, as BDS's start (sub_5368F40) makes it: its
    /// pieces stand at the lowest of five columns of the chunk, the corners and (8, 8), each
    /// boxed as a legacy template boxes it (a block wider and deeper than the template), and the
    /// start's box round them reaches up by how much higher the highest column is. Under gdb on
    /// seed 12345 (scratchpad sa/or2) the ruin at chunk -15 2 had its pieces at 32..38 and its
    /// start at 32..55, and the one at chunk -138 146 37..43 and 37..46.
    fn ruin_start_box(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32, pieces: &[RuinPiece]) -> Option<BlockBox> {
        let heights = [(0, 0), (8, 8), (0, 15), (15, 0), (15, 15)]
            .map(|(dx, dz)| self.ruin_floor_height(t, chunk_x * 16 + dx, chunk_z * 16 + dz));
        let (low, high) = (*heights.iter().min()?, *heights.iter().max()?);
        let mut all: Option<BlockBox> = None;
        for p in pieces {
            let Some(prepared) = self.templates.get(&p.path) else { continue };
            let size = prepared.template.size;
            let far = rotate_pos([size[0], size[1] - 1, size[2]], p.rotation);
            let b = BlockBox::new([p.x, low, p.z], [p.x + far[0], low + far[1], p.z + far[2]]);
            all = Some(all.map_or(b, |a| a.union(&b)));
        }
        let mut all = all?;
        all.max[1] += high - low;
        Some(all)
    }

    /// The boxes of the ocean ruins reaching a chunk: each start's box.
    pub(super) fn ruin_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let (rx0, rz0) = GRID.region(chunk_x - 3, chunk_z - 3);
        let (rx1, rz1) = GRID.region(chunk_x + 3, chunk_z + 3);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = GRID.linear(self.seed, rx, rz);
                // As `place_ruins`: a start further can't reach the chunk.
                if (sx - chunk_x).abs() > 3 || (sz - chunk_z).abs() > 3 {
                    continue;
                }
                let pieces = self.ruin_start(t, sx, sz);
                if let Some(b) = self.ruin_start_box(t, sx, sz, &pieces) {
                    f(&b);
                }
            }
        }
    }
}
