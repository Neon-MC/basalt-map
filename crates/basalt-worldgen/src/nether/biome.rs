//! The Nether's biomes come from a small node graph (NodeGraphBiomeSource, built in
//! sub_515FDF0): four climate noises at quarter resolution, the nearest climate among the
//! biomes with minecraft:multinoise_generation_rules, then a 4x Voronoi zoom to blocks. It's
//! two-dimensional: a column has one biome at every height.

use std::collections::HashMap;
use crate::vfs as fs;
use std::path::Path;

use serde_json::Value;

use crate::noise::LegacyOctaves;
use crate::rand::Mt;

/// The old biome layers' LCG.
const LCG_MUL: i64 = 0x5851_F42D_4C95_7F2D;
const LCG_ADD: i64 = 0x1405_7B7E_F767_814F;
/// The zoom node's salt, 0x86BAB6D7626F4BD8.
const ZOOM_SALT: i64 = -0x7945_4928_9D90_B428;

fn mix(a: i64, b: i64) -> i64 {
    a.wrapping_mul(a.wrapping_mul(LCG_MUL).wrapping_add(LCG_ADD)).wrapping_add(b)
}

/// One climate channel: two sets of two old-style octaves, the second sampled at a slightly
/// larger scale (sub_519BEF0, sub_519C330).
struct Climate {
    a: LegacyOctaves,
    b: LegacyOctaves,
    scale: f32,
    value_scale: f32,
}

impl Climate {
    /// Channel `channel`: its own random on the seed's low 32 bits plus the channel.
    fn new(seed: i64, channel: i32) -> Self {
        const OCTAVES: usize = 2;
        let mut random = Mt::new((seed as i32).wrapping_add(channel) as u32);
        let a = LegacyOctaves::new(&mut random, OCTAVES);
        let b = LegacyOctaves::new(&mut random, OCTAVES);
        // Each set is normalised by one over the sum of 2^i over its octaves.
        let scale = 1.0 / 3.0f32;
        let value_scale = 0.16666667 / ((1.0 / (OCTAVES as f64 + 1.0) + 1.0) * 0.1) as f32;
        Self { a, b, scale, value_scale }
    }

    fn at(&self, qx: i32, qz: i32) -> f32 {
        let (x, z) = (qx as f32, qz as f32);
        let a = self.a.sample(x * 0.015625, 0.0, z * 0.015625) * self.scale;
        let b =
            self.b.sample((x * 1.0181268) * 0.015625, 0.0, (z * 1.0181268) * 0.015625) * self.scale;
        (b + a) * self.value_scale
    }
}

/// A biome's climate target.
#[derive(Debug, Clone, Copy)]
pub(super) struct NetherBiome {
    pub id: u16,
    temperature: f32,
    humidity: f32,
    altitude: f32,
    weirdness: f32,
    weight: f32,
}

pub(super) struct BiomeSource {
    climate: [Climate; 4],
    pub biomes: Vec<NetherBiome>,
    zoom_seed: i64,
}

impl BiomeSource {
    pub fn new(seed: i64, dir: &Path, ids: &HashMap<String, u16>) -> Result<Self, String> {
        let climate = std::array::from_fn(|channel| Climate::new(seed, channel as i32));
        let t = mix(seed, ZOOM_SALT);
        let t = mix(t, ZOOM_SALT);
        let zoom_seed = mix(t, ZOOM_SALT);
        let mut biomes = Vec::new();
        let entries = fs::read_dir(dir).map_err(|e| e.to_string())?;
        for entry in entries {
            let path = entry.map_err(|e| e.to_string())?.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            let Some(name) = name.strip_suffix(".biome.json") else { continue };
            let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
            let file: Value = serde_json::from_str(&text).map_err(|e| format!("{name}: {e}"))?;
            let components = &file["minecraft:biome"]["components"];
            // BDS keeps the rules whose dimension is the Nether (sub_515FDF0); in the vanilla
            // data those are the biomes tagged nether, as some Overworld ones carry old rules.
            let rules = &components["minecraft:multinoise_generation_rules"];
            let tags = components["minecraft:tags"]["tags"].as_array();
            let nether = tags.is_some_and(|t| t.iter().any(|t| t == "nether"));
            if rules.is_null() || !nether {
                continue;
            }
            let id = *ids.get(name).ok_or_else(|| format!("no biome id for {name}"))?;
            let f = |key: &str| rules[key].as_f64().unwrap_or(0.0) as f32;
            biomes.push(NetherBiome {
                id,
                temperature: f("target_temperature"),
                humidity: f("target_humidity"),
                altitude: f("target_altitude"),
                weirdness: f("target_weirdness"),
                weight: f("weight"),
            });
        }
        if biomes.is_empty() {
            return Err("no Nether biome has multinoise rules".into());
        }
        // The first biome in the registry wins a tie.
        biomes.sort_by_key(|b| b.id);
        Ok(Self { climate, biomes, zoom_seed })
    }

    /// The biome nearest the climate at a quarter position (sub_519CB70): the weight counts as
    /// a fifth, squared distance.
    fn pick(&self, qx: i32, qz: i32) -> u16 {
        let [t, h, a, w] = [0, 1, 2, 3].map(|c| self.climate[c].at(qx, qz));
        let mut best = (self.biomes[0].id, 0.0f32);
        for (i, b) in self.biomes.iter().enumerate() {
            let d = (t - b.temperature) * (t - b.temperature)
                + (h - b.humidity) * (h - b.humidity)
                + (a - b.altitude) * (a - b.altitude)
                + (w - b.weirdness) * (w - b.weirdness)
                + b.weight * b.weight;
            if i == 0 || d < best.1 {
                best = (b.id, d);
            }
        }
        best.0
    }

    /// Every column's biome of a chunk, index `z << 4 | x`: Java's old Voronoi zoom, in float,
    /// over the quarter grid.
    pub fn fill(&self, chunk_x: i32, chunk_z: i32, out: &mut [u16; 256]) {
        let mut picked: HashMap<(i32, i32), u16> = HashMap::new();
        let mut at = |qx, qz| *picked.entry((qx, qz)).or_insert_with(|| self.pick(qx, qz));
        for z in 0..16 {
            for x in 0..16 {
                out[(z << 4 | x) as usize] = self.zoom(chunk_x * 16 + x, chunk_z * 16 + z, &mut at);
            }
        }
    }

    /// The biome of a block column.
    pub fn column(&self, x: i32, z: i32) -> u16 {
        self.zoom(x, z, &mut |qx, qz| self.pick(qx, qz))
    }

    fn zoom(&self, x: i32, z: i32, at: &mut impl FnMut(i32, i32) -> u16) -> u16 {
        let (i, j) = (x - 2, z - 2);
        let (k, l) = (i >> 2, j >> 2);
        // The four corners' jitter, x then z each.
        let mut offsets = [(0.0f32, 0.0f32); 4];
        for (c, offset) in offsets.iter_mut().enumerate() {
            let cx = i64::from((k << 2) + if c & 1 != 0 { 4 } else { 0 });
            let cz = i64::from((l << 2) + if c & 2 != 0 { 4 } else { 0 });
            let mut r = mix(mix(mix(mix(self.zoom_seed, cx), cz), cx), cz);
            let mut dx = ((((r >> 24) & 1023) as f32 * 0.0009765625) + -0.5) * 3.6;
            r = mix(r, self.zoom_seed);
            let mut dz = ((((r >> 24) & 1023) as f32 * 0.0009765625) + -0.5) * 3.6;
            if c & 1 != 0 {
                dx += 4.0;
            }
            if c & 2 != 0 {
                dz += 4.0;
            }
            *offset = (dx, dz);
        }
        let (fx, fz) = ((i & 3) as f32, (j & 3) as f32);
        let d = offsets.map(|(ox, oz)| (ox - fx) * (ox - fx) + (oz - fz) * (oz - fz));
        if d[0] < d[1] && d[0] < d[2] && d[0] < d[3] {
            at(k, l)
        } else if d[1] < d[0] && d[1] < d[2] && d[1] < d[3] {
            at(k + 1, l)
        } else if d[2] < d[0] && d[2] < d[1] && d[2] < d[3] {
            at(k, l + 1)
        } else {
            at(k + 1, l + 1)
        }
    }
}
