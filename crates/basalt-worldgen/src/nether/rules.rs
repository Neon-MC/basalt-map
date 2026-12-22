//! The Nether biomes' feature rules, which postProcess runs through the generator's rule step
//! (sub_5163DB0): for each pass, the rules of the origin's one biome, with no per-position
//! biome check. Each rule draws its positions and its feature from randoms of its own, seeded
//! from the origin's population seed and the rule's name, as in the Overworld.

use std::collections::HashMap;
use crate::vfs as fs;
use std::path::Path;
use std::sync::Arc;

use serde_json::Value;

use super::Nether;
use super::decorate::Region;
use super::plants::{Ore, PlantScatter};
use crate::biome::Def;
use crate::overworld::feature::{
    PASSES, filter_accepts, population_seed, rule_hash, rule_seed, strip_comments,
};
use crate::rand::Mt;

/// A feature the Nether's rules place.
pub(super) enum Place {
    HugeCrimsonFungus,
    HugeWarpedFungus,
    WeepingVines,
    TwistingVines,
    Delta,
    BasaltColumns,
    BasaltPillar,
    Fossil,
    Ore(Ore),
    Plants(PlantScatter),
}

/// Each biome's rules, by pass.
pub(super) type BiomeRules = HashMap<u16, Vec<Vec<Arc<Rule>>>>;

pub(super) struct Rule {
    hash: u32,
    place: Place,
    iterations: i32,
    /// Math.Random(lo, hi) iterations, drawn per origin from the population random.
    random_iterations: Option<[f32; 2]>,
    /// The scatter chance numerator and denominator; 0 places every time.
    chance: (i32, i32),
    order: [usize; 3],
    /// Uniform [lo, hi) offsets from the chunk corner (y from 0); lo == hi is a constant.
    axes: [[i32; 2]; 3],
}

pub(super) fn coordinate_order(text: &str) -> Option<[usize; 3]> {
    Some(match text {
        "xyz" => [0, 1, 2],
        "xzy" => [0, 2, 1],
        "yxz" => [1, 0, 2],
        "yzx" => [1, 2, 0],
        "zxy" => [2, 0, 1],
        "zyx" => [2, 1, 0],
        _ => return None,
    })
}

/// "Math.Random(lo, hi)", the only Molang the Nether's rules use.
fn random_iterations(text: &str) -> Option<[f32; 2]> {
    let text: String = text.chars().filter(|c| *c != ' ').collect::<String>().to_lowercase();
    let args = text.strip_prefix("math.random(")?.strip_suffix(')')?;
    let (lo, hi) = args.split_once(',')?;
    Some([lo.parse().ok()?, hi.parse().ok()?])
}

/// A constant or uniform axis.
fn axis(value: &Value) -> Option<[i32; 2]> {
    if let Some(c) = value.as_i64() {
        return Some([c as i32, c as i32]);
    }
    if value["distribution"] != "uniform" {
        return None;
    }
    let extent = value["extent"].as_array()?;
    Some([extent.first()?.as_i64()? as i32, extent.get(1)?.as_i64()? as i32])
}

/// The feature a rule places, `None` when the Nether doesn't build it.
fn feature(n: &Nether, data: &Path, id: &str) -> Result<Option<Place>, String> {
    Ok(Some(match id {
        "minecraft:_huge_crimson_fungus_feature" => Place::HugeCrimsonFungus,
        "minecraft:_huge_warped_fungus_feature" => Place::HugeWarpedFungus,
        "minecraft:_weeping_vines_cluster_feature" => Place::WeepingVines,
        "minecraft:_twisting_vines_cluster_feature" => Place::TwistingVines,
        "minecraft:delta_feature" => Place::Delta,
        "minecraft:basalt_columns_feature" => Place::BasaltColumns,
        "minecraft:_basalt_pillar_feature" => Place::BasaltPillar,
        "minecraft:nether_fossil_feature" => Place::Fossil,
        "minecraft:nether_soul_sand_underground_feature" => {
            Place::Ore(Ore::load(&n.registry, data, id)?)
        }
        "minecraft:crimson_fungus_scatter_feature"
        | "minecraft:warped_fungus_scatter_feature"
        | "minecraft:crimson_roots_scatter_feature"
        | "minecraft:warped_roots_scatter_feature"
        | "minecraft:nether_sprouts_scatter_feature" => {
            Place::Plants(PlantScatter::load(&n.registry, data, id)?)
        }
        _ => return Ok(None),
    }))
}

/// Reads the feature rules and gives the ones the Nether builds to the Nether biomes their
/// filter takes, by pass, in file name order.
pub(super) fn load(
    n: &Nether,
    data: &Path,
    defs: &HashMap<String, Def>,
    ids: &HashMap<String, u16>,
) -> Result<BiomeRules, String> {
    let dir = data.join("vanilla/feature_rules");
    let mut files: Vec<_> = fs::read_dir(&dir)
        .map_err(|e| e.to_string())?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "json"))
        .collect();
    files.sort();
    let mut out: HashMap<u16, Vec<Vec<Arc<Rule>>>> = HashMap::new();
    for path in files {
        let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let file: Value = serde_json::from_str(&strip_comments(&text))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        let r = &file["minecraft:feature_rules"];
        let name = r["description"]["identifier"].as_str().unwrap_or("").to_string();
        let places = r["description"]["places_feature"].as_str().unwrap_or("");
        let Some(pass) = PASSES.iter().position(|p| r["conditions"]["placement_pass"] == *p) else {
            continue;
        };
        let Some(place) = feature(n, data, places)? else { continue };
        let dist = &r["distribution"];
        let bad = |what: &str| format!("rule {name}: {what} isn't supported");
        let (iterations, random) = match &dist["iterations"] {
            Value::String(s) => (0, Some(random_iterations(s).ok_or_else(|| bad("iterations"))?)),
            v => (v.as_i64().ok_or_else(|| bad("iterations"))? as i32, None),
        };
        let mut chance = (0, 0);
        if let Some(s) = dist.get("scatter_chance") {
            let numerator = s["numerator"].as_i64().unwrap_or(0) as i32;
            let denominator = s["denominator"].as_i64().unwrap_or(0) as i32;
            if denominator <= 0 {
                return Err(bad("scatter chance"));
            }
            chance = (numerator, denominator);
        }
        let mut rule_order = [0, 2, 1];
        if let Some(text) = dist["coordinate_eval_order"].as_str() {
            rule_order = coordinate_order(text).ok_or_else(|| bad("coordinate order"))?;
        }
        let mut axes = [[0; 2]; 3];
        for (i, key) in ["x", "y", "z"].iter().enumerate() {
            axes[i] = axis(&dist[*key]).ok_or_else(|| bad("axis"))?;
        }
        let rule = Arc::new(Rule {
            hash: rule_hash(&name),
            place,
            iterations,
            random_iterations: random,
            chance,
            order: rule_order,
            axes,
        });
        let filter = &r["conditions"]["minecraft:biome_filter"];
        for (biome, &id) in ids {
            let Some(def) = defs.get(biome) else { continue };
            if !def.tags.iter().any(|t| t == "nether") || !filter_accepts(filter, &def.tags)? {
                continue;
            }
            let passes = out.entry(id).or_insert_with(|| vec![Vec::new(); PASSES.len()]);
            passes[pass].push(rule.clone());
        }
    }
    Ok(out)
}

impl Nether {
    /// Runs a biome's feature rules for an origin. `population` is the population random,
    /// which Math.Random iterations draw from.
    pub(super) fn run_rules(
        &self,
        r: &mut Region,
        ox: i32,
        oz: i32,
        biome: u16,
        population: &mut Mt,
    ) {
        let Some(passes) = self.rules.get(&biome) else { return };
        let population_seed = population_seed(self.seed, ox, oz);
        let base = [ox * 16, 0, oz * 16];
        let (mut rule_random, mut feature_random) = (Mt::new(0), Mt::new(0));
        for rule in passes.iter().flatten() {
            let seed = rule_seed(population_seed, rule.hash);
            rule_random.reseed(seed);
            let (num, den) = rule.chance;
            if den > 0 && num != den && rule_random.int_n(den) >= num {
                continue;
            }
            let mut iterations = rule.iterations;
            if let Some([lo, hi]) = rule.random_iterations {
                // As the Overworld evaluates math.random: lo + (hi - lo) * f, rounded.
                iterations = f64::from(lo + (hi - lo) * population.float()).round() as i32;
            }
            feature_random.reseed(seed);
            for _ in 0..iterations {
                let mut pos = [0; 3];
                for &a in &rule.order {
                    let [lo, hi] = rule.axes[a];
                    pos[a] = base[a] + lo;
                    if hi > lo {
                        pos[a] += rule_random.int_n(hi - lo);
                    }
                }
                self.place(r, &rule.place, pos, &mut feature_random);
            }
        }
    }

    fn place(&self, r: &mut Region, place: &Place, [x, y, z]: [i32; 3], random: &mut Mt) {
        match place {
            Place::HugeCrimsonFungus => self.huge_fungus(r, x, y, z, random, &self.crimson),
            Place::HugeWarpedFungus => self.huge_fungus(r, x, y, z, random, &self.warped),
            Place::WeepingVines => self.weeping_vines(r, x, y, z, random),
            Place::TwistingVines => self.twisting_vines(r, x, y, z, random),
            Place::Delta => self.delta(r, x, y, z, random),
            Place::BasaltColumns => self.basalt_columns(r, x, y, z, random),
            Place::BasaltPillar => self.basalt_pillar(r, x, y, z, random),
            Place::Fossil => self.fossil(r, x, y, z, random),
            Place::Ore(ore) => ore.place(r, x, y, z, random),
            Place::Plants(plants) => plants.place(self, r, x, y, z, random),
        }
    }
}
