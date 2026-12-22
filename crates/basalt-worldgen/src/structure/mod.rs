//! Structure templates and the geometry structures share: loading `.nbt` and `.mcstructure`
//! templates, converting their Java block states, boxes, turns and mirrors, placement grids, and
//! the ruined portal, which the Overworld and the Nether build alike. Written from Helix's
//! worldgen/structure.

pub mod assemble;
pub mod convert;
pub mod house;
pub mod jigsaw;
pub mod nbt;
pub mod portal;
pub mod stairs;
pub mod template;

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use basalt_protocol::Tag;

use convert::{Converted, NEWER_TRAPDOORS, convert_java_state, mirror_state_props, rotate_props};
use template::{McStructure, Template};

use crate::blocks::Registry;
use crate::rand::Mt;

/// The horizontal facings clockwise, north first.
pub const HORIZONTAL: [&str; 4] = ["north", "east", "south", "west"];

/// An inclusive box of blocks.
/// The structure a spawn area belongs to, numbered as BDS numbers it: boxes some structures
/// leave in the chunks they cover, where the server keeps spawning their own mobs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SpawnArea {
    Fortress = 1,
    SwampHut = 2,
    Monument = 3,
    Outpost = 5,
}

/// Adds the part of `b` in `chunk` to a chunk's spawn areas, if they meet.
pub fn push_area(out: &mut Vec<(SpawnArea, BlockBox)>, chunk: &BlockBox, b: &BlockBox, kind: SpawnArea) {
    if !chunk.intersects(b) {
        return;
    }
    let min = std::array::from_fn(|n| chunk.min[n].max(b.min[n]));
    let max = std::array::from_fn(|n| chunk.max[n].min(b.max[n]));
    out.push((kind, BlockBox { min, max }));
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockBox {
    pub min: [i32; 3],
    pub max: [i32; 3],
}

impl BlockBox {
    /// The box between two corners, in any order.
    pub fn new(a: [i32; 3], b: [i32; 3]) -> Self {
        Self { min: [0, 1, 2].map(|i| a[i].min(b[i])), max: [0, 1, 2].map(|i| a[i].max(b[i])) }
    }

    /// A chunk column, from `min_y` up to and including `max_y`.
    pub fn chunk(chunk_x: i32, chunk_z: i32, min_y: i32, max_y: i32) -> Self {
        let (x, z) = (chunk_x * 16, chunk_z * 16);
        Self { min: [x, min_y, z], max: [x + 15, max_y, z + 15] }
    }

    pub fn contains(&self, p: [i32; 3]) -> bool {
        (0..3).all(|i| p[i] >= self.min[i] && p[i] <= self.max[i])
    }

    pub fn intersects(&self, other: &Self) -> bool {
        (0..3).all(|i| self.min[i] <= other.max[i] && self.max[i] >= other.min[i])
    }

    /// Whether this box lies wholly inside `other`.
    pub fn inside(&self, other: &Self) -> bool {
        (0..3).all(|i| self.min[i] >= other.min[i] && self.max[i] <= other.max[i])
    }

    pub fn raise(&self, dy: i32) -> Self {
        Self {
            min: [self.min[0], self.min[1] + dy, self.min[2]],
            max: [self.max[0], self.max[1] + dy, self.max[2]],
        }
    }

    /// The smallest box holding both.
    pub fn union(&self, other: &Self) -> Self {
        Self::new(
            [0, 1, 2].map(|i| self.min[i].min(other.min[i])),
            [0, 1, 2].map(|i| self.max[i].max(other.max[i])),
        )
    }
}

/// A template mirror, numbered as BDS's placement settings. A template is mirrored about its
/// origin before it is turned.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mirror {
    None,
    /// Flips z (Java's LEFT_RIGHT).
    Z,
    /// Flips x (Java's FRONT_BACK).
    X,
}

/// Turns a template position `rotation` quarter turns clockwise about the template origin
/// (Java's CLOCKWISE_90: x, z to -z, x).
pub fn rotate_pos([x, y, z]: [i32; 3], rotation: u8) -> [i32; 3] {
    match rotation & 3 {
        1 => [-z, y, x],
        2 => [-x, y, -z],
        3 => [z, y, -x],
        _ => [x, y, z],
    }
}

pub fn mirror_pos([x, y, z]: [i32; 3], mirror: Mirror) -> [i32; 3] {
    match mirror {
        Mirror::None => [x, y, z],
        Mirror::Z => [x, y, -z],
        Mirror::X => [-x, y, z],
    }
}

/// Turns a horizontal facing `rotation` quarter turns clockwise. Other facings stay.
pub fn rotate_facing(facing: &str, rotation: u8) -> &str {
    match HORIZONTAL.iter().position(|h| *h == facing) {
        Some(i) => HORIZONTAL[(i + usize::from(rotation)) & 3],
        None => facing,
    }
}

pub fn opposite(facing: &str) -> &str {
    match facing {
        "up" => "down",
        "down" => "up",
        _ => rotate_facing(facing, 2),
    }
}

/// The step a jigsaw facing points along.
pub fn jigsaw_step(facing: &str) -> [i32; 3] {
    match facing {
        "north" => [0, 0, -1],
        "south" => [0, 0, 1],
        "west" => [-1, 0, 0],
        "east" => [1, 0, 0],
        "up" => [0, 1, 0],
        "down" => [0, -1, 0],
        _ => [0, 0, 0],
    }
}

/// The box of a template placed at `pos` with a turn: the size turned, laid out from `pos` by
/// the turn (BDS's piece box, sub_D2379D0). A size of 0 gives an empty box one block past `pos`.
pub fn template_box(size: [i32; 3], pos: [i32; 3], rotation: u8) -> BlockBox {
    let [mut sx, sy, mut sz] = size;
    if rotation & 1 == 1 {
        (sx, sz) = (sz, sx);
    }
    let [x, y, z] = pos;
    let (mut x0, mut x1, mut z0, mut z1) = (x, x + sx - 1, z, z + sz - 1);
    match rotation & 3 {
        1 => (x0, x1) = (x + 1 - sx, x),
        2 => (x0, x1, z0, z1) = (x + 1 - sx, x, z + 1 - sz, z),
        3 => (z0, z1) = (z + 1 - sz, z),
        _ => {}
    }
    BlockBox { min: [x0, y, z0], max: [x1, y + sy - 1, z1] }
}

/// The placement region of a chunk coordinate on a grid of `spacing` chunks.
pub fn region(chunk: i32, spacing: i32) -> i32 {
    chunk.div_euclid(spacing)
}

/// The Mersenne Twister seed of placement region (rx, rz) of a structure with a salt
/// (StructureFeature::setRandomSeedFor).
pub fn region_seed(seed: i64, salt: i32, rx: i32, rz: i32) -> u32 {
    (seed as u32)
        .wrapping_add(salt as u32)
        .wrapping_sub(245_998_635u32.wrapping_mul(rz as u32))
        .wrapping_sub(1_724_254_968u32.wrapping_mul(rx as u32))
}

/// A structure kind's placement grid: one start per `spacing` x `spacing` chunk region, at
/// least `separation` chunks from the region's far edges, drawn from a random salted with
/// `salt`.
#[derive(Debug, Clone, Copy)]
pub struct Grid {
    pub spacing: i32,
    pub separation: i32,
    pub salt: i32,
}

impl Grid {
    fn random(&self, seed: i64, rx: i32, rz: i32) -> Mt {
        Mt::new(region_seed(seed, self.salt, rx, rz))
    }

    /// The start chunk of a region with one draw per axis.
    pub fn linear(&self, seed: i64, rx: i32, rz: i32) -> (i32, i32) {
        let mut random = self.random(seed, rx, rz);
        let n = self.spacing - self.separation;
        let x = rx * self.spacing + random.int_n(n);
        (x, rz * self.spacing + random.int_n(n))
    }

    /// The region's random after the triangular spread's four draws, which BDS hands on to the
    /// structure's start.
    pub fn triangular_random(&self, seed: i64, rx: i32, rz: i32) -> Mt {
        let mut random = self.random(seed, rx, rz);
        for _ in 0..4 {
            random.int_n(self.spacing - self.separation);
        }
        random
    }

    /// The start chunk of a region with two draws averaged per axis.
    pub fn triangular(&self, seed: i64, rx: i32, rz: i32) -> (i32, i32) {
        let mut random = self.random(seed, rx, rz);
        let n = self.spacing - self.separation;
        let a = random.int_n(n);
        let x = rx * self.spacing + (a + random.int_n(n)) / 2;
        let b = random.int_n(n);
        (x, rz * self.spacing + (b + random.int_n(n)) / 2)
    }

    pub fn region(&self, chunk_x: i32, chunk_z: i32) -> (i32, i32) {
        (region(chunk_x, self.spacing), region(chunk_z, self.spacing))
    }
}

/// BDS's population seed of a chunk, which also seeds every structure piece's random.
pub fn population_seed(seed: i64, chunk_x: i32, chunk_z: i32) -> u32 {
    crate::overworld::feature::population_seed(seed, chunk_x, chunk_z)
}

/// Mixes the world seed and a block position into a container's loot seed, for templates
/// whose chests name a loot table (Helix's PositionSeed: odd 64-bit multipliers per axis, then
/// a SplitMix64-style finish).
pub fn loot_seed(seed: i64, [x, y, z]: [i32; 3]) -> u32 {
    let mut h = (seed as u64)
        ^ u64::from(x as u32).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ u64::from(y as u32).wrapping_mul(0xC2B2_AE3D_27D4_EB4F)
        ^ u64::from(z as u32).wrapping_mul(0x1656_67B1_9E37_79F9);
    h ^= h >> 31;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    h as u32
}

/// Shuffles in place the way BDS does: for i = 1..n-1, j = draw % (i + 1), swap.
pub fn shuffle<T>(items: &mut [T], random: &mut Mt) {
    for i in 1..items.len() {
        let j = (random.next_u32() % (i as u32 + 1)) as usize;
        items.swap(i, j);
    }
}

/// A `'static` copy of a loot table path, kept once however often it is asked for.
pub fn intern(text: &str) -> &'static str {
    static TABLES: OnceLock<Mutex<HashSet<&'static str>>> = OnceLock::new();
    let mut tables = TABLES.get_or_init(Default::default).lock().unwrap_or_else(|p| p.into_inner());
    if let Some(&kept) = tables.get(text) {
        return kept;
    }
    let kept: &'static str = Box::leak(text.to_owned().into_boxed_str());
    tables.insert(kept);
    kept
}

/// A mob a structure places, for the server to spawn when the chunk is first made: worldgen
/// itself makes no entities.
#[derive(Debug, Clone, PartialEq)]
pub struct MobSpawn {
    /// Its feet.
    pub pos: [f64; 3],
    /// The entity type, as "minecraft:villager_v2".
    pub identifier: String,
    /// The spawn event that picks its component groups; empty for the definition's default.
    pub event: String,
    /// What placed it ("jigsaw", "structure", "template").
    pub source: &'static str,
    /// Its yaw and pitch in degrees.
    pub rotation: [f32; 2],
    /// The saved entity a template brings, which BDS loads as it is (a bastion's piglins).
    pub nbt: Option<Tag>,
}

impl MobSpawn {
    /// A mob at a block: BDS spawns it at the block's corner, unturned, and marks it persistent
    /// (the pieces' postProcessMobsAt, 1.26.60 sub_53704F0).
    pub fn at([x, y, z]: [i32; 3], identifier: &str, event: &str, source: &'static str) -> Self {
        let pos = [f64::from(x), f64::from(y), f64::from(z)];
        let (identifier, event) = (identifier.to_string(), event.to_string());
        Self { pos, identifier, event, source, rotation: [0.0; 2], nbt: None }
    }

    /// The mob a jigsaw data marker names, read as BDS does (1.26.60 sub_D80D140):
    /// "namespace:id[:event]", split on the first colon and then the next. A name with no colon
    /// has no namespace.
    pub fn from_marker(metadata: &str, pos: [i32; 3], source: &'static str) -> Option<Self> {
        if metadata.is_empty() {
            return None;
        }
        let Some((namespace, rest)) = metadata.split_once(':') else {
            return Some(Self::at(pos, metadata, "", source));
        };
        let (id, event) = rest.split_once(':').unwrap_or((rest, ""));
        Some(Self::at(pos, &format!("{namespace}:{id}"), event, source))
    }
}

/// A jigsaw block of a template, with its joint settings.
#[derive(Debug, Clone, Default)]
pub struct Jigsaw {
    pub pos: [i32; 3],
    pub facing: String,
    /// The front_top orientation's top, for aligned joints.
    pub top: String,
    pub aligned: bool,
    pub selection_priority: i32,
    pub placement_priority: i32,
    pub name: String,
    pub target: String,
    pub attachment: String,
    pub pool: String,
    pub final_state: String,
}

/// The palettes a template caches: every turn, plain and with each mirror.
const PALETTES: usize = 12;

/// A template ready to place: its blocks, its jigsaws, and its palette converted to Bedrock
/// states once per turn and mirror.
pub struct Prepared {
    pub template: Template,
    pub jigsaws: Vec<Jigsaw>,
    palettes: [OnceLock<Vec<Option<Converted>>>; PALETTES],
}

/// A template's jigsaw turned with a candidate piece at the origin, borrowed rather than copied:
/// what the assemblers match a candidate by.
pub struct Joint<'a> {
    pub jigsaw: &'a Jigsaw,
    pub pos: [i32; 3],
    pub facing: &'a str,
    pub top: &'a str,
}

impl Prepared {
    /// The jigsaws of the template turned `rotation` quarter turns, in template order.
    pub fn joints(&self, rotation: u8) -> Vec<Joint<'_>> {
        self.jigsaws
            .iter()
            .map(|j| Joint {
                jigsaw: j,
                pos: rotate_pos(j.pos, rotation),
                facing: rotate_facing(&j.facing, rotation),
                top: rotate_facing(&j.top, rotation),
            })
            .collect()
    }

    fn new(template: Template) -> Self {
        let mut jigsaws = Vec::new();
        for block in &template.blocks {
            let state = &template.palette[block.state];
            if state.name != "minecraft:jigsaw" {
                continue;
            }
            let mut jigsaw = Jigsaw { pos: block.pos, ..Jigsaw::default() };
            jigsaw.facing = state.props.get("facing").cloned().unwrap_or_default();
            // Newer templates give the front and top as orientation (front_top).
            if let Some(orientation) =
                state.props.get("orientation").filter(|_| jigsaw.facing.is_empty())
            {
                let (front, top) = orientation.split_once('_').unwrap_or((orientation, ""));
                (jigsaw.facing, jigsaw.top) = (front.to_string(), top.to_string());
            }
            let text = |key| block.text(key).unwrap_or("").to_string();
            // A joint without a type, as every village template's, is aligned when horizontal
            // and rollable when vertical: BDS 1.26.60 joins seed 12345's village features at
            // chunk -59 13 in the first turn it draws.
            jigsaw.aligned = match block.text("joint") {
                Some("aligned") => true,
                Some("rollable") => false,
                _ => jigsaw.facing != "up" && jigsaw.facing != "down",
            };
            let int = |key| {
                block.nbt.as_ref().and_then(|n| n.get(key)).and_then(|t| t.as_int()).unwrap_or(0)
            };
            jigsaw.selection_priority = int("selection_priority") as i32;
            jigsaw.placement_priority = int("placement_priority") as i32;
            jigsaw.name = text("name");
            jigsaw.target = text("target");
            jigsaw.attachment = text("attachement_type");
            if jigsaw.attachment.is_empty() {
                jigsaw.attachment = jigsaw.name.clone();
            }
            jigsaw.pool = text("target_pool");
            if jigsaw.pool.is_empty() {
                jigsaw.pool = text("pool");
            }
            jigsaw.final_state = text("final_state");
            jigsaws.push(jigsaw);
        }
        Self { template, jigsaws, palettes: Default::default() }
    }
}

/// The templates one world places, read from the data folder as they're first needed.
pub struct Templates {
    registry: Arc<Registry>,
    dir: PathBuf,
    prepared: Mutex<HashMap<String, Option<Arc<Prepared>>>>,
}

impl Templates {
    /// Templates under `data/vanilla/structures`.
    pub fn new(data: &Path, registry: Arc<Registry>) -> Self {
        Self { registry, dir: data.join("vanilla/structures"), prepared: Mutex::default() }
    }

    pub fn registry(&self) -> &Registry {
        &self.registry
    }

    fn read(&self, path: &str, extension: &str) -> Option<Vec<u8>> {
        crate::vfs::read(self.dir.join(format!("{path}.{extension}"))).ok()
    }

    /// A template by path ("igloo/igloo_bottom"), from its `.nbt` file or else its
    /// `.mcstructure` one. `None` when neither exists, as for two village files BDS names but
    /// doesn't ship.
    pub fn get(&self, path: &str) -> Option<Arc<Prepared>> {
        if let Some(prepared) = self.prepared.lock().unwrap_or_else(|p| p.into_inner()).get(path) {
            return prepared.clone();
        }
        let template = match self.read(path, "nbt") {
            Some(raw) => Template::from_nbt(&raw).ok(),
            None => {
                self.read(path, "mcstructure").and_then(|raw| Template::from_mcstructure(&raw).ok())
            }
        };
        let prepared = template.map(|template| Arc::new(Prepared::new(template)));
        let mut cache = self.prepared.lock().unwrap_or_else(|p| p.into_inner());
        cache.entry(path.to_string()).or_insert(prepared).clone()
    }

    /// An `.mcstructure` template resolved cell by cell.
    pub fn mcstructure(&self, path: &str) -> Result<McStructure, String> {
        let raw = self.read(path, "mcstructure").ok_or_else(|| format!("no template {path}"))?;
        McStructure::read(&raw, &self.registry).map_err(|e| format!("{path}: {e}"))
    }

    /// A template's palette mirrored, then turned, and converted to Bedrock states. A state
    /// Bedrock doesn't have is `None`.
    pub fn states<'a>(
        &self,
        prepared: &'a Prepared,
        rotation: u8,
        mirror: Mirror,
    ) -> &'a [Option<Converted>] {
        let slot = usize::from(rotation & 3) + 4 * mirror as usize;
        prepared.palettes[slot].get_or_init(|| {
            let palette = &prepared.template.palette;
            let newer = (prepared.template.data_version >= NEWER_TRAPDOORS).then_some(rotation);
            palette
                .iter()
                .map(|state| {
                    let mut state = state.clone();
                    state.props = rotate_props(&mirror_state_props(&state.props, mirror), rotation);
                    convert_java_state(&self.registry, &state, newer)
                })
                .collect()
        })
    }
}

/// The order BDS walks a template's data markers in, by index: a libc++ unordered_map keyed by
/// their places in the template, with BlockPos's hash_combine hash, filled in template order
/// (sub_D868320).
pub fn marker_order(keys: Vec<[i32; 3]>) -> Vec<usize> {
    // The list as links from the head (HEAD), and per bucket the node before its first.
    const HEAD: usize = usize::MAX;
    fn hash(p: [i32; 3]) -> u64 {
        let mut h = 0;
        for (i, &v) in p.iter().enumerate() {
            let v = (v as i64 as u64).wrapping_add(0x9E37_79B9);
            h = if i == 0 { v } else { h ^ (h >> 2).wrapping_add(h << 6).wrapping_add(v) };
        }
        h
    }
    fn bucket(h: u64, count: usize) -> usize {
        let n = count as u64;
        (if count.is_power_of_two() { h & (n - 1) } else { h % n }) as usize
    }
    fn next_prime(mut n: usize) -> usize {
        while (2..n).take_while(|d| d * d <= n).any(|d| n % d == 0) {
            n += 1;
        }
        n
    }
    fn after(next: &[usize], first: usize, at: usize) -> usize {
        if at == HEAD { first } else { next[at] }
    }
    fn link(next: &mut [usize], first: &mut usize, at: usize, to: usize) {
        if at == HEAD {
            *first = to;
        } else {
            next[at] = to;
        }
    }
    let hashes: Vec<u64> = keys.iter().map(|&k| hash(k)).collect();
    let mut next = vec![HEAD; keys.len()];
    let mut first = HEAD;
    let mut buckets: Vec<Option<usize>> = Vec::new();
    for (i, &h) in hashes.iter().enumerate() {
        let count = buckets.len();
        if count == 0 || i + 1 > count {
            let pow2 = count > 2 && count.is_power_of_two();
            let n = (2 * count + usize::from(!pow2)).max(i + 1);
            let n = match n {
                1 => 2,
                n if n.is_power_of_two() => n,
                n => next_prime(n),
            };
            buckets = vec![None; n];
            // libc++'s __do_rehash: a node whose bucket already has one moves in after it.
            let mut pp = HEAD;
            let mut cp = first;
            let mut previous = None;
            while cp != HEAD {
                let b = bucket(hashes[cp], n);
                if previous == Some(b) {
                    pp = cp;
                } else if let Some(before) = buckets[b] {
                    let rest = after(&next, first, cp);
                    link(&mut next, &mut first, pp, rest);
                    next[cp] = after(&next, first, before);
                    link(&mut next, &mut first, before, cp);
                } else {
                    buckets[b] = Some(pp);
                    pp = cp;
                    previous = Some(b);
                }
                cp = after(&next, first, pp);
            }
        }
        let n = buckets.len();
        let b = bucket(h, n);
        match buckets[b] {
            None => {
                next[i] = first;
                first = i;
                buckets[b] = Some(HEAD);
                if next[i] != HEAD {
                    buckets[bucket(hashes[next[i]], n)] = Some(i);
                }
            }
            Some(before) => {
                next[i] = after(&next, first, before);
                link(&mut next, &mut first, before, i);
            }
        }
    }
    let mut out = Vec::with_capacity(keys.len());
    let mut at = first;
    while at != HEAD {
        out.push(at);
        at = next[at];
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    pub(crate) fn templates() -> Templates {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
        Templates::new(&data, Arc::new(Registry::load(&data).unwrap()))
    }

    // Helix 4bcdeb9: a Java double slab is Bedrock's double slab, the plain stone one too.
    #[test]
    fn template_double_slabs_place_as_double_slabs() {
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
        let registry = Registry::load(&data).unwrap();
        let name_of = |java: &str, kind: &str| {
            let props = [("type".to_string(), kind.to_string())].into_iter().collect();
            let state = template::TemplateState { name: java.to_string(), props };
            let converted = convert::convert_java_state(&registry, &state, None).unwrap();
            registry.state(converted.id).unwrap().name.clone()
        };
        assert_eq!(name_of("minecraft:smooth_stone_slab", "double"), "minecraft:smooth_stone_double_slab");
        assert_eq!(name_of("minecraft:acacia_slab", "double"), "minecraft:acacia_double_slab");
        assert_eq!(name_of("minecraft:cut_copper_slab", "double"), "minecraft:double_cut_copper_slab");
        assert_eq!(name_of("minecraft:acacia_slab", "bottom"), "minecraft:acacia_slab");
        assert_eq!(name_of("minecraft:stone_slab", "bottom"), "minecraft:smooth_stone_slab");
        assert_eq!(name_of("minecraft:stone_slab", "double"), "minecraft:smooth_stone_double_slab");
    }

    #[test]
    fn every_copied_template_loads() {
        let dir =
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70/vanilla/structures");
        let mut count = 0;
        let mut dirs = vec![dir];
        while let Some(dir) = dirs.pop() {
            for file in std::fs::read_dir(dir).unwrap() {
                let path = file.unwrap().path();
                if path.is_dir() {
                    dirs.push(path);
                    continue;
                }
                let raw = std::fs::read(&path).unwrap();
                let template = match path.extension().and_then(|e| e.to_str()) {
                    Some("nbt") => Template::from_nbt(&raw),
                    _ => Template::from_mcstructure(&raw),
                };
                let template = template.unwrap_or_else(|e| panic!("{}: {e}", path.display()));
                assert!(template.size.iter().all(|&s| s > 0), "{}", path.display());
                count += 1;
            }
        }
        assert_eq!(count, 1299);
    }

    #[test]
    fn trapdoors_turn_by_their_template_release() {
        let templates = templates();
        let registry = templates.registry();
        let direction = |facing: &str, newer: Option<u8>| {
            let mut props = std::collections::BTreeMap::from([("facing".to_string(), facing.to_string())]);
            props = rotate_props(&props, newer.unwrap_or(1));
            let state = template::TemplateState { name: "minecraft:spruce_trapdoor".into(), props };
            let id = convert_java_state(registry, &state, newer).unwrap().id;
            let states = &registry.state(id).unwrap().states;
            states.iter().find(|(k, _)| &k[..] == b"direction").and_then(|(_, v)| v.as_int())
        };
        // A trial chamber's (seed 12345's at chunk -14 4) in three turns...
        assert_eq!(direction("north", Some(0)), Some(2));
        assert_eq!(direction("north", Some(1)), Some(1));
        assert_eq!(direction("north", Some(2)), Some(3));
        assert_eq!(direction("south", Some(3)), Some(3));
        // ... and a village's (its taiga village at 1368 -184), east turned a quarter.
        assert_eq!(direction("east", None), Some(2));
    }

    #[test]
    fn jigsaw_tables_load_with_their_rules() {
        let templates = templates();
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70/jigsaw");
        let villages =
            jigsaw::JigsawData::load(&data.join("villages.json"), templates.registry()).unwrap();
        let centres = &villages.pools["minecraft:village/plains/town_centers"];
        assert_eq!(centres.entries.len(), 4);
        assert!(centres.entries.iter().all(|(e, _)| e.legacy));
        assert_eq!(centres.entries.iter().filter(|(e, _)| e.rules.is_empty()).count(), 1);
        let house = templates.get("village/plains/houses/plains_small_house_1").unwrap();
        assert_eq!(house.template.size, [7, 7, 7]);
        assert_eq!(house.jigsaws.len(), 1);
        assert_eq!(house.jigsaws[0].pool, "minecraft:village/plains/streets");
        assert!(house::chest_spot(&house.template).is_some());
        let beet = jigsaw::lookup_state(templates.registry(), "minecraft:beetroot[growth=7]");
        assert!(beet.is_some() && beet != templates.registry().default_state("minecraft:beetroot"));
    }

    #[test]
    fn markers_name_their_mob_and_event() {
        let marker = "minecraft:villager_v2:minecraft:spawn_from_village";
        let mob = MobSpawn::from_marker(marker, [1, 2, 3], "jigsaw").unwrap();
        assert_eq!(mob.identifier, "minecraft:villager_v2");
        assert_eq!(mob.event, "minecraft:spawn_from_village");
        assert_eq!(mob.pos, [1.0, 2.0, 3.0]);
        assert_eq!(MobSpawn::from_marker("cat", [0; 3], "jigsaw").unwrap().identifier, "cat");
        assert!(MobSpawn::from_marker("", [0; 3], "jigsaw").is_none());
    }

    #[test]
    fn templates_convert_to_bedrock_states() {
        let templates = templates();
        let igloo = templates.get("igloo/igloo_bottom").unwrap();
        assert_eq!(igloo.template.size, [7, 6, 9]);
        let registry = templates.registry();
        let names: HashSet<&str> = templates
            .states(&igloo, 1, Mirror::None)
            .iter()
            .flatten()
            .map(|c| registry.state(c.id).unwrap().name.as_str())
            .collect();
        for name in [
            "minecraft:brewing_stand",
            "minecraft:cauldron",
            "minecraft:chest",
            "minecraft:infested_stone_bricks",
        ] {
            assert!(names.contains(name), "{name} in {names:?}");
        }
        assert!(templates.get("igloo/no_such_template").is_none());
    }

    #[test]
    fn boxes_turn_about_their_origin() {
        assert_eq!(
            template_box([3, 2, 5], [10, 64, 20], 0),
            BlockBox { min: [10, 64, 20], max: [12, 65, 24] }
        );
        assert_eq!(
            template_box([3, 2, 5], [10, 64, 20], 1),
            BlockBox { min: [6, 64, 20], max: [10, 65, 22] }
        );
        assert_eq!(
            template_box([3, 2, 5], [10, 64, 20], 2),
            BlockBox { min: [8, 64, 16], max: [10, 65, 20] }
        );
        assert_eq!(rotate_pos([1, 2, 3], 1), [-3, 2, 1]);
        assert_eq!(rotate_facing("west", 1), "north");
        assert_eq!(region(-1, 32), -1);
    }

    #[test]
    fn markers_go_in_bds_hash_map_order() {
        // 2x2_a1's Warrior and four allay markers. Seed 12345's two allay rooms at chunks 1229
        // -505 and 1230 -507 draw their allay counts in BDS 1.26.60 as this order has them.
        let room = vec![[12, 1, 3], [3, 2, 8], [4, 2, 2], [4, 2, 12], [12, 2, 12]];
        assert_eq!(marker_order(room), [4, 2, 3, 1, 0]);
    }
}
