//! The block states generators can place.

use std::collections::{BTreeMap, HashMap};
use std::io;
use std::path::Path;

use basalt_protocol::{Reader, Tag};
use bytes::{Bytes, BytesMut};
use serde_json::Value;

/// A block's network hash: FNV-1a over its name and sorted states as little-endian NBT.
pub fn block_hash(name: &[u8], states: &[(Bytes, Tag)]) -> u32 {
    let mut sorted = states.to_vec();
    sorted.sort_by(|a, b| a.0.cmp(&b.0));

    let block = Tag::Compound(vec![
        (Bytes::from_static(b"name"), Tag::String(Bytes::copy_from_slice(name))),
        (Bytes::from_static(b"states"), Tag::Compound(sorted)),
    ]);
    let mut nbt = BytesMut::new();
    block.write_le(b"", &mut nbt);
    nbt.iter()
        .fold(0x811c_9dc5u32, |hash, &byte| (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193))
}

/// What BDS's structure and feature code reads from a block state, from `block_flags.json`
/// (read from BDS at runtime) and `break_place.json`.
#[derive(Debug, Clone, Copy)]
pub enum Flag {
    /// Block::isSolid, Block+113.
    Solid = 1,
    /// The material's solid bit.
    MaterialSolid = 2,
    /// A solid, non-liquid material with block type flag 0x40000.
    Ground = 4,
    /// Block type flag 0x200: structure pieces turn its cardinal_direction (sub_D87E7C0).
    Turns = 8,
    /// Holds a hanging mineshaft chain.
    Hangs = 16,
    /// Block type flag 0x10, which a mineshaft chain's search passes through.
    SeeThrough = 32,
    /// Carries the replaceable component, which the base canBeBuiltOver reads.
    BuiltOver = 64,
    /// The material's bit 0x10 (BlockType+33).
    Motion = 128,
}

/// BlockProperty's cube-shaped bit and the material flag bits of `block_type_flags.json`.
const CUBE_SHAPED: u64 = 1 << 18;
const MATERIAL_NEVER_BUILDABLE: u8 = 1 << 0;
const MATERIAL_LIQUID: u8 = 1 << 1;
const MATERIAL_BLOCKS_MOTION: u8 = 1 << 2;

#[derive(Debug, Clone, PartialEq)]
pub struct State {
    pub name: String,
    pub states: Vec<(Bytes, Tag)>,
    pub hash: u32,
}

/// The plants of the sea floor, by the bit a state that holds them has.
#[derive(Debug, Clone, Copy)]
pub enum WaterPlant {
    Seagrass = 1,
    Kelp = 2,
    Pickle = 4,
}

fn state_text<'a>(state: &'a State, key: &str) -> Option<&'a str> {
    let (_, tag) = state.states.iter().find(|(name, _)| name == key.as_bytes())?;
    tag.as_bytes().and_then(|text| std::str::from_utf8(text).ok())
}

fn state_int(state: &State, key: &str) -> Option<i64> {
    let (_, tag) = state.states.iter().find(|(name, _)| name == key.as_bytes())?;
    tag.as_int()
}

/// Whether a state holds what stands on its top at the centre, by its rule in `support.json`.
fn holds_on_top(rule: &str, state: &State) -> bool {
    match rule {
        "all" | "top" | "ends" => true,
        "stairs" => state_int(state, "upside_down_bit").is_some_and(|bit| bit != 0),
        "slab" => state_text(state, "minecraft:vertical_half") == Some("top"),
        "trapdoor" => {
            state_int(state, "open_bit") == Some(0)
                && state_int(state, "upside_down_bit").is_some_and(|bit| bit != 0)
        }
        "chain" => state_text(state, "pillar_axis") == Some("y"),
        "rod" => matches!(state_int(state, "facing_direction"), Some(0 | 1)),
        "piston_arm" => state_int(state, "facing_direction") == Some(1),
        "snow" => state_int(state, "height") == Some(7),
        "grindstone" => state_text(state, "attachment") == Some("standing"),
        _ => false,
    }
}

#[derive(Debug, Default)]
pub struct Registry {
    states: Vec<State>,
    by_name: HashMap<String, Vec<u16>>,
    defaults: HashMap<String, u16>,
    light_dampening: Vec<u8>,
    tags: HashMap<String, Vec<String>>,
    top_support: Vec<bool>,
    /// Each state's `WaterPlant` bits: the water plants its top may hold.
    water_plants: Vec<u8>,
    liquid_holders: std::collections::HashSet<String>,
    by_hash: HashMap<u32, u16>,
    /// Each state's `Flag` bits.
    flags: Vec<u8>,
    /// Each state's block type bits and material flag byte, from `block_type_flags.json`.
    type_flags: Vec<(u64, u8)>,
    /// Whether each state is solid as features see it, built on first use.
    solid: std::sync::OnceLock<Vec<bool>>,
}

fn invalid(message: impl ToString) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message.to_string())
}

/// Whether a stored state value equals one from JSON, where bytes and bools are interchangeable.
fn value_matches(tag: &Tag, value: &Value) -> bool {
    match (tag, value) {
        (Tag::String(text), Value::String(wanted)) => text == wanted.as_bytes(),
        (_, Value::Bool(wanted)) => tag.as_int() == Some(i64::from(*wanted)),
        (_, Value::Number(wanted)) => tag.as_int() == wanted.as_i64(),
        _ => false,
    }
}

impl Registry {
    /// Loads `block_states.nbt` and `block_defaults.json` from `dir`.
    pub fn load(dir: &Path) -> io::Result<Self> {
        let bytes = Bytes::from(crate::vfs::read(dir.join("block_states.nbt"))?);
        let mut reader = Reader::new(bytes);
        let mut registry = Self::default();

        while reader.remaining() > 0 {
            let (_, tag) = Tag::read_le(&mut reader).map_err(invalid)?;
            let name = tag.get("name").and_then(Tag::as_bytes).ok_or_else(|| invalid("no name"))?;
            let name = String::from_utf8_lossy(name).into_owned();
            let states = match tag.get("states") {
                Some(Tag::Compound(states)) => states.clone(),
                _ => Vec::new(),
            };
            let index = u16::try_from(registry.states.len()).map_err(invalid)?;
            let hash = block_hash(name.as_bytes(), &states);
            registry.by_name.entry(name.clone()).or_default().push(index);
            registry.by_hash.insert(hash, index);
            registry.states.push(State { name, states, hash });
        }

        let text = crate::vfs::read_to_string(dir.join("block_defaults.json"))?;
        let defaults: HashMap<String, BTreeMap<String, Value>> =
            serde_json::from_str(&text).map_err(invalid)?;
        for (name, properties) in defaults {
            if let Some(index) = registry.find(&name, &properties) {
                registry.defaults.insert(name, index);
            }
        }
        registry.load_light(dir)?;
        registry.load_tags(dir)?;
        registry.load_top_support(dir)?;
        registry.load_flags(dir)?;
        registry.load_type_flags(dir)?;
        registry.load_water_plants(dir)?;
        let text = crate::vfs::read_to_string(dir.join("liquid_holders.json"))?;
        registry.liquid_holders = serde_json::from_str(&text).map_err(invalid)?;
        Ok(registry)
    }

    /// Adds a pack's block after vanilla's: its states, the first its default, with how much
    /// light each takes and the block's tags. Generation never places them.
    pub fn add_block(&mut self, name: &str, states: Vec<Vec<(Bytes, Tag)>>, dampening: Vec<u8>, tags: Vec<String>) {
        for (at, states) in states.into_iter().enumerate() {
            let Ok(index) = u16::try_from(self.states.len()) else { return };
            let hash = block_hash(name.as_bytes(), &states);
            self.by_name.entry(name.to_string()).or_default().push(index);
            self.by_hash.insert(hash, index);
            if at == 0 {
                self.defaults.insert(name.to_string(), index);
            }
            self.light_dampening.push(dampening.get(at).copied().unwrap_or(15));
            self.top_support.push(true);
            self.water_plants.push(0);
            self.flags.push(0);
            self.states.push(State { name: name.to_string(), states, hash });
        }
        self.tags.insert(name.to_string(), tags);
    }

    /// A field in the properties file is one value, or one per state in `block_states` order.
    fn load_light(&mut self, dir: &Path) -> io::Result<()> {
        let text = crate::vfs::read_to_string(dir.join("block_properties.json"))?;
        let file: Value = serde_json::from_str(&text).map_err(invalid)?;
        let blocks = file.get("blocks").and_then(Value::as_object);
        let blocks = blocks.ok_or_else(|| invalid("no blocks in block_properties.json"))?;

        self.light_dampening = vec![15; self.states.len()];
        for (name, fields) in blocks {
            let Some(states) = self.by_name.get(name) else { continue };
            let Some(dampening) = fields.get("light_dampening") else { continue };
            for (position, &state) in states.iter().enumerate() {
                let value = match dampening.as_array() {
                    Some(values) => values.get(position).and_then(Value::as_u64),
                    None => dampening.as_u64(),
                };
                self.light_dampening[usize::from(state)] = value.unwrap_or(15) as u8;
            }
        }
        Ok(())
    }

    /// Block tags, kept without their `minecraft:` prefix.
    fn load_tags(&mut self, dir: &Path) -> io::Result<()> {
        let text = crate::vfs::read_to_string(dir.join("mining.json"))?;
        let file: Value = serde_json::from_str(&text).map_err(invalid)?;
        let blocks = file.get("blocks").and_then(Value::as_object);
        let blocks = blocks.ok_or_else(|| invalid("no blocks in mining.json"))?;
        for (name, fields) in blocks {
            let list = fields.get("tags").and_then(Value::as_array);
            let tags = list.into_iter().flatten().filter_map(Value::as_str);
            let tags = tags.map(|tag| tag.strip_prefix("minecraft:").unwrap_or(tag).to_string());
            self.tags.insert(name.clone(), tags.collect());
        }
        Ok(())
    }

    /// The states whose top face can hold a plant, listed in the data by hash.
    fn load_top_support(&mut self, dir: &Path) -> io::Result<()> {
        let text = crate::vfs::read_to_string(dir.join("top_support.json"))?;
        let hashes: std::collections::HashSet<u32> =
            serde_json::from_str(&text).map_err(invalid)?;
        self.top_support = self.states.iter().map(|state| hashes.contains(&state.hash)).collect();
        Ok(())
    }

    fn load_flags(&mut self, dir: &Path) -> io::Result<()> {
        let text = crate::vfs::read_to_string(dir.join("block_flags.json"))?;
        let file: Value = serde_json::from_str(&text).map_err(invalid)?;
        let blocks = file.get("blocks").and_then(Value::as_object);
        let blocks = blocks.ok_or_else(|| invalid("no blocks in block_flags.json"))?;
        let bits = |names: &Value| {
            let names = names.as_array().into_iter().flatten().filter_map(Value::as_str);
            names.fold(0, |bits, name| {
                bits | match name {
                    "solid" => Flag::Solid as u8,
                    "msolid" => Flag::MaterialSolid as u8,
                    "ground" => Flag::Ground as u8,
                    "turns" => Flag::Turns as u8,
                    "hangs" => Flag::Hangs as u8,
                    "see_through" => Flag::SeeThrough as u8,
                    "motion" => Flag::Motion as u8,
                    _ => 0,
                }
            })
        };
        let text = crate::vfs::read_to_string(dir.join("break_place.json"))?;
        let file: Value = serde_json::from_str(&text).map_err(invalid)?;
        let replaceable = file.get("replaceable").and_then(Value::as_array);
        let replaceable: std::collections::HashSet<&str> =
            replaceable.into_iter().flatten().filter_map(Value::as_str).collect();
        self.flags = self
            .states
            .iter()
            .map(|state| {
                let flags = match blocks.get(&state.name) {
                    Some(Value::Object(by_hash)) => {
                        by_hash.get(&state.hash.to_string()).map_or(0, bits)
                    }
                    Some(names) => bits(names),
                    None => 0,
                };
                let built_over = replaceable.contains(state.name.as_str());
                flags | if built_over { Flag::BuiltOver as u8 } else { 0 }
            })
            .collect();
        Ok(())
    }

    /// BDS's BlockType bits (BlockType+264) and its material's flag byte (BlockType+33), read
    /// from BDS as it ran.
    fn load_type_flags(&mut self, dir: &Path) -> io::Result<()> {
        let text = crate::vfs::read_to_string(dir.join("block_type_flags.json"))?;
        let file: Value = serde_json::from_str(&text).map_err(invalid)?;
        let blocks = file.get("blocks").and_then(Value::as_object);
        let blocks = blocks.ok_or_else(|| invalid("no blocks in block_type_flags.json"))?;
        self.type_flags = (self.states.iter())
            .map(|state| {
                let entry = blocks.get(&state.name);
                let field = |key| entry.and_then(|entry| entry.get(key)).and_then(Value::as_u64).unwrap_or(0);
                (field("properties"), field("material_flags") as u8)
            })
            .collect();
        Ok(())
    }

    /// What BDS 1.26.70's water plants ask of the block below them. A sea pickle needs a top
    /// face that holds a block at its centre (`support.json`); seagrass that face and no magma,
    /// soul sand or wooden fence; kelp a full cube that blocks motion or a top-half slab.
    fn load_water_plants(&mut self, dir: &Path) -> io::Result<()> {
        const NEVER_BUILDABLE: u8 = 1 << 0;
        const BLOCKS_MOTION: u8 = 1 << 2;
        const CUBE_SHAPED: u64 = 1 << 18;
        let text = crate::vfs::read_to_string(dir.join("support.json"))?;
        let file: Value = serde_json::from_str(&text).map_err(invalid)?;
        let rules = file.get("rules").and_then(Value::as_object);
        let rules = rules.ok_or_else(|| invalid("no rules in support.json"))?;
        self.water_plants = (self.states.iter().zip(&self.type_flags))
            .map(|(state, &(properties, material))| {
                let name = state.name.as_str();
                let rule = rules.get(name).and_then(Value::as_str).unwrap_or("");
                let top = holds_on_top(rule, state);
                let mut plants = if top { WaterPlant::Pickle as u8 } else { 0 };
                let fence = name.ends_with("_fence") && name != "minecraft:nether_brick_fence";
                if matches!(name, "minecraft:magma" | "minecraft:soul_sand") || fence {
                    return plants;
                }
                if top {
                    plants |= WaterPlant::Seagrass as u8;
                }
                let cube = material & (NEVER_BUILDABLE | BLOCKS_MOTION) == BLOCKS_MOTION
                    && properties & CUBE_SHAPED != 0;
                let slab = name.ends_with("_slab")
                    && !name.contains("double_")
                    && state_text(state, "minecraft:vertical_half") == Some("top");
                if cube || slab {
                    plants |= WaterPlant::Kelp as u8;
                }
                plants
            })
            .collect();
        Ok(())
    }

    /// Whether a water plant may stand on a state.
    pub fn holds_plant(&self, state: u16, plant: WaterPlant) -> bool {
        self.water_plants.get(usize::from(state)).is_some_and(|bits| bits & plant as u8 != 0)
    }

    fn type_flags(&self, state: u16) -> (u64, u8) {
        self.type_flags.get(usize::from(state)).copied().unwrap_or_default()
    }

    /// Whether a state's material is a liquid.
    pub fn liquid(&self, state: u16) -> bool {
        self.type_flags(state).1 & MATERIAL_LIQUID != 0
    }

    /// Whether a state is ground as BDS's crevasse reads it: a cube-shaped block of a material
    /// that blocks motion and can be built on.
    pub fn ground_like(&self, state: u16) -> bool {
        let (properties, material) = self.type_flags(state);
        material & (MATERIAL_NEVER_BUILDABLE | MATERIAL_BLOCKS_MOTION) == MATERIAL_BLOCKS_MOTION
            && properties & CUBE_SHAPED != 0
    }

    /// Whether BDS sets a flag on a state.
    pub fn has(&self, state: u16, flag: Flag) -> bool {
        self.flags.get(usize::from(state)).is_some_and(|bits| bits & flag as u8 != 0)
    }

    /// Whether a state keeps the water it's placed in.
    pub fn holds_liquid(&self, state: u16) -> bool {
        self.state(state).is_some_and(|state| self.liquid_holders.contains(&state.name))
    }

    /// Whether a state's top face can hold a plant.
    pub fn top_support(&self, state: u16) -> bool {
        self.top_support.get(usize::from(state)).copied().unwrap_or(true)
    }

    /// Whether a state's block has a tag, given without the `minecraft:` prefix.
    pub fn has_tag(&self, state: u16, tag: &str) -> bool {
        let Some(state) = self.state(state) else { return false };
        self.tags.get(&state.name).is_some_and(|tags| tags.iter().any(|t| t == tag))
    }

    /// Whether a block's default state has a property.
    pub fn has_state(&self, name: &str, property: &str) -> bool {
        let default = self.default_state(name).and_then(|state| self.state(state));
        default.is_some_and(|state| state.states.iter().any(|(key, _)| key == property.as_bytes()))
    }

    /// How much a state dampens light, from 0 to 15.
    /// The features' solid flag of every state, built by `build` the first time.
    pub fn solid_flags(&self, build: impl FnOnce() -> Vec<bool>) -> &[bool] {
        self.solid.get_or_init(build)
    }

    pub fn light_dampening(&self, state: u16) -> u8 {
        self.light_dampening.get(usize::from(state)).copied().unwrap_or(15)
    }

    fn find(&self, name: &str, properties: &BTreeMap<String, Value>) -> Option<u16> {
        let candidates = self.by_name.get(name)?;
        candidates.iter().copied().find(|&index| {
            let states = &self.states[usize::from(index)].states;
            states.len() == properties.len()
                && states.iter().all(|(key, tag)| {
                    let key = String::from_utf8_lossy(key);
                    properties.get(key.as_ref()).is_some_and(|value| value_matches(tag, value))
                })
        })
    }

    /// The state with a network hash, as `.mcstructure` palettes and changed states are found.
    pub fn by_hash(&self, hash: u32) -> Option<u16> {
        self.by_hash.get(&hash).copied()
    }

    pub fn state(&self, index: u16) -> Option<&State> {
        self.states.get(usize::from(index))
    }

    pub fn len(&self) -> usize {
        self.states.len()
    }

    /// How many distinct blocks there are, as `len` counts their states.
    pub fn block_count(&self) -> usize {
        self.by_name.len()
    }

    pub fn is_empty(&self) -> bool {
        self.states.is_empty()
    }

    /// Every state of a block.
    pub fn states_of(&self, name: &str) -> &[u16] {
        self.by_name.get(name).map_or(&[], Vec::as_slice)
    }

    pub fn default_state(&self, name: &str) -> Option<u16> {
        self.defaults.get(name).copied()
    }

    /// The state of `name` with `properties` applied over its default.
    pub fn lookup(&self, name: &str, properties: &BTreeMap<String, Value>) -> Option<u16> {
        let default = self.default_state(name)?;
        if properties.is_empty() {
            return Some(default);
        }
        let base = self.state(default)?;
        let known = |key: &String| base.states.iter().any(|(k, _)| k == key.as_bytes());
        if !properties.keys().all(known) {
            return None;
        }

        let candidates = self.by_name.get(name)?;
        candidates.iter().copied().find(|&index| {
            let state = &self.states[usize::from(index)];
            state.states.iter().zip(&base.states).all(|((key, tag), (_, default))| match properties
                .get(String::from_utf8_lossy(key).as_ref())
            {
                Some(value) => value_matches(tag, value),
                None => tag == default,
            })
        })
    }
}

/// A set of block states, one bit per state, since generation asks it for nearly every block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BlockSet(Vec<u64>);

impl BlockSet {
    pub fn contains(&self, block: &u16) -> bool {
        let block = usize::from(*block);
        self.0.get(block >> 6).is_some_and(|word| word >> (block & 63) & 1 != 0)
    }

    pub fn insert(&mut self, block: u16) {
        let block = usize::from(block);
        if self.0.len() <= block >> 6 {
            self.0.resize((block >> 6) + 1, 0);
        }
        self.0[block >> 6] |= 1 << (block & 63);
    }
}

impl FromIterator<u16> for BlockSet {
    fn from_iter<I: IntoIterator<Item = u16>>(blocks: I) -> Self {
        let mut set = Self::default();
        blocks.into_iter().for_each(|block| set.insert(block));
        set
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn registry() -> Registry {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/1.26.70");
        Registry::load(&dir).unwrap()
    }

    #[test]
    fn every_block_state_and_default_loads() {
        let registry = registry();
        assert_eq!(registry.len(), 25_047);
        assert_eq!(registry.defaults.len(), 1_507);
    }

    #[test]
    fn air_has_the_hash_the_game_uses() {
        let registry = registry();
        let air = registry.default_state("minecraft:air").unwrap();
        assert_eq!(registry.state(air).unwrap().hash as i32, -604_749_536);
    }

    #[test]
    fn properties_apply_over_the_default() {
        let registry = registry();
        let name = "minecraft:acacia_button";
        let default = registry.default_state(name).unwrap();
        let properties = BTreeMap::from([("facing_direction".to_string(), Value::from(3))]);
        let state = registry.lookup(name, &properties).unwrap();
        assert_ne!(state, default);
        assert_eq!(registry.state(state).unwrap().name, name);
    }

    #[test]
    fn light_dampening_separates_opaque_blocks() {
        let registry = registry();
        let dampening = |name| registry.light_dampening(registry.default_state(name).unwrap());
        assert_eq!(dampening("minecraft:stone"), 15);
        assert_eq!(dampening("minecraft:air"), 0);
        assert_eq!(dampening("minecraft:acacia_button"), 0);
    }

    #[test]
    fn unknown_properties_are_refused() {
        let properties = BTreeMap::from([("nope".to_string(), Value::from(1))]);
        assert_eq!(registry().lookup("minecraft:stone", &properties), None);
    }
}
