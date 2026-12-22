//! Ruined portals on the Overworld's grid, built into the undecorated terrain by the shared
//! builder in `structure::portal`, as Helix's overworld/ruinedportal.go does.

use std::collections::HashMap;
use std::sync::Arc;

use super::{Structures, Target, Terrain};
use crate::overworld::feature::Base;
use crate::overworld::{MAX_Y, MIN_Y, SEA_LEVEL};
use crate::structure::BlockBox;
use crate::structure::portal::{OVERWORLD_GRID, PortalPlace, PortalWorld, RuinedPortal};

/// The undecorated Overworld, each chunk asked for once.
struct Ground<'a, 'b> {
    s: &'a Structures,
    t: &'a Terrain<'b>,
    chunks: HashMap<(i32, i32), Arc<Base>>,
}

impl PortalWorld for Ground<'_, '_> {
    fn block(&mut self, x: i32, y: i32, z: i32) -> u16 {
        let raw = self.t.raw;
        let chunk = self.chunks.entry((x >> 4, z >> 4)).or_insert_with(|| raw(x >> 4, z >> 4));
        chunk.chunk.block((x & 15) as usize, y, (z & 15) as usize)
    }

    fn solid(&self, block: u16) -> bool {
        self.s.solid(block)
    }

    fn leaves(&self, block: u16) -> bool {
        self.s.registry.has_tag(block, "leaves")
    }

    fn biome_has(&mut self, x: i32, y: i32, z: i32, tag: &str) -> bool {
        self.s.biome_has(self.t.biome_at(x, y, z), tag)
    }
}

impl Structures {
    /// The ruined portal starting in a chunk, built once per start. Every region has one.
    pub(super) fn portal_at(&self, t: &Terrain<'_>, chunk_x: i32, chunk_z: i32) -> Arc<Option<RuinedPortal>> {
        self.portals.get((chunk_x, chunk_z), super::START_CACHE, || {
            let place = PortalPlace {
                min_y: MIN_Y,
                max_y: MAX_Y,
                sea: SEA_LEVEL,
                nether: false,
                start_y: t.structure_y(chunk_x, chunk_z, 1),
            };
            let mut ground = Ground { s: self, t, chunks: HashMap::new() };
            self.templates.ruined_portal(self.seed, (chunk_x, chunk_z), place, &mut ground)
        })
    }

    /// Writes the ruined portals with blocks in a chunk: a portal's box is within 16 blocks of
    /// its start chunk's corner and its netherrack spreads 14 past the box's middle.
    pub(super) fn place_portals(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        target: &mut Target,
    ) {
        let (rx0, rz0) = OVERWORLD_GRID.region(chunk_x - 2, chunk_z - 2);
        let (rx1, rz1) = OVERWORLD_GRID.region(chunk_x + 2, chunk_z + 2);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = OVERWORLD_GRID.linear(self.seed, rx, rz);
                if (sx - chunk_x).abs() > 2 || (sz - chunk_z).abs() > 2 {
                    continue;
                }
                let portal = self.portal_at(t, sx, sz);
                let Some(blocks) =
                    portal.as_ref().as_ref().and_then(|p| p.blocks.get(&(chunk_x, chunk_z)))
                else {
                    continue;
                };
                let mut b = self.build(target, chunk_x, chunk_z);
                for block in blocks {
                    if !b.set_world(block.pos, block.id) {
                        continue;
                    }
                    b.drop_entity(block.pos);
                    if block.water {
                        b.set_water(block.pos);
                    }
                    if let Some(kind) = block.entity {
                        b.push_entity(block.pos, kind);
                    }
                }
            }
        }
    }
}

impl Structures {
    /// The boxes of the ruined portals reaching a chunk.
    pub(super) fn portal_boxes(
        &self,
        t: &Terrain<'_>,
        chunk_x: i32,
        chunk_z: i32,
        f: &mut dyn FnMut(&BlockBox),
    ) {
        let (rx0, rz0) = OVERWORLD_GRID.region(chunk_x - 2, chunk_z - 2);
        let (rx1, rz1) = OVERWORLD_GRID.region(chunk_x + 2, chunk_z + 2);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = OVERWORLD_GRID.linear(self.seed, rx, rz);
                // As `place_portals`: a start further can't reach the chunk, and working it out
                // builds terrain where nothing else needs it, 13 ms a geode's check.
                if (sx - chunk_x).abs() > 2 || (sz - chunk_z).abs() > 2 {
                    continue;
                }
                if let Some(p) = self.portal_at(t, sx, sz).as_ref() {
                    f(&p.bounds);
                }
            }
        }
    }
}
