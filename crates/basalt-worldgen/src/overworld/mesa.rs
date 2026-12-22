//! Badlands: red sand tops, terracotta bands down the cliffs, spikes and wooded plateaus.

use super::fill::Chunk;
use super::surface::{BiomeSurface, Column, SurfaceBlocks};
use super::{MIN_Y, SEA_LEVEL};
use crate::noise::Normal;
use crate::rand::{Mt, Positional};

const SEA_LOCAL: i32 = SEA_LEVEL - MIN_Y;
const FILL_HEIGHT: i32 = 320;
const PI: f32 = 3.141_592_7;

const BAND_WHITE: u8 = 0;
const BAND_ORANGE: u8 = 1;
const BAND_YELLOW: u8 = 4;
const BAND_LIGHT_GRAY: u8 = 8;
const BAND_BROWN: u8 = 12;
const BAND_RED: u8 = 14;
const BAND_PLAIN: u8 = 16;
const BAND_COUNT: i32 = 192;

pub struct MesaNoises {
    offset: Normal,
    surface: Normal,
    pillar: Normal,
    roof: Normal,
    bands: [u8; BAND_COUNT as usize],
}

fn next_bool(random: &mut Mt) -> bool {
    (random.next_u32() >> 27) & 1 != 0
}

impl MesaNoises {
    pub fn new(seed: u32, small: &Positional) -> Self {
        let noise = |name, first, amplitudes: &[f32]| {
            Normal::new(&mut small.from_name(name), first, amplitudes)
        };
        let mut noises = Self {
            offset: noise("minecraft:clay_bands_offset", -8, &[1.0]),
            surface: noise("minecraft:badlands_surface", -6, &[1.0, 1.0, 1.0]),
            pillar: noise("minecraft:badlands_pillar", -2, &[1.0, 1.0, 1.0, 1.0]),
            roof: noise("minecraft:badlands_pillar_roof", -8, &[1.0]),
            bands: [BAND_PLAIN; BAND_COUNT as usize],
        };
        noises.build_bands(&mut Mt::new(seed));
        noises
    }

    fn build_bands(&mut self, random: &mut Mt) {
        let mut i = 0;
        loop {
            let position = i + random.int_n(5) + 1;
            if position > BAND_COUNT - 1 {
                break;
            }
            self.bands[position as usize] = BAND_ORANGE;
            i = position + 1;
        }
        self.strip(random, BAND_YELLOW, 0);
        self.strip(random, BAND_BROWN, 1);
        self.strip(random, BAND_RED, 0);

        let count = random.int_n(7) + 8;
        let mut position = 0;
        let mut k = 0;
        while k <= count && position < BAND_COUNT {
            self.bands[position as usize] = BAND_WHITE;
            if position >= 2 && next_bool(random) {
                self.bands[position as usize - 1] = BAND_LIGHT_GRAY;
            }
            if position <= BAND_COUNT - 2 && next_bool(random) {
                self.bands[position as usize + 1] = BAND_LIGHT_GRAY;
            }
            position += random.int_n(16) + 4;
            k += 1;
        }
    }

    /// Lays 6 to 15 runs of a colour at random heights.
    fn strip(&mut self, random: &mut Mt, colour: u8, extra: i32) {
        let mut runs = random.int_n(10) + 6;
        while runs > 0 {
            let width = random.int_n(3) + extra;
            let start = random.int_n(BAND_COUNT);
            for k in start..=start + width.min(BAND_COUNT - 1 - start) {
                self.bands[k as usize] = colour;
            }
            runs -= 1;
        }
    }

    fn band_at(&self, x: i32, local_y: i32, z: i32) -> u8 {
        let offset = f64::from(self.offset.sample(x as f32, 0.0, z as f32) * 4.0).round() as f32;
        let index = (local_y + BAND_COUNT + offset as i32).rem_euclid(BAND_COUNT);
        self.bands[index as usize]
    }
}

fn terracotta(surface: &BiomeSurface, colours: &[u16; 16], colour: u8) -> u16 {
    if colour > 15 { surface.hard_clay } else { colours[usize::from(colour)] }
}

pub fn mesa_surface(
    noises: &MesaNoises,
    blocks: &SurfaceBlocks,
    chunk: &mut Chunk,
    random: &mut Mt,
    column: &Column,
    surface: &BiomeSurface,
) {
    let (x, z) = (column.x, column.z);
    let (wx, wz) = (column.wx as f32, column.wz as f32);

    let mut spike = 0.0f32;
    if surface.pillars {
        let e = (noises.surface.sample(wx, 0.0, wz) * 8.25)
            .abs()
            .min(noises.pillar.sample(wx * 0.2, 0.0, 0.2 * wz) * 15.0);
        if e > 0.0 {
            let roof = (noises.roof.sample(wx * 0.75, 0.0, wz * 0.75) * 1.5).abs() * 50.0;
            let mut ceiling = roof as i32 as f32;
            if ceiling < roof {
                ceiling += 1.0;
            }
            spike = ((e * e) * 2.5).min(ceiling + 24.0) + 64.0;
        }
    }
    let mut spike_top = spike as i32;
    if spike_top as f32 > spike {
        spike_top -= 1;
    }
    spike_top -= MIN_Y;

    let noise3 = (f64::from(column.noise) / 3.0) as f32;
    let roll = random.float();
    let cosine = f64::from(PI * noise3).cos() as f32;
    let top = FILL_HEIGHT - 1;
    let start = column.start;

    let mut y = top;
    while y > start {
        let block = chunk.local(x, y, z);
        if blocks.liquid(block) {
            return;
        }
        if block != blocks.air {
            break;
        }
        y -= 1;
    }

    let depth = (roll * 0.25 + (noise3 + 3.0)) as i32;
    let forest_y = SEA_LOCAL + 2 * depth + 33;
    let sand_top_y = SEA_LOCAL + depth + 10;
    let band_max = SEA_LOCAL + BAND_COUNT;
    let colours = if blocks.terracotta.contains(&surface.clay) {
        blocks.terracotta
    } else {
        [surface.clay; 16]
    };

    let mut run = -1;
    let (mut placed_top, mut seen_solid) = (false, false);
    let mut filler = surface.mats.mid;
    let mut painted = 0;
    let mut y = top;
    loop {
        let mut block = chunk.local(x, y, z);
        if block == blocks.bedrock {
            return;
        }
        let mut counts = true;
        if block != blocks.air || seen_solid || y > spike_top {
            seen_solid = seen_solid || block != blocks.air;
        } else {
            block = blocks.stone;
            chunk.put(x, y, z, block);
            seen_solid = false;
            counts = false;
        }

        if painted <= 14 {
            if block == blocks.air {
                run = -1;
            } else if block == blocks.stone {
                if run > 0 {
                    run -= 1;
                    let placed = if placed_top {
                        colours[usize::from(BAND_ORANGE)]
                    } else {
                        terracotta(surface, &colours, noises.band_at(column.wx, y, column.wz))
                    };
                    chunk.put(x, y, z, placed);
                } else if run == -1 {
                    let mut mid = filler;
                    if y >= SEA_LOCAL - 4 {
                        mid = surface.mats.mid;
                        if y > SEA_LOCAL + 1 {
                            mid = filler;
                        }
                    }
                    if depth <= 0 {
                        mid = surface.mats.foundation;
                    }
                    run = depth + (y - SEA_LOCAL).max(0);
                    filler = mid;
                    placed_top = false;

                    if y < SEA_LOCAL - 1 {
                        let white = colours[usize::from(BAND_WHITE)];
                        let orange = colours[usize::from(BAND_ORANGE)];
                        chunk.put(x, y, z, if mid != white { mid } else { orange });
                    } else if surface.forest && y > forest_y {
                        let block = if cosine <= 0.0 { blocks.grass } else { blocks.coarse_dirt };
                        chunk.put(x, y, z, block);
                    } else if y <= sand_top_y {
                        chunk.put(x, y, z, surface.mats.top);
                        placed_top = true;
                    } else {
                        let mut colour = BAND_PLAIN;
                        if y <= SEA_LOCAL || y > band_max {
                            colour = BAND_ORANGE;
                        }
                        if cosine <= 0.0 && y > SEA_LOCAL && y <= band_max {
                            colour = noises.band_at(column.wx, y, column.wz);
                        }
                        chunk.put(x, y, z, terracotta(surface, &colours, colour));
                    }
                }
                if counts {
                    painted += 1;
                }
            }
        }
        if y <= start {
            return;
        }
        y -= 1;
    }
}
