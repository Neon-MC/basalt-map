//! `/locate structure`: the nearest start of a structure, as BDS 1.26.60 finds one. Each kind
//! is searched over its placement regions ring by ring out from the player's, up to `radius`
//! rings, and the first start found is the answer. Only the start test runs, never a layout, so
//! a search far out still answers at once.

use super::{DATA_NAMES, MANSION, MINESHAFT, MONUMENT, OUTPOST, PORTAL, RUINS, SHIPWRECK, STRONGHOLD, Structures, TREASURE, Terrain, VILLAGE, CITY};
use super::{city, mansion, ocean, outpost, scattered, shipwreck, treasure, village};
use crate::structure::portal::OVERWORLD_GRID;

impl Structures {
    /// Where `/locate` points for the nearest start of a structure `wanted` takes by name, from
    /// a block column: a start chunk's middle at y 0, a mineshaft's corner, the middle of a
    /// data-driven structure's start piece, or a stronghold as an eye of ender flies.
    pub fn locate(
        &self,
        t: &Terrain<'_>,
        wanted: &dyn Fn(&str) -> bool,
        x: i32,
        z: i32,
        radius: i32,
    ) -> Option<[i32; 3]> {
        let middle = |(cx, cz): (i32, i32)| Some([cx * 16 + 8, 0, cz * 16 + 8]);
        let mut found: Vec<[i32; 3]> = Vec::new();
        let mut search = |spacing: i32, start: &dyn Fn(i32, i32) -> Option<[i32; 3]>| {
            found.extend(first_start(spacing, x >> 4, z >> 4, radius, start));
        };
        if wanted(VILLAGE) {
            search(village::GRID.spacing, &|rx, rz| {
                let (sx, sz) = self.village_pick(rx, rz);
                self.is_village_chunk(t, sx, sz).then(|| middle((sx, sz)))?
            });
        }
        if scattered::NAMES.iter().any(|name| wanted(name)) {
            search(scattered::GRID.spacing, &|rx, rz| {
                let (sx, sz) = scattered::GRID.linear(self.seed, rx, rz);
                let kind = self.scattered_at(t, sx, sz)?;
                wanted(kind.name()).then(|| middle((sx, sz)))?
            });
        }
        if wanted(MINESHAFT) {
            search(1, &|cx, cz| self.mineshaft_random(cx, cz).map(|_| [cx * 16, 0, cz * 16]));
        }
        if wanted(MANSION) {
            search(mansion::GRID.spacing, &|rx, rz| {
                let (sx, sz) = mansion::GRID.triangular(self.seed, rx, rz);
                self.is_mansion_chunk(t, sx, sz).then(|| middle((sx, sz)))?
            });
        }
        if wanted(OUTPOST) {
            search(outpost::GRID.spacing, &|rx, rz| {
                let (sx, sz) = outpost::GRID.triangular(self.seed, rx, rz);
                self.is_outpost_chunk(t, sx, sz).then(|| middle((sx, sz)))?
            });
        }
        if wanted(MONUMENT) {
            search(ocean::MONUMENT_GRID.spacing, &|rx, rz| {
                let (sx, sz) = self.monument_pick(rx, rz);
                self.is_monument_chunk(t, sx, sz).then(|| middle((sx, sz)))?
            });
        }
        if wanted(RUINS) {
            search(ocean::GRID.spacing, &|rx, rz| {
                let (sx, sz) = ocean::GRID.linear(self.seed, rx, rz);
                self.ruin_at(t, sx, sz).and_then(|_| middle((sx, sz)))
            });
        }
        if wanted(SHIPWRECK) {
            search(shipwreck::GRID.spacing, &|rx, rz| {
                let (sx, sz) = shipwreck::GRID.linear(self.seed, rx, rz);
                self.is_ship_chunk(t, sx, sz).then(|| middle((sx, sz)))?
            });
        }
        if wanted(TREASURE) {
            search(treasure::GRID.spacing, &|rx, rz| {
                let (sx, sz) = treasure::GRID.triangular(self.seed, rx, rz);
                self.is_treasure_chunk(t, sx, sz).then(|| middle((sx, sz)))?
            });
        }
        if wanted(PORTAL) {
            search(OVERWORLD_GRID.spacing, &|rx, rz| {
                let (sx, sz) = OVERWORLD_GRID.linear(self.seed, rx, rz);
                self.portal_at(t, sx, sz).as_ref().as_ref().and_then(|_| middle((sx, sz)))
            });
        }
        if wanted(CITY) {
            search(city::GRID.spacing, &|rx, rz| {
                self.city_at(t, rx, rz).as_ref().as_ref().and_then(|_| middle(self.city_pick(rx, rz)))
            });
        }
        for (index, name) in DATA_NAMES.iter().enumerate() {
            if wanted(name) {
                search(self.data_jigsaw_spacing(index), &|rx, rz| self.data_jigsaw_start(t, index, rx, rz));
            }
        }
        if wanted(STRONGHOLD) {
            found.extend(self.ender_eye_target(t, x, z));
        }
        let far = |p: &[i32; 3]| (i64::from(p[0] - x)).pow(2) + (i64::from(p[2] - z)).pow(2);
        found.into_iter().min_by_key(far)
    }
}

/// The first start in the first ring of placement regions around the chunk's that holds one,
/// out to `radius` rings, each ring read along x then z as BDS reads it: from 1000 -800 of seed
/// 12345 BDS points at the mansion at -8584 5592 though one at -3352 -9592 in the same ring is
/// nearer.
pub(crate) fn first_start(
    spacing: i32,
    chunk_x: i32,
    chunk_z: i32,
    radius: i32,
    start: &dyn Fn(i32, i32) -> Option<[i32; 3]>,
) -> Option<[i32; 3]> {
    let (rx, rz) = (chunk_x.div_euclid(spacing), chunk_z.div_euclid(spacing));
    (0..=radius).find_map(|ring| {
        (-ring..=ring).find_map(|dx| {
            (-ring..=ring)
                .filter(|dz| dx.abs() == ring || dz.abs() == ring)
                .find_map(|dz| start(rx + dx, rz + dz))
        })
    })
}
