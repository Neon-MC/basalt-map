//! The frozen ocean's ice: an iceberg in 1 of 8 chunks and patches of blue ice under it.

use std::sync::Arc;

use super::SEA_LEVEL;
use super::feature::{Feature, FeatureWorld};
use super::ore::{PI, TABLE_QUARTER, TABLE_RADIAN, table_sin};
use crate::rand::Mt;

type Placed = Option<[i32; 3]>;

/// A positive float's ceiling, as the game inlines it.
fn ceil(value: f32) -> i32 {
    let truncated = value as i32;
    if (truncated as f32) < value { truncated + 1 } else { truncated }
}

fn sin(angle: f32) -> f32 {
    table_sin(angle * TABLE_RADIAN)
}

fn cos(angle: f32) -> f32 {
    table_sin(angle * TABLE_RADIAN + TABLE_QUARTER)
}

fn coin(r: &mut Mt) -> bool {
    r.next_u32() >> 27 & 1 != 0
}

#[derive(Clone, Copy)]
pub struct IceBlocks {
    pub snow: u16,
    pub snow_layer: u16,
    pub ice: u16,
    pub packed_ice: u16,
    pub blue_ice: u16,
}

pub struct Iceberg {
    pub blocks: IceBlocks,
}

/// The values shared by every block of one iceberg.
struct Shape {
    x: i32,
    z: i32,
    angle: f32,
    snowy: bool,
    minor: i32,
    block: u16,
}

impl Iceberg {
    fn is_ice(&self, block: Option<u16>) -> bool {
        let b = self.blocks;
        block.is_some_and(|block| [b.packed_ice, b.snow, b.blue_ice].contains(&block))
    }

    fn is_top(&self, block: Option<u16>) -> bool {
        self.is_ice(block) || block == Some(self.blocks.snow_layer)
    }

    fn round_radius(r: &mut Mt, y: i32, height: i32, width: i32) -> i32 {
        let g = (3.5 - r.float()) * height as f32;
        let value = if height <= r.int_n(5) + 15 {
            ((1.0 - f64::from(y) * f64::from(y) / f64::from(g)) * f64::from(width)) as f32
        } else {
            let k = r.int_n(6);
            let j = if y < k + 3 { y >> 1 } else { y };
            (j as f32 / (g * -0.4) + 1.0) * width as f32
        };
        ceil(value * 0.5)
    }

    #[allow(clippy::too_many_arguments)]
    fn block(
        &self,
        w: &mut FeatureWorld<'_>,
        r: &mut Mt,
        s: &Shape,
        height: i32,
        [x, y, z]: [i32; 3],
        radius: i32,
        widest: i32,
        ellipse: bool,
    ) {
        let d = if ellipse {
            let (sn, cs) = (sin(s.angle), cos(s.angle));
            let (fx, fz) = (x as f32, z as f32);
            let a = f64::from((cs * fx + -fz * sn) / widest as f32);
            let b = f64::from((sn * fx + fz * cs) / s.minor as f32);
            (b * b + a * a + -1.0) as f32
        } else {
            let value = r.float();
            let g = if 0.8 < value { 8.0 } else { value.max(0.2) * 10.0 };
            let (fx, fz, fr) = (f64::from(x), f64::from(z), f64::from(radius));
            (fz * fz + fx * fx - fr * fr) as f32 + g / radius as f32
        };
        if d >= 0.0 {
            return;
        }
        let (px, py, pz) = (s.x + x, SEA_LEVEL + y, s.z + z);
        let deep = if ellipse { d <= -0.5 } else { d <= -6.0 - r.int_n(3) as f32 };
        if !deep && r.float() > 0.9 {
            return;
        }
        let (blocks, world) = (self.blocks, w.blocks);
        let Some(at) = w.block(px, py, pz) else { return };
        if ![world.air, blocks.snow, blocks.ice, world.water, world.flowing_water].contains(&at) {
            return;
        }
        let mut divisor = 2;
        let mut cap = false;
        if ellipse {
            cap = r.float() <= 0.05;
            divisor = 3;
        }
        let mut block = s.block;
        if s.snowy && at != world.water {
            let spread = (height / divisor).max(1);
            let line = f64::from(height) * 0.6 + f64::from(r.int_n(spread));
            if !(line < f64::from(height - y) || cap) {
                block = blocks.snow;
            }
        }
        w.set(px, py, pz, block);
    }

    /// Cuts one layer of the channel: water below sea level, air above.
    #[allow(clippy::too_many_arguments)]
    fn carve(
        &self,
        w: &mut FeatureWorld<'_>,
        s: &Shape,
        radius: i32,
        y: i32,
        underwater: bool,
        angle: f32,
        (offset_x, offset_z): (i32, i32),
        reach: i32,
    ) {
        let n = radius + reach / 3 + 1;
        if n <= 0 {
            return;
        }
        let axis_a = (radius.min(6) + s.minor / 2 - 4) as f32;
        let axis_b = n as f32;
        let (sn, cs) = (sin(angle), cos(angle));
        for x in -n..n {
            let fx = (x - offset_x) as f32;
            for z in -n..n {
                let fz = (z - offset_z) as f32;
                let a = f64::from((sn * fx + fz * cs) / axis_a);
                let b = f64::from((cs * fx + -fz * sn) / axis_b);
                if !(((b * b + a * a + -1.0) as f32) < 0.0) {
                    continue;
                }
                let (px, py, pz) = (s.x + x, SEA_LEVEL + y, s.z + z);
                if !self.is_top(w.block(px, py, pz)) {
                    continue;
                }
                if underwater {
                    w.set(px, py, pz, w.blocks.water);
                    continue;
                }
                w.set(px, py, pz, w.blocks.air);
                if w.block(px, py + 1, pz) == Some(self.blocks.snow_layer) {
                    w.set(px, py + 1, pz, w.blocks.air);
                }
            }
        }
    }

    /// Drops ice over air, and ice with three open sides.
    fn smooth(&self, w: &mut FeatureWorld<'_>, x: i32, z: i32, radius: i32, height: i32) {
        let air = w.blocks.air;
        for dx in -radius..=radius {
            for dz in -radius..=radius {
                for dy in 0..=height {
                    let (px, py, pz) = (x + dx, SEA_LEVEL + dy, z + dz);
                    let block = w.block(px, py, pz);
                    if !self.is_top(block) {
                        continue;
                    }
                    if w.block(px, py - 1, pz) == Some(air) {
                        w.set(px, py, pz, air);
                        w.set(px, py + 1, pz, air);
                        continue;
                    }
                    if !self.is_ice(block) {
                        continue;
                    }
                    let open = [(0, 1), (-1, 0), (0, -1), (1, 0)]
                        .into_iter()
                        .filter(|&(sx, sz)| !self.is_ice(w.block(px + sx, py, pz + sz)))
                        .count();
                    if open >= 3 {
                        w.set(px, py, pz, air);
                    }
                }
            }
        }
    }
}

fn channel_offset(r: &mut Mt, n: i32, half: i32, width: i32) -> i32 {
    let value = r.int_n(n);
    if coin(r) { half - r.int_n((width - half - 1).max(1)) + 1 } else { value }
}

impl Feature for Iceberg {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, _: i32, z: i32, r: &mut Mt) -> Placed {
        let shrink = r.int_n(5);
        let mut widest = 11 - shrink;
        let mut minor = r.int_n(3);
        let short = r.int_n(6);
        let tall = r.int_n(15);
        let shape = r.float();
        let round = shape <= 0.8;
        let height = if round {
            let height = if r.float() <= 0.9 { tall + 3 } else { tall + r.int_n(19) + 10 };
            widest = 11;
            height
        } else {
            short + 6
        };
        minor += 3;
        let snowy = r.float() > 0.7;
        let a = r.float();
        let angle = (a + a) * PI;
        let extra = r.int_n(7);
        let width = (height + extra - r.int_n(5)).min(11);
        let blue = r.float() <= 0.01;
        let block = if blue { self.blocks.blue_ice } else { self.blocks.packed_ice };
        let s = Shape { x, z, angle, snowy, minor, block };

        if widest > 0 && height > 0 {
            for bx in -widest..widest {
                for bz in -widest..widest {
                    for by in 0..height {
                        let at = [bx, by, bz];
                        if round {
                            let radius = Self::round_radius(r, by, height, width);
                            if bx < radius {
                                self.block(w, r, &s, height, at, radius, widest, false);
                            }
                        } else {
                            let squared = f64::from(by) * f64::from(by);
                            let value =
                                (1.0 - squared / f64::from(height as f32)) * f64::from(width);
                            let radius = ceil(value as f32 * 0.5);
                            self.block(w, r, &s, height, at, radius, widest, true);
                        }
                    }
                }
            }
        }

        let smooth = if round { width / 2 } else { 11 - shrink };
        if smooth >= 0 && height >= 0 {
            self.smooth(w, x, z, smooth, height);
        }

        // The part under water.
        let below = height + r.int_n(11);
        let depth = below.min(18);
        if widest > 0 && below >= 2 {
            let (fd, fw) = (depth as f32, width as f32);
            for bx in -widest..widest {
                for bz in -widest..widest {
                    let mut k = 1;
                    let mut by = -1;
                    while by > -depth {
                        let q = k as f32 / ((r.float() * 0.5 + 1.0) * fd);
                        let radius = ceil((1.0 - q) * fw * 0.5);
                        if bx < radius {
                            let at = [bx, by, bz];
                            if round {
                                self.block(w, r, &s, depth, at, radius, widest, false);
                            } else {
                                let squared = f64::from(by) * f64::from(by);
                                let scale =
                                    (1.0 - squared / f64::from(8.0 * fd)) * f64::from(widest);
                                let wide = ceil(scale as f32);
                                self.block(w, r, &s, depth, at, radius, wide, true);
                            }
                        }
                        by -= 1;
                        k += 1;
                    }
                }
            }
        }

        // A channel of water or air cut through the berg.
        let done = Some([x, SEA_LEVEL, z]);
        let first = r.float();
        let half = width / 2;
        if round {
            if r.float() <= 0.7 {
                return done;
            }
        } else if first <= 0.1 {
            return done;
        }
        let n = half.max(3) - 2;
        let mut ox = channel_offset(r, n, half, width);
        let mut oz = channel_offset(r, n, half, width);
        if !round {
            ox = r.int_n((6 - shrink).max(1));
            oz = ox;
        }
        if coin(r) {
            ox = -ox;
        }
        if coin(r) {
            oz = -oz;
        }
        let carve_angle = if round {
            let c = r.float();
            (c + c) * PI
        } else {
            angle + 1.570_796_4
        };
        let reach = 11 - shrink;
        if height >= 4 {
            for by in 0..height - 3 {
                let radius = Self::round_radius(r, by, height, width);
                self.carve(w, &s, radius, by, false, carve_angle, (ox, oz), reach);
            }
        }
        if r.int_n(5) - height <= -2 {
            let (fh, fw) = (height as f32, width as f32);
            let mut k = 1;
            let mut by = -1;
            loop {
                let q = k as f32 / ((r.float() * 0.5 + 1.0) * fh);
                let radius = ceil((1.0 - q) * fw * 0.5);
                self.carve(w, &s, radius, by, true, carve_angle, (ox, oz), reach);
                if by - 1 <= r.int_n(5) - height {
                    break;
                }
                by -= 1;
                k += 1;
            }
        }
        done
    }
}

/// A patch of blue ice grown from a block of water next to packed ice, below sea level.
pub struct BlueIce {
    pub blocks: IceBlocks,
}

impl Feature for BlueIce {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        if y >= SEA_LEVEL {
            return None;
        }
        let (blocks, world) = (self.blocks, w.blocks);
        let water = Some(world.water);
        if w.block(x, y, z) != water && w.block(x, y - 1, z) != water {
            return None;
        }
        let touching = [[0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]]
            .into_iter()
            .any(|[dx, dy, dz]| w.block(x + dx, y + dy, z + dz) == Some(blocks.packed_ice));
        if !touching {
            return None;
        }
        w.set(x, y, z, blocks.blue_ice);
        for _ in 0..200 {
            let first = r.int_n(5);
            let dy = first - r.int_n(6);
            let mut n = 3;
            if dy <= 1 {
                if dy < -5 {
                    continue;
                }
                n = dy / 2 + 3;
            }
            let first = r.int_n(n);
            let dx = first - r.int_n(n);
            let first = r.int_n(n);
            let dz = first - r.int_n(n);
            let (px, py, pz) = (x + dx, y + dy, z + dz);
            let Some(block) = w.block(px, py, pz) else { continue };
            if ![world.air, world.water, blocks.packed_ice, blocks.ice].contains(&block) {
                continue;
            }
            let count = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]]
                .into_iter()
                .filter(|&[sx, sy, sz]| w.block(px + sx, py + sy, pz + sz) == Some(blocks.blue_ice))
                .count();
            if (1..=4).contains(&count) {
                w.set(px, py, pz, blocks.blue_ice);
            }
        }
        Some([x, y, z])
    }
}

pub struct LegacyIce {
    pub iceberg: Arc<Iceberg>,
    pub blue_ice: Arc<BlueIce>,
}

impl Feature for LegacyIce {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        if r.int_n(8) == 0 {
            let dx = r.int_n(8);
            let dz = r.int_n(8);
            let (bx, bz) = (x + dx + 12, z + dz + 12);
            let height = w.heightmap(bx, bz);
            self.iceberg.place(w, bx, height, bz, r);
        }
        for _ in 0..r.int_n(20) {
            let dx = r.int_n(16);
            let by = r.int_n(32) + 30;
            let dz = r.int_n(16);
            self.blue_ice.place(w, x + dx + 8, by, z + dz + 8, r);
        }
        Some([x, y, z])
    }
}
