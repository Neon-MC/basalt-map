//! Old-style Perlin noise, the base of the terrain. It is sampled over a whole density grid at
//! once, and the sampler's quirks are part of the output, so they stay as they are.

use super::perlin::{gradient, lerp, smooth};
use super::{Random, floor, truncate};

pub const GRID_XZ: usize = 5;
pub const GRID_Y: usize = 41;

/// One value per density grid corner, at index `(x * 5 + z) * 41 + y`.
pub type GridValues = [f32; GRID_LEN];

const GRID_LEN: usize = GRID_XZ * GRID_Y * GRID_XZ;

const SELECTOR_SCALE_XZ: f32 = 8.55515;
const SELECTOR_SCALE_Y: f32 = 4.277575;
const LIMIT_SCALE: f32 = 684.412;
const LIMIT_WEIGHT: f32 = 0.001953125;

#[inline(always)]
fn byte(value: f32) -> usize {
    usize::from(truncate(value) as u8)
}

#[derive(Debug, Clone)]
struct Octave {
    origin: [f32; 3],
    permutation: [i32; 512],
}

/// The tallest grid `add_grid` fills.
const MAX_HEIGHT: usize = 64;

/// What a grid's corners at one height share.
#[derive(Clone, Copy, Default)]
struct Level {
    cell: usize,
    smooth: f32,
    /// The y offset the gradients take in the cell the grid starts in, which is always worked
    /// out afresh.
    offset: Option<f32>,
    /// The y offset the gradients take elsewhere, when the corner before was in another cell.
    own_offset: f32,
}

/// The gradients a corner would have worked out, had it been wanted.
struct Stale {
    cell: [usize; 3],
    offset: [f32; 3],
    xs: f32,
}

/// Input offset and scale along each axis of a grid sample.
#[derive(Clone, Copy)]
struct GridSpan {
    start: [f32; 3],
    scale: [f32; 3],
}

impl Octave {
    fn new(random: &mut impl Random) -> Self {
        let origin = [(); 3].map(|()| random.float() * 256.0);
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

    #[inline(always)]
    fn p(&self, i: i32) -> i32 {
        self.permutation[i as usize]
    }

    /// The eight corner gradients at a lattice cell, by offset along x, y then z.
    #[inline(always)]
    fn corners(&self, cell: [usize; 3], offset: [f32; 3]) -> [f32; 8] {
        let [xi, yi, zi] = cell.map(|v| v as i32);
        let [x, y, z] = offset;
        let a = self.p(xi) + yi;
        let (aa, ab) = (self.p(a), self.p(a + 1));
        let b = self.p(xi + 1) + yi;
        let (ba, bb) = (self.p(b), self.p(b + 1));
        let g = |hash: i32, x, y, z| gradient(i64::from(hash), x, y, z);
        [
            g(self.p(aa + zi), x, y, z),
            g(self.p(ba + zi), x - 1.0, y, z),
            g(self.p(ab + zi), x, y - 1.0, z),
            g(self.p(bb + zi), x - 1.0, y - 1.0, z),
            g(self.p(aa + zi + 1), x, y, z - 1.0),
            g(self.p(ba + zi + 1), x - 1.0, y, z - 1.0),
            g(self.p(ab + zi + 1), x, y - 1.0, z - 1.0),
            g(self.p(bb + zi + 1), x - 1.0, y - 1.0, z - 1.0),
        ]
    }

    /// Adds this octave, times `weight`, to every corner, or to those `wanted` alone. Three
    /// quirks of the original matter: the y offset given to the gradients isn't the one used
    /// for smoothing, a corner in the same y cell as the last reuses its gradients, and that
    /// reuse carries across columns. So a corner left out still counts as the last one, and
    /// its gradients are worked out if a later corner comes to reuse them.
    #[inline(always)]
    fn add_grid(
        &self,
        out: &mut [f32],
        width: usize,
        height: usize,
        span: GridSpan,
        weight: f32,
        wanted: Option<&[bool]>,
    ) {
        let [x0, y0, z0] = span.start;
        let [scale_x, scale_y, scale_z] = span.scale;
        let [origin_x, origin_y, origin_z] = self.origin;

        let start = 0.0 * scale_y + origin_y;
        let start_cell = truncate(start);
        let start_fraction = start - truncate(start) as f32;

        // Every column goes up through the same heights.
        let mut levels = [Level::default(); MAX_HEIGHT];
        for (j, level) in levels[..height].iter_mut().enumerate() {
            let fy = (j as f32 + y0) * scale_y + origin_y;
            let floor_y = floor(fy);
            let yf = fy - floor_y;
            *level = Level {
                cell: byte(floor_y),
                smooth: smooth(yf),
                offset: if start_cell == truncate(fy) {
                    Some(start_fraction)
                } else {
                    None
                },
                own_offset: yf - floor(yf / scale_y) * scale_y,
            };
        }

        let mut last_cell = None;
        let mut cache = [0.0; 4];
        let mut stale: Option<Stale> = None;
        let mut index = 0;

        for i in 0..width {
            let fx = (i as f32 + x0) * scale_x + origin_x;
            let floor_x = floor(fx);
            let (xi, xf) = (byte(floor_x), fx - floor_x);
            let xs = smooth(xf);
            for k in 0..width {
                let fz = (k as f32 + z0) * scale_z + origin_z;
                let floor_z = floor(fz);
                let (zi, zf) = (byte(floor_z), fz - floor_z);
                let zs = smooth(zf);
                for level in &levels[..height] {
                    let y_offset = match level.offset {
                        Some(offset) => Some(offset),
                        None if last_cell == Some(level.cell) => None,
                        None => Some(level.own_offset),
                    };
                    if let Some(y_offset) = y_offset {
                        stale = Some(Stale { cell: [xi, level.cell, zi], offset: [xf, y_offset, zf], xs });
                        last_cell = Some(level.cell);
                    }
                    if wanted.is_none_or(|wanted| wanted[index]) {
                        if let Some(Stale { cell, offset, xs }) = stale.take() {
                            let d = self.corners(cell, offset);
                            cache = [
                                lerp(xs, d[0], d[1]),
                                lerp(xs, d[2], d[3]),
                                lerp(xs, d[4], d[5]),
                                lerp(xs, d[6], d[7]),
                            ];
                        }
                        let bottom = lerp(level.smooth, cache[0], cache[1]);
                        let top = lerp(level.smooth, cache[2], cache[3]);
                        out[index] += lerp(zs, bottom, top) * weight;
                    }
                    index += 1;
                }
            }
        }
    }

    fn sample(&self, x: f32, y: f32, z: f32) -> f32 {
        let (x, y, z) = (x + self.origin[0], y + self.origin[1], z + self.origin[2]);
        let (floor_x, floor_y, floor_z) = (floor(x), floor(y), floor(z));
        let (xf, yf, zf) = (x - floor_x, y - floor_y, z - floor_z);
        let (xs, ys, zs) = (smooth(xf), smooth(yf), smooth(zf));
        let d = self.corners([byte(floor_x), byte(floor_y), byte(floor_z)], [xf, yf, zf]);
        let bottom = lerp(ys, lerp(xs, d[0], d[1]), lerp(xs, d[2], d[3]));
        let top = lerp(ys, lerp(xs, d[4], d[5]), lerp(xs, d[6], d[7]));
        lerp(zs, bottom, top)
    }
}

#[inline(always)]
fn add_octaves(
    octaves: &[Octave],
    out: &mut [f32],
    width: usize,
    height: usize,
    start: [f32; 3],
    scale_xz: f32,
    scale_y: f32,
    wanted: Option<&[bool]>,
) {
    assert!(height <= MAX_HEIGHT);
    let mut a = 1.0f32;
    for octave in octaves {
        let span = GridSpan { start, scale: [scale_xz * a, scale_y * a, scale_xz * a] };
        octave.add_grid(out, width, height, span, 1.0 / a, wanted);
        a *= 0.5;
    }
}

/// How far a selector value blends the low limit noise into the high one: below 0 it takes the
/// low one alone, above 1 the high one alone.
#[inline(always)]
pub fn blend(selector: f32) -> f32 {
    (selector / 10.0 + 1.0) * 0.5
}

/// Which corners read the low limit noise and which the high one, by their selector values.
#[inline(always)]
pub fn limits_wanted(selector: &[f32], low: &mut [bool], high: &mut [bool]) {
    for ((&selector, low), high) in selector.iter().zip(low).zip(high) {
        let t = blend(selector);
        *low = !(t > 1.0);
        *high = t >= 0.0;
    }
}

/// The terrain's base 3D noise: a selector blends two limit noises.
#[derive(Debug, Clone)]
pub struct Blended {
    limit_a: Vec<Octave>,
    limit_b: Vec<Octave>,
    selector: Vec<Octave>,
}

impl Blended {
    pub fn new(random: &mut impl Random) -> Self {
        let mut draw = |count| (0..count).map(|_| Octave::new(random)).collect::<Vec<_>>();
        let limit_a = draw(16);
        let limit_b = draw(16);
        let selector = draw(8);
        Self { limit_a, limit_b, selector }
    }

    /// Fills `out` for the grid whose first corner is at `start`, in cells of 4 by 8 blocks.
    #[inline(always)]
    pub fn grid(&self, out: &mut GridValues, start: [f32; 3]) {
        let empty = || [0.0f32; GRID_LEN];
        let (mut selector, mut low, mut high) = (empty(), empty(), empty());
        let fill = |octaves: &[Octave], grid: &mut GridValues, xz, y, wanted| {
            add_octaves(octaves, grid, GRID_XZ, GRID_Y, start, xz, y, wanted);
        };
        fill(&self.selector, &mut selector, SELECTOR_SCALE_XZ, SELECTOR_SCALE_Y, None);
        // Most corners take one limit noise alone, so the other isn't worked out there.
        let (mut wants_low, mut wants_high) = ([false; GRID_LEN], [false; GRID_LEN]);
        limits_wanted(&selector, &mut wants_low, &mut wants_high);
        fill(&self.limit_a, &mut low, LIMIT_SCALE, LIMIT_SCALE, Some(&wants_low));
        fill(&self.limit_b, &mut high, LIMIT_SCALE, LIMIT_SCALE, Some(&wants_high));

        for i in 0..out.len() {
            let mut value = low[i] * LIMIT_WEIGHT;
            let t = blend(selector[i]);
            if t >= 0.0 {
                if t <= 1.0 {
                    value += (high[i] * LIMIT_WEIGHT - value) * t;
                } else {
                    value = high[i] * LIMIT_WEIGHT;
                }
            }
            out[i] = value;
        }
    }
}

/// A sum of old-style octaves, used by the Nether's and End's terrain.
#[derive(Debug, Clone)]
pub struct LegacyOctaves {
    octaves: Vec<Octave>,
    scale: f32,
}

impl LegacyOctaves {
    pub fn new(random: &mut impl Random, count: usize) -> Self {
        let octaves: Vec<_> = (0..count).map(|_| Octave::new(random)).collect();
        let (mut sum, mut a) = (0.0f32, 1.0f32);
        for _ in 0..count {
            sum += 1.0 / a;
            a *= 0.5;
        }
        let scale = if sum != 0.0 { 1.0 / sum } else { 0.0 };
        Self { octaves, scale }
    }

    /// One over the summed weights, which callers multiply samples by.
    pub fn scale(&self) -> f32 {
        self.scale
    }

    /// Adds to a grid `width` corners across, at index `(x * width + z) * height + y`.
    #[inline(always)]
    pub fn add_grid(
        &self,
        out: &mut [f32],
        width: usize,
        height: usize,
        start: [f32; 3],
        scale_xz: f32,
        scale_y: f32,
    ) {
        add_octaves(&self.octaves, out, width, height, start, scale_xz, scale_y, None);
    }

    /// As `add_grid`, for the corners `wanted` alone; the rest of `out` is left unfinished.
    #[inline(always)]
    pub fn add_grid_where(
        &self,
        out: &mut [f32],
        width: usize,
        height: usize,
        start: [f32; 3],
        scale_xz: f32,
        scale_y: f32,
        wanted: &[bool],
    ) {
        add_octaves(&self.octaves, out, width, height, start, scale_xz, scale_y, Some(wanted));
    }

    pub fn sample(&self, x: f32, y: f32, z: f32) -> f32 {
        let (mut value, mut a) = (0.0f32, 1.0f32);
        for octave in &self.octaves {
            value += octave.sample(x * a, y * a, z * a) / a;
            a *= 0.5;
        }
        value
    }
}
