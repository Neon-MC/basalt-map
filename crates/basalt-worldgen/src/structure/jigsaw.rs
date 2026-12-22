//! Jigsaw pieces: template pools and their elements, the block rules and processors an element
//! places with, and the placement of one piece into a chunk, written from Helix's
//! structure/jigsaw.go (BDS 1.26.52: the jigsaw placement sub_D2B7A10, legacy rules sub_D237F90,
//! rule processors sub_D1BE660).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, OnceLock};

use basalt_protocol::Tag;
use serde::Deserialize;
use serde_json::Value;

use super::convert::{Converted, convert_java_state, entity_for, rotate_props};
use super::template::{Template, TemplateState};
use super::{
    BlockBox, Jigsaw, Mirror, MobSpawn, Prepared, Templates, intern, loot_seed, rotate_facing,
    rotate_pos,
};
use crate::blocks::Registry;
use crate::overworld::feature::{BlockEntity, EntityKind};
use crate::rand::{Java, Mt, Xoroshiro, block_seed, rule_seed};

/// An axis_aligned_linear position test: a chance growing from `min_chance` to `max_chance`
/// with a block's distance from the piece along the axis, between `min_dist` and `max_dist`.
#[derive(Debug, Clone, Copy)]
pub struct AxisTest {
    pub min_chance: f32,
    pub max_chance: f32,
    pub min_dist: i32,
    pub max_dist: i32,
    pub axis: usize,
}

impl AxisTest {
    /// The test (sub_D234BC0) for a block `d` from the pivot with draw `f`. BDS returns early
    /// when `f` is at most a chance and the distance range is at least the matching bound.
    fn passes(&self, d: i32, f: f32) -> bool {
        let span = self.max_dist - self.min_dist;
        if span == 0 {
            return false;
        }
        if self.min_chance >= f && self.min_dist as f32 >= span as f32 {
            return true;
        }
        if self.max_chance >= f && span as f32 >= self.max_dist as f32 {
            return true;
        }
        let c = (d - self.min_dist) as f32 / span as f32 * (self.max_chance - self.min_chance)
            + self.min_chance;
        let c = if self.max_chance < c { self.max_chance } else { c.max(self.min_chance) };
        c >= f
    }
}

/// One block rule: a block (or one of a set) turns into `output` with a chance, unless the
/// world already holds a block of `not_in` there or, with `at`, only where it holds that.
#[derive(Debug, Clone, Default)]
pub struct BlockRule {
    pub block: String,
    pub set: Option<Arc<HashSet<String>>>,
    pub chance: f32,
    pub not_in: Option<Arc<HashSet<String>>>,
    pub at: String,
    pub position: Option<AxisTest>,
    pub output: u16,
}

impl BlockRule {
    fn matches(&self, name: &str) -> bool {
        match &self.set {
            Some(set) => set.contains(name),
            None => self.block == name,
        }
    }

    fn location_refuses(&self, world: &str) -> bool {
        self.not_in.as_ref().is_some_and(|set| set.contains(world))
            || !self.at.is_empty() && world != self.at
    }
}

/// A capped processor: up to `limit` blocks of a piece that are `block` after the rules turn
/// into `output`, picked in a shuffled order, with a loot table for their block entity.
#[derive(Debug, Clone)]
pub struct CappedRule {
    pub limit: usize,
    pub block: String,
    pub output: u16,
    pub loot: Option<&'static str>,
}

/// One element a pool can place.
#[derive(Debug, Clone, Default)]
pub struct Element {
    pub id: String,
    pub template: String,
    pub feature: String,
    pub terrain_matching: bool,
    pub rules: Vec<BlockRule>,
    /// Rules that are BDS's built-in block rules rather than data-driven processors: tested on
    /// one random for the whole piece.
    pub legacy: bool,
    pub capped: Vec<CappedRule>,
}

impl Element {
    /// Whether the element places nothing, which ends a search for a fitting piece.
    pub fn is_empty(&self) -> bool {
        self.template.is_empty() && self.feature.is_empty()
    }
}

/// A template pool: weighted elements and the pool to fall back on.
#[derive(Debug, Clone, Default)]
pub struct Pool {
    pub name: String,
    pub fallback: String,
    pub entries: Vec<(Arc<Element>, i32)>,
}

impl Pool {
    /// Every element, repeated as often as its weight.
    pub fn expanded(&self) -> Vec<Arc<Element>> {
        let mut out = Vec::new();
        for (element, weight) in &self.entries {
            for _ in 0..*weight {
                out.push(element.clone());
            }
        }
        out
    }

    /// The expanded elements shuffled BDS's forward way.
    pub fn weighted_shuffle(&self, random: &mut Mt) -> Vec<Arc<Element>> {
        let mut out = self.expanded();
        super::shuffle(&mut out, random);
        out
    }
}

/// The pools and elements of the jigsaw structures one data file describes.
#[derive(Debug, Default)]
pub struct JigsawData {
    pub pools: HashMap<String, Arc<Pool>>,
    pub elements: HashMap<String, Arc<Element>>,
}

#[derive(Deserialize)]
struct Doc {
    #[serde(default)]
    pools: Vec<DocPool>,
    #[serde(default)]
    elements: Vec<DocElement>,
    #[serde(default)]
    block_rules: HashMap<String, Vec<DocRule>>,
    #[serde(default)]
    block_sets: HashMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct DocPool {
    name: String,
    #[serde(default)]
    fallback: String,
    #[serde(default)]
    elements: Vec<DocEntry>,
}

#[derive(Deserialize)]
struct DocEntry {
    element: String,
    weight: i32,
}

#[derive(Deserialize)]
struct DocElement {
    id: String,
    #[serde(default)]
    template: String,
    #[serde(default)]
    feature: String,
    #[serde(default)]
    projection: String,
    #[serde(default)]
    block_rules: String,
}

#[derive(Deserialize)]
struct DocRule {
    input: DocTest,
    #[serde(default)]
    location: Option<DocTest>,
    #[serde(default)]
    position: Option<DocPosition>,
    output: String,
}

#[derive(Deserialize)]
struct DocTest {
    #[serde(rename = "type", default)]
    kind: String,
    #[serde(default)]
    block: String,
    #[serde(default)]
    blocks: String,
    #[serde(default)]
    probability: f32,
}

#[derive(Deserialize)]
struct DocPosition {
    #[serde(rename = "type")]
    kind: String,
    min_chance: f32,
    max_chance: f32,
    min_dist: i32,
    max_dist: i32,
    axis: String,
}

/// A block written as `name` or `name[key=value,...]`: true and false are booleans, numbers
/// numbers, anything else text.
pub fn lookup_state(registry: &Registry, text: &str) -> Option<u16> {
    let Some((name, rest)) = text.split_once('[') else { return registry.default_state(text) };
    let mut props = BTreeMap::new();
    for pair in rest.trim_end_matches(']').split(',') {
        let (key, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = match value {
            "true" => Value::Bool(true),
            "false" => Value::Bool(false),
            _ => match (value.parse::<i64>(), value.parse::<f64>()) {
                (Ok(n), _) => Value::from(n),
                (_, Ok(n)) => {
                    serde_json::Number::from_f64(n).map_or(Value::from(value), Value::Number)
                }
                _ => Value::from(value),
            },
        };
        props.insert(key.to_string(), value);
    }
    registry.lookup(name, &props)
}

impl JigsawData {
    /// Reads a jigsaw data file (villages.json, ancient_city.json), its rule outputs looked up
    /// in the registry.
    pub fn load(path: &Path, registry: &Registry) -> Result<Self, String> {
        let text = crate::vfs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let doc: Doc =
            serde_json::from_str(&text).map_err(|e| format!("{}: {e}", path.display()))?;
        let sets: HashMap<String, Arc<HashSet<String>>> = doc
            .block_sets
            .into_iter()
            .map(|(name, blocks)| (name, Arc::new(blocks.into_iter().collect())))
            .collect();
        let mut rules: HashMap<String, Vec<BlockRule>> = HashMap::new();
        for (name, list) in doc.block_rules {
            for raw in list {
                let output = lookup_state(registry, &raw.output)
                    .ok_or_else(|| format!("rule {name} outputs unknown block {}", raw.output))?;
                let mut rule =
                    BlockRule { chance: raw.input.probability, output, ..BlockRule::default() };
                match raw.input.kind.as_str() {
                    "random_block_match" => rule.block = raw.input.block,
                    "random_blockset_match" => rule.set = sets.get(&raw.input.blocks).cloned(),
                    "block_match" => (rule.block, rule.chance) = (raw.input.block, 1.0),
                    other => return Err(format!("rule {name} has unknown input {other}")),
                }
                if let Some(location) = raw.location {
                    match location.kind.as_str() {
                        "not_blocks" => rule.not_in = sets.get(&location.blocks).cloned(),
                        "block_match" => rule.at = location.block,
                        _ => {}
                    }
                }
                if let Some(p) = raw.position {
                    if p.kind != "axis_aligned_linear" {
                        return Err(format!("rule {name} has unknown position test {}", p.kind));
                    }
                    let axis = ["x", "y", "z"].iter().position(|a| *a == p.axis);
                    let axis =
                        axis.ok_or_else(|| format!("rule {name} has unknown axis {}", p.axis))?;
                    rule.position = Some(AxisTest {
                        min_chance: p.min_chance,
                        max_chance: p.max_chance,
                        min_dist: p.min_dist,
                        max_dist: p.max_dist,
                        axis,
                    });
                }
                rules.entry(name.clone()).or_default().push(rule);
            }
        }
        let mut data = Self::default();
        for e in doc.elements {
            let element = Element {
                id: e.id.clone(),
                template: e.template,
                feature: e.feature,
                terrain_matching: e.projection == "terrain_matching",
                rules: rules.get(&e.block_rules).cloned().unwrap_or_default(),
                legacy: true,
                capped: Vec::new(),
            };
            data.elements.insert(e.id, Arc::new(element));
        }
        for p in doc.pools {
            let entries = p
                .elements
                .iter()
                .filter_map(|e| Some((data.elements.get(&e.element)?.clone(), e.weight)))
                .collect();
            // The abandoned pools share names with nothing else; a name registered twice keeps
            // its first definition.
            let pool = Pool { name: p.name.clone(), fallback: p.fallback, entries };
            data.pools.entry(p.name).or_insert_with(|| Arc::new(pool));
        }
        Ok(data)
    }
}

/// One placed element.
pub struct Piece {
    pub element: Arc<Element>,
    pub template: Arc<Prepared>,
    pub pos: [i32; 3],
    pub rotation: u8,
    pub bounds: BlockBox,
    pub depth: usize,
    /// The piece's ground above its bottom, for terrain adjustments.
    pub ground: i32,
    capped: OnceLock<HashMap<usize, CappedRule>>,
}

impl Piece {
    pub fn new(
        element: Arc<Element>,
        template: Arc<Prepared>,
        pos: [i32; 3],
        rotation: u8,
    ) -> Self {
        Self {
            element,
            template,
            pos,
            rotation,
            bounds: BlockBox::default(),
            depth: 0,
            ground: 0,
            capped: OnceLock::new(),
        }
    }

    /// The piece's jigsaw blocks in world space.
    pub fn placed_jigsaws(&self) -> Vec<Jigsaw> {
        self.template
            .jigsaws
            .iter()
            .map(|j| {
                let mut j = j.clone();
                let r = rotate_pos(j.pos, self.rotation);
                j.pos = [r[0] + self.pos[0], r[1] + self.pos[1], r[2] + self.pos[2]];
                j.facing = rotate_facing(&j.facing, self.rotation).to_string();
                j.top = rotate_facing(&j.top, self.rotation).to_string();
                j
            })
            .collect()
    }
}

/// What a piece is placed into: a chunk of the Overworld, or later the Nether's.
pub trait PieceWorld {
    /// The world's lowest y and the y above its highest.
    fn bounds(&self) -> (i32, i32);
    fn block(&self, x: i32, y: i32, z: i32) -> u16;
    /// Places a block, holding water or not, and reports whether it went in (the bottom bedrock
    /// is never replaced).
    fn set(&mut self, x: i32, y: i32, z: i32, id: u16, water: bool) -> bool;
    fn entity(&mut self, entity: BlockEntity);
    fn mob(&mut self, mob: MobSpawn);
    /// Whether jigsaw blocks stay as they are rather than turning to their final state, as
    /// `/place` with keepJigsaws leaves them.
    fn keeps_jigsaws(&self) -> bool {
        false
    }
}

impl Prepared {
    /// A template that is no file: a feature element's stand-in, with only its jigsaws.
    pub fn stand_in(size: [i32; 3], jigsaws: Vec<Jigsaw>) -> Self {
        Self {
            template: Template { size, ..Template::default() },
            jigsaws,
            palettes: Default::default(),
        }
    }
}

impl Templates {
    /// Runs data-driven rules on one block about to be placed at a position over `world`: the
    /// first rule whose block matches, whose chance passes and whose spot isn't refused decides.
    /// The random is fresh per block and drawn only for matching rules; a position test draws
    /// once more, measuring from `pivot`.
    pub fn apply_rules(
        &self,
        rules: &[BlockRule],
        block: Converted,
        [x, y, z]: [i32; 3],
        world: u16,
        pivot: [i32; 3],
    ) -> Converted {
        let registry = self.registry();
        let Some(state) = registry.state(block.id) else { return block };
        let world_name = registry.state(world).map(|s| s.name.as_str());
        let mut random: Option<Java> = None;
        let mut draw = || {
            let java = random.get_or_insert_with(|| {
                let mut java = Java::default();
                java.set_seed(rule_seed(x, y, z));
                java
            });
            java.float()
        };
        for rule in rules {
            if !rule.matches(&state.name) {
                continue;
            }
            let mut pass = rule.chance >= 1.0;
            if !pass && (rule.set.is_some() || rule.chance > 0.0) {
                let f = draw();
                // A single block passes on chance > f, a set on chance >= f.
                pass = rule.chance > f || rule.set.is_some() && rule.chance == f;
            }
            if !pass {
                continue;
            }
            // BDS's location tests are a block match or a set it mustn't be in with chance 1
            // (sub_53B6C70), and its chance draws nothing at 1 (sub_4A83E80).
            if world_name.is_some_and(|w| rule.location_refuses(w)) {
                continue;
            }
            if let Some(test) = rule.position {
                let d = [x - pivot[0], y - pivot[1], z - pivot[2]][test.axis];
                if !test.passes(d.abs(), draw()) {
                    continue;
                }
            }
            return Converted { id: rule.output, water: false };
        }
        block
    }

    /// BDS's built-in block rules on one block (sub_D2B7A10): every rule is tested in turn on
    /// the block the earlier ones left, drawing from `random` for a chance whose block matches
    /// and for a position test whose input and location pass.
    fn apply_legacy_rules(
        &self,
        rules: &[BlockRule],
        block: Converted,
        [x, y, z]: [i32; 3],
        world: u16,
        pivot: [i32; 3],
        random: &mut Mt,
    ) -> Converted {
        let registry = self.registry();
        let Some(state) = registry.state(block.id) else { return block };
        let mut name = state.name.as_str();
        let world_name = registry.state(world).map(|s| s.name.as_str());
        let mut out = block;
        for rule in rules {
            if !rule.matches(name) {
                continue;
            }
            let mut pass = rule.chance >= 1.0;
            if !pass && rule.chance > 0.0 {
                let f = random.float();
                pass = rule.chance > f || rule.set.is_some() && rule.chance == f;
            }
            if !pass {
                continue;
            }
            if world_name.is_some_and(|w| rule.location_refuses(w)) {
                continue;
            }
            if let Some(test) = rule.position {
                let d = [x - pivot[0], y - pivot[1], z - pivot[2]][test.axis];
                if !test.passes(d.abs(), random.float()) {
                    continue;
                }
            }
            out = Converted { id: rule.output, water: false };
            name = registry.state(rule.output).map_or("", |s| s.name.as_str());
        }
        out
    }

    /// The template blocks a piece's capped processors turn, by block index: worked out once
    /// per piece from the whole template, as BDS's capped processor (sub_D7B0240) shuffles them
    /// with a java.util.Random seeded from `new Random(seed).nextLong()` and the piece's
    /// position (Java's legacy positional random), then turns the first `limit` its rule
    /// changes.
    fn capped_picks<'a>(&self, piece: &'a Piece, seed: i64) -> &'a HashMap<usize, CappedRule> {
        piece.capped.get_or_init(|| {
            let template = &piece.template.template;
            let states = self.states(&piece.template, piece.rotation, Mirror::None);
            let names: Vec<String> = template
                .blocks
                .iter()
                .map(|block| {
                    let Some(mut converted) = states[block.state] else { return String::new() };
                    if !piece.element.rules.is_empty() {
                        let air = self.air();
                        let pos = self.world_pos(piece, block.pos);
                        converted =
                            self.apply_rules(&piece.element.rules, converted, pos, air, piece.pos);
                    }
                    self.registry().state(converted.id).map_or(String::new(), |s| s.name.clone())
                })
                .collect();
            let mut picks = HashMap::new();
            for rule in &piece.element.capped {
                let mut world = Java::default();
                world.set_seed(seed);
                let high = i64::from(world.next(32)) << 32;
                let base = high.wrapping_add(i64::from(world.next(32)));
                let [x, y, z] = piece.pos;
                let mut random = Java::default();
                random.set_seed(block_seed(x, y, z) ^ base);
                let mut order: Vec<usize> = (0..template.blocks.len()).collect();
                for i in (2..=order.len()).rev() {
                    let j = random.int_n(i as i32) as usize;
                    order.swap(i - 1, j);
                }
                let mut n = 0;
                for i in order {
                    if n >= rule.limit {
                        break;
                    }
                    if picks.contains_key(&i) || names[i] != rule.block {
                        continue;
                    }
                    picks.insert(i, rule.clone());
                    n += 1;
                }
            }
            picks
        })
    }

    fn air(&self) -> u16 {
        self.registry().default_state("minecraft:air").unwrap_or(0)
    }

    fn world_pos(&self, piece: &Piece, pos: [i32; 3]) -> [i32; 3] {
        let r = rotate_pos(pos, piece.rotation);
        [r[0] + piece.pos[0], r[1] + piece.pos[1], r[2] + piece.pos[2]]
    }

    /// A jigsaw block's final_state ("minecraft:x[a=b]"), turned with the piece.
    pub fn final_state(&self, text: &str, rotation: u8) -> Option<Converted> {
        if text.is_empty() {
            return Some(Converted { id: self.air(), water: false });
        }
        let mut state = TemplateState { name: text.to_string(), props: BTreeMap::new() };
        if let Some((name, rest)) = text.split_once('[')
            && let Some(rest) = rest.strip_suffix(']')
        {
            state.name = name.to_string();
            for pair in rest.split(',') {
                if let Some((k, v)) = pair.split_once('=') {
                    state.props.insert(k.to_string(), v.to_string());
                }
            }
        }
        state.props = rotate_props(&state.props, rotation);
        convert_java_state(self.registry(), &state, None)
    }

    /// Writes the blocks of a piece that fall in `chunk` into `world`. `height` gives the
    /// surface for terrain matching pieces. `seed` is the world seed, `population` the
    /// population seed of the chunk being built, which seeds the legacy rules' random afresh
    /// for every placement (sub_D237F90, sub_D2B7A10). With `loot_random`, the chunk's
    /// generator gives containers their loot seeds, the low half of a draw each (sub_D85E1A0
    /// at 0xD8602EF); without, they come from their position.
    #[allow(clippy::too_many_arguments)]
    pub fn place_piece(
        &self,
        piece: &Piece,
        world: &mut dyn PieceWorld,
        chunk: BlockBox,
        height: Option<&dyn Fn(i32, i32) -> i32>,
        seed: i64,
        population: u32,
        mut loot_random: Option<&mut Xoroshiro>,
    ) {
        let registry = self.registry();
        let template = &piece.template.template;
        let element = &piece.element;
        let states = self.states(&piece.template, piece.rotation, Mirror::None);
        let picks = (!element.capped.is_empty()).then(|| self.capped_picks(piece, seed));
        let mut legacy = Mt::new(population);
        let air = self.air();
        let water = [
            registry.default_state("minecraft:water"),
            registry.default_state("minecraft:flowing_water"),
        ];
        let (min_y, max_y) = world.bounds();
        for (i, block) in template.blocks.iter().enumerate() {
            let mut p = self.world_pos(piece, block.pos);
            if element.terrain_matching
                && let Some(height) = height
            {
                p[1] = height(p[0], p[2]) - 1 + block.pos[1];
            }
            let [x, y, z] = p;
            if !chunk.contains(p) || y < min_y || y >= max_y {
                continue;
            }
            let name = template.palette[block.state].name.as_str();
            let mut converted = states[block.state];
            match name {
                "minecraft:jigsaw" if !world.keeps_jigsaws() => {
                    let text = block.text("final_state").unwrap_or("");
                    converted = if template.bedrock {
                        // A name that is no Bedrock block places air, as the bastion's mob
                        // jigsaws' "minecraft:blackstone_bricks" does.
                        let id = lookup_state(registry, text).unwrap_or(air);
                        Some(Converted { id, water: false })
                    } else {
                        self.final_state(text, piece.rotation)
                    };
                }
                "minecraft:structure_void" => continue,
                "minecraft:structure_block" => {
                    // A data marker names the mob placed there, as the village pieces'
                    // "minecraft:villager_v2:minecraft:spawn_from_village".
                    if let Some(mob) =
                        block.text("metadata").and_then(|m| MobSpawn::from_marker(m, p, "jigsaw"))
                    {
                        world.mob(mob);
                    }
                    converted = Some(Converted { id: air, water: false });
                }
                _ => {}
            }
            let Some(mut converted) = converted else { continue };
            let here = world.block(x, y, z);
            if !element.rules.is_empty() {
                converted = if element.legacy && name == "minecraft:jigsaw" {
                    // A jigsaw's final state is placed apart from the template's blocks, its
                    // rules on a random of their own from the same seed (sub_D23A770).
                    let mut own = Mt::new(population);
                    self.apply_legacy_rules(&element.rules, converted, p, here, piece.pos, &mut own)
                } else if element.legacy {
                    self.apply_legacy_rules(
                        &element.rules,
                        converted,
                        p,
                        here,
                        piece.pos,
                        &mut legacy,
                    )
                } else {
                    self.apply_rules(&element.rules, converted, p, here, piece.pos)
                };
            }
            let mut loot = None;
            if let Some(rule) = picks.and_then(|picks| picks.get(&i)) {
                converted = Converted { id: rule.output, water: false };
                loot = rule.loot;
            }
            // A block that can hold water keeps the water it replaces.
            let in_water = water.contains(&Some(here));
            let wet = converted.water
                || in_water && converted.id != air && registry.holds_liquid(converted.id);
            if !world.set(x, y, z, converted.id, wet) {
                continue;
            }
            let Some(mut kind) = entity_for(registry, converted.id, name) else { continue };
            kind = configured(kind, block.nbt.as_ref());
            let table = loot.or_else(|| {
                let table = block.text("LootTable").filter(|t| !t.is_empty())?;
                let table = table.strip_prefix("minecraft:").unwrap_or(table);
                Some(intern(&format!("loot_tables/{table}.json")))
            });
            // Every container takes its draw, one with no loot table too (BDS's barrels).
            let loot_seed = match loot_random.as_deref_mut() {
                Some(random) if kind.holds_loot() => Some(random.next_u64() as i32),
                Some(_) => None,
                None => table.map(|_| loot_seed(seed, p) as i32),
            };
            if let (Some(table), Some(loot_seed)) = (table, loot_seed) {
                kind = kind.with_loot(table, loot_seed);
            }
            world.entity(BlockEntity { position: p, kind });
        }
        for entity in &template.entities {
            let p = self.world_pos(piece, entity.block_pos);
            if !chunk.contains(p) {
                continue;
            }
            let Some(nbt) = &entity.nbt else { continue };
            let Some(identifier) = nbt.get("identifier").and_then(Tag::as_bytes) else { continue };
            // BDS turns the entity's place in its block and its yaw with the piece, and sets it
            // a block lower (seed 12345's four bastions' 140 piglins and hoglins as they load on
            // BDS 1.26.60).
            let [fx, fy, fz] = [0, 1, 2].map(|i| entity.pos[i] - f64::from(entity.block_pos[i]));
            let (fx, fz) = match piece.rotation & 3 {
                1 => (1.0 - fz, fx),
                2 => (1.0 - fx, 1.0 - fz),
                3 => (fz, 1.0 - fx),
                _ => (fx, fz),
            };
            let mut rotation = [0.0f32; 2];
            if let Some(Tag::List(_, values)) = nbt.get("Rotation") {
                for (slot, value) in rotation.iter_mut().zip(values) {
                    if let Tag::Float(value) = value {
                        *slot = *value;
                    }
                }
            }
            rotation[0] = (rotation[0] + 90.0 * f32::from(piece.rotation & 3) + 180.0)
                .rem_euclid(360.0)
                - 180.0;
            let identifier = String::from_utf8_lossy(identifier);
            let mut mob = MobSpawn::at(p, &identifier, "", "template");
            mob.pos = [f64::from(p[0]) + fx, f64::from(p[1] - 1) + fy, f64::from(p[2]) + fz];
            mob.rotation = rotation;
            mob.nbt = Some(nbt.clone());
            world.mob(mob);
        }
    }
}

/// The stand-in for every feature element of the data-driven structures and villages: size
/// 0, so its box holds nothing (FeaturePoolElement getSize, sub_D231C90), with one jigsaw at
/// its origin facing down, named minecraft:bottom and joining nothing (sub_D231DD0), so the
/// assembly's draws run as they should.
pub fn feature_stand_in() -> Arc<Prepared> {
    static STAND_IN: OnceLock<Arc<Prepared>> = OnceLock::new();
    STAND_IN
        .get_or_init(|| {
            let jigsaw = Jigsaw {
                facing: "down".into(),
                top: "south".into(),
                name: "minecraft:bottom".into(),
                target: "minecraft:empty".into(),
                pool: "minecraft:empty".into(),
                attachment: "minecraft:bottom".into(),
                ..Jigsaw::default()
            };
            Arc::new(Prepared::stand_in([0, 0, 0], vec![jigsaw]))
        })
        .clone()
}

/// The template of an element, the feature stand-in for a feature element.
pub fn element_template(templates: &Templates, element: &Element) -> Option<Arc<Prepared>> {
    if !element.feature.is_empty() {
        return Some(feature_stand_in());
    }
    templates.get(&element.template)
}

/// A trial spawner's or vault's block entity with the configs its template's data names.
fn configured(kind: EntityKind, nbt: Option<&Tag>) -> EntityKind {
    let text = |tag: Option<&Tag>| {
        let text = tag.and_then(Tag::as_bytes)?;
        Some(super::intern(&String::from_utf8_lossy(text)))
    };
    let field = |name| text(nbt.and_then(|nbt| nbt.get(name))).unwrap_or("");
    match kind.id() {
        Some("TrialSpawner") => EntityKind::TrialSpawner {
            normal: field("normal_config"),
            ominous: field("ominous_config"),
        },
        Some("Vault") => {
            let config = nbt.and_then(|nbt| nbt.get("config"));
            let key = config.and_then(|c| c.get("key_item")).and_then(|k| k.get("id"));
            EntityKind::Vault {
                key: text(key).unwrap_or(""),
                loot_table: text(config.and_then(|c| c.get("loot_table"))).unwrap_or(""),
            }
        }
        _ => kind,
    }
}
