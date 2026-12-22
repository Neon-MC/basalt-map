//! One octave of improved Perlin noise.

use super::floor;
use crate::rand::{Mt, Xoroshiro};

/// The last four directions repeat earlier ones so a 4-bit index always hits one.
const GRADIENTS: [[f32; 3]; 16] = [
    [1.0, 1.0, 0.0],
    [-1.0, 1.0, 0.0],
    [1.0, -1.0, 0.0],
    [-1.0, -1.0, 0.0],
    [1.0, 0.0, 1.0],
    [-1.0, 0.0, 1.0],
    [1.0, 0.0, -1.0],
    [-1.0, 0.0, -1.0],
    [0.0, 1.0, 1.0],
    [0.0, -1.0, 1.0],
    [0.0, 1.0, -1.0],
    [0.0, -1.0, -1.0],
    [1.0, 1.0, 0.0],
    [0.0, -1.0, 1.0],
    [-1.0, 1.0, 0.0],
    [0.0, -1.0, -1.0],
];

#[derive(Debug, Clone)]
pub struct Perlin {
    origin: [f32; 3],
    permutation: [u8; 256],
    /// Each permutation entry's gradient, its parts as 0, 1 and 2 for -1, 0 and 1, two bits each.
    codes: [u8; 256],
}

impl Perlin {
    pub fn new(random: &mut Xoroshiro) -> Self {
        let origin = [(); 3].map(|()| (random.double() * 256.0) as f32);
        let mut permutation = [0u8; 256];
        for (i, slot) in permutation.iter_mut().enumerate() {
            *slot = i as u8;
        }
        for i in 0..256 {
            let j = i + random.int_n(256 - i as i32) as usize;
            permutation.swap(i, j.min(255));
        }
        Self { origin, permutation, codes: codes(&permutation) }
    }

    /// Draws from a Mersenne Twister, as some features do.
    pub(super) fn from_mt(random: &mut Mt) -> Self {
        let origin = [(); 3].map(|()| (random.double() * 256.0) as f32);
        let mut permutation = [0u8; 256];
        for (i, slot) in permutation.iter_mut().enumerate() {
            *slot = i as u8;
        }
        for i in 0..256 {
            let j = i + random.int_n(256 - i as i32) as usize;
            permutation.swap(i, j);
        }
        Self { origin, permutation, codes: codes(&permutation) }
    }

    #[inline(always)]
    fn perm(&self, i: i64) -> i64 {
        i64::from(self.permutation[(i & 255) as usize])
    }

    #[inline(always)]
    pub fn sample(&self, x: f32, y: f32, z: f32) -> f32 {
        let (x, y, z) = (x + self.origin[0], y + self.origin[1], z + self.origin[2]);
        let (fx, fy, fz) = (floor(x), floor(y), floor(z));
        // 64-bit, because scaled inputs can pass the range of an i32.
        let (ix, iy, iz) = (fx as i64, fy as i64, fz as i64);
        let (dx, dy, dz) = (x - fx, y - fy, z - fz);

        let a = self.perm(ix);
        let b = self.perm(ix + 1);
        let aa = self.perm(a + iy);
        let ab = self.perm(a + iy + 1);
        let ba = self.perm(b + iy);
        let bb = self.perm(b + iy + 1);

        let d0 = gradient(self.perm(aa + iz), dx, dy, dz);
        let d1 = gradient(self.perm(ba + iz), dx - 1.0, dy, dz);
        let d2 = gradient(self.perm(ab + iz), dx, dy - 1.0, dz);
        let d3 = gradient(self.perm(bb + iz), dx - 1.0, dy - 1.0, dz);
        let d4 = gradient(self.perm(aa + iz + 1), dx, dy, dz - 1.0);
        let d5 = gradient(self.perm(ba + iz + 1), dx - 1.0, dy, dz - 1.0);
        let d6 = gradient(self.perm(ab + iz + 1), dx, dy - 1.0, dz - 1.0);
        let d7 = gradient(self.perm(bb + iz + 1), dx - 1.0, dy - 1.0, dz - 1.0);

        let (sx, sy, sz) = (smooth(dx), smooth(dy), smooth(dz));
        let bottom = lerp(sy, lerp(sx, d0, d1), lerp(sx, d2, d3));
        let top = lerp(sy, lerp(sx, d4, d5), lerp(sx, d6, d7));
        lerp(sz, bottom, top)
    }
}

fn codes(permutation: &[u8; 256]) -> [u8; 256] {
    permutation.map(|entry| {
        let gradient = GRADIENTS[usize::from(entry & 15)];
        let part = |axis: usize| ((gradient[axis] as i32 + 1) as u8) << (2 * axis);
        part(0) | part(1) | part(2)
    })
}

/// How many points `sample_lanes` takes at once.
pub const LANES: usize = 8;

pub type Lanes = [f32; LANES];

/// The low byte of a floored coordinate, which is all of it the permutation reads. From 2^31
/// up a float is a multiple of 256.
#[inline(always)]
fn low_byte(floored: f32) -> u8 {
    let near = if floored.abs() < 2_147_483_648.0 { floored } else { 0.0 };
    // SAFETY: `near` is a whole number inside an i32's range, anything else having become 0.
    unsafe { near.to_int_unchecked::<i32>() as u8 }
}

impl Perlin {
    /// `sample` at `LANES` points at once, each lane's arithmetic the same as `sample`'s, laid
    /// out for the compiler to do the lanes' float work together.
    #[inline(always)]
    pub fn sample_lanes(&self, x: &Lanes, y: &Lanes, z: &Lanes) -> Lanes {
        let mut d = [[0.0f32; LANES]; 3];
        let mut cell = [[0u8; LANES]; 3];
        for (axis, input) in [x, y, z].into_iter().enumerate() {
            let origin = self.origin[axis];
            for n in 0..LANES {
                let value = input[n] + origin;
                // The standard floor, which `floor` is bit for bit and the lanes take together.
                let floored = value.floor();
                d[axis][n] = value - floored;
                cell[axis][n] = low_byte(floored);
            }
        }
        // Each corner's gradient, as the code of its three parts.
        let mut codes = [[0u8; LANES]; 8];
        let p = &self.permutation;
        for n in 0..LANES {
            let (ix, iy, iz) = (cell[0][n], cell[1][n], cell[2][n]);
            let a = p[usize::from(ix)].wrapping_add(iy);
            let b = p[usize::from(ix.wrapping_add(1))].wrapping_add(iy);
            let aa = p[usize::from(a)].wrapping_add(iz);
            let ab = p[usize::from(a.wrapping_add(1))].wrapping_add(iz);
            let ba = p[usize::from(b)].wrapping_add(iz);
            let bb = p[usize::from(b.wrapping_add(1))].wrapping_add(iz);
            codes[0][n] = self.codes[usize::from(aa)];
            codes[1][n] = self.codes[usize::from(ba)];
            codes[2][n] = self.codes[usize::from(ab)];
            codes[3][n] = self.codes[usize::from(bb)];
            codes[4][n] = self.codes[usize::from(aa.wrapping_add(1))];
            codes[5][n] = self.codes[usize::from(ba.wrapping_add(1))];
            codes[6][n] = self.codes[usize::from(ab.wrapping_add(1))];
            codes[7][n] = self.codes[usize::from(bb.wrapping_add(1))];
        }
        let mut dots = [[0.0f32; LANES]; 8];
        for (corner, dots) in dots.iter_mut().enumerate() {
            let less = [corner & 1 != 0, corner & 2 != 0, corner & 4 != 0];
            for n in 0..LANES {
                let code = i32::from(codes[corner][n]);
                let part = |axis: usize| {
                    let from = if less[axis] { d[axis][n] - 1.0 } else { d[axis][n] };
                    ((code >> (2 * axis) & 3) - 1) as f32 * from
                };
                dots[n] = part(0) + part(1) + part(2);
            }
        }
        let mut out = [0.0f32; LANES];
        for n in 0..LANES {
            let (dx, dy, dz) = (d[0][n], d[1][n], d[2][n]);
            let [d0, d1, d2, d3, d4, d5, d6, d7] = std::array::from_fn(|corner| dots[corner][n]);
            let (sx, sy, sz) = (smooth(dx), smooth(dy), smooth(dz));
            let bottom = lerp(sy, lerp(sx, d0, d1), lerp(sx, d2, d3));
            let top = lerp(sy, lerp(sx, d4, d5), lerp(sx, d6, d7));
            out[n] = lerp(sz, bottom, top);
        }
        out
    }
}

#[inline(always)]
pub(super) fn smooth(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[inline(always)]
pub(super) fn lerp(t: f32, a: f32, b: f32) -> f32 {
    a + t * (b - a)
}

#[inline(always)]
pub(super) fn gradient(hash: i64, x: f32, y: f32, z: f32) -> f32 {
    let g = GRADIENTS[(hash & 15) as usize];
    g[0] * x + g[1] * y + g[2] * z
}

#[cfg(test)]
mod tests {
    use super::*;

    fn noise() -> Perlin {
        Perlin::new(&mut Xoroshiro::new(1, 2))
    }

    #[test]
    fn permutation_holds_every_value_once() {
        let mut seen = noise().permutation;
        seen.sort_unstable();
        assert!(seen.iter().enumerate().all(|(i, &value)| usize::from(value) == i));
    }

    fn points(count: usize) -> Vec<[f32; 3]> {
        let mut random = Mt::new(11);
        let mut points: Vec<[f32; 3]> = (0..count)
            .map(|n| {
                let reach = [3.0, 300.0, 70_000.0, 3.0e7, 9.0e8, 1.0e10, 4.0e12][n % 7];
                [(); 3].map(|()| (random.float() - 0.5) * reach)
            })
            .collect();
        points.extend([[0.0, -0.0, 1.0], [-1.0, 255.0, 256.0], [8_388_608.0, -8_388_609.0, 0.5]]);
        points.extend([[2_147_483_648.0, -2_147_483_648.0, 4.0e9], [-0.25, 16_777_216.0, -3.0e9]]);
        points.truncate(points.len() / LANES * LANES);
        points
    }

    #[test]
    fn lanes_give_each_point_the_bits_one_sample_does() {
        let noise = noise();
        for lanes in points(400_000).chunks_exact(LANES) {
            let axis = |axis: usize| -> Lanes { std::array::from_fn(|n| lanes[n][axis]) };
            let got = noise.sample_lanes(&axis(0), &axis(1), &axis(2));
            for (n, point) in lanes.iter().enumerate() {
                let want = noise.sample(point[0], point[1], point[2]);
                assert_eq!(got[n].to_bits(), want.to_bits(), "at {point:?}");
            }
        }
    }

    #[test]
    fn output_is_bounded_and_deterministic() {
        let (a, b) = (noise(), noise());
        for i in 0..2_000 {
            let (x, y, z) = (i as f32 * 0.37, i as f32 * -0.11, i as f32 * 0.53);
            let value = a.sample(x, y, z);
            assert!(value.abs() <= 1.1);
            assert_eq!(value.to_bits(), b.sample(x, y, z).to_bits());
        }
    }
}
