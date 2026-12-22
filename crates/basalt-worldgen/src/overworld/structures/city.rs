//! Ancient cities, written from Helix's overworld/ancient_city.go (BDS 1.26.52: placement
//! sub_4E3E390, start sub_D2AAD50, assembly sub_D2AB0E0, expand sub_D2B1720, fit sub_D2B1D00,
//! block rules sub_D1BE660). The start draws from the start chunk's population random; the
//! pieces carve a cave above their ground and fill below it (terrain adjustments) and their
//! feature pieces are the sculk patches.

use std::sync::Arc;

use super::adjust::{Shaver, registers};
use super::village::chests_in_chunk;
use super::{Structures, Target, Terrain};
use crate::overworld::feature::FeatureWorld;
use crate::overworld::{MAX_Y, MIN_Y};
use crate::rand::Mt;
use crate::structure::assemble::{Assembly, Shape, pieces_box};
use crate::structure::jigsaw::{Piece, feature_stand_in};
use crate::structure::{BlockBox, Grid, population_seed, shuffle, template_box};

pub(super) const GRID: Grid = Grid { spacing: 24, separation: 8, salt: 20_083_232 };
const MAX_DEPTH: usize = 7;
const MAX_DISTANCE: i32 = 128;
/// Where the start piece's anchor jigsaw goes; the pieces' fixed height is one above.
const ANCHOR_Y: i32 = -28;
/// How many chunks a city reaches from its start: the free space is 128 blocks around the
/// start piece's middle.
const REACH: i32 = 12;

pub(super) struct City {
    pieces: Vec<Arc<Piece>>,
    bounds: BlockBox,
}

impl Structures {
    /// The chunk a region's city would start in.
    pub(super) fn city_pick(&self, rx: i32, rz: i32) -> (i32, i32) {
        GRID.triangular(self.seed, rx, rz)
    }

    /// The deep dark at the start chunk's corner, at the city's floor.
    fn city_biome(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> bool {
        Some(t.biome_at(chunk_x * 16, ANCHOR_Y + 1, chunk_z * 16))
            == t.ids.get("deep_dark").copied()
    }

    /// The city of a region, assembled once.
    pub(super) fn city_at(&self, t: &Terrain<'_>, rx: i32, rz: i32) -> Arc<Option<City>> {
        self.cities.get((rx, rz), super::START_CACHE, || {
            let (cx, cz) = self.city_pick(rx, rz);
            if !self.city_biome(t, cx, cz) {
                return None;
            }
            // The start goes on with the region's random after the spread draws: the random
            // BDS hands AncientCityFeature's start (sub_4C41E00) is seeded with the region seed
            // and has drawn four.
            let mut random = GRID.triangular_random(self.seed, rx, rz);
            self.assemble_city(cx, cz, &mut random)
        })
    }

    fn assemble_city(&self, chunk_x: i32, chunk_z: i32, random: &mut Mt) -> Option<City> {
        let rotation = random.int_n(4) as u8;
        let pool = self.city_data.pools.get("minecraft:ancient_city/city_center")?;
        if pool.entries.is_empty() {
            return None;
        }
        let element = pool.entries[random.int_n(pool.entries.len() as i32) as usize].0.clone();
        let template = self.templates.get(&element.template)?;
        let at = [chunk_x * 16, 0, chunk_z * 16];
        let mut piece = Piece::new(element, template.clone(), at, rotation);
        let mut jigsaws = piece.placed_jigsaws();
        shuffle(&mut jigsaws, random);
        // BDS logs and uses no offset when the anchor is missing.
        let offset = jigsaws
            .iter()
            .find(|j| j.name == "minecraft:city_anchor")
            .map_or([0; 3], |j| [j.pos[0] - at[0], j.pos[1] - at[1], j.pos[2] - at[2]]);
        piece.pos = [at[0] - offset[0], 0, at[2] - offset[2]];
        piece.bounds = template_box(template.template.size, piece.pos, rotation);
        // The free space is centred on the start piece before it's lowered.
        let b = piece.bounds;
        let middle = [0, 1, 2].map(|i| b.min[i] + (b.max[i] - b.min[i] + 1) / 2);
        let free =
            BlockBox::new(middle.map(|m| m - MAX_DISTANCE), middle.map(|m| m + MAX_DISTANCE));
        let dy = ANCHOR_Y - (piece.bounds.min[1] + offset[1]);
        piece.pos[1] += dy;
        piece.bounds = piece.bounds.raise(dy);
        piece.ground = 1;
        let start = piece.bounds;
        let mut assembly = Assembly {
            templates: &self.templates,
            data: &self.city_data,
            max_depth: MAX_DEPTH,
            random,
            shapes: vec![Shape { inside: vec![free], outside: vec![start] }],
            pieces: vec![Arc::new(piece)],
            queue: vec![(0, 0)],
            feature: feature_stand_in(),
        };
        assembly.run();
        let bounds = pieces_box(&assembly.pieces);
        Some(City { pieces: assembly.pieces, bounds })
    }

    /// Calls `f` with every city piece in a chunk, in placement order.
    fn city_pieces(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        mut f: impl FnMut(&Arc<Piece>),
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        let (rx0, rz0) = GRID.region(chunk_x - REACH, chunk_z - REACH);
        let (rx1, rz1) = GRID.region(chunk_x + REACH, chunk_z + REACH);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let city = self.city_at(t, rx, rz);
                let Some(city) = city.as_ref().as_ref().filter(|c| c.bounds.intersects(&chunk))
                else {
                    continue;
                };
                for piece in city.pieces.iter().filter(|p| p.bounds.intersects(&chunk)) {
                    f(piece);
                }
            }
        }
    }

    /// Writes the city pieces in a chunk. Feature pieces are placed with the features.
    pub(super) fn place_cities(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let chunk = BlockBox::chunk(chunk_x, chunk_z, MIN_Y, MAX_Y - 1);
        self.city_pieces(t, chunk_x, chunk_z, |piece| {
            if piece.element.feature.is_empty() {
                self.place_piece(target, piece, chunk, None, None);
            }
        });
    }

    /// The beards and shavers registered in a chunk, by city, then by piece in assembly order.
    pub(super) fn city_shavers(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        out: &mut Vec<Shaver>,
    ) {
        let r = REACH + 1;
        let (rx0, rz0) = GRID.region(chunk_x - r, chunk_z - r);
        let (rx1, rz1) = GRID.region(chunk_x + r, chunk_z + r);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let city = self.city_at(t, rx, rz);
                let Some(city) = city.as_ref().as_ref() else { continue };
                for piece in city.pieces.iter().filter(|p| registers(&p.bounds, chunk_x, chunk_z)) {
                    out.push(Shaver::new(piece.bounds, piece.ground));
                }
            }
        }
    }

    /// The sculk patches of the city pieces standing in an origin chunk, at each piece's
    /// position in piece order, with the structure post-process random seeded with the chunk's
    /// population seed (WorldGenerator::postProcessStructureFeatures). A template piece before
    /// them draws one number per chest it places in the chunk, as a village's does.
    pub(super) fn city_features(
        &self,
        t: &Terrain<'_>,
        w: &mut FeatureWorld<'_>,
        ox: i32,
        oz: i32,
    ) {
        let mut random = None;
        let population = population_seed(self.seed, ox, oz);
        self.city_pieces(t, ox, oz, |piece| {
            if piece.element.feature.is_empty() {
                let chests = chests_in_chunk(piece, ox, oz);
                if chests > 0 {
                    let r = random.get_or_insert_with(|| Mt::new(population));
                    for _ in 0..chests {
                        r.next_u32();
                    }
                }
                return;
            }
            if piece.pos[0] >> 4 != ox || piece.pos[2] >> 4 != oz {
                return;
            }
            let Some(feature) = w.feature(&piece.element.feature) else { return };
            let r = random.get_or_insert_with(|| Mt::new(population));
            feature.place(w, piece.pos[0], piece.pos[1], piece.pos[2], r);
        });
    }
}

impl Structures {
    /// The boxes of the ancient cities reaching a chunk.
    pub(super) fn city_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let (rx0, rz0) = GRID.region(chunk_x - REACH, chunk_z - REACH);
        let (rx1, rz1) = GRID.region(chunk_x + REACH, chunk_z + REACH);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                if let Some(city) = self.city_at(t, rx, rz).as_ref() {
                    f(&city.bounds);
                }
            }
        }
    }
}
