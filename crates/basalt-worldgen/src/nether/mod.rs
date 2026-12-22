//! The vanilla Bedrock Nether, written from Helix's nether package: the old 3D-noise terrain,
//! a two-dimensional biome source, bedrock, the biome surfaces and the cave carver, then the
//! ruined portals, bastions and fortresses, and last the decoration each chunk runs over the
//! 3 by 3 chunks around it (NetherGenerator loadChunk, sub_5163F50, and postProcess,
//! sub_51650F0).
//!
//! As in the Overworld, an origin's decoration sees the undecorated terrain and its own
//! placements only, so a chunk doesn't depend on the order chunks are made in.

mod bastion;
mod biome;
mod carver;
mod decorate;
mod fence;
mod fortress;
mod fortress_build;
mod fossil;
mod fungus;
mod plants;
mod portal;
mod rules;
mod surface;
mod terrain;
mod vines;
mod volcanic;

use crate::timing::{Stage as Timer, time};
use std::collections::{BTreeMap, HashMap};
use crate::vfs as fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::Value;

use crate::blocks::Registry;
use crate::cache::ChunkCache;
use crate::noise::{LegacyOctaves, SimplexOctaves};
use crate::overworld::feature::BlockEntity;
use crate::rand::Mt;
use crate::structure::jigsaw::JigsawData;
use crate::structure::portal::RuinedPortal;
use crate::structure::{BlockBox, MobSpawn, SpawnArea, Templates, push_area, region_seed};

use bastion::Bastion;
use biome::BiomeSource;
use carver::Carver;
use decorate::{Region, Writes};
use fortress::Fortress;
use fossil::Fossils;
use fungus::{FungusBlocks, FungusKind};
use surface::BiomeSurface;

/// The Nether's height: y 0 to 127.
pub const HEIGHT: i32 = 128;
pub const SEA_LEVEL: i32 = 32;
/// Blocks in a chunk.
const VOLUME: usize = 16 * 16 * HEIGHT as usize;

/// Undecorated chunks kept, 64 KiB each.
const TERRAIN_CACHE: usize = 512;
/// Origin placements kept; each reaches nine chunks.
const WRITE_CACHE: usize = 4096;
/// Structure starts kept.
const START_CACHE: usize = 1024;

/// A Nether chunk.
#[derive(Clone)]
pub struct NetherChunk {
    /// Block states, index `y << 8 | z << 4 | x`.
    pub blocks: Vec<u16>,
    /// One biome per column, index `z << 4 | x`: a Nether biome is the same at every height.
    pub biomes: [u16; 256],
    pub entities: Vec<BlockEntity>,
    /// The mobs structures place in the chunk, for the server to spawn when it's first made.
    pub mobs: Vec<MobSpawn>,
}

impl NetherChunk {
    fn new(air: u16) -> Self {
        Self { blocks: vec![air; VOLUME], biomes: [0; 256], entities: Vec::new(), mobs: Vec::new() }
    }

    pub fn block(&self, x: usize, y: i32, z: usize) -> u16 {
        self.blocks[(y as usize) << 8 | z << 4 | x]
    }

    fn set(&mut self, x: usize, y: i32, z: usize, block: u16) {
        self.blocks[(y as usize) << 8 | z << 4 | x] = block;
    }

    pub fn biome(&self, x: usize, z: usize) -> u16 {
        self.biomes[z << 4 | x]
    }

    /// Drops the block entity of a position whose block was replaced.
    fn drop_entity(&mut self, pos: [i32; 3]) {
        if !self.entities.is_empty() {
            self.entities.retain(|e| e.position != pos);
        }
    }
}

/// The blocks the Nether's steps place or look for.
#[derive(Debug, Clone, Copy)]
struct Ids {
    air: u16,
    netherrack: u16,
    lava: u16,
    flowing_lava: u16,
    water: u16,
    flowing_water: u16,
    bedrock: u16,
    fire: u16,
    soul_fire: u16,
    soul_soil: u16,
    soul_sand: u16,
    glowstone: u16,
    basalt: u16,
    blackstone: u16,
    brown_mushroom: u16,
    red_mushroom: u16,
    gold_ore: u16,
    quartz_ore: u16,
    magma: u16,
    gravel: u16,
    ancient_debris: u16,
}

#[derive(Deserialize)]
struct BiomeIdFile {
    biomes: HashMap<String, u16>,
}

/// Generates Nether chunks for one seed. Safe to share between threads.
pub struct Nether {
    seed: i64,
    registry: Arc<Registry>,
    templates: Arc<Templates>,
    ids: Ids,
    // The terrain noises (NetherGenerator, sub_515FDF0).
    min_limit: LegacyOctaves,
    max_limit: LegacyOctaves,
    selector: LegacyOctaves,
    surface_depth: SimplexOctaves,
    adjustment: SimplexOctaves,
    beach: LegacyOctaves,
    biomes: BiomeSource,
    surfaces: Vec<Option<BiomeSurface>>,
    /// By state: any basalt, and a sturdy top face.
    basalt_states: Vec<bool>,
    top_support: Vec<bool>,
    crimson: FungusKind,
    warped: FungusKind,
    fungi: FungusBlocks,
    /// Each biome's feature rules, by pass.
    rules: rules::BiomeRules,
    carver: Carver,
    fossils: Fossils,
    fortress_blocks: fortress_build::Blocks,
    /// By state: what it is to a nether brick fence beside it.
    fence_join: Vec<fence::Join>,
    bastion_data: JigsawData,
    bastion_biomes: Vec<bool>,
    fortresses: ChunkCache<Option<Fortress>>,
    /// Each chunk's structure spawn areas, which the spawner asks for every tick.
    spawn_areas: ChunkCache<Vec<(SpawnArea, BlockBox)>>,
    bastions: ChunkCache<Option<Bastion>>,
    portals: ChunkCache<Option<RuinedPortal>>,
    terrain: ChunkCache<NetherChunk>,
    writes: ChunkCache<Writes>,
    /// Region buffers to reuse: each is 48 by 48 by 128 blocks.
    regions: Mutex<Vec<Region>>,
}

/// The state of a block with properties.
fn look(registry: &Registry, name: &str, props: &[(&str, Value)]) -> Result<u16, String> {
    let states: BTreeMap<String, Value> =
        props.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect();
    registry.lookup(name, &states).ok_or_else(|| format!("block {name} {props:?} is missing"))
}

fn default(registry: &Registry, name: &str) -> Result<u16, String> {
    registry.default_state(name).ok_or_else(|| format!("block {name} is missing"))
}

/// The seed of a chunk's random for bedrock and surfaces; unlike the Overworld's it leaves out
/// the world seed.
fn chunk_seed(chunk_x: i32, chunk_z: i32) -> u32 {
    region_seed(0, 0, chunk_x, chunk_z)
}

/// A chunk's terrain, for `widest` to compile for each instruction set.
struct FillTerrain;

impl<'a> crate::cpu::Wide<(&'a Nether, i32, i32, &'a mut NetherChunk)> for FillTerrain {
    type Out = ();

    #[inline(always)]
    fn run((world, chunk_x, chunk_z, chunk): (&Nether, i32, i32, &mut NetherChunk)) {
        world.fill_terrain(chunk_x, chunk_z, chunk);
    }
}

impl Nether {
    /// Loads the game data in `data` and prepares a world's noises.
    pub fn new(seed: i64, data: &Path) -> Result<Self, String> {
        let registry = Arc::new(Registry::load(data).map_err(|e| e.to_string())?);
        let text = fs::read_to_string(data.join("biome_ids.json")).map_err(|e| e.to_string())?;
        let file: BiomeIdFile = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let biome_ids: HashMap<String, u16> = file
            .biomes
            .into_iter()
            .map(|(name, id)| (name.trim_start_matches("minecraft:").to_string(), id))
            .collect();
        let templates = Arc::new(Templates::new(data, registry.clone()));
        Self::with(seed, data, registry, templates, &biome_ids)
    }

    fn with(
        seed: i64,
        data: &Path,
        registry: Arc<Registry>,
        templates: Arc<Templates>,
        biome_ids: &HashMap<String, u16>,
    ) -> Result<Self, String> {
        let get = |name: &str| default(&registry, &format!("minecraft:{name}"));
        let ids = Ids {
            air: get("air")?,
            netherrack: get("netherrack")?,
            lava: get("lava")?,
            flowing_lava: get("flowing_lava")?,
            water: get("water")?,
            flowing_water: get("flowing_water")?,
            bedrock: get("bedrock")?,
            fire: get("fire")?,
            soul_fire: get("soul_fire")?,
            soul_soil: get("soul_soil")?,
            soul_sand: get("soul_sand")?,
            glowstone: get("glowstone")?,
            basalt: get("basalt")?,
            blackstone: get("blackstone")?,
            brown_mushroom: get("brown_mushroom")?,
            red_mushroom: get("red_mushroom")?,
            gold_ore: get("nether_gold_ore")?,
            quartz_ore: get("quartz_ore")?,
            magma: get("magma")?,
            gravel: get("gravel")?,
            ancient_debris: get("ancient_debris")?,
        };
        // Every noise is drawn in turn from one random on the seed's low 32 bits, three the
        // terrain never samples among them: their draws still move the ones after.
        let mut random = Mt::new(seed as u32);
        let min_limit = LegacyOctaves::new(&mut random, 16);
        let max_limit = LegacyOctaves::new(&mut random, 16);
        let selector = LegacyOctaves::new(&mut random, 8);
        LegacyOctaves::new(&mut random, 4);
        let surface_depth = SimplexOctaves::new(&mut random, 4, false);
        LegacyOctaves::new(&mut random, 10);
        LegacyOctaves::new(&mut random, 16);
        // The Overworld builder's material adjustment noise comes last.
        let adjustment = SimplexOctaves::new(&mut random, 3, false);
        // The capped builder's beach noise: one octave from the seed (sub_C752060).
        let beach = LegacyOctaves::new(&mut Mt::new(seed as u32), 1);

        let biomes = BiomeSource::new(seed, &data.join("vanilla/biomes"), biome_ids)?;
        let defs =
            crate::biome::load_defs(&data.join("vanilla/biomes")).map_err(|e| e.to_string())?;
        let surfaces = surface::load(seed, &registry, &defs, biome_ids, &biomes)?;
        let basalt_states: Vec<bool> = (0..registry.len())
            .map(|i| registry.state(i as u16).is_some_and(|s| s.name == "minecraft:basalt"))
            .collect();
        let top_support: Vec<bool> =
            (0..registry.len()).map(|i| registry.top_support(i as u16)).collect();
        let (crimson, warped, fungi) = fungus::load(&registry)?;
        let carver = Carver::load(seed, &registry, data)?;
        let fossils = Fossils::load(&registry, &templates)?;
        let fortress_blocks = fortress_build::Blocks::load(&registry)?;
        let fence_join = fence::joins(&registry, data)?;
        let bastion_data = JigsawData::load(&data.join("jigsaw/bastion.json"), &registry)?;
        let size = biome_ids.values().map(|&id| usize::from(id) + 1).max().unwrap_or(0);
        let mut bastion_biomes = vec![false; size];
        for name in bastion::BIOMES {
            let id = biome_ids.get(name).ok_or_else(|| format!("no biome id for {name}"))?;
            bastion_biomes[usize::from(*id)] = true;
        }
        let mut nether = Self {
            seed,
            registry,
            templates,
            ids,
            min_limit,
            max_limit,
            selector,
            surface_depth,
            adjustment,
            beach,
            biomes,
            surfaces,
            basalt_states,
            top_support,
            crimson,
            warped,
            fungi,
            rules: HashMap::new(),
            carver,
            fossils,
            fortress_blocks,
            fence_join,
            bastion_data,
            bastion_biomes,
            fortresses: ChunkCache::default(),
            spawn_areas: ChunkCache::default(),
            bastions: ChunkCache::default(),
            portals: ChunkCache::default(),
            terrain: ChunkCache::default(),
            writes: ChunkCache::default(),
            regions: Mutex::new(Vec::new()),
        };
        nether.rules = rules::load(&nether, data, &defs, biome_ids)?;
        Ok(nether)
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    /// Where `/locate` points for the nearest start of a Nether structure `wanted` takes by
    /// name, out to `radius` rings of each kind's placement regions: fortresses and bastions on
    /// their shared grid, ruined portals on theirs, each start passing the test generation
    /// builds it by, at the middle of its chunk.
    pub fn locate(&self, wanted: &dyn Fn(&str) -> bool, x: i32, z: i32, radius: i32) -> Option<[i32; 3]> {
        self.locate_start(wanted, x, z, radius)
    }

    /// A chunk's structure spawn areas, clipped to it: every fortress piece's box, as BDS
    /// registers them (helix-bedrock/worldgen 08d3385).
    pub fn spawn_areas(&self, cx: i32, cz: i32) -> Arc<Vec<(SpawnArea, BlockBox)>> {
        self.spawn_areas.get((cx, cz), START_CACHE, || self.find_spawn_areas(cx, cz))
    }

    fn find_spawn_areas(&self, cx: i32, cz: i32) -> Vec<(SpawnArea, BlockBox)> {
        let chunk = BlockBox::chunk(cx, cz, 0, HEIGHT - 1);
        let mut out = Vec::new();
        self.fortresses_near(cx, cz, &chunk, |fortress| {
            for piece in &fortress.pieces {
                push_area(&mut out, &chunk, &piece.bounds, SpawnArea::Fortress);
            }
        });
        out
    }

    fn locate_start(&self, wanted: &dyn Fn(&str) -> bool, x: i32, z: i32, radius: i32) -> Option<[i32; 3]> {
        use crate::overworld::structures::locate::first_start;
        use crate::structure::portal::NETHER_GRID;
        let middle = |cx: i32, cz: i32| [cx * 16 + 8, 0, cz * 16 + 8];
        let (cx, cz) = (x >> 4, z >> 4);
        let mut found = Vec::new();
        if wanted("minecraft:fortress") {
            found.extend(first_start(fortress::SPACING, cx, cz, radius, &|rx, rz| {
                let (sx, sz, _) = self.complex_start(rx, rz);
                self.fortress_random(sx, sz).is_some().then(|| middle(sx, sz))
            }));
        }
        if wanted("minecraft:bastion_remnant") {
            found.extend(first_start(fortress::SPACING, cx, cz, radius, &|rx, rz| {
                let (sx, sz, _) = self.complex_start(rx, rz);
                self.bastion_at(sx, sz).is_some().then(|| middle(sx, sz))
            }));
        }
        if wanted("minecraft:ruined_portal") {
            found.extend(first_start(NETHER_GRID.spacing, cx, cz, radius, &|rx, rz| {
                let (sx, sz) = NETHER_GRID.linear(self.seed, rx, rz);
                self.portal_at(sx, sz).is_some().then(|| middle(sx, sz))
            }));
        }
        let far = |p: &[i32; 3]| i64::from(p[0] - x).pow(2) + i64::from(p[2] - z).pow(2);
        found.into_iter().min_by_key(far)
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    /// A finished chunk: the terrain with its structures, the decoration of the nine origins
    /// that reach it, then the fortress fences joined to what's beside them.
    pub fn generate(&self, chunk_x: i32, chunk_z: i32) -> NetherChunk {
        let terrain = self.terrain(chunk_x, chunk_z);
        let timed = time(Timer::Finish);
        let mut chunk = (*terrain).clone();
        drop(timed);
        self.decorate_with(chunk_x, chunk_z, &mut chunk);
        let _timed = time(Timer::Finish);
        // BDS joins the fences after the decoration: a fence joins glowstone grown beside it.
        let decorated = |x, z| self.decorated(x, z);
        self.connect_fences(&mut chunk, chunk_x, chunk_z, &decorated);
        chunk
    }

    /// The biome of every column of a chunk, index `z << 4 | x`.
    pub fn chunk_biomes(&self, chunk_x: i32, chunk_z: i32) -> [u16; 256] {
        let mut out = [0; 256];
        self.biomes.fill(chunk_x, chunk_z, &mut out);
        out
    }

    /// The undecorated chunk with its structures, made once.
    fn terrain(&self, chunk_x: i32, chunk_z: i32) -> Arc<NetherChunk> {
        self.terrain.get((chunk_x, chunk_z), TERRAIN_CACHE, || {
            let mut chunk = self.base_chunk(chunk_x, chunk_z);
            let _timed = time(Timer::Structures);
            // BDS walks the structure list forward (sub_CF28060), in the order the Nether's
            // generator registers them (sub_4B92C70): fortresses, ruined portals, bastions.
            self.place_fortresses(chunk_x, chunk_z, &mut chunk);
            self.place_portals(chunk_x, chunk_z, &mut chunk);
            self.place_bastions(chunk_x, chunk_z, &mut chunk);
            chunk
        })
    }

    /// The chunk before its structures, which the ruined portals read.
    fn base_chunk(&self, chunk_x: i32, chunk_z: i32) -> NetherChunk {
        let timed = time(Timer::Density);
        let mut chunk = NetherChunk::new(self.ids.air);
        crate::cpu::widest::<FillTerrain, _>((self, chunk_x, chunk_z, &mut chunk));
        drop(timed);
        let timed = time(Timer::Biomes);
        self.biomes.fill(chunk_x, chunk_z, &mut chunk.biomes);
        drop(timed);
        let timed = time(Timer::Surface);
        let mut random = Mt::new(chunk_seed(chunk_x, chunk_z));
        self.bedrock(&mut random, &mut chunk);
        self.surface(chunk_x, chunk_z, &mut chunk, &mut random);
        drop(timed);
        let _timed = time(Timer::Carvers);
        self.carver.carve(self.seed, chunk_x, chunk_z, &mut chunk);
        chunk
    }

    /// The floor (two to five layers) and the roof (one to five), x outer, z inner, the floor
    /// first.
    fn bedrock(&self, random: &mut Mt, chunk: &mut NetherChunk) {
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..random.int_n(4) + 2 {
                    chunk.set(x, y, z, self.ids.bedrock);
                }
            }
        }
        for x in 0..16 {
            for z in 0..16 {
                for y in HEIGHT - 1 - random.int_n(5)..HEIGHT {
                    chunk.set(x, y, z, self.ids.bedrock);
                }
            }
        }
    }

    fn is_lava(&self, block: u16) -> bool {
        block == self.ids.lava || block == self.ids.flowing_lava
    }

    /// Anything but air, water and lava: the capped builder's and the portals' solid test.
    fn solid(&self, block: u16) -> bool {
        let i = self.ids;
        ![i.air, i.lava, i.water, i.flowing_lava, i.flowing_water].contains(&block)
    }
}
