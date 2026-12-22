//! Scattered features: desert pyramids, jungle temples, witch huts and igloos, written from
//! Helix's overworld/scattered.go (BDS 1.26.52). They share one placement
//! (RandomScatteredLargeFeature: sub_4E86130, chunk test sub_4E86B40, start sub_4E86DE0) and
//! pick the building by the biome at the start chunk's middle. The pieces are built in code
//! (desert pyramid sub_4E8B6F0, jungle temple sub_4E905B0, witch hut sub_4E98530) except the
//! igloo, which places templates (sub_4E9A2C0).
//!
//! Bedrock differs from Java here, and the differences are kept: no building is ever turned
//! (the igloo turns its templates instead); a piece's height comes from the top solid block,
//! stopping at water; the witch hut stands a block higher and clears its upper box first; the
//! pyramid's west upper wall runs to z 18 and its first two entrance blocks are default
//! sandstone stairs; jungle temple vines face all four sides; an igloo basement has
//! nextInt(8) + 4 ladder sections; and the witch hut's cauldron holds a random potion.
//!
//! BDS builds a piece in every chunk it reaches, each with its own population-seeded random.
//! The piece's height is fixed by the first chunk that builds it; here, as in Helix, that's the
//! start chunk.

use super::{Build, Structures, Target, Terrain};
use crate::overworld::SEA_LEVEL;
use crate::overworld::aquifer::{NO_SURFACE, preliminary_surface};
use crate::overworld::feature::EntityKind;
use crate::rand::{Mt, Xoroshiro, position_seed, seed_128};
use crate::structure::convert::Prop;
use crate::structure::{BlockBox, Grid, MobSpawn, population_seed, rotate_pos};

/// The linear spread all four share (sub_4E86B40).
pub(super) const GRID: Grid = Grid { spacing: 32, separation: 8, salt: 14_357_617 };

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    DesertPyramid,
    JungleTemple,
    WitchHut,
    Igloo,
}

/// The kinds' names, as `Dimension.getGeneratedStructures` gives them.
pub(super) const NAMES: [&str; 4] =
    ["minecraft:desert_pyramid", "minecraft:jungle_pyramid", "minecraft:swamp_hut", "minecraft:igloo"];

impl Kind {
    /// Its name, as `Dimension.getGeneratedStructures` gives it.
    pub(super) fn name(self) -> &'static str {
        match self {
            Kind::DesertPyramid => NAMES[0],
            Kind::JungleTemple => NAMES[1],
            Kind::WitchHut => NAMES[2],
            Kind::Igloo => NAMES[3],
        }
    }
}

/// The biomes each kind starts in (sub_4E86130 lists them, sub_4E86DE0 maps them to kinds).
pub(super) const BIOMES: [(&str, Kind); 9] = [
    ("desert", Kind::DesertPyramid),
    ("desert_hills", Kind::DesertPyramid),
    ("jungle", Kind::JungleTemple),
    ("jungle_hills", Kind::JungleTemple),
    ("swampland", Kind::WitchHut),
    ("swampland_mutated", Kind::WitchHut),
    ("ice_plains", Kind::Igloo),
    ("cold_taiga", Kind::Igloo),
    ("snowy_slopes", Kind::Igloo),
];

impl Kind {
    /// The piece's size: x, y, z.
    pub(super) fn size(self) -> [i32; 3] {
        match self {
            Self::DesertPyramid => [21, 15, 21],
            Self::JungleTemple => [12, 10, 15],
            Self::WitchHut => [7, 7, 9],
            Self::Igloo => [7, 5, 8],
        }
    }
}

/// The witch hut cauldron's potions by nextInt(100): water breathing under 10, fire resistance
/// under 15, swiftness under 30, slowness under 40, poison under 65, weakness under 75, else
/// healing (sub_4E98530), as Bedrock potion ids.
const HUT_POTIONS: [(i32, i16); 7] =
    [(10, 19), (15, 12), (30, 14), (40, 17), (65, 25), (75, 34), (100, 21)];

const PYRAMID_LOOT: &str = "loot_tables/chests/desert_pyramid.json";
const PYRAMID_SAND_LOOT: &str = "loot_tables/entities/desert_pyramid_brushable_block.json";
const TEMPLE_LOOT: &str = "loot_tables/chests/jungle_temple.json";
const TRAP_LOOT: &str = "loot_tables/chests/dispenser_trap.json";
const IGLOO_LOOT: &str = "loot_tables/chests/igloo_chest.json";

impl Structures {
    fn scatter_kind_at(&self, t: &Terrain<'_>, x: i32, y: i32, z: i32) -> Option<Kind> {
        self.scatter_kinds.get(usize::from(t.biome_at(x, y, z))).copied().flatten()
    }

    /// The kind of the scattered feature starting in a chunk, if one does.
    pub(super) fn scattered_at(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Option<Kind> {
        let (rx, rz) = GRID.region(chunk_x, chunk_z);
        if GRID.linear(self.seed, rx, rz) != (chunk_x, chunk_z) {
            return None;
        }
        *self.scattered.get((chunk_x, chunk_z), super::START_CACHE, || {
            // The test reads the biome at the preliminary surface (0 if there is none), the
            // start at the same level (1 if there is none).
            let y = preliminary_surface(&t.column(chunk_x * 4, chunk_z * 4));
            let (test, start) = if y == NO_SURFACE { (0, 1) } else { (y, y) };
            let (x, z) = (chunk_x * 16 + 8, chunk_z * 16 + 8);
            self.scatter_kind_at(t, x, test, z)?;
            // No column of the chunk may be below sea level.
            if (t.filled_min_height)(chunk_x, chunk_z) < SEA_LEVEL {
                return None;
            }
            self.scatter_kind_at(t, x, start, z)
        })
    }

    /// The bottom of a piece started in a chunk, from the start chunk's terrain: the lowest top
    /// in the chunk minus nextInt(3) for a desert pyramid (sub_4E8B6F0), the average top for the
    /// others (sub_4E8B570) plus 1 for a hut, minus 1 for an igloo. Tops under 0 count as 0.
    pub(super) fn scattered_y(&self, t: &Terrain<'_>, kind: Kind, chunk_x: i32, chunk_z: i32) -> i32 {
        let start = (t.raw)(chunk_x, chunk_z);
        let (x0, z0) = (chunk_x * 16, chunk_z * 16);
        let size = kind.size();
        let (x1, z1) = ((x0 + size[0] - 1).min(x0 + 15), (z0 + size[2] - 1).min(z0 + 15));
        let columns = (z0..=z1).flat_map(|z| (x0..=x1).map(move |x| (x, z)));
        if kind == Kind::DesertPyramid {
            let mut random = Mt::new(population_seed(self.seed, chunk_x, chunk_z));
            let lowest =
                columns.map(|(x, z)| self.top_solid(&start, x, z, true)).min().unwrap_or(0);
            return lowest - random.int_n(3);
        }
        let (mut sum, mut n) = (0, 0);
        for (x, z) in columns {
            sum += self.top_solid(&start, x, z, true).max(0);
            n += 1;
        }
        match kind {
            Kind::WitchHut => sum / n + 1,
            Kind::Igloo => sum / n - 1,
            _ => sum / n,
        }
    }

    /// Writes the scattered features that reach a chunk: a desert pyramid reaches one chunk
    /// east and south, an igloo's turned templates one chunk around.
    pub(super) fn place_scattered(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        for sx in chunk_x - 1..=chunk_x + 1 {
            for sz in chunk_z - 1..=chunk_z + 1 {
                let Some(kind) = self.scattered_at(t, sx, sz) else { continue };
                let reaches = match kind {
                    Kind::JungleTemple | Kind::WitchHut => sx == chunk_x && sz == chunk_z,
                    Kind::DesertPyramid => sx <= chunk_x && sz <= chunk_z,
                    Kind::Igloo => true,
                };
                if reaches {
                    self.build_scattered(t, chunk_x, chunk_z, sx, sz, kind, target);
                }
            }
        }
    }

    fn build_scattered(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        sx: i32,
        sz: i32,
        kind: Kind,
        target: &mut Target,
    ) {
        // The height comes from the start chunk. BDS fixes it in whichever chunk builds the
        // piece first, so it follows the order chunks load: of two BDS runs of seed 12345 that
        // loaded the desert pyramid at chunk -141 41 in opposite orders, one matches this
        // block for block and the other sits the pyramid elsewhere (1,550 blocks apart).
        let y = self.scattered_y(t, kind, sx, sz);
        let mut b = self.build(target, chunk_x, chunk_z);
        b.origin = [sx * 16, y, sz * 16];
        if kind == Kind::Igloo {
            // Only the start chunk builds the igloo (its piece fits in it), writing its
            // templates whole.
            b.random.reseed(population_seed(self.seed, sx, sz));
            let start = (t.raw)(sx, sz);
            b.igloo(self.top_solid(&start, sx * 16, sz * 16, false) - 1);
            return;
        }
        b.random.reseed(population_seed(self.seed, chunk_x, chunk_z));
        match kind {
            Kind::DesertPyramid => b.desert_pyramid(),
            Kind::JungleTemple => b.jungle_temple(),
            _ => b.witch_hut(),
        }
    }
}

impl Build<'_> {
    fn tripwire_hook(&self, direction: i32, attached: bool) -> u16 {
        self.s.state(
            "tripwire_hook",
            &[("attached_bit", Prop::Bool(attached)), ("direction", Prop::Int(direction))],
        )
    }

    /// A desert pyramid (sub_4E8B6F0): Java 1.20's layout with its archaeology cellar.
    fn desert_pyramid(&mut self) {
        // The height offset, already taken from the start chunk.
        self.random.int_n(3);
        let s = self.s;
        let (w, d) = (21, 21);
        let sandstone = s.id("sandstone");
        let (cut, chiseled) = (s.id("cut_sandstone"), s.id("chiseled_sandstone"));
        let (orange, blue, air) = (s.id("orange_terracotta"), s.id("blue_terracotta"), s.world.air);
        self.fill_with([0, -4, 0], [w - 1, 0, d - 1], sandstone);
        for i in 1..=9 {
            self.fill_with([i, i, i], [w - 1 - i, i, d - 1 - i], sandstone);
            self.fill_with([i + 1, i, i + 1], [w - 2 - i, i, d - 2 - i], air);
        }
        for x in 0..w {
            for z in 0..d {
                self.fill_down(sandstone, x, -5, z);
            }
        }
        let stairs = |b: &Self, d| b.stairs("sandstone_stairs", d);
        let (s3, s2, s0, s1) = (stairs(self, 3), stairs(self, 2), stairs(self, 0), stairs(self, 1));
        self.fill([0, 0, 0], [4, 9, 4], sandstone, air, false);
        self.fill_with([1, 10, 1], [3, 10, 3], sandstone);
        self.put(s3, 2, 10, 0);
        self.put(s2, 2, 10, 4);
        self.put(s0, 0, 10, 2);
        self.put(s1, 4, 10, 2);
        self.fill([w - 5, 0, 0], [w - 1, 9, 4], sandstone, air, false);
        self.fill_with([w - 4, 10, 1], [w - 2, 10, 3], sandstone);
        self.put(s3, w - 3, 10, 0);
        self.put(s2, w - 3, 10, 4);
        self.put(s0, w - 5, 10, 2);
        self.put(s1, w - 1, 10, 2);
        self.fill([8, 0, 0], [12, 4, 4], sandstone, air, false);
        self.fill_with([9, 1, 0], [11, 3, 4], air);
        for [x, y, z] in
            [[9, 1, 1], [9, 2, 1], [9, 3, 1], [10, 3, 1], [11, 3, 1], [11, 2, 1], [11, 1, 1]]
        {
            self.put(cut, x, y, z);
        }
        self.fill([4, 1, 1], [8, 3, 3], sandstone, air, false);
        self.fill_with([4, 1, 2], [8, 2, 2], air);
        self.fill([12, 1, 1], [16, 3, 3], sandstone, air, false);
        self.fill_with([12, 1, 2], [16, 2, 2], air);
        self.fill_with([5, 4, 5], [w - 6, 4, d - 6], sandstone);
        self.fill_with([9, 4, 9], [11, 4, 11], air);
        for [x, z] in [[8, 8], [12, 8], [8, 12], [12, 12]] {
            self.fill([x, 1, z], [x, 3, z], cut, sandstone, false);
        }
        self.fill_with([1, 1, 5], [4, 4, 11], sandstone);
        self.fill_with([w - 5, 1, 5], [w - 2, 4, 11], sandstone);
        self.fill_with([6, 7, 9], [6, 7, 11], sandstone);
        self.fill_with([w - 7, 7, 9], [w - 7, 7, 11], sandstone);
        self.fill_with([5, 5, 9], [5, 7, 11], cut);
        self.fill_with([w - 6, 5, 9], [w - 6, 7, 11], cut);
        self.put(air, 5, 5, 10);
        self.put(air, 5, 6, 10);
        self.put(air, 6, 6, 10);
        self.put(air, w - 6, 5, 10);
        self.put(air, w - 6, 6, 10);
        self.put(air, w - 7, 6, 10);
        self.fill_with([2, 4, 4], [2, 6, 4], air);
        self.fill_with([w - 3, 4, 4], [w - 3, 6, 4], air);
        self.put(s3, 2, 4, 5);
        self.put(s3, 2, 3, 4);
        self.put(s3, w - 3, 4, 5);
        self.put(s3, w - 3, 3, 4);
        self.fill_with([1, 1, 3], [2, 2, 3], sandstone);
        self.fill_with([w - 3, 1, 3], [w - 2, 2, 3], sandstone);
        let plain = s.id("sandstone_stairs");
        let slab = s.id("sandstone_slab");
        self.put(plain, 1, 1, 2);
        self.put(plain, w - 2, 1, 2);
        self.put(slab, 1, 2, 2);
        self.put(slab, w - 2, 2, 2);
        self.put(s1, 2, 1, 2);
        self.put(s0, w - 3, 1, 2);
        self.fill_with([4, 3, 5], [4, 3, 18], sandstone);
        self.fill_with([w - 5, 3, 5], [w - 5, 3, 17], sandstone);
        self.fill_with([3, 1, 5], [4, 2, 16], air);
        self.fill_with([w - 6, 1, 5], [w - 5, 2, 16], air);
        for z in (5..=17).step_by(2) {
            self.put(cut, 4, 1, z);
            self.put(chiseled, 4, 2, z);
            self.put(cut, w - 5, 1, z);
            self.put(chiseled, w - 5, 2, z);
        }
        let floor = [
            [10, 7],
            [10, 8],
            [9, 9],
            [11, 9],
            [8, 10],
            [12, 10],
            [7, 10],
            [13, 10],
            [9, 11],
            [11, 11],
            [10, 12],
            [10, 13],
        ];
        for [x, z] in floor {
            self.put(orange, x, 0, z);
        }
        self.put(blue, 10, 0, 10);
        // The towers' faces: rows y 2 to 8 of three blocks.
        let rows = [
            [cut, orange, cut],
            [cut, orange, cut],
            [orange, chiseled, orange],
            [cut, orange, cut],
            [orange, chiseled, orange],
            [orange, orange, orange],
            [cut, cut, cut],
        ];
        for x in [0, w - 1] {
            for (i, row) in rows.iter().enumerate() {
                for (k, &block) in row.iter().enumerate() {
                    self.put(block, x, i as i32 + 2, k as i32 + 1);
                }
            }
        }
        for x in [2, w - 3] {
            for (i, row) in rows.iter().enumerate() {
                for (k, &block) in row.iter().enumerate() {
                    self.put(block, x + k as i32 - 1, i as i32 + 2, 0);
                }
            }
        }
        self.fill_with([8, 4, 0], [12, 6, 0], cut);
        self.put(air, 8, 6, 0);
        self.put(air, 12, 6, 0);
        self.put(orange, 9, 5, 0);
        self.put(chiseled, 10, 5, 0);
        self.put(orange, 11, 5, 0);
        // The treasure room and its trap.
        self.fill_with([8, -14, 8], [12, -11, 12], cut);
        self.fill_with([8, -10, 8], [12, -10, 12], chiseled);
        self.fill_with([8, -9, 8], [12, -9, 12], cut);
        self.fill_with([8, -8, 8], [12, -1, 12], sandstone);
        self.fill_with([9, -11, 9], [11, -1, 11], air);
        self.put(s.id("stone_pressure_plate"), 10, -11, 10);
        self.fill([9, -13, 9], [11, -13, 11], s.id("tnt"), air, false);
        for [x, z] in [[8, 10], [12, 10], [10, 8], [10, 12]] {
            let (ox, oz) = (x + (x - 10) / 2, z + (z - 10) / 2);
            self.put(air, x, -11, z);
            self.put(air, x, -10, z);
            self.put(chiseled, ox, -10, oz);
            self.put(cut, ox, -11, oz);
        }
        self.chest(10, -11, 12, 2, PYRAMID_LOOT);
        self.chest(8, -11, 10, 5, PYRAMID_LOOT);
        self.chest(10, -11, 8, 3, PYRAMID_LOOT);
        self.chest(12, -11, 10, 4, PYRAMID_LOOT);
        self.desert_cellar();
    }

    /// The archaeology cellar, the second half of sub_4E8B6F0.
    fn desert_cellar(&mut self) {
        // BDS skips the cellar for worlds of older base game versions (byte_F4A2978 and its
        // version test); every world Basalt makes is new, so it always gets one.
        let s = self.s;
        let (sand, sandstone) = (s.id("sand"), s.id("sandstone"));
        let (cut, chiseled) = (s.id("cut_sandstone"), s.id("chiseled_sandstone"));
        let (orange, blue) = (s.id("orange_terracotta"), s.id("blue_terracotta"));
        // nextBoolean is bit 27 of the output (Random vfunc +40, sub_8A5AA20).
        let flip = self.random.next_u32() & 0x800_0000 != 0;
        let s1 = self.stairs("sandstone_stairs", 1);
        self.put(s1, 13, -1, 17);
        self.put(s1, 14, -2, 17);
        self.put(s1, 15, -3, 17);
        for x in 12..=16 {
            self.put(sand, x, 0, 17);
        }
        self.put(sand, 14, -1, 17);
        let (a, c) = if flip { (sand, sandstone) } else { (sandstone, sand) };
        self.put(a, 15, -1, 17);
        self.put(c, 16, -1, 17);
        self.put(sand, 15, -2, 17);
        self.put(sandstone, 16, -2, 17);
        self.put(sand, 16, -3, 17);
        for (y, block) in [(-3, cut), (-2, chiseled), (-1, cut)] {
            self.fill([13, y, 10], [13, y, 15], block, block, true);
            self.fill([19, y, 10], [19, y, 15], block, block, true);
            self.fill([13, y, 10], [19, y, 11], block, block, true);
            self.fill([13, y, 16], [19, y, 16], block, block, true);
        }
        // The cellar's own random, seeded from its corner (Mth.getSeed of (16, -4, 13)) into a
        // Xoroshiro128++.
        let [x0, y0, z0] = self.origin;
        let (lo, hi) = seed_128(position_seed(x0 + 16, y0 - 4, z0 + 13));
        let mut cellar = Xoroshiro::new(lo, hi);
        let mut spots = Vec::new();
        for y in -3..=-1 {
            for x in 14..=18 {
                for z in 11..=15 {
                    self.put(sand, x, y, z);
                    spots.push([x, y, z]);
                }
            }
        }
        for x in 14..=18 {
            for z in 11..=15 {
                let block = if cellar.int_n(3) == 0 { sandstone } else { sand };
                self.put(block, x, 0, z);
            }
        }
        self.put(blue, 16, -4, 13);
        for [x, z] in [
            [17, 14],
            [17, 12],
            [15, 14],
            [15, 12],
            [18, 13],
            [14, 13],
            [16, 15],
            [16, 11],
            [19, 13],
        ] {
            self.put(orange, x, -4, z);
        }
        self.cellar_pillar(&mut spots, sand, 19, 13);
        self.put(cut, 20, -3, 13);
        self.put(chiseled, 20, -2, 13);
        self.put(orange, 13, -4, 13);
        self.cellar_pillar(&mut spots, sand, 13, 13);
        self.put(cut, 12, -3, 13);
        self.put(chiseled, 12, -2, 13);
        self.put(orange, 16, -4, 16);
        self.cellar_pillar(&mut spots, sand, 16, 16);
        self.put(orange, 16, -4, 10);
        self.cellar_pillar(&mut spots, sand, 16, 10);
        self.put(cut, 16, -3, 9);
        self.put(chiseled, 16, -2, 9);
        let count = (cellar.int_n(3) as usize + 5).min(spots.len());
        for i in 1..spots.len() {
            let j = cellar.int_n(i as i32 + 1) as usize;
            spots.swap(i, j);
        }
        let suspicious = s.world.suspicious_sand;
        for &spot in spots.iter().take(count.max(1)) {
            self.suspicious_sand(&mut cellar, suspicious, spot);
        }
        let x = cellar.int_n(5) + 14;
        let z = cellar.int_n(5) + 11;
        self.suspicious_sand(&mut cellar, suspicious, [x, 0, z]);
    }

    /// The two sand blocks of a cellar pillar, both suspicious sand spots.
    fn cellar_pillar(&mut self, spots: &mut Vec<[i32; 3]>, sand: u16, x: i32, z: i32) {
        self.put(sand, x, -3, z);
        spots.push([x, -3, z]);
        self.put(sand, x, -2, z);
        spots.push([x, -2, z]);
    }

    /// Suspicious sand with its loot seed drawn from the cellar's random, only when the block
    /// went in.
    fn suspicious_sand(&mut self, cellar: &mut Xoroshiro, block: u16, [x, y, z]: [i32; 3]) {
        if self.put(block, x, y, z) {
            self.loot(x, y, z, PYRAMID_SAND_LOOT, |_| cellar.next_u64() as u32 as i32);
        }
    }

    /// A jungle temple (sub_4E905B0), Java's layout.
    fn jungle_temple(&mut self) {
        let s = self.s;
        let (w, d) = (12, 15);
        let (air, mossy) = (s.world.air, s.world.mossy_cobblestone);
        let red = s.id("redstone_wire");
        self.fill_moss([0, -4, 0], [w - 1, 0, d - 1]);
        for [x0, y0, z0, x1, y1, z1] in [
            [2, 1, 2, 9, 2, 2],
            [2, 1, 12, 9, 2, 12],
            [2, 1, 3, 2, 2, 11],
            [9, 1, 3, 9, 2, 11],
            [1, 3, 1, 10, 6, 1],
            [1, 3, 13, 10, 6, 13],
            [1, 3, 2, 1, 6, 12],
            [10, 3, 2, 10, 6, 12],
            [2, 3, 2, 9, 3, 12],
            [2, 6, 2, 9, 6, 12],
            [3, 7, 3, 8, 7, 11],
            [4, 8, 4, 7, 8, 10],
        ] {
            self.fill_moss([x0, y0, z0], [x1, y1, z1]);
        }
        self.fill_with([3, 1, 3], [8, 2, 11], air);
        self.fill_with([4, 3, 6], [7, 3, 9], air);
        self.fill_with([2, 4, 2], [9, 5, 12], air);
        self.fill_with([4, 6, 5], [7, 6, 9], air);
        self.fill_with([5, 7, 6], [6, 7, 8], air);
        self.fill_with([5, 1, 2], [6, 2, 2], air);
        self.fill_with([5, 2, 12], [6, 2, 12], air);
        self.fill_with([5, 5, 1], [6, 5, 1], air);
        self.fill_with([5, 5, 13], [6, 5, 13], air);
        self.put(air, 1, 5, 5);
        self.put(air, 10, 5, 5);
        self.put(air, 1, 5, 9);
        self.put(air, 10, 5, 9);
        for z in [0, 14] {
            for x in [2, 4, 7, 9] {
                self.fill_moss([x, 4, z], [x, 5, z]);
            }
        }
        self.fill_moss([5, 6, 0], [6, 6, 0]);
        for x in [0, 11] {
            for z in (2..=12).step_by(2) {
                self.fill_moss([x, 4, z], [x, 5, z]);
            }
            self.fill_moss([x, 6, 5], [x, 6, 5]);
            self.fill_moss([x, 6, 9], [x, 6, 9]);
        }
        for [x0, y0, z0, x1, y1, z1] in [
            [2, 7, 2, 2, 9, 2],
            [9, 7, 2, 9, 9, 2],
            [2, 7, 12, 2, 9, 12],
            [9, 7, 12, 9, 9, 12],
            [4, 9, 4, 4, 9, 4],
            [7, 9, 4, 7, 9, 4],
            [4, 9, 10, 4, 9, 10],
            [7, 9, 10, 7, 9, 10],
            [5, 9, 7, 6, 9, 7],
        ] {
            self.fill_moss([x0, y0, z0], [x1, y1, z1]);
        }
        let stairs = |b: &Self, d| b.stairs("stone_stairs", d);
        let (s3, s2, s0, s1) = (stairs(self, 3), stairs(self, 2), stairs(self, 0), stairs(self, 1));
        self.put(s3, 5, 9, 6);
        self.put(s3, 6, 9, 6);
        self.put(s2, 5, 9, 8);
        self.put(s2, 6, 9, 8);
        for [x, y, z] in [
            [4, 0, 0],
            [5, 0, 0],
            [6, 0, 0],
            [7, 0, 0],
            [4, 1, 8],
            [4, 2, 9],
            [4, 3, 10],
            [7, 1, 8],
            [7, 2, 9],
            [7, 3, 10],
        ] {
            self.put(s3, x, y, z);
        }
        self.fill_moss([4, 1, 9], [4, 1, 9]);
        self.fill_moss([7, 1, 9], [7, 1, 9]);
        self.fill_moss([4, 1, 10], [7, 2, 10]);
        self.fill_moss([5, 4, 5], [6, 4, 5]);
        self.put(s0, 4, 4, 5);
        self.put(s1, 7, 4, 5);
        for i in 0..4 {
            self.put(s2, 5, -i, 6 + i);
            self.put(s2, 6, -i, 6 + i);
            self.fill_with([5, -i, 7 + i], [6, -i, 9 + i], air);
        }
        self.fill_with([1, -3, 12], [10, -1, 13], air);
        self.fill_with([1, -3, 1], [3, -1, 13], air);
        self.fill_with([1, -3, 1], [9, -1, 5], air);
        for z in (1..=13).step_by(2) {
            self.fill_moss([1, -3, z], [1, -2, z]);
        }
        for z in (2..=12).step_by(2) {
            self.fill_moss([1, -1, z], [3, -1, z]);
        }
        self.fill_moss([2, -2, 1], [5, -2, 1]);
        self.fill_moss([7, -2, 1], [9, -2, 1]);
        self.fill_moss([6, -3, 1], [6, -3, 1]);
        self.fill_moss([6, -1, 1], [6, -1, 1]);
        // The tripwire traps. Hooks, levers, pistons and repeaters keep the direction given
        // (sub_D254F10 leaves them alone); placed wire joins its neighbours, as BDS updates it.
        let wire = |b: &Self, a: &str, c: &str| {
            let props =
                [("attached_bit", Prop::Bool(true)), (a, Prop::Bool(true)), (c, Prop::Bool(true))];
            b.s.state("trip_wire", &props)
        };
        let wire_x = wire(self, "minecraft:connection_east", "minecraft:connection_west");
        let wire_z = wire(self, "minecraft:connection_north", "minecraft:connection_south");
        // VineBlock's all-sides constant (dword_F60D6C0).
        let vine = s.state("vine", &[("vine_direction_bits", Prop::Int(15))]);
        self.put(self.tripwire_hook(3, true), 1, -3, 8);
        self.put(self.tripwire_hook(1, true), 4, -3, 8);
        self.put(wire_x, 2, -3, 8);
        self.put(wire_x, 3, -3, 8);
        for z in (1..=7).rev() {
            self.put(red, 5, -3, z);
        }
        self.put(red, 4, -3, 1);
        self.put(mossy, 3, -3, 1);
        self.dispenser(3, -2, 1, 3, TRAP_LOOT);
        self.put(vine, 3, -2, 2);
        // This pair is built from the plain hook, not the attached one.
        self.put(self.tripwire_hook(0, false), 7, -3, 1);
        self.put(self.tripwire_hook(2, false), 7, -3, 5);
        self.put(wire_z, 7, -3, 2);
        self.put(wire_z, 7, -3, 3);
        self.put(wire_z, 7, -3, 4);
        self.put(red, 8, -3, 6);
        self.put(red, 9, -3, 6);
        self.put(red, 9, -3, 5);
        self.put(mossy, 9, -3, 4);
        self.put(red, 9, -2, 4);
        self.dispenser(9, -2, 3, 4, TRAP_LOOT);
        self.put(vine, 8, -1, 3);
        self.put(vine, 8, -2, 3);
        self.chest(8, -3, 3, 4, TEMPLE_LOOT);
        for [x, y, z] in [
            [9, -3, 2],
            [8, -3, 1],
            [4, -3, 5],
            [5, -2, 5],
            [5, -1, 5],
            [6, -3, 5],
            [7, -2, 5],
            [7, -1, 5],
            [8, -3, 5],
        ] {
            self.put(mossy, x, y, z);
        }
        self.fill_moss([9, -1, 1], [9, -1, 5]);
        self.fill_with([8, -3, 8], [10, -1, 10], air);
        let bricks = s.id("chiseled_stone_bricks");
        let lever = s.state("lever", &[("lever_direction", Prop::Text("south"))]);
        for x in 8..=10 {
            self.put(bricks, x, -2, 11);
        }
        for x in 8..=10 {
            self.put(lever, x, -2, 12);
        }
        self.fill_moss([8, -3, 8], [8, -3, 10]);
        self.fill_moss([10, -3, 8], [10, -3, 10]);
        self.put(mossy, 10, -2, 9);
        self.put(red, 8, -2, 9);
        self.put(red, 8, -2, 10);
        self.put(red, 10, -1, 9);
        self.put(s.state("sticky_piston", &[("facing_direction", Prop::Int(1))]), 9, -2, 8);
        let piston = s.state("sticky_piston", &[("facing_direction", Prop::Int(5))]);
        self.put(piston, 10, -2, 8);
        self.put(piston, 10, -1, 8);
        self.put(s.state("unpowered_repeater", &[("direction", Prop::Int(0))]), 10, -2, 10);
        self.chest(9, -3, 10, 3, TEMPLE_LOOT);
    }

    /// A witch hut (sub_4E98530).
    fn witch_hut(&mut self) {
        let s = self.s;
        let air = s.world.air;
        let (planks, log, fence) = (s.id("spruce_planks"), s.id("oak_log"), s.id("oak_fence"));
        self.fill([0, 2, 0], [6, 3, 8], air, air, true);
        for [x0, y0, z0, x1, y1, z1] in [
            [1, 1, 1, 5, 1, 7],
            [1, 5, 2, 5, 5, 7],
            [2, 1, 0, 4, 1, 0],
            [2, 2, 2, 3, 4, 2],
            [1, 2, 3, 1, 4, 6],
            [5, 2, 3, 5, 4, 6],
            [2, 2, 7, 4, 4, 7],
        ] {
            self.fill_with([x0, y0, z0], [x1, y1, z1], planks);
        }
        for [x, z] in [[1, 2], [5, 2], [1, 7], [5, 7]] {
            self.fill_with([x, 0, z], [x, 4, z], log);
        }
        self.put(fence, 2, 3, 2);
        self.put(fence, 3, 3, 7);
        self.put(air, 1, 3, 4);
        self.put(air, 5, 3, 4);
        self.put(air, 5, 3, 5);
        if self.put(s.id("flower_pot"), 1, 3, 5) {
            let p = self.world(1, 3, 5);
            if self.entity_here(p).is_some() {
                self.push_entity(
                    p,
                    EntityKind::FlowerPot { plant: Some("minecraft:red_mushroom") },
                );
            }
        }
        self.put(planks, 4, 4, 2);
        self.put(s.id("crafting_table"), 3, 2, 6);
        // The cauldron: 2, 4 or 6 levels of water holding a random potion.
        let p = self.world(4, 2, 6);
        if self.bounds.contains(p) && s.name(self.get(4, 2, 6)) != "minecraft:cauldron" {
            let level = 2 * self.random.int_n(3) + 2;
            self.put(s.state("cauldron", &[("fill_level", Prop::Int(level))]), 4, 2, 6);
            if self.entity_here(p).is_some() {
                let n = self.random.int_n(100);
                let potion = HUT_POTIONS.iter().find(|&&(below, _)| n < below).map(|&(_, id)| id);
                self.push_entity(p, EntityKind::Cauldron { potion });
            }
        }
        self.put(fence, 1, 2, 1);
        self.put(fence, 5, 2, 1);
        let stairs = |b: &Self, d| b.stairs("spruce_stairs", d);
        let (north, west, east, south) =
            (stairs(self, 3), stairs(self, 0), stairs(self, 1), stairs(self, 2));
        self.fill_with([0, 5, 1], [6, 5, 1], north);
        self.fill_with([0, 5, 2], [0, 5, 7], west);
        self.fill_with([6, 5, 2], [6, 5, 7], east);
        self.fill_with([0, 5, 8], [6, 5, 8], south);
        for [x, z] in [[1, 2], [5, 2], [1, 7], [5, 7]] {
            self.fill_down(log, x, -1, z);
        }
    }

    /// An igloo (sub_4E9A2C0) at height `y`: its top, and half the time a basement under a
    /// trapdoor, nextInt(8) + 4 ladder sections down. The templates turn about their corner.
    fn igloo(&mut self, y: i32) {
        let rotation = self.random.int_n(4) as u8;
        let origin = [self.origin[0], y, self.origin[2]];
        if self.random.double() < 0.5 {
            self.template("igloo/igloo_top_no_trapdoor", origin, rotation);
            return;
        }
        self.template("igloo/igloo_top_trapdoor", origin, rotation);
        let n = self.random.int_n(8) + 4;
        // Each section sits where its connection point meets the top's (sub_D2B50C0: both
        // points turned, then subtracted).
        for k in 0..n.max(1) {
            let at = section(origin, rotation, [3, -1 - 3 * k, 5], [1, 2, 1]);
            self.template("igloo/igloo_middle", at, rotation);
        }
        let bottom = section(origin, rotation, [3, -3 * n - 1, 5], [3, 5, 7]);
        for marker in self.template("igloo/igloo_bottom", bottom, rotation) {
            // BDS's igloo still places the old villager and zombie villager (1.26.60
            // sub_5383130: types 0x100030F, 0x30B2C).
            let mob = match marker.name.as_str() {
                "Villager" => Some("minecraft:villager"),
                "Zombie Villager" => Some("minecraft:zombie_villager"),
                _ => None,
            };
            if let Some(mob) = mob {
                if self.bounds.contains(marker.pos) {
                    self.base.mobs.push(MobSpawn::at(marker.pos, mob, "", "structure"));
                }
                continue;
            }
            if marker.name != "chest" {
                continue;
            }
            // The chest under the marker gets its loot.
            let loot_seed = (self.random.next_u32() >> 1) as i32;
            let p = [marker.pos[0], marker.pos[1] - 1, marker.pos[2]];
            for entity in self.base.entities.iter_mut().filter(|e| e.position == p) {
                entity.kind = entity.kind.with_loot(IGLOO_LOOT, loot_seed);
            }
        }
    }
}

/// Where an igloo section goes so that its connection point `c` meets point `a` of the section
/// above, both turned.
fn section(origin: [i32; 3], rotation: u8, a: [i32; 3], c: [i32; 3]) -> [i32; 3] {
    let (ra, rc) = (rotate_pos(a, rotation), rotate_pos(c, rotation));
    [0, 1, 2].map(|i| origin[i] + ra[i] - rc[i])
}

impl Structures {
    /// The boxes of the scattered features reaching a chunk.
    pub(super) fn scattered_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        self.scattered_named(t, chunk_x, chunk_z, &mut |_, b| f(b));
    }

    /// [`Self::scattered_boxes`] with each one's name.
    pub(super) fn scattered_named(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&'static str, &BlockBox),
    ) {
        for sx in chunk_x - 1..=chunk_x + 1 {
            for sz in chunk_z - 1..=chunk_z + 1 {
                let Some(kind) = self.scattered_at(t, sx, sz) else { continue };
                let y = self.scattered_y(t, kind, sx, sz);
                let s = kind.size();
                let (x, z) = (sx * 16, sz * 16);
                f(kind.name(), &BlockBox::new([x, y, z], [x + s[0] - 1, y + s[1] - 1, z + s[2] - 1]));
            }
        }
    }
}
