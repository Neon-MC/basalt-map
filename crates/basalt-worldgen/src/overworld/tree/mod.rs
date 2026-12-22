//! Trees: a height is drawn, the trunk places its logs, and the canopy grows from its top.

mod acacia;
mod cherry;
mod fancy;
mod mangrove;
mod mega;
mod mushroom;
mod poplar;

use std::collections::BTreeMap;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;

use self::acacia::{Acacia, AcaciaCanopy, RoofedCanopy, SpreadCanopy};
use self::cherry::Cherry;
use self::fancy::Fancy;
use self::mangrove::Mangrove;
use self::mega::Mega;
use self::mushroom::HugeMushroom;
pub use self::poplar::HorizontalDecoration;
use self::poplar::PoplarCanopy;
use super::feature::{Feature, FeatureWorld};
use super::features::{Matcher, Reference};
use super::ore::lookup_block;
use super::{MAX_Y, MIN_Y};
use crate::biome::Block;
use crate::blocks::Registry;
use crate::rand::Mt;

type Placed = Option<[i32; 3]>;

const ALL_SIDES: [bool; 4] = [true; 4];

/// A log turned to lie along an axis, or the block itself if it can't turn.
fn with_axis(registry: &Registry, block: u16, axis: &str) -> u16 {
    let Some(state) = registry.state(block) else { return block };
    let properties = BTreeMap::from([("pillar_axis".to_string(), Value::from(axis))]);
    registry.lookup(&state.name, &properties).unwrap_or(block)
}

/// Air, liquids and the small plants a trunk or log can take the place of.
pub(crate) fn is_free(w: &FeatureWorld<'_>, block: u16) -> bool {
    let b = w.blocks;
    let name = w.registry().state(block).map_or("", |state| state.name.as_str());
    [b.air, b.water, b.flowing_water, b.lava, b.flowing_lava].contains(&block)
        || matches!(
            name,
            "minecraft:short_grass"
                | "minecraft:tall_grass"
                | "minecraft:fern"
                | "minecraft:large_fern"
                | "minecraft:deadbush"
                | "minecraft:seagrass"
                | "minecraft:fire"
                | "minecraft:soul_fire"
                | "minecraft:snow_layer"
                | "minecraft:vine"
                | "minecraft:glow_lichen"
                | "minecraft:resin_clump"
                | "minecraft:light_block"
                | "minecraft:structure_void"
                | "minecraft:crimson_roots"
                | "minecraft:warped_roots"
                | "minecraft:nether_sprouts"
                | "minecraft:hanging_roots"
                | "minecraft:leaf_litter"
                | "minecraft:short_dry_grass"
                | "minecraft:tall_dry_grass"
                | "minecraft:bush"
        )
}

/// A `range_min`/`range_max` pair. The top is exclusive, and a plain number is a fixed value.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Range {
    min: i32,
    max: i32,
}

impl Range {
    fn parse(raw: Option<&Value>) -> Option<Self> {
        let raw = raw?;
        if let Some(value) = raw.as_i64() {
            return Some(Self { min: value as i32, max: value as i32 });
        }
        let bound = |key| raw.get(key).and_then(Value::as_i64).map(|value| value as i32);
        Some(Self { min: bound("range_min")?, max: bound("range_max")? })
    }

    fn draw(self, random: &mut Mt) -> i32 {
        if self.min < self.max - 1 {
            self.min + random.int_n(self.max - self.min)
        } else {
            self.min
        }
    }
}

/// `min + nextInt(max - min + 1)`, unlike [`Range::draw`] which leaves the top out.
fn draw_inclusive(range: Range, random: &mut Mt) -> i32 {
    if range.max > range.min {
        range.min + random.int_n(range.max - range.min + 1)
    } else {
        range.min
    }
}

/// A fraction or a percentage. Certain outcomes draw nothing.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Chance {
    Fraction { numerator: u32, denominator: u32 },
    Percent(f32),
}

impl Chance {
    fn parse(raw: &Value) -> Option<Self> {
        if let Some(percent) = raw.as_f64() {
            return Some(Self::Percent(percent as f32));
        }
        let part = |key| raw.get(key).and_then(Value::as_u64).map(|value| value as u32);
        Some(Self::Fraction { numerator: part("numerator")?, denominator: part("denominator")? })
    }

    fn roll(self, random: &mut Mt) -> bool {
        match self {
            Self::Fraction { denominator: 0, .. } => false,
            Self::Fraction { numerator, denominator } => {
                numerator == denominator || random.next_u32() % denominator < numerator
            }
            Self::Percent(percent) if percent >= 100.0 => true,
            Self::Percent(percent) => percent > 0.0 && percent > random.float() * 100.0,
        }
    }
}

/// Blocks such as vines hung from each side of a log or leaf.
struct Decoration {
    chance: Chance,
    /// West, east, north and south, each facing the block it hangs from.
    blocks: [u16; 4],
    /// `num_steps`: how far the column goes on past its first block.
    steps: Range,
    direction: Step,
}

#[derive(Clone, Copy)]
enum Step {
    Down,
    Up,
    Out,
}

/// West, east, north and south, with the vine bits that face back.
const SIDES: [(i32, i32, i32); 4] = [(-1, 0, 8), (1, 0, 2), (0, -1, 1), (0, 1, 4)];

impl Decoration {
    fn parse(raw: Option<&Value>, registry: &Registry) -> Option<Option<Self>> {
        let Some(raw) = raw else { return Some(None) };
        let block = Block::deserialize(raw.get("decoration_block")?).ok()?;
        let id = lookup_block(registry, &block)?;
        let side = |bits: i32| {
            let states = BTreeMap::from([("vine_direction_bits".to_string(), Value::from(bits))]);
            registry.lookup(&block.name, &states).filter(|_| block.name == "minecraft:vine")
        };
        let direction = match raw.get("step_direction").and_then(Value::as_str) {
            Some("up") => Step::Up,
            Some("out" | "outwards" | "outward") => Step::Out,
            _ => Step::Down,
        };
        Some(Some(Self {
            chance: Chance::parse(raw.get("decoration_chance")?)?,
            blocks: SIDES.map(|(_, _, bits)| side(bits).unwrap_or(id)),
            steps: Range::parse(raw.get("num_steps")).unwrap_or(Range { min: 0, max: 0 }),
            direction,
        }))
    }

    /// Rolls each side `sides` allows and hangs a column into air.
    fn apply(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        random: &mut Mt,
        sides: [bool; 4],
    ) {
        let air = w.blocks.air;
        for (index, (&(dx, dz, _), &block)) in SIDES.iter().zip(&self.blocks).enumerate() {
            if !sides[index] || !self.chance.roll(random) {
                continue;
            }
            let [mut px, mut py, mut pz] = [x + dx, y, z + dz];
            if w.block(px, py, pz) != Some(air) {
                continue;
            }
            let Range { min, max } = self.steps;
            let count = 1 + if max > min { min + random.int_n(max - min + 1) } else { min };
            let (sx, sy, sz) = match self.direction {
                Step::Down => (0, -1, 0),
                Step::Up => (0, 1, 0),
                Step::Out => (dx, 0, dz),
            };
            for _ in 0..count {
                w.set(px, py, pz, block);
                (px, py, pz) = (px + sx, py + sy, pz + sz);
                if w.block(px, py, pz) != Some(air) {
                    break;
                }
            }
        }
    }
}

enum Canopy {
    Simple {
        lowest: i32,
        highest: i32,
        min_width: i32,
        slope: f32,
        corners: Vec<Chance>,
        decoration: Option<Decoration>,
    },
    Spruce {
        lower: Range,
        upper: Range,
        radius: Range,
    },
    Pine {
        height: Range,
        base_radius: i32,
    },
    Fancy {
        height: i32,
        radius: i32,
    },
    Poplar(PoplarCanopy),
    Acacia(AcaciaCanopy),
    Roofed(RoofedCanopy),
    Spread(SpreadCanopy),
    None,
}

impl Canopy {
    fn parse(raw: &Value, registry: &Registry) -> Option<(Self, u16)> {
        let leaf = |canopy: &Value| {
            lookup_block(registry, &Block::deserialize(canopy.get("leaf_block")?).ok()?)
        };
        if let Some(c) = raw.get("fancy_canopy") {
            let int = |key| c.get(key).and_then(Value::as_i64).map(|value| value as i32);
            return Some((
                Self::Fancy { height: int("height")?, radius: int("radius")? },
                leaf(c)?,
            ));
        }
        if let Some(c) = raw.get("poplar_canopy") {
            let (canopy, leaf) = PoplarCanopy::parse(c, registry)?;
            return Some((Self::Poplar(canopy), leaf));
        }
        if let Some(c) = raw.get("acacia_canopy") {
            let canopy = AcaciaCanopy::parse(c, registry)?;
            let leaf = canopy.leaf();
            return Some((Self::Acacia(canopy), leaf));
        }
        if let Some(c) = raw.get("roofed_canopy") {
            let canopy = RoofedCanopy::parse(c, registry)?;
            let leaf = canopy.leaf();
            return Some((Self::Roofed(canopy), leaf));
        }
        if let Some(c) = raw.get("random_spread_canopy") {
            let canopy = SpreadCanopy::parse(c, registry)?;
            let leaf = canopy.leaf();
            return Some((Self::Spread(canopy), leaf));
        }
        if let Some(c) = raw.get("canopy") {
            let offset = c.get("canopy_offset")?;
            let bound = |key| offset.get(key).and_then(Value::as_i64).map(|value| value as i32);
            let (lowest, highest) = (bound("min")?, bound("max")?);
            let corners = match c.get("variation_chance") {
                Some(Value::Array(list)) => {
                    list.iter().map(Chance::parse).collect::<Option<Vec<_>>>()?
                }
                Some(one) => vec![Chance::parse(one)?; (highest - lowest + 1).max(0) as usize],
                None => Vec::new(),
            };
            let slope = c.get("canopy_slope");
            let side = |key| slope.and_then(|s| s.get(key)).and_then(Value::as_i64);
            let slope = match (side("rise"), side("run")) {
                (Some(rise), Some(run)) if run != 0 => rise as f32 / run as f32,
                _ => 0.5,
            };
            let canopy = Self::Simple {
                lowest,
                highest,
                min_width: c.get("min_width").and_then(Value::as_i64).unwrap_or(1) as i32,
                slope,
                corners,
                decoration: Decoration::parse(c.get("canopy_decoration"), registry)?,
            };
            return Some((canopy, leaf(c)?));
        }
        if let Some(c) = raw.get("spruce_canopy") {
            let canopy = Self::Spruce {
                lower: Range::parse(c.get("lower_offset"))?,
                upper: Range::parse(c.get("upper_offset"))?,
                radius: Range::parse(c.get("max_radius"))?,
            };
            return Some((canopy, leaf(c)?));
        }
        let c = raw.get("pine_canopy")?;
        let canopy = Self::Pine {
            height: Range::parse(c.get("canopy_height"))?,
            base_radius: c.get("base_radius")?.as_i64()? as i32,
        };
        Some((canopy, leaf(c)?))
    }
}

enum Trunk {
    Simple { height: Range, modifier: Range, submerge: i32 },
    Poplar { height: Range, remaining: Range, branches: Range, decoration: Option<Reference> },
    Fallen { length: Range, modifier: Range, stump: Range, decoration: Option<Reference> },
    Fancy(Fancy),
    Acacia(Acacia),
    Mega(Mega),
    Cherry(Cherry),
    Mangrove(Mangrove),
}

impl Trunk {
    /// The trunk, its block and its decoration.
    fn parse(raw: &Value, registry: &Registry) -> Option<(Self, Block, Option<Decoration>)> {
        let parts = |trunk: &Value| {
            let block = Block::deserialize(trunk.get("trunk_block")?).ok()?;
            Some((block, Decoration::parse(trunk.get("trunk_decoration"), registry)?))
        };
        let log_feature = |trunk: &Value| {
            let name = trunk.get("log_decoration_feature").and_then(Value::as_str);
            name.filter(|name| !name.is_empty()).map(Reference::named)
        };
        let (kind, trunk) = if let Some(trunk) = raw.get("trunk") {
            let submerge = trunk.get("can_be_submerged").and_then(|s| s.get("max_depth"));
            let kind = Self::Simple {
                height: Range::parse(trunk.get("trunk_height"))?,
                modifier: Range::parse(trunk.get("height_modifier")).unwrap_or_default(),
                submerge: submerge.and_then(Value::as_i64).unwrap_or(0) as i32,
            };
            (kind, trunk)
        } else if let Some(trunk) = raw.get("poplar_trunk") {
            let range = |key, min, max| Range::parse(trunk.get(key)).unwrap_or(Range { min, max });
            let kind = Self::Poplar {
                height: range("trunk_height", 7, 9),
                remaining: range("remaining_trunk_height_above_branches", 4, 4),
                branches: range("amount_of_foliage_support_branches", 1, 4),
                decoration: log_feature(trunk),
            };
            (kind, trunk)
        } else if let Some(trunk) = raw.get("fallen_trunk") {
            let range = |key, min, max| Range::parse(trunk.get(key)).unwrap_or(Range { min, max });
            let kind = Self::Fallen {
                length: range("log_length", 5, 8),
                modifier: range("height_modifier", 0, 0),
                stump: range("stump_height", 1, 1),
                decoration: log_feature(trunk),
            };
            (kind, trunk)
        } else if let Some(trunk) = raw.get("fancy_trunk") {
            (Self::Fancy(Fancy::parse(trunk)), trunk)
        } else if let Some(trunk) = raw.get("acacia_trunk") {
            (Self::Acacia(Acacia::parse(trunk, registry)?), trunk)
        } else if let Some(trunk) = raw.get("mega_trunk") {
            (Self::Mega(Mega::parse(trunk, raw, registry)?), trunk)
        } else if let Some(trunk) = raw.get("cherry_trunk") {
            (Self::Cherry(Cherry::parse(trunk, raw, registry)?), trunk)
        } else {
            let trunk = raw.get("mangrove_trunk")?;
            (Self::Mangrove(Mangrove::parse(trunk, raw, registry)?), trunk)
        };
        let (block, decoration) = parts(trunk)?;
        Some((kind, block, decoration))
    }
}

pub struct Tree {
    may_grow_on: Matcher,
    base_blocks: Vec<u16>,
    /// What the trunk may replace below its original base, and what the space check accepts.
    below: Matcher,
    /// What the trunk may replace from its base up.
    above: Matcher,
    trunk: Trunk,
    log: u16,
    log_x: u16,
    log_z: u16,
    decoration: Option<Decoration>,
    leaf: u16,
    canopy: Canopy,
}

impl Tree {
    /// Trunks and canopies that aren't ported yet leave the tree out.
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let list = |key| raw.get(key).and_then(Value::as_array).map_or(&[][..], Vec::as_slice);
        let above = Matcher::parse(list("may_replace"));
        let below = above.union(&Matcher::parse(list("may_grow_through")));
        let base = list("base_block").iter();
        let base_blocks = base
            .filter_map(|block| lookup_block(registry, &Block::deserialize(block).ok()?))
            .collect();

        let (trunk, block, decoration) = Trunk::parse(raw, registry)?;
        let (canopy, leaf) = match trunk {
            Trunk::Fallen { .. } | Trunk::Mega(_) | Trunk::Cherry(_) | Trunk::Mangrove(_) => {
                (Canopy::None, 0)
            }
            _ => Canopy::parse(raw, registry)?,
        };
        let log = lookup_block(registry, &block)?;
        Some(Self {
            may_grow_on: Matcher::parse(list("may_grow_on")),
            base_blocks,
            below,
            above,
            trunk,
            log,
            log_x: with_axis(registry, log, "x"),
            log_z: with_axis(registry, log, "z"),
            decoration,
            leaf,
            canopy,
        })
    }

    fn fits(list: &Matcher, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
        let registry = w.registry();
        list.is_empty() || w.block(x, y, z).is_some_and(|block| list.matches(registry, block))
    }

    /// Inside the world, on a block it may grow on, with the space around the trunk free.
    fn has_room(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, height: i32) -> bool {
        if y <= MIN_Y || y + height >= MAX_Y || !Self::fits(&self.may_grow_on, w, x, y - 1, z) {
            return false;
        }
        if self.below.is_empty() {
            return true;
        }
        for ly in y..=y + height + 1 {
            let radius = match ly {
                _ if ly >= y + height - 1 => 2,
                _ if ly == y => 0,
                _ => 1,
            };
            for bx in x - radius..=x + radius {
                for bz in z - radius..=z + radius {
                    if !Self::fits(&self.below, w, bx, ly, bz) {
                        return false;
                    }
                }
            }
        }
        true
    }

    /// Whether a canopy may put a leaf here: air, a replaceable plant or leaves, so where two
    /// canopies overlap the later tree's leaves take the earlier one's.
    fn leaf_fits(w: &FeatureWorld<'_>, block: u16) -> bool {
        let name = w.registry().state(block).map_or("", |state| state.name.as_str());
        block == w.blocks.air
            || name.ends_with("_leaves")
            || name == "minecraft:azalea_leaves_flowered"
            || matches!(
                name,
                "minecraft:snow_layer"
                    | "minecraft:short_grass"
                    | "minecraft:tall_grass"
                    | "minecraft:fern"
                    | "minecraft:large_fern"
                    | "minecraft:deadbush"
                    | "minecraft:vine"
            )
    }

    fn leaves(&self, w: &mut FeatureWorld<'_>, x: i32, top: i32, z: i32, random: &mut Mt) -> bool {
        match &self.canopy {
            Canopy::Simple { .. } => self.simple_canopy(w, x, top, z, random),
            &Canopy::Spruce { lower, upper, radius } => {
                self.spruce_canopy(w, [x, top, z], [lower, upper, radius], random)
            }
            &Canopy::Pine { height, base_radius } => {
                self.pine_canopy(w, [x, top, z], height, base_radius, random)
            }
            _ => false,
        }
    }

    fn simple_canopy(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        top: i32,
        z: i32,
        random: &mut Mt,
    ) -> bool {
        let Canopy::Simple { lowest, highest, min_width, slope, corners, decoration } =
            &self.canopy
        else {
            return false;
        };
        let radius =
            |dy: i32| min_width + (*highest as f32 * slope) as i32 - (dy as f32 * slope) as i32;
        let mut placed = false;
        for dy in *lowest..=*highest {
            let (ly, r) = (top + dy, radius(dy));
            for bx in x - r..=x + r {
                for bz in z - r..=z + r {
                    if (bx - x).abs() == r && (bz - z).abs() == r {
                        let corner = corners.get((dy - lowest) as usize);
                        if corner.is_some_and(|chance| chance.roll(random)) {
                            continue;
                        }
                    }
                    if w.block(bx, ly, bz).is_some_and(|block| Self::leaf_fits(w, block)) {
                        w.set(bx, ly, bz, self.leaf);
                        placed = true;
                    }
                }
            }
        }
        let Some(decoration) = decoration.as_ref().filter(|_| placed) else { return placed };
        for dy in *lowest..=*highest {
            let (ly, r) = (top + dy, radius(dy));
            for bx in x - r..=x + r {
                for bz in z - r..=z + r {
                    if w.block(bx, ly, bz) == Some(self.leaf) {
                        decoration.apply(w, bx, ly, bz, random, ALL_SIDES);
                    }
                }
            }
        }
        placed
    }

    /// Layers from the top down, the radius growing and resetting.
    fn spruce_canopy(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, top, z]: [i32; 3],
        [lower, upper, max_radius]: [Range; 3],
        random: &mut Mt,
    ) -> bool {
        let mut base = top;
        if !self.may_grow_on.is_empty() {
            while !Self::fits(&self.may_grow_on, w, x, base - 1, z) {
                if base <= MIN_Y {
                    return false;
                }
                base -= 1;
            }
        }
        let lower = lower.draw(random);
        let upper = upper.draw(random);
        let widest = max_radius.draw(random);
        let spread = max_radius.max - max_radius.min;
        let mut radius = random.int_n(spread);
        let layers = top + upper - (lower + base) + 1;
        if layers <= 0 {
            return false;
        }
        let mut limit = spread - 1;
        let mut first = 0;
        let mut placed = false;
        for layer in 0..layers {
            placed |= self.disk(w, x, top + upper - layer, z, radius, false);
            if radius >= limit {
                radius = first;
                first = 1;
                limit = (limit + 1).min(widest);
            } else {
                radius += 1;
            }
        }
        placed
    }

    /// A square of leaves with its corners cut. With `listed` the leaves go where `may_replace`
    /// allows, otherwise into air and plants.
    fn disk(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        radius: i32,
        listed: bool,
    ) -> bool {
        let registry = w.registry();
        let mut placed = false;
        for bx in x - radius..=x + radius {
            for bz in z - radius..=z + radius {
                if radius != 0 && (bx - x).abs() == radius && (bz - z).abs() == radius {
                    continue;
                }
                let Some(block) = w.block(bx, y, bz) else { continue };
                let fits = match listed {
                    true => self.above.is_empty() || self.above.matches(registry, block),
                    false => Self::leaf_fits(w, block),
                };
                if fits {
                    w.set(bx, y, bz, self.leaf);
                    placed = true;
                }
            }
        }
        placed
    }

    /// From one above the top down, the radius grows to its maximum and shrinks near the bottom.
    fn pine_canopy(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, top, z]: [i32; 3],
        height: Range,
        base_radius: i32,
        random: &mut Mt,
    ) -> bool {
        let height = height.draw(random);
        let widest = base_radius + random.int_n(height + 1);
        let mut radius = 0;
        let mut placed = false;
        for dy in (1 - height..=1).rev() {
            placed |= self.disk(w, x, top + dy, z, radius, true);
            let next = if radius >= widest { radius } else { radius + 1 };
            radius = if dy == 2 - height && radius > 0 { radius - 1 } else { next };
        }
        placed
    }

    fn place_base(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) {
        let Some(&first) = self.base_blocks.first() else { return };
        if w.block(x, y, z).is_some_and(|block| !self.base_blocks.contains(&block)) {
            w.set(x, y, z, first);
        }
    }
}

impl Tree {
    fn simple_trunk(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        mut height: i32,
        modifier: Range,
        submerge: i32,
        r: &mut Mt,
    ) -> Placed {
        let origin = y;
        let mut y = y;
        for _ in 0..submerge {
            if !Self::fits(&self.below, w, x, y - 1, z) {
                break;
            }
            y -= 1;
        }
        if !self.has_room(w, x, y, z, height) {
            return None;
        }
        height += modifier.draw(r);
        if height <= 0 {
            return None;
        }

        let mut top = None;
        for k in 0..height {
            let ly = y + k;
            let list = if ly < origin { &self.below } else { &self.above };
            if !Self::fits(list, w, x, ly, z) {
                continue;
            }
            if !(MIN_Y..MAX_Y).contains(&ly) {
                break;
            }
            w.set(x, ly, z, self.log);
            if let Some(decoration) = &self.decoration {
                decoration.apply(w, x, ly, z, r, ALL_SIDES);
            }
            top = Some(ly);
        }
        let top = top?;
        if !self.leaves(w, x, top + 1, z, r) {
            return None;
        }
        self.place_base(w, x, y - 1, z);
        Some([x, top + 1, z])
    }
}

impl Feature for Tree {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let at = [x, y, z];
        match &self.trunk {
            &Trunk::Simple { height, modifier, submerge } => {
                let height = height.draw(r);
                self.simple_trunk(w, at, height, modifier, submerge, r)
            }
            Trunk::Poplar { height, remaining, branches, decoration } => {
                let height = height.draw(r);
                self.poplar_trunk(w, at, height, *remaining, *branches, decoration.as_ref(), r)
            }
            Trunk::Fallen { length, modifier, stump, decoration } => {
                let length = length.draw(r);
                self.fallen_trunk(w, at, length, *modifier, *stump, decoration.as_ref(), r)
            }
            Trunk::Fancy(fancy) => {
                let height = fancy.height(r);
                self.fancy_trunk(fancy, w, at, height, r)
            }
            Trunk::Acacia(acacia) => {
                let height = acacia.height(r);
                self.acacia_trunk(acacia, w, at, height, r)
            }
            Trunk::Mega(mega) => {
                let height = mega.height(r);
                self.mega_trunk(mega, w, at, height, r)
            }
            Trunk::Cherry(cherry) => {
                let height = cherry.height(r);
                self.cherry_trunk(cherry, w, at, height, r)
            }
            Trunk::Mangrove(mangrove) => self.mangrove(mangrove, w, at, r),
        }
    }
}

fn next_bool(random: &mut Mt) -> bool {
    random.next_u32() >> 27 & 1 != 0
}

fn forest_choice(r: &mut Mt) -> usize {
    if r.int_n(5) == 0 {
        0
    } else if r.int_n(10) != 0 {
        2
    } else {
        1
    }
}

fn savanna_choice(r: &mut Mt) -> usize {
    usize::from(r.int_n(5) == 0)
}

/// A hard-coded tree mix, drawn per tree.
struct Legacy {
    count: f32,
    trees: Vec<Reference>,
    choose: fn(&mut Mt) -> usize,
}

impl Feature for Legacy {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let c = self.count;
        let count = if r.int_n(10) != 0 {
            if c >= 1.0 { c as i32 + r.int_n(10).max(7) - 7 } else { i32::from(c > r.float()) }
        } else {
            (c * r.float()) as i32
        };
        let placed = place_trees(w, x, z, count, r, |r| &self.trees[(self.choose)(r)]);
        placed.then_some([x, y, z])
    }
}

/// Picks each tree, draws z then x, and grows it on the height map with grass around it.
fn place_trees<'a>(
    w: &mut FeatureWorld<'_>,
    x: i32,
    z: i32,
    count: i32,
    r: &mut Mt,
    mut choose: impl FnMut(&mut Mt) -> &'a Reference,
) -> bool {
    let grass = Reference::named("minecraft:scatter_tall_grass_around_tree_feature");
    let mut placed = false;
    for _ in 0..count {
        let tree = choose(r);
        let tz = z + r.int_n(14) + 1;
        let tx = x + r.int_n(14) + 1;
        let ty = legacy_height(w, tx, tz);
        placed |= tree.place(w, [tx, ty, tz], r).is_some();
        grass.place(w, [tx, ty, tz], r);
    }
    placed
}

/// Where a legacy tree starts: above the highest block that dampens light, water counting and
/// leaves not, or a half slab. A swamp tree starts at the water's surface, and a forest tree
/// under a neighbour's canopy on the ground, growing through it (helix-bedrock/worldgen ec46576).
fn legacy_height(w: &mut FeatureWorld<'_>, x: i32, z: i32) -> i32 {
    let mut y = w.heightmap(x, z) - 1;
    while y >= super::MIN_Y {
        let Some(block) = w.block(x, y, z) else { break };
        let name = w.registry().state(block).map_or("", |state| state.name.as_str());
        let half_slab = name.ends_with("_slab") && !name.contains("double");
        if half_slab || w.registry().light_dampening(block) != 0 && !name.ends_with("leaves") {
            break;
        }
        y -= 1;
    }
    y + 1
}

/// Seagrass tries that find no water but still draw, then a few swamp trees.
struct SwampFoliage {
    seagrass: Reference,
    tree: Reference,
    mushroom: Reference,
}

impl Feature for SwampFoliage {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let count =
            if r.int_n(10) != 0 { r.int_n(10).max(7) - 5 } else { (r.float() * 2.0) as i32 };
        for _ in 0..10 {
            let sx = x + r.int_n(16);
            let sz = z + r.int_n(16);
            self.seagrass.place(w, [sx, y + 54, sz], r);
        }
        place_trees(
            w,
            x,
            z,
            count,
            r,
            |r| {
                if r.int_n(20) == 0 { &self.mushroom } else { &self.tree }
            },
        );
        Some([x, y, z])
    }
}

/// The tree features that exist only in code.
pub fn legacy_features(registry: &Registry) -> Vec<(String, Arc<dyn Feature>)> {
    type Mix = (&'static str, f32, &'static [&'static str], fn(&mut Mt) -> usize);
    let mixes: [Mix; 17] = [
        (
            "bamboo_jungle_tree_feature",
            30.0,
            &[
                "fancy_oak_tree_feature",
                "jungle_bush_feature",
                "mega_jungle_tree_feature",
                "scatter_tall_grass_around_tree_feature",
            ],
            |r| {
                if r.int_n(20) == 0 {
                    0
                } else if r.int_n(20) <= 2 {
                    1
                } else if r.int_n(10) > 6 {
                    3
                } else {
                    2
                }
            },
        ),
        (
            "birch_forest_tree_feature",
            10.0,
            &["select_birch_tree_feature", "birch_tree_with_beehive_feature"],
            |_| 0,
        ),
        (
            "birch_forest_mutated_tree_feature",
            10.0,
            &["select_birch_tree_feature", "select_super_birch_tree_feature"],
            |r| usize::from(r.int_n(5) != 0 && next_bool(r)),
        ),
        (
            "extreme_hills_plus_trees_tree_feature",
            3.0,
            &["select_spruce_tree_feature", "fancy_oak_tree_feature", "select_oak_tree_feature"],
            |r| {
                if r.int_n(3) > 0 {
                    0
                } else if r.int_n(10) != 0 {
                    2
                } else {
                    1
                }
            },
        ),
        (
            "flower_forest_tree_feature",
            6.0,
            &[
                "select_birch_tree_feature",
                "fancy_oak_tree_with_optional_beehive_feature",
                "oak_tree_with_optional_beehive_feature",
            ],
            forest_choice,
        ),
        (
            "meadow_trees_feature",
            0.01,
            &["fancy_oak_tree_with_beehive_feature", "super_birch_tree_with_beehive_feature"],
            |r| usize::from(!next_bool(r)),
        ),
        (
            "forest_tree_feature",
            10.0,
            &[
                "select_birch_tree_with_leaf_litter_feature",
                "fancy_oak_tree_with_leaf_litter_and_optional_beehive",
                "select_oak_tree_with_leaf_litter_feature",
            ],
            forest_choice,
        ),
        ("ice_tree_feature", 0.1, &["select_spruce_tree_feature"], |_| 0),
        (
            "jungle_tree_feature",
            50.0,
            &[
                "fancy_oak_tree_feature",
                "jungle_bush_feature",
                "mega_jungle_tree_feature",
                "select_jungle_tree_feature",
            ],
            |r| {
                if r.int_n(10) == 0 {
                    0
                } else if r.int_n(2) == 0 {
                    1
                } else if r.int_n(3) == 0 {
                    2
                } else {
                    3
                }
            },
        ),
        (
            "jungle_edge_tree_feature",
            2.0,
            &[
                "fancy_oak_tree_with_optional_beehive_feature",
                "jungle_bush_feature",
                "select_jungle_tree_feature",
            ],
            |r| {
                if r.int_n(10) == 0 {
                    0
                } else if r.int_n(2) != 0 {
                    2
                } else {
                    1
                }
            },
        ),
        (
            "mesa_plateau_stone_tree_feature",
            5.0,
            &["select_oak_tree_with_leaf_litter_feature"],
            |_| 0,
        ),
        (
            "plains_tree_feature",
            0.05,
            &[
                "fancy_oak_tree_with_optional_beehive_feature",
                "select_oak_tree_feature",
                "oak_tree_with_beehive_feature",
            ],
            |r| usize::from(r.int_n(3) != 0),
        ),
        (
            "savanna_tree_feature",
            1.0,
            &["savanna_tree_feature", "select_oak_tree_feature"],
            savanna_choice,
        ),
        (
            "savanna_mutated_tree_feature",
            2.0,
            &["savanna_tree_feature", "select_oak_tree_feature"],
            savanna_choice,
        ),
        ("taiga_tree_feature", 10.0, &["pine_tree_feature", "select_spruce_tree_feature"], |r| {
            usize::from(r.int_n(3) != 0)
        }),
        (
            "mega_taiga_tree_feature",
            10.0,
            &[
                "mega_spruce_tree_feature",
                "mega_pine_tree_feature",
                "pine_tree_feature",
                "select_spruce_tree_feature",
            ],
            |r| {
                if r.int_n(3) != 0 {
                    if r.int_n(3) != 0 { 3 } else { 2 }
                } else {
                    usize::from(r.int_n(13) != 0)
                }
            },
        ),
        (
            "redwood_taiga_mutated_tree_feature",
            10.0,
            &["mega_spruce_tree_feature", "pine_tree_feature", "select_spruce_tree_feature"],
            |r| {
                if r.int_n(3) == 0 {
                    0
                } else if r.int_n(3) != 0 {
                    2
                } else {
                    1
                }
            },
        ),
    ];

    let mut out: Vec<(String, Arc<dyn Feature>)> = mixes
        .into_iter()
        .map(|(name, count, trees, choose)| {
            let trees =
                trees.iter().map(|tree| Reference::named(format!("minecraft:{tree}"))).collect();
            let feature: Arc<dyn Feature> = Arc::new(Legacy { count, trees, choose });
            (format!("minecraft:legacy:{name}"), feature)
        })
        .collect();
    if let Some(mushroom) = HugeMushroom::new(registry) {
        out.push(("minecraft:huge_mushroom_feature".to_string(), Arc::new(mushroom)));
    }
    out.push((
        "minecraft:legacy:swamp_foliage_feature".to_string(),
        Arc::new(SwampFoliage {
            seagrass: Reference::named("minecraft:seagrass_feature"),
            tree: Reference::named("minecraft:swamp_tree_feature"),
            mushroom: Reference::named("minecraft:huge_mushroom_feature"),
        }),
    ));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_exclude_their_top_and_small_ranges_draw_nothing() {
        let mut random = Mt::new(1);
        let mut same = Mt::new(1);
        assert_eq!(Range { min: 4, max: 5 }.draw(&mut random), 4);
        assert_eq!(random.next_u32(), same.next_u32());
        for _ in 0..100 {
            assert!((4..7).contains(&Range { min: 4, max: 7 }.draw(&mut random)));
        }
    }

    #[test]
    fn certain_chances_draw_nothing() {
        let mut random = Mt::new(1);
        let mut same = Mt::new(1);
        assert!(Chance::Fraction { numerator: 1, denominator: 1 }.roll(&mut random));
        assert!(Chance::Percent(100.0).roll(&mut random));
        assert!(!Chance::Percent(0.0).roll(&mut random));
        assert!(!Chance::Fraction { numerator: 1, denominator: 0 }.roll(&mut random));
        assert_eq!(random.next_u32(), same.next_u32());
    }
}
