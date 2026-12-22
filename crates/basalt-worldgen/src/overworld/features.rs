//! The general feature types most vanilla features are assembled from.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::Value;

use super::MIN_Y;
use super::aquifer::NO_SURFACE;
use super::cave::{GrowingPlant, VegetationPatch};
use super::crevasse::Crevasse;
use super::feature::{BlockEntity, EntityKind, Feature, FeatureWorld, parse_axis_or_grid, round_count};
use super::geode::Geode;
use super::molang::{Env, Expr, Height, parse};
use super::natural::ExposedBlob;
use super::ore::lookup_block;
use super::sculk::{Multiface, SculkPatch};
use super::tree::{HorizontalDecoration, Tree};
use crate::biome::Block;
use crate::blocks::Registry;
use crate::rand::Mt;

type Placed = Option<[i32; 3]>;

/// Steps toward each face: down, up, north, south, west, east.
pub(super) const FACE_STEPS: [[i32; 3]; 6] =
    [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
const DOWN: usize = 0;
const UP: usize = 1;
const NORTH: usize = 2;
const SOUTH: usize = 3;
const WEST: usize = 4;
const EAST: usize = 5;

/// Sides of `may_attach_to`: top, bottom, north, south, west, east.
const SIDE_OFFSETS: [[i32; 3]; 6] =
    [[0, 1, 0], [0, -1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
/// The neighbours `may_not_attach_to` tests: above, below, the four diagonals level with the
/// block, then north, east, south and west.
const DENY_OFFSETS: [[i32; 3]; 10] = [
    [0, 1, 0],
    [0, -1, 0],
    [-1, 0, -1],
    [1, 0, -1],
    [-1, 0, 1],
    [1, 0, 1],
    [0, 0, -1],
    [1, 0, 0],
    [0, 0, 1],
    [-1, 0, 0],
];
/// The attach side holding the support for each `direction` state, as cocoa uses them.
const ROTATION_SIDES: [usize; 4] = [3, 4, 2, 5];

/// A plant that wants a dirt-tagged block below it.
pub fn is_soil_plant(name: &str) -> bool {
    let Some(name) = name.strip_prefix("minecraft:") else { return false };
    matches!(
        name,
        "large_fern"
            | "tall_grass"
            | "short_grass"
            | "fern"
            | "sunflower"
            | "lilac"
            | "rose_bush"
            | "peony"
            | "poppy"
            | "dandelion"
            | "blue_orchid"
            | "allium"
            | "azure_bluet"
            | "red_tulip"
            | "orange_tulip"
            | "white_tulip"
            | "pink_tulip"
            | "oxeye_daisy"
            | "cornflower"
            | "lily_of_the_valley"
            | "torchflower"
            | "sweet_berry_bush"
            | "bush"
            | "firefly_bush"
            | "wildflowers"
            | "pink_petals"
            | "leaf_litter"
            | "open_eyeblossom"
            | "closed_eyeblossom"
            | "cactus_flower"
            | "short_dry_grass"
            | "tall_dry_grass"
            | "red_shrub"
    )
}

/// A plant two blocks tall.
fn is_double_plant(name: &str) -> bool {
    matches!(
        name.strip_prefix("minecraft:"),
        Some("large_fern" | "tall_grass" | "sunflower" | "lilac" | "rose_bush" | "peony")
    )
}

/// A named feature, looked up when placed so features can refer to each other in any order.
pub(super) struct Reference(String);

impl Reference {
    pub(super) fn named(name: impl Into<String>) -> Self {
        Self(name.into())
    }

    pub(super) fn place(
        &self,
        world: &mut FeatureWorld<'_>,
        p: [i32; 3],
        random: &mut Mt,
    ) -> Placed {
        let feature = world.feature(&self.0)?;
        feature.place(world, p[0], p[1], p[2], random)
    }
}

fn references(raw: &Value, key: &str) -> Vec<Reference> {
    let list = raw.get(key).and_then(Value::as_array);
    let names = list.into_iter().flatten().filter_map(Value::as_str);
    names.map(|name| Reference(name.to_string())).collect()
}

fn reference(raw: &Value, key: &str) -> Reference {
    Reference(raw.get(key).and_then(Value::as_str).unwrap_or("").to_string())
}

/// Builds a feature of a general type. `None` leaves it out, as with an unsupported expression.
pub fn parse_feature(kind: &str, raw: &Value, registry: &Registry) -> Option<Box<dyn Feature>> {
    Some(match kind {
        "minecraft:aggregate_feature" => {
            let early = raw.get("early_out").and_then(Value::as_str).unwrap_or("");
            Box::new(Aggregate {
                features: references(raw, "features"),
                first_failure: early == "first_failure",
                none: early.is_empty() || early == "none",
            })
        }
        "minecraft:sequence_feature" => {
            Box::new(Sequence { features: references(raw, "features") })
        }
        "minecraft:weighted_random_feature" => Box::new(Weighted::parse(raw)?),
        "minecraft:conditional_list" => Box::new(Conditional::parse(raw)?),
        "minecraft:scatter_feature" => Box::new(Scatter::parse(raw)?),
        "minecraft:crevasse_feature" => Box::new(Crevasse::parse(raw, registry)?),
        "minecraft:single_block_feature" => Box::new(SingleBlock::parse(raw, registry)?),
        "minecraft:search_feature" => Box::new(Search::parse(raw)),
        "minecraft:tree_feature" => Box::new(Tree::parse(raw, registry)?),
        "minecraft:geode_feature" => Box::new(Geode::parse(raw, registry)?),
        "minecraft:sculk_patch_feature" => Box::new(SculkPatch::parse(raw, registry)?),
        "minecraft:partially_exposed_blob_feature" => Box::new(ExposedBlob::parse(raw, registry)?),
        "minecraft:horizontal_tree_decoration_feature" => {
            Box::new(HorizontalDecoration::parse(raw, registry)?)
        }
        "minecraft:snap_to_surface_feature" => Box::new(Snap::parse(raw)?),
        "minecraft:vegetation_patch_feature" => Box::new(VegetationPatch::parse(raw, registry)?),
        "minecraft:growing_plant_feature" => Box::new(GrowingPlant::parse(raw, registry)?),
        "minecraft:multiface_feature" => Box::new(Multiface::parse(raw, registry)?),
        "minecraft:surface_relative_threshold_feature" => Box::new(Threshold {
            feature: reference(raw, "feature_to_place"),
            minimum: raw.get("minimum_distance_below_surface").and_then(Value::as_i64).unwrap_or(0)
                as i32,
        }),
        _ => return None,
    })
}

/// Places its features in turn at one position. `first_failure` only stops while nothing has
/// been placed, so "a tree, then optional extras" keeps going once the tree grew.
struct Aggregate {
    features: Vec<Reference>,
    first_failure: bool,
    none: bool,
}

impl Feature for Aggregate {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let mut last = None;
        for feature in &self.features {
            match feature.place(w, [x, y, z], r) {
                Some(position) => {
                    last = Some(position);
                    if !self.first_failure && !self.none {
                        return last;
                    }
                }
                None if self.first_failure && last.is_none() => return None,
                None => {}
            }
        }
        last
    }
}

/// Places each feature where the last one placed ended. A failure only stops it while nothing
/// has been placed; after that it keeps the last result.
struct Sequence {
    features: Vec<Reference>,
}

impl Feature for Sequence {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let mut current = [x, y, z];
        let mut placed = false;
        for feature in &self.features {
            match feature.place(w, current, r) {
                Some(position) => (current, placed) = (position, true),
                None if !placed => return None,
                None => {}
            }
        }
        Some(current)
    }
}

/// Places one feature picked by weight. Weights are added as floats, truncating at every step.
struct Weighted {
    features: Vec<Reference>,
    weights: Vec<f32>,
}

impl Weighted {
    fn parse(raw: &Value) -> Option<Self> {
        let mut features = Vec::new();
        let mut weights = Vec::new();
        for entry in raw.get("features")?.as_array()? {
            let [id, weight] = &entry.as_array()?[..] else { return None };
            features.push(Reference(id.as_str()?.to_string()));
            weights.push(weight.as_f64()? as f32);
        }
        Some(Self { features, weights })
    }
}

impl Feature for Weighted {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let total = self.weights.iter().fold(0i32, |total, &weight| (total as f32 + weight) as i32);
        if total <= 0 {
            return None;
        }
        let mut roll = (r.next_u32() % total as u32) as i32;
        for (feature, &weight) in self.features.iter().zip(&self.weights) {
            roll -= weight as i32;
            if roll < 0 {
                return feature.place(w, [x, y, z], r);
            }
        }
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EarlyOut {
    None,
    Condition,
    Placement,
}

/// Places each feature whose condition holds at the position. No condition always holds.
struct Conditional {
    features: Vec<(Reference, Option<Expr>)>,
    early: EarlyOut,
}

impl Conditional {
    fn parse(raw: &Value) -> Option<Self> {
        let early = match raw.get("early_out_scheme").and_then(Value::as_str).unwrap_or("") {
            "" | "none" => EarlyOut::None,
            "condition_success" => EarlyOut::Condition,
            "placement_success" => EarlyOut::Placement,
            _ => return None,
        };
        let mut features = Vec::new();
        for entry in raw.get("conditional_features")?.as_array()? {
            let condition = match entry.get("condition").and_then(Value::as_str) {
                Some(source) if !source.is_empty() => Some(parse(source).ok()?),
                _ => None,
            };
            features.push((reference(entry, "places_feature"), condition));
        }
        Some(Self { features, early })
    }
}

impl Feature for Conditional {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let position = [x as f32, y as f32, z as f32];
        let mut last = None;
        for (feature, condition) in &self.features {
            if let Some(condition) = condition {
                let mut env = Env { origin: position, world: position, ..Env::default() };
                if condition.eval(&mut env) == 0.0 {
                    continue;
                }
            }
            let placed = feature.place(w, [x, y, z], r);
            if placed.is_some() {
                last = placed;
            }
            if self.early == EarlyOut::Condition
                || (self.early == EarlyOut::Placement && placed.is_some())
            {
                break;
            }
        }
        last
    }
}

fn molang_value(raw: Option<&Value>, default: f32) -> Option<Expr> {
    match raw {
        None => Some(Expr::Number(default)),
        Some(Value::Number(number)) => Some(Expr::Number(number.as_f64()? as f32)),
        Some(Value::String(source)) => parse(source).ok(),
        _ => None,
    }
}

/// Places a feature around its input, drawing from the random it's given.
struct Scatter {
    feature: Reference,
    iterations: Expr,
    numerator: i32,
    denominator: i32,
    percent: Expr,
    order: [usize; 3],
    axes: [super::feature::ScatterAxis; 3],
    to_floor: bool,
}

impl Scatter {
    fn parse(raw: &Value) -> Option<Self> {
        // Newer files nest these in their own object.
        let source = raw.get("distribution").unwrap_or(raw);
        let iterations = molang_value(source.get("iterations"), 1.0)?;
        let (mut numerator, mut denominator) = (0, 0);
        let mut percent = Expr::Number(100.0);
        match source.get("scatter_chance") {
            Some(chance) if chance.is_object() => {
                let number = |key| chance.get(key).and_then(Value::as_i64).unwrap_or(0) as i32;
                (numerator, denominator) = (number("numerator"), number("denominator"));
            }
            chance => percent = molang_value(chance, 100.0)?,
        }
        let order = match source.get("coordinate_eval_order").and_then(Value::as_str) {
            Some(order) => super::feature::coordinate_order(order)?,
            None => [0, 2, 1],
        };
        Some(Self {
            feature: reference(raw, "places_feature"),
            iterations,
            numerator,
            denominator,
            percent,
            order,
            axes: [
                parse_axis_or_grid(source.get("x"))?,
                parse_axis_or_grid(source.get("y"))?,
                parse_axis_or_grid(source.get("z"))?,
            ],
            to_floor: raw.get("project_input_to_floor").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

impl Feature for Scatter {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let mut y = y;
        if self.to_floor {
            while y > MIN_Y && w.block(x, y - 1, z) == Some(w.blocks.air) {
                y -= 1;
            }
        }

        // Its own Molang draws `math.random` from the random it's placed with.
        let tags = if w.scattered_at([x, y, z]) { w.biome_tags(x, y, z) } else { &[] };
        let origin = [x as f32, y as f32, z as f32];
        let eval = |expression: &Expr, r: &mut Mt| {
            let mut draw = || r.float();
            let random: Option<&mut dyn FnMut() -> f32> = Some(&mut draw);
            expression.eval(&mut Env { biome_tags: tags, origin, random, ..Env::default() })
        };
        if self.denominator > 0 {
            if self.numerator != self.denominator && r.int_n(self.denominator) >= self.numerator {
                return None;
            }
        } else {
            let chance = eval(&self.percent, r);
            if chance < 100.0 && (chance <= 0.0 || chance <= r.float() * 100.0) {
                return None;
            }
        }

        let count = round_count(eval(&self.iterations, r));
        let base = [x, y, z];
        // The last placement's position is the scatter's own.
        let mut last = None;
        for i in (0..count).rev() {
            let mut position = base;
            let mut index = i;
            for axis in self.order {
                // A height query is an offset like any other axis, read at the column the axes
                // before it have reached.
                let [px, _, pz] = position;
                position[axis] = match self.axes[axis].height() {
                    Some(Height::Map) => base[axis] + w.heightmap(px, pz),
                    Some(Height::AboveTopSolid) => base[axis] + w.above_top_solid(px, pz),
                    None => self.axes[axis].sample(base[axis], &mut index, r),
                };
            }
            last = self.feature.place(w, position, r).or(last);
        }
        last
    }
}

/// Tries a feature at each position of a volume along an axis until it's placed enough times.
struct Search {
    feature: Reference,
    min: [i32; 3],
    max: [i32; 3],
    axis: String,
    required: i32,
}

impl Search {
    fn parse(raw: &Value) -> Self {
        let corner = |key: &str| {
            let mut out = [0; 3];
            let list = raw.pointer(&format!("/search_volume/{key}")).and_then(Value::as_array);
            for (slot, value) in out.iter_mut().zip(list.into_iter().flatten()) {
                *slot = value.as_i64().unwrap_or(0) as i32;
            }
            out
        };
        Self {
            feature: reference(raw, "places_feature"),
            min: corner("min"),
            max: corner("max"),
            axis: raw.get("search_axis").and_then(Value::as_str).unwrap_or("").to_string(),
            required: raw.get("required_successes").and_then(Value::as_i64).unwrap_or(0).max(1)
                as i32,
        }
    }

    /// Outer, middle and inner loops as `(axis, step)`, with the search axis outermost.
    fn order(&self) -> [(usize, i32); 3] {
        match self.axis.as_str() {
            "-x" => [(0, -1), (1, 1), (2, -1)],
            "+x" => [(0, 1), (1, 1), (2, 1)],
            "-y" => [(1, -1), (2, 1), (0, -1)],
            "-z" => [(2, -1), (1, 1), (0, 1)],
            "+z" => [(2, 1), (1, 1), (0, -1)],
            _ => [(1, 1), (2, 1), (0, 1)],
        }
    }

    fn span(&self, (axis, step): (usize, i32)) -> Vec<i32> {
        let (low, high) = (self.min[axis], self.max[axis]);
        if step < 0 {
            let first = high;
            std::iter::successors(Some(first), |v| (*v != low).then_some(v - 1)).collect()
        } else {
            std::iter::successors(Some(low), |v| (*v != high).then_some(v + 1)).collect()
        }
    }
}

impl Feature for Search {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let order = self.order();
        let origin = [x, y, z];
        let mut successes = 0;
        for outer in self.span(order[0]) {
            for middle in self.span(order[1]) {
                for inner in self.span(order[2]) {
                    let mut position = [0; 3];
                    position[order[0].0] = origin[order[0].0] + outer;
                    position[order[1].0] = origin[order[1].0] + middle;
                    position[order[2].0] = origin[order[2].0] + inner;
                    if self.feature.place(w, position, r).is_some() {
                        successes += 1;
                        if successes >= self.required {
                            return Some(origin);
                        }
                    }
                }
            }
        }
        None
    }
}

/// Places its feature only far enough below the preliminary surface.
struct Threshold {
    feature: Reference,
    minimum: i32,
}

impl Feature for Threshold {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let surface = w.preliminary_surface(x, z);
        if surface == NO_SURFACE || i32::from(surface as i16) - self.minimum <= y {
            return None;
        }
        self.feature.place(w, [x, y, z], r)
    }
}

/// Matches blocks by name or by tag.
#[derive(Default, Clone)]
pub(super) struct Matcher {
    names: HashSet<String>,
    tags: Vec<String>,
}

/// The non-empty single-quoted strings of a query such as `query.any_tag('dirt', 'sand')`.
fn quoted_arguments(source: &str) -> Vec<&str> {
    source.split('\'').skip(1).step_by(2).filter(|text| !text.is_empty()).collect()
}

/// The blocks a name of an old block, before it was split, still stands for when named without
/// states, from BDS's table of them (read at runtime from the map at 0xFEFE340, keyed by the
/// name's lowercase FNV-1a hash). A descriptor that names only a block (BlockDescriptor::matches,
/// sub_CC9AA10, case 1) takes its own block or, its flag at +48 set for such a name, any block
/// of the group: the lush caves' clay pools list "minecraft:stone" and so clay over diorite.
const OLD_NAMES: [(&str, &[&str]); 7] = [
    ("minecraft:stone", &STONES),
    ("minecraft:dirt", &["dirt", "coarse_dirt"]),
    ("minecraft:sand", &["sand", "red_sand"]),
    ("minecraft:sandstone", &SANDSTONES),
    ("minecraft:red_sandstone", &RED_SANDSTONES),
    ("minecraft:planks", &PLANKS),
    ("minecraft:tallgrass", &["short_grass", "fern"]),
];
const STONES: [&str; 7] = [
    "stone",
    "granite",
    "polished_granite",
    "diorite",
    "polished_diorite",
    "andesite",
    "polished_andesite",
];
const SANDSTONES: [&str; 4] =
    ["sandstone", "chiseled_sandstone", "cut_sandstone", "smooth_sandstone"];
const RED_SANDSTONES: [&str; 4] =
    ["red_sandstone", "chiseled_red_sandstone", "cut_red_sandstone", "smooth_red_sandstone"];
const PLANKS: [&str; 6] = [
    "oak_planks",
    "spruce_planks",
    "birch_planks",
    "jungle_planks",
    "acacia_planks",
    "dark_oak_planks",
];

impl Matcher {
    fn insert_named(&mut self, name: &str) {
        self.names.insert(name.to_string());
        if let Some((_, group)) = OLD_NAMES.iter().find(|(old, _)| *old == name) {
            self.names.extend(group.iter().map(|block| format!("minecraft:{block}")));
        }
    }

    pub(super) fn parse(list: &[Value]) -> Self {
        let mut matcher = Self::default();
        for entry in list {
            if let Some(name) = entry.as_str() {
                matcher.insert_named(name);
                continue;
            }
            if let Some(name) = entry.get("name").and_then(Value::as_str) {
                if entry.get("states").is_some() {
                    matcher.names.insert(name.to_string());
                } else {
                    matcher.insert_named(name);
                }
            }
            if let Some(tags) = entry.get("tags").and_then(Value::as_str) {
                for tag in quoted_arguments(tags) {
                    matcher.tags.push(tag.strip_prefix("minecraft:").unwrap_or(tag).to_string());
                }
            }
        }
        matcher
    }

    fn side(raw: Option<&Value>) -> Option<Self> {
        let raw = raw?;
        Some(match raw.as_array() {
            Some(list) => Self::parse(list),
            None => Self::parse(std::slice::from_ref(raw)),
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.names.is_empty() && self.tags.is_empty()
    }

    pub(super) fn union(&self, other: &Self) -> Self {
        let names = self.names.union(&other.names).cloned().collect();
        Self { names, tags: [&self.tags[..], &other.tags[..]].concat() }
    }

    pub(super) fn matches(&self, registry: &Registry, block: u16) -> bool {
        let Some(state) = registry.state(block) else { return false };
        self.names.contains(&state.name) || self.tags.iter().any(|tag| registry.has_tag(block, tag))
    }
}

/// Places one block if its attachment rules allow it.
struct SingleBlock {
    block: u16,
    choices: Vec<(u16, i32)>,
    soil: bool,
    /// A two-block plant placed by its placement rules, which want air or water above it too.
    tall: bool,
    sand: bool,
    hangs: bool,
    may_replace: Matcher,
    has_attach: bool,
    min_attach: i32,
    sides: [Option<Matcher>; 6],
    rotated: Vec<u16>,
    /// `may_not_attach_to`: the neighbours that stop the placement, each with its blocks.
    deny: Vec<([i32; 3], Matcher)>,
}

#[derive(Deserialize)]
struct WeightedBlock {
    block: Block,
    weight: i32,
}

impl SingleBlock {
    fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let places = raw.get("places_block")?;
        let (block, mut choices) = match Block::deserialize(places) {
            Ok(block) => (block, Vec::new()),
            Err(_) => {
                let list = Vec::<WeightedBlock>::deserialize(places).ok()?;
                let mut choices = Vec::new();
                for entry in &list {
                    choices.push((lookup_block(registry, &entry.block)?, entry.weight));
                }
                (list.into_iter().next()?.block, choices)
            }
        };
        let id = lookup_block(registry, &block)?;
        if choices.len() <= 1 {
            choices.clear();
        }

        let flag = |key| raw.get(key).and_then(Value::as_bool).unwrap_or(false);
        let rules = flag("enforce_placement_rules") || flag("enforce_survivability_rules");
        let name = registry.state(id)?.name.as_str();
        let dry = matches!(
            name,
            "minecraft:deadbush" | "minecraft:short_dry_grass" | "minecraft:tall_dry_grass"
        );

        let list = raw.get("may_replace").and_then(Value::as_array);
        let mut feature = Self {
            block: id,
            choices,
            soil: rules && !dry && is_soil_plant(name),
            tall: flag("enforce_placement_rules") && is_double_plant(name),
            sand: rules && dry,
            hangs: rules && !dry && name == "minecraft:spore_blossom",
            may_replace: Matcher::parse(list.map_or(&[], Vec::as_slice)),
            has_attach: false,
            min_attach: 0,
            sides: Default::default(),
            rotated: Vec::new(),
            deny: Vec::new(),
        };

        if let Some(deny) = raw.get("may_not_attach_to") {
            // Each neighbour takes its own list with `all`, the diagonals `diagonal` too and
            // the four sides `sides`.
            let side = |key| Matcher::side(deny.get(key)).unwrap_or_default();
            let (all, sides, diagonal) = (side("all"), side("sides"), side("diagonal"));
            let own = ["top", "bottom", "", "", "", "", "north", "east", "south", "west"];
            for (i, (offset, key)) in DENY_OFFSETS.into_iter().zip(own).enumerate() {
                let shared = match i {
                    0 | 1 => all.clone(),
                    2..=5 => all.union(&diagonal),
                    _ => all.union(&sides),
                };
                let blocks = side(key).union(&shared);
                if !blocks.is_empty() {
                    feature.deny.push((offset, blocks));
                }
            }
        }

        if let Some(attach) = raw.get("may_attach_to") {
            feature.has_attach = true;
            feature.min_attach =
                attach.get("min_sides_must_attach").and_then(Value::as_i64).unwrap_or(0) as i32;
            let keys = ["top", "bottom", "north", "south", "west", "east"];
            for (slot, key) in feature.sides.iter_mut().zip(keys) {
                *slot = Matcher::side(attach.get(key));
            }
            if let Some(shared) = Matcher::side(attach.get("sides")) {
                for slot in &mut feature.sides[2..] {
                    slot.get_or_insert_with(|| shared.clone());
                }
            }
            let rotate = attach.get("auto_rotate").and_then(Value::as_bool).unwrap_or(true);
            if rotate && registry.has_state(&block.name, "direction") {
                feature.rotated = (0..4)
                    .map(|direction| {
                        let mut states = block.states.clone();
                        states.insert("direction".to_string(), Value::from(direction));
                        registry.lookup(&block.name, &states)
                    })
                    .collect::<Option<Vec<_>>>()
                    .unwrap_or_default();
            }
        }
        Some(feature)
    }

    fn attached(&self, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3]) -> bool {
        // Top and bottom must match when listed. Only horizontal sides count toward the minimum,
        // and an unlisted one counts as attached.
        let mut attached = 0;
        for (i, offset) in SIDE_OFFSETS.iter().enumerate() {
            let Some(side) = &self.sides[i] else {
                attached += i32::from(i >= 2);
                continue;
            };
            let block = w.block(x + offset[0], y + offset[1], z + offset[2]);
            let matched = block.is_some_and(|block| side.matches(w.registry(), block));
            if i < 2 && !matched {
                return false;
            }
            attached += i32::from(i >= 2 && matched);
        }
        attached >= self.min_attach
    }
}

impl Feature for SingleBlock {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        // A neighbour it may not attach to stops it before the draw.
        let denied = self.deny.iter().any(|(offset, blocks)| {
            let neighbour = w.block(x + offset[0], y + offset[1], z + offset[2]);
            neighbour.is_some_and(|block| blocks.matches(w.registry(), block))
        });
        if denied {
            return None;
        }

        // There's always one draw, even when the list has a single entry.
        let mut block = self.block;
        if self.choices.is_empty() {
            r.next_u32();
        } else {
            let total = self.choices.iter().map(|(_, weight)| weight).sum();
            let mut roll = r.int_n(total);
            for &(choice, weight) in &self.choices {
                roll -= weight;
                if roll < 0 {
                    block = choice;
                    break;
                }
            }
        }

        let current = w.block(x, y, z)?;
        if self.may_replace.is_empty() {
            if current != w.blocks.air {
                return None;
            }
        } else if !self.may_replace.matches(w.registry(), current) {
            return None;
        }

        if self.soil || self.sand {
            let below = w.block(x, y - 1, z)?;
            if self.soil && !w.registry().has_tag(below, "dirt") {
                return None;
            }
            if self.sand && !w.dead_bush_soil(below) {
                return None;
            }
        }
        if self.tall {
            let b = w.blocks;
            let above = w.block(x, y + 1, z)?;
            if ![b.air, b.water, b.flowing_water].contains(&above) {
                return None;
            }
        }
        if self.hangs && !w.block(x, y + 1, z).is_some_and(|above| w.sturdy(above)) {
            return None;
        }
        if self.has_attach && !self.attached(w, [x, y, z]) {
            return None;
        }

        if self.rotated.len() == 4 {
            for (direction, &side) in ROTATION_SIDES.iter().enumerate() {
                let Some(matcher) = &self.sides[side] else { continue };
                let offset = SIDE_OFFSETS[side];
                let support = w.block(x + offset[0], y + offset[1], z + offset[2]);
                if support.is_some_and(|support| matcher.matches(w.registry(), support)) {
                    block = self.rotated[direction];
                    break;
                }
            }
        }
        w.set(x, y, z, block);
        if w.registry().state(block).is_some_and(|state| state.name == "minecraft:bee_nest") {
            w.set_entity(BlockEntity { position: [x, y, z], kind: EntityKind::Nest });
        }
        Some([x, y, z])
    }
}

/// Moves up or down a column to a floor or ceiling and places a feature there.
struct Snap {
    feature: Reference,
    range: i32,
    ceiling: bool,
    /// `wall`: the four sides, tried in a shuffled order.
    horizontal: bool,
    /// `random_horizontal`, which draws a ceiling or a floor for each placement.
    coin_flip: bool,
    allow_air: bool,
    allow_non_air: bool,
    allow_water: bool,
    /// The feature is placed in the surface block, not in the open block next to it.
    embed: bool,
    surfaces: Matcher,
}

impl Snap {
    fn parse(raw: &Value) -> Option<Self> {
        let surface = raw.get("surface").and_then(Value::as_str).unwrap_or("");
        if !["ceiling", "floor", "", "wall", "random_horizontal"].contains(&surface) {
            return None;
        }
        let flag = |key, default| raw.get(key).and_then(Value::as_bool).unwrap_or(default);
        let list = raw.get("allowed_surface_blocks").and_then(Value::as_array);
        Some(Self {
            feature: reference(raw, "feature_to_snap"),
            // 1.26.50's files name the range `search_range`.
            range: (raw.get("vertical_search_range").or_else(|| raw.get("search_range")))
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32,
            ceiling: surface == "ceiling",
            horizontal: surface == "wall",
            coin_flip: surface == "random_horizontal",
            allow_air: flag("allow_air_placement", true),
            allow_non_air: flag("allow_non_air_placement", false),
            allow_water: flag("allow_underwater_placement", false),
            embed: flag("embed_in_surface", false),
            surfaces: Matcher::parse(list.map_or(&[], Vec::as_slice)),
        })
    }

    fn passable(&self, w: &FeatureWorld<'_>, block: u16) -> bool {
        (self.allow_air && block == w.blocks.air) || (self.allow_water && w.water_material(block))
    }

    /// Whether the scan goes on through a block. It stays inside the biome it started in.
    fn continues(
        &self,
        w: &mut FeatureWorld<'_>,
        start_biome: Option<u16>,
        solid: bool,
        [x, y, z]: [i32; 3],
        block: u16,
    ) -> bool {
        if w.biome(x, y, z) != start_biome {
            return false;
        }
        if solid {
            return self.allow_non_air && block != w.blocks.air && !w.water_material(block);
        }
        self.passable(w, block)
    }

    fn surface(&self, w: &FeatureWorld<'_>, solid: bool, block: u16) -> bool {
        if !self.surfaces.is_empty() {
            return self.surfaces.matches(w.registry(), block);
        }
        if solid { self.passable(w, block) } else { w.sturdy(block) }
    }

    /// Walks toward a face, returning the open block next to the surface it finds.
    fn scan(&self, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3], face: usize) -> Option<[i32; 3]> {
        let block = w.block(x, y, z)?;
        let solid = block != w.blocks.air && !w.water_material(block);
        let [sx, sy, sz] = FACE_STEPS[face];
        let start_biome = w.biome(x, y, z);
        if !self.continues(w, start_biome, solid, [x, y, z], block) {
            return None;
        }
        let mut p = [x + sx, y + sy, z + sz];
        let mut steps = 0;
        while steps < self.range - 1 {
            let Some(block) = w.block(p[0], p[1], p[2]) else { break };
            if !self.continues(w, start_biome, solid, p, block) {
                break;
            }
            p = [p[0] + sx, p[1] + sy, p[2] + sz];
            steps += 1;
        }
        let end = w.block(p[0], p[1], p[2])?;
        if !self.surface(w, solid, end) {
            return None;
        }
        if solid {
            steps += 1;
        }
        Some([x + sx * steps, y + sy * steps, z + sz * steps])
    }
}

impl Feature for Snap {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let block = w.block(x, y, z)?;
        let found = if self.horizontal {
            let mut directions = [NORTH, EAST, SOUTH, WEST];
            if r.next_u32() & 1 == 0 {
                directions.swap(0, 1);
            }
            let i = (r.next_u32() % 3) as usize;
            if i != 2 {
                directions.swap(2, i);
            }
            let i = (r.next_u32() & 3) as usize;
            if i != 3 {
                directions.swap(3, i);
            }
            directions.iter().find_map(|&face| self.scan(w, [x, y, z], face))
        } else {
            // From air the scan heads for the surface. From inside the ground it heads away.
            let ceiling = if self.coin_flip { (r.next_u32() >> 27) & 1 != 0 } else { self.ceiling };
            let inside = block != w.blocks.air && !w.water_material(block);
            let face = if ceiling != inside { UP } else { DOWN };
            let sink = if ceiling { 1 } else { -1 };
            let found = self.scan(w, [x, y, z], face);
            found.map(|[x, y, z]| [x, if self.embed { y + sink } else { y }, z])
        };
        self.feature.place(w, found?, r)
    }
}
