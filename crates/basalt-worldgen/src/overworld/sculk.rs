//! Sculk patches, written from Helix's overworld/sculk.go (BDS 1.26.52 SculkPatchFeature,
//! place sub_D302240, with the world-generation SculkSpreader, sub_CF48190 to sub_CF493C0).
//! Faces are numbered as BDS numbers them: 0 down, 1 up, 2 north, 3 south, 4 west, 5 east.

use serde_json::Value;

use super::feature::{Feature, FeatureWorld};
use super::features::{FACE_STEPS, Matcher};
use crate::blocks::{BlockSet, Flag, Registry};
use crate::rand::Mt;
use crate::structure::convert::{Prop, with_prop};

const OPPOSITE: [usize; 6] = [1, 0, 3, 2, 5, 4];
/// Each face's bit in multi_face_direction_bits.
const FACE_BITS: [u8; 6] = [1, 2, 16, 4, 8, 32];
/// The face order BDS walks when it spreads a multiface block from every face or removes faces.
const SPREAD_ORDER: [usize; 6] = [1, 0, 2, 3, 4, 5];
/// The 18 non-corner neighbours in BDS's order (qword_1C7B808) before shuffling.
const NEIGHBOURS: [[i32; 3]; 18] = [
    [-1, -1, 0],
    [0, -1, -1],
    [0, -1, 0],
    [0, -1, 1],
    [1, -1, 0],
    [-1, 0, -1],
    [-1, 0, 0],
    [-1, 0, 1],
    [0, 0, -1],
    [0, 0, 1],
    [1, 0, -1],
    [1, 0, 0],
    [1, 0, 1],
    [-1, 1, 0],
    [0, 1, -1],
    [0, 1, 0],
    [0, 1, 1],
    [1, 1, 0],
];
/// sub_CF48280's list: the blocks the world-generation spreader turns to sculk. BDS tests the
/// block pointer, so only each one's default state counts.
const REPLACEABLE: [&str; 58] = [
    "stone",
    "granite",
    "diorite",
    "andesite",
    "tuff",
    "deepslate",
    "grass_block",
    "podzol",
    "dirt",
    "coarse_dirt",
    "mycelium",
    "dirt_with_roots",
    "moss_block",
    "pale_moss_block",
    "hardened_clay",
    "white_terracotta",
    "orange_terracotta",
    "magenta_terracotta",
    "light_blue_terracotta",
    "yellow_terracotta",
    "lime_terracotta",
    "pink_terracotta",
    "gray_terracotta",
    "light_gray_terracotta",
    "cyan_terracotta",
    "purple_terracotta",
    "blue_terracotta",
    "brown_terracotta",
    "green_terracotta",
    "red_terracotta",
    "black_terracotta",
    "crimson_nylium",
    "warped_nylium",
    "netherrack",
    "basalt",
    "blackstone",
    "sand",
    "red_sand",
    "gravel",
    "soul_sand",
    "soul_soil",
    "calcite",
    "smooth_basalt",
    "clay",
    "dripstone_block",
    "end_stone",
    "sandstone",
    "red_sandstone",
    "mud",
    "muddy_mangrove_roots",
    "deepslate_bricks",
    "deepslate_tiles",
    "cobbled_deepslate",
    "cracked_deepslate_bricks",
    "cracked_deepslate_tiles",
    "polished_deepslate",
    "sulfur",
    "cinnabar",
];

/// Direction::allShuffled (sub_B4AAAA0): five raw draws insert faces 1 to 5.
fn shuffled_faces(random: &mut Mt) -> [usize; 6] {
    let mut a = [1, 0, 2, 3, 4, 5];
    if random.next_u32() & 1 == 0 {
        (a[0], a[1]) = (0, 1);
    }
    for i in 2..6u32 {
        let j = if i == 3 { random.next_u32() & 3 } else { random.next_u32() % (i + 1) };
        if j != i {
            a[i as usize] = a[j as usize];
            a[j as usize] = i as usize;
        }
    }
    a
}

/// A multiface block such as the sculk vein: its state for each set of face bits, and the bits
/// of each state.
struct Vein {
    states: [u16; 64],
    /// The bits of each state from the lowest, `NONE` for the states between that aren't one.
    bits: Vec<u8>,
    lowest: u16,
}

const NONE: u8 = u8::MAX;

impl Vein {
    fn new(registry: &Registry, name: &str) -> Option<Self> {
        let default = registry.default_state(name)?;
        let mut states = [default; 64];
        for (i, state) in states.iter_mut().enumerate() {
            let id = with_prop(registry, default, "multi_face_direction_bits", Prop::Int(i as i32));
            if id != default || i == 0 {
                *state = id;
            }
        }
        let lowest = *states.iter().min().expect("64 states");
        let highest = *states.iter().max().expect("64 states");
        let mut bits = vec![NONE; usize::from(highest - lowest) + 1];
        for (i, &state) in states.iter().enumerate() {
            bits[usize::from(state - lowest)] = i as u8;
        }
        Some(Self { states, bits, lowest })
    }

    fn bits(&self, block: u16) -> Option<u8> {
        let bits = *self.bits.get(usize::from(block.checked_sub(self.lowest)?))?;
        (bits != NONE).then_some(bits)
    }

    fn is(&self, block: u16) -> bool {
        self.bits(block).is_some()
    }

    fn has_face(&self, block: u16, face: usize) -> bool {
        self.bits(block).is_some_and(|bits| bits & FACE_BITS[face] != 0)
    }

    /// MultifaceBlock::getStateForPlacement (sub_CF65FE0): `current` with `face` added when the
    /// block on that face can hold it.
    fn placement(&self, w: &mut FeatureWorld<'_>, current: u16, pos: [i32; 3], face: usize) -> u16 {
        let mut bits = 0;
        if let Some(b) = self.bits(current) {
            if b & FACE_BITS[face] != 0 {
                return current;
            }
            bits = b;
        }
        let next = at(w, step(pos, face));
        if !w.sturdy(next) {
            return current;
        }
        self.states[usize::from(bits | FACE_BITS[face])]
    }

    fn spread_to(&self, w: &mut FeatureWorld<'_>, s: Spread) -> bool {
        let current = at(w, s.pos);
        let state = self.placement(w, current, s.pos, s.face);
        if state == current {
            return false;
        }
        w.set(s.pos[0], s.pos[1], s.pos[2], state);
        true
    }
}

/// Cursor faces: a vein's direction bits, or one of these.
const FACES_NONE: i32 = -1;
const FACES_SCULK: i32 = -2;

/// A SculkChargeCursor: where it is, its charge, the ticks until it moves, its decay delay and
/// the faces of the vein it's on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Cursor {
    pub pos: [i32; 3],
    pub charge: i32,
    pub update: i32,
    pub decay: i32,
    pub faces: i32,
}

impl Cursor {
    /// A cursor as SculkSpreader::addCursors (0xD51A140) makes one.
    pub fn new(pos: [i32; 3], charge: i32) -> Self {
        Self { pos, charge, update: 0, decay: 1, faces: FACES_NONE }
    }
}

/// A SculkSpreader's numbers: whether it's world generation's, the charge a growth costs, the
/// radius about its origin without growths, and its two decay rates.
#[derive(Clone, Copy)]
pub struct Spreading {
    worldgen: bool,
    growth_cost: i32,
    no_growth_radius: i32,
    decay_rate: i32,
    add_decay: i32,
}

/// World generation's spreader (sub_CF48190(1, 50, 1, 5, 10)).
pub const WORLDGEN: Spreading =
    Spreading { worldgen: true, growth_cost: 50, no_growth_radius: 1, decay_rate: 5, add_decay: 10 };
/// A sculk catalyst's (SculkSpreader's constructor, 0xD517160, from the table at 0x13E3DA0).
pub const CATALYST: Spreading =
    Spreading { worldgen: false, growth_cost: 10, no_growth_radius: 4, decay_rate: 10, add_decay: 5 };

/// What a catalyst's spreading shows (updateCursors, 0xD51A240): the spread sound (sound event
/// 379) where veins spread, a growth's sound at its cursor (381 a sensor, 382 a shrieker, from
/// SculkBlockBehavior's attemptUseCharge, 0xD5121C0), a cursor's charge (level event 2037, with
/// its faces), and a cursor spent (level event 2038).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Event {
    Spread([i32; 3]),
    Grew { pos: [i32; 3], shrieker: bool },
    Charge { pos: [i32; 3], charge: i32, faces: i32 },
    Pop([i32; 3]),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Plain,
    Vein,
    Sculk,
}

pub struct SculkPatch {
    sculk: u16,
    catalyst: u16,
    sensor: u16,
    shrieker: u16,
    summoning_shrieker: u16,
    /// Every state of a sculk sensor or shrieker, which growths_near counts.
    growths: BlockSet,
    moving_block: u16,
    vein: Vein,
    replaceable: BlockSet,
    on: Matcher,
    central: Option<u16>,
    central_chance: f32,
    cursors: i32,
    charge: i32,
    attempts: i32,
    growth_rounds: i32,
    spread_rounds: i32,
    extra: (i32, i32),
}

/// Where a multiface block spreads to and the face it takes.
#[derive(Clone, Copy)]
struct Spread {
    pos: [i32; 3],
    face: usize,
}

fn step(pos: [i32; 3], face: usize) -> [i32; 3] {
    let s = FACE_STEPS[face];
    [pos[0] + s[0], pos[1] + s[1], pos[2] + s[2]]
}

/// The block at a position; outside the world's height BDS reads the first state.
fn at(w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3]) -> u16 {
    w.block(x, y, z).unwrap_or(0)
}

impl SculkPatch {
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let id = |name: &str| registry.default_state(&format!("minecraft:{name}"));
        let int = |key: &str| raw.get(key).and_then(Value::as_i64).unwrap_or(0) as i32;
        let shrieker = id("sculk_shrieker").unwrap_or(0);
        let extra = match raw.get("extra_growth_chance") {
            Some(Value::Number(n)) => {
                (n.as_i64().unwrap_or(0) as i32, n.as_i64().unwrap_or(0) as i32)
            }
            Some(r) => (
                r.get("range_min").and_then(Value::as_i64).unwrap_or(0) as i32,
                r.get("range_max").and_then(Value::as_i64).unwrap_or(0) as i32,
            ),
            None => (0, 0),
        };
        let on = raw.get("can_place_sculk_patch_on").and_then(Value::as_array);
        let central = raw.get("central_block").and_then(Value::as_str).filter(|c| !c.is_empty());
        Some(Self {
            sculk: id("sculk").unwrap_or(0),
            catalyst: id("sculk_catalyst").unwrap_or(0),
            sensor: id("sculk_sensor").unwrap_or(0),
            shrieker,
            summoning_shrieker: with_prop(registry, shrieker, "can_summon", Prop::Bool(true)),
            growths: ["minecraft:sculk_sensor", "minecraft:sculk_shrieker"]
                .iter()
                .flat_map(|name| registry.states_of(name).iter().copied())
                .collect(),
            moving_block: id("moving_block").unwrap_or(0),
            vein: Vein::new(registry, "minecraft:sculk_vein")?,
            replaceable: REPLACEABLE.iter().filter_map(|name| id(name)).collect(),
            on: on.map(|list| Matcher::parse(list)).unwrap_or_default(),
            central: central.and_then(|name| registry.default_state(name)),
            central_chance: raw
                .get("central_block_placement_chance")
                .and_then(Value::as_f64)
                .unwrap_or(0.0) as f32,
            cursors: int("cursor_count"),
            charge: int("charge_amount"),
            attempts: int("spread_attempts"),
            growth_rounds: int("growth_rounds"),
            spread_rounds: int("spread_rounds"),
            extra,
        })
    }

    fn kind(&self, block: u16) -> Kind {
        if block == self.sculk {
            Kind::Sculk
        } else if self.vein.is(block) {
            Kind::Vein
        } else {
            Kind::Plain
        }
    }

    fn solid(w: &FeatureWorld<'_>, block: u16) -> bool {
        block != w.blocks.air && w.solid_material(block)
    }

    fn fire_or_lava(w: &FeatureWorld<'_>, block: u16) -> bool {
        let b = w.blocks;
        let name = w.registry().state(block).map_or("", |s| s.name.as_str());
        block == b.lava
            || block == b.flowing_lava
            || name == "minecraft:fire"
            || name == "minecraft:soul_fire"
    }

    /// sub_D511DB0: a water-material block only when it's a source; any other when it can be
    /// built over (the block's replaceable component) and isn't lava or fire.
    fn regrowable(w: &FeatureWorld<'_>, block: u16) -> bool {
        if w.water_material(block) {
            return block == w.blocks.water;
        }
        w.registry().has(block, Flag::BuiltOver) && !Self::fire_or_lava(w, block)
    }

    /// The sculk vein spreader config's test of a target (sub_CF4B610).
    fn can_spread_into(&self, w: &mut FeatureWorld<'_>, pos: [i32; 3], face: usize) -> bool {
        let block = at(w, pos);
        let next = at(w, step(pos, face));
        if next == self.catalyst || next == self.moving_block || next == self.sculk {
            return false;
        }
        Self::regrowable(w, block)
            || self.vein.is(block)
            || block == w.blocks.air
            || block == w.blocks.water
    }

    /// MultifaceSpreader::getSpreadFromFaceTowardDirection (sub_CF680F0) with the three spread
    /// types, or only the first when `same_pos_only`.
    fn spread_target(
        &self,
        w: &mut FeatureWorld<'_>,
        state: u16,
        pos: [i32; 3],
        face: usize,
        dir: usize,
        same_pos_only: bool,
    ) -> Option<Spread> {
        let other = !self.vein.is(state);
        if !other && !self.vein.has_face(state, face) || dir == face || dir == OPPOSITE[face] {
            return None;
        }
        if !other && self.vein.has_face(state, dir) {
            return None;
        }
        let toward = step(pos, dir);
        let candidates = [
            Spread { pos, face: dir },
            Spread { pos: toward, face },
            Spread { pos: step(toward, face), face: OPPOSITE[dir] },
        ];
        let n = if same_pos_only { 1 } else { 3 };
        for c in &candidates[..n] {
            if !self.can_spread_into(w, c.pos, c.face) {
                continue;
            }
            let current = at(w, c.pos);
            if self.vein.placement(w, current, c.pos, c.face) != current {
                return Some(*c);
            }
        }
        None
    }

    /// Spreads from every face toward every direction (sub_CF69030), reporting whether anything
    /// was placed.
    fn spread_all(
        &self,
        w: &mut FeatureWorld<'_>,
        state: u16,
        pos: [i32; 3],
        same_pos_only: bool,
    ) -> bool {
        let mut placed = 0;
        for face in SPREAD_ORDER {
            for dir in SPREAD_ORDER {
                if let Some(s) = self.spread_target(w, state, pos, face, dir, same_pos_only)
                    && self.vein.spread_to(w, s)
                {
                    placed += 1;
                }
            }
        }
        placed > 0
    }

    /// SculkVeinBlock's onDischarged (sub_CF43F70): faces resting on sculk go.
    fn vein_discharged(&self, w: &mut FeatureWorld<'_>, pos: [i32; 3]) {
        for face in SPREAD_ORDER {
            let current = at(w, pos);
            if !self.vein.has_face(current, face) || at(w, step(pos, face)) != self.sculk {
                continue;
            }
            let bits = self.vein.bits(current).expect("a vein") & !FACE_BITS[face];
            let block = if bits != 0 { self.vein.states[usize::from(bits)] } else { w.blocks.air };
            w.set(pos[0], pos[1], pos[2], block);
        }
    }

    fn vein_on_replaceable(&self, w: &mut FeatureWorld<'_>, block: u16, pos: [i32; 3]) -> bool {
        SPREAD_ORDER.iter().any(|&face| {
            self.vein.has_face(block, face) && self.replaceable.contains(&at(w, step(pos, face)))
        })
    }

    /// SculkBehavior::attemptSpreadVein for each kind (sub_CF423B0, sub_CF429C0, sub_CF433F0).
    fn attempt_spread_vein(
        &self,
        w: &mut FeatureWorld<'_>,
        kind: Kind,
        block: u16,
        pos: [i32; 3],
        faces: i32,
    ) -> bool {
        if kind != Kind::Plain || faces == FACES_SCULK {
            return self.spread_all(w, block, pos, false);
        }
        if faces == FACES_NONE {
            return self.spread_all(w, block, pos, true);
        }
        if !Self::regrowable(w, block) {
            return false;
        }
        w.set(pos[0], pos[1], pos[2], self.vein.states[(faces as u8 & 63) as usize]);
        true
    }

    fn charge_decay(random: &mut Mt, c: &Cursor, mode: Spreading) -> i32 {
        if random.int_n(mode.decay_rate) == 0 {
            return f64::from(c.charge as f32 * 0.5).floor() as i32;
        }
        c.charge
    }

    /// Sculk sensors and shriekers, in any state, from (x - 4, y, z - 4) to (x + 4, y + 2,
    /// z + 4) inclusive: SculkBlockBehavior's attemptUseCharge (sub_D5121C0) counts them with
    /// the predicate sub_D526750 through the target's box fetch, whose sub-chunk scan
    /// (sub_CF67470) keeps blocks with min <= p <= max.
    fn growths_near(&self, w: &mut FeatureWorld<'_>, [x, y, z]: [i32; 3]) -> usize {
        let mut n = 0;
        for gx in x - 4..=x + 4 {
            for gy in y..=y + 2 {
                for gz in z - 4..=z + 4 {
                    n += usize::from(self.growths.contains(&at(w, [gx, gy, gz])));
                }
            }
        }
        n
    }

    /// The sculk block's attemptUseCharge (sub_D5121C0): away from the origin it may grow a
    /// sensor or shrieker on top; otherwise the charge sometimes decays.
    fn sculk_use_charge(
        &self,
        w: &mut FeatureWorld<'_>,
        c: &Cursor,
        origin: [i32; 3],
        random: &mut Mt,
        mode: Spreading,
        events: &mut Vec<Event>,
    ) -> i32 {
        let charge = c.charge;
        if random.int_n(mode.decay_rate) != 0 {
            return charge;
        }
        let fx = origin[0] as f32 - c.pos[0] as f32;
        let fy = origin[1] as f32 - c.pos[1] as f32;
        let fz = origin[2] as f32 - c.pos[2] as f32;
        let dist = fz * fz + (fx * fx + fy * fy);
        let r2 = mode.no_growth_radius as f32 * mode.no_growth_radius as f32;
        let near = r2 > dist;
        if !near {
            let above = at(w, [c.pos[0], c.pos[1] + 1, c.pos[2]]);
            let water = w.registry().state(above).is_some_and(|s| s.name == "minecraft:water");
            if (above == w.blocks.air || water) && self.growths_near(w, c.pos) < 3 {
                if random.int_n(mode.growth_cost) < charge {
                    // A shrieker grown by a catalyst can't summon: it takes the spreader's
                    // world-generation flag.
                    let shrieker = random.int_n(11) == 0;
                    let growth = match shrieker {
                        false => self.sensor,
                        true if mode.worldgen => self.summoning_shrieker,
                        true => self.shrieker,
                    };
                    w.set(c.pos[0], c.pos[1] + 1, c.pos[2], growth);
                    if !mode.worldgen {
                        events.push(Event::Grew { pos: c.pos, shrieker });
                    }
                }
                return (charge - mode.growth_cost).max(0);
            }
        }
        if random.int_n(mode.add_decay) != 0 {
            return charge;
        }
        let mut penalty = 1;
        if !near {
            let d = [0, 1, 2].map(|i| i64::from(c.pos[i] - origin[i]));
            let d = (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]) as f32;
            if ((mode.no_growth_radius * mode.no_growth_radius) as f32) < d {
                let t = f64::from(d).sqrt() as f32 - 4.0;
                let q = (t * t / 400.0).min(1.0);
                let v = (charge as f32 * q * 0.5) as i32;
                if v >= 2 {
                    penalty = v;
                }
            }
        }
        charge - penalty
    }

    /// The sculk vein's attemptUseCharge (sub_CF435F0): a face resting on a replaceable block
    /// turns that block to sculk and spreads veins around it.
    fn vein_use_charge(
        &self,
        w: &mut FeatureWorld<'_>,
        c: &Cursor,
        random: &mut Mt,
        spread: bool,
        mode: Spreading,
    ) -> i32 {
        if !spread {
            return Self::charge_decay(random, c, mode);
        }
        let current = at(w, c.pos);
        for d in shuffled_faces(random) {
            if !self.vein.has_face(current, d) {
                continue;
            }
            let next = step(c.pos, d);
            if !self.replaceable.contains(&at(w, next)) {
                continue;
            }
            w.set(next[0], next[1], next[2], self.sculk);
            for f in SPREAD_ORDER {
                if f != OPPOSITE[d] {
                    self.vein_discharged(w, step(next, f));
                }
            }
            self.spread_all(w, self.sculk, next, false);
            return c.charge - 1;
        }
        Self::charge_decay(random, c, mode)
    }

    fn use_charge(
        &self,
        w: &mut FeatureWorld<'_>,
        kind: Kind,
        c: &Cursor,
        origin: [i32; 3],
        random: &mut Mt,
        spread: bool,
        mode: Spreading,
        events: &mut Vec<Event>,
    ) -> i32 {
        match kind {
            Kind::Sculk => self.sculk_use_charge(w, c, origin, random, mode, events),
            Kind::Vein => self.vein_use_charge(w, c, random, spread, mode),
            Kind::Plain if c.decay > 0 => c.charge,
            Kind::Plain => 0,
        }
    }

    /// The diagonal move test: one of the two blocks beside the move mustn't be sturdy.
    fn unobstructed(w: &mut FeatureWorld<'_>, pos: [i32; 3], d: [i32; 3]) -> bool {
        let sign = |v: i32, neg: usize, pos: usize| if v > 0 { pos } else { neg };
        let (a, b) = if d[0] == 0 {
            (sign(d[1], 0, 1), sign(d[2], 2, 3))
        } else if d[1] == 0 {
            (sign(d[0], 4, 5), sign(d[2], 2, 3))
        } else {
            (sign(d[0], 4, 5), sign(d[1], 0, 1))
        };
        [a, b].into_iter().any(|f| {
            let next = at(w, step(pos, f));
            !w.sturdy(next)
        })
    }

    /// Where a cursor moves next among the shuffled reachable sculk and vein neighbours: the
    /// first vein resting on a replaceable block, else the last of them.
    fn next_move(
        &self,
        w: &mut FeatureWorld<'_>,
        pos: [i32; 3],
        order: &[usize; 18],
    ) -> Option<[i32; 3]> {
        let mut found = None;
        for &i in order {
            let d = NEIGHBOURS[i];
            let next = [pos[0] + d[0], pos[1] + d[1], pos[2] + d[2]];
            let block = at(w, next);
            let kind = self.kind(block);
            if kind == Kind::Plain {
                continue;
            }
            if d[0].abs() + d[1].abs() + d[2].abs() == 2 && !Self::unobstructed(w, pos, d) {
                continue;
            }
            found = Some(next);
            if kind == Kind::Vein && self.vein_on_replaceable(w, block, next) {
                break;
            }
        }
        found
    }

    /// SculkSpreader::updateCursors (0xD51A240). World generation keeps every cursor still
    /// charged, in order; a catalyst's skips a cursor in an unloaded chunk, merges cursors that
    /// meet while their charge stays at 1000 or under, and shows what it did.
    fn update(
        &self,
        w: &mut FeatureWorld<'_>,
        cursors: &mut Vec<Cursor>,
        origin: [i32; 3],
        random: &mut Mt,
        spread: bool,
        mode: Spreading,
        events: &mut Vec<Event>,
    ) {
        let mut next: Vec<Cursor> = Vec::with_capacity(cursors.len());
        let mut found: Vec<([i32; 3], usize)> = Vec::new();
        let mut totals: Vec<([i32; 3], i32)> = Vec::new();
        for &cursor in cursors.iter() {
            let mut c = cursor;
            if c.charge <= 0 {
                if !mode.worldgen {
                    events.push(Event::Pop(c.pos));
                }
                continue;
            }
            let unloaded = !mode.worldgen && w.block(c.pos[0], c.pos[1], c.pos[2]).is_none();
            if unloaded {
            } else if c.update > 0 {
                c.update -= 1;
            } else if !self.step_cursor(w, &mut c, origin, random, spread, mode, events) {
                if !mode.worldgen {
                    events.push(Event::Pop(c.pos));
                }
                continue;
            }
            if mode.worldgen {
                next.push(c);
                continue;
            }
            match totals.iter_mut().find(|(pos, _)| *pos == c.pos) {
                Some(total) => total.1 += c.charge,
                None => totals.push((c.pos, c.charge)),
            }
            match found.iter_mut().find(|(pos, _)| *pos == c.pos) {
                Some((_, at)) if next[*at].charge + c.charge <= 1000 => {
                    let there = &mut next[*at];
                    there.charge += c.charge;
                    there.update = there.update.min(c.update);
                }
                Some((_, at)) => {
                    next.push(c);
                    if c.charge < next[*at].charge {
                        *at = next.len() - 1;
                    }
                }
                None => {
                    next.push(c);
                    found.push((c.pos, next.len() - 1));
                }
            }
        }
        for (pos, charge) in totals {
            if let Some((_, at)) = found.iter().find(|(at, _)| *at == pos) {
                events.push(Event::Charge { pos, charge, faces: next[*at].faces });
            }
        }
        *cursors = next;
    }

    /// One cursor's turn: it spreads veins, uses its charge and moves on. False when its
    /// charge ran out, or world generation's took it too far from the origin.
    #[allow(clippy::too_many_arguments)]
    fn step_cursor(
        &self,
        w: &mut FeatureWorld<'_>,
        c: &mut Cursor,
        origin: [i32; 3],
        random: &mut Mt,
        spread: bool,
        mode: Spreading,
        events: &mut Vec<Event>,
    ) -> bool {
        let mut block = at(w, c.pos);
        let mut kind = self.kind(block);
        if spread && self.attempt_spread_vein(w, kind, block, c.pos, c.faces) {
            if kind != Kind::Sculk {
                block = at(w, c.pos);
                kind = self.kind(block);
            }
            if !mode.worldgen {
                events.push(Event::Spread(c.pos));
            }
        }
        c.charge = self.use_charge(w, kind, c, origin, random, spread, mode, events);
        if c.charge <= 0 {
            if kind == Kind::Vein {
                self.vein_discharged(w, c.pos);
            }
            return false;
        }
        let mut order: [usize; 18] = std::array::from_fn(|i| i);
        for i in 1..18u32 {
            let j = random.next_u32() % (i + 1);
            order.swap(i as usize, j as usize);
        }
        if let Some(moved) = self.next_move(w, c.pos, &order) {
            if kind == Kind::Vein {
                self.vein_discharged(w, c.pos);
            }
            c.pos = moved;
            // BDS measures in 3D here; the limit is 15 blocks, for world generation alone.
            let d = [0, 1, 2].map(|i| i64::from(moved[i] - origin[i]));
            if mode.worldgen && d[0] * d[0] + d[1] * d[1] + d[2] * d[2] > 224 {
                return false;
            }
            block = at(w, moved);
        }
        match self.kind(block) {
            Kind::Sculk => {
                c.faces = FACES_SCULK;
                kind = Kind::Sculk;
            }
            Kind::Vein => {
                c.faces = i32::from(self.vein.bits(block).expect("a vein"));
                kind = Kind::Vein;
            }
            Kind::Plain => {}
        }
        c.update = 1;
        c.decay = if kind == Kind::Plain { c.decay.max(1) - 1 } else { 1 };
        true
    }

    /// A catalyst's spreader over the running world (`FeatureWorld::live`): the blocks it reads
    /// and sets, from the catalyst at `origin`.
    pub fn spreader(registry: &Registry) -> Option<Self> {
        Self::parse(&Value::Object(Default::default()), registry)
    }

    /// One tick of a catalyst's cursors, with what it showed.
    pub fn update_cursors(
        &self,
        w: &mut FeatureWorld<'_>,
        cursors: &mut Vec<Cursor>,
        origin: [i32; 3],
        random: &mut Mt,
    ) -> Vec<Event> {
        let mut events = Vec::new();
        self.update(w, cursors, origin, random, true, CATALYST, &mut events);
        events
    }
}

impl Feature for SculkPatch {
    fn place(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        random: &mut Mt,
    ) -> Option<[i32; 3]> {
        let pos = [x, y, z];
        let block = w.block(x, y, z)?;
        if block != self.sculk && !self.vein.is(block) {
            if block != w.blocks.air && block != w.blocks.water {
                return None;
            }
            let found = SPREAD_ORDER.iter().any(|&face| {
                let next = at(w, step(pos, face));
                if self.on.is_empty() {
                    Self::solid(w, next)
                } else {
                    self.on.matches(w.registry(), next)
                }
            });
            if !found {
                return None;
            }
        }
        let mut cursors = Vec::new();
        for round in 0..self.growth_rounds + self.spread_rounds {
            for _ in 0..self.cursors {
                let mut charge = self.charge;
                while charge > 0 {
                    let c = charge.min(1000);
                    if cursors.len() < 32 {
                        cursors.push(Cursor::new(pos, c));
                    }
                    charge -= c;
                }
            }
            let spread = round < self.spread_rounds;
            for _ in 0..self.attempts {
                if cursors.is_empty() {
                    break;
                }
                self.update(w, &mut cursors, pos, random, spread, WORLDGEN, &mut Vec::new());
            }
            cursors.clear();
        }
        if self.central_chance >= random.float()
            && let Some(central) = self.central
            && {
                let below = at(w, [x, y - 1, z]);
                Self::solid(w, below)
            }
        {
            w.set(x, y, z, central);
        }
        let (min, max) = self.extra;
        let mut n = min;
        if max >= min {
            n += random.int_n(max - min + 1);
        }
        for _ in 0..n {
            let gx = x + random.int_n(5) - 2;
            let gz = z + random.int_n(5) - 2;
            if at(w, [gx, y, gz]) != w.blocks.air {
                continue;
            }
            let below = at(w, [gx, y - 1, gz]);
            if w.sturdy(below) {
                w.set(gx, y, gz, self.summoning_shrieker);
            }
        }
        Some(pos)
    }
}

/// A multiface block on the faces of a spot, spreading once: glow lichen and sculk veins
/// (MultifaceFeature, place sub_D2EC400).
pub struct Multiface {
    faces: Vein,
    /// The sculk vein spreader config's catalyst, moving block and sculk, which it won't spread
    /// onto; other blocks spread with the default config.
    vein: Option<[u16; 3]>,
    on: Matcher,
    /// Faces in the order the flags add them: floor, ceiling, then the walls north, east, south,
    /// west.
    dirs: Vec<usize>,
    search: i32,
    chance: f32,
}

impl Multiface {
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let name = raw.get("places_block")?.as_str()?;
        let flag = |key| raw.get(key).and_then(Value::as_bool).unwrap_or(false);
        let mut dirs = Vec::new();
        if flag("can_place_on_floor") {
            dirs.push(0);
        }
        if flag("can_place_on_ceiling") {
            dirs.push(1);
        }
        if flag("can_place_on_wall") {
            dirs.extend([2, 5, 3, 4]);
        }
        let id = |name: &str| registry.default_state(&format!("minecraft:{name}")).unwrap_or(0);
        let vein = (name == "minecraft:sculk_vein")
            .then(|| [id("sculk_catalyst"), id("moving_block"), id("sculk")]);
        let on = raw.get("can_place_on").and_then(Value::as_array);
        Some(Self {
            faces: Vein::new(registry, name)?,
            vein,
            on: on.map(|list| Matcher::parse(list)).unwrap_or_default(),
            dirs,
            search: raw.get("search_range").and_then(Value::as_i64).unwrap_or(0) as i32,
            chance: raw.get("chance_of_spreading").and_then(Value::as_f64).unwrap_or(0.0) as f32,
        })
    }

    fn open(&self, w: &FeatureWorld<'_>, block: u16) -> bool {
        block == w.blocks.air || w.water_material(block)
    }

    /// The spread config's test of a target (vtable +24).
    fn can_spread_into(&self, w: &mut FeatureWorld<'_>, pos: [i32; 3], face: usize) -> bool {
        let block = at(w, pos);
        let replaceable = self.faces.is(block) || block == w.blocks.air || block == w.blocks.water;
        let Some(stops) = self.vein else { return replaceable };
        if stops.contains(&at(w, step(pos, face))) {
            return false;
        }
        SculkPatch::regrowable(w, block) || replaceable
    }

    fn spread_target(
        &self,
        w: &mut FeatureWorld<'_>,
        state: u16,
        pos: [i32; 3],
        face: usize,
        dir: usize,
    ) -> Option<Spread> {
        let other = self.vein.is_some() && !self.faces.is(state);
        if !other && !self.faces.has_face(state, face) || dir == face || dir == OPPOSITE[face] {
            return None;
        }
        if !other && self.faces.has_face(state, dir) {
            return None;
        }
        let toward = step(pos, dir);
        let candidates = [
            Spread { pos, face: dir },
            Spread { pos: toward, face },
            Spread { pos: step(toward, face), face: OPPOSITE[dir] },
        ];
        candidates.into_iter().find(|c| {
            if !self.can_spread_into(w, c.pos, c.face) {
                return false;
            }
            let current = at(w, c.pos);
            self.faces.placement(w, current, c.pos, c.face) != current
        })
    }

    /// sub_D2ECF80: the block goes on the first face, in `dirs` order, resting on an allowed
    /// block, then may spread once.
    // BDS also skips a neighbour in a chunk not far enough along, which follows the order chunks
    // load (two BDS runs of seed 12345 loading the same areas in opposite orders differ in glow
    // lichen, moss and cave vines); every neighbour is taken as ready, as in Helix.
    fn place_if_valid(
        &self,
        w: &mut FeatureWorld<'_>,
        pos: [i32; 3],
        dirs: &[usize],
        r: &mut Mt,
    ) -> bool {
        let current = at(w, pos);
        let Some(&face) = dirs.iter().find(|&&d| {
            let next = at(w, step(pos, d));
            self.on.matches(w.registry(), next)
        }) else {
            return false;
        };
        let state = self.faces.placement(w, current, pos, face);
        if state == current {
            return false;
        }
        w.set(pos[0], pos[1], pos[2], state);
        if self.chance > r.float() {
            // MultifaceSpreader::spreadFromFaceTowardRandomDirection (sub_CF689E0).
            let order = shuffled_faces(w.shuffle_random());
            for dir in order {
                if let Some(s) = self.spread_target(w, state, pos, face, dir)
                    && self.faces.spread_to(w, s)
                {
                    break;
                }
            }
        }
        true
    }
}

impl Feature for Multiface {
    fn place(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        r: &mut Mt,
    ) -> Option<[i32; 3]> {
        let pos = [x, y, z];
        let block = w.block(x, y, z)?;
        if !self.open(w, block) {
            return None;
        }
        // BDS shuffles with a thread-local random seeded from the OS, so no order matches it (three
        // BDS runs of one area differ in glow lichen); a random of its own keeps the feature's
        // random in step.
        let mut dirs = self.dirs.clone();
        let shuffle = w.shuffle_random();
        for i in 1..dirs.len() as u32 {
            let j = shuffle.next_u32() % (i + 1);
            if j != i {
                dirs.swap(i as usize, j as usize);
            }
        }
        if self.place_if_valid(w, pos, &dirs, r) {
            return Some(pos);
        }
        if self.search <= 0 {
            return None;
        }
        // BDS steps from the origin every time, so the search range only repeats the same test.
        for &d in &dirs {
            let next = step(pos, d);
            let block = at(w, next);
            if !self.open(w, block) && !self.faces.is(block) {
                continue;
            }
            if self.place_if_valid(w, next, &dirs, r) {
                return Some(next);
            }
        }
        None
    }
}
