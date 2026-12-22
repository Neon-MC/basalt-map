//! The parts of vanilla's `*.biome.json` files that world generation reads.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::Path;

use crate::vfs as fs;

use serde::Deserialize;
use serde_json::Value;

/// A block name with optional states. Files write it as a name or as an object.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(from = "RawBlock")]
pub struct Block {
    pub name: String,
    pub states: BTreeMap<String, Value>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum RawBlock {
    Name(String),
    Full {
        name: String,
        #[serde(default)]
        states: BTreeMap<String, Value>,
    },
}

impl From<RawBlock> for Block {
    fn from(raw: RawBlock) -> Self {
        match raw {
            RawBlock::Name(name) => Self { name, states: BTreeMap::new() },
            RawBlock::Full { name, states } => Self { name, states },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
struct Materials {
    top_material: Block,
    mid_material: Block,
    sea_floor_material: Block,
    foundation_material: Block,
    sea_material: Block,
}

/// Picks a block for a `noise_gradient` builder when the noise is in `(min, max]`.
#[derive(Debug, Clone, PartialEq)]
pub struct Specifier {
    pub min: f32,
    pub max: f32,
    pub block: Block,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawNoise {
    name: String,
    first_octave: i32,
    amplitudes: Vec<f32>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawRange {
    min: f32,
    max: f32,
}

#[derive(Deserialize)]
struct RawSpecifier {
    #[serde(default)]
    range: RawRange,
    #[serde(default)]
    block: Block,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawBuilder {
    #[serde(rename = "type")]
    kind: String,
    #[serde(flatten)]
    materials: Materials,
    sea_floor_depth: i32,
    max_puddle_depth_below_sea_level: i32,
    clay_material: Block,
    hard_clay_material: Block,
    bryce_pillars: bool,
    has_forest: bool,
    noise_descriptor: RawNoise,
    non_replaceable_blocks: Vec<Block>,
    floor_materials: Vec<Block>,
    ceiling_materials: Vec<Block>,
    beach_material: Block,
    noise_block_specifiers: Vec<RawSpecifier>,
}

/// A `minecraft:surface_builder`. Which fields are set depends on `kind`.
#[derive(Debug, Clone, PartialEq)]
pub struct Surface {
    pub kind: String,
    pub top: Block,
    pub mid: Block,
    pub sea_floor: Block,
    pub foundation: Block,
    pub sea: Block,
    pub sea_floor_depth: i32,
    pub max_puddle_depth: i32,
    pub clay_material: Block,
    pub hard_clay_material: Block,
    pub bryce_pillars: bool,
    pub has_forest: bool,
    pub noise_name: String,
    pub first_octave: i32,
    pub amplitudes: Vec<f32>,
    pub non_replaceable: Vec<Block>,
    pub specifiers: Vec<Specifier>,
    pub floor_materials: Vec<Block>,
    pub ceiling_materials: Vec<Block>,
    pub beach_material: Block,
}

impl From<RawBuilder> for Surface {
    fn from(raw: RawBuilder) -> Self {
        let specifiers = raw
            .noise_block_specifiers
            .into_iter()
            .map(|s| Specifier { min: s.range.min, max: s.range.max, block: s.block })
            .collect();
        Self {
            kind: raw.kind,
            top: raw.materials.top_material,
            mid: raw.materials.mid_material,
            sea_floor: raw.materials.sea_floor_material,
            foundation: raw.materials.foundation_material,
            sea: raw.materials.sea_material,
            sea_floor_depth: raw.sea_floor_depth,
            max_puddle_depth: raw.max_puddle_depth_below_sea_level,
            clay_material: raw.clay_material,
            hard_clay_material: raw.hard_clay_material,
            bryce_pillars: raw.bryce_pillars,
            has_forest: raw.has_forest,
            noise_name: raw.noise_descriptor.name,
            first_octave: raw.noise_descriptor.first_octave,
            amplitudes: raw.noise_descriptor.amplitudes,
            non_replaceable: raw.non_replaceable_blocks,
            specifiers,
            floor_materials: raw.floor_materials,
            ceiling_materials: raw.ceiling_materials,
            beach_material: raw.beach_material,
        }
    }
}

/// One `minecraft:surface_material_adjustments` entry. When its noise is in `[min, max)`, any
/// materials it sets replace the builder's. Height ranges are Molang, and empty means all heights.
#[derive(Debug, Clone, PartialEq)]
pub struct Adjustment {
    pub frequency_scale: f32,
    pub min: f32,
    pub max: f32,
    pub height_min: String,
    pub height_max: String,
    pub top: Block,
    pub mid: Block,
    pub sea_floor: Block,
    pub foundation: Block,
    pub sea: Block,
}

/// Slopes facing the flagged directions take `material` as their top and mid.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(default)]
pub struct Steep {
    pub material: Block,
    #[serde(rename = "north_slopes")]
    pub north: bool,
    #[serde(rename = "south_slopes")]
    pub south: bool,
    #[serde(rename = "west_slopes")]
    pub west: bool,
    #[serde(rename = "east_slopes")]
    pub east: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Def {
    pub name: String,
    pub temperature: f32,
    pub surface: Option<Surface>,
    /// The second builder some cave biomes have.
    pub subsurface: Option<Surface>,
    pub adjustments: Vec<Adjustment>,
    pub steep: Option<Steep>,
    /// Frozen oceans, where noise patches keep the sea open.
    pub partially_frozen: bool,
    pub tags: Vec<String>,
    /// The village type, empty when villages don't generate here.
    pub village: String,
}

#[derive(Deserialize)]
struct RawFile {
    #[serde(rename = "minecraft:biome")]
    biome: RawBiome,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawBiome {
    description: RawDescription,
    components: RawComponents,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawDescription {
    identifier: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawComponents {
    #[serde(rename = "minecraft:climate")]
    climate: Option<RawClimate>,
    #[serde(rename = "minecraft:surface_builder")]
    surface: Option<RawBuilderHolder>,
    #[serde(rename = "minecraft:subsurface_builder")]
    subsurface: Option<RawBuilderHolder>,
    #[serde(rename = "minecraft:surface_material_adjustments")]
    adjustments: Option<RawAdjustments>,
    #[serde(rename = "minecraft:mountain_parameters")]
    mountain: Option<RawMountain>,
    #[serde(rename = "minecraft:partially_frozen")]
    partially_frozen: Option<Value>,
    #[serde(rename = "minecraft:village_type")]
    village: Option<RawVillage>,
    #[serde(rename = "minecraft:tags")]
    tags: Option<RawTags>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawClimate {
    temperature: f32,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawBuilderHolder {
    builder: RawBuilder,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawAdjustments {
    adjustments: Vec<RawAdjustment>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawAdjustment {
    materials: Materials,
    noise_frequency_scale: Option<f32>,
    noise_range: Vec<f32>,
    height_range: Vec<Value>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawMountain {
    steep_material_adjustment: Option<Steep>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawVillage {
    #[serde(rename = "type")]
    kind: String,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct RawTags {
    tags: Vec<String>,
}

fn molang(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.as_f64().map(|n| n.to_string()).unwrap_or_default(),
        _ => String::new(),
    }
}

impl From<RawAdjustment> for Adjustment {
    fn from(raw: RawAdjustment) -> Self {
        let (min, max) = match raw.noise_range[..] {
            [min, max] => (min, max),
            _ => (0.0, 0.0),
        };
        let (height_min, height_max) = match &raw.height_range[..] {
            [low, high] => (molang(low), molang(high)),
            _ => (String::new(), String::new()),
        };
        Self {
            frequency_scale: raw.noise_frequency_scale.unwrap_or(1.0),
            min,
            max,
            height_min,
            height_max,
            top: raw.materials.top_material,
            mid: raw.materials.mid_material,
            sea_floor: raw.materials.sea_floor_material,
            foundation: raw.materials.foundation_material,
            sea: raw.materials.sea_material,
        }
    }
}

fn parse(text: &str, file_stem: &str) -> serde_json::Result<Def> {
    let RawFile { biome } = serde_json::from_str(text)?;
    let id = biome.description.identifier;
    let name = id.strip_prefix("minecraft:").unwrap_or(&id);
    let name = if name.is_empty() { file_stem } else { name };
    let c = biome.components;
    Ok(Def {
        name: name.to_string(),
        temperature: c.climate.map_or(0.0, |climate| climate.temperature),
        surface: c.surface.map(|holder| holder.builder.into()),
        subsurface: c.subsurface.map(|holder| holder.builder.into()),
        adjustments: c
            .adjustments
            .map(|list| list.adjustments.into_iter().map(Into::into).collect())
            .unwrap_or_default(),
        steep: c.mountain.and_then(|mountain| mountain.steep_material_adjustment),
        partially_frozen: c.partially_frozen.is_some(),
        tags: c.tags.map(|tags| tags.tags).unwrap_or_default(),
        village: c.village.map(|village| village.kind).unwrap_or_default(),
    })
}

/// Reads every `*.biome.json` in `dir`, keyed by name without the `minecraft:` prefix.
pub fn load_defs(dir: &Path) -> io::Result<HashMap<String, Def>> {
    let mut defs = HashMap::new();
    for entry in fs::read_dir(dir)? {
        let path = entry?.path();
        let Some(stem) = path.to_str().and_then(|p| p.strip_suffix(".biome.json")) else {
            continue;
        };
        let stem = stem.rsplit('/').next().unwrap_or(stem);
        let def = parse(&fs::read_to_string(&path)?, stem)?;
        defs.insert(def.name.clone(), def);
    }
    Ok(defs)
}
