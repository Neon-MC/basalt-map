//! Feature rules decide where features go once the terrain is built. Each chunk gets a population
//! seed, and every rule gets its own generator from that seed and the rule's name, so rules can't
//! disturb each other's randomness.
//!
//! Features see undecorated terrain plus their own origin chunk's placements, never another
//! chunk's. A feature crossing a chunk border therefore makes the same choices whichever chunk
//! is being built, so one origin's placements can be worked out once and applied to each chunk.

use std::collections::HashMap;
use crate::vfs as fs;
use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use super::coral::coral_crust;
use super::dungeon::lakes_and_dungeons;
use super::template::StructureTemplate;
use super::features::{is_soil_plant, parse_feature};
use super::fill::Chunk;
use super::fossil::Fossil;
use super::molang::{Env, Expr, Height, parse};
use super::ore::Ore;
use super::plants::builtin_features;
use super::{HEIGHT, MAX_Y, MIN_Y};
use crate::biome::Def;
use crate::blocks::{BlockSet, Registry, WaterPlant};
use crate::noise::truncate_i32;
use crate::packed::{Bits, Packed, Patch};
use crate::rand::Mt;
use crate::structure::{MobSpawn, Templates};

pub(crate) const PASSES: [&str; 10] = [
    "first_pass",
    "underground_pass",
    "after_underground_pass",
    "before_surface_pass",
    "surface_pass",
    "after_surface_pass",
    "before_sky_pass",
    "sky_pass",
    "after_sky_pass",
    "final_pass",
];
const UNSET: u16 = u16::MAX;
const CHUNK_BLOCKS: usize = 16 * 16 * HEIGHT;

/// Removes `//` comments, which some vanilla files have.
pub fn strip_comments(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut in_string = false;
    let mut i = 0;
    while i < bytes.len() {
        let byte = bytes[i];
        if in_string {
            out.push(byte);
            if byte == b'\\' && i + 1 < bytes.len() {
                i += 1;
                out.push(bytes[i]);
            } else if byte == b'"' {
                in_string = false;
            }
        } else if byte == b'/' && bytes.get(i + 1) == Some(&b'/') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            out.push(b'\n');
        } else {
            in_string = byte == b'"';
            out.push(byte);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The hash kept with a rule's name: 64-bit FNV-1, of which seeds use the low 32 bits.
pub(crate) fn rule_hash(name: &str) -> u32 {
    name.bytes().fold(0xCBF2_9CE4_8422_2325u64, |hash, byte| {
        hash.wrapping_mul(0x100_0000_01B3) ^ u64::from(byte)
    }) as u32
}

pub(crate) fn rule_seed(population: u32, hash: u32) -> u32 {
    let mixed = (population >> 2)
        .wrapping_add(population << 6)
        .wrapping_add(hash)
        .wrapping_add(0x9E37_79B9);
    population ^ mixed
}

/// The seed for an origin chunk, from two odd multipliers drawn from the level seed.
pub fn population_seed(seed: i64, chunk_x: i32, chunk_z: i32) -> u32 {
    let low = seed as u32;
    let mut random = Mt::new(low);
    let a = (random.next_u32() >> 1) | 1;
    let b = (random.next_u32() >> 1) | 1;
    b.wrapping_mul(chunk_z as u32).wrapping_add(a.wrapping_mul(chunk_x as u32)) ^ low
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Distribution {
    Constant,
    Uniform,
    Gaussian,
    InverseGaussian,
    Triangle,
    /// `query.heightmap(variable.worldx, variable.worldz)`.
    Heightmap,
    /// `query.above_top_solid(variable.worldx, variable.worldz)`.
    AboveTopSolid,
    /// Any other expression, kept in the rule's `height`. Its value is the coordinate itself.
    Molang,
}

#[derive(Debug, Clone, Copy)]
struct Axis {
    kind: Distribution,
    min: i32,
    max: i32,
}

impl Axis {
    fn sample(&self, random: &mut Mt) -> i32 {
        let (min, max) = (self.min, self.max);
        match self.kind {
            Distribution::Constant
            | Distribution::Heightmap
            | Distribution::AboveTopSolid
            | Distribution::Molang => min,
            Distribution::Uniform => {
                if max <= min {
                    min
                } else {
                    min + random.int_n(max - min)
                }
            }
            Distribution::Triangle => {
                let d = max - min;
                let first = random.int_n(d / 2 + 1);
                min + first + random.int_n(d - d / 2 + 1)
            }
            Distribution::Gaussian => {
                let half = ((max - min) / 2) as u32;
                let mid = min + half as i32;
                if max - min + 1 < 3 || half == 0 {
                    return mid;
                }
                let first = (random.next_u32() % half) as i32;
                mid + first - (random.next_u32() % half) as i32
            }
            Distribution::InverseGaussian => {
                let half = ((max - min) / 2) as u32;
                if half == 0 {
                    return min;
                }
                let first = (random.next_u32() % half) as i32;
                let d = first - (random.next_u32() % half) as i32;
                if d < 0 {
                    min - d
                } else if d > 0 {
                    max - d
                } else if random.next_u32() & 1 != 0 {
                    max
                } else {
                    min
                }
            }
        }
    }
}

fn const_float(value: &Value) -> Option<f32> {
    match value {
        Value::Number(number) => number.as_f64().map(|v| v as f32),
        Value::String(text) => text.trim().parse().ok(),
        _ => None,
    }
}

/// Reads a number or numeric string, rounded the way the game does.
fn const_int(value: &Value) -> Option<i32> {
    const_float(value).map(|v| truncate_i32(f64::from(v).round()))
}

fn parse_axis(value: &Value) -> Option<Axis> {
    if let Some(constant) = const_int(value) {
        return Some(Axis { kind: Distribution::Constant, min: constant, max: constant });
    }
    if let Some(query) = value.as_str() {
        let kind = match query.replace(' ', "").as_str() {
            "query.heightmap(variable.worldx,variable.worldz)" => Distribution::Heightmap,
            "query.above_top_solid(variable.worldx,variable.worldz)" => Distribution::AboveTopSolid,
            _ => return None,
        };
        return Some(Axis { kind, min: 0, max: 0 });
    }
    let extent = value.get("extent")?.as_array()?;
    let [low, high] = &extent[..] else { return None };
    let kind = match value.get("distribution")?.as_str()? {
        "uniform" => Distribution::Uniform,
        "gaussian" => Distribution::Gaussian,
        "inverse_gaussian" => Distribution::InverseGaussian,
        "triangle" => Distribution::Triangle,
        _ => return None,
    };
    Some(Axis { kind, min: const_int(low)?, max: const_int(high)? })
}

pub(super) fn coordinate_order(name: &str) -> Option<[usize; 3]> {
    Some(match name {
        "xyz" => [0, 1, 2],
        "xzy" => [0, 2, 1],
        "yxz" => [1, 0, 2],
        "yzx" => [1, 2, 0],
        "zxy" => [2, 0, 1],
        "zyx" => [2, 1, 0],
        _ => return None,
    })
}

/// Evaluates a biome filter against a biome's tags. A list means all of its entries.
pub(crate) fn filter_accepts(filter: &Value, tags: &[String]) -> Result<bool, String> {
    let all = |list: &[Value]| -> Result<bool, String> {
        for entry in list {
            if !filter_accepts(entry, tags)? {
                return Ok(false);
            }
        }
        Ok(true)
    };
    if let Some(list) = filter.as_array() {
        return all(list);
    }
    if let Some(list) = filter.get("any_of").and_then(Value::as_array) {
        for entry in list {
            if filter_accepts(entry, tags)? {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    if let Some(list) = filter.get("all_of").and_then(Value::as_array) {
        return all(list);
    }
    if let Some(list) = filter.get("none_of").and_then(Value::as_array) {
        for entry in list {
            if filter_accepts(entry, tags)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if filter.get("test").and_then(Value::as_str) == Some("has_biome_tag") {
        let wanted = filter.get("value").and_then(Value::as_str).unwrap_or("");
        let has = tags.iter().any(|tag| tag == wanted);
        return match filter.get("operator").and_then(Value::as_str).unwrap_or("") {
            "" | "==" | "equals" => Ok(has),
            "!=" | "not" => Ok(!has),
            other => Err(format!("biome filter operator {other}")),
        };
    }
    Err(format!("biome filter {filter} isn't supported"))
}

/// One axis of a scatter: a distribution, or a fixed grid.
#[derive(Debug, Clone, Copy)]
pub struct ScatterAxis {
    axis: Axis,
    grid: Option<(i32, i32)>,
}

impl ScatterAxis {
    /// The height query this axis is, if it's one.
    pub(super) fn height(&self) -> Option<Height> {
        match self.axis.kind {
            Distribution::Heightmap => Some(Height::Map),
            Distribution::AboveTopSolid => Some(Height::AboveTopSolid),
            _ => None,
        }
    }

    /// The position on this axis. Grid axes use up part of `index`, walking the grid.
    pub(super) fn sample(&self, base: i32, index: &mut i32, random: &mut Mt) -> i32 {
        let Some((step, offset)) = self.grid else {
            return base + self.axis.sample(random);
        };
        let range = self.axis.max - self.axis.min + 1;
        let value = offset + step * *index;
        *index = value / range;
        base + self.axis.min + value % range
    }
}

pub(super) fn parse_axis_or_grid(raw: Option<&Value>) -> Option<ScatterAxis> {
    let Some(raw) = raw else {
        let axis = Axis { kind: Distribution::Constant, min: 0, max: 0 };
        return Some(ScatterAxis { axis, grid: None });
    };
    if let Some(axis) = parse_axis(raw) {
        return Some(ScatterAxis { axis, grid: None });
    }
    if raw.get("distribution")?.as_str()? != "fixed_grid" {
        return None;
    }
    let extent = raw.get("extent")?.as_array()?;
    let [low, high] = &extent[..] else { return None };
    let (min, max) = (low.as_i64()? as i32, high.as_i64()? as i32);
    let step = raw.get("step_size").and_then(Value::as_i64).unwrap_or(0).max(1) as i32;
    let offset = raw.get("grid_offset").and_then(Value::as_i64).unwrap_or(0) as i32;
    let axis = Axis { kind: Distribution::Constant, min, max };
    Some(ScatterAxis { axis, grid: Some((step, offset)) })
}

/// Rounds a Molang count the way the game does.
pub(super) fn round_count(value: f32) -> i32 {
    truncate_i32(f64::from(value).round())
}

/// Something a rule can place.
pub trait Feature: Send + Sync {
    /// Places at a position, returning where it ended if anything was placed.
    fn place(
        &self,
        world: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        random: &mut Mt,
    ) -> Option<[i32; 3]>;
}

enum Count {
    Fixed(i32),
    Molang(Expr),
}

struct Rule {
    /// Its identifier, for the benches' profile.
    name: Arc<str>,
    hash: u32,
    feature: Option<Arc<dyn Feature>>,
    count: Count,
    numerator: i32,
    denominator: i32,
    percent: f32,
    order: [usize; 3],
    axes: [Axis; 3],
    /// The y axis's expression when it's a `Molang` one, such as the mangrove swamp's
    /// `math.max(query.above_top_solid(..), query.heightmap(..) - 4)`. Only y takes one.
    height: Option<Expr>,
}

/// One biome's rules, by pass.
type BiomeRules = Vec<Vec<Arc<Rule>>>;

pub type FeatureSet = HashMap<String, Arc<dyn Feature>>;

/// Which features to load. Tests use `Ores` to check that stage on its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FeatureScope {
    All,
    Ores,
}

pub struct Rules {
    by_biome: Vec<Option<BiomeRules>>,
    /// Every rule by its identifier, without the namespace.
    by_name: HashMap<String, Arc<Rule>>,
    features: FeatureSet,
    biome_tags: Vec<Vec<String>>,
    lakes_and_dungeons: bool,
}

/// Reads the features the runtime can place, by identifier.
fn load_features(
    dir: &Path,
    registry: &Registry,
    templates: &Arc<Templates>,
    scope: FeatureScope,
) -> Result<FeatureSet, String> {
    let mut features: FeatureSet = HashMap::new();
    for entry in fs::read_dir(dir).map_err(|e| e.to_string())? {
        let path = entry.map_err(|e| e.to_string())?.path();
        let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let value: Value = serde_json::from_str(&strip_comments(&text))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let Some(top) = value.as_object() else { continue };
        for (kind, raw) in top {
            if !kind.starts_with("minecraft:") {
                continue;
            }
            if kind == "minecraft:ore_feature" {
                if let Some((id, ore)) = Ore::parse(raw, registry)? {
                    features.insert(id, Arc::new(ore));
                }
                continue;
            }
            if scope == FeatureScope::Ores {
                continue;
            }
            let id = raw.pointer("/description/identifier").and_then(Value::as_str);
            if kind == "minecraft:structure_template_feature" {
                if let (Some(id), Some(template)) = (id, StructureTemplate::parse(raw, templates)) {
                    features.insert(id.to_string(), Arc::new(template));
                }
                continue;
            }
            if kind == "minecraft:fossil_feature" {
                if let (Some(id), Some(fossil)) = (id, Fossil::parse(raw, registry, templates)) {
                    features.insert(id.to_string(), Arc::new(fossil));
                }
                continue;
            }
            if let (Some(id), Some(feature)) = (id, parse_feature(kind, raw, registry)) {
                features.insert(id.to_string(), Arc::from(feature));
            }
        }
    }
    if scope == FeatureScope::All {
        for (id, feature) in builtin_features(registry) {
            features.entry(id).or_insert(feature);
        }
        if let Some(crust) = coral_crust(registry, templates) {
            features.entry("minecraft:coral_crust_feature".to_string()).or_insert(crust);
        }
    }
    Ok(features)
}

impl Rules {
    pub fn load(
        data: &Path,
        registry: &Registry,
        defs: &HashMap<String, Def>,
        ids: &HashMap<&'static str, u16>,
        templates: &Arc<Templates>,
        scope: FeatureScope,
    ) -> Result<Self, String> {
        let features = load_features(&data.join("vanilla/features"), registry, templates, scope)?;
        let size = ids.values().max().map_or(0, |&id| usize::from(id) + 1);
        let mut by_biome: Vec<Option<BiomeRules>> = (0..size).map(|_| None).collect();
        let mut biome_tags = vec![Vec::new(); size];
        for (name, &id) in ids {
            if let Some(def) = defs.get(*name) {
                biome_tags[usize::from(id)] = def.tags.clone();
            }
        }

        let dir = data.join("vanilla/feature_rules");
        let mut files: Vec<_> = fs::read_dir(&dir)
            .map_err(|e| e.to_string())?
            .filter_map(|entry| Some(entry.ok()?.path()))
            .filter(|path| path.extension().is_some_and(|extension| extension == "json"))
            .collect();
        // BDS keeps its rules in one hash map per pass and walks them in the map's order, which
        // tools/bds-runtime/ruleorder.py dumped. It insists an identifier matches its file name.
        let order = data.join("feature_rule_order.txt");
        let order = fs::read_to_string(&order).map_err(|e| format!("{}: {e}", order.display()))?;
        let order: HashMap<&str, usize> = order
            .lines()
            .enumerate()
            .map(|(i, line)| (line.trim_start_matches("minecraft:"), i))
            .collect();
        let at = |path: &Path| {
            let stem = path.file_stem().and_then(|stem| stem.to_str()).unwrap_or_default();
            order.get(stem).copied().unwrap_or(usize::MAX)
        };
        files.sort();
        files.sort_by_key(|path| at(path));
        let mut by_name = HashMap::new();

        for path in files {
            let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let value: Value = serde_json::from_str(&strip_comments(&text))
                .map_err(|e| format!("{}: {e}", path.display()))?;
            let Some(raw) = value.get("minecraft:feature_rules") else { continue };
            let Some((rule, pass)) = parse_rule(raw, &features) else { continue };
            let rule = Arc::new(rule);
            if let Some(name) = raw.pointer("/description/identifier").and_then(Value::as_str) {
                by_name.insert(name.strip_prefix("minecraft:").unwrap_or(name).to_string(), rule.clone());
            }

            let filter = raw.pointer("/conditions/minecraft:biome_filter");
            for (name, &id) in ids {
                let Some(def) = defs.get(*name) else { continue };
                let accepted = match filter {
                    Some(filter) => filter_accepts(filter, &def.tags)?,
                    None => true,
                };
                if accepted {
                    let slot = &mut by_biome[usize::from(id)];
                    let rules = slot.get_or_insert_with(|| vec![Vec::new(); PASSES.len()]);
                    rules[pass].push(rule.clone());
                }
            }
        }
        Ok(Self { by_biome, by_name, features, biome_tags, lakes_and_dungeons: scope == FeatureScope::All })
    }

    pub fn features(&self) -> &FeatureSet {
        &self.features
    }

    pub fn biome_tags(&self) -> &[Vec<String>] {
        &self.biome_tags
    }

    /// Runs an origin chunk's rules over its biomes, pass by pass.
    pub fn run(&self, seed: i64, world: &mut FeatureWorld<'_>) {
        let (ox, oz) = (world.origin_x, world.origin_z);
        let population = population_seed(seed, ox, oz);
        world.population.reseed(population);
        world.population_seed = population;
        // The structures' feature pieces go in with their structures, in BDS's structure pass
        // (sub_5301150: seed 12345's city sculk under sub_CF28060), before the decoration pass
        // that has the lakes, dungeons and rules (sub_53019F0).
        let structure_features = world.context.structure_features;
        let profiled = crate::timing::profile::time("structure pieces");
        structure_features(world, ox, oz);
        drop(profiled);
        if self.lakes_and_dungeons {
            let _profiled = crate::timing::profile::time("lakes and dungeons");
            let mut random = std::mem::replace(&mut world.population, Mt::new(0));
            lakes_and_dungeons(world, ox, oz, &mut random);
            world.population = random;
        }
        // The rules' `math.random` draws from a population random of its own, seeded afresh.
        world.population.reseed(population);
        let base = [ox * 16, 0, oz * 16];
        let origin = world.origin.clone();
        let single = origin.biome_list.len() == 1;
        let mut rule_random = Mt::new(0);
        let mut feature_random = Mt::new(0);

        for pass in 0..PASSES.len() {
            for &biome in origin.biome_list.iter() {
                let Some(Some(biome_rules)) = self.by_biome.get(usize::from(biome)) else {
                    continue;
                };
                // `variable.worldx/y/z` persist between rules of a pass and biome, so an axis
                // read before it's drawn sees the last rule's value.
                let mut last = [0; 3];
                world.molang_origin = base;
                world.biome_source = false;
                for rule in &biome_rules[pass] {
                    let _profiled = crate::timing::profile::time(&rule.name);
                    let seed = rule_seed(population, rule.hash);
                    rule.apply(world, seed, base, &mut last, &mut rule_random, &mut feature_random, |x, y, z| {
                        // Above or below the world BDS reads biome 0, the ocean, so in a chunk
                        // that has ocean in it the ocean's rules still place there: seed
                        // 12345's trial chamber chunks call their ores at y -91 and 330, and
                        // the draws decide the next veins (OreFeature::place, 0xD8C9230).
                        let here = if (MIN_Y..MAX_Y).contains(&y) {
                            origin.biome(x & 15, y, z & 15)
                        } else {
                            0
                        };
                        single || here == biome
                    });
                }
            }
        }
    }

    /// One rule run over the world's origin chunk alone, as `placeFeatureRule` runs it
    /// (0xD900F30 into the decoration pass, sub_CCF07C0, with that rule and no biome check): its
    /// chance, iterations and scatter from the chunk's corner, seeded from `population` as the
    /// chunk's rules are. Whether it placed anything, `None` for no such rule.
    pub fn run_rule(&self, name: &str, population: u32, world: &mut FeatureWorld<'_>) -> Option<bool> {
        let rule = self.by_name.get(name.strip_prefix("minecraft:").unwrap_or(name))?;
        world.population.reseed(population);
        world.population_seed = population;
        let base = [world.origin_x * 16, 0, world.origin_z * 16];
        let mut last = [0; 3];
        world.molang_origin = base;
        world.biome_source = false;
        let (mut rule_random, mut feature_random) = (Mt::new(0), Mt::new(0));
        let seed = rule_seed(population, rule.hash);
        Some(rule.apply(world, seed, base, &mut last, &mut rule_random, &mut feature_random, |_, _, _| true))
    }
}

impl Rule {
    /// The rule's chance, iterations and scatter from `base`, placing its feature wherever
    /// `keep` lets it: whether it placed anything.
    fn apply(
        &self,
        world: &mut FeatureWorld<'_>,
        seed: u32,
        base: [i32; 3],
        last: &mut [i32; 3],
        rule_random: &mut Mt,
        feature_random: &mut Mt,
        keep: impl Fn(i32, i32, i32) -> bool,
    ) -> bool {
        let rule = self;
        rule_random.reseed(seed);
        if rule.denominator > 0 {
            if rule.numerator != rule.denominator && rule_random.int_n(rule.denominator) >= rule.numerator {
                return false;
            }
        } else if rule.percent < 100.0 && (rule.percent <= 0.0 || rule.percent <= rule_random.float() * 100.0) {
            return false;
        }

        let count = match &rule.count {
            Count::Fixed(count) => *count,
            Count::Molang(expression) => {
                let at = world.molang_origin.map(|axis| axis as f32);
                round_count(world.eval_at(expression, at))
            }
        };
        // A rule with no feature yet still draws from the shared population random.
        let Some(feature) = &rule.feature else { return false };

        // The feature's generator is a second one with the same seed.
        feature_random.reseed(seed);
        world.feature_seed = seed;
        let slow = rule.axes.iter().any(|axis| {
            use Distribution::{AboveTopSolid, Heightmap, Molang};
            matches!(axis.kind, Heightmap | AboveTopSolid | Molang)
        });
        let mut placed = false;
        for _ in 0..count {
            let mut position = [0; 3];
            for axis in rule.order {
                position[axis] = match (rule.axes[axis].kind, &rule.height) {
                    (Distribution::Heightmap, _) => world.heightmap(last[0], last[2]),
                    (Distribution::AboveTopSolid, _) => world.above_top_solid(last[0], last[2]),
                    (Distribution::Molang, Some(expression)) => {
                        let mut height = |kind: Height, x: i32, z: i32| match kind {
                            Height::Map => world.heightmap(x, z),
                            Height::AboveTopSolid => world.above_top_solid(x, z),
                        };
                        let mut env = Env {
                            origin: base.map(|axis| axis as f32),
                            world: last.map(|axis| axis as f32),
                            height: Some(&mut height),
                            ..Env::default()
                        };
                        round_count(expression.eval(&mut env))
                    }
                    _ => base[axis] + rule.axes[axis].sample(rule_random),
                };
                if slow {
                    last[axis] = position[axis];
                }
            }
            let [x, y, z] = position;
            if !keep(x, y, z) {
                continue;
            }
            placed |= feature.place(world, x, y, z, feature_random).is_some();
        }
        placed
    }
}

fn parse_rule(raw: &Value, features: &FeatureSet) -> Option<(Rule, usize)> {
    let pass_name = raw.pointer("/conditions/placement_pass")?.as_str()?;
    let pass = PASSES.iter().position(|name| *name == pass_name)?;
    let name = raw.pointer("/description/identifier")?.as_str()?;
    let places = raw.pointer("/description/places_feature")?.as_str()?;
    let feature = features.get(places).cloned();

    let distribution = raw.get("distribution")?;
    let iterations = distribution.get("iterations")?;
    let count = match const_int(iterations) {
        Some(count) if count <= 0 || feature.is_none() => return None,
        Some(count) => Count::Fixed(count),
        None => Count::Molang(parse(iterations.as_str()?).ok()?),
    };

    let (mut numerator, mut denominator, mut percent) = (0, 0, 100.0);
    if let Some(scatter) = distribution.get("scatter_chance") {
        match scatter.get("denominator").and_then(Value::as_i64) {
            Some(bottom) if bottom > 0 => {
                denominator = bottom as i32;
                numerator = scatter.get("numerator").and_then(Value::as_i64).unwrap_or(0) as i32;
            }
            _ => {
                percent = match const_float(scatter) {
                    Some(value) => value,
                    // Only the legacy flag and constants appear here.
                    None => parse(scatter.as_str()?).ok()?.eval(&mut Env::default()),
                };
            }
        }
    }

    let order = match distribution.get("coordinate_eval_order").and_then(Value::as_str) {
        Some(order) => coordinate_order(order)?,
        None => [0, 2, 1],
    };
    // Only y takes an expression other than the two height queries: vanilla has none elsewhere.
    let y = distribution.get("y")?;
    let (y, height) = match parse_axis(y) {
        Some(axis) => (axis, None),
        None => {
            let expression = parse(y.as_str()?).ok()?;
            (Axis { kind: Distribution::Molang, min: 0, max: 0 }, Some(expression))
        }
    };
    let axes = [parse_axis(distribution.get("x")?)?, y, parse_axis(distribution.get("z")?)?];
    let rule = Rule {
        name: name.into(),
        hash: rule_hash(name),
        feature,
        count,
        numerator,
        denominator,
        percent,
        order,
        axes,
        height,
    };
    Some((rule, pass))
}

/// A chunk before features, with its biomes in the order rules visit them. Structures are
/// already in it.
impl Base {
    /// The bytes it holds on the heap beyond what it shares with `other`, the chunk it was made
    /// from.
    pub fn heap_beyond(&self, other: &Base) -> usize {
        let mut seen = std::collections::HashSet::new();
        other.heap(&mut seen);
        seen.insert(Arc::as_ptr(&other.biomes) as usize);
        seen.insert(Arc::as_ptr(&other.biome_list) as usize);
        self.heap(&mut seen)
    }

    /// The bytes it holds on the heap, leaving out sections and biomes `seen` already counted.
    pub fn heap(&self, seen: &mut std::collections::HashSet<usize>) -> usize {
        let mut bytes = self.chunk.heap(seen);
        if seen.insert(Arc::as_ptr(&self.biomes) as usize) {
            bytes += self.biomes.heap(seen);
        }
        if seen.insert(Arc::as_ptr(&self.biome_list) as usize) {
            bytes += self.biome_list.capacity() * 2;
        }
        bytes += self.water.heap();
        if seen.insert(Arc::as_ptr(&self.springs) as usize) {
            bytes += self.springs.capacity() * size_of::<[i32; 3]>();
        }
        bytes += self.entities.capacity() * size_of::<BlockEntity>();
        bytes + self.mobs.capacity() * size_of::<crate::structure::MobSpawn>()
    }
}

pub struct Base {
    pub chunk: Packed,
    pub biomes: Arc<Packed>,
    pub biome_list: Arc<Vec<u16>>,
    /// One flag per block where a structure left water in the block's liquid layer; empty when
    /// no structure reaches the chunk.
    pub water: Bits,
    /// Where the terrain's liquid has a tick pending, in the order the fill left them. There
    /// are thousands in a chunk, so every stage of it shares the one list.
    pub springs: Arc<Vec<[i32; 3]>>,
    /// The block entities of structure blocks.
    pub entities: Vec<BlockEntity>,
    /// The mobs structures place in the chunk.
    pub mobs: Vec<MobSpawn>,
}

impl Base {
    pub fn new(chunk: &Chunk, biomes: &[u16]) -> Self {
        let packed = Packed::new(biomes);
        let biome_list = Arc::new(chunk_biomes(biomes, &packed));
        Self {
            chunk: Packed::new(&chunk.blocks),
            biomes: Arc::new(packed),
            biome_list,
            water: Bits::default(),
            springs: Arc::default(),
            entities: Vec::new(),
            mobs: Vec::new(),
        }
    }

    /// Whether a structure left water in the block at `index`.
    pub fn waterlogged(&self, index: usize) -> bool {
        self.water.get(index)
    }

    /// The chunk's blocks as one array, to change.
    pub fn building(&self) -> Building {
        Building {
            chunk: Chunk { blocks: self.chunk.unpack(), ticks: Vec::new() },
            biomes: self.biomes.clone(),
            biome_list: self.biome_list.clone(),
            water: self.water.unpack(self.chunk.len()),
            springs: self.springs.clone(),
            entities: self.entities.clone(),
            mobs: self.mobs.clone(),
        }
    }

    fn biome(&self, x: i32, y: i32, z: i32) -> u16 {
        self.biomes.at(((y - MIN_Y) as usize) << 8 | (z as usize) << 4 | x as usize)
    }
}

/// A `Base` with its blocks in one array, while structures are written into it.
pub struct Building {
    pub chunk: Chunk,
    pub biomes: Arc<Packed>,
    pub biome_list: Arc<Vec<u16>>,
    pub water: Vec<bool>,
    pub springs: Arc<Vec<[i32; 3]>>,
    pub entities: Vec<BlockEntity>,
    pub mobs: Vec<MobSpawn>,
}

impl Building {
    pub fn finish(self) -> Base {
        Base {
            chunk: Packed::new(&self.chunk.blocks),
            biomes: self.biomes,
            biome_list: self.biome_list,
            water: Bits::new(&self.water),
            springs: self.springs,
            entities: self.entities,
            mobs: self.mobs,
        }
    }
}

/// Distinct biomes sub-chunk by sub-chunk from the bottom, in the x, z, y order palettes build in.
fn chunk_biomes(biomes: &[u16], packed: &Packed) -> Vec<u16> {
    let mut out = Vec::new();
    for (section, sub) in biomes.chunks_exact(4096).enumerate() {
        // Most sub-chunks are of one biome.
        if let Some(biome) = packed.uniform(section) {
            if !out.contains(&biome) {
                out.push(biome);
            }
            continue;
        }
        let mut last = None;
        for x in 0..16 {
            for z in 0..16 {
                for y in 0..16 {
                    let biome = sub[y << 8 | z << 4 | x];
                    if last != Some(biome) && !out.contains(&biome) {
                        out.push(biome);
                    }
                    last = Some(biome);
                }
            }
        }
    }
    out
}

/// One origin's placements, for the 3 x 3 chunks around it, in placement order: slot
/// `(x - origin x + 1) * 3 + z - origin z + 1`. A placement may name the blocks it replaces (a
/// 1-based index into `replaces`, 0 for any): it only lands on one of those.
#[derive(Default)]
pub struct Writes {
    slots: [Vec<(u32, u16, u16)>; 9],
    replaces: Vec<Arc<BlockSet>>,
    entities: [Vec<BlockEntity>; 9],
    /// The blocks placed holding water, as a template's waterlogged ones.
    water: [Vec<u32>; 9],
}

impl Writes {
    /// The bytes it holds on the heap, for the bench that sizes what generation keeps.
    pub fn heap(&self) -> usize {
        let slots: usize = self.slots.iter().map(|slot| slot.capacity() * size_of::<(u32, u16, u16)>()).sum();
        let entities: usize = self.entities.iter().map(|list| list.capacity() * size_of::<BlockEntity>()).sum();
        let water: usize = self.water.iter().map(|list| list.capacity() * 4).sum();
        slots + entities + water + self.replaces.capacity() * size_of::<usize>()
    }
}

/// A block with data of its own, as a chest or spawner has.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlockEntity {
    pub position: [i32; 3],
    pub kind: EntityKind,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntityKind {
    Chest { loot_table: &'static str, loot_seed: i32 },
    Spawner { mob: &'static str },
    Brushable { loot_table: &'static str, loot_seed: i32 },
    /// A spring's source, whose first liquid tick BDS leaves pending a tick after generation.
    Spring,
    Dispenser { loot_table: &'static str, loot_seed: i32 },
    /// A barrel or decorated pot with a loot table.
    Container { id: &'static str, loot_table: &'static str, loot_seed: i32 },
    /// A bed by its colour index, 0 white to 15 black.
    Bed { colour: u8 },
    FlowerPot { plant: Option<&'static str> },
    /// A cauldron, holding a potion by its id as a witch hut's does.
    Cauldron { potion: Option<i16> },
    /// A template's banner: the ominous one, or a plain one of this Base colour.
    Banner { base: Option<i32> },
    /// A banner with a base colour and patterns, each a colour and a pattern code.
    PatternBanner { base: i32, patterns: &'static [(i32, &'static str)] },
    /// A brewing stand's bottles in its slots 1 to 3: each a potion's damage value and name.
    BrewingStand { potions: [Option<(i16, &'static str)>; 3] },
    /// A head by its skull type, 5 the dragon's.
    Skull { skull_type: u8 },
    /// An item frame holding one item.
    ItemFrame { item: &'static str },
    /// An end gateway and where it leads.
    EndGateway { exit: [i32; 3] },
    /// A trial spawner with the configs its template names.
    TrialSpawner { normal: &'static str, ominous: &'static str },
    /// A vault with the key and loot table its template's config names.
    Vault { key: &'static str, loot_table: &'static str },
    /// A bee nest placed by a feature, whose bees come on its first tick.
    Nest,
    /// A block entity with nothing past its id, position and movable flag.
    Plain { id: &'static str },
}

impl EntityKind {
    /// The block entity id the game saves, `None` for a spring, which is a tick and no entity.
    pub fn id(&self) -> Option<&'static str> {
        Some(match *self {
            Self::Chest { .. } => "Chest",
            Self::Spawner { .. } => "MobSpawner",
            Self::Brushable { .. } => "BrushableBlock",
            Self::Spring => return None,
            Self::Dispenser { .. } => "Dispenser",
            Self::Container { id, .. } => id,
            Self::Bed { .. } => "Bed",
            Self::FlowerPot { .. } => "FlowerPot",
            Self::Cauldron { .. } => "Cauldron",
            Self::Banner { .. } | Self::PatternBanner { .. } => "Banner",
            Self::BrewingStand { .. } => "BrewingStand",
            Self::Skull { .. } => "Skull",
            Self::ItemFrame { .. } => "ItemFrame",
            Self::EndGateway { .. } => "EndGateway",
            Self::TrialSpawner { .. } => "TrialSpawner",
            Self::Vault { .. } => "Vault",
            Self::Nest => "Beehive",
            Self::Plain { id } => id,
        })
    }

    /// The container with a loot table to fill it from when it's first opened. Blocks that
    /// hold no loot stay as they are.
    pub fn with_loot(self, loot_table: &'static str, loot_seed: i32) -> Self {
        match self.id() {
            Some("Chest") => Self::Chest { loot_table, loot_seed },
            Some("Dispenser") => Self::Dispenser { loot_table, loot_seed },
            Some("BrushableBlock") => Self::Brushable { loot_table, loot_seed },
            Some(id @ ("Barrel" | "DecoratedPot")) => Self::Container { id, loot_table, loot_seed },
            _ => self,
        }
    }

    /// Whether the block entity is a container that can take a loot table: those a structure
    /// template's placement draws a loot seed for (sub_D85E1A0 at 0xD8602A6: chests, barrels,
    /// dispensers and decorated pots in seed 12345's trial chambers, not their hoppers).
    pub fn holds_loot(&self) -> bool {
        matches!(
            self.id(),
            Some("Chest" | "Barrel" | "Dispenser" | "DecoratedPot" | "BrushableBlock")
        )
    }
}

impl Writes {
    /// The block entities this origin placed in `slot`.
    pub fn entities(&self, slot: usize) -> &[BlockEntity] {
        &self.entities[slot]
    }

    /// The blocks this origin placed in `slot` with water in them.
    pub fn water(&self, slot: usize) -> &[u32] {
        &self.water[slot]
    }

    /// Applies what the origin placed in `slot` to a chunk.
    pub fn apply(&self, slot: usize, chunk: &mut Patch) {
        for &(index, block, replaces) in &self.slots[slot] {
            let index = index as usize;
            if replaces > 0 && !self.replaces[usize::from(replaces) - 1].contains(&chunk.at(index)) {
                continue;
            }
            chunk.set(index, block);
        }
    }
}

/// Block states the feature world itself needs.
#[derive(Debug, Clone, Copy)]
pub struct WorldBlocks {
    pub air: u16,
    pub bedrock: u16,
    pub water: u16,
    pub flowing_water: u16,
    pub lava: u16,
    pub flowing_lava: u16,
    pub stone: u16,
    pub dirt: u16,
    pub coarse_dirt: u16,
    pub grass: u16,
    pub cobblestone: u16,
    pub mossy_cobblestone: u16,
    pub spawner: u16,
    /// Facing south, west, north and east.
    pub chests: [u16; 4],
    pub suspicious_sand: u16,
    pub waterlily: u16,
}

impl WorldBlocks {
    pub fn solid(&self, registry: &Registry, block: u16) -> bool {
        let flags = registry.solid_flags(|| {
            (0..registry.len()).map(|state| self.solid_uncached(registry, state as u16)).collect()
        });
        flags.get(usize::from(block)).copied().unwrap_or(false)
    }

    fn solid_uncached(&self, registry: &Registry, block: u16) -> bool {
        if [self.air, self.water, self.flowing_water, self.lava, self.flowing_lava].contains(&block)
        {
            return false;
        }
        let Some(state) = registry.state(block) else { return false };
        // A carpet isn't solid either: a mangrove's moss carpet on its roots leaves
        // `above_top_solid` at the carpet's own height.
        if is_soil_plant(&state.name)
            || registry.has_tag(block, "leaves")
            || state.name.ends_with("_carpet")
        {
            return false;
        }
        !matches!(
            state.name.as_str(),
            "minecraft:snow_layer"
                | "minecraft:vine"
                | "minecraft:seagrass"
                | "minecraft:kelp"
                | "minecraft:waterlily"
                | "minecraft:deadbush"
                | "minecraft:reeds"
                | "minecraft:web"
                | "minecraft:fire"
                | "minecraft:torch"
                | "minecraft:brown_mushroom"
                | "minecraft:red_mushroom"
                | "minecraft:mangrove_propagule"
        )
    }
}

/// What every origin shares.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    pub registry: &'a Registry,
    pub rules: &'a Rules,
    pub blocks: WorldBlocks,
    pub neighbour: &'a dyn Fn(i32, i32) -> Arc<Base>,
    /// A chunk's terrain before structures and features, whose height map BDS's features read.
    pub raw: &'a dyn Fn(i32, i32) -> Arc<Base>,
    /// A chunk with its structures, before any feature.
    pub before: &'a dyn Fn(i32, i32) -> Arc<Base>,
    pub noise: &'a dyn Fn(f32, f32) -> f32,
    pub flower_noise: &'a dyn Fn(f32, f32) -> f32,
    pub temperature: &'a dyn Fn(u16, i32, i32, i32) -> f32,
    pub preliminary_surface: &'a dyn Fn(i32, i32) -> i32,
    /// Places the structures' feature pieces of an origin chunk before its rules.
    pub structure_features: &'a dyn Fn(&mut FeatureWorld<'_>, i32, i32),
    /// Whether a block is inside the box of a structure start, where fossils and geodes keep
    /// out.
    pub inside_structure: &'a dyn Fn(i32, i32, i32) -> bool,
}

/// The blocks one origin chunk's features read and write.
/// A running world a feature is placed into outside generation, as BDS places a sapling's tree.
/// Blocks are worldgen state indices; `None` is a block outside a loaded chunk, which the
/// feature sees as BDS sees an unloaded one.
pub trait LiveWorld {
    fn block(&mut self, x: i32, y: i32, z: i32) -> Option<u16>;
    fn biome(&mut self, x: i32, y: i32, z: i32) -> Option<u16>;
    /// The y above the column's highest fully opaque block.
    fn height(&mut self, x: i32, z: i32) -> i32;
}

pub struct FeatureWorld<'a> {
    context: Context<'a>,
    /// The running world, when placing outside generation, and every block set into it in
    /// placement order: a position may come more than once, the last winning.
    live: Option<&'a mut dyn LiveWorld>,
    placed: Vec<([i32; 3], u16)>,
    /// The block entities placed into the live world, in placement order.
    live_entities: Vec<BlockEntity>,
    pub blocks: WorldBlocks,
    origin_x: i32,
    origin_z: i32,
    origin: Arc<Base>,
    population: Mt,
    /// The seed of the current rule's feature random, which template features seed their
    /// integrity random with.
    feature_seed: u32,
    /// The blocks set so far, by chunk.
    overlay: Vec<Overlay>,
    tops: HashMap<(i32, i32), i32>,
    last_base: Option<((i32, i32), Arc<Base>)>,
    last_raw: Option<((i32, i32), Arc<Base>)>,
    writes: Writes,
    /// What the block being set may replace, as a `Writes` placement names it.
    replaces: u16,
    population_seed: u32,
    /// `variable.originx/y/z` of the rules' Molang: the chunk's corner as a biome's pass starts,
    /// then wherever a scatter feature was last placed, which BDS writes there and leaves.
    molang_origin: [i32; 3],
    /// Whether a scatter feature has been placed in the biome and pass being run. BDS's Molang
    /// gets what its biome tag queries read from the first one, after that one's own expressions
    /// are set up, so the first sees no tag.
    biome_source: bool,
    /// The stand-in for the thread-local random BDS shuffles some faces with.
    shuffle: Option<Mt>,
}

/// The blocks an origin set in one chunk, kept by layer of 16 blocks' height: an origin sets
/// blocks in few of a chunk's layers, and the rest take no memory.
struct Overlay {
    chunk: (i32, i32),
    /// `UNSET` where no block was set.
    layers: [Option<Box<[u16; LAYER]>>; HEIGHT / 16],
}

const LAYER: usize = 16 * 16 * 16;

impl Overlay {
    fn get(&self, index: usize) -> Option<u16> {
        let block = self.layers[index / LAYER].as_ref()?[index % LAYER];
        (block != UNSET).then_some(block)
    }

    fn set(&mut self, index: usize, block: u16) {
        let layer = self.layers[index / LAYER].get_or_insert_with(|| Box::new([UNSET; LAYER]));
        layer[index % LAYER] = block;
    }
}

/// Blocks with no sturdy face, by name without the namespace.
pub(super) fn is_thin(name: &str) -> bool {
    const SUFFIXES: [&str; 27] = [
        "_slab",
        "_stairs",
        "_fence",
        "_fence_gate",
        "_wall",
        "_pane",
        "_door",
        "_trapdoor",
        "_carpet",
        "_button",
        "_pressure_plate",
        "_sign",
        "_hanging_sign",
        "_bud",
        "_candle",
        "candle",
        "_rail",
        "rail",
        "_torch",
        "_lantern",
        "lantern",
        "_coral",
        "_coral_fan",
        "_wall_fan",
        "_head",
        "_skull",
        "_bars",
    ];
    matches!(
        name,
        "glow_lichen"
            | "sculk_vein"
            | "vine"
            | "pointed_dripstone"
            | "cave_vines"
            | "cave_vines_body_with_berries"
            | "cave_vines_head_with_berries"
            | "spore_blossom"
            | "azalea"
            | "flowering_azalea"
            | "big_dripleaf"
            | "small_dripleaf_block"
            | "hanging_roots"
            | "moss_carpet"
            | "pale_moss_carpet"
            | "pale_hanging_moss"
            | "amethyst_cluster"
            | "chain"
            | "iron_chain"
            | "web"
            | "ladder"
            | "lever"
            | "snow_layer"
            | "bed"
            | "cake"
            | "flower_pot"
            | "end_rod"
            | "lightning_rod"
            | "scaffolding"
            | "bamboo"
            | "cactus"
            | "chest"
            | "trapped_chest"
            | "ender_chest"
            | "enchanting_table"
            | "daylight_detector"
            | "daylight_detector_inverted"
            | "sculk_sensor"
            | "calibrated_sculk_sensor"
            | "sculk_shrieker"
            | "farmland"
            | "grass_path"
            | "dirt_path"
            | "mud"
            | "soul_sand"
            | "honey_block"
    ) || SUFFIXES.iter().any(|suffix| name.ends_with(suffix))
}

impl<'a> FeatureWorld<'a> {
    pub fn new(origin_x: i32, origin_z: i32, context: Context<'a>) -> Self {
        Self {
            context,
            live: None,
            placed: Vec::new(),
            live_entities: Vec::new(),
            blocks: context.blocks,
            origin_x,
            origin_z,
            origin: (context.neighbour)(origin_x, origin_z),
            population: Mt::new(0),
            feature_seed: 0,
            overlay: Vec::new(),
            tops: HashMap::new(),
            last_base: None,
            last_raw: None,
            writes: Writes::default(),
            replaces: 0,
            population_seed: 0,
            molang_origin: [origin_x * 16, 0, origin_z * 16],
            biome_source: false,
            shuffle: None,
        }
    }

    pub fn finish(self) -> Writes {
        self.writes
    }

    /// A world placing into `live` around the chunk `origin`, outside generation.
    pub fn live(origin: (i32, i32), context: Context<'a>, live: &'a mut dyn LiveWorld) -> Self {
        Self { live: Some(live), biome_source: true, ..Self::new(origin.0, origin.1, context) }
    }

    /// The blocks placed into the live world, in placement order, and their block entities.
    pub fn placed(self) -> (Vec<([i32; 3], u16)>, Vec<BlockEntity>) {
        (self.placed, self.live_entities)
    }

    pub fn registry(&self) -> &'a Registry {
        self.context.registry
    }

    /// The origin's stand-in for BDS's thread-local random, seeded from its population seed.
    pub(super) fn shuffle_random(&mut self) -> &mut Mt {
        let seed = self.population_seed ^ 0x9E37_79B9;
        self.shuffle.get_or_insert_with(|| Mt::new(seed))
    }

    /// A scatter feature placed at a spot: the rules' Molang origin from here on. Whether this
    /// scatter's Molang reads biome tags, which the first of a biome and pass doesn't.
    pub(super) fn scattered_at(&mut self, position: [i32; 3]) -> bool {
        self.molang_origin = position;
        std::mem::replace(&mut self.biome_source, true)
    }

    pub(super) fn feature_seed(&self) -> u32 {
        self.feature_seed
    }

    pub(super) fn inside_structure(&self, x: i32, y: i32, z: i32) -> bool {
        (self.context.inside_structure)(x, y, z)
    }

    pub(super) fn feature(&self, id: &str) -> Option<&'a dyn Feature> {
        let rules: &'a Rules = self.context.rules;
        rules.features().get(id).map(|feature| &**feature)
    }

    /// The temperature at a block, as features see it.
    pub(super) fn temperature(&mut self, x: i32, y: i32, z: i32) -> f32 {
        match self.biome(x, y, z) {
            Some(biome) => (self.context.temperature)(biome, x, y, z),
            None => 1.0,
        }
    }

    pub(super) fn flower_noise(&self, x: f32, z: f32) -> f32 {
        (self.context.flower_noise)(x, z)
    }

    pub(super) fn preliminary_surface(&self, x: i32, z: i32) -> i32 {
        (self.context.preliminary_surface)(x, z)
    }

    /// Evaluates a rule's iteration count at an origin, where noise is available.
    fn eval_at(&mut self, expression: &Expr, origin: [f32; 3]) -> f32 {
        let noise = self.context.noise;
        let population = &mut self.population;
        let mut draw = || population.float();
        let mut env = Env { origin, noise: Some(noise), random: Some(&mut draw), ..Env::default() };
        expression.eval(&mut env)
    }

    fn index(x: i32, y: i32, z: i32) -> usize {
        ((y - MIN_Y) as usize) << 8 | ((z & 15) as usize) << 4 | (x & 15) as usize
    }

    fn base(&mut self, chunk: (i32, i32)) -> &Arc<Base> {
        let current = self.last_base.as_ref().is_some_and(|(at, _)| *at == chunk);
        if !current {
            self.last_base = Some((chunk, (self.context.neighbour)(chunk.0, chunk.1)));
        }
        &self.last_base.as_ref().expect("just set").1
    }

    /// The block at a position, or `None` outside the world's height or the origin's view.
    pub fn block(&mut self, x: i32, y: i32, z: i32) -> Option<u16> {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return None;
        }
        let index = Self::index(x, y, z);
        let chunk = (x >> 4, z >> 4);
        if !self.in_view(chunk) {
            return None;
        }
        if let Some(block) = self.overlay(chunk).and_then(|overlay| overlay.get(index)) {
            return Some(block);
        }
        if let Some(live) = self.live.as_mut() {
            return live.block(x, y, z);
        }
        crate::timing::sections::read(chunk, index >> 12);
        Some(self.base(chunk).chunk.at(index))
    }

    /// Whether the block at a spot holds water in its liquid layer: a structure's or a
    /// template's, or a block that took a water source's place and can hold it.
    pub(super) fn wet_at(&mut self, x: i32, y: i32, z: i32) -> bool {
        if self.live.is_some() {
            return false;
        }
        let Some(block) = self.block(x, y, z) else { return false };
        if block == self.blocks.air || !self.context.registry.holds_liquid(block) {
            return false;
        }
        let (chunk, index) = ((x >> 4, z >> 4), Self::index(x, y, z));
        self.base(chunk).waterlogged(index) || self.raw(chunk).chunk.at(index) == self.blocks.water
    }

    /// A chunk's terrain before structures and features.
    fn raw(&mut self, chunk: (i32, i32)) -> &Arc<Base> {
        if self.last_raw.as_ref().is_none_or(|(at, _)| *at != chunk) {
            self.last_raw = Some((chunk, (self.context.raw)(chunk.0, chunk.1)));
        }
        &self.last_raw.as_ref().expect("just set").1
    }

    fn overlay(&self, chunk: (i32, i32)) -> Option<&Overlay> {
        self.overlay.iter().find(|overlay| overlay.chunk == chunk)
    }

    /// Whether a chunk is in the 3 x 3 view around the origin that BDS decorates through. It
    /// drops blocks set outside it.
    fn in_view(&self, chunk: (i32, i32)) -> bool {
        self.live.is_some()
            || (chunk.0 - self.origin_x).abs() <= 1 && (chunk.1 - self.origin_z).abs() <= 1
    }

    /// Places a block. The bedrock floor can never be replaced.
    pub fn set(&mut self, x: i32, y: i32, z: i32, block: u16) {
        if !(MIN_Y..MAX_Y).contains(&y) || !self.in_view((x >> 4, z >> 4)) {
            return;
        }
        if y < MIN_Y + 5 && self.block(x, y, z) == Some(self.blocks.bedrock) {
            return;
        }
        let index = Self::index(x, y, z);
        let chunk = (x >> 4, z >> 4);
        crate::timing::sections::wrote(chunk, index >> 12);
        if self.live.is_some() {
            self.placed.push(([x, y, z], block));
        }
        let slot = match self.overlay.iter().position(|overlay| overlay.chunk == chunk) {
            Some(slot) => slot,
            None => {
                self.overlay.push(Overlay { chunk, layers: Default::default() });
                self.overlay.len() - 1
            }
        };
        self.overlay[slot].set(index, block);

        if self.live.is_some() && block != self.blocks.air && !self.is_water(block)
            && self.context.registry.light_dampening(block) > 0
        {
            let top = self.tops.entry((x, z)).or_insert(y);
            *top = (*top).max(y);
        }
        if self.live.is_none() {
            let (slot_x, slot_z) = (chunk.0 - self.origin_x + 1, chunk.1 - self.origin_z + 1);
            let slot = (slot_x * 3 + slot_z) as usize;
            self.writes.slots[slot].push((index as u32, block, self.replaces));
        }
    }

    /// Leaves water in the block just placed at a spot, as a template's second layer does.
    pub fn set_wet(&mut self, x: i32, y: i32, z: i32) {
        if self.live.is_some() || !(MIN_Y..MAX_Y).contains(&y) || !self.in_view((x >> 4, z >> 4)) {
            return;
        }
        let (slot_x, slot_z) = ((x >> 4) - self.origin_x + 1, (z >> 4) - self.origin_z + 1);
        self.writes.water[(slot_x * 3 + slot_z) as usize].push(Self::index(x, y, z) as u32);
    }

    /// Places a block only an earlier origin's change of the spot can stop: one that replaces just
    /// the blocks in `replaces`, which the spot holds now.
    pub fn replace(&mut self, x: i32, y: i32, z: i32, block: u16, replaces: &Arc<BlockSet>) {
        let known = self.writes.replaces.iter().position(|r| Arc::ptr_eq(r, replaces));
        let index = known.unwrap_or_else(|| {
            self.writes.replaces.push(replaces.clone());
            self.writes.replaces.len() - 1
        });
        self.replaces = index as u16 + 1;
        self.set(x, y, z, block);
        self.replaces = 0;
    }

    /// The chunk height BDS's double plants and vines read, for the chunk holding a column: the y
    /// above the highest block the chunk had before its features, raised to the y of each block
    /// a feature has placed in it. The world's floor for an empty chunk or one out of view.
    pub fn chunk_height(&mut self, x: i32, z: i32) -> i32 {
        if let Some(live) = self.live.as_mut() {
            return live.height(x, z);
        }
        let chunk = (x >> 4, z >> 4);
        if !self.in_view(chunk) {
            return MIN_Y;
        }
        let before = (self.context.before)(chunk.0, chunk.1);
        let base = self.base(chunk).clone();
        let overlay = self.overlay(chunk);
        let mut best = MIN_Y;
        for index in (0..CHUNK_BLOCKS).rev() {
            let y = MIN_Y + (index >> 8) as i32;
            if y < best {
                break;
            }
            let set = overlay.and_then(|overlay| overlay.get(index));
            let block = set.unwrap_or_else(|| base.chunk.at(index));
            if block == self.blocks.air {
                continue;
            }
            if set.is_none() && before.chunk.at(index) == block {
                best = y + 1;
                break;
            }
            best = best.max(y);
        }
        for section in (best - MIN_Y).max(0) as usize >> 4..CHUNK_BLOCKS >> 12 {
            crate::timing::sections::read(chunk, section);
        }
        best
    }

    /// Records a block entity for the chunk it landed in.
    pub fn set_entity(&mut self, entity: BlockEntity) {
        // A feature in the running world hands its block entities to the server with its blocks.
        if self.live.is_some() {
            self.live_entities.push(entity);
            return;
        }
        let [x, _, z] = entity.position;
        let (slot_x, slot_z) = ((x >> 4) - self.origin_x + 1, (z >> 4) - self.origin_z + 1);
        if (0..3).contains(&slot_x) && (0..3).contains(&slot_z) {
            self.writes.entities[(slot_x * 3 + slot_z) as usize].push(entity);
        }
    }

    /// BDS's chunk height map, which `query.heightmap` reads: the y above a column's highest block
    /// that dampens light at all, so water and leaves count. LevelChunk works it out once the
    /// terrain is filled (sub_CFAC760) and again only once the chunk is done; while chunks
    /// generate, setting a block has no BlockSource to update it with (sub_CF8F200 returns
    /// early, as gdb shows for every block placed in seed 12345's spawn area), so features see
    /// the terrain before any structure or feature. In the running world each block placed
    /// that dampens light raises it.
    pub fn heightmap(&mut self, x: i32, z: i32) -> i32 {
        if let Some(live) = self.live.as_mut() {
            let height = live.height(x, z);
            return match self.tops.get(&(x, z)) {
                Some(&placed) => height.max(placed + 1),
                None => height,
            };
        }
        let registry = self.context.registry;
        let air = self.blocks.air;
        let (lx, lz) = ((x & 15) as usize, (z & 15) as usize);
        let raw = self.raw((x >> 4, z >> 4));
        let top = (0..HEIGHT as i32).rev().find(|&y| {
            let block = raw.chunk.local(lx, y, lz);
            block != air && registry.light_dampening(block) > 0
        });
        top.map_or(MIN_Y, |y| y + MIN_Y + 1)
    }

    /// [`Self::heightmap`] taken down through the water on a column, to the ground under a sea.
    pub fn floor_height(&mut self, x: i32, z: i32) -> i32 {
        let mut y = self.heightmap(x, z);
        let water = [self.blocks.water, self.blocks.flowing_water];
        while y > MIN_Y {
            let below = if self.live.is_some() {
                self.block(x, y - 1, z)
            } else {
                let raw = &self.last_raw.as_ref().expect("the heightmap reads it").1;
                Some(raw.chunk.local((x & 15) as usize, y - 1 - MIN_Y, (z & 15) as usize))
            };
            if !below.is_some_and(|block| water.contains(&block)) {
                break;
            }
            y -= 1;
        }
        y
    }

    /// The y above a column's highest solid block, looking through leaves. A lily pad's material
    /// blocks motion, so unlike the other plants it stops the scan.
    pub fn above_top_solid(&mut self, x: i32, z: i32) -> i32 {
        let lily = self.blocks.waterlily;
        for y in (MIN_Y..MAX_Y).rev() {
            match self.block(x, y, z) {
                Some(block) if self.solid_material(block) || block == lily => return y + 1,
                Some(_) => {}
                None => return MIN_Y,
            }
        }
        MIN_Y
    }

    /// The biome at a position, or `None` outside the world's height.
    pub fn biome(&mut self, x: i32, y: i32, z: i32) -> Option<u16> {
        if !(MIN_Y..MAX_Y).contains(&y) {
            return None;
        }
        if let Some(live) = self.live.as_mut() {
            return live.biome(x, y, z);
        }
        Some(self.base((x >> 4, z >> 4)).biome(x & 15, y, z & 15))
    }

    /// The tags of the biome at a position.
    pub fn biome_tags(&mut self, x: i32, y: i32, z: i32) -> &'a [String] {
        let tags = self.context.rules.biome_tags();
        match self.biome(x, y, z) {
            Some(biome) => tags.get(usize::from(biome)).map_or(&[], Vec::as_slice),
            None => &[],
        }
    }

    fn is_water(&self, block: u16) -> bool {
        block == self.blocks.water || block == self.blocks.flowing_water
    }

    /// Water, and the underwater plants made of it.
    pub fn water_material(&self, block: u16) -> bool {
        let name = self.registry().state(block).map(|state| state.name.as_str());
        self.is_water(block) || matches!(name, Some("minecraft:kelp" | "minecraft:seagrass"))
    }

    /// Whether a block counts as solid. Leaves don't, so `above_top_solid` looks through them.
    pub fn solid_material(&self, block: u16) -> bool {
        self.blocks.solid(self.registry(), block)
    }

    /// Whether a block offers a full face to attach to.
    pub fn sturdy(&self, block: u16) -> bool {
        if block == self.blocks.air || !self.solid_material(block) || self.is_water(block) {
            return false;
        }
        let name = self.registry().state(block).map_or("", |state| state.name.as_str());
        !is_thin(name.strip_prefix("minecraft:").unwrap_or(name))
    }

    /// Whether a water plant can stand on a block.
    pub fn holds_plant(&self, block: u16, plant: WaterPlant) -> bool {
        self.registry().holds_plant(block, plant)
    }

    /// A dead bush's ground: sand, a dirt other than farmland, and terracotta plain or dyed but
    /// not glazed.
    pub fn dead_bush_soil(&self, block: u16) -> bool {
        let registry = self.registry();
        let name = registry.state(block).map_or("", |state| state.name.as_str());
        registry.has_tag(block, "sand")
            || registry.has_tag(block, "dirt") && name != "minecraft:farmland"
            || name == "minecraft:hardened_clay"
            || name.ends_with("_terracotta") && !name.ends_with("_glazed_terracotta")
    }
}

/// What reads a chunk's blocks, packed or in one array.
pub trait ChunkBlocks {
    /// By local height, `y - MIN_Y`.
    fn local(&self, x: usize, y: i32, z: usize) -> u16;
}

impl ChunkBlocks for Base {
    fn local(&self, x: usize, y: i32, z: usize) -> u16 {
        self.chunk.local(x, y, z)
    }
}

impl ChunkBlocks for Building {
    fn local(&self, x: usize, y: i32, z: usize) -> u16 {
        self.chunk.local(x, y, z)
    }
}

impl ChunkBlocks for Arc<Base> {
    fn local(&self, x: usize, y: i32, z: usize) -> u16 {
        self.chunk.local(x, y, z)
    }
}
