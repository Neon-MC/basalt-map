//! Simplex noise, used for surface depth and the End's islands.

use super::{Random, truncate};

const GRADIENTS: [[f32; 3]; 12] = [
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
];

const F2: f32 = 0.366_025_42;
const G2: f32 = 0.211_324_87;
const F3: f32 = 0.333_333_34;
const G3: f32 = 0.166_666_67;

#[derive(Debug, Clone)]
pub struct Simplex {
    origin: [f32; 3],
    permutation: [i32; 512],
}

/// Rounds down, except that whole values at or below zero go one lower. The noise relies on it.
fn fast_floor(value: f32) -> i32 {
    if value > 0.0 { truncate(value) } else { truncate(value).wrapping_sub(1) }
}

impl Simplex {
    /// Takes the third draw as the x origin.
    pub fn new(random: &mut impl Random) -> Self {
        Self::draw(random, false)
    }

    /// `first_draw_is_x` picks the origin order, since callers use both.
    fn draw(random: &mut impl Random, first_draw_is_x: bool) -> Self {
        let [a, b, c] = [(); 3].map(|()| random.float() * 256.0);
        let origin = if first_draw_is_x { [a, b, c] } else { [c, b, a] };
        let mut permutation = [0; 512];
        for (i, slot) in permutation.iter_mut().take(256).enumerate() {
            *slot = i as i32;
        }
        for i in 0..256usize {
            let j = i + random.int_n(256 - i as i32) as usize;
            permutation.swap(i, j);
            permutation[i + 256] = permutation[i];
        }
        Self { origin, permutation }
    }

    fn p(&self, i: i32) -> i32 {
        self.permutation[i as usize]
    }

    fn corner_2(hash: i32, x: f32, y: f32) -> f32 {
        let t = 0.5 - x * x - y * y;
        if t < 0.0 {
            return 0.0;
        }
        let g = GRADIENTS[(hash % 12) as usize];
        // One multiplication at a time, since (t * t) * (t * t) can round differently.
        (g[0] * x + g[1] * y) * (t * t * t * t)
    }

    /// 2D noise, without the octave's origin.
    pub fn sample_2(&self, x: f32, y: f32) -> f32 {
        let skew = (x + y) * F2;
        let (i, j) = (fast_floor(x + skew), fast_floor(y + skew));
        let t = i.wrapping_add(j) as f32 * G2;
        let (x0, y0) = (x - (i as f32 - t), y - (j as f32 - t));
        let (i1, j1) = if x0 > y0 { (1, 0) } else { (0, 1) };
        let (x1, y1) = (x0 - i1 as f32 + G2, y0 - j1 as f32 + G2);
        let (x2, y2) = (x0 - 1.0 + 2.0 * G2, y0 - 1.0 + 2.0 * G2);
        let (ii, jj) = (i & 255, j & 255);

        let n0 = Self::corner_2(self.p(ii + self.p(jj)), x0, y0);
        let n1 = Self::corner_2(self.p(ii + i1 + self.p(jj + j1)), x1, y1);
        let n2 = Self::corner_2(self.p(ii + 1 + self.p(jj + 1)), x2, y2);
        (n0 + n1 + n2) * 70.0
    }

    fn corner_3(hash: i32, x: f32, y: f32, z: f32) -> f32 {
        let t = 0.6 - x * x - y * y - z * z;
        if t < 0.0 {
            return 0.0;
        }
        let g = GRADIENTS[(hash % 12) as usize];
        let t = t * t;
        t * t * (g[0] * x + g[1] * y + g[2] * z)
    }

    /// 3D noise, without the octave's origin.
    pub fn sample_3(&self, x: f32, y: f32, z: f32) -> f32 {
        let skew = (x + y + z) * F3;
        let (i, j, k) = (fast_floor(x + skew), fast_floor(y + skew), fast_floor(z + skew));
        let t = i.wrapping_add(j).wrapping_add(k) as f32 * G3;
        let (x0, y0, z0) = (x - (i as f32 - t), y - (j as f32 - t), z - (k as f32 - t));

        let (first, second): ([i32; 3], [i32; 3]) = if x0 >= y0 {
            if y0 >= z0 {
                ([1, 0, 0], [1, 1, 0])
            } else if x0 >= z0 {
                ([1, 0, 0], [1, 0, 1])
            } else {
                ([0, 0, 1], [1, 0, 1])
            }
        } else if y0 < z0 {
            ([0, 0, 1], [0, 1, 1])
        } else if x0 < z0 {
            ([0, 1, 0], [0, 1, 1])
        } else {
            ([0, 1, 0], [1, 1, 0])
        };
        let [i1, j1, k1] = first;
        let [i2, j2, k2] = second;

        let (x1, y1, z1) = (x0 - i1 as f32 + G3, y0 - j1 as f32 + G3, z0 - k1 as f32 + G3);
        let (x2, y2, z2) =
            (x0 - i2 as f32 + 2.0 * G3, y0 - j2 as f32 + 2.0 * G3, z0 - k2 as f32 + 2.0 * G3);
        let (x3, y3, z3) = (x0 - 1.0 + 0.5, y0 - 1.0 + 0.5, z0 - 1.0 + 0.5);
        let (ii, jj, kk) = (i & 255, j & 255, k & 255);

        let hash = |a: i32, b: i32, c: i32| self.p(ii + a + self.p(jj + b + self.p(kk + c)));
        let n0 = Self::corner_3(hash(0, 0, 0), x0, y0, z0);
        let n1 = Self::corner_3(hash(i1, j1, k1), x1, y1, z1);
        let n2 = Self::corner_3(hash(i2, j2, k2), x2, y2, z2);
        let n3 = Self::corner_3(hash(1, 1, 1), x3, y3, z3);
        (n0 + n1 + n2 + n3) * 32.0
    }
}

/// A stack of simplex octaves. Each samples at half the scale of the last and counts double.
#[derive(Debug, Clone)]
pub struct SimplexOctaves {
    octaves: Vec<Simplex>,
    /// One over the summed weights. Callers apply it where vanilla does.
    pub scale: f32,
}

impl SimplexOctaves {
    pub fn new(random: &mut impl Random, count: usize, first_draw_is_x: bool) -> Self {
        let octaves: Vec<_> = (0..count).map(|_| Simplex::draw(random, first_draw_is_x)).collect();
        let (mut sum, mut a) = (0.0f32, 1.0f32);
        for _ in 0..count {
            sum += 1.0 / a;
            a *= 0.5;
        }
        let scale = if sum != 0.0 { 1.0 / sum } else { 0.0 };
        Self { octaves, scale }
    }

    pub fn sum_2(&self, x: f32, y: f32) -> f32 {
        let (mut value, mut a) = (0.0f32, 1.0f32);
        for octave in &self.octaves {
            value += octave.sample_2(x * a, y * a) / a;
            a *= 0.5;
        }
        value
    }

    pub fn sum_3(&self, x: f32, y: f32, z: f32) -> f32 {
        let (mut value, mut a) = (0.0f32, 1.0f32);
        for octave in &self.octaves {
            value += octave.sample_3(x * a, y * a, z * a) / a;
            a *= 0.5;
        }
        value
    }

    /// Fills `out`, at index `x + 16 * z`, for the chunk starting at `(x0, z0)`.
    pub fn surface_noise(&self, out: &mut [f32; 256], x0: i32, z0: i32, frequency: f32) {
        *out = [0.0; 256];
        let mut a = 1.0f32;
        for octave in &self.octaves {
            let (scale, amplitude) = (frequency * a, 0.55 / a);
            for z in 0..16 {
                let zz = (z as f32 + z0 as f32) * scale + octave.origin[1];
                for x in 0..16 {
                    let xx = (x as f32 + x0 as f32) * scale + octave.origin[0];
                    out[(x + 16 * z) as usize] += octave.sample_2(xx, zz) * amplitude;
                }
            }
            a *= 0.5;
        }
    }

    /// The Overworld's surface depth noise.
    pub fn surface_depth(&self, out: &mut [f32; 256], x0: i32, z0: i32) {
        self.surface_noise(out, x0, z0, 0.125);
    }
}
