//! The cave router, run on every density grid corner.

use super::MIN_Y;
use super::climate::named;
use crate::noise::{GRID_Y, LANES, Normal};
use crate::rand::Positional;

/// Density runs at 128 times the Java Edition scale.
const DENSITY_SCALE: f32 = 128.0;
const MIN_ELEVATION: f32 = MIN_Y as f32 * 0.125;

fn cave_noise(world: &Positional, name: &str, first: i32, amplitudes: &[f32]) -> Normal {
    named(world, &format!("minecraft:{name}"), first, amplitudes)
}

/// Limits to `[-1, 1]`.
#[inline(always)]
pub(super) fn clamp_unit(value: f32) -> f32 {
    if value < -1.0 { -1.0 } else { value.min(1.0) }
}

/// A column of grid corners, or those of it a noise is read at, filled out to whole lanes.
pub(super) const RUN: usize = GRID_Y.next_multiple_of(LANES);
pub(super) type Run = [f32; RUN];

/// Each noise sampled at the first `count` points of its run.
#[inline(always)]
pub(super) fn sample_runs<const N: usize>(
    jobs: [(&Normal, &Run, &Run, &Run); N],
    count: usize,
) -> [Run; N] {
    let mut out = [[0.0; RUN]; N];
    for ((noise, x, y, z), out) in jobs.into_iter().zip(&mut out) {
        noise.sample_run(count, x, y, z, out);
    }
    out
}

pub struct CaveNoises {
    pillar: Normal,
    pillar_rareness: Normal,
    pillar_thickness: Normal,
    spaghetti_2d: Normal,
    spaghetti_2d_elevation: Normal,
    spaghetti_2d_modulator: Normal,
    spaghetti_2d_thickness: Normal,
    spaghetti_3d_1: Normal,
    spaghetti_3d_2: Normal,
    spaghetti_3d_rarity: Normal,
    spaghetti_3d_thickness: Normal,
    roughness: Normal,
    roughness_modulator: Normal,
    entrance: Normal,
    layer: Normal,
    cheese: Normal,
}

impl CaveNoises {
    pub fn new(world: &Positional) -> Self {
        let one = |name, first| cave_noise(world, name, first, &[1.0]);
        Self {
            pillar: cave_noise(world, "pillar", -7, &[1.0, 1.0]),
            pillar_rareness: one("pillar_rareness", -8),
            pillar_thickness: one("pillar_thickness", -8),
            spaghetti_2d: one("spaghetti_2d", -7),
            spaghetti_2d_elevation: one("spaghetti_2d_elevation", -8),
            spaghetti_2d_modulator: one("spaghetti_2d_modulator", -11),
            spaghetti_2d_thickness: one("spaghetti_2d_thickness", -11),
            spaghetti_3d_1: one("spaghetti_3d_1", -7),
            spaghetti_3d_2: one("spaghetti_3d_2", -7),
            spaghetti_3d_rarity: one("spaghetti_3d_rarity", -11),
            spaghetti_3d_thickness: one("spaghetti_3d_thickness", -8),
            roughness: one("spaghetti_roughness", -5),
            roughness_modulator: one("spaghetti_roughness_modulator", -8),
            entrance: cave_noise(world, "cave_entrance", -7, &[0.4, 0.5, 1.0]),
            layer: one("cave_layer", -8),
            cheese: cave_noise(
                world,
                "cave_cheese",
                -8,
                &[0.5, 1.0, 2.0, 1.0, 2.0, 1.0, 0.0, 2.0, 0.0],
            ),
        }
    }

    /// `route` for a column of grid corners at once, `d` their densities and `ys` where they
    /// are: each corner's arithmetic is `route`'s, with every noise sampled for the corners that
    /// read it together.
    #[inline(always)]
    pub fn route_column(&self, x: f32, z: f32, ys: &[f32; GRID_Y], d: &mut [f32; GRID_Y]) {
        let mut near = [0usize; GRID_Y];
        let mut count = 0;
        for (j, density) in d.iter().enumerate() {
            if !(*density < -150.0) {
                near[count] = j;
                count += 1;
            }
        }
        if count == 0 {
            return;
        }
        let all = |value: f32| -> Run { [value; RUN] };
        let scaled = |corners: &[usize], scale: f32| -> Run {
            let mut run = [0.0; RUN];
            corners.iter().zip(&mut run).for_each(|(&j, at)| *at = ys[j] * scale);
            run
        };
        let own = |corners: &[usize]| -> Run {
            let mut run = [0.0; RUN];
            corners.iter().zip(&mut run).for_each(|(&j, at)| *at = ys[j]);
            run
        };
        let near = &near[..count];
        let (xs, zs, here) = (all(x), all(z), own(near));
        let (twice_x, twice_z) = (all(x + x), all(z + z));
        let [modulator, roughness, rarity_noise, thickness, entrance] = sample_runs(
            [
                (&self.roughness_modulator, &xs, &here, &zs),
                (&self.roughness, &xs, &here, &zs),
                (&self.spaghetti_3d_rarity, &twice_x, &here, &twice_z),
                (&self.spaghetti_3d_thickness, &xs, &here, &zs),
                (&self.entrance, &all(x * 0.75), &scaled(near, 0.5), &all(0.75 * z)),
            ],
            count,
        );
        let mut rarity = [0.0; RUN];
        let (mut ix, mut iy, mut iz) = ([0.0; RUN], [0.0; RUN], [0.0; RUN]);
        for (n, &j) in near.iter().enumerate() {
            rarity[n] = match rarity_noise[n] {
                v if v < -0.5 => 0.75,
                v if v < 0.0 => 1.0,
                v if v < 0.5 => 1.5,
                _ => 2.0,
            };
            let inverse = 1.0 / rarity[n];
            (ix[n], iy[n], iz[n]) = (x * inverse, ys[j] * inverse, inverse * z);
        }
        let [first, second] = sample_runs(
            [(&self.spaghetti_3d_1, &ix, &iy, &iz), (&self.spaghetti_3d_2, &ix, &iy, &iz)],
            count,
        );
        // The corners deep enough for the caves below, and what they keep from above.
        let mut deep = [0usize; GRID_Y];
        let (mut roughs, mut entrances_of) = ([0.0f32; GRID_Y], [0.0f32; GRID_Y]);
        let mut deep_count = 0;
        for (n, &j) in near.iter().enumerate() {
            let y = ys[j];
            let mut rough = ((modulator[n] + 1.0) * 0.5) * 0.1 + 0.0;
            rough *= 0.4 - roughness[n].abs();
            let thick = ((thickness[n] + 1.0) * 0.5) * 0.023_000_002 + 0.065;
            let a = (first[n] * rarity[n]).abs() - thick;
            let b = (second[n] * rarity[n]).abs() - thick;
            let spaghetti_3d = clamp_unit(b.max(a));
            let entrance = entrance[n] + 0.37;
            let gradient = (f64::from(y + 10.0) / 40.0) as f32;
            let gradient = if gradient < 0.0 {
                0.3
            } else if gradient <= 1.0 {
                gradient * -0.3 + 0.3
            } else {
                0.0
            };
            let entrances = (spaghetti_3d + rough).min(entrance + gradient);
            if d[j] < 200.0 {
                d[j] = ((entrances * DENSITY_SCALE) * 5.0).min(d[j]);
            } else {
                (deep[deep_count], roughs[deep_count], entrances_of[deep_count]) = (j, rough, entrances);
                deep_count += 1;
            }
        }
        if deep_count == 0 {
            return;
        }
        let deep = &deep[..deep_count];
        let here = own(deep);
        let [cheese, layer, modulator, thickness, rareness, pillar_thickness, pillar] = sample_runs(
            [
                (&self.cheese, &xs, &scaled(deep, 0.666_666_7), &zs),
                (&self.layer, &xs, &scaled(deep, 8.0), &zs),
                (&self.spaghetti_2d_modulator, &twice_x, &here, &twice_z),
                (&self.spaghetti_2d_thickness, &twice_x, &here, &twice_z),
                (&self.pillar_rareness, &xs, &here, &zs),
                (&self.pillar_thickness, &xs, &here, &zs),
                (&self.pillar, &all(x * 25.0), &scaled(deep, 0.3), &all(z * 25.0)),
            ],
            deep_count,
        );
        let mut scales = [0.0; RUN];
        for (n, &j) in deep.iter().enumerate() {
            scales[n] = match modulator[n] {
                v if v < -0.75 => 0.5,
                v if v < -0.5 => 0.75,
                v if v < 0.5 => 1.0,
                v if v < 0.75 => 2.0,
                _ => 3.0,
            };
            let inverse = 1.0 / scales[n];
            (ix[n], iy[n], iz[n]) = (x * inverse, ys[j] * inverse, inverse * z);
        }
        let [tunnels] = sample_runs([(&self.spaghetti_2d, &ix, &iy, &iz)], deep_count);
        // The same for the whole column.
        let elevation_noise = self.spaghetti_2d_elevation.sample(x, 0.0, z);
        let elevation = if (MIN_ELEVATION - 8.0).abs() > 0.000_000_119_209_29 {
            MIN_ELEVATION + (8.0 - MIN_ELEVATION) * ((elevation_noise + 1.0) * 0.5)
        } else {
            MIN_ELEVATION
        };
        for (n, &j) in deep.iter().enumerate() {
            let (y, d) = (ys[j], &mut d[j]);
            let (rough, entrances, scale) = (roughs[n], entrances_of[n], scales[n]);
            let cheese = clamp_unit(cheese[n] + 0.27);
            let fade_input = (*d - 200.0) * 1.28;
            let fade = if fade_input < 0.0 {
                0.5
            } else if fade_input <= 1.0 {
                fade_input * -0.5 + 0.5
            } else {
                0.0
            };
            let layer = layer[n];
            let caves = cheese + fade + (layer * layer) * 4.0;
            let t2 = ((thickness[n] + 1.0) * 0.5) * 0.699_999_9 + 0.6;
            let h = (-0.125 * y + elevation).abs() - t2;
            let spaghetti_2d =
                clamp_unit(((h * h) * h).max(-0.083 * t2 + (scale * tunnels[n]).abs()));
            let caves = caves.min(entrances.min(rough + spaghetti_2d));

            let rare = rareness[n];
            let rare = ((rare + 1.0) * 0.5 + (rare + 1.0) * 0.5) + 0.0;
            let base = f64::from(((pillar_thickness[n] + 1.0) * 0.5) * 1.1 + 0.0);
            let pillar_thickness = (base * (base * base)) as f32;
            let pillar = pillar[n];
            let mut value = ((pillar + pillar) - rare) * pillar_thickness;
            if !(0.03 < value) {
                value = f32::MIN;
            }
            *d = caves.max(value) * DENSITY_SCALE;
        }
    }

    /// Applies caves to density `d` at a grid corner. Near the surface only entrances and 3D
    /// spaghetti cut in. Deeper, cheese caves, 2D spaghetti and pillars join them.
    #[cfg(test)]
    fn route(&self, x: f32, y: f32, z: f32, d: f32) -> f32 {
        if d < -150.0 {
            return d;
        }
        let mut rough = ((self.roughness_modulator.sample(x, y, z) + 1.0) * 0.5) * 0.1 + 0.0;
        rough *= 0.4 - self.roughness.sample(x, y, z).abs();

        let rarity_noise = self.spaghetti_3d_rarity.sample(x + x, y, z + z);
        let rarity = match rarity_noise {
            v if v < -0.5 => 0.75,
            v if v < 0.0 => 1.0,
            v if v < 0.5 => 1.5,
            _ => 2.0,
        };
        let thick =
            ((self.spaghetti_3d_thickness.sample(x, y, z) + 1.0) * 0.5) * 0.023_000_002 + 0.065;
        let inverse = 1.0 / rarity;
        let (ix, iy, iz) = (x * inverse, y * inverse, inverse * z);
        let a = (self.spaghetti_3d_1.sample(ix, iy, iz) * rarity).abs() - thick;
        let b = (self.spaghetti_3d_2.sample(ix, iy, iz) * rarity).abs() - thick;
        let spaghetti_3d = clamp_unit(b.max(a));

        let entrance = self.entrance.sample(x * 0.75, y * 0.5, 0.75 * z) + 0.37;
        let gradient = (f64::from(y + 10.0) / 40.0) as f32;
        let gradient = if gradient < 0.0 {
            0.3
        } else if gradient <= 1.0 {
            gradient * -0.3 + 0.3
        } else {
            0.0
        };
        let entrances = (spaghetti_3d + rough).min(entrance + gradient);
        if d < 200.0 {
            return ((entrances * DENSITY_SCALE) * 5.0).min(d);
        }

        let cheese = clamp_unit(self.cheese.sample(x, 0.666_666_7 * y, z) + 0.27);
        let fade_input = (d - 200.0) * 1.28;
        let fade = if fade_input < 0.0 {
            0.5
        } else if fade_input <= 1.0 {
            fade_input * -0.5 + 0.5
        } else {
            0.0
        };
        let layer = self.layer.sample(x, 8.0 * y, z);
        let caves = cheese + fade + (layer * layer) * 4.0;

        let scale = match self.spaghetti_2d_modulator.sample(x + x, y, z + z) {
            v if v < -0.75 => 0.5,
            v if v < -0.5 => 0.75,
            v if v < 0.5 => 1.0,
            v if v < 0.75 => 2.0,
            _ => 3.0,
        };
        let thickness = self.spaghetti_2d_thickness.sample(x + x, y, z + z);
        let inverse = 1.0 / scale;
        let tunnel = self.spaghetti_2d.sample(x * inverse, y * inverse, inverse * z);
        let elevation_noise = self.spaghetti_2d_elevation.sample(x, 0.0, z);
        let elevation = if (MIN_ELEVATION - 8.0).abs() > 0.000_000_119_209_29 {
            MIN_ELEVATION + (8.0 - MIN_ELEVATION) * ((elevation_noise + 1.0) * 0.5)
        } else {
            MIN_ELEVATION
        };
        let t2 = ((thickness + 1.0) * 0.5) * 0.699_999_9 + 0.6;
        let h = (-0.125 * y + elevation).abs() - t2;
        let spaghetti_2d = clamp_unit(((h * h) * h).max(-0.083 * t2 + (scale * tunnel).abs()));
        let caves = caves.min(entrances.min(rough + spaghetti_2d));

        let rare = self.pillar_rareness.sample(x, y, z);
        let rare = ((rare + 1.0) * 0.5 + (rare + 1.0) * 0.5) + 0.0;
        let base = f64::from(((self.pillar_thickness.sample(x, y, z) + 1.0) * 0.5) * 1.1 + 0.0);
        let pillar_thickness = (base * (base * base)) as f32;
        let pillar = self.pillar.sample(x * 25.0, y * 0.3, z * 25.0);
        let mut value = ((pillar + pillar) - rare) * pillar_thickness;
        if !(0.03 < value) {
            value = f32::MIN;
        }
        caves.max(value) * DENSITY_SCALE
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rand::Mt;

    #[test]
    fn a_column_gets_the_bits_each_corner_does_alone() {
        let caves = CaveNoises::new(&Positional::new(3, 4));
        let mut random = Mt::new(21);
        for round in 0..600 {
            let reach = [900.0, 60_000.0, 2.0e7][round % 3];
            let (x, z) = ((random.float() - 0.5) * reach, (random.float() - 0.5) * reach);
            let ys: [f32; GRID_Y] = std::array::from_fn(|j| (j as f32 - 8.0) * 8.0);
            let spread = [300.0, 900.0, 40.0][round % 3];
            let before: [f32; GRID_Y] =
                std::array::from_fn(|_| (random.float() - 0.4) * spread + 100.0);
            let mut d = before;
            caves.route_column(x, z, &ys, &mut d);
            for j in 0..GRID_Y {
                let alone = caves.route(x, ys[j], z, before[j]);
                assert_eq!(d[j].to_bits(), alone.to_bits(), "corner {j} at {x} {z}");
            }
        }
    }
}
