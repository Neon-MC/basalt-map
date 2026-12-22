//! The Nether biomes' surface builders: the Overworld builder, which the wastes and the two
//! forests use with netherrack as their stone, and the capped builder of the soul sand valley
//! and the basalt deltas (sub_C752370).

use std::collections::HashMap;

use super::biome::BiomeSource;
use super::{HEIGHT, Nether, NetherChunk, SEA_LEVEL};
use crate::biome::{Block, Def};
use crate::blocks::Registry;
use crate::noise::LegacyOctaves;
use crate::rand::Mt;

/// An unset material.
const NONE: u16 = u16::MAX;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Builder {
    Overworld,
    Capped,
}

#[derive(Debug, Clone, Copy)]
struct Materials {
    top: u16,
    mid: u16,
    sea_floor: u16,
    foundation: u16,
    sea: u16,
}

impl Materials {
    fn list(&mut self) -> [&mut u16; 5] {
        [&mut self.top, &mut self.mid, &mut self.sea_floor, &mut self.foundation, &mut self.sea]
    }
}

/// One surface_material_adjustments entry: in its height range, where the adjustment noise is
/// in [min, max), its set materials replace the builder's.
struct Adjustment {
    frequency: f32,
    min: f32,
    max: f32,
    y_min: i32,
    y_max: i32,
    materials: Materials,
}

/// A capped builder material with a noise of its own.
struct Capped {
    block: u16,
    noise: LegacyOctaves,
}

pub(super) struct BiomeSurface {
    builder: Builder,
    materials: Materials,
    sea_floor_depth: i32,
    adjustments: Vec<Adjustment>,
    floors: Vec<Capped>,
    ceilings: Vec<Capped>,
    beach: u16,
}

/// A surface material's state, `NONE` for none: its states, or its default when they don't fit.
fn material(registry: &Registry, block: &Block) -> Result<u16, String> {
    if block.name.is_empty() {
        return Ok(NONE);
    }
    registry
        .lookup(&block.name, &block.states)
        .or_else(|| registry.default_state(&block.name))
        .ok_or_else(|| format!("surface block {} is missing", block.name))
}

fn materials(registry: &Registry, blocks: [&Block; 5]) -> Result<Materials, String> {
    let [top, mid, sea_floor, foundation, sea] = blocks.map(|b| material(registry, b));
    Ok(Materials {
        top: top?,
        mid: mid?,
        sea_floor: sea_floor?,
        foundation: foundation?,
        sea: sea?,
    })
}

/// The capped materials of a list, each with a one-octave noise on `*seed`, which counts up.
fn capped(registry: &Registry, blocks: &[Block], seed: &mut u32) -> Result<Vec<Capped>, String> {
    let mut out = Vec::new();
    for block in blocks {
        let noise = LegacyOctaves::new(&mut Mt::new(*seed), 1);
        out.push(Capped { block: material(registry, block)?, noise });
        *seed = seed.wrapping_add(1);
    }
    Ok(out)
}

/// The Molang height bounds the Nether biomes use: "variable.sea_level", maybe plus or minus a
/// whole number, or a number.
fn sea_level_expr(text: &str) -> Result<i32, String> {
    let text: String = text.chars().filter(|c| *c != ' ').collect();
    let bad = |e| format!("height bound {text}: {e}");
    match text.strip_prefix("variable.sea_level") {
        None => text.parse().map_err(bad),
        Some("") => Ok(SEA_LEVEL),
        Some(rest) => Ok(SEA_LEVEL + rest.trim_start_matches('+').parse::<i32>().map_err(bad)?),
    }
}

/// The Nether biomes' builders by biome id.
pub(super) fn load(
    seed: i64,
    registry: &Registry,
    defs: &HashMap<String, Def>,
    ids: &HashMap<String, u16>,
    biomes: &BiomeSource,
) -> Result<Vec<Option<BiomeSurface>>, String> {
    let size = ids.values().map(|&id| usize::from(id) + 1).max().unwrap_or(0);
    let mut out: Vec<Option<BiomeSurface>> = (0..size).map(|_| None).collect();
    for b in &biomes.biomes {
        let Some(def) = ids.iter().find(|(_, id)| **id == b.id).and_then(|(n, _)| defs.get(n))
        else {
            continue;
        };
        let Some(s) = &def.surface else { continue };
        let builder = match s.kind.as_str() {
            "minecraft:overworld" => Builder::Overworld,
            "minecraft:capped" => Builder::Capped,
            _ => continue,
        };
        let main = materials(registry, [&s.top, &s.mid, &s.sea_floor, &s.foundation, &s.sea])?;
        // The floors take seeds seed, seed + 1, ... and the ceilings carry on (sub_C7BFB60).
        let mut next = seed as u32;
        let floors = capped(registry, &s.floor_materials, &mut next)?;
        let ceilings = capped(registry, &s.ceiling_materials, &mut next)?;
        let mut adjustments = Vec::new();
        for a in &def.adjustments {
            let y_min = if a.height_min.is_empty() { 0 } else { sea_level_expr(&a.height_min)? };
            let y_max =
                if a.height_max.is_empty() { HEIGHT - 1 } else { sea_level_expr(&a.height_max)? };
            adjustments.push(Adjustment {
                frequency: a.frequency_scale,
                min: a.min,
                max: a.max,
                y_min,
                y_max,
                materials: materials(
                    registry,
                    [&a.top, &a.mid, &a.sea_floor, &a.foundation, &a.sea],
                )?,
            });
        }
        out[usize::from(b.id)] = Some(BiomeSurface {
            builder,
            materials: main,
            sea_floor_depth: s.sea_floor_depth,
            adjustments,
            floors,
            ceilings,
            beach: material(registry, &s.beach_material)?,
        });
    }
    Ok(out)
}

struct Column {
    x: usize,
    z: usize,
    wx: i32,
    wz: i32,
    noise: f32,
}

/// The capped material whose noise is highest at the column, the first on a tie; a single
/// material needs no noise.
fn pick(list: &[Capped], col: &Column) -> u16 {
    match list {
        [] => NONE,
        [only] => only.block,
        _ => {
            let mut best = (list[0].block, -1.0f32);
            for m in list {
                let v = m.noise.sample(
                    col.wx as f32 * 0.0625,
                    SEA_LEVEL as f32,
                    col.wz as f32 * 0.0625,
                ) * m.noise.scale();
                if v > best.1 {
                    best = (m.block, v);
                }
            }
            best.0
        }
    }
}

/// A builder's depth for a column: the noise plus a draw.
fn depth(random: &mut Mt, noise: f32) -> i32 {
    (random.float() * 0.25 + ((f64::from(noise) / 3.0) as f32 + 3.0)) as i32
}

impl Nether {
    /// Runs the builders, x outer and z inner, going on with the chunk's random after the
    /// bedrock.
    pub(super) fn surface(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        chunk: &mut NetherChunk,
        random: &mut Mt,
    ) {
        let mut noise = [0.0f32; 256];
        let (x0, z0) = (chunk_x * 16, chunk_z * 16);
        self.surface_depth.surface_noise(&mut noise, x0, z0, 0.0625);
        for x in 0..16 {
            for z in 0..16 {
                let biome = usize::from(chunk.biomes[z << 4 | x]);
                let Some(Some(surface)) = self.surfaces.get(biome) else { continue };
                let col =
                    Column { x, z, wx: x0 + x as i32, wz: z0 + z as i32, noise: noise[x + 16 * z] };
                match surface.builder {
                    Builder::Overworld => self.overworld_surface(chunk, random, &col, surface),
                    Builder::Capped => self.capped_surface(chunk, random, &col, surface),
                }
            }
        }
    }

    /// The materials at a height after the adjustments.
    fn adjusted(&self, s: &BiomeSurface, col: &Column, y: i32) -> Materials {
        let mut m = s.materials;
        for a in &s.adjustments {
            if y < a.y_min || y > a.y_max {
                continue;
            }
            let f = a.frequency;
            let v = self.adjustment.sum_3(f * col.wx as f32, 0.0, f * col.wz as f32)
                * self.adjustment.scale;
            if v < a.min || v >= a.max {
                continue;
            }
            let mut from = a.materials;
            for (to, from) in m.list().into_iter().zip(from.list()) {
                if *from != NONE {
                    *to = *from;
                }
            }
        }
        m
    }

    /// The Overworld builder over a Nether column: the top and mid materials over the first
    /// netherrack under air, walking down from the top of the world. BDS starts at a height map
    /// the Nether never fills, so the roof's highest netherrack between the bedrock is capped
    /// too.
    fn overworld_surface(
        &self,
        c: &mut NetherChunk,
        random: &mut Mt,
        col: &Column,
        s: &BiomeSurface,
    ) {
        let ids = self.ids;
        let (x, z) = (col.x, col.z);
        let depth = depth(random, col.noise);
        let depth_sea = depth + s.sea_floor_depth;
        let mut run = -1;
        // The materials carried down start as the adjusted ones at the top of the world.
        let top_materials = self.adjusted(s, col, HEIGHT - 1);
        let (mut prev_top, mut prev_mid) = (top_materials.top, top_materials.mid);
        let surface_y = SEA_LEVEL;
        for y in (1..HEIGHT).rev() {
            let block = c.block(x, y, z);
            if block == ids.bedrock {
                continue;
            }
            if block == ids.air {
                run = -1;
                continue;
            }
            if block != ids.netherrack {
                continue;
            }
            let cur = self.adjusted(s, col, y);
            if run == -1 {
                let (mut top_block, mut fill) = (ids.air, cur.foundation);
                if depth > 0 {
                    (top_block, fill) = (prev_top, prev_mid);
                    if y >= surface_y - 4 && y <= surface_y + 1 {
                        (top_block, fill) = (cur.top, cur.mid);
                    }
                }
                if y < surface_y && top_block == ids.air {
                    top_block = cur.sea;
                }
                if y >= surface_y - 1 {
                    c.set(x, y, z, top_block);
                    (prev_top, prev_mid) = (top_block, fill);
                } else if y < surface_y - depth_sea || y == 1 {
                    c.set(x, y, z, cur.sea_floor);
                    (prev_top, prev_mid) = (ids.air, cur.foundation);
                } else {
                    c.set(x, y, z, fill);
                    (prev_top, prev_mid) = (top_block, fill);
                }
                run = depth;
            } else if run <= 0 {
                c.set(x, y, z, cur.foundation);
            } else {
                c.set(x, y, z, prev_mid);
                run -= 1;
            }
        }
    }

    /// The capped builder: walking up the column, it caps each ceiling's underside with a
    /// ceiling material and each floor's top with a floor material (or the beach material by
    /// the lava sea), then turns lava into the sea material and netherrack into the foundation.
    fn capped_surface(&self, c: &mut NetherChunk, random: &mut Mt, col: &Column, s: &BiomeSurface) {
        let floor_depth = depth(random, col.noise);
        let ceiling_depth = depth(random, col.noise);
        let (floor, ceiling) = (pick(&s.floors, col), pick(&s.ceilings, col));
        let beach = s.beach != NONE && {
            let b = &self.beach;
            b.sample(col.wx as f32 * 0.03125, 109.0, col.wz as f32 * 0.03125) * b.scale() > 0.0
        };
        let (x, z) = (col.x, col.z);
        let mut prev = self.solid(c.block(x, 0, z));
        for y in 0..HEIGHT {
            let solid = self.solid(c.block(x, y, z));
            if solid != prev {
                if solid {
                    // A ceiling's underside: cap upward.
                    let end = (y + ceiling_depth).max(-1).min(HEIGHT);
                    let mut yy = y;
                    while yy != end && self.solid(c.block(x, yy, z)) {
                        if ceiling != NONE {
                            c.set(x, yy, z, ceiling);
                        }
                        yy += 1;
                    }
                } else {
                    // A floor's top at y - 1: cap downward.
                    let end = (y - 1 - floor_depth).max(-1).min(HEIGHT);
                    let mut yy = y - 1;
                    while yy != end && self.solid(c.block(x, yy, z)) {
                        let m = if beach && (SEA_LEVEL - 5..=SEA_LEVEL).contains(&yy) {
                            s.beach
                        } else {
                            floor
                        };
                        if m != NONE {
                            c.set(x, yy, z, m);
                        }
                        yy -= 1;
                    }
                }
                prev = solid;
            }
            let block = c.block(x, y, z);
            if block != self.ids.netherrack {
                if block == self.ids.lava && s.materials.sea != NONE {
                    c.set(x, y, z, s.materials.sea);
                }
            } else if s.materials.foundation != NONE {
                c.set(x, y, z, s.materials.foundation);
            }
        }
    }
}
