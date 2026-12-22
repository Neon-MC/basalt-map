//! `minecraft:crevasse_feature`, new in BDS 1.26.70 for the ice caves' water under brittle ice,
//! after Helix's crevasse.go, which matches BDS 1.26.70.3 draw for draw: a path walked both ways
//! from the origin with a turn drawn each step, a tapering disc of columns stamped along it, each
//! column cut through the natural ground under its surface. The fill block goes at and below the
//! fill level and air above, open sides are sealed with the column's own surface block, and the
//! surface block is laid over each cut column. Columns beside a drop of more than a block are
//! left out, only those joined to the origin's are cut, and too few of them place nothing.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::Value;

use super::MIN_Y;
use super::feature::{Feature, FeatureWorld};
use super::ore::lookup_block;
use crate::biome::Block;
use crate::blocks::Registry;
use crate::rand::Mt;

/// The four sides in the order BDS tries them.
const SIDES: [[i32; 2]; 4] = [[0, -1], [1, 0], [0, 1], [-1, 0]];
/// How far up and down a column's ground is looked for from the last one found.
const GROUND_SEARCH: i32 = 4;
/// A step's disc is this much narrower and shallower at the path's end than at its start.
const TAPER: f32 = 0.6;
const MIN_RADIUS: f32 = 0.5;
/// How much of a step's turn the heading takes, and how much of the last turn carries on.
const TURN_RATE: f32 = 0.05;
const TURN_KEPT: f32 = 0.5;

/// The natural terrain BDS's crevasse takes for ground, read from BDS 1.26.70.3 as it ran.
const GROUND: [&str; 54] = [
    "andesite",
    "black_terracotta",
    "blue_terracotta",
    "brown_terracotta",
    "calcite",
    "chiseled_red_sandstone",
    "chiseled_sandstone",
    "cinnabar",
    "coarse_dirt",
    "copper_ore",
    "cut_red_sandstone",
    "cut_sandstone",
    "cyan_terracotta",
    "deepslate",
    "deepslate_copper_ore",
    "deepslate_iron_ore",
    "diorite",
    "dirt",
    "dirt_with_roots",
    "granite",
    "grass_block",
    "gravel",
    "gray_terracotta",
    "green_terracotta",
    "hardened_clay",
    "iron_ore",
    "light_blue_terracotta",
    "light_gray_terracotta",
    "lime_terracotta",
    "magenta_terracotta",
    "mud",
    "mycelium",
    "orange_terracotta",
    "packed_ice",
    "pink_terracotta",
    "podzol",
    "purple_terracotta",
    "raw_copper_block",
    "raw_iron_block",
    "red_sand",
    "red_sandstone",
    "red_terracotta",
    "sand",
    "sandstone",
    "smooth_red_sandstone",
    "smooth_sandstone",
    "snow",
    "snow_layer",
    "stone",
    "sulfur",
    "suspicious_sand",
    "tuff",
    "white_terracotta",
    "yellow_terracotta",
];

/// One column of the trench: its surface block and how many ground blocks under it are cut.
#[derive(Clone, Copy)]
struct Column {
    x: i32,
    z: i32,
    y: i32,
    depth: i32,
    top: u16,
    cliff: bool,
    kept: bool,
}

/// The columns in the order they were stamped, one for each x and z.
#[derive(Default)]
struct Table {
    columns: Vec<Column>,
    index: HashMap<(i32, i32), usize>,
}

pub struct Crevasse {
    width: i32,
    length: i32,
    footprint: i32,
    twistiness: f32,
    carve: (i32, i32),
    fill: (i32, i32),
    surface: Option<u16>,
    fill_block: Option<u16>,
    /// A buildable, motion-blocking, cube-shaped block, by state.
    ground_like: Vec<bool>,
    /// A ground-like block of BDS's natural terrain list.
    ground: Vec<bool>,
    liquid: Vec<bool>,
    kept: Vec<bool>,
}

impl Crevasse {
    /// BDS's defaults stand in for what a file leaves out. `None` if it names an unknown block.
    pub fn parse(raw: &Value, registry: &Registry) -> Option<Self> {
        let int = |key: &str, default: i32| {
            raw.get(key).and_then(Value::as_i64).map_or(default, |value| value as i32)
        };
        let range = |key: &str, default: (i32, i32)| {
            let Some(range) = raw.get(key) else { return default };
            let end = |name: &str, default: i32| {
                range.get(name).and_then(Value::as_i64).map_or(default, |value| value as i32)
            };
            (end("range_min", default.0), end("range_max", default.1))
        };
        let air = registry.default_state("minecraft:air");
        let block = |key: &str| -> Option<Option<u16>> {
            let Some(named) = raw.get(key) else { return Some(None) };
            let state = lookup_block(registry, &Block::deserialize(named).ok()?)?;
            Some(Some(state).filter(|&state| Some(state) != air))
        };
        let states = registry.len();
        let name =
            |state: usize| registry.state(state as u16).map_or("", |state| state.name.as_str());
        let ground_like: Vec<bool> =
            (0..states).map(|state| registry.ground_like(state as u16)).collect();
        let ground = (0..states)
            .map(|state| {
                let bare = name(state).strip_prefix("minecraft:").unwrap_or_default();
                ground_like[state] && GROUND.contains(&bare)
            })
            .collect();
        Some(Self {
            width: int("max_width", 4),
            length: int("max_length", 16),
            footprint: int("min_footprint", 10),
            twistiness: raw.get("twistiness").and_then(Value::as_f64).unwrap_or(4.0) as f32,
            carve: range("carve_depth", (6, 10)),
            fill: range("fill_depth", (4, 6)),
            surface: block("surface_block")?,
            fill_block: block("fill_block")?,
            ground_like,
            ground,
            liquid: (0..states).map(|state| registry.liquid(state as u16)).collect(),
            kept: (0..states)
                .map(|state| registry.has_tag(state as u16, "not_feature_replaceable"))
                .collect(),
        })
    }

    fn drawn(range: (i32, i32), r: &mut Mt) -> i32 {
        match range.1 > range.0 {
            true => range.0 + r.int_n(range.1 - range.0 + 1),
            false => range.0,
        }
    }

    fn is(flags: &[bool], block: Option<u16>) -> bool {
        block.is_some_and(|block| flags.get(usize::from(block)).copied().unwrap_or(false))
    }

    /// The two halves of the path from the origin, one each way, with a tapering disc of
    /// columns stamped at each step.
    fn walk(
        &self,
        w: &mut FeatureWorld<'_>,
        table: &mut Table,
        origin: [i32; 3],
        heading: f32,
        carve: i32,
        r: &mut Mt,
    ) {
        let half = self.length / 2;
        let base = heading * std::f32::consts::TAU;
        for pass in 0..2 {
            let mut angle = pass as f32 * std::f32::consts::PI + base;
            let (mut px, mut pz) = (origin[0] as f32, origin[2] as f32);
            let mut turn = 0.0f32;
            let mut reference = origin[1];
            for step in 0..half {
                let (cos, sin) = (f64::from(angle).cos() as f32, f64::from(angle).sin() as f32);
                let (first, second) = (r.next_u32(), r.next_u32());
                let scale = r.float();
                let a = f64::from(first) * (1.0 / 4_294_967_296.0);
                let b = (f64::from(second) * (1.0 / 4_294_967_296.0)) as f32;
                turn = (scale * (a - f64::from(b)) as f32) * self.twistiness + turn * TURN_KEPT;
                px += cos;
                pz += sin;
                let (cx, cz) = (px.floor() as i32, pz.floor() as i32);
                angle += turn * TURN_RATE;
                let Some(y) = self.find_ground(w, cx, reference, cz) else { continue };
                reference = y;
                let taper = step as f32 / half as f32 * -TAPER + 1.0;
                let radius = (self.width as f32 * 0.5 * taper).max(MIN_RADIUS);
                let reach = radius.ceil() as i32;
                let cap = (taper * carve as f32) as i32;
                for gx in cx - reach..=cx + reach {
                    for gz in cz - reach..=cz + reach {
                        let (dx, dz) = (gx - cx, gz - cz);
                        if (dx * dx + dz * dz) as f32 > radius * radius
                            || table.index.contains_key(&(gx, gz))
                        {
                            continue;
                        }
                        let Some(gy) = self.find_ground(w, gx, y, gz) else { continue };
                        let top = w.block(gx, gy, gz).unwrap_or(w.blocks.air);
                        let depth = self.depth(w, gx, gy, gz, cap);
                        table.index.insert((gx, gz), table.columns.len());
                        table.columns.push(Column {
                            x: gx,
                            z: gz,
                            y: gy,
                            depth,
                            top,
                            cliff: false,
                            kept: false,
                        });
                    }
                }
            }
        }
    }

    /// A ground block under air, looked for from 4 above `y` down to 4 below it.
    fn find_ground(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32) -> Option<i32> {
        if y + GROUND_SEARCH < MIN_Y {
            return None;
        }
        let air = w.blocks.air;
        let mut under_air = w.block(x, y + GROUND_SEARCH + 1, z).unwrap_or(air) == air;
        for at in (MIN_Y.max(y - GROUND_SEARCH)..=y + GROUND_SEARCH).rev() {
            let block = w.block(x, at, z).unwrap_or(air);
            if under_air && Self::is(&self.ground, Some(block)) {
                return Some(at);
            }
            under_air = block == air;
        }
        None
    }

    /// The ground blocks right under a column's surface, up to one less than `cap`.
    fn depth(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, cap: i32) -> i32 {
        if cap < 2 {
            return 0;
        }
        let mut below = 1;
        while below < cap && Self::is(&self.ground, w.block(x, y - below, z).or(Some(w.blocks.air)))
        {
            below += 1;
        }
        below - 1
    }

    /// The columns joined to the origin's through columns that are no cliffs: those with no
    /// side neighbour more than a block higher or lower. `None` if the origin's is missing or a
    /// cliff. The table then holds only the kept ones.
    fn validate(table: &mut Table, x: i32, z: i32) -> Option<Vec<usize>> {
        for i in 0..table.columns.len() {
            let column = table.columns[i];
            table.columns[i].cliff = SIDES.iter().any(|side| {
                let beside = table.index.get(&(column.x + side[0], column.z + side[1]));
                beside.is_some_and(|&j| (table.columns[j].y - column.y).abs() > 1)
            });
        }
        let origin = *table.index.get(&(x, z))?;
        if table.columns[origin].cliff {
            return None;
        }
        table.columns[origin].kept = true;
        let mut stack = vec![origin];
        while let Some(i) = stack.pop() {
            let column = table.columns[i];
            for side in SIDES {
                let Some(&j) = table.index.get(&(column.x + side[0], column.z + side[1])) else {
                    continue;
                };
                if !table.columns[j].kept && !table.columns[j].cliff {
                    table.columns[j].kept = true;
                    stack.push(j);
                }
            }
        }
        let keep: Vec<usize> =
            (0..table.columns.len()).filter(|&i| table.columns[i].kept).collect();
        table.index = keep.iter().map(|&i| ((table.columns[i].x, table.columns[i].z), i)).collect();
        Some(keep)
    }

    /// Cuts the kept columns: the fill block at and under the fill level, air above, the sides
    /// sealed, and the surface block over each column that was cut.
    fn carve(&self, w: &mut FeatureWorld<'_>, table: &Table, keep: &[usize], fill_top: i32) {
        let lowest = keep.iter().map(|&i| table.columns[i].y).min().unwrap_or(fill_top);
        let limit = fill_top.min(lowest - 1);
        let air = w.blocks.air;
        for &i in keep {
            let column = table.columns[i];
            let bottom = column.y - column.depth;
            let mut carved = false;
            for y in (bottom..=column.y).rev() {
                if let Some(fill) = self.fill_block.filter(|_| y <= limit) {
                    self.seal(w, table, &column, y, fill);
                    self.put(w, column.x, y, column.z, fill);
                    carved = true;
                    let under = w.block(column.x, y - 1, column.z);
                    if y == bottom
                        && !Self::is(&self.ground_like, under)
                        && !same_block(w, under, fill)
                    {
                        self.put(w, column.x, y - 1, column.z, column.top);
                    }
                    continue;
                }
                // A liquid beside the cut would pour in, so the column stops there.
                let wet = SIDES.iter().any(|side| {
                    let beside = w.block(column.x + side[0], y, column.z + side[1]);
                    Self::is(&self.liquid, beside)
                });
                if wet {
                    break;
                }
                self.seal(w, table, &column, y, air);
                self.put(w, column.x, y, column.z, air);
                carved = true;
            }
            if let Some(surface) = self.surface
                && carved
                && w.block(column.x, column.y, column.z) != Some(surface)
            {
                self.put(w, column.x, column.y, column.z, surface);
            }
        }
    }

    /// The column's surface block on each side of a cut cell that is open and no part of the
    /// trench.
    fn seal(&self, w: &mut FeatureWorld<'_>, table: &Table, column: &Column, y: i32, with: u16) {
        for side in SIDES {
            let (x, z) = (column.x + side[0], column.z + side[1]);
            let Some(block) = w.block(x, y, z) else { continue };
            if Self::is(&self.ground_like, Some(block)) {
                continue;
            }
            let cut = table.index.get(&(x, z)).map(|&i| table.columns[i]);
            if cut.is_some_and(|beside| (beside.y - beside.depth..=beside.y).contains(&y)) {
                continue;
            }
            if same_block(w, Some(block), with) {
                continue;
            }
            self.put(w, x, y, z, column.top);
        }
    }

    /// Sets a block unless the one there is tagged `not_feature_replaceable`.
    fn put(&self, w: &mut FeatureWorld<'_>, x: i32, y: i32, z: i32, block: u16) {
        if w.block(x, y, z).is_some_and(|there| !Self::is(&self.kept, Some(there))) {
            w.set(x, y, z, block);
        }
    }
}

/// Whether two states are of one block.
fn same_block(w: &FeatureWorld<'_>, block: Option<u16>, other: u16) -> bool {
    let name = |state: u16| w.registry().state(state).map(|state| state.name.as_str());
    block.is_some_and(|block| name(block) == name(other))
}

impl Feature for Crevasse {
    fn place(
        &self,
        w: &mut FeatureWorld<'_>,
        x: i32,
        y: i32,
        z: i32,
        r: &mut Mt,
    ) -> Option<[i32; 3]> {
        let carve = Self::drawn(self.carve, r);
        if y <= MIN_Y + carve {
            return None;
        }
        let heading = r.float();
        let fill = Self::drawn(self.fill, r);
        let mut table = Table::default();
        if self.length >= 2 {
            self.walk(w, &mut table, [x, y, z], heading, carve, r);
        }
        let Some(keep) = Self::validate(&mut table, x, z) else {
            return (self.footprint == 0).then_some([x, y, z]);
        };
        if (keep.len() as i32) < self.footprint {
            return None;
        }
        self.carve(w, &table, &keep, y - fill);
        Some([x, y, z])
    }
}
