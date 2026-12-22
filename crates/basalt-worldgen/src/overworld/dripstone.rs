//! The dripstone caves' code-registered features: the pointed dripstone, the dripstone cluster
//! and the large dripstone, and the same features with the sulfur caves' and the ice caves'
//! blocks. Written from Helix's overworld/dripstone.go (BDS 1.26.52
//! SpeleothemFeature sub_49C3DD0, SpeleothemClusterFeature sub_49C2D60 and LargeSpeleothemFeature
//! sub_51D0860; in 1.26.60 the cluster is sub_4BC4520 and the large feature sub_53FAB40, set up
//! in sub_4C2EBE0).

use std::sync::Arc;

use super::feature::{Feature, FeatureWorld};
use super::ore::{PI, TABLE_QUARTER, TABLE_RADIAN, table_sin};
use super::{MAX_Y, MIN_Y};
use crate::blocks::Registry;
use crate::rand::Mt;
use crate::structure::convert::{Prop, with_prop};

type Placed = Option<[i32; 3]>;

/// The six neighbours, in BDS's face order.
const FACES: [[i32; 3]; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
/// Dripstone thicknesses by BDS's index (sub_4DE8B70).
const THICKNESS: [&str; 5] = ["tip", "frustum", "middle", "base", "merge"];
const TIP: usize = 0;
const FRUSTUM: usize = 1;
const MIDDLE: usize = 2;
const BASE: usize = 3;
const MERGE: usize = 4;

fn next_bool(r: &mut Mt) -> bool {
    r.next_u32() >> 27 & 1 != 0
}

/// `lo + t * (hi - lo)`, each step rounded to a float.
fn lerp(t: f32, lo: f32, hi: f32) -> f32 {
    t * (hi - lo) + lo
}

/// `lo + n` with n up to `hi - lo`, as BDS draws a range.
fn range(r: &mut Mt, lo: i32, hi: i32) -> i32 {
    if hi >= lo { lo + r.int_n(hi - lo + 1) } else { lo }
}

/// The blocks the features place and grow from.
struct Blocks {
    base: u16,
    tip: u16,
    /// What the base block may replace: dirt, coarse dirt, stone, tuff and deepslate
    /// (xmmword_F60D630).
    replace: Vec<u16>,
    /// The pointed blocks a large dripstone builds over (xmmword_FF122D8).
    tips: Vec<u16>,
    /// What a cluster's pool may border: stone, deepslate and tuff.
    stone: Vec<u16>,
    lava: [u16; 2],
}

/// A column's ceiling above and floor below, each the first wall within the scan.
struct Column {
    ceiling: Option<i32>,
    floor: Option<i32>,
}

impl Blocks {
    fn lava(&self, block: Option<u16>) -> bool {
        block.is_some_and(|block| self.lava.contains(&block))
    }

    fn open(&self, w: &FeatureWorld<'_>, block: Option<u16>) -> bool {
        block.is_some_and(|block| block == w.blocks.air || w.water_material(block))
    }

    /// [`Self::open`] for a spot, where water in the block's liquid layer counts as well.
    fn open_at(&self, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3]) -> bool {
        let block = w.block(x, y, z);
        self.open(w, block) || w.wet_at(x, y, z)
    }

    fn grows(&self, block: Option<u16>) -> bool {
        block.is_some_and(|block| block == self.base || self.replace.contains(&block))
    }

    fn tip_state(&self, w: &FeatureWorld<'_>, up: bool, thickness: usize) -> u16 {
        let registry = w.registry();
        let hanging = with_prop(registry, self.tip, "hanging", Prop::Bool(!up));
        with_prop(registry, hanging, "dripstone_thickness", Prop::Text(THICKNESS[thickness]))
    }

    /// Grows a pointed column of `height` blocks, base first and the tip last, up to the first
    /// block that is neither air nor water (sub_4DE8DA0).
    fn grow(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        up: bool,
        height: i32,
        merge: bool,
    ) {
        let dy = if up { 1 } else { -1 };
        let tip = if merge { MERGE } else { TIP };
        for i in 0..height.max(0) {
            let py = y + dy * i;
            let block = w.block(x, py, z);
            if !self.open_at(w, [x, py, z]) || self.lava(block) {
                return;
            }
            let thickness = match height - i {
                1 => tip,
                2 => FRUSTUM,
                _ if i == 0 => BASE,
                _ => MIDDLE,
            };
            let state = self.tip_state(w, up, thickness);
            w.set(x, py, z, state);
        }
    }

    fn replace_base(&self, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3]) {
        if w.block(x, y, z).is_some_and(|block| self.replace.contains(&block)) {
            w.set(x, y, z, self.base);
        }
    }

    /// Walks along `dy` through at most `range - 1` open blocks: the steps taken, and whether
    /// the block it stopped at is a wall, one it grows from or lava.
    fn walk(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        range: i32,
        dy: i32,
    ) -> (i32, bool) {
        let mut steps = 0;
        while steps < range - 1 {
            if !self.open_at(w, [x, y + dy * (steps + 1), z]) {
                break;
            }
            steps += 1;
        }
        let block = w.block(x, y + dy * (steps + 1), z);
        (steps, self.grows(block) || self.lava(block))
    }

    /// The column through an open block within `range` (sub_D2D3600); `None` if it isn't open.
    fn scan(&self, w: &mut FeatureWorld<'_>, p: [i32; 3], range: i32) -> Option<Column> {
        if !self.open_at(w, p) {
            return None;
        }
        let (up, ceiling) = self.walk(w, p, range, 1);
        let (down, floor) = self.walk(w, p, range, -1);
        Some(Column {
            ceiling: ceiling.then_some(p[1] + up + 1),
            floor: floor.then_some(p[1] - down - 1),
        })
    }
}

/// One pointed dripstone with a patch of dripstone blocks at its root (sub_49C3DD0).
struct Pointed(Arc<Blocks>);

impl Feature for Pointed {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let b = &self.0;
        // It points away from the block it grows from, a coin flip when both do (sub_4DE9050).
        let below = w.block(x, y - 1, z);
        let above = w.block(x, y + 1, z);
        let up = match (b.grows(below), b.grows(above)) {
            (true, true) => next_bool(r),
            (true, false) => true,
            (false, true) => false,
            (false, false) => return None,
        };
        let root = if up { y - 1 } else { y + 1 };
        b.replace_base(w, [x, root, z]);
        for face in FACES {
            if r.float() < 0.3 {
                continue;
            }
            let mut p = [x + face[0], root + face[1], z + face[2]];
            b.replace_base(w, p);
            for _ in 0..2 {
                if next_bool(r) {
                    break;
                }
                let d = FACES[r.int_n(6) as usize];
                p = [p[0] + d[0], p[1] + d[1], p[2] + d[2]];
                b.replace_base(w, p);
            }
        }
        let tall = r.float();
        let next = [x, if up { y + 1 } else { y - 1 }, z];
        let height = if b.open_at(w, next) && tall < 0.2 { 2 } else { 1 };
        b.grow(w, [x, y, z], up, height, false);
        Some([x, root, z])
    }
}

/// A patch of stalactites, stalagmites, base block layers and small pools (sub_4BC4520): a
/// radius of 2 to 7 on each axis, density 0.3 to 0.7 and a scan of 12 blocks. Dripstone is 3 to
/// 5 high, its wetness a gaussian times 0.3 plus 0.1 kept within 0.1 and 1. Sulfur is 1 to 4
/// high and never pools.
struct Cluster {
    blocks: Arc<Blocks>,
    height: [i32; 2],
    pools: bool,
}

impl Cluster {
    /// Lays up to `n + 1` dripstone blocks into a ceiling or floor.
    fn layers(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, dy: i32, n: i32) {
        for k in 0..=n {
            let py = y + dy * k;
            if !w.block(x, py, z).is_some_and(|block| self.blocks.replace.contains(&block)) {
                return;
            }
            w.set(x, py, z, self.blocks.base);
        }
    }

    /// Whether a floor block may become water: no water in or above it, held in by stone,
    /// deepslate, tuff or water on its sides and below (sub_4DE87E0).
    fn pools(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> bool {
        let b = &self.blocks;
        let water = |w: &FeatureWorld<'_>, block: Option<u16>| {
            block.is_some_and(|block| block == w.blocks.water || block == w.blocks.flowing_water)
        };
        let here = w.block(x, y, z);
        if here == Some(b.base) || here == Some(b.tip) || water(w, here) || w.wet_at(x, y, z) {
            return false;
        }
        let above = w.block(x, y + 1, z);
        if water(w, above) || w.wet_at(x, y + 1, z) {
            return false;
        }
        [[0, 0, -1], [1, 0, 0], [0, 0, 1], [-1, 0, 0], [0, -1, 0]].iter().all(|[dx, dy, dz]| {
            let (px, py, pz) = (x + dx, y + dy, z + dz);
            let block = w.block(px, py, pz);
            block.is_some_and(|block| b.stone.contains(&block) || w.water_material(block))
                || w.wet_at(px, py, pz)
        })
    }

    /// The open blocks from a block along `dy`, up to `n`.
    fn open_run(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, dy: i32, n: i32) -> i32 {
        for i in 0..n {
            if !self.blocks.open_at(w, [x, y + i * dy, z]) {
                return i;
            }
        }
        n.max(0)
    }
}

/// The length of a cluster's speleothem `dist` blocks from its centre: a gaussian times 3 plus
/// `bias`, which is gone past 8 blocks, at most `max`.
fn cluster_height(r: &mut Mt, dist: i32, max: i32, bias: f32) -> i32 {
    let t = dist as f32 * 0.125;
    let g = r.gaussian();
    let bias = if 1.0 < t { 0.0 } else { bias };
    let v = g * 3.0 + bias;
    if max as f32 > v { v.max(0.0) as i32 } else { max }
}

impl Feature for Cluster {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let b = &self.blocks;
        if !b.open_at(w, [x, y, z]) {
            return None;
        }
        let height = range(r, self.height[0], self.height[1]);
        let wet = r.gaussian() * 0.3 + 0.1;
        let wet = if self.pools { wet.clamp(0.1, 1.0) } else { 0.0 };
        let density = r.float();
        let xr = range(r, 2, 7);
        let zr = range(r, 2, 7);
        let density = density * (0.7 - 0.3) + 0.3;
        for dx in -xr..=xr {
            for dz in -zr..=zr {
                let k = (xr - dx.abs()).min(zr - dz.abs());
                let v = (f64::from(k as f32) / 3.0) as f32;
                // The column chance rises from 0.1 at the edge to 1 three blocks in.
                let chance = if v < 0.0 {
                    f64::from(0.1f32)
                } else if v <= 1.0 {
                    f64::from(v * 0.9 + 0.1)
                } else {
                    1.0
                };
                let (cx, cz) = (x + dx, z + dz);
                let Some(Column { ceiling, mut floor }) = b.scan(w, [cx, y, cz], 12) else {
                    continue;
                };
                if ceiling.is_none() && floor.is_none() {
                    continue;
                }
                if wet > r.float() && floor.is_some_and(|f| self.pools(w, cx, f, cz)) {
                    let f = floor.expect("just tested");
                    w.set(cx, f, cz, w.blocks.water);
                    floor = Some(f - 1);
                }
                let dist = dx.abs() + dz.abs();
                let mut stalactite = 0;
                let draw = r.double();
                if let Some(c) = ceiling.filter(|_| chance > draw) {
                    let top = w.block(cx, c, cz);
                    if !b.lava(top) {
                        let n = r.int_n(2) + 1;
                        self.layers(w, cx, c, cz, 1, n);
                        let max = floor.map_or(height, |f| height.min(c - f));
                        if r.float() <= density {
                            let half = max as f32 * 0.5;
                            let bias = (0.0 - half) * (dist as f32 * 0.125) + half;
                            stalactite = cluster_height(r, dist, max, bias);
                        }
                    }
                }
                let mut adjust = ceiling.is_some() && floor.is_some();
                let mut stalagmite = 0;
                let draw = r.double();
                let ground = floor.map(|f| w.block(cx, f, cz));
                if let Some(f) = floor.filter(|_| chance > draw && !b.lava(ground.flatten())) {
                    let n = r.int_n(2) + 1;
                    self.layers(w, cx, f, cz, -1, n);
                    if ceiling.is_some() {
                        stalagmite = (stalactite + r.int_n(3) - 1).max(0);
                    } else {
                        adjust = false;
                        if r.float() <= density {
                            let half = height as f32 * 0.5;
                            let bias = (0.0 - half) * (dist as f32 * 0.125) + half;
                            stalagmite = cluster_height(r, dist, height, bias);
                        }
                    }
                }
                if let (true, Some(c), Some(f)) = (adjust, ceiling, floor)
                    && c - stalactite <= stalagmite + f
                {
                    let mut lo = (f + 1).max(c - stalactite);
                    let hi = (stalagmite + f).min(c - 1);
                    if lo <= hi + 1 {
                        lo += r.int_n(hi - lo + 2);
                    }
                    stalagmite = lo - f - 1;
                    stalactite = c - lo;
                }
                // Each column is cut to the open blocks it has before the merge is decided.
                if let Some(c) = ceiling {
                    stalactite = self.open_run(w, cx, c - 1, cz, -1, stalactite);
                }
                if let Some(f) = floor {
                    stalagmite = self.open_run(w, cx, f + 1, cz, 1, stalagmite);
                }
                let spans = |c: i32, f: i32| stalactite + stalagmite == c - f - 1;
                let merge = next_bool(r)
                    && stalactite > 0
                    && stalagmite > 0
                    && matches!((ceiling, floor), (Some(c), Some(f)) if spans(c, f));
                if let Some(c) = ceiling {
                    b.grow(w, [cx, c - 1, cz], false, stalactite, merge);
                }
                if let Some(f) = floor {
                    b.grow(w, [cx, f + 1, cz], true, stalagmite, merge);
                }
            }
        }
        Some([x, y, z])
    }
}

/// One half of a large dripstone.
struct Half {
    x: i32,
    y: i32,
    z: i32,
    up: bool,
    radius: i32,
    blunt: f32,
    scale: f32,
}

/// Leans a large dripstone: blocks move by the wind times their height from the origin.
#[derive(Default)]
struct Wind {
    on: bool,
    y: i32,
    dx: f32,
    dz: f32,
}

impl Wind {
    fn offset(&self, x: i32, y: i32, z: i32) -> [i32; 3] {
        if !self.on {
            return [x, y, z];
        }
        let d = (self.y - y) as f32;
        [x + (self.dx * d) as i32, y, z + (d * self.dz) as i32]
    }
}

/// The height of a large dripstone at a distance from its axis (sub_4DE8AB0).
fn large_height(dist: f32, radius: f32, scale: f32, blunt: f32) -> f64 {
    let x = f64::from((f64::from(blunt.max(dist) / radius) * 0.384) as f32);
    let a = x.powf(4.0 / 3.0) * 0.75;
    let b = x.powf(2.0 / 3.0);
    f64::from(radius) * (((a - b + x.ln() * (-1.0 / 3.0)) * f64::from(scale)).max(0.0) / 0.384)
}

/// A large stalactite and stalagmite pair between a floor and ceiling (sub_53FAB40): a scan of
/// 30, a radius of 3 to 18 up to a third of the cave's height, bluntness 0.3 to 0.9 above and
/// 0.4 to 1.0 below, scale 0.4 to 2.0, and wind up to 0.3 when the radius is at least 4 and both
/// bluntnesses at least 0.6.
struct Large(Arc<Blocks>);

impl Large {
    fn open_or_lava(&self, w: &FeatureWorld<'_>, block: Option<u16>) -> bool {
        self.0.open(w, block) || self.0.lava(block)
    }

    /// Whether the base fits at a spot: solid there and on a ring of the radius around it
    /// (sub_4DE8490), the spot moved by the wind.
    fn fits(
        &self,
        w: &mut FeatureWorld<'_>,
        [x, y, z]: [i32; 3],
        radius: i32,
        wind: &Wind,
    ) -> bool {
        let [x, y, z] = wind.offset(x, y, z);
        let block = w.block(x, y, z);
        if self.open_or_lava(w, block) {
            return false;
        }
        let rf = radius as f32;
        let step = (6.0 / f64::from(rf)) as f32;
        let mut a = 0.0f32;
        loop {
            let i = a * TABLE_RADIAN;
            let qz = z + (table_sin(i) * rf) as i32;
            let qx = x + (table_sin(i + TABLE_QUARTER) * rf) as i32;
            let block = w.block(qx, y, qz);
            if self.open_or_lava(w, block) {
                return false;
            }
            a += step;
            if a >= PI * 2.0 {
                return true;
            }
        }
    }

    /// Moves a half back into the rock until its base fits, halving the radius when it can't
    /// (sub_51D0DE0).
    fn move_back(&self, w: &mut FeatureWorld<'_>, t: &mut Half, wind: &Wind) -> bool {
        if t.radius < 2 {
            return false;
        }
        loop {
            let h = large_height(0.0, t.radius as f32, t.scale, t.blunt.max(0.0)) as i32;
            for j in 0..10.min(h) {
                let py = if t.up { t.y - j } else { t.y + j };
                let block = w.block(t.x, py, t.z);
                if self.0.lava(block) {
                    return false;
                }
                if self.fits(w, [t.x, py, t.z], t.radius, wind) {
                    t.y = py;
                    return true;
                }
            }
            let old = t.radius;
            t.radius /= 2;
            if old <= 3 {
                return false;
            }
        }
    }

    /// Places a half's columns, widest at the base (sub_51D1030).
    fn build(&self, w: &mut FeatureWorld<'_>, t: &Half, wind: &Wind, r: &mut Mt) {
        let b = &self.0;
        let dy = if t.up { 1 } else { -1 };
        let rf = t.radius as f32;
        for dx in -t.radius..=t.radius {
            for dz in -t.radius..=t.radius {
                let dist = f64::from((dx * dx + dz * dz) as f32).sqrt() as f32;
                if !(dist <= rf) {
                    continue;
                }
                let mut h = large_height(dist, rf, t.scale, t.blunt) as f32 as i32;
                if h <= 0 {
                    continue;
                }
                if r.float() < 0.2 {
                    h = ((r.float() * 0.199_999_99 + 0.8) * h as f32) as i32;
                }
                let (cx, cz) = (t.x + dx, t.z + dz);
                let limit = if t.up { w.heightmap(cx, cz) } else { i32::MAX };
                if h <= 0 || limit <= t.y {
                    continue;
                }
                let mut entered = false;
                let mut y = t.y;
                let mut k = 0;
                loop {
                    let [px, py, pz] = wind.offset(cx, y, cz);
                    let block = w.block(px, py, pz);
                    if b.open(w, block)
                        || b.lava(block)
                        || block.is_some_and(|b2| b.tips.contains(&b2))
                    {
                        w.set(px, py, pz, b.base);
                        entered = true;
                    } else if entered {
                        k = h;
                    }
                    k += 1;
                    if k >= h {
                        break;
                    }
                    y += dy;
                    if limit <= y {
                        break;
                    }
                }
            }
        }
    }
}

impl Feature for Large {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let b = &self.0;
        if !b.open_at(w, [x, y, z]) {
            return None;
        }
        let column = b.scan(w, [x, y, z], 30)?;
        let (Some(ceiling), Some(floor)) = (column.ceiling, column.floor) else { return None };
        let h = ceiling - floor - 1;
        if h < 4 {
            return None;
        }
        let max = ((h as f32 * 0.33) as i32).max(3).min(18);
        let radius = 3 + r.int_n(max - 3 + 1);
        let mut top = Half { x, y: ceiling - 1, z, up: false, radius, blunt: 0.0, scale: 0.0 };
        top.blunt = lerp(r.float(), 0.3, 0.9);
        top.scale = lerp(r.float(), 0.4, 2.0);
        let mut bottom = Half { x, y: floor + 1, z, up: true, radius, blunt: 0.0, scale: 0.0 };
        bottom.blunt = lerp(r.float(), 0.4, 1.0);
        bottom.scale = lerp(r.float(), 0.4, 2.0);
        let mut wind = Wind::default();
        if radius >= 4 && top.blunt >= 0.6 && bottom.blunt >= 0.6 {
            let speed = lerp(r.float(), 0.0, 0.3);
            let a = (r.float() * PI + 0.0) * TABLE_RADIAN;
            let (dx, dz) = (table_sin(a + TABLE_QUARTER) * speed, speed * table_sin(a));
            wind = Wind { on: true, y, dx, dz };
        }
        let top_fits = self.move_back(w, &mut top, &wind);
        let bottom_fits = self.move_back(w, &mut bottom, &wind);
        let mut placed = false;
        let reach = |t: &Half| large_height(0.0, t.radius as f32, t.scale, t.blunt) as f32 as i32;
        if top_fits && top.y - reach(&top) > MIN_Y {
            self.build(w, &top, &wind, r);
            placed = true;
        }
        if bottom_fits && bottom.y + reach(&bottom) < MAX_Y {
            self.build(w, &bottom, &wind, r);
            placed = true;
        }
        placed.then_some([x, y, z])
    }
}

/// The features by identifier.
pub fn dripstone_features(registry: &Registry) -> Vec<(String, Arc<dyn Feature>)> {
    let id = |name: &str| registry.default_state(&format!("minecraft:{name}"));
    let blocks = (|| {
        Some(Blocks {
            base: id("dripstone_block")?,
            tip: id("pointed_dripstone")?,
            replace: ["dirt", "coarse_dirt", "stone", "tuff", "deepslate"]
                .iter()
                .map(|name| id(name))
                .collect::<Option<_>>()?,
            tips: ["pointed_dripstone", "sulfur_spike", "icicle"]
                .iter()
                .filter_map(|name| id(name))
                .collect(),
            stone: ["stone", "deepslate", "tuff"]
                .iter()
                .map(|name| id(name))
                .collect::<Option<_>>()?,
            lava: [id("lava")?, id("flowing_lava")?],
        })
    })();
    let Some(blocks) = blocks.map(Arc::new) else { return Vec::new() };
    let cluster = Cluster { blocks: blocks.clone(), height: [3, 5], pools: true };
    let mut out: Vec<(String, Arc<dyn Feature>)> = vec![
        ("minecraft:pointed_dripstone_feature".to_string(), Arc::new(Pointed(blocks.clone()))),
        ("minecraft:dripstone_cluster_feature".to_string(), Arc::new(cluster)),
        ("minecraft:large_dripstone_feature".to_string(), Arc::new(Large(blocks.clone()))),
    ];
    let sulfur = (|| {
        let base = id("sulfur")?;
        Some(Arc::new(Blocks {
            base,
            tip: id("sulfur_spike")?,
            replace: vec![base, id("cinnabar")?],
            tips: blocks.tips.clone(),
            stone: blocks.stone.clone(),
            lava: blocks.lava,
        }))
    })();
    if let Some(sulfur) = sulfur {
        let cluster = Cluster { blocks: sulfur.clone(), height: [1, 4], pools: false };
        out.push(("minecraft:sulfur_spike_feature".to_string(), Arc::new(Pointed(sulfur))));
        out.push(("minecraft:sulfur_spike_cluster_feature".to_string(), Arc::new(cluster)));
    }
    // The large icicle is packed ice all through. BDS 1.26.70 registers the icicle cluster only
    // under its 2026 drop 4 experiment, so a plain world's ice caves have no icicles.
    let ice = (|| {
        let base = id("packed_ice")?;
        Some(Arc::new(Blocks {
            base,
            tip: id("icicle")?,
            replace: vec![id("calcite")?, id("stone")?, id("deepslate")?, base],
            tips: blocks.tips.clone(),
            stone: blocks.stone.clone(),
            lava: blocks.lava,
        }))
    })();
    if let Some(ice) = ice {
        out.push(("minecraft:large_icicle_feature".to_string(), Arc::new(Large(ice))));
    }
    out
}
