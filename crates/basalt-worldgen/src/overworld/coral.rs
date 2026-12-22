//! Coral reefs of warm oceans: a plant, a spire, and a clump or hand, with fans on them.

use std::collections::BTreeMap;
use std::sync::Arc;

use serde_json::Value;

use super::SEA_LEVEL;
use super::feature::{Feature, FeatureWorld};
use crate::blocks::Registry;
use crate::rand::Mt;
use crate::structure::{Mirror, Templates, marker_order, rotate_pos};

type Placed = Option<[i32; 3]>;
type Pos = [i32; 3];

/// Down, up, north, south, west, east.
const STEPS: [Pos; 6] = [[0, -1, 0], [0, 1, 0], [0, 0, -1], [0, 0, 1], [-1, 0, 0], [1, 0, 0]];
const OPPOSITE: [u8; 6] = [1, 0, 3, 2, 5, 4];
/// By facing - 2.
const CLOCKWISE: [u8; 4] = [5, 4, 2, 3];
const COUNTER_CLOCKWISE: [u8; 4] = [4, 5, 3, 2];
const EXCEPT: [[u8; 3]; 4] = [[5, 3, 4], [5, 2, 4], [5, 3, 2], [2, 3, 4]];
/// The `coral_direction` of a wall fan facing away from its block, by facing - 2.
const WALL_FAN_DIRECTION: [usize; 4] = [2, 3, 0, 1];
const OUT_OF_WORLD: u16 = u16::MAX;

fn coin(r: &mut Mt) -> bool {
    r.next_u32() >> 27 & 1 != 0
}

fn add(p: Pos, facing: u8) -> Pos {
    let step = STEPS[usize::from(facing)];
    [p[0] + step[0], p[1] + step[1], p[2] + step[2]]
}

fn up(p: Pos, n: i32) -> Pos {
    [p[0], p[1] + n, p[2]]
}

/// The third arm's direction, from the two sides the first two left.
fn third_arm(a: u8, b: u8, r: &mut Mt) -> u8 {
    let pair = match (1u8 << a) | (1u8 << b) {
        0b10_0100 => [3, 4],
        0b00_1100 => [5, 4],
        0b01_0100 => [3, 5],
        0b10_1000 => [2, 4],
        0b11_0000 => [3, 2],
        _ => [2, 5],
    };
    pair[r.int_n(2) as usize]
}

pub struct Coral {
    /// Tube, brain, bubble, fire and horn, then the dead ones.
    blocks: [u16; 10],
    fans: [[u16; 2]; 5],
    wall_fans: [[u16; 4]; 5],
    stone: u16,
}

impl Coral {
    fn index(&self, block: u16) -> Option<usize> {
        self.blocks.iter().position(|&coral| coral == block)
    }

    fn live(&self, block: u16) -> bool {
        self.index(block).is_some_and(|index| index < 5)
    }
}

struct Build<'c, 'w, 'a> {
    coral: &'c Coral,
    w: &'w mut FeatureWorld<'a>,
    r: &'w mut Mt,
    block: u16,
    color: usize,
    tops: Vec<Pos>,
    sides: Vec<(Pos, u8)>,
}

impl Build<'_, '_, '_> {
    fn at(&mut self, p: Pos) -> u16 {
        self.w.block(p[0], p[1], p[2]).unwrap_or(OUT_OF_WORLD)
    }

    fn water(&mut self, p: Pos) -> bool {
        let block = self.at(p);
        self.w.water_material(block)
    }

    fn solid(&mut self, p: Pos) -> bool {
        let block = self.at(p);
        self.w.solid_material(block)
    }

    /// False only for a coral block of another colour.
    fn can_overwrite(&mut self, p: Pos) -> bool {
        let block = self.at(p);
        self.coral.index(block).is_none_or(|index| index == self.color)
    }

    fn put(&mut self, p: Pos) {
        self.w.set(p[0], p[1], p[2], self.block);
    }

    fn try_put(&mut self, p: Pos) -> bool {
        let fits = self.can_overwrite(p);
        if fits {
            self.put(p);
        }
        fits
    }

    /// Water at the position or right above it.
    fn underwater(&mut self, p: Pos) -> bool {
        self.water(p) || self.water(up(p, 1))
    }

    fn on_solid(&mut self, p: Pos) -> bool {
        if !self.can_overwrite(p) || !self.solid(up(p, -1)) {
            return false;
        }
        self.put(p);
        true
    }

    /// The centre, then rolls for the four sides. A side that can't go ends it.
    fn star(&mut self, p: Pos, chance: f32, offset: i32) {
        if !self.try_put(p) {
            return;
        }
        for (dx, dz) in [(offset, 0), (-offset, 0), (0, offset), (0, -offset)] {
            if self.r.float() < chance && !self.on_solid([p[0] + dx, p[1], p[2] + dz]) {
                return;
            }
        }
    }

    /// The game checks one corner twice and another never, which has to stay.
    fn star_corners(&mut self, p: Pos, chance: f32, offset: i32) {
        for (dx, dz) in [(offset, offset), (-offset, offset), (-offset, offset), (offset, -offset)]
        {
            if self.r.float() < chance && !self.on_solid([p[0] + dx, p[1], p[2] + dz]) {
                return;
            }
        }
    }

    fn plant(&mut self, s: Pos) {
        let radius = self.r.int_n(2) + 1;
        let mut width = 2 * radius + 1;
        for level in 0..=radius {
            if !self.underwater(up(s, level + 1)) || !self.try_put(s) {
                return;
            }
            for k in 1..=width / 2 {
                let p = up(s, level);
                self.star(p, k as f32 * 0.1 + 0.5 - level as f32 * 0.15, level);
                if radius == 2 && level == 0 {
                    self.star_corners(p, 0.25, k);
                }
            }
            width -= 2;
        }
        let top = up(s, radius);
        if !self.underwater(up(top, 1)) {
            return;
        }
        let first = (self.r.int_n(4) + 2) as u8;
        let second = EXCEPT[usize::from(first - 2)][self.r.int_n(3) as usize];
        let third = third_arm(first, second, self.r);
        let directions = [first, second, third];
        if !self.try_put(top) {
            return;
        }
        self.arm(add(top, first), first, false);
        let count = self.r.int_n(2) + 2;
        for i in 1..count.min(3) {
            let p = up(top, i);
            if !self.try_put(p) {
                return;
            }
            let facing = directions[i as usize];
            self.arm(add(p, facing), facing, i == count - 1);
        }
    }

    /// One arm block, which may record a spot for a side fan.
    fn arm_block(&mut self, p: Pos) -> bool {
        if !self.underwater(up(p, 1)) || !self.can_overwrite(p) {
            return false;
        }
        self.put(p);
        let facing = (self.r.next_u32() & 3) as u8 + 2;
        if self.r.float() < 0.4 {
            self.sides.push((p, facing));
        }
        true
    }

    fn arm(&mut self, mut p: Pos, dir: u8, last: bool) {
        let kind = if last { (self.r.next_u32() & 1) as i32 + 1 } else { self.r.int_n(3) };
        match kind {
            0 => {
                for i in 0..2 {
                    let q = up(p, i);
                    if !self.underwater(up(q, 1)) || !self.try_put(q) {
                        return;
                    }
                    p = add(p, dir);
                }
                p = up(p, 1);
                for _ in 0..2 {
                    p = up(p, 1);
                    if !self.arm_block(p) {
                        return;
                    }
                }
                p = add(up(p, 1), OPPOSITE[usize::from(dir)]);
                if !self.underwater(up(p, 1)) || !self.try_put(p) {
                    return;
                }
                if self.r.float() < 0.2 {
                    self.tops.push(up(p, 1));
                }
            }
            1 => {
                for i in 0..2 {
                    if !self.arm_block(up(p, i)) {
                        return;
                    }
                }
                let q = up(add(p, dir), 1);
                for i in 0..3 {
                    if !self.arm_block(up(q, i)) {
                        return;
                    }
                }
                if self.r.float() < 0.2 {
                    self.tops.push(up(q, 3));
                }
            }
            _ => {
                if !self.try_put(p) {
                    return;
                }
                p = add(up(p, 1), dir);
                for i in 0..2 {
                    if !self.arm_block(up(p, i)) {
                        return;
                    }
                }
                let index = usize::from(dir - 2);
                let turn = if coin(self.r) { CLOCKWISE[index] } else { COUNTER_CLOCKWISE[index] };
                let q = up(add(p, turn), 1);
                for i in 0..2 {
                    if !self.arm_block(up(q, i)) {
                        return;
                    }
                }
                if self.r.float() < 0.2 {
                    self.tops.push(up(q, 2));
                }
            }
        }
    }

    fn spire(&mut self, o: Pos) {
        let size = 2 * self.r.int_n(2) + 3;
        let corner = [o[0] - size / 2, o[1], o[2] - size / 2];
        for a in 0..size {
            for c in 0..size {
                if (a == 0 || a == size - 1) && (c == 0 || c == size - 1) {
                    continue;
                }
                let q = [corner[0] + a, o[1], corner[2] + c];
                if self.r.int_n(5) == 0 || !self.solid(up(q, -1)) {
                    continue;
                }
                if !self.try_put(q) {
                    return;
                }
            }
        }
        // The game places the base corner too.
        self.try_put(corner);
        let mut c = up(o, 1);
        if !self.underwater(up(c, 1)) || !self.try_put(c) {
            return;
        }
        for (chance, dx, dz) in [(2, 1, 0), (3, -1, 0), (4, 0, 1), (3, 0, -1)] {
            if self.r.int_n(chance) != 0 && !self.try_put([c[0] + dx, c[1], c[2] + dz]) {
                return;
            }
        }
        c = up(c, 1);
        self.star(c, 0.33, 1);
        c = up(c, 1);
        self.star(c, 0.7, 1);
        c = up(c, 1);
        let count = self.r.int_n(2) + 1;
        for i in 0..count {
            let q = up(c, i);
            if !self.underwater(up(q, 1)) || !self.try_put(q) {
                break;
            }
            let facing = self.r.int_n(4) as u8 + 2;
            if self.r.float() < 0.4 {
                // The game records the column's base, not this block.
                self.sides.push((c, facing));
            }
            if i == count - 1 && self.r.float() < 0.4 {
                self.tops.push(up(c, count));
            }
        }
    }

    fn clump(&mut self, o: Pos) {
        for a in 0..3 {
            for c in 0..3 {
                let q = [o[0] - 1 + a, o[1], o[2] - 1 + c];
                if self.r.int_n(3) == 0 || self.water(up(q, -1)) {
                    continue;
                }
                if !self.try_put(q) {
                    return;
                }
            }
        }
        let c = up(o, 1);
        if !self.underwater(up(c, 1)) || !self.try_put(c) {
            return;
        }
        for (dx, dz) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
            if self.r.int_n(4) == 0 {
                continue;
            }
            let q = [c[0] + dx, c[1], c[2] + dz];
            if self.water(up(q, -1)) {
                continue;
            }
            if !self.try_put(q) {
                return;
            }
            if self.r.float() < 0.2 {
                self.tops.push(up(q, 1));
            }
        }
        if self.underwater(up(c, 2)) {
            if !self.try_put(up(c, 1)) {
                return;
            }
            if self.r.float() < 0.2 {
                self.tops.push(up(c, 2));
            }
        }
        if self.r.float() < 0.25
            && self.underwater(up(c, 3))
            && self.try_put(up(c, 2))
            && self.r.float() < 0.1
        {
            self.tops.push(up(c, 3));
        }
    }

    fn hand(&mut self, o: Pos) {
        let dir = self.r.int_n(4) as u8 + 2;
        let clockwise = CLOCKWISE[usize::from(dir - 2)];
        let counter = OPPOSITE[usize::from(clockwise)];
        let wide = self.r.int_n(2) != 0;
        let height = self.r.int_n(3) + 1;
        if !self.underwater(up(o, height + 2)) {
            return;
        }
        for i in 0..height {
            if !self.try_put(up(o, i)) {
                return;
            }
        }
        let t = up(o, height);
        let (mut a, mut c) = (t, t);
        if wide {
            if coin(self.r) {
                a = add(a, clockwise);
                if !self.try_put(a) {
                    return;
                }
                a = add(a, clockwise);
            } else {
                a = add(a, clockwise);
                c = add(c, counter);
                if !self.try_put(c) {
                    return;
                }
            }
            c = add(c, counter);
        } else {
            a = add(a, clockwise);
            c = add(c, counter);
        }
        if !self.try_put(a) || !self.try_put(c) {
            return;
        }
        let mut fingers = [add(t, dir), add(up(a, 1), dir), add(up(c, 1), dir)];
        for (k, finger) in fingers.iter_mut().enumerate() {
            let mut count = (self.r.next_u32() & 1) as i32 + 2;
            if k != 0 {
                count += 2;
            }
            for _ in 0..count {
                let mut p = *finger;
                if !self.try_put(p) {
                    return;
                }
                if self.r.float() < 0.1 {
                    self.tops.push(up(p, 1));
                }
                if self.r.float() < 0.6 {
                    self.sides.push((p, clockwise));
                }
                if self.r.float() < 0.6 {
                    self.sides.push((p, counter));
                }
                if self.r.float() < 0.25 && self.underwater(up(p, 2)) {
                    p = up(p, 1);
                }
                *finger = add(p, dir);
            }
        }
    }

    /// Fans on the tops, then wall fans on the sides.
    fn finish(mut self) {
        let coral = self.coral;
        for p in std::mem::take(&mut self.tops) {
            if !self.water(p) || self.water(up(p, -1)) || !self.solid(up(p, -1)) {
                continue;
            }
            let fan = self.r.int_n(5) as usize;
            let direction = self.r.int_n(2) as usize;
            self.w.set(p[0], p[1], p[2], coral.fans[fan][direction]);
        }
        for (p, facing) in std::mem::take(&mut self.sides) {
            let base = self.at(p);
            let attached = coral.index(base).is_some() || base == coral.stone;
            let row = EXCEPT[usize::from(facing.clamp(2, 5) - 2)];
            let toward = row[self.r.int_n(3) as usize];
            let target = add(p, toward);
            if !self.water(target) || !attached {
                continue;
            }
            let first = self.r.int_n(2);
            let color = (first + 2 * self.r.int_n(3)).clamp(0, 4) as usize;
            let direction = WALL_FAN_DIRECTION[usize::from(toward - 2)];
            self.w.set(target[0], target[1], target[2], coral.wall_fans[color][direction]);
        }
    }
}

impl Feature for Coral {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let limit = SEA_LEVEL - 4;
        let mut y = y;
        while y < limit && !w.block(x, y, z).is_some_and(|block| w.water_material(block)) {
            y += 1;
        }
        if y >= limit {
            return None;
        }
        let below = w.block(x, y - 1, z)?;
        let at = w.block(x, y, z)?;
        if !w.solid_material(below) || !w.water_material(at) || self.live(below) {
            return None;
        }
        let color = r.int_n(5) as usize;
        let block = self.blocks[color];
        let mut build =
            Build { coral: self, w, r, block, color, tops: Vec::new(), sides: Vec::new() };
        let start = [x, y, z];
        let kind = build.r.int_n(3);
        if kind == 0 {
            build.plant(start);
        }
        if kind <= 1 {
            build.spire(start);
        }
        if build.r.int_n(7) != 0 {
            build.clump(start);
        } else {
            build.hand(start);
        }
        build.finish();
        Some(start)
    }
}

/// A tube or brain wall fan on the side of a coral block or stone, facing water.
struct CoralHang {
    coral: Arc<Coral>,
}

impl Feature for CoralHang {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let limit = SEA_LEVEL - 13;
        let mut py = y;
        while !w.block(x, py, z).is_some_and(|block| w.solid_material(block)) && py > limit {
            py -= 1;
        }
        let base = w.block(x, py, z)?;
        if !w.solid_material(base) || (self.coral.index(base).is_none() && base != self.coral.stone)
        {
            return None;
        }
        let water = |w: &mut FeatureWorld<'_>, facing: u8| {
            let [px, qy, pz] = add([x, py, z], facing);
            w.block(px, qy, pz).is_some_and(|block| w.water_material(block))
        };
        // A pick from the remaining sides that isn't water is swapped to the end and dropped.
        let mut sides = [5u8, 3, 4, 2];
        let mut facing = 2;
        for n in (1..=4).rev() {
            let i = r.int_n(n) as usize;
            if water(w, sides[i]) {
                facing = sides[i];
                break;
            }
            sides.swap(i, n as usize - 1);
        }
        if !water(w, facing) {
            return None;
        }
        let color = usize::from(r.int_n(2) > 0);
        let [px, qy, pz] = add([x, py, z], facing);
        let fan = self.coral.wall_fans[color][WALL_FAN_DIRECTION[usize::from(facing - 2)]];
        w.set(px, qy, pz, fan);
        Some([x, py, z])
    }
}

/// A live coral or coral fan on the floor below a position.
struct SeaAnemone {
    coral: Arc<Coral>,
    plants: [u16; 5],
}

impl Feature for SeaAnemone {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let limit = SEA_LEVEL - 15;
        let mut y = y;
        while y > limit && !w.block(x, y - 1, z).is_some_and(|block| w.solid_material(block)) {
            y -= 1;
        }
        let at = w.block(x, y, z)?;
        let held = w.block(x, y - 1, z).is_some_and(|block| w.solid_material(block));
        if !w.water_material(at) || !held || y <= limit {
            return None;
        }
        if r.int_n(4) != 0 {
            w.set(x, y, z, self.plants[r.int_n(5) as usize]);
        } else {
            let fan = r.int_n(5) as usize;
            w.set(x, y, z, self.coral.fans[fan][r.int_n(2) as usize]);
        }
        Some([x, y, z])
    }
}

/// Coral's blocks, and the five live coral plants.
fn coral_blocks(registry: &Registry) -> Option<(Arc<Coral>, [u16; 5])> {
    const COLORS: [&str; 5] = ["tube", "brain", "bubble", "fire", "horn"];
    let id = |name: String| registry.default_state(&format!("minecraft:{name}"));
    let state = |name: String, key: &str, value: usize| {
        let states = BTreeMap::from([(key.to_string(), Value::from(value))]);
        registry.lookup(&format!("minecraft:{name}"), &states)
    };
    let mut coral = Coral {
        blocks: [0; 10],
        fans: [[0; 2]; 5],
        wall_fans: [[0; 4]; 5],
        stone: id("stone".to_string())?,
    };
    for (i, color) in COLORS.into_iter().enumerate() {
        coral.blocks[i] = id(format!("{color}_coral_block"))?;
        coral.blocks[i + 5] = id(format!("dead_{color}_coral_block"))?;
        for d in 0..2 {
            coral.fans[i][d] = state(format!("{color}_coral_fan"), "coral_fan_direction", d)?;
        }
        for d in 0..4 {
            coral.wall_fans[i][d] = state(format!("{color}_coral_wall_fan"), "coral_direction", d)?;
        }
    }
    let mut plants = [0; 5];
    for (plant, color) in plants.iter_mut().zip(COLORS) {
        *plant = id(format!("{color}_coral"))?;
    }
    Some((Arc::new(coral), plants))
}

/// The features this file provides, by identifier.
pub fn coral_features(registry: &Registry) -> Vec<(String, Arc<dyn Feature>)> {
    let Some((coral, plants)) = coral_blocks(registry) else { return Vec::new() };
    vec![
        ("minecraft:coral_feature".to_string(), coral.clone() as Arc<dyn Feature>),
        ("minecraft:coral_hang_feature".to_string(), Arc::new(CoralHang { coral: coral.clone() })),
        ("minecraft:sea_anemone_feature".to_string(), Arc::new(SeaAnemone { coral, plants })),
    ]
}

/// The column each crust is tested on from the feature's position, and from there the
/// template's corner, by crust and turn (BDS's dword_1491D54..qword_1491DF0, read by Helix).
const CRUST_PROBE: [[[i32; 2]; 4]; 5] = [
    [[6, 6], [-7, 6], [-7, -7], [6, -7]],
    [[6, 6], [-6, 6], [-7, -7], [6, -7]],
    [[4, 4], [-4, 4], [-4, -4], [4, -4]],
    [[4, 4], [-4, 4], [-4, -4], [4, -4]],
    [[3, 6], [-7, 3], [-2, -7], [7, -3]],
];
const CRUST_ORIGIN: [[[i32; 2]; 4]; 5] = [
    [[-6, -6], [7, -6], [7, 7], [-6, 7]],
    [[-6, -6], [6, -6], [7, 7], [-6, 7]],
    [[-4, -4], [4, -4], [4, 4], [-4, 4]],
    [[-4, -4], [4, -4], [4, 4], [-4, 4]],
    [[-3, -6], [7, -3], [2, 7], [-7, 3]],
];
/// An outcropping's corner from the probe column, by outcropping and turn.
const OUTCROP_OFFSET: [[[i32; 3]; 4]; 6] = [
    [[-5, 0, -2], [3, 0, -5], [5, 0, 2], [-2, 0, 5]],
    [[-7, -2, -3], [3, -2, -6], [6, -2, 3], [-2, -2, 5]],
    [[-4, 0, -3], [3, 0, -4], [4, 0, 3], [-3, 0, 4]],
    [[-3, 0, -3], [3, 0, -3], [3, 0, 3], [-3, 0, 3]],
    [[-2, 0, -2], [2, 0, -2], [2, 0, 2], [-2, 0, 2]],
    [[-5, 0, -5], [6, 0, -6], [5, 0, 5], [-5, 0, 5]],
];

/// The dead coral crusts and outcroppings of warm oceans, laid from the coralcrust templates,
/// with live coral grown on their data markers (CoralCrustFeature, written from Helix's
/// coralcrust.go).
struct CoralCrust {
    coral: Arc<Coral>,
    templates: Arc<Templates>,
    /// The crusts, then the outcroppings, each with the dead coral its coral_block turns into.
    crusts: Vec<(String, u16)>,
}

impl CoralCrust {
    fn new(coral: Arc<Coral>, templates: Arc<Templates>) -> Self {
        let names = (1..=5)
            .map(|i| format!("coralcrust/crust{i}"))
            .chain((1..=6).map(|i| format!("coralcrust/outcropping{i}")));
        // BDS turns a template's coral_block into a dead coral of a colour drawn once per
        // template load from a random seeded with the time, so runs disagree (seed 12345's crust
        // at chunk -313 -317 is dead brain coral in one BDS 1.26.60 run, dead horn in another);
        // here the colour comes from the template's name.
        let crusts = names
            .map(|name| {
                let hash = name
                    .bytes()
                    .fold(2_166_136_261u32, |h, b| (h ^ u32::from(b)).wrapping_mul(16_777_619));
                let dead = coral.blocks[5 + (Mt::new(hash).next_u32() >> 1) as usize % 5];
                (name, dead)
            })
            .collect();
        Self { coral, templates, crusts }
    }

    /// Places a template the way BDS's legacy templates go in, skipping structure blocks and
    /// jigsaws, then grows coral on its markers in the order BDS keeps them.
    fn template(&self, w: &mut FeatureWorld<'_>, index: usize, at: Pos, rotation: u8, r: &mut Mt) {
        let (name, dead) = &self.crusts[index];
        let Some(prepared) = self.templates.get(name) else { return };
        let states = self.templates.states(&prepared, rotation, Mirror::None);
        let template = &prepared.template;
        let mut markers = Vec::new();
        for block in &template.blocks {
            let p = rotate_pos(block.pos, rotation);
            let p = [at[0] + p[0], at[1] + p[1], at[2] + p[2]];
            match template.palette[block.state].name.as_str() {
                "minecraft:structure_block" => markers.push((block.pos, p)),
                "minecraft:jigsaw" | "minecraft:structure_void" => {}
                "minecraft:coral_block" => w.set(p[0], p[1], p[2], *dead),
                _ => {
                    if let Some(converted) = states[block.state] {
                        w.set(p[0], p[1], p[2], converted.id);
                    }
                }
            }
        }
        let order = marker_order(markers.iter().map(|m| m.0).collect());
        let markers: Vec<Pos> = order.into_iter().map(|i| markers[i].1).collect();
        self.grow(w, &markers, r);
    }

    /// Live coral of one colour on each marker over solid ground: short arms or a small cross,
    /// then fans on top and wall fans on the sides.
    fn grow(&self, w: &mut FeatureWorld<'_>, markers: &[Pos], r: &mut Mt) {
        let color = r.int_n(5) as usize;
        let block = self.coral.blocks[color];
        let mut b =
            Build { coral: &self.coral, w, r, block, color, tops: Vec::new(), sides: Vec::new() };
        for &marker in markers {
            let mut p = marker;
            if !b.solid(up(p, -1)) {
                continue;
            }
            if b.solid(p) {
                p = up(p, 1);
            }
            if b.r.int_n(4) != 0 {
                let n = b.r.int_n(3);
                if !b.water(p) {
                    continue;
                }
                b.put(p);
                let mut axis = b.r.int_n(2);
                for _ in 0..=n {
                    // The arm steps one way and records the other as its side (BDS's own).
                    let (step, facing) = if axis != 0 {
                        if b.r.int_n(2) != 0 { (3, 2) } else { (2, 3) }
                    } else if b.r.int_n(2) != 0 {
                        (4, 5)
                    } else {
                        (5, 4)
                    };
                    p = add(p, step);
                    let at = b.at(p);
                    if !b.underwater(p) || b.coral.index(at).is_some() {
                        break;
                    }
                    b.put(p);
                    if b.r.int_n(4) == 0 {
                        b.tops.push(up(p, 1));
                    }
                    for k in [2, 2, 3] {
                        if b.r.int_n(k) == 0 {
                            b.sides.push((p, facing));
                        }
                    }
                    axis ^= 1;
                }
                continue;
            }
            if !b.underwater(p) {
                continue;
            }
            for facing in [5, 2, 4, 3] {
                let q = add(p, facing);
                let at = b.at(q);
                if b.coral.index(at).is_none() {
                    b.put(q);
                }
            }
            b.put(p);
            b.put(up(p, 1));
            if b.r.int_n(4) == 0 {
                b.tops.push(up(p, 2));
            }
        }
        b.finish();
    }
}

impl Feature for CoralCrust {
    fn place(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, r: &mut Mt) -> Placed {
        let (crust, rotation) = (r.int_n(5) as usize, r.int_n(4) as usize);
        let probe = CRUST_PROBE[crust][rotation];
        let mut p = [x + probe[0], y, z + probe[1]];
        let limit = SEA_LEVEL - 9;
        while p[1] < limit && !w.block(p[0], p[1], p[2]).is_some_and(|b| w.water_material(b)) {
            p[1] += 1;
        }
        if p[1] >= limit {
            return None;
        }
        let below = w.block(p[0], p[1] - 1, p[2]).unwrap_or(OUT_OF_WORLD);
        let at = w.block(p[0], p[1], p[2]).unwrap_or(OUT_OF_WORLD);
        if !w.solid_material(below) || !w.water_material(at) || self.coral.live(below) {
            return None;
        }
        let origin = CRUST_ORIGIN[crust][rotation];
        let mut crusts = vec![(crust, rotation, [p[0] + origin[0], p[1], p[2] + origin[1]])];
        if r.int_n(4) != 0 {
            for _ in 0..r.int_n(5) + 4 {
                let (c, turn) = (r.int_n(5) as usize, r.int_n(4) as usize);
                let mut dx = r.int_n(9) + 3;
                if r.int_n(2) == 0 {
                    dx = -dx;
                }
                let mut dz = r.int_n(9) + 3;
                if r.int_n(2) == 0 {
                    dz = -dz;
                }
                let probe = CRUST_PROBE[c][turn];
                let q = [p[0] + dx + probe[0], p[1] - 1, p[2] + dz + probe[1]];
                if w.block(q[0], q[1], q[2]).is_some_and(|b| w.solid_material(b)) {
                    let origin = CRUST_ORIGIN[c][turn];
                    crusts.push((c, turn, [q[0] + origin[0], p[1], q[2] + origin[1]]));
                }
            }
            if crusts.len() > 1 {
                for (c, turn, at) in crusts {
                    self.template(w, c, at, turn as u8, r);
                }
                return Some(p);
            }
        }
        // One crust alone, or a quarter of the time from the start: an outcropping in the first
        // crust's turn instead.
        let outcrop = r.int_n(6) as usize;
        let offset = OUTCROP_OFFSET[outcrop][rotation];
        let at = [p[0] + offset[0], p[1] + offset[1], p[2] + offset[2]];
        self.template(w, 5 + outcrop, at, rotation as u8, r);
        Some(p)
    }
}

/// The coral crust feature, which lays templates.
pub fn coral_crust(registry: &Registry, templates: &Arc<Templates>) -> Option<Arc<dyn Feature>> {
    let (coral, _) = coral_blocks(registry)?;
    Some(Arc::new(CoralCrust::new(coral, templates.clone())))
}
