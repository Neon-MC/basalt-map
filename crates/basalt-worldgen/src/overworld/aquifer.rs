//! Aquifers decide what fills empty space: water or lava at a per-cell level, or air.

use std::collections::HashMap;

use super::SEA_LEVEL;
use super::climate::{Climate, Column, named};
use super::terrain::Shape;
use crate::noise::Normal;
use crate::rand::Positional;

const NO_FLUID_LEVEL: i32 = -4096;
pub const NO_SURFACE: i32 = 0x7FFF;
/// Density grid corners below the top one.
const SURFACE_CORNERS: i32 = 40;

/// The chunk offsets whose preliminary surface a cell checks.
const NEIGHBOURS: [(i32, i32); 13] = [
    (-2, -1),
    (-1, -1),
    (0, -1),
    (1, -1),
    (-3, 0),
    (-2, 0),
    (-1, 0),
    (0, 0),
    (1, 0),
    (-2, 1),
    (-1, 1),
    (0, 1),
    (1, 1),
];

const MIN_CELL_Y: i32 = -6;
const CELLS_Y: usize = 34;
const GRID_CELLS: usize = 3 * CELLS_Y * 3;
const GROUPS: usize = 2 * CELLS_Y * 2;
/// The quarts a side of the surfaces kept by place, and a surface not worked out yet.
const SURFACES: usize = 32;
const UNKNOWN: i32 = i32::MIN;

pub struct AquiferNoises {
    barrier: Normal,
    flood: Normal,
    spread: Normal,
    lava: Normal,
    positional: Positional,
}

impl AquiferNoises {
    pub fn new(world: &Positional) -> Self {
        let noise = |name: &str, first| named(world, &format!("minecraft:{name}"), first, &[1.0]);
        Self {
            barrier: noise("aquifer_barrier", -3),
            flood: noise("aquifer_fluid_level_floodedness", -7),
            spread: noise("aquifer_fluid_level_spread", -5),
            lava: noise("aquifer_lava", -1),
            positional: world.from_name("minecraft:aquifer").fork(),
        }
    }
}

/// The preliminary surface: the highest corner, scanning down from y 248 in steps of 8, whose
/// density without jaggedness passes 50 after the slides.
pub fn preliminary_surface(column: &Column) -> i32 {
    let mut y = 248;
    let mut segment = 1;
    for j in (0..SURFACE_CORNERS).rev() {
        let mut d = ((y as f32 * -0.007_812_5 + 1.0) + column.offset) * column.factor;
        if d > 0.0 {
            d *= 4.0;
        }
        d += -90.0;
        let scale = segment as f32 * 0.5;
        if scale <= 1.0 {
            d = (d + 10.0) * scale - 10.0;
        }
        let mut value = d;
        let bottom = j as u8 as f32 / 3.0;
        if !(1.0 < bottom) {
            value = (value - 15.0) * bottom + 15.0;
        }
        if value > 50.0 {
            return y & !7;
        }
        segment += 1;
        y -= 8;
    }
    NO_SURFACE
}

#[derive(Debug, Clone, Copy, Default)]
struct Center {
    x: i32,
    y: i32,
    z: i32,
    made: bool,
    fluid: Option<(i32, bool)>,
}

/// The 12 cells a block searches. When they share a fluid, the result doesn't depend on which
/// is nearest, which covers all of the sky and most open water.
#[derive(Debug, Clone, Copy, Default)]
struct Group {
    made: bool,
    uniform: bool,
    level: i32,
    lava: bool,
    cells: [usize; 12],
    /// Where each cell's centre is.
    centres: [[i32; 3]; 12],
}

/// What a block sample found.
#[derive(Debug, Clone, Copy, Default)]
pub struct Sample {
    pub level: i32,
    pub lava: bool,
    pub density: f32,
    /// Whether fluid placed here takes a block tick, where the sample worked it out: none after
    /// a uniform group's, which skips the distances it needs.
    pub tick: Option<bool>,
}

/// How close the two nearest cell centres' squared distances must be for the fluid placed at a
/// block to take a tick, as BDS has it (Helix c7e981c): 1 - |d2 - d1| * 0.04 > -0.4.
const TICK_SPREAD: f32 = -0.4;
/// The one height of the lava sea whose blocks take a tick.
const LAVA_SEA_TICK_Y: i32 = -55;

/// One chunk's cached aquifer cells. Cells are numbered with the chunk's own grid first and
/// anything outside it after.
pub struct Aquifer<'a> {
    noises: &'a AquiferNoises,
    climate: &'a Climate,
    shape: &'a Shape,
    grid: Vec<Center>,
    grid_x: i32,
    grid_z: i32,
    outside: Vec<Center>,
    outside_index: HashMap<[i32; 3], usize>,
    groups: Vec<Group>,
    /// The preliminary surface of the quarts round the chunk that cells ask for, `UNKNOWN` until
    /// asked: from 16 quarts under the chunk's low corner, by `SURFACES` a side.
    surfaces: Vec<i32>,
    far_surfaces: HashMap<(i32, i32), i32>,
}

impl<'a> Aquifer<'a> {
    pub fn new(
        noises: &'a AquiferNoises,
        climate: &'a Climate,
        shape: &'a Shape,
        chunk_x: i32,
        chunk_z: i32,
    ) -> Self {
        Self {
            noises,
            climate,
            shape,
            grid: vec![Center::default(); GRID_CELLS],
            grid_x: chunk_x - 1,
            grid_z: chunk_z - 1,
            outside: Vec::new(),
            outside_index: HashMap::new(),
            groups: vec![Group::default(); GROUPS],
            surfaces: vec![UNKNOWN; SURFACES * SURFACES],
            far_surfaces: HashMap::new(),
        }
    }

    fn cell(&mut self, id: usize) -> &mut Center {
        if id < GRID_CELLS { &mut self.grid[id] } else { &mut self.outside[id - GRID_CELLS] }
    }

    fn center(&mut self, cx: i32, cy: i32, cz: i32) -> usize {
        let (gx, gy, gz) = (cx - self.grid_x, cy - MIN_CELL_Y, cz - self.grid_z);
        let inside =
            (0..3).contains(&gx) && (0..CELLS_Y as i32).contains(&gy) && (0..3).contains(&gz);
        let id = if inside {
            let id = (gx as usize * CELLS_Y + gy as usize) * 3 + gz as usize;
            if self.grid[id].made {
                return id;
            }
            id
        } else {
            if let Some(&id) = self.outside_index.get(&[cx, cy, cz]) {
                return id;
            }
            let id = GRID_CELLS + self.outside.len();
            self.outside.push(Center::default());
            self.outside_index.insert([cx, cy, cz], id);
            id
        };

        let mut random = self.noises.positional.at(cx, cy, cz);
        let dx = random.int_n(10);
        let dy = random.int_n(9);
        let dz = random.int_n(10);
        *self.cell(id) =
            Center { x: cx * 16 + dx, y: cy * 12 + dy, z: cz * 16 + dz, made: true, fluid: None };
        id
    }

    /// Whether every block of a box (inclusive) the density leaves open is air: each aquifer
    /// group it reaches is uniform, with its level at or under the box's floor, as `sample` would
    /// find block by block.
    pub fn air_above(&mut self, low: [i32; 3], high: [i32; 3]) -> bool {
        if low[1] <= -55 {
            return false;
        }
        for cx in (low[0] - 5).div_euclid(16)..=(high[0] - 5).div_euclid(16) {
            for cy in (low[1] + 1).div_euclid(12)..=(high[1] + 1).div_euclid(12) {
                for cz in (low[2] - 5).div_euclid(16)..=(high[2] - 5).div_euclid(16) {
                    let group = self.group(cx, cy, cz).map(|index| &self.groups[index]);
                    if !group.is_some_and(|group| group.uniform && group.level <= low[1]) {
                        return false;
                    }
                }
            }
        }
        true
    }

    fn group(&mut self, cx: i32, cy: i32, cz: i32) -> Option<usize> {
        let (gx, gy, gz) = (cx - self.grid_x, cy - 1 - MIN_CELL_Y, cz - self.grid_z);
        if !(0..2).contains(&gx) || !(0..CELLS_Y as i32).contains(&gy) || !(0..2).contains(&gz) {
            return None;
        }
        let index = (gx as usize * CELLS_Y + gy as usize) * 2 + gz as usize;
        if self.groups[index].made {
            return Some(index);
        }

        let mut cells = [0; 12];
        let mut centres = [[0; 3]; 12];
        let mut n = 0;
        for dx in 0..=1 {
            for dy in -1..=1 {
                for dz in 0..=1 {
                    cells[n] = self.center(cx + dx, cy + dy, cz + dz);
                    let cell = *self.cell(cells[n]);
                    centres[n] = [cell.x, cell.y, cell.z];
                    n += 1;
                }
            }
        }
        let (level, lava) = self.fluid(cells[0]);
        let uniform = cells[1..].iter().all(|&cell| self.fluid(cell) == (level, lava));
        self.groups[index] = Group { made: true, uniform, level, lava, cells, centres };
        Some(index)
    }

    fn fluid(&mut self, id: usize) -> (i32, bool) {
        let cell = *self.cell(id);
        if let Some(fluid) = cell.fluid {
            return fluid;
        }
        let fluid = self.compute_fluid(cell.x, cell.y, cell.z);
        self.cell(id).fluid = Some(fluid);
        fluid
    }

    fn surface_at(&mut self, qx: i32, qz: i32) -> i32 {
        let (gx, gz) = (qx - (self.grid_x + 1) * 4 + 16, qz - (self.grid_z + 1) * 4 + 16);
        let side = 0..SURFACES as i32;
        let near = (side.contains(&gx) && side.contains(&gz)).then(|| gx as usize * SURFACES + gz as usize);
        let known = match near {
            Some(index) => Some(self.surfaces[index]).filter(|&surface| surface != UNKNOWN),
            None => self.far_surfaces.get(&(qx, qz)).copied(),
        };
        if let Some(surface) = known {
            return surface;
        }
        let surface = preliminary_surface(&self.climate.column(self.shape, qx, qz));
        match near {
            Some(index) => self.surfaces[index] = surface,
            None => drop(self.far_surfaces.insert((qx, qz), surface)),
        }
        surface
    }

    fn compute_fluid(&mut self, x: i32, y: i32, z: i32) -> (i32, bool) {
        let mut min_surface = NO_SURFACE;
        let mut near = false;
        for (ox, oz) in NEIGHBOURS {
            let height = self.surface_at((x + 16 * ox) >> 2, (z + 16 * oz) >> 2);
            let centre = ox == 0 && oz == 0;
            if centre && y - 12 > height + 8 {
                return (SEA_LEVEL, false);
            }
            if (centre || y + 4 > height) && height + 8 < SEA_LEVEL {
                if y + 4 > height {
                    return (SEA_LEVEL, false);
                }
                near = near || centre;
            }
            min_surface = min_surface.min(height);
        }

        // The deep dark has no fluid: low erosion under high terrain.
        let column = self.climate.column(self.shape, x >> 2, z >> 2);
        if column.erosion < -0.225 && (y as f32 * -0.007_812_5 + 1.0) + column.offset > 0.9 {
            return (NO_FLUID_LEVEL, false);
        }

        let mut partial = 1.0f32;
        if near {
            let v = (min_surface + 8 - y) as f32 * 0.015_625;
            if v < 0.0 {
                partial = 0.0;
            } else if v <= 1.0 {
                partial = -((1.0 - v) + -1.0);
            }
        }

        let noises = self.noises;
        let flood = noises.flood.sample(x as f32, y as f32 * 0.67, z as f32);
        let flood = if 1.0 < flood { 1.0 } else { flood.max(-1.0) };
        if flood > 1.1 * partial + -0.3 {
            return (SEA_LEVEL, false);
        }
        if partial * 1.2 + -0.8 > flood {
            return (NO_FLUID_LEVEL, false);
        }

        let band = y.div_euclid(40);
        let spread_x = x.div_euclid(16) as f32;
        let spread_z = z.div_euclid(16) as f32;
        let spread = (noises.spread.sample(spread_x, band as f32 / 1.4, spread_z) * 10.0) / 3.0;
        let mut step = spread as i32;
        if step as f32 > spread {
            step -= 1;
        }
        let raw = 3 * step + 40 * band + 20;
        let lava = raw <= -10 && {
            let (lava_x, lava_z) = (x.div_euclid(64) as f32, z.div_euclid(64) as f32);
            noises.lava.sample(lava_x, band as f32, lava_z).abs() > 0.3
        };
        (raw.min(min_surface), lava)
    }

    /// The fluid level at a block, and the extra density keeping different levels apart.
    pub fn sample(&mut self, x: i32, y: i32, z: i32) -> Sample {
        if y <= -55 {
            return Sample { level: -54, lava: true, density: 0.0, tick: Some(y == LAVA_SEA_TICK_Y) };
        }
        let (cx, cy, cz) = ((x - 5).div_euclid(16), (y + 1).div_euclid(12), (z - 5).div_euclid(16));
        let group = self.group(cx, cy, cz);
        if let Some(index) = group {
            let group = &self.groups[index];
            if group.uniform {
                return Sample { level: group.level, lava: group.lava, density: 0.0, tick: None };
            }
        }
        let (distances, nearest) = self.nearest(group, [cx, cy, cz], [x, y, z]);
        let [d1, d2, d3] = distances;
        let (l1, lava1) = self.fluid(nearest[0]);
        let f12 = d2.abs_diff(d1) as f32 * -0.04 + 1.0;
        let tick = Some(f12 > TICK_SPREAD);
        if !(f12 > -1.0) {
            return Sample { level: l1, lava: lava1, density: 0.0, tick };
        }
        let (l2, lava2) = self.fluid(nearest[1]);
        let (l3, lava3) = self.fluid(nearest[2]);
        let f13 = 1.0 - d3.abs_diff(d1) as f32 * 0.04;
        let f23 = 1.0 - d3.abs_diff(d2) as f32 * 0.04;

        let mut barrier = Barrier { noise: &self.noises.barrier, x, y, z, value: None };
        let p12 = barrier.add(pressure(y, l1, l2, lava1, lava2));
        let p13 = barrier.add(pressure(y, l1, l3, lava1, lava3));
        let p23 = barrier.add(pressure(y, l2, l3, lava2, lava3));
        let f = f12.max(0.0);
        let density = ((f + f) * p12.max((f13.max(0.0) * p13).max(f23.max(0.0) * p23))).max(0.0);
        Sample { level: l1, lava: lava1, density, tick }
    }

    /// Whether the fluid placed at a block just sampled takes a block tick a tick after
    /// generation, as BDS schedules one where the two nearest cell centres are close, and on
    /// the top layer of the lava sea.
    pub fn needs_tick(&mut self, x: i32, y: i32, z: i32, sample: &Sample) -> bool {
        if let Some(tick) = sample.tick {
            return tick;
        }
        let (cx, cy, cz) = ((x - 5).div_euclid(16), (y + 1).div_euclid(12), (z - 5).div_euclid(16));
        let group = self.group(cx, cy, cz);
        let ([d1, d2, _], _) = self.nearest(group, [cx, cy, cz], [x, y, z]);
        d2.abs_diff(d1) as f32 * -0.04 + 1.0 > TICK_SPREAD
    }

    /// The three cell centres nearest a block among the twelve its search starts at, with their
    /// squared distances, a tie going to the later cell.
    fn nearest(&mut self, group: Option<usize>, [cx, cy, cz]: [i32; 3], [x, y, z]: [i32; 3]) -> ([u64; 3], [usize; 3]) {
        let mut distances = [u64::MAX; 3];
        let mut nearest = [0usize; 3];
        let mut n = 0;
        for dx in 0..=1 {
            for dy in -1..=1 {
                for dz in 0..=1 {
                    let (id, [cell_x, cell_y, cell_z]) = match group {
                        Some(group) => (self.groups[group].cells[n], self.groups[group].centres[n]),
                        None => {
                            let id = self.center(cx + dx, cy + dy, cz + dz);
                            let cell = *self.cell(id);
                            (id, [cell.x, cell.y, cell.z])
                        }
                    };
                    n += 1;
                    let (ex, ey, ez) =
                        (i64::from(cell_x - x), i64::from(cell_y - y), i64::from(cell_z - z));
                    let distance = (ex * ex + ey * ey + ez * ez) as u64;
                    if distances[0] >= distance {
                        distances = [distance, distances[0], distances[1]];
                        nearest = [id, nearest[0], nearest[1]];
                    } else if distances[1] >= distance {
                        distances = [distances[0], distance, distances[1]];
                        nearest = [nearest[0], id, nearest[1]];
                    } else if distances[2] >= distance {
                        distances[2] = distance;
                        nearest[2] = id;
                    }
                }
            }
        }
        (distances, nearest)
    }
}

fn pressure(y: i32, level_a: i32, level_b: i32, lava_a: bool, lava_b: bool) -> (f32, bool) {
    if level_a > y && level_b > y && lava_a != lava_b {
        return (1.0, false);
    }
    if level_a == level_b {
        return (0.0, false);
    }
    let difference = (level_b - level_a).abs();
    let mid = (y as f32 + 0.5) - (level_a + level_b) as f32 * 0.5;
    let q = difference as f32 * 0.5 - mid.abs();
    let value = if mid <= 0.0 {
        (q + 3.0) / if q + 3.0 > 0.0 { 3.0 } else { 10.0 }
    } else {
        (q + 0.0) / if q > 0.0 { 1.5 } else { 2.5 }
    };
    (value, value.abs() <= 2.0)
}

/// The barrier noise at one block, sampled only once a pressure term needs it.
struct Barrier<'a> {
    noise: &'a Normal,
    x: i32,
    y: i32,
    z: i32,
    value: Option<f32>,
}

impl Barrier<'_> {
    fn add(&mut self, (pressure, near): (f32, bool)) -> f32 {
        if !near {
            return pressure;
        }
        let (noise, x, y, z) = (self.noise, self.x, self.y, self.z);
        pressure
            + *self.value.get_or_insert_with(|| noise.sample(x as f32, y as f32 * 0.5, z as f32))
    }
}
