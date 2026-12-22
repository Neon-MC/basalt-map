//! Terrain adjustments around structure pieces, written from Helix's
//! overworld/terrain_adjust.go (BDS 1.26.52 FeatureTerrainAdjustments). The terrain fill
//! (sub_5188B10) adds them to each block's density after the noodle caves and before the
//! aquifer (sub_D1EE730): ancient city pieces carve a cave above their ground and fill below
//! it, village and beard_thin pieces get a beard of ground under them, buried pieces grow the
//! terrain up to 6 blocks around them where it isn't solid, and encapsulated ones (trial
//! chambers) wrap themselves in ground with a beard at every jigsaw junction.

use std::sync::OnceLock;

use crate::structure::BlockBox;

/// BDS's 24 x 24 x 24 beard kernel (sub_D1EC2F0), indexed `(y + 12) + 24 (x + 12) +
/// 576 (z + 12)`, computed in `f32` as BDS does, with the fast inverse square root.
fn kernel() -> &'static [f32] {
    static KERNEL: OnceLock<Vec<f32>> = OnceLock::new();
    KERNEL.get_or_init(|| {
        let mut k = vec![0.0f32; 24 * 24 * 24];
        let e = 2.718_281_7f32;
        for z in 0..24i32 {
            for x in 0..24i32 {
                let r2 = (z - 12) * (z - 12) + (x - 12) * (x - 12);
                let r16 = r2 as f32 * 0.0625;
                let r1 = r2 as f32 * 0.5;
                for y in 0..24i32 {
                    let fy = (f64::from(y - 12) + 0.5) as f32;
                    let y2 = fy * fy;
                    let ex = f64::from(e).powf(f64::from(-(y2 * 0.0625 + r16))) as f32;
                    let h = y2 * 0.5 + r1;
                    let g = f32::from_bits(0x5F37_59DFu32.wrapping_sub(h.to_bits() >> 1));
                    let inv = (1.5 - h * 0.5 * g * g) * g;
                    k[(y + 24 * x + 576 * z) as usize] = -fy * inv * 0.5 * ex;
                }
            }
        }
        k
    })
}

/// The kernel at an offset, 0 outside -12 to 11 on any axis.
fn kernel_at(dx: i32, dy: i32, dz: i32) -> f32 {
    if !(-12..=11).contains(&dx) || !(-12..=11).contains(&dy) || !(-12..=11).contains(&dz) {
        return 0.0;
    }
    kernel()[(dy + 24 * dx + 576 * dz + 7212) as usize]
}

/// A city piece's beard and shaver (setBeardAndShaver, sub_D1EDCA0, with 1.0 and 5.0): its box
/// widened by 2, its ground, and a sphere around its middle.
#[derive(Debug, Clone, Copy)]
pub(super) struct Shaver {
    min: [i32; 3],
    max: [i32; 3],
    ground: i32,
    cx: i32,
    cz: i32,
    radius: f32,
}

impl Shaver {
    pub(super) fn new(b: BlockBox, ground: i32) -> Self {
        let (w, d) = (b.max[0] - b.min[0] + 5, b.max[2] - b.min[2] + 5);
        Self {
            min: [b.min[0] - 2, b.min[1], b.min[2] - 2],
            max: [b.max[0] + 2, b.max[1], b.max[2] + 2],
            ground: b.min[1] + ground,
            cx: w / 2 + b.min[0] - 2,
            cz: d / 2 + b.min[2] - 2,
            radius: (d as f32 * 0.5).max(w as f32 * 0.5),
        }
    }
}

/// A beard (sub_D1ED140): a piece's columns and its ground level.
#[derive(Debug, Clone, Copy)]
pub(super) struct Beard {
    pub(super) min: [i32; 2],
    pub(super) max: [i32; 2],
    pub(super) ground: i32,
}

impl Beard {
    /// A rigid village piece's: its box widened by 2.
    pub(super) fn widened(b: BlockBox, ground: i32) -> Self {
        Self {
            min: [b.min[0] - 2, b.min[2] - 2],
            max: [b.max[0] + 2, b.max[2] + 2],
            ground: b.min[1] + ground,
        }
    }
}

/// Whether a piece's box reaches a chunk within 12 blocks, where BDS registers its adjustment
/// (sub_D1EC770).
pub(super) fn registers(b: &BlockBox, chunk_x: i32, chunk_z: i32) -> bool {
    (b.min[0] - 12) >> 4 <= chunk_x
        && chunk_x <= (b.max[0] + 12) >> 4
        && (b.min[2] - 12) >> 4 <= chunk_z
        && chunk_z <= (b.max[2] + 12) >> 4
}

/// Everything registered in one chunk, in the order BDS adds it.
#[derive(Debug, Clone, Default)]
pub struct Adjustments {
    pub(super) shavers: Vec<Shaver>,
    pub(super) beards: Vec<Beard>,
    pub(super) bury: Vec<BlockBox>,
    /// The piece boxes of encapsulated structures (trial chambers).
    pub(super) capsules: Vec<BlockBox>,
    /// Their jigsaw junctions: x, the ground's y, z.
    pub(super) junctions: Vec<[i32; 3]>,
}

impl Adjustments {
    pub fn is_empty(&self) -> bool {
        self.shavers.is_empty()
            && self.beards.is_empty()
            && self.bury.is_empty()
            && self.capsules.is_empty()
            && self.junctions.is_empty()
    }

    /// Keeps in `out` the adjustments that can change a block of a box of blocks (inclusive),
    /// in their order: the others add nothing there, as `adjust` and `bury_at` pass them by.
    pub fn near(&self, low: [i32; 3], high: [i32; 3], out: &mut Self) {
        // The least distance from the box to a span along an axis.
        let apart = |axis: usize, min: i32, max: i32| (min - high[axis]).max(low[axis] - max).max(0);
        out.shavers.clear();
        out.shavers.extend(
            (self.shavers.iter()).filter(|b| apart(0, b.min[0], b.max[0]) <= 11 && apart(2, b.min[2], b.max[2]) <= 11),
        );
        out.beards.clear();
        out.beards.extend(self.beards.iter().filter(|b| {
            apart(0, b.min[0], b.max[0]) <= 11
                && apart(2, b.min[1], b.max[1]) <= 11
                && low[1] - b.ground <= 11
                && high[1] - b.ground >= -12
        }));
        out.bury.clear();
        out.bury.extend(self.bury.iter().filter(|b| {
            apart(0, b.min[0], b.max[0]) <= 6
                && apart(2, b.min[2], b.max[2]) <= 6
                && apart(1, b.min[1], b.max[1]) < 14
        }));
        out.capsules.clear();
        out.capsules.extend(
            (self.capsules.iter())
                .filter(|b| (0..3).all(|axis| apart(axis, b.min[axis], b.max[axis]) < 12)),
        );
        out.junctions.clear();
        out.junctions.extend(
            (self.junctions.iter())
                .filter(|j| (0..3).all(|axis| low[axis] - j[axis] <= 11 && high[axis] - j[axis] >= -12)),
        );
    }

    /// The density at a block once the adjustments are added to `d`.
    pub fn density(&self, [x, y, z]: [i32; 3], d: f32) -> f32 {
        // Encapsulation is summed in doubles and goes in first.
        let mut d = d;
        if !self.capsules.is_empty() || !self.junctions.is_empty() {
            d = (f64::from(d) + self.encapsulation(x, y, z)) as f32;
        }
        let mut s = 0.0;
        if !self.shavers.is_empty() || !self.beards.is_empty() {
            s = self.adjust(x, y, z);
        }
        // Bury fills only where the terrain isn't solid so far.
        if !self.bury.is_empty() && !(d + s > 0.0) {
            s += bury_at(&self.bury, x, y, z);
        }
        s + d
    }

    /// What encapsulation adds at a block: every piece wraps itself in ground that fades out
    /// over 12 blocks, 0.8 of `1 - d / 6` with `d` the distance to its box halved, and every
    /// junction adds 0.4 of a beard at its ground, solid below and carved above.
    fn encapsulation(&self, x: i32, y: i32, z: i32) -> f64 {
        let mut wrap = 0.0f64;
        for b in &self.capsules {
            let apart = |axis: usize, p: i32| (b.min[axis] - p).max(p - b.max[axis]).max(0);
            let (dx, dy, dz) = (apart(0, x), apart(1, y), apart(2, z));
            if dx >= 12 || dy >= 12 || dz >= 12 {
                continue;
            }
            let [hx, hy, hz] = [dx, dy, dz].map(|d| f64::from(d) * 0.5);
            let fade = 1.0 - (hy * hy + hz * hz + hx * hx).sqrt() * (1.0 / 6.0);
            wrap += f64::from(fade.max(0.0) as f32) * 0.8;
        }
        let mut beards = 0.0f64;
        for j in &self.junctions {
            beards += f64::from(kernel_at(x - j[0], y - j[1], z - j[2])) * 0.4;
        }
        wrap + beards
    }

    /// The beards and shavers, then the beards (the first two loops of sub_D1EE730).
    fn adjust(&self, x: i32, y: i32, z: i32) -> f32 {
        let mut sum = 0.0f32;
        for b in &self.shavers {
            let dx = (x - b.max[0]).max(b.min[0] - x).max(0);
            let dz = (z - b.max[2]).max(b.min[2] - z).max(0);
            if dx > 11 || dz > 11 {
                continue;
            }
            let mut cy = if y > b.ground { y } else { b.ground };
            if y > b.max[1] {
                cy = b.max[1];
            }
            let dy = y - cy;
            let k = kernel_at(dx, dy, dz);
            if k == 0.0 {
                continue;
            }
            let (fx, fy, fz) = ((x - b.cx) as f32, dy as f32, (z - b.cz) as f32);
            let dist = f64::from(fz * fz + (fx * fx + fy * fy)).sqrt() as f32;
            let r = if y > b.ground { b.radius + 5.0 } else { b.radius + 1.0 };
            let w = if r > 0.0 && dist <= r { 1.5 - dist / r } else { 0.0 };
            sum += k * w;
        }
        for b in &self.beards {
            let dx = (b.min[0] - x).max(x - b.max[0]).max(0);
            let dz = (b.min[1] - z).max(z - b.max[1]).max(0);
            sum += kernel_at(dx, y - b.ground, dz) * 0.8;
        }
        sum
    }
}

/// The bury density at a block: 1 - d / 6 for each box within 6 blocks, `d` the whole distance
/// to the box with y halved (sub_D1EE730).
fn bury_at(boxes: &[BlockBox], x: i32, y: i32, z: i32) -> f32 {
    let mut sum = 0.0f32;
    for b in boxes {
        let cy = y.max(b.min[1]).min(b.max[1]);
        let dx = (b.min[0] - x).max(x - b.max[0]).max(0);
        let dz = (b.min[2] - z).max(z - b.max[2]).max(0);
        let dy = ((y - cy) as f32 * 0.5) as i32;
        if dx > 6 || dz > 6 || !(-6..=6).contains(&dy) {
            continue;
        }
        let dist = f64::from(dy * dy + dx * dx + dz * dz).sqrt() as i32 as f32;
        let f = dist / 6.0;
        if f <= 1.0 {
            sum += 1.0 - f.max(0.0);
        }
    }
    sum
}
