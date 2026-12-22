//! The data-driven features the Nether's rules place: the soul sand ore, and the scatter
//! features that put fungi, roots and sprouts in air.

use std::collections::BTreeMap;
use crate::vfs as fs;
use std::path::Path;

use serde_json::Value;

use super::Nether;
use super::decorate::Region;
use super::rules::coordinate_order;
use crate::blocks::Registry;
use crate::overworld::ore::vein;
use crate::rand::Mt;

fn read(data: &Path, id: &str) -> Result<Value, String> {
    let name = id.trim_start_matches("minecraft:");
    let path = data.join("vanilla/features").join(format!("{name}.json"));
    let text = fs::read_to_string(&path).map_err(|e| format!("feature {id}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("feature {id}: {e}"))
}

/// A block given by name, or by name and states.
fn block(registry: &Registry, value: &Value) -> Result<u16, String> {
    let (name, states) = match value {
        Value::String(name) => (name.as_str(), BTreeMap::new()),
        _ => {
            let name = value["name"].as_str().unwrap_or("");
            let states = value["states"].as_object().map_or_else(BTreeMap::new, |s| {
                s.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
            });
            (name, states)
        }
    };
    registry.lookup(name, &states).ok_or_else(|| format!("block {name} is missing"))
}

/// A minecraft:ore_feature: a vein whose blocks become the first replace rule's block that
/// may replace them. Only replace rules without states, as the Nether's file has.
pub(super) struct Ore {
    count: i32,
    rules: Vec<(u16, Vec<u16>)>,
}

impl Ore {
    pub fn load(registry: &Registry, data: &Path, id: &str) -> Result<Self, String> {
        let file = read(data, id)?;
        let f = &file["minecraft:ore_feature"];
        let mut rules = Vec::new();
        for rule in f["replace_rules"].as_array().into_iter().flatten() {
            let place = block(registry, &rule["places_block"])?;
            let mut replace = Vec::new();
            for m in rule["may_replace"].as_array().into_iter().flatten() {
                if m["states"].as_object().is_some_and(|s| !s.is_empty()) {
                    return Err(format!("feature {id}: replace states aren't supported"));
                }
                let name = m.as_str().or_else(|| m["name"].as_str()).unwrap_or("");
                replace.extend_from_slice(registry.states_of(name));
            }
            rules.push((place, replace));
        }
        Ok(Self { count: f["count"].as_i64().unwrap_or(0) as i32, rules })
    }

    pub fn place(&self, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        vein(self.count, x, y, z, random, |_, [bx, by, bz]| {
            let current = r.at(bx, by, bz);
            if let Some((place, _)) = self
                .rules
                .iter()
                .find(|(place, replace)| replace.contains(&current) && current != *place)
            {
                r.set(bx, by, bz, *place);
            }
        });
    }
}

/// A minecraft:scatter_feature of a minecraft:single_block_feature putting a Nether plant in
/// air.
pub(super) struct PlantScatter {
    iterations: i32,
    order: [usize; 3],
    /// Triangle extents around the input position.
    axes: [[i32; 2]; 3],
    block: u16,
}

impl PlantScatter {
    pub fn load(registry: &Registry, data: &Path, id: &str) -> Result<Self, String> {
        let file = read(data, id)?;
        let f = &file["minecraft:scatter_feature"];
        let bad = |what: &str| format!("feature {id}: {what} isn't supported");
        let order = f["coordinate_eval_order"].as_str().and_then(coordinate_order);
        let order =
            order.filter(|_| f["project_input_to_floor"] != true).ok_or_else(|| bad("form"))?;
        let mut axes = [[0; 2]; 3];
        for (i, key) in ["x", "y", "z"].iter().enumerate() {
            let a = &f[*key];
            if a["distribution"] != "triangle" {
                return Err(bad("distribution"));
            }
            let e = &a["extent"];
            axes[i] = [e[0].as_i64().unwrap_or(0) as i32, e[1].as_i64().unwrap_or(0) as i32];
        }
        let places = f["places_feature"].as_str().unwrap_or("");
        let single = read(data, places)?;
        let s = &single["minecraft:single_block_feature"];
        let may = s["may_replace"].as_array().cloned().unwrap_or_default();
        if may.len() != 1 || may[0] != "minecraft:air" {
            return Err(format!("feature {places}: may_replace isn't supported"));
        }
        let block = block(registry, &s["places_block"])?;
        let iterations = f["iterations"].as_i64().unwrap_or(0) as i32;
        Ok(Self { iterations, order, axes, block })
    }

    /// Iterations tries at triangle offsets, each with one draw for the block choice (BDS
    /// draws it even for a single block); the plant goes in air on a block it can stand on.
    pub fn place(&self, n: &Nether, r: &mut Region, x: i32, y: i32, z: i32, random: &mut Mt) {
        // The ground is the huge fungus' (nylium, soul soil or a dirt block): every fungus, root
        // and sprout of 1,500 in two BDS worlds of seed 12345 stands on nylium or soul soil.
        let base = [x, y, z];
        for _ in 0..self.iterations {
            let mut pos = [0; 3];
            for &a in &self.order {
                let [lo, hi] = self.axes[a];
                let d = hi - lo;
                pos[a] = base[a] + lo + random.int_n(d / 2 + 1) + random.int_n(d - d / 2 + 1);
            }
            random.next_u32();
            let [px, py, pz] = pos;
            if r.at(px, py, pz) == n.ids.air && n.grows_fungus(r.at(px, py - 1, pz)) {
                r.set(px, py, pz, self.block);
            }
        }
    }
}
