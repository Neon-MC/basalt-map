//! The climate boxes, in vanilla's order. Rows of the tables are temperature, frozen to hot, and
//! columns are humidity, dry to wet. An empty name means no variant.

/// A closed interval of a climate value, multiplied by 10000.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Param {
    pub min: i64,
    pub max: i64,
}

/// Temperature, humidity, continentalness, erosion, depth, weirdness and offset.
pub type Space = [Param; 7];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Entry {
    pub space: Space,
    pub biome: &'static str,
}

/// Goes through `f64` and truncates, so -0.45 becomes -4499.
fn quantize(value: f32) -> i64 {
    (f64::from(value) * 10000.0) as i64
}

fn span(low: f32, high: f32) -> Param {
    Param { min: quantize(low), max: quantize(high) }
}

fn point(value: f32) -> Param {
    span(value, value)
}

fn join(a: Param, b: Param) -> Param {
    Param { min: a.min, max: b.max }
}

const OCEANS: [[&str; 5]; 2] = [
    ["deep_frozen_ocean", "deep_cold_ocean", "deep_ocean", "deep_lukewarm_ocean", "warm_ocean"],
    ["frozen_ocean", "cold_ocean", "ocean", "lukewarm_ocean", "warm_ocean"],
];
const MIDDLE: [[&str; 5]; 5] = [
    ["ice_plains", "ice_plains", "ice_plains", "cold_taiga", "taiga"],
    ["plains", "plains", "forest", "taiga", "redwood_taiga_mutated"],
    ["flower_forest", "plains", "forest", "birch_forest", "roofed_forest"],
    ["savanna", "savanna", "forest", "jungle", "jungle"],
    ["desert", "desert", "desert", "desert", "desert"],
];
const MIDDLE_VARIANT: [[&str; 5]; 5] = [
    ["ice_plains_spikes", "", "cold_taiga", "", ""],
    ["dappled_forest", "", "", "", "mega_taiga"],
    ["sunflower_plains", "", "", "birch_forest_mutated", ""],
    ["", "", "plains", "jungle_edge", "bamboo_jungle"],
    ["", "", "", "", ""],
];
const PLATEAU: [[&str; 5]; 5] = [
    ["ice_plains", "ice_plains", "ice_plains", "cold_taiga", "cold_taiga"],
    ["meadow", "meadow", "forest", "taiga", "redwood_taiga_mutated"],
    ["meadow", "meadow", "meadow", "meadow", "pale_garden"],
    ["savanna_plateau", "savanna_plateau", "forest", "forest", "jungle"],
    ["mesa", "mesa", "mesa", "mesa_plateau_stone", "mesa_plateau_stone"],
];
const PLATEAU_VARIANT: [[&str; 5]; 5] = [
    ["ice_plains_spikes", "", "", "", ""],
    ["cherry_grove", "", "meadow", "meadow", "mega_taiga"],
    ["cherry_grove", "cherry_grove", "forest", "birch_forest", ""],
    ["", "", "", "", ""],
    ["mesa_bryce", "mesa_bryce", "", "", ""],
];
const SHATTERED: [[&str; 5]; 5] = [
    [
        "extreme_hills_mutated",
        "extreme_hills_mutated",
        "extreme_hills",
        "extreme_hills_plus_trees",
        "extreme_hills_plus_trees",
    ],
    [
        "extreme_hills_mutated",
        "extreme_hills_mutated",
        "extreme_hills",
        "extreme_hills_plus_trees",
        "extreme_hills_plus_trees",
    ],
    [
        "extreme_hills",
        "extreme_hills",
        "extreme_hills",
        "extreme_hills_plus_trees",
        "extreme_hills_plus_trees",
    ],
    ["", "", "", "", ""],
    ["", "", "", "", ""],
];

/// The ranges everything else is built from.
struct Climate {
    full: Param,
    temperatures: [Param; 5],
    humidities: [Param; 5],
    erosions: [Param; 7],
    mushroom: Param,
    deep_ocean: Param,
    ocean: Param,
    coast: Param,
    inland: Param,
    near: Param,
    mid: Param,
    far: Param,
}

impl Climate {
    fn new() -> Self {
        Self {
            full: span(-1.0, 1.0),
            temperatures: [
                span(-1.0, -0.45),
                span(-0.45, -0.15),
                span(-0.15, 0.2),
                span(0.2, 0.55),
                span(0.55, 1.0),
            ],
            humidities: [
                span(-1.0, -0.35),
                span(-0.35, -0.1),
                span(-0.1, 0.1),
                span(0.1, 0.3),
                span(0.3, 1.0),
            ],
            erosions: [
                span(-1.0, -0.78),
                span(-0.78, -0.375),
                span(-0.375, -0.2225),
                span(-0.2225, 0.05),
                span(0.05, 0.45),
                span(0.45, 0.55),
                span(0.55, 1.0),
            ],
            mushroom: span(-1.2, -1.05),
            deep_ocean: span(-1.05, -0.455),
            ocean: span(-0.455, -0.19),
            coast: span(-0.19, -0.11),
            inland: span(-0.11, 0.55),
            near: span(-0.11, 0.03),
            mid: span(0.03, 0.3),
            far: span(0.3, 1.0),
        }
    }
}

struct Builder {
    c: Climate,
    out: Vec<Entry>,
}

/// Builds the Overworld list.
pub fn entries() -> Vec<Entry> {
    let mut builder = Builder { c: Climate::new(), out: Vec::new() };
    builder.off_coast();
    builder.inland();
    builder.underground();
    builder.out
}

impl Builder {
    fn add(&mut self, axes: [Param; 6], biome: &'static str) {
        let [t, h, c, e, d, w] = axes;
        self.out.push(Entry { space: [t, h, c, e, d, w, Param::default()], biome });
    }

    /// Adds a biome at depths 0 and 1.
    fn surface(&mut self, t: Param, h: Param, c: Param, e: Param, w: Param, biome: &'static str) {
        self.add([t, h, c, e, point(0.0), w], biome);
        self.add([t, h, c, e, point(1.0), w], biome);
    }

    fn off_coast(&mut self) {
        let (full, mushroom) = (self.c.full, self.c.mushroom);
        let (deep_ocean, ocean) = (self.c.deep_ocean, self.c.ocean);
        self.surface(full, full, mushroom, full, full, "mushroom_island");
        for (i, t) in self.c.temperatures.into_iter().enumerate() {
            self.surface(t, full, deep_ocean, full, full, OCEANS[0][i]);
            self.surface(t, full, ocean, full, full, OCEANS[1][i]);
        }
    }

    fn inland(&mut self) {
        const A: f32 = 0.933_333_34;
        const B: f32 = 0.766_666_7;
        const C: f32 = 0.566_666_66;
        const D: f32 = 0.266_666_68;
        self.mid_slice(span(-1.0, -A));
        self.high_slice(span(-A, -B));
        self.peaks(span(-B, -C));
        self.high_slice(span(-C, -0.4));
        self.mid_slice(span(-0.4, -D));
        self.low_slice(span(-D, -0.05));
        self.valleys(span(-0.05, 0.05));
        self.low_slice(span(0.05, D));
        self.mid_slice(span(D, 0.4));
        self.high_slice(span(0.4, C));
        self.peaks(span(C, B));
        self.high_slice(span(B, A));
        self.mid_slice(span(A, 1.0));
    }

    fn each_climate(&mut self, mut add: impl FnMut(&mut Self, usize, usize, Param, Param)) {
        let (temperatures, humidities) = (self.c.temperatures, self.c.humidities);
        for (i, t) in temperatures.into_iter().enumerate() {
            for (j, h) in humidities.into_iter().enumerate() {
                add(self, i, j, t, h);
            }
        }
    }

    fn peaks(&mut self, w: Param) {
        let (coast, near, mid_c, far) = (self.c.coast, self.c.near, self.c.mid, self.c.far);
        let e = self.c.erosions;
        self.each_climate(|b, i, j, t, h| {
            let mid = pick_middle(i, j, w);
            let mid_hot = pick_middle_or_badlands(i, j, w);
            let mid_hot_cold = pick_middle_or_badlands_or_slope(i, j, w);
            let plateau = pick_plateau(i, j, w);
            let shattered = pick_shattered(i, j, w);
            let savanna = maybe_windswept_savanna(i, j, w, shattered);
            let peak = pick_peak(i, j, w);
            b.surface(t, h, join(coast, far), e[0], w, peak);
            b.surface(t, h, join(coast, near), e[1], w, mid_hot_cold);
            b.surface(t, h, join(mid_c, far), e[1], w, peak);
            b.surface(t, h, join(coast, near), join(e[2], e[3]), w, mid);
            b.surface(t, h, join(mid_c, far), e[2], w, plateau);
            b.surface(t, h, mid_c, e[3], w, mid_hot);
            b.surface(t, h, far, e[3], w, plateau);
            b.surface(t, h, join(coast, far), e[4], w, mid);
            b.surface(t, h, join(coast, near), e[5], w, savanna);
            b.surface(t, h, join(mid_c, far), e[5], w, shattered);
            b.surface(t, h, join(coast, far), e[6], w, mid);
        });
    }

    fn high_slice(&mut self, w: Param) {
        let (coast, near, mid_c, far) = (self.c.coast, self.c.near, self.c.mid, self.c.far);
        let e = self.c.erosions;
        self.each_climate(|b, i, j, t, h| {
            let mid = pick_middle(i, j, w);
            let mid_hot = pick_middle_or_badlands(i, j, w);
            let mid_hot_cold = pick_middle_or_badlands_or_slope(i, j, w);
            let plateau = pick_plateau(i, j, w);
            let shattered = pick_shattered(i, j, w);
            let savanna = maybe_windswept_savanna(i, j, w, mid);
            let slope = pick_slope(i, j, w);
            let peak = pick_peak(i, j, w);
            b.surface(t, h, coast, join(e[0], e[1]), w, mid);
            b.surface(t, h, near, e[0], w, slope);
            b.surface(t, h, join(mid_c, far), e[0], w, peak);
            b.surface(t, h, near, e[1], w, mid_hot_cold);
            b.surface(t, h, join(mid_c, far), e[1], w, slope);
            b.surface(t, h, join(coast, near), join(e[2], e[3]), w, mid);
            b.surface(t, h, join(mid_c, far), e[2], w, plateau);
            b.surface(t, h, mid_c, e[3], w, mid_hot);
            b.surface(t, h, far, e[3], w, plateau);
            b.surface(t, h, join(coast, far), e[4], w, mid);
            b.surface(t, h, join(coast, near), e[5], w, savanna);
            b.surface(t, h, join(mid_c, far), e[5], w, shattered);
            b.surface(t, h, join(coast, far), e[6], w, mid);
        });
    }

    /// The stone beach, swamp and mangrove boxes that start the low and middle slices.
    fn shores(&mut self, w: Param) {
        let (full, coast, near, far) = (self.c.full, self.c.coast, self.c.near, self.c.far);
        let (t, e) = (self.c.temperatures, self.c.erosions);
        self.surface(full, full, coast, join(e[0], e[2]), w, "stone_beach");
        self.surface(join(t[1], t[2]), full, join(near, far), e[6], w, "swampland");
        self.surface(join(t[3], t[4]), full, join(near, far), e[6], w, "mangrove_swamp");
    }

    fn mid_slice(&mut self, w: Param) {
        self.shores(w);
        let (coast, near, mid_c, far) = (self.c.coast, self.c.near, self.c.mid, self.c.far);
        let e = self.c.erosions;
        let negative = w.max < 0;
        self.each_climate(|b, i, j, t, h| {
            let mid = pick_middle(i, j, w);
            let mid_hot = pick_middle_or_badlands(i, j, w);
            let mid_hot_cold = pick_middle_or_badlands_or_slope(i, j, w);
            let shattered = pick_shattered(i, j, w);
            let plateau = pick_plateau(i, j, w);
            let beach = pick_beach(i);
            let savanna = maybe_windswept_savanna(i, j, w, mid);
            let shattered_coast = pick_shattered_coast(i, j, w);
            let slope = pick_slope(i, j, w);
            b.surface(t, h, join(near, far), e[0], w, slope);
            b.surface(t, h, join(near, mid_c), e[1], w, mid_hot_cold);
            b.surface(t, h, far, e[1], w, if i == 0 { slope } else { plateau });
            b.surface(t, h, near, e[2], w, mid);
            b.surface(t, h, mid_c, e[2], w, mid_hot);
            b.surface(t, h, far, e[2], w, plateau);
            b.surface(t, h, join(coast, near), e[3], w, mid);
            b.surface(t, h, join(mid_c, far), e[3], w, mid_hot);
            if negative {
                b.surface(t, h, coast, e[4], w, beach);
                b.surface(t, h, join(near, far), e[4], w, mid);
            } else {
                b.surface(t, h, join(coast, far), e[4], w, mid);
            }
            b.surface(t, h, coast, e[5], w, shattered_coast);
            b.surface(t, h, near, e[5], w, savanna);
            b.surface(t, h, join(mid_c, far), e[5], w, shattered);
            b.surface(t, h, coast, e[6], w, if negative { beach } else { mid });
            if i == 0 {
                b.surface(t, h, join(near, far), e[6], w, mid);
            }
        });
    }

    fn low_slice(&mut self, w: Param) {
        self.shores(w);
        let (coast, near, mid_c, far) = (self.c.coast, self.c.near, self.c.mid, self.c.far);
        let e = self.c.erosions;
        self.each_climate(|b, i, j, t, h| {
            let mid = pick_middle(i, j, w);
            let mid_hot = pick_middle_or_badlands(i, j, w);
            let mid_hot_cold = pick_middle_or_badlands_or_slope(i, j, w);
            let beach = pick_beach(i);
            let savanna = maybe_windswept_savanna(i, j, w, mid);
            let shattered_coast = pick_shattered_coast(i, j, w);
            b.surface(t, h, near, join(e[0], e[1]), w, mid_hot);
            b.surface(t, h, join(mid_c, far), join(e[0], e[1]), w, mid_hot_cold);
            b.surface(t, h, near, join(e[2], e[3]), w, mid);
            b.surface(t, h, join(mid_c, far), join(e[2], e[3]), w, mid_hot);
            b.surface(t, h, coast, join(e[3], e[4]), w, beach);
            b.surface(t, h, join(near, far), e[4], w, mid);
            b.surface(t, h, coast, e[5], w, shattered_coast);
            b.surface(t, h, near, e[5], w, savanna);
            b.surface(t, h, join(mid_c, far), e[5], w, mid);
            b.surface(t, h, coast, e[6], w, beach);
            if i == 0 {
                b.surface(t, h, join(near, far), e[6], w, mid);
            }
        });
    }

    fn valleys(&mut self, w: Param) {
        let c = &self.c;
        let (full, coast, near, inland, mid_c, far) =
            (c.full, c.coast, c.near, c.inland, c.mid, c.far);
        let (t, e) = (c.temperatures, c.erosions);
        let frozen = t[0];
        let unfrozen = join(t[1], t[4]);
        let or_shore = |river| if w.max < 0 { "stone_beach" } else { river };

        self.surface(frozen, full, coast, join(e[0], e[1]), w, or_shore("frozen_river"));
        self.surface(unfrozen, full, coast, join(e[0], e[1]), w, or_shore("river"));
        self.surface(frozen, full, near, join(e[0], e[1]), w, "frozen_river");
        self.surface(unfrozen, full, near, join(e[0], e[1]), w, "river");
        self.surface(frozen, full, join(coast, far), join(e[2], e[5]), w, "frozen_river");
        self.surface(unfrozen, full, join(coast, far), join(e[2], e[5]), w, "river");
        self.surface(frozen, full, coast, e[6], w, "frozen_river");
        self.surface(unfrozen, full, coast, e[6], w, "river");
        self.surface(join(t[1], t[2]), full, join(inland, far), e[6], w, "swampland");
        self.surface(join(t[3], t[4]), full, join(inland, far), e[6], w, "mangrove_swamp");
        self.surface(frozen, full, join(inland, far), e[6], w, "frozen_river");
        self.each_climate(|b, i, j, t, h| {
            let biome = pick_middle_or_badlands(i, j, w);
            b.surface(t, h, join(mid_c, far), join(e[0], e[1]), w, biome);
        });
    }

    /// The cave biomes in BDS's order. Ice caves are vanilla since 1.26.70 (the Drop 4 of 2026
    /// experiment before), in the box BDS 1.26.70.3's biome list gives them.
    fn underground(&mut self) {
        let c = &self.c;
        let (full, coast, inland, deep_ocean, ocean) =
            (c.full, c.coast, c.inland, c.deep_ocean, c.ocean);
        let e = c.erosions;
        let cave = span(0.2, 0.9);
        let not_humid = span(-1.0, 0.7);

        self.add([full, not_humid, span(0.8, 1.0), full, cave, full], "dripstone_caves");
        self.add([full, span(0.7, 1.0), full, full, cave, full], "lush_caves");
        self.add(
            [full, not_humid, join(coast, inland), join(e[5], e[6]), cave, span(-1.1, -0.85)],
            "sulfur_caves",
        );
        self.add([full, full, full, join(e[0], e[1]), point(1.1), full], "deep_dark");
        self.add(
            [span(-1.0, -0.8), not_humid, join(deep_ocean, ocean), full, cave, span(0.5, 1.1)],
            "ice_caves",
        );
    }
}

fn pick_middle(i: usize, j: usize, w: Param) -> &'static str {
    if w.max < 0 || MIDDLE_VARIANT[i][j].is_empty() {
        return MIDDLE[i][j];
    }
    MIDDLE_VARIANT[i][j]
}

fn pick_middle_or_badlands(i: usize, j: usize, w: Param) -> &'static str {
    if i == 4 { pick_badlands(j, w) } else { pick_middle(i, j, w) }
}

fn pick_middle_or_badlands_or_slope(i: usize, j: usize, w: Param) -> &'static str {
    if i == 0 { pick_slope(i, j, w) } else { pick_middle_or_badlands(i, j, w) }
}

fn maybe_windswept_savanna(i: usize, j: usize, w: Param, other: &'static str) -> &'static str {
    if i > 1 && j < 4 && w.max >= 0 { "savanna_mutated" } else { other }
}

fn pick_shattered_coast(i: usize, j: usize, w: Param) -> &'static str {
    let base = if w.max >= 0 { pick_middle(i, j, w) } else { pick_beach(i) };
    maybe_windswept_savanna(i, j, w, base)
}

fn pick_beach(i: usize) -> &'static str {
    match i {
        0 => "cold_beach",
        4 => "desert",
        _ => "beach",
    }
}

fn pick_badlands(j: usize, w: Param) -> &'static str {
    match j {
        0 | 1 if w.max < 0 => "mesa",
        0 | 1 => "mesa_bryce",
        2 => "mesa",
        _ => "mesa_plateau_stone",
    }
}

fn pick_plateau(i: usize, j: usize, w: Param) -> &'static str {
    if w.max >= 0 && !PLATEAU_VARIANT[i][j].is_empty() {
        return PLATEAU_VARIANT[i][j];
    }
    PLATEAU[i][j]
}

fn pick_peak(i: usize, j: usize, w: Param) -> &'static str {
    match i {
        0..=2 if w.max < 0 => "jagged_peaks",
        0..=2 => "frozen_peaks",
        3 => "stony_peaks",
        _ => pick_badlands(j, w),
    }
}

fn pick_slope(i: usize, j: usize, w: Param) -> &'static str {
    match (i, j) {
        (3.., _) => pick_plateau(i, j, w),
        (_, 0 | 1) => "snowy_slopes",
        _ => "grove",
    }
}

fn pick_shattered(i: usize, j: usize, w: Param) -> &'static str {
    if SHATTERED[i][j].is_empty() { pick_middle(i, j, w) } else { SHATTERED[i][j] }
}
