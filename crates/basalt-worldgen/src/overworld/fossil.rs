//! Fossils, written from Helix's overworld/fossil.go (BDS 1.26.52 FossilFeature, sub_51C0A20):
//! a bone template buried 15 to 24 blocks under the lowest ground over its footprint, inside
//! the chunk, placed twice from the same integrity seed: bone at 0.9, then at 0.1 with bone
//! blocks turned to the ore.

use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;

use super::{MAX_Y, MIN_Y};
use super::feature::{Feature, FeatureWorld};
use super::ore::lookup_block;
use crate::biome::Block;
use crate::blocks::Registry;
use crate::rand::Mt;
use crate::structure::{BlockBox, Mirror, Templates, rotate_pos};

/// BDS's fossil templates in its order (sub_51C05A0).
const TEMPLATES: [&str; 8] = [
    "fossils/fossil_spine_01",
    "fossils/fossil_spine_02",
    "fossils/fossil_spine_03",
    "fossils/fossil_spine_04",
    "fossils/fossil_skull_01",
    "fossils/fossil_skull_02",
    "fossils/fossil_skull_03",
    "fossils/fossil_skull_04",
];

pub struct Fossil {
    templates: Arc<Templates>,
    ore: u16,
    max_empty: i32,
}

impl Fossil {
    pub fn parse(raw: &Value, registry: &Registry, templates: &Arc<Templates>) -> Option<Self> {
        let ore = Block::deserialize(raw.get("ore_block")?).ok()?;
        let max_empty = raw.get("max_empty_corners").and_then(Value::as_i64).unwrap_or(0) as i32;
        Some(Self { templates: templates.clone(), ore: lookup_block(registry, &ore)?, max_empty })
    }
}

impl Feature for Fossil {
    fn place(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        random: &mut Mt,
    ) -> Option<[i32; 3]> {
        // BDS asks the generator for the structure whose start box holds the spot first and
        // places nothing there (sub_D87CA10, the generator's vtable 336): seed 12345's deepslate
        // fossil at (-2384, -36, 736) would be 66 bone blocks, and BDS 1.26.60 has none.
        if w.inside_structure(x, y, z) {
            return None;
        }
        let rotation = random.int_n(4) as u8;
        let prepared = self.templates.get(TEMPLATES[random.int_n(8) as usize])?;
        let size = prepared.template.size;
        let (mut sx, mut sz) = (size[0], size[2]);
        if rotation & 1 == 1 {
            (sx, sz) = (sz, sx);
        }
        let ox = random.int_n(16 - sx);
        let oz = random.int_n(16 - sz);
        // The ground under any sea: BDS buried seed 7's fossil in chunk -80 -92, half under the
        // sea, from y 15, which the sea's top (63) can't give.
        let mut y = y;
        for i in 0..sx {
            for j in 0..sz {
                y = y.min(w.floor_height(x + ox + i, z + oz + j));
            }
        }
        y = (y - random.int_n(10) - 15).max(MIN_Y + 10);
        let (x0, z0) = (x + ox, z + oz);
        let far = rotate_pos([size[0] - 1, size[1] - 1, size[2] - 1], rotation);
        let (x1, top, z1) = (x0 + far[0], y + far[1], z0 + far[2]);
        let corners = [
            [x0, top, z0],
            [x0, top, z1],
            [x1, top, z0],
            [x1, top, z1],
            [x0, y, z0],
            [x0, y, z1],
            [x1, y, z0],
            [x1, y, z1],
        ];
        let empty = corners
            .iter()
            .filter(|&&[cx, cy, cz]| {
                w.block(cx, cy, cz).is_some_and(|block| {
                    let b = w.blocks;
                    block == b.air
                        || [b.water, b.flowing_water, b.lava, b.flowing_lava].contains(&block)
                })
            })
            .count() as i32;
        if empty > self.max_empty {
            return None;
        }
        // The template is clipped to the position's chunk; deepslate fossils go below y 0, as
        // BDS's do.
        let clip = BlockBox::chunk(x >> 4, z >> 4, MIN_Y, MAX_Y - 1);
        let states = self.templates.states(&prepared, rotation, Mirror::None);
        let template = &prepared.template;
        let mut integrity_random = Mt::new(0);
        for (pass, integrity) in [0.9f32, 0.1].into_iter().enumerate() {
            integrity_random.reseed(w.feature_seed());
            for block in &template.blocks {
                let name = template.palette[block.state].name.as_str();
                // Air is the settings' ignored block, skipped before the integrity draw.
                if matches!(
                    name,
                    "minecraft:air"
                        | "minecraft:structure_block"
                        | "minecraft:structure_void"
                        | "minecraft:jigsaw"
                ) {
                    continue;
                }
                if f64::from(integrity)
                    < f64::from(integrity_random.next_u32()) * (1.0 / 4_294_967_296.0)
                {
                    continue;
                }
                let p = rotate_pos(block.pos, rotation);
                let pos = [x0 + p[0], y + p[1], z0 + p[2]];
                let Some(converted) = states[block.state] else { continue };
                if !clip.contains(pos) {
                    continue;
                }
                let id = if pass == 1 && name == "minecraft:bone_block" {
                    self.ore
                } else {
                    converted.id
                };
                w.set(pos[0], pos[1], pos[2], id);
            }
        }
        Some([x0, y, z0])
    }
}
