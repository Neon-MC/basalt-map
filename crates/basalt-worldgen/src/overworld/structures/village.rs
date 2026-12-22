//! Villages, written from Helix's overworld/village.go and jigsaw.go (BDS 1.26.52: placement
//! sub_4FBB600 and sub_4FBB850; the jigsaw assembly's start sub_D2B36D0, loop sub_D2B3CB0 and
//! fit sub_D2B4120). Shuffles are BDS's forward one: for i = 1 to n - 1, j = draw % (i + 1).

use std::sync::Arc;

use super::adjust::{Beard, registers};
use super::{Structures, Target, Terrain};
use crate::overworld::aquifer::preliminary_surface;
use crate::overworld::feature::FeatureWorld;
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::rand::Mt;
use crate::structure::jigsaw::{Element, Piece, Pool, element_template};
use crate::structure::{
    BlockBox, Grid, Jigsaw, jigsaw_step, opposite, population_seed, rotate_facing, shuffle,
    template_box,
};

/// The triangular spread for worlds of base game 1.18.0 and later; older ones use 27 and 10
/// (sub_523B5C0).
pub(super) const GRID: Grid = Grid { spacing: 34, separation: 8, salt: 10_387_312 };

/// An assembled village and the box around its pieces.
pub(super) struct Village {
    pub(super) pieces: Vec<Arc<Piece>>,
    bounds: BlockBox,
}

/// The joints of an old template's vertical jigsaw have no top: it keeps north before the turn.
fn top(top: &str, rotation: u8) -> &str {
    if !top.is_empty() {
        return top;
    }
    rotate_facing("north", rotation)
}

/// The name a village jigsaw is joined by: its name, or in an old template its attachment type.
fn joined_by(j: &Jigsaw) -> &str {
    if j.name.is_empty() { &j.attachment } else { &j.name }
}

/// The name a village jigsaw joins: its target, or else its own name.
fn joins(j: &Jigsaw) -> &str {
    if j.target.is_empty() { joined_by(j) } else { &j.target }
}

/// Whether two boxes share a column, touching counting: BDS tests village pieces in x and z
/// only.
fn overlaps(a: &BlockBox, b: &BlockBox) -> bool {
    a.max[0] >= b.min[0] && a.min[0] <= b.max[0] && a.max[2] >= b.min[2] && a.min[2] <= b.max[2]
}

struct Assembly<'a> {
    s: &'a Structures,
    random: Mt,
    height: &'a dyn Fn(i32, i32) -> i32,
    max_depth: usize,
    pieces: Vec<Arc<Piece>>,
}

impl Assembly<'_> {
    fn pool(&self, name: &str) -> Option<Arc<Pool>> {
        self.s.villages_data.pools.get(name).cloned()
    }

    /// The four turns in BDS's order (sub_D2B3520): 1, 2, 3, 0, each of the last three swapped
    /// with a random earlier one.
    fn rotations(&mut self) -> [u8; 4] {
        let mut r = [1, 2, 3, 0];
        if self.random.next_u32() & 1 == 0 {
            r.swap(0, 1);
        }
        let i = (self.random.next_u32() % 3) as usize;
        if i != 2 {
            r.swap(2, i);
        }
        let i = (self.random.next_u32() & 3) as usize;
        if i != 3 {
            r.swap(3, i);
        }
        r
    }

    /// Tries each jigsaw of a piece (sub_D2B3CB0): its pool unless at the last depth, then the
    /// fallback if the pool placed nothing. A placed piece's children are built at once.
    fn children(&mut self, parent: Arc<Piece>) {
        if parent.depth > self.max_depth {
            return;
        }
        let mut jigsaws = parent.placed_jigsaws();
        shuffle(&mut jigsaws, &mut self.random);
        // The pieces placed inside the parent's box, which only they and the parent limit.
        let mut inner = Vec::new();
        for j in &jigsaws {
            let Some(pool) = self.pool(&j.pool).filter(|p| !p.entries.is_empty()) else { continue };
            let fallback = self.pool(&pool.fallback).filter(|p| !p.entries.is_empty());
            if parent.depth != self.max_depth && self.fit(&parent, j, &pool, &mut inner) {
                continue;
            }
            if let Some(fallback) = fallback {
                self.fit(&parent, j, &fallback, &mut inner);
            }
        }
    }

    /// Places the first element of `pool` that fits jigsaw `j` (sub_D2B4120), with its children.
    fn fit(&mut self, parent: &Piece, j: &Jigsaw, pool: &Pool, inner: &mut Vec<BlockBox>) -> bool {
        let step = jigsaw_step(&j.facing);
        let target = [j.pos[0] + step[0], j.pos[1] + step[1], j.pos[2] + step[2]];
        let inside_parent = parent.bounds.contains(target);
        let mut surface = None;
        for element in pool.weighted_shuffle(&mut self.random) {
            // An empty element places nothing and ends the search as a success: the fallback
            // isn't tried either.
            if element.is_empty() {
                return true;
            }
            // A template missing from BDS's files (plains_acessory_1, taiga_lamp_post_01) has no
            // jigsaws, but its turns are still drawn.
            let rotations = self.rotations();
            let Some(template) = element_template(&self.s.templates, &element) else { continue };
            for rotation in rotations {
                let mut joints = template.joints(rotation);
                shuffle(&mut joints, &mut self.random);
                for cj in joints {
                    if cj.facing != opposite(&j.facing) || joined_by(cj.jigsaw) != joins(j) {
                        continue;
                    }
                    if (j.facing == "up" || j.facing == "down")
                        && j.aligned
                        && top(&j.top, parent.rotation) != top(cj.top, rotation)
                    {
                        continue;
                    }
                    let offset =
                        [target[0] - cj.pos[0], target[1] - cj.pos[1], target[2] - cj.pos[2]];
                    let mut bounds = template_box(template.template.size, offset, rotation);
                    // The new box's bottom: from the parent's bottom when both pieces are rigid,
                    // else from the ground at the parent's jigsaw minus one, each plus the
                    // jigsaw's height in the parent and its vertical direction.
                    let mut base = parent.bounds.min[1];
                    if parent.element.terrain_matching || element.terrain_matching {
                        base =
                            *surface.get_or_insert_with(|| (self.height)(j.pos[0], j.pos[2])) - 1;
                    }
                    let y = step[1] + base + j.pos[1] - cj.pos[1] - parent.bounds.min[1];
                    let dy = y - bounds.min[1];
                    bounds = bounds.raise(dy);
                    if inside_parent {
                        let within = bounds.min[0] >= parent.bounds.min[0]
                            && bounds.max[0] <= parent.bounds.max[0]
                            && bounds.min[2] >= parent.bounds.min[2]
                            && bounds.max[2] <= parent.bounds.max[2];
                        if !within || inner.iter().any(|b| overlaps(&bounds, b)) {
                            continue;
                        }
                        inner.push(bounds);
                    } else if self.pieces.iter().any(|p| overlaps(&bounds, &p.bounds)) {
                        continue;
                    }
                    let mut piece = Piece::new(element.clone(), template.clone(), [0; 3], rotation);
                    piece.pos = [offset[0], offset[1] + dy, offset[2]];
                    piece.bounds = bounds;
                    piece.depth = parent.depth + 1;
                    // The joining jigsaw's height in the piece is its ground.
                    piece.ground = cj.pos[1];
                    let piece = Arc::new(piece);
                    self.pieces.push(piece.clone());
                    self.children(piece);
                    return true;
                }
            }
        }
        false
    }
}

impl Structures {
    pub(super) fn village_pick(&self, rx: i32, rz: i32) -> (i32, i32) {
        GRID.triangular(self.seed, rx, rz)
    }

    /// Whether a village starts in a chunk: its region's pick, with every biome 2 blocks around
    /// the chunk's middle, at the corner column's preliminary surface, having a village type.
    pub(super) fn is_village_chunk(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> bool {
        let (rx, rz) = GRID.region(chunk_x, chunk_z);
        if self.village_pick(rx, rz) != (chunk_x, chunk_z) {
            return false;
        }
        let y = t.structure_y(chunk_x, chunk_z, 1);
        super::biomes_only(t, [chunk_x * 16 + 8, y, chunk_z * 16 + 8], 2, &self.village_biomes)
    }

    /// The pool name part of a village starting in a chunk, from the start biome's
    /// village_type: BDS's desert, ice (the snowy pools), savanna and taiga, else plains.
    fn village_kind(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> &'static str {
        let y = preliminary_surface(&t.column(chunk_x * 4, chunk_z * 4));
        let biome = t.biome_at(chunk_x * 16 + 8, y, chunk_z * 16 + 8);
        match self.village_types.get(usize::from(biome)).map(String::as_str) {
            Some("desert") => "desert",
            Some("savanna") => "savanna",
            Some("taiga") => "taiga",
            Some("ice") => "snowy",
            _ => "plains",
        }
    }

    /// The village starting in a chunk, assembled once. Its heights come from the terrain fill
    /// without structures, as BDS's come from the generator's height map before any structure
    /// adjusts the terrain (sub_D2ACD80).
    pub(super) fn village_at(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
    ) -> Arc<Option<Village>> {
        self.villages.get((chunk_x, chunk_z), super::START_CACHE, || {
            if !self.is_village_chunk(t, chunk_x, chunk_z) {
                return None;
            }
            // The start continues the region's random after the spread draws, and its heights
            // take no account of structures assembled earlier: seed 12345's village at chunk -59
            // 13 has BDS 1.26.60's 106 pieces in order, box and height.
            let (rx, rz) = GRID.region(chunk_x, chunk_z);
            let mut random = Mt::new(crate::structure::region_seed(self.seed, GRID.salt, rx, rz));
            for _ in 0..4 {
                random.int_n(GRID.spacing - GRID.separation);
            }
            let rotation = random.int_n(4) as u8;
            let abandoned = random.float() < 0.02;
            let y = preliminary_surface(&t.column(chunk_x * 4, chunk_z * 4));
            let kind = self.village_kind(t, chunk_x, chunk_z);
            let name = if abandoned {
                format!("minecraft:village/abandoned/{kind}/town_centers")
            } else {
                format!("minecraft:village/{kind}/town_centers")
            };
            let start = self.villages_data.pools.get(&name)?.clone();
            // A piece's ground is never below the sea (the village piece's height, sub_D842710).
            let height = |x: i32, z: i32| (t.plain_height)(x, z).max(SEA_LEVEL);
            let pieces = self.assemble_village(
                &start,
                [chunk_x * 16, y, chunk_z * 16],
                rotation,
                random,
                &height,
            );
            let first = pieces.first()?.bounds;
            let bounds = pieces.iter().fold(first, |b, p| b.union(&p.bounds));
            Some(Village { pieces, bounds })
        })
    }

    /// Builds a village from its start pool (sub_D2B36D0): the start piece sits on the ground
    /// at its middle, and the rest grows depth first, each new piece's children built before its
    /// parent's next jigsaw is tried.
    fn assemble_village(
        &self,
        start: &Pool,
        pos: [i32; 3],
        rotation: u8,
        mut random: Mt,
        height: &dyn Fn(i32, i32) -> i32,
    ) -> Vec<Arc<Piece>> {
        if start.entries.is_empty() {
            return Vec::new();
        }
        // The start element comes from the weight-expanded pool (sub_D27F680).
        let all = start.expanded();
        let element: Arc<Element> = all[random.int_n(all.len() as i32) as usize].clone();
        let Some(template) = element_template(&self.templates, &element) else { return Vec::new() };
        let mut piece = Piece::new(element, template.clone(), pos, rotation);
        piece.bounds = template_box(template.template.size, pos, rotation);
        let b = piece.bounds;
        let (cx, cz) =
            (b.min[0] + ((b.max[0] - b.min[0] + 1) >> 1), b.min[2] + ((b.max[2] - b.min[2] + 1) >> 1));
        // Ground level delta 1: the bottom layer replaces the surface block.
        let dy = height(cx, cz) - 1 - piece.bounds.min[1];
        piece.pos[1] += dy;
        piece.bounds = piece.bounds.raise(dy);
        piece.ground = 1;
        let piece = Arc::new(piece);
        let mut a = Assembly { s: self, random, height, max_depth: 6, pieces: vec![piece.clone()] };
        a.children(piece);
        a.pieces
    }

    /// Calls `f` with each village whose box may reach chunks around `chunk_x, chunk_z`.
    fn villages_near(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        reach: i32,
        mut f: impl FnMut(&Village),
    ) {
        let (rx0, rz0) = GRID.region(chunk_x - reach, chunk_z - reach);
        let (rx1, rz1) = GRID.region(chunk_x + reach, chunk_z + reach);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = self.village_pick(rx, rz);
                if let Some(village) = self.village_at(t, sx, sz).as_ref() {
                    f(village);
                }
            }
        }
    }

    /// Writes the parts of nearby villages inside a chunk. Villages reach up to 80 blocks from
    /// their start chunk. Terrain matching pieces follow the undecorated terrain's surface.
    pub(super) fn place_villages(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let surface = |x: i32, z: i32| self.surface_height(t, x, z);
        self.villages_near(t, chunk_x, chunk_z, 6, |village| {
            if !village.bounds.intersects(&chunk) {
                return;
            }
            for piece in &village.pieces {
                if piece.element.feature.is_empty() && piece.bounds.intersects(&chunk) {
                    self.place_piece(target, piece, chunk, Some(&surface), None);
                }
            }
        });
    }

    /// The beards registered in a chunk: the rigid pieces of the villages reaching it within 12
    /// blocks, by village region, then in assembly order. A feature piece gets one too, from its
    /// empty box at the feature's position.
    pub(super) fn village_beards(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        out: &mut Vec<Beard>,
    ) {
        self.villages_near(t, chunk_x, chunk_z, 7, |village| {
            for piece in &village.pieces {
                if !piece.element.terrain_matching && registers(&piece.bounds, chunk_x, chunk_z) {
                    out.push(Beard::widened(piece.bounds, piece.ground));
                }
            }
        });
    }

    /// The feature pieces of the villages standing in an origin chunk (hay, melon and pumpkin
    /// piles, trees, berry bushes), in piece order, with the structure post-process random
    /// seeded with the chunk's population seed. A template piece before them draws one number
    /// per chest it places in the chunk, for the chest's loot seed (sub_D2B7A10).
    pub(super) fn village_features(
        &self,
        t: &Terrain<'_>,
        w: &mut FeatureWorld<'_>,
        ox: i32,
        oz: i32,
    ) {
        let chunk = BlockBox::chunk(ox, oz, MIN_Y, MAX_Y - 1);
        let population = population_seed(self.seed, ox, oz);
        let mut random = None;
        self.villages_near(t, ox, oz, 6, |village| {
            if !village.bounds.intersects(&chunk) {
                return;
            }
            for piece in &village.pieces {
                if piece.element.feature.is_empty() {
                    let chests = chests_in_chunk(piece, ox, oz);
                    if chests > 0 {
                        let r = random.get_or_insert_with(|| Mt::new(population));
                        for _ in 0..chests {
                            r.next_u32();
                        }
                    }
                    continue;
                }
                if piece.pos[0] >> 4 != ox || piece.pos[2] >> 4 != oz {
                    continue;
                }
                let Some(feature) = w.feature(&piece.element.feature) else { continue };
                let r = random.get_or_insert_with(|| Mt::new(population));
                feature.place(w, piece.pos[0], piece.pos[1], piece.pos[2], r);
            }
        });
    }
}

/// The chests a template piece places in a chunk.
pub(super) fn chests_in_chunk(piece: &Piece, chunk_x: i32, chunk_z: i32) -> usize {
    let template = &piece.template.template;
    template
        .blocks
        .iter()
        .filter(|b| {
            matches!(
                template.palette[b.state].name.as_str(),
                "minecraft:chest" | "minecraft:trapped_chest"
            )
        })
        .filter(|b| {
            let r = crate::structure::rotate_pos(b.pos, piece.rotation);
            (r[0] + piece.pos[0]) >> 4 == chunk_x && (r[2] + piece.pos[2]) >> 4 == chunk_z
        })
        .count()
}

impl Structures {
    /// The boxes of the villages reaching a chunk.
    pub(super) fn village_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        self.villages_near(t, chunk_x, chunk_z, 7, |village| f(&village.bounds));
    }
}
