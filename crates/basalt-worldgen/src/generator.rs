//! Runs the Overworld pipeline for one chunk at a time.

use std::collections::{BTreeMap, HashMap};
use crate::vfs as fs;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};

use serde::Deserialize;
use serde_json::Value;

use crate::biome::{Tree, entries, load_defs};
use crate::blocks::{BlockSet, Registry};
use crate::cache::ChunkCache;
use crate::cpu::{Wide, widest};
use crate::noise::{GRID_XZ, GRID_Y};
use crate::overworld::aquifer::Aquifer;
use crate::overworld::aquifer::{NO_SURFACE, preliminary_surface};
use crate::overworld::canyon::canyons;
use crate::overworld::carver::{CANYON_CARVABLE, CARVABLE, CARVERS, CarveBlocks, Carver};
use crate::overworld::climate::{BiomeSource, Column, ZoomColumn, biome_in};
use crate::overworld::density::{DensityNoises, Grids};
use crate::overworld::feature::{
    Base, BlockEntity, Context, EntityKind, FeatureScope, FeatureWorld, LiveWorld, Rules,
    WorldBlocks, Writes,
};
use crate::overworld::fill::{Chunk, Fill, FillBlocks, Vein, bedrock_floor};
use crate::overworld::freeze::{Finish, FinishBlocks};
use crate::overworld::structures::adjust::Adjustments;
use crate::overworld::structures::{JigsawStart, PlaceFailure, PlaceOptions, Structures, Terrain};
use crate::overworld::surface::Surfaces;
use crate::overworld::terrain::Shape;
use crate::overworld::{HEIGHT, MIN_Y, WorldNoises};
use crate::rand::{Mt, chunk_seed};
use crate::structure::convert::entity_id;
use crate::packed::Bits;
use crate::structure::{MobSpawn, Templates};
use crate::timing::{Kept, Stage as Timer, built, time};

const GRID_LEN: usize = GRID_XZ * GRID_Y * GRID_XZ;
/// Undecorated chunks kept for features to read. Packed by section they're far smaller than the
/// 200 KB a whole chunk took, and the generator lets go of those players have left (`forget_far`).
/// 1024 held less than a view of 16 and the chunks beside it: flying at 2 blocks a tick made
/// each chunk's terrain 1.98 times, 1.70 with 4096.
const BASE_CACHE: usize = 4096;

/// How the budget has fared since the generator was made. The budget is a soft target: what
/// the chunks being generated will read is never let go, so it may hold more than the budget
/// for a while, and `over` and `most_over` count when and by how much.
#[derive(Debug, Clone, Copy, Default)]
pub struct BudgetStats {
    /// Trims done.
    pub trims: u64,
    /// Trims that ended still over the budget, with only protected results left to let go.
    pub over: u64,
    /// The most bytes over the budget a trim ended at.
    pub most_over: usize,
    /// The time trims took, all told.
    pub trim_time: std::time::Duration,
}

/// What a chunk's kept results weigh, all stages told, before the generator has kept enough to
/// measure it: a lone view of 16 walking kept 569 MB for 2401 chunks.
const CHUNK_KEPT: usize = 240 << 10;

/// A chunk being generated, listed in the generator's `active` until it's done.
struct Active<'a> {
    list: &'a std::sync::Mutex<Vec<(i32, i32)>>,
    chunk: (i32, i32),
}

impl<'a> Active<'a> {
    fn new(list: &'a std::sync::Mutex<Vec<(i32, i32)>>, chunk: (i32, i32)) -> Self {
        list.lock().unwrap_or_else(|poison| poison.into_inner()).push(chunk);
        Self { list, chunk }
    }
}

impl Drop for Active<'_> {
    fn drop(&mut self) {
        let mut list = self.list.lock().unwrap_or_else(|poison| poison.into_inner());
        if let Some(at) = list.iter().position(|&chunk| chunk == self.chunk) {
            list.swap_remove(at);
        }
    }
}

/// How many chunks past the ones sent the generator keeps what it made: decoration reads terrain
/// 7 chunks out (`count_a_walk` found nothing read 8 out), and one spare.
pub const DECORATION_MARGIN: i32 = 8;

/// How many times a view's square with its decoration margin each cache has room for. A cache
/// keeps two generations and is only sure to hold half its limit, so 2 holds the whole square;
/// raise it if the flight bench's rebuilds say a view's square still doesn't fit.
pub const ROOM_MULTIPLIER: usize = 2;

/// The budget left after one trim, as a share of the whole, so trimming isn't done every build.
pub const TRIM_TO: f64 = 0.9;

/// The order this thread goes through `len` neighbours a chunk needs. Threads generating side by
/// side need the same neighbours, and going through them in one order they'd all wait on whoever
/// makes the first; each starting at another spreads them over different neighbours. Every
/// neighbour is still made, and whichever thread makes one makes the same.
fn spread(len: usize) -> impl Iterator<Item = usize> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static THREADS: AtomicUsize = AtomicUsize::new(0);
    thread_local! {
        static START: usize = THREADS.fetch_add(1, Ordering::Relaxed) * 4;
    }
    let start = START.with(|start| *start);
    (0..len).map(move |n| (start + n) % len)
}

/// The `len` results a chunk needs, made in this thread's `spread` order. `get` is asked first
/// not to wait, and gives none for one another thread is building; those are asked again, to
/// wait for, once the rest are made, so a thread goes on to the neighbours nobody has started
/// rather than queueing behind one.
fn gather<R>(len: usize, mut get: impl FnMut(usize, bool) -> Option<R>) -> Vec<R> {
    let mut made: Vec<Option<R>> = (0..len).map(|_| None).collect();
    let mut later = Vec::new();
    for n in spread(len) {
        match get(n, false) {
            Some(result) => made[n] = Some(result),
            None => later.push(n),
        }
    }
    for n in later {
        made[n] = get(n, true);
    }
    made.into_iter().map(|result| result.expect("waited for")).collect()
}
/// A chunk's density grids, for `widest` to compile for each instruction set.
struct FillDensity;

impl<'a, 'n> Wide<(&'a DensityNoises<'n>, i32, i32, &'a [Column; 25], &'a mut Grids)> for FillDensity {
    type Out = ();

    #[inline(always)]
    fn run(
        (density, chunk_x, chunk_z, columns, grids): (&DensityNoises, i32, i32, &[Column; 25], &mut Grids),
    ) {
        density.fill(chunk_x, chunk_z, columns, grids);
    }
}

/// A chunk's terrain from its grids, likewise.
struct FillTerrain;

type TerrainArgs<'a, 'f, 'q> =
    (&'a Fill<'f>, i32, i32, &'a Grids, &'a mut Aquifer<'q>, &'a mut Chunk);

impl<'a, 'f, 'q> Wide<TerrainArgs<'a, 'f, 'q>> for FillTerrain {
    type Out = ();

    #[inline(always)]
    fn run((fill, chunk_x, chunk_z, grids, aquifer, chunk): TerrainArgs<'a, 'f, 'q>) {
        fill.run(chunk_x, chunk_z, grids, aquifer, chunk);
    }
}

/// Origin placements kept, since each one reaches 9 chunks.
const WRITE_CACHE: usize = 4096;
/// Biome zoom columns kept, four to a chunk.
const ZOOM_CACHE: usize = 8192;
/// Chunks part way through decoration kept, for each of the first three phases.
const STAGE_CACHE: usize = 4096;

/// BDS decorates chunks in four phases by the parity of their coordinates, x even and z even
/// first, then x odd and z even, both odd, and x even and z odd, so no two chunks decorating at
/// once share a 3 x 3 view. Each origin sees what the earlier phases placed.
fn phase(x: i32, z: i32) -> usize {
    match (x & 1, z & 1) {
        (0, 0) => 0,
        (1, 0) => 1,
        (1, 1) => 2,
        _ => 3,
    }
}

/// What a feature placed into a running world did: whether it grew, the blocks it set in order
/// and the block entities it made.
pub type Grown = (bool, Vec<([i32; 3], u16)>, Vec<BlockEntity>);

/// Biome ids by name, without the `minecraft:` prefix.
pub type BiomeIds = HashMap<&'static str, u16>;

#[derive(Deserialize)]
struct BiomeIdFile {
    biomes: HashMap<String, u16>,
}

/// The ids of every biome the Overworld can pick, as the game numbers them.
pub fn load_biome_ids(data: &Path) -> Result<BiomeIds, String> {
    let text = fs::read_to_string(data.join("biome_ids.json")).map_err(|e| e.to_string())?;
    let file: BiomeIdFile = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let mut ids = HashMap::new();
    for entry in entries() {
        let id = file.biomes.get(&format!("minecraft:{}", entry.biome));
        ids.insert(entry.biome, *id.ok_or_else(|| format!("no id for {}", entry.biome))?);
    }
    Ok(ids)
}

/// A generated chunk. Both arrays use index `(y - MIN_Y) << 8 | z << 4 | x`.
pub struct Generated {
    pub chunk: Chunk,
    pub biomes: Vec<u16>,
    /// One flag per block, set where a block also holds source water, as plants in the sea do.
    pub water: Vec<bool>,
    pub entities: Vec<BlockEntity>,
    /// The mobs structures place in the chunk, for the server to spawn when it's first made.
    pub mobs: Vec<MobSpawn>,
}

pub struct Generator {
    seed: i64,
    noises: WorldNoises,
    shape: Shape,
    tree: Tree,
    ids: BiomeIds,
    registry: Arc<Registry>,
    blocks: FillBlocks,
    surfaces: Surfaces,
    carve_blocks: CarveBlocks,
    carvers: Vec<Carver>,
    rules: Rules,
    world_blocks: WorldBlocks,
    finish_blocks: FinishBlocks,
    structures: Structures,
    scope: FeatureScope,
    /// Chunks after caves and canyons, which structures are built on.
    /// The views being generated at once, which the caches make room for.
    views: AtomicUsize,
    /// Their view distance, in chunks.
    view: AtomicUsize,
    /// The bytes what's kept may hold, 0 for no budget.
    budget: AtomicUsize,
    /// The players generating, each with the chunks round them what's kept is for.
    players: std::sync::Mutex<Vec<((i32, i32), i32)>>,
    /// Those of `players` making new chunks now: the budget keeps what they need over what
    /// only players done making theirs cover.
    making: std::sync::Mutex<Vec<((i32, i32), i32)>>,
    /// The terrain to build ahead, nearest a player making their view first. See
    /// [`Generator::build_ahead_of`].
    ring: std::sync::Mutex<std::collections::VecDeque<(i32, i32)>>,
    ring_filled: std::sync::Condvar,
    /// A thread is trimming what's kept to the budget.
    trimming: std::sync::atomic::AtomicBool,
    /// The chunks threads are generating now, whose margins the budget never trims: what they
    /// are about to read, let go, would only be built again at once, and letting it go under a
    /// budget below what they need made each chunk's terrain a thousand times over.
    active: std::sync::Mutex<Vec<(i32, i32)>>,
    /// Whether the budget spares what the chunks being generated will read; off only in the
    /// test that evicts anything at all.
    protect: std::sync::atomic::AtomicBool,
    /// How the budget has fared: see [`BudgetStats`].
    stats: std::sync::Mutex<BudgetStats>,
    /// The most results a cache keeps, for tests that make them evict all the time; 0 for no cap.
    cap: AtomicUsize,
    raw: ChunkCache<Base>,
    /// The same chunks with their structures, which features see.
    bases: ChunkCache<Base>,
    /// Each column's height in the terrain fill with no structure adjustments, by chunk.
    plain_heights: ChunkCache<[i32; 256]>,
    writes: ChunkCache<Writes>,
    /// The biome zoom grid's columns, by grid point.
    zoom_columns: ChunkCache<ZoomColumn>,
    /// Chunks after the origins of phases below 1, 2 and 3 decorated them.
    stages: [ChunkCache<Base>; 3],
    /// The chunk features placed into a running world stand on, which they never read.
    empty_base: OnceLock<Arc<Base>>,
    /// The spreader sculk catalysts run, made the first time one has cursors.
    catalyst: OnceLock<Option<crate::overworld::sculk::SculkPatch>>,
}

/// How far a chunk's generation goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Stage {
    Surface,
    Carved,
}

impl Generator {
    /// Loads the game data in `data` and prepares a world's noises.
    pub fn new(seed: i64, data: &Path) -> Result<Self, String> {
        let ids = load_biome_ids(data)?;
        Self::with_ids(seed, data, ids)
    }

    pub fn with_ids(seed: i64, data: &Path, ids: BiomeIds) -> Result<Self, String> {
        Self::with_scope(seed, data, ids, FeatureScope::All)
    }

    pub fn with_scope(
        seed: i64,
        data: &Path,
        ids: BiomeIds,
        scope: FeatureScope,
    ) -> Result<Self, String> {
        let registry = Arc::new(Registry::load(data).map_err(|e| e.to_string())?);
        let defs = load_defs(&data.join("vanilla/biomes")).map_err(|e| e.to_string())?;
        let noises = WorldNoises::new(seed);
        let surfaces = Surfaces::new(seed, &noises.world, &registry, &defs, &ids)?;

        let get = |name: &str| {
            let full = format!("minecraft:{name}");
            registry.default_state(&full).ok_or(full)
        };
        let blocks = FillBlocks {
            air: get("air")?,
            stone: get("stone")?,
            deepslate: get("deepslate")?,
            water: get("water")?,
            lava: get("lava")?,
            bedrock: get("bedrock")?,
            veins: [
                Vein {
                    ore: get("copper_ore")?,
                    raw: get("raw_copper_block")?,
                    filler: get("granite")?,
                    min_y: 0,
                    max_y: 50,
                },
                Vein {
                    ore: get("deepslate_iron_ore")?,
                    raw: get("raw_iron_block")?,
                    filler: get("tuff")?,
                    min_y: -60,
                    max_y: -8,
                },
            ],
        };

        let set =
            |names: &[&str]| names.iter().map(|name| get(name)).collect::<Result<BlockSet, _>>();
        let carve_blocks = CarveBlocks {
            air: blocks.air,
            water: blocks.water,
            lava: blocks.lava,
            grass: get("grass_block")?,
            mycelium: get("mycelium")?,
            dirt: get("dirt")?,
            coarse_dirt: get("coarse_dirt")?,
            sand: get("sand")?,
            red_sand: get("red_sand")?,
            suspicious_sand: get("suspicious_sand")?,
            sandstone: get("sandstone")?,
            carvable: set(&CARVABLE)?,
            canyon_carvable: set(&CANYON_CARVABLE)?,
        };
        let carvers = CARVERS.iter().map(|&(skip, height)| Carver::new(skip, height)).collect();
        let templates = Arc::new(Templates::new(data, registry.clone()));
        let rules = Rules::load(data, &registry, &defs, &ids, &templates, scope)?;
        let world_blocks = WorldBlocks {
            air: blocks.air,
            bedrock: blocks.bedrock,
            water: blocks.water,
            flowing_water: get("flowing_water")?,
            lava: blocks.lava,
            flowing_lava: get("flowing_lava")?,
            stone: blocks.stone,
            dirt: get("dirt")?,
            coarse_dirt: get("coarse_dirt")?,
            grass: get("grass_block")?,
            cobblestone: get("cobblestone")?,
            mossy_cobblestone: get("mossy_cobblestone")?,
            spawner: get("mob_spawner")?,
            suspicious_sand: get("suspicious_sand")?,
            waterlily: get("waterlily")?,
            chests: ["south", "west", "north", "east"].map(|direction| {
                let states = BTreeMap::from([(
                    "minecraft:cardinal_direction".to_string(),
                    Value::from(direction),
                )]);
                registry.lookup("minecraft:chest", &states).unwrap_or(blocks.air)
            }),
        };

        let finish_blocks = FinishBlocks {
            ice: get("ice")?,
            snow: get("snow_layer")?,
            magma: get("magma")?,
            bubble_column: registry
                .lookup(
                    "minecraft:bubble_column",
                    &BTreeMap::from([("drag_down".to_string(), Value::from(true))]),
                )
                .ok_or("minecraft:bubble_column has no drag_down state")?,
        };

        let tags = rules.biome_tags().to_vec();
        let mut village_types = vec![String::new(); tags.len()];
        for (name, &id) in &ids {
            if let Some(def) = defs.get(*name) {
                village_types[usize::from(id)] = def.village.clone();
            }
        }
        let structures = Structures::new(
            seed,
            data,
            templates,
            registry.clone(),
            world_blocks,
            &ids,
            tags,
            village_types,
        )?;

        Ok(Self {
            seed,
            noises,
            shape: Shape::default(),
            tree: Tree::new(&entries()),
            ids,
            registry,
            blocks,
            surfaces,
            carve_blocks,
            carvers,
            rules,
            world_blocks,
            finish_blocks,
            structures,
            scope,
            views: AtomicUsize::new(0),
            view: AtomicUsize::new(8),
            budget: AtomicUsize::new(0),
            players: std::sync::Mutex::new(Vec::new()),
            making: std::sync::Mutex::new(Vec::new()),
            ring: std::sync::Mutex::new(std::collections::VecDeque::new()),
            ring_filled: std::sync::Condvar::new(),
            trimming: std::sync::atomic::AtomicBool::new(false),
            active: std::sync::Mutex::new(Vec::new()),
            protect: std::sync::atomic::AtomicBool::new(true),
            stats: std::sync::Mutex::new(BudgetStats::default()),
            cap: AtomicUsize::new(0),
            raw: ChunkCache::named("raw"),
            bases: ChunkCache::named("base"),
            plain_heights: ChunkCache::named("plain heights"),
            writes: ChunkCache::named("writes"),
            stages: [ChunkCache::named("phase 0"), ChunkCache::named("phase 1"), ChunkCache::named("phase 2")],
            zoom_columns: ChunkCache::named("zoom columns"),
            empty_base: OnceLock::new(),
            catalyst: OnceLock::new(),
        })
    }

    pub fn registry(&self) -> &Arc<Registry> {
        &self.registry
    }

    /// The water block's state.
    pub fn water(&self) -> u16 {
        self.blocks.water
    }

    /// The air block's state.
    pub fn air(&self) -> u16 {
        self.blocks.air
    }

    /// The bubble column state, the kind that pulls things down.
    pub fn bubble_column(&self) -> u16 {
        self.finish_blocks.bubble_column
    }

    /// Makes room in what's kept for `players` views being generated apart, each with the
    /// chunks round it that it's made from. The room for a few views held one flight, but eight
    /// players flying apart needed twice it: what one view's chunks were made from was let go
    /// for another's before it was used, and 2300 chunks' terrain was made for every 28 chunks
    /// finished. What's kept stays bounded by `forget_far`.
    pub fn make_room(&self, players: usize, view: i32) {
        self.views.store(players, Ordering::Relaxed);
        self.view.store(view.max(0) as usize, Ordering::Relaxed);
    }

    /// The bytes everything kept may hold, past which the results farthest from every player go
    /// first; 0 for no budget.
    pub fn set_budget(&self, bytes: usize) {
        self.budget.store(bytes, Ordering::Relaxed);
        self.trim_if_over();
    }

    /// The players generating and how far round each, in chunks, what's kept is for: the
    /// budget lets go first of the results farthest outside every one's reach.
    pub fn set_players(&self, players: &[((i32, i32), i32)]) {
        *self.players.lock().unwrap_or_else(|poison| poison.into_inner()) = players.to_vec();
    }

    /// Which of the players are making new chunks now, each with its reach. Within everyone's
    /// reach, the budget lets go first of what none of these needs: ten players at a view of 16,
    /// those done first kept their views and the one making theirs lost its margin to them.
    pub fn set_making(&self, making: &[((i32, i32), i32)]) {
        *self.making.lock().unwrap_or_else(|poison| poison.into_inner()) = making.to_vec();
    }

    /// The players making their views now, each with its view, whose terrain [`build_ahead`]
    /// makes, nearest one of them first. Only bases and the raw terrain under them: both
    /// depend on nothing but the seed and where the chunk is, so making them early changes
    /// nothing, and the stages after keep making what they need when asked, origin by origin in
    /// order. Only the players taking their turn: one waiting for it gets nothing built ahead,
    /// or that would bring back the thrash taking turns ended. Before, the first second of a
    /// disc of 197 chunks had its six cores 59% busy, idle while chunks no one had started
    /// waited, as every thread chased the same few origins in the middle. Built on the waiting
    /// threads themselves, that first chunk came later: one would go off and build a whole base
    /// while what it waited for was done, so the threads building ahead are for cores that would
    /// otherwise be idle, at the lowest priority.
    ///
    /// Only the bases `wanted` says something will ask for: the server's, those near chunks
    /// already on their way, which is what its `forget_far` keeps. Building further ahead, ten
    /// players at a view of 16 made their terrain 1.07 times, not 1.01.
    ///
    /// [`build_ahead`]: Generator::build_ahead
    pub fn build_ahead_of(&self, views: &[((i32, i32), i32)], wanted: &dyn Fn((i32, i32)) -> bool) {
        // The 6 chunks past the view are the margin chosen: the bases a disc of 197 chunks
        // needed were 741 of the 749 within 6 chunks of it, where a square ring built 28% more.
        const BASE_REACH: i32 = DECORATION_MARGIN - 2;
        let mut ring = std::collections::HashMap::new();
        for &((px, pz), view) in views {
            let reach = view + BASE_REACH;
            for z in pz - reach..=pz + reach {
                for x in px - reach..=px + reach {
                    // Within the reach of some chunk of the round view: the nearest of the
                    // view's chunks to it lies the reach nearer the player on each axis.
                    let (dx, dz) = ((x - px).abs(), (z - pz).abs());
                    let (inside_x, inside_z) = ((dx - BASE_REACH).max(0), (dz - BASE_REACH).max(0));
                    if inside_x * inside_x + inside_z * inside_z > view * view || !wanted((x, z)) {
                        continue;
                    }
                    let apart = dx * dx + dz * dz;
                    let nearest = ring.entry((x, z)).or_insert(apart);
                    *nearest = (*nearest).min(apart);
                }
            }
        }
        let mut ring: Vec<_> = ring.into_iter().collect();
        ring.sort_unstable_by_key(|&(chunk, apart)| (apart, chunk));
        *self.ring.lock().unwrap_or_else(|poison| poison.into_inner()) = ring.into_iter().map(|(chunk, _)| chunk).collect();
        self.ring_filled.notify_all();
    }

    /// Waits for [`build_ahead_of`] to give new terrain to build ahead, or `most`, for when
    /// [`build_ahead`] found nothing to do: the ring done, or the generator near its budget.
    ///
    /// [`build_ahead_of`]: Generator::build_ahead_of
    /// [`build_ahead`]: Generator::build_ahead
    pub fn wait_to_build_ahead(&self, most: std::time::Duration) {
        let ring = self.ring.lock().unwrap_or_else(|poison| poison.into_inner());
        let _ = self.ring_filled.wait_timeout(ring, most);
    }

    /// Builds the raw terrain and base of the next chunk of [`build_ahead_of`]'s players that no
    /// thread has, saying whether there was one.
    ///
    /// [`build_ahead_of`]: Generator::build_ahead_of
    pub fn build_ahead(&self) -> bool {
        // Not near the budget's line, leaving the chunks asked for the room: what it built would
        // be trimmed again, and push out what they need. Building to the trim line, ten players
        // at a view of 16 had 423 chunks' terrain trimmed and built again, not 107.
        let budget = self.budget.load(Ordering::Relaxed);
        if budget > 0 && self.kept_bytes() + self.writes.bytes() >= budget * 3 / 4 {
            return false;
        }
        loop {
            let next = self.ring.lock().unwrap_or_else(|poison| poison.into_inner()).pop_front();
            let Some((x, z)) = next else { return false };
            if self.bases.has((x, z)) {
                continue;
            }
            return self.base_if(x, z, false).is_some();
        }
    }

    /// The bytes it may keep, 0 for no limit.
    pub fn budget(&self) -> usize {
        self.budget.load(Ordering::Relaxed)
    }

    /// The bytes one player's view keeps while it's being made: the room formula's chunks for a
    /// view, everything within it and the decoration margin, at what a chunk kept weighs now.
    /// Before there's enough kept to tell, a chunk weighs [`CHUNK_KEPT`].
    pub fn working_set(&self, view: i32) -> usize {
        let side = (2 * (view.max(0) + DECORATION_MARGIN) + 1) as usize;
        let chunks = self.raw.len();
        let each = if chunks >= 256 { (self.kept_bytes() + self.writes.bytes()) / chunks } else { CHUNK_KEPT };
        side * side * each
    }

    /// How the budget has fared so far.
    pub fn budget_stats(&self) -> BudgetStats {
        *self.stats.lock().unwrap_or_else(|poison| poison.into_inner())
    }

    /// For each of the raw terrain, the bases and the three stages, how many results were
    /// built again after being let go for no room, for being far from everyone, for being read
    /// out, and by the budget. For the benches.
    pub fn rebuild_causes(&self) -> [[u64; 4]; 5] {
        self.chunk_caches().map(|cache| cache.rebuild_causes())
    }

    /// How many chunks threads are generating now.
    pub fn generating(&self) -> usize {
        self.active.lock().unwrap_or_else(|poison| poison.into_inner()).len()
    }

    /// Lets the budget evict what the chunks being generated will read, for the test that
    /// checks evicting anything at all leaves the chunks the same. Never off in the server.
    #[doc(hidden)]
    pub fn protect_working_set(&self, protect: bool) {
        self.protect.store(protect, Ordering::Relaxed);
    }

    /// The bytes the chunk caches hold.
    pub fn kept_bytes(&self) -> usize {
        self.chunk_caches().iter().map(|cache| cache.bytes()).sum::<usize>() + self.plain_heights.bytes()
    }

    fn chunk_caches(&self) -> [&ChunkCache<Base>; 5] {
        [&self.raw, &self.bases, &self.stages[0], &self.stages[1], &self.stages[2]]
    }

    /// Past the budget, lets go of kept results until they hold [`TRIM_TO`] of it: those whose
    /// chunk is farthest outside its nearest player's reach first, then those farthest from it.
    /// Whatever goes is built again, the same, if it's asked for. One thread trims at a time.
    fn trim_if_over(&self) {
        let budget = self.budget.load(Ordering::Relaxed);
        if budget == 0 || self.kept_bytes() + self.writes.bytes() <= budget {
            return;
        }
        if self.trimming.swap(true, Ordering::Acquire) {
            return;
        }
        let started = std::time::Instant::now();
        let players = self.players.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
        let making = self.making.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
        let protect = self.protect.load(Ordering::Relaxed);
        let active = if protect {
            self.active.lock().unwrap_or_else(|poison| poison.into_inner()).clone()
        } else {
            Vec::new()
        };
        let pinned = |(x, z): (i32, i32)| {
            active.iter().any(|&(ax, az)| (x - ax).abs().max((z - az).abs()) <= DECORATION_MARGIN)
        };
        // How far a chunk lies outside the nearest player's reach, then whether no one making
        // chunks needs it, then how far it lies from that player.
        let distance = |(x, z): (i32, i32)| {
            let apart = |(px, pz): (i32, i32)| (x - px).abs().max((z - pz).abs());
            let nearest = players.iter().map(|&(at, reach)| ((apart(at) - reach).max(0), apart(at)));
            let (beyond, apart_nearest) = nearest.min().unwrap_or((0, 0));
            let unneeded = !making.iter().any(|&(at, reach)| apart(at) <= reach);
            (beyond, unneeded, apart_nearest)
        };
        let mut entries: Vec<((i32, i32), usize, usize)> = Vec::new();
        for (n, cache) in self.chunk_caches().into_iter().enumerate() {
            entries.extend(cache.weighted().into_iter().map(|(key, bytes)| (key, bytes, n)));
        }
        entries.extend(self.writes.weighted().into_iter().map(|(key, bytes)| (key, bytes, 5)));
        entries.extend(self.plain_heights.weighted().into_iter().map(|(key, bytes)| (key, bytes, 6)));
        let mut over = (self.kept_bytes() + self.writes.bytes()).saturating_sub((budget as f64 * TRIM_TO) as usize);
        entries.sort_by_key(|&(key, _, _)| std::cmp::Reverse(distance(key)));
        for (key, _, cache) in entries {
            if over == 0 {
                break;
            }
            if pinned(key) {
                continue;
            }
            let freed = match cache {
                5 => self.writes.evict(key),
                6 => self.plain_heights.evict(key),
                n => self.chunk_caches()[n].evict(key),
            };
            over = over.saturating_sub(freed);
        }
        let left = (self.kept_bytes() + self.writes.bytes()).saturating_sub(budget);
        let mut stats = self.stats.lock().unwrap_or_else(|poison| poison.into_inner());
        stats.trims += 1;
        stats.over += u64::from(left > 0);
        stats.most_over = stats.most_over.max(left);
        stats.trim_time += started.elapsed();
        drop(stats);
        self.trimming.store(false, Ordering::Release);
    }

    /// How many results a cache keeps: `least`, or what the views being generated need.
    fn room(&self, least: usize) -> usize {
        let side = 2 * (self.view.load(Ordering::Relaxed) + DECORATION_MARGIN as usize) + 1;
        let view_room = ROOM_MULTIPLIER * side * side;
        let room = least.max(self.views.load(Ordering::Relaxed) * view_room * (least / BASE_CACHE).max(1));
        match self.cap.load(Ordering::Relaxed) {
            0 => room,
            cap => room.min(cap),
        }
    }

    /// Keeps at most `most` results in each cache, so they let go and build again all the time:
    /// for tests that what's built again comes out the same.
    pub fn cap_caches(&self, most: usize) {
        self.cap.store(most, Ordering::Relaxed);
    }

    /// What each cache keeps: its name, results and bytes. Sections the stages share with the
    /// chunk they were made from count once. For the benches.
    pub fn kept_memory(&self) -> Vec<(&'static str, usize, usize)> {
        let mut seen = std::collections::HashSet::new();
        let mut kept = Vec::new();
        let mut bases = |name, cache: &ChunkCache<Base>, seen: &mut std::collections::HashSet<usize>| {
            let values = cache.values();
            let mut bytes = 0;
            for value in &values {
                if seen.insert(Arc::as_ptr(value) as usize) {
                    bytes += size_of::<Base>() + value.heap(seen);
                }
            }
            kept.push((name, values.len(), bytes));
        };
        bases("raw", &self.raw, &mut seen);
        bases("base", &self.bases, &mut seen);
        for (n, name) in ["staged 1", "staged 2", "staged 3"].into_iter().enumerate() {
            bases(name, &self.stages[n], &mut seen);
        }
        let writes = self.writes.values();
        kept.push(("writes", writes.len(), writes.iter().map(|w| size_of::<Writes>() + w.heap()).sum()));
        let heights = self.plain_heights.values().len();
        kept.push(("heights", heights, heights * size_of::<[i32; 256]>()));
        let zoom = self.zoom_columns.values().len();
        kept.push(("zoom", zoom, zoom * size_of::<ZoomColumn>()));
        kept
    }

    /// Lets go of what's kept for the chunks `near` turns down, as those a player has flown
    /// past: the chunks beside the view are made part way for its edge and never finished, and
    /// a flight piled up a gigabyte of them before the caches' limits let any go.
    pub fn forget_far(&self, near: impl Fn((i32, i32)) -> bool) -> usize {
        // What's being generated now is looked at live: `near` was worked out a moment ago, and
        // in that moment a fast player asks for chunks whose margins it doesn't cover.
        let active = self.active.lock().unwrap_or_else(|poison| poison.into_inner()).clone();
        let near = |(x, z): (i32, i32)| {
            near((x, z))
                || active.iter().any(|&(ax, az)| (x - ax).abs().max((z - az).abs()) <= DECORATION_MARGIN)
        };
        let caches = self.chunk_caches().into_iter().map(|cache| cache.retain(&near)).sum::<usize>();
        // Starts and sampled climate a chunk near may still read: a structure's or carver's reaches
        // up to the decoration margin from where it starts.
        let reaching = |(x, z): (i32, i32)| {
            let m = DECORATION_MARGIN;
            [(0, 0), (-m, -m), (m, -m), (-m, m), (m, m)].iter().any(|&(dx, dz)| near((x + dx, z + dz)))
        };
        self.structures.forget_far(&reaching);
        self.carvers.iter().for_each(|carver| carver.forget_far(&reaching));
        self.noises.climate.forget_far(&reaching);
        caches + self.writes.retain(&near) + self.plain_heights.retain(&near)
    }

    /// A finished chunk. Features of the 3 x 3 origins around it reach into it.
    pub fn generate(&self, chunk_x: i32, chunk_z: i32) -> Generated {
        let _active = Active::new(&self.active, (chunk_x, chunk_z));
        self.trim_if_over();
        let base = self.base(chunk_x, chunk_z);
        let staged = self.staged(chunk_x, chunk_z, 4);
        let _timed = time(Timer::Finish);
        let mut chunk = Chunk { blocks: staged.chunk.unpack(), ticks: Vec::new() };
        // The terrain's liquid ticks come first, as they were made first.
        let springs = staged.springs.iter();
        let springs = springs.map(|&position| BlockEntity { position, kind: EntityKind::Spring });
        let entities = springs.chain(staged.entities.iter().cloned()).collect();
        let staged_water = staged.water.clone();
        drop(staged);
        let mobs = base.mobs.clone();
        if self.scope == FeatureScope::All {
            self.finish().bubble_columns(&mut chunk);
        }
        let water = self.kept_water(&chunk, &base, &staged_water);
        let entities = self.kept_entities(&chunk, entities);
        if self.scope == FeatureScope::All {
            let near = |x, z| self.base(x, z);
            self.structures.connect(&mut chunk, chunk_x, chunk_z, &near);
        }
        let mut biomes = base.biomes.unpack();
        top_section_biomes(&chunk, &mut biomes, self.blocks.air);
        Generated { chunk, biomes, water, entities, mobs }
    }

    fn finish(&self) -> Finish<'_> {
        Finish {
            registry: &self.registry,
            surfaces: &self.surfaces,
            world: self.world_blocks,
            blocks: self.finish_blocks,
        }
    }

    /// The origins of a phase whose 3 x 3 view holds a chunk, with the chunk's slot in each.
    fn origins(
        chunk_x: i32,
        chunk_z: i32,
        phase_of: usize,
    ) -> impl Iterator<Item = (i32, i32, usize)> {
        (chunk_z - 1..=chunk_z + 1)
            .flat_map(move |oz| (chunk_x - 1..=chunk_x + 1).map(move |ox| (ox, oz)))
            .filter(move |&(ox, oz)| phase(ox, oz) == phase_of)
            .map(move |(ox, oz)| (ox, oz, ((chunk_x - ox + 1) * 3 + chunk_z - oz + 1) as usize))
    }

    /// A chunk once the origins of the phases below `phases` decorated it. Each origin freezes
    /// its own chunk when its features are done.
    fn staged(&self, chunk_x: i32, chunk_z: i32, phases: usize) -> Arc<Base> {
        self.staged_if(chunk_x, chunk_z, phases, true).expect("waited for")
    }

    /// As `staged`, but none if another thread is making it and `wait` is false.
    fn staged_if(&self, chunk_x: i32, chunk_z: i32, phases: usize, wait: bool) -> Option<Arc<Base>> {
        if phases == 0 {
            return self.base_if(chunk_x, chunk_z, wait);
        }
        let build = || {
            built(Kept::Staged(phases as u8 - 1), (chunk_x, chunk_z));
            let previous = self.staged(chunk_x, chunk_z, phases - 1);
            let origins: Vec<_> = Self::origins(chunk_x, chunk_z, phases - 1).collect();
            let writes = gather(origins.len(), |n, wait| {
                let (ox, oz, slot) = origins[n];
                Some((self.origin_writes_if(ox, oz, wait)?, slot))
            });
            self.release_stage(chunk_x, chunk_z, phases - 1);
            let _timed = time(Timer::Finish);
            // The sections no origin writes to stay the ones the stage before has.
            let mut chunk = previous.chunk.patch();
            let mut water = previous.water.clone();
            let mut entities = previous.entities.clone();
            // Each origin's entities ride along with the chunk, so its placements can go once
            // the nine chunks it reaches have taken theirs.
            for ((writes, slot), &(ox, oz, _)) in writes.into_iter().zip(&origins) {
                writes.apply(slot, &mut chunk);
                for &index in writes.water(slot) {
                    water.set(index as usize, previous.chunk.len());
                }
                entities.extend_from_slice(writes.entities(slot));
                drop(writes);
                self.writes.release((ox, oz));
            }
            if self.scope == FeatureScope::All && phase(chunk_x, chunk_z) == phases - 1 {
                self.finish().freeze_chunk(chunk_x, chunk_z, &previous.biomes, &mut chunk);
            }
            let staged = Base {
                chunk: chunk.finish(),
                biomes: previous.biomes.clone(),
                biome_list: previous.biome_list.clone(),
                water,
                springs: previous.springs.clone(),
                entities,
                mobs: previous.mobs.clone(),
            };
            if let Some(cache) = self.stages.get(phases - 1) {
                cache.weigh((chunk_x, chunk_z), staged.heap_beyond(&previous));
            }
            Arc::new(staged)
        };
        match self.stages.get(phases - 1) {
            Some(cache) => {
                // The next stage and this phase's origins read it, then it goes.
                let uses = 1 + Self::origins(chunk_x, chunk_z, phases).count();
                let key = (chunk_x, chunk_z);
                if wait {
                    Some(cache.get_counted(key, self.room(STAGE_CACHE), uses, build))
                } else {
                    cache.try_get_counted(key, self.room(STAGE_CACHE), uses, build)
                }
            }
            None => Some(build()),
        }
    }

    /// One reader of a chunk's stage is done with it.
    fn release_stage(&self, chunk_x: i32, chunk_z: i32, phases: usize) {
        if let Some(cache) = phases.checked_sub(1).and_then(|index| self.stages.get(index)) {
            cache.release((chunk_x, chunk_z));
        }
    }

    /// Features replaced this water with something that can hold it, so it stays as a second
    /// layer. Without that the client draws an air pocket around the plant. Structures keep
    /// the water they placed in their blocks.
    fn kept_water(&self, chunk: &Chunk, base: &Base, placed: &Bits) -> Vec<bool> {
        const SECTION: usize = 4096;
        let (air, water) = (self.blocks.air, self.blocks.water);
        let mut kept = vec![false; chunk.blocks.len()];
        let plain = base.water.is_empty() && placed.is_empty();
        for (section, blocks) in chunk.blocks.chunks_exact(SECTION).enumerate() {
            // Most blocks are as the terrain left them, with no water to keep.
            let before = base.chunk.section(section);
            if plain && blocks == before {
                continue;
            }
            for (n, (&block, &before)) in blocks.iter().zip(&before).enumerate() {
                if block == before && plain {
                    continue;
                }
                let i = section * SECTION + n;
                kept[i] = base.waterlogged(i)
                    || placed.get(i) && block != air && self.registry.holds_liquid(block)
                    || before == water
                        && block != water
                        && block != air
                        && self.registry.holds_liquid(block);
            }
        }
        kept
    }

    /// Keeps the block entities still on their block, the latest one at each position: a later
    /// feature may have replaced a structure's block, as a tree's leaves a chest.
    fn kept_entities(&self, chunk: &Chunk, entities: Vec<BlockEntity>) -> Vec<BlockEntity> {
        let w = self.world_blocks;
        let stays = |entity: &BlockEntity| {
            let [x, y, z] = entity.position;
            let block = chunk.block((x & 15) as usize, y, (z & 15) as usize);
            match entity.kind {
                EntityKind::Spring => block == w.water || block == w.lava,
                kind => {
                    let name = self.registry.state(block).map_or("", |state| state.name.as_str());
                    kind.id() == entity_id(name)
                }
            }
        };
        let kept: Vec<BlockEntity> = entities.into_iter().filter(|entity| stays(entity)).collect();
        let last: HashMap<[i32; 3], usize> =
            kept.iter().enumerate().map(|(i, entity)| (entity.position, i)).collect();
        (kept.into_iter().enumerate())
            .filter(|(i, entity)| last[&entity.position] == *i)
            .map(|(_, entity)| entity)
            .collect()
    }

    /// The blocks structures set in a chunk before features run, by block index, in index order.
    pub fn structure_blocks(&self, chunk_x: i32, chunk_z: i32) -> Vec<(usize, u16)> {
        let (base, raw) = (self.base(chunk_x, chunk_z), self.raw(chunk_x, chunk_z));
        if Arc::ptr_eq(&base, &raw) {
            return Vec::new();
        }
        let (base, raw) = (base.chunk.unpack(), raw.chunk.unpack());
        let pairs = base.iter().zip(&raw);
        pairs.enumerate().filter(|(_, (a, b))| a != b).map(|(i, (&a, _))| (i, a)).collect()
    }

    /// Stops after the surface builders, before caves and canyons.
    pub fn generate_surface(&self, chunk_x: i32, chunk_z: i32) -> Generated {
        self.build(chunk_x, chunk_z, Stage::Surface)
    }

    /// Stops after caves and canyons, before features.
    pub fn generate_carved(&self, chunk_x: i32, chunk_z: i32) -> Generated {
        self.build(chunk_x, chunk_z, Stage::Carved)
    }

    fn raw(&self, chunk_x: i32, chunk_z: i32) -> Arc<Base> {
        let raw = self.raw.get((chunk_x, chunk_z), self.room(BASE_CACHE), || {
            built(Kept::Raw, (chunk_x, chunk_z));
            let generated = self.generate_carved(chunk_x, chunk_z);
            let _timed = time(Timer::Pack);
            let mut base = Base::new(&generated.chunk, &generated.biomes);
            // Bare terrain's only entities are its liquid ticks.
            base.springs = Arc::new(generated.entities.iter().map(|e| e.position).collect());
            self.raw.weigh((chunk_x, chunk_z), base.heap(&mut Default::default()));
            base
        });
        self.trim_if_over();
        raw
    }

    /// A chunk with the structures that reach it, sharing the raw chunk when none does.
    fn base(&self, chunk_x: i32, chunk_z: i32) -> Arc<Base> {
        self.base_if(chunk_x, chunk_z, true).expect("waited for")
    }

    /// As `base`, but none if another thread is making it and `wait` is false.
    fn base_if(&self, chunk_x: i32, chunk_z: i32, wait: bool) -> Option<Arc<Base>> {
        let build = || {
            built(Kept::Base, (chunk_x, chunk_z));
            if self.scope != FeatureScope::All {
                return self.raw(chunk_x, chunk_z);
            }
            let _timed = time(Timer::Structures);
            let placed = self.with_terrain(|t| self.structures.place(t, chunk_x, chunk_z));
            match placed {
                Some(placed) => {
                    let bytes = placed.heap_beyond(&self.raw(chunk_x, chunk_z));
                    self.bases.weigh((chunk_x, chunk_z), bytes);
                    Arc::new(placed)
                }
                None => self.raw(chunk_x, chunk_z),
            }
        };
        let key = (chunk_x, chunk_z);
        if wait {
            Some(self.bases.get_shared(key, self.room(BASE_CACHE), build))
        } else {
            self.bases.try_get_shared(key, self.room(BASE_CACHE), build)
        }
    }

    /// Where an eye of ender thrown at a block column flies: 2 blocks into the start chunk of
    /// the stronghold BDS's search picks, at y 32. Safe to call from any thread.
    pub fn ender_eye_target(&self, block_x: i32, block_z: i32) -> Option<[i32; 3]> {
        self.with_terrain(|t| self.structures.ender_eye_target(t, block_x, block_z))
    }

    /// The structures generated at a block, by name.
    pub fn structures_at(&self, x: i32, y: i32, z: i32) -> Vec<&'static str> {
        self.with_terrain(|t| self.structures.structures_at(t, [x, y, z]))
    }

    /// Whether one structure, by name, was generated at a block.
    /// A chunk's structure spawn areas, clipped to it.
    pub fn spawn_areas(&self, cx: i32, cz: i32) -> Arc<Vec<(crate::structure::SpawnArea, crate::structure::BlockBox)>> {
        self.with_terrain(|t| self.structures.spawn_areas(t, cx, cz))
    }

    pub fn in_structure(&self, x: i32, y: i32, z: i32, name: &str) -> bool {
        self.with_terrain(|t| self.structures.holds(t, [x, y, z], name))
    }

    /// Where `/locate` points for the nearest start of a structure `wanted` takes by name, from
    /// a block column out to `radius` rings of each kind's placement regions.
    pub fn locate_structure(&self, wanted: &dyn Fn(&str) -> bool, x: i32, z: i32, radius: i32) -> Option<[i32; 3]> {
        self.with_terrain(|t| self.structures.locate(t, wanted, x, z, radius))
    }

    /// The x and z of a new world's spawn, as BDS's overworld searches its climate for one.
    pub fn spawn_position(&self) -> (i32, i32) {
        crate::overworld::spawn::spawn_position(&self.noises.climate, &self.shape)
    }

    /// The y above a column's highest block in the seed's terrain, before features.
    pub fn surface_at(&self, x: i32, z: i32) -> i32 {
        self.with_terrain(|t| (t.plain_height)(x, z))
    }

    /// The biome the seed gives a block, by name, before any change to the world.
    pub fn biome_at(&self, x: i32, y: i32, z: i32) -> &'static str {
        self.with_terrain(|t| t.biome_name_at(x, y, z))
    }

    /// Biome and approximate surface height for the 4x4 climate cell `(qx, qz)`.
    ///
    /// Samples the climate column once and uses `preliminary_surface`, without building a
    /// 3D chunk. When `preliminary_surface` reports `NO_SURFACE`, the height is `MIN_Y`.
    pub fn approx_surface_cell(&self, qx: i32, qz: i32) -> (&'static str, i32) {
        let column = self.noises.climate.column(&self.shape, qx, qz);
        let surface = preliminary_surface(&column);
        let y = if surface == NO_SURFACE { MIN_Y } else { surface };
        (biome_in(&self.tree, &column, y as f32), y)
    }

    /// Runs `f` with the terrain structures are built on.
    fn with_terrain<R>(&self, f: impl FnOnce(&Terrain<'_>) -> R) -> R {
        let raw = |x, z| self.raw(x, z);
        let filled_min_height = |x, z| self.filled_min_height(x, z);
        let plain_height = |x: i32, z: i32| {
            let heights = self.plain_heights.get((x >> 4, z >> 4), self.room(BASE_CACHE), || {
                self.plain_heights_of(x >> 4, z >> 4)
            });
            heights[((z & 15) << 4 | (x & 15)) as usize]
        };
        let terrain = Terrain {
            climate: &self.noises.climate,
            shape: &self.shape,
            tree: &self.tree,
            ids: &self.ids,
            raw: &raw,
            filled_min_height: &filled_min_height,
            plain_height: &plain_height,
        };
        f(&terrain)
    }

    /// The y above each column's highest block in the terrain fill with no structure
    /// adjustments, index `z << 4 | x`.
    fn plain_heights_of(&self, chunk_x: i32, chunk_z: i32) -> [i32; 256] {
        let air = self.blocks.air;
        let chunk = self.fill_with(chunk_x, chunk_z, None).0;
        std::array::from_fn(|i| {
            let (x, z) = (i & 15, i >> 4);
            let top = (0..HEIGHT as i32).rev().find(|&y| chunk.local(x, y, z) != air);
            top.map_or(MIN_Y, |y| y + MIN_Y + 1)
        })
    }

    /// The lowest column of a chunk's terrain fill, the y above its top block, water included.
    fn filled_min_height(&self, chunk_x: i32, chunk_z: i32) -> i32 {
        let air = self.blocks.air;
        let chunk = self.fill(chunk_x, chunk_z).0;
        let mut lowest = i32::MAX;
        for x in 0..16 {
            for z in 0..16 {
                let top = (0..HEIGHT as i32).rev().find(|&y| chunk.local(x, y, z) != air);
                lowest = lowest.min(top.map_or(MIN_Y, |y| y + MIN_Y + 1));
            }
        }
        lowest
    }

    /// As `origin_writes`, but none if another thread is making them and `wait` is false.
    fn origin_writes_if(&self, ox: i32, oz: i32, wait: bool) -> Option<Arc<Writes>> {
        let build = || {
            built(Kept::Writes, (ox, oz));
            let stage = phase(ox, oz);
            let neighbour = |x: i32, z: i32| {
                if (x - ox).abs() <= 1 && (z - oz).abs() <= 1 {
                    self.staged(x, z, stage)
                } else {
                    self.base(x, z)
                }
            };
            let noise = |x, z| self.surfaces.query_noise(x, z);
            let flower_noise = |x, z| self.surfaces.flower_noise(x, z);
            let temperature = |biome, x, y, z| self.surfaces.temperature(biome, x, y, z);
            let surface = |x: i32, z: i32| {
                preliminary_surface(&self.noises.climate.column(&self.shape, x >> 2, z >> 2))
            };
            let all = self.scope == FeatureScope::All;
            let structure_features = |w: &mut FeatureWorld<'_>, ox, oz| {
                if all {
                    self.with_terrain(|t| self.structures.place_features(t, w, ox, oz));
                }
            };
            let inside_structure = |x, y, z| {
                all && self.with_terrain(|t| self.structures.structure_at(t, [x, y, z]))
            };
            let raw = |x, z| self.raw(x, z);
            let before = |x, z| self.base(x, z);
            let context = Context {
                registry: &self.registry,
                rules: &self.rules,
                blocks: self.world_blocks,
                neighbour: &neighbour,
                raw: &raw,
                before: &before,
                noise: &noise,
                flower_noise: &flower_noise,
                temperature: &temperature,
                preliminary_surface: &surface,
                structure_features: &structure_features,
                inside_structure: &inside_structure,
            };
            // Every chunk of the view is staged first, so each can be let go once read.
            let around: Vec<_> =
                (ox - 1..=ox + 1).flat_map(|x| (oz - 1..=oz + 1).map(move |z| (x, z))).collect();
            let view = gather(around.len(), |n, wait| {
                let (x, z) = around[n];
                if (x - ox).abs() <= 1 && (z - oz).abs() <= 1 {
                    self.staged_if(x, z, stage, wait)
                } else {
                    self.base_if(x, z, wait)
                }
            });
            let timed = time(Timer::Features);
            let mut world = FeatureWorld::new(ox, oz, context);
            self.rules.run(self.seed, &mut world);
            let writes = world.finish();
            drop(timed);
            drop(view);
            for x in ox - 1..=ox + 1 {
                for z in oz - 1..=oz + 1 {
                    self.release_stage(x, z, stage);
                }
            }
            self.writes.weigh((ox, oz), writes.heap());
            writes
        };
        // The nine chunks it reaches read it once each.
        let build = || Arc::new(build());
        if wait {
            Some(self.writes.get_counted((ox, oz), self.room(WRITE_CACHE), 9, build))
        } else {
            self.writes.try_get_counted((ox, oz), self.room(WRITE_CACHE), 9, build)
        }
    }

    /// Places one feature into a running world, as BDS's TreeGrower puts a sapling's tree into
    /// the level: it sees `live` plus its own writes and nothing of generation. Whether the
    /// feature says it grew, the blocks it set in order, which a failed feature may also have
    /// set and BDS keeps, and the block entities it made.
    pub fn grow_feature(
        &self,
        id: &str,
        [x, y, z]: [i32; 3],
        seed: u32,
        live: &mut dyn LiveWorld,
    ) -> Grown {
        let Some(feature) = self.rules.features().get(id).cloned() else {
            return (false, Vec::new(), Vec::new());
        };
        self.in_live((x >> 4, z >> 4), live, |world| {
            feature.place(world, x, y, z, &mut Mt::new(seed)).is_some()
        })
    }

    /// `placeFeatureRule` over the running world: the rule run once for the chunk holding `at`,
    /// its scatter from that chunk's corner (0x9909FD0 into 0xD900F30). `None` for no such rule.
    pub fn place_feature_rule(&self, name: &str, [x, _, z]: [i32; 3], seed: u32, live: &mut dyn LiveWorld) -> Option<Grown> {
        let (grew, placed, entities) = self.in_live((x >> 4, z >> 4), live, |world| self.rules.run_rule(name, seed, world));
        Some((grew?, placed, entities))
    }

    /// `/place structure` and `/place jigsaw` over the running world, as
    /// [`Structures::place_jigsaw`]: the blocks set in order, the block entities made and the
    /// mobs the pieces bring.
    pub fn place_jigsaw(
        &self,
        start: JigsawStart<'_>,
        at: [i32; 3],
        options: PlaceOptions,
        live: &mut dyn LiveWorld,
    ) -> Result<(Grown, Vec<MobSpawn>), PlaceFailure> {
        let (placed, blocks, entities) = self.in_live((at[0] >> 4, at[2] >> 4), live, |world| {
            self.structures.place_jigsaw(start, at, options, world)
        });
        Ok(((true, blocks, entities), placed?))
    }

    /// One tick of a sculk catalyst's cursors over the running world (SculkSpreader's
    /// updateCursors, 0xD51A240, as a catalyst runs it): the blocks it set, in order, and what
    /// it showed.
    pub fn sculk_catalyst(
        &self,
        cursors: &mut Vec<crate::overworld::sculk::Cursor>,
        origin: [i32; 3],
        seed: u32,
        live: &mut dyn LiveWorld,
    ) -> (Vec<([i32; 3], u16)>, Vec<crate::overworld::sculk::Event>) {
        use crate::overworld::sculk::SculkPatch;
        let Some(spreader) = self.catalyst.get_or_init(|| SculkPatch::spreader(&self.registry)) else {
            return (Vec::new(), Vec::new());
        };
        let (events, placed, _) = self.in_live((origin[0] >> 4, origin[2] >> 4), live, |world| {
            spreader.update_cursors(world, cursors, origin, &mut Mt::new(seed))
        });
        (placed, events)
    }

    /// Runs `f` on a feature world over the running world, with the blocks and block entities
    /// it placed.
    fn in_live<R>(
        &self,
        origin: (i32, i32),
        live: &mut dyn LiveWorld,
        f: impl FnOnce(&mut FeatureWorld<'_>) -> R,
    ) -> (R, Vec<([i32; 3], u16)>, Vec<BlockEntity>) {
        let empty = self.empty_base.get_or_init(|| Arc::new(Base::new(&Chunk::default(), &[])));
        let neighbour = |_, _| empty.clone();
        let noise = |x, z| self.surfaces.query_noise(x, z);
        let flower_noise = |x, z| self.surfaces.flower_noise(x, z);
        let temperature = |biome, x, y, z| self.surfaces.temperature(biome, x, y, z);
        let surface = |x: i32, z: i32| {
            preliminary_surface(&self.noises.climate.column(&self.shape, x >> 2, z >> 2))
        };
        let context = Context {
            registry: &self.registry,
            rules: &self.rules,
            blocks: self.world_blocks,
            neighbour: &neighbour,
            raw: &neighbour,
            before: &neighbour,
            noise: &noise,
            flower_noise: &flower_noise,
            temperature: &temperature,
            preliminary_surface: &surface,
            structure_features: &|_, _, _| {},
            inside_structure: &|_, _, _| false,
        };
        let mut world = FeatureWorld::live(origin, context, live);
        let answer = f(&mut world);
        let (placed, entities) = world.placed();
        (answer, placed, entities)
    }

    /// The terrain fill alone: stone, deepslate, ore veins and aquifer fluids, with the
    /// structures' terrain adjustments.
    fn fill(&self, chunk_x: i32, chunk_z: i32) -> (Chunk, Aquifer<'_>) {
        let adjust = match self.scope {
            FeatureScope::All => {
                let _timed = time(Timer::Structures);
                self.with_terrain(|t| self.structures.adjustments(t, chunk_x, chunk_z))
            }
            FeatureScope::Ores => None,
        };
        self.fill_with(chunk_x, chunk_z, adjust.as_ref())
    }

    fn fill_with(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        adjust: Option<&Adjustments>,
    ) -> (Chunk, Aquifer<'_>) {
        let noises = &self.noises;
        let shape = &self.shape;

        let timed = time(Timer::Climate);
        let mut columns = [Column::default(); GRID_XZ * GRID_XZ];
        for (index, column) in columns.iter_mut().enumerate() {
            let (i, k) = ((index / GRID_XZ) as i32, (index % GRID_XZ) as i32);
            *column = noises.climate.column(shape, chunk_x * 4 + i, chunk_z * 4 + k);
        }
        drop(timed);

        let mut grids =
            Grids { density: Box::new([0.0; GRID_LEN]), aux: Box::new([[0.0; GRID_LEN]; 7]) };
        let density =
            DensityNoises { blended: &noises.blended, caves: &noises.caves, ores: &noises.ores };
        let timed = time(Timer::Density);
        widest::<FillDensity, _>((&density, chunk_x, chunk_z, &columns, &mut grids));
        drop(timed);

        let fill = Fill {
            blocks: &self.blocks,
            deep: &noises.deep,
            ore: &noises.ores.positional,
            gap: &noises.ores.gap,
            adjust,
        };
        let _timed = time(Timer::Fill);
        let mut aquifer = Aquifer::new(&noises.aquifers, &noises.climate, shape, chunk_x, chunk_z);
        let mut chunk = Chunk::default();
        widest::<FillTerrain, _>((&fill, chunk_x, chunk_z, &grids, &mut aquifer, &mut chunk));
        (chunk, aquifer)
    }

    fn build(&self, chunk_x: i32, chunk_z: i32, stage: Stage) -> Generated {
        let noises = &self.noises;
        let shape = &self.shape;
        let (mut chunk, mut aquifer) = self.fill(chunk_x, chunk_z);

        let mut random = Mt::new(chunk_seed(chunk_x, chunk_z));
        bedrock_floor(&mut random, self.blocks.bedrock, &mut chunk);

        let timed = time(Timer::Biomes);
        let mut biomes = vec![0; 16 * 16 * HEIGHT];
        let source = BiomeSource {
            climate: &noises.climate,
            shape,
            tree: &self.tree,
            ids: &self.ids,
            seed: self.seed,
        };
        let column = |x: i32, z: i32| {
            self.zoom_columns.get((x >> 3, z >> 3), self.room(ZOOM_CACHE), || source.zoom_column(x, z))
        };
        source.fill_from(chunk_x, chunk_z, &mut biomes, &column);
        drop(timed);

        let timed = time(Timer::Surface);
        self.surfaces.run(
            &noises.climate,
            shape,
            chunk_x,
            chunk_z,
            &biomes,
            &mut chunk,
            &mut random,
        );
        drop(timed);
        if stage == Stage::Carved {
            let _timed = time(Timer::Carvers);
            for carver in &self.carvers {
                carver.carve(
                    self.seed,
                    &self.carve_blocks,
                    &mut chunk,
                    &mut aquifer,
                    chunk_x,
                    chunk_z,
                );
            }
            canyons(self.seed, &self.carve_blocks, &mut chunk, &mut aquifer, chunk_x, chunk_z);
        }
        let water = vec![false; chunk.blocks.len()];
        let entities = (std::mem::take(&mut chunk.ticks).into_iter())
            .map(|position| BlockEntity { position, kind: EntityKind::Spring })
            .collect();
        Generated { chunk, biomes, water, entities, mobs: Vec::new() }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn data() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70")
    }

    #[test]
    fn every_overworld_biome_has_an_id() {
        let ids = load_biome_ids(&data()).unwrap();
        assert_eq!(ids["plains"], 1);
        assert_eq!(ids.len(), 57);
        assert_eq!(ids["ice_caves"], 196);
    }

    /// The ice caves BDS 1.26.70.3 found for seed 236621124415672384 with `execute positioned
    /// <x> 0 <z> run locate biome minecraft:ice_caves`, one per start spot (Helix's
    /// TestIceCavesMatchBDS).
    #[test]
    fn ice_caves_are_where_bds_locates_them() {
        const FOUND: [[i32; 3]; 13] = [
            [-1376, 5, 16],
            [-528, 5, 608],
            [-1968, -11, 32],
            [-224, -11, 1840],
            [-2464, -11, 16],
            [2624, 5, 4800],
            [-6592, 5, -128],
            [3776, 5, -5248],
            [-5312, 5, 2112],
            [7328, 5, -672],
            [-9056, 5, -32],
            [-96, 5, 8160],
            [2656, 5, -11104],
        ];
        let generator = Generator::new(236621124415672384, &data()).unwrap();
        for [x, y, z] in FOUND {
            assert_eq!(generator.biome_at(x, y, z), "ice_caves", "at {x} {y} {z}");
        }
    }

    #[test]
    fn the_same_chunk_generates_the_same_blocks() {
        let generator = Generator::new(42, &data()).unwrap();
        assert_eq!(generator.generate(3, -2).chunk.blocks, generator.generate(3, -2).chunk.blocks);
    }
}

/// BDS keeps biomes for the sub-chunks that hold a block: the sections above a chunk's highest
/// one read its biomes, and a saved chunk marks each of them a copy of the one below (seed
/// 12345's chunk -20 -13 has stored biomes up to y 127, its highest block's section, and above
/// that repeats the forest and stony peaks of y 112 to 127).
fn top_section_biomes(chunk: &Chunk, biomes: &mut [u16], air: u16) {
    const SECTION: usize = 16 * 256;
    let Some(top) = chunk.blocks.iter().rposition(|&b| b != air) else { return };
    let from = top / SECTION * SECTION;
    for start in (from + SECTION..biomes.len()).step_by(SECTION) {
        biomes.copy_within(from..from + SECTION, start);
    }
}
