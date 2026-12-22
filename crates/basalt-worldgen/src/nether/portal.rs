//! Nether ruined portals: RuinedPortalFeature on the Nether's grid, built by the shared builder
//! in `structure::portal` with its Nether branches. Every grid region has one. BDS builds the
//! whole portal from its start chunk into the world as it stands, after the fortresses of that
//! chunk (its structure list, sub_4B92C70, walked forward by sub_CF28060), so whether a
//! neighbour's fortress goes over the portal or under it depends on the order chunks load. Each
//! chunk here builds its fortress pieces, then the portal's blocks, on the bare terrain.

use std::collections::HashMap;
use std::sync::Arc;

use super::{HEIGHT, Nether, NetherChunk, SEA_LEVEL, START_CACHE};
use crate::structure::portal::{NETHER_GRID, PortalPlace, PortalWorld, RuinedPortal};

/// How many chunks a portal reaches from its start chunk: its box spans at most a chunk from
/// the start chunk's corner and the netherrack spreads 14 past the box's middle.
const REACH: i32 = 2;

/// The Nether before its structures, each chunk made once.
struct Ground<'a> {
    n: &'a Nether,
    chunks: HashMap<(i32, i32), NetherChunk>,
}

impl PortalWorld for Ground<'_> {
    fn block(&mut self, x: i32, y: i32, z: i32) -> u16 {
        let n = self.n;
        let chunk =
            self.chunks.entry((x >> 4, z >> 4)).or_insert_with(|| n.base_chunk(x >> 4, z >> 4));
        chunk.block((x & 15) as usize, y, (z & 15) as usize)
    }

    fn solid(&self, block: u16) -> bool {
        self.n.solid(block)
    }

    fn leaves(&self, _block: u16) -> bool {
        false
    }

    /// No Nether biome has a tag the portal looks for.
    fn biome_has(&mut self, _x: i32, _y: i32, _z: i32, _tag: &str) -> bool {
        false
    }
}

impl Nether {
    pub(super) fn portal_at(&self, cx: i32, cz: i32) -> Arc<Option<RuinedPortal>> {
        self.portals.get((cx, cz), START_CACHE, || {
            let place =
                PortalPlace { min_y: 0, max_y: HEIGHT, sea: SEA_LEVEL, nether: true, start_y: 0 };
            let mut ground = Ground { n: self, chunks: HashMap::new() };
            self.templates.ruined_portal(self.seed, (cx, cz), place, &mut ground)
        })
    }

    /// Writes the ruined portals with blocks in a chunk.
    pub(super) fn place_portals(&self, cx: i32, cz: i32, chunk: &mut NetherChunk) {
        let (rx0, rz0) = NETHER_GRID.region(cx - REACH, cz - REACH);
        let (rx1, rz1) = NETHER_GRID.region(cx + REACH, cz + REACH);
        for rx in rx0..=rx1 {
            for rz in rz0..=rz1 {
                let (sx, sz) = NETHER_GRID.linear(self.seed, rx, rz);
                if (sx - cx).abs() > REACH || (sz - cz).abs() > REACH {
                    continue;
                }
                let portal = self.portal_at(sx, sz);
                let Some(blocks) = portal.as_ref().as_ref().and_then(|p| p.blocks.get(&(cx, cz)))
                else {
                    continue;
                };
                for b in blocks {
                    let [x, y, z] = b.pos;
                    chunk.set((x & 15) as usize, y, (z & 15) as usize, b.id);
                    chunk.drop_entity(b.pos);
                    if let Some(kind) = b.entity {
                        chunk
                            .entities
                            .push(crate::overworld::feature::BlockEntity { position: b.pos, kind });
                    }
                }
            }
        }
    }
}
