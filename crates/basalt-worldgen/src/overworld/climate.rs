//! Climate columns and the biome zoom, which gives every block a biome.

use std::collections::HashMap;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use super::terrain::{Point, Shape, peaks_valleys};
use super::{HEIGHT, MIN_Y};
use crate::biome::{Last, Tree};
use crate::noise::Normal;
use crate::rand::{Java, Positional, block_seed};

/// Density runs at 128 times the Java Edition scale.
const FACTOR_SCALE: f32 = 128.0;
const ZOOM_XZ: usize = 4;
const ZOOM_Y: usize = HEIGHT / 8 + 2;
const ZOOM_LEN: usize = ZOOM_XZ * ZOOM_XZ * ZOOM_Y;

pub(super) fn named(world: &Positional, name: &str, first: i32, amplitudes: &[f32]) -> Normal {
    Normal::new(&mut world.from_name(name), first, amplitudes)
}

/// The named climate and terrain noises.
pub struct Climate {
    shift: Normal,
    continents: Normal,
    erosion: Normal,
    ridge: Normal,
    jagged: Normal,
    temperature: Normal,
    vegetation: Normal,
    columns: Columns,
}

/// Columns already sampled, in regions of 16 x 16. The terrain fill, aquifers, surfaces, biomes
/// and structures all ask for the same columns, and neighbouring chunks share many.
/// Split over several locks by region, as every thread generating asks for columns all the time.
struct Columns {
    shards: [Mutex<HashMap<(i32, i32), Arc<Region>>>; SHARDS],
    /// Which world's columns these are among all made, for a thread's own regions.
    id: u64,
}

/// The regions a thread read last, which it reads again without a lock.
const NEAR: usize = 4;

thread_local! {
    static NEAR_REGIONS: RefCell<[Option<(u64, (i32, i32), Arc<Region>)>; NEAR]> =
        const { RefCell::new([None, None, None, None]) };
}

type Region = [OnceLock<Column>; 256];

/// Regions kept, each 16 chunks.
const COLUMN_REGIONS: usize = 2048;
const SHARDS: usize = 32;

impl Default for Columns {
    fn default() -> Self {
        static MADE: AtomicU64 = AtomicU64::new(0);
        Self { shards: std::array::from_fn(|_| Mutex::default()), id: MADE.fetch_add(1, Ordering::Relaxed) }
    }
}

impl Columns {
    fn region(&self, qx: i32, qz: i32) -> Arc<Region> {
        let key = (qx >> 4, qz >> 4);
        let slot = ((key.0 & 1) << 1 | (key.1 & 1)) as usize;
        let near = NEAR_REGIONS.with(|near| match &near.borrow()[slot] {
            Some((id, at, region)) if (*id, *at) == (self.id, key) => Some(region.clone()),
            _ => None,
        });
        if let Some(region) = near {
            return region;
        }
        let region = self.shared(key);
        NEAR_REGIONS.with(|near| near.borrow_mut()[slot] = Some((self.id, key, region.clone())));
        region
    }

    fn shared(&self, key: (i32, i32)) -> Arc<Region> {
        let shard = (key.0.wrapping_mul(31).wrapping_add(key.1)).rem_euclid(SHARDS as i32);
        let mut regions =
            self.shards[shard as usize].lock().unwrap_or_else(|poison| poison.into_inner());
        if regions.len() >= COLUMN_REGIONS / SHARDS {
            regions.clear();
        }
        let region = regions.entry(key);
        region.or_insert_with(|| Arc::new(std::array::from_fn(|_| OnceLock::new()))).clone()
    }
}

/// The climate and terrain shape at one column, sampled every 4 blocks.
#[derive(Debug, Clone, Copy, Default)]
pub struct Column {
    pub offset: f32,
    pub factor: f32,
    pub jag: f32,
    pub erosion: f32,
    /// Quantized temperature, humidity, continentalness, erosion and weirdness.
    pub climate: [i64; 5],
}

/// Multiplies a climate value by 10000 for the biome search, truncating toward zero.
pub(super) fn quantize(value: f32) -> i64 {
    (f64::from(value) * 10000.0) as i64
}

impl Climate {
    /// Lets go of the columns sampled where no chunk near asks for them, sampled again the same
    /// way if one does. A region is 4 chunks across, kept by its middle chunk.
    pub(crate) fn forget_far(&self, reaching: &dyn Fn((i32, i32)) -> bool) {
        for shard in &self.columns.shards {
            let mut regions = shard.lock().unwrap_or_else(|poison| poison.into_inner());
            regions.retain(|&(rx, rz), _| reaching((rx * 4 + 2, rz * 4 + 2)));
        }
    }

    pub fn new(world: &Positional) -> Self {
        Self {
            shift: named(world, "minecraft:offset", -3, &[1.0, 1.0, 1.0, 0.0]),
            continents: named(
                world,
                "minecraft:continentalness",
                -9,
                &[1.0, 1.0, 2.0, 2.0, 2.0, 1.0, 1.0, 1.0, 1.0],
            ),
            erosion: named(world, "minecraft:erosion", -9, &[1.0, 1.0, 0.0, 1.0, 1.0]),
            ridge: named(world, "minecraft:ridge", -7, &[1.0, 2.0, 1.0, 0.0, 0.0, 0.0]),
            jagged: named(world, "minecraft:jagged", -16, &[1.0; 16]),
            temperature: named(
                world,
                "minecraft:temperature",
                -10,
                &[1.5, 0.0, 1.0, 0.0, 0.0, 0.0],
            ),
            vegetation: named(world, "minecraft:vegetation", -8, &[1.0, 1.0, 0.0, 0.0, 0.0, 0.0]),
            columns: Columns::default(),
        }
    }

    /// The column at a quart. Every caller passes the one terrain shape, so columns are kept.
    pub fn column(&self, shape: &Shape, qx: i32, qz: i32) -> Column {
        let region = self.columns.region(qx, qz);
        *region[((qx & 15) << 4 | (qz & 15)) as usize].get_or_init(|| self.sample(shape, qx, qz))
    }

    fn sample(&self, shape: &Shape, qx: i32, qz: i32) -> Column {
        let (x, z) = (qx as f32, qz as f32);
        let (dx, dz) = (self.shift.sample(x, 0.0, z), self.shift.sample(z, x, 0.0));
        let (sx, sz) = (x + 4.0 * dx, z + 4.0 * dz);

        let mut point = Point {
            continents: self.continents.sample(sx, 0.0, sz),
            erosion: self.erosion.sample(sx, 0.0, sz),
            weirdness: self.ridge.sample(sx, 0.0, sz),
            peaks_valleys: 0.0,
        };
        point.peaks_valleys = peaks_valleys(point.weirdness);

        let mut column = Column {
            offset: shape.offset(&point),
            factor: shape.factor(&point) * FACTOR_SCALE,
            jag: 0.0,
            erosion: point.erosion,
            climate: [
                quantize(self.temperature.sample(sx, 0.0, sz)),
                quantize(self.vegetation.sample(sx, 0.0, sz)),
                quantize(point.continents),
                quantize(point.erosion),
                quantize(point.weirdness),
            ],
        };
        let strength = shape.jaggedness(&point);
        if strength > 0.0 {
            let (bx, bz) = (qx.wrapping_mul(4) as f32, qz.wrapping_mul(4) as f32);
            let noise = self.jagged.sample(bx * 1500.0, 0.0, bz * 1500.0);
            column.jag = if noise <= 0.0 { noise * strength * 0.5 } else { noise * strength };
        }
        column
    }
}

/// The biome of a column at a height.
pub(crate) fn biome_in(tree: &Tree, column: &Column, y: f32) -> &'static str {
    biome_after(tree, column, y, &mut Last::default())
}

/// As `biome_in`, a tie going to the biome the column's last search found.
fn biome_after<'a>(tree: &'a Tree, column: &Column, y: f32, last: &mut Last<'a>) -> &'static str {
    let c = column.climate;
    let depth = quantize(1.0 - y / 128.0 + column.offset);
    tree.search_after([c[0], c[1], c[2], c[3], depth, c[4], 0], last).unwrap_or("plains")
}

/// Steps to the 8 corners of a zoom cell in the order they're tried, with the block's offset
/// from each corner.
const ZOOM_CORNERS: [(usize, f32, f32, f32); 8] = [
    (0, 0.0, 0.0, 0.0),
    (ZOOM_Y, 0.0, 0.0, -1.0),
    (1, 0.0, -1.0, 0.0),
    (ZOOM_Y + 1, 0.0, -1.0, -1.0),
    (ZOOM_XZ * ZOOM_Y, -1.0, 0.0, 0.0),
    (ZOOM_XZ * ZOOM_Y + ZOOM_Y, -1.0, 0.0, -1.0),
    (ZOOM_XZ * ZOOM_Y + 1, -1.0, -1.0, 0.0),
    (ZOOM_XZ * ZOOM_Y + ZOOM_Y + 1, -1.0, -1.0, -1.0),
];

/// One column of the biome zoom grid.
pub struct ZoomColumn {
    biomes: [u16; ZOOM_Y],
    offsets: [[f32; 3]; ZOOM_Y],
}

/// Everything needed to give a chunk its biomes.
pub struct BiomeSource<'a> {
    pub climate: &'a Climate,
    pub shape: &'a Shape,
    pub tree: &'a Tree,
    pub ids: &'a HashMap<&'static str, u16>,
    pub seed: i64,
}

impl BiomeSource<'_> {
    /// Fills `out`, one biome per block at index `y << 8 | z << 4 | x`. Biomes are searched every
    /// 8 blocks, each point moves by a random offset, and blocks take the nearest moved point.
    pub fn fill(&self, chunk_x: i32, chunk_z: i32, out: &mut [u16]) {
        self.fill_from(chunk_x, chunk_z, out, &|x, z| Arc::new(self.zoom_column(x, z)));
    }

    /// The biomes and moved points of one column of the zoom grid, every 8 blocks from y -72.
    /// Neighbouring chunks share columns.
    pub fn zoom_column(&self, x: i32, z: i32) -> ZoomColumn {
        let seed = i64::from(self.seed as u32);
        let mut random = Java::default();
        let column = self.climate.column(self.shape, x >> 2, z >> 2);
        let mut zoom = ZoomColumn { biomes: [0; ZOOM_Y], offsets: [[0.0; 3]; ZOOM_Y] };
        let mut last: Option<(&str, u16)> = None;
        let mut found = Last::default();
        for k in 0..ZOOM_Y {
            let y = MIN_Y - 8 + 8 * k as i32;
            let biome = biome_after(self.tree, &column, y as f32, &mut found);
            zoom.biomes[k] = match last {
                Some((name, id)) if name == biome => id,
                _ => self.ids.get(biome).copied().unwrap_or(0),
            };
            last = Some((biome, zoom.biomes[k]));
            random.set_seed(block_seed(x >> 3, y >> 3, z >> 3) ^ seed);
            zoom.offsets[k] = [(); 3].map(|()| (random.float() - 0.5) * 0.9);
        }
        zoom
    }

    /// As `fill`, taking the zoom grid's columns from `column`, by block position.
    pub fn fill_from(
        &self,
        chunk_x: i32,
        chunk_z: i32,
        out: &mut [u16],
        column: &dyn Fn(i32, i32) -> Arc<ZoomColumn>,
    ) {
        let mut grid = [0u16; ZOOM_LEN];
        let mut offsets = [[0f32; 3]; ZOOM_LEN];
        let (x0, z0) = (chunk_x * 16 - 8, chunk_z * 16 - 8);
        for i in 0..ZOOM_XZ {
            for j in 0..ZOOM_XZ {
                let zoom = column(x0 + 8 * i as i32, z0 + 8 * j as i32);
                let index = (i * ZOOM_XZ + j) * ZOOM_Y;
                grid[index..index + ZOOM_Y].copy_from_slice(&zoom.biomes);
                offsets[index..index + ZOOM_Y].copy_from_slice(&zoom.offsets);
            }
        }

        // A chunk is 2 x 40 x 2 zoom cells, each 8 blocks a side, a cell in from the grid's low
        // edge: a cell whose corners agree is one biome all through, and only the others look
        // for each block's nearest corner.
        for ky in 0..HEIGHT / 8 {
            for kz in 0..2 {
                for kx in 0..2 {
                    let base = ((kx + 1) * ZOOM_XZ + kz + 1) * ZOOM_Y + ky + 1;
                    let same = ZOOM_CORNERS[1..].iter().all(|c| grid[base + c.0] == grid[base]);
                    for y in ky * 8..ky * 8 + 8 {
                        let fy = (y & 7) as f32 * 0.125;
                        for z in kz * 8..kz * 8 + 8 {
                            let row = y << 8 | z << 4 | kx * 8;
                            if same {
                                out[row..row + 8].fill(grid[base]);
                                continue;
                            }
                            let fz = (z & 7) as f32 * 0.125;
                            for (x, slot) in out[row..row + 8].iter_mut().enumerate() {
                                let fx = x as f32 * 0.125;
                                *slot = grid[nearest(&offsets, base, fx, fy, fz)];
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The nearest moved corner. On a tie, the corner tried first wins.
fn nearest(offsets: &[[f32; 3]; ZOOM_LEN], base: usize, fx: f32, fy: f32, fz: f32) -> usize {
    let (mut best, mut best_distance) = (base, f32::MAX);
    for (i, &(step, dx, dy, dz)) in ZOOM_CORNERS.iter().enumerate() {
        let index = base + step;
        let offset = offsets[index];
        let (x, y, z) = (offset[0] + (fx + dx), offset[1] + (fy + dy), offset[2] + (fz + dz));
        let distance = z * z + (x * x + y * y);
        if i == 0 {
            best_distance = best_distance.min(distance);
        } else if best_distance > distance {
            best = index;
            best_distance = distance;
        }
    }
    best
}
