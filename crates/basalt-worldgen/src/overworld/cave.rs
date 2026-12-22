//! The lush cave features: vegetation patches, growing plants, the moss and dripleaf plants and
//! the azalea's root system. Written from Helix's overworld/cavefeatures.go and plants.go
//! (BDS 1.26.52 VegetationPatchFeature sub_D31FD70, GrowingPlantFeature sub_D2E0BF0,
//! VegetationFeature sub_49EB6E0, DripleafFeature sub_49A13C0, TrailToSurfaceFeature
//! sub_49C5EE0).

use std::collections::HashSet;
use std::sync::Arc;

use serde::Deserialize;
use serde_json::Value;

use super::feature::{Feature, FeatureWorld};
use super::features::{Matcher, Reference};
use super::ore::lookup_block;
use crate::biome::Block;
use crate::blocks::{Flag, Registry};
use crate::rand::Mt;
use crate::structure::convert::{Prop, with_prop};

type Placed = Option<[i32; 3]>;

/// A `range_min`/`range_max` pair or a plain number, drawn with the top left out.
#[derive(Clone, Copy, Default)]
struct Span {
    min: i32,
    max: i32,
}

impl Span {
    fn parse(raw: Option<&Value>) -> Self {
        let Some(raw) = raw else { return Self::default() };
        if let Some(value) = raw.as_i64() {
            return Self { min: value as i32, max: value as i32 };
        }
        let bound = |key| raw.get(key).and_then(Value::as_i64).unwrap_or(0) as i32;
        Self { min: bound("range_min"), max: bound("range_max") }
    }

    fn draw(self, r: &mut Mt) -> i32 {
        if self.min < self.max - 1 { self.min + r.int_n(self.max - self.min) } else { self.min }
    }
}

/// BDS's weighted pick: the weights summed as floats truncated after each addition, one draw of
/// the total (none when it's 0), then the first entry the draw falls into.
fn pick<T: Copy>(r: &mut Mt, list: &[(T, f32)]) -> T {
    let mut total = 0i32;
    for &(_, weight) in list {
        total = (total as f32 + weight) as i32;
    }
    let mut n = if total != 0 { (r.next_u32() % total as u32) as i32 } else { 0 };
    for (i, &(entry, weight)) in list.iter().enumerate() {
        n = (n as f32 - weight) as i32;
        if n < 0 || i == list.len() - 1 {
            return entry;
        }
    }
    list[list.len() - 1].0
}

fn blocks(registry: &Registry, raw: Option<&Value>) -> Option<Vec<(u16, f32)>> {
    let mut out = Vec::new();
    for entry in raw?.as_array()? {
        let pair = entry.as_array().filter(|pair| pair.len() == 2)?;
        let block = Block::deserialize(&pair[0]).ok()?;
        out.push((lookup_block(registry, &block)?, pair[1].as_f64()? as f32));
    }
    (!out.is_empty()).then_some(out)
}

fn air_or_water(w: &FeatureWorld<'_>, block: Option<u16>) -> bool {
    block.is_some_and(|block| block == w.blocks.air || w.water_material(block))
}

/// The soils most plants take (xmmword_FF0CD38, read at runtime).
const PLANT_SOILS: [&str; 11] = [
    "dirt",
    "grass_block",
    "podzol",
    "coarse_dirt",
    "mycelium",
    "dirt_with_roots",
    "moss_block",
    "pale_moss_block",
    "mud",
    "muddy_mangrove_roots",
    "farmland",
];

/// The plant's mayPlace at a spot, given the blocks below, at and above it: each block type's
/// canSurvive on the block below (vfunc +552) and its own extra tests. Azaleas take clay or a
/// plant soil (sub_CCF5B10), a small dripleaf clay, moss or a plant soil under water
/// (sub_D4F8C20), a big dripleaf itself, clay or a dirt (sub_CCDCE70), carpets anything but
/// air (sub_CB48DB0, sub_D5494F0), grass a plant soil out of liquid, and tall grass room above
/// too (sub_D4E1840, sub_CB1AAF0).
fn survives(w: &FeatureWorld<'_>, plant: u16, below: u16, here: u16, above: u16) -> bool {
    let registry = w.registry();
    let name = |block| {
        registry
            .state(block)
            .map_or("", |state| state.name.as_str())
            .trim_start_matches("minecraft:")
    };
    let under = name(below);
    let soil = PLANT_SOILS.contains(&under);
    let liquid = w.water_material(here) || [w.blocks.lava, w.blocks.flowing_lava].contains(&here);
    match name(plant) {
        "moss_carpet" | "pale_moss_carpet" => below != w.blocks.air,
        "azalea" | "flowering_azalea" => soil || under == "clay",
        "small_dripleaf_block" => {
            matches!(under, "clay" | "moss_block") || (soil && w.water_material(here))
        }
        "big_dripleaf" => {
            matches!(under, "big_dripleaf" | "clay") || (soil && under != "pale_moss_block")
        }
        "tall_grass" => soil && !liquid && (above == w.blocks.air || w.water_material(above)),
        _ => soil && !liquid,
    }
}

/// A patch of ground blocks laid into a floor or ceiling, with vegetation grown on it.
pub struct VegetationPatch {
    replace: Matcher,
    ground: u16,
    vegetation: Reference,
    ceiling: bool,
    depth: Span,
    deep_chance: f32,
    vertical: i32,
    vegetation_chance: f32,
    radius: Span,
    edge_chance: f32,
    waterlogged: bool,
}

impl VegetationPatch {
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let ground = Block::deserialize(raw.get("ground_block")?).ok()?;
        let float = |key| raw.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32;
        let list = raw.get("replaceable_blocks").and_then(Value::as_array);
        Some(Self {
            replace: Matcher::parse(list.map_or(&[], Vec::as_slice)),
            ground: lookup_block(registry, &ground)?,
            vegetation: Reference::named(raw.get("vegetation_feature")?.as_str()?),
            ceiling: raw.get("surface").and_then(Value::as_str) == Some("ceiling"),
            depth: Span::parse(raw.get("depth")),
            deep_chance: float("extra_deep_block_chance"),
            vertical: raw.get("vertical_range").and_then(Value::as_i64).unwrap_or(0) as i32,
            vegetation_chance: float("vegetation_chance"),
            radius: Span::parse(raw.get("horizontal_radius")),
            edge_chance: float("extra_edge_column_chance"),
            waterlogged: raw.get("waterlogged").and_then(Value::as_bool).unwrap_or(false),
        })
    }

    /// Lays up to `depth` ground blocks into the surface. A block that already is the ground
    /// stays; one it may not replace stops it, which counts as placed past the first layer.
    fn ground(&self, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3], dy: i32, depth: i32) -> bool {
        let ground = w.registry().state(self.ground).map(|state| state.name.clone());
        for i in 0..depth {
            let Some(block) = w.block(x, y + dy * i, z) else { return i != 0 };
            if w.registry().state(block).map(|state| &state.name) == ground.as_ref() {
                continue;
            }
            if !self.replace.matches(w.registry(), block) {
                return i != 0;
            }
            w.set(x, y + dy * i, z, self.ground);
        }
        true
    }

    /// Whether a pool block is held in by sturdy blocks on its four sides and below.
    fn enclosed(w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3]) -> bool {
        [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0], [0, -1, 0]].iter().all(|[dx, dy, dz]| {
            w.block(x + dx, y + dy, z + dz).is_some_and(|block| w.sturdy(block))
        })
    }
}

impl Feature for VegetationPatch {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let rx = self.radius.draw(r);
        let rz = self.radius.draw(r);
        // Into the surface: up for a ceiling, down for a floor.
        let dy = if self.ceiling { 1 } else { -1 };
        let air = Some(w.blocks.air);
        let mut placed = Vec::new();
        if rx >= -1 && rz >= -1 {
            for i in -rx - 1..=rx + 1 {
                let x_edge = i == -rx - 1 || i == rx + 1;
                for k in -rz - 1..=rz + 1 {
                    let z_edge = k == -rz - 1 || k == rz + 1;
                    if x_edge && z_edge {
                        continue;
                    }
                    if (x_edge || z_edge)
                        && (self.edge_chance == 0.0 || r.float() > self.edge_chance)
                    {
                        continue;
                    }
                    let (px, pz) = (x + i, z + k);
                    let mut py = y;
                    for _ in 0..self.vertical {
                        if w.block(px, py, pz) != air {
                            break;
                        }
                        py += dy;
                    }
                    for _ in 0..self.vertical {
                        if w.block(px, py, pz) == air {
                            break;
                        }
                        py -= dy;
                    }
                    let gy = py + dy;
                    if w.block(px, py, pz) != air
                        || !w.block(px, gy, pz).is_some_and(|block| w.sturdy(block))
                    {
                        continue;
                    }
                    let deep = i32::from(self.deep_chance > 0.0 && self.deep_chance > r.float());
                    let depth = deep + self.depth.draw(r);
                    if self.ground(w, [px, gy, pz], dy, depth) {
                        placed.push([px, gy, pz]);
                    }
                }
            }
        }
        if self.waterlogged {
            placed.retain(|&p| Self::enclosed(w, p));
            for &[px, py, pz] in &placed {
                w.set(px, py, pz, w.blocks.water);
            }
        }
        let &last = placed.last()?;
        if self.vegetation_chance > 0.0 {
            for &[px, py, pz] in &placed {
                if !(self.vegetation_chance > r.float()) {
                    continue;
                }
                let vy = if self.waterlogged { py - 1 } else { py };
                self.vegetation.place(w, [px, vy - dy, pz], r);
            }
        }
        Some(last)
    }
}

/// A column of body blocks ending in a head: cave vines down from a ceiling, big dripleaves up
/// from a floor.
pub struct GrowingPlant {
    heights: Vec<(Span, f32)>,
    up: bool,
    age: Span,
    body: Vec<(u16, f32)>,
    head: Vec<(u16, f32)>,
    allow_water: bool,
}

impl GrowingPlant {
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let mut heights = Vec::new();
        for entry in raw.get("height_distribution")?.as_array()? {
            let pair = entry.as_array().filter(|pair| pair.len() == 2)?;
            heights.push((Span::parse(Some(&pair[0])), pair[1].as_f64()? as f32));
        }
        let direction = raw.get("growth_direction").and_then(Value::as_str).unwrap_or("");
        Some(Self {
            heights: (!heights.is_empty()).then_some(heights)?,
            up: direction.eq_ignore_ascii_case("up"),
            age: Span::parse(raw.get("age")),
            body: blocks(registry, raw.get("body_blocks"))?,
            head: blocks(registry, raw.get("head_blocks"))?,
            allow_water: raw.get("allow_water").and_then(Value::as_bool).unwrap_or(false),
        })
    }
}

impl Feature for GrowingPlant {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let height = pick(r, &self.heights).draw(r);
        let age = self.age.draw(r);
        let dy = if self.up { 1 } else { -1 };
        for i in 0..height {
            let py = y + dy * i;
            let Some(block) = w.block(x, py, z) else { continue };
            if block != w.blocks.air && !(self.allow_water && w.water_material(block)) {
                continue;
            }
            if i == height - 1 || w.block(x, py + dy, z) != Some(w.blocks.air) {
                let mut head = pick(r, &self.head);
                if self.age.max != 0 {
                    head = with_prop(w.registry(), head, "growing_plant_age", Prop::Int(age));
                }
                w.set(x, py, z, head);
                return Some([x, py, z]);
            }
            let body = pick(r, &self.body);
            w.set(x, py, z, body);
        }
        None
    }
}

/// One weighted plant on a sturdy floor, double plants with their upper half.
struct MossVegetation {
    plants: Vec<(u16, f32)>,
    double: HashSet<u16>,
    /// The carpet that draws a boolean for each of its four sides once placed.
    sided: Option<u16>,
}

impl Feature for MossVegetation {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let plant = pick(r, &self.plants);
        if w.block(x, y, z) != Some(w.blocks.air) {
            return None;
        }
        let below = w.block(x, y - 1, z)?;
        let above = w.block(x, y + 1, z).unwrap_or(w.blocks.air);
        if !w.sturdy(below) || !survives(w, plant, below, w.blocks.air, above) {
            return None;
        }
        if self.double.contains(&plant) {
            let upper = with_prop(w.registry(), plant, "upper_block_bit", Prop::Bool(true));
            w.set(x, y + 1, z, upper);
        }
        w.set(x, y, z, plant);
        if self.sided == Some(plant) {
            // A pale moss carpet's sides: in the open none is kept, and the draws only move
            // the random on.
            for _ in 0..4 {
                r.next_u32();
            }
        }
        Some([x, y, z])
    }
}

/// One in five a small dripleaf facing a random way, the rest a big dripleaf by direction.
struct Dripleaf {
    small: u16,
    big: [Reference; 4],
}

impl Feature for Dripleaf {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        if r.float() < 0.2 {
            let direction = ["south", "west", "north", "east"][r.int_n(4) as usize];
            let (here, above) = (w.block(x, y, z), w.block(x, y + 1, z));
            let below = w.block(x, y - 1, z)?;
            if !air_or_water(w, here) || !air_or_water(w, above) {
                return None;
            }
            let (Some(here), Some(above)) = (here, above) else { return None };
            if !survives(w, self.small, below, here, above) {
                return None;
            }
            let registry = w.registry();
            let facing = with_prop(
                registry,
                self.small,
                "minecraft:cardinal_direction",
                Prop::Text(direction),
            );
            let lower = with_prop(registry, facing, "upper_block_bit", Prop::Bool(false));
            w.set(x, y, z, lower);
            w.set(x, y + 1, z, with_prop(registry, lower, "upper_block_bit", Prop::Bool(true)));
            return Some([x, y, z]);
        }
        self.big[r.int_n(4) as usize].place(w, [x, y, z], r)
    }
}

/// From the origin up to the height map, at most 184 blocks, the first spot on solid ground
/// with room for the tree gets it; roots then fill the column below and hanging roots go under
/// the origin.
struct RootSystem {
    tree: Reference,
    hanging: u16,
    roots: u16,
    /// Block names the roots may take, in any state.
    replace: HashSet<String>,
    /// The sulfur spring trail, whose spring needs a spot that is no liquid: with the test of
    /// the column that leaves air.
    spring: bool,
}

/// The plant-material blocks that can be built over (sub_CB7A3C0, read at runtime), which an
/// azalea tree's spot may hold.
const BUILT_OVER_PLANTS: [&str; 16] = [
    "bush",
    "crimson_roots",
    "deadbush",
    "fern",
    "glow_lichen",
    "large_fern",
    "leaf_litter",
    "nether_sprouts",
    "red_shrub",
    "seagrass",
    "short_dry_grass",
    "short_grass",
    "tall_dry_grass",
    "tall_grass",
    "vine",
    "warped_roots",
];

impl RootSystem {
    /// The azalea's space test (sub_D8A9DC0): air, leaves, water, or a plant that can be built
    /// over.
    fn free(w: &FeatureWorld<'_>, block: u16) -> bool {
        let b = w.blocks;
        if [b.air, b.water, b.flowing_water].contains(&block)
            || w.registry().has_tag(block, "leaves")
        {
            return true;
        }
        let name = w.registry().state(block).map_or("", |state| state.name.as_str());
        name.strip_prefix("minecraft:").is_some_and(|name| BUILT_OVER_PLANTS.contains(&name))
    }

    /// TrailToSurfaceFeature's test of a spot (sub_4BC84D0): a material with bit 0x10 under
    /// it, room for the tree, then air or water in it and the two blocks above, not all water.
    fn fits(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> bool {
        if !w.block(x, y - 1, z).is_some_and(|block| w.registry().has(block, Flag::Motion)) {
            return false;
        }
        let column = [w.block(x, y, z), w.block(x, y + 1, z), w.block(x, y + 2, z)];
        let [Some(a), Some(b), Some(c)] = column else { return false };
        let water = |block| [w.blocks.water, w.blocks.flowing_water].contains(&block);
        let free = if self.spring { a == w.blocks.air } else { Self::free(w, a) };
        if !free
            || ![a, b, c].iter().all(|&block| block == w.blocks.air || water(block))
        {
            return false;
        }
        if [a, b, c].iter().all(|&block| water(block)) {
            return false;
        }
        self.tree.place(w, [x, y, z], r).is_some()
    }

    fn grow(&self, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3], tree_y: i32, r: &mut Mt) {
        for py in y + 1..=tree_y {
            for _ in 0..20 {
                let px = x + r.int_n(3) - r.int_n(3);
                let pz = z + r.int_n(3) - r.int_n(3);
                let Some(block) = w.block(px, py, pz) else { continue };
                if w.registry().state(block).is_some_and(|state| self.replace.contains(&state.name))
                {
                    w.set(px, py, pz, self.roots);
                }
            }
        }
        let (mut px, mut py, mut pz) = (x, y, z);
        for _ in 0..20 {
            let dx = r.int_n(3) - r.int_n(3);
            let dz = r.int_n(3) - r.int_n(3);
            let dy = r.int_n(2) - r.int_n(2);
            (px, py, pz) = (px + dx, py + dy, pz + dz);
            if w.block(px, py, pz) != Some(w.blocks.air) {
                continue;
            }
            if w.block(px, py + 1, pz).is_some_and(|above| w.solid_material(above)) {
                w.set(px, py, pz, self.hanging);
            }
        }
    }
}

impl Feature for RootSystem {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let top = w.heightmap(x, z);
        for py in y..y + 184 {
            if self.fits(w, x, py, z, r) {
                self.grow(w, [x, y, z], py, r);
                return Some([x, py, z]);
            }
            if py >= top {
                break;
            }
        }
        None
    }
}

/// The lush cave features made in code, by identifier.
pub fn cave_features(registry: &Registry) -> Vec<(String, Arc<dyn Feature>)> {
    let id = |name: &str| registry.default_state(&format!("minecraft:{name}"));
    let mut out: Vec<(String, Arc<dyn Feature>)> = Vec::new();
    let tall = id("tall_grass");
    let moss = (|| {
        Some(MossVegetation {
            plants: vec![
                (id("flowering_azalea")?, 4.0),
                (id("azalea")?, 7.0),
                (id("moss_carpet")?, 25.0),
                (id("short_grass")?, 50.0),
                (tall?, 10.0),
            ],
            double: tall.into_iter().collect(),
            sided: None,
        })
    })();
    let pale = (|| {
        Some(MossVegetation {
            plants: vec![
                (id("pale_moss_carpet")?, 25.0),
                (id("short_grass")?, 25.0),
                (tall?, 10.0),
            ],
            double: tall.into_iter().collect(),
            sided: id("pale_moss_carpet"),
        })
    })();
    for (name, feature) in
        [("moss_vegetation_feature", moss), ("pale_moss_vegetation_feature", pale)]
    {
        if let Some(feature) = feature {
            out.push((format!("minecraft:{name}"), Arc::new(feature)));
        }
    }
    if let Some(small) = id("small_dripleaf_block") {
        let big = ["south", "west", "north", "east"]
            .map(|d| Reference::named(format!("minecraft:big_dripleaf_{d}_feature")));
        out.push(("minecraft:dripleaf_feature".to_string(), Arc::new(Dripleaf { small, big })));
    }
    if let (Some(hanging), Some(roots)) = (id("hanging_roots"), id("dirt_with_roots")) {
        // The root list (off_F329F10).
        let replace = [
            "clay",
            "moss_block",
            "sand",
            "gravel",
            "dirt",
            "podzol",
            "dirt_with_roots",
            "grass_block",
            "mycelium",
            "stone",
            "deepslate",
            "tuff",
            "cave_vines",
            "cave_vines_head_with_berries",
            "moss_carpet",
            "short_grass",
            "fern",
        ];
        let roots = RootSystem {
            tree: Reference::named("minecraft:azalea_tree_feature"),
            hanging,
            roots,
            replace: replace.iter().map(|name| format!("minecraft:{name}")).collect(),
            spring: false,
        };
        out.push(("minecraft:azalea_root_system_feature".to_string(), Arc::new(roots)));
    }
    if let Some(sulfur) = id("sulfur") {
        // The trail's list: the ground a spring's sulfur may run through.
        let colours = [
            "white", "orange", "magenta", "light_blue", "yellow", "lime", "pink", "gray",
            "light_gray", "cyan", "purple", "blue", "brown", "green", "red", "black",
        ];
        let ground = [
            "powder_snow", "snow", "sand", "gravel", "clay", "red_sand", "dirt", "mud",
            "moss_block", "grass_block", "stone", "granite", "diorite", "andesite", "tuff",
            "deepslate",
        ];
        let replace = (ground.iter().map(|name| format!("minecraft:{name}")))
            .chain(colours.iter().map(|colour| format!("minecraft:{colour}_terracotta")))
            .collect();
        let trail = RootSystem {
            tree: Reference::named("minecraft:random_sulfur_spring_with_tuff_feature"),
            hanging: sulfur,
            roots: sulfur,
            replace,
            spring: true,
        };
        let name = "minecraft:sulfur_spring_trail_to_surface_feature";
        out.push((name.to_string(), Arc::new(trail)));
    }
    out
}
