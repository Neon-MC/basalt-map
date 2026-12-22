//! Overworld structures, placed into each chunk's terrain after caves and canyons and before
//! features, as BDS places them: features see the terrain with its structures. Written from
//! Helix's overworld structure files; BDS walks the structure registry for the order
//! (sub_C970F80), which Helix's placeStructures follows: the data-driven jigsaws (trail ruins,
//! trial chambers, abandoned camps), villages, mineshafts, strongholds, ancient cities, scattered
//! features, pillager outposts, woodland mansions, ocean monuments, ocean ruins, shipwrecks,
//! buried treasure, then ruined portals.
//!
//! Jigsaw structures also adjust the terrain fill around their pieces, and their feature pieces
//! are placed with the features.
//!
//! Every chunk builds its own part of each structure that reaches it, from the undecorated
//! terrain, so a structure crossing a chunk border is the same whichever chunk is built first.

pub mod adjust;
mod city;
pub mod connect;
mod data;
pub(crate) mod locate;
mod mansion;
mod mineshaft;
mod monument;
mod ocean;
mod outpost;
mod portal;
mod scattered;
mod shipwreck;
mod stronghold;
mod treasure;
mod village;

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use super::aquifer::{NO_SURFACE, preliminary_surface};
use super::climate::{Climate, Column, biome_in};
use super::feature::{Base, Building, ChunkBlocks, BlockEntity, EntityKind, FeatureWorld, WorldBlocks};
use super::features::is_soil_plant;
use super::terrain::Shape;
use super::{HEIGHT, MAX_Y, MIN_Y};
use crate::biome::Tree;
use crate::blocks::Registry;
use crate::cache::ChunkCache;
use crate::rand::{Mt, Xoroshiro};
use crate::structure::convert::{Converted, Prop, block_with, entity_for};
use crate::structure::jigsaw::{JigsawData, Piece, PieceWorld};
use crate::structure::portal::RuinedPortal;
use crate::structure::{
    BlockBox, Mirror, MobSpawn, Prepared, SpawnArea, Templates, population_seed, push_area, rotate_pos,
};
use adjust::Adjustments;
pub use data::{JigsawStart, PlaceFailure};

/// Structure starts and layouts kept, each worked out once.
const START_CACHE: usize = 4096;

/// The terrain structures are built on, as the generator gives it.
pub struct Terrain<'a> {
    pub climate: &'a Climate,
    pub shape: &'a Shape,
    pub tree: &'a Tree,
    pub ids: &'a HashMap<&'static str, u16>,
    /// A chunk after caves and canyons, without structures.
    pub raw: &'a dyn Fn(i32, i32) -> Arc<Base>,
    /// The lowest column height of a chunk's terrain fill, before surfaces and carvers: BDS
    /// fills a chunk again for the height map the fill records (sub_C972C70), water included.
    pub filled_min_height: &'a dyn Fn(i32, i32) -> i32,
    /// The y above a column's highest block in the terrain fill with no structure adjustments,
    /// which jigsaw structures are assembled on.
    pub plain_height: &'a dyn Fn(i32, i32) -> i32,
}

impl Terrain<'_> {
    fn column(&self, qx: i32, qz: i32) -> Column {
        self.climate.column(self.shape, qx, qz)
    }

    /// The biome at a block as the climate picks it, before the zoom that gives each block its
    /// own: BDS's lookup for one position (locate, structure tests), with the climate of the
    /// block's 4 by 4 column and the depth of its own y.
    pub fn biome_name_at(&self, x: i32, y: i32, z: i32) -> &'static str {
        biome_in(self.tree, &self.column(x >> 2, z >> 2), y as f32)
    }

    fn biome_at(&self, x: i32, y: i32, z: i32) -> u16 {
        let name = biome_in(self.tree, &self.column(x >> 2, z >> 2), y as f32);
        self.ids.get(name).copied().unwrap_or(u16::MAX)
    }

    /// The height a structure test reads the biome at: the preliminary surface of the chunk's
    /// corner column, or `none` when it has none.
    fn structure_y(&self, chunk_x: i32, chunk_z: i32, none: i32) -> i32 {
        match preliminary_surface(&self.column(chunk_x * 4, chunk_z * 4)) {
            NO_SURFACE => none,
            y => y,
        }
    }

    fn raw_block(&self, x: i32, y: i32, z: i32) -> u16 {
        (self.raw)(x >> 4, z >> 4).chunk.block((x & 15) as usize, y, (z & 15) as usize)
    }
}

/// Whether every biome within `reach` blocks of a point, sampled every 4 blocks, is in `set`.
fn biomes_only(t: &Terrain<'_>, [x, y, z]: [i32; 3], reach: i32, set: &[bool]) -> bool {
    let (y0, y1) = ((y - reach).max(MIN_Y), (y + reach).min(MAX_Y - 1));
    for bx in (x - reach..=x + reach).step_by(4) {
        for bz in (z - reach..=z + reach).step_by(4) {
            for by in (y0..=y1).step_by(4) {
                if !set.get(usize::from(t.biome_at(bx, by, bz))).copied().unwrap_or(false) {
                    return false;
                }
            }
        }
    }
    true
}

/// The structures' names, as `Dimension.getGeneratedStructures` gives them.
const DATA_NAMES: [&str; 3] = ["minecraft:trail_ruins", "minecraft:trial_chambers", "minecraft:abandoned_camp"];
const VILLAGE: &str = "minecraft:village";
const STRONGHOLD: &str = "minecraft:stronghold";
const MINESHAFT: &str = "minecraft:mineshaft";
const MANSION: &str = "minecraft:mansion";
const TREASURE: &str = "minecraft:buried_treasure";
const OUTPOST: &str = "minecraft:pillager_outpost";
const MONUMENT: &str = "minecraft:monument";
const RUINS: &str = "minecraft:ruins";
const SHIPWRECK: &str = "minecraft:shipwreck";
const PORTAL: &str = "minecraft:ruined_portal";
const CITY: &str = "minecraft:ancient_city";

/// A data marker of a placed template: a structure block and its metadata.
struct Marker {
    pos: [i32; 3],
    name: String,
}

pub struct Structures {
    seed: i64,
    registry: Arc<Registry>,
    templates: Arc<Templates>,
    world: WorldBlocks,
    biome_tags: Vec<Vec<String>>,
    scatter_kinds: Vec<Option<scattered::Kind>>,
    ruin_biomes: Vec<Option<ocean::RuinBiome>>,
    /// By state: an ocean ruin start's height test stops on it.
    ruin_floor: Vec<bool>,
    monument_deep: Vec<bool>,
    monument_water: Vec<bool>,
    ship_biomes: Vec<bool>,
    ship_beaches: Vec<bool>,
    treasure_biomes: Vec<bool>,
    join: Vec<connect::Join>,
    /// By state: any stairs.
    stairs: Vec<bool>,
    scattered: ChunkCache<Option<scattered::Kind>>,
    ruins: ChunkCache<Vec<ocean::RuinPiece>>,
    ships: ChunkCache<Option<shipwreck::Ship>>,
    portals: ChunkCache<Option<RuinedPortal>>,
    villages_data: JigsawData,
    city_data: JigsawData,
    data_jigsaws: Vec<data::DataJigsaw>,
    village_biomes: Vec<bool>,
    village_types: Vec<String>,
    outpost_biomes: Vec<bool>,
    villages: ChunkCache<Option<village::Village>>,
    cities: ChunkCache<Option<city::City>>,
    outposts: ChunkCache<Vec<outpost::OutpostPiece>>,
    /// Each chunk's structure spawn areas, which the spawner asks for every tick.
    spawn_areas: ChunkCache<Vec<(SpawnArea, BlockBox)>>,
    /// The two multipliers of the mineshaft test, drawn from the world seed.
    mineshaft_mix: [u32; 2],
    mineshaft_areas: ChunkCache<[u64; 4]>,
    mineshafts: ChunkCache<Option<mineshaft::Mineshaft>>,
    /// The spider corridors whose spawner each chunk places.
    spider_spawners: ChunkCache<Vec<mineshaft::Corridor>>,
    first_strongholds: stronghold::FirstStrongholds,
    strongholds: ChunkCache<stronghold::Stronghold>,
    mansion_biomes: Vec<bool>,
    mansions: ChunkCache<Option<mansion::Mansion>>,
    monuments: ChunkCache<Option<monument::Monument>>,
}

fn biome_mask(ids: &HashMap<&'static str, u16>, size: usize, names: &[&str]) -> Vec<bool> {
    let mut mask = vec![false; size];
    for name in names {
        if let Some(&id) = ids.get(name) {
            mask[usize::from(id)] = true;
        }
    }
    mask
}

impl Structures {
    /// Lets go of the starts and layouts no chunk near asks for, which are worked out again the
    /// same way if one does: a long walk kept a structure start for every chunk or so it passed.
    /// Cities and mineshaft areas go by their middle chunk. Strongholds are kept: there are 128
    /// in a world, and the first are costly to find again.
    pub fn forget_far(&self, reaching: &dyn Fn((i32, i32)) -> bool) {
        let spacing = city::GRID.spacing;
        self.cities.retain(|(rx, rz)| reaching((rx * spacing + spacing / 2, rz * spacing + spacing / 2)));
        self.mineshaft_areas.retain(|(ax, az)| reaching((ax * 16 + 8, az * 16 + 8)));
        self.scattered.retain(reaching);
        self.ruins.retain(reaching);
        self.ships.retain(reaching);
        self.portals.retain(reaching);
        self.villages.retain(reaching);
        self.outposts.retain(reaching);
        self.spawn_areas.retain(reaching);
        self.mineshafts.retain(reaching);
        self.spider_spawners.retain(reaching);
        self.mansions.retain(reaching);
        self.monuments.retain(reaching);
        self.data_jigsaws.iter().for_each(|jigsaw| jigsaw.forget_far(reaching));
    }

    /// The structures of a world. `data` holds the jigsaw tables; `village_types` is each
    /// biome's village type, empty where none generate.
    pub fn new(
        seed: i64,
        data: &Path,
        templates: Arc<Templates>,
        registry: Arc<Registry>,
        world: WorldBlocks,
        ids: &HashMap<&'static str, u16>,
        biome_tags: Vec<Vec<String>>,
        village_types: Vec<String>,
    ) -> Result<Self, String> {
        let size = biome_tags.len();
        let mut scatter_kinds = vec![None; size];
        for (name, kind) in scattered::BIOMES {
            if let Some(&id) = ids.get(name) {
                scatter_kinds[usize::from(id)] = Some(kind);
            }
        }
        let mut ruin_biomes = vec![None; size];
        for (name, biome) in ocean::ruin_biomes() {
            if let Some(&id) = ids.get(name) {
                ruin_biomes[usize::from(id)] = Some(biome);
            }
        }
        let ruin_floor = ocean::ruin_floor(data, &registry)?;
        let join = connect::join_kinds(&registry);
        let jigsaw = data.join("jigsaw");
        let worldgen = data.join("vanilla/worldgen");
        let data_jigsaws = vec![
            data::DataJigsaw::trail_ruins(&worldgen, &registry)?,
            data::DataJigsaw::trial_chambers(&jigsaw.join("trial_chambers.json"), &registry)?,
            data::DataJigsaw::abandoned_camps(&worldgen, &registry)?,
        ];
        let mut village_biomes = vec![false; size];
        for (id, kind) in village_types.iter().enumerate().take(size) {
            village_biomes[id] = !kind.is_empty();
        }
        Ok(Self {
            seed,
            world,
            scatter_kinds,
            ruin_biomes,
            ruin_floor,
            monument_deep: biome_mask(ids, size, &ocean::MONUMENT_DEEP),
            monument_water: biome_mask(ids, size, &ocean::MONUMENT_WATER),
            ship_biomes: biome_mask(ids, size, &shipwreck::BIOMES),
            ship_beaches: biome_mask(ids, size, &shipwreck::BEACHES),
            treasure_biomes: biome_mask(ids, size, &treasure::BIOMES),
            biome_tags,
            join,
            stairs: (0..registry.len() as u16)
                .map(|i| registry.state(i).is_some_and(|s| s.name.ends_with("_stairs")))
                .collect(),
            templates,
            scattered: ChunkCache::default(),
            ruins: ChunkCache::default(),
            ships: ChunkCache::default(),
            portals: ChunkCache::default(),
            villages_data: JigsawData::load(&jigsaw.join("villages.json"), &registry)?,
            city_data: JigsawData::load(&jigsaw.join("ancient_city.json"), &registry)?,
            data_jigsaws,
            village_biomes,
            village_types,
            outpost_biomes: biome_mask(ids, size, &outpost::BIOMES),
            villages: ChunkCache::default(),
            cities: ChunkCache::default(),
            outposts: ChunkCache::default(),
            spawn_areas: ChunkCache::default(),
            mineshaft_mix: mineshaft::mix(seed),
            mineshaft_areas: ChunkCache::default(),
            mineshafts: ChunkCache::default(),
            spider_spawners: ChunkCache::default(),
            first_strongholds: stronghold::FirstStrongholds::new(),
            strongholds: ChunkCache::default(),
            mansion_biomes: biome_mask(ids, size, &mansion::BIOMES),
            mansions: ChunkCache::default(),
            monuments: ChunkCache::default(),
            registry,
        })
    }

    fn id(&self, name: &str) -> u16 {
        self.registry.default_state(&format!("minecraft:{name}")).unwrap_or(self.world.air)
    }

    /// A block with states set over its default; states it doesn't have are left out.
    fn state(&self, name: &str, props: &[(&str, Prop)]) -> u16 {
        block_with(&self.registry, &format!("minecraft:{name}"), props).unwrap_or(self.world.air)
    }

    fn name(&self, block: u16) -> &str {
        self.registry.state(block).map_or("", |state| state.name.as_str())
    }

    fn solid(&self, block: u16) -> bool {
        self.world.solid(&self.registry, block)
    }

    fn liquid(&self, block: u16) -> bool {
        let w = &self.world;
        [w.water, w.flowing_water, w.lava, w.flowing_lava].contains(&block)
    }

    fn is_water(&self, block: u16) -> bool {
        block == self.world.water || block == self.world.flowing_water
    }

    /// The y above a column's highest non-air block in the undecorated terrain (Java's
    /// WORLD_SURFACE_WG).
    fn surface_height(&self, t: &Terrain<'_>, x: i32, z: i32) -> i32 {
        let raw = (t.raw)(x >> 4, z >> 4);
        let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
        let top = (0..HEIGHT as i32).rev().find(|&y| raw.chunk.local(lx, y, lz) != self.world.air);
        top.map_or(MIN_Y, |y| y + MIN_Y + 1)
    }

    fn biome_has(&self, biome: u16, tag: &str) -> bool {
        self.biome_tags.get(usize::from(biome)).is_some_and(|tags| tags.iter().any(|t| t == tag))
    }

    /// The y above a column's top solid block, looking through leaves and plants; with
    /// `water`, water counts as the top (sub_C9F7970 as the structure pieces call it).
    fn top_solid(&self, base: &impl ChunkBlocks, x: i32, z: i32, water: bool) -> i32 {
        let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
        for y in (0..HEIGHT as i32).rev() {
            let block = base.local(lx, y, lz);
            if water && self.is_water(block) || self.solid(block) {
                return y + MIN_Y + 1;
            }
        }
        MIN_Y
    }

    /// Writes the structures that reach a chunk into its terrain, in BDS's order: the legacy
    /// features as sub_4B93770 lists them (each placed by sub_CF28060 with the chunk's random
    /// reseeded), then the data-driven ones (sub_CF29890). `None` when none reaches it.
    pub fn place(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Option<Base> {
        let mut target = Target { raw: (t.raw)(chunk_x, chunk_z), out: None };
        self.place_villages(t, chunk_x, chunk_z, &mut target);
        self.place_strongholds(t, chunk_x, chunk_z, &mut target);
        self.place_scattered(t, chunk_x, chunk_z, &mut target);
        self.place_mineshafts(t, chunk_x, chunk_z, &mut target);
        self.chest_cart_spots(t, chunk_x, chunk_z, &mut target);
        self.place_mansions(t, chunk_x, chunk_z, &mut target);
        self.place_treasure(t, chunk_x, chunk_z, &mut target);
        self.place_outposts(t, chunk_x, chunk_z, &mut target);
        self.place_monuments(t, chunk_x, chunk_z, &mut target);
        self.place_ruins(t, chunk_x, chunk_z, &mut target);
        self.place_ships(t, chunk_x, chunk_z, &mut target);
        self.place_portals(t, chunk_x, chunk_z, &mut target);
        self.place_cities(t, chunk_x, chunk_z, &mut target);
        self.place_data_jigsaws(t, chunk_x, chunk_z, &mut target);
        target.out.map(Building::finish)
    }

    /// The terrain adjustments the jigsaw structures register in a chunk, in BDS's order: the
    /// cities' beards and shavers, the village beards, then the beard_thin ones, the bury boxes
    /// and the encapsulated pieces with their junctions. `None` when there are none.
    pub fn adjustments(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Option<Adjustments> {
        let mut adjust = Adjustments::default();
        self.city_shavers(t, chunk_x, chunk_z, &mut adjust.shavers);
        self.village_beards(t, chunk_x, chunk_z, &mut adjust.beards);
        self.data_jigsaw_beards(t, chunk_x, chunk_z, &mut adjust.beards);
        self.bury_boxes(t, chunk_x, chunk_z, &mut adjust.bury);
        self.capsules(t, chunk_x, chunk_z, &mut adjust.capsules, &mut adjust.junctions);
        (!adjust.is_empty()).then_some(adjust)
    }

    /// The structures' feature pieces of an origin chunk, placed before its lakes, dungeons and
    /// feature rules: the cities' sculk, the villages' piles and trees, the data-driven
    /// structures' features.
    pub fn place_features(&self, t: &Terrain<'_>, w: &mut FeatureWorld<'_>, ox: i32, oz: i32) {
        self.city_features(t, w, ox, oz);
        self.village_features(t, w, ox, oz);
        self.data_jigsaw_features(t, w, ox, oz);
    }

    /// Whether a block is inside the box of a structure start, as BDS's generator answers when
    /// a fossil asks for the structure at its spot (sub_D87CA10): the data-driven structures'
    /// starts (sub_D7DBC80), then the others' (sub_D87B170).
    pub fn structure_at(&self, t: &Terrain<'_>, p: [i32; 3]) -> bool {
        let (cx, cz) = (p[0] >> 4, p[2] >> 4);
        let mut found = false;
        let mut test = |b: &BlockBox| found |= b.contains(p);
        self.data_jigsaw_boxes(t, cx, cz, &mut test);
        self.village_boxes(t, cx, cz, &mut test);
        self.stronghold_boxes(t, cx, cz, &mut test);
        self.scattered_boxes(t, cx, cz, &mut test);
        self.mineshaft_boxes(t, cx, cz, &mut test);
        self.mansion_boxes(t, cx, cz, &mut test);
        self.treasure_boxes(t, cx, cz, &mut test);
        self.outpost_boxes(t, cx, cz, &mut test);
        self.monument_boxes(t, cx, cz, &mut test);
        self.ruin_boxes(t, cx, cz, &mut test);
        self.ship_boxes(t, cx, cz, &mut test);
        self.portal_boxes(t, cx, cz, &mut test);
        self.city_boxes(t, cx, cz, &mut test);
        found
    }

    /// The structures whose start's box holds a block, by name, in the order `structure_at`
    /// asks them.
    pub fn structures_at(&self, t: &Terrain<'_>, p: [i32; 3]) -> Vec<&'static str> {
        let (cx, cz) = (p[0] >> 4, p[2] >> 4);
        let mut found: Vec<&'static str> = Vec::new();
        self.named_boxes(t, cx, cz, &mut |name, b| {
            if b.contains(p) && !found.contains(&name) {
                found.push(name);
            }
        });
        found
    }

    /// Whether the start box of one structure, by name, holds a block; only that structure's
    /// starts are worked out.
    pub fn holds(&self, t: &Terrain<'_>, p: [i32; 3], name: &str) -> bool {
        let (cx, cz) = (p[0] >> 4, p[2] >> 4);
        let mut found = false;
        self.boxes_of(t, cx, cz, Some(name), &mut |named, b| found |= named == name && b.contains(p));
        found
    }

    /// A chunk's structure spawn areas, clipped to it, as BDS 1.21.3 registers them: the
    /// outpost's watchtower, the swamp hut and every ocean monument piece. They follow from the
    /// seed alone, so they are worked out again rather than saved, as BDS 1.26.70 no longer
    /// saves them (helix-bedrock/worldgen e0b79a9, 12cdab3).
    pub fn spawn_areas(&self, t: &Terrain<'_>, cx: i32, cz: i32) -> Arc<Vec<(SpawnArea, BlockBox)>> {
        self.spawn_areas.get((cx, cz), START_CACHE, || self.find_spawn_areas(t, cx, cz))
    }

    fn find_spawn_areas(&self, t: &Terrain<'_>, cx: i32, cz: i32) -> Vec<(SpawnArea, BlockBox)> {
        let chunk = BlockBox::chunk(cx, cz, MIN_Y, MAX_Y - 1);
        let mut out = Vec::new();
        self.outpost_towers(t, cx, cz, &mut |b| push_area(&mut out, &chunk, b, SpawnArea::Outpost));
        self.monument_pieces(t, cx, cz, &mut |b| push_area(&mut out, &chunk, b, SpawnArea::Monument));
        if self.scattered_at(t, cx, cz) == Some(scattered::Kind::WitchHut) {
            let (kind, (x, z)) = (scattered::Kind::WitchHut, (cx * 16, cz * 16));
            let (y, s) = (self.scattered_y(t, kind, cx, cz), kind.size());
            let hut = BlockBox::new([x, y, z], [x + s[0] - 1, y + s[1] - 1, z + s[2] - 1]);
            push_area(&mut out, &chunk, &hut, SpawnArea::SwampHut);
        }
        out
    }

    /// Every structure start's box that reaches near a chunk, with its structure's name.
    fn named_boxes(&self, t: &Terrain<'_>, cx: i32, cz: i32, note: &mut dyn FnMut(&'static str, &BlockBox)) {
        self.boxes_of(t, cx, cz, None, note);
    }

    /// The start boxes near a chunk of every structure, or of the one named.
    fn boxes_of(
        &self,
        t: &Terrain<'_>,
        cx: i32,
        cz: i32,
        only: Option<&str>,
        note: &mut dyn FnMut(&'static str, &BlockBox),
    ) {
        let wanted = |name: &str| only.is_none_or(|only| only == name);
        if DATA_NAMES.iter().any(|name| wanted(name)) {
            self.data_jigsaw_named(t, cx, cz, &mut |index, b| note(DATA_NAMES[index], b));
        }
        if wanted(VILLAGE) {
            self.village_boxes(t, cx, cz, &mut |b| note(VILLAGE, b));
        }
        if wanted(STRONGHOLD) {
            self.stronghold_boxes(t, cx, cz, &mut |b| note(STRONGHOLD, b));
        }
        if scattered::NAMES.iter().any(|name| wanted(name)) {
            self.scattered_named(t, cx, cz, &mut |name, b| note(name, b));
        }
        if wanted(MINESHAFT) {
            self.mineshaft_boxes(t, cx, cz, &mut |b| note(MINESHAFT, b));
        }
        if wanted(MANSION) {
            self.mansion_boxes(t, cx, cz, &mut |b| note(MANSION, b));
        }
        if wanted(TREASURE) {
            self.treasure_boxes(t, cx, cz, &mut |b| note(TREASURE, b));
        }
        if wanted(OUTPOST) {
            self.outpost_piece_boxes(t, cx, cz, &mut |b| note(OUTPOST, b));
        }
        if wanted(MONUMENT) {
            self.monument_boxes(t, cx, cz, &mut |b| note(MONUMENT, b));
        }
        if wanted(RUINS) {
            self.ruin_boxes(t, cx, cz, &mut |b| note(RUINS, b));
        }
        if wanted(SHIPWRECK) {
            self.ship_boxes(t, cx, cz, &mut |b| note(SHIPWRECK, b));
        }
        if wanted(PORTAL) {
            self.portal_boxes(t, cx, cz, &mut |b| note(PORTAL, b));
        }
        if wanted(CITY) {
            self.city_boxes(t, cx, cz, &mut |b| note(CITY, b));
        }
    }

    /// Writes the blocks of a jigsaw piece that fall in a chunk, the chunk's generator giving
    /// its containers their loot seeds when there is one.
    fn place_piece(
        &self,
        target: &mut Target,
        piece: &Piece,
        chunk: BlockBox,
        height: Option<&dyn Fn(i32, i32) -> i32>,
        loot: Option<&mut Xoroshiro>,
    ) {
        let population = population_seed(self.seed, chunk.min[0] >> 4, chunk.min[2] >> 4);
        let mut world = ChunkWorld { s: self, base: target.get() };
        self.templates.place_piece(piece, &mut world, chunk, height, self.seed, population, loot);
    }

    fn build<'a>(&'a self, target: &'a mut Target, chunk_x: i32, chunk_z: i32) -> Build<'a> {
        Build {
            s: self,
            base: target.get(),
            bounds: BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1),
            random: Mt::new(0),
            origin: [0; 3],
        }
    }
}

/// `/place`'s keepJigsaws and includeEntities.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlaceOptions {
    pub keep_jigsaws: bool,
    pub include_entities: bool,
}

/// The running world as `/place` builds pieces into it.
struct LivePieces<'w, 'a> {
    world: std::cell::RefCell<&'w mut FeatureWorld<'a>>,
    air: u16,
    options: PlaceOptions,
    mobs: Vec<MobSpawn>,
}

impl PieceWorld for LivePieces<'_, '_> {
    fn bounds(&self) -> (i32, i32) {
        (MIN_Y, MAX_Y)
    }

    fn block(&self, x: i32, y: i32, z: i32) -> u16 {
        self.world.borrow_mut().block(x, y, z).unwrap_or(self.air)
    }

    fn set(&mut self, x: i32, y: i32, z: i32, id: u16, _water: bool) -> bool {
        self.world.get_mut().set(x, y, z, id);
        true
    }

    fn entity(&mut self, entity: BlockEntity) {
        self.world.get_mut().set_entity(entity);
    }

    fn mob(&mut self, mob: MobSpawn) {
        if self.options.include_entities || mob.source != "template" {
            self.mobs.push(mob);
        }
    }

    fn keeps_jigsaws(&self) -> bool {
        self.options.keep_jigsaws
    }
}

impl Structures {
    /// `/place structure` and `/place jigsaw` over the running world: the assembly at `pos`,
    /// then each piece placed chunk by chunk over its box as PlaceCommand does (0xA08F630),
    /// a feature piece growing its feature. The mobs the pieces bring.
    pub fn place_jigsaw(
        &self,
        start: JigsawStart<'_>,
        pos: [i32; 3],
        options: PlaceOptions,
        w: &mut FeatureWorld<'_>,
    ) -> Result<Vec<MobSpawn>, PlaceFailure> {
        let pieces = self.assemble_at(start, pos, &mut |x, z| w.heightmap(x, z))?;
        let world = std::cell::RefCell::new(w);
        let mut live = LivePieces { world, air: self.world.air, options, mobs: Vec::new() };
        for piece in &pieces {
            let b = piece.bounds;
            let population = population_seed(self.seed, b.min[0] >> 4, b.min[2] >> 4);
            if !piece.element.feature.is_empty() {
                let w = live.world.get_mut();
                if let Some(feature) = w.feature(&piece.element.feature) {
                    let [x, y, z] = piece.pos;
                    feature.place(w, x, y, z, &mut Mt::new(population));
                }
                continue;
            }
            for cx in b.min[0] >> 4..=(b.max[0] + 1) >> 4 {
                for cz in b.min[2] >> 4..=(b.max[2] + 1) >> 4 {
                    let chunk = BlockBox::chunk(cx, cz, MIN_Y, MAX_Y - 1);
                    let population = population_seed(self.seed, cx, cz);
                    self.templates.place_piece(piece, &mut live, chunk, None, self.seed, population, None);
                }
            }
        }
        Ok(live.mobs)
    }
}

/// The chunk being built, copied from the raw terrain once a structure writes to it.
struct Target {
    raw: Arc<Base>,
    out: Option<Building>,
}

impl Target {
    fn get(&mut self) -> &mut Building {
        self.out.get_or_insert_with(|| {
            let mut base = self.raw.building();
            if base.water.is_empty() {
                base.water = vec![false; base.chunk.blocks.len()];
            }
            base
        })
    }
}

/// A chunk as jigsaw pieces are placed into it.
struct ChunkWorld<'a> {
    s: &'a Structures,
    base: &'a mut Building,
}

impl PieceWorld for ChunkWorld<'_> {
    fn bounds(&self) -> (i32, i32) {
        (MIN_Y, MAX_Y)
    }

    fn block(&self, x: i32, y: i32, z: i32) -> u16 {
        self.base.chunk.blocks[index([x, y, z])]
    }

    fn set(&mut self, x: i32, y: i32, z: i32, id: u16, water: bool) -> bool {
        let i = index([x, y, z]);
        if y < MIN_Y + 5 && self.base.chunk.blocks[i] == self.s.world.bedrock {
            return false;
        }
        self.base.chunk.blocks[i] = id;
        self.base.water[i] = water;
        true
    }

    fn entity(&mut self, entity: BlockEntity) {
        self.base.entities.push(entity);
    }

    fn mob(&mut self, mob: MobSpawn) {
        self.base.mobs.push(mob);
    }
}

/// One structure piece built into one chunk. Positions are relative to the piece's corner,
/// `origin`; a piece that isn't turned leaves them as they are.
struct Build<'a> {
    s: &'a Structures,
    base: &'a mut Building,
    bounds: BlockBox,
    random: Mt,
    origin: [i32; 3],
}

fn index([x, y, z]: [i32; 3]) -> usize {
    ((y - MIN_Y) as usize) << 8 | ((z & 15) as usize) << 4 | (x & 15) as usize
}

impl Build<'_> {
    fn world(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        [self.origin[0] + x, self.origin[1] + y, self.origin[2] + z]
    }

    fn at(&self, p: [i32; 3]) -> u16 {
        self.base.chunk.blocks[index(p)]
    }

    /// The piece's getBlock: air outside the chunk.
    fn get(&self, x: i32, y: i32, z: i32) -> u16 {
        let p = self.world(x, y, z);
        if self.bounds.contains(p) { self.at(p) } else { self.s.world.air }
    }

    /// Writes a block inside the chunk. A block that can hold water keeps the water it replaces,
    /// as in BDS's template placement (sub_D2B7A10); the bedrock floor is never replaced.
    fn set_world(&mut self, p: [i32; 3], block: u16) -> bool {
        if !self.bounds.contains(p) {
            return false;
        }
        let i = index(p);
        let current = self.base.chunk.blocks[i];
        if p[1] < MIN_Y + 5 && current == self.s.world.bedrock {
            return false;
        }
        let wet = self.s.is_water(current)
            && block != self.s.world.air
            && self.s.registry.holds_liquid(block);
        self.base.chunk.blocks[i] = block;
        self.base.water[i] = wet;
        true
    }

    /// placeBlock.
    fn put(&mut self, block: u16, x: i32, y: i32, z: i32) -> bool {
        self.set_world(self.world(x, y, z), block)
    }

    fn set_water(&mut self, p: [i32; 3]) {
        self.base.water[index(p)] = true;
    }

    fn push_entity(&mut self, p: [i32; 3], kind: EntityKind) {
        self.base.entities.push(BlockEntity { position: p, kind });
    }

    /// Removes the block entity at a position, as replacing its block does in BDS. A liquid
    /// tick pending there goes with it.
    fn drop_entity(&mut self, p: [i32; 3]) {
        self.base.entities.retain(|entity| entity.position != p);
        if self.base.springs.contains(&p) {
            Arc::make_mut(&mut self.base.springs).retain(|spring| *spring != p);
        }
    }

    /// The block entity of the block now at a world position, if it has one.
    fn entity_here(&self, p: [i32; 3]) -> Option<EntityKind> {
        entity_for(&self.s.registry, self.at(p), "")
    }

    /// Adds the block entity of the block just placed at a piece position, with a loot table
    /// whose seed `seed` draws, and reports whether the block has one.
    fn loot(
        &mut self,
        x: i32,
        y: i32,
        z: i32,
        table: &'static str,
        seed: impl FnOnce(&mut Self) -> i32,
    ) -> bool {
        let p = self.world(x, y, z);
        let Some(kind) = self.entity_here(p) else { return false };
        let loot_seed = seed(self);
        self.push_entity(p, kind.with_loot(table, loot_seed));
        true
    }

    /// generateBox (sub_D260890): `edge` on the box's faces, `inner` inside, in y, x, z order;
    /// with `skip_air` only over blocks that aren't air.
    fn fill(&mut self, from: [i32; 3], to: [i32; 3], edge: u16, inner: u16, skip_air: bool) {
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    if skip_air && self.get(x, y, z) == self.s.world.air {
                        continue;
                    }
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

    /// A box of one block.
    fn fill_with(&mut self, from: [i32; 3], to: [i32; 3], block: u16) {
        self.fill(from, to, block, block, false);
    }

    /// generateBox with the moss stone selector (sub_D260DB0 with off_EE8D0E8): a float for
    /// every block of the box, inside the chunk or not; under 0.4 cobblestone, else mossy.
    fn fill_moss(&mut self, from: [i32; 3], to: [i32; 3]) {
        let (cobblestone, mossy) = (self.s.world.cobblestone, self.s.world.mossy_cobblestone);
        for y in from[1]..=to[1] {
            for x in from[0]..=to[0] {
                for z in from[2]..=to[2] {
                    let block = if self.random.float() < 0.4 { cobblestone } else { mossy };
                    self.put(block, x, y, z);
                }
            }
        }
    }

    /// fillColumnDown (sub_D255920): a block down through air, liquid and plants to the first
    /// other block, no lower than the second block above the bottom, which turns from grass to
    /// dirt.
    fn fill_down(&mut self, block: u16, x: i32, y: i32, z: i32) {
        let p = self.world(x, y, z);
        self.fill_down_world(block, p);
    }

    fn fill_down_world(&mut self, block: u16, [x, mut y, z]: [i32; 3]) {
        if !self.bounds.contains([x, y, z]) {
            return;
        }
        loop {
            let current = self.at([x, y, z]);
            if current != self.s.world.air
                && !self.s.liquid(current)
                && !is_soil_plant(self.s.name(current))
            {
                break;
            }
            if y <= MIN_Y + 1 {
                break;
            }
            self.set_world([x, y, z], block);
            y -= 1;
        }
        if self.at([x, y, z]) == self.s.world.grass {
            self.set_world([x, y, z], self.s.world.dirt);
        }
    }

    /// createChest (sub_D254CA0): a chest facing a legacy direction (2 north, 3 south, 4 west,
    /// 5 east) with a loot table and a seed drawn from the random, unless a chest is already
    /// there.
    fn chest(&mut self, x: i32, y: i32, z: i32, direction: i32, table: &'static str) {
        let p = self.world(x, y, z);
        if !self.bounds.contains(p) || self.s.name(self.get(x, y, z)) == "minecraft:chest" {
            return;
        }
        let facing = match direction {
            2 => "north",
            3 => "south",
            4 => "west",
            _ => "east",
        };
        let chest = self.s.state("chest", &[("minecraft:cardinal_direction", Prop::Text(facing))]);
        self.put(chest, x, y, z);
        self.loot(x, y, z, table, |b| (b.random.next_u32() >> 1) as i32);
    }

    /// createDispenser (sub_D255620), the chest's counterpart.
    fn dispenser(&mut self, x: i32, y: i32, z: i32, facing: i32, table: &'static str) {
        let p = self.world(x, y, z);
        if !self.bounds.contains(p) || self.s.name(self.get(x, y, z)) == "minecraft:dispenser" {
            return;
        }
        let dispenser = self.s.state("dispenser", &[("facing_direction", Prop::Int(facing))]);
        self.put(dispenser, x, y, z);
        self.loot(x, y, z, table, |b| (b.random.next_u32() >> 1) as i32);
    }

    /// A stair facing a weirdo_direction. BDS turns the piece's direction through
    /// sub_D254F10, which for orientation 0 swaps 2 and 3.
    fn stairs(&self, name: &str, direction: i32) -> u16 {
        let direction = match direction {
            2 => 3,
            3 => 2,
            d => d,
        };
        self.s.state(name, &[("weirdo_direction", Prop::Int(direction))])
    }

    /// Places a template with its corner at `origin`, turned about it, writing the blocks inside
    /// the chunk. Structure voids and anvils (the settings' ignored block) are skipped; data
    /// markers become air and are returned.
    fn template(&mut self, path: &str, origin: [i32; 3], rotation: u8) -> Vec<Marker> {
        let Some(prepared) = self.s.templates.get(path) else { return Vec::new() };
        let states = self.s.templates.states(&prepared, rotation, Mirror::None);
        let mut markers = Vec::new();
        for block in &prepared.template.blocks {
            let r = rotate_pos(block.pos, rotation);
            let p = [origin[0] + r[0], origin[1] + r[1], origin[2] + r[2]];
            let name = prepared.template.palette[block.state].name.as_str();
            let mut converted = states[block.state];
            match name {
                "minecraft:structure_void" | "minecraft:anvil" => continue,
                "minecraft:structure_block" => {
                    if let Some(marker) = block.text("metadata").filter(|m| !m.is_empty()) {
                        markers.push(Marker { pos: p, name: marker.to_string() });
                    }
                    converted = Some(Converted { id: self.s.world.air, water: false });
                }
                _ => {}
            }
            let Some(converted) = converted else { continue };
            if !self.set_world(p, converted.id) {
                continue;
            }
            if converted.water {
                self.set_water(p);
            }
            if let Some(kind) = entity_for(&self.s.registry, converted.id, name) {
                self.push_entity(p, kind);
            }
        }
        markers
    }
}

/// One block of a legacy template placement, as ocean ruins and shipwrecks place theirs
/// (sub_D2B7A10): `below` turns air to water and waterlogs blocks that can hold it.
fn legacy_block(
    b: &mut Build<'_>,
    prepared: &Prepared,
    converted: Converted,
    state: usize,
    pos: [i32; 3],
    below: bool,
) {
    let s = b.s;
    let id = if converted.id == s.world.air && below { s.world.water } else { converted.id };
    if !b.set_world(pos, id) {
        return;
    }
    b.drop_entity(pos);
    if s.registry.holds_liquid(id) && (below || converted.water) {
        b.set_water(pos);
    }
    let name = prepared.template.palette[state].name.as_str();
    if let Some(kind) = entity_for(&s.registry, id, name) {
        b.push_entity(pos, kind);
    }
}
