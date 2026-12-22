//! The vanilla Bedrock End, written from Helix's end package: the old 3D-noise terrain with the
//! main island and the outer islands (TheEndGenerator loadChunk, sub_5194820), then the
//! decoration each chunk runs over the 3 by 3 chunks around it (postProcess, sub_5196E80):
//! the obsidian pillars, small floating islands, chorus plants and end gateways; then the End
//! cities, then the pillars' crystals.
//!
//! As in the Nether, an origin's decoration sees the undecorated terrain and its own placements
//! only, so a chunk doesn't depend on the order chunks are made in.

mod city;
mod decorate;
mod terrain;

pub use terrain::EndGround;

use crate::timing::{Stage as Timer, time};
use std::collections::{BTreeMap, HashMap};
use crate::vfs as fs;
use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::Value;

use crate::blocks::Registry;
use crate::cache::ChunkCache;
use crate::noise::{LegacyOctaves, Simplex};
use crate::overworld::feature::BlockEntity;
use crate::rand::Mt;
use crate::structure::{MobSpawn, Templates};

use city::City;
use decorate::{Blocks, Region, Spike, Writes};

/// The End's height: y 0 to 255. The terrain fills the lower 128 blocks; structures reach
/// higher.
pub const HEIGHT: i32 = 256;
const VOLUME: usize = 16 * 16 * HEIGHT as usize;

/// Undecorated chunks kept, 128 KiB each.
const TERRAIN_CACHE: usize = 256;
/// Origin placements kept; each reaches nine chunks.
const WRITE_CACHE: usize = 4096;
/// City starts kept.
const START_CACHE: usize = 1024;

/// An End crystal standing on a pillar: the block it stands in, above the pillar's top. BDS
/// spawns it at the block's middle, showing its base.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Crystal {
    pub block: [i32; 3],
}

/// An End chunk.
#[derive(Clone)]
pub struct EndChunk {
    /// Block states, index `y << 8 | z << 4 | x`.
    pub blocks: Vec<u16>,
    /// One biome per column, index `z << 4 | x`: the End has one biome.
    pub biomes: [u16; 256],
    pub entities: Vec<BlockEntity>,
    /// The crystals on the pillars whose middle is in the chunk.
    pub crystals: Vec<Crystal>,
    /// The mobs structures place in the chunk: the End cities' shulkers.
    pub mobs: Vec<MobSpawn>,
}

impl EndChunk {
    fn new(air: u16, biome: u16) -> Self {
        Self {
            blocks: vec![air; VOLUME],
            biomes: [biome; 256],
            entities: Vec::new(),
            crystals: Vec::new(),
            mobs: Vec::new(),
        }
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
}

/// One block of the exit portal.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PodiumBlock {
    pub pos: [i32; 3],
    pub id: u16,
}

#[derive(Deserialize)]
struct BiomeIdFile {
    biomes: HashMap<String, u16>,
}

/// Generates End chunks for one seed. Safe to share between threads.
pub struct End {
    seed: i64,
    registry: Arc<Registry>,
    templates: Arc<Templates>,
    biome: u16,
    air: u16,
    end_stone: u16,
    // The terrain noises (TheEndGenerator, sub_51938A0).
    min_limit: LegacyOctaves,
    max_limit: LegacyOctaves,
    selector: LegacyOctaves,
    island: Simplex,
    blocks: Blocks,
    /// By state: any stairs.
    stairs: Vec<bool>,
    spikes: [Spike; decorate::SPIKES],
    cities: ChunkCache<Option<City>>,
    terrain: ChunkCache<EndChunk>,
    writes: ChunkCache<Writes>,
    /// Chunks' blocks once the origins of the phases below 1, 2 and 3 decorated them.
    stages: [ChunkCache<Vec<u16>>; 3],
    /// Region buffers to reuse: each is 48 by 48 by 256 blocks.
    regions: Mutex<Vec<Region>>,
}

/// The state of a block with properties.
fn look(registry: &Registry, name: &str, props: &[(&str, Value)]) -> Result<u16, String> {
    let states: BTreeMap<String, Value> =
        props.iter().map(|(k, v)| ((*k).to_string(), v.clone())).collect();
    registry.lookup(name, &states).ok_or_else(|| format!("block {name} {props:?} is missing"))
}

/// A chunk's terrain, for `widest` to compile for each instruction set.
struct FillTerrain;

impl<'a> crate::cpu::Wide<(&'a End, i32, i32, &'a mut EndChunk)> for FillTerrain {
    type Out = ();

    #[inline(always)]
    fn run((world, chunk_x, chunk_z, chunk): (&End, i32, i32, &mut EndChunk)) {
        world.fill_terrain(chunk_x, chunk_z, chunk);
    }
}

impl End {
    /// Loads the game data in `data` and prepares a world's noises.
    pub fn new(seed: i64, data: &Path) -> Result<Self, String> {
        let registry = Arc::new(Registry::load(data).map_err(|e| e.to_string())?);
        let text = fs::read_to_string(data.join("biome_ids.json")).map_err(|e| e.to_string())?;
        let file: BiomeIdFile = serde_json::from_str(&text).map_err(|e| e.to_string())?;
        let biome = *file.biomes.get("minecraft:the_end").ok_or("no biome id for the_end")?;
        let templates = Arc::new(Templates::new(data, registry.clone()));
        let get = |name: &str| look(&registry, name, &[]);
        // Every noise is drawn in turn from one random on the seed's low 32 bits; a last
        // 3-octave noise the terrain never samples follows, and nothing after it.
        let mut random = Mt::new(seed as u32);
        let min_limit = LegacyOctaves::new(&mut random, 16);
        let max_limit = LegacyOctaves::new(&mut random, 16);
        let selector = LegacyOctaves::new(&mut random, 8);
        let island = Simplex::new(&mut random);
        Ok(Self {
            seed,
            air: get("minecraft:air")?,
            end_stone: get("minecraft:end_stone")?,
            blocks: Blocks::load(&registry)?,
            stairs: (0..registry.len() as u16)
                .map(|i| registry.state(i).is_some_and(|s| s.name.ends_with("_stairs")))
                .collect(),
            spikes: decorate::spikes(seed),
            registry,
            templates,
            biome,
            min_limit,
            max_limit,
            selector,
            island,
            cities: ChunkCache::default(),
            terrain: ChunkCache::default(),
            writes: ChunkCache::default(),
            stages: Default::default(),
            regions: Mutex::new(Vec::new()),
        })
    }

    pub fn seed(&self) -> i64 {
        self.seed
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    /// A finished chunk: the terrain, the decoration of the nine origins that reach it, the End
    /// city pieces in it (BDS builds them after the chorus), then the pillars' crystals.
    pub fn generate(&self, chunk_x: i32, chunk_z: i32) -> EndChunk {
        let mut chunk = (*self.terrain(chunk_x, chunk_z)).clone();
        self.decorate_with(chunk_x, chunk_z, &mut chunk);
        let timed = time(Timer::Structures);
        self.place_cities(chunk_x, chunk_z, &mut chunk);
        drop(timed);
        let _timed = time(Timer::Finish);
        self.shape_stairs(chunk_x, chunk_z, &mut chunk);
        self.place_crystals(chunk_x, chunk_z, &mut chunk);
        chunk
    }

    /// Gives the city stairs the corners their neighbours make; one beside the chunk's edge
    /// reads the neighbour's city pieces.
    fn shape_stairs(&self, chunk_x: i32, chunk_z: i32, chunk: &mut EndChunk) {
        let registry = &self.registry;
        let is_stairs = |b: u16| self.stairs[usize::from(b)];
        if !chunk.blocks.iter().any(|&b| is_stairs(b)) {
            return;
        }
        let before = chunk.blocks.clone();
        let mut near: HashMap<(i32, i32), EndChunk> = HashMap::new();
        for i in 0..before.len() {
            if !is_stairs(before[i]) {
                continue;
            }
            let (lx, y, lz) = ((i & 15) as i32, (i >> 8) as i32, (i >> 4 & 15) as i32);
            let at = |dx: i32, dz: i32| {
                let (x, z) = (lx + dx, lz + dz);
                if (0..16).contains(&x) && (0..16).contains(&z) {
                    return before[(y as usize) << 8 | (z as usize) << 4 | x as usize];
                }
                let (cx, cz) = (chunk_x + x.div_euclid(16), chunk_z + z.div_euclid(16));
                let other = near.entry((cx, cz)).or_insert_with(|| {
                    let mut c = (*self.terrain(cx, cz)).clone();
                    self.place_cities(cx, cz, &mut c);
                    c
                });
                other.block(x.rem_euclid(16) as usize, y, z.rem_euclid(16) as usize)
            };
            let at = std::cell::RefCell::new(at);
            chunk.blocks[i] = crate::structure::stairs::corner(registry, before[i], &|dx, dz| {
                at.borrow_mut()(dx, dz)
            });
        }
    }

    /// The undecorated chunk, made once.
    fn terrain(&self, chunk_x: i32, chunk_z: i32) -> Arc<EndChunk> {
        self.terrain.get((chunk_x, chunk_z), TERRAIN_CACHE, || self.base_chunk(chunk_x, chunk_z))
    }

    /// The chunk's terrain. The End's surface builder only turns stone into end stone, and the
    /// terrain has no stone.
    fn base_chunk(&self, chunk_x: i32, chunk_z: i32) -> EndChunk {
        let _timed = time(Timer::Density);
        let mut chunk = EndChunk::new(self.air, self.biome);
        crate::cpu::widest::<FillTerrain, _>((self, chunk_x, chunk_z, &mut chunk));
        chunk
    }

    /// The exit portal on the main island (EndPodiumFeature, sub_D2DE740), open with end portal
    /// blocks or not. BDS builds it in the dragon fight (EndDragonFight's spawnExitPortal,
    /// sub_497D5B0), not in generation: closed when the fight starts, open once the dragon dies.
    /// On the terrain at the origin: a bedrock bowl with an end stone rim below, a bedrock ring
    /// around the portal, air up to four blocks above, and a bedrock pillar with four torches in
    /// the middle.
    /// Where `/locate end_city` points for the nearest city, out to `radius` rings of regions.
    pub fn locate_city(&self, x: i32, z: i32, radius: i32) -> Option<[i32; 3]> {
        self.locate_city_start(x, z, radius)
    }

    pub fn exit_portal(&self, open: bool) -> Vec<PodiumBlock> {
        let chunk = self.base_chunk(0, 0);
        let y0 = (0..HEIGHT).rev().find(|&y| chunk.block(0, y, 0) != self.air).map_or(0, |y| y + 1);
        let b = &self.blocks;
        let mut out = Vec::new();
        let mut add = |dx: i32, dy: i32, dz: i32, id: u16| {
            out.push(PodiumBlock { pos: [dx, y0 + dy, dz], id })
        };
        for dx in -4..=4 {
            for dy in -1..=4 {
                for dz in -4..=4 {
                    let d = dx * dx + dy * dy + dz * dz;
                    let id = if d > 12 {
                        continue;
                    } else if dy < 0 && d < 7 {
                        b.bedrock
                    } else if dy < 0 {
                        self.end_stone
                    } else if dy > 0 {
                        self.air
                    } else if d >= 7 {
                        b.bedrock
                    } else if open {
                        b.end_portal
                    } else {
                        self.air
                    };
                    add(dx, dy, dz, id);
                }
            }
        }
        for dy in 0..4 {
            add(0, dy, 0, b.bedrock);
        }
        // The torches hang on the pillar, north, east, south and west of it.
        for (i, [dx, dz]) in [[0, -1], [1, 0], [0, 1], [-1, 0]].into_iter().enumerate() {
            add(dx, 2, dz, b.torches[i]);
        }
        out
    }

    /// Each pillar whose middle is in the chunk gets a bedrock block on top and an End crystal
    /// standing on it (TheEndGenerator's mob pass, sub_5197E50, and sub_49C51E0).
    fn place_crystals(&self, chunk_x: i32, chunk_z: i32, chunk: &mut EndChunk) {
        // BDS turns each crystal by nextFloat() * 360 of a random shared across chunks (the spike
        // feature, sub_4BC77C0, from the mob pass sub_5421380), so its yaw follows the order
        // chunks load: two BDS runs of seed 12345 gave the crystal at (-41.5, 83, 0.5) yaws
        // -74.6 and -11.1. They face yaw 0 here.
        for s in &self.spikes {
            if s.x >> 4 != chunk_x || s.z >> 4 != chunk_z {
                continue;
            }
            chunk.set((s.x & 15) as usize, s.height, (s.z & 15) as usize, self.blocks.bedrock);
            chunk.crystals.push(Crystal { block: [s.x, s.height + 1, s.z] });
        }
    }
}
