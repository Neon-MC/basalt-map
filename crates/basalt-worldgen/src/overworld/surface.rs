//! Surface builders paint the top of the terrain after the stone shape is filled. Each biome's
//! file names a builder and its materials, and only the algorithms live here. Heights in this
//! file are local column indices, `y - MIN_Y`.

use std::collections::HashMap;

use super::aquifer::preliminary_surface;
use super::climate::Climate;
use super::fill::Chunk;
use super::mesa::{MesaNoises, mesa_surface};
use super::terrain::Shape;
use super::{HEIGHT, MAX_Y, MIN_Y, SEA_LEVEL};
use crate::biome::{Block, Def, Surface};
use crate::blocks::Registry;
use crate::noise::{Normal, SimplexOctaves, truncate};
use crate::rand::{Mt, Positional, Xoroshiro, seed_128};

/// An unset material.
pub const NO_BLOCK: u16 = u16::MAX;
const NO_WATER_TOP: i32 = i32::MIN + 1000;
const SEA_LOCAL: i32 = SEA_LEVEL - MIN_Y;
const TOP_LOCAL: i32 = HEIGHT as i32 - 1;
/// The height difference two blocks apart that makes a column steep.
const STEEP_DROP: i32 = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Overworld,
    Swamp,
    FrozenOcean,
    Mesa,
    Gradient,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Materials {
    pub top: u16,
    pub mid: u16,
    pub sea_floor: u16,
    pub foundation: u16,
    pub sea: u16,
}

impl Materials {
    fn overlay(&mut self, other: &Self) {
        let pairs = [
            (&mut self.top, other.top),
            (&mut self.mid, other.mid),
            (&mut self.sea_floor, other.sea_floor),
            (&mut self.foundation, other.foundation),
            (&mut self.sea, other.sea),
        ];
        for (slot, value) in pairs {
            if value != NO_BLOCK {
                *slot = value;
            }
        }
    }
}

struct MaterialAdjustment {
    frequency: f32,
    min: f32,
    max: f32,
    materials: Materials,
}

struct GradientSpecifier {
    min: f32,
    max: f32,
    block: u16,
}

/// A biome's builder with its blocks resolved.
pub struct BiomeSurface {
    kind: Kind,
    pub mats: Materials,
    sea_floor_depth: i32,
    adjustments: Vec<MaterialAdjustment>,
    steep: u16,
    north: bool,
    south: bool,
    west: bool,
    east: bool,
    temperature: f32,
    frozen_patches: bool,
    puddle_depth: i32,
    pub clay: u16,
    pub hard_clay: u16,
    pub pillars: bool,
    pub forest: bool,
    gradient: Option<Normal>,
    non_replaceable: Vec<u16>,
    specifiers: Vec<GradientSpecifier>,
}

/// The blocks builders compare against and place.
#[derive(Debug, Clone)]
pub struct SurfaceBlocks {
    pub air: u16,
    pub stone: u16,
    pub water: u16,
    pub bedrock: u16,
    pub grass: u16,
    pub sand: u16,
    pub gravel: u16,
    pub red_sand: u16,
    pub suspicious_sand: u16,
    pub sandstone: u16,
    pub red_sandstone: u16,
    pub flowing_water: u16,
    pub lava: u16,
    pub flowing_lava: u16,
    pub ice: u16,
    pub packed_ice: u16,
    pub blue_ice: u16,
    pub snow: u16,
    pub netherrack: u16,
    pub coarse_dirt: u16,
    pub replaceable: Vec<u16>,
    pub terracotta: [u16; 16],
}

const TERRACOTTA: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

impl SurfaceBlocks {
    /// Resolves every block by name, or names the first one missing.
    pub fn resolve(registry: &Registry) -> Result<Self, String> {
        let get = |name: &str| {
            let full = format!("minecraft:{name}");
            registry.default_state(&full).ok_or(full)
        };
        let mut terracotta = [0; 16];
        for (slot, colour) in terracotta.iter_mut().zip(TERRACOTTA) {
            *slot = get(&format!("{colour}_terracotta"))?;
        }
        let mut replaceable = Vec::new();
        for name in [
            "stone",
            "granite",
            "polished_granite",
            "diorite",
            "polished_diorite",
            "andesite",
            "polished_andesite",
        ] {
            replaceable.push(get(name)?);
        }
        Ok(Self {
            air: get("air")?,
            stone: get("stone")?,
            water: get("water")?,
            bedrock: get("bedrock")?,
            grass: get("grass_block")?,
            sand: get("sand")?,
            gravel: get("gravel")?,
            red_sand: get("red_sand")?,
            suspicious_sand: get("suspicious_sand")?,
            sandstone: get("sandstone")?,
            red_sandstone: get("red_sandstone")?,
            flowing_water: get("flowing_water")?,
            lava: get("lava")?,
            flowing_lava: get("flowing_lava")?,
            ice: get("ice")?,
            packed_ice: get("packed_ice")?,
            blue_ice: get("blue_ice")?,
            snow: get("snow")?,
            netherrack: get("netherrack")?,
            coarse_dirt: get("coarse_dirt")?,
            replaceable,
            terracotta,
        })
    }

    pub fn liquid(&self, block: u16) -> bool {
        [self.water, self.flowing_water, self.lava, self.flowing_lava].contains(&block)
    }

    fn sand_family(&self, block: u16) -> bool {
        [self.sand, self.red_sand, self.suspicious_sand].contains(&block)
    }
}

/// One column being built.
pub struct Column {
    pub x: usize,
    pub z: usize,
    pub wx: i32,
    pub wz: i32,
    pub noise: f32,
    top: i32,
    pub start: i32,
    end: i32,
}

/// The forked factory for a seed, as the terrain noises use.
fn builder_factory(seed: i64) -> Positional {
    let (lo, hi) = seed_128(seed);
    Xoroshiro::new(lo, hi).fork()
}

/// Per-world noises the builders share.
pub struct SurfaceNoises {
    depth: SimplexOctaves,
    adjustment: SimplexOctaves,
    swamp: SimplexOctaves,
    frozen_a: SimplexOctaves,
    frozen_b: SimplexOctaves,
    height_temperature: SimplexOctaves,
    ice_surface: Normal,
    ice_pillar: Normal,
    ice_roof: Normal,
    iceberg_random: Positional,
    mesa: MesaNoises,
}

impl SurfaceNoises {
    pub fn new(seed: i64, world: &Positional) -> Self {
        let low = seed as u32;
        let mut depth_random = world.from_name("minecraft:surface");

        // The adjustment noise throws away its first 20202 draws.
        let mut adjustment_random = Mt::new(low);
        for _ in 0..20_202 {
            adjustment_random.next_u32();
        }

        let small = builder_factory(i64::from(seed as i32));
        let normal = |name, first, amplitudes: &[f32]| {
            Normal::new(&mut small.from_name(name), first, amplitudes)
        };
        Self {
            depth: SimplexOctaves::new(&mut depth_random, 4, true),
            adjustment: SimplexOctaves::new(&mut adjustment_random, 3, false),
            swamp: SimplexOctaves::new(&mut Mt::new(low), 2, false),
            // Partially frozen oceans use fixed seeds, the same in every world.
            frozen_a: SimplexOctaves::new(&mut Mt::new(3456), 3, false),
            frozen_b: SimplexOctaves::new(&mut Mt::new(2345), 1, false),
            height_temperature: SimplexOctaves::new(&mut Mt::new(1234), 1, false),
            ice_surface: normal("minecraft:iceberg_surface", -6, &[1.0, 1.0, 1.0]),
            ice_pillar: normal("minecraft:iceberg_pillar", -6, &[1.0, 1.0, 1.0, 1.0]),
            ice_roof: normal("minecraft:iceberg_pillar_roof", -3, &[1.0]),
            iceberg_random: small,
            mesa: MesaNoises::new(low, &small),
        }
    }
}

/// Every biome's builders, indexed by biome id.
pub struct Surfaces {
    pub noises: SurfaceNoises,
    pub blocks: SurfaceBlocks,
    surfaces: Vec<Option<BiomeSurface>>,
    subsurfaces: Vec<Option<BiomeSurface>>,
}

/// Maps an old block with a state to the block newer versions split it into, such as `dirt`
/// with `dirt_type=coarse` becoming `coarse_dirt`.
pub(super) fn flattened(block: &Block) -> Option<String> {
    if block.states.len() != 1 {
        return None;
    }
    let state = block.states.values().next()?.as_str()?;
    let name = block.name.strip_prefix("minecraft:").unwrap_or(&block.name);
    Some(format!("minecraft:{state}_{name}"))
}

fn resolve(registry: &Registry, block: &Block) -> Result<u16, String> {
    if block.name.is_empty() {
        return Ok(NO_BLOCK);
    }
    registry
        .lookup(&block.name, &block.states)
        .or_else(|| flattened(block).and_then(|name| registry.default_state(&name)))
        .ok_or_else(|| format!("surface block {} is missing", block.name))
}

fn materials(registry: &Registry, blocks: [&Block; 5]) -> Result<Materials, String> {
    let [top, mid, sea_floor, foundation, sea] = blocks;
    Ok(Materials {
        top: resolve(registry, top)?,
        mid: resolve(registry, mid)?,
        sea_floor: resolve(registry, sea_floor)?,
        foundation: resolve(registry, foundation)?,
        sea: resolve(registry, sea)?,
    })
}

fn build(
    registry: &Registry,
    world: &Positional,
    def: &Def,
    source: &Surface,
) -> Result<Option<BiomeSurface>, String> {
    let kind = match source.kind.as_str() {
        "minecraft:overworld" => Kind::Overworld,
        "minecraft:swamp" => Kind::Swamp,
        "minecraft:frozen_ocean" => Kind::FrozenOcean,
        "minecraft:mesa" => Kind::Mesa,
        "minecraft:noise_gradient" => Kind::Gradient,
        _ => return Ok(None),
    };
    let s = source;
    let mut surface = BiomeSurface {
        kind,
        mats: materials(registry, [&s.top, &s.mid, &s.sea_floor, &s.foundation, &s.sea])?,
        sea_floor_depth: s.sea_floor_depth,
        adjustments: Vec::new(),
        steep: NO_BLOCK,
        north: false,
        south: false,
        west: false,
        east: false,
        temperature: def.temperature,
        frozen_patches: def.partially_frozen,
        puddle_depth: if kind == Kind::Swamp { s.max_puddle_depth } else { 0 },
        clay: 0,
        hard_clay: 0,
        pillars: kind == Kind::Mesa && s.bryce_pillars,
        forest: kind == Kind::Mesa && s.has_forest,
        gradient: None,
        non_replaceable: Vec::new(),
        specifiers: Vec::new(),
    };
    if kind == Kind::Mesa {
        surface.clay = resolve(registry, &s.clay_material)?;
        surface.hard_clay = resolve(registry, &s.hard_clay_material)?;
    }
    if kind == Kind::Gradient {
        let mut random = world.from_name(&s.noise_name);
        surface.gradient = Some(Normal::new(&mut random, s.first_octave, &s.amplitudes));
        for block in &s.non_replaceable {
            surface.non_replaceable.push(resolve(registry, block)?);
        }
        for specifier in &s.specifiers {
            let block = resolve(registry, &specifier.block)?;
            surface.specifiers.push(GradientSpecifier {
                min: specifier.min,
                max: specifier.max,
                block,
            });
        }
    }
    for a in &def.adjustments {
        // Height ranges are Nether-only and need Molang.
        if !a.height_min.is_empty() || !a.height_max.is_empty() {
            continue;
        }
        surface.adjustments.push(MaterialAdjustment {
            frequency: a.frequency_scale,
            min: a.min,
            max: a.max,
            materials: materials(registry, [&a.top, &a.mid, &a.sea_floor, &a.foundation, &a.sea])?,
        });
    }
    if let Some(steep) = &def.steep {
        surface.steep = resolve(registry, &steep.material)?;
        (surface.north, surface.south) = (steep.north, steep.south);
        (surface.west, surface.east) = (steep.west, steep.east);
    }
    Ok(Some(surface))
}

fn column_top(chunk: &Chunk, x: usize, z: usize, air: u16) -> i32 {
    (0..=TOP_LOCAL).rev().find(|&y| chunk.local(x, y, z) != air).unwrap_or(-1)
}

impl Surfaces {
    pub fn new(
        seed: i64,
        world: &Positional,
        registry: &Registry,
        defs: &HashMap<String, Def>,
        ids: &HashMap<&'static str, u16>,
    ) -> Result<Self, String> {
        let size = ids.values().max().map_or(0, |&id| usize::from(id) + 1);
        let mut surfaces: Vec<Option<BiomeSurface>> = (0..size).map(|_| None).collect();
        let mut subsurfaces: Vec<Option<BiomeSurface>> = (0..size).map(|_| None).collect();
        for (name, &id) in ids {
            let Some(def) = defs.get(*name) else { continue };
            if let Some(surface) = &def.surface {
                surfaces[usize::from(id)] = build(registry, world, def, surface)?;
            }
            if let Some(surface) = &def.subsurface {
                subsurfaces[usize::from(id)] = build(registry, world, def, surface)?;
            }
        }
        Ok(Self {
            noises: SurfaceNoises::new(seed, world),
            blocks: SurfaceBlocks::resolve(registry)?,
            surfaces,
            subsurfaces,
        })
    }

    /// A biome's temperature at a block, which cools above sea level + 17, varying per column.
    pub fn temperature(&self, biome: u16, x: i32, y: i32, z: i32) -> f32 {
        const LIMIT: i32 = SEA_LEVEL + 17;
        let Some(Some(surface)) = self.surfaces.get(usize::from(biome)) else { return 1.0 };
        let temperature = self.temperature_at(surface, x, z);
        if y <= LIMIT {
            return temperature;
        }
        let noise = self.noises.height_temperature.sum_2(x as f32 * 0.125, z as f32 * 0.125);
        // The game stores this per column in a byte, at an eighth of the scale.
        let column = (truncate(noise * 8.0 * 8.0) as i8) as f32;
        let height = (y as f32 + column * 0.125) - LIMIT as f32;
        temperature + (f64::from(height * -0.05) / 40.0) as f32
    }

    /// `query.noise(x, z)` in feature rules, which shares a noise with frozen oceans.
    pub fn query_noise(&self, x: f32, z: f32) -> f32 {
        self.noises.frozen_b.sum_2(x, z)
    }

    /// The noise flowers choose by, the same one scaled to about -1 to 1.
    pub fn flower_noise(&self, x: f32, z: f32) -> f32 {
        let noise = &self.noises.frozen_b;
        noise.sum_2(x, z) * noise.scale
    }

    /// Runs the builders x outer and z inner, continuing `random` from the bedrock floor.
    pub fn run(
        &self,
        climate: &Climate,
        shape: &Shape,
        chunk_x: i32,
        chunk_z: i32,
        biomes: &[u16],
        chunk: &mut Chunk,
        random: &mut Mt,
    ) {
        let (x0, z0) = (chunk_x * 16, chunk_z * 16);
        let mut depth = [0.0; 256];
        self.noises.depth.surface_depth(&mut depth, x0, z0);

        let mut floors = [0; 16];
        for qx in 0..4 {
            for qz in 0..4 {
                let column = climate.column(shape, chunk_x * 4 + qx, chunk_z * 4 + qz);
                let y = preliminary_surface(&column);
                floors[(qx * 4 + qz) as usize] = (y - 8).clamp(MIN_Y, MAX_Y - 1) - MIN_Y;
            }
        }

        for x in 0..16 {
            for z in 0..16 {
                let top = column_top(chunk, x, z, self.blocks.air);
                let column = Column {
                    x,
                    z,
                    wx: x0 + x as i32,
                    wz: z0 + z as i32,
                    noise: depth[x + 16 * z],
                    top,
                    start: floors[(x >> 2) * 4 + (z >> 2)],
                    end: TOP_LOCAL,
                };
                let height = (top + 1).min(TOP_LOCAL) as usize;
                let biome = usize::from(biomes[height << 8 | z << 4 | x]);
                if let Some(Some(surface)) = self.surfaces.get(biome) {
                    self.build_column(chunk, random, &column, surface);
                }
            }
        }
        self.subsurface(chunk, biomes, x0, z0);
    }

    fn subsurface(&self, chunk: &mut Chunk, biomes: &[u16], x0: i32, z0: i32) {
        for x in 0..16 {
            for z in 0..16 {
                let top = column_top(chunk, x, z, self.blocks.air);
                if top < 0 {
                    continue;
                }
                let mut column = Column {
                    x,
                    z,
                    wx: x0 + x as i32,
                    wz: z0 + z as i32,
                    noise: 0.0,
                    top,
                    start: 0,
                    end: 0,
                };
                let (mut start, mut current) = (0, biomes[z << 4 | x]);
                for y in 1..=top {
                    let biome = biomes[(y as usize) << 8 | z << 4 | x];
                    if biome != current {
                        self.subsurface_run(chunk, &mut column, current, start, y);
                        (start, current) = (y, biome);
                    }
                }
                self.subsurface_run(chunk, &mut column, current, start, top + 1);
            }
        }
    }

    /// Leaves the run's top block alone, as worlds keep stone there in sulfur and ice caves.
    fn subsurface_run(
        &self,
        chunk: &mut Chunk,
        column: &mut Column,
        biome: u16,
        start: i32,
        end: i32,
    ) {
        if let Some(Some(surface)) = self.subsurfaces.get(usize::from(biome)) {
            column.start = start;
            column.end = end - 1;
            self.gradient(chunk, column, surface);
        }
    }

    fn build_column(&self, chunk: &mut Chunk, random: &mut Mt, c: &Column, s: &BiomeSurface) {
        match s.kind {
            Kind::Overworld => self.default_surface(chunk, random, c, s),
            Kind::Swamp => self.swamp(chunk, random, c, s),
            Kind::FrozenOcean => self.frozen(chunk, random, c, s),
            Kind::Mesa => mesa_surface(&self.noises.mesa, &self.blocks, chunk, random, c, s),
            Kind::Gradient => self.gradient(chunk, c, s),
        }
    }

    /// Frozen oceans have noise patches at 0.2 that stay open.
    fn temperature_at(&self, surface: &BiomeSurface, wx: i32, wz: i32) -> f32 {
        if !surface.frozen_patches {
            return surface.temperature;
        }
        let (x, z) = (wx as f32, wz as f32);
        let n = &self.noises;
        let total = n.frozen_a.sum_2(x * 0.05, z * 0.05) + n.frozen_b.sum_2(x * 0.2, z * 0.2);
        if total < 0.3 && n.frozen_b.sum_2(x * 0.09, z * 0.09) < 0.8 {
            return 0.2;
        }
        surface.temperature
    }

    /// Later matches override earlier ones field by field.
    fn adjusted(&self, surface: &BiomeSurface, column: &Column) -> Materials {
        let mut materials = surface.mats;
        let noise = &self.noises.adjustment;
        for a in &surface.adjustments {
            let f = a.frequency;
            let (x, z) = (f * column.wx as f32, f * column.wz as f32);
            let value = noise.sum_3(x, f * 0.0, z) * noise.scale;
            if !(value < a.min || value >= a.max) {
                materials.overlay(&a.materials);
            }
        }
        materials
    }

    fn steep_at(&self, chunk: &Chunk, s: &BiomeSurface, x: usize, z: usize) -> bool {
        let air = self.blocks.air;
        let top = |x, z| column_top(chunk, x, z, air);
        if s.north || s.south {
            let d = top(x, z.saturating_sub(1)) - top(x, z.min(14) + 1);
            if (s.south && d >= STEEP_DROP) || (s.north && d <= -STEEP_DROP) {
                return true;
            }
        }
        if s.west || s.east {
            let d = top(x.saturating_sub(1), z) - top(x.min(14) + 1, z);
            if (s.east && d >= STEEP_DROP) || (s.west && d <= -STEEP_DROP) {
                return true;
            }
        }
        false
    }

    /// Top and mid materials over the first stone below air, the sea floor deep under water,
    /// and sandstone under sand.
    fn default_surface(
        &self,
        chunk: &mut Chunk,
        random: &mut Mt,
        column: &Column,
        surface: &BiomeSurface,
    ) {
        let b = &self.blocks;
        let (x, z) = (column.x, column.z);
        let temperature = self.temperature_at(surface, column.wx, column.wz);
        let mut current = self.adjusted(surface, column);
        if surface.steep != NO_BLOCK && self.steep_at(chunk, surface, x, z) {
            current.top = surface.steep;
            current.mid = surface.steep;
        }
        let roll = random.float();
        let depth = (roll * 0.25 + ((f64::from(column.noise) / 3.0) as f32 + 3.0)) as i32;
        let depth_sea = depth + surface.sea_floor_depth;

        let mut run = -1;
        let mut water_top = NO_WATER_TOP;
        let (mut previous_top, mut previous_mid) = (current.top, current.mid);
        let mut y = (column.top + 1).min(TOP_LOCAL);
        while y > column.start {
            let local = y;
            y -= 1;
            let block = chunk.local(x, local, z);
            if block == b.bedrock {
                continue;
            }
            // Sand or gravel left over air or liquid becomes stone of its kind so it can't hang.
            let exposed = block == b.air || b.liquid(block);
            if current.foundation != b.netherrack && run >= 0 && exposed && local < TOP_LOCAL {
                let above = chunk.local(x, local + 1, z);
                if above == b.sand {
                    chunk.put(x, local + 1, z, b.sandstone);
                } else if above == b.red_sand {
                    chunk.put(x, local + 1, z, b.red_sandstone);
                } else if above == b.gravel {
                    chunk.put(x, local + 1, z, current.foundation);
                }
            }
            if block == b.air {
                run = -1;
                water_top = NO_WATER_TOP;
                continue;
            }
            let surface_y = water_top;
            if !b.replaceable.contains(&block) {
                if block == b.water {
                    chunk.put(x, local, z, current.sea);
                }
                // Lava leaves the water top where it was.
                let water = block == b.water || block == b.flowing_water;
                if water || block == b.packed_ice || block == b.blue_ice {
                    water_top = water_top.max(local + 1);
                }
                continue;
            }

            if run == -1 {
                let (mut top, mut fill) = (b.air, current.foundation);
                if depth > 0 {
                    (top, fill) = (previous_top, previous_mid);
                    if local >= surface_y - 4 && local <= surface_y + 1 {
                        (top, fill) = (current.top, current.mid);
                    }
                }
                if local < surface_y && top == b.air {
                    top = current.sea;
                    if current.sea == b.water && temperature < 0.15 {
                        top = b.ice;
                    }
                }
                if local >= surface_y - 1 {
                    chunk.put(x, local, z, top);
                    (previous_top, previous_mid) = (top, fill);
                } else if local < surface_y - depth_sea || local == column.start + 1 {
                    chunk.put(x, local, z, current.sea_floor);
                    (previous_top, previous_mid) = (b.air, current.foundation);
                } else {
                    chunk.put(x, local, z, fill);
                    (previous_top, previous_mid) = (top, fill);
                }
                run = depth;
            } else if run <= 0 {
                chunk.put(x, local, z, current.foundation);
            } else {
                chunk.put(x, local, z, previous_mid);
                run -= 1;
                if run == 0 && b.sand_family(previous_mid) {
                    let extra = random.int_n(4);
                    previous_mid = b.sandstone;
                    run = (local - surface_y).max(0) + extra;
                }
            }
        }
    }

    /// Floods low ground with puddles where the swamp noise is positive.
    fn swamp(&self, chunk: &mut Chunk, random: &mut Mt, c: &Column, s: &BiomeSurface) {
        let water = self.blocks.water;
        let noise = self.noises.swamp.sum_2(c.wx as f32 * 0.25, c.wz as f32 * 0.25);
        let height = c.top + 1;
        if noise > 0.0 && height <= SEA_LOCAL {
            let stop = SEA_LOCAL - s.puddle_depth;
            let mut y = height;
            while y > stop {
                if chunk.local(c.x, y - 1, c.z) != water {
                    chunk.put(c.x, y - 1, c.z, water);
                    break;
                }
                y -= 1;
            }
        }
        self.default_surface(chunk, random, c, s);
    }

    /// Raises icebergs of packed ice and snow from the sea. A column with no iceberg is left as
    /// it is, its sea floor bare stone.
    fn frozen(&self, chunk: &mut Chunk, random: &mut Mt, c: &Column, s: &BiomeSurface) {
        let n = &self.noises;
        let b = &self.blocks;
        let (x, z) = (c.wx as f32, c.wz as f32);
        let e = (n.ice_surface.sample(x, 0.0, z).abs() * 8.25)
            .min(n.ice_pillar.sample(x * 1.28, 0.0, z * 1.28) * 15.0);
        if e <= 1.8 {
            return;
        }
        let roof_noise = n.ice_roof.sample(x * 1.17, 0.0, z * 1.17) * 1.5;
        let roof = (f64::from(roof_noise.abs()) * 40.0).ceil() as f32 + 14.0;
        let mut f = (e * e * 1.2).min(roof);
        if self.temperature_at(s, c.wx, c.wz) > 0.1 {
            f -= 2.0;
        }
        // The bounds are cut to whole numbers as world heights.
        let (mut bottom, mut top) = (0, 0);
        if f > 2.0 {
            bottom = (SEA_LEVEL as f32 - f - 7.0) as i32 - MIN_Y;
            top = (SEA_LEVEL as f32 + f) as i32 - MIN_Y;
        }

        let mut roll = n.iceberg_random.at_wide(c.wx, 0, c.wz);
        let max_snow = roll.int_n(4) + 2;
        let snow_y = SEA_LOCAL + 18 + roll.int_n(10);
        let mut snow = 0;
        // Unlike the default surface, this walk takes in the column's floor.
        for local in (c.start..=(c.top + 1).max(top + 1)).rev() {
            if local > TOP_LOCAL {
                continue;
            }
            let block = chunk.local(c.x, local, c.z);
            let place = if block == b.air && local < top {
                roll.float() > 0.01
            } else if f > 2.0 && block == b.water && local > bottom && local < SEA_LOCAL {
                roll.float() > 0.15
            } else {
                false
            };
            if !place {
                continue;
            }
            if snow > max_snow || local <= snow_y {
                chunk.put(c.x, local, c.z, b.packed_ice);
            } else {
                chunk.put(c.x, local, c.z, b.snow);
                snow += 1;
            }
        }
        self.default_surface(chunk, random, c, s);
    }

    /// Replaces solid blocks by the first specifier whose `(min, max]` holds the noise.
    fn gradient(&self, chunk: &mut Chunk, column: &Column, surface: &BiomeSurface) {
        let Some(noise) = &surface.gradient else { return };
        if surface.specifiers.is_empty() {
            return;
        }
        let b = &self.blocks;
        let mut y = (column.end - 1).min(column.top + 1);
        while y >= column.start {
            let local = y;
            y -= 1;
            let block = chunk.local(column.x, local, column.z);
            if block == b.air || b.liquid(block) || surface.non_replaceable.contains(&block) {
                continue;
            }
            let world_y = (local + MIN_Y) as f32;
            let value = noise.sample(column.wx as f32, world_y, column.wz as f32);
            let value = value.max(-1.0).min(1.0);
            if let Some(specifier) =
                surface.specifiers.iter().find(|s| s.min < value && value <= s.max)
            {
                chunk.put(column.x, local, column.z, specifier.block);
            }
        }
    }
}
