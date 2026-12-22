//! Bastion remnants, written from Helix's nether/bastion.go (BDS 1.26.52):
//!
//! - placement (sub_4FD0B70): the fortress grid, a start outside the basalt deltas (the
//!   feature's biomes, sub_4E3E770) whose draw from six isn't a fortress's;
//! - the start (sub_D2AC6C0): from the placement random, a turn, one of the four start pools
//!   and one of its elements, at the start chunk's corner with no anchor;
//! - the height: the start piece's bottom goes to the sea level;
//! - the assembly (sub_D2AB0E0): the assembler ancient cities use, 15 deep, within 80 blocks
//!   of the start piece's centre;
//! - the pieces (sub_5071920) are all rigid, and the Nether's terrain isn't adjusted to them.
//!
//! Pieces go into the chunks they reach on the terrain before decoration, after the fortresses
//! and the ruined portals.

use std::sync::Arc;

use super::fortress::SPACING;
use super::{HEIGHT, Nether, NetherChunk, START_CACHE};
use crate::overworld::feature::{BlockEntity, population_seed};
use crate::structure::assemble::{Assembly, Shape, pieces_box};
use crate::structure::jigsaw::{Piece, PieceWorld};
use crate::structure::{BlockBox, Jigsaw, MobSpawn, Prepared, template_box};

const MAX_DEPTH: usize = 15;
const MAX_DISTANCE: i32 = 80;
/// How many chunks a bastion reaches from its start chunk.
const REACH: i32 = 6;
const KINDS: i32 = 6;
const FORTRESS_KINDS: i32 = 2;

/// The biomes a bastion may start in.
pub(super) const BIOMES: [&str; 4] = ["hell", "soulsand_valley", "crimson_forest", "warped_forest"];

/// The start pools, by the start's second draw: bridge, treasure, hoglin stable and housing
/// units.
const STARTS: [&str; 4] = [
    "minecraft:bastion/bridge/start",
    "minecraft:bastion/treasure/starters",
    "minecraft:bastion/hoglin_stable/origin",
    "minecraft:bastion/units/air_base",
];

pub(super) struct Bastion {
    pieces: Vec<Arc<Piece>>,
    bounds: BlockBox,
}

/// Structure pieces placed into a Nether chunk.
struct ChunkWorld<'a> {
    chunk: &'a mut NetherChunk,
}

impl PieceWorld for ChunkWorld<'_> {
    fn bounds(&self) -> (i32, i32) {
        (0, HEIGHT)
    }

    fn block(&self, x: i32, y: i32, z: i32) -> u16 {
        self.chunk.block((x & 15) as usize, y, (z & 15) as usize)
    }

    fn set(&mut self, x: i32, y: i32, z: i32, id: u16, _water: bool) -> bool {
        self.chunk.set((x & 15) as usize, y, (z & 15) as usize, id);
        self.chunk.drop_entity([x, y, z]);
        true
    }

    fn entity(&mut self, entity: BlockEntity) {
        self.chunk.entities.push(entity);
    }

    fn mob(&mut self, mob: MobSpawn) {
        self.chunk.mobs.push(mob);
    }
}

impl Nether {
    /// Whether a bastion starts in a chunk, with the random its start goes on with.
    pub(super) fn bastion_at(&self, cx: i32, cz: i32) -> Arc<Option<Bastion>> {
        self.bastions.get((cx, cz), START_CACHE, || {
            let (sx, sz, mut random) =
                self.complex_start(cx.div_euclid(SPACING), cz.div_euclid(SPACING));
            let biomes = |b: u16| self.bastion_biomes.get(usize::from(b)).copied().unwrap_or(false);
            if (sx, sz) != (cx, cz) || !self.complex_biomes(cx, cz, biomes) {
                return None;
            }
            if random.int_n(KINDS) < FORTRESS_KINDS {
                return None;
            }
            self.assemble_bastion(cx, cz, &mut random)
        })
    }

    fn assemble_bastion(&self, cx: i32, cz: i32, random: &mut crate::rand::Mt) -> Option<Bastion> {
        let rotation = random.int_n(4) as u8;
        let pool = self.bastion_data.pools.get(STARTS[random.int_n(4) as usize])?;
        if pool.entries.is_empty() {
            return None;
        }
        let element = pool.entries[random.int_n(pool.entries.len() as i32) as usize].0.clone();
        let template = self.templates.get(&element.template)?;
        let at = [cx * 16, 0, cz * 16];
        let mut piece = Piece::new(element, template.clone(), at, rotation);
        piece.bounds = template_box(template.template.size, at, rotation);
        // The free space is centred on the start piece before it's raised.
        let b = piece.bounds;
        let middle = [0, 1, 2].map(|i| b.min[i] + (b.max[i] - b.min[i] + 1) / 2);
        let free =
            BlockBox::new(middle.map(|m| m - MAX_DISTANCE), middle.map(|m| m + MAX_DISTANCE));
        let dy = super::SEA_LEVEL - piece.bounds.min[1];
        piece.pos[1] += dy;
        piece.bounds = piece.bounds.raise(dy);
        let start = piece.bounds;
        let jigsaw = Jigsaw {
            facing: "down".into(),
            name: "minecraft:bottom".into(),
            target: "minecraft:empty".into(),
            pool: "minecraft:empty".into(),
            ..Jigsaw::default()
        };
        let mut assembly = Assembly {
            templates: &self.templates,
            data: &self.bastion_data,
            max_depth: MAX_DEPTH,
            random,
            shapes: vec![Shape { inside: vec![free], outside: vec![start] }],
            pieces: vec![Arc::new(piece)],
            queue: vec![(0, 0)],
            feature: Arc::new(Prepared::stand_in([1, 1, 1], vec![jigsaw])),
        };
        assembly.run();
        let bounds = pieces_box(&assembly.pieces);
        Some(Bastion { pieces: assembly.pieces, bounds })
    }

    /// Writes the bastion pieces that reach a chunk.
    pub(super) fn place_bastions(&self, cx: i32, cz: i32, chunk: &mut NetherChunk) {
        let bounds =
            BlockBox { min: [cx * 16, 0, cz * 16], max: [cx * 16 + 15, HEIGHT - 1, cz * 16 + 15] };
        // The mob pieces' piglins and hoglins are recorded from their .mcstructure entities, as
        // all 140 of seed 12345's four bastions load on BDS.
        let population = population_seed(self.seed, cx, cz);
        for rx in (cx - REACH).div_euclid(SPACING)..=(cx + REACH).div_euclid(SPACING) {
            for rz in (cz - REACH).div_euclid(SPACING)..=(cz + REACH).div_euclid(SPACING) {
                let (sx, sz, _) = self.complex_start(rx, rz);
                if (sx - cx).abs() > REACH || (sz - cz).abs() > REACH {
                    continue;
                }
                let bastion = self.bastion_at(sx, sz);
                let Some(bastion) =
                    bastion.as_ref().as_ref().filter(|b| b.bounds.intersects(&bounds))
                else {
                    continue;
                };
                for p in bastion.pieces.iter().filter(|p| p.bounds.intersects(&bounds)) {
                    let mut world = ChunkWorld { chunk };
                    let (seed, templates) = (self.seed, &self.templates);
                    templates.place_piece(p, &mut world, bounds, None, seed, population, None);
                }
            }
        }
    }
}
