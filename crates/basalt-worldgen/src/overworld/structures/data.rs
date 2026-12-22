//! The data-driven jigsaw structures (br::worldgen::JigsawStructure), written from Helix's
//! overworld/datajigsaw.go (BDS 1.26.52): trail ruins and abandoned camps from the vanilla
//! worldgen files, and trial chambers, which BDS defines in code (sub_D228C00) with pools built
//! in sub_5092590.
//!
//! - start (sub_D1FF960, sub_D1FE510): the start height, a turn and a start element at the
//!   chunk corner, raised to the surface at its middle when the structure projects to the
//!   height map;
//! - assembly (sub_D21B1E0): Java's JigsawPlacement with Bedrock's random: pieces expanded by
//!   placement priority, each one's jigsaws shuffled and sorted by selection priority, the pool
//!   (not at the last depth) and its fallback each weight-expanded and shuffled, the turns
//!   shuffled, the candidate's jigsaws shuffled and sorted;
//! - terrain: bury grows the terrain up to 6 blocks around every piece where it isn't solid,
//!   beard_thin puts a beard under each piece, and the trial chambers' encapsulation wraps
//!   every piece in ground and beards every junction.
//!
//! The shuffles here are backward Fisher-Yates (j = draw % i for i = n down to 2), unlike the
//! village assembler's.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;

use super::adjust::{Beard, registers};
use super::village::chests_in_chunk;
use super::{Structures, Target, Terrain};
use crate::biome::Block;
use crate::blocks::Registry;
use crate::cache::ChunkCache;
use crate::overworld::feature::FeatureWorld;
use crate::overworld::ore::lookup_block;
use crate::overworld::{MAX_Y, MIN_Y};
use crate::rand::{Java, Mt, Xoroshiro, block_seed};
use crate::structure::convert::{Prop, block_with};
use crate::structure::jigsaw::{BlockRule, CappedRule, Element, Piece, Pool, element_template};
use crate::structure::{
    BlockBox, Jigsaw, intern, jigsaw_step, opposite, population_seed, template_box,
};

/// An assembled structure.
pub(super) struct Assembled {
    pieces: Vec<Arc<Piece>>,
    bounds: BlockBox,
    /// The middle of the start piece, where its biome was checked: what `/locate` points at.
    start: [i32; 3],
    /// Two for each joined pair of pieces, one on each side: x, the owning piece's ground, z.
    junctions: Vec<[i32; 3]>,
}

/// A pool alias bound once per structure (Java's pool_aliases): one group of (alias, target)
/// pairs is picked.
type Alias = Vec<Vec<(String, String)>>;

pub(super) struct DataJigsaw {
    /// As `/place structure` names it, "minecraft:trail_ruins"; empty for a set of several.
    name: String,
    pools: Arc<HashMap<String, Arc<Pool>>>,
    start: String,
    max_depth: usize,
    max_h: i32,
    max_v: i32,
    pad_bottom: i32,
    pad_top: i32,
    min_y: i32,
    max_y: i32,
    project: bool,
    pub(super) bury: bool,
    /// Its pieces are wrapped in ground and its junctions bearded (trial chambers).
    encapsulate: bool,
    beard: bool,
    /// Every one must match.
    biome_tags: Vec<String>,
    /// Instead of the tags.
    biomes: Option<Vec<bool>>,
    spacing: i32,
    separation: i32,
    salt: i32,
    aliases: Vec<Alias>,
    /// Chunks a structure can reach from its start chunk.
    reach: i32,
    /// The structures of a set with several (abandoned camps): the set picks one per start.
    variants: Vec<(DataJigsaw, i32)>,
    starts: ChunkCache<Option<Assembled>>,
}

#[derive(Deserialize)]
struct RawSet {
    #[serde(rename = "minecraft:structure_set")]
    set: RawSetBody,
}

#[derive(Deserialize)]
struct RawSetBody {
    placement: RawPlacement,
    structures: Vec<RawSetEntry>,
}

#[derive(Deserialize)]
struct RawPlacement {
    salt: i32,
    separation: i32,
    spacing: i32,
}

#[derive(Deserialize)]
struct RawSetEntry {
    structure: String,
    weight: i32,
}

#[derive(Deserialize)]
struct RawStructure {
    #[serde(rename = "minecraft:jigsaw")]
    jigsaw: RawJigsaw,
}

#[derive(Deserialize)]
struct RawJigsaw {
    #[serde(default)]
    biome_filters: Vec<RawFilter>,
    #[serde(default)]
    terrain_adaptation: String,
    start_pool: String,
    max_depth: usize,
    max_distance_from_center: RawDistance,
    start_height: RawHeight,
    #[serde(default)]
    dimension_padding: i32,
    #[serde(default)]
    heightmap_projection: String,
}

#[derive(Deserialize)]
struct RawFilter {
    value: String,
}

#[derive(Deserialize)]
struct RawDistance {
    horizontal: i32,
    vertical: i32,
}

#[derive(Deserialize)]
struct RawHeight {
    value: RawAbsolute,
}

#[derive(Deserialize)]
struct RawAbsolute {
    absolute: i32,
}

fn read<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, String> {
    let text = crate::vfs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))
}

/// A processor list's rule processors (random_block_match and block_match inputs) and capped
/// rule processors.
#[derive(Default)]
struct Processors {
    rules: Vec<BlockRule>,
    capped: Vec<CappedRule>,
}

fn load_processors(dir: &Path, registry: &Registry) -> Result<HashMap<String, Processors>, String> {
    let mut out = HashMap::new();
    let Ok(entries) = crate::vfs::read_dir(dir) else { return Ok(out) };
    for entry in entries {
        let path = entry.map_err(|e| e.to_string())?.path();
        let doc: Value = read(&path)?;
        let Some(list) = doc.get("minecraft:processor_list") else { continue };
        let id = list.pointer("/description/identifier").and_then(Value::as_str).unwrap_or("");
        let mut procs = Processors::default();
        let rule = |raw: &Value| -> Option<(String, f32, u16, Option<&'static str>)> {
            let input = raw.get("input_predicate")?;
            let block = input.get("block").and_then(Value::as_str).unwrap_or("").to_string();
            let mut chance = input.get("probability").and_then(Value::as_f64).unwrap_or(0.0) as f32;
            if input.get("predicate_type").and_then(Value::as_str) == Some("minecraft:block_match")
            {
                chance = 1.0;
            }
            let output =
                lookup_block(registry, &Block::deserialize(raw.get("output_state")?).ok()?)?;
            let loot = raw
                .pointer("/block_entity_modifier/loot_table")
                .and_then(Value::as_str)
                .map(intern);
            Some((block, chance, output, loot))
        };
        let processors =
            list.get("processors").and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        for p in processors {
            match p.get("processor_type").and_then(Value::as_str) {
                Some("minecraft:rule") => {
                    for raw in p.get("rules").and_then(Value::as_array).into_iter().flatten() {
                        if let Some((block, chance, output, _)) = rule(raw) {
                            procs.rules.push(BlockRule {
                                block,
                                chance,
                                output,
                                ..BlockRule::default()
                            });
                        }
                    }
                }
                Some("minecraft:capped") => {
                    let limit = p.get("limit").and_then(Value::as_u64).unwrap_or(0) as usize;
                    let rules = p.pointer("/delegate/rules").and_then(Value::as_array);
                    for raw in rules.into_iter().flatten() {
                        if let Some((block, _, output, loot)) = rule(raw) {
                            procs.capped.push(CappedRule { limit, block, output, loot });
                        }
                    }
                }
                _ => {}
            }
        }
        out.insert(id.to_string(), procs);
    }
    Ok(out)
}

/// The template pools of one folder, with the processors they name.
fn load_pools(
    root: &Path,
    dir: &str,
    registry: &Registry,
) -> Result<HashMap<String, Arc<Pool>>, String> {
    let procs = load_processors(&root.join("processors"), registry)?;
    let mut pools = HashMap::new();
    let mut stack = vec![root.join("template_pools").join(dir)];
    let mut files = Vec::new();
    while let Some(dir) = stack.pop() {
        for entry in crate::vfs::read_dir(&dir).map_err(|e| format!("{}: {e}", dir.display()))? {
            let path = entry.map_err(|e| e.to_string())?.path();
            if crate::vfs::is_dir(&path) {
                stack.push(path);
            } else if path.extension().is_some_and(|e| e == "json") {
                files.push(path);
            }
        }
    }
    for path in files {
        let doc: Value = read(&path)?;
        let Some(raw) = doc.get("minecraft:template_pool") else { continue };
        let name = raw
            .pointer("/description/identifier")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();
        let fallback = raw.get("fallback").and_then(Value::as_str).filter(|f| !f.is_empty());
        let mut pool = Pool {
            name: name.clone(),
            fallback: fallback.unwrap_or("minecraft:empty").to_string(),
            entries: Vec::new(),
        };
        for entry in raw.get("elements").and_then(Value::as_array).into_iter().flatten() {
            let e = entry.get("element").unwrap_or(&Value::Null);
            let text = |key: &str| e.get(key).and_then(Value::as_str).unwrap_or("").to_string();
            let location = text("location");
            let mut element =
                Element { id: location.clone(), template: location, ..Element::default() };
            if let Some(p) = procs.get(&text("processors")) {
                (element.rules, element.capped) = (p.rules.clone(), p.capped.clone());
            }
            match text("element_type").as_str() {
                "minecraft:empty_pool_element" => element.template.clear(),
                "minecraft:feature_pool_element" => {
                    element.id = text("feature");
                    element.feature = text("feature");
                    element.template.clear();
                }
                _ => {}
            }
            let weight = entry.get("weight").and_then(Value::as_i64).unwrap_or(0) as i32;
            pool.entries.push((Arc::new(element), weight));
        }
        pools.insert(name, Arc::new(pool));
    }
    Ok(pools)
}

impl DataJigsaw {
    /// Lets go of the starts no chunk near asks for, and its variants'.
    pub(super) fn forget_far(&self, reaching: &dyn Fn((i32, i32)) -> bool) {
        self.starts.retain(reaching);
        self.variants.iter().for_each(|(variant, _)| variant.forget_far(reaching));
    }
}

impl DataJigsaw {
    fn from_structure(
        path: &Path,
        pools: Arc<HashMap<String, Arc<Pool>>>,
    ) -> Result<Self, String> {
        let raw: RawStructure = read(path)?;
        let j = raw.jigsaw;
        let max_h = j.max_distance_from_center.horizontal;
        let stem = path.file_stem().map(|stem| stem.to_string_lossy()).unwrap_or_default();
        Ok(Self {
            name: format!("minecraft:{stem}"),
            pools,
            start: j.start_pool,
            max_depth: j.max_depth,
            max_h,
            max_v: j.max_distance_from_center.vertical,
            pad_bottom: j.dimension_padding,
            pad_top: j.dimension_padding,
            min_y: j.start_height.value.absolute,
            max_y: j.start_height.value.absolute,
            project: !j.heightmap_projection.is_empty(),
            bury: j.terrain_adaptation == "bury",
            encapsulate: false,
            beard: j.terrain_adaptation == "beard_thin",
            biome_tags: j.biome_filters.into_iter().map(|f| f.value).collect(),
            biomes: None,
            spacing: 0,
            separation: 0,
            salt: 0,
            aliases: Vec::new(),
            // The whole structure lies within the free space around the start.
            reach: (max_h + 48) / 16 + 1,
            variants: Vec::new(),
            starts: ChunkCache::default(),
        })
    }

    /// The trail ruins, from the vanilla worldgen files under `root`.
    pub(super) fn trail_ruins(root: &Path, registry: &Registry) -> Result<Self, String> {
        let set: RawSet = read(&root.join("structure_sets/trail_ruins.json"))?;
        let pools = Arc::new(load_pools(root, "trail_ruins", registry)?);
        let mut d =
            Self::from_structure(&root.join("structures/trail_ruins.json"), pools)?;
        let p = set.set.placement;
        (d.spacing, d.separation, d.salt) = (p.spacing, p.separation, p.salt);
        Ok(d)
    }

    /// The abandoned camps: one structure set with a structure per biome group, sharing pools.
    pub(super) fn abandoned_camps(root: &Path, registry: &Registry) -> Result<Self, String> {
        let set: RawSet = read(&root.join("structure_sets/abandoned_camp.json"))?;
        let pools = Arc::new(load_pools(root, "abandoned_camp", registry)?);
        let p = set.set.placement;
        let mut d = Self {
            name: String::new(),
            pools: pools.clone(),
            start: String::new(),
            max_depth: 0,
            max_h: 0,
            max_v: 0,
            pad_bottom: 0,
            pad_top: 0,
            min_y: 0,
            max_y: 0,
            project: false,
            bury: false,
            encapsulate: false,
            beard: false,
            biome_tags: Vec::new(),
            biomes: None,
            spacing: p.spacing,
            separation: p.separation,
            salt: p.salt,
            aliases: Vec::new(),
            reach: 0,
            variants: Vec::new(),
            starts: ChunkCache::default(),
        };
        for e in set.set.structures {
            let name = e.structure.strip_prefix("minecraft:").unwrap_or(&e.structure);
            let v = Self::from_structure(
                &root.join(format!("structures/{name}.json")),
                pools.clone(),
            )?;
            d.reach = d.reach.max(v.reach);
            d.bury |= v.bury;
            d.beard |= v.beard;
            d.variants.push((v, e.weight));
        }
        Ok(d)
    }

    /// The trial chambers, from BDS's code-defined settings (sub_D228C00) and its extracted
    /// pools.
    pub(super) fn trial_chambers(path: &Path, registry: &Registry) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Doc {
            processors: HashMap<String, Vec<DocRule>>,
            pools: Vec<DocPool>,
        }
        #[derive(Deserialize)]
        struct DocRule {
            block: String,
            probability: f32,
            output: String,
            #[serde(default)]
            lit: bool,
        }
        #[derive(Deserialize)]
        struct DocPool {
            name: String,
            #[serde(default)]
            fallback: String,
            elements: Vec<DocElement>,
        }
        #[derive(Deserialize)]
        struct DocElement {
            template: String,
            weight: i32,
            #[serde(default)]
            processors: String,
        }
        let doc: Doc = read(path)?;
        let mut procs: HashMap<String, Vec<BlockRule>> = HashMap::new();
        for (name, list) in doc.processors {
            for r in list {
                let props: &[(&str, Prop)] = if r.lit { &[("lit", Prop::Bool(true))] } else { &[] };
                let output = block_with(registry, &r.output, props).unwrap_or(0);
                procs.entry(name.clone()).or_default().push(BlockRule {
                    block: r.block,
                    chance: r.probability,
                    output,
                    ..BlockRule::default()
                });
            }
        }
        // One element per (template, processor list) pair, which pools naming it share.
        let mut elements: HashMap<(String, String), Arc<Element>> = HashMap::new();
        let mut element = |template: &str, procs_name: &str| {
            let key = (template.to_string(), procs_name.to_string());
            elements
                .entry(key)
                .or_insert_with(|| {
                    let rules = procs.get(procs_name).cloned().unwrap_or_default();
                    Arc::new(Element {
                        id: template.into(),
                        template: template.into(),
                        rules,
                        ..Element::default()
                    })
                })
                .clone()
        };
        let mut pools = HashMap::new();
        for p in doc.pools {
            let entries = p
                .elements
                .iter()
                .map(|e| (element(&e.template, &e.processors), e.weight))
                .collect();
            pools.insert(
                p.name.clone(),
                Arc::new(Pool { name: p.name, fallback: p.fallback, entries }),
            );
        }
        // The pool aliases (sub_D293FC0): the spawner contents, bound once per chamber. Their
        // targets are one-template pools of the same name.
        const SPAWNER: &str = "minecraft:trial_chambers/spawner/";
        let ranged = |kind: &str| {
            vec![
                (format!("{SPAWNER}contents/ranged"), format!("{SPAWNER}ranged/{kind}")),
                (format!("{SPAWNER}contents/slow_ranged"), format!("{SPAWNER}slow_ranged/{kind}")),
            ]
        };
        let contents = |from: &str, to: &str| {
            vec![(format!("{SPAWNER}contents/{from}"), format!("{SPAWNER}{to}"))]
        };
        let aliases: Vec<Alias> = vec![
            vec![ranged("skeleton"), ranged("stray"), ranged("poison_skeleton")],
            vec![
                contents("melee", "melee/zombie"),
                contents("melee", "melee/husk"),
                contents("melee", "melee/spider"),
            ],
            vec![
                contents("small_melee", "small_melee/slime"),
                contents("small_melee", "small_melee/cave_spider"),
                contents("small_melee", "small_melee/silverfish"),
                contents("small_melee", "small_melee/baby_zombie"),
            ],
        ];
        for (_, to) in aliases.iter().flatten().flatten() {
            let template = to.strip_prefix("minecraft:").unwrap_or(to);
            let entries = vec![(element(template, ""), 1)];
            pools.insert(
                to.clone(),
                Arc::new(Pool { name: to.clone(), fallback: "minecraft:empty".into(), entries }),
            );
        }
        // The biomes BDS lists for trial chambers (qword_1C9F310): every Overworld biome of its
        // list but the deep dark, by id.
        const IDS: [usize; 80] = [
            48, 49, 16, 27, 28, 156, 155, 192, 26, 44, 30, 31, 158, 45, 47, 43, 24, 41, 2, 17, 130,
            188, 3, 20, 131, 34, 162, 132, 4, 18, 46, 183, 11, 185, 13, 12, 140, 182, 21, 23, 151,
            22, 149, 10, 42, 187, 191, 186, 32, 33, 37, 165, 39, 167, 38, 166, 14, 15, 0, 193, 1,
            161, 160, 7, 29, 157, 35, 163, 36, 164, 184, 25, 189, 129, 6, 134, 5, 19, 133, 40,
        ];
        let mut biomes = vec![false; IDS.iter().max().map_or(0, |m| m + 1)];
        for id in IDS {
            biomes[id] = true;
        }
        let max_h = 116;
        Ok(Self {
            name: "minecraft:trial_chambers".into(),
            pools: Arc::new(pools),
            start: "minecraft:trial_chambers/chamber/end".into(),
            max_depth: 20,
            max_h,
            max_v: 116,
            pad_bottom: 10,
            pad_top: 10,
            min_y: -40,
            max_y: -20,
            project: false,
            bury: false,
            encapsulate: true,
            beard: false,
            biome_tags: Vec::new(),
            biomes: Some(biomes),
            spacing: 34,
            separation: 12,
            salt: 94_251_327,
            aliases,
            reach: (max_h + 48) / 16 + 1,
            variants: Vec::new(),
            starts: ChunkCache::default(),
        })
    }

    /// The start chunk of a region: a linear spread drawn with Java's random seeded as Java's
    /// setLargeFeatureWithSalt does (sub_D1D2570), x then z.
    fn pick(&self, seed: i64, rx: i32, rz: i32) -> (i32, i32) {
        let mut random = Java::default();
        random.set_seed(
            i64::from(self.salt)
                .wrapping_add(seed)
                .wrapping_add(341_873_128_712i64.wrapping_mul(i64::from(rx)))
                .wrapping_add(132_897_987_541i64.wrapping_mul(i64::from(rz))),
        );
        let n = self.spacing - self.separation;
        let x = rx * self.spacing + random.int_n(n);
        (x, rz * self.spacing + random.int_n(n))
    }
}

/// What an assembly starts from, as JigsawPlacement::addPieces (sub_D7C5DC0) takes it.
struct Opening<'a> {
    pools: &'a HashMap<String, Arc<Pool>>,
    start: &'a str,
    /// The start piece's jigsaw that goes at the start position; empty for none.
    anchor: &'a str,
    max_depth: usize,
    max_h: i32,
    max_v: i32,
    pad_bottom: i32,
    pad_top: i32,
}

impl DataJigsaw {
    fn opening(&self) -> Opening<'_> {
        Opening {
            pools: &self.pools,
            start: &self.start,
            anchor: "",
            max_depth: self.max_depth,
            max_h: self.max_h,
            max_v: self.max_v,
            pad_bottom: self.pad_bottom,
            pad_top: self.pad_top,
        }
    }
}

/// What `/place structure` and `/place jigsaw` build.
#[derive(Debug, Clone, Copy)]
pub enum JigsawStart<'a> {
    /// A data-driven jigsaw structure, its start height drawn and projected unless told not.
    Structure { name: &'a str, ignore_start_height: bool },
    /// A pool's piece put with its jigsaw named `target` at the spot, so many pieces deep.
    Pool { pool: &'a str, target: &'a str, depth: usize },
}

/// Why `/place` built nothing, by the message BDS answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaceFailure {
    InvalidStructure,
    Generation,
    OutOfBounds,
}

/// A chunk and the 12 blocks around it, where a piece registers its terrain adjustment.
fn registering_area(chunk_x: i32, chunk_z: i32) -> BlockBox {
    BlockBox {
        min: [chunk_x * 16 - 12, MIN_Y, chunk_z * 16 - 12],
        max: [chunk_x * 16 + 27, MAX_Y - 1, chunk_z * 16 + 27],
    }
}

/// Seeds a Java random as Java's setLargeFeatureSeed does.
fn large_feature_seed(seed: i64, chunk_x: i32, chunk_z: i32) -> Java {
    let mut random = Java::default();
    random.set_seed(seed);
    let a = (i64::from(random.next(32)) << 32).wrapping_add(i64::from(random.next(32)));
    let b = (i64::from(random.next(32)) << 32).wrapping_add(i64::from(random.next(32)));
    random.set_seed(i64::from(chunk_x).wrapping_mul(a) ^ i64::from(chunk_z).wrapping_mul(b) ^ seed);
    random
}

/// BDS's backward Fisher-Yates shuffle.
fn shuffle_back<T>(items: &mut [T], random: &mut Java) {
    for i in (2..=items.len()).rev() {
        let j = random.int_n(i as i32) as usize;
        items.swap(i - 1, j);
    }
}

/// Free space: inside `inside`, clear of `outside`.
struct Region {
    inside: BlockBox,
    outside: Vec<BlockBox>,
}

impl Region {
    fn fits(&self, b: &BlockBox) -> bool {
        b.inside(&self.inside) && !self.outside.iter().any(|o| b.intersects(o))
    }
}

struct Queued {
    piece: usize,
    region: usize,
    priority: i32,
}

struct Assembly<'a> {
    s: &'a Structures,
    pools: &'a HashMap<String, Arc<Pool>>,
    max_depth: usize,
    random: Java,
    aliases: HashMap<String, String>,
    pieces: Vec<Arc<Piece>>,
    junctions: Vec<[i32; 3]>,
    regions: Vec<Region>,
    queue: Vec<Queued>,
}

impl Assembly<'_> {
    fn pool(&self, name: &str) -> Option<Arc<Pool>> {
        let name = self.aliases.get(name).map_or(name, String::as_str);
        if name == "minecraft:empty" {
            return Some(Arc::new(Pool {
                name: name.into(),
                fallback: name.into(),
                entries: Vec::new(),
            }));
        }
        self.pools.get(name).cloned()
    }

    /// A piece's jigsaws shuffled, then sorted by selection priority, highest first
    /// (sub_D1EEED0).
    fn sorted_jigsaws(&mut self, piece: &Piece) -> Vec<Jigsaw> {
        let mut jigsaws = piece.placed_jigsaws();
        shuffle_back(&mut jigsaws, &mut self.random);
        jigsaws.sort_by_key(|j| std::cmp::Reverse(j.selection_priority));
        jigsaws
    }

    /// Tries every jigsaw of a placed piece.
    fn children(&mut self, q: Queued) {
        let parent = self.pieces[q.piece].clone();
        let mut inner = None;
        for j in self.sorted_jigsaws(&parent) {
            let Some(pool) = self.pool(&j.pool).filter(|p| !p.entries.is_empty()) else { continue };
            let Some(fallback) = self.pool(&pool.fallback) else { continue };
            let step = jigsaw_step(&j.facing);
            let target = [j.pos[0] + step[0], j.pos[1] + step[1], j.pos[2] + step[2]];
            let region = if parent.bounds.contains(target) {
                *inner.get_or_insert_with(|| {
                    self.regions.push(Region { inside: parent.bounds, outside: Vec::new() });
                    self.regions.len() - 1
                })
            } else {
                q.region
            };
            let mut candidates = Vec::new();
            if parent.depth != self.max_depth {
                candidates = pool.expanded();
                shuffle_back(&mut candidates, &mut self.random);
            }
            let mut fallbacks = fallback.expanded();
            shuffle_back(&mut fallbacks, &mut self.random);
            candidates.extend(fallbacks);
            self.fit(&parent, &j, target, region, &candidates);
        }
    }

    /// Attaches the first candidate that fits jigsaw `j`.
    fn fit(
        &mut self,
        parent: &Piece,
        j: &Jigsaw,
        target: [i32; 3],
        region: usize,
        candidates: &[Arc<Element>],
    ) {
        let want = opposite(&j.facing);
        for element in candidates {
            if element.is_empty() {
                return;
            }
            let mut rotations = [0u8, 1, 2, 3];
            shuffle_back(&mut rotations, &mut self.random);
            // An element whose template doesn't exist (BDS's trial chamber decor names
            // decor/EMPTY_pot) has no jigsaws in any turn: its turns are drawn and the next
            // element tried.
            let Some(template) = element_template(&self.s.templates, element) else { continue };
            for rotation in rotations {
                let mut joints = template.joints(rotation);
                shuffle_back(&mut joints, &mut self.random);
                joints.sort_by_key(|cj| std::cmp::Reverse(cj.jigsaw.selection_priority));
                for cj in joints {
                    if cj.facing != want
                        || cj.jigsaw.name != j.target
                        || j.aligned && cj.top != j.top
                    {
                        continue;
                    }
                    let pos = [target[0] - cj.pos[0], target[1] - cj.pos[1], target[2] - cj.pos[2]];
                    let bounds = template_box(template.template.size, pos, rotation);
                    if !self.regions[region].fits(&bounds) {
                        continue;
                    }
                    self.regions[region].outside.push(bounds);
                    let mut candidate =
                        Piece::new(element.clone(), template.clone(), [0; 3], rotation);
                    candidate.pos = pos;
                    candidate.bounds = bounds;
                    candidate.depth = parent.depth + 1;
                    // The joining jigsaw's height in the piece is its ground, as for villages:
                    // seed 12345's trail ruins at chunk -99 3 sit as deep as BDS's.
                    candidate.ground = cj.pos[1];
                    let parent_ground = parent.bounds.min[1] + parent.ground;
                    if !parent.element.terrain_matching && !element.terrain_matching {
                        // Two rigid pieces share one ground: the child keeps its parent's.
                        candidate.ground = parent_ground - bounds.min[1];
                    }
                    // A junction on each side of the join: the parent's at the target block,
                    // the child's at the parent's jigsaw.
                    self.junctions.push([target[0], parent_ground, target[2]]);
                    self.junctions.push([j.pos[0], bounds.min[1] + candidate.ground, j.pos[2]]);
                    let depth = candidate.depth;
                    self.pieces.push(Arc::new(candidate));
                    if depth <= self.max_depth {
                        let piece = self.pieces.len() - 1;
                        self.queue.push(Queued { piece, region, priority: j.placement_priority });
                    }
                    return;
                }
            }
        }
    }
}

impl Structures {
    /// The structure of a definition starting in a chunk, assembled once.
    fn data_jigsaw_at(
        &self,
        t: &Terrain<'_>,
        d: &DataJigsaw,
        chunk_x: i32,
        chunk_z: i32,
    ) -> Arc<Option<Assembled>> {
        d.starts.get((chunk_x, chunk_z), super::START_CACHE, || {
            self.assemble_data_jigsaw(t, d, chunk_x, chunk_z)
        })
    }

    fn assemble_data_jigsaw(
        &self,
        t: &Terrain<'_>,
        d: &DataJigsaw,
        chunk_x: i32,
        chunk_z: i32,
    ) -> Option<Assembled> {
        if d.variants.is_empty() {
            return self.assemble_one(t, d, chunk_x, chunk_z);
        }
        // A set of several structures draws one by weight and tries it; one that fails drops out
        // and the draw repeats (the structure set loop of BDS's createStructures). BDS 1.26.60's
        // camps of seed 12345 where two or three variants pass (chunks -368 -74, -310 -73 and
        // -363 244) have the tents this picks.
        let mut random = large_feature_seed(self.seed, chunk_x, chunk_z);
        let mut variants: Vec<&(DataJigsaw, i32)> = d.variants.iter().collect();
        let mut total: i32 = variants.iter().map(|v| v.1).sum();
        while !variants.is_empty() && total > 0 {
            let mut n = random.int_n(total);
            let mut i = 0;
            while i < variants.len() - 1 {
                n -= variants[i].1;
                if n < 0 {
                    break;
                }
                i += 1;
            }
            if let Some(s) = self.assemble_one(t, &variants[i].0, chunk_x, chunk_z) {
                return Some(s);
            }
            total -= variants[i].1;
            variants.remove(i);
        }
        None
    }

    fn assemble_one(
        &self,
        t: &Terrain<'_>,
        d: &DataJigsaw,
        chunk_x: i32,
        chunk_z: i32,
    ) -> Option<Assembled> {
        let mut random = large_feature_seed(self.seed, chunk_x, chunk_z);
        let mut y = d.min_y;
        if d.max_y > d.min_y {
            y += random.int_n(d.max_y - d.min_y + 1);
        }
        let pos = [chunk_x * 16, y, chunk_z * 16];
        let mut plain = |x, z| (t.plain_height)(x, z);
        let project = d.project.then_some(&mut plain as &mut dyn FnMut(i32, i32) -> i32);
        let mut start = [0; 3];
        let assembled = self.open(&d.opening(), random, pos, project, &mut |mx, y, mz| {
            start = [mx, y, mz];
            // The biome is checked at the start position.
            let biome = t.biome_at(mx, y, mz);
            if !d.biome_tags.iter().all(|tag| self.biome_has(biome, tag)) {
                return None;
            }
            if let Some(biomes) = &d.biomes
                && !biomes.get(usize::from(biome)).copied().unwrap_or(false)
            {
                return None;
            }
            Some(self.bind_aliases(d, [chunk_x * 16, y, chunk_z * 16]))
        });
        assembled.map(|a| Assembled { start, ..a })
    }

    /// The pool aliases of a structure starting at `at`, bound with Java's legacy positional
    /// random (sub_D23EC10): Random(world seed) forked with one nextLong, then at the start.
    fn bind_aliases(&self, d: &DataJigsaw, [x, y, z]: [i32; 3]) -> HashMap<String, String> {
        let mut aliases = HashMap::new();
        if d.aliases.is_empty() {
            return aliases;
        }
        let mut alias = self.positional(x, y, z);
        for groups in &d.aliases {
            for (from, to) in &groups[alias.int_n(groups.len() as i32) as usize] {
                aliases.insert(from.clone(), to.clone());
            }
        }
        aliases
    }

    /// Java's legacy positional random of the world seed, at a block.
    fn positional(&self, x: i32, y: i32, z: i32) -> Java {
        let mut world = Java::default();
        world.set_seed(self.seed);
        let fork = (i64::from(world.next(32)) << 32).wrapping_add(i64::from(world.next(32)));
        let mut random = Java::default();
        random.set_seed(block_seed(x, y, z) ^ fork);
        random
    }

    /// JigsawPlacement::addPieces (sub_D7C5DC0): a turn and a start element drawn, the start
    /// put at `pos` (by its anchor jigsaw when there is one, else with its ground at y, raised
    /// by `project`'s height at its middle), then the pieces grown. `admit` sees the start's
    /// middle and height and answers the pool aliases, or refuses the start.
    fn open(
        &self,
        o: &Opening<'_>,
        mut random: Java,
        pos: [i32; 3],
        project: Option<&mut dyn FnMut(i32, i32) -> i32>,
        admit: &mut dyn FnMut(i32, i32, i32) -> Option<HashMap<String, String>>,
    ) -> Option<Assembled> {
        let rotation = random.int_n(4) as u8;
        let list = o.pools.get(o.start)?.expanded();
        if list.is_empty() {
            return None;
        }
        let element = list[random.int_n(list.len() as i32) as usize].clone();
        let template = self.templates.get(&element.template)?;
        let mut piece = Piece::new(element, template.clone(), pos, rotation);
        piece.ground = 1;
        piece.bounds = template_box(template.template.size, pos, rotation);
        let mut y = pos[1];
        if o.anchor.is_empty() {
            let b = piece.bounds;
            let (mx, mz) = (
                b.min[0] + ((b.max[0] - b.min[0] + 1) >> 1),
                b.min[2] + ((b.max[2] - b.min[2] + 1) >> 1),
            );
            if let Some(height) = project {
                y += height(mx, mz);
            }
            // The piece's ground, one above its bottom, goes to y.
            let dy = y - 1 - piece.bounds.min[1];
            piece.pos[1] += dy;
            piece.bounds = piece.bounds.raise(dy);
        } else {
            let mut joints = template.joints(rotation);
            shuffle_back(&mut joints, &mut random);
            let anchor = joints.iter().find(|j| j.jigsaw.name == o.anchor)?;
            let shift = [0, 1, 2].map(|i| anchor.pos[i]);
            piece.pos = [pos[0] - shift[0], pos[1] - shift[1], pos[2] - shift[2]];
            piece.bounds = template_box(template.template.size, piece.pos, rotation);
            piece.ground = shift[1];
        }
        if piece.bounds.min[1] < MIN_Y + o.pad_bottom || piece.bounds.max[1] > MAX_Y - 1 - o.pad_top
        {
            return None;
        }
        let b = piece.bounds;
        let (mx, mz) = (
            b.min[0] + ((b.max[0] - b.min[0] + 1) >> 1),
            b.min[2] + ((b.max[2] - b.min[2] + 1) >> 1),
        );
        let aliases = admit(mx, y, mz)?;
        let root = Region {
            inside: BlockBox {
                min: [mx - o.max_h, (y - o.max_v).max(MIN_Y + o.pad_bottom), mz - o.max_h],
                max: [mx + o.max_h, (y + o.max_v).min(MAX_Y - 1 - o.pad_top), mz + o.max_h],
            },
            outside: vec![piece.bounds],
        };
        let mut a = Assembly {
            s: self,
            pools: o.pools,
            max_depth: o.max_depth,
            random,
            aliases,
            pieces: vec![Arc::new(piece)],
            junctions: Vec::new(),
            regions: vec![root],
            queue: vec![Queued { piece: 0, region: 0, priority: 0 }],
        };
        while !a.queue.is_empty() {
            // The highest placement priority first, in insertion order.
            let mut best = 0;
            for (i, q) in a.queue.iter().enumerate() {
                if q.priority > a.queue[best].priority {
                    best = i;
                }
            }
            let q = a.queue.remove(best);
            a.children(q);
        }
        let first = a.pieces[0].bounds;
        let bounds = a.pieces.iter().skip(1).fold(first, |b, p| b.union(&p.bounds));
        Some(Assembled { pieces: a.pieces, bounds, start: [0; 3], junctions: a.junctions })
    }

    /// The data-driven definitions by name, sets of several by their members.
    fn data_jigsaw_by_name(&self, name: &str) -> Option<&DataJigsaw> {
        self.data_jigsaws.iter().flat_map(|d| std::iter::once(d).chain(d.variants.iter().map(|v| &v.0))).find(|d| d.name == name)
    }

    /// `/place`'s assembly at a block (PlaceCommand, 0xA08EBA0 and 0xA08F800): the world
    /// seed's legacy positional random at the spot (a copy of it before any start height is
    /// drawn assembles), no biome test and no terrain adaptation. A structure takes its start
    /// height and projection unless `ignore_start_height`; a pool starts at its anchor jigsaw
    /// within 128 blocks across and the whole world's height. `height` is the live world's.
    pub(crate) fn assemble_at(
        &self,
        start: JigsawStart<'_>,
        pos: [i32; 3],
        height: &mut dyn FnMut(i32, i32) -> i32,
    ) -> Result<Vec<Arc<Piece>>, PlaceFailure> {
        let [x, y, z] = pos;
        let random = self.positional(x, y, z);
        let assembled = match start {
            JigsawStart::Structure { name, ignore_start_height } => {
                let d = self.data_jigsaw_by_name(name).ok_or(PlaceFailure::InvalidStructure)?;
                let mut y = y;
                let mut project = None;
                if !ignore_start_height {
                    y = d.min_y;
                    if d.max_y > d.min_y {
                        y += random.clone().int_n(d.max_y - d.min_y + 1);
                    }
                    project = d.project.then_some(height);
                }
                let aliases = self.bind_aliases(d, [x, y, z]);
                let mut aliases = Some(aliases);
                self.open(&d.opening(), random, [x, y, z], project, &mut |_, _, _| aliases.take())
            }
            JigsawStart::Pool { pool, target, depth } => {
                let pools = self.data_jigsaws.iter().find(|d| d.pools.contains_key(pool));
                let Some(pools) = pools.map(|d| &d.pools) else {
                    return Err(PlaceFailure::Generation);
                };
                let opening = Opening {
                    pools,
                    start: pool,
                    anchor: target,
                    max_depth: depth,
                    max_h: 128,
                    max_v: i32::MAX / 2,
                    pad_bottom: 0,
                    pad_top: 0,
                };
                self.open(&opening, random, pos, None, &mut |_, _, _| Some(HashMap::new()))
            }
        };
        let pieces = assembled.ok_or(PlaceFailure::Generation)?.pieces;
        if !pieces.iter().any(|p| p.bounds.min[1] >= MIN_Y && p.bounds.max[1] <= MAX_Y - 1) {
            return Err(PlaceFailure::OutOfBounds);
        }
        Ok(pieces)
    }

    /// Calls `f` with the structures of a definition starting within its reach of a chunk.
    fn data_jigsaws_near(
        &self,
        t: &Terrain<'_>,
        d: &DataJigsaw,
        chunk_x: i32,
        chunk_z: i32,
        mut f: impl FnMut(&Assembled),
    ) {
        let r = d.reach;
        let (rx0, rz0) = (
            crate::structure::region(chunk_x - r, d.spacing),
            crate::structure::region(chunk_z - r, d.spacing),
        );
        let (rx1, rz1) = (
            crate::structure::region(chunk_x + r, d.spacing),
            crate::structure::region(chunk_z + r, d.spacing),
        );
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = d.pick(self.seed, rx, rz);
                if (sx - chunk_x).abs() > r || (sz - chunk_z).abs() > r {
                    continue;
                }
                if let Some(s) = self.data_jigsaw_at(t, d, sx, sz).as_ref() {
                    f(s);
                }
            }
        }
    }

    /// Writes the pieces of data-driven structures that reach a chunk.
    pub(super) fn place_data_jigsaws(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let mut loot = Xoroshiro::for_chunk(self.seed, chunk_x, chunk_z);
        for d in &self.data_jigsaws {
            self.data_jigsaws_near(t, d, chunk_x, chunk_z, |s| {
                if !s.bounds.intersects(&chunk) {
                    return;
                }
                for piece in s.pieces.iter().filter(|p| p.bounds.intersects(&chunk)) {
                    self.place_piece(target, piece, chunk, None, Some(&mut loot));
                }
            });
        }
    }

    /// The beards of beard_thin structures near a chunk: each piece's own box, not widened as a
    /// village's is, with its ground one above its bottom (BDS's classic list, sub_D1F06A0).
    pub(super) fn data_jigsaw_beards(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        out: &mut Vec<Beard>,
    ) {
        for d in self.data_jigsaws.iter().filter(|d| d.beard) {
            self.data_jigsaws_near(t, d, chunk_x, chunk_z, |s| {
                for p in s.pieces.iter().filter(|p| p.element.feature.is_empty()) {
                    if registers(&p.bounds, chunk_x, chunk_z) {
                        let b = p.bounds;
                        out.push(Beard {
                            min: [b.min[0], b.min[2]],
                            max: [b.max[0], b.max[2]],
                            ground: b.min[1] + 1,
                        });
                    }
                }
            });
        }
    }

    /// The piece boxes of buried structures near a chunk, for the terrain fill.
    pub(super) fn bury_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        out: &mut Vec<BlockBox>,
    ) {
        // Pieces register within 12 blocks of the chunk, as the city's beards do.
        let area = registering_area(chunk_x, chunk_z);
        for d in self.data_jigsaws.iter().filter(|d| d.bury) {
            self.data_jigsaws_near(t, d, chunk_x, chunk_z, |s| {
                if s.bounds.intersects(&area) {
                    out.extend(
                        s.pieces.iter().filter(|p| p.bounds.intersects(&area)).map(|p| p.bounds),
                    );
                }
            });
        }
    }

    /// The piece boxes and junctions of encapsulated structures near a chunk, for the terrain
    /// fill.
    pub(super) fn capsules(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        boxes: &mut Vec<BlockBox>,
        junctions: &mut Vec<[i32; 3]>,
    ) {
        let area = registering_area(chunk_x, chunk_z);
        for d in self.data_jigsaws.iter().filter(|d| d.encapsulate) {
            self.data_jigsaws_near(t, d, chunk_x, chunk_z, |s| {
                if !s.bounds.intersects(&area) {
                    return;
                }
                boxes.extend(
                    s.pieces.iter().filter(|p| p.bounds.intersects(&area)).map(|p| p.bounds),
                );
                junctions.extend(s.junctions.iter().filter(|j| area.contains(**j)));
            });
        }
    }

    /// The boxes of the data-driven structures reaching a chunk.
    pub(super) fn data_jigsaw_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        self.data_jigsaw_named(t, chunk_x, chunk_z, &mut |_, b| f(b));
    }

    /// The spacing in chunks of the data-driven structure at a place in the list.
    pub(super) fn data_jigsaw_spacing(&self, index: usize) -> i32 {
        self.data_jigsaws[index].spacing
    }

    /// Where `/locate` points for the data-driven structure at a place in the list starting in
    /// a placement region: the middle of its start piece.
    pub(super) fn data_jigsaw_start(&self, t: &Terrain<'_>, index: usize, rx: i32, rz: i32) -> Option<[i32; 3]> {
        let d = &self.data_jigsaws[index];
        let (sx, sz) = d.pick(self.seed, rx, rz);
        self.data_jigsaw_at(t, d, sx, sz).as_ref().as_ref().map(|s| s.start)
    }

    /// [`Self::data_jigsaw_boxes`] with each one's place in the list: trail ruins, trial
    /// chambers, abandoned camps.
    pub(super) fn data_jigsaw_named(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(usize, &BlockBox),
    ) {
        for (index, d) in self.data_jigsaws.iter().enumerate() {
            self.data_jigsaws_near(t, d, chunk_x, chunk_z, |s| f(index, &s.bounds));
        }
    }

    /// The features of the structures' feature pieces standing in an origin chunk, as an
    /// abandoned camp's trees, with the chunk's population random. Their leaves may fill a
    /// template's air, as BDS's do.
    pub(super) fn data_jigsaw_features(
        &self,
        t: &Terrain<'_>,
        w: &mut FeatureWorld<'_>,
        ox: i32,
        oz: i32,
    ) {
        let population = population_seed(self.seed, ox, oz);
        let mut random = None;
        for d in &self.data_jigsaws {
            self.data_jigsaws_near(t, d, ox, oz, |s| {
                for piece in &s.pieces {
                    if piece.element.feature.is_empty() {
                        // A template piece draws one number per chest it places in this chunk,
                        // for the chest's loot seed (LegacyStructureTemplate::placeInWorld).
                        let chests = chests_in_chunk(piece, ox, oz);
                        if chests > 0 {
                            let r = random.get_or_insert_with(|| Mt::new(population));
                            for _ in 0..chests {
                                r.next_u32();
                            }
                        }
                        continue;
                    }
                    if piece.pos[0] >> 4 != ox || piece.pos[2] >> 4 != oz {
                        continue;
                    }
                    let Some(feature) = w.feature(&piece.element.feature) else { continue };
                    let r = random.get_or_insert_with(|| Mt::new(population));
                    feature.place(w, piece.pos[0], piece.pos[1], piece.pos[2], r);
                }
            });
        }
    }
}
